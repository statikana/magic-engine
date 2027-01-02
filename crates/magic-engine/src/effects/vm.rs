use std::sync::Arc;

use magic_ir::{
    Amount, Condition, CostDef, CostObjectTarget, EffectStep, ObjectPredicate, OptionalMode,
    OptionalSpec, Ref, ReflexiveEventFilter, SelectionMod, Selector, StepGate, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::action::TargetRef;
use crate::ask::{self, About, Stop};
use crate::costs;
use crate::did::{self, Did, Done, What};
use crate::eval::{
    BoardView, EvalContext, evaluate_amount, evaluate_condition, resolve_player_ref,
};
use crate::filter::{find_objects, matches_object_filter, matches_player_filter};
use crate::id::{ObjectId, PlayerId, StackItemId};
use crate::mana;
use crate::payment::Payment;
use crate::state::{
    ControlFlowFrame, EngineError, GameObject, GameState, LayerCache, LkiSnapshot, NONE_OBJECT_ID,
    RareTurnState, ResolutionBinding, ResolutionVmState, StepAcceptance,
};
use crate::triggers::{self, PendingReflexiveTrigger};
use crate::zones;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepExecOutcome {
    Done,
    Declined,
    Paused {
        prompt_id: u32,
        chooser: PlayerId,
    },
    EnterSubframe,
    /// A player casts something first (`cast_now.rs`).
    Casting,
    GameOver {
        winner: Option<PlayerId>,
    },
}

#[inline]
pub(crate) fn allocate_continuous_effect_id(state: &mut GameState) -> u64 {
    state.allocate_continuous_effect_id()
}

#[inline]
pub(crate) fn rare_turn_state_mut(state: &mut GameState) -> &mut RareTurnState {
    state.rare_turn_state_mut()
}

pub(crate) fn began(frame: &ControlFlowFrame) -> Option<u16> {
    match frame {
        ControlFlowFrame::ForEachPlayer { began, .. } => Some(*began),
        _ => None,
    }
}

/// What this ability has done so far.
pub(crate) fn done(vm: &ResolutionVmState) -> Done<'_> {
    let before = vm.subframes.iter().rev().find_map(|f| match f {
        ControlFlowFrame::RepeatLoop { did_before, .. } => Some(*did_before),
        _ => None,
    });
    Done {
        all: vm.did.get(before.unwrap_or(0)..).unwrap_or(&[]),
        step: vm.step,
        in_round: vm.subframes.iter().rev().find_map(began),
    }
}

