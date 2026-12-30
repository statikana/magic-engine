//! Cards with a second face, played: battles that are defeated, and what's cast as its back.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, AttackTarget, ChoiceAnswer, DecisionState, ObjectId};
use magic_ir::Zone;
use table::*;

fn face(name: &str, cost: &str, line: &str, text: &str, size: Option<&str>) -> RawFaceInput {
    RawFaceInput {
        name: name.into(),
        mana_cost: cost.into(),
        type_line: line.into(),
        oracle_text: text.into(),
        power: size.map(Into::into),
        toughness: size.map(Into::into),
        ..Default::default()
    }
}

fn two_faced(front: RawFaceInput, back: RawFaceInput) -> RawCardInput {
    RawCardInput {
        layout: Some("transform".into()),
        faces: vec![front.clone(), back.clone()],
        ..card(
            "t_it",
            &format!("{} // {}", front.name, back.name),
            &front.mana_cost,
            &front.type_line,
            "",
        )
    }
}

fn siege() -> RawCardInput {
    let front = RawFaceInput {
        defense: Some("3".into()),
        ..face(
            "Invasion of Test",
            "{0}",
            "Battle — Siege",
            "When this Siege enters, you gain 1 life.",
            None,
        )
    };
    let back = face("Test Victor", "", "Creature — Bear", "Haste", Some("6"));
    two_faced(front, back)
}

fn defense(t: &Table, id: ObjectId) -> u32 {
    let state = t.drv.session.state();
    state.counter_count(id, state.db().counter_id("defense").unwrap())
}

