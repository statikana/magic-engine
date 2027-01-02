//! "You may play one of those cards this turn", "you may cast a creature spell from your graveyard this
//! turn": what may be played for a while, how many of them, and until when (CR 601.3, 611.2a).

#[path = "table/mod.rs"]
mod table;

use magic_engine::{ObjectId, PlayerId};
use magic_ir::CardDefId;
use table::*;

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn big() -> magic_compiler::RawCardInput {
    let mut c = creature("t_big", "Test Big Bear", "4", "");
    c.mana_cost = "{3}".into();
    c
}

fn exiled(t: &Table, who: PlayerId) -> Vec<ObjectId> {
    let state = t.drv.session.state();
    state.player(who).unwrap().exile.iter().copied().collect()
}

fn def_of(t: &Table, id: ObjectId) -> CardDefId {
    t.drv.session.state().object(id).unwrap().card_def
}

/// How many of these I could play now.
fn playable(t: &Table, ids: &[ObjectId]) -> usize {
    ids.iter()
        .filter(|id| !t.offered(ME, **id).is_empty())
        .count()
}

fn play_it(t: &mut Table, id: ObjectId) {
    let action = t.offered(ME, id).remove(0);
    t.drv.step(ME, action).unwrap();
    t.finish();
}

fn dead_bears(t: &Table) -> Vec<ObjectId> {
    let bear = t.def("t_bear");
    let all = t.drv.session.state().player(ME).unwrap().graveyard.clone();
    all.into_iter()
        .filter(|id| def_of(t, *id) == bear)
        .collect()
}

/// My graveyard has two bears, and it's my main phase in turn 1.
fn two_dead_bears(text: &str) -> Table {
    let cards = [bear(), kill(), spell(text)];
    let mine = ["t_bear", "t_bear", "t_kill", "t_kill", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for _ in 0..2 {
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_kill", vec![object(bear)]);
    }
    t
}

#[test]
fn a_creature_spell_from_the_graveyard_is_only_one() {
    let mut t = two_dead_bears("You may cast a creature spell from your graveyard this turn.");
    let dead = dead_bears(&t);
    assert_eq!(playable(&t, &dead), 0, "not without the spell");
    t.play(ME, "t_spell", vec![]);
    assert_eq!(playable(&t, &dead), 2);
    play_it(&mut t, dead[0]);
    assert!(t.on_table(ME, "t_bear").is_some());
    let left = t.in_graveyard(ME, "t_bear").unwrap();
    assert_eq!(playable(&t, &[left]), 0, "that was the one");
}

#[test]
fn creature_spells_from_the_graveyard_are_all_of_them() {
    let mut t =
        two_dead_bears("Until end of turn, you may cast creature spells from your graveyard.");
    let dead = dead_bears(&t);
    t.play(ME, "t_spell", vec![]);
    play_it(&mut t, dead[0]);
    let left = t.in_graveyard(ME, "t_bear").unwrap();
    assert_eq!(playable(&t, &[left]), 1);
}

#[test]
fn the_one_from_the_graveyard_is_for_this_turn() {
    let mut t = two_dead_bears("You may cast a creature spell from your graveyard this turn.");
    t.play(ME, "t_spell", vec![]);
    let dead = dead_bears(&t);
    t.main(3);
    assert_eq!(playable(&t, &dead), 0);
}

/// Nobody has anything in the library but what the table fills it with, so the cards come from the hand.
fn with_exiled(text: &str) -> Table {
    let all = format!("Exile all cards from your hand. {text}");
    let cards = [bear(), big(), mana(), spell(&all)];
    let mine = ["t_bear", "t_bear", "t_mana", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    t
}

fn bears(t: &Table) -> Vec<ObjectId> {
    let bear = t.def("t_bear");
    let all = exiled(t, ME);
    all.into_iter()
        .filter(|id| def_of(t, *id) == bear)
        .collect()
}

#[test]
fn one_of_those_cards_is_only_one() {
    for (text, only_one) in [
        ("You may play those cards this turn.", false),
        ("Until end of turn, you may play one of those cards.", true),
        (
            "You may cast a creature spell from among them this turn.",
            true,
        ),
        (
            "You may cast creature spells from among those cards this turn.",
            false,
        ),
    ] {
        let mut t = with_exiled(text);
        let there = bears(&t);
        // Each is in the deck more than once.
        let all = there.len();
        assert!(all > 2);
        assert_eq!(playable(&t, &there), all, "{text}");
        play_it(&mut t, there[0]);
        let left = if only_one { 0 } else { all - 1 };
        assert_eq!(playable(&t, &there[1..]), left, "{text}");
    }
}

#[test]
fn only_what_it_names_and_only_so_long() {
    let mut t = with_exiled("You may cast an artifact spell from among them this turn.");
    assert_eq!(playable(&t, &bears(&t)), 0, "a bear is no artifact");
    let all = exiled(&t, ME);
    assert!(playable(&t, &all) >= 1, "Test Mana is one");
    t.main(3);
    assert_eq!(playable(&t, &all), 0);

    let mut long =
        with_exiled("Until the end of your next turn, you may play cards exiled this way.");
    let there = bears(&long);
    long.main(3);
    assert_eq!(playable(&long, &there), there.len(), "my next turn");
    long.main(5);
    assert_eq!(playable(&long, &there), 0);
}

#[test]
fn for_life_instead_of_mana() {
    let all = "Exile all cards from your hand. You may play those cards this turn. If you cast a spell \
               this way, pay life equal to its mana value rather than pay its mana cost.";
    let cards = [big(), spell(all)];
    let mut t = Table::new(&cards, &[&["t_big", "t_spell"], &["t_big"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let big = t.def("t_big");
    let there = exiled(&t, ME).into_iter().find(|id| def_of(&t, *id) == big);
    let life = t.life(ME);
    play_it(&mut t, there.expect("exiled"));
    assert!(t.on_table(ME, "t_big").is_some(), "without any mana");
    assert_eq!(t.life(ME), life - 3);
}

/// Of everybody's, only one.
#[test]
fn one_of_each_players_cards() {
    let text = "Exile the top card of each player's library. Until end of turn, you may play one of \
                those cards.";
    let cards = [bear(), spell(text)];
    let mut t = Table::new(&cards, &[&["t_bear", "t_spell"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let there = [exiled(&t, ME), exiled(&t, THEM)].concat();
    assert_eq!(there.len(), 2);
    let before = playable(&t, &there);
    assert_eq!(before, 2, "theirs too");
    play_it(&mut t, there[1]);
    assert_eq!(playable(&t, &there[..1]), 0);
}
