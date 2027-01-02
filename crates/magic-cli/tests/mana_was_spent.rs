//! "If five or more mana was spent to cast that spell", "if no mana was spent to cast it": asked about
//! the spell, and not about what asks.

#[path = "table/mod.rs"]
mod table;

use magic_engine::TargetRef;
use table::*;

/// I have the enchantment (it cost {2}) and cast a bear for {3}, and one for nothing. What my life did.
fn life_after(text: &str) -> (i32, i32) {
    let mut big = creature("t_big", "Test Big Bear", "4", "");
    big.mana_cost = "{3}".into();
    let cards = [
        bear(),
        big,
        mana(),
        card("t_watch", "Test Watch", "{2}", "Enchantment", text),
    ];
    let mine = ["t_bear", "t_big", "t_mana", "t_watch"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.mana(ME);
    t.cast_and_pay(ME, "t_watch", TargetRef::Player { id: ME });
    t.finish();
    let life = t.life(ME);
    // The other three of the five.
    t.cast_and_pay(ME, "t_big", TargetRef::Player { id: ME });
    t.finish();
    assert!(t.on_table(ME, "t_big").is_some());
    let paid = t.life(ME) - life;
    let life = t.life(ME);
    t.play(ME, "t_bear", vec![]);
    (paid, t.life(ME) - life)
}

#[test]
fn it_is_asked_about_the_spell() {
    for (when, paid, free) in [
        ("if no mana was spent to cast it, you gain 1 life", 0, 1),
        (
            "if no mana was spent to cast that spell, you gain 1 life",
            0,
            1,
        ),
        (
            "if at least three mana was spent to cast it, you gain 1 life",
            1,
            0,
        ),
        (
            "if three or more mana was spent to cast that spell, you gain 1 life",
            1,
            0,
        ),
        (
            "if four or more mana was spent to cast that spell, you gain 1 life",
            0,
            0,
        ),
        (
            "you gain 1 life. If three or more mana was spent to cast that spell, you gain 2 life",
            3,
            1,
        ),
        (
            "you gain 1 life. If three or more mana was spent to cast that spell, you gain 2 life instead",
            2,
            1,
        ),
        (
            "you gain 1 life. If two or more mana was spent to cast that spell, this enchantment deals that much damage to you",
            -2,
            1,
        ),
        (
            "you gain 1 life. Then you lose 1 life unless three or more mana was spent to cast that spell",
            1,
            0,
        ),
    ] {
        let text = format!("Whenever you cast a creature spell, {when}.");
        assert_eq!(life_after(&text), (paid, free), "{text}");
    }
}

/// My spell for {3} is countered by mine. What's asked about it then is what was spent on it.
#[test]
fn a_countered_spell_still_knows() {
    let mut big = creature("t_big", "Test Big Bear", "4", "");
    big.mana_cost = "{3}".into();
    let gain = "Counter target creature spell. You gain life equal to the amount of mana spent to cast that spell.";
    let less = "Counter target creature spell. If the amount of mana spent to cast that spell was less than its mana value, you gain 7 life.";
    let later = "Counter target creature spell. If you control a Wizard, you gain life equal to the amount of mana spent to cast that spell at the beginning of your next main phase.";
    for (text, wizard, now, then) in [
        (gain, false, 3, 3),
        (less, false, 0, 0),
        (later, true, 0, 3),
        (later, false, 0, 0),
    ] {
        let mut wiz = bear();
        wiz.type_line = "Creature — Human Wizard".into();
        let counter = card("t_counter", "Test Counter", "{0}", "Instant", text);
        let cards = [wiz, big.clone(), mana(), kill(), counter];
        let mine = ["t_bear", "t_big", "t_mana", "t_counter", "t_kill"];
        let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
        t.main(1);
        if wizard {
            t.play(ME, "t_bear", vec![]);
        }
        t.mana(ME);
        let life = t.life(ME);
        t.begin_and_pay(ME, "t_big", TargetRef::Player { id: ME });
        let spell = *t.drv.session.state().stack().last().unwrap();
        t.play(ME, "t_counter", vec![object(spell)]);
        assert!(t.on_table(ME, "t_big").is_none(), "countered");
        assert_eq!(t.life(ME), life + now, "{text}");
        // What counted was whether there was one as it was countered.
        if let Some(wizard) = t.on_table(ME, "t_bear") {
            t.play(ME, "t_kill", vec![object(wizard)]);
        }
        t.main(3);
        t.finish();
        assert_eq!(t.life(ME), life + then, "{text}: later");
    }
}
