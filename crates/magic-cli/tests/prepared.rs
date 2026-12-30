//! Prepared permanents, and the copy of their spell in exile (CR 723).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, ObjectFlags, ObjectId, PlayerId, TargetRef};
use magic_ir::Zone;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", type_line, text)
}

/// A 3/3 with this text and a prepare spell.
fn student(text: &str, kind: &str, cost: &str, spell: &str) -> RawCardInput {
    let front = RawFaceInput {
        name: "Test Student".into(),
        mana_cost: "{0}".into(),
        type_line: "Creature — Human Wizard".into(),
        oracle_text: text.into(),
        power: Some("3".into()),
        toughness: Some("3".into()),
        ..Default::default()
    };
    let back = RawFaceInput {
        name: "Test Spell".into(),
        mana_cost: cost.into(),
        type_line: kind.into(),
        oracle_text: spell.into(),
        ..Default::default()
    };
    RawCardInput {
        layout: Some("prepare".into()),
        faces: vec![front, back],
        ..card(
            "t_it",
            "Test Student // Test Spell",
            "{0}",
            "Creature — Human Wizard",
            "",
        )
    }
}

const PREPARED: &str = "This creature enters prepared. (While it's prepared, you may cast a copy of its \
                        spell. Doing so unprepares it.)";

fn draws() -> RawCardInput {
    student(PREPARED, "Sorcery", "{0}", "Draw two cards.")
}

fn exiled(t: &Table) -> Vec<ObjectId> {
    let state = t.drv.session.state();
    state
        .players()
        .iter()
        .flat_map(|p| p.exile.clone())
        .collect()
}

fn is_prepared(t: &Table, id: ObjectId) -> bool {
    let object = t.drv.session.state().object(id).unwrap();
    object.flags.contains(ObjectFlags::PREPARED)
}

fn name(t: &Table, id: ObjectId) -> String {
    magic_engine::world::name(t.drv.session.state(), id)
}

fn casts(t: &Table, who: PlayerId, of: ObjectId) -> Vec<Action> {
    let mut all = t.offered(who, of);
    all.retain(|a| matches!(a, Action::BeginCast { .. }));
    all
}