/// Evaluates `f` with a freshly populated [`EvalContext`] backed by `BoardView::Cached(state.evaluate_board())`.
pub(crate) fn with_vm_eval<R>(
    state: &GameState,
    f: impl FnOnce(&EvalContext<'_>, &LayerCache) -> R,
) -> R {
    let cache = state.evaluate_board();
    let frame = state.resolution_frames().last();
    let vm = state.resolution_vms().last();
    let (ctrl, src, stack_item_id, x_val) = match vm {
        Some(v) => (v.controller, v.source, Some(v.stack_item), Some(v.x_value)),
        None => (state.priority_player(), None, None, None),
    };
    let stack_entry =
        stack_item_id.and_then(|sid| state.stack_entries().iter().find(|se| se.id == sid));
    let mut ctx = EvalContext::new(ctrl).with_board(BoardView::Cached(cache));
    ctx.source = src;
    ctx.stack_item = stack_entry;
    ctx.x_value = x_val;
    if let Some(fr) = frame {
        ctx.bindings = &fr.bindings;
    }
    let mut spec_slices: SmallVec<[&[TargetRef]; 4]> = SmallVec::new();
    if let Some(v) = vm {
        ctx.targets = &v.targets;
        for s in &v.targets_by_spec {
            spec_slices.push(s.as_slice());
        }
        ctx.step_acted_ids = &v.step_acted_ids;
        ctx.already_selected_controllers = &v.already_selected_controllers;
        ctx.each_loop_player = v.each_loop_player;
        ctx.chosen_opponent = v.chosen_opponent;
        ctx.event_object = v.event_object;
        ctx.event_lki = v.event_lki.as_deref();
        ctx.event_player = v.event_player;
        ctx.event_amount = v.event_amount;
        ctx.defending_player = v.defending_player;
        ctx.done = done(v);
        ctx.sacrificed_cost_lki = &v.paid_with;
        if let Some(ControlFlowFrame::SubSteps {
            event_object,
            event_player,
            event_amount,
            ..
        }) = v.subframes.last()
        {
            if event_object.is_some() {
                ctx.event_object = *event_object;
            }
            if event_player.is_some() {
                ctx.event_player = *event_player;
            }
            if event_amount.is_some() {
                ctx.event_amount = *event_amount;
            }
        }
    }
    if !spec_slices.is_empty() {
        // Safety/lifetime: `spec_slices` lives in this stack frame while `f` executes.
        ctx.targets_by_spec = &spec_slices;
    }
    f(&ctx, cache)
}

#[inline]
pub(crate) fn vm_controller(state: &GameState) -> PlayerId {
    state
        .resolution_vms()
        .last()
        .map_or_else(|| state.priority_player(), |v| v.controller)
}

#[inline]
pub(crate) fn vm_source(state: &GameState) -> Option<ObjectId> {
    state.resolution_vms().last().and_then(|v| v.source)
}

#[inline]
pub(crate) fn vm_stack_item(state: &GameState) -> Option<StackItemId> {
    state.resolution_vms().last().map(|v| v.stack_item)
}

#[inline]
pub(crate) fn active_event_player(state: &GameState) -> Option<PlayerId> {
    let vm = state.resolution_vms().last()?;
    if let Some(ControlFlowFrame::SubSteps { event_player, .. }) = vm.subframes.last()
        && event_player.is_some()
    {
        return *event_player;
    }
    vm.event_player
}

#[inline]
pub(crate) fn active_event_object(state: &GameState) -> Option<ObjectId> {
    let vm = state.resolution_vms().last()?;
    if let Some(ControlFlowFrame::SubSteps { event_object, .. }) = vm.subframes.last()
        && event_object.is_some()
    {
        return *event_object;
    }
    vm.event_object
}

pub(crate) fn current_step_cloned(state: &GameState) -> Option<EffectStep> {
    let vm = state.resolution_vms().last()?;
    if let Some(sub) = vm.subframes.last() {
        return match sub {
            ControlFlowFrame::ForEachPlayer { steps, step_pc, .. }
            | ControlFlowFrame::RepeatLoop { steps, step_pc, .. }
            | ControlFlowFrame::SubSteps { steps, step_pc, .. } => steps.get(*step_pc).cloned(),
        };
    }
    let fr = state.resolution_frames().last()?;
    fr.steps_remaining.get(fr.pc).cloned()
}

/// The list the current step is in.
pub(crate) fn steps_at_hand(state: &GameState) -> &[EffectStep] {
    let sub = state
        .resolution_vms()
        .last()
        .and_then(|v| v.subframes.last());
    match sub {
        Some(
            ControlFlowFrame::SubSteps { steps, .. }
            | ControlFlowFrame::ForEachPlayer { steps, .. }
            | ControlFlowFrame::RepeatLoop { steps, .. },
        ) => steps,
        None => {
            let frame = state.resolution_frames().last();
            frame.map_or(&[], |f| &f.steps_remaining)
        }
    }
}

pub(crate) fn advance_active_pc(state: &mut GameState) {
    if let Some(vm) = state.resolution_vms_mut().last_mut()
        && let Some(sub) = vm.subframes.last_mut()
    {
        match sub {
            ControlFlowFrame::ForEachPlayer { step_pc, .. }
            | ControlFlowFrame::RepeatLoop { step_pc, .. }
            | ControlFlowFrame::SubSteps { step_pc, .. } => {
                *step_pc += 1;
            }
        }
        return;
    }
    if let Some(fr) = state.resolution_frames_mut().last_mut() {
        fr.pc += 1;
    }
}

pub(crate) fn record_step_acceptance(state: &mut GameState, acc: StepAcceptance) {
    if acc == StepAcceptance::Declined
        && let Some(step) = current_step_cloned(state)
    {
        note_not_put(state, &step);
    }
    note_result(state, acc);
}

/// How deep in loops it is, and at which step there.
fn place(state: &GameState) -> Option<(u8, u16)> {
    let vm = state.resolution_vms().last()?;
    let step = match vm.subframes.last() {
        Some(
            ControlFlowFrame::ForEachPlayer { step_pc, .. }
            | ControlFlowFrame::RepeatLoop { step_pc, .. }
            | ControlFlowFrame::SubSteps { step_pc, .. },
        ) => *step_pc,
        None => state.resolution_frames().last()?.pc,
    };
    Some((vm.subframes.len() as u8, step as u16))
}

/// A round in which everybody may do something is over: whether anybody did. Any other just happened.
pub(crate) fn did_anyone(state: &GameState) -> StepAcceptance {
    let round = state.resolution_vms().last().and_then(|vm| {
        let deep = vm.subframes.len() as u8;
        let Some(ControlFlowFrame::ForEachPlayer { steps, .. }) = vm.subframes.last() else {
            return None;
        };
        let may = steps.iter().position(|s| s.optional.is_some())? as u16;
        let here = vm.step_results.iter().rev().take_while(|r| r.0 >= deep);
        let mut asked = here.filter(|r| (r.0, r.1) == (deep, may));
        Some(asked.any(|r| r.2 == StepAcceptance::Accepted))
    });
    match round {
        Some(false) => StepAcceptance::Declined,
        _ => StepAcceptance::Accepted,
    }
}

pub(crate) fn note_result(state: &mut GameState, acc: StepAcceptance) {
    if let Some((deep, step)) = place(state)
        && let Some(vm) = state.resolution_vms_mut().last_mut()
    {
        vm.step_results.push((deep, step, acc));
    }
}

pub(crate) fn evaluate_step_gate(state: &GameState, gate: &StepGate) -> bool {
    let vm = state.resolution_vms().last();
    // In a loop it's the last time that step was there.
    let check_acc = |idx: u16, expected: StepAcceptance| -> bool {
        let Some((vm, (deep, _))) = vm.zip(place(state)) else {
            return false;
        };
        let results = vm.step_results.iter().rev();
        let mut there = results.filter(|r| (r.0, r.1) == (deep, idx));
        there.next().is_some_and(|r| r.2 == expected)
    };
    match gate {
        StepGate::IfPrecedingAccepted { step_index } => {
            check_acc(*step_index, StepAcceptance::Accepted)
        }
        StepGate::IfPrecedingDeclined { step_index } => {
            check_acc(*step_index, StepAcceptance::Declined)
        }
        StepGate::Condition { condition } => {
            with_vm_eval(state, |ctx, _| evaluate_condition(state, condition, ctx))
        }
        StepGate::Combined {
            if_preceding_accepted,
            if_preceding_declined,
            condition,
        } => {
            if let Some(idx) = if_preceding_accepted
                && !check_acc(*idx, StepAcceptance::Accepted)
            {
                return false;
            }
            if let Some(idx) = if_preceding_declined
                && !check_acc(*idx, StepAcceptance::Declined)
            {
                return false;
            }
            if let Some(cond) = condition
                && !with_vm_eval(state, |ctx, _| evaluate_condition(state, cond, ctx))
            {
                return false;
            }
            true
        }
    }
}

/// "If it's untapped, tap it and draw a card" is two steps, and one question: what the first step
/// does doesn't change the answer.
fn asked_once(state: &mut GameState, gate: &StepGate) -> bool {
    let Some((deep, at)) = place(state) else {
        return evaluate_step_gate(state, gate);
    };
    let asks = |condition: &Condition| !matches!(condition, Condition::DidLastOptionalStep);
    let asks = match gate {
        StepGate::Condition { condition } => asks(condition),
        StepGate::Combined { condition, .. } => condition.as_deref().is_some_and(asks),
        _ => false,
    };
    let before = at.checked_sub(1).filter(|_| asks);
    let same = before.filter(|&b| {
        let step = steps_at_hand(state).get(usize::from(b));
        step.is_some_and(|s| s.gate.as_ref() == Some(gate))
    });
    let vm = state.resolution_vms().last();
    let known = same.and_then(|b| {
        let asked = vm?.asked.iter().find(|a| (a.0, a.1) == (deep, b))?;
        Some(asked.2)
    });
    let answer = known.unwrap_or_else(|| evaluate_step_gate(state, gate));
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.asked.retain(|a| (a.0, a.1) != (deep, at));
        vm.asked.push((deep, at, answer));
    }
    answer
}

