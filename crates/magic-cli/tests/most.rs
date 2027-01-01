//! "With the greatest power among creatures they control", "the total power of creatures sacrificed
//! this way", "three or more counters on it".

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ChoiceAnswer, TargetRef};
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    card(id, id, "{0}", "Sorcery", text)
}

/// They have creatures of sizes 1, 3 and 3, and I have one of size 5.
fn with(text: &str) -> Table {
    let cards = [
        spell("t_it", text),
        creature("t_1", "One", "1", ""),
        creature("t_3", "Three", "3", ""),
        creature("t_5", "Five", "5", ""),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_it", "t_5"], &["t_1", "t_3", "t_3"]]);
    t.main(1);
    t.play(ME, "t_5", vec![]);
    t.main(2);
    for id in ["t_1", "t_3", "t_3"] {
        t.play(THEM, id, vec![]);
    }
    t.main(3);
    t
}

const THEM_TOO: TargetRef = TargetRef::Player { id: THEM };

#[test]
fn an_opponent_sacrifices_one_of_their_biggest() {
    let text = "Target opponent sacrifices a creature with the greatest power among creatures they \
                control. You gain life equal to the greatest power among creatures sacrificed this way.";
    let mut t = with(text);
    let before = t.life(ME);
    t.cast(ME, "t_it", vec![THEM_TOO]);
    t.settle();
    let (who, of) = t.pick();
    assert_eq!((who, of), (THEM, 2));
    t.finish();
    assert_eq!(t.count(THEM, "t_3"), 1);
    assert_eq!(t.count(THEM, "t_1"), 1);
    assert_eq!(t.life(ME) - before, 3);
}

#[test]
fn among_all_there_are() {
    let text =
        "Destroy target creature with the greatest power among creatures on the battlefield.";
    let mut t = with(text);
    let big = t.on_table(ME, "t_5").unwrap();
    t.play(ME, "t_it", vec![object(big)]);
    assert!(t.on_table(ME, "t_5").is_none());
    let text = "Destroy each creature with the least power.";
    let mut t = with(text);
    t.play(ME, "t_it", vec![]);
    assert!(t.on_table(THEM, "t_1").is_none());
    assert_eq!(t.count(THEM, "t_3"), 2);
}

#[test]
fn one_of_each_opponents() {
    let text = "For each opponent, choose a creature with the greatest power among creatures that player \
                controls. Destroy those creatures.";
    let mut t = with(text);
    t.cast(ME, "t_it", vec![]);
    t.settle();
    let (who, of) = t.pick();
    assert_eq!((who, of), (ME, 2));
    t.finish();
    assert_eq!(t.count(THEM, "t_3"), 1);
    assert!(t.on_table(ME, "t_5").is_some());
}

#[test]
fn all_that_was_exiled() {
    let text =
        "Exile all creatures. You gain life equal to the total power of creatures exiled this way.";
    let mut t = with(text);
    let before = t.life(ME);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.life(ME) - before, 1 + 3 + 3 + 5);
}

/// What was discarded is remembered for the ability that comes of it.
#[test]
fn when_you_do() {
    let text = "You may discard a card. When you do, this spell deals X damage to each opponent, where X is \
                the greatest mana value among cards discarded this way.";
    let cards = [
        spell("t_it", text),
        card("t_dear", "Dear", "{6}", "Sorcery", "You gain 1 life."),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_it", "t_dear"], &["t_bear"]]);
    t.main(1);
    let before = t.life(THEM);
    t.cast(ME, "t_it", vec![]);
    t.settle();
    t.say(ChoiceAnswer::YesNo { value: true });
    let id = t.in_hand(ME, "t_dear");
    if t.drv.session.current_actor() == Some(ME) {
        t.say(ChoiceAnswer::PickObject { id });
    }
    t.finish();
    assert_eq!(before - t.life(THEM), 6);
}

#[test]
fn enough_counters() {
    let text = "Put a +1/+1 counter on target creature. Then destroy each creature with two or more +1/+1 \
                counters on it.";
    let cards = [spell("t_it", text), creature("t_x", "X", "1", ""), bear()];
    let mut t = Table::new(&cards, &[&["t_it", "t_it", "t_x"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_x", vec![]);
    for there in [true, false] {
        let x = t.on_table(ME, "t_x").unwrap();
        t.play(ME, "t_it", vec![object(x)]);
        assert_eq!(t.on_table(ME, "t_x").is_some(), there);
    }
}

#[test]
fn they_discard_their_dearest() {
    let text = "Target opponent discards a nonland card with the greatest mana value among cards in their hand.";
    let cards = [
        spell("t_it", text),
        card("t_2", "Two", "{2}", "Sorcery", "You gain 1 life."),
        card("t_5", "Five", "{5}", "Sorcery", "You gain 1 life."),
    ];
    let mut t = Table::new(&cards, &[&["t_it"], &["t_2", "t_5", "t_2"]]);
    t.main(1);
    t.cast(ME, "t_it", vec![THEM_TOO]);
    t.finish();
    assert!(t.in_graveyard(THEM, "t_5").is_some());
    assert!(t.in_graveyard(THEM, "t_2").is_none());
}

/// There's nothing like it in their hand, so they keep all of it.
#[test]
fn they_discard_a_creature_card() {
    let cards = [
        spell("t_it", "Target player discards a creature card."),
        card("t_2", "Two", "{2}", "Sorcery", "You gain 1 life."),
        bear(),
    ];
    for (theirs, fewer) in [(["t_2", "t_bear"], 1), (["t_2", "t_2"], 0)] {
        let mut t = Table::new(&cards, &[&["t_it"], &theirs]);
        t.main(1);
        let before = t.hand(THEM);
        t.cast(ME, "t_it", vec![THEM_TOO]);
        t.finish();
        assert_eq!(before - t.hand(THEM), fewer);
        assert!(t.in_graveyard(THEM, "t_2").is_none());
    }
}

#[test]
fn until_there_are_no_creatures() {
    let text = "At the beginning of your upkeep, destroy the creature with the least power. It can't be regenerated. If two or more creatures are tied for least power, you choose one of them.\nWhen there are no creatures on the battlefield, sacrifice this enchantment.";
    let cards = [
        card("t_it", "It", "{0}", "Enchantment", text),
        creature("t_1", "One", "1", ""),
        creature("t_3", "Three", "3", ""),
    ];
    let mut t = Table::new(&cards, &[&["t_1", "t_3", "t_it"], &["t_1"]]);
    t.main(1);
    for id in ["t_1", "t_3", "t_it"] {
        t.play(ME, id, vec![]);
    }
    t.main(3);
    t.finish();
    assert!(t.on_table(ME, "t_1").is_none());
    assert!(t.on_table(ME, "t_3").is_some() && t.on_table(ME, "t_it").is_some());
    t.main(5);
    t.finish();
    assert!(t.on_table(ME, "t_3").is_none() && t.on_table(ME, "t_it").is_none());
}
