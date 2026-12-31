//! Cards that players move themselves from their hand or graveyard, and what happens to those who didn't.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, ObjectId, PlayerId, TargetRef};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

/// This player takes this card, or none.
fn takes(t: &mut Table, who: PlayerId, id: Option<ObjectId>) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    t.say(match id {
        Some(id) => ChoiceAnswer::PickObject { id },
        None => ChoiceAnswer::DonePicking,
    });
}

/// Show and Tell: nobody sees what the others put down before all have chosen.
#[test]
fn everybody_chooses_and_then_they_enter_at_once() {
    let text = "Each player may put an artifact, creature, enchantment, or land card from their hand onto the battlefield.";
    let watch = free(
        "t_watch",
        "Creature — Elf",
        "When this creature enters, you gain 1 life for each creature.",
    );
    let hands: [&[&str]; 2] = [&["t_show", "t_watch"], &["t_bear", "t_relic"]];
    let relic = free("t_relic", "Artifact", "");
    let mut t = Table::new(
        &[free("t_show", "Sorcery", text), watch, relic, bear()],
        &hands,
    );
    t.main(1);
    t.play(ME, "t_show", vec![]);
    let (mine, theirs) = (t.in_hand(ME, "t_watch"), t.in_hand(THEM, "t_bear"));
    takes(&mut t, ME, Some(mine));
    assert_eq!(t.count(ME, "t_watch"), 0);
    takes(&mut t, THEM, Some(theirs));
    assert_eq!((t.count(ME, "t_watch"), t.count(THEM, "t_bear")), (1, 1));
    t.finish();
    assert_eq!(t.life(ME), 22);
    assert_eq!(t.count(THEM, "t_relic"), 0);
}

/// Kynaios and Tiro of Meletis.
#[test]
fn each_opponent_who_didnt() {
    let text = "Each player may put a creature card from their hand onto the battlefield, then each opponent who didn't \
                draws a card.";
    let hands: [&[&str]; 3] = [&["t_show"], &["t_bear"], &["t_bear"]];
    let mut t = Table::new(&[free("t_show", "Sorcery", text), bear()], &hands);
    t.main(1);
    t.play(ME, "t_show", vec![]);
    let before = [ME, THEM, THIRD].map(|p| t.hand(p));
    let bear = t.in_hand(THEM, "t_bear");
    // I have none, so I'm not asked. I didn't either, but I'm no opponent.
    takes(&mut t, THEM, Some(bear));
    takes(&mut t, THIRD, None);
    let after = [ME, THEM, THIRD].map(|p| t.hand(p));
    assert_eq!(after, [before[0], before[1] - 1, before[2] + 1]);
}

/// Eureka: in turn, and again until a round goes by without anything.
#[test]
fn until_nobody_wants_to() {
    let text = "Starting with you, each player may put a permanent card from their hand onto the battlefield. Repeat \
                this process until no one puts a card onto the battlefield.";
    let relic = free("t_relic", "Artifact", "");
    let hands: [&[&str]; 2] = [&["t_show", "t_bear", "t_relic"], &["t_bear"]];
    let mut t = Table::new(&[free("t_show", "Sorcery", text), relic, bear()], &hands);
    t.main(1);
    t.play(ME, "t_show", vec![]);
    let (bear, relic) = (t.in_hand(ME, "t_bear"), t.in_hand(ME, "t_relic"));
    let theirs = t.in_hand(THEM, "t_bear");
    takes(&mut t, ME, Some(bear));
    assert_eq!(t.count(ME, "t_bear"), 1);
    takes(&mut t, THEM, None);
    takes(&mut t, ME, None);
    takes(&mut t, THEM, Some(theirs));
    takes(&mut t, ME, None);
    takes(&mut t, THEM, None);
    assert!(t.drv.session.state().stack().is_empty());
    assert_eq!(t.in_hand(ME, "t_relic"), relic);
}

