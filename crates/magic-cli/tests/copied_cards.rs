//! Copies of cards that are cast (CR 707.12): "Copy it. You may cast the copy."

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, PlayerId};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn gain() -> RawCardInput {
    let mut it = free("t_gain", "Instant", "You gain 3 life.");
    it.mana_cost = "{2}".into();
    it
}

/// Counts spells that are cast, so also copies that are.
fn counter() -> RawCardInput {
    free(
        "t_count",
        "Enchantment",
        "Whenever you cast a spell, each opponent loses 1 life.",
    )
}

fn zones(t: &Table, who: PlayerId) -> (usize, usize) {
    let p = t.drv.session.state().player(who).unwrap();
    (p.exile.len(), p.graveyard.len())
}

/// Goes on, and says no to every question.
fn decline(t: &mut Table) {
    for _ in 0..60 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let legal = t.drv.session.legal_actions(who);
        let no = |a: &&Action| {
            matches!(
                a,
                Action::Answer {
                    answer: ChoiceAnswer::YesNo { value: false } | ChoiceAnswer::DonePicking,
                    ..
                }
            )
        };
        let a = match quiet {
            true => Action::PassPriority,
            false => legal.iter().find(no).unwrap_or(&legal[0]).clone(),
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends: {:?}", t.drv.decision());
}

const SCEPTER: &str = "Imprint — When this artifact enters, you may exile an instant card with mana value 2 or less from your hand.\n\
    {T}: You may copy the exiled card. If you do, you may cast the copy without paying its mana cost.";

fn with_scepter() -> Table {
    let cards = [free("t_stick", "Artifact", SCEPTER), gain(), counter()];
    let mut t = Table::new(&cards, &[&["t_stick", "t_gain", "t_count"], &["t_gain"]]);
    t.main(1);
    t.play(ME, "t_count", vec![]);
    t.cast(ME, "t_stick", vec![]);
    t.finish();
    assert_eq!(zones(&t, ME), (1, 0));
    t
}

#[test]
fn the_exiled_card_is_cast_again_and_again() {
    let mut t = with_scepter();
    let (mine, theirs) = (t.life(ME), t.life(THEM));
    for turn in [3, 5] {
        let stick = t.on_table(ME, "t_stick").unwrap();
        t.activate(ME, stick, &[]);
        t.finish();
        // The card stays where it is, and nothing is left of the copy.
        assert_eq!(zones(&t, ME), (1, 0));
        t.main(turn);
    }
    assert_eq!((t.life(ME), t.life(THEM)), (mine + 6, theirs - 2));
}

#[test]
fn a_copy_that_is_not_cast_is_gone() {
    let mut t = with_scepter();
    let mine = t.life(ME);
    let stick = t.on_table(ME, "t_stick").unwrap();
    t.activate(ME, stick, &[]);
    decline(&mut t);
    assert_eq!(t.life(ME), mine);
    assert_eq!(zones(&t, ME), (1, 0));
}

/// Several copies, and each is cast or not (CR 707.12a).
#[test]
fn three_times() {
    let text = "Exile target instant or sorcery card from a graveyard. Copy that card three times. You may cast \
                the copies without paying their mana costs. Exile ~.";
    let cards = [free("t_deluge", "Sorcery", text), gain(), mana(), counter()];
    let mut t = Table::new(
        &cards,
        &[&["t_deluge", "t_gain", "t_mana", "t_count"], &["t_mana"]],
    );
    t.main(1);
    t.mana(ME);
    t.play(ME, "t_gain", vec![]);
    t.play(ME, "t_count", vec![]);
    let (mine, theirs) = (t.life(ME), t.life(THEM));
    let old = t.in_graveyard(ME, "t_gain").unwrap();
    t.cast(ME, "t_deluge", vec![object(old)]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (mine + 9, theirs - 4));
    assert_eq!(zones(&t, ME), (2, 0));
}

#[test]
fn for_each_card_exiled_this_way() {
    let text = "Exile each instant card from your graveyard. For each card exiled this way, copy it, and you may cast \
                the copy without paying its mana cost.";
    let cards = [
        free("t_mastery", "Sorcery", text),
        free("t_gain", "Instant", "You gain 3 life."),
        free("t_drain", "Instant", "Each opponent loses 2 life."),
    ];
    let mut t = Table::new(&cards, &[&["t_mastery", "t_gain", "t_drain"], &["t_gain"]]);
    t.main(1);
    t.play(ME, "t_gain", vec![]);
    t.play(ME, "t_drain", vec![]);
    let (mine, theirs) = (t.life(ME), t.life(THEM));
    t.cast(ME, "t_mastery", vec![]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (mine + 3, theirs - 2));
    assert_eq!(zones(&t, ME), (2, 1));
}

/// A copy of a permanent card becomes a token (CR 608.3f), and it's cast, so it costs what it costs.
#[test]
fn a_copy_of_a_creature_card() {
    let text = "Exile target nonland card from your graveyard. Copy it, then you may cast the copy without paying its mana cost.";
    let cards = [free("t_shiko", "Sorcery", text), bear(), kill()];
    let mut t = Table::new(&cards, &[&["t_shiko", "t_bear", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let one = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(one)]);
    let old = t.in_graveyard(ME, "t_bear").unwrap();
    t.cast(ME, "t_shiko", vec![object(old)]);
    t.finish();
    assert_eq!((t.count(ME, "t_bear"), t.tokens(ME)), (1, 1));
}

/// "Copy it" about a spell is still a copy on the stack, which isn't cast.
#[test]
fn a_spell_is_copied_as_before() {
    let text = "When you cast your next instant spell this turn, copy that spell.";
    let cards = [
        free("t_twin", "Sorcery", text),
        free("t_gain", "Instant", "You gain 3 life."),
        counter(),
    ];
    let mut t = Table::new(&cards, &[&["t_twin", "t_gain", "t_count"], &["t_gain"]]);
    t.main(1);
    t.play(ME, "t_twin", vec![]);
    t.play(ME, "t_count", vec![]);
    let (mine, theirs) = (t.life(ME), t.life(THEM));
    t.cast(ME, "t_gain", vec![]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (mine + 6, theirs - 1));
}

/// "Choose an instant or sorcery card exiled this way": not one that was in exile before.
#[test]
fn one_of_those_exiled_this_way() {
    let text = "Exile the top three cards of your library. Choose an instant or sorcery card exiled this way and copy it three times. You may cast the copies without paying their mana costs.";
    let cards = [
        card("t_it", "Test It", "{0}", "Sorcery", text),
        card(
            "t_out",
            "Test Out",
            "{0}",
            "Sorcery",
            "Exile all cards from your graveyard.",
        ),
        card("t_life", "Test Life", "{0}", "Sorcery", "You gain 5 life."),
        bear(),
    ];
    // The library is made of the first card of the hand.
    let mut t = Table::new(&cards, &[&["t_life", "t_out", "t_it"], &["t_bear"]]);
    t.main(1);
    let before = t.life(ME);
    t.play(ME, "t_life", vec![]);
    t.play(ME, "t_out", vec![]);
    let exiled = t.drv.session.state().player(ME).unwrap().exile.len();
    assert_eq!((t.life(ME), exiled), (before + 5, 1));
    t.cast(ME, "t_it", vec![]);
    t.settle();
    let offered = format!("{:?}", t.drv.decision());
    assert!(!offered.contains("Priority"), "{offered}");
}
