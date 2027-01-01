//! Two piles (CR 700.3): who puts what where, who picks, and what happens to each.

#[path = "table/mod.rs"]
mod table;

use magic_engine::ask::{Kind, open_question};
use magic_engine::{ChoiceAnswer, PlayerId, TargetRef};
use table::*;

fn sorcery(text: &str) -> magic_compiler::RawCardInput {
    card("t_split", "Test Split", "{0}", "Sorcery", text)
}

/// Whoever is asked puts this many of them on the first pile.
fn puts(t: &mut Table, who: PlayerId, n: usize) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    let all = open_question(t.drv.session.state()).unwrap();
    let all = all.cards().to_vec();
    for &id in &all[..n] {
        t.say(ChoiceAnswer::PickObject { id });
    }
    t.say(ChoiceAnswer::DonePicking);
}

fn picks(t: &mut Table, who: PlayerId, pile: u16) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    t.say(ChoiceAnswer::PickMode { index: pile });
}

/// What the two piles are called for whoever picks one.
fn said(t: &Table) -> Vec<String> {
    match &open_question(t.drv.session.state()).unwrap().kind {
        Kind::Word(of) => of.clone(),
        other => panic!("{other:?}"),
    }
}

const FACT: &str = "Reveal the top five cards of your library. An opponent separates those cards into \
                    two piles. Put one pile into your hand and the other into your graveyard.";

#[test]
fn an_opponent_splits_and_you_pick() {
    for pile in [0, 1] {
        let mut t = Table::new(&[sorcery(FACT), bear()], &[&["t_split"], &["t_bear"]]);
        t.main(1);
        let before = t.hand(ME);
        t.play(ME, "t_split", vec![]);
        puts(&mut t, THEM, 2);
        assert_eq!(said(&t)[0].matches(',').count(), 1);
        picks(&mut t, ME, pile);
        let (mine, gone) = if pile == 0 { (2, 3) } else { (3, 2) };
        assert_eq!(t.hand(ME), before - 1 + mine);
        // And the sorcery itself.
        let me = &t.drv.session.state().players()[0];
        assert_eq!(me.graveyard.len(), gone + 1);
    }
}

/// CR 700.3c: one of them can be empty.
#[test]
fn a_pile_can_be_empty() {
    let mut t = Table::new(&[sorcery(FACT), bear()], &[&["t_split"], &["t_bear"]]);
    t.main(1);
    let before = t.hand(ME);
    t.play(ME, "t_split", vec![]);
    puts(&mut t, THEM, 0);
    assert_eq!(said(&t)[0], "nothing");
    picks(&mut t, ME, 1);
    assert_eq!(t.hand(ME), before - 1 + 5);
}

