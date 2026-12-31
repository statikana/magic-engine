//! What a keyword action does that a card only names: earthbend, airbend, blight, endure, learn.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, ObjectId};
use magic_ir::CardTypeMask;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

/// A land of its own, so that it isn't mistaken for the deck's.
fn land() -> RawCardInput {
    card("t_land", "Test Land", "", "Land", "{T}: Add {G}.")
}

fn yes(value: bool) -> ChoiceAnswer {
    ChoiceAnswer::YesNo { value }
}

fn begin(t: &mut Table, it: ObjectId) {
    let action = t.offered(ME, it)[0].clone();
    t.drv.step(ME, action).unwrap();
    t.finish();
}

fn with_a_land(spells: &[RawCardInput], hand: &[&str]) -> (Table, ObjectId) {
    let mut cards = vec![bear(), land()];
    cards.extend_from_slice(spells);
    let mut t = Table::new(&cards, &[hand, &["t_bear"]]);
    t.main(1);
    let object = t.in_hand(ME, "t_land");
    let mut all = t.drv.session.legal_actions(ME);
    all.retain(|a| matches!(a, Action::PlayLand { object: o, .. } if *o == object));
    t.drv.step(ME, all[0].clone()).unwrap();
    let land = t.on_table(ME, "t_land").unwrap();
    (t, land)
}

/// CR 701.66a.
#[test]
fn an_earthbent_land_comes_back_tapped() {
    for away in ["Destroy target creature.", "Exile target creature."] {
        let bend = free("t_bend", "Sorcery", "Earthbend 2.");
        let away = free("t_away", "Sorcery", away);
        let hand = ["t_land", "t_bend", "t_away"];
        let (mut t, land) = with_a_land(&[bend, away], &hand);
        t.play(ME, "t_bend", vec![object(land)]);
        assert_eq!(t.size(land), (2, 2));
        assert!(!t.tapped(land));
        t.play(ME, "t_away", vec![object(land)]);
        t.finish();
        let back = t.on_table(ME, "t_land").expect("it's back");
        assert_ne!(back, land);
        assert!(t.tapped(back));
        // Only a land again.
        let board = t.drv.session.state().evaluate_board();
        let is = board.get(back).unwrap();
        assert!(is.types == CardTypeMask::LAND);
    }
}

/// In a hand it's neither dead nor exiled.
#[test]
fn an_earthbent_land_that_goes_elsewhere_stays_there() {
    let bend = free("t_bend", "Sorcery", "Earthbend 2.");
    let bounce = free(
        "t_away",
        "Sorcery",
        "Return target creature to its owner's hand.",
    );
    let hand = ["t_land", "t_bend", "t_away"];
    let (mut t, land) = with_a_land(&[bend, bounce], &hand);
    t.play(ME, "t_bend", vec![object(land)]);
    t.play(ME, "t_away", vec![object(land)]);
    t.finish();
    t.in_hand(ME, "t_land");
}

