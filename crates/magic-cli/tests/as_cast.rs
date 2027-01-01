//! "As you cast this spell": what was so then, whatever happened since.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ChoiceAnswer, DecisionState, TargetRef};
use table::*;

const SHOW: &str =
    "As an additional cost to cast this spell, you may reveal a Dragon card from your hand.";
const IF: &str = "if you revealed a Dragon card or controlled a Dragon as you cast this spell";

fn dragon() -> RawCardInput {
    let mut it = creature("t_dragon", "Old One", "3", "");
    it.type_line = "Creature — Dragon".into();
    it
}

fn instant(id: &str, text: &str) -> RawCardInput {
    card(id, id, "{0}", "Instant", text)
}

/// Whether I have a Dragon on the table, or one to show, and whether I show it.
fn gains(there: bool, shown: Option<bool>) -> i32 {
    let it = instant(
        "t_it",
        &format!("{SHOW}\nDraw a card. I{}, you gain 4 life.", &IF[1..]),
    );
    let cards = [dragon(), it, bear(), kill()];
    let mut mine = vec!["t_it", "t_bear"];
    if there || shown.is_some() {
        mine.push("t_dragon");
    }
    let mut t = Table::new(&cards, &[&mine, &["t_kill"]]);
    t.main(1);
    if there {
        t.play(ME, "t_dragon", vec![]);
    }
    t.cast(ME, "t_it", vec![]);
    // With a Dragon drawn in the meantime it's asked too.
    if matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
        let value = shown.unwrap_or(false);
        t.say(ChoiceAnswer::YesNo { value });
    }
    if there {
        // It's gone before that spell resolves.
        t.drv.pass_priority();
        let it = t.on_table(ME, "t_dragon").unwrap();
        t.play(THEM, "t_kill", vec![object(it)]);
    }
    t.finish();
    t.life(ME) - 20
}

#[test]
fn a_dragon_there_or_shown() {
    assert_eq!(gains(true, None), 4);
    assert_eq!(gains(false, None), 0);
    assert_eq!(gains(false, Some(true)), 4);
    assert_eq!(gains(false, Some(false)), 0);
}

/// What entered because of it still knows.
#[test]
fn a_creature_remembers() {
    let text = format!(
        "{SHOW}\nThis creature enters with a +1/+1 counter on it {IF}.\nWhen this creature enters, {IF}, you gain 3 life."
    );
    let it = creature("t_it", "It", "2", &text);
    for there in [true, false] {
        let cards = [dragon(), it.clone(), bear(), kill()];
        let mine: &[&str] = if there {
            &["t_it", "t_dragon"]
        } else {
            &["t_it"]
        };
        let mut t = Table::new(&cards, &[mine, &["t_kill"]]);
        t.main(1);
        if there {
            t.play(ME, "t_dragon", vec![]);
        }
        t.cast(ME, "t_it", vec![]);
        if matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
            t.say(ChoiceAnswer::YesNo { value: false });
        }
        if there {
            t.drv.pass_priority();
            let old = t.on_table(ME, "t_dragon").unwrap();
            t.play(THEM, "t_kill", vec![object(old)]);
        }
        t.finish();
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!(t.size(it).0, 2 + i32::from(there));
        assert_eq!(t.life(ME), if there { 23 } else { 20 });
    }
}

/// The biggest one is gone by then, and it still counts.
#[test]
fn numbers_of_then() {
    let text = "You gain life equal to the greatest power among creatures you controlled as you cast this spell.";
    let cards = [
        instant("t_it", text),
        creature("t_5", "Five", "5", ""),
        kill(),
    ];
    let mut t = Table::new(&cards, &[&["t_it", "t_5"], &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_5", vec![]);
    t.cast(ME, "t_it", vec![]);
    t.drv.pass_priority();
    let five = t.on_table(ME, "t_5").unwrap();
    t.play(THEM, "t_kill", vec![object(five)]);
    t.finish();
    assert_eq!(t.life(ME), 25);
}

/// Which opponent comes first, and then how many cards.
#[test]
fn as_many_targets_as_that() {
    let text = "Return up to X target cards from your graveyard to your hand, where X is the number of creatures target opponent controls as you cast this spell.";
    let cards = [
        instant("t_it", text),
        instant("t_gone", "You gain 1 life."),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_it", "t_gone", "t_gone"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_gone", vec![]);
    t.play(ME, "t_gone", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let gone = t.in_graveyard(ME, "t_gone").unwrap();
    let them = TargetRef::Player { id: THEM };
    let before = t.hand(ME);
    t.cast(ME, "t_it", vec![them, object(gone)]);
    t.finish();
    assert_eq!(t.hand(ME), before);
}