#[test]
fn two_cards_and_no_targets() {
    let text = "Return up to two creature cards from your graveyard to your hand.";
    let empty = free("t_empty", "Sorcery", "Each player discards their hand.");
    let hands: [&[&str]; 2] = [
        &["t_empty", "t_bear", "t_bear", "t_bear", "t_relic"],
        &["t_bear"],
    ];
    let back = free("t_back", "Artifact", &format!("{{T}}: {text}"));
    let relic = free("t_relic", "Artifact", "");
    let mut hands = hands.to_vec();
    let mine = [hands[0], &["t_back"]].concat();
    hands[0] = &mine;
    let mut t = Table::new(&[back, empty, relic, bear()], &hands);
    t.main(1);
    t.play(ME, "t_back", vec![]);
    t.play(ME, "t_empty", vec![]);
    let back = t.on_table(ME, "t_back").unwrap();
    t.activate(ME, back, &[]);
    t.settle();
    let state = t.drv.session.state();
    let bears: Vec<ObjectId> = state
        .player(ME)
        .unwrap()
        .graveyard
        .iter()
        .copied()
        .collect();
    let bears: Vec<ObjectId> = bears
        .into_iter()
        .filter(|&id| state.object(id).unwrap().card_def == t.def("t_bear"))
        .collect();
    assert!(bears.len() >= 3);
    takes(&mut t, ME, Some(bears[0]));
    takes(&mut t, ME, Some(bears[2]));
    t.finish();
    assert_eq!(t.hand(ME), 2);
    assert!(t.in_graveyard(ME, "t_bear").is_some());
}

#[test]
fn damage_for_each() {
    let text = "Test t_burn deals 2 damage to target player for each creature you control.";
    let mut t = Table::new(
        &[free("t_burn", "Sorcery", text), bear()],
        &[&["t_burn", "t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let them = magic_engine::TargetRef::Player { id: THEM };
    t.play(ME, "t_burn", vec![them]);
    assert_eq!(t.life(THEM), 16);
}

/// Simian Spirit Guide. On the table it makes none.
#[test]
fn mana_from_hand() {
    let guide = free(
        "t_guide",
        "Creature — Ape Spirit",
        "Exile this card from your hand: Add {R}.",
    );
    let bolt = card(
        "t_bolt",
        "Test bolt",
        "{R}",
        "Instant",
        "Test bolt deals 3 damage to any target.",
    );
    let hands: [&[&str]; 2] = [&["t_guide", "t_guide", "t_bolt"], &["t_bear"]];
    let mut t = Table::new(&[guide, bolt, bear()], &hands);
    t.main(1);
    t.play(ME, "t_guide", vec![]);
    let there = t.on_table(ME, "t_guide").unwrap();
    assert_eq!(t.offered(ME, there).len(), 0);
    let guide = t.in_hand(ME, "t_guide");
    let mana = t.offered(ME, guide).into_iter();
    let mana = mana.filter(|a| matches!(a, Action::TapMana { .. }));
    let mana: Vec<Action> = mana.collect();
    t.drv.step(ME, mana[0].clone()).unwrap();
    assert_eq!(t.drv.session.state().player(ME).unwrap().exile.len(), 1);
    t.play(ME, "t_bolt", vec![TargetRef::Player { id: THEM }]);
    assert_eq!(t.life(THEM), 17);
}

/// Jack-o'-Lantern, of any color.
#[test]
fn mana_from_the_graveyard() {
    let text = "{T}, Sacrifice this artifact: You gain 1 life.\n{1}, Exile this card from your graveyard: Add one mana \
                of any color.";
    let lantern = free("t_lantern", "Artifact", text);
    let hands: [&[&str]; 2] = [&["t_lantern", "t_mana"], &["t_bear"]];
    let mut t = Table::new(&[lantern, mana(), bear()], &hands);
    t.main(1);
    t.play(ME, "t_lantern", vec![]);
    let there = t.on_table(ME, "t_lantern").unwrap();
    t.activate(ME, there, &[]);
    t.settle();
    let gone = t.in_graveyard(ME, "t_lantern").unwrap();
    let mana = |a: &Action| matches!(a, Action::TapMana { .. });
    assert!(!t.offered(ME, gone).iter().any(mana));
    t.mana(ME);
    let makes = t.offered(ME, gone).into_iter().find(mana).unwrap();
    t.drv.step(ME, makes).unwrap();
    t.say(ChoiceAnswer::PickMode { index: 1 });
    let me = t.drv.session.state().player(ME).unwrap();
    assert_eq!(me.exile.len(), 1);
    assert_eq!(me.mana_pool[1], 1);
}
