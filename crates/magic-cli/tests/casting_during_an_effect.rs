//! "You may cast it": while the effect resolves, at any time, and the effect goes on afterwards
//! (CR 608.2g).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId, TargetRef};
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

/// One after the other, as long as the total allows it, and the rest goes to the bottom.
#[test]
fn from_among_them() {
    let rest = "Put the rest on the bottom of your library in a random order.";
    // On top: a land, a spell for five that gains 100 and one for two that gains 10.
    for (what, gained) in [
        ("any number of spells with total mana value 7 or less", 110),
        ("any number of spells with total mana value 6 or less", 100),
        ("any number of spells with mana value 4 or less", 10),
        ("up to two spells", 110),
        ("a spell", 100),
        ("an instant spell", 0),
    ] {
        let text = format!(
            "When ~ enters, exile the top three cards of your library. You may cast {what} from among them without paying their mana costs. {rest}"
        );
        let mut t = digging(&text, "Creature — Bear", "{0}");
        let (life, cards) = (t.life(ME), library(&t));
        t.play(ME, "t_it", vec![]);
        t.finish();
        assert_eq!(t.life(ME) - life, gained, "{what}");
        let cast = [0, 10, 100, 110].iter().position(|g| *g == gained).unwrap();
        let cast = [0, 1, 1, 2][cast];
        assert_eq!(library(&t), cards - cast, "{what}");
        assert!(t.drv.session.state().player(ME).unwrap().exile.is_empty());
    }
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

/// These on top of my library, the first one at the very top.
fn stack_library(t: &mut Table, ids: &[&str]) {
    for id in ids.iter().rev() {
        t.cast(ME, "t_top", vec![]);
        t.settle();
        let card = t.in_hand(ME, id);
        t.say(ChoiceAnswer::PickObject { id: card });
        t.finish();
    }
}

fn digging(text: &str, line: &str, cost: &str) -> Table {
    let it = magic_compiler::RawCardInput {
        mana_cost: cost.into(),
        power: Some("1".into()),
        toughness: Some("1".into()),
        ..card("t_it", "Test It", "{0}", line, text)
    };
    let sorcery =
        |id: &str, name: &str, cost: &str, text: &str| card(id, name, cost, "Sorcery", text);
    let cards = [
        bear(),
        it,
        sorcery(
            "t_top",
            "Test Top",
            "{0}",
            "Put a card from your hand on top of your library.",
        ),
        sorcery("t_lots", "Test Lots", "{0}", "Add {C}{C}{C}{C}{C}."),
        sorcery("t_two", "Test Two", "{2}", "You gain 10 life."),
        sorcery("t_five", "Test Five", "{5}", "You gain 100 life."),
        card("t_land", "Forest", "", "Basic Land — Forest", ""),
    ];
    let hand = [
        "t_it", "t_top", "t_top", "t_top", "t_lots", "t_two", "t_five", "t_land",
    ];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    stack_library(&mut t, &["t_land", "t_five", "t_two"]);
    t
}

fn library(t: &Table) -> usize {
    t.drv.session.state().player(ME).unwrap().library.len()
}

/// CR 702.85a: over the land and what costs as much, to the first that costs less. That's cast before
/// the spell with cascade resolves, and the others go to the bottom.
#[test]
fn cascade() {
    for cast in [true, false] {
        let mut t = digging("Cascade", "Creature — Bear", "{5}");
        t.play(ME, "t_lots", vec![]);
        let (life, cards) = (t.life(ME), library(&t));
        t.cast(ME, "t_it", vec![]);
        while matches!(t.drv.decision(), DecisionState::Priority) {
            t.drv.pass_priority();
        }
        assert!(
            t.on_table(ME, "t_it").is_none(),
            "the spell is still waiting"
        );
        let exile = &t.drv.session.state().player(ME).unwrap().exile;
        assert_eq!(exile.len(), 3);
        let hit = *exile.last().unwrap();
        t.say(if cast {
            ChoiceAnswer::PickObject { id: hit }
        } else {
            ChoiceAnswer::DonePicking
        });
        t.finish();
        let gained = if cast { 10 } else { 0 };
        assert_eq!(t.life(ME), life + gained);
        assert_eq!(library(&t), cards - usize::from(cast));
        assert!(t.drv.session.state().player(ME).unwrap().exile.is_empty());
        assert!(t.on_table(ME, "t_it").is_some());
    }
}

/// CR 701.57a: up to that much, and into the hand when it isn't cast.
#[test]
fn discover() {
    for cast in [true, false] {
        let mut t = digging("When ~ enters, discover 4.", "Creature — Bear", "{0}");
        let (life, cards, hand) = (t.life(ME), library(&t), t.hand(ME));
        t.play(ME, "t_it", vec![]);
        let hit = *t
            .drv
            .session
            .state()
            .player(ME)
            .unwrap()
            .exile
            .last()
            .unwrap();
        t.say(if cast {
            ChoiceAnswer::PickObject { id: hit }
        } else {
            ChoiceAnswer::DonePicking
        });
        t.finish();
        assert_eq!(t.life(ME), life + if cast { 10 } else { 0 });
        assert_eq!(t.hand(ME), hand - usize::from(cast));
        assert_eq!(library(&t), cards - 1);
    }
}

/// "By paying life equal to its mana value rather than paying its mana cost."
#[test]
fn for_life() {
    let text = "When ~ enters, exile cards from the top of your library until you exile a nonland card. You may cast that card by paying life equal to the spell's mana value rather than paying its mana cost.";
    let mut t = digging(text, "Creature — Bear", "{0}");
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    let hit = *t
        .drv
        .session
        .state()
        .player(ME)
        .unwrap()
        .exile
        .last()
        .unwrap();
    t.say(ChoiceAnswer::PickObject { id: hit });
    t.finish();
    assert_eq!(t.life(ME), life - 5 + 100);
}

/// Given to other spells, and only to those, twice when it says so.
#[test]
fn spells_that_have_cascade() {
    for (text, times) in [
        ("Creature spells you cast have cascade.", 1),
        ("Creature spells you cast from your hand have cascade.", 1),
        (
            "Creature spells you cast from your hand have \"Cascade, cascade.\"",
            2,
        ),
        ("Artifact spells you cast have cascade.", 0),
    ] {
        let sliver = card("t_sliver", "Test Sliver", "{0}", "Enchantment", text);
        let it = creature("t_it", "Test It", "1", "");
        let it = magic_compiler::RawCardInput {
            mana_cost: "{3}".into(),
            ..it
        };
        let lots = card("t_lots", "Test Lots", "{0}", "Sorcery", "Add {C}{C}{C}.");
        let one = card("t_one", "Test One", "{1}", "Sorcery", "You gain 10 life.");
        let mut t = Table::new(
            &[bear(), sliver, it, lots, one],
            &[&["t_sliver", "t_it", "t_lots", "t_one"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_sliver", vec![]);
        t.play(ME, "t_lots", vec![]);
        let before = library(&t);
        t.cast(ME, "t_it", vec![]);
        t.finish();
        // Each of them casts the first card that costs less.
        assert_eq!(library(&t), before - times, "{text}");
    }
}

/// From the hand of whoever shows it.
#[test]
fn from_a_hand_that_is_shown() {
    let it = card(
        "t_it",
        "Test It",
        "{0}",
        "Sorcery",
        "Target opponent reveals their hand. You may cast an instant or sorcery spell from among those cards without paying its mana cost.",
    );
    let theirs = card(
        "t_theirs",
        "Test Theirs",
        "{9}",
        "Sorcery",
        "You gain 10 life.",
    );
    let mut t = Table::new(&[bear(), it, theirs], &[&["t_it"], &["t_theirs", "t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![TargetRef::Player { id: THEM }]);
    t.finish();
    assert_eq!(t.life(ME), life + 10);
}

/// Without its mana cost it still costs what makes it cost more (CR 118.8d), also when that only shows
/// with its target.
#[test]
fn free_but_not_what_comes_on_top() {
    let text = "This spell costs {1} more to cast if it targets a creature.\nDestroy target artifact or creature.";
    let found = card("t_found", "Test Found", "{9}{9}", "Sorcery", text);
    let free = "You may cast a sorcery spell from your hand without paying its mana cost. You gain 1 life.";
    let mut t = with(free, found);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.main(3);
    let forest = t.in_hand(ME, "t_land");
    let play = t.offered(ME, forest)[0].clone();
    t.drv.step(ME, play).unwrap();
    let forest = t.on_table(ME, "t_land").unwrap();
    let card = find(&mut t);
    t.say(ChoiceAnswer::PickObject { id: card });
    let target = TargetRef::Object { id: bear };
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    if !t.drv.session.state().stack().contains(&card) || !t.tapped(forest) {
        let legal = t.drv.session.legal_actions(ME);
        assert!(legal.contains(&Action::AutoPayMana), "{legal:?}");
        t.drv.step(ME, Action::AutoPayMana).unwrap();
    }
    assert!(t.tapped(forest));
    t.finish();
    assert!(t.on_table(THEM, "t_bear").is_none());
}
