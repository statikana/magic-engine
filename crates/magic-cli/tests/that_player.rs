//! "Target creature an opponent controls ... each other creature that player controls": whose that is.

#[path = "table/mod.rs"]
mod table;

use table::*;

/// They have a 5/5, a 2/2 and a 1/1, I have a 2/2, and I cast it at their 5/5.
fn cast(text: &str) -> Table {
    let sized = |id: &str, name: &str, size: &str| {
        let mut c = card(id, name, "{0}", "Creature — Elf", "");
        c.power = Some(size.into());
        c.toughness = Some(size.into());
        c
    };
    let cards = [
        card("t_spell", "Test Spell", "{0}", "Sorcery", text),
        sized("t_big", "Test Big", "5"),
        sized("t_two", "Test Two", "2"),
        sized("t_one", "Test One", "1"),
    ];
    let mine = ["t_spell", "t_two"];
    let mut t = Table::new(&cards, &[&mine, &["t_big", "t_two", "t_one"], &["t_two"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    t.main(2);
    for id in ["t_big", "t_two", "t_one"] {
        t.play(THEM, id, vec![]);
    }
    t.main(3);
    t.play(THIRD, "t_two", vec![]);
    t.main(4);
    t
}

#[test]
fn its_controllers_others_get_smaller_once_its_gone() {
    let mut t = cast(
        "Destroy target creature an opponent controls. Each other creature that player controls gets -1/-1 until end of turn.",
    );
    let big = t.on_table(THEM, "t_big").unwrap();
    t.play(ME, "t_spell", vec![object(big)]);
    assert_eq!(t.count(THEM, "t_big"), 0);
    assert_eq!(t.count(THEM, "t_one"), 0);
    let two = t.on_table(THEM, "t_two").unwrap();
    assert_eq!(t.size(two), (1, 1));
    for who in [ME, THIRD] {
        let other = t.on_table(who, "t_two").unwrap();
        assert_eq!(t.size(other), (2, 2));
    }
}

#[test]
fn a_brawl() {
    let mut t = cast(
        "Target creature an opponent controls deals damage equal to its power to each other creature that player controls, then each of those creatures deals damage equal to its power to that creature.",
    );
    let big = t.on_table(THEM, "t_big").unwrap();
    t.play(ME, "t_spell", vec![object(big)]);
    assert_eq!((t.count(THEM, "t_two"), t.count(THEM, "t_one")), (0, 0));
    // 2 and 1, and nothing from itself.
    let hurt = t.drv.session.state().object(big).unwrap().damage_marked;
    assert_eq!(hurt, 3);
    assert_eq!((t.count(ME, "t_two"), t.count(THIRD, "t_two")), (1, 1));
}

#[test]
fn only_that_players_can_be_the_other_target() {
    let mut t = cast(
        "Target creature an opponent controls deals damage equal to its power to another target creature that player controls.",
    );
    let (big, two) = (
        t.on_table(THEM, "t_big").unwrap(),
        t.on_table(THEM, "t_two").unwrap(),
    );
    let (mine, third) = (
        t.on_table(ME, "t_two").unwrap(),
        t.on_table(THIRD, "t_two").unwrap(),
    );
    let (first, wrong) = (object(big), [object(big), object(mine), object(third)]);
    for other in wrong {
        let spell = t.def("t_spell");
        let cast = t.drv.cast_from_hand(ME, spell, vec![first, other]);
        assert!(cast.is_err(), "{other:?}");
        let cancel = magic_engine::Action::CancelCast;
        let _ = t.drv.step(ME, cancel);
    }
    t.play(ME, "t_spell", vec![first, object(two)]);
    assert_eq!((t.count(THEM, "t_two"), t.count(THEM, "t_big")), (0, 1));
}

/// Whose size counts is known before anything is done to it.
#[test]
fn by_its_own_power() {
    for (text, size) in [
        (
            "Put X +1/+1 counters on target creature, where X is that creature's power.",
            10,
        ),
        (
            "Target creature gets +X/+X until end of turn, where X is that creature's power.",
            10,
        ),
        (
            "Target creature gets +2/+2 until end of turn. If it's an Elf, instead it gets +3/+3 until end of turn.",
            8,
        ),
        (
            "Target creature gets +2/+2 until end of turn. If it's a Human, instead it gets +3/+3 until end of turn.",
            7,
        ),
    ] {
        let mut t = cast(text);
        let big = t.on_table(THEM, "t_big").unwrap();
        t.play(ME, "t_spell", vec![object(big)]);
        assert_eq!(t.size(big), (size, size), "{text}");
    }
}
