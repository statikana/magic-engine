//! Wordings that were read as something else, each with what it does now.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{DecisionState, ObjectId, TargetRef};
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn artifact(id: &str, name: &str, kind: &str, text: &str) -> RawCardInput {
    card(id, name, "{0}", kind, text)
}

fn aura(text: &str) -> RawCardInput {
    let text = format!("Enchant creature\n{text}");
    card("t_aura", "Test Aura", "{0}", "Enchantment — Aura", &text)
}

/// Mine has the cards after the bears, and it's my main phase in turn 3.
fn at_the_table(more: &[RawCardInput], mine: &[&str]) -> Table {
    let cards = [&[bear(), kill(), mana()], more].concat();
    let mine = [&["t_bear", "t_bear"], mine].concat();
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t
}

fn bears(t: &Table) -> (ObjectId, ObjectId) {
    let of = |who| t.on_table(who, "t_bear").unwrap();
    (of(ME), of(THEM))
}

fn has(t: &Table, id: ObjectId, keyword: &str) -> bool {
    let keyword = t.db.keyword_id(keyword).unwrap();
    let board = t.drv.session.state().evaluate_board();
    board.get(id).unwrap().keywords.contains(&keyword)
}

#[test]
fn what_it_gives_isnt_among_the_other_abilities() {
    let text = "Enchanted creature has flying and loses all other abilities.";
    let mut t = at_the_table(&[aura(text)], &["t_aura"]);
    let (_, theirs) = bears(&t);
    t.play(ME, "t_aura", vec![object(theirs)]);
    assert!(has(&t, theirs, "flying"));
}

#[test]
fn that_creature_is_what_its_attached_to() {
    let text = "When this Equipment enters, attach it to target creature you control. That creature gains flying until end of turn.\nEquipped creature gets +1/+0.\nEquip {3}";
    let sword = artifact("t_sword", "Test Sword", "Artifact — Equipment", text);
    let mut t = at_the_table(&[sword], &["t_sword"]);
    let (mine, _) = bears(&t);
    t.cast(ME, "t_sword", vec![]);
    t.settle();
    t.finish();
    let sword = t.on_table(ME, "t_sword").unwrap();
    assert_eq!(t.attached_to(sword), Some(mine));
    assert!(has(&t, mine, "flying") && !has(&t, sword, "flying"));
}

#[test]
fn only_the_creature_needs_the_power() {
    let text = "Destroy target artifact, enchantment, or creature with power 4 or greater.";
    let rock = artifact("t_rock", "Test Rock", "Artifact", "");
    let mut t = at_the_table(&[spell(text), rock], &["t_rock", "t_spell"]);
    t.play(ME, "t_rock", vec![]);
    let rock = t.on_table(ME, "t_rock").unwrap();
    t.play(ME, "t_spell", vec![object(rock)]);
    assert!(t.in_graveyard(ME, "t_rock").is_some());
}

