//! Eleven rules that were wrong in small ways, each played from a made-up card's text.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, AttackTarget, ChoiceRequest, DecisionState, PlayerId, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn free(id: &str, name: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, name, "{0}", type_line, text)
}

/// With a bear, so everyone can have a card.
fn table(cards: &[RawCardInput], hands: &[&[&str]]) -> Table {
    Table::new(&[cards, &[bear()]].concat(), hands)
}

fn instant(id: &str, name: &str, text: &str) -> RawCardInput {
    free(id, name, "Instant", text)
}

fn face(name: &str, cost: &str, text: &str) -> RawFaceInput {
    RawFaceInput {
        name: name.into(),
        mana_cost: cost.into(),
        type_line: "Creature — Bear".into(),
        oracle_text: text.into(),
        power: Some("2".into()),
        toughness: Some("2".into()),
        ..Default::default()
    }
}

/// A creature with this on its front, and a back that says nothing.
fn two_faced(text: &str) -> RawCardInput {
    RawCardInput {
        layout: Some("transform".into()),
        faces: vec![face("Test Front", "{0}", text), face("Test Back", "", "")],
        ..creature("t_two", "Test Front // Test Back", "2", "")
    }
}

fn spell_on_top(t: &Table) -> TargetRef {
    object(*t.drv.session.state().stack().last().unwrap())
}

fn exiled(t: &Table, who: PlayerId) -> usize {
    t.drv.session.state().player(who).unwrap().exile.len()
}

fn up_to(t: &mut Table, who: PlayerId) {
    while t.drv.session.current_actor() != Some(who) {
        t.drv.pass_priority();
    }
}

fn on(t: &Table, who: PlayerId, id: &str) -> TargetRef {
    object(t.on_table(who, id).unwrap())
}

// ---- 1. Transforming once ------------------------------------------------------------------------

fn side(t: &Table) -> u8 {
    let it = t.on_table(ME, "t_two").unwrap();
    t.drv
        .session
        .state()
        .object(it)
        .unwrap()
        .active_face_index()
}

/// CR 701.27g: two delayed triggers, made before it transformed.
#[test]
fn two_delayed_triggers_transform_it_once() {
    let text = "Whenever another creature you control dies, transform this creature at the beginning \
                of the next upkeep.";
    let sweep = instant("t_sweep", "Test Sweep", "Destroy all tokens.");
    let two = instant(
        "t_make",
        "Test Make",
        "Create two 1/1 white Soldier creature tokens.",
    );
    let hand = ["t_two", "t_make", "t_sweep"];
    let mut t = table(&[two_faced(text), sweep, two], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    t.play(ME, "t_make", vec![]);
    t.play(ME, "t_sweep", vec![]);
    assert_eq!((t.tokens(ME), side(&t)), (0, 0));
    t.main(2);
    assert_eq!(side(&t), 1);
}

/// The same for an activated ability, but only for what was there before, and only for its own.
#[test]
fn its_own_ability_is_too_late_once_it_has_transformed() {
    let moon = instant("t_moon", "Test Moon", "Transform target creature.");
    let hand = ["t_two", "t_moon"];
    let mut t = table(&[two_faced("Vigilance"), moon], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    let at = on(&t, ME, "t_two");
    t.play(ME, "t_moon", vec![at]);
    assert_eq!(side(&t), 1);

    let turn = "{0}: Transform this creature.";
    let moon = instant("t_moon", "Test Moon", "Transform target creature.");
    let mut both = two_faced(turn);
    both.faces[1].oracle_text = turn.into();
    let mut t = table(&[both, moon], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    let it = t.on_table(ME, "t_two").unwrap();
    t.activate(ME, it, &[]);
    t.activate(ME, it, &[]);
    t.settle();
    assert_eq!(side(&t), 1, "the second one was there already");
    t.activate(ME, it, &[]);
    t.settle();
    assert_eq!(side(&t), 0, "this one is new");
    // Another card's spell always does.
    t.activate(ME, it, &[]);
    t.cast(ME, "t_moon", vec![object(it)]);
    t.settle();
    assert_eq!(side(&t), 1, "the spell, and then not the ability");
}
