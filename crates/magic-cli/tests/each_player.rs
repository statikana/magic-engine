//! "Each player ... then ...": one after the other, each as much as it is for them.

#[path = "table/mod.rs"]
mod table;

use table::*;

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn player(id: magic_engine::PlayerId) -> magic_engine::TargetRef {
    magic_engine::TargetRef::Player { id }
}

/// They have three cards in hand when I cast it and the third player one, with three and five left
/// in their libraries.
fn hands(text: &str, targets: &[magic_engine::PlayerId]) -> Table {
    let three = "Target player discards their hand, then draws three cards.";
    let one = "Target player discards their hand, then draws a card.";
    let cards = [
        spell(text),
        card("t_three", "Test Three", "{0}", "Sorcery", three),
        card("t_one", "Test One", "{0}", "Sorcery", one),
        bear(),
    ];
    let mine = ["t_spell", "t_three", "t_one"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_three", vec![player(THEM)]);
    t.play(ME, "t_one", vec![player(THIRD)]);
    t.play(ME, "t_spell", targets.iter().map(|p| player(*p)).collect());
    t
}

fn their_hands(t: &Table) -> [usize; 2] {
    [THEM, THIRD].map(|p| t.hand(p))
}

fn libraries(t: &Table) -> [usize; 2] {
    let state = t.drv.session.state();
    [THEM, THIRD].map(|p| state.player(p).unwrap().library.len())
}

#[test]
fn as_many_as_they_had() {
    for (text, hands_then) in [
        (
            "Each player shuffles the cards from their hand into their library, then draws that many cards.",
            [3, 1],
        ),
        (
            "Each opponent discards all the cards in their hand, then draws that many cards minus one.",
            [2, 0],
        ),
        (
            "Each opponent discards their hand, then draws that many cards.",
            [3, 1],
        ),
    ] {
        assert_eq!(their_hands(&hands(text, &[])), hands_then, "{text}");
    }
}

#[test]
fn half_of_what_is_theirs() {
    let text = "Each player loses half their life. Round up each time.";
    let t = hands(text, &[]);
    assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), [10, 10, 10]);
    let text = "Each opponent mills half their library, rounded down.";
    assert_eq!(libraries(&hands(text, &[])), [2, 3]);
}

/// Everybody's own.
#[test]
fn everybody_gets_theirs_back() {
    let take = card(
        "t_take",
        "Test Take",
        "{0}",
        "Sorcery",
        "Gain control of target creature.",
    );
    let back = spell("Each player gains control of all creatures they own.");
    let mut t = Table::new(
        &[take, back, bear()],
        &[&["t_take", "t_spell"], &["t_bear"], &["t_bear"]],
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(4);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.play(ME, "t_take", vec![object(bear)]);
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (1, 0));
    t.play(ME, "t_spell", vec![]);
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (0, 1));
}

/// "The life they lost this turn", and then "the life lost this way" is what all of them lost.
#[test]
fn what_they_lost_this_turn() {
    let hit = card(
        "t_hit",
        "Test Hit",
        "{0}",
        "Sorcery",
        "Target player loses 3 life.",
    );
    let one = card(
        "t_one",
        "Test One",
        "{0}",
        "Sorcery",
        "Each opponent loses 1 life.",
    );
    let again = spell(
        "Each opponent loses life equal to the life they lost this turn. You gain life equal to the life lost this way.",
    );
    let mut t = Table::new(
        &[hit, one, again],
        &[&["t_hit", "t_one", "t_spell"], &["t_hit"], &["t_hit"]],
    );
    t.main(1);
    t.play(ME, "t_hit", vec![player(THEM)]);
    t.play(ME, "t_one", vec![]);
    t.play(ME, "t_spell", vec![]);
    assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), [25, 12, 18]);
}

