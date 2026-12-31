//! Venturing into dungeons, and the initiative (CR 309, 701.49, 726).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState};
use magic_ir::dungeon::{DUNGEONS, UNDERCITY};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn venture() -> RawCardInput {
    free("t_venture", "Sorcery", "Venture into the dungeon.")
}

/// Counts rooms and dungeons.
fn watcher() -> RawCardInput {
    free(
        "t_watch",
        "Enchantment",
        "Whenever you venture into the dungeon, put a charge counter on this enchantment.\n\
         Whenever you complete a dungeon, put a study counter on this enchantment.",
    )
}

fn counters(t: &Table, kind: &str) -> u32 {
    let state = t.drv.session.state();
    let watch = t.on_table(ME, "t_watch").unwrap();
    state.counter_count(watch, state.db().counter_id(kind).unwrap())
}

/// Answers which dungeon or which room with this, and everything else as `finish` does.
fn go(t: &mut Table, words: &[&str]) {
    let mut words = words.iter();
    for _ in 0..80 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            assert_eq!(words.next(), None);
            return;
        }
        let asked = magic_engine::ask::open_question(t.drv.session.state());
        let kind = asked.map(|q| q.kind.clone());
        if let Some(magic_engine::ask::Kind::Word(all)) = kind {
            let word = words.next().unwrap_or_else(|| panic!("asked for {all:?}"));
            let at = all.iter().position(|w| w.starts_with(word));
            let index = at.unwrap_or_else(|| panic!("{word} of {all:?}")) as u16;
            t.say(ChoiceAnswer::PickMode { index });
            continue;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::Concede | Action::CancelCast));
        let a = if quiet {
            Action::PassPriority
        } else {
            legal[0].clone()
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends: {:?}", t.drv.decision());
}

fn room(t: &Table, who: magic_engine::PlayerId) -> Option<String> {
    let state = t.drv.session.state();
    let p = state.player(who).unwrap();
    let id = p.command.first()?;
    let card = state.db().get(state.object(*id)?.card_def)?;
    let dungeon = DUNGEONS.iter().find(|d| d.name == card.name)?;
    Some(dungeon.rooms[usize::from(p.room)].name.to_string())
}

/// What the other player sees of it.
fn seen(t: &Table) -> magic_engine::view::PlayerView {
    t.drv.session.view_model(Some(THEM)).players[usize::from(ME.0)].clone()
}

fn which(dungeon: &str) -> u8 {
    let at = DUNGEONS.iter().position(|d| d.name.starts_with(dungeon));
    at.unwrap() as u8
}

/// All rooms do what they say, one ability each.
#[test]
fn every_room_is_understood() {
    let t = Table::new(&[watcher()], &[&["t_watch"], &["t_watch"]]);
    for dungeon in &DUNGEONS {
        let id = t.db.emblem(&[dungeon.text()]).unwrap();
        let card = t.db.get(id).unwrap();
        assert!(card.fully_supported, "{}: {card:?}", dungeon.name);
        assert_eq!(card.faces[0].abilities.len(), dungeon.rooms.len());
        for room in dungeon.rooms {
            assert!(
                room.leads_to
                    .iter()
                    .all(|&n| usize::from(n) < dungeon.rooms.len())
            );
        }
    }
}

