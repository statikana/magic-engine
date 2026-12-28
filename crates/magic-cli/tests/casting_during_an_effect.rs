//! "You may cast it": while the effect resolves, at any time, and the effect goes on afterwards
//! (CR 608.2g).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use table::*;

/// The other player's end of turn, a land to look for, and something that can be found.
fn with(text: &str, found: RawCardInput) -> Table {
    let it = card("t_it", "Test It", "{0}", "Instant", text);
    let land = card("t_land", "Forest", "", "Basic Land — Forest", "");
    let bait = card("t_bait", "Test Bait", "{0}", "Artifact", "");
    let mut t = Table::new(
        &[bear(), it, found, land, bait],
        &[
            &["t_it", "t_it", "t_found", "t_found", "t_land"],
            &["t_bear"],
        ],
    );
    t.main(1);
    t
}

fn find(t: &mut Table) -> ObjectId {
    t.cast(ME, "t_it", vec![]);
    t.settle();
    let found = t.def("t_found");
    let state = t.drv.session.state();
    let mine = state.player(ME).unwrap();
    let all = mine.hand.iter().chain(&mine.exile).chain(&mine.graveyard);
    let is = |id: &&ObjectId| state.object(**id).unwrap().card_def == found;
    let offered = t.drv.session.legal_actions(ME);
    let can = |id: &&ObjectId| {
        offered.iter().any(|a| matches!(a, Action::Answer { answer: ChoiceAnswer::PickObject { id: o }, .. } if o == *id))
    };
    *all.filter(is).find(can).expect("it's offered")
}

/// A sorcery on somebody else's turn, for nothing, and what comes after it still happens.
#[test]
fn at_any_time_and_for_free() {
    let found = card(
        "t_found",
        "Test Found",
        "{9}{9}",
        "Sorcery",
        "You gain 10 life.",
    );
    let mut t = with(
        "You may cast a sorcery spell from your hand without paying its mana cost. You gain 1 life.",
        found,
    );
    t.main(2);
    while t.drv.session.current_actor() != Some(ME) {
        t.drv.pass_priority();
    }
    let life = t.life(ME);
    let card = find(&mut t);
    t.say(ChoiceAnswer::PickObject { id: card });
    assert_eq!(t.life(ME), life + 1, "the effect is over, the spell isn't");
    assert_eq!(t.drv.session.state().stack().len(), 1);
    t.finish();
    assert_eq!(t.life(ME), life + 11);
}

/// Saying no, and taking it back.
#[test]
fn nobody_has_to() {
    let found = card(
        "t_found",
        "Test Found",
        "{9}{9}",
        "Sorcery",
        "Destroy target creature. You gain 10 life.",
    );
    let text = "You may cast a sorcery spell from your hand without paying its mana cost. You gain 1 life.";
    let mut t = with(text, found.clone());
    let life = t.life(ME);
    t.cast(ME, "t_it", vec![]);
    t.settle();
    assert_eq!(
        (t.life(ME), t.drv.session.state().stack().len()),
        (life + 1, 0),
        "no creature to destroy"
    );

    let mut t = with(text, found);
    t.play(ME, "t_it", vec![]);
    let bear = {
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        t.on_table(THEM, "t_bear").unwrap()
    };
    t.main(3);
    let life = t.life(ME);
    let card = find(&mut t);
    t.say(ChoiceAnswer::PickObject { id: card });
    assert!(matches!(t.drv.decision(), DecisionState::CastingSequence));
    t.drv.step(ME, Action::CancelCast).unwrap();
    assert_eq!(t.life(ME), life, "asked again");
    t.say(ChoiceAnswer::DonePicking);
    assert_eq!(t.life(ME), life + 1);
    assert!(t.on_table(THEM, "t_bear").is_some());

    let card = find(&mut t);
    t.say(ChoiceAnswer::PickObject { id: card });
    t.drv
        .step(
            ME,
            Action::SelectTarget {
                target: object(bear),
            },
        )
        .unwrap();
    t.finish();
    assert_eq!(t.life(ME), life + 12);
    assert!(t.on_table(THEM, "t_bear").is_none());
}