#[test]
fn for_each_counter_on_each_of_them() {
    let lord = artifact(
        "t_lord",
        "Test Lord",
        "Artifact",
        "Creatures you control get +1/+1 for each charge counter on them.",
    );
    let text = "Put a charge counter on target creature.";
    let mut t = at_the_table(&[lord, spell(text)], &["t_lord", "t_spell"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_lord", vec![]);
    assert_eq!(t.size(mine), (2, 2));
    t.play(ME, "t_spell", vec![object(mine)]);
    assert_eq!(t.size(mine), (3, 3));
}

#[test]
fn for_each_other_creature_than_the_enchanted_one() {
    let text = "Enchanted creature gets +1/+1 for each other creature you control.";
    let mut t = at_the_table(&[aura(text)], &["t_aura"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_aura", vec![object(mine)]);
    assert_eq!(t.size(mine), (2, 2));
    t.play(ME, "t_bear", vec![]);
    assert_eq!(t.size(mine), (3, 3));
}

#[test]
fn each_other_attacking_creature_than_the_enchanted_one() {
    let text = "Whenever enchanted creature attacks, each other attacking creature gets +1/+1 until end of turn.";
    let mut t = at_the_table(&[aura(text)], &["t_aura"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_aura", vec![object(mine)]);
    t.attack(&[mine]);
    t.settle();
    assert_eq!(t.size(mine), (2, 2));
}

#[test]
fn until_end_of_turn_is_for_both() {
    let text = "Target creature gains flying and gets +X/+X until end of turn, where X is that creature's power.";
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_spell", vec![object(mine)]);
    assert_eq!(t.size(mine), (4, 4));
    assert!(has(&t, mine, "flying"));
    t.main(4);
    assert!(!has(&t, mine, "flying"));
}

/// "They" are all of them, also the ones nothing happened to (CR 608.2c).
#[test]
fn what_was_untapped_already_gains_it_too() {
    for (text, size) in [
        (
            "Untap all creatures you control. They gain flying until end of turn.",
            (2, 2),
        ),
        (
            "Double the power of each creature you control until end of turn. Those creatures gain flying until end of turn.",
            (4, 2),
        ),
    ] {
        let mut t = at_the_table(&[spell(text)], &["t_spell"]);
        let (mine, _) = bears(&t);
        t.play(ME, "t_spell", vec![]);
        assert!(has(&t, mine, "flying"), "{text}");
        assert_eq!(t.size(mine), size, "{text}");
    }
}

/// The name of the first token there.
fn token_name(t: &Table) -> String {
    let state = t.drv.session.state();
    let all = &state.player(ME).unwrap().battlefield;
    let token = all.iter().find(|&&o| state.object(o).unwrap().is_token());
    format!("{:?}", state.rare(*token.unwrap()).unwrap().token_spec)
}

#[test]
fn a_name_in_another_name_stays() {
    for (text, name) in [
        (
            "Create a 1/1 red Bear creature token named Servant of Test Spell.",
            "Servant of Test Spell",
        ),
        (
            "Create Test Spell the Second, a legendary 2/2 green Bear creature token.",
            "Test Spell the Second",
        ),
    ] {
        let mut t = at_the_table(&[spell(text)], &["t_spell"]);
        t.play(ME, "t_spell", vec![]);
        assert!(token_name(&t).contains(name), "{}", token_name(&t));
    }
}

#[test]
fn a_token_looks_for_the_card_that_made_it() {
    let text = "Create a 1/1 green Bear creature token. It has \"This token gets +1/+1 for each card named Test Spell in each graveyard.\"";
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    t.play(ME, "t_spell", vec![]);
    let state = t.drv.session.state();
    let all = state.player(ME).unwrap().battlefield.clone();
    let token = all
        .into_iter()
        .find(|&o| state.object(o).unwrap().is_token());
    assert_eq!(t.size(token.unwrap()), (2, 2));
}

#[test]
fn one_for_each_equipment_attached_to_it() {
    let text = "When this creature attacks, create a 1/1 white Cat creature token for each Equipment attached to this creature.";
    let king = creature("t_king", "Test King", "2", text);
    let text = "Equipped creature gets +1/+0.\nEquip {0}";
    let sword = artifact("t_sword", "Test Sword", "Artifact — Equipment", text);
    let hands: &[&[&str]] = &[&["t_king", "t_sword", "t_sword"], &["t_sword"]];
    let mut t = Table::new(&[king, sword], hands);
    t.main(1);
    t.play(ME, "t_king", vec![]);
    t.play(ME, "t_sword", vec![]);
    t.play(ME, "t_sword", vec![]);
    t.main(3);
    let king = t.on_table(ME, "t_king").unwrap();
    let sword = t.all(ME, "t_sword")[0];
    t.activate(ME, sword, &[object(king)]);
    t.settle();
    t.attack(&[king]);
    t.settle();
    assert_eq!(t.tokens(ME), 1, "the other one isn't on it");
}

#[test]
fn all_other_creatures_than_the_chosen_one() {
    let text = "Choose up to one target creature, then destroy all other creatures.";
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_spell", vec![object(mine)]);
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (1, 0));
}

#[test]
fn otherwise_is_when_it_was_neither() {
    let text = "Exile target card from a graveyard. If it was a creature card, create a Treasure token. If it was a land card, create a Treasure token. Otherwise, you gain 3 life.";
    let rock = artifact("t_rock", "Test Rock", "Artifact", "");
    let more = [spell(text), rock, kill_rock()];
    for (which, life) in [("t_bear", 0), ("t_rock", 3)] {
        let mut t = at_the_table(&more, &["t_rock", "t_smash", "t_kill", "t_spell"]);
        let (mine, _) = bears(&t);
        t.play(ME, "t_rock", vec![]);
        let rock = t.on_table(ME, "t_rock").unwrap();
        t.play(ME, "t_smash", vec![object(rock)]);
        t.play(ME, "t_kill", vec![object(mine)]);
        let before = t.life(ME);
        let card = t.in_graveyard(ME, which).unwrap();
        t.play(ME, "t_spell", vec![object(card)]);
        assert_eq!(t.life(ME), before + life, "{which}");
        assert_eq!(t.tokens(ME), usize::from(life == 0), "{which}");
    }
}

fn kill_rock() -> RawCardInput {
    card(
        "t_smash",
        "Test Smash",
        "{0}",
        "Instant",
        "Destroy target artifact.",
    )
}

#[test]
fn without_a_permanent_it_has_no_controller() {
    let text =
        "Destroy up to one target creature. That permanent's controller creates a Treasure token.";
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    t.cast(ME, "t_spell", vec![]);
    t.settle();
    assert_eq!((t.tokens(ME), t.tokens(THEM)), (0, 0));
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    let (_, theirs) = bears(&t);
    t.play(ME, "t_spell", vec![object(theirs)]);
    assert_eq!((t.tokens(ME), t.tokens(THEM)), (0, 1));
}

/// Giving up a creature makes it two cards there, and it was asked before.
#[test]
fn instead_is_asked_once() {
    let text = "Target player sacrifices a creature. If there are two or more cards in your graveyard, that player sacrifices two creatures instead.";
    for (there, left) in [(1, 1), (2, 0)] {
        let more = [spell(text), spare()];
        let mut t = at_the_table(&more, &["t_spare", "t_spare", "t_spell"]);
        t.play(ME, "t_bear", vec![]);
        for _ in 0..there {
            t.play(ME, "t_spare", vec![]);
        }
        t.cast(ME, "t_spell", vec![TargetRef::Player { id: ME }]);
        t.finish();
        assert_eq!(t.count(ME, "t_bear"), left, "{there} there");
    }
}

/// Does next to nothing, and is in the graveyard then.
fn spare() -> RawCardInput {
    card(
        "t_spare",
        "Test Spare",
        "{0}",
        "Sorcery",
        "You gain 1 life.",
    )
}

#[test]
fn two_of_those_revealed_instead_of_one() {
    let text = "Reveal the top four cards of your library. You may put a nonland permanent card from among them onto the battlefield. Put the rest into your graveyard.\nFerocious — If you control a creature with power 4 or greater, you may put two nonland permanent cards onto the battlefield instead of one.";
    let giant = creature("t_giant", "Test Giant", "4", "");
    let on_table = |t: &Table| t.drv.session.state().player(ME).unwrap().battlefield.len();
    for (giants, lands) in [(0, 1), (1, 2)] {
        let more = [spell(text), giant.clone()];
        let mut t = at_the_table(&more, &["t_giant", "t_spell"]);
        for _ in 0..giants {
            t.play(ME, "t_giant", vec![]);
        }
        let (before, hand) = (on_table(&t), t.hand(ME));
        t.cast(ME, "t_spell", vec![]);
        t.settle();
        t.finish();
        assert_eq!(on_table(&t), before + lands);
        assert_eq!(t.hand(ME), hand - 1, "none of them from the hand");
    }
}

#[test]
fn its_searched_for_wherever_it_goes() {
    let text = "Search your library for a basic land card, reveal it, then shuffle and put that card on top. If you control a Bear, put that card onto the battlefield tapped instead.";
    let wood = card("t_wood", "Test Wood", "", "Basic Land — Forest", "");
    let mut t = at_the_table(
        &[spell(text), wood],
        &["t_wood", "t_wood", "t_wood", "t_spell"],
    );
    t.cast(ME, "t_spell", vec![]);
    t.settle();
    t.pick();
    t.finish();
    let wood = t.on_table(ME, "t_wood").unwrap();
    assert!(t.tapped(wood));
}

#[test]
fn one_card_from_the_hand() {
    let text = "Shuffle a card from your hand into your library.";
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    let hand = t.hand(ME);
    t.cast(ME, "t_spell", vec![]);
    t.finish();
    assert_eq!(t.hand(ME), hand - 2, "the spell, and one more");
}

#[test]
fn one_of_each_kind_comes_back() {
    let text = "Return a creature card and an artifact card from your graveyard to your hand.";
    let rock = artifact("t_rock", "Test Rock", "Artifact", "");
    let more = [spell(text), rock, kill_rock()];
    let mut t = at_the_table(&more, &["t_rock", "t_smash", "t_kill", "t_spell"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_rock", vec![]);
    let rock = t.on_table(ME, "t_rock").unwrap();
    t.play(ME, "t_smash", vec![object(rock)]);
    t.play(ME, "t_kill", vec![object(mine)]);
    t.cast(ME, "t_spell", vec![]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_rock").is_none() && t.in_graveyard(ME, "t_bear").is_none());
}

#[test]
fn the_one_in_the_graveyard_comes_back() {
    let text = "When this creature enters, return to your hand the creature card in your graveyard with the greatest power. If two or more cards are tied for greatest power, you choose one of them.";
    let hag = creature("t_hag", "Test Hag", "3", text);
    let mut t = at_the_table(&[hag], &["t_kill", "t_hag"]);
    let (mine, _) = bears(&t);
    t.play(ME, "t_kill", vec![object(mine)]);
    t.cast(ME, "t_hag", vec![]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_bear").is_none());
    assert_eq!(t.count(ME, "t_hag"), 1);
}

#[test]
fn a_card_was_put_into_the_hand() {
    for (kind, life) in [("nonland", 0), ("land", 3)] {
        let text = format!(
            "Look at the top three cards of your library. You may reveal a {kind} card from among them and put it into your hand. Put the rest on the bottom of your library in a random order. If you didn't put a card into your hand this way, you gain 3 life."
        );
        let mut t = at_the_table(&[spell(&text)], &["t_spell"]);
        let (before, hand) = (t.life(ME), t.hand(ME));
        t.cast(ME, "t_spell", vec![]);
        t.settle();
        if t.hand(ME) < hand && matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
            t.pick();
        }
        t.finish();
        let got = t.hand(ME) == hand;
        assert_eq!(got, life == 0, "{kind}: there are no lands");
        assert_eq!(t.life(ME), before + life, "{kind}");
    }
}

/// CR 614.12, with this very example.
#[test]
fn it_says_nothing_about_how_it_enters_itself() {
    let orb = artifact("t_orb", "Test Orb", "Artifact", "Permanents enter tapped.");
    let mut t = at_the_table(&[orb], &["t_orb", "t_orb"]);
    t.play(ME, "t_orb", vec![]);
    let first = t.on_table(ME, "t_orb").unwrap();
    assert!(!t.tapped(first));
    t.play(ME, "t_orb", vec![]);
    let all = t.all(ME, "t_orb");
    assert!(all.iter().all(|&o| t.tapped(o) == (o != first)));
}

#[test]
fn it_is_the_creature_that_blocks() {
    let text = "Untap all creatures you control. Whenever a creature blocks this turn, it gets +0/+1 until end of turn.";
    let mut t = at_the_table(&[spell(text)], &["t_spell"]);
    let (mine, theirs) = bears(&t);
    t.play(ME, "t_spell", vec![]);
    t.attack(&[mine]);
    t.settle();
    t.block(&[(theirs, mine)]);
    t.settle();
    assert_eq!((t.size(mine), t.size(theirs)), ((2, 2), (2, 3)));
}

/// Everybody's own, also when somebody else comes after them.
#[test]
fn everybody_keeps_what_they_turned_over() {
    let text = "Exile any number of target creatures controlled by different players. For each creature exiled this way, its controller reveals cards from the top of their library until they reveal a creature card, puts that card onto the battlefield, then puts the rest on the bottom of their library in a random order.";
    let mut t = at_the_table(&[spell(text)], &["t_bear", "t_bear", "t_spell"]);
    let (mine, _) = bears(&t);
    t.cast(ME, "t_spell", vec![object(mine)]);
    t.finish();
    let new = t.on_table(ME, "t_bear").unwrap();
    assert_ne!(new, mine);
}

/// A step attaches one thing, so this would be less than it says.
#[test]
fn attaching_each_of_them_isnt_read() {
    let text = "For each Equipment you control, you may attach it to a creature you control.";
    let made = magic_compiler::compile_bundle(&[spell(text)], vec![]).unwrap();
    let db = magic_ir::CardDatabase::from_bundle(made).unwrap();
    let id = db.id_by_oracle("t_spell").unwrap();
    assert!(!db.get(id).unwrap().fully_supported);
}
