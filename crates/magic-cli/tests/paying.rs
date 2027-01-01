//! What something costs, who may pay it, and with what.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, ChoiceRequest, DecisionState, ObjectId, PlayerId};
use table::*;

fn free(id: &str, name: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, name, "{0}", type_line, text)
}

fn swamp() -> RawCardInput {
    card("t_swamp", "Swamp", "", "Basic Land — Swamp", "")
}

/// Puts a land from the hand onto the table.
fn land(t: &mut Table, who: PlayerId, id: &str) {
    let play = Action::PlayLand {
        object: t.in_hand(who, id),
        from_zone: magic_ir::Zone::Hand,
        face_index: 0,
    };
    t.drv.step(who, play).unwrap();
}

/// How much mana this player has.
fn floating(t: &Table, who: PlayerId) -> u32 {
    let p = t.drv.session.state().player(who).unwrap();
    p.mana_pool.iter().sum()
}

/// Everybody else passes until it's this player's turn to act.
fn up_to(t: &mut Table, who: PlayerId) {
    while t.drv.session.current_actor() != Some(who) {
        t.drv.pass_priority();
    }
}

/// CR 601.2f: "this spell costs {1} less to cast" does nothing for what the card can do later.
#[test]
fn a_cheaper_spell_isnt_a_cheaper_ability() {
    let less = "This spell costs {1} less to cast for each creature card in your graveyard.";
    let ability = "{2}: You gain 1 life.";
    let itself = "{3}: You gain 1 life. This ability costs {1} less to activate for each creature card in \
         your graveyard.";
    // How much the ability takes with one creature in the graveyard.
    for (ability, takes) in [(ability, 2), (itself, 2)] {
        let it = card(
            "t_it",
            "Test It",
            "{1}",
            "Artifact",
            &format!("{less}\n{ability}"),
        );
        let hand = ["t_it", "t_bear", "t_kill", "t_mana"];
        let mut t = Table::new(&[it, bear(), kill(), mana()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let at = object(t.on_table(ME, "t_bear").unwrap());
        t.play(ME, "t_kill", vec![at]);
        // The spell itself is free now.
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        t.mana(ME);
        t.activate(ME, it, &[]);
        t.drv.step(ME, Action::PayFromPool).unwrap();
        assert_eq!(floating(&t, ME), 5 - takes, "{ability}");
        t.settle();
        assert_eq!(t.life(ME), 21);
    }
}

fn dig(who: &str) -> RawCardInput {
    let text = format!("{{1}}, Sacrifice a land: Draw a card. {who}");
    free("t_dig", "Test Dig", "Enchantment", &text)
}

/// CR 602.2: only its controller, unless it says otherwise. Whoever activates it pays, and is "you" in
/// it (CR 602.2a).
#[test]
fn any_player_may_activate_it() {
    let any = "Any player may activate this ability.";
    for (says, others) in [(any, true), ("", false)] {
        let hand = ["t_swamp", "t_mana"];
        let first = ["t_dig", "t_swamp", "t_mana"];
        let cards = [dig(says), swamp(), mana()];
        let mut t = Table::new(&cards, &[&first, &hand, &hand]);
        t.main(1);
        t.play(ME, "t_dig", vec![]);
        land(&mut t, ME, "t_swamp");
        let it = t.on_table(ME, "t_dig").unwrap();
        // The third player has a land, the second one doesn't.
        t.main(3);
        land(&mut t, THIRD, "t_swamp");
        t.mana(THIRD);
        assert_eq!(t.offered(THIRD, it).len(), usize::from(others), "{says}");
        if others {
            let had = [ME, THEM, THIRD].map(|p| t.hand(p));
            t.activate(THIRD, it, &[]);
            t.finish();
            assert_eq!(
                [ME, THEM, THIRD].map(|p| t.hand(p)),
                [had[0], had[1], had[2] + 1]
            );
            assert_eq!((t.count(ME, "t_swamp"), t.count(THIRD, "t_swamp")), (1, 0));
            assert_eq!(t.offered(THIRD, it), vec![], "no land left");
        }
        up_to(&mut t, THEM);
        assert_eq!(t.offered(THEM, it), vec![], "no land and no mana");
        t.main(4);
        t.mana(ME);
        assert_eq!(t.offered(ME, it).len(), 1, "its controller always may");
    }
}

/// "Skip your next turn" is about who activated it.
#[test]
fn it_happens_to_who_activated_it() {
    let text = "{0}: Destroy this enchantment. You skip your next turn. Any player may activate this \
                ability.";
    let it = free("t_it", "Test It", "Enchantment", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    up_to(&mut t, THEM);
    t.activate(THEM, it, &[]);
    t.finish();
    assert_eq!(t.count(ME, "t_it"), 0);
    t.main(2);
    assert_eq!(t.drv.session.state().active_player(), ME);
}

/// "Only your opponents may activate this ability and only as a sorcery": in their own main phase.
#[test]
fn only_an_opponent_may_activate_it() {
    let text = "{1}: You gain 3 life. Only your opponents may activate this ability and only as a \
                sorcery.";
    let it = free("t_it", "Test It", "Enchantment", text);
    let mut t = Table::new(&[it, mana()], &[&["t_it", "t_mana"], &["t_mana"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.mana(ME);
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.offered(ME, it), vec![], "not its controller");
    t.main(2);
    t.mana(THEM);
    t.activate(THEM, it, &[]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (20, 23));
}

/// CR 602.5b: once each turn is once for the permanent, whoever does it.
#[test]
fn once_each_turn_is_for_everybody() {
    let text =
        "{0}: You gain 1 life. Activate only once each turn. Any player may activate this ability.";
    let it = free("t_it", "Test It", "Enchantment", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, it, &[]);
    t.finish();
    up_to(&mut t, THEM);
    assert_eq!(t.offered(THEM, it), vec![]);
    t.main(2);
    assert_eq!(t.offered(THEM, it).len(), 1);
}

/// What it costs less for is counted for who activates it, too (CR 109.5).
#[test]
fn the_discount_is_for_who_activates_it() {
    let text = "{2}: You gain 1 life. This ability costs {1} less to activate for each creature card \
                in your graveyard. Any player may activate this ability.";
    let it = free("t_it", "Test It", "Enchantment", text);
    let mine = ["t_it", "t_mana", "t_bear", "t_kill"];
    let cards = [it, mana(), bear(), kill()];
    let mut t = Table::new(&cards, &[&mine, &["t_mana"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let at = object(t.on_table(ME, "t_bear").unwrap());
    t.play(ME, "t_kill", vec![at]);
    let it = t.on_table(ME, "t_it").unwrap();
    for (who, turn, left) in [(ME, 1, 4), (THEM, 2, 3)] {
        t.main(turn);
        t.mana(who);
        t.activate(who, it, &[]);
        t.drv.step(who, Action::PayFromPool).unwrap();
        assert_eq!(floating(&t, who), left);
        t.finish();
    }
}

/// Also when it has the ability from something else: a copy, or a creature with the abilities of others.
#[test]
fn a_copied_or_given_ability_too() {
    let any = "{0}: You gain 1 life. Any player may activate this ability.";
    let it = creature("t_it", "Test It", "2", any);
    let copy = creature(
        "t_copy",
        "Test Copy",
        "0",
        "You may have this creature enter as a copy of any creature on the battlefield.",
    );
    let ooze = creature(
        "t_ooze",
        "Test Ooze",
        "2",
        "This creature has all activated abilities of creatures you control that don't have the \
         same name as this creature.",
    );
    let hand = ["t_it", "t_copy", "t_ooze"];
    let mut t = Table::new(&[it, copy, ooze, bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_ooze", vec![]);
    let (it, ooze) = (t.on_table(ME, "t_it"), t.on_table(ME, "t_ooze"));
    let (it, ooze) = (it.unwrap(), ooze.unwrap());
    t.play(ME, "t_copy", vec![]);
    t.say(ChoiceAnswer::PickObject { id: it });
    let copy = t.on_table(ME, "t_copy").unwrap();
    up_to(&mut t, THEM);
    assert_eq!(t.offered(THEM, copy).len(), 1, "copied");
    assert_eq!(t.offered(THEM, ooze).len(), 2, "given by both");
}

fn costing(id: &str, name: &str, cost: &str, color: &str) -> RawCardInput {
    let mut c = card(id, name, cost, "Sorcery", "You gain 1 life.");
    c.colors = color.chars().map(String::from).collect();
    c
}

fn shoal() -> RawCardInput {
    let text = "You may exile a black card with mana value X from your hand rather than pay this \
                spell's mana cost.\nYou gain X life.";
    card(
        "t_shoal",
        "Test Shoal",
        "{X}{B}{B}",
        "Instant — Arcane",
        text,
    )
}

/// The numbers that can be said now.
fn numbers(t: &Table) -> Vec<i32> {
    let who = t.drv.session.current_actor().unwrap();
    let legal = t.drv.session.legal_actions(who).into_iter();
    let number = |a| match a {
        Action::Answer {
            answer: ChoiceAnswer::PickNumber { value },
            ..
        } => Some(value),
        _ => None,
    };
    legal.filter_map(number).collect()
}

/// A card with mana value 7 that only the other player has. It's no help.
fn seven() -> RawCardInput {
    costing("t_seven", "Test Seven", "{6}{B}", "B")
}

/// CR 601.2b: X is chosen first, and then a card with exactly that mana value goes.
#[test]
fn exile_a_card_with_mana_value_x() {
    let cards = [
        shoal(),
        costing("t_one", "Test One", "{B}", "B"),
        costing("t_five", "Test Five", "{4}{B}", "B"),
        costing("t_red", "Test Red", "{3}", ""),
        seven(),
    ];
    let hand = ["t_shoal", "t_one", "t_five", "t_red"];
    let mut t = Table::new(&cards, &[&hand, &["t_seven"]]);
    t.main(1);
    let (it, five) = (t.in_hand(ME, "t_shoal"), t.def("t_five"));
    let had = t.hand(ME);
    let offered = t.offered(ME, it);
    assert_eq!(offered.len(), 1, "without any mana");
    t.drv.step(ME, offered[0].clone()).unwrap();
    // Another one of it in the hand has 2 (CR 107.3g).
    assert!([vec![1, 5], vec![1, 2, 5]].contains(&numbers(&t)));
    t.say(ChoiceAnswer::PickNumber { value: 5 });
    t.pick();
    t.settle();
    assert_eq!((t.life(ME), t.hand(ME)), (25, had - 2));
    let state = t.drv.session.state();
    let exile = &state.player(ME).unwrap().exile;
    assert_eq!(exile.len(), 1);
    assert_eq!(state.object(exile[0]).unwrap().card_def, five);
}

/// It can't be exiled for itself, and it needs one.
#[test]
fn no_card_with_mana_value_x() {
    let mut t = Table::new(&[shoal(), seven()], &[&["t_shoal"], &["t_seven"]]);
    t.main(1);
    assert_eq!(t.hand(ME), 1);
    let it = t.in_hand(ME, "t_shoal");
    assert_eq!(t.offered(ME, it), vec![]);
}

/// With mana, both ways to cast it are there, and each has its own X.
#[test]
fn x_is_mana_or_a_card() {
    let one = costing("t_one", "Test One", "{B}", "B");
    let hand = ["t_shoal", "t_mana", "t_one"];
    let mut t = Table::new(&[shoal(), one, mana()], &[&hand, &["t_mana"]]);
    t.main(1);
    t.mana(ME);
    let it = t.in_hand(ME, "t_shoal");
    let offered = t.offered(ME, it);
    assert_eq!(offered.len(), 2);
    t.drv.step(ME, offered[0].clone()).unwrap();
    assert_eq!(numbers(&t), [0, 1, 2, 3]);
}

/// CR 202.3d: a split card has the mana value of both halves together.
#[test]
fn a_split_card_for_x() {
    let half = |name: &str, cost: &str| magic_compiler::RawFaceInput {
        name: name.into(),
        mana_cost: cost.into(),
        type_line: "Sorcery".into(),
        oracle_text: "You gain 1 life.".into(),
        colors: vec!["B".into()],
        ..Default::default()
    };
    let mut split = costing("t_split", "Test Far // Test Away", "{1}{B} // {2}{B}", "B");
    split.layout = Some("split".into());
    split.oracle_text = String::new();
    split.type_line = "Sorcery // Sorcery".into();
    split.faces = vec![half("Test Far", "{1}{B}"), half("Test Away", "{2}{B}")];
    let cards = [shoal(), split, seven()];
    let mut t = Table::new(&cards, &[&["t_shoal", "t_split"], &["t_seven"]]);
    t.main(1);
    let it = t.in_hand(ME, "t_shoal");
    let offered = t.offered(ME, it);
    t.drv.step(ME, offered[0].clone()).unwrap();
    let said = numbers(&t);
    assert!(said.contains(&5) && !said.contains(&3), "{said:?}");
}

/// The same for what an ability takes.
#[test]
fn sacrifice_or_discard_one_with_mana_value_x() {
    let text = "Sacrifice an artifact with mana value X: You gain X life.\n\
                Discard a card with mana value X: You gain X life.";
    let it = free("t_it", "Test It", "Enchantment", text);
    let rock = card("t_rock", "Test Rock", "{3}", "Artifact", "");
    let five = costing("t_five", "Test Five", "{4}{B}", "B");
    let hand = ["t_it", "t_rock", "t_mana", "t_five"];
    let cards = [it, rock, five, mana(), seven()];
    let mut t = Table::new(&cards, &[&hand, &["t_seven"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.offered(ME, it).len(), 1, "no artifact yet");
    t.mana(ME);
    t.cast(ME, "t_rock", vec![]);
    t.settle();
    let offered = t.offered(ME, it);
    assert_eq!(offered.len(), 2);
    t.drv.step(ME, offered[0].clone()).unwrap();
    // The mana artifact for 0, the other for 3.
    assert_eq!(numbers(&t), [0, 3]);
    t.say(ChoiceAnswer::PickNumber { value: 3 });
    t.finish();
    assert_eq!((t.life(ME), t.count(ME, "t_rock")), (23, 0));
    let had = t.hand(ME);
    let offered = t.offered(ME, it);
    t.drv.step(ME, offered[1].clone()).unwrap();
    let said = numbers(&t);
    assert!(said.contains(&5) && !said.contains(&7), "{said:?}");
    t.say(ChoiceAnswer::PickNumber { value: 5 });
    t.pick();
    t.finish();
    assert_eq!((t.life(ME), t.hand(ME)), (28, had - 1));
}

fn harmonize(cost: &str) -> RawCardInput {
    let text = format!("You gain 1 life.\nHarmonize {cost}");
    free("t_song", "Test Song", "Sorcery", &text)
}

/// Its harmonize spell is in the graveyard, and these are on the table.
fn to_harmonize(cost: &str, there: &[RawCardInput]) -> (Table, ObjectId) {
    let mut cards = vec![harmonize(cost), mana(), bear()];
    cards.extend(there.iter().filter(|c| c.oracle_id != "t_bear").cloned());
    let mut hand = vec!["t_song", "t_mana"];
    hand.extend(there.iter().map(|c| c.oracle_id.as_str()));
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_song", vec![]);
    for c in there {
        t.play(ME, &c.oracle_id, vec![]);
    }
    let song = t.in_graveyard(ME, "t_song").unwrap();
    (t, song)
}

/// What can be tapped for it, and how many it takes at least.
fn may_tap(t: &Table) -> (Vec<ObjectId>, u16) {
    match t.drv.decision() {
        DecisionState::Prompt {
            request:
                ChoiceRequest::ChooseObjects {
                    candidates,
                    min,
                    max: 1,
                    ..
                },
        } => (candidates, min),
        other => panic!("expected which one to tap, got {other:?}"),
    }
}

/// CR 702.180a: a creature that just came can be tapped for it, and it's cheaper by its power.
#[test]
fn harmonize_taps_a_creature() {
    let (mut t, song) = to_harmonize("{5}{B}{B}", &[bear()]);
    t.mana(ME);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let offered = t.offered(ME, song);
    assert_eq!(offered.len(), 1, "with five mana and the bear");
    t.drv.step(ME, offered[0].clone()).unwrap();
    assert_eq!(may_tap(&t), (vec![bear], 1), "it can't be paid without");
    t.say(ChoiceAnswer::PickObject { id: bear });
    assert!(t.tapped(bear));
    t.drv.step(ME, Action::PayFromPool).unwrap();
    assert_eq!(floating(&t, ME), 0);
    t.settle();
    assert_eq!(t.life(ME), 22);
    assert_eq!(t.in_graveyard(ME, "t_song"), None, "it's exiled");
}

/// Only as many as it takes to be paid, and only an untapped one of their own.
#[test]
fn harmonize_isnt_free() {
    let tap = free("t_tap", "Test Tap", "Sorcery", "Tap target creature.");
    let (mut t, song) = to_harmonize("{6}{B}{B}", &[bear()]);
    t.mana(ME);
    assert_eq!(t.offered(ME, song), vec![], "one short");
    let cards = [harmonize("{5}{B}{B}"), mana(), bear(), tap];
    let hand = ["t_song", "t_mana", "t_bear", "t_tap"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_song", vec![]);
    let song = t.in_graveyard(ME, "t_song").unwrap();
    t.mana(ME);
    assert_eq!(t.offered(ME, song), vec![], "theirs doesn't help");
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(t.offered(ME, song).len(), 1);
    t.play(ME, "t_tap", vec![object(bear)]);
    assert_eq!(t.offered(ME, song), vec![], "it's tapped");
}

/// "Up to one": none is fine too, when there's enough mana. Taken back, the creature is untapped.
#[test]
fn harmonize_without_a_creature() {
    let (mut t, song) = to_harmonize("{2}{B}{B}", &[bear()]);
    t.mana(ME);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let begin = t.offered(ME, song)[0].clone();
    t.drv.step(ME, begin).unwrap();
    assert_eq!(may_tap(&t), (vec![bear], 0));
    t.say(ChoiceAnswer::PickObject { id: bear });
    assert!(t.tapped(bear));
    t.drv.step(ME, Action::CancelCast).unwrap();
    assert!(!t.tapped(bear));
    let song = t.in_graveyard(ME, "t_song").unwrap();
    let again = t.offered(ME, song)[0].clone();
    t.drv.step(ME, again).unwrap();
    t.say(ChoiceAnswer::DonePicking);
    t.drv.step(ME, Action::PayFromPool).unwrap();
    assert_eq!((floating(&t, ME), t.tapped(bear)), (1, false));
}

/// One creature can't be tapped for mana and for this.
#[test]
fn harmonize_with_a_creature_that_makes_mana() {
    let elf = creature("t_elf", "Test Elf", "1", "{T}: Add {B}{B}{B}.");
    let to_cast = |cost: &str| {
        let (mut t, _) = to_harmonize(cost, std::slice::from_ref(&elf));
        // It has to have been there since the turn began to make mana.
        t.main(3);
        let song = t.in_graveyard(ME, "t_song").unwrap();
        let ways = t.offered(ME, song);
        (t, ways)
    };
    assert_eq!(to_cast("{2}{B}{B}").1, vec![], "three mana, or {{1}} less");
    let (mut t, ways) = to_cast("{1}{B}{B}");
    t.drv.step(ME, ways[0].clone()).unwrap();
    assert!(
        !matches!(t.drv.decision(), DecisionState::Prompt { .. }),
        "tapped for this, there's no mana: nothing to ask"
    );
    t.drv.step(ME, Action::AutoPayMana).unwrap();
    t.settle();
    assert_eq!(t.life(ME), 22);
}

/// The creature pays for X too.
#[test]
fn harmonize_with_x() {
    let (mut t, _) = to_harmonize("{X}{B}{B}", &[bear()]);
    t.mana(ME);
    let bear = t.on_table(ME, "t_bear").unwrap();
    for (x, min) in [(3, 0), (5, 1)] {
        let song = t.in_graveyard(ME, "t_song").unwrap();
        let begin = t.offered(ME, song)[0].clone();
        t.drv.step(ME, begin).unwrap();
        assert_eq!(numbers(&t), [0, 1, 2, 3, 4, 5]);
        t.say(ChoiceAnswer::PickNumber { value: x });
        assert_eq!(may_tap(&t), (vec![bear], min));
        t.say(ChoiceAnswer::PickObject { id: bear });
        t.drv.step(ME, Action::CancelCast).unwrap();
    }
}

/// Paying for a land's own ability doesn't tap that land, when another one can.
#[test]
fn a_land_that_wakes_up_isnt_tapped_for_it() {
    let text = "{T}: Add {C}.\n{1}: This land becomes a 1/1 creature until end of turn. It's still a land.";
    let wakes = card("t_wakes", "Test Wakes", "", "Land", text);
    let other = card("t_other", "Test Other", "", "Land", "{T}: Add {C}.");
    let hand = ["t_wakes", "t_other"];
    let mut t = Table::new(&[wakes, other], &[&hand, &["t_other"]]);
    for (turn, id) in [(1, "t_wakes"), (3, "t_other")] {
        t.main(turn);
        land(&mut t, ME, id);
    }
    let it = t.on_table(ME, "t_wakes").unwrap();
    t.activate(ME, it, &[]);
    if !matches!(t.drv.decision(), DecisionState::Priority) {
        t.drv.step(ME, Action::AutoPayMana).unwrap();
    }
    t.settle();
    assert_eq!(t.size(it), (1, 1));
    assert!(!t.tapped(it));
}

/// "Exile the top card of your graveyard": the last one that was put there, and nobody has to choose.
#[test]
fn the_top_card_of_a_graveyard() {
    let it = card(
        "t_it",
        "Test It",
        "{0}",
        "Artifact",
        "Exile the top card of your graveyard: You gain 1 life.",
    );
    let junk = |id: &str, name: &str| card(id, name, "{0}", "Instant", "You gain 0 life.");
    let mut t = Table::new(
        &[it, junk("t_a", "Test A"), junk("t_b", "Test B")],
        &[&["t_it", "t_a", "t_b"], &["t_a"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_a", vec![]);
    t.play(ME, "t_b", vec![]);
    let life = t.life(ME);
    let it = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(t.life(ME), life + 1);
    assert!(t.in_graveyard(ME, "t_b").is_none() && t.in_graveyard(ME, "t_a").is_some());
}

/// "You may sacrifice any number of creatures. This spell costs {2} less to cast for each creature
/// sacrificed this way": how many is said first, and it's offered when only that makes it affordable.
#[test]
fn cheaper_for_each_one_given_up() {
    let text = "As an additional cost to cast this spell, you may {this way}. This spell costs {2} less to cast for each {one} this way.\nDraw two cards.";
    for (this_way, one) in [
        ("sacrifice any number of creatures", "creature sacrificed"),
        (
            "exile any number of creature cards from your hand",
            "card exiled",
        ),
    ] {
        // Three make it free. With five mana it's as many as one likes.
        let kinds = ["Sorcery", "Creature — Ape"].map(|kind| {
            [(false, 3, 3), (true, 0, 1), (true, 0, 0)]
                .map(|(mana, least, pay)| (kind, mana, least, pay))
        });
        for (kind, with_mana, least, pay) in kinds.into_iter().flatten() {
            let text = text.replace("{this way}", this_way).replace("{one}", one);
            let spell = kind == "Sorcery";
            let text = match spell {
                true => text,
                false => text.replace(
                    "Draw two cards.",
                    "When this creature enters, draw two cards.",
                ),
            };
            let big = RawCardInput {
                power: Some("7".into()),
                toughness: Some("6".into()),
                ..card("t_big", "Test Big", "{5}", kind, &text)
            };
            let bears = ["t_big", "t_bear", "t_bear", "t_bear", "t_mana"];
            let mut t = Table::new(&[big, bear(), mana()], &[&bears, &["t_bear"]]);
            t.main(1);
            let on_table = one == "creature sacrificed";
            let big = t.in_hand(ME, "t_big");
            if on_table {
                for left in 0..3 {
                    assert!(t.offered(ME, big).is_empty(), "{left} aren't enough");
                    t.play(ME, "t_bear", vec![]);
                }
            }
            if with_mana {
                t.mana(ME);
            }
            let hand = t.hand(ME);
            let begin = t.offered(ME, big).remove(0);
            t.drv.step(ME, begin).unwrap();
            let DecisionState::Prompt { request } = t.drv.session.state().decision() else {
                panic!("nothing asked");
            };
            let ChoiceRequest::ChooseNumber { min, max, .. } = request else {
                panic!("{request:?}");
            };
            assert!(*min == least && *max >= 3, "{min} to {max}");
            t.say(ChoiceAnswer::PickNumber { value: pay });
            if with_mana {
                t.drv.step(ME, Action::PayFromPool).unwrap();
            }
            while matches!(
                t.drv.session.state().decision(),
                DecisionState::Prompt { .. }
            ) {
                t.pick();
            }
            t.settle();
            let paid = 2 * pay.min(3) as u32;
            if with_mana {
                assert_eq!(floating(&t, ME), paid, "{this_way}");
            }
            let pay = pay as usize;
            let given_up = if on_table { 0 } else { pay };
            assert_eq!(t.hand(ME), hand - 1 - given_up + 2);
            assert_eq!(t.count(ME, "t_bear"), if on_table { 3 - pay } else { 0 });
        }
    }
}

/// The same with {X}: how many is said before how much X is, and pays for some of it.
#[test]
fn x_is_paid_for_by_what_is_given_up() {
    let text = "As an additional cost to cast this spell, you may exile any number of creature cards from your hand. This spell costs {2} less to cast for each card exiled this way.\nYou gain X life.";
    let it = card("t_it", "Test It", "{X}{3}", "Instant", text);
    for (with_mana, give, most) in [(false, 2, 1), (true, 0, 2), (true, 2, 6)] {
        let hand = ["t_it", "t_bear", "t_bear", "t_mana"];
        let mut t = Table::new(&[it.clone(), bear(), mana()], &[&hand, &["t_bear"]]);
        t.main(1);
        if with_mana {
            t.mana(ME);
        }
        let it = t.in_hand(ME, "t_it");
        let begin = t.offered(ME, it).remove(0);
        t.drv.step(ME, begin).unwrap();
        t.say(ChoiceAnswer::PickNumber { value: give });
        let DecisionState::Prompt {
            request: ChoiceRequest::ChooseNumber { max, .. },
        } = t.drv.session.state().decision()
        else {
            panic!("X isn't asked for");
        };
        assert_eq!(*max, most, "{give} given up");
        t.say(ChoiceAnswer::PickNumber { value: most });
        if with_mana {
            t.drv.step(ME, Action::PayFromPool).unwrap();
        }
        while matches!(
            t.drv.session.state().decision(),
            DecisionState::Prompt { .. }
        ) {
            t.pick();
        }
        t.settle();
        assert_eq!(t.life(ME), 20 + most);
    }
}
