//! Madness, suspend, split second and ninjutsu: cast at another moment than usual, or by nobody for a moment.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId, SpecialActionKind, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn dear(id: &str, type_line: &str, text: &str) -> RawCardInput {
    RawCardInput {
        mana_cost: "{9}".into(),
        ..free(id, type_line, text)
    }
}

/// Everybody passes. What's asked is answered with a card or yes if `take`, else with nothing or no.
fn go_on(t: &mut Table, take: bool, until: impl Fn(&Table) -> bool) {
    for _ in 0..400 {
        if until(t) {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::Concede | Action::CancelCast));
        let no = |a: &Action| {
            use ChoiceAnswer::{DonePicking, YesNo};
            let no = |a: &ChoiceAnswer| matches!(a, DonePicking | YesNo { value: false });
            matches!(a, Action::Answer { answer, .. } if no(answer))
        };
        let pass = legal.iter().position(|a| {
            use Action::{ConfirmAttackers, ConfirmBlockers, PassPriority};
            matches!(a, PassPriority | ConfirmAttackers | ConfirmBlockers)
        });
        let at = pass.or_else(|| legal.iter().position(|a| no(a) != take));
        let act = legal.swap_remove(at.unwrap_or(0));
        t.drv.step(who, act).unwrap();
    }
    panic!("it never happened");
}

fn quiet(t: &Table) -> bool {
    matches!(t.drv.decision(), DecisionState::Priority) && t.drv.session.state().stack().is_empty()
}

fn exiled(t: &Table) -> Vec<ObjectId> {
    t.drv.session.state().player(ME).unwrap().exile.to_vec()
}

fn suspends(t: &Table) -> Vec<Action> {
    let mut all = t.drv.session.legal_actions(ME);
    all.retain(|a| {
        matches!(
            a,
            Action::SpecialAction {
                kind: SpecialActionKind::Suspend { .. }
            }
        )
    });
    let mut seen = Vec::new();
    all.retain(|a| {
        let Action::SpecialAction {
            kind: SpecialActionKind::Suspend { object, .. },
        } = a
        else {
            return false;
        };
        let card = t.drv.session.state().object(*object).unwrap().card_def;
        let new = !seen.contains(&card);
        seen.push(card);
        new
    });
    all
}

fn time_on(t: &Table, card: ObjectId) -> u32 {
    let state = t.drv.session.state();
    let time = state.db().counter_id("time").unwrap();
    state.counter_count(card, time)
}

#[test]
fn madness_is_cast_or_ends_up_in_the_graveyard() {
    let it = dear("t_it", "Sorcery", "You gain 4 life.\nMadness {0}");
    let loot = free("t_loot", "Sorcery", "Discard a card.");
    for take in [true, false] {
        let mut t = Table::new(
            &[bear(), it.clone(), loot.clone()],
            &[&["t_loot", "t_it"], &["t_bear"]],
        );
        t.main(1);
        t.cast(ME, "t_loot", vec![]);
        go_on(&mut t, take, |t| {
            quiet(t) && t.in_graveyard(ME, "t_it").is_some()
        });
        assert_eq!(t.life(ME), if take { 24 } else { 20 });
        assert!(exiled(&t).is_empty());
    }
}

/// "Madness—{0}, Pay 3 life": all of it.
#[test]
fn madness_with_a_price_in_life() {
    let it = dear(
        "t_it",
        "Sorcery",
        "You gain 4 life.\nMadness—{0}, Pay 3 life.",
    );
    let loot = free("t_loot", "Sorcery", "Discard a card.");
    let mut t = Table::new(&[bear(), it, loot], &[&["t_loot", "t_it"], &["t_bear"]]);
    t.main(1);
    t.cast(ME, "t_loot", vec![]);
    go_on(&mut t, true, |t| {
        quiet(t) && t.in_graveyard(ME, "t_it").is_some()
    });
    assert_eq!(t.life(ME), 21);
}

/// "Madness {3}" is three mana, and not twice that.
#[test]
fn madness_is_paid_once() {
    let it = dear("t_it", "Sorcery", "You gain 4 life.\nMadness {3}");
    let loot = free("t_loot", "Sorcery", "Discard a card.");
    let hands: [&[&str]; 2] = [&["t_mana", "t_loot", "t_it"], &["t_bear"]];
    let mut t = Table::new(&[bear(), mana(), it, loot], &hands);
    t.main(1);
    t.mana(ME);
    t.cast(ME, "t_loot", vec![]);
    go_on(&mut t, true, |t| {
        quiet(t) && t.in_graveyard(ME, "t_it").is_some()
    });
    assert_eq!(t.life(ME), 24);
}

