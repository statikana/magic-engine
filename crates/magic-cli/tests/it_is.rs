//! What's asked about one thing, and what happens instead.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, TargetRef};
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    card(id, id, "{0}", "Instant", text)
}

/// A table with these in my hand, and the first of the others on their side.
fn with(text: &str, theirs: RawCardInput) -> Table {
    let cards = [spell("t_it", text), theirs, bear()];
    let mut t = Table::new(&cards, &[&["t_it", "t_it"], &["t_x", "t_x"]]);
    t.main(2);
    t.play(THEM, "t_x", vec![]);
    t.main(3);
    t
}

fn at_it(t: &mut Table) {
    let it = t.on_table(THEM, "t_x").unwrap();
    t.play(ME, "t_it", vec![object(it)]);
}

const MORE: &str = "This spell deals 2 damage to target creature. If that creature has flying, it deals 4 \
                    damage instead.";

#[test]
fn four_damage_instead_of_two() {
    for (text, gone) in [("Flying", true), ("Trample", false)] {
        let mut t = with(MORE, creature("t_x", "X", "4", text));
        at_it(&mut t);
        assert_eq!(t.on_table(THEM, "t_x").is_none(), gone, "{text}");
    }
}

#[test]
fn any_target_can_be_a_player() {
    let text = "This spell deals 2 damage to any target. If you have no cards in hand, it deals 4 damage \
                instead.";
    let mut t = with(text, creature("t_x", "X", "4", ""));
    let before = t.life(THEM);
    t.play(ME, "t_it", vec![TargetRef::Player { id: THEM }]);
    let lost = before - t.life(THEM);
    let none_left = t.hand(ME) == 0;
    assert_eq!(lost, if none_left { 4 } else { 2 });
}

/// It's asked about what it was before it was gone.
#[test]
fn what_it_was() {
    let text = "Destroy target creature. If that creature was legendary, you gain 3 life.";
    for (line, more) in [("Legendary Creature — Bird", 3), ("Creature — Bird", 0)] {
        let mut x = creature("t_x", "X", "4", "");
        x.type_line = line.into();
        let mut t = with(text, x);
        let before = t.life(ME);
        at_it(&mut t);
        assert_eq!(t.life(ME) - before, more, "{line}");
    }
}