pub(crate) fn resolve_step_actor(state: &GameState, step: &EffectStep) -> PlayerId {
    let fallback = vm_controller(state);
    let Some(pr) = step.actor.as_ref() else {
        return fallback;
    };
    with_vm_eval(state, |ctx, _| {
        resolve_player_ref(state, pr, ctx).unwrap_or(fallback)
    })
}

pub(crate) fn resolve_step_amount(state: &GameState, step: &EffectStep, default: i32) -> i32 {
    let Some(amt) = step.amount.as_deref() else {
        return default;
    };
    with_vm_eval(state, |ctx, _| evaluate_amount(state, amt, ctx))
}

/// The same where every one of them does it: "each creature deals damage equal to its power".
pub(crate) fn amount_for_each(
    state: &GameState,
    step: &EffectStep,
    of: Option<ObjectId>,
    default: i32,
) -> i32 {
    let Some(amount) = step.amount.as_deref() else {
        return default;
    };
    amount_about(state, amount, of)
}

/// How much that is for this one of what the effect is about.
pub(crate) fn amount_about(state: &GameState, amount: &Amount, of: Option<ObjectId>) -> i32 {
    with_vm_eval(state, |ctx, _| {
        let mut ctx = *ctx;
        ctx.affected = of;
        evaluate_amount(state, amount, &ctx)
    })
}

pub(crate) fn resolve_selector_objects(state: &GameState, subject: &Selector) -> Vec<ObjectId> {
    let mut found = objects_named(state, subject);
    for id in &mut found {
        *id = crate::became::now(state, *id);
    }
    let there = found.iter().any(|&id| state.object(id).is_some());
    // CR 702.26b: as though it didn't exist.
    found.retain(|&id| !state.object(id).is_some_and(GameObject::is_phased_out));
    let what = match subject {
        Selector::SelfObj => "this card",
        Selector::Giver { .. } => "what gives this ability",
        Selector::EventObject => "it",
        Selector::AttachedTo => "what it's on",
        _ => return found,
    };
    if !there {
        crate::pointing::at_nothing(what);
    }
    found
}

fn objects_named(state: &GameState, subject: &Selector) -> Vec<ObjectId> {
    let Some(vm) = state.resolution_vms().last() else {
        return Vec::new();
    };
    let Some(frame) = state.resolution_frames().last() else {
        return Vec::new();
    };
    match subject {
        Selector::SelfObj => vm.source.into_iter().collect(),
        Selector::Giver { id } => vec![ObjectId::unpacked(*id)],
        Selector::Binding { name } => frame
            .bindings
            .iter()
            .rev()
            .find(|b| b.name == *name)
            .map(|b| b.objects.clone())
            .unwrap_or_default(),
        Selector::Target { index } => {
            let idx = usize::from(*index);
            if !vm.targets_by_spec.is_empty() && idx < vm.targets_by_spec.len() {
                vm.targets_by_spec[idx]
                    .iter()
                    .filter_map(|t| match t {
                        TargetRef::Object { id } => Some(*id),
                        _ => None,
                    })
                    .collect()
            } else {
                vm.targets
                    .get(idx)
                    .and_then(|t| match t {
                        TargetRef::Object { id } => Some(*id),
                        _ => None,
                    })
                    .into_iter()
                    .collect()
            }
        }
        Selector::All { filter } => with_vm_eval(state, |ctx, _| find_objects(state, filter, ctx)),
        Selector::EventObject => active_event_object(state).into_iter().collect(),
        Selector::AttachedTo => with_vm_eval(state, |ctx, _| ctx.host(state))
            .into_iter()
            .collect(),
        Selector::LibraryTop { player } => {
            let pid = match player {
                Some(pr) => with_vm_eval(state, |ctx, _| {
                    resolve_player_ref(state, pr, ctx).unwrap_or(vm.controller)
                }),
                None => vm.controller,
            };
            state
                .player(pid)
                .and_then(|p| p.library.last().copied())
                .into_iter()
                .collect()
        }
        Selector::Player { .. } | Selector::PlayerRef { .. } | Selector::None => Vec::new(),
    }
}