/// "Those cards" are everybody's, also where not all of them had to.
#[test]
fn those_cards_are_all_of_theirs() {
    for (text, cards) in [
        (
            "Each opponent exiles the top two cards of their library. Until end of turn, you may play those cards.",
            4,
        ),
        (
            "Each opponent with no cards in hand exiles the top card of their library. Until end of turn, you may play those cards.",
            0,
        ),
        (
            "Each opponent who has less life than you exiles the top card of their library. Until end of turn, you may play those cards.",
            1,
        ),
    ] {
        let hit = card(
            "t_hit",
            "Test Hit",
            "{0}",
            "Sorcery",
            "Target player loses 3 life.",
        );
        let mut t = Table::new(
            &[hit, spell(text), bear()],
            &[&["t_hit", "t_spell"], &["t_bear"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_hit", vec![player(THEM)]);
        t.play(ME, "t_spell", vec![]);
        let players = t.drv.session.state().players().iter();
        let exile: Vec<_> = players.flat_map(|p| p.exile.clone()).collect();
        let playable = exile.iter().filter(|id| !t.offered(ME, **id).is_empty());
        assert_eq!(playable.count(), cards, "{text}");
    }
}

/// Every target as much as it is for them.
#[test]
fn each_of_the_targets_by_itself() {
    let text = "Any number of target players each mill half their library, rounded down.";
    assert_eq!(libraries(&hands(text, &[THEM, THIRD])), [2, 3]);
    let text =
        "Any number of target players each lose life equal to the number of cards in their hand.";
    let t = hands(text, &[THEM, THIRD]);
    assert_eq!((t.life(THEM), t.life(THIRD)), (17, 19));
}

/// Whoever discards draws, and nobody else.
#[test]
fn whoever_does_the_one_does_the_other() {
    let mut t = hands(
        "Each player may discard their hand and draw two cards.",
        &[],
    );
    let mine = t.hand(ME);
    for value in [false, true, false] {
        t.say(magic_engine::ChoiceAnswer::YesNo { value });
        t.settle();
    }
    assert_eq!((t.hand(ME), their_hands(&t)), (mine, [2, 1]));
}

/// Their bear is a 2/2 and the third player's ogre a 3/3.
fn with_a_target_of_each(text: &str, mine: bool) -> Table {
    let ogre = creature("t_ogre", "Test Ogre", "3", "");
    let mut t = Table::new(
        &[spell(text), ogre, bear()],
        &[&["t_spell", "t_bear"], &["t_bear"], &["t_ogre"]],
    );
    if mine {
        t.main(1);
        t.play(ME, "t_bear", vec![]);
    }
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(THIRD, "t_ogre", vec![]);
    t.main(4);
    t
}

fn creatures(t: &Table) -> [usize; 3] {
    [(ME, "t_bear"), (THEM, "t_bear"), (THIRD, "t_ogre")].map(|(who, id)| t.count(who, id))
}

#[test]
fn a_target_of_each_opponent() {
    let text = "For each opponent, exile up to one target creature that player controls and that \
                player gains life equal to its power.";
    for (them, third) in [(true, true), (false, true), (true, false)] {
        let mut t = with_a_target_of_each(text, true);
        let all = [(them, THEM, "t_bear"), (third, THIRD, "t_ogre")];
        let chosen = all.iter().filter(|(one, ..)| *one);
        let targets = chosen.map(|(_, who, id)| object(t.on_table(*who, id).unwrap()));
        let targets = targets.collect();
        t.play(ME, "t_spell", targets);
        let gone = |yes: bool| usize::from(!yes);
        assert_eq!(creatures(&t), [1, gone(them), gone(third)]);
        let life = [t.life(THEM), t.life(THIRD)];
        assert_eq!(life, [20 + 2 * i32::from(them), 20 + 3 * i32::from(third)]);
    }
}

/// One of each player's, and who has none doesn't matter.
#[test]
fn a_target_of_each_player() {
    let text = "For each player, destroy target creature that player controls and that player draws \
                a card.";
    for mine in [true, false] {
        let mut t = with_a_target_of_each(text, mine);
        let hands = [THEM, THIRD].map(|p| t.hand(p));
        let mut targets = vec![
            object(t.on_table(THEM, "t_bear").unwrap()),
            object(t.on_table(THIRD, "t_ogre").unwrap()),
        ];
        targets.extend(t.on_table(ME, "t_bear").map(object));
        t.play(ME, "t_spell", targets);
        assert_eq!(creatures(&t), [0, 0, 0]);
        assert_eq!([THEM, THIRD].map(|p| t.hand(p)), hands.map(|n| n + 1));
    }
}
