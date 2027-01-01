//! "For each ...", "the number of ...": the same words are read the same way wherever they stand.

#[path = "table/mod.rs"]
mod table;

use table::*;

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

/// I kill two of theirs and one of mine, and then I cast it.
fn after_three_died(text: &str) -> Table {
    let cards = [spell(text), bear(), kill()];
    let mut t = Table::new(
        &cards,
        &[
            &["t_spell", "t_kill", "t_kill", "t_kill", "t_bear"],
            &["t_bear", "t_bear"],
        ],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    for who in [THEM, THEM, ME] {
        let it = t.on_table(who, "t_bear").unwrap();
        t.play(ME, "t_kill", vec![object(it)]);
    }
    t.play(ME, "t_spell", vec![]);
    t
}

#[test]
fn what_died_this_turn() {
    for (text, life) in [
        ("You gain 1 life for each creature that died this turn.", 23),
        (
            "You gain life equal to the number of creatures that died this turn.",
            23,
        ),
        (
            "You gain 2 life for each creature that died under your control this turn.",
            22,
        ),
        ("You gain 1 life for each Bear that died this turn.", 23),
        ("You gain 1 life for each Elf that died this turn.", 20),
        (
            "You gain 1 life for each nontoken creature that died this turn.",
            23,
        ),
    ] {
        assert_eq!(after_three_died(text).life(ME), life, "{text}");
    }
}

/// Everybody has something on the table, I the least.
fn with_more_on_the_table(text: &str) -> Table {
    let gold = {
        let mut c = creature("t_gold", "Test Gold", "3", "");
        c.colors = vec!["W".into(), "U".into()];
        c
    };
    let cards = [spell(text), bear(), gold];
    let mut t = Table::new(
        &cards,
        &[&["t_spell", "t_gold"], &["t_bear", "t_gold"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_gold", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_gold", vec![]);
    t.main(3);
    t.play(THIRD, "t_bear", vec![]);
    t.main(4);
    t
}

#[test]
fn opponents_like_that() {
    for (text, life) in [
        (
            "You gain 1 life for each opponent who controls more creatures than you.",
            21,
        ),
        (
            "You gain 1 life for each opponent who controls a creature.",
            22,
        ),
        (
            "You gain life equal to the number of opponents who control fewer creatures than you.",
            20,
        ),
        (
            "You gain 1 life for each different power among creatures you control.",
            21,
        ),
        ("You gain 1 life for each creature in your party.", 20),
    ] {
        let mut t = with_more_on_the_table(text);
        t.play(ME, "t_spell", vec![]);
        assert_eq!(t.life(ME), life, "{text}");
    }
}

/// "Its" is the target, not the spell that's still being cast.
#[test]
fn for_each_of_its_colors() {
    let mut t = with_more_on_the_table(
        "Target creature gets +2/+2 until end of turn for each of its colors.",
    );
    let gold = t.on_table(ME, "t_gold").unwrap();
    t.play(ME, "t_spell", vec![object(gold)]);
    assert_eq!(t.size(gold), (7, 7));
    // It's gone by then: as it last was (CR 608.2h).
    let mut t =
        with_more_on_the_table("Destroy target creature. You gain 1 life for each of its colors.");
    let gold = t.on_table(THEM, "t_gold").unwrap();
    t.play(ME, "t_spell", vec![object(gold)]);
    assert_eq!((t.count(THEM, "t_gold"), t.life(ME)), (0, 22));
}

/// "Up to X targets" is no more than X.
#[test]
fn up_to_that_many_targets() {
    let mut t = with_more_on_the_table(
        "This spell deals 2 damage to each of up to X targets, where X is the number of creatures you control.",
    );
    let bears = [THEM, THIRD].map(|who| object(t.on_table(who, "t_bear").unwrap()));
    let spell = t.def("t_spell");
    assert!(t.drv.cast_from_hand(ME, spell, bears.to_vec()).is_err());
    let _ = t.drv.step(ME, magic_engine::Action::CancelCast);
    t.play(ME, "t_spell", vec![bears[0]]);
    assert_eq!((t.count(THEM, "t_bear"), t.count(THIRD, "t_bear")), (0, 1));
}

/// It entered this turn, and "other" isn't the one that says so.
#[test]
fn what_entered_this_turn() {
    let each = creature(
        "t_each",
        "Test Each",
        "1",
        "When this creature enters, you gain 1 life for each other creature that entered the battlefield under your control this turn.",
    );
    let cards = [each, bear()];
    let mut t = Table::new(&cards, &[&["t_bear", "t_bear", "t_each"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_each", vec![]);
    assert_eq!(t.life(ME), 21);
}

#[test]
fn cards_drawn_and_spells_cast_this_turn() {
    for (text, life) in [
        (
            "Draw two cards. You gain 1 life for each card you've drawn this turn.",
            23,
        ),
        (
            "You gain 1 life for each other spell you've cast this turn.",
            21,
        ),
        ("You gain 1 life for each spell you've cast this turn.", 22),
    ] {
        let mut t = Table::new(
            &[spell(text), bear()],
            &[&["t_spell", "t_bear"], &["t_bear"]],
        );
        t.main(3);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_spell", vec![]);
        assert_eq!(t.life(ME), life, "{text}");
    }
}

/// Of what the "if" before it compared. Krang, Master Mind drew up to seven cards, and not to four.
#[test]
fn the_difference() {
    let text = "When this creature enters, if you have fewer than twenty cards in hand, you gain life equal to the difference.";
    let hand = creature("t_hand", "Test Hand", "1", text);
    let text = "When this creature enters, if you have less than 25 life, you gain life equal to the difference.";
    let life = creature("t_life", "Test Life", "1", text);
    let mut t = Table::new(&[hand, life], &[&["t_hand", "t_life"], &["t_life"]]);
    t.main(1);
    t.play(ME, "t_life", vec![]);
    assert_eq!(t.life(ME), 25);
    t.play(ME, "t_hand", vec![]);
    assert_eq!(t.life(ME), 25 + 20 - t.hand(ME) as i32);
}
