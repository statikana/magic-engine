//! Keywords that are another price for the spell: dash, warp, surge, spectacle, prowl, freerunning,
//! web-slinging, mayhem and retrace.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, DecisionState, ObjectId};
use magic_ir::{GamePhase, Zone};
use table::*;

/// Its mana cost can't be paid, so the only way is the keyword's.
fn dear(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{9}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", type_line, text)
}

fn ways(t: &Table, of: ObjectId) -> Vec<Action> {
    let mut all = t.offered(ME, of);
    all.retain(|a| matches!(a, Action::BeginCast { .. }));
    all
}

/// Casts it the way that comes last, pays with the first thing offered, and lets it resolve.
fn cast_last_way(t: &mut Table, of: ObjectId) {
    let way = ways(t, of).pop().expect("can be cast");
    t.drv.step(ME, way).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let legal = t.drv.session.legal_actions(ME);
        let skip = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
        let pay = legal.iter().find(skip).unwrap().clone();
        t.drv.step(ME, pay).unwrap();
    }
    t.settle();
}

fn exiled(t: &Table) -> Vec<ObjectId> {
    t.drv.session.state().player(ME).unwrap().exile.to_vec()
}

fn end_step(t: &mut Table, turn: u32) {
    t.drv.advance_to(turn, GamePhase::EndStep, 64);
    t.settle();
}

#[test]
fn dashed_creatures_attack_and_go_back() {
    let it = dear("t_it", "Creature — Orc", "Dash {0}");
    // The database only knows the keywords its cards have.
    let hasty = dear("t_hasty", "Creature — Orc", "Haste");
    let mut t = Table::with_others(&[it, bear()], &[hasty], &[&["t_it"], &["t_bear"]]);
    t.main(3);
    let theirs = t.life(THEM);
    let card = t.in_hand(ME, "t_it");
    assert_eq!(ways(&t, card).len(), 1);
    cast_last_way(&mut t, card);
    let orc = t.on_table(ME, "t_it").unwrap();
    t.attack(&[orc]);
    end_step(&mut t, 3);
    assert_eq!(t.life(THEM), theirs - 3, "it has haste");
    assert!(t.on_table(ME, "t_it").is_none());
    t.in_hand(ME, "t_it");
}

