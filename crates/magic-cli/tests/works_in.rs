//! In which zones an ability works (CR 113.6), played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use magic_ir::{AbilityDef, Zone, ZoneMask};
use table::*;

fn life(t: &Table, seat: usize) -> i32 {
    t.drv.session.state().players()[seat].life
}

/// Goes on until nothing is left to do: yes, and otherwise what's offered first.
fn finish(t: &mut Table) {
    for _ in 0..80 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let yes = |a: &&Action| {
            matches!(
                a,
                Action::Answer {
                    answer: ChoiceAnswer::YesNo { value: true },
                    ..
                }
            )
        };
        let a = if quiet {
            Action::PassPriority
        } else {
            legal.iter().find(yes).unwrap_or(&legal[0]).clone()
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends: {:?}", t.drv.decision());
}

/// What this player can do with it now.
fn offered(t: &Table, of: ObjectId) -> Vec<Action> {
    let mut all = t.drv.session.legal_actions(ME);
    all.retain(|a| match a {
        Action::BeginCast { object, .. }
        | Action::BeginActivate { object, .. }
        | Action::TapMana { object, .. } => *object == of,
        _ => false,
    });
    all
}

/// It's cast in turn 1 and dies there.
fn in_the_graveyard(it: RawCardInput) -> Table {
    let cleric = creature(
        "t_cleric",
        "Test Cleric",
        "1",
        "When Test Cleric enters, you gain 1 life.",
    );
    let cards = [bear(), kill(), cleric, it];
    let hand = ["t_it", "t_kill", "t_cleric", "t_bear"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    assert!(t.in_graveyard(ME, "t_it").is_some());
    t
}

/// CR 113.6m.
#[test]
fn it_comes_back_from_where_it_says() {
    let text = "Whenever a creature you control enters, you may return Test It from your graveyard to your hand.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = in_the_graveyard(it.clone());
    t.play(ME, "t_cleric", vec![]);
    finish(&mut t);
    assert!(t.in_graveyard(ME, "t_it").is_none());
    t.in_hand(ME, "t_it");

    // On the table it does nothing.
    let mut t = Table::new(&[bear(), it], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.cast(ME, "t_bear", vec![]);
    t.drv.pass_priority();
    t.drv.pass_priority();
    assert!(t.drv.session.state().stack().is_empty());
}

/// "When this creature dies" is about the table, wherever it goes from there.
#[test]
fn what_put_it_there_comes_first() {
    let text =
        "When Test It dies, return it to its owner's hand.\nWhen Test It enters, you gain 1 life.";
    let it = creature("t_it", "Test It", "2", text);
    let cards = [bear(), kill(), it];
    let mut t = Table::new(&cards, &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    finish(&mut t);
    t.in_hand(ME, "t_it");
    assert_eq!(life(&t, 0), 21);
}

/// CR 113.6f.
#[test]
fn a_card_can_let_itself_be_cast() {
    let text = "You may cast Test It from your graveyard as long as you control a Cleric.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = in_the_graveyard(it);
    let there = t.in_graveyard(ME, "t_it").unwrap();
    assert!(offered(&t, there).is_empty());
    let mut cleric = creature("t_cleric", "Test Cleric", "1", "");
    cleric.type_line = "Creature — Human Cleric".into();
    let it = creature("t_it", "Test It", "2", text);
    let hand = ["t_it", "t_kill", "t_cleric"];
    t = Table::new(&[bear(), kill(), cleric, it], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_cleric", vec![]);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    let there = t.in_graveyard(ME, "t_it").unwrap();
    let cast = offered(&t, there);
    assert!(
        matches!(
            cast[..],
            [Action::BeginCast {
                from_zone: Zone::Graveyard,
                ..
            }]
        ),
        "{cast:?}"
    );
    t.drv.step(ME, cast[0].clone()).unwrap();
    finish(&mut t);
    assert!(t.on_table(ME, "t_it").is_some());
}

/// CR 113.6j and m, from the hand.
#[test]
fn some_abilities_work_in_the_hand() {
    let land = card(
        "t_it",
        "Test It",
        "",
        "Land",
        "{0}: Put Test It from your hand onto the battlefield.",
    );
    let mut t = Table::new(&[bear(), land], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    let it = t.in_hand(ME, "t_it");
    let use_it = offered(&t, it);
    let use_it = use_it
        .iter()
        .find(|a| matches!(a, Action::BeginActivate { .. }));
    t.drv.step(ME, use_it.unwrap().clone()).unwrap();
    finish(&mut t);
    let it = t.on_table(ME, "t_it").unwrap();
    assert!(offered(&t, it).is_empty());
}

/// CR 603.10a: it looks back to when both were on the table, and there it doesn't work.
#[test]
fn dying_together_doesnt_count() {
    let text = "Whenever another creature is put into your graveyard from the battlefield, you may return Test It from your graveyard to your hand.";
    let it = creature("t_it", "Test It", "2", text);
    let wipe = card(
        "t_wipe",
        "Test Wipe",
        "",
        "Sorcery",
        "Destroy all creatures.",
    );
    let hand = ["t_it", "t_bear", "t_wipe", "t_kill"];
    let cards = [bear(), kill(), wipe, it.clone()];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_wipe", vec![]);
    finish(&mut t);
    assert!(t.in_graveyard(ME, "t_it").is_some());

    // One after the other does.
    let killer = card(
        "t_kill2",
        "Test Killer",
        "",
        "Sorcery",
        "Destroy target creature.",
    );
    let hand = ["t_it", "t_bear", "t_kill", "t_kill2"];
    let mut t = Table::new(&[bear(), kill(), killer, it], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    for (with, whom) in [("t_kill", "t_it"), ("t_kill2", "t_bear")] {
        assert!(t.on_table(ME, whom).is_some());
        let whom = t.on_table(ME, whom).unwrap();
        t.play(ME, with, vec![object(whom)]);
        finish(&mut t);
    }
    assert!(t.in_graveyard(ME, "t_it").is_none());
    t.in_hand(ME, "t_it");
}

#[test]
fn cycled_or_dead_is_once() {
    let text = "When you cycle Test It and when Test It dies, you gain 1 life.\nCycling {0}";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = in_the_graveyard(it);
    finish(&mut t);
    assert_eq!(life(&t, 0), 21);
}

#[test]
fn each_half_has_its_own_place() {
    let text = "Whenever you cycle Test It or cycle another card while Test It is on the battlefield, you gain 1 life.\nCycling {0}";
    let it = card("t_it", "Test It", "", "Enchantment", text);
    let other = card("t_other", "Test Other", "", "Enchantment", "Cycling {0}");
    let hand = ["t_it", "t_it", "t_other", "t_other"];
    let mut t = Table::new(&[bear(), it, other], &[&hand, &["t_bear"]]);
    t.main(1);
    let cycle = |t: &mut Table, id: &str| {
        let it = t.in_hand(ME, id);
        let all = offered(t, it);
        let a = all
            .iter()
            .find(|a| matches!(a, Action::BeginActivate { .. }));
        t.drv.step(ME, a.unwrap().clone()).unwrap();
        finish(t);
        life(t, 0)
    };
    assert_eq!(cycle(&mut t, "t_other"), 20);
    assert_eq!(cycle(&mut t, "t_it"), 21);
    // One in the graveyard doesn't count, one on the table does.
    t.play(ME, "t_it", vec![]);
    assert_eq!(cycle(&mut t, "t_other"), 22);
}

#[test]
fn where_each_of_these_works() {
    let all = [
        ("When Test It is milled, draw a card.", ZoneMask::GRAVEYARD),
        (
            "When Test It is put into a graveyard from anywhere, draw a card.",
            ZoneMask::GRAVEYARD,
        ),
        (
            "When the creature Test It haunts dies, draw a card.",
            ZoneMask::EXILE,
        ),
        ("When you cycle Test It, draw a card.", ZoneMask::ALL),
        (
            "At the beginning of your upkeep, if Test It is suspended, draw a card.",
            ZoneMask::EXILE,
        ),
        (
            "At the beginning of your upkeep, if Test It is in your graveyard, draw a card.",
            ZoneMask::GRAVEYARD,
        ),
        ("{1}, Discard Test It: Draw a card.", ZoneMask::HAND),
        (
            "{1}, Reveal Test It from your hand: Draw a card.",
            ZoneMask::HAND,
        ),
        (
            "Forecast — {1}, Reveal Test It from your hand: Draw a card.",
            ZoneMask::HAND,
        ),
        (
            "{1}, Exile Test It from your graveyard: Draw a card.",
            ZoneMask::GRAVEYARD,
        ),
        (
            "{1}: Return Test It from your graveyard to your hand.",
            ZoneMask::GRAVEYARD,
        ),
        (
            "{1}: Draw a card. Activate only if Test It is in your graveyard.",
            ZoneMask::GRAVEYARD,
        ),
        (
            "{1}, Exile a creature card from your graveyard: Draw a card.",
            ZoneMask::BATTLEFIELD,
        ),
        (
            "{1}: Return Test It to its owner's hand.",
            ZoneMask::BATTLEFIELD,
        ),
    ];
    for (text, zones) in all {
        let bundle =
            magic_compiler::compile_bundle(&[creature("t_it", "Test It", "2", text)], vec![]);
        let all = &bundle.unwrap().cards[0].faces[0].abilities;
        let works = all.iter().find_map(|a| match a {
            AbilityDef::Activated(a) => Some(a.activation_zones),
            AbilityDef::Triggered(t) => t.trigger.from_zones,
            _ => None,
        });
        assert_eq!(works, Some(zones), "{text}");
    }
}

#[test]
fn another_ones_death_takes_it_nowhere() {
    let text = "When another creature dies, put Test It on the bottom of its owner's library.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = Table::new(
        &[bear(), kill(), it],
        &[&["t_it", "t_bear", "t_kill"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let other = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(other)]);
    finish(&mut t);
    assert!(t.on_table(ME, "t_it").is_none() && t.in_graveyard(ME, "t_it").is_none());
}
