//! A card that moves is a new object. Who can still find it (CR 400.7), played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::ObjectId;
use magic_ir::{GamePhase, Zone};
use table::*;

fn aura(text: &str) -> RawCardInput {
    let text = format!("Enchant creature\n{text}");
    card("t_aura", "Test Aura", "{0}", "Enchantment — Aura", &text)
}

fn zap() -> RawCardInput {
    let text = "Exile target card from a graveyard.";
    card("t_zap", "Test Zap", "{0}", "Instant", text)
}

/// The aura is on a bear, and that dies.
fn its_creature_dies(aura: RawCardInput) -> (Table, ObjectId) {
    let hand = ["t_bear", "t_aura", "t_kill", "t_zap"];
    let mut t = Table::new(&[bear(), kill(), zap(), aura], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_aura", vec![object(bear)]);
    let on = t.on_table(ME, "t_aura").unwrap();
    assert_eq!(t.attached_to(on), Some(bear));
    t.cast(ME, "t_kill", vec![object(bear)]);
    t.drv.pass_priority();
    t.drv.pass_priority();
    // The aura has gone after it, and its ability waits.
    let there = t.in_graveyard(ME, "t_aura").unwrap();
    (t, there)
}

/// CR 400.7f.
#[test]
fn an_aura_comes_back_when_its_creature_dies() {
    let text = "When enchanted creature dies, return Test Aura to its owner's hand.";
    let (mut t, _) = its_creature_dies(aura(text));
    t.finish();
    t.in_hand(ME, "t_aura");

    // Exiled in between, it's another object again.
    let (mut t, there) = its_creature_dies(aura(text));
    t.play(ME, "t_zap", vec![object(there)]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_aura").is_none());
    let exile = &t.drv.session.state().player(ME).unwrap().exile;
    assert_eq!(exile.len(), 1);
}

#[test]
fn together_with_its_creature() {
    let text = "When enchanted creature dies, return that card to the battlefield under its owner's control. Return Test Aura to the battlefield attached to that creature at the beginning of the next end step.";
    let (mut t, _) = its_creature_dies(aura(text));
    t.finish();
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert!(t.on_table(ME, "t_aura").is_none());
    t.main(2);
    let aura = t.on_table(ME, "t_aura").unwrap();
    assert_eq!(t.attached_to(aura), Some(bear));
}

/// CR 400.7j: by its cost.
#[test]
fn it_was_discarded_for_it() {
    let text = "{0}, Discard Test It: You gain 1 life. Return Test It from your graveyard to the battlefield.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = Table::new(&[bear(), zap(), it], &[&["t_it", "t_zap"], &["t_bear"]]);
    t.main(1);
    let it = t.in_hand(ME, "t_it");
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(t.life(ME), 21);
    assert!(t.on_table(ME, "t_it").is_some());
}

/// CR 400.7e.
#[test]
fn it_was_sacrificed() {
    let text = "{0}, Sacrifice Test It: You gain 1 life.\nWhen you sacrifice Test It, return it to the battlefield under its owner's control at the beginning of the next end step.";
    let it = creature("t_it", "Test It", "2", text);
    let thief = "Whenever an opponent sacrifices a nontoken permanent, put that card onto the battlefield under your control.";
    let thief = creature("t_thief", "Test Thief", "2", thief);
    let mut t = Table::new(&[bear(), it.clone()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let at = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, at, &[]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_it").is_some());
    t.main(2);
    assert!(t.on_table(ME, "t_it").is_some());

    let mut t = Table::new(&[bear(), it, thief], &[&["t_it"], &["t_thief"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    t.play(THEM, "t_thief", vec![]);
    t.drv.pass_priority();
    let at = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, at, &[]);
    t.finish();
    assert!(t.on_table(THEM, "t_it").is_some());
}

/// Somebody else's doing doesn't count.
#[test]
fn killed_in_response_it_stays_there() {
    let text = "{0}: Exile Test It, then return it to the battlefield under its owner's control.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = Table::new(&[bear(), kill(), it], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let at = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, at, &[]);
    t.finish();
    let again = t.on_table(ME, "t_it").unwrap();
    assert_ne!(again, at);
    t.activate(ME, again, &[]);
    t.play(ME, "t_kill", vec![object(again)]);
    t.finish();
    let there = t.in_graveyard(ME, "t_it").unwrap();
    assert_eq!(
        t.drv.session.state().object(there).unwrap().zone,
        Zone::Graveyard
    );
}

/// The "it" of a trigger that's set up for later is the one it was set up about, and the player too.
#[test]
fn later_it_is_still_the_same() {
    let text = "When another creature dies, return it to its owner's hand at the beginning of the next end step.";
    let it = creature("t_it", "Test It", "2", text);
    let hands: [&[&str]; 2] = [&["t_it", "t_kill"], &["t_bear"]];
    let start = || {
        let mut t = Table::new(&[bear(), kill(), it.clone()], &hands);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        t
    };
    let bears = |t: &Table| {
        let state = t.drv.session.state();
        let hand = state.player(THEM).unwrap().hand.iter();
        let def = t.def("t_bear");
        hand.filter(|&&c| state.object(c).unwrap().card_def == def)
            .count()
    };
    let mut t = start();
    let at = t.on_table(THEM, "t_bear").unwrap();
    let before = bears(&t);
    t.drv.pass_priority();
    t.play(ME, "t_kill", vec![object(at)]);
    t.finish();
    assert!(t.in_graveyard(THEM, "t_bear").is_some());
    t.drv.advance_to(2, GamePhase::EndStep, 64);
    t.finish();
    assert!(t.in_graveyard(THEM, "t_bear").is_none());
    assert_eq!(bears(&t), before + 1);

    // In the end step it's the next one that counts (CR 603.7b).
    let mut t = start();
    let at = t.on_table(THEM, "t_bear").unwrap();
    t.drv.advance_to(2, GamePhase::EndStep, 64);
    t.drv.pass_priority();
    t.play(ME, "t_kill", vec![object(at)]);
    t.main(3);
    assert!(t.in_graveyard(THEM, "t_bear").is_some());
    t.main(4);
    assert!(t.in_graveyard(THEM, "t_bear").is_none());
}

/// CR 603.10a: it sees its own sacrifice, once.
#[test]
fn its_own_sacrifice_counts() {
    let text = "Whenever you sacrifice a creature, you gain 1 life.\n{0}, Sacrifice a creature: You gain 10 life.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let at = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, at, &[]);
    t.finish();
    assert_eq!(t.life(ME), 31);
}

/// "That creature" is the one that was dealt the damage, now and at the end of combat.
#[test]
fn the_creature_it_hit() {
    for when in ["", " at end of combat"] {
        let text = format!(
            "Whenever Test It deals combat damage to a creature, destroy that creature{when}."
        );
        let it = creature("t_it", "Test It", "3", &text);
        let wall = creature("t_wall", "Test Wall", "1", "");
        let wall = RawCardInput {
            toughness: Some("9".into()),
            ..wall
        };
        let mut t = Table::new(&[bear(), it, wall], &[&["t_it"], &["t_wall"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.main(2);
        t.play(THEM, "t_wall", vec![]);
        t.main(3);
        let (it, wall) = (
            t.on_table(ME, "t_it").unwrap(),
            t.on_table(THEM, "t_wall").unwrap(),
        );
        t.attack(&[it]);
        t.block(&[(wall, it)]);
        t.main(4);
        assert!(t.on_table(ME, "t_it").is_some(), "{text}");
        assert!(t.on_table(THEM, "t_wall").is_none(), "{text}");
    }
}

/// It was sacrificed for its own ability, and still knows what it was on.
#[test]
fn what_it_was_on_then() {
    let text = "Sacrifice Test Wings: You gain 1 life. Sacrifice equipped creature at the beginning of the next end step.\nEquip {0}";
    let wings = card("t_wings", "Test Wings", "{0}", "Artifact — Equipment", text);
    let mut t = Table::new(&[bear(), wings], &[&["t_wings", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_wings", vec![]);
    let (on, bear) = (
        t.on_table(ME, "t_wings").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    let equip = t.offered(ME, on).pop().unwrap();
    t.drv.step(ME, equip).unwrap();
    t.finish();
    assert_eq!(t.attached_to(on), Some(bear));
    t.activate(ME, on, &[]);
    t.finish();
    assert_eq!(t.life(ME), 21);
    assert!(t.on_table(ME, "t_bear").is_some());
    t.main(2);
    assert!(t.on_table(ME, "t_bear").is_none());
}

/// Welcome to . . .: one that isn't mine is a wall for as long as I have this.
#[test]
fn a_wall_for_each_opponent() {
    let text = "When Test Wall enters, for each opponent, up to one target noncreature artifact they control becomes a 0/4 Wall artifact creature with defender for as long as you control Test Wall.";
    let it = card("t_wall", "Test Wall", "{0}", "Enchantment", text);
    let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "");
    let mut t = Table::new(&[it, rock, bear()], &[&["t_wall", "t_bear"], &["t_rock"]]);
    t.main(2);
    t.play(THEM, "t_rock", vec![]);
    t.main(3);
    let rock = t.on_table(THEM, "t_rock").unwrap();
    t.play(ME, "t_wall", vec![]);
    let target = object(rock);
    t.drv
        .step(ME, magic_engine::Action::SelectTarget { target })
        .unwrap();
    t.finish();
    assert_eq!(t.size(rock), (0, 4));
}