/// The one object it names, if it names one.
pub(crate) fn one_object(subject: &Selector) -> Option<magic_ir::Ref> {
    match subject {
        Selector::SelfObj => Some(magic_ir::Ref::SelfObj),
        Selector::Giver { id } => Some(magic_ir::Ref::Giver { id: *id }),
        Selector::EventObject => Some(magic_ir::Ref::EventObject),
        Selector::AttachedTo => Some(magic_ir::Ref::AttachedTo),
        Selector::Target { index } => Some(magic_ir::Ref::Target { index: *index }),
        Selector::Binding { name } => Some(magic_ir::Ref::Binding { name: name.clone() }),
        _ => None,
    }
}

/// What the step is about: like its subject, but "the top five cards" are five.
pub(crate) fn resolve_step_objects(state: &GameState, step: &EffectStep) -> Vec<ObjectId> {
    let Selector::LibraryTop { player } = &step.subject else {
        return resolve_selector_objects(state, &step.subject);
    };
    let whose = player
        .as_ref()
        .and_then(|p| with_vm_eval(state, |ctx, _| resolve_player_ref(state, p, ctx)))
        .unwrap_or_else(|| resolve_step_actor(state, step));
    let count = resolve_step_amount(state, step, 1).max(0) as usize;
    state
        .player(whose)
        .map(|p| p.library.iter().rev().take(count).copied().collect())
        .unwrap_or_default()
}

pub(crate) fn resolve_selector_targets(state: &GameState, subject: &Selector) -> Vec<TargetRef> {
    let Some(vm) = state.resolution_vms().last() else {
        return Vec::new();
    };
    match subject {
        Selector::Target { index } => {
            let idx = usize::from(*index);
            if !vm.targets_by_spec.is_empty() && idx < vm.targets_by_spec.len() {
                vm.targets_by_spec[idx].clone()
            } else {
                vm.targets.get(idx).copied().into_iter().collect()
            }
        }
        Selector::Player { filter } => with_vm_eval(state, |ctx, _| {
            state
                .players()
                .iter()
                .filter(|p| !p.lost && matches_player_filter(state, p.id, filter, ctx))
                .map(|p| TargetRef::Player { id: p.id })
                .collect()
        }),
        Selector::PlayerRef { player } => with_vm_eval(state, |ctx, _| {
            resolve_player_ref(state, player, ctx)
                .map(|id| TargetRef::Player { id })
                .into_iter()
                .collect()
        }),
        _ => resolve_selector_objects(state, subject)
            .into_iter()
            .map(|id| TargetRef::Object { id })
            .collect(),
    }
}

pub(crate) fn resolve_target_players(state: &GameState, step: &EffectStep) -> Vec<PlayerId> {
    let ctrl = vm_controller(state);
    match &step.subject {
        Selector::Player { filter } => with_vm_eval(state, |ctx, _| {
            state
                .players()
                .iter()
                .filter(|p| !p.lost && matches_player_filter(state, p.id, filter, ctx))
                .map(|p| p.id)
                .collect()
        }),
        Selector::PlayerRef { player } => with_vm_eval(state, |ctx, _| {
            resolve_player_ref(state, player, ctx).into_iter().collect()
        }),
        Selector::Target { .. } => {
            let trefs = resolve_selector_targets(state, &step.subject);
            let mut out: Vec<PlayerId> = trefs
                .into_iter()
                .filter_map(|t| match t {
                    TargetRef::Player { id } => Some(id),
                    TargetRef::Object { id } => state.object(id).map(|o| o.controller),
                    TargetRef::Stack { id } => state
                        .stack_entries()
                        .iter()
                        .find(|se| se.id == id)
                        .map(|se| se.controller),
                })
                .collect();
            if out.is_empty()
                && let Some(pr) = step.actor.as_ref()
            {
                out = with_vm_eval(state, |ctx, _| {
                    resolve_player_ref(state, pr, ctx).into_iter().collect()
                });
            }
            out
        }
        Selector::None => vec![resolve_step_actor(state, step)],
        _ => vec![
            step.actor
                .as_ref()
                .map_or(ctrl, |_| resolve_step_actor(state, step)),
        ],
    }
}

