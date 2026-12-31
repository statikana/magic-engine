//! Gifts, new targets for what's on the stack, cards dug up until one fits, what leaves a graveyard,
//! and creatures that come back as only an enchantment.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::legality::enumerate_cast_options;
use magic_engine::{Action, ChoiceAnswer, MacroAction, ObjectId, PlayerId, TargetRef};
use magic_ir::{CardTypeMask, Zone};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn player(id: PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

/// Casts it and promises this player the gift.
fn give(t: &mut Table, id: &str, to: Option<PlayerId>, targets: Vec<TargetRef>) {
    let object = t.in_hand(ME, id);
    let all = enumerate_cast_options(t.drv.session.state(), ME, object);
    let how = all.iter().find(|o| o.gift_to == to).expect("a way to");
    let cast = MacroAction::CastSpell {
        object,
        option_id: how.option_id,
        from_zone: Zone::Hand,
        modes: vec![],
        x_value: None,
        targets,
    };
    t.drv.macro_step(ME, cast).unwrap();
    t.settle();
}

#[test]
fn one_opponent_is_promised_a_gift() {
    let it = free(
        "t_it",
        "Sorcery",
        "Gift a card\nYou gain 3 life. If the gift was promised, you gain 2 life.",
    );
    for to in [None, Some(THEM), Some(THIRD)] {
        let mut t = Table::new(
            &[bear(), it.clone()],
            &[&["t_it"], &["t_bear"], &["t_bear"]],
        );
        t.main(1);
        let before = [t.hand(THEM), t.hand(THIRD)];
        give(&mut t, "t_it", to, vec![]);
        assert_eq!(t.life(ME), if to.is_some() { 25 } else { 23 });
        for (who, before) in [THEM, THIRD].into_iter().zip(before) {
            assert_eq!(t.hand(who) - before, usize::from(to == Some(who)));
        }
    }
}

/// CR 702.174j: the gift comes before anything else the spell does.
#[test]
fn the_gift_comes_first() {
    let it = free(
        "t_it",
        "Sorcery",
        "Gift a Treasure\nDestroy all artifacts. If the gift was promised, you gain 2 life.",
    );
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    give(&mut t, "t_it", Some(THEM), vec![]);
    assert_eq!(t.tokens(THEM), 0);
    assert_eq!(t.life(ME), 22);
}

#[test]
fn another_target_when_the_gift_is_promised() {
    let it = free(
        "t_it",
        "Sorcery",
        "Gift a tapped Fish\nDestroy target creature an opponent controls. If the gift was \
         promised, instead destroy target nonland permanent an opponent controls.",
    );
    let rock = free("t_rock", "Artifact", "");
    let mut t = Table::new(
        &[bear(), it, rock],
        &[&["t_it", "t_bear"], &["t_rock", "t_bear"]],
    );
    t.main(2);
    t.play(THEM, "t_rock", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let rock = t.on_table(THEM, "t_rock").unwrap();
    give(&mut t, "t_it", Some(THEM), vec![object(rock)]);
    assert_eq!(t.count(THEM, "t_rock"), 0);
    assert_eq!(t.tokens(THEM), 1);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    give(&mut t, "t_it", None, vec![object(bear)]);
    assert_eq!(t.count(THEM, "t_bear"), 0);
    assert_eq!(t.tokens(THEM), 1);
}

/// A permanent gives it when it enters, and knows then that it was promised.
#[test]
fn a_permanent_gives_when_it_enters() {
    let it = free(
        "t_it",
        "Creature — Frog",
        "Gift an Octopus\nWhen this creature enters, if the gift was promised, you gain 4 life.",
    );
    for to in [None, Some(THIRD)] {
        let mut t = Table::new(
            &[bear(), it.clone()],
            &[&["t_it"], &["t_bear"], &["t_bear"]],
        );
        t.main(1);
        give(&mut t, "t_it", to, vec![]);
        t.finish();
        assert_eq!(t.life(ME), if to.is_some() { 24 } else { 20 });
        assert_eq!(t.tokens(THEM), 0);
        assert_eq!(t.tokens(THIRD), usize::from(to.is_some()));
    }
}

fn picked(id: ObjectId) -> ChoiceAnswer {
    ChoiceAnswer::PickObject { id }
}

#[test]
fn the_target_becomes_another() {
    let bend = free(
        "t_bend",
        "Instant",
        "Change the target of target spell or ability with a single target.",
    );
    let see = free(
        "t_see",
        "Creature — Bird",
        "Whenever this creature becomes the target of a spell, you gain 1 life.",
    );
    let mut t = Table::new(
        &[bear(), kill(), bend, see],
        &[&["t_bear", "t_kill"], &["t_see", "t_bend"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_see", vec![]);
    t.main(3);
    let bears = t.all(ME, "t_bear");
    let bird = t.on_table(THEM, "t_see").unwrap();
    t.cast(ME, "t_kill", vec![object(bears[0])]);
    t.drv.pass_priority();
    let spell = t.drv.session.state().stack()[0];
    t.cast(THEM, "t_bend", vec![object(spell)]);
    t.settle();
    let who = t.drv.session.current_actor().unwrap();
    assert_eq!(who, THEM);
    let legal = t.drv.session.legal_actions(who);
    let same =
        |a: &Action| matches!(a, Action::Answer { answer, .. } if *answer == picked(bears[0]));
    assert!(!legal.iter().any(same), "not the one it has now");
    t.say(picked(bird));
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 2);
    assert_eq!(t.count(THEM, "t_see"), 0);
    assert_eq!(t.life(THEM), 21, "it became the target");
}

#[test]
fn nothing_else_to_aim_at() {
    let bend = free(
        "t_bend",
        "Instant",
        "Change the target of target spell with a single target.",
    );
    let mut t = Table::new(
        &[bear(), kill(), bend],
        &[&["t_bear", "t_kill"], &["t_bend"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.cast(ME, "t_kill", vec![object(bear)]);
    t.drv.pass_priority();
    let spell = t.drv.session.state().stack()[0];
    t.cast(THEM, "t_bend", vec![object(spell)]);
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 0);
}

#[test]
fn it_may_stay_when_new_targets_are_chosen() {
    let swat = free(
        "t_swat",
        "Instant",
        "You may choose new targets for target spell or ability.",
    );
    let mut t = Table::new(
        &[bear(), kill(), swat],
        &[&["t_bear", "t_kill"], &["t_swat"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bears = t.all(ME, "t_bear");
    t.cast(ME, "t_kill", vec![object(bears[1])]);
    t.drv.pass_priority();
    let spell = t.drv.session.state().stack()[0];
    t.cast(THEM, "t_swat", vec![object(spell)]);
    t.settle();
    t.say(ChoiceAnswer::YesNo { value: true });
    t.say(picked(bears[0]));
    t.finish();
    assert_eq!(t.all(ME, "t_bear"), [bears[1]]);
}

/// It's a creature no more, and doesn't come back a second time.
#[test]
fn it_comes_back_as_an_enchantment() {
    let it = free(
        "t_it",
        "Enchantment Creature — Elk",
        "When this creature dies, if it was a creature, return it to the battlefield under its \
         owner's control. It's an enchantment.",
    );
    let mut t = Table::new(
        &[bear(), it, kill(), shatter()],
        &[&["t_it", "t_kill", "t_shatter"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let elk = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(elk)]);
    t.finish();
    let elk = t.on_table(ME, "t_it").expect("it's back");
    let board = t.drv.session.state().evaluate_board();
    let types = board.get(elk).unwrap().types;
    assert_eq!(types, CardTypeMask::ENCHANTMENT);
    t.play(ME, "t_shatter", vec![object(elk)]);
    t.finish();
    assert_eq!(t.count(ME, "t_it"), 0);
}

/// Bears lie on top of the library, and `then` under them.
fn dug(text: &str, bears: usize, then: &str, all: &[RawCardInput]) -> Table {
    let back = free(
        "t_back",
        "Sorcery",
        "Put a card from your hand on top of your library.",
    );
    let dig = free("t_dig", "Sorcery", text);
    let mut cards = vec![bear(), back, dig];
    cards.extend_from_slice(all);
    let mine = ["t_bear", "t_back", "t_dig", then];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for id in std::iter::once(then).chain(std::iter::repeat_n("t_bear", bears)) {
        let card = t.in_hand(ME, id);
        t.play(ME, "t_back", vec![]);
        t.say(picked(card));
        t.settle();
    }
    t
}

fn library(t: &Table) -> usize {
    t.drv.session.state().player(ME).unwrap().library.len()
}

#[test]
fn until_a_land_comes_up() {
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let reveal = "Reveal cards from the top of your library until you reveal a land card.";
    let to_hand = format!(
        "{reveal} Put that card into your hand and the rest on the bottom of your library in a \
         random order."
    );
    let mut t = dug(&to_hand, 2, "t_land", std::slice::from_ref(&land));
    let (hand, cards) = (t.hand(ME), library(&t));
    t.play(ME, "t_dig", vec![]);
    assert_eq!((t.hand(ME), library(&t)), (hand, cards - 1));

    let to_table = format!(
        "{reveal} Put that card onto the battlefield tapped and the rest into your graveyard."
    );
    let mut t = dug(&to_table, 3, "t_land", std::slice::from_ref(&land));
    let cards = library(&t);
    t.play(ME, "t_dig", vec![]);
    let it = t.on_table(ME, "t_land").unwrap();
    assert!(t.tapped(it));
    assert_eq!(library(&t), cards - 4);
    assert!(t.in_graveyard(ME, "t_bear").is_some());

    let exiled = format!(
        "{reveal} Put that card into your hand and exile all other cards revealed this way."
    );
    let mut t = dug(&exiled, 2, "t_land", std::slice::from_ref(&land));
    let hand = t.hand(ME);
    t.play(ME, "t_dig", vec![]);
    assert_eq!(t.hand(ME), hand);
    let state = t.drv.session.state();
    assert_eq!(state.player(ME).unwrap().exile.len(), 2);
}

#[test]
fn all_that_was_revealed_goes_to_the_hand() {
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let mut t = dug(
        "Reveal cards from the top of your library until you reveal a land card, then put all \
         cards revealed this way into your hand.",
        2,
        "t_land",
        &[land],
    );
    let hand = t.hand(ME);
    t.play(ME, "t_dig", vec![]);
    assert_eq!(t.hand(ME), hand - 1 + 3);
}

/// The other player's library, and nobody picks anything.
#[test]
fn another_players_library() {
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let mill = free(
        "t_mill",
        "Sorcery",
        "Target player reveals cards from the top of their library until they reveal a land card, \
         then puts those cards into their graveyard.",
    );
    let mut t = Table::new(&[bear(), mill, land], &[&["t_mill"], &["t_land"]]);
    t.main(1);
    t.play(ME, "t_mill", vec![player(THEM)]);
    let state = t.drv.session.state();
    assert_eq!(state.player(THEM).unwrap().graveyard.len(), 1);
}

#[test]
fn it_enters_attacking() {
    let call = free(
        "t_call",
        "Creature — Orc",
        "Haste\nWhenever this creature attacks, reveal cards from the top of your library until \
         you reveal a creature card. Put that card onto the battlefield tapped and attacking and \
         the rest on the bottom of your library in a random order.",
    );
    let mut t = Table::new(&[bear(), call], &[&["t_call"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_call", vec![]);
    let first = t.on_table(ME, "t_call").unwrap();
    t.attack(&[first]);
    t.settle();
    let all = t.all(ME, "t_call");
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|&id| t.tapped(id)));
    t.main(2);
    assert_eq!(t.life(THEM), 14);
}

/// Once however many leave together, and only creature cards of yours.
#[test]
fn cards_leave_your_graveyard() {
    let see = free(
        "t_see",
        "Enchantment",
        "Whenever one or more creature cards leave your graveyard, you gain 1 life.",
    );
    let back = free(
        "t_back",
        "Sorcery",
        "Return all creature cards from your graveyard to your hand.",
    );
    let mill = free("t_mill", "Sorcery", "Each player mills six cards.");
    let gone = free("t_gone", "Sorcery", "Exile target player's graveyard.");
    let mut t = Table::new(
        &[bear(), see, back, mill, gone],
        &[
            &["t_see", "t_back", "t_mill", "t_gone", "t_bear"],
            &["t_bear"],
        ],
    );
    t.main(1);
    t.play(ME, "t_see", vec![]);
    t.play(ME, "t_mill", vec![]);
    let bears = |t: &Table| {
        let state = t.drv.session.state();
        let mine = state.player(ME).unwrap().graveyard.iter();
        let def = t.def("t_bear");
        mine.filter(|&&id| state.object(id).unwrap().card_def == def)
            .count()
    };
    let there = bears(&t);
    t.play(ME, "t_gone", vec![player(THEM)]);
    t.finish();
    assert_eq!(t.life(ME), 20, "not theirs");
    t.play(ME, "t_back", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 20 + i32::from(there > 0));
}
