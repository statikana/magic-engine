//! What a player carries out by hand for an ability the compiler doesn't know
//! ([`ChoiceRequest::GuidedResolution`], casual tables only). Each operation goes through the same
//! replacement and event code as an automatic one, so triggers and static abilities still see it.

use super::vm::*;
use super::*;
use crate::action::GuidedOp;
use crate::{AtomicEventKind, DirtyMask, ObjectFlags, emit_event};

/// Applies the operations in order. One that brings up a question of its own (which replacement
/// first, "as this enters") ends the list: moves go last, since only they usually do.
pub(crate) fn apply_guided_ops(
    state: &mut GameState,
    controller: PlayerId,
    ops: &[GuidedOp],
) -> Result<Option<StepExecOutcome>, EngineError> {
    // Shared code wants the step it works for; an unknown ability has none.
    let step = current_step_cloned(state).unwrap_or(EffectStep {
        op: magic_ir::EffectOp::Discover,
        subject: magic_ir::Selector::None,
        actor: None,
        amount: None,
        optional: None,
        gate: None,
        bind_as: None,
        do_this_once_per_turn: false,
        reflexive_trigger: None,
        span: Default::default(),
    });
    let src = vm_source(state);
    let late = |op: &GuidedOp| matches!(op, GuidedOp::Move { .. });
    for op in ops
        .iter()
        .filter(|o| !late(o))
        .chain(ops.iter().filter(|o| late(o)))
    {
        let out = match *op {
            GuidedOp::Draw { player, count } => {
                super::library_hand::run_draw_players(state, &step, &[player], count, false)?
            }
            GuidedOp::Life { player, delta } if delta >= 0 => {
                super::damage_life::run_gain_life_players(state, &[player], delta, false)?
            }
            GuidedOp::Life { player, delta } => {
                let locked = state
                    .evaluate_board()
                    .player(player)
                    .is_some_and(|p| p.life_cant_change);
                if let Some(p) = state.player_mut(player).filter(|_| !locked) {
                    p.life = p.life.saturating_add(delta);
                    state.mark_dirty(DirtyMask::LIFE);
                    emit_event(state, AtomicEventKind::LifeChange { player, delta });
                }
                StepExecOutcome::Done
            }
            GuidedOp::Damage { target, amount } => super::damage_life::run_damage_packets(
                state,
                vec![(src, target, amount)],
                false,
                None,
                None,
            )?,
            GuidedOp::Mill { player, count } => {
                let library = state
                    .player(player)
                    .map(|p| p.library.clone())
                    .unwrap_or_default();
                let mut out = StepExecOutcome::Done;
                for &id in library.iter().rev().take(count as usize) {
                    out = move_one(state, id, Zone::Graveyard, None)?;
                }
                out
            }
            GuidedOp::Counter {
                object,
                ref counter,
                delta,
            } => {
                if let Some(counter) = state.db().counter_id(counter) {
                    if delta < 0 {
                        state.remove_counter(object, counter, delta.unsigned_abs());
                        state.mark_dirty(DirtyMask::COUNTERS);
                    } else if let crate::replace::ReplacementResult::Resolved(out) =
                        crate::replace::resolve_put_counters(
                            state,
                            object,
                            counter,
                            delta as u32,
                            Some(controller),
                            src,
                        )?
                    {
                        super::counters_mods::apply_resolved_put_counters(state, &out, controller);
                    }
                }
                StepExecOutcome::Done
            }
            GuidedOp::SetTapped { object, tapped } => {
                if let Some(o) = state
                    .object_mut(object)
                    .filter(|o| o.zone == Zone::Battlefield)
                    && o.flags.contains(ObjectFlags::TAPPED) != tapped
                {
                    o.flags.set(ObjectFlags::TAPPED, tapped);
                    state.mark_dirty(DirtyMask::TAPPED);
                    emit_event(
                        state,
                        AtomicEventKind::TapStateChanged {
                            object,
                            now_tapped: tapped,
                            actor: Some(controller),
                        },
                    );
                }
                StepExecOutcome::Done
            }
            GuidedOp::Token {
                ref name,
                power,
                toughness,
                count,
            } => {
                let spec = magic_ir::TokenSpec {
                    name: name.clone(),
                    power,
                    toughness,
                    colors: magic_ir::ColorMask::empty(),
                    types: magic_ir::CardTypeMask::CREATURE,
                    supertypes: magic_ir::SupertypeMask::empty(),
                    subtypes: Default::default(),
                    type_line: format!("Token Creature — {name}"),
                    keywords: Default::default(),
                    tapped: false,
                    quoted_abilities: Vec::new(),
                    legendary: false,
                };
                let opts = crate::zones::CreateTokenOptions {
                    created_by_source: src,
                    owner: Some(controller),
                    ..Default::default()
                };
                let mut made = Vec::new();
                for _ in 0..count.min(100) {
                    let (spec, opts) = (spec.clone(), opts.clone());
                    made.push(crate::zones::create_token_raw(
                        state, controller, spec, opts,
                    )?);
                }
                crate::events::tokens_entered(state, controller, &made);
                StepExecOutcome::Done
            }
            GuidedOp::Move { object, to } => {
                let ctrl = (to == Zone::Battlefield).then_some(controller);
                move_one(state, object, to, ctrl)?
            }
        };
        if !matches!(out, StepExecOutcome::Done) {
            return Ok(Some(out));
        }
    }
    Ok(None)
}

fn move_one(
    state: &mut GameState,
    id: ObjectId,
    to: Zone,
    controller: Option<PlayerId>,
) -> Result<StepExecOutcome, EngineError> {
    if state.object(id).is_none_or(|o| o.zone == to) {
        return Ok(StepExecOutcome::Done);
    }
    let opts = crate::zones::MoveRawOptions {
        controller,
        ..Default::default()
    };
    Ok(
        match crate::zones::move_object(state, id, to, opts, None)? {
            crate::zones::MoveObjectOutcome::Paused { prompt_id, chooser } => {
                set_waiting_on_replacement(state, prompt_id, Vec::new(), 0, OP_TAG_MOVE);
                StepExecOutcome::Paused { prompt_id, chooser }
            }
            _ => StepExecOutcome::Done,
        },
    )
}