/// Which of these the step is about: all of them, or what `select` says somebody chooses.
/// `(who, about)`: who that is unless `select` knows better, and what for.
pub(crate) fn choose(
    state: &mut GameState,
    all: Vec<ObjectId>,
    select: &SelectionMod,
    (who, about): (PlayerId, About),
    zones: ZoneMask,
) -> Result<Vec<ObjectId>, Stop> {
    let (mut all, who, count) = with_vm_eval(state, |ctx, _| {
        let all = match select.filter.as_deref() {
            Some(f) if all.is_empty() => {
                let mut f = f.clone();
                if f.zones.is_empty() {
                    f.zones = zones;
                }
                find_objects(state, &f, ctx)
            }
            Some(f) => {
                let fits = |&id: &ObjectId| matches_object_filter(state, id, f, ctx);
                all.into_iter().filter(fits).collect()
            }
            None => all,
        };
        let opponent = || {
            let mut players = state.players().iter();
            let other = players.find(|p| !p.lost && p.id != ctx.controller);
            ctx.chosen_opponent.or(other.map(|p| p.id))
        };
        let who = match select.chooser {
            Some(magic_ir::ChooserOverride::You) => Some(ctx.controller),
            Some(magic_ir::ChooserOverride::EventPlayer) => ctx.event_player,
            Some(magic_ir::ChooserOverride::Opponent) => opponent(),
            None => None,
        }
        .unwrap_or(who);
        let count = select.choice_count.as_deref();
        let count = count.map(|n| evaluate_amount(state, n, ctx).max(0) as usize);
        (all, who, count)
    });
    let mut seen = Vec::with_capacity(all.len());
    all.retain(|id| {
        let new = !seen.contains(id);
        seen.push(*id);
        new
    });
    if select.is_empty() || (count.is_none() && !select.up_to && !select.at_random) {
        return Ok(all);
    }
    let most = count.unwrap_or(if select.up_to { all.len() } else { 1 });
    if select.at_random {
        let mut picked = Vec::new();
        while picked.len() < most && !all.is_empty() {
            let n = state.rng_mut().next_index(all.len());
            picked.push(all.swap_remove(n));
        }
        return Ok(picked);
    }
    let least = if select.up_to { 0 } else { most };
    ask::which(state, who, about, all, least..=most)
}

pub(crate) fn record_step_bindings(
    state: &mut GameState,
    bind_name: Option<&str>,
    acted: &[(ObjectId, Option<Arc<LkiSnapshot>>)],
) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.step_acted_ids.clear();
        for (id, _) in acted {
            vm.step_acted_ids.push(*id);
        }
    }
    let Some(name) = bind_name else {
        return;
    };
    let mut objects = Vec::with_capacity(acted.len());
    let mut lki = Vec::with_capacity(acted.len());
    for (id, maybe_snap) in acted {
        objects.push(*id);
        if let Some(s) = maybe_snap {
            lki.push(Arc::clone(s));
        } else if let Some(s) = crate::picture::remembered(state, *id) {
            lki.push(s);
        }
    }
    if let Some(fr) = state.resolution_frames_mut().last_mut() {
        if let Some(existing) = fr.bindings.iter_mut().find(|b| b.name == name) {
            existing.objects.clone_from(&objects);
            existing.lki.clone_from(&lki);
            existing.expected = false;
        } else {
            fr.bindings.push(ResolutionBinding {
                expected: false,
                name: name.to_string(),
                objects: objects.clone(),
                lki: lki.clone(),
            });
        }
    }
    if loop_began(state).is_some() {
        together(state, name, &objects, &lki);
    }
}

/// The step at which the round began that this is in, where one player after the other does it.
fn loop_began(state: &GameState) -> Option<u16> {
    let vm = state.resolution_vms().last()?;
    vm.subframes.iter().rev().find_map(began)
}

/// See [`magic_ir::ALL_PLAYERS`].
fn together(state: &mut GameState, name: &str, ids: &[ObjectId], was: &[Arc<LkiSnapshot>]) {
    let Some(fr) = state.resolution_frames_mut().last_mut() else {
        return;
    };
    let name = format!("{name}{}", magic_ir::ALL_PLAYERS);
    match fr.bindings.iter_mut().find(|b| b.name == name) {
        Some(all) => {
            all.objects.extend_from_slice(ids);
            all.lki.extend_from_slice(was);
        }
        None => fr.bindings.push(ResolutionBinding {
            expected: false,
            name,
            objects: ids.to_vec(),
            lki: was.to_vec(),
        }),
    }
}

/// Another round: "that creature" isn't the one from the last.
pub(crate) fn begin_again(state: &mut GameState) {
    fn names(steps: &[EffectStep], all: &mut Vec<String>) {
        for step in steps {
            all.extend(step.bind_as.clone());
            match &step.op {
                magic_ir::EffectOp::ConditionalSequence {
                    then_steps,
                    else_steps,
                    ..
                } => {
                    names(then_steps, all);
                    names(else_steps, all);
                }
                magic_ir::EffectOp::RepeatSequence { steps, .. }
                | magic_ir::EffectOp::ForEachPlayerLoop { steps, .. } => names(steps, all),
                _ => {}
            }
        }
    }
    let mut given = Vec::new();
    let vm = state.resolution_vms().last();
    if let Some(
        ControlFlowFrame::ForEachPlayer { steps, .. } | ControlFlowFrame::RepeatLoop { steps, .. },
    ) = vm.and_then(|vm| vm.subframes.last())
    {
        names(steps, &mut given);
    }
    if let Some(frame) = state.resolution_frames_mut().last_mut() {
        frame.bindings.retain(|b| !given.contains(&b.name));
    }
}

/// The same where all of them did it at once.
pub(crate) fn all_together(state: &mut GameState, bind_name: Option<&str>) {
    let frame = state.resolution_frames().last();
    let Some(name) = bind_name else {
        return;
    };
    let given = frame.and_then(|f| f.bindings.iter().find(|b| b.name == name));
    let (ids, was) = given.map_or_else(Default::default, |b| (b.objects.clone(), b.lki.clone()));
    together(state, name, &ids, &was);
}

