use magic_ir::{
    AbilityDef, Affected, Amount, CardTypeMask, ColorMask, CombatRuleSpec, Compare, CompareOp,
    CounterId, CounterTarget, DesignationKind, DoubleOrTripleSpec, DoubleTarget, Duration,
    EffectOp, EffectStep, EntersWith, KeywordId, Layer, LayerMod, MoveCounterSpec, ObjectFilter,
    ObjectPredicate, ParityFilter, PlayerCounterKind, PlayerRef, ProtectionColor, RelativeControl,
    RestrictionKind, SelectionMod, Selector, Span, StaticAbility, StaticBody, StaticDef,
    TimedCombatRestrictionKind, TimedCombatRestrictionSpec, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::action::TargetRef;
use crate::ask::{self, About, Stop};
use crate::did::{self, What};
use crate::eval::evaluate_amount;
use crate::events::{AtomicEventKind, emit_event};
use crate::faces;
use crate::filter::find_objects;
use crate::id::{ObjectId, PlayerId};
use crate::layers::predicates::{ContinuousTarget, TimedContinuousEffect};
use crate::replace::{self, ReplacementOutcome};
use crate::state::{DirtyMask, GameState, ObjectFlags, PlayerState, ReplaceableEventKind};
use crate::triggers::TriggerSourceKind;
use crate::zones;

use super::vm::{
    StepExecOutcome, allocate_continuous_effect_id, amount_about, amount_for_each,
    append_step_binding, choose, one_object, rare_turn_state_mut, record_step_bindings,
    resolve_selector_objects, resolve_selector_targets, resolve_step_actor, resolve_step_amount,
    resolve_target_players, vm_controller, vm_source, vm_stack_item, with_vm_eval,
};

#[inline]
#[allow(clippy::too_many_arguments)]
fn register_timed_effect_with_color(
    state: &mut GameState,
    controller: PlayerId,
    source: Option<ObjectId>,
    layer: Layer,
    affected: ContinuousTarget,
    modifier: LayerMod,
    duration: Duration,
    chosen_color: Option<ColorMask>,
) {
    let id = allocate_continuous_effect_id(state);
    let ts = state.allocate_timestamp();
    let (expires_turn, expires_on_player) =
        crate::state::compute_timed_expiry(state, duration, controller);
    state.add_continuous_effect(TimedContinuousEffect {
        id,
        source,
        controller,
        layer,
        affected,
        modifier,
        duration,
        timestamp: ts,
        expires_turn,
        expires_on_player,
        chosen_color,
        chosen_subtype: None,
        chosen_player: None,
        chosen_card_type: None,
        locked_pt: None,
        is_cda: false,
        while_it_has: None,
    });
}

#[inline]
pub(super) fn register_timed_effect(
    state: &mut GameState,
    controller: PlayerId,
    source: Option<ObjectId>,
    layer: Layer,
    affected: ContinuousTarget,
    modifier: LayerMod,
    duration: Duration,
) {
    register_timed_effect_with_color(
        state, controller, source, layer, affected, modifier, duration, None,
    );
}

/// "In addition to its other types", for good.
pub(crate) fn also_becomes(
    state: &mut GameState,
    player: PlayerId,
    object: ObjectId,
    subtype: magic_ir::SubtypeId,
) {
    register_timed_effect(
        state,
        player,
        Some(object),
        Layer::Layer4,
        ContinuousTarget::Objects(SmallVec::from_slice(&[object])),
        LayerMod::AddTypes {
            types: CardTypeMask::empty(),
            subtypes: SmallVec::from_slice(&[subtype]),
        },
        Duration::Permanent,
    );
}

/// Gives these permanents what was said in quotes, for as long as `duration`.
pub(crate) fn give_quoted_abilities(
    state: &mut GameState,
    controller: PlayerId,
    source: Option<ObjectId>,
    to: &SmallVec<[ObjectId; 4]>,
    texts: &[String],
    duration: Duration,
) {
    let abilities: Vec<magic_ir::AbilityDef> = texts
        .iter()
        .filter_map(|t| state.db().quoted.abilities.get(t))
        .flatten()
        .cloned()
        .collect();
    for ability in abilities {
        register_timed_effect(
            state,
            controller,
            source,
            Layer::Layer6,
            ContinuousTarget::Objects(to.clone()),
            LayerMod::GrantAbility {
                names_giver: false,
                ability: Box::new(ability),
            },
            duration,
        );
    }
}

pub(crate) fn apply_resolved_put_counters(
    state: &mut GameState,
    outcome: &ReplacementOutcome,
    actor: PlayerId,
) {
    if outcome.mods.skipped {
        return;
    }
    let crate::state::ReplaceableEventKind::PutCounters {
        object,
        counter,
        count,
        ..
    } = outcome.event
    else {
        return;
    };
    if count > 0 {
        let prev = state.counter_count(object, counter);
        state.add_counter(object, counter, count);
        let next = state.counter_count(object, counter);
        let ts = state.allocate_timestamp();
        if let Some(r) = state.rare_or_default(object) {
            if let Some((_, existing_ts)) = r
                .counter_timestamps
                .iter_mut()
                .find(|(cid, _)| *cid == counter)
            {
                *existing_ts = ts;
            } else {
                r.counter_timestamps.push((counter, ts));
            }
        }
        emit_event(
            state,
            AtomicEventKind::CounterChanged {
                object,
                counter,
                previous_count: prev,
                new_count: next,
                actor: Some(actor),
            },
        );
    }
    for &(ecid, ecnt) in &outcome.mods.extra_counters {
        if ecnt > 0 {
            let prev = state.counter_count(object, ecid);
            state.add_counter(object, ecid, ecnt);
            let next = state.counter_count(object, ecid);
            emit_event(
                state,
                AtomicEventKind::CounterChanged {
                    object,
                    counter: ecid,
                    previous_count: prev,
                    new_count: next,
                    actor: Some(actor),
                },
            );
        }
    }
}

pub(crate) fn apply_resolved_put_player_counters(
    state: &mut GameState,
    outcome: &ReplacementOutcome,
) {
    if outcome.mods.skipped {
        return;
    }
    let crate::state::ReplaceableEventKind::PutPlayerCounters {
        player,
        counter,
        count,
        ..
    } = outcome.event
    else {
        return;
    };
    if count == 0 {
        return;
    }
    if let Some(p) = state.player_mut(player) {
        let Some(have) = counters_of(p, counter) else {
            return;
        };
        *have = have.saturating_add(count as u16);
    }
    state.mark_dirty(DirtyMask::PLAYER_STATE);
    if counter == PlayerCounterKind::Energy {
        emit_event(
            state,
            AtomicEventKind::EnergyGained {
                player,
                amount: count as u16,
            },
        );
    }
}

pub(crate) fn apply_resolved_untap(
    state: &mut GameState,
    outcome: &ReplacementOutcome,
    actor: PlayerId,
) {
    if outcome.mods.skipped {
        return;
    }
    let crate::state::ReplaceableEventKind::Untap { object } = outcome.event else {
        return;
    };
    if let Some(o) = state.object_mut(object) {
        o.flags.remove(ObjectFlags::TAPPED);
    }
    state.mark_dirty(DirtyMask::TAPPED);
    emit_event(
        state,
        AtomicEventKind::TapStateChanged {
            object,
            now_tapped: false,
            actor: Some(actor),
        },
    );
}

/// Puts counters on it, as many as other effects make of them. Whether it got any.
pub(crate) fn add_counters(
    state: &mut GameState,
    id: ObjectId,
    counter: CounterId,
    n: u32,
    player: PlayerId,
) -> Result<bool, Stop> {
    let source = vm_source(state);
    let out = replace::resolve_put_counters(state, id, counter, n, Some(player), source)?;
    let out = ask::decided(state, out)?;
    apply_resolved_put_counters(state, &out, player);
    Ok(!out.mods.skipped)
}

/// How many were there to take.
pub(crate) fn take_counters(
    state: &mut GameState,
    object: ObjectId,
    counter: CounterId,
    n: u32,
    player: PlayerId,
) -> u32 {
    let had = state.counter_count(object, counter);
    let gone = state.remove_counter(object, counter, n);
    if gone > 0 {
        emit_event(
            state,
            AtomicEventKind::CounterChanged {
                object,
                counter,
                previous_count: had,
                new_count: had.saturating_sub(gone),
                actor: Some(player),
            },
        );
    }
    gone
}

/// What a player can have, apart from tickets.
const OF_PLAYERS: [PlayerCounterKind; 4] = [
    PlayerCounterKind::Poison,
    PlayerCounterKind::Rad,
    PlayerCounterKind::Experience,
    PlayerCounterKind::Energy,
];

fn counters_of(player: &mut PlayerState, kind: PlayerCounterKind) -> Option<&mut u16> {
    Some(match kind {
        PlayerCounterKind::Poison => &mut player.poison,
        PlayerCounterKind::Experience => &mut player.experience,
        PlayerCounterKind::Energy => &mut player.energy,
        PlayerCounterKind::Rad => &mut player.rad,
        PlayerCounterKind::Ticket => return None,
    })
}

/// "Remove up to five counters from target opponent."
fn take_from_player(
    state: &mut GameState,
    player: PlayerId,
    whose: PlayerId,
    n: Option<u32>,
    up_to: bool,
) -> Result<u32, Stop> {
    let Some(p) = state.player(whose) else {
        return Ok(0);
    };
    let has = |kind| crate::eval::player_counter_value(p, kind).max(0) as u32;
    let mut kinds: Vec<_> = OF_PLAYERS.iter().map(|&kind| (kind, has(kind))).collect();
    kinds.retain(|&(_, there)| there > 0);
    if let Some(n) = n {
        kinds = which_kinds(state, player, kinds, n, up_to, |_, kind| {
            About::Counters(None, kind.name().to_string())
        })?;
    }
    let mut total = 0;
    for (kind, n) in kinds {
        total += take_player_counters(state, whose, kind, n);
    }
    Ok(total)
}

/// How many there were to take.
fn take_player_counters(
    state: &mut GameState,
    whose: PlayerId,
    kind: PlayerCounterKind,
    n: u32,
) -> u32 {
    let have = state.player_mut(whose).and_then(|p| counters_of(p, kind));
    let gone = have.map_or(0, |have| {
        let gone = u32::from(*have).min(n);
        *have -= gone as u16;
        gone
    });
    state.mark_dirty(DirtyMask::PLAYER_STATE);
    gone
}

fn which_counters(
    state: &mut GameState,
    player: PlayerId,
    object: ObjectId,
    n: u32,
    up_to: bool,
) -> Result<Vec<(CounterId, u32)>, Stop> {
    let kinds = state.counters(object).to_vec();
    which_kinds(state, player, kinds, n, up_to, |state, counter| {
        let name = state.db().counter_name(counter).unwrap_or_default();
        About::Counters(Some(object), name.to_string())
    })
}

/// Of which kinds, when it can be several: `n` in all, or fewer with `up_to`.
fn which_kinds<K: Copy>(
    state: &mut GameState,
    player: PlayerId,
    kinds: Vec<(K, u32)>,
    n: u32,
    up_to: bool,
    about: impl Fn(&GameState, K) -> About,
) -> Result<Vec<(K, u32)>, Stop> {
    let mut others: u32 = kinds.iter().map(|k| k.1).sum();
    let mut left = n;
    let mut taken = Vec::new();
    for (counter, there) in kinds {
        others -= there;
        let most = left.min(there);
        let least = if up_to {
            0
        } else {
            left.saturating_sub(others).min(most)
        };
        let about = about(state, counter);
        let n = ask::number(state, player, about, at_most(least)..=at_most(most))?;
        taken.push((counter, n as u32));
        left -= n as u32;
    }
    Ok(taken)
}

/// "Remove three counters from among creatures you control": one after the other.
fn take_from_among(
    state: &mut GameState,
    player: PlayerId,
    all: Vec<ObjectId>,
    counter: Option<CounterId>,
    n: u32,
    up_to: bool,
) -> Result<u32, Stop> {
    let mut total = 0;
    while total < n {
        let has = |id: &ObjectId| match counter {
            Some(counter) => state.counter_count(*id, counter) > 0,
            None => state.counters(*id).iter().any(|&(_, there)| there > 0),
        };
        let left: Vec<ObjectId> = all.iter().copied().filter(has).collect();
        let least = usize::from(!up_to);
        let one = ask::which(state, player, About::RemoveCounter, left, least..=1)?;
        let Some(&id) = one.first() else {
            break;
        };
        let kinds = match counter {
            Some(counter) => vec![(counter, 1)],
            None => which_counters(state, player, id, 1, false)?,
        };
        for (counter, n) in kinds {
            total += take_counters(state, id, counter, n, player);
        }
    }
    Ok(total)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_put_counters(
    state: &mut GameState,
    step: &EffectStep,
    counter: Option<CounterId>,
    multi_counters: &[(CounterId, Box<Amount>)],
    select: &SelectionMod,
    divided: bool,
    remove_instead_of_add: bool,
    copy_counters_from: Option<&Selector>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let all = resolve_selector_objects(state, &step.subject);
    let who = (ctrl, About::CountersOn);
    let ids = choose(state, all, select, who, ZoneMask::BATTLEFIELD)?;
    // "If you do" (CR 701.68b).
    if ids.is_empty() {
        return Ok(StepExecOutcome::Declined);
    }
    // Several kinds: from another permanent, or because the text names them.
    let donor = copy_counters_from.and_then(one_object);
    let kinds: Vec<(CounterId, u32)> = with_vm_eval(state, |ctx, _| match &donor {
        Some(donor) => ctx.counters_on(state, donor).to_vec(),
        None => {
            let kinds = multi_counters.iter();
            let n = |n: &Amount| evaluate_amount(state, n, ctx).max(0) as u32;
            kinds.map(|(kind, amount)| (*kind, n(amount))).collect()
        }
    });
    if donor.is_some() || !multi_counters.is_empty() {
        for &id in &ids {
            for &(kind, n) in kinds.iter().filter(|k| k.1 > 0) {
                if remove_instead_of_add && donor.is_none() {
                    take_counters(state, id, kind, n, ctrl);
                } else {
                    add_counters(state, id, kind, n, ctrl)?;
                }
            }
        }
        let acted: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
        record_step_bindings(state, step.bind_as.as_deref(), &acted);
        return Ok(StepExecOutcome::Done);
    }

    let counter = counter.or_else(|| state.db().counter_id("+1/+1"));
    let counter = counter.unwrap_or(CounterId(0));
    let mut each = Vec::new();
    if divided {
        let vm = state.resolution_vms().last();
        let shares = vm.map(|vm| (&vm.divisions, &vm.targets));
        for (target, n) in shares.into_iter().flat_map(|(shares, _)| shares) {
            let still = shares.is_some_and(|(_, targets)| targets.contains(target));
            if let (TargetRef::Object { id }, true) = (target, still) {
                each.push((*id, *n));
            }
        }
    } else {
        let n = resolve_step_amount(state, step, 1).max(0) as u32;
        each.extend(ids.into_iter().map(|id| (id, n)));
    }
    for (id, n) in each.into_iter().filter(|e| e.1 > 0) {
        let done = if remove_instead_of_add {
            take_counters(state, id, counter, n, ctrl);
            true
        } else {
            add_counters(state, id, counter, n, ctrl)?
        };
        if done {
            append_step_binding(state, step.bind_as.as_deref(), id, None);
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_remove_counters(
    state: &mut GameState,
    step: &EffectStep,
    counter: Option<CounterId>,
    up_to: bool,
    if_unable_sacrifice_self: bool,
    remove_all_from_target_or_player: bool,
    among: bool,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let mut total = 0;
    let mut all = resolve_selector_objects(state, &step.subject);
    if among {
        total = take_from_among(state, ctrl, std::mem::take(&mut all), counter, n, up_to)?;
    }
    for id in all {
        let kinds = if remove_all_from_target_or_player {
            state.counters(id).to_vec()
        } else if let Some(counter) = counter {
            let there = state.counter_count(id, counter);
            if there < n && !up_to && if_unable_sacrifice_self {
                continue;
            }
            vec![(counter, n)]
        } else {
            which_counters(state, ctrl, id, n, up_to)?
        };
        for (counter, n) in kinds {
            total += take_counters(state, id, counter, n, ctrl);
        }
    }
    for target in resolve_selector_targets(state, &step.subject) {
        if let (TargetRef::Player { id }, None) = (target, counter) {
            let n = (!remove_all_from_target_or_player).then_some(n);
            total += take_from_player(state, ctrl, id, n, up_to)?;
        }
    }
    // Without any, nobody did it: "remove a counter. If you do, ..." (CR 118.3, 118.12).
    if total > 0 {
        did::note_number(state, What::RemovedCounters, None, total as i32);
    }
    if if_unable_sacrifice_self
        && total < n
        && let Some(source) = vm_source(state)
    {
        return super::zones_tokens::sacrifice_these(state, step, vec![source]);
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_move_counters(
    state: &mut GameState,
    step: &EffectStep,
    counter: Option<CounterId>,
    to_filter: Option<&magic_ir::ObjectFilter>,
    spec: Option<&MoveCounterSpec>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let subject = resolve_selector_objects(state, &step.subject);
    let creatures = ObjectFilter {
        types_any: CardTypeMask::CREATURE,
        ..Default::default()
    };
    // "Move any number of +1/+1 counters from this onto other creatures."
    if spec.is_none() && step.amount.is_none() {
        let from = subject.first().copied();
        let from = from.filter(|&id| is_on_the_battlefield(state, id));
        let kind = from.and_then(|from| {
            counter.or_else(|| state.counters(from).first().map(|&(kind, _)| kind))
        });
        let (Some(from), Some(kind)) = (from, kind) else {
            return Ok(StepExecOutcome::Done);
        };
        let onto = to_filter.unwrap_or(&creatures);
        let mut onto = with_vm_eval(state, |ctx, _| find_objects(state, onto, ctx));
        onto.retain(|&id| id != from && is_on_the_battlefield(state, id));
        let mut left = state.counter_count(from, kind);
        let mut shares = Vec::new();
        while left > 0 {
            let about = About::CountersFrom(from);
            let one = ask::which(state, ctrl, about.clone(), onto.clone(), 0..=1)?;
            let Some(&id) = one.first() else {
                break;
            };
            let n = ask::number(state, ctrl, about, 1..=at_most(left))? as u32;
            onto.retain(|&o| o != id);
            left -= n;
            shares.push((id, n));
        }
        for (id, n) in shares {
            move_counters(state, from, id, kind, n, ctrl)?;
        }
        return Ok(StepExecOutcome::Done);
    }

    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let (from, to, kind, all) = match spec {
        Some(spec) => {
            let from = resolve_selector_objects(state, &spec.from);
            let (from, to) = (from.first().copied(), subject.first().copied());
            (from, to, spec.counter, spec.all)
        }
        None => {
            let to = match to_filter {
                Some(f) => with_vm_eval(state, |ctx, _| find_objects(state, f, ctx)),
                None => subject.get(1).copied().into_iter().collect(),
            };
            let kind = counter.map_or(CounterTarget::Any, CounterTarget::Specific);
            (subject.first().copied(), to.first().copied(), kind, false)
        }
    };
    let (Some(from), Some(to)) = (from, to) else {
        return Ok(StepExecOutcome::Done);
    };
    let kinds = match kind {
        CounterTarget::Specific(kind) if all => vec![(kind, state.counter_count(from, kind))],
        CounterTarget::Specific(kind) => vec![(kind, n)],
        _ if all => state.counters(from).to_vec(),
        CounterTarget::Each => state.counters(from).iter().map(|k| (k.0, n)).collect(),
        CounterTarget::Any => which_counters(state, ctrl, from, n, false)?,
    };
    for (kind, n) in kinds {
        move_counters(state, from, to, kind, n, ctrl)?;
    }
    Ok(StepExecOutcome::Done)
}

/// So many that it doesn't fit in the answer: then as many as do.
fn at_most(n: u32) -> i32 {
    n.min(i32::MAX as u32) as i32
}

fn is_on_the_battlefield(state: &GameState, id: ObjectId) -> bool {
    let object = state.object(id);
    object.is_some_and(|o| o.zone == Zone::Battlefield && !o.is_phased_out())
}

fn move_counters(
    state: &mut GameState,
    from: ObjectId,
    to: ObjectId,
    kind: CounterId,
    n: u32,
    player: PlayerId,
) -> Result<(), Stop> {
    // CR 122.5: only what can be put on the other one leaves this one.
    if from == to || !is_on_the_battlefield(state, to) {
        return Ok(());
    }
    let n = take_counters(state, from, kind, n, player);
    if n > 0 {
        add_counters(state, to, kind, n, player)?;
    }
    Ok(())
}

pub(crate) fn add_player_counters(
    state: &mut GameState,
    player: PlayerId,
    counter: PlayerCounterKind,
    n: u32,
    by: PlayerId,
) -> Result<(), Stop> {
    let source = vm_source(state);
    let out = replace::resolve_put_player_counters(state, player, counter, n, Some(by), source)?;
    let out = ask::decided(state, out)?;
    apply_resolved_put_player_counters(state, &out);
    Ok(())
}

pub(crate) fn exec_put_player_counters(
    state: &mut GameState,
    step: &EffectStep,
    counter: PlayerCounterKind,
    lose: bool,
) -> Result<StepExecOutcome, Stop> {
    let by = vm_controller(state);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    for player in resolve_target_players(state, step) {
        if lose {
            take_player_counters(state, player, counter, n);
        } else if n > 0 {
            add_player_counters(state, player, counter, n, by)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.34a: any number of permanents and players, and each gets another counter of every kind
/// it already has.
pub(crate) fn exec_proliferate(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let source = vm_source(state);
    let by = resolve_step_actor(state, step);
    let out = replace::resolve_proliferate(state, by, 1, source)?;
    let out = ask::decided(state, out)?;
    let (player, times) = match out.event {
        _ if out.mods.skipped => (by, 0),
        ReplaceableEventKind::Proliferate { player, count, .. } => (player, count),
        _ => (by, 1),
    };
    for _ in 0..times {
        proliferate(state, player)?;
    }
    Ok(StepExecOutcome::Done)
}

fn proliferate(state: &mut GameState, player: PlayerId) -> Result<(), Stop> {
    let kinds = OF_PLAYERS;
    let players = state.players().iter();
    let mut permanents: Vec<ObjectId> = players.flat_map(|p| p.battlefield.clone()).collect();
    let there = |id| state.object(id).is_some_and(|o| !o.is_phased_out());
    permanents.retain(|&id| there(id) && !state.counters(id).is_empty());
    let has = |p: &PlayerState, kind| crate::eval::player_counter_value(p, kind) > 0;
    let players = state.players().iter();
    let players = players.filter(|p| !p.lost && kinds.iter().any(|&kind| has(p, kind)));
    let players: Vec<PlayerId> = players.map(|p| p.id).collect();

    let any = 0..=permanents.len();
    let permanents = ask::which(state, player, About::Proliferate, permanents, any)?;
    let any = 0..=players.len();
    let players = ask::players(state, player, About::Proliferate, players, any)?;
    for id in players {
        for kind in kinds {
            if state.player(id).is_some_and(|p| has(p, kind)) {
                add_player_counters(state, id, kind, 1, player)?;
            }
        }
    }
    for id in permanents {
        for (kind, _) in state.counters(id).to_vec() {
            add_counters(state, id, kind, 1, player)?;
        }
    }
    emit_event(state, AtomicEventKind::Proliferated { player });
    Ok(())
}

pub(crate) fn exec_pump(
    state: &mut GameState,
    step: &EffectStep,
    toughness: Option<&Amount>,
    duration: Option<Duration>,
    pump_choices: &[(i32, i32)],
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let objs = resolve_selector_objects(state, &step.subject);
    let targets: SmallVec<[ObjectId; 4]> = objs
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if targets.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    // "+1/+0 for each nonbasic land defending player controls" isn't the same for all of them.
    let mut same: Vec<(i32, i32, SmallVec<[ObjectId; 4]>)> = Vec::new();
    if !pump_choices.is_empty() {
        let ways = pump_choices.iter().map(|(p, t)| format!("{p:+}/{t:+}"));
        let ways = ways.collect();
        let (p, t) = pump_choices[ask::word(state, ctrl, About::PowerToughness, ways)?];
        same.push((p, t, targets.clone()));
    } else {
        for &id in &targets {
            let p = amount_for_each(state, step, Some(id), 0);
            let t = toughness.map_or(p, |t| amount_about(state, t, Some(id)));
            match same.iter_mut().find(|s| (s.0, s.1) == (p, t)) {
                Some(s) => s.2.push(id),
                None => same.push((p, t, smallvec::smallvec![id])),
            }
        }
    }
    let dur = duration.unwrap_or(Duration::EndOfTurn);
    for (p, t, these) in same {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer7c,
            ContinuousTarget::Objects(these),
            LayerMod::Pt {
                power: Box::new(Amount::Const { n: p }),
                toughness: Box::new(Amount::Const { n: t }),
            },
            dur,
        );
    }
    let acted: Vec<_> = targets.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_switch_pt(
    state: &mut GameState,
    step: &EffectStep,
    duration: Option<Duration>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let targets: SmallVec<[ObjectId; 4]> = resolve_selector_objects(state, &step.subject)
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if targets.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    register_timed_effect(
        state,
        ctrl,
        src,
        Layer::Layer7d,
        ContinuousTarget::Objects(targets.clone()),
        LayerMod::SwitchPt,
        duration.unwrap_or(Duration::EndOfTurn),
    );
    let acted: Vec<_> = targets.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_grant_modifiers(
    state: &mut GameState,
    step: &EffectStep,
    targets: &SmallVec<[ObjectId; 4]>,
    keywords: &[KeywordId],
    remove_keywords: &[KeywordId],
    cant_have_or_gain: bool,
    dur: Duration,
    remove_all_abilities: bool,
) {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let mut texts = Vec::new();
    if let EffectOp::Grant {
        granted_ability_texts,
        must_attack_this_turn,
        must_block_this_turn,
        can_attack_no_defender,
        must_be_blocked_this_turn,
        ..
    } = &step.op
    {
        texts.clone_from(granted_ability_texts);
        for (asked, rule) in [
            (must_attack_this_turn, magic_ir::ATTACKS_IF_ABLE),
            (must_block_this_turn, magic_ir::BLOCKS_IF_ABLE),
            (can_attack_no_defender, magic_ir::ATTACKS_DESPITE_DEFENDER),
            (must_be_blocked_this_turn, magic_ir::MUST_BE_BLOCKED),
        ] {
            if *asked {
                texts.push(rule.to_string());
            }
        }
    }
    if remove_all_abilities {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer6,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::RemoveAllAbilities {
                keep_mana_abilities: false,
            },
            dur,
        );
    }
    give_quoted_abilities(state, ctrl, src, targets, &texts, dur);
    if !keywords.is_empty() {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer6,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::AddKeywords {
                keywords: keywords.iter().copied().collect(),
                protection_attachment_exemption: None,
            },
            dur,
        );
    }
    if !remove_keywords.is_empty() {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer6,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::RemoveKeywords {
                keywords: remove_keywords.iter().copied().collect(),
                cant_have_or_gain,
            },
            dur,
        );
    }
    let acted: Vec<_> = targets.iter().copied().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_grant(
    state: &mut GameState,
    step: &EffectStep,
    keywords: &[KeywordId],
    remove_keywords: &[KeywordId],
    cant_have_or_gain: bool,
    duration: Option<Duration>,
    choose_keyword_options: &[KeywordId],
    choose_lose_keyword_options: &[KeywordId],
    protection_color: Option<ProtectionColor>,
    remove_all_abilities: bool,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let all = resolve_selector_objects(state, &step.subject);
    // "That spell gains rebound": the layers are about what's on the battlefield.
    for &id in &all {
        let spell = state.object(id).is_some_and(|o| o.zone == Zone::Stack);
        if spell && let Some(rare) = state.rare_or_default(id) {
            rare.granted_keywords.extend(keywords.iter().copied());
            state.mark_dirty(DirtyMask::TOPOLOGY);
        }
    }
    let targets: SmallVec<[ObjectId; 4]> = all
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if targets.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let dur = duration.unwrap_or(Duration::EndOfTurn);

    let src = vm_source(state);
    let affected = ContinuousTarget::Objects(targets.clone());
    let color = match protection_color {
        Some(ProtectionColor::Asked) => Some(choose_color(state, ctrl)?),
        Some(ProtectionColor::Chosen) => src.and_then(|s| state.rare(s)?.chosen_color),
        None => None,
    };
    if let Some(color) = color {
        register_timed_effect_with_color(
            state,
            ctrl,
            src,
            Layer::Layer6,
            affected,
            LayerMod::ProtectionFromChosenColor {
                protection_attachment_exemption: None,
            },
            dur,
            Some(color),
        );
    } else if let Some(keyword) = choose_keyword(state, ctrl, choose_keyword_options)? {
        let gets = LayerMod::AddKeywords {
            keywords: smallvec::smallvec![keyword],
            protection_attachment_exemption: None,
        };
        register_timed_effect(state, ctrl, src, Layer::Layer6, affected, gets, dur);
    } else if let Some(keyword) = choose_keyword(state, ctrl, choose_lose_keyword_options)? {
        let loses = LayerMod::RemoveKeywords {
            keywords: smallvec::smallvec![keyword],
            cant_have_or_gain,
        };
        register_timed_effect(state, ctrl, src, Layer::Layer6, affected, loses, dur);
    }

    apply_grant_modifiers(
        state,
        step,
        &targets,
        keywords,
        remove_keywords,
        cant_have_or_gain,
        dur,
        remove_all_abilities,
    );
    Ok(StepExecOutcome::Done)
}

const COLORS: [(&str, ColorMask); 5] = [
    ("white", ColorMask::W),
    ("blue", ColorMask::U),
    ("black", ColorMask::B),
    ("red", ColorMask::R),
    ("green", ColorMask::G),
];

pub(crate) fn choose_color(state: &mut GameState, player: PlayerId) -> Result<ColorMask, Stop> {
    let names = COLORS.map(|(name, _)| name.to_string()).to_vec();
    Ok(COLORS[ask::word(state, player, About::Color, names)?].1)
}

fn choose_keyword(
    state: &mut GameState,
    player: PlayerId,
    of: &[KeywordId],
) -> Result<Option<KeywordId>, Stop> {
    if of.is_empty() {
        return Ok(None);
    }
    let name = |&id: &KeywordId| state.db().keyword_name(id).unwrap_or("keyword").to_string();
    let names = of.iter().map(name).collect();
    Ok(of
        .get(ask::word(state, player, About::Ability, names)?)
        .copied())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_animate(
    state: &mut GameState,
    step: &EffectStep,
    duration: Option<Duration>,
    add_types: CardTypeMask,
    set_types: Option<CardTypeMask>,
    remove_types: CardTypeMask,
    add_subtypes: &[magic_ir::SubtypeId],
    set_subtypes: Option<&[magic_ir::SubtypeId]>,
    set_colors: Option<ColorMask>,
    add_colors: ColorMask,
    add_keywords: &[KeywordId],
    set_power: Option<&Amount>,
    set_toughness: Option<&Amount>,
    remove_all_abilities: bool,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let targets: SmallVec<[ObjectId; 4]> = resolve_selector_objects(state, &step.subject)
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if targets.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let dur = duration.unwrap_or(Duration::EndOfTurn);

    if let Some(types) = set_types {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer4,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::SetTypes {
                types,
                subtypes: set_subtypes.map_or_else(SmallVec::new, |s| s.iter().copied().collect()),
            },
            dur,
        );
    } else if !add_types.is_empty() || !add_subtypes.is_empty() {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer4,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::AddTypes {
                types: add_types,
                subtypes: add_subtypes.iter().copied().collect(),
            },
            dur,
        );
    }
    if !remove_types.is_empty() {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer4,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::RemoveTypes {
                types: remove_types,
            },
            dur,
        );
    }
    if set_types.is_none()
        && let Some(sts) = set_subtypes
    {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer4,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::SetSubtypes {
                subtypes: sts.iter().copied().collect(),
            },
            dur,
        );
    }
    if let EffectOp::Animate {
        all_creature_types: true,
        ..
    } = &step.op
    {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer4,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::AllCreatureTypes,
            dur,
        );
    }
    if let Some(c) = set_colors {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer5,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::SetColors { colors: c },
            dur,
        );
    } else if !add_colors.is_empty() {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer5,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::AddColors { colors: add_colors },
            dur,
        );
    }
    if remove_all_abilities {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer6,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::RemoveAllAbilities {
                keep_mana_abilities: false,
            },
            dur,
        );
    }
    if let EffectOp::Animate {
        granted_ability_texts,
        ..
    } = &step.op
    {
        give_quoted_abilities(state, ctrl, src, &targets, granted_ability_texts, dur);
    }
    if !add_keywords.is_empty() {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer6,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::AddKeywords {
                keywords: add_keywords.iter().copied().collect(),
                protection_attachment_exemption: None,
            },
            dur,
        );
    }
    // How big is decided now, once and for all (CR 608.2h). "Equal to its mana value" is about each.
    for &id in targets
        .iter()
        .filter(|_| set_power.is_some() || set_toughness.is_some())
    {
        let is = |amount: Option<&Amount>| {
            let n = amount.map(|a| {
                with_vm_eval(state, |ctx, _| {
                    let mut ctx = *ctx;
                    ctx.affected = Some(id);
                    evaluate_amount(state, a, &ctx)
                })
            });
            n.map(|n| Box::new(Amount::Const { n }))
        };
        let size = match (is(set_power), is(set_toughness)) {
            (Some(power), Some(toughness)) => LayerMod::SetBasePt { power, toughness },
            (Some(power), None) => LayerMod::SetBasePower { power },
            (None, Some(toughness)) => LayerMod::SetBaseToughness { toughness },
            (None, None) => continue,
        };
        let on = ContinuousTarget::Objects(smallvec::smallvec![id]);
        register_timed_effect(state, ctrl, src, Layer::Layer7b, on, size, dur);
    }
    let acted: Vec<_> = targets.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_tap(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let all = resolve_selector_objects(state, &step.subject);
    let who = (actor, About::Tap);
    let ids = choose(state, all, select, who, ZoneMask::BATTLEFIELD)?;
    for &id in &ids {
        if tap(state, id, actor)
            && let Some(was) = crate::picture::remembered(state, id)
        {
            did::note(state, did::Did::card(What::Tapped, was, None));
        }
    }
    // "Tap all creatures. Those creatures don't untap": also the ones that were tapped before.
    let acted: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

/// Whether it was untapped before.
fn tap(state: &mut GameState, object: ObjectId, actor: PlayerId) -> bool {
    let Some(o) = state.object_mut(object) else {
        return false;
    };
    if o.zone != Zone::Battlefield || o.flags.contains(ObjectFlags::TAPPED) {
        return false;
    }
    o.flags.insert(ObjectFlags::TAPPED);
    state.mark_dirty(DirtyMask::TAPPED);
    emit_event(
        state,
        AtomicEventKind::TapStateChanged {
            object,
            now_tapped: true,
            actor: Some(actor),
        },
    );
    true
}

/// Whether it was tapped before, and may untap.
fn untap(state: &mut GameState, id: ObjectId, actor: PlayerId) -> Result<bool, Stop> {
    let tapped = state.object(id);
    if !tapped.is_some_and(|o| o.zone == Zone::Battlefield && o.flags.contains(ObjectFlags::TAPPED))
    {
        return Ok(false);
    }
    if crate::turn::loses_a_stun_counter(state, id, Some(actor)) {
        return Ok(false);
    }
    let out = replace::resolve_untap(state, id)?;
    let out = ask::decided(state, out)?;
    apply_resolved_untap(state, &out, actor);
    Ok(!out.mods.skipped)
}

pub(crate) fn exec_untap(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let all = resolve_selector_objects(state, &step.subject);
    let who = (actor, About::Untap);
    let ids = choose(state, all, select, who, ZoneMask::BATTLEFIELD)?;
    for &id in &ids {
        untap(state, id, actor)?;
    }
    // "Untap all creatures. They gain haste": also the ones that were untapped before.
    let acted: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_tap_or_untap(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    for id in resolve_selector_objects(state, &step.subject) {
        if !tap(state, id, actor) {
            untap(state, id, actor)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

/// "It blocks this creature this turn if able", or it can't.
pub(crate) fn exec_pair_blocks(state: &mut GameState, step: &EffectStep, must: bool) {
    let Some(attacker) = vm_source(state) else {
        return;
    };
    let blockers = resolve_selector_objects(state, &step.subject);
    let told = blockers
        .into_iter()
        .map(|blocker| crate::state::ToldToBlock {
            blocker,
            attacker,
            must,
        });
    rare_turn_state_mut(state).told_to_block.extend(told);
    state.mark_dirty(DirtyMask::COMBAT);
}

pub(crate) fn exec_freeze_untap(
    state: &mut GameState,
    step: &EffectStep,
    duration: Option<Duration>,
) -> Result<StepExecOutcome, Stop> {
    let targets = resolve_selector_objects(state, &step.subject);
    // "For as long as you control this creature", and not only in the next untap step.
    if let Some(
        as_long_as @ (Duration::ForAsLongAsYouControlSelf
        | Duration::ForAsLongAsSelfRemainsTapped
        | Duration::UntilSourceLeaves),
    ) = duration
    {
        let there = |id: &ObjectId| {
            let o = state.object(*id);
            o.is_some_and(|o| o.zone == Zone::Battlefield)
        };
        let held: SmallVec<[ObjectId; 4]> = targets.into_iter().filter(there).collect();
        if !held.is_empty() {
            let (who, source) = (vm_controller(state), vm_source(state));
            let stays_tapped = StaticBody::Restriction {
                affected: Affected::SelfObj,
                restriction: RestrictionKind::DoesntUntap,
            };
            let held = ContinuousTarget::Objects(held);
            register_layer6_static_effect(state, who, source, held, stays_tapped, as_long_as);
        }
        return Ok(StepExecOutcome::Done);
    }
    for id in targets {
        if let Some(r) = state.rare_or_default(id) {
            r.doesnt_untap_next_untap = true;
        }
    }
    state.mark_dirty(DirtyMask::DESIGNATIONS);
    Ok(StepExecOutcome::Done)
}

/// "That creature enters with an additional +1/+1 counter on it": how many is known now, and what it
/// is only as it enters (`zones::with_what_was_said`).
pub(crate) fn enters_with(
    state: &mut GameState,
    step: &EffectStep,
    with: &[EntersWith],
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let ids = resolve_selector_objects(state, &step.subject);
    let n = |w: &EntersWith| with_vm_eval(state, |ctx, _| evaluate_amount(state, &w.amount, ctx));
    let counted = with.iter().map(|w| EntersWith {
        amount: Box::new(Amount::Const { n: n(w) }),
        ..w.clone()
    });
    let with: Vec<EntersWith> = counted.collect();
    for id in ids {
        match state.object(id).map(|o| o.zone) {
            Some(Zone::Stack) => {
                if let Some(rare) = state.rare_or_default(id) {
                    rare.enters_with.extend(with.iter().cloned());
                }
            }
            Some(Zone::Battlefield) => {
                for (counter, n) in crate::zones::what_it_enters_with(state, id, &with) {
                    add_counters(state, id, counter, n, ctrl)?;
                }
            }
            _ => {}
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_goad(
    state: &mut GameState,
    step: &EffectStep,
    duration: Option<Duration>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = vm_controller(state);
    let src = vm_source(state);
    let dur = duration.unwrap_or(Duration::UntilYourNextTurn);
    let targets = resolve_selector_objects(state, &step.subject);
    let affected: SmallVec<[ObjectId; 4]> = targets
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if !affected.is_empty() {
        register_layer6_static_effect(
            state,
            ctrl,
            src,
            ContinuousTarget::Objects(affected),
            StaticBody::CombatRule {
                affected: Affected::SelfObj,
                rule: CombatRuleSpec::IsGoaded,
            },
            dur,
        );
        state.mark_dirty(DirtyMask::COMBAT | DirtyMask::DESIGNATIONS);
    }
    Ok(StepExecOutcome::Done)
}

fn register_layer6_static_effect(
    state: &mut GameState,
    ctrl: PlayerId,
    src: Option<ObjectId>,
    affected: ContinuousTarget,
    body: StaticBody,
    duration: Duration,
) {
    register_timed_effect(
        state,
        ctrl,
        src,
        Layer::Layer6,
        affected,
        LayerMod::GrantAbility {
            names_giver: false,
            ability: Box::new(AbilityDef::Static(StaticAbility {
                static_def: StaticDef {
                    body,
                    condition: None,
                },
                span: Span::default(),
            })),
        },
        duration,
    );
}

pub(crate) fn register_odd_or_even_cant_block(
    state: &mut GameState,
    step: &EffectStep,
    parity: ParityFilter,
    duration: Duration,
) {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let filter = ObjectFilter {
        zones: ZoneMask::BATTLEFIELD,
        types_any: CardTypeMask::CREATURE,
        extra: vec![ObjectPredicate::ManaValueParity { parity }],
        ..Default::default()
    };
    register_layer6_static_effect(
        state,
        ctrl,
        src,
        ContinuousTarget::Filter(filter),
        StaticBody::Restriction {
            affected: Affected::SelfObj,
            restriction: RestrictionKind::CantBlock,
        },
        duration,
    );
    state.mark_dirty(DirtyMask::COMBAT);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_combat_restriction(
    state: &mut GameState,
    step: &EffectStep,
    spec: Option<&TimedCombatRestrictionSpec>,
    duration: Option<Duration>,
    choose_odd_or_even_cant_block: bool,
    must_attack_next_combat: bool,
    must_attack_player: Option<&PlayerRef>,
    until_your_next_turn_directive: Option<(bool, bool)>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    if choose_odd_or_even_cant_block {
        let ways = vec!["odd".to_string(), "even".to_string()];
        let odd = ask::word(state, ctrl, About::OddOrEven, ways)? == 0;
        if let Some(src) = src
            && let Some(r) = state.rare_or_default(src)
        {
            r.chosen_odd_parity = Some(odd);
        }
        let parity = if odd {
            ParityFilter::Odd
        } else {
            ParityFilter::Even
        };
        let duration = duration.unwrap_or(Duration::EndOfTurn);
        register_odd_or_even_cant_block(state, step, parity, duration);
        return Ok(StepExecOutcome::Done);
    }

    if let Some((must_attack, avoid_you)) = until_your_next_turn_directive {
        let opp_creatures = ObjectFilter {
            zones: ZoneMask::BATTLEFIELD,
            types_any: CardTypeMask::CREATURE,
            controller: Some(RelativeControl::Opponent),
            ..Default::default()
        };
        if avoid_you {
            register_layer6_static_effect(
                state,
                ctrl,
                src,
                ContinuousTarget::Filter(opp_creatures),
                StaticBody::CombatRule {
                    affected: Affected::SelfObj,
                    rule: CombatRuleSpec::IsGoaded,
                },
                Duration::UntilYourNextTurn,
            );
        } else if must_attack {
            register_layer6_static_effect(
                state,
                ctrl,
                src,
                ContinuousTarget::Filter(opp_creatures),
                StaticBody::Restriction {
                    affected: Affected::SelfObj,
                    restriction: RestrictionKind::AttacksEachCombat,
                },
                Duration::UntilYourNextTurn,
            );
        }
        state.mark_dirty(DirtyMask::COMBAT);
    }

    let targets: SmallVec<[ObjectId; 4]> = resolve_selector_objects(state, &step.subject)
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if targets.is_empty() {
        return Ok(StepExecOutcome::Done);
    }

    if must_attack_next_combat {
        let rts = rare_turn_state_mut(state);
        for &id in &targets {
            if !rts.must_attack_next_combat.contains(&id) {
                rts.must_attack_next_combat.push(id);
            }
        }
        state.mark_dirty(DirtyMask::COMBAT);
    }

    if let Some(pr) = must_attack_player
        && let Some(req_pid) = with_vm_eval(state, |ctx, _| {
            crate::eval::resolve_player_ref(state, pr, ctx)
        })
    {
        let own = vm_source(state);
        let rts = rare_turn_state_mut(state);
        for &id in &targets {
            // "It attacks that player this combat if able": the last one it said counts.
            if own == Some(id) {
                rts.must_attack_player_this_turn.retain(|a| a.0 != id);
            }
            if !rts.must_attack_player_this_turn.contains(&(id, req_pid)) {
                rts.must_attack_player_this_turn.push((id, req_pid));
            }
        }
        state.mark_dirty(DirtyMask::COMBAT);
    }

    if let Some(sp) = spec {
        let dur = duration.unwrap_or(Duration::EndOfTurn);
        let affected = ContinuousTarget::Objects(targets.clone());
        match sp.kind {
            TimedCombatRestrictionKind::CantBlock => {
                register_layer6_static_effect(
                    state,
                    ctrl,
                    src,
                    affected,
                    StaticBody::Restriction {
                        affected: Affected::SelfObj,
                        restriction: RestrictionKind::CantBlock,
                    },
                    dur,
                );
            }
            TimedCombatRestrictionKind::CantAttack => {
                register_layer6_static_effect(
                    state,
                    ctrl,
                    src,
                    affected,
                    StaticBody::Restriction {
                        affected: Affected::SelfObj,
                        restriction: RestrictionKind::CantAttack,
                    },
                    dur,
                );
            }
            TimedCombatRestrictionKind::CantAttackOrBlock => {
                register_layer6_static_effect(
                    state,
                    ctrl,
                    src,
                    affected,
                    StaticBody::Restriction {
                        affected: Affected::SelfObj,
                        restriction: RestrictionKind::CantAttackOrBlock,
                    },
                    dur,
                );
            }
            TimedCombatRestrictionKind::CantBeBlocked => match &sp.except_by {
                None => {
                    register_layer6_static_effect(
                        state,
                        ctrl,
                        src,
                        affected,
                        StaticBody::Restriction {
                            affected: Affected::SelfObj,
                            restriction: RestrictionKind::CantBeBlocked,
                        },
                        dur,
                    );
                }
                Some(eb) => {
                    let mut registered_any = false;
                    if let Some(min) = eb.min_blockers {
                        register_layer6_static_effect(
                            state,
                            ctrl,
                            src,
                            affected.clone(),
                            StaticBody::CombatRule {
                                affected: Affected::SelfObj,
                                rule: CombatRuleSpec::MinBlockers { min },
                            },
                            dur,
                        );
                        registered_any = true;
                    }
                    let has_filter_constraint = !eb.types.is_empty()
                        || !eb.subtypes.is_empty()
                        || !eb.colors.is_empty()
                        || !eb.not_colors.is_empty()
                        || !eb.keywords.is_empty()
                        || eb.max_power.is_some();
                    let base = ObjectFilter {
                        types_any: eb.types,
                        subtypes_any: eb.subtypes.iter().copied().collect(),
                        colors_any: eb.colors,
                        colors_none: eb.not_colors,
                        power: eb.max_power.map(|n| Compare {
                            op: CompareOp::Le,
                            value: Box::new(Amount::Const { n }),
                        }),
                        extra: if eb.keywords.is_empty() {
                            Vec::new()
                        } else {
                            vec![ObjectPredicate::HasKeywords {
                                keywords: eb.keywords.clone(),
                            }]
                        },
                        ..Default::default()
                    };
                    if !eb.artifact_or_colors.is_empty() {
                        let mut f1 = base.clone();
                        f1.types_any |= CardTypeMask::ARTIFACT;
                        let mut f2 = base;
                        f2.colors_any |= eb.artifact_or_colors;
                        register_layer6_static_effect(
                            state,
                            ctrl,
                            src,
                            affected.clone(),
                            StaticBody::CombatRule {
                                affected: Affected::SelfObj,
                                rule: CombatRuleSpec::CantBeBlockedExceptBy {
                                    filter: Box::new(f1),
                                    or_filter: Some(Box::new(f2)),
                                },
                            },
                            dur,
                        );
                        registered_any = true;
                    } else if has_filter_constraint {
                        register_layer6_static_effect(
                            state,
                            ctrl,
                            src,
                            affected.clone(),
                            StaticBody::CombatRule {
                                affected: Affected::SelfObj,
                                rule: CombatRuleSpec::CantBeBlockedExceptBy {
                                    filter: Box::new(base),
                                    or_filter: None,
                                },
                            },
                            dur,
                        );
                        registered_any = true;
                    }
                    if !registered_any {
                        register_layer6_static_effect(
                            state,
                            ctrl,
                            src,
                            affected,
                            StaticBody::Restriction {
                                affected: Affected::SelfObj,
                                restriction: RestrictionKind::CantBeBlocked,
                            },
                            dur,
                        );
                    }
                }
            },
        }
        state.mark_dirty(DirtyMask::COMBAT);
    }

    let acted: Vec<_> = targets.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_remove_from_combat(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let targets = resolve_selector_objects(state, &step.subject);
    for id in targets {
        crate::combat::stops_being_attacked(state, id, None);
        crate::combat::remove_from_combat(state, id);
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_gain_control(
    state: &mut GameState,
    step: &EffectStep,
    duration: Option<Duration>,
    also_untap: bool,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let targets: SmallVec<[ObjectId; 4]> = resolve_selector_objects(state, &step.subject)
        .into_iter()
        .filter(|&id| {
            state
                .object(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        })
        .collect();
    if targets.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let dur = duration.unwrap_or(Duration::Permanent);
    if dur == Duration::Permanent {
        for &id in &targets {
            zones::transfer_control_raw(state, id, ctrl)?;
        }
    } else {
        register_timed_effect(
            state,
            ctrl,
            src,
            Layer::Layer2,
            ContinuousTarget::Objects(targets.clone()),
            LayerMod::SetController {
                controller: PlayerRef::You,
            },
            dur,
        );
    }
    let acted: Vec<_> = targets.iter().copied().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    if also_untap {
        for id in targets {
            untap(state, id, ctrl)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

fn object_allows_equip_planeswalker(
    state: &GameState,
    id: ObjectId,
    cache: &crate::state::LayerCache,
) -> bool {
    let Some(obj) = state.object(id) else {
        return false;
    };
    let db = state.db();
    let is_equip_kw = |kw: magic_ir::KeywordId| {
        db.keyword_name(kw)
            .is_some_and(|n| n.eq_ignore_ascii_case("equip"))
    };
    let extras = cache.extra(id);
    if !extras.is_some_and(|ex| ex.innate_abilities_removed) {
        let ctx = crate::eval::EvalContext::for_source(obj.controller, id)
            .with_board(crate::eval::BoardView::Cached(cache));
        for ab in faces::active_abilities_for_object(state, id, &ctx) {
            if let AbilityDef::Keyword(k) = ab.ability
                && k.keyword.equip_allow_planeswalker
                && is_equip_kw(k.keyword.keyword)
                && !extras.is_some_and(|ex| ex.cant_have_keywords.contains(&k.keyword.keyword))
            {
                return true;
            }
        }
    }
    if let Some(ex) = extras {
        for g in &ex.granted_abilities {
            match g {
                crate::layers::predicates::GrantedAbilityEntry::Inline { ability, .. } => {
                    if let AbilityDef::Keyword(k) = ability.as_ref()
                        && k.keyword.equip_allow_planeswalker
                        && is_equip_kw(k.keyword.keyword)
                        && !ex.cant_have_keywords.contains(&k.keyword.keyword)
                    {
                        return true;
                    }
                }
                crate::layers::predicates::GrantedAbilityEntry::CardAbility {
                    card_def,
                    face_index,
                    ability_index,
                    ..
                } => {
                    if let Some(AbilityDef::Keyword(k)) = db
                        .get(*card_def)
                        .and_then(|c| c.faces.get(usize::from(*face_index)))
                        .and_then(|f| f.abilities.get(*ability_index))
                        && k.keyword.equip_allow_planeswalker
                        && is_equip_kw(k.keyword.keyword)
                        && !ex.cant_have_keywords.contains(&k.keyword.keyword)
                    {
                        return true;
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn attach_these(
    state: &mut GameState,
    step: &EffectStep,
    to_attach: Vec<ObjectId>,
) -> Result<StepExecOutcome, Stop> {
    let hosts = resolve_selector_objects(state, &step.subject);
    let Some(host) = hosts.first().copied() else {
        return Ok(StepExecOutcome::Done);
    };
    let aura_sid = state.db().subtype_id("Aura");
    let equip_sid = state.db().subtype_id("Equipment");
    let fort_sid = state.db().subtype_id("Fortification");
    let mut acted = Vec::new();
    for att in to_attach {
        let Some(att_obj) = state.object(att) else {
            continue;
        };
        let Some(host_obj) = state.object(host) else {
            continue;
        };
        if att_obj.zone != Zone::Battlefield
            || host_obj.zone != Zone::Battlefield
            || att_obj.is_phased_out()
            || host_obj.is_phased_out()
            || att == host
        {
            continue;
        }
        // CR 701.3b / CR 613.7e: Attaching an Equipment/Aura/Fortification to the permanent it is
        // already attached to is a no-op (no timestamp bump, no AttachmentChanged events).
        if att_obj.attached_to == Some(host) {
            acted.push((att, None));
            continue;
        }
        let prev_host = att_obj.attached_to;
        {
            let cache = state.evaluate_board();
            let Some(eval) = cache.get(att) else {
                continue;
            };
            let Some(host_eval) = cache.get(host) else {
                continue;
            };
            let is_equip = eval.types.contains(CardTypeMask::ARTIFACT)
                && equip_sid.is_some_and(|sid| eval.subtypes.contains(&sid));
            let is_aura = eval.types.contains(CardTypeMask::ENCHANTMENT)
                && aura_sid.is_some_and(|sid| eval.subtypes.contains(&sid));
            let is_fort = eval.types.contains(CardTypeMask::ARTIFACT)
                && fort_sid.is_some_and(|sid| eval.subtypes.contains(&sid));
            if !is_equip && !is_aura && !is_fort {
                continue;
            }
            if is_equip {
                // CR 301.5c: An Equipment that is also a creature cannot attach unless it has reconfigure.
                if eval.types.contains(CardTypeMask::CREATURE)
                    && !crate::keywords::has_keyword(state, att, "reconfigure")
                {
                    continue;
                }
                let allows_pw = object_allows_equip_planeswalker(state, att, cache);
                if !(host_eval.types.contains(CardTypeMask::CREATURE)
                    || (allows_pw && host_eval.types.contains(CardTypeMask::PLANESWALKER)))
                {
                    continue;
                }
            }
            if is_fort && !host_eval.types.contains(CardTypeMask::LAND) {
                continue;
            }
            if is_aura
                && (eval.types.contains(CardTypeMask::CREATURE)
                    || !crate::keywords::enchant_legality_for_aura(
                        state,
                        att,
                        crate::action::TargetRef::Object { id: host },
                    ))
            {
                continue;
            }
            // CR 702.16n: Protection from the attachment prevents attachment.
            if crate::keywords::has_protection_from(state, host, att, true) {
                continue;
            }
        }
        zones::attach_raw(state, att, host)?;
        if let Some(prev) = prev_host
            && prev != host
        {
            emit_event(
                state,
                AtomicEventKind::AttachmentChanged {
                    attachment: att,
                    host: prev,
                    attached: false,
                },
            );
        }
        emit_event(
            state,
            AtomicEventKind::AttachmentChanged {
                attachment: att,
                host,
                attached: true,
            },
        );
        acted.push((att, None));
    }
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_attach(
    state: &mut GameState,
    step: &EffectStep,
    attach_object: Option<&Selector>,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let hosts = resolve_selector_objects(state, &step.subject);
    if hosts.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let att_cands = match attach_object {
        Some(sel) => resolve_selector_objects(state, sel),
        None => vm_source(state).into_iter().collect(),
    };
    let who = (ctrl, About::Attach);
    let ids = choose(state, att_cands, select, who, ZoneMask::BATTLEFIELD)?;
    attach_these(state, step, ids)
}

/// CR 701.27g: a permanent's own ability is too late if the permanent has transformed since that ability
/// was put onto the stack, or since it was created if it's a delayed one.
fn already_transformed(state: &GameState, id: ObjectId) -> bool {
    let last = state.rare(id).and_then(|r| r.transformed_before);
    let (Some((item, delayed)), Some(own)) = (last, vm_stack_item(state)) else {
        return false;
    };
    if vm_source(state) != Some(id) {
        return false;
    }
    match state.stack_trigger_meta(own).map(|m| m.kind) {
        Some(TriggerSourceKind::Delayed { delayed_id }) => delayed_id < delayed,
        _ => own < item,
    }
}

pub(crate) fn exec_transform(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let targets = resolve_selector_objects(state, &step.subject);
    for id in targets {
        if faces::can_transform_permanent(state, id) && !already_transformed(state, id) {
            let fi = faces::transform_permanent(state, id)?;
            let now = state.next_ids();
            if let Some(r) = state.rare_or_default(id) {
                r.transformed_before = Some(now);
            }
            emit_event(
                state,
                AtomicEventKind::Transformed {
                    object: id,
                    to_face_index: fi,
                },
            );
            append_step_binding(state, step.bind_as.as_deref(), id, None);
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_flip(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    let targets = resolve_selector_objects(state, &step.subject);
    for id in targets {
        if faces::can_flip_permanent(state, id) {
            faces::flip_permanent(state, id)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

fn turn_these(
    state: &mut GameState,
    step: &EffectStep,
    targets: Vec<ObjectId>,
    face_up: bool,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let mut acted = Vec::new();
    for id in targets {
        if face_up && faces::can_turn_face_up(state, id) {
            faces::turn_face_up(state, id)?;
            emit_event(
                state,
                AtomicEventKind::TurnedFaceUp {
                    object: id,
                    player: actor,
                    x_value: None,
                },
            );
            acted.push((id, None));
        } else if !face_up
            && let Some(o) = state.object_mut(id)
            && o.zone == Zone::Battlefield
            && !o.is_face_down()
        {
            o.flags.insert(ObjectFlags::FACE_DOWN);
            state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::DESIGNATIONS);
            acted.push((id, None));
        }
    }
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_turn_face(
    state: &mut GameState,
    step: &EffectStep,
    face_up: bool,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let all = resolve_selector_objects(state, &step.subject);
    let who = (actor, About::TurnOver);
    let ids = choose(state, all, select, who, ZoneMask::BATTLEFIELD)?;
    turn_these(state, step, ids, face_up)
}

pub(crate) fn exec_double_or_triple(
    state: &mut GameState,
    step: &EffectStep,
    spec: &DoubleOrTripleSpec,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let factor = i32::from(spec.factor.max(1));
    let repeat_n = spec.repeat_factor_count.as_deref().map_or(1, |a| {
        with_vm_eval(state, |ctx, _| evaluate_amount(state, a, ctx).max(0))
    });
    let mult = factor.saturating_pow(repeat_n as u32);
    let dur = spec.duration.unwrap_or(Duration::EndOfTurn);

    match spec.target {
        DoubleTarget::Power | DoubleTarget::Toughness | DoubleTarget::Pt => {
            let targets = resolve_selector_objects(state, &step.subject);
            let acted: Vec<_> = targets.iter().map(|&id| (id, None)).collect();
            record_step_bindings(state, step.bind_as.as_deref(), &acted);
            for tid in targets {
                let Some((p, t)) = state
                    .evaluate_board()
                    .get(tid)
                    .and_then(|e| e.pt)
                    .map(|pt| (pt.power, pt.toughness))
                else {
                    continue;
                };
                let dp = if matches!(spec.target, DoubleTarget::Power | DoubleTarget::Pt) {
                    p.saturating_mul(mult - 1)
                } else {
                    0
                };
                let dt = if matches!(spec.target, DoubleTarget::Toughness | DoubleTarget::Pt) {
                    t.saturating_mul(mult - 1)
                } else {
                    0
                };
                register_timed_effect(
                    state,
                    ctrl,
                    src,
                    Layer::Layer7c,
                    ContinuousTarget::Objects(smallvec::smallvec![tid]),
                    LayerMod::Pt {
                        power: Box::new(Amount::Const { n: dp }),
                        toughness: Box::new(Amount::Const { n: dt }),
                    },
                    dur,
                );
            }
        }
        DoubleTarget::Counters => {
            let targets = resolve_selector_objects(state, &step.subject);
            for tid in targets {
                let counters = state.counters(tid).to_vec();
                for (cid, cur) in counters {
                    let matches_ct = match spec.counter {
                        Some(CounterTarget::Specific(req)) => req == cid,
                        _ => true,
                    };
                    if matches_ct && cur > 0 {
                        let add = cur.saturating_mul((mult - 1).max(0) as u32);
                        if add > 0 {
                            add_counters(state, tid, cid, add, ctrl)?;
                        }
                    }
                }
            }
        }
        DoubleTarget::Life => {
            let players = resolve_target_players(state, step);
            for pid in players {
                let cur = state.player(pid).map_or(0, |p| p.life);
                super::damage_life::set_life(state, pid, cur.saturating_mul(mult))?;
            }
        }
    }
    Ok(StepExecOutcome::Done)
}

/// "Choose a number": any, by the rules. Nothing has a mana value above this.
const MOST_TO_CHOOSE: i32 = 20;

const CARD_TYPES: [(&str, CardTypeMask); 8] = [
    ("artifact", CardTypeMask::ARTIFACT),
    ("battle", CardTypeMask::BATTLE),
    ("creature", CardTypeMask::CREATURE),
    ("enchantment", CardTypeMask::ENCHANTMENT),
    ("instant", CardTypeMask::INSTANT),
    ("land", CardTypeMask::LAND),
    ("planeswalker", CardTypeMask::PLANESWALKER),
    ("sorcery", CardTypeMask::SORCERY),
];

pub(crate) fn exec_choose_designation(
    state: &mut GameState,
    step: &EffectStep,
    kind: DesignationKind,
) -> Result<StepExecOutcome, Stop> {
    let chooser = resolve_step_actor(state, step);
    let options: Vec<String> = match kind {
        DesignationKind::Color => COLORS.map(|(name, _)| name.to_string()).to_vec(),
        DesignationKind::CreatureType => crate::replace::collect_subtype_options_for_scope(
            state,
            magic_ir::SubTypeChoiceScope::Creature,
        )
        .into_iter()
        .filter_map(|id| state.db().subtype_name(id).map(str::to_string))
        .collect(),
        DesignationKind::CardName { of } => crate::replace::card_names(state, of),
        DesignationKind::CardType => CARD_TYPES.map(|(name, _)| name.to_string()).to_vec(),
        DesignationKind::Number { min } => {
            let n = ask::number(state, chooser, About::Number, min..=MOST_TO_CHOOSE)?;
            if let Some(source) = vm_source(state).and_then(|s| state.rare_or_default(s)) {
                source.chosen_number = Some(n);
            }
            state.mark_dirty(DirtyMask::DESIGNATIONS);
            return Ok(StepExecOutcome::Done);
        }
    };
    let about = match kind {
        DesignationKind::Color => About::Color,
        DesignationKind::CreatureType => About::CreatureType,
        DesignationKind::CardName { .. } => About::CardName,
        DesignationKind::CardType => About::CardType,
        DesignationKind::Number { .. } => About::Number,
    };
    if let Some(chosen) = options
        .clone()
        .get(ask::word(state, chooser, about, options)?)
    {
        apply_designation_choice(state, kind, chosen);
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn apply_designation_choice(state: &mut GameState, kind: DesignationKind, chosen: &str) {
    let Some(src) = vm_source(state) else {
        return;
    };
    match kind {
        DesignationKind::Color => {
            let mask = COLORS.iter().find(|(name, _)| *name == chosen);
            let mask = mask.map_or(ColorMask::empty(), |&(_, mask)| mask);
            if let Some(r) = state.rare_or_default(src) {
                r.chosen_color = Some(mask);
            }
        }
        DesignationKind::CreatureType => {
            if let Some(sid) = state.db().subtype_id(chosen)
                && let Some(r) = state.rare_or_default(src)
            {
                r.chosen_subtype = Some(sid);
            }
        }
        DesignationKind::CardType => {
            let of = CARD_TYPES.iter().find(|(name, _)| *name == chosen);
            if let Some(r) = state.rare_or_default(src) {
                r.chosen_card_type = of.map(|&(_, of)| of);
            }
        }
        DesignationKind::Number { .. } => {}
        DesignationKind::CardName { .. } => {
            if let Some(r) = state.rare_or_default(src) {
                r.chosen_card_name = Some(chosen.to_string());
            }
        }
    }
    state.mark_dirty(DirtyMask::DESIGNATIONS);
}

pub(crate) fn exec_suspect(
    state: &mut GameState,
    step: &EffectStep,
    unsuspect: bool,
) -> Result<StepExecOutcome, Stop> {
    let targets = resolve_selector_objects(state, &step.subject);
    for id in targets {
        if let Some(o) = state.object_mut(id)
            && o.zone == Zone::Battlefield
        {
            if unsuspect {
                o.flags.remove(ObjectFlags::SUSPECTED);
            } else {
                o.flags.insert(ObjectFlags::SUSPECTED);
            }
        }
    }
    state.mark_dirty(DirtyMask::DESIGNATIONS);
    Ok(StepExecOutcome::Done)
}

/// CR 717.2a, 717.2b: a level is a designation, and whoever has one may no longer be a Class.
pub(crate) fn exec_set_class_level(
    state: &mut GameState,
    step: &EffectStep,
    level: u8,
) -> Result<StepExecOutcome, Stop> {
    let level = u16::from(level);
    for object in resolve_selector_objects(state, &step.subject) {
        let there = state.object(object).filter(|o| o.zone == Zone::Battlefield);
        let Some(controller) = there.map(|o| o.controller) else {
            continue;
        };
        let Some(rare) = state.rare_or_default(object) else {
            continue;
        };
        if rare.class_level.replace(level) == Some(level) {
            continue;
        }
        state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::DESIGNATIONS);
        emit_event(
            state,
            AtomicEventKind::ClassLevelGained {
                object,
                controller,
                level,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

/// CR 719.3b: a solved Case stays that way.
pub(crate) fn exec_solve_case(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    for object in resolve_selector_objects(state, &step.subject) {
        let there = state.object_mut(object);
        let Some(o) = there.filter(|o| o.zone == Zone::Battlefield) else {
            continue;
        };
        if o.flags.contains(ObjectFlags::SOLVED) {
            continue;
        }
        o.flags.insert(ObjectFlags::SOLVED);
        let controller = o.controller;
        state.mark_dirty(DirtyMask::DESIGNATIONS);
        emit_event(state, AtomicEventKind::CaseSolved { object, controller });
    }
    Ok(StepExecOutcome::Done)
}
/// CR 701.37a
pub(crate) fn exec_monstrosity(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    for object in resolve_selector_objects(state, &step.subject) {
        let already = state.object(object).map(|o| o.flags);
        if already.is_some_and(|flags| flags.contains(ObjectFlags::MONSTROUS)) {
            continue;
        }
        if let (Some(counter), 1..) = (state.db().counter_id("+1/+1"), n) {
            add_counters(state, object, counter, n, player)?;
        }
        if let Some(o) = state.object_mut(object) {
            o.flags.insert(ObjectFlags::MONSTROUS);
        }
        state.mark_dirty(DirtyMask::DESIGNATIONS);
        emit_event(
            state,
            AtomicEventKind::BecameMonstrous {
                player,
                object,
                amount: n as u16,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.39a: a creature with the least toughness among yours.
pub(crate) fn exec_bolster(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let board = state.evaluate_board();
    let mine = state.player(player).map_or(&[][..], |p| &p.battlefield);
    let creatures = mine.iter().filter_map(|&id| {
        let e = board.get(id)?;
        let creature = e.types.contains(CardTypeMask::CREATURE);
        creature.then(|| (id, e.pt.map_or(0, |pt| pt.toughness)))
    });
    let creatures: Vec<(ObjectId, i32)> = creatures.collect();
    let least = creatures.iter().map(|c| c.1).min();
    let least = creatures.iter().filter(|c| Some(c.1) == least);
    let least: Vec<ObjectId> = least.map(|c| c.0).collect();
    let Some(counter) = state.db().counter_id("+1/+1").filter(|_| n > 0) else {
        return Ok(StepExecOutcome::Done);
    };
    for id in ask::which(state, player, About::CountersOn, least, 1..=1)? {
        if add_counters(state, id, counter, n, player)? {
            append_step_binding(state, step.bind_as.as_deref(), id, None);
        }
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.46a: only without +1/+1 counters.
pub(crate) fn exec_adapt(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let Some(counter) = state.db().counter_id("+1/+1").filter(|_| n > 0) else {
        return Ok(StepExecOutcome::Done);
    };
    for id in resolve_selector_objects(state, &step.subject) {
        if state.counter_count(id, counter) == 0 {
            add_counters(state, id, counter, n, player)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_exert(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    for id in resolve_selector_objects(state, &step.subject) {
        if let Some(o) = state.object_mut(id) {
            o.flags.insert(ObjectFlags::EXERTED);
        }
        if let Some(r) = state.rare_or_default(id) {
            r.doesnt_untap_next_untap = true;
        }
        state.mark_dirty(DirtyMask::DESIGNATIONS);
        emit_event(
            state,
            AtomicEventKind::Exerted {
                player: ctrl,
                object: id,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_saddle(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    for id in resolve_selector_objects(state, &step.subject) {
        if let Some(o) = state.object_mut(id) {
            o.flags.insert(ObjectFlags::SADDLED);
        }
        state.mark_dirty(DirtyMask::DESIGNATIONS);
        state.rare_turn_state_mut().became_crewed.push(id);
        let saddled = AtomicEventKind::BecomesSaddled {
            player: ctrl,
            mount: id,
            saddled_by: crewed_by(state, id),
        };
        emit_event(state, saddled);
    }
    Ok(StepExecOutcome::Done)
}

fn crewed_by(state: &GameState, it: ObjectId) -> Vec<ObjectId> {
    let all = state
        .rare_turn_state()
        .map(|r| r.crewed_this_turn.as_slice());
    let all = all.unwrap_or_default().iter();
    all.filter(|(_, what)| *what == it)
        .map(|(by, _)| *by)
        .collect()
}

pub(crate) fn exec_become_crewed(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let player = vm_controller(state);
    for vehicle in resolve_selector_objects(state, &step.subject) {
        state.rare_turn_state_mut().became_crewed.push(vehicle);
        let crewed = AtomicEventKind::BecomesCrewed {
            player,
            vehicle,
            crewed_by: crewed_by(state, vehicle),
        };
        emit_event(state, crewed);
    }
    Ok(StepExecOutcome::Done)
}
