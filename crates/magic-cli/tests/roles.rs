//! Role tokens: Auras that are created on a creature (CR 111.10j to r, 303.7, 704.5y).
#![allow(clippy::pedantic)]

#[path = "table/mod.rs"]
mod table;

use magic_engine::action::TargetRef;
use magic_engine::{ObjectId, PlayerId};
use table::*;

fn cards() -> Vec<magic_compiler::RawCardInput> {
    let gives = |id: &str, role: &str| {
        let text = format!("Create a {role} Role token attached to target creature.");
        card(id, &format!("Test {role}"), "{0}", "Instant", &text)
    };
    let all = "For each creature your opponents control, create a Cursed Role token attached to \
               that creature.";
    let back = "Until end of turn, target creature gains \"When this creature dies, return it to the \
                battlefield under its owner's control, then create a Wicked Role token attached to it.\"";
    vec![
        gives("t_wicked", "Wicked"),
        gives("t_cursed", "Cursed"),
        gives("t_monster", "Monster"),
        gives("t_royal", "Royal"),
        gives("t_sorcerer", "Sorcerer"),
        gives("t_virtuous", "Virtuous"),
        gives("t_hero", "Young Hero"),
        card("t_all", "Test All", "{0}", "Sorcery", all),
        card("t_back", "Test Back", "{0}", "Instant", back),
        bear(),
        kill(),
        mana(),
    ]
}

fn table(mine: &[&str], theirs: &[&str]) -> (Table, ObjectId) {
    let mine: Vec<&str> = [&["t_bear"][..], mine].concat();
    let mut t = Table::new(&cards(), &[&mine, theirs]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    (t, bear)
}

fn role(t: &mut Table, who: PlayerId, id: &str, on: ObjectId) {
    t.play(who, id, vec![TargetRef::Object { id: on }]);
}

#[test]
fn what_each_of_them_does() {
    for (id, size) in [
        ("t_wicked", (3, 3)),
        ("t_cursed", (1, 1)),
        ("t_monster", (3, 3)),
        ("t_royal", (3, 3)),
        ("t_sorcerer", (3, 3)),
        ("t_virtuous", (3, 3)),
        ("t_hero", (2, 2)),
    ] {
        let (mut t, bear) = table(&[id], &["t_kill"]);
        role(&mut t, ME, id, bear);
        assert_eq!((t.tokens(ME), t.size(bear)), (1, size), "{id}");
    }
}

/// Only the newest of one player's stays, and the Wicked one that goes takes a life from each opponent.
#[test]
fn one_for_each_player() {
    let (mut t, bear) = table(&["t_wicked", "t_monster"], &["t_cursed"]);
    let life = t.life(THEM);
    role(&mut t, ME, "t_wicked", bear);
    t.main(2);
    role(&mut t, THEM, "t_cursed", bear);
    assert_eq!((t.tokens(ME), t.tokens(THEM)), (1, 1));
    assert_eq!(t.size(bear), (2, 2));
    assert_eq!(t.life(THEM), life);
    t.main(3);
    role(&mut t, ME, "t_monster", bear);
    t.finish();
    assert_eq!((t.tokens(ME), t.tokens(THEM)), (1, 1));
    assert_eq!(t.life(THEM), life - 1);
}

#[test]
fn one_for_each_creature() {
    let hands: [&[&str]; 2] = [&["t_bear", "t_all"], &["t_bear", "t_bear"]];
    let mut t = Table::new(&cards(), &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_all", vec![]);
    assert_eq!((t.tokens(ME), t.tokens(THEM)), (2, 0));
    for bear in t.all(THEM, "t_bear") {
        assert_eq!(t.size(bear), (1, 1));
    }
    assert_eq!(t.size(t.on_table(ME, "t_bear").unwrap()), (2, 2));
}

/// "Attached to it" is the creature that came back.
#[test]
fn on_what_has_returned() {
    let (mut t, bear) = table(&["t_back", "t_kill"], &["t_kill"]);
    role(&mut t, ME, "t_back", bear);
    role(&mut t, ME, "t_kill", bear);
    t.finish();
    let back = t.on_table(ME, "t_bear").unwrap();
    assert_ne!(back, bear);
    assert_eq!((t.tokens(ME), t.size(back)), (1, (3, 3)));
}

/// Royal gives ward {1}, which is an ability of its own.
#[test]
fn a_royal_one_is_warded() {
    for (role_of, dies) in [("t_royal", false), ("t_monster", true)] {
        let (mut t, bear) = table(&[role_of], &["t_kill"]);
        role(&mut t, ME, role_of, bear);
        t.main(2);
        t.cast(THEM, "t_kill", vec![TargetRef::Object { id: bear }]);
        t.finish();
        assert_eq!(t.on_table(ME, "t_bear").is_none(), dies, "{role_of}");
    }
}

#[test]
fn a_hero_grows_while_attacking() {
    let (mut t, bear) = table(&["t_hero"], &["t_kill"]);
    role(&mut t, ME, "t_hero", bear);
    t.main(3);
    t.attack(&[bear]);
    t.finish();
    assert_eq!(t.size(bear), (3, 3));
}