/// "If you don't put the card onto the battlefield": it wasn't a land, or nobody wanted to.
fn note_not_put(state: &mut GameState, step: &EffectStep) {
    let onto_battlefield = matches!(
        &step.op,
        magic_ir::EffectOp::Move {
            to: Some(Zone::Battlefield),
            ..
        }
    );
    if onto_battlefield {
        did::note_number(state, What::LeftWhereItWas, None, 0);
    }
}

/// See [`ResolutionBinding::expected`].
fn expect_binding(state: &mut GameState, step: &EffectStep) {
    // The copy is something else than what it's a copy of.
    if matches!(step.op, magic_ir::EffectOp::CopyPermanent { .. }) {
        return;
    }
    // "It deals 1 damage to each creature with flying. Tap those creatures": nothing takes their
    // place later, a step like that moves none of them.
    let hits_them_all = matches!(step.op, magic_ir::EffectOp::Damage { .. })
        && matches!(step.subject, Selector::All { .. });
    let (Some(name), true) = (
        step.bind_as.as_deref(),
        hits_them_all
            || matches!(
                step.subject,
                Selector::Target { .. }
                    | Selector::SelfObj
                    | Selector::Giver { .. }
                    | Selector::EventObject
                    | Selector::AttachedTo
                    | Selector::Binding { .. }
            ),
    ) else {
        return;
    };
    let known = |f: &crate::state::ResolutionFrame| f.bindings.iter().any(|b| b.name == name);
    if state.resolution_frames().last().is_none_or(known) {
        return;
    }
    let objects = resolve_selector_objects(state, &step.subject);
    let lki = objects
        .iter()
        .filter_map(|&id| crate::picture::remembered(state, id))
        .collect();
    if let Some(fr) = state.resolution_frames_mut().last_mut()
        && !objects.is_empty()
    {
        fr.bindings.push(ResolutionBinding {
            expected: true,
            name: name.to_string(),
            objects,
            lki,
        });
    }
}

pub(crate) fn append_step_binding(
    state: &mut GameState,
    bind_name: Option<&str>,
    id: ObjectId,
    maybe_snap: Option<Arc<LkiSnapshot>>,
) {
    if let Some(vm) = state.resolution_vms_mut().last_mut()
        && !vm.step_acted_ids.contains(&id)
    {
        vm.step_acted_ids.push(id);
    }
    let Some(name) = bind_name else {
        return;
    };
    let snap = maybe_snap.or_else(|| crate::picture::remembered(state, id));
    if loop_began(state).is_some() {
        together(state, name, &[id], snap.as_slice());
    }
    if let Some(fr) = state.resolution_frames_mut().last_mut() {
        if let Some(existing) = fr.bindings.iter_mut().find(|b| b.name == name) {
            if std::mem::take(&mut existing.expected) {
                existing.objects.clear();
                existing.lki.clear();
            }
            existing.objects.push(id);
            if let Some(s) = snap {
                existing.lki.push(s);
            }
        } else {
            let mut lki = Vec::new();
            if let Some(s) = snap {
                lki.push(s);
            }
            fr.bindings.push(ResolutionBinding {
                expected: false,
                name: name.to_string(),
                objects: vec![id],
                lki,
            });
        }
    }
}

pub(crate) fn note_revealed(state: &mut GameState, cards: &[ObjectId]) {
    for &id in cards {
        if let Some(was) = crate::picture::remembered(state, id) {
            did::note(state, Did::card(What::Revealed, was, None));
        }
    }
}

/// This step has put a card somewhere else. `what` is the word for how.
pub(crate) fn note_moved(state: &mut GameState, what: What, raw: &zones::MoveRawOutcome) {
    let what = match what {
        What::Moved if raw.to_zone == Zone::Exile => What::Exiled,
        what => what,
    };
    let now = raw.new_id.unwrap_or(raw.old_id);
    let was = raw.lki.clone();
    // From the library nobody saw it go: then it's what it is now.
    if let Some(was) = was.or_else(|| crate::picture::remembered(state, now)) {
        let who = Some(was.controller);
        let did = Did {
            which: Some(raw.old_id),
            who,
            ..Did::card(what, was, Some(raw.to_zone))
        };
        did::note(state, did);
    }
}

pub(crate) fn maybe_queue_reflexive_trigger(state: &mut GameState, step: &EffectStep) {
    let Some(spec) = step.reflexive_trigger.as_deref() else {
        return;
    };
    let Some(vm) = state.resolution_vms().last().cloned() else {
        return;
    };
    let Some(frame) = state.resolution_frames().last() else {
        return;
    };
    let ok = match spec.event_filter {
        None => true,
        // What isn't optional has been done.
        Some(ReflexiveEventFilter::WhenYouDo) => step.optional.is_none() || done(&vm).agreed(),
        Some(ReflexiveEventFilter::DiedThisWay) => vm.did.iter().any(|d| {
            let was = d.was.as_ref();
            d.to == Some(Zone::Graveyard) && was.is_some_and(|w| w.last_zone == Zone::Battlefield)
        }),
        Some(ReflexiveEventFilter::SacrificedThisWay) => done(&vm).any(What::Sacrificed),
        Some(ReflexiveEventFilter::DiscardedThisWay) => done(&vm).any(What::Discarded),
        Some(ReflexiveEventFilter::ExiledThisWay) => done(&vm).any(What::Exiled),
        Some(ReflexiveEventFilter::RemovedCounterThisWay) => {
            done(&vm).sum(What::RemovedCounters) > 0
        }
    };
    if !ok {
        return;
    }
    let source = vm.source.unwrap_or(NONE_OBJECT_ID);
    let source_lki = vm
        .source_lki
        .clone()
        .or_else(|| crate::picture::remembered(state, source))
        .unwrap_or_else(|| Arc::new(crate::picture::nothing(source, vm.controller)));
    let paid_with = with_vm_eval(state, |ctx, _| ctx.cost_lki().to_vec());
    let event_amount = vm.event_amount.or(done(&vm).last_number());
    let ev_obj = vm.step_acted_ids.first().copied().or(vm.event_object);
    let ev_lki = ev_obj.and_then(|id| crate::picture::remembered(state, id));
    triggers::queue_reflexive_trigger(
        state,
        PendingReflexiveTrigger {
            became: vm.became.clone(),
            did: vm.did.clone(),
            id: 0,
            controller: vm.controller,
            source,
            source_lki,
            spec: spec.clone(),
            event_object: ev_obj,
            event_lki: ev_lki.or(vm.event_lki),
            event_player: vm.event_player,
            event_amount,
            bindings: frame.bindings.clone(),
            x_value: vm.x_value,
            paid_with,
        },
    );
}

