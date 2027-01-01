//! What a spell sets up for the rest of the turn (CR 603.7a, 611.2a): "whenever ... this turn", and
//! abilities in quotes that somebody has until end of turn. After the turn it's over.

#[path = "table/mod.rs"]
mod table;

use table::*;

/// Both have a bear, and it's my main phase in turn 3.
fn at_the_table(text: &str) -> Table {
    let cards = [
        bear(),
        kill(),
        mana(),
        card("t_spell", "Test Spell", "{0}", "Sorcery", text),
    ];
    let mine = ["t_bear", "t_bear", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t
}

#[test]
fn whatever_enters_this_turn_counts_and_nothing_after() {
    let mut t = at_the_table("Whenever a creature you control enters this turn, you gain 3 life.");
    t.play(ME, "t_spell", vec![]);
    let life = t.life(ME);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(t.life(ME), life + 3);

    let mut late =
        at_the_table("Whenever a creature you control enters this turn, you gain 3 life.");
    late.play(ME, "t_spell", vec![]);
    let life = late.life(ME);
    late.main(5);
    late.play(ME, "t_bear", vec![]);
    assert_eq!(late.life(ME), life, "the turn is over");
}

#[test]
fn a_bonus_and_an_ability_in_quotes() {
    for text in [
        "Until end of turn, target creature gets +2/+0 and gains \"When this creature dies, you gain 3 life.\"",
        "Target creature gets +2/+0 and gains \"When this creature dies, you gain 3 life\" until end of turn.",
    ] {
        let mut t = at_the_table(text);
        let (mine, theirs) = (
            t.on_table(ME, "t_bear").unwrap(),
            t.on_table(THEM, "t_bear").unwrap(),
        );
        t.play(ME, "t_spell", vec![object(mine)]);
        assert_eq!(t.size(mine), (4, 2), "{text}");
        let life = t.life(ME);
        t.attack(&[mine]);
        t.settle();
        t.block(&[(theirs, mine)]);
        t.main(4);
        assert!(t.on_table(ME, "t_bear").is_none(), "{text}");
        assert_eq!(t.life(ME), life + 3, "{text}");
    }
}

#[test]
fn the_ability_in_quotes_is_gone_next_turn() {
    let mut t = at_the_table(
        "Until end of turn, target creature gets +2/+0 and gains \"When this creature dies, you gain 3 life.\"",
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.play(ME, "t_spell", vec![object(mine)]);
    t.main(5);
    assert_eq!(t.size(mine), (2, 2));
    let life = t.life(ME);
    t.attack(&[mine]);
    t.settle();
    t.block(&[(theirs, mine)]);
    t.main(6);
    assert!(t.on_table(ME, "t_bear").is_none());
    assert_eq!(t.life(ME), life);
}

#[test]
fn that_creature_is_the_chosen_one() {
    let mut t = at_the_table(
        "Choose target creature. Whenever that creature is dealt damage this turn, you gain that much life.",
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.play(ME, "t_spell", vec![object(theirs)]);
    let life = t.life(ME);
    t.attack(&[mine]);
    t.settle();
    t.block(&[(theirs, mine)]);
    t.main(4);
    assert_eq!(t.life(ME), life + 2, "only the chosen one's damage");
}

#[test]
fn nothing_but_the_new_size_is_left() {
    let mut t = at_the_table(
        "Until end of turn, creatures target player controls lose all abilities and have base power and toughness 0/3.",
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    let them = magic_engine::TargetRef::Player { id: THEM };
    t.play(ME, "t_spell", vec![them]);
    assert_eq!((t.size(mine), t.size(theirs)), ((2, 2), (0, 3)));
    t.main(4);
    assert_eq!(t.size(theirs), (2, 2));
}

/// Wherever it went, that's where it comes back from (CR 400.7).
#[test]
fn it_comes_back_from_exile_as_well() {
    for (how, goes) in [("Destroy", "dies"), ("Exile", "is exiled")] {
        let cards = [
            bear(),
            card(
                "t_gone",
                "Test Gone",
                "{0}",
                "Sorcery",
                &format!("{how} target creature."),
            ),
            card(
                "t_spell",
                "Test Spell",
                "{0}",
                "Sorcery",
                "Until end of turn, target creature gets +2/+0 and gains \"When this creature dies or is put into exile from the battlefield, return it to its owner's hand.\"",
            ),
        ];
        let mut t = Table::new(&cards, &[&["t_bear", "t_spell", "t_gone"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_spell", vec![object(bear)]);
        let hand = t.hand(ME);
        t.play(ME, "t_gone", vec![object(bear)]);
        assert!(t.on_table(ME, "t_bear").is_none(), "{goes}");
        assert_eq!(t.hand(ME), hand, "{goes}: one card played, one back");
    }
}