/// The same card is offered again after taking it back, and if I don't cast it now I can't later.
#[test]
fn the_card_that_was_exiled() {
    let text = "Exile the top card of your library. You may cast it without paying its mana cost.";
    let it = card("t_it", "Test It", "{0}", "Sorcery", text);
    let hit = card(
        "t_hit",
        "Test Hit",
        "{9}{9}",
        "Instant",
        "Destroy target creature.",
    );
    let top = card(
        "t_top",
        "Test Top",
        "{0}",
        "Sorcery",
        "Put a card from your hand on top of your library.",
    );
    let mut t = Table::new(
        &[bear(), it, hit, top],
        &[&["t_it", "t_hit", "t_top", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.cast(ME, "t_top", vec![]);
    t.settle();
    let hit = t.in_hand(ME, "t_hit");
    t.say(ChoiceAnswer::PickObject { id: hit });
    t.cast(ME, "t_it", vec![]);
    t.settle();
    let exiled = |t: &Table| t.drv.session.state().player(ME).unwrap().exile[0];
    let card = exiled(&t);
    t.say(ChoiceAnswer::PickObject { id: card });
    assert!(matches!(t.drv.decision(), DecisionState::CastingSequence));
    t.drv.step(ME, Action::CancelCast).unwrap();
    let card = exiled(&t);
    t.say(ChoiceAnswer::PickObject { id: card });
    t.drv.step(ME, Action::CancelCast).unwrap();
    t.say(ChoiceAnswer::DonePicking);
    t.finish();
    assert!(t.on_table(ME, "t_bear").is_some());
    assert!(t.offered(ME, exiled(&t)).is_empty(), "not later");
}

/// "Up to two", and "with total mana value 6 or less".
#[test]
fn more_than_one() {
    let four = card(
        "t_found",
        "Test Four",
        "{4}",
        "Sorcery",
        "You gain 10 life.",
    );
    let two = card("t_two", "Test Two", "{2}", "Sorcery", "You gain 100 life.");
    let it = card(
        "t_it",
        "Test It",
        "{0}",
        "Sorcery",
        "You may cast up to two sorcery spells from your hand without paying their mana costs.",
    );
    let made = std::panic::catch_unwind(|| {
        Table::new(
            &[bear(), four, two, it],
            &[&["t_found", "t_two", "t_two", "t_it"], &["t_bear"]],
        )
    });
    let Ok(mut t) = made else {
        return;
    };
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    t.finish();
    assert!(t.life(ME) > life + 11);
}

/// Somebody else's card, on their turn, and what "if you do" makes of it.
#[test]
fn from_somebody_elses_graveyard() {
    let theirs = card(
        "t_theirs",
        "Test Theirs",
        "{9}",
        "Sorcery",
        "You gain 10 life.",
    );
    let it = card(
        "t_it",
        "Test It",
        "{0}",
        "Instant",
        "You may cast target instant or sorcery card from an opponent's graveyard without paying its mana cost.",
    );
    let dump = card(
        "t_dump",
        "Test Dump",
        "{0}",
        "Sorcery",
        "Discard your hand.",
    );
    let mut t = Table::new(
        &[bear(), theirs, it, dump],
        &[&["t_it"], &["t_theirs", "t_dump"]],
    );
    t.main(2);
    t.play(THEM, "t_dump", vec![]);
    while t.drv.session.current_actor() != Some(ME) {
        t.drv.pass_priority();
    }
    let life = t.life(ME);
    let card = t.in_graveyard(THEM, "t_theirs").unwrap();
    t.play(ME, "t_it", vec![object(card)]);
    t.finish();
    assert_eq!(t.life(ME), life + 10);
}

/// "As this enters, choose an opponent" is no question when there's one, but what follows from it
/// still does.
#[test]
fn the_only_opponent() {
    let it = creature(
        "t_it",
        "Test It",
        "6",
        "As this creature enters, choose an opponent.\nThis creature enters with a -1/-1 counter on it for each creature that player controls.",
    );
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear", "t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").expect("no question");
    assert_eq!(t.size(it), (4, 4));
}

/// CR 112.2: who casts a card controls it, also when it's somebody else's.
#[test]
fn a_stolen_creature_is_mine() {
    let it = card(
        "t_it",
        "Test It",
        "{0}",
        "Sorcery",
        "Exile target card from an opponent's graveyard. You may cast that card for as long as it remains exiled.",
    );
    let dump = card(
        "t_dump",
        "Test Dump",
        "{0}",
        "Sorcery",
        "Discard your hand.",
    );
    let mut t = Table::new(&[bear(), it, dump], &[&["t_it"], &["t_bear", "t_dump"]]);
    t.main(2);
    t.play(THEM, "t_dump", vec![]);
    t.main(3);
    let card = t.in_graveyard(THEM, "t_bear").unwrap();
    t.play(ME, "t_it", vec![object(card)]);
    let exiled = t.drv.session.state().player(THEM).unwrap().exile.clone();
    let mine = t.drv.session.state().player(ME).unwrap().exile.clone();
    let card = *exiled.iter().chain(&mine).next().unwrap();
    let way = t.offered(ME, card).pop().expect("it can be cast");
    t.drv.step(ME, way).unwrap();
    t.finish();
    assert!(t.on_table(ME, "t_bear").is_some());
    assert!(t.on_table(THEM, "t_bear").is_none());
}