pub(crate) fn can_pay_cost_list(
    state: &GameState,
    payer: PlayerId,
    source: ObjectId,
    cost_defs: &[CostDef],
    x_value: u32,
) -> bool {
    let ctx = mana::ManaSpendContext::for_generic_cost(payer);
    can_pay_cost_list_with(state, source, cost_defs, x_value, &ctx)
}

pub(crate) fn can_pay_cost_list_with(
    state: &GameState,
    source: ObjectId,
    cost_defs: &[CostDef],
    x_value: u32,
    spend_ctx: &mana::ManaSpendContext,
) -> bool {
    let payer = spend_ctx.player;
    let mut total_mana = magic_ir::ManaCost::default();
    let mut non_mana = Vec::new();
    for c in cost_defs {
        match c {
            CostDef::Mana { cost, .. } => {
                total_mana.generic = total_mana
                    .generic
                    .saturating_add(cost.generic)
                    .saturating_add(x_value.saturating_mul(u32::from(cost.x_count)));
                total_mana.pips.extend(cost.pips.iter().copied());
            }
            CostDef::Choice { options, forage } => {
                if *forage {
                    non_mana.push(c.clone());
                } else if !options
                    .iter()
                    .any(|branch| can_pay_cost_list_with(state, source, branch, x_value, spend_ctx))
                {
                    return false;
                }
            }
            CostDef::Optional { .. } => {}
            other => non_mana.push(other.clone()),
        }
    }
    if !total_mana.is_empty() && !crate::auto_tap::could_pay(state, payer, &total_mana, spend_ctx) {
        return false;
    }
    if !non_mana.is_empty() {
        return costs::can_pay_non_mana_costs(state, payer, source, &non_mana, Some(x_value));
    }
    true
}

/// Pays, and remembers with what: "equal to the sacrificed creature's power".
pub(crate) fn note_paid(state: &mut GameState, payment: Payment) -> Result<(), EngineError> {
    let counters = payment
        .costs
        .iter()
        .any(|c| matches!(c, CostDef::RemoveCounters { .. }));
    let mut did: Vec<Did> = Vec::new();
    for (index, ids) in &payment.chosen {
        if let Some(what) = payment.costs.get(*index).and_then(did::price) {
            let was = ids
                .iter()
                .filter_map(|&id| crate::picture::remembered(state, id));
            did.extend(was.map(|was| Did::card(what, was, None)));
        }
    }
    let paid = payment.pay(state)?;
    if counters {
        did.push(Did::number(What::RemovedCounters, None, paid.x as i32));
    }
    for d in did {
        did::note(state, d);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.x_value = paid.x;
        if !paid.gone.is_empty() {
            vm.paid_with = paid.gone;
        }
    }
    Ok(())
}

pub(crate) fn finish_accepted_step(state: &mut GameState, step: &EffectStep) {
    if step.do_this_once_per_turn {
        let src = vm_source(state).unwrap_or(NONE_OBJECT_ID);
        let z = state.object(src).map_or(Zone::Stack, |o| o.zone);
        let fi = state.object(src).map_or(0, |o| o.active_face_index());
        let pc = state.resolution_frames().last().map_or(0, |f| f.pc);
        triggers::mark_do_this_once_taken(state, src, z, fi, pc);
    }
    if did::note_nothing(state, &step.op) {
        record_step_acceptance(state, StepAcceptance::Declined);
        return;
    }
    record_step_acceptance(state, StepAcceptance::Accepted);
    maybe_queue_reflexive_trigger(state, step);
}

/// "Destroy up to one target permanent. Its controller creates a token": there was none.
fn nobody_does(state: &GameState, step: &EffectStep) -> bool {
    let Some(
        who @ (magic_ir::PlayerRef::ControllerOf { of } | magic_ir::PlayerRef::OwnerOf { of }),
    ) = &step.actor
    else {
        return false;
    };
    let spoken_of = matches!(
        **of,
        magic_ir::Ref::Binding { .. } | magic_ir::Ref::Target { .. }
    );
    spoken_of
        && with_vm_eval(state, |ctx, _| {
            resolve_player_ref(state, who, ctx).is_none()
        })
}

