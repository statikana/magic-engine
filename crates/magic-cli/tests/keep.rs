//! "Each player chooses a creature they control. Destroy the rest."
#![allow(clippy::pedantic)]

#[path = "table/mod.rs"]
mod table;

use magic_engine::{ChoiceAnswer, ObjectId};
use table::*;

fn cards(text: &str) -> Vec<magic_compiler::RawCardInput> {
    let typed = |id: &str, name: &str, kind: &str| card(id, name, "{0}", kind, "");
    vec![
        card("t_keep", "Test Keep", "{0}", "Sorcery", text),
        typed("t_ring", "Test Ring", "Artifact"),
        magic_compiler::RawCardInput {
            type_line: "Artifact Creature — Golem".into(),
            ..creature("t_golem", "Test Golem", "3", "")
        },
        typed("t_song", "Test Song", "Enchantment"),
        bear(),
        creature("t_ox", "Test Ox", "3", ""),
        creature("t_bull", "Test Bull", "3", ""),
        kill(),
        mana(),
    ]
}

/// Everybody's things on the table, and the spell in my hand.
fn table(text: &str, all: &[&[&str]]) -> Table {
    let hands: Vec<Vec<&str>> = all
        .iter()
        .enumerate()
        .map(|(n, theirs)| {
            let mut hand = theirs.to_vec();
            hand.push(if n == 0 { "t_keep" } else { "t_kill" });
            hand
        })
        .collect();
    let hands: Vec<&[&str]> = hands.iter().map(Vec::as_slice).collect();
    let mut t = Table::new(&cards(text), &hands);
    for (n, theirs) in all.iter().enumerate() {
        let who = [ME, THEM, THIRD][n];
        t.main(n as u32 + 1);
        for id in *theirs {
            t.play(who, id, vec![]);
        }
    }
    let n = all.len() as u32;
    t.main(n + 1);
    t
}

fn keeps(t: &mut Table, who: magic_engine::PlayerId, id: ObjectId) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    t.say(ChoiceAnswer::PickObject { id });
}

#[test]
fn each_keeps_one_and_then_the_rest_goes_at_once() {
    let text = "Each player chooses a creature they control. Destroy the rest.";
    let mut t = table(
        text,
        &[&["t_bear", "t_ox"], &["t_bear", "t_bull", "t_ring"]],
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_ox").unwrap(),
        t.on_table(THEM, "t_bull").unwrap(),
    );
    t.cast(ME, "t_keep", vec![]);
    t.settle();
    keeps(&mut t, ME, mine);
    // Nothing has gone yet, and they know what I've chosen.
    assert!(t.on_table(ME, "t_bear").is_some());
    keeps(&mut t, THEM, theirs);
    t.finish();
    assert_eq!(t.on_table(ME, "t_bear"), None);
    assert_eq!(t.on_table(ME, "t_ox"), Some(mine));
    assert_eq!(t.on_table(THEM, "t_bear"), None);
    assert_eq!(t.on_table(THEM, "t_bull"), Some(theirs));
    assert!(t.on_table(THEM, "t_ring").is_some());
}

/// An artifact creature can be both of them.
#[test]
fn one_of_each_kind() {
    let text = "Each player chooses an artifact, a creature, and an enchantment from among the \
                nonland permanents they control, then sacrifices the rest.";
    let all: &[&[&str]] = &[&["t_ring", "t_golem", "t_bear"], &["t_song", "t_bear"]];
    for both in [true, false] {
        let mut t = table(text, all);
        let golem = t.on_table(ME, "t_golem").unwrap();
        let other = |id, t: &Table| {
            if both {
                golem
            } else {
                t.on_table(ME, id).unwrap()
            }
        };
        let (artifact, beast) = (other("t_ring", &t), other("t_bear", &t));
        t.cast(ME, "t_keep", vec![]);
        t.settle();
        keeps(&mut t, ME, artifact);
        keeps(&mut t, ME, beast);
        t.finish();
        assert_eq!(t.on_table(ME, "t_golem").is_some(), both);
        assert_eq!(t.on_table(ME, "t_ring").is_some(), !both);
        assert_eq!(t.on_table(ME, "t_bear").is_some(), !both);
        // There was nothing to choose between for them.
        assert!(t.on_table(THEM, "t_song").is_some() && t.on_table(THEM, "t_bear").is_some());
    }
}

#[test]
fn you_choose_for_everyone() {
    let text = "For each player, you choose from among the permanents that player controls an \
                artifact and a creature. Then each player sacrifices all other nonland permanents \
                they control.";
    let text = text.replace("an artifact and a creature", "an artifact, and a creature");
    let mut t = table(&text, &[&["t_bear"], &["t_bear", "t_ox", "t_song"]]);
    let ox = t.on_table(THEM, "t_ox").unwrap();
    t.cast(ME, "t_keep", vec![]);
    t.settle();
    keeps(&mut t, ME, ox);
    t.finish();
    assert!(t.on_table(ME, "t_bear").is_some());
    assert_eq!(t.on_table(THEM, "t_ox"), Some(ox));
    assert_eq!(t.on_table(THEM, "t_bear"), None);
    assert_eq!(t.on_table(THEM, "t_song"), None);
}

#[test]
fn no_more_power_than_that() {
    let text = "Each player chooses any number of creatures they control with total power 4 or \
                less, then sacrifices all other creatures they control.";
    let mut t = table(
        text,
        &[&["t_bear", "t_bear", "t_bear", "t_ring"], &["t_ring"]],
    );
    let bears = t.all(ME, "t_bear");
    t.cast(ME, "t_keep", vec![]);
    t.settle();
    keeps(&mut t, ME, bears[0]);
    keeps(&mut t, ME, bears[2]);
    // The third doesn't fit any more, so nobody is asked about it.
    t.finish();
    assert_eq!(t.all(ME, "t_bear"), vec![bears[0], bears[2]]);
    assert!(t.on_table(ME, "t_ring").is_some());
}

#[test]
fn a_vow_lasts_as_long_as_its_counter() {
    let text = "Each player puts a vow counter on a creature they control and sacrifices the rest. \
                Each of those creatures can't attack you or planeswalkers you control for as long as \
                it has a vow counter on it.";
    let mut all = cards(text);
    let clean = "Remove a vow counter from target permanent.";
    all.push(card("t_clean", "Test Clean", "{0}", "Sorcery", clean));
    let hands: [&[&str]; 2] = [&["t_bear", "t_keep"], &["t_bear", "t_ox", "t_clean"]];
    let mut t = Table::new(&all, &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_ox", vec![]);
    let ox = t.on_table(THEM, "t_ox").unwrap();
    t.main(3);
    t.cast(ME, "t_keep", vec![]);
    t.settle();
    keeps(&mut t, THEM, ox);
    t.finish();
    assert_eq!(t.on_table(THEM, "t_bear"), None);
    assert!(!can_attack_me(&mut t, 4, ox));
    t.main(6);
    t.play(
        THEM,
        "t_clean",
        vec![magic_engine::action::TargetRef::Object { id: ox }],
    );
    assert!(can_attack_me(&mut t, 6, ox));
}

fn can_attack_me(t: &mut Table, turn: u32, who: ObjectId) -> bool {
    use magic_engine::{Action, DecisionState};
    t.main(turn);
    for _ in 0..8 {
        if matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            break;
        }
        t.drv.pass_priority();
    }
    let all = t.drv.session.legal_actions(THEM);
    all.iter()
        .any(|a| matches!(a, Action::AssignAttacker { attacker, .. } if *attacker == who))
}
