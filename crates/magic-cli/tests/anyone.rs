//! "Any player may …. If a player does, …": each is asked in turn order, and what comes of it happens once.
#![allow(clippy::pedantic)]

#[path = "table/mod.rs"]
mod table;

use magic_engine::ChoiceAnswer;
use table::*;

fn cards(text: &str) -> Vec<magic_compiler::RawCardInput> {
    vec![
        card("t_ask", "Test Ask", "{0}", "Sorcery", text),
        bear(),
        kill(),
        mana(),
    ]
}

fn three(text: &str) -> Table {
    let hands: [&[&str]; 3] = [&["t_ask", "t_bear"], &["t_bear"], &["t_bear"]];
    let mut t = Table::new(&cards(text), &hands);
    t.main(1);
    t
}

/// Casts it, and answers each who's asked.
fn asks(t: &mut Table, answers: &[bool]) {
    t.cast(ME, "t_ask", vec![]);
    t.settle();
    for &yes in answers {
        t.say(ChoiceAnswer::YesNo { value: yes });
    }
    t.finish();
}

const DEVIL: &str =
    "Any opponent may have ~ deal 4 damage to them. If a player does, you gain 1 life.";

#[test]
fn once_however_many_do() {
    for (answers, lost, gained) in [
        ([true, true], [4, 4], 1),
        ([true, false], [4, 0], 1),
        ([false, true], [0, 4], 1),
        ([false, false], [0, 0], 0),
    ] {
        let mut t = three(DEVIL);
        let before = [t.life(ME), t.life(THEM), t.life(THIRD)];
        asks(&mut t, &answers);
        assert_eq!(t.life(ME), before[0] + gained, "{answers:?}");
        assert_eq!(t.life(THEM), before[1] - lost[0], "{answers:?}");
        assert_eq!(t.life(THIRD), before[2] - lost[1], "{answers:?}");
    }
}

#[test]
fn if_no_one_does() {
    let text = "Any player may have ~ deal 5 damage to them. If no one does, you gain 3 life.";
    for (answers, mine) in [
        ([false, false, false], 3),
        ([false, false, true], 0),
        ([true, false, false], -5),
    ] {
        let mut t = three(text);
        let before = t.life(ME);
        asks(&mut t, &answers);
        assert_eq!(t.life(ME), before + mine, "{answers:?}");
    }
}

/// The card can only go to the graveyard once, so the first who wants that is the last who's asked.
#[test]
fn nobody_is_asked_after_the_first_about_a_card() {
    let text = "Reveal the top card of your library. Any opponent may have you put that card into \
                your graveyard. If a player does, ~ deals 2 damage to that player. Otherwise, put \
                that card into your hand.";
    for (answers, lost) in [
        (&[true][..], [2, 0]),
        (&[false, true], [0, 2]),
        (&[false, false], [0, 0]),
    ] {
        let mut t = three(text);
        let (life, hand) = ([t.life(THEM), t.life(THIRD)], t.hand(ME));
        asks(&mut t, answers);
        assert_eq!(t.life(THEM), life[0] - lost[0], "{answers:?}");
        assert_eq!(t.life(THIRD), life[1] - lost[1], "{answers:?}");
        // The spell left the hand.
        let to_hand = t.hand(ME) + 1 - hand;
        assert_eq!(to_hand, usize::from(lost == [0, 0]), "{answers:?}");
    }
}

/// Half of what whoever pays has, and not of what you have.
#[test]
fn half_of_their_own_life() {
    let text = "Any player may pay half their life, rounded up. If a player does, you gain 1 life.";
    let mut t = three("You gain 7 life.");
    let start = t.life(THEM);
    asks(&mut t, &[]);
    assert_eq!(t.life(ME), start + 7);
    let mut t = three(text);
    let start = t.life(THEM);
    asks(&mut t, &[false, true, false]);
    assert_eq!(
        (t.life(ME), t.life(THEM)),
        (start + 1, start - (start + 1) / 2)
    );
}

/// Each who does can't attack you in their next turn, and not one turn longer.
#[test]
fn who_does_cant_attack_you() {
    let text = "Each player may draw a card. Each opponent who does can't attack you or permanents \
                you control during their next turn.";
    let hands: [&[&str]; 2] = [&["t_ask"], &["t_bear"]];
    for does in [true, false] {
        let mut t = Table::new(&cards(text), &hands);
        t.main(1);
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        t.main(3);
        asks(&mut t, &[false, does]);
        let bear = t.on_table(THEM, "t_bear").unwrap();
        assert_eq!(attacks(&mut t, 4, bear), !does, "{does}");
        assert!(attacks(&mut t, 6, bear), "{does}");
    }
}

/// Whether it may attack me in that turn of theirs.
fn attacks(t: &mut Table, turn: u32, who: magic_engine::ObjectId) -> bool {
    use magic_engine::Action;
    t.main(turn);
    for _ in 0..8 {
        if matches!(
            t.drv.decision(),
            magic_engine::DecisionState::DeclareAttackers
        ) {
            break;
        }
        t.drv.pass_priority();
    }
    let all = t.drv.session.legal_actions(THEM);
    all.iter()
        .any(|a| matches!(a, Action::AssignAttacker { attacker, .. } if *attacker == who))
}
