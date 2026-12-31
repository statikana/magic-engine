//! Casting from somewhere else than the hand, where it's only allowed so often or for another price.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, ObjectId, PlayerId, TargetRef};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("2".into());
        it.toughness = Some("2".into());
    }
    it
}

/// A way to get what's in the hand into the graveyard.
fn dump() -> RawCardInput {
    free("t_dump", "Artifact", "{0}: Discard your hand.")
}

fn in_the_graveyard(cards: &[RawCardInput], hand: &[&str]) -> Table {
    let hand = [&["t_dump"], hand].concat();
    let cards = [&[dump(), bear()], cards].concat();
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_dump", vec![]);
    t
}

fn empty_the_hand(t: &mut Table) {
    let dump = t.on_table(ME, "t_dump").unwrap();
    t.activate(ME, dump, &[]);
    t.settle();
}

fn ways(t: &Table, who: PlayerId, card: ObjectId) -> Vec<Action> {
    let mut all = t.offered(who, card);
    all.retain(|a| matches!(a, Action::BeginCast { .. } | Action::PlayLand { .. }));
    all
}

fn cast_from_there(t: &mut Table, card: ObjectId, which: usize) {
    let way = ways(t, ME, card)[which].clone();
    t.drv.step(ME, way).unwrap();
    t.finish();
}

/// Karador: one creature each turn, and another one the turn after.
#[test]
fn once_each_turn() {
    let text = "Once during each of your turns, you may cast a creature spell from your graveyard.";
    let ghost = free("t_ghost", "Enchantment", text);
    let elf = free("t_elf", "Creature — Elf", "");
    let mut t = in_the_graveyard(&[ghost, elf], &["t_ghost", "t_bear", "t_elf"]);
    t.play(ME, "t_ghost", vec![]);
    empty_the_hand(&mut t);
    let bear = t.in_graveyard(ME, "t_bear").unwrap();
    let elf = t.in_graveyard(ME, "t_elf").unwrap();
    assert_eq!((ways(&t, ME, bear).len(), ways(&t, ME, elf).len()), (1, 1));
    cast_from_there(&mut t, bear, 0);
    assert_eq!(t.count(ME, "t_bear"), 1);
    assert_eq!(ways(&t, ME, elf).len(), 0);
    t.main(3);
    cast_from_there(&mut t, elf, 0);
    assert_eq!(t.count(ME, "t_elf"), 1);
}

/// Muldrotha: an artifact creature is cast as one or the other, and that one is used up.
#[test]
fn one_of_each_type() {
    let text = "During each of your turns, you may play a land and cast a permanent spell of each permanent type from \
                your graveyard.";
    let tide = free("t_tide", "Enchantment", text);
    let golem = free("t_golem", "Artifact Creature — Golem", "");
    let land = free("t_land", "Land", "");
    let hand = ["t_tide", "t_golem", "t_bear", "t_relic", "t_land", "t_land"];
    let relic = free("t_relic", "Artifact", "");
    let mut t = in_the_graveyard(&[tide, golem, land, relic], &hand);
    t.play(ME, "t_tide", vec![]);
    empty_the_hand(&mut t);
    let [golem, bear, relic, land] =
        ["t_golem", "t_bear", "t_relic", "t_land"].map(|id| t.in_graveyard(ME, id).unwrap());
    assert_eq!(ways(&t, ME, golem).len(), 2);
    let ways_now = |t: &Table| [golem, bear, relic].map(|id| ways(t, ME, id).len());
    cast_from_there(&mut t, golem, 0);
    let left = ways_now(&t);
    // As one of the two: the other type is still there.
    assert_eq!(left[1] + left[2], 1);
    let play = ways(&t, ME, land)[0].clone();
    t.drv.step(ME, play).unwrap();
    assert_eq!(t.count(ME, "t_land"), 1);
    let other = t.in_graveyard(ME, "t_land").unwrap();
    assert_eq!(ways(&t, ME, other).len(), 0);
}

