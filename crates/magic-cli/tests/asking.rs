//! Effects that ask (`ask.rs`), played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{
    Action, ChoiceAnswer, ChoiceRequest, DecisionState, GameState, ObjectId, PlayerId, RngState,
    TargetRef,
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

/// Exiles what would go to a graveyard. It matters which of two does: each brings back its own.
fn rest() -> RawCardInput {
    card(
        "t_rest",
        "Test Rest",
        "{0}",
        "Enchantment",
        "If a card or token would be put into a graveyard from anywhere, exile it instead.\nAt the \
         beginning of your upkeep, put all creature cards exiled with this enchantment onto the \
         battlefield under your control.",
    )
}

/// Two effects would exile it instead: whoever owns it chooses one (CR 616.1), for each card.
#[test]
fn a_replacement_in_the_middle() {
    let mut t = asks(
        "Surveil 2.",
        &[rest()],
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

fn asked(t: &Table) -> (PlayerId, ChoiceRequest) {
    let DecisionState::Prompt { request } = t.drv.decision() else {
        panic!("nobody is asked: {:?}", t.drv.decision());
    };
    (t.drv.session.current_actor().unwrap(), request)
}

/// Everyone chooses before anything goes, and it all goes together (CR 101.4).
#[test]
fn each_player_at_once() {
    let widow = creature(
        "t_widow",
        "Test Widow",
        "2",
        "Whenever another creature dies, you gain 1 life.",
    );
    let text = "Each player sacrifices a creature.";
    let cards = [bear(), widow, spell(text)];
    let mine = ["t_ask", "t_widow", "t_bear"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear", "t_widow"]]);
    t.main(1);
    t.play(ME, "t_widow", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_widow", vec![]);
    t.main(3);
    t.play(ME, "t_ask", vec![]);
    let my_widow = t.on_table(ME, "t_widow").unwrap();
    assert_eq!(asked(&t).0, ME);
    t.say(pick(my_widow));
    assert!(t.on_table(ME, "t_widow").is_some(), "she hasn't chosen yet");
    assert_eq!(asked(&t).0, THEM);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.say(pick(theirs));
    t.settle();
    assert!(t.on_table(ME, "t_widow").is_none() && t.on_table(THEM, "t_bear").is_none());
    // Mine saw hers die, although it went at the same time. The one that's left saw both.
    assert_eq!((t.life(ME), t.life(THEM)), (21, 22));

    let mut t = asks(
        "Each player discards a card.",
        &[],
        &[&["t_ask", "t_bear", "t_bear"], &["t_bear", "t_bear"]],
    );
    let (hand, theirs) = (t.hand(ME), t.hand(THEM));
    let one = t.in_hand(ME, "t_bear");
    t.say(pick(one));
    assert_eq!(t.hand(ME), hand);
    let one = t.in_hand(THEM, "t_bear");
    t.say(pick(one));
    assert_eq!((t.hand(ME), t.hand(THEM)), (hand - 1, theirs - 1));
}

/// What was looked at stays in sight while something else is decided about it.
#[test]
fn still_in_sight() {
    let text = "Look at the top three cards of your library. Put one of them into your hand and the rest into your graveyard.";
    let mut t = asks(
        text,
        &[rest()],
        &[&["t_ask", "t_rest", "t_rest"], &["t_bear"]],
    );
    let cards = top(state(&t), 3);
    t.say(pick(cards[0]));
    assert!(matches!(
        asked(&t).1,
        ChoiceRequest::ChooseReplacement { .. }
    ));
    for &id in &cards[1..] {
        assert!(magic_engine::is_object_visible_to(state(&t), id, Some(ME)));
        assert!(!magic_engine::is_object_visible_to(
            state(&t),
            id,
            Some(THEM)
        ));
    }
    // Both of them, and the sorcery.
    for _ in 0..3 {
        t.say(ChoiceAnswer::PickReplacement { index: 0 });
    }
    assert_eq!(state(&t).player(ME).unwrap().exile.len(), 3);
}

/// With a bear on the table, and the sorcery aimed at it.
fn on_a_bear(text: &str) -> (Table, ObjectId) {
    let hands: [&[&str]; 2] = [&["t_ask", "t_bear", "t_bear"], &["t_bear"]];
    let mut t = Table::new(&[bear(), spell(text)], &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_ask", vec![object(it)]);
    (t, it)
}

// The engine used to decide all of these by itself.

/// No land on top: it gets a counter, and the card may go (CR 701.44a).
#[test]
fn explore() {
    for goes in [true, false] {
        let (mut t, bear) = on_a_bear("Target creature you control explores.");
        let library = state(&t).player(ME).unwrap().library.len();
        t.say(ChoiceAnswer::YesNo { value: goes });
        assert_eq!(t.size(bear), (3, 3));
        let left = state(&t).player(ME).unwrap().library.len();
        assert_eq!(left, library - usize::from(goes));
    }
}

/// Which card goes, and it's drawn like any other (CR 701.50a).
#[test]
fn connive() {
    let (mut t, bear) = on_a_bear("Target creature you control connives.");
    let other = t.in_hand(ME, "t_bear");
    assert!(matches!(
        asked(&t).1,
        ChoiceRequest::ChooseObjects { min: 1, max: 1, .. }
    ));
    t.say(pick(other));
    assert_eq!(t.size(bear), (3, 3), "a bear isn't a land");
    assert!(t.in_graveyard(ME, "t_bear").is_some());
}

/// One of those with the least toughness (CR 701.39a).
#[test]
fn bolster() {
    let big = creature("t_big", "Test Big", "9", "");
    let hand = ["t_ask", "t_bear", "t_bear", "t_big"];
    let mut t = Table::new(&[bear(), big, spell("Bolster 2.")], &[&hand, &["t_bear"]]);
    t.main(1);
    for id in &hand[1..] {
        t.play(ME, id, vec![]);
    }
    t.play(ME, "t_ask", vec![]);
    let bears = t.all(ME, "t_bear");
    t.say(pick(bears[1]));
    assert_eq!((t.size(bears[0]), t.size(bears[1])), ((2, 2), (4, 4)));
}

/// Everyone says how many, not only the first one.
#[test]
fn up_to_two_cards_each() {
    let text = "Each player may draw up to two cards.";
    let mut t = asks(text, &[], &[&["t_ask"], &["t_bear"]]);
    let (mine, hers) = (t.hand(ME), t.hand(THEM));
    while let (_, ChoiceRequest::YesNo { .. }) = asked(&t) {
        t.say(ChoiceAnswer::YesNo { value: true });
    }
    t.say(ChoiceAnswer::PickNumber { value: 1 });
    t.finish();
    assert_eq!(t.hand(ME), mine + 1);
    assert!(t.hand(THEM) <= hers + 2);
}

/// Everyone from their own hand, not only the first one.
#[test]
fn each_player_exiles_a_card() {
    let text = "Exile target creature. Each player exiles a card from their hand.";
    let (mut t, _) = on_a_bear(text);
    let (mine, hers) = (t.hand(ME), t.hand(THEM));
    assert_eq!(asked(&t).0, ME);
    let one = t.in_hand(ME, "t_bear");
    t.say(pick(one));
    assert_eq!(asked(&t).0, THEM);
    t.finish();
    assert_eq!((t.hand(ME), t.hand(THEM)), (mine - 1, hers - 1));
}

/// "Third from the top" isn't on top.
#[test]
fn where_in_the_library() {
    let text = "Put target creature into its owner's library third from the top.";
    let mut t = Table::new(&[bear(), spell(text)], &[&["t_ask", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let above = top(state(&t), 2);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_ask", vec![object(bear)]);
    let now = top(state(&t), 3);
    assert_eq!(now[..2], above);
    assert_eq!(state(&t).object(now[2]).unwrap().card_def, t.def("t_bear"));
}

/// Two effects that could both apply to the second of three: nothing of the rest is lost.
#[test]
fn all_of_them_go() {
    let text = "Destroy all creatures.";
    let hand = ["t_ask", "t_bear", "t_bear", "t_bear", "t_rest", "t_rest"];
    let mut t = Table::new(&[bear(), rest(), spell(text)], &[&hand, &["t_bear"]]);
    t.main(1);
    for id in &hand[1..] {
        t.play(ME, id, vec![]);
    }
    t.play(ME, "t_ask", vec![]);
    while let DecisionState::Prompt { .. } = t.drv.decision() {
        t.say(ChoiceAnswer::PickReplacement { index: 0 });
    }
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert_eq!(state(&t).player(ME).unwrap().exile.len(), 4);
}

/// A counter that can't get there stays where it is (CR 122.5).
#[test]
fn a_counter_moves_or_stays() {
    let text = "Test Graft enters with two +1/+1 counters on it.\nWhenever another creature enters, you may move a +1/+1 counter from Test Graft onto that creature.";
    let graft = creature("t_graft", "Test Graft", "0", text);
    let hands: [&[&str]; 2] = [&["t_graft", "t_bear"], &["t_bear"]];
    let mut t = Table::new(&[bear(), graft], &hands);
    t.main(1);
    t.play(ME, "t_graft", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.say(ChoiceAnswer::YesNo { value: true });
    let one = |t: &Table, id: &str| t.size(t.on_table(ME, id).unwrap());
    assert_eq!((one(&t, "t_graft"), one(&t, "t_bear")), ((1, 1), (3, 3)));
}

/// Somebody else's library: you look, and it stays theirs.
#[test]
fn at_somebody_elses_library() {
    let hers = |t: &Table| {
        let library = &state(t).player(THEM).unwrap().library;
        let top: Vec<ObjectId> = library.iter().rev().take(3).copied().collect();
        top
    };
    let play = |text: &str| {
        let hands: [&[&str]; 2] = [&["t_ask"], &["t_bear"]];
        let mut t = Table::new(&[bear(), spell(text)], &hands);
        t.main(1);
        let before = (hers(&t), t.hand(ME));
        t.play(ME, "t_ask", vec![TargetRef::Player { id: THEM }]);
        (t, before.0, before.1)
    };
    let (mut t, cards, _) = play(
        "Look at the top three cards of target player's library, then put them back in any order.",
    );
    t.say(next(cards[2]));
    t.say(next(cards[0]));
    assert_eq!(hers(&t), [cards[2], cards[0], cards[1]]);

    let (t, cards, hand) = play("Look at the top card of target player's library.");
    assert_eq!((hers(&t), t.hand(ME)), (cards.clone(), hand - 1));
    assert!(magic_engine::is_object_visible_to(
        state(&t),
        cards[0],
        Some(ME)
    ));
}

/// "Any number" isn't one, and "that many" is how many were found.
#[test]
fn search_for_any_number() {
    let text = "Search your library for any number of creature cards, exile them, then create that many 1/1 white Soldier creature tokens. Then shuffle.";
    let mut t = asks(text, &[], &[&["t_ask", "t_bear"], &["t_bear"]]);
    let (
        _,
        ChoiceRequest::ChooseObjects {
            candidates, max, ..
        },
    ) = asked(&t)
    else {
        panic!("which ones?")
    };
    assert_eq!(
        (usize::from(max), candidates.len()),
        (2, 2),
        "all there are"
    );
    for &id in &candidates {
        t.say(pick(id));
    }
    assert_eq!(state(&t).player(ME).unwrap().exile.len(), 2);
    assert_eq!(t.tokens(ME), 2);
}

/// The whole spell used to do nothing.
#[test]
fn shuffle_your_library() {
    let mut t = Table::new(
        &[bear(), spell("Shuffle your library.")],
        &[&["t_ask", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.drv.session.watch(true);
    let before = top(state(&t), 6);
    t.play(ME, "t_ask", vec![]);
    let happened = t.drv.session.take_happened();
    let shuffled = |e: &&magic_engine::AtomicEvent| {
        matches!(
            e.kind,
            magic_engine::AtomicEventKind::LibraryShuffled { .. }
        )
    };
    let events = happened.iter().flat_map(|h| &h.events);
    assert_eq!(events.filter(shuffled).count(), 1);
    assert_ne!(top(state(&t), 6), before);
}

/// The card is on top after shuffling, and not shuffled in (CR 701.24).
#[test]
fn a_tutor_puts_it_on_top() {
    let text = "Search your library for a card, then shuffle and put that card on top.";
    let mut t = asks(text, &[], &[&["t_ask", "t_bear"], &["t_bear"]]);
    let (_, ChoiceRequest::ChooseObjects { candidates, .. }) = asked(&t) else {
        panic!("which one?")
    };
    let one = candidates[candidates.len() / 2];
    t.say(pick(one));
    assert_eq!(top(state(&t), 1), [one]);
    assert!(magic_engine::is_object_visible_to(state(&t), one, Some(ME)));
    assert!(!magic_engine::is_object_visible_to(
        state(&t),
        one,
        Some(THEM)
    ));
}

/// "Up to X" with an X of 0 looks for nothing, so nobody is asked.
#[test]
fn search_for_none() {
    let text = "Search your library for up to X cards, where X is the number of Goblins you control, put those cards into your hand, then shuffle.";
    let t = asks(text, &[], &[&["t_ask", "t_bear"], &["t_bear"]]);
    let asking = state(&t).pending_prompt();
    assert!(asking.is_none_or(|p| !matches!(p.request, ChoiceRequest::ChooseObjects { .. })));
}

fn land(id: &str, name: &str) -> RawCardInput {
    card(id, name, "", &format!("Basic Land — {name}"), "")
}

/// Somebody with this spell, and Forests and Plains in the library.
fn among_lands(text: &str) -> Table {
    let all = [
        spell(text),
        land("t_forest", "Forest"),
        land("t_plains", "Plains"),
        bear(),
    ];
    let mine = ["t_ask", "t_forest", "t_forest", "t_plains", "t_plains"];
    let mut t = Table::new(&all, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_ask", vec![]);
    t
}

/// The names of what can be found now.
fn to_find(t: &Table) -> Vec<(ObjectId, String)> {
    let (_, ChoiceRequest::ChooseObjects { candidates, .. }) = asked(t) else {
        panic!("which one?")
    };
    let name = |&id: &ObjectId| {
        let card = t.db.get(state(t).object(id).unwrap().card_def).unwrap();
        (id, card.name.clone())
    };
    candidates.iter().map(name).collect()
}

/// "A Forest card and a Plains card": one of each, and they enter together.
#[test]
fn search_for_one_of_each() {
    let mut t = among_lands(
        "Search your library for a Forest card and a Plains card, put them onto the battlefield tapped, then shuffle.",
    );
    for kind in ["Forest", "Plains"] {
        let found = to_find(&t);
        assert!(found.iter().all(|(_, name)| name == kind), "{found:?}");
        assert!(state(&t).player(ME).unwrap().battlefield.is_empty());
        t.say(pick(found[0].0));
    }
    assert_eq!((t.count(ME, "t_forest"), t.count(ME, "t_plains")), (1, 1));
}

/// "That share a land type": the second goes with the first.
#[test]
fn search_for_two_of_a_kind() {
    let mut t = among_lands(
        "Search your library for up to two basic land cards that share a land type, put them onto the battlefield tapped, then shuffle.",
    );
    let first = to_find(&t);
    assert!(first.iter().any(|(_, name)| *name != first[0].1));
    t.say(pick(first[0].0));
    let second = to_find(&t);
    assert!(second.iter().all(|(_, name)| *name == first[0].1));
    t.say(pick(second[0].0));
    assert_eq!(state(&t).player(ME).unwrap().battlefield.len(), 2);
}

/// "From among", "from a creature you control": one after the other, and of any kind.
#[test]
fn counters_from_among_several() {
    let grow = card(
        "t_grow",
        "Test Grow",
        "{0}",
        "Sorcery",
        "Put a +1/+1 counter on each creature you control.",
    );
    let text = "Remove two counters from among creatures you control. You gain 1 life for each counter removed this way.";
    let mut t = Table::new(
        &[bear(), grow, spell(text)],
        &[&["t_ask", "t_grow", "t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_grow", vec![]);
    let life = t.life(ME);
    t.play(ME, "t_ask", vec![]);
    let two = t.all(ME, "t_bear");
    let (
        _,
        ChoiceRequest::ChooseObjects {
            candidates, min, ..
        },
    ) = asked(&t)
    else {
        panic!("from which?")
    };
    assert_eq!((candidates.len(), min), (2, 1));
    t.say(pick(two[0]));
    // Only one is left with a counter, so nobody is asked.
    assert_eq!((t.size(two[0]), t.size(two[1])), ((2, 2), (2, 2)));
    assert_eq!(t.life(ME), life + 2);
}

/// A player's counters go as well.
#[test]
fn counters_from_a_player() {
    let sting = card(
        "t_sting",
        "Test Sting",
        "{0}",
        "Sorcery",
        "Target opponent gets three poison counters.",
    );
    let text = "Remove up to two counters from target permanent or opponent.";
    let mut t = Table::new(
        &[bear(), sting, spell(text)],
        &[&["t_ask", "t_sting"], &["t_bear"]],
    );
    t.main(1);
    let them = TargetRef::Player { id: THEM };
    t.play(ME, "t_sting", vec![them]);
    t.play(ME, "t_ask", vec![them]);
    t.say(ChoiceAnswer::PickNumber { value: 2 });
    assert_eq!(state(&t).player(THEM).unwrap().poison, 1);
}

/// "Another creature" is one of them, and "another card" too.
#[test]
fn another_is_one() {
    let text = "Destroy another creature. Exile another card from a graveyard. Put a +1/+1 counter on another creature you control.";
    let mut t = Table::new(
        &[bear(), spell(text)],
        &[&["t_ask", "t_bear", "t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    for _ in 0..3 {
        t.play(ME, "t_bear", vec![]);
    }
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_ask", vec![]);
    t.say(pick(bears[0]));
    assert_eq!(state(&t).player(ME).unwrap().exile.len(), 1);
    t.say(pick(bears[1]));
    assert_eq!((t.size(bears[1]), t.size(bears[2])), ((3, 3), (2, 2)));
}

/// A price that takes something is asked about like any other. For these four it was offered, and
/// then refused as soon as there was more than one thing to pay with.
#[test]
fn what_to_pay_with() {
    let play = |price: &str| {
        let it = card(
            "t_it",
            "Test It",
            "{0}",
            "Artifact",
            &format!("{price}: You gain 1 life."),
        );
        let twist = card(
            "t_twist",
            "Test Twist",
            "{0}",
            "Sorcery",
            "Tap all creatures.",
        );
        let mill = card("t_mill", "Test Mill", "{0}", "Sorcery", "Mill three cards.");
        let mut t = Table::new(
            &[it, bear(), twist, mill],
            &[
                &["t_it", "t_bear", "t_bear", "t_twist", "t_mill"],
                &["t_bear"],
            ],
        );
        t.main(1);
        for id in ["t_it", "t_bear", "t_bear", "t_twist", "t_mill"] {
            t.play(ME, id, vec![]);
        }
        let it = t.on_table(ME, "t_it").unwrap();
        t.activate(ME, it, &[]);
        let DecisionState::Prompt {
            request:
                ChoiceRequest::ChooseObjects {
                    candidates, min, ..
                },
        } = t.drv.decision()
        else {
            panic!("{price}: nobody is asked, {:?}", t.drv.decision());
        };
        assert!(candidates.len() > 1 && min == 1, "{price}");
        t.say(pick(candidates[1]));
        t.settle();
        assert_eq!(t.life(ME), 21, "{price}");
        (t, candidates[1])
    };
    let (t, it) = play("Put a -1/-1 counter on a creature you control");
    assert_eq!(t.size(it), (1, 1));
    let (t, it) = play("Untap a tapped creature you control");
    assert!(!t.tapped(it));
    let (t, _) = play("Put a card from your hand on top of your library");
    let mine = state(&t).player(ME).unwrap();
    let hand = mine.hand.len();
    let (t, _) = play("Put a card from your graveyard on the bottom of your library");
    assert_eq!(state(&t).player(ME).unwrap().hand.len(), hand + 1);
}

/// CR 701.22b
#[test]
fn scrying_for_nothing_isnt_scrying() {
    let sees = card(
        "t_sees",
        "Test Sees",
        "{0}",
        "Enchantment",
        "Whenever you scry, you gain 1 life.",
    );
    let text = "Scry X, where X is the number of creatures you control.";
    let ask = card("t_ask", "Test Ask", "{0}", "Sorcery", text);
    let hand = ["t_sees", "t_ask"];
    let mut t = Table::new(&[sees, ask, bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_sees", vec![]);
    t.play(ME, "t_ask", vec![]);
    t.settle();
    assert_eq!(t.life(ME), 20);
}
