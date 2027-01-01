//! "For as long as it has a flood counter on it."
#![allow(clippy::pedantic)]

#[path = "table/mod.rs"]
mod table;

use magic_engine::action::{Action, TargetRef};
use table::*;

/// What takes the counters off again.
fn cards(text: &str) -> Vec<magic_compiler::RawCardInput> {
    vec![
        card("t_mark", "Test Mark", "{0}", "Sorcery", text),
        card(
            "t_clean",
            "Test Clean",
            "{0}",
            "Sorcery",
            "Remove a flood counter from target permanent.",
        ),
        bear(),
        kill(),
        mana(),
    ]
}

fn on(id: magic_engine::ObjectId) -> Vec<TargetRef> {
    vec![TargetRef::Object { id }]
}

fn taps(t: &Table, of: magic_engine::ObjectId) -> usize {
    t.offered(ME, of).len()
}

fn land(t: &mut Table, id: &str) {
    let object = t.in_hand(ME, id);
    let all = t.drv.session.legal_actions(ME);
    let play = all
        .into_iter()
        .find(|a| matches!(a, Action::PlayLand { object: o, .. } if *o == object));
    t.drv.step(ME, play.expect("a land drop")).unwrap();
    t.finish();
}

#[test]
fn it_ends_with_the_last_counter_and_not_with_the_turn() {
    let text = "Put a flood counter on target creature. That creature has base power and toughness \
                5/5 for as long as it has a flood counter on it.";
    let hands: [&[&str]; 2] = [
        &["t_bear", "t_bear", "t_mark", "t_mark", "t_clean", "t_clean"],
        &["t_bear"],
    ];
    let mut t = Table::new(&cards(text), &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_mark", on(bears[0]));
    assert_eq!((t.size(bears[0]), t.size(bears[1])), ((5, 5), (2, 2)));
    t.main(3);
    t.play(ME, "t_mark", on(bears[1]));
    assert_eq!((t.size(bears[0]), t.size(bears[1])), ((5, 5), (5, 5)));
    t.play(ME, "t_clean", on(bears[0]));
    assert_eq!((t.size(bears[0]), t.size(bears[1])), ((2, 2), (5, 5)));
    // Another counter doesn't bring it back by itself, and the spell begins it anew.
    t.play(ME, "t_clean", on(bears[1]));
    assert_eq!(t.size(bears[1]), (2, 2));
}

/// It comes back as another object, and that's the one with the counter.
#[test]
fn what_comes_back_with_the_counter() {
    let text = "Return target creature card from your graveyard to the battlefield with a flood \
                counter on it. For as long as that creature has a flood counter on it, it has \
                \"When this creature becomes the target of a spell or ability, sacrifice it.\"";
    let hands: [&[&str]; 2] = [
        &["t_bear", "t_bear", "t_kill", "t_mark", "t_mark", "t_clean"],
        &["t_bear"],
    ];
    let mut t = Table::new(&cards(text), &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", on(bear));
    let dead = t.in_graveyard(ME, "t_bear").unwrap();
    t.play(ME, "t_mark", on(dead));
    let back = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_clean", on(back));
    assert_eq!(t.on_table(ME, "t_bear"), None);
}

/// CR 305.7: it has only that type then, and what goes with it.
#[test]
fn a_land_of_another_type() {
    let text = "Put a flood counter on target land. That land is an Island for as long as it has a \
                flood counter on it.";
    let mut all = cards(text);
    all.push(card(
        "t_land",
        "Test Land",
        "",
        "Land",
        "{T}: Add {C}.\n{T}: Add {G}.\n{0}: You gain 1 life.",
    ));
    let mut t = Table::new(&all, &[&["t_land", "t_mark", "t_clean"], &["t_bear"]]);
    t.main(1);
    land(&mut t, "t_land");
    let land = t.on_table(ME, "t_land").unwrap();
    assert_eq!(taps(&t, land), 3);
    t.play(ME, "t_mark", on(land));
    assert_eq!(taps(&t, land), 1);
    t.main(3);
    assert_eq!(taps(&t, land), 1);
    t.play(ME, "t_clean", on(land));
    assert_eq!(taps(&t, land), 3);
}

#[test]
fn a_land_of_one_more_type() {
    let text = "Put a flood counter on target land. It's an Island in addition to its other types for \
                as long as it has a flood counter on it.";
    let mut all = cards(text);
    all.push(card(
        "t_land",
        "Test Land",
        "",
        "Land",
        "{T}: Add {C}.\n{0}: You gain 1 life.",
    ));
    let mut t = Table::new(&all, &[&["t_land", "t_mark", "t_clean"], &["t_bear"]]);
    t.main(1);
    land(&mut t, "t_land");
    let land = t.on_table(ME, "t_land").unwrap();
    assert_eq!(taps(&t, land), 2);
    t.play(ME, "t_mark", on(land));
    t.main(3);
    assert_eq!(taps(&t, land), 3);
    t.play(ME, "t_clean", on(land));
    assert_eq!(taps(&t, land), 2);
}