/// Demonic Embrace and others: the price comes on top.
#[test]
fn from_the_graveyard_for_more() {
    let text = "You may cast this card from your graveyard by paying 3 life in addition to paying its other costs.";
    let back = free("t_back", "Creature — Demon", text);
    let mut t = in_the_graveyard(&[back], &["t_back"]);
    empty_the_hand(&mut t);
    let back = t.in_graveyard(ME, "t_back").unwrap();
    cast_from_there(&mut t, back, 0);
    assert_eq!((t.count(ME, "t_back"), t.life(ME)), (1, 17));
}

/// Rout: {2} more at a time when it couldn't be cast otherwise.
#[test]
fn flash_for_more() {
    let text = "You may cast this spell as though it had flash if you pay {2} more to cast it.\nDestroy all creatures.";
    let hands: [&[&str]; 2] = [&["t_rout", "t_mana"], &["t_bear"]];
    let mut t = Table::new(&[free("t_rout", "Sorcery", text), mana(), bear()], &hands);
    t.main(1);
    let rout = t.in_hand(ME, "t_rout");
    assert_eq!(ways(&t, ME, rout).len(), 1);
    t.play(ME, "t_mana", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.drv.pass_priority();
    let way = ways(&t, ME, rout);
    assert_eq!(way.len(), 1);
    t.drv.step(ME, way[0].clone()).unwrap();
    t.finish();
    assert_eq!(t.count(THEM, "t_bear"), 0);
    let mana = t.on_table(ME, "t_mana").unwrap();
    assert!(t.tapped(mana));
}

/// Bolas's Citadel: life for a spell from the library, and only that.
#[test]
fn life_for_a_spell_from_the_library() {
    let text = "You may look at the top card of your library any time.\nYou may play lands and cast spells from the top \
                of your library. If you cast a spell this way, pay life equal to its mana value rather than pay its \
                mana cost.";
    let citadel = free("t_citadel", "Artifact", text);
    let mut big = free("t_big", "Creature — Giant", "");
    big.mana_cost = "{3}{G}{G}".into();
    let top = free(
        "t_top",
        "Sorcery",
        "Put a card from your hand on top of your library.",
    );
    let hands: [&[&str]; 2] = [&["t_citadel", "t_top", "t_big"], &["t_bear"]];
    let mut t = Table::new(&[citadel, big, top, bear()], &hands);
    t.main(1);
    t.play(ME, "t_citadel", vec![]);
    let big = t.in_hand(ME, "t_big");
    assert_eq!(ways(&t, ME, big).len(), 0);
    t.play(ME, "t_top", vec![]);
    t.say(magic_engine::ChoiceAnswer::PickObject { id: big });
    t.finish();
    let me = t.drv.session.state().player(ME).unwrap();
    let big = *me.library.last().unwrap();
    assert_eq!(ways(&t, ME, big).len(), 1);
    cast_from_there(&mut t, big, 0);
    assert_eq!((t.count(ME, "t_big"), t.life(ME)), (1, 15));
}

/// What kind of spells it's about says nothing about the lands.
#[test]
fn lands_and_some_spells() {
    let text = "You may play lands and cast creature spells from the top of your library.";
    let book = free("t_book", "Artifact", text);
    let land = free("t_land", "Land", "");
    let top = free(
        "t_top",
        "Sorcery",
        "Put a card from your hand on top of your library.",
    );
    let hands: [&[&str]; 2] = [&["t_book", "t_top", "t_land"], &["t_bear"]];
    let mut t = Table::new(&[book, land, top, bear()], &hands);
    t.main(1);
    t.play(ME, "t_book", vec![]);
    let land = t.in_hand(ME, "t_land");
    t.play(ME, "t_top", vec![]);
    t.say(magic_engine::ChoiceAnswer::PickObject { id: land });
    t.finish();
    let me = t.drv.session.state().player(ME).unwrap();
    let land = *me.library.last().unwrap();
    assert_eq!(ways(&t, ME, land).len(), 1);
}

#[test]
fn a_target_for_a_spell_from_the_graveyard() {
    let text = "Once during each of your turns, you may cast an instant or sorcery spell from your graveyard.";
    let book = free("t_book", "Artifact", text);
    let bolt = free(
        "t_bolt",
        "Instant",
        "This spell deals 3 damage to any target.",
    );
    let mut t = in_the_graveyard(&[book, bolt], &["t_book", "t_bolt"]);
    t.play(ME, "t_book", vec![]);
    empty_the_hand(&mut t);
    let bolt = t.in_graveyard(ME, "t_bolt").unwrap();
    let way = ways(&t, ME, bolt)[0].clone();
    t.drv.step(ME, way).unwrap();
    let target = TargetRef::Player { id: THEM };
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.finish();
    assert_eq!(t.life(THEM), 17);
}

/// Somebody else's graveyard isn't yours, though the card in it is an Equipment too.
#[test]
fn only_your_own_graveyard() {
    let text = "You may cast creature spells from your graveyard.";
    let cards = [free("t_book", "Artifact", text), dump(), bear()];
    let hands: [&[&str]; 2] = [&["t_dump", "t_book", "t_bear"], &["t_dump", "t_bear"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_book", vec![]);
    t.play(ME, "t_dump", vec![]);
    empty_the_hand(&mut t);
    t.main(2);
    t.play(THEM, "t_dump", vec![]);
    let dump = t.on_table(THEM, "t_dump").unwrap();
    t.activate(THEM, dump, &[]);
    t.main(3);
    let [mine, theirs] = [ME, THEM].map(|who| t.in_graveyard(who, "t_bear").unwrap());
    assert_eq!(
        (ways(&t, ME, mine).len(), ways(&t, ME, theirs).len()),
        (1, 0)
    );
}

fn adventurer(half: &str) -> RawCardInput {
    let face = |name: &str, cost: &str, line: &str, text: &str| RawFaceInput {
        name: name.into(),
        mana_cost: cost.into(),
        type_line: line.into(),
        oracle_text: text.into(),
        power: line.contains("Creature").then(|| "2".into()),
        toughness: line.contains("Creature").then(|| "2".into()),
        ..Default::default()
    };
    RawCardInput {
        oracle_id: "t_trip".into(),
        name: "Test Bear // Test Trip".into(),
        layout: Some("adventure".into()),
        mana_cost: "{4}".into(),
        type_line: "Creature — Bear".into(),
        faces: vec![
            face("Test Bear", "{4}", "Creature — Bear", ""),
            face(
                "Test Trip",
                "{2}",
                &format!("Sorcery — {half}"),
                "Target opponent loses 5 life.",
            ),
        ],
        ..Default::default()
    }
}

/// CR 715.3a, 118.9: another price can be paid for either half, and it still goes on an adventure, or
/// back into the library (CR 720.3d).
#[test]
fn another_price_for_a_half() {
    let text = "You may cast spells from your hand without paying their mana costs.";
    let only = "You may cast sorcery spells from your hand without paying their mana costs.";
    for (text, all, half) in [
        (text, 2, "Adventure"),
        (only, 1, "Adventure"),
        (text, 2, "Omen"),
    ] {
        let cards = [
            free("t_book", "Enchantment", text),
            adventurer(half),
            bear(),
        ];
        let hands: [&[&str]; 2] = [&["t_book", "t_trip"], &["t_bear"]];
        let mut t = Table::new(&cards, &hands);
        t.main(1);
        t.play(ME, "t_book", vec![]);
        let trip = t.in_hand(ME, "t_trip");
        let ways = ways(&t, ME, trip);
        assert_eq!(ways.len(), all, "{text}");
        t.drv.step(ME, ways[all - 1].clone()).unwrap();
        let target = TargetRef::Player { id: THEM };
        t.drv.step(ME, Action::SelectTarget { target }).unwrap();
        t.finish();
        let me = t.drv.session.state().player(ME).unwrap();
        let exiled = usize::from(half == "Adventure");
        assert_eq!((me.exile.len(), me.graveyard.len()), (exiled, 0));
        assert_eq!(t.life(THEM), 15);
    }
}