#[test]
fn from_the_first_room_to_the_last() {
    let hand = [
        "t_watch",
        "t_venture",
        "t_venture",
        "t_venture",
        "t_venture",
        "t_venture",
    ];
    let mut t = Table::new(&[venture(), watcher(), bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_watch", vec![]);
    t.cast(ME, "t_venture", vec![]);
    go(&mut t, &["Lost Mine"]);
    assert_eq!(room(&t, ME).as_deref(), Some("Cave Entrance"));
    assert_eq!(seen(&t).dungeon, Some((which("Lost Mine"), 0)));
    t.cast(ME, "t_venture", vec![]);
    go(&mut t, &["Mine Tunnels"]);
    assert_eq!(t.tokens(ME), 1);
    t.cast(ME, "t_venture", vec![]);
    go(&mut t, &["Dark Pool"]);
    assert_eq!((t.life(ME), t.life(THEM)), (21, 19));
    let before = t.hand(ME);
    // Only one arrow, so nothing to ask. After its last room the dungeon is completed by itself.
    t.cast(ME, "t_venture", vec![]);
    go(&mut t, &[]);
    assert_eq!(t.hand(ME), before);
    assert_eq!(room(&t, ME), None);
    let done = 1 << which("Lost Mine");
    assert_eq!(
        (seen(&t).dungeon, seen(&t).dungeons_completed),
        (None, done)
    );
    assert_eq!((counters(&t, "charge"), counters(&t, "study")), (4, 1));
    // The same one again, from the top.
    t.cast(ME, "t_venture", vec![]);
    go(&mut t, &["Lost Mine"]);
    assert_eq!(room(&t, ME).as_deref(), Some("Cave Entrance"));
}

/// CR 309.6: not before the last room's ability has left the stack. And who ventures meanwhile
/// completes it by that (CR 701.49c).
#[test]
fn the_last_room_is_still_on_the_stack() {
    let fast = free("t_venture", "Instant", "Venture into the dungeon.");
    let hand = [
        "t_watch",
        "t_venture",
        "t_venture",
        "t_venture",
        "t_venture",
        "t_venture",
    ];
    let mut t = Table::new(&[fast, watcher(), bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_watch", vec![]);
    for words in [&["Tomb"][..], &["Oubliette"][..]] {
        t.cast(ME, "t_venture", vec![]);
        go(&mut t, words);
    }
    // Discarded for the Oubliette.
    assert_eq!(t.life(ME), 19);
    let left = t.all(ME, "t_venture").len();
    assert!(left <= 3);
    t.cast(ME, "t_venture", vec![]);
    t.drv.pass_priority();
    t.drv.pass_priority();
    assert_eq!(
        t.drv.session.state().stack().len(),
        2,
        "the room and the watcher"
    );
    assert_eq!(room(&t, ME).as_deref(), Some("Cradle of the Death God"));
    assert_eq!(counters(&t, "study"), 0);
    go(&mut t, &[]);
    assert_eq!(counters(&t, "study"), 1);
    assert_eq!(t.tokens(ME), 1);
}

#[test]
fn completed_or_not() {
    let asks = free(
        "t_asks",
        "Sorcery",
        "If you've completed a dungeon, you gain 1 life. If you haven't completed Tomb of Annihilation, you gain 10 life.",
    );
    let hand = [
        "t_asks",
        "t_asks",
        "t_venture",
        "t_venture",
        "t_venture",
        "t_venture",
    ];
    let mut t = Table::new(&[venture(), asks, bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_asks", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 30);
    for words in [&["Lost Mine"][..], &["Goblin Lair"], &["Dark Pool"], &[]] {
        t.cast(ME, "t_venture", vec![]);
        go(&mut t, words);
    }
    assert_eq!(t.life(ME), 31);
    t.play(ME, "t_asks", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 42);
}

/// CR 726.2: taking it ventures into Undercity, and so does each upkeep with it.
#[test]
fn the_initiative() {
    let take = free(
        "t_take",
        "Creature — Bear",
        "When this creature enters, you take the initiative.",
    );
    let mut t = Table::new(&[take, bear()], &[&["t_take"], &["t_bear", "t_bear"]]);
    t.main(1);
    t.play(ME, "t_take", vec![]);
    t.finish();
    assert_eq!(t.drv.session.state().initiative(), Some(ME));
    assert_eq!(
        room(&t, ME).as_deref(),
        Some(DUNGEONS[UNDERCITY].rooms[0].name)
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.drv.advance_to(3, magic_ir::GamePhase::Upkeep, 200);
    go(&mut t, &["Forge"]);
    assert_eq!(room(&t, ME).as_deref(), Some("Forge"));
    t.main(4);
    // Two creatures, and it's taken once.
    let bears = t.all(THEM, "t_bear");
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    for attacker in bears {
        let target = magic_engine::AttackTarget::Player { id: ME };
        t.drv
            .step(THEM, Action::AssignAttacker { attacker, target })
            .unwrap();
    }
    t.drv.step(THEM, Action::ConfirmAttackers).unwrap();
    while t.drv.session.state().initiative() == Some(ME) {
        match t.drv.decision() {
            DecisionState::DeclareBlockers => {
                t.drv.step(ME, Action::ConfirmBlockers).unwrap();
            }
            _ => {
                t.drv.pass_priority();
            }
        }
    }
    t.finish();
    assert_eq!(t.drv.session.state().initiative(), Some(THEM));
    assert_eq!(room(&t, THEM).as_deref(), Some("Secret Entrance"));
}

#[test]
fn rooms_twice_and_only_one_a_turn() {
    let twice = free(
        "t_twice",
        "Enchantment",
        "Room abilities of dungeons you own trigger an additional time.",
    );
    let once = free(
        "t_once",
        "Enchantment",
        "Each opponent can't venture into the dungeon more than once each turn.",
    );
    let mine = ["t_twice", "t_venture", "t_venture"];
    let mut t = Table::new(&[venture(), twice, once, bear()], &[&mine, &["t_once"]]);
    t.main(1);
    t.play(ME, "t_twice", vec![]);
    t.cast(ME, "t_venture", vec![]);
    go(&mut t, &["Dungeon of"]);
    assert_eq!(t.life(ME), 22);
    t.main(2);
    t.play(THEM, "t_once", vec![]);
    let hand = ["t_venture", "t_venture"];
    let mut t = Table::new(&[venture(), once_mine(), bear()], &[&["t_once"], &hand]);
    t.main(1);
    t.play(ME, "t_once", vec![]);
    t.main(2);
    t.cast(THEM, "t_venture", vec![]);
    go(&mut t, &["Dungeon of"]);
    t.cast(THEM, "t_venture", vec![]);
    go(&mut t, &[]);
    assert_eq!(room(&t, THEM).as_deref(), Some("Yawning Portal"));
}

fn once_mine() -> RawCardInput {
    free(
        "t_once",
        "Enchantment",
        "Each opponent can't venture into the dungeon more than once each turn.",
    )
}

/// The last room of the Undercity: with three counters, and hexproof.
#[test]
fn out_of_the_library_with_counters() {
    let text = "Reveal the top ten cards of your library. Put a creature card from among them onto the battlefield \
                with three +1/+1 counters on it. It gains hexproof until your next turn. Then shuffle.";
    let throne = free("t_throne", "Sorcery", text);
    let mut t = Table::new(
        &[throne, bear()],
        &[&["t_throne", "t_bear", "t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_throne", vec![]);
    t.finish();
    let bear = t.on_table(ME, "t_bear").expect("a bear from the library");
    assert_eq!(t.size(bear), (5, 5));
}

#[test]
fn one_of_the_drawn_cards_for_nothing() {
    let text =
        "Draw three cards and reveal them. You may cast one of them without paying its mana cost.";
    let lair = free("t_lair", "Sorcery", text);
    let mut t = Table::new(
        &[lair, bear()],
        &[
            &["t_lair", "t_bear", "t_bear", "t_bear", "t_bear"],
            &["t_bear"],
        ],
    );
    t.main(1);
    let hand = t.hand(ME);
    t.play(ME, "t_lair", vec![]);
    t.finish();
    assert_eq!((t.count(ME, "t_bear"), t.hand(ME)), (1, hand - 1 + 3 - 1));
}

/// Another counter than +1/+1, whose number changes when the cards are put together.
#[test]
fn with_a_counter_that_has_a_name() {
    let text = "Look at the top five cards of your library. You may put a creature card from among them onto the \
                battlefield with a shield counter on it. Put the rest on the bottom of your library in a random order.";
    let shield = free("t_shield", "Sorcery", text);
    let hand = ["t_shield", "t_bear", "t_bear", "t_bear"];
    let mut t = Table::new(&[shield, watcher(), bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.cast(ME, "t_shield", vec![]);
    while t.on_table(ME, "t_bear").is_none() {
        let who = t.drv.session.current_actor().unwrap();
        let legal = t.drv.session.legal_actions(who);
        let pass = matches!(t.drv.decision(), DecisionState::Priority);
        let a = if pass {
            Action::PassPriority
        } else {
            legal[0].clone()
        };
        t.drv.step(who, a).unwrap();
    }
    let bear = t.on_table(ME, "t_bear").unwrap();
    let state = t.drv.session.state();
    let shield = state.db().counter_id("shield").unwrap();
    assert_eq!(state.counter_count(bear, shield), 1);
}