/// CR 400.7: what comes back isn't what was dashed, and nothing was paid for it.
#[test]
fn what_comes_back_was_not_dashed() {
    let it = dear("t_it", "Creature — Orc", "Dash {0}");
    let blink = free(
        "t_blink",
        "Instant",
        "Exile target creature you control, then return that card to the battlefield under its owner's control.",
    );
    let mut t = Table::new(&[it, blink, bear()], &[&["t_it", "t_blink"], &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    cast_last_way(&mut t, card);
    let orc = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_blink", vec![object(orc)]);
    end_step(&mut t, 1);
    assert!(t.on_table(ME, "t_it").is_some());
}

#[test]
fn a_dashed_creature_that_died_stays_dead() {
    let it = dear("t_it", "Creature — Orc", "Dash {0}");
    let mut t = Table::new(&[it, kill(), bear()], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    cast_last_way(&mut t, card);
    let orc = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(orc)]);
    end_step(&mut t, 1);
    assert!(t.in_graveyard(ME, "t_it").is_some());
}

/// CR 702.185a: exiled at the end of the turn, and cast from there on a later one, not for warp.
#[test]
fn warped_twice() {
    let mut it = free(
        "t_it",
        "Artifact",
        "Warp {0}\nWhen this artifact enters, you gain 2 life.",
    );
    it.mana_cost = "{1}".into();
    let mut t = Table::new(&[it, mana(), bear()], &[&["t_it", "t_mana"], &["t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    let card = t.in_hand(ME, "t_it");
    assert_eq!(ways(&t, card).len(), 1, "only for warp");
    cast_last_way(&mut t, card);
    assert_eq!(t.life(ME), life + 2);
    t.mana(ME);
    end_step(&mut t, 1);
    assert!(t.on_table(ME, "t_it").is_none());
    let there = exiled(&t);
    assert_eq!(there.len(), 1);
    assert!(ways(&t, there[0]).is_empty(), "not in this turn");
    t.main(3);
    let object = t.on_table(ME, "t_mana").unwrap();
    let tap = Action::TapMana {
        object,
        ability_index: 0,
        preferred_color: None,
    };
    t.drv.step(ME, tap).unwrap();
    let all = ways(&t, there[0]);
    assert!(
        matches!(
            all[..],
            [Action::BeginCast {
                from_zone: Zone::Exile,
                ..
            }]
        ),
        "{all:?}"
    );
    cast_last_way(&mut t, there[0]);
    assert_eq!(t.life(ME), life + 4);
    end_step(&mut t, 3);
    t.main(5);
    assert!(t.on_table(ME, "t_it").is_some(), "this time it stays");
    assert!(exiled(&t).is_empty());
}

/// Exiled by something else, it's not theirs to cast.
#[test]
fn warped_and_exiled_by_something_else() {
    let it = dear("t_it", "Creature — Orc", "Warp {0}");
    let gone = free("t_gone", "Instant", "Exile target creature.");
    let mut t = Table::new(&[it, gone, bear()], &[&["t_it", "t_gone"], &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    cast_last_way(&mut t, card);
    let orc = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_gone", vec![object(orc)]);
    end_step(&mut t, 1);
    let state = t.drv.session.state();
    let given = |id: &ObjectId| {
        state
            .rare(*id)
            .is_some_and(|r| r.playable_from_exile_by.is_some())
    };
    assert_eq!(exiled(&t).len(), 1);
    assert!(!exiled(&t).iter().any(given));
}

/// CR 702.117a: "if you or one of your teammates has cast another spell this turn".
#[test]
fn surge_after_another_spell() {
    let it = dear(
        "t_it",
        "Creature — Orc",
        "Surge {0}\nWhen this creature enters, if its surge cost was paid, you gain 3 life.",
    );
    let one = free("t_one", "Sorcery", "You gain 1 life.");
    let mut t = Table::new(&[it, one, bear()], &[&["t_it", "t_one"], &["t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    let card = t.in_hand(ME, "t_it");
    assert!(ways(&t, card).is_empty(), "it would be the first");
    t.play(ME, "t_one", vec![]);
    cast_last_way(&mut t, card);
    assert_eq!(t.life(ME), life + 4);
}

/// The spell itself asks too, and it's not true when its mana cost was paid.
#[test]
fn whether_surge_was_paid() {
    let it = free(
        "t_it",
        "Sorcery",
        "Surge {0}\nYou gain 1 life. If this spell's surge cost was paid, you gain 5 life.",
    );
    let mut t = Table::new(&[it, bear()], &[&["t_it", "t_it"], &["t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.life(ME), life + 1);
    let card = t.in_hand(ME, "t_it");
    assert_eq!(ways(&t, card).len(), 2);
    cast_last_way(&mut t, card);
    assert_eq!(t.life(ME), life + 7);
}

/// CR 707.10: the copy was cast for it too, as far as anyone asks.
#[test]
fn a_copy_of_a_dashed_spell() {
    let it = dear("t_it", "Creature — Orc", "Dash {0}");
    let twin = free(
        "t_twin",
        "Instant",
        "Copy target creature spell you control.",
    );
    let mut t = Table::new(&[it, twin, bear()], &[&["t_it", "t_twin"], &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    let way = ways(&t, card).pop().unwrap();
    t.drv.step(ME, way).unwrap();
    let spell = t.drv.session.state().stack()[0];
    t.play(ME, "t_twin", vec![object(spell)]);
    assert_eq!(t.tokens(ME), 1);
    end_step(&mut t, 1);
    assert_eq!(t.tokens(ME), 0);
    assert!(t.on_table(ME, "t_it").is_none());
}

/// CR 702.26b: at the end step there's nothing to exile, and it isn't tried again.
#[test]
fn warped_and_phased_out() {
    let it = dear("t_it", "Creature — Orc", "Warp {0}");
    let away = free("t_away", "Instant", "Target creature phases out.");
    let mut t = Table::new(&[it, away, bear()], &[&["t_it", "t_away"], &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    cast_last_way(&mut t, card);
    let orc = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_away", vec![object(orc)]);
    end_step(&mut t, 1);
    assert!(exiled(&t).is_empty());
    end_step(&mut t, 3);
    assert!(exiled(&t).is_empty());
    assert!(t.on_table(ME, "t_it").is_some());
}

#[test]
fn void_knows_what_was_warped() {
    let it = dear("t_it", "Creature — Orc", "Warp {0}");
    let void = free(
        "t_void",
        "Artifact",
        "Void — When this artifact enters, if a nonland permanent left the battlefield this turn or a spell was warped this turn, you gain 2 life.",
    );
    let mut t = Table::new(
        &[it, void, bear()],
        &[&["t_it", "t_void", "t_void"], &["t_bear"]],
    );
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_void", vec![]);
    assert_eq!(t.life(ME), life);
    let card = t.in_hand(ME, "t_it");
    cast_last_way(&mut t, card);
    t.play(ME, "t_void", vec![]);
    assert_eq!(t.life(ME), life + 2);
}

/// CR 702.137a: "if an opponent lost life this turn".
#[test]
fn spectacle_after_they_lost_life() {
    let it = dear(
        "t_it",
        "Creature — Orc",
        "Spectacle {0}\nWhen this creature enters, if its spectacle cost was paid, you gain 3 life.",
    );
    let me = free("t_me", "Sorcery", "You lose 1 life.");
    let them = free("t_them", "Sorcery", "Each opponent loses 1 life.");
    let hand: &[&str] = &["t_it", "t_me", "t_them"];
    let mut t = Table::new(&[it, me, them, bear()], &[hand, &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    t.play(ME, "t_me", vec![]);
    let life = t.life(ME);
    assert!(ways(&t, card).is_empty(), "nobody else lost any");
    t.play(ME, "t_them", vec![]);
    cast_last_way(&mut t, card);
    assert_eq!(t.life(ME), life + 3);
}

/// Attacks with it in turn 3, and gets to the second main phase.
fn hits(t: &mut Table, id: &str) {
    t.main(1);
    t.play(ME, id, vec![]);
    t.main(3);
    let it = t.on_table(ME, id).unwrap();
    t.attack(&[it]);
    t.drv.advance_to(3, GamePhase::Main2, 64);
}

fn small(id: &str, type_line: &str) -> RawCardInput {
    let mut it = free(id, type_line, "");
    it.power = Some("1".into());
    it.toughness = Some("1".into());
    it
}

/// CR 702.76a: the creature shares a type with the spell, also when it's gone by now.
#[test]
fn prowl_after_a_rogue_hit() {
    let it = dear(
        "t_it",
        "Kindred Sorcery — Rogue",
        "Prowl {0}\nYou gain 1 life. If this spell's prowl cost was paid, you gain 5 life.",
    );
    let cards = [
        it,
        small("t_rogue", "Creature — Human Rogue"),
        small("t_orc", "Creature — Orc"),
        kill(),
        bear(),
    ];
    for (who, may) in [("t_rogue", true), ("t_orc", false)] {
        let mut t = Table::new(&cards, &[&["t_it", who, "t_kill"], &["t_bear"]]);
        hits(&mut t, who);
        let creature = t.on_table(ME, who).unwrap();
        t.play(ME, "t_kill", vec![object(creature)]);
        let card = t.in_hand(ME, "t_it");
        assert_eq!(!ways(&t, card).is_empty(), may, "{who}");
        if may {
            let life = t.life(ME);
            cast_last_way(&mut t, card);
            assert_eq!(t.life(ME), life + 6);
        }
        t.main(5);
        if !may {
            assert!(ways(&t, card).is_empty());
        }
    }
}

/// CR 702.173a
#[test]
fn freerunning_after_an_assassin_hit() {
    let it = dear("t_it", "Sorcery", "Freerunning {0}\nYou gain 1 life.");
    let cards = [
        it,
        small("t_assassin", "Creature — Human Assassin"),
        small("t_orc", "Creature — Orc"),
        bear(),
    ];
    for (who, may) in [("t_assassin", true), ("t_orc", false)] {
        let mut t = Table::new(&cards, &[&["t_it", who], &["t_bear"]]);
        hits(&mut t, who);
        let card = t.in_hand(ME, "t_it");
        assert_eq!(!ways(&t, card).is_empty(), may, "{who}");
    }
}

/// CR 702.188a: a tapped creature goes back as part of the price.
#[test]
fn web_slinging_returns_a_tapped_creature() {
    let it = dear(
        "t_it",
        "Creature — Orc",
        "Web-slinging {0}\nWhen this creature enters, if it was cast using web-slinging, you gain 3 life.",
    );
    let tap = free("t_tap", "Instant", "Tap target creature.");
    let hand: &[&str] = &["t_it", "t_tap", "t_bear"];
    let mut t = Table::new(&[it, tap, bear()], &[hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let card = t.in_hand(ME, "t_it");
    assert!(ways(&t, card).is_empty(), "it isn't tapped");
    t.play(ME, "t_tap", vec![object(bear)]);
    let life = t.life(ME);
    cast_last_way(&mut t, card);
    assert_eq!(t.life(ME), life + 3);
    assert!(t.on_table(ME, "t_bear").is_none());
    t.in_hand(ME, "t_bear");
}

/// CR 702.187a: from the graveyard, in the turn it was discarded.
#[test]
fn mayhem_in_the_turn_it_was_discarded() {
    let it = dear(
        "t_it",
        "Sorcery",
        "Mayhem {0}\nYou gain 1 life. If this spell's mayhem cost was paid, you gain 5 life.",
    );
    let out = free("t_out", "Sorcery", "Discard your hand.");
    let hand: &[&str] = &["t_it", "t_it", "t_out"];
    let mut t = Table::new(&[it, out, bear()], &[hand, &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    assert!(ways(&t, card).is_empty(), "not from hand");
    t.play(ME, "t_out", vec![]);
    let there = t.in_graveyard(ME, "t_it").expect("discarded");
    let life = t.life(ME);
    cast_last_way(&mut t, there);
    assert_eq!(t.life(ME), life + 6);
    let other = t.in_graveyard(ME, "t_it").unwrap();
    t.main(3);
    assert!(ways(&t, other).is_empty(), "that turn is over");
}

/// CR 702.81a: again and again, for a land card each time.
#[test]
fn retrace_for_a_land_card() {
    let it = free("t_it", "Sorcery", "You gain 1 life.\nRetrace");
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let hand: &[&str] = &["t_it", "t_land", "t_land"];
    let mut t = Table::new(&[it, land, bear()], &[hand, &["t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    let hand = t.hand(ME);
    let mut times = 0;
    while let Some(there) = t
        .in_graveyard(ME, "t_it")
        .filter(|&c| !ways(&t, c).is_empty())
    {
        cast_last_way(&mut t, there);
        times += 1;
        assert_eq!(t.life(ME), life + 1 + times);
        assert_eq!(t.hand(ME), hand - times as usize, "a card each time");
    }
    assert!(times >= 2);
    let state = t.drv.session.state();
    let land = |id: &ObjectId| {
        let def = t.db.get(state.object(*id).unwrap().card_def).unwrap();
        let types = def.faces[0].characteristics.types;
        types.contains(magic_ir::CardTypeMask::LAND)
    };
    let left = state
        .player(ME)
        .unwrap()
        .hand
        .iter()
        .filter(|id| land(id))
        .count();
    assert_eq!(left, 0, "as long as there are land cards");
}

/// Six, Deeproot Historian and the emblem of Wrenn and Six.
#[test]
fn retrace_that_is_given() {
    let it = free("t_it", "Sorcery", "You gain 1 life.");
    let six = "During your turn, nonland permanent cards in your graveyard have retrace.";
    let six = free("t_six", "Enchantment", six);
    let wrenn = "Instant and sorcery cards in your graveyard have retrace.";
    let emblem = free(
        "t_wrenn",
        "Sorcery",
        &format!("You get an emblem with \"{wrenn}\""),
    );
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let hand: &[&str] = &[
        "t_it", "t_six", "t_wrenn", "t_bear", "t_kill", "t_land", "t_land",
    ];
    let mut t = Table::new(
        &[it, six, emblem, land, kill(), bear()],
        &[hand, &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    let (spell, creature) = (
        t.in_graveyard(ME, "t_it").unwrap(),
        t.in_graveyard(ME, "t_bear").unwrap(),
    );
    assert!(ways(&t, spell).is_empty() && ways(&t, creature).is_empty());
    t.play(ME, "t_wrenn", vec![]);
    assert!(!ways(&t, spell).is_empty() && ways(&t, creature).is_empty());
    let life = t.life(ME);
    cast_last_way(&mut t, spell);
    assert_eq!(t.life(ME), life + 1);
    t.play(ME, "t_six", vec![]);
    cast_last_way(&mut t, creature);
    assert!(t.on_table(ME, "t_bear").is_some());
}
