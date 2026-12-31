//! Facing a villainous choice (CR 701.55).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ChoiceAnswer, PlayerId, TargetRef};
use table::*;

const LOSE_OR_DRAW: &str =
    "Each opponent faces a villainous choice — They lose 5 life, or you draw a card.";
const VALEYARD: &str =
    "If an opponent would face a villainous choice, they face that choice an additional time.";

fn spell(text: &str) -> RawCardInput {
    card("t_choice", "Test choice", "{0}", "Sorcery", text)
}

fn picks(t: &mut Table, who: PlayerId, index: u8) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    t.say(ChoiceAnswer::PickMode {
        index: index.into(),
    });
}

/// In turn order, and each does theirs before the next one chooses (CR 701.55d).
#[test]
fn each_opponent_in_turn() {
    let hands: [&[&str]; 3] = [&["t_choice"], &["t_bear"], &["t_bear"]];
    let mut t = Table::new(&[spell(LOSE_OR_DRAW), bear()], &hands);
    t.main(1);
    let before = t.hand(ME);
    t.play(ME, "t_choice", vec![]);
    picks(&mut t, THEM, 0);
    assert_eq!(t.life(THEM), 15);
    picks(&mut t, THIRD, 1);
    t.finish();
    assert_eq!((t.life(THEM), t.life(THIRD), t.life(ME)), (15, 20, 20));
    // The spell went and a card came.
    assert_eq!(t.hand(ME), before);
}

/// "That player" and "you" are who they are in both halves.
#[test]
fn one_target_opponent() {
    let text = "Target opponent faces a villainous choice — You draw a card, or that player sacrifices a creature of \
                their choice.";
    let hands: [&[&str]; 2] = [&["t_choice", "t_bear"], &["t_bear"]];
    let mut t = Table::new(&[spell(text), bear()], &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_choice", vec![TargetRef::Player { id: THEM }]);
    picks(&mut t, THEM, 1);
    t.finish();
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (1, 0));
}

/// A choice can be one that does nothing (CR 701.55b).
#[test]
fn what_cant_be_done_can_be_chosen() {
    let text = "Each opponent faces a villainous choice — That player sacrifices a creature of their choice, or you \
                draw a card.";
    let mut t = Table::new(&[spell(text), bear()], &[&["t_choice"], &["t_bear"]]);
    t.main(1);
    let before = t.hand(ME);
    t.play(ME, "t_choice", vec![]);
    picks(&mut t, THEM, 0);
    t.finish();
    assert_eq!(t.hand(ME), before - 1);
}

/// The Valeyard: all of the first, then the second choice.
#[test]
fn an_additional_time() {
    let valeyard = card("t_val", "Test val", "{0}", "Artifact", VALEYARD);
    let hands: [&[&str]; 2] = [&["t_choice", "t_val"], &["t_bear"]];
    let mut t = Table::new(&[spell(LOSE_OR_DRAW), valeyard, bear()], &hands);
    t.main(1);
    t.play(ME, "t_val", vec![]);
    let before = t.hand(ME);
    t.play(ME, "t_choice", vec![]);
    picks(&mut t, THEM, 0);
    assert_eq!(t.life(THEM), 15);
    picks(&mut t, THEM, 1);
    t.finish();
    assert_eq!((t.life(THEM), t.hand(ME)), (15, before));
}