fn start(it: RawCardInput, others: &[RawCardInput], hand: &[&str]) -> (Table, ObjectId) {
    let mut cards = vec![it];
    cards.extend_from_slice(others);
    let hand = [&["t_it"], hand].concat();
    let mut t = Table::new(&cards, &[&hand, &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    (t, it)
}

#[test]
fn it_enters_prepared_and_its_spell_can_be_cast_once() {
    let (mut t, it) = start(draws(), &[], &[]);
    let copy = exiled(&t);
    assert_eq!(copy.len(), 1, "a copy in exile (CR 723.3c)");
    assert_eq!(name(&t, copy[0]), "Test Spell");
    assert!(is_prepared(&t, it));
    assert_eq!(casts(&t, THEM, copy[0]), []);

    let before = t.hand(ME);
    let cast = casts(&t, ME, copy[0]).pop().expect("it can be cast");
    t.drv.step(ME, cast).unwrap();
    assert!(!is_prepared(&t, it), "once it's cast (CR 723.3c)");
    t.finish();
    assert_eq!(t.hand(ME), before + 2);
    assert_eq!(exiled(&t), [], "the copy is gone");
    let graveyard = &t.drv.session.state().player(ME).unwrap().graveyard;
    assert_eq!(graveyard.len(), 0, "it never was a card");
    assert!(t.on_table(ME, "t_it").is_some());
}

#[test]
fn casting_it_can_be_taken_back() {
    let (mut t, it) = start(
        student(PREPARED, "Sorcery", "{0}", "Destroy target creature."),
        &[],
        &[],
    );
    let copy = exiled(&t)[0];
    let cast = casts(&t, ME, copy).pop().unwrap();
    t.drv.step(ME, cast).unwrap();
    t.drv.step(ME, Action::CancelCast).unwrap();
    assert!(is_prepared(&t, it));
    let copy = exiled(&t)[0];
    assert_eq!(name(&t, copy), "Test Spell");
    let cast = casts(&t, ME, copy).pop().expect("again");
    t.drv.step(ME, cast).unwrap();
    let target = TargetRef::Object { id: it };
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.finish();
    assert!(t.on_table(ME, "t_it").is_none());
}

#[test]
fn it_costs_mana_and_waits_for_its_time() {
    let (t, _) = start(
        student(PREPARED, "Sorcery", "{4}{U}", "Draw two cards."),
        &[],
        &[],
    );
    assert_eq!(casts(&t, ME, exiled(&t)[0]), [], "it isn't free");
    // A sorcery can't be cast in somebody else's turn, an instant can.
    for (kind, can) in [("Sorcery", 0), ("Instant", 1)] {
        let (mut t, _) = start(student(PREPARED, kind, "{0}", "Draw two cards."), &[], &[]);
        t.drv.advance_to(2, magic_ir::GamePhase::Upkeep, 64);
        while t.drv.session.current_actor() != Some(ME) {
            t.drv.pass_priority();
        }
        assert_eq!(casts(&t, ME, exiled(&t)[0]).len(), can, "{kind}");
    }
}

#[test]
fn the_copy_is_gone_when_the_creature_is() {
    let kill = free("t_kill", "Instant", "Destroy target creature.");
    let (mut t, it) = start(draws(), &[kill], &["t_kill"]);
    t.play(ME, "t_kill", vec![object(it)]);
    assert_eq!(exiled(&t), []);
}

#[test]
fn a_spell_that_was_cast_resolves_without_the_creature() {
    let kill = free("t_kill", "Instant", "Destroy target creature.");
    let (mut t, it) = start(draws(), &[kill], &["t_kill"]);
    let cast = casts(&t, ME, exiled(&t)[0]).pop().unwrap();
    t.drv.step(ME, cast).unwrap();
    let before = t.hand(ME);
    t.play(ME, "t_kill", vec![object(it)]);
    t.finish();
    assert_eq!(t.hand(ME), before - 1 + 2);
}

#[test]
fn a_flicker_makes_it_prepared_anew() {
    let text = "Exile target creature you control, then return that card to the battlefield under its \
                owner's control.";
    let (mut t, it) = start(draws(), &[free("t_blink", "Instant", text)], &["t_blink"]);
    let old = exiled(&t)[0];
    t.play(ME, "t_blink", vec![object(it)]);
    let now = exiled(&t);
    assert_eq!(now.len(), 1);
    assert_ne!(now[0], old);
    assert_eq!(casts(&t, ME, now[0]).len(), 1);
}

#[test]
fn whoever_controls_the_creature_may_cast_it() {
    let steal = free("t_steal", "Sorcery", "Gain control of target creature.");
    let cards = [draws(), steal];
    let mut t = Table::new(&cards, &[&["t_it"], &["t_steal"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.main(2);
    t.play(THEM, "t_steal", vec![object(it)]);
    let copy = exiled(&t)[0];
    let cast = casts(&t, THEM, copy).pop().expect("theirs now (CR 723.3c)");
    let before = t.hand(THEM);
    t.drv.step(THEM, cast).unwrap();
    t.finish();
    assert_eq!(t.hand(THEM), before + 2);
}

#[test]
fn it_becomes_prepared_and_unprepared() {
    let text = "{0}: This creature becomes prepared.";
    let tutor = "Target creature becomes unprepared.";
    let tutor = free("t_not", "Instant", tutor);
    let (mut t, it) = start(
        student(text, "Sorcery", "{0}", "Draw two cards."),
        &[tutor],
        &["t_not"],
    );
    assert_eq!(exiled(&t), []);
    for _ in 0..2 {
        t.activate(ME, it, &[]);
        t.finish();
        assert_eq!(
            exiled(&t).len(),
            1,
            "it can't be prepared twice (CR 723.3a)"
        );
    }
    t.play(ME, "t_not", vec![object(it)]);
    assert_eq!(exiled(&t), []);
    assert!(!is_prepared(&t, it));
    t.activate(ME, it, &[]);
    t.finish();
    let cast = casts(&t, ME, exiled(&t)[0]).pop().unwrap();
    t.drv.step(ME, cast).unwrap();
    t.finish();
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(casts(&t, ME, exiled(&t)[0]).len(), 1, "and again");
}

#[test]
fn what_has_no_prepare_spell_doesnt_become_prepared() {
    let teach = free("t_teach", "Instant", "Target creature becomes prepared.");
    let cards = [bear(), teach];
    let mut t = Table::new(&cards, &[&["t_bear", "t_teach"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_teach", vec![object(bear)]);
    assert!(!is_prepared(&t, bear));
    assert_eq!(exiled(&t), []);
}

#[test]
fn a_token_that_copies_it_has_the_spell_and_nothing_else() {
    let text = "Create a token that's a copy of target creature, except it's a 1/1 green Frog.";
    let (mut t, it) = start(draws(), &[free("t_frog", "Sorcery", text)], &["t_frog"]);
    t.play(ME, "t_frog", vec![object(it)]);
    let both = exiled(&t);
    assert_eq!(both.len(), 2);
    let state = t.drv.session.state();
    for id in both {
        let view = magic_engine::faces::active_face_view(state, id).unwrap();
        assert_eq!(view.name, "Test Spell");
        assert!(view.pt.is_none() && view.colors.is_empty() && view.subtypes.is_empty());
        assert_eq!(state.object(id).unwrap().zone, Zone::Exile);
        assert_eq!(casts(&t, ME, id).len(), 1);
    }
}

#[test]
fn it_counts_as_a_spell_that_was_cast_from_exile() {
    let watch = "Whenever you cast a spell from exile, you gain 5 life.";
    let (mut t, _) = start(
        draws(),
        &[free("t_watch", "Enchantment", watch)],
        &["t_watch"],
    );
    t.play(ME, "t_watch", vec![]);
    let before = t.life(ME);
    let cast = casts(&t, ME, exiled(&t)[0]).pop().unwrap();
    t.drv.step(ME, cast).unwrap();
    t.finish();
    assert_eq!(t.life(ME), before + 5);
}

#[test]
fn a_countered_prepare_spell_is_gone() {
    let counter = free("t_counter", "Instant", "Counter target spell.");
    let cards = [draws(), counter];
    let mut t = Table::new(&cards, &[&["t_it"], &["t_counter"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let cast = casts(&t, ME, exiled(&t)[0]).pop().unwrap();
    t.drv.step(ME, cast).unwrap();
    let before = t.hand(ME);
    let spell = *t.drv.session.state().stack().last().unwrap();
    t.drv.pass_priority();
    t.play(THEM, "t_counter", vec![object(spell)]);
    assert_eq!(t.hand(ME), before);
    assert_eq!(exiled(&t), []);
    let graveyard = &t.drv.session.state().player(ME).unwrap().graveyard;
    assert_eq!(graveyard.len(), 0);
}

#[test]
fn phasing_out_takes_the_copy_along() {
    let text = "Target creature phases out.";
    let (mut t, it) = start(draws(), &[free("t_phase", "Instant", text)], &["t_phase"]);
    t.play(ME, "t_phase", vec![object(it)]);
    assert_eq!(exiled(&t), []);
    t.main(3);
    assert!(is_prepared(&t, it));
    assert_eq!(
        casts(&t, ME, exiled(&t)[0]).len(),
        1,
        "back with it (CR 723.3c)"
    );
}