#[test]
fn whether_it_attacked() {
    let text = "Destroy target creature if it didn't attack this turn.";
    let cards = [
        spell("t_it", text),
        creature("t_x", "X", "1", "Vigilance"),
        bear(),
    ];
    for attacks in [true, false] {
        let mut t = Table::new(&cards, &[&["t_it", "t_x"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_x", vec![]);
        t.main(3);
        let it = t.on_table(ME, "t_x").unwrap();
        if attacks {
            t.attack(&[it]);
            t.finish();
        }
        t.play(ME, "t_it", vec![object(it)]);
        assert_eq!(t.on_table(ME, "t_x").is_some(), attacks);
    }
}

/// The ability is on the Aura, and it's about what it's on.
#[test]
fn the_enchanted_creature_is_meant() {
    let aura = card(
        "t_aura",
        "Test Mantle",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nWhen this Aura enters, if enchanted creature has flying, this Aura deals 2 \
         damage to that creature.",
    );
    let cards = [aura, creature("t_x", "X", "2", "Flying"), bear()];
    let mut t = Table::new(&cards, &[&["t_aura", "t_x"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_x", vec![]);
    let it = t.on_table(ME, "t_x").unwrap();
    t.play(ME, "t_aura", vec![object(it)]);
    assert!(t.on_table(ME, "t_x").is_none());
}

/// Exiled the second time, and back from the graveyard the first.
#[test]
fn otherwise_it_isnt_in_exile() {
    let text = "When this creature dies, exile it if it had a death counter on it. Otherwise, return it to \
                the battlefield under your control and put a death counter on it.";
    {
        let cards = [creature("t_x", "X", "2", text), kill(), bear()];
        let mut t = Table::new(&cards, &[&["t_x", "t_kill", "t_kill"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_x", vec![]);
        for there in [true, false] {
            let it = t.on_table(ME, "t_x").unwrap();
            t.play(ME, "t_kill", vec![object(it)]);
            t.finish();
            assert_eq!(t.on_table(ME, "t_x").is_some(), there);
            assert!(t.in_graveyard(ME, "t_x").is_none());
        }
    }
}

const DARE: &str = "When this creature enters, exile target instant card from an opponent's graveyard. You \
                    may cast it this turn, and mana of any type can be spent to cast that spell. If that \
                    spell would be put into a graveyard, exile it instead.";

#[test]
fn cast_once_and_then_exiled() {
    let cards = [
        creature("t_dare", "Dare", "2", DARE),
        spell("t_gain", "You gain 3 life."),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_dare"], &["t_gain"]]);
    t.main(2);
    t.play(THEM, "t_gain", vec![]);
    let it = t.in_graveyard(THEM, "t_gain").unwrap();
    t.main(3);
    t.cast(ME, "t_dare", vec![]);
    t.settle();
    let target = object(it);
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.finish();
    let there = t.drv.session.state().players()[1].exile.clone();
    let [card] = there[..] else {
        panic!("{there:?}")
    };
    let before = t.life(ME);
    let cast = t.offered(ME, card);
    t.drv.step(ME, cast[0].clone()).unwrap();
    t.finish();
    assert_eq!(t.life(ME), before + 3);
    assert!(t.in_graveyard(THEM, "t_gain").is_none());
}

const TOP: &str = "Look at the top card of your library. If it's an instant card, you may reveal it and put \
                   it into your hand. If you don't put the card into your hand, you may put it into your \
                   graveyard.";

#[test]
fn if_you_dont() {
    for (take, hand, grave) in [(true, 1, 0), (false, 0, 1)] {
        let cards = [spell("t_top", TOP), bear()];
        let mut t = Table::with_others(&cards, &[bear()], &[&["t_top"], &["t_bear"]]);
        t.main(1);
        let before = t.hand(ME) - 1;
        t.play(ME, "t_top", vec![]);
        for _ in 0..3 {
            if t.drv.session.current_actor() != Some(ME) {
                break;
            }
            let Some(q) = magic_engine::ask::open_question(t.drv.session.state()) else {
                break;
            };
            // Once it isn't taken, it's put into the graveyard.
            let value =
                take || matches!(q.about, magic_engine::ask::About::Put(_)) && t.hand(ME) == before;
            t.say(ChoiceAnswer::YesNo { value });
        }
        t.finish();
        assert_eq!(t.hand(ME) - before, hand);
        let gone = t.drv.session.state().players()[0].graveyard.len() - 1;
        assert!(gone <= grave);
    }
}

/// What the first part does doesn't change the answer for the second.
#[test]
fn asked_once_for_both_parts() {
    let cards = [
        card(
            "t_ring",
            "Ring",
            "{0}",
            "Artifact",
            "{0}: If this artifact is untapped, tap it and you gain 3 life.\n{0}: Put a quest counter on \
             this artifact. Then if it has two or more quest counters on it, remove all quest counters \
             from it and you gain 5 life.",
        ),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_ring"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_ring", vec![]);
    let ring = t.on_table(ME, "t_ring").unwrap();
    let before = t.life(ME);
    for (nth, more) in [(0, 3), (0, 3), (1, 3), (1, 8), (1, 8), (1, 13)] {
        let ability = |a: &Action| matches!(a, Action::BeginActivate { ability_index, .. } if *ability_index == nth);
        let a = t.offered(ME, ring).into_iter().find(ability).unwrap();
        t.drv.step(ME, a).unwrap();
        t.finish();
        assert_eq!(t.life(ME) - before, more);
    }
}