/// Discarding it is still discarding, and "if its madness cost was paid" is about that.
#[test]
fn madness_was_paid() {
    let it = dear(
        "t_it",
        "Creature — Vampire",
        "Madness {0}\nWhen this creature enters, if its madness cost was paid, you gain 5 life.",
    );
    let see = free(
        "t_see",
        "Enchantment",
        "Whenever you discard a card, you gain 1 life.",
    );
    let loot = free("t_loot", "Sorcery", "Discard a card.");
    let mut t = Table::new(
        &[bear(), it, see, loot],
        &[&["t_see", "t_loot", "t_it"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_see", vec![]);
    t.cast(ME, "t_loot", vec![]);
    go_on(&mut t, true, |t| {
        quiet(t) && t.on_table(ME, "t_it").is_some()
    });
    assert_eq!(t.life(ME), 26);
}

/// Put into the graveyard from hand without discarding, or milled: madness has nothing to do with it.
#[test]
fn madness_needs_a_discard() {
    let it = free("t_it", "Creature — Vampire", "Madness {0}");
    let mut t = Table::new(&[bear(), it, kill()], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let vampire = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(vampire)]);
    assert!(t.in_graveyard(ME, "t_it").is_some());
}

#[test]
fn suspended_and_then_cast_with_haste() {
    let it = dear("t_it", "Creature — Dragon", "Suspend 2—{0}");
    let hasty = dear("t_hasty", "Creature — Orc", "Haste");
    let mut t = Table::with_others(&[bear(), it], &[hasty], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    let way = suspends(&t).pop().expect("it can be suspended");
    t.drv.step(ME, way).unwrap();
    let card = exiled(&t)[0];
    assert_eq!(time_on(&t, card), 2);
    assert!(t.drv.session.state().stack().is_empty());
    let turn = |t: &Table| t.drv.session.state().turn_number();
    go_on(&mut t, true, |t| {
        turn(t) == 3 && t.drv.session.state().phase() == GamePhase::Main1
    });
    assert_eq!(time_on(&t, card), 1);
    go_on(&mut t, true, |t| {
        turn(t) == 5 && t.drv.session.state().phase() == GamePhase::Main1
    });
    let dragon = t.on_table(ME, "t_it").expect("it was cast");
    let theirs = t.life(THEM);
    t.attack(&[dragon]);
    go_on(&mut t, true, |t| {
        t.drv.session.state().phase() == GamePhase::Main2
    });
    assert_eq!(t.life(THEM), theirs - 3);
    assert!(exiled(&t).is_empty());
}

/// Whoever doesn't cast it leaves it in exile for good.
#[test]
fn suspended_and_not_cast() {
    let it = dear("t_it", "Sorcery", "You gain 4 life.\nSuspend 1—{0}");
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    let way = suspends(&t).pop().unwrap();
    t.drv.step(ME, way).unwrap();
    let turn = |t: &Table| t.drv.session.state().turn_number();
    go_on(&mut t, false, |t| turn(t) == 7);
    assert_eq!((t.life(ME), exiled(&t).len()), (20, 1));
}

/// A sorcery only when a sorcery could be cast, and never while there's split second.
#[test]
fn when_it_can_be_suspended() {
    let slow = dear("t_slow", "Sorcery", "You gain 4 life.\nSuspend 1—{0}");
    let fast = dear("t_fast", "Instant", "You gain 4 life.\nSuspend 1—{0}");
    let filler = free("t_filler", "Instant", "You gain 1 life.");
    let split = free("t_split", "Instant", "Split second\nYou gain 1 life.");
    let hand: &[&str] = &["t_slow", "t_fast", "t_filler", "t_split"];
    let mut t = Table::new(&[bear(), slow, fast, filler, split], &[hand, &["t_filler"]]);
    t.main(1);
    assert_eq!(suspends(&t).len(), 2);
    t.cast(ME, "t_filler", vec![]);
    assert_eq!(suspends(&t).len(), 1);
    t.settle();
    t.cast(ME, "t_split", vec![]);
    assert!(suspends(&t).is_empty());
}

#[test]
fn nobody_answers_split_second() {
    let split = free("t_split", "Instant", "Split second\nYou gain 1 life.");
    let filler = free("t_filler", "Instant", "You gain 1 life.");
    let tool = free("t_tool", "Artifact", "{0}: You gain 1 life.\n{T}: Add {G}.");
    let mut t = Table::new(
        &[bear(), split, filler, tool],
        &[&["t_tool", "t_split", "t_filler"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_tool", vec![]);
    let (tool, filler) = (t.on_table(ME, "t_tool").unwrap(), t.in_hand(ME, "t_filler"));
    assert!(!t.offered(ME, filler).is_empty() && t.offered(ME, tool).len() == 2);
    t.cast(ME, "t_split", vec![]);
    assert!(t.offered(ME, filler).is_empty());
    assert!(matches!(t.offered(ME, tool)[..], [Action::TapMana { .. }]));
    t.settle();
    assert!(!t.offered(ME, filler).is_empty());
}

/// "Suspend X—{X}{G}. X can't be 0."
#[test]
fn suspended_for_x() {
    let it = dear(
        "t_it",
        "Sorcery",
        "You gain 4 life.\nSuspend X—{X}. X can't be 0.",
    );
    let hand: &[&str] = &["t_it", "t_mana"];
    let mut t = Table::new(&[bear(), it, mana()], &[hand, &["t_bear"]]);
    t.main(1);
    assert!(suspends(&t).is_empty(), "X would be 0");
    t.mana(ME);
    let way = suspends(&t).pop().unwrap();
    t.drv.step(ME, way).unwrap();
    let DecisionState::Prompt { .. } = t.drv.decision() else {
        panic!("{:?}", t.drv.decision());
    };
    t.say(ChoiceAnswer::PickNumber { value: 2 });
    assert_eq!(time_on(&t, exiled(&t)[0]), 2);
}

/// CR 702.49: an unblocked attacker goes back to hand for it, and it attacks the same player.
#[test]
fn ninjutsu() {
    let it = dear("t_it", "Creature — Ninja", "Ninjutsu {0}");
    let hand: &[&str] = &["t_it", "t_bear"];
    let mut t = Table::new(&[bear(), it], &[hand, &["t_bear"]]);
    t.main(1);
    let card = t.in_hand(ME, "t_it");
    t.play(ME, "t_bear", vec![]);
    t.main(3);
    assert!(t.offered(ME, card).is_empty(), "nothing attacks");
    let first = t.on_table(ME, "t_bear").unwrap();
    t.attack(&[first]);
    assert!(t.offered(ME, card).is_empty(), "nobody could block yet");
    let block = |t: &Table| quiet(t) && t.drv.session.state().phase() == GamePhase::DeclareBlockers;
    go_on(&mut t, true, block);
    let theirs = t.life(THEM);
    let way = t.offered(ME, card).pop().expect("the bear isn't blocked");
    t.drv.step(ME, way).unwrap();
    go_on(&mut t, true, |t| {
        quiet(t) && t.on_table(ME, "t_it").is_some()
    });
    let ninja = t.on_table(ME, "t_it").unwrap();
    assert!(t.tapped(ninja) && t.on_table(ME, "t_bear").is_none());
    go_on(&mut t, true, |t| {
        t.drv.session.state().phase() == GamePhase::Main2
    });
    assert_eq!(t.life(THEM), theirs - 3);
}

/// These from my hand on top of my library, the first one at the very top.
fn on_top(t: &mut Table, ids: &[&str]) {
    for id in ids.iter().rev() {
        t.cast(ME, "t_top", vec![]);
        t.settle();
        let id = t.in_hand(ME, id);
        t.say(ChoiceAnswer::PickObject { id });
        t.finish();
    }
}

fn top() -> RawCardInput {
    let text = "Put a card from your hand on top of your library.";
    free("t_top", "Instant", text)
}

fn some_mana() -> RawCardInput {
    free("t_mana", "Sorcery", "Add {C}{C}{C}.")
}

fn draw_a_card() -> RawCardInput {
    free("t_draw", "Sorcery", "Draw a card.")
}

/// Revealed or not, as the player likes. Only the player is asked, and nobody else hears about it.
#[test]
fn a_miracle_is_cast_as_it_is_drawn() {
    let it = dear("t_it", "Sorcery", "You gain 4 life.\nMiracle {0}");
    for take in [true, false] {
        let cards = [bear(), top(), it.clone(), draw_a_card()];
        let hand = ["t_draw", "t_top", "t_it"];
        let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        on_top(&mut t, &["t_it"]);
        t.cast(ME, "t_draw", vec![]);
        go_on(&mut t, take, |t| {
            matches!(t.drv.decision(), DecisionState::Prompt { .. })
        });
        assert_eq!(t.drv.session.current_actor(), Some(ME));
        let asked = |who| {
            let view = t.drv.session.view_model(Some(who));
            serde_json::to_string(&view.prompt).unwrap()
        };
        assert!(asked(ME).contains("Test t_it"));
        assert!(!asked(magic_engine::PlayerId(1)).contains("Test t_it"));
        go_on(&mut t, take, quiet);
        assert_eq!(t.life(ME), if take { 24 } else { 20 });
        assert_eq!(t.in_graveyard(ME, "t_it").is_none(), !take);
    }
}

#[test]
fn a_miracle_is_the_first_card_of_the_turn() {
    let it = dear("t_it", "Sorcery", "You gain 4 life.\nMiracle {0}");
    let two = free("t_draw", "Sorcery", "Draw two cards.");
    let mut t = Table::new(
        &[bear(), top(), it, two],
        &[&["t_draw", "t_top", "t_top", "t_bear", "t_it"], &["t_bear"]],
    );
    t.main(1);
    on_top(&mut t, &["t_bear", "t_it"]);
    t.cast(ME, "t_draw", vec![]);
    go_on(&mut t, true, quiet);
    assert_eq!(t.life(ME), 20);
}

/// The draw of the turn is a draw like any other.
#[test]
fn a_miracle_in_the_draw_step() {
    let it = dear("t_it", "Sorcery", "You gain 4 life.\nMiracle {0}");
    let mut t = Table::new(&[bear(), top(), it], &[&["t_top", "t_it"], &["t_bear"]]);
    t.main(2);
    while t.drv.session.current_actor() != Some(ME) {
        t.drv.pass_priority();
    }
    on_top(&mut t, &["t_it"]);
    go_on(&mut t, true, |t| {
        t.drv.session.state().turn_number() == 3
            && t.drv.session.state().phase() == GamePhase::Main1
    });
    assert_eq!(t.life(ME), 24);
}

#[test]
fn x_is_chosen_for_a_miracle() {
    let it = RawCardInput {
        mana_cost: "{X}{9}".into(),
        ..free("t_it", "Sorcery", "You gain X life.\nMiracle {X}")
    };
    let land = some_mana();
    let cards = [bear(), top(), it, draw_a_card(), land];
    let hand = ["t_draw", "t_mana", "t_top", "t_it"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    on_top(&mut t, &["t_it"]);
    t.play(ME, "t_mana", vec![]);
    t.cast(ME, "t_draw", vec![]);
    go_on(&mut t, true, quiet);
    assert!(t.in_graveyard(ME, "t_it").is_some());
}

/// "Each creature card in your hand has miracle", for less than it says on it.
#[test]
fn a_miracle_that_is_given() {
    let gives = free(
        "t_gives",
        "Enchantment",
        "Each creature card in your hand has miracle. Its miracle cost is equal to its mana cost reduced by {4}.",
    );
    let it = RawCardInput {
        mana_cost: "{4}".into(),
        ..free("t_it", "Creature — Bear", "")
    };
    let cards = [bear(), top(), it, draw_a_card(), gives];
    let hand = ["t_draw", "t_gives", "t_top", "t_it"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    on_top(&mut t, &["t_it"]);
    t.play(ME, "t_gives", vec![]);
    t.cast(ME, "t_draw", vec![]);
    go_on(&mut t, true, quiet);
    assert!(t.on_table(ME, "t_it").is_some());
}

#[test]
fn foretell_that_is_given() {
    let gives = free(
        "t_gives",
        "Enchantment",
        "Each nonland card in your hand without foretell has foretell. Its foretell cost is equal to its mana cost reduced by {2}.",
    );
    let mut t = Table::new(
        &[bear(), gives, some_mana()],
        &[&["t_gives", "t_bear", "t_mana"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_mana", vec![]);
    t.play(ME, "t_gives", vec![]);
    let foretell = |a: &Action| {
        let Action::SpecialAction { kind } = a else {
            return false;
        };
        matches!(kind, SpecialActionKind::Foretell { .. })
    };
    t.drv.advance_to(1, GamePhase::Main1, 4);
    assert!(t.drv.session.legal_actions(ME).iter().any(foretell));
}

/// "To target player and each creature that player controls": as much to each of them.
#[test]
fn as_much_to_everything_of_theirs() {
    let wave = free(
        "t_wave",
        "Sorcery",
        "This spell deals 2 damage to target player or planeswalker and each creature that player or that planeswalker's controller controls.",
    );
    let small = free("t_small", "Creature — Bear", "Flash");
    let small = RawCardInput {
        toughness: Some("2".into()),
        ..small
    };
    let mut t = Table::new(
        &[bear(), wave, small],
        &[&["t_wave", "t_small"], &["t_small"]],
    );
    t.main(1);
    t.play(ME, "t_small", vec![]);
    t.drv.pass_priority();
    let them = magic_engine::PlayerId(1);
    t.play(them, "t_small", vec![]);
    t.main(1);
    t.cast(ME, "t_wave", vec![TargetRef::Player { id: them }]);
    go_on(&mut t, true, quiet);
    assert_eq!(t.life(them), 18);
    assert!(t.on_table(them, "t_small").is_none());
    assert!(t.on_table(ME, "t_small").is_some());
}
