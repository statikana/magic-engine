//! Exchanging (CR 701.12). It happens as a whole or not at all, and "if you do" asks which it was.

use magic_ir::{
    Amount, CardTypeMask, Duration, EffectStep, ExchangeKind, ExchangeSpec, Layer, LayerMod,
    PlayerRef, Zone,
};

use crate::TargetRef;
use crate::ask::Stop;
use crate::did::{self, Did, What};
use crate::effects::counters_mods::register_timed_effect;
use crate::effects::damage_life::set_life;
use crate::effects::vm::{self, StepExecOutcome};
use crate::id::{ObjectId, PlayerId};
use crate::layers::predicates::ContinuousTarget;
use crate::state::GameState;
use crate::zones;

pub(crate) fn exchange(
    state: &mut GameState,
    step: &EffectStep,
    spec: &ExchangeSpec,
) -> Result<StepExecOutcome, Stop> {
    let both = [Some(&step.subject), spec.second.as_deref()];
    let players = |state: &GameState| -> Vec<PlayerId> {
        let all = both.iter().flatten();
        let all = all.flat_map(|s| vm::resolve_selector_targets(state, s));
        all.filter_map(|t| match t {
            TargetRef::Player { id } => Some(id),
            _ => None,
        })
        .collect()
    };
    let things = |state: &GameState| -> Vec<ObjectId> {
        let all = both.iter().flatten();
        all.flat_map(|s| vm::resolve_selector_objects(state, s))
            .collect()
    };
    let done = match spec.kind {
        ExchangeKind::Control => match things(state)[..] {
            [one, other] => control(state, step, one, other)?,
            _ => false,
        },
        ExchangeKind::LifeTotals => match players(state)[..] {
            [one, other] => life_totals(state, one, other)?,
            _ => false,
        },
        ExchangeKind::LifeAndPower | ExchangeKind::LifeAndToughness => {
            match (&players(state)[..], &things(state)[..]) {
                (&[player], &[creature]) => {
                    let power = spec.kind == ExchangeKind::LifeAndPower;
                    life_and_size(state, player, creature, power)?
                }
                _ => false,
            }
        }
        ExchangeKind::SwapAllControlledCreatures => match players(state)[..] {
            [one, other] => creatures(state, step, one, other, spec.duration),
            _ => false,
        },
    };
    if !done {
        did::note_number(state, What::Exchanged, None, 0);
        return Ok(StepExecOutcome::Declined);
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.12b: nothing if the same player has both.
fn control(
    state: &mut GameState,
    step: &EffectStep,
    one: ObjectId,
    other: ObjectId,
) -> Result<bool, Stop> {
    let whose = |id| {
        let o = state.object(id)?;
        (o.zone == Zone::Battlefield).then_some(o.controller)
    };
    let (Some(a), Some(b)) = (whose(one), whose(other)) else {
        return Ok(false);
    };
    if a == b {
        return Ok(false);
    }
    for id in [one, other] {
        if let Some(was) = crate::picture::remembered(state, id) {
            did::note(state, Did::card(What::Exchanged, was, None));
        }
    }
    zones::transfer_control_raw(state, one, b)?;
    zones::transfer_control_raw(state, other, a)?;
    vm::record_step_bindings(
        state,
        step.bind_as.as_deref(),
        &[(one, None), (other, None)],
    );
    Ok(true)
}

/// Whether this player's life total could become that (CR 119.7, 119.8).
fn can_have(state: &GameState, player: PlayerId, life: i32) -> bool {
    let now = state.player(player).map_or(0, |p| p.life);
    let board = state.evaluate_board();
    let Some(p) = board.player(player) else {
        return false;
    };
    life == now || !p.life_cant_change && !(life > now && p.cant_gain_life)
}

/// CR 701.12c
fn life_totals(state: &mut GameState, one: PlayerId, other: PlayerId) -> Result<bool, Stop> {
    let life = |p| state.player(p).map_or(0, |p| p.life);
    let (a, b) = (life(one), life(other));
    if one == other || !can_have(state, one, b) || !can_have(state, other, a) {
        return Ok(false);
    }
    did::note_number(state, What::Exchanged, None, 1);
    set_life(state, one, b)?;
    set_life(state, other, a)?;
    Ok(true)
}

/// CR 701.12g
fn life_and_size(
    state: &mut GameState,
    player: PlayerId,
    creature: ObjectId,
    power: bool,
) -> Result<bool, Stop> {
    let life = state.player(player).map_or(0, |p| p.life);
    let on_table = |o: &crate::state::GameObject| o.zone == Zone::Battlefield;
    let size = state
        .object(creature)
        .filter(|o| on_table(o))
        .and_then(|_| {
            let pt = state.evaluate_board().get(creature)?.pt?;
            Some(if power { pt.power } else { pt.toughness })
        });
    let Some(size) = size.filter(|&n| can_have(state, player, n)) else {
        return Ok(false);
    };
    did::note_number(state, What::Exchanged, None, 1);
    set_life(state, player, size)?;
    let n = Box::new(Amount::Const { n: life });
    let becomes = if power {
        LayerMod::SetBasePower { power: n }
    } else {
        LayerMod::SetBaseToughness { toughness: n }
    };
    let (you, source) = (vm::vm_controller(state), vm::vm_source(state));
    let on = ContinuousTarget::Objects(smallvec::smallvec![creature]);
    let layer = Layer::Layer7b;
    register_timed_effect(state, you, source, layer, on, becomes, Duration::Permanent);
    Ok(true)
}

/// "You and that opponent each gain control of all creatures the other controls."
fn creatures(
    state: &mut GameState,
    step: &EffectStep,
    one: PlayerId,
    other: PlayerId,
    duration: Option<Duration>,
) -> bool {
    let board = state.evaluate_board();
    let of = |p: PlayerId| -> Vec<ObjectId> {
        let all = state.player(p).map_or(&[][..], |p| &p.battlefield);
        let creature = |id: &ObjectId| {
            let it = board.get(*id);
            it.is_some_and(|e| e.types.contains(CardTypeMask::CREATURE))
        };
        all.iter().copied().filter(creature).collect()
    };
    let gets = [(one, of(other)), (other, of(one))];
    let source = vm::vm_source(state);
    let duration = duration.unwrap_or(Duration::Permanent);
    let mut acted = Vec::new();
    for (player, theirs) in gets {
        acted.extend(theirs.iter().map(|&id| (id, None)));
        let on = ContinuousTarget::Objects(theirs.into());
        let controller = PlayerRef::You;
        let becomes = LayerMod::SetController { controller };
        register_timed_effect(state, player, source, Layer::Layer2, on, becomes, duration);
    }
    vm::record_step_bindings(state, step.bind_as.as_deref(), &acted);
    true
}

/// "This ability still resolves if its target becomes illegal."
pub(crate) fn resolves_anyway(steps: &[EffectStep]) -> bool {
    let says = |s: &EffectStep| matches!(s.op, magic_ir::EffectOp::ResolvesAnyway);
    steps.iter().any(says)
}