/// One step of what is resolving, unless a condition or whoever may decide is against it.
pub(crate) fn do_step(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.step_acted_ids.clear();
        vm.step = vm.step.saturating_add(1);
    }
    expect_binding(state, step);
    // "If you haven't cast a spell this turn, you may cast that card": it has been cast by now.
    let goes_on = state.resolution_vms().last();
    let goes_on = goes_on.is_some_and(|vm| !vm.cast_so_far.is_empty());
    let gate = step.gate.as_ref().filter(|_| !goes_on);
    if gate.is_some_and(|gate| !asked_once(state, gate)) {
        return Ok(StepExecOutcome::Declined);
    }
    if nobody_does(state, step) {
        return Ok(StepExecOutcome::Declined);
    }
    if step.do_this_once_per_turn {
        let src = vm_source(state).unwrap_or(NONE_OBJECT_ID);
        let key = crate::triggers::OncePerTurnKey {
            object: src,
            zone: state.object(src).map_or(Zone::Stack, |o| o.zone),
            face_index: state.object(src).map_or(0, |o| o.active_face_index()),
            ability_idx: state.resolution_frames().last().map_or(0, |f| f.pc),
            origin: crate::triggers::TriggerAbilityOrigin::Innate { component_index: 0 },
            is_do_this_once: true,
        };
        if state.do_this_once_taken_this_turn().contains(&key) {
            return Ok(StepExecOutcome::Declined);
        }
    }
    // Which card to cast is the question then, and it comes again after each one.
    let casts = matches!(step.op, magic_ir::EffectOp::CastFree { .. });
    let asks_itself = |optional: &OptionalSpec| {
        let vm = state.resolution_vms().last();
        casts && (optional.cost.is_empty() || vm.is_some_and(|vm| !vm.cast_so_far.is_empty()))
    };
    let optional = step.optional.as_ref().filter(|o| !asks_itself(o));
    if let Some(optional) = optional
        && !goes_ahead(state, optional)?
    {
        did::note_nothing(state, &step.op);
        return Ok(StepExecOutcome::Declined);
    }
    super::perform(state, step)
}

/// "A permanent that shares a card type with it": with this one. Whoever pays doesn't know what the
/// effect calls "it".
fn naming_it(state: &GameState, cost: &mut CostDef) {
    let CostDef::Sacrifice {
        target: CostObjectTarget::Filter { filter },
        ..
    } = cost
    else {
        return;
    };
    let frame = state.resolution_frames().last();
    for p in &mut filter.extra {
        if let ObjectPredicate::SharesWith { of, .. } | ObjectPredicate::SameNameAs { of } = p
            && let Ref::Binding { name } = of
            && let Some(b) = frame.and_then(|f| f.bindings.iter().rev().find(|b| b.name == *name))
            && let [one] = b.objects[..]
        {
            *of = Ref::Giver { id: one.packed() };
        }
    }
}

/// The price in numbers, before anybody is asked: "{X}, where X is ~'s power", "life equal to its mana
/// value". Only here it's known what "it" is.
pub(super) fn priced(state: &GameState, cost: &[CostDef]) -> Vec<CostDef> {
    let in_numbers = |c: &CostDef| match c {
        CostDef::ThatMuchMana { amount } => {
            let n = with_vm_eval(state, |ctx, _| evaluate_amount(state, amount, ctx));
            CostDef::Mana {
                cost: magic_ir::ManaCost {
                    generic: n.max(0) as u32,
                    raw: format!("{{{}}}", n.max(0)),
                    ..Default::default()
                },
                x_spend_colors: magic_ir::ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
            }
        }
        // Here only with mana.
        CostDef::Waterbend { cost } => CostDef::Mana {
            cost: cost.clone(),
            x_spend_colors: magic_ir::ColorMask::empty(),
            x_colored_only: false,
            x_max_one_per_color: false,
        },
        c => {
            let mut c = c.clone();
            naming_it(state, &mut c);
            if let Some(n) = costs::how_much(&mut c).filter(|n| !costs::amount_uses_x(n)) {
                *n = Amount::Const {
                    n: with_vm_eval(state, |ctx, _| evaluate_amount(state, n, ctx)).max(0),
                };
            }
            c
        }
    };
    cost.iter().map(in_numbers).collect()
}

/// "You may", "you may pay {2}. If you do", "unless they pay {2}". In a loop it's asked of each
/// player in turn.
fn goes_ahead(state: &mut GameState, optional: &OptionalSpec) -> Result<bool, Stop> {
    let who = with_vm_eval(state, |ctx, _| {
        resolve_player_ref(state, &optional.chooser, ctx).unwrap_or(ctx.controller)
    });
    let source = vm_source(state).unwrap_or(NONE_OBJECT_ID);
    let x = state.resolution_vms().last().map_or(0, |v| v.x_value);
    let unless = optional.mode == OptionalMode::DoUnlessPaid;
    let cost = priced(state, &optional.cost);
    let mut agreed = can_pay_cost_list(state, who, source, &cost, x);
    if agreed {
        let about = match &cost {
            free if free.is_empty() => About::May,
            cost if unless => About::Unless(cost.clone()),
            cost => About::Pay(cost.clone()),
        };
        agreed = ask::yes(state, who, about)?;
    }
    if agreed && !cost.is_empty() {
        // The spell's own X, or one to choose now ("you may pay {X}").
        let x = (x > 0).then_some(x);
        let payment = Payment::new(who, source, cost, x);
        let payment = ask::pay(state, payment)?;
        note_paid(state, payment)?;
    }
    // What counts is whether the step happens.
    let goes_ahead = agreed != unless;
    let what = if goes_ahead {
        What::Agreed
    } else {
        What::Declined
    };
    did::note_number(state, what, who, 0);
    Ok(goes_ahead)
}
