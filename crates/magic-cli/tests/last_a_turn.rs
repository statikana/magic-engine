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

/// The first "until end of turn" says how long, and "this turn" at the end what's counted.
#[test]
fn for_each_of_what_happened_this_turn() {
    for text in [
        "Draw two cards. Target creature gets +1/+0 until end of turn for each card you've drawn this turn.",
        "Draw two cards. Target creature gains lifelink and gets +1/+0 until end of turn for each card you've drawn this turn.",
        "Draw two cards. Until end of turn, target creature gains lifelink and gets +1/+0 for each card you've drawn this turn.",
    ] {
        let mut t = at_the_table(text);
        let mine = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_spell", vec![object(mine)]);
        // One in the draw step, and two now.
        assert_eq!(t.size(mine), (5, 2), "{text}");
        let life = t.life(ME);
        t.attack(&[mine]);
        t.settle();
        t.block(&[]);
        t.main(4);
        let gained = if text.contains("lifelink") { 5 } else { 0 };
        assert_eq!(t.life(ME), life + gained, "{text}");
        assert_eq!(t.size(mine), (2, 2), "{text}");
        let life = t.life(ME);
        t.main(5);
        t.attack(&[mine]);
        t.settle();
        t.block(&[]);
        t.main(6);
        assert_eq!(t.life(ME), life, "no lifelink any more: {text}");
    }
}

#[test]
fn a_bonus_a_keyword_and_an_ability_in_quotes() {
    let mut t = at_the_table(
        "Until end of turn, target creature gets +1/+0, gains lifelink, and gains \"When this creature dies, you gain 10 life.\"",
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.play(ME, "t_spell", vec![object(mine)]);
    assert_eq!(t.size(mine), (3, 2));
    let life = t.life(ME);
    t.attack(&[mine]);
    t.settle();
    t.block(&[(theirs, mine)]);
    t.main(4);
    assert_eq!(t.life(ME), life + 13);
}

/// "From your graveyard" is also about what gets there later in the turn (CR 611.2c is only about
/// changing what something is).
#[test]
fn the_graveyard_can_be_played_from_this_turn() {
    let cards = [
        bear(),
        card("t_land", "Test Land", "", "Land", ""),
        card(
            "t_kill",
            "Test Kill",
            "{0}",
            "Instant",
            "Destroy target creature.",
        ),
        card(
            "t_spell",
            "Test Spell",
            "{0}",
            "Sorcery",
            "Until end of turn, you may play lands and cast spells from your graveyard.",
        ),
        card(
            "t_mill",
            "Test Mill",
            "{0}",
            "Sorcery",
            "Discard two cards.",
        ),
    ];
    let mine = ["t_bear", "t_spell", "t_kill"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_spell", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    // It got there after the spell, and can be cast again.
    let there = t.in_graveyard(ME, "t_bear").unwrap();
    let again = t.offered(ME, there).remove(0);
    t.drv.step(ME, again).unwrap();
    t.finish();
    let bear = t.on_table(ME, "t_bear").expect("cast from the graveyard");
    let kill = t.in_graveyard(ME, "t_kill").unwrap();
    assert!(!t.offered(ME, kill).is_empty(), "with something to aim at");
    assert_eq!(t.size(bear), (2, 2));
    let spell = t.in_graveyard(ME, "t_spell").unwrap();
    assert!(!t.offered(ME, spell).is_empty());
    t.main(3);
    for id in ["t_kill", "t_spell"] {
        let there = t.in_graveyard(ME, id).unwrap();
        assert!(t.offered(ME, there).is_empty(), "{id}: the turn is over");
    }
}

/// What came back in response and died again is another one (CR 400.7): "return it" doesn't find it.
#[test]
fn the_one_that_died_twice_stays_dead() {
    let instant = |id: &str, name: &str, text: &str| card(id, name, "{0}", "Instant", text);
    let cards = [
        bear(),
        instant("t_kill", "Test Kill", "Destroy target creature."),
        instant(
            "t_raise",
            "Test Raise",
            "Return target creature card from your graveyard to the battlefield.",
        ),
        instant(
            "t_spell",
            "Test Spell",
            "Until end of turn, target creature gets +2/+0 and gains \"When this creature dies, return it to the battlefield under its owner's control.\"",
        ),
    ];
    let mine = ["t_bear", "t_spell", "t_kill", "t_kill", "t_raise"];
    for respond in [false, true] {
        let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_spell", vec![object(bear)]);
        // Only what's on top resolves.
        let top = |t: &mut Table| {
            for who in [ME, THEM] {
                t.drv.step(who, magic_engine::Action::PassPriority).unwrap();
            }
        };
        t.cast(ME, "t_kill", vec![object(bear)]);
        top(&mut t);
        assert_eq!(t.drv.session.state().stack().len(), 1, "the ability waits");
        if respond {
            let dead = t.in_graveyard(ME, "t_bear").unwrap();
            t.cast(ME, "t_raise", vec![object(dead)]);
            top(&mut t);
            let back = t.on_table(ME, "t_bear").expect("raised");
            t.cast(ME, "t_kill", vec![object(back)]);
            top(&mut t);
            assert!(t.in_graveyard(ME, "t_bear").is_some());
        }
        t.settle();
        assert_eq!(t.on_table(ME, "t_bear").is_none(), respond);
    }
}
