//! What happens instead of something else, or along with it (CR 614.6): steps of whatever replaced the
//! event, which have their own "you" and "this". They come right away: in the middle of what's
//! resolving if the event did, and otherwise before anybody can do anything.

use std::sync::Arc;

use magic_ir::{
    Amount, Duration, EffectOp, EffectStep, EventKind, PlayerRef, ReplacementDef, ReplacementWith,
    Selector,
};
use serde::{Deserialize, Serialize};

use crate::action::TargetRef;
use crate::ask::{self, Stop};
use crate::id::{ObjectId, PlayerId, StackItemId};
use crate::prevention::Until;
use crate::replace;
use crate::state::{
    EngineError, GameState, LkiSnapshot, ReplaceableEventKind, ReplacementSourceId,
    ResolutionFrame, ResolutionVmState, opt_arc_serde,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instead {
    pub steps: Vec<EffectStep>,
    /// What would have happened.
    pub of: EventKind,
    pub controller: PlayerId,
    pub source: Option<ObjectId>,
    #[serde(with = "opt_arc_serde")]
    pub source_lki: Option<Arc<LkiSnapshot>>,
    pub event_object: Option<ObjectId>,
    #[serde(with = "opt_arc_serde")]
    pub event_lki: Option<Arc<LkiSnapshot>>,
    pub event_player: Option<PlayerId>,
    pub event_amount: Option<i32>,
    pub x_value: u32,
    /// What was targeted by what made it, by each of the targets.
    pub aimed: Vec<Vec<TargetRef>>,
    /// What has had its say about the event, and so has none about what comes of it (CR 614.5).
    pub applied: Vec<ReplacementSourceId>,
}

/// "If a creature would die this turn, exile it instead": a replacement effect that a spell or an
/// ability made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForNow {
    pub id: u32,
    pub replacement: Box<ReplacementDef>,
    pub source: Option<ObjectId>,
    #[serde(with = "opt_arc_serde")]
    pub source_lki: Option<Arc<LkiSnapshot>>,
    pub controller: PlayerId,
    pub x_value: u32,
    pub aimed: Vec<Vec<TargetRef>>,
    pub until: Until,
    /// "The next time".
    pub once: bool,
}

pub(crate) fn later(state: &mut GameState, it: Instead) {
    if !it.steps.is_empty() {
        state.rare_turn_state_mut().instead.push(it);
    }
}

/// What a spell or an ability says will be different from now on, with the numbers it has now.
pub(crate) fn from_now_on(
    state: &mut GameState,
    said: &ReplacementDef,
    duration: Option<Duration>,
    once: bool,
) {
    let mut replacement = said.clone();
    let add = match &mut replacement.with {
        ReplacementWith::DamageScale { spec } => spec.add.as_mut(),
        ReplacementWith::LifeGainScale { spec } => spec.add.as_mut(),
        _ => None,
    };
    if let Some(add) = add {
        let n = crate::effects::vm::amount_about(state, add, None);
        **add = Amount::Const { n };
    }
    let Some(vm) = state.resolution_vms().last() else {
        return;
    };
    let it = ForNow {
        id: 0,
        replacement: Box::new(replacement),
        source: vm.source,
        source_lki: vm.source_lki.clone(),
        controller: vm.controller,
        x_value: vm.x_value,
        aimed: vm.targets_by_spec.clone(),
        until: Until::of(state, duration),
        once,
    };
    let id = state.allocate_shield_id();
    let all = &mut state.rare_turn_state_mut().for_now;
    all.push(ForNow { id, ..it });
}

/// How many they scry or mill after all. None if something else happens instead.
pub(crate) fn how_many(
    state: &mut GameState,
    what: EventKind,
    player: PlayerId,
    n: u32,
) -> Result<u32, Stop> {
    let source = state.resolution_vms().last().and_then(|vm| vm.source);
    let out = replace::resolve_does(state, what, player, n, source)?;
    let out = ask::decided(state, out)?;
    Ok(match out.event {
        ReplaceableEventKind::Does { count, .. } if !out.mods.skipped => count,
        _ => 0,
    })
}

pub(crate) fn waits(state: &GameState) -> bool {
    state
        .rare_turn_state()
        .is_some_and(|r| !r.instead.is_empty())
}

/// The cards that are still to be drawn, once what happened instead of one of them is over.
pub(crate) fn draw_the_rest(state: &mut GameState, player: PlayerId, n: u32) {
    let draw = EffectStep {
        op: EffectOp::Draw {
            up_to: false,
            reveal_drawn: false,
        },
        subject: Selector::PlayerRef {
            player: PlayerRef::EventPlayer,
        },
        amount: Some(Box::new(Amount::EventAmount)),
        ..crate::inherent::step(EffectOp::LoseLife)
    };
    let vm = state.resolution_vms().last();
    let it = Instead {
        steps: vec![draw],
        of: EventKind::DrawReplacement,
        controller: vm.map_or(player, |vm| vm.controller),
        source: vm.and_then(|vm| vm.source),
        source_lki: vm.and_then(|vm| vm.source_lki.clone()),
        event_object: None,
        event_lki: None,
        event_player: Some(player),
        event_amount: Some(n as i32),
        x_value: 0,
        aimed: Vec::new(),
        applied: vm.map_or_else(Vec::new, |vm| vm.applied.clone()),
    };
    later(state, it);
}

/// Whether they'd have lost, and something else is about to happen.
pub(crate) fn saved(state: &GameState, player: PlayerId) -> bool {
    let waiting = state.rare_turn_state().map_or(&[][..], |r| &r.instead);
    let lost = |i: &Instead| i.of == EventKind::PlayerLostGame && i.event_player == Some(player);
    waiting.iter().any(lost)
}

fn waiting(state: &mut GameState) -> Vec<Instead> {
    match state.rare_turn_state() {
        Some(rare) if !rare.instead.is_empty() => {
            std::mem::take(&mut state.rare_turn_state_mut().instead)
        }
        _ => Vec::new(),
    }
}

fn start(state: &mut GameState, it: Instead, stack_item: StackItemId, in_between: bool) {
    state.resolution_frames_mut().push(ResolutionFrame {
        stack_item,
        steps_remaining: it.steps,
        ..Default::default()
    });
    state.resolution_vms_mut().push(ResolutionVmState {
        stack_item,
        controller: it.controller,
        source: it.source,
        source_lki: it.source_lki,
        x_value: it.x_value,
        targets: it.aimed.iter().flatten().copied().collect(),
        targets_by_spec: it.aimed,
        event_object: it.event_object,
        event_lki: it.event_lki,
        event_player: it.event_player,
        event_amount: it.event_amount,
        in_between,
        applied: it.applied,
        ..Default::default()
    });
}

/// A step is done: what came of it is next, before the step after it.
pub(crate) fn go_first(state: &mut GameState) {
    let Some(stack_item) = state.resolution_vms().last().map(|vm| vm.stack_item) else {
        return;
    };
    for it in waiting(state).into_iter().rev() {
        start(state, it, stack_item, true);
    }
}

/// Does one of them while nothing is resolving, if there is one.
pub(crate) fn next(state: &mut GameState) -> Result<bool, EngineError> {
    let mut all = waiting(state);
    if all.is_empty() {
        return Ok(false);
    }
    let it = all.remove(0);
    state.rare_turn_state_mut().instead = all;
    start(state, it, StackItemId(u32::MAX), false);
    crate::effects::run_vm_loop(state)?;
    Ok(true)
}
