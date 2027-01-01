//! Life totals that can't change, that damage can't bring below some number, and the highest of all.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::TargetRef;
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    card(id, id, "{0}", "Sorcery", text)
}

fn always(id: &str, text: &str) -> RawCardInput {
    card(id, id, "{0}", "Enchantment", text)
}

fn burn(n: u32) -> RawCardInput {
    spell(
        "t_burn",
        &format!("This spell deals {n} damage to target player."),
    )
}

const AT_ME: TargetRef = TargetRef::Player { id: ME };

/// What I have left after something did something to me.
fn left(what: &[RawCardInput], burn_by: u32) -> i32 {
    let mut cards = what.to_vec();
    cards.extend([burn(burn_by), bear()]);
    let mut mine: Vec<&str> = what.iter().map(|c| c.oracle_id.as_str()).collect();
    mine.push("t_burn");
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for c in what {
        t.play(ME, c.oracle_id.as_str(), vec![]);
    }
    t.play(ME, "t_burn", vec![AT_ME]);
    t.life(ME)
}

const LEAVES_ONE: &str =
    "damage that would reduce your life total to less than 1 reduces it to 1 instead.";

#[test]
fn damage_leaves_some_life() {
    let worship = always("t_w", &format!("If you control a creature, {LEAVES_ONE}"));
    let one = creature("t_one", "One", "1", "");
    assert_eq!(left(&[worship.clone(), one.clone()], 30), 1);
    assert_eq!(left(&[worship.clone(), one.clone()], 5), 15);
    // Without a creature it does nothing.
    assert_eq!(left(&[worship], 30), -10);
    let now = spell("t_now", &format!("Until end of turn, {LEAVES_ONE}"));
    assert_eq!(left(&[now], 30), 1);
}

/// Life that is lost without damage isn't damage.
#[test]
fn losing_life_is_something_else() {
    let worship = always("t_w", &format!("If you control a creature, {LEAVES_ONE}"));
    let one = creature("t_one", "One", "1", "");
    let drain = spell("t_drain", "You lose 25 life.");
    let cards = [worship, one, drain, bear()];
    let mut t = Table::new(&cards, &[&["t_w", "t_one", "t_drain"], &["t_bear"]]);
    t.main(1);
    for id in ["t_w", "t_one", "t_drain"] {
        t.play(ME, id, vec![]);
    }
    assert_eq!(t.life(ME), -5);
}

/// The damage is still dealt: what gains life by it gains all of it.
#[test]
fn all_of_it_is_dealt() {
    let worship = always("t_w", &format!("If you control a creature, {LEAVES_ONE}"));
    let text = "You gain life equal to the damage dealt this way.";
    let text = format!("This spell deals 30 damage to target player. {text}");
    let cards = [worship, spell("t_it", &text), bear()];
    let mut t = Table::new(&cards, &[&["t_w", "t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_w", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![AT_ME]);
    assert_eq!(t.life(ME), 31);
}

#[test]
fn nothing_changes_it() {
    let text = "Your life total can't change.";
    assert_eq!(left(&[always("t_w", text)], 30), 20);
    let text = "You don't lose the game for having 0 or less life.";
    let mut t = Table::new(
        &[always("t_w", text), burn(30), bear()],
        &[&["t_w", "t_burn"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_w", vec![]);
    t.play(ME, "t_burn", vec![AT_ME]);
    assert_eq!(t.life(ME), -10);
    // Still here on their turn.
    t.main(2);
    assert!(t.on_table(ME, "t_w").is_some());
}

#[test]
fn the_highest_of_all() {
    for (which, now) in [("highest", 20), ("lowest", 13)] {
        let text =
            format!("Each player's life total becomes the {which} life total among all players.");
        assert_eq!(left(&[spell("t_it", &text)], 7), 13);
        let mut t = Table::new(
            &[spell("t_it", &text), burn(7), bear()],
            &[&["t_it", "t_burn"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_burn", vec![AT_ME]);
        t.play(ME, "t_it", vec![]);
        assert_eq!((t.life(ME), t.life(THEM)), (now, now));
    }
}

#[test]
fn half_of_what_each_has() {
    let text = "This spell deals damage to each player equal to half that player's life total, rounded down.";
    let mut t = Table::new(
        &[spell("t_it", text), burn(7), bear()],
        &[&["t_it", "t_burn"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_burn", vec![AT_ME]);
    t.play(ME, "t_it", vec![]);
    assert_eq!((t.life(ME), t.life(THEM)), (7, 10));
}

#[test]
fn as_big_as_your_life() {
    let text =
        "Each creature you control has base power and toughness X/X, where X is your life total.";
    let mut t = Table::new(
        &[always("t_it", text), burn(7), bear()],
        &[&["t_it", "t_burn", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(t.size(it), (20, 20));
    t.play(ME, "t_burn", vec![AT_ME]);
    assert_eq!(t.size(it), (13, 13));
}
