//! Effects that ask (`ask.rs`), played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{
    Action, ChoiceAnswer, ChoiceRequest, DecisionState, GameState, ObjectId, RngState,
};
use magic_ir::Zone;
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_ask", "Test Ask", "{0}", "Sorcery", text)
}

/// It resolves until it asks. With what else is on the table.
fn asks(text: &str, others: &[RawCardInput], hands: &[&[&str]]) -> Table {
    let mut cards = vec![bear(), spell(text)];
    cards.extend_from_slice(others);
    let mut t = Table::new(&cards, hands);
    t.main(1);
    for c in others {
        for _ in hands[0].iter().filter(|id| **id == c.oracle_id) {
            t.play(ME, &c.oracle_id, vec![]);
        }
    }
    t.play(ME, "t_ask", vec![]);
    t
}

fn state(t: &Table) -> &GameState {
    t.drv.session.state()
}

/// The top `n` cards, the top one first.
fn top(state: &GameState, n: usize) -> Vec<ObjectId> {
    let library = &state.player(ME).unwrap().library;
    library.iter().rev().take(n).copied().collect()
}

fn pick(id: ObjectId) -> ChoiceAnswer {
    ChoiceAnswer::PickObject { id }
}

fn next(id: ObjectId) -> ChoiceAnswer {
    ChoiceAnswer::OrderNext { id }
}

/// Any number to the bottom, and both parts in any order (CR 701.22a).
#[test]
fn scry() {
    let mut t = asks("Scry 4.", &[], &[&["t_ask"], &["t_bear"]]);
    let cards = top(state(&t), 4);
    let [a, b, c, d] = cards[..] else {
        panic!("four cards")
    };
    t.say(pick(a));
    t.say(pick(c));
    t.say(ChoiceAnswer::DonePicking);
    t.say(next(d));
    assert_eq!(top(state(&t), 2), [d, b]);
    let library = &state(&t).player(ME).unwrap().library;
    assert_eq!(library[..2], [c, a], "the last one at the very bottom");
}

/// Two effects would exile it instead: whoever owns it chooses one (CR 616.1), for each card.
#[test]
fn a_replacement_in_the_middle() {
    let rest = card(
        "t_rest",
        "Test Rest",
        "{0}",
        "Enchantment",
        "If a card or token would be put into a graveyard from anywhere, exile it instead.",
    );
    let mut t = asks(
        "Surveil 2.",
        &[rest],
        &[&["t_ask", "t_rest", "t_rest"], &["t_bear"]],
    );
    let cards = top(state(&t), 2);
    for &id in &cards {
        t.say(pick(id));
    }
    // One for each card surveiled, and one for the sorcery itself.
    for _ in 0..3 {
        t.say(ChoiceAnswer::PickReplacement { index: 1 });
    }
    let me = state(&t).player(ME).unwrap();
    assert!(me.graveyard.is_empty());
    assert_eq!(me.exile.len(), 3);
    assert!(state(&t).stack().is_empty());
}

/// Whoever is asked leaves: the others play on.
#[test]
fn whoever_is_asked_leaves() {
    let mut t = asks("Scry 2.", &[], &[&["t_ask"], &["t_bear"], &["t_bear"]]);
    t.drv.step(ME, Action::Concede).unwrap();
    assert!(state(&t).player(ME).unwrap().lost);
    assert!(state(&t).stack().is_empty());
    assert_eq!(t.drv.decision(), DecisionState::Priority);
    assert_eq!(t.drv.session.current_actor(), Some(THEM));
}

/// What a player may not know is a guess in the copy that's played on, also when the step runs
/// again from its start. The question stays the same, and what was picked for it.
#[test]
fn a_guess_at_the_game() {
    let mut t = asks("Scry 3. Draw a card.", &[], &[&["t_ask"], &["t_bear"]]);
    let cards = top(state(&t), 3);
    t.say(pick(cards[0]));
    let real = state(&t).clone();
    let mut guess = real.determinize(ME, &mut RngState::splitmix64(5));
    assert_eq!(guess.pending_prompt(), real.pending_prompt());
    let who = |s: &GameState, id| s.object(id).unwrap().card_def;
    for &id in &cards {
        assert_eq!(who(&guess, id), who(&real, id), "I've seen these");
    }
    let legal = magic_engine::legal_choice_actions(&guess, ME);
    assert!(!legal.contains(&Action::Answer {
        prompt_id: guess.pending_prompt().unwrap().prompt_id,
        answer: pick(cards[0]),
    }));
    let hers = |s: &GameState| -> Vec<_> {
        let p = s.player(THEM).unwrap();
        p.hand
            .iter()
            .chain(&p.library)
            .map(|&id| who(s, id))
            .collect()
    };
    let prompt_id = guess.pending_prompt().unwrap().prompt_id;
    let guessed = hers(&guess);
    let done = ChoiceAnswer::DonePicking;
    magic_engine::apply_choice_answer(&mut guess, ME, prompt_id, done).unwrap();
    assert_eq!(hers(&guess), guessed, "and it isn't found out later");
    let DecisionState::Prompt {
        request: ChoiceRequest::OrderObjects { objects, .. },
    } = guess.decision()
    else {
        panic!("what goes on top?")
    };
    assert_eq!(objects, &cards[1..]);
}

/// A game that is saved while someone thinks goes on from there.
#[test]
fn saved_while_asked() {
    let mut t = asks("Surveil 1. Draw a card.", &[], &[&["t_ask"], &["t_bear"]]);
    let card = top(state(&t), 1)[0];
    let saved = serde_json::to_string(&state(&t).to_snapshot()).unwrap();
    let mut state = GameState::from_snapshot(t.db.clone(), serde_json::from_str(&saved).unwrap());
    let prompt_id = state.pending_prompt().unwrap().prompt_id;
    magic_engine::apply_choice_answer(&mut state, ME, prompt_id, pick(card)).unwrap();
    t.say(pick(card));
    let drawn = |s: &GameState| s.player(ME).unwrap().hand.clone();
    assert_eq!(drawn(&state), drawn(t.drv.session.state()));
    let me = state.player(ME).unwrap();
    assert_eq!(me.graveyard.len(), 2);
    assert_eq!(state.object(me.graveyard[0]).unwrap().zone, Zone::Graveyard);
}

/// What happened before the question is told once, although it happens again.
#[test]
fn told_once() {
    let text = "Draw a card. Look at the top two cards of your library, then put them back in any order. You may shuffle.";
    let mut t = Table::new(&[bear(), spell(text)], &[&["t_ask"], &["t_bear"]]);
    t.main(1);
    t.drv.session.watch(true);
    t.play(ME, "t_ask", vec![]);
    t.finish();
    let events = t.drv.session.take_happened();
    let count = |what: &str| {
        let all = events.iter().flat_map(|h| &h.events);
        all.filter(|e| format!("{:?}", e.kind).starts_with(what))
            .count()
    };
    assert_eq!(count("DrawCard"), 1);
    assert_eq!(count("LibraryShuffled"), 1);
}