/// CR 310: its controller attacks it, the opponent protects it, and beaten it comes back as its
/// other side.
#[test]
fn a_siege_is_defeated() {
    let big = creature("t_big", "Test Big", "3", "");
    let mut t = Table::new(&[bear(), big, siege()], &[&["t_it", "t_big"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_big", vec![]);
    t.play(ME, "t_it", vec![]);
    t.finish();
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(defense(&t, it), 3);
    let big = t.on_table(ME, "t_big").unwrap();
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let target = AttackTarget::Battle { id: it };
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        let theirs = t.drv.session.state().active_player() == THEM;
        if theirs && matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            break;
        }
        t.drv.pass_priority();
    }
    let who = t.drv.session.state().active_player();
    assert_eq!(who, THEM);
    let could = t.drv.session.legal_actions(THEM);
    let at_it = |a: &Action| matches!(a, Action::AssignAttacker { target: t, .. } if *t == target);
    assert!(!could.iter().any(at_it), "who protects it can't attack it");
    t.main(3);
    let life = t.life(THEM);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    let attack = Action::AssignAttacker {
        attacker: big,
        target,
    };
    t.drv.step(ME, attack).unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    t.block(&[]);
    while matches!(t.drv.decision(), DecisionState::Priority) {
        t.drv.pass_priority();
    }
    assert!(t.on_table(ME, "t_it").is_none(), "it's exiled");
    assert_eq!(t.drv.session.state().player(ME).unwrap().exile.len(), 1);
    t.finish();
    assert_eq!(t.life(THEM), life);
    let it = t.on_table(ME, "t_it").expect("it's back");
    assert_eq!(t.size(it), (6, 6));
}

/// Burn does it too.
#[test]
fn a_siege_can_be_burned() {
    let burn = card(
        "t_burn",
        "Test Burn",
        "{0}",
        "Sorcery",
        "~ deals 3 damage to any target.",
    );
    let mut t = Table::new(
        &[bear(), burn, siege()],
        &[&["t_it", "t_burn"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.finish();
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_burn", vec![object(it)]);
    t.say(ChoiceAnswer::DonePicking);
    let state = t.drv.session.state();
    let gone = state.player(ME).unwrap().exile.clone();
    assert_eq!(gone.len(), 1);
    assert!(t.offered(ME, gone[0]).is_empty(), "now or never");
}

/// CR 702.146a: cast from the graveyard as its back.
#[test]
fn disturb() {
    let front = face(
        "Test Ghost",
        "{9}{9}",
        "Creature — Bear",
        "Disturb {2}",
        Some("1"),
    );
    let back = face("Test Shade", "", "Creature — Bear", "Flying", Some("4"));
    let ritual = card("t_ritual", "Test Ritual", "{0}", "Sorcery", "Add {C}{C}.");
    let loot = card("t_loot", "Test Loot", "{0}", "Sorcery", "Discard a card.");
    let mut t = Table::new(
        &[bear(), two_faced(front, back), ritual, loot],
        &[&["t_it", "t_ritual", "t_loot"], &["t_bear"]],
    );
    t.main(1);
    t.cast(ME, "t_loot", vec![]);
    t.settle();
    let it = t.in_hand(ME, "t_it");
    t.say(ChoiceAnswer::PickObject { id: it });
    t.finish();
    t.play(ME, "t_ritual", vec![]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    let ways = t.offered(ME, it);
    assert!(matches!(
        ways.as_slice(),
        [Action::BeginCast {
            from_zone: Zone::Graveyard,
            ..
        }]
    ));
    t.drv.step(ME, ways[0].clone()).unwrap();
    t.finish();
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (4, 4));
}

/// "Incubate 2" (CR 701.53a, 111.10i).
fn incubator() -> RawCardInput {
    card(
        "t_incubate",
        "Test Incubate",
        "{0}",
        "Sorcery",
        "Incubate 2.",
    )
}

fn copies_it(text: &str) -> RawCardInput {
    card("t_copy", "Test Copy", "{0}", "Sorcery", text)
}

fn tokens(t: &Table) -> Vec<ObjectId> {
    let state = t.drv.session.state();
    let mut all = state.player(ME).unwrap().battlefield.clone();
    all.retain(|&id| state.object(id).unwrap().is_token());
    all
}

fn is_creature(t: &Table, id: ObjectId) -> bool {
    let board = t.drv.session.state().evaluate_board();
    let types = board.get(id).unwrap().types;
    types.contains(magic_ir::CardTypeMask::CREATURE)
}

fn name(t: &Table, id: ObjectId) -> String {
    magic_engine::world::name(t.drv.session.state(), id)
}

/// An Incubator token, and {2} each time.
fn incubated(others: &[RawCardInput], hand: &[&str]) -> (Table, ObjectId) {
    let gives = card("t_gives", "Test Gives", "{0}", "Sorcery", "Add {C}{C}.");
    let mut cards = vec![incubator(), gives];
    cards.extend_from_slice(others);
    let hand = [&["t_incubate", "t_gives", "t_gives"], hand].concat();
    let mut t = Table::new(&cards, &[&hand, &["t_incubate"]]);
    t.main(1);
    t.play(ME, "t_incubate", vec![]);
    let token = tokens(&t)[0];
    (t, token)
}

fn turn_over(t: &mut Table, token: ObjectId) {
    t.play(ME, "t_gives", vec![]);
    t.activate(ME, token, &[]);
    t.finish();
}

#[test]
fn an_incubator_token_turns_into_a_phyrexian() {
    let (mut t, token) = incubated(&[], &[]);
    assert_eq!(name(&t, token), "Incubator");
    assert!(!is_creature(&t, token));
    assert_eq!(t.offered(ME, token), [], "it costs {{2}}");
    turn_over(&mut t, token);
    assert!(is_creature(&t, token));
    assert_eq!(name(&t, token), "Phyrexian");
    assert_eq!(t.size(token), (2, 2), "with its counters");
    t.play(ME, "t_gives", vec![]);
    assert_eq!(
        t.offered(ME, token),
        [],
        "the back doesn't say \"Transform\""
    );
}

#[test]
fn a_token_that_copies_an_incubator_has_both_sides() {
    let text = "Create a token that's a copy of target artifact.";
    let (mut t, token) = incubated(&[copies_it(text)], &["t_copy"]);
    t.play(ME, "t_copy", vec![object(token)]);
    let all = tokens(&t);
    // Without counters it's 0/0 and dies as soon as it's a creature.
    let other = *all.iter().find(|&&id| id != token).unwrap();
    turn_over(&mut t, other);
    assert_eq!(tokens(&t), [token]);
}

#[test]
fn a_token_that_copies_the_phyrexian_has_it_up() {
    let text = "Create a token that's a copy of target creature. Put three +1/+1 counters on it.";
    let turn = "Transform target artifact.";
    let turn = card("t_turn", "Test Turn", "{0}", "Sorcery", turn);
    let (mut t, token) = incubated(&[copies_it(text), turn], &["t_copy", "t_turn"]);
    turn_over(&mut t, token);
    t.play(ME, "t_copy", vec![object(token)]);
    let all = tokens(&t);
    let other = *all.iter().find(|&&id| id != token).unwrap();
    assert_eq!(
        (name(&t, other).as_str(), t.size(other)),
        ("Phyrexian", (3, 3))
    );
    t.play(ME, "t_turn", vec![object(other)]);
    assert_eq!(name(&t, other), "Incubator", "it turns back (CR 707.8a)");
    assert!(!is_creature(&t, other));
}

#[test]
fn a_clone_of_the_phyrexian_has_one_side() {
    let clone = creature(
        "t_clone",
        "Test Clone",
        "1",
        "You may have this creature enter as a copy of any creature on the battlefield.",
    );
    let turn = "Transform target creature.";
    let turn = card("t_turn", "Test Turn", "{0}", "Sorcery", turn);
    let grow = "Creatures you control get +1/+1.";
    let grow = card("t_grow", "Test Grow", "{0}", "Enchantment", grow);
    let (mut t, token) = incubated(&[clone, turn, grow], &["t_clone", "t_turn", "t_grow"]);
    t.play(ME, "t_grow", vec![]);
    turn_over(&mut t, token);
    t.cast(ME, "t_clone", vec![]);
    t.finish();
    let clone = t.on_table(ME, "t_clone").unwrap();
    assert_eq!(name(&t, clone), "Phyrexian");
    t.play(ME, "t_turn", vec![object(clone)]);
    assert_eq!(name(&t, clone), "Phyrexian", "nothing happens (CR 701.27d)");
}