/// CR 701.65a: its owner may cast it for {2}, whatever it costs, and also on a later turn.
#[test]
fn what_is_airbent_can_be_cast_for_two() {
    let bend = free("t_bend", "Sorcery", "Airbend target creature.");
    let mut big = free("t_big", "Creature — Beast", "");
    big.mana_cost = "{7}{U}{U}".into();
    let put = free(
        "t_put",
        "Sorcery",
        "Put a creature card from your hand onto the battlefield.",
    );
    let mut t = Table::new(
        &[bear(), big, put, bend, mana()],
        &[&["t_big", "t_put", "t_bend", "t_mana"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_put", vec![]);
    t.finish();
    let it = t.on_table(ME, "t_big").unwrap();
    t.play(ME, "t_bend", vec![object(it)]);
    let exile = &t.drv.session.state().player(ME).unwrap().exile;
    let gone = exile[0];
    assert!(t.offered(ME, gone).is_empty(), "nothing to pay with");
    t.main(3);
    t.mana(ME);
    begin(&mut t, gone);
    assert_eq!(t.count(ME, "t_big"), 1);
    let left = &t.drv.session.state().player(ME).unwrap().mana_pool;
    assert_eq!(left.iter().sum::<u32>(), 3);
}

/// CR 701.65a: a spell is exiled from the stack.
#[test]
fn a_spell_is_airbent() {
    let bend = free("t_bend", "Instant", "Airbend target creature or spell.");
    let gain = free("t_gain", "Sorcery", "You gain 3 life.");
    let mut t = Table::new(&[bear(), bend, gain], &[&["t_gain", "t_bend"], &["t_bear"]]);
    t.main(1);
    t.cast(ME, "t_gain", vec![]);
    let spell = t.drv.session.state().stack()[0];
    let def = t.def("t_bend");
    t.drv.cast_from_hand(ME, def, vec![object(spell)]).unwrap();
    t.settle();
    assert_eq!(t.life(ME), 20);
    let state = t.drv.session.state();
    let exile = state.player(ME).unwrap().exile.iter();
    assert_eq!(exile.count(), 1);
}

/// CR 701.63a.
#[test]
fn it_endures_or_leaves_a_spirit() {
    for (counters, size, spirits) in [(true, (5, 5), 0), (false, (3, 3), 1)] {
        let it = free(
            "t_it",
            "Creature — Bear",
            "When this creature enters, it endures 2.",
        );
        let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.say(yes(counters));
        t.finish();
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!((t.size(it), t.tokens(ME)), (size, spirits));
    }
}

/// CR 701.63a: gone, it can't have the counters.
#[test]
fn what_is_gone_leaves_a_spirit() {
    let it = free(
        "t_it",
        "Creature — Bear",
        "When this creature dies, it endures 2.",
    );
    let mut t = Table::new(&[bear(), it, kill()], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    assert_eq!(t.tokens(ME), 1);
}

/// CR 701.68b: without a creature nobody can choose to.
#[test]
fn blighting_takes_a_creature() {
    let it = free(
        "t_it",
        "Sorcery",
        "You may blight 1. If you do, you gain 3 life.",
    );
    let mut t = Table::new(&[bear(), it.clone()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 20);

    let mut t = Table::new(&[bear(), it], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let before = t.size(bear);
    t.play(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 23);
    assert_eq!(t.size(bear), (before.0 - 1, before.1 - 1));
}

#[test]
fn each_opponent_blights_one_of_their_own() {
    let it = free("t_it", "Sorcery", "Each opponent blights 1.");
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    let before = t.size(bear);
    t.main(3);
    t.play(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.size(bear), (before.0 - 1, before.1 - 1));
}

/// CR 701.48a, with nothing outside the game.
#[test]
fn learning_is_a_discard_and_a_draw() {
    for (does, graveyard) in [(true, 2), (false, 1)] {
        let it = free("t_it", "Sorcery", "Learn.");
        let mut t = Table::new(&[bear(), it], &[&["t_it", "t_bear"], &["t_bear"]]);
        t.main(1);
        let before = t.hand(ME);
        t.play(ME, "t_it", vec![]);
        t.say(yes(does));
        t.finish();
        assert_eq!(t.hand(ME), before - 1);
        let state = t.drv.session.state();
        assert_eq!(state.player(ME).unwrap().graveyard.len(), graveyard);
    }
}

/// "Spell or creature": any spell, and of what's on the battlefield only a creature.
#[test]
fn a_spell_or_a_creature() {
    for text in [
        "Return target spell or creature to its owner's hand.",
        "Return target spell or creature an opponent controls to its owner's hand.",
    ] {
        let back = free("t_back", "Instant", text);
        let gain = free("t_gain", "Sorcery", "You gain 3 life.");
        let rock = free("t_rock", "Artifact", "");
        let theirs = ["t_gain", "t_bear", "t_rock"];
        let mut t = Table::new(
            &[bear(), back, gain, rock],
            &[&["t_back", "t_back", "t_gain"], &theirs],
        );
        t.main(1);
        let anyones = !text.contains("opponent");
        t.cast(ME, "t_gain", vec![]);
        let spell = t.drv.session.state().stack()[0];
        let def = t.def("t_back");
        let hit = t.drv.cast_from_hand(ME, def, vec![object(spell)]);
        assert_eq!(hit.is_ok(), anyones, "{text}");
        if anyones {
            t.settle();
            assert_eq!(t.life(ME), 20);
            t.in_hand(ME, "t_gain");
            continue;
        }
        t.settle();
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        t.play(THEM, "t_rock", vec![]);
        t.cast(THEM, "t_gain", vec![]);
        let spell = t.drv.session.state().stack()[0];
        t.drv.pass_priority();
        t.cast(ME, "t_back", vec![object(spell)]);
        t.settle();
        t.in_hand(THEM, "t_gain");
    }
}
