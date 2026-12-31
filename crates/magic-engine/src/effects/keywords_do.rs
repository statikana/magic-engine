//! What keywords do that no sentence on a card says.

use magic_ir::{
    Amount, CastFreeSpec, CostDef, CostObjectTarget, EffectOp, EffectStep, EventDetail,
    EventFilter, EventKind, GamePhase, ManaCost, SelectionMod, Selector, Span, TriggerDef,
    TriggerScope, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::ask::{self, About, Stop};
use crate::effects::vm::{StepExecOutcome, can_pay_cost_list, note_paid};
use crate::effects::{vm, zones_tokens};
use crate::events::{AtomicEventKind, emit_event};
use crate::id::{ObjectId, PlayerId};
use crate::payment::Payment;
use crate::state::{ControlFlowFrame, DirtyMask, GameState, ObjectFlags};
use crate::triggers::{self, DelayedExpiry, DelayedTriggerEntry, FirstEvent};

/// CR 702.24a. It has the new age counter by now, and `step.amount` says how many it has.
pub(crate) fn cumulative_upkeep(
    state: &mut GameState,
    step: &EffectStep,
    cost: &[CostDef],
    doing: &[EffectStep],
) -> Result<StepExecOutcome, Stop> {
    let who = vm::vm_controller(state);
    let Some(&it) = vm::resolve_selector_objects(state, &step.subject).first() else {
        return Ok(StepExecOutcome::Done);
    };
    let times = vm::resolve_step_amount(state, step, 0).max(0) as usize;
    let cost = this_often(cost, times);
    if !can_pay_cost_list(state, who, it, &cost, 0)
        || !ask::yes(state, who, About::Upkeep(cost.clone()))?
    {
        return zones_tokens::sacrifice_these(state, step, vec![it]);
    }
    if !cost.is_empty() {
        let payment = ask::pay(state, Payment::new(who, it, cost, None))?;
        note_paid(state, payment)?;
    }
    if doing.is_empty() || times == 0 {
        return Ok(StepExecOutcome::Done);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.subframes.push(ControlFlowFrame::SubSteps {
            steps: std::iter::repeat_n(doing, times)
                .flatten()
                .cloned()
                .collect(),
            step_pc: 0,
            event_object: None,
            event_player: None,
            event_amount: None,
            ends_step: true,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

/// The same price this many times over, as one.
fn this_often(cost: &[CostDef], times: usize) -> Vec<CostDef> {
    let mut out = Vec::new();
    for one in cost {
        let mut all = one.clone();
        let more = |n: &mut Box<Amount>| {
            let of = std::mem::replace(n, Box::new(Amount::X));
            **n = match *of {
                Amount::Const { n } => Amount::Const {
                    n: n.saturating_mul(times as i32),
                },
                of => Amount::Mul {
                    factor: times as i32,
                    of: Box::new(of),
                },
            };
        };
        match &mut all {
            CostDef::Mana { cost, .. } => {
                cost.generic = cost.generic.saturating_mul(times as u32);
                cost.pips = std::iter::repeat_n(cost.pips.as_slice(), times)
                    .flatten()
                    .copied()
                    .collect();
                *cost = ManaCost {
                    raw: cost.raw.repeat(times),
                    ..std::mem::take(cost)
                };
            }
            CostDef::PayLife { amount, .. } => more(amount),
            CostDef::PutCounters {
                count,
                on: CostObjectTarget::SelfObj,
                ..
            }
            | CostDef::Sacrifice { count, .. }
            | CostDef::Discard { count, .. }
            | CostDef::ExileFrom { count, .. }
            | CostDef::RemoveCounters { count, .. }
            | CostDef::TapOthers { count, .. } => more(count),
            // Each is chosen on its own.
            _ => {
                out.extend(std::iter::repeat_n(one.clone(), times));
                continue;
            }
        }
        out.push(all);
    }
    out
}

/// CR 702.110: "it exploits a creature" is said of what has the ability, also when that's gone or was
/// the one sacrificed.
pub(crate) fn exploit(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    let player = vm::vm_controller(state);
    let ids = zones_tokens::choose_sacrifice(state, step, &SelectionMod::default())?;
    let was: Vec<_> = ids
        .iter()
        .filter_map(|&id| crate::picture::remembered(state, id))
        .collect();
    let done = zones_tokens::sacrifice_these(state, step, ids)?;
    if let Some(exploiter) = vm::vm_source(state) {
        for exploited_lki in was {
            let gone = state.object(exploited_lki.object_id);
            if gone.is_some_and(|o| o.zone == Zone::Battlefield) {
                continue;
            }
            emit_event(
                state,
                AtomicEventKind::Exploited {
                    player,
                    exploiter,
                    exploited_lki,
                },
            );
        }
    }
    Ok(done)
}

/// CR 702.112b
pub(crate) fn become_renowned(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    for object in vm::resolve_selector_objects(state, &step.subject) {
        let Some(o) = state.object_mut(object) else {
            continue;
        };
        if o.zone != Zone::Battlefield {
            continue;
        }
        o.flags.insert(ObjectFlags::RENOWNED);
        let controller = o.controller;
        state.mark_dirty(DirtyMask::DESIGNATIONS);
        let renowned = AtomicEventKind::BecameRenowned {
            object,
            controller,
            amount: 0,
        };
        emit_event(state, renowned);
    }
    Ok(StepExecOutcome::Done)
}

/// CR 702.88a: "At the beginning of your next upkeep, you may cast this card from exile without paying
/// its mana cost."
pub(crate) fn rebound(state: &mut GameState, card: ObjectId, player: PlayerId) {
    let Some(source_card) = state.object(card).map(|o| o.card_def) else {
        return;
    };
    let at_upkeep = TriggerDef {
        event: EventKind::PhaseBegin,
        filter: EventFilter {
            detail: Some(EventDetail::Phase {
                phase: Some(GamePhase::Upkeep),
                any_main_phase: false,
                enchanted_controller_upkeep: false,
                enchanted_player_upkeep: false,
                enchanted_opponent_end_step: false,
                phase_chosen_player: false,
                turn_filter: None,
            }),
            ..Default::default()
        },
        scope: Some(TriggerScope::ControllerTurn),
        from_zones: Some(ZoneMask::ALL),
        only_once_per_turn: false,
        do_this_once_per_turn: false,
        is_state_trigger: false,
        or: Vec::new(),
        chapter_numbers: SmallVec::new(),
        is_chapter_ability: false,
        spell_delayed: None,
    };
    let cast = CastFreeSpec {
        without_paying_mana_cost: true,
        up_to_count: Some(1),
        ..Default::default()
    };
    let cast = EffectStep {
        op: EffectOp::CastFree {
            spec: Some(Box::new(cast)),
            at_random: false,
            cast_any_number_from_exiled: false,
        },
        subject: Selector::SelfObj,
        actor: None,
        amount: None,
        optional: None,
        gate: None,
        bind_as: None,
        do_this_once_per_turn: false,
        reflexive_trigger: None,
        span: Span::default(),
    };
    let entry = DelayedTriggerEntry {
        id: 0,
        controller: player,
        source_card,
        source_object: Some(card),
        source_lki: crate::picture::remembered(state, card),
        trigger: at_upkeep,
        condition: None,
        targets: Vec::new(),
        effect: vec![cast],
        expiry: DelayedExpiry::NextUpkeep {
            target_player: player,
            min_turn: state.turn_number() + 1,
        },
        watched_objects: SmallVec::new(),
        first_event: FirstEvent::default(),
        x_value: 0,
        bindings: Vec::new(),
    };
    triggers::register_delayed_trigger(state, entry);
}