#[test]
fn whoever_picks_doesnt_know_whats_face_down() {
    let text = "Look at the top four cards of your library and separate them into a face-down pile and \
                a face-up pile. An opponent chooses one of the piles. Put that pile into your hand and \
                the other into your graveyard.";
    let mut t = Table::new(&[sorcery(text), bear()], &[&["t_split"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_split", vec![]);
    puts(&mut t, ME, 1);
    assert_eq!(said(&t)[0], "1 card, face down");
    let q = open_question(t.drv.session.state()).unwrap();
    assert_eq!(q.cards().len(), 3);
    picks(&mut t, THEM, 1);
    assert_eq!(t.drv.session.state().players()[0].graveyard.len(), 2);
}

#[test]
fn a_target_player_picks_what_they_sacrifice() {
    let text = "Separate all creatures target player controls into two piles. That player sacrifices all \
                creatures in the pile of their choice.";
    let hands: [&[&str]; 2] = [&["t_split"], &["t_bear", "t_bear", "t_bear"]];
    let mut t = Table::new(&[sorcery(text), bear()], &hands);
    t.main(2);
    for _ in 0..3 {
        t.play(THEM, "t_bear", vec![]);
    }
    t.main(3);
    t.play(ME, "t_split", vec![TargetRef::Player { id: THEM }]);
    puts(&mut t, ME, 1);
    picks(&mut t, THEM, 0);
    assert_eq!(t.count(THEM, "t_bear"), 2);
}

/// All of them first split, and then all that was picked goes at once.
#[test]
fn each_opponent_loses_a_pile() {
    let text = "Each opponent separates the creatures they control into two piles. For each opponent, you \
                choose one of their piles. Each opponent sacrifices the creatures in their chosen pile.";
    let bears: &[&str] = &["t_bear", "t_bear"];
    let mut t = Table::new(&[sorcery(text), bear()], &[&["t_split"], bears, bears]);
    for (turn, who) in [(2, THEM), (3, THIRD)] {
        t.main(turn);
        t.play(who, "t_bear", vec![]);
        t.play(who, "t_bear", vec![]);
    }
    t.main(4);
    t.play(ME, "t_split", vec![]);
    puts(&mut t, THEM, 1);
    picks(&mut t, ME, 0);
    puts(&mut t, THIRD, 0);
    assert_eq!(t.count(THEM, "t_bear"), 2, "not before all of them did");
    picks(&mut t, ME, 1);
    assert_eq!(t.count(THEM, "t_bear"), 1);
    assert_eq!(t.count(THIRD, "t_bear"), 0);
}

#[test]
fn for_each_card_that_went_to_the_graveyard() {
    let text = "Reveal the top five cards of your library and separate them into two piles. An opponent \
                chooses one of those piles. Put that pile into your hand and the other into your graveyard. \
                Create a 0/0 colorless Thopter artifact creature token with flying, then put a +1/+1 counter \
                on it for each card put into your graveyard this way.";
    let mut t = Table::new(&[sorcery(text), bear()], &[&["t_split"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_split", vec![]);
    puts(&mut t, ME, 2);
    picks(&mut t, THEM, 0);
    let me = &t.drv.session.state().players()[0];
    let thopter = me.battlefield.iter().copied();
    let thopter = thopter.last().unwrap();
    assert_eq!(t.size(thopter), (3, 3));
}

/// The rest of what was revealed, too.
#[test]
fn for_each_card_of_the_rest() {
    let text = "Reveal the top four cards of your library. Put any number of legendary cards from among \
                them into your hand and the rest into your graveyard. Create a Treasure token for each \
                card put into your graveyard this way.";
    let mut t = Table::new(&[sorcery(text), bear()], &[&["t_split"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_split", vec![]);
    t.finish();
    assert_eq!(t.tokens(ME), 4);
}

/// An opponent picks some of what was found: that's a pile as well.
#[test]
fn an_opponent_chooses_two_of_those_cards() {
    let text = "Search your library for up to four cards with different names and reveal them. Target \
                opponent chooses two of those cards. Put the chosen cards into your graveyard and the rest \
                into your hand. Then shuffle.";
    let of = |id: &str| creature(id, id, "1", "");
    let mine: [&[&str]; 2] = [&["t_split", "t_a", "t_b", "t_c"], &["t_bear"]];
    let cards = [sorcery(text), of("t_a"), of("t_b"), of("t_c"), bear()];
    let mut t = Table::new(&cards, &mine);
    t.main(1);
    let before = t.hand(ME);
    t.play(ME, "t_split", vec![TargetRef::Player { id: THEM }]);
    // There are three names left in this library.
    puts_exactly(&mut t, ME, 3);
    let of = open_question(t.drv.session.state()).unwrap();
    assert_eq!(of.cards().len(), 3);
    puts_exactly(&mut t, THEM, 2);
    t.finish();
    assert_eq!(t.hand(ME), before - 1 + 1);
    assert_eq!(t.drv.session.state().players()[0].graveyard.len(), 3);
}

/// Whoever is asked picks the first ones, as many as there have to be.
fn puts_exactly(t: &mut Table, who: PlayerId, n: usize) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    let all = open_question(t.drv.session.state()).unwrap();
    let all = all.cards().to_vec();
    for &id in &all[..n] {
        t.say(ChoiceAnswer::PickObject { id });
    }
}
