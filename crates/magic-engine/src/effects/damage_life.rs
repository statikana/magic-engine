use magic_ir::{
    CardTypeMask, DamagePreventionSpec, EachCreatureDealsDamage, EffectStep, ManaColor,
    OnPreventedKind, PlayerFilter, PlayerRef, PreventReflectTarget, Selector,
};
use smallvec::SmallVec;

use crate::action::TargetRef;
use crate::ask::{self, Stop};
use crate::did::{self, Did, What};
use crate::eval::evaluate_amount;
use crate::events::{AtomicEventKind, emit_event};
use crate::filter::{find_objects, matches_player_filter};
use crate::id::{ObjectId, PlayerId};
use crate::keywords::{has_deathtouch, has_infect, has_lifelink, has_trample, has_wither};
use crate::replace::{self, ReplacementOutcome};
use crate::state::{
    DamagePreventionShield, DirtyMask, EngineError, GameState, ResolutionBinding, ShieldRemaining,
};

use super::library_hand::draw;
use super::vm::{
    StepExecOutcome, amount_for_each, done, rare_turn_state_mut, resolve_selector_objects,
    resolve_selector_targets, resolve_step_amount, resolve_target_players, vm_controller,
    vm_source, vm_stack_item, with_vm_eval,
};

fn apply_resolved_life_gain(state: &mut GameState, player: PlayerId, outcome: &ReplacementOutcome) {
    if outcome.mods.skipped {
        return;
    }
    let crate::state::ReplaceableEventKind::LifeGain { amount, .. } = outcome.event else {
        return;
    };
    if amount == 0 {
        return;
    }
    let (cant_gain, cant_change) = {
        let cache = state.evaluate_board();
        cache.player(player).map_or((false, false), |ep| {
            (ep.cant_gain_life, ep.life_cant_change)
        })
    };
    if cant_gain || cant_change {
        return;
    }
    if let Some(p) = state.player_mut(player) {
        p.life = p.life.saturating_add(amount as i32);
    }
    state.mark_dirty(DirtyMask::LIFE);
    emit_event(
        state,
        AtomicEventKind::LifeChange {
            player,
            delta: amount as i32,
        },
    );
    did::note_number(state, What::GainedLife, player, amount as i32);
}

fn note_damage(state: &mut GameState, to: TargetRef, amount: i32) {
    if state.resolution_vms().is_empty() {
        return;
    }
    let hit = match to {
        TargetRef::Object { id } => crate::picture::remembered(state, id),
        _ => None,
    };
    let who = match to {
        TargetRef::Player { id } => Some(id),
        _ => hit.as_ref().map(|h| h.controller),
    };
    let did = Did {
        which: hit.as_ref().map(|h| h.object_id),
        was: hit,
        ..Did::number(What::Damage, who, amount)
    };
    did::note(state, did);
}

fn apply_resolved_damage(state: &mut GameState, outcome: &ReplacementOutcome) -> Result<(), Stop> {
    let crate::state::ReplaceableEventKind::Damage {
        source,
        target,
        amount,
        is_combat,
        ..
    } = outcome.event
    else {
        return Ok(());
    };
    let mods = &outcome.mods;

    // Handle prevented-damage riders first (before skipping remaining damage).
    for (shield, prevented) in mods.prevented_riders.iter().filter(|r| r.1 > 0) {
        after_prevented(state, shield, *prevented, source, target)?;
    }
    for &(target, amount) in &mods.redirected_damage {
        apply_single_damage_packet(state, source, target, amount, is_combat, mods)?;
    }
    if mods.skipped {
        return Ok(());
    }
    apply_single_damage_packet(state, source, target, amount, is_combat, mods)
}

/// "If damage is prevented this way, you gain that much life", and the like.
fn after_prevented(
    state: &mut GameState,
    shield: &DamagePreventionShield,
    prevented: u32,
    source: Option<ObjectId>,
    target: TargetRef,
) -> Result<(), Stop> {
    let sources_controller = |state: &GameState| {
        let source = source.and_then(|s| state.object(s));
        source.map(|o| TargetRef::Player { id: o.controller })
    };
    if let Some(rider) = &shield.on_prevented {
        let you = shield.controller;
        let recipient = if shield.on_prevented_to_damage_source_controller {
            sources_controller(state)
        } else {
            Some(TargetRef::Player { id: you })
        };
        match (rider.kind, recipient) {
            (OnPreventedKind::GainLifeEqual, Some(TargetRef::Player { id })) => {
                gain_life(state, id, prevented, source)?;
            }
            (OnPreventedKind::DealDamageEqual, Some(target)) => {
                hit(state, (source, target, prevented))?;
            }
            (OnPreventedKind::PutCountersEqual, _) => {
                if let (Some(counter), TargetRef::Object { id }) = (rider.counter, target) {
                    crate::events::put_counters(state, id, counter, prevented, Some(you));
                }
            }
            (OnPreventedKind::DrawEqual, _) => draw(state, you, prevented, false, None)?,
            (OnPreventedKind::DrawOne, _) => draw(state, you, 1, false, None)?,
            _ => {}
        }
    }
    let types = source.and_then(|s| state.evaluate_board().get(s).map(|e| e.types));
    let reflect = match types.map(|t| t.contains(CardTypeMask::CREATURE)) {
        Some(true) => shield.on_prevented_creature,
        Some(false) => shield.on_prevented_noncreature,
        None => None,
    };
    let back = match reflect {
        Some(PreventReflectTarget::SourceCreature) => source.map(|id| TargetRef::Object { id }),
        Some(PreventReflectTarget::SourceController) => sources_controller(state),
        None => None,
    };
    if let Some(back) = back {
        hit(state, (source, back, prevented))?;
    }
    Ok(())
}

fn apply_single_damage_packet(
    state: &mut GameState,
    source: Option<ObjectId>,
    target: TargetRef,
    amount: u32,
    is_combat: bool,
    mods: &crate::state::ReplacementAccumulatedMods,
) -> Result<(), Stop> {
    if amount == 0 {
        return Ok(());
    }
    let (src_ctrl, src_lifelink, src_deathtouch, src_infect, src_wither, src_commander) = {
        let cache = state.evaluate_board();
        let ctrl = source
            .and_then(|s| {
                cache
                    .get(s)
                    .map(|e| e.controller)
                    .or_else(|| state.object(s).map(|o| o.controller))
            })
            .unwrap_or_else(|| vm_controller(state));
        let ll = source.is_some_and(|s| has_lifelink(state, s));
        let dt = source.is_some_and(|s| has_deathtouch(state, s));
        let inf = source.is_some_and(|s| has_infect(state, s));
        let wit = source.is_some_and(|s| has_wither(state, s));
        let cmd = source.is_some_and(|s| state.object(s).is_some_and(|o| o.is_commander()));
        (ctrl, ll, dt, inf, wit, cmd)
    };

    let mut total_dealt: u32 = 0;

    match target {
        TargetRef::Player { id: pid } => {
            let (as_infect, life_cant_change) = {
                let cache = state.evaluate_board();
                cache.player(pid).map_or((false, false), |ep| {
                    (ep.damage_to_you_as_infect, ep.life_cant_change)
                })
            };
            if src_infect || as_infect {
                if let Some(p) = state.player_mut(pid) {
                    p.poison = p.poison.saturating_add(amount as u16);
                }
                state.mark_dirty(DirtyMask::PLAYER_STATE);
            } else if !life_cant_change {
                let mut actual_loss = amount as i32;
                if let Some(p) = state.player_mut(pid) {
                    let next = p.life.saturating_sub(actual_loss);
                    actual_loss = p.life.saturating_sub(next);
                    p.life = next;
                }
                if actual_loss > 0 {
                    state.mark_dirty(DirtyMask::LIFE);
                    emit_event(
                        state,
                        AtomicEventKind::LifeChange {
                            player: pid,
                            delta: -actual_loss,
                        },
                    );
                }
            }
            if is_combat
                && src_commander
                && let Some(src_id) = source
            {
                state.add_commander_damage(pid, src_id, amount as i32);
            }
            total_dealt = amount;
        }
        TargetRef::Object { id: oid } => {
            let (types, toughness, all_wither, cur_marked) = {
                let cache = state.evaluate_board();
                let ev = cache.get(oid);
                let types = ev.map_or(CardTypeMask::empty(), |e| e.types);
                let t = ev.and_then(|e| e.pt.map(|p| p.toughness)).unwrap_or(0);
                let aw = ev.is_some_and(|e| {
                    cache
                        .player(e.controller)
                        .is_some_and(|p| p.all_damage_has_wither)
                });
                let marked = state.object(oid).map_or(0, |o| o.damage_marked);
                (types, t, aw, marked)
            };

            if mods.damage_as_minus_counters || src_wither || src_infect || all_wither {
                if let Some(minus_cid) = state.db().counter_id("-1/-1") {
                    let prev = state.counter_count(oid, minus_cid);
                    state.add_counter(oid, minus_cid, amount);
                    let next = state.counter_count(oid, minus_cid);
                    emit_event(
                        state,
                        AtomicEventKind::CounterChanged {
                            object: oid,
                            counter: minus_cid,
                            previous_count: prev,
                            new_count: next,
                            actor: Some(src_ctrl),
                        },
                    );
                }
            } else if let Some(cid) = mods.damage_to_self_as_counter {
                let prev = state.counter_count(oid, cid);
                state.add_counter(oid, cid, amount);
                let next = state.counter_count(oid, cid);
                emit_event(
                    state,
                    AtomicEventKind::CounterChanged {
                        object: oid,
                        counter: cid,
                        previous_count: prev,
                        new_count: next,
                        actor: Some(src_ctrl),
                    },
                );
            } else {
                if types.contains(CardTypeMask::CREATURE) {
                    let lethal = if src_deathtouch {
                        1
                    } else {
                        (toughness - cur_marked).max(0) as u32
                    };
                    let excess = amount.saturating_sub(lethal) as i32;
                    let excess = Did {
                        was: crate::picture::remembered(state, oid),
                        ..Did::number(What::Excess, None, excess)
                    };
                    did::note(state, excess);
                    if let Some(obj) = state.object_mut(oid) {
                        obj.damage_marked = obj.damage_marked.saturating_add(amount as i32);
                        if src_deathtouch {
                            obj.deathtouch_damage_marked = true;
                        }
                    }
                    state.mark_dirty(DirtyMask::COMBAT);
                }
                if types.contains(CardTypeMask::PLANESWALKER)
                    && let Some(loy_cid) = state.db().counter_id("loyalty")
                {
                    let prev = state.counter_count(oid, loy_cid);
                    state.remove_counter(oid, loy_cid, amount);
                    let next = state.counter_count(oid, loy_cid);
                    emit_event(
                        state,
                        AtomicEventKind::CounterChanged {
                            object: oid,
                            counter: loy_cid,
                            previous_count: prev,
                            new_count: next,
                            actor: Some(src_ctrl),
                        },
                    );
                }
                if types.contains(CardTypeMask::BATTLE)
                    && let Some(def_cid) = state.db().counter_id("defense")
                {
                    let prev = state.counter_count(oid, def_cid);
                    state.remove_counter(oid, def_cid, amount);
                    let next = state.counter_count(oid, def_cid);
                    emit_event(
                        state,
                        AtomicEventKind::CounterChanged {
                            object: oid,
                            counter: def_cid,
                            previous_count: prev,
                            new_count: next,
                            actor: Some(src_ctrl),
                        },
                    );
                }
            }
            total_dealt = amount;
        }
        TargetRef::Stack { .. } => {}
    }

    if total_dealt > 0 {
        note_damage(state, target, total_dealt as i32);
        emit_event(
            state,
            AtomicEventKind::DamageDealt {
                source,
                source_controller: src_ctrl,
                target,
                amount: total_dealt,
                is_combat,
            },
        );
        if src_lifelink {
            gain_life(state, src_ctrl, total_dealt, source)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_damage(
    state: &mut GameState,
    step: &EffectStep,
    source_sel: Option<&Selector>,
    also_players: Option<&PlayerFilter>,
    divided: bool,
    excess_to_controller: bool,
    excess_to_controller_if_trample: bool,
    or_planeswalker_controlled_by: Option<&PlayerRef>,
    damage_attacked_target_by_self: bool,
    each_creature_deals: Option<&EachCreatureDealsDamage>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = vm_controller(state);
    // "Each creature you control deals 1 damage": every one of them.
    let sources: Vec<Option<ObjectId>> = match source_sel {
        Some(sel) => {
            let all = resolve_selector_objects(state, sel).into_iter();
            let one = !matches!(sel, Selector::All { .. });
            all.map(Some)
                .take(if one { 1 } else { usize::MAX })
                .collect()
        }
        None => vec![vm_source(state)],
    };
    let dmg_source = sources.first().copied().flatten();

    if let Some(ecd) = each_creature_deals {
        let creatures: Vec<(ObjectId, PlayerId, i32)> = with_vm_eval(state, |ctx, cache| {
            find_objects(state, &ecd.filter, ctx)
                .into_iter()
                .map(|id| {
                    let c = cache.get(id).map_or(ctrl, |e| e.controller);
                    let amt = match ecd.amount.as_deref() {
                        Some(a) => evaluate_amount(state, a, ctx).max(0),
                        None => cache
                            .get(id)
                            .and_then(|e| e.pt.map(|p| p.power))
                            .unwrap_or(0)
                            .max(0),
                    };
                    (id, c, amt)
                })
                .collect()
        });
        let packets: Vec<Hit> = creatures
            .into_iter()
            .filter(|&(_, _, amt)| amt > 0)
            .map(|(cid, c_ctrl, amt)| {
                let tgt = if ecd.to_controller {
                    TargetRef::Player { id: c_ctrl }
                } else {
                    TargetRef::Object { id: cid }
                };
                (Some(cid), tgt, amt as u32)
            })
            .collect();
        let done = deal(state, packets, false)?;
        name_the_damaged(state);
        return Ok(done);
    }

    let mut packets: Vec<Hit> = Vec::new();

    if divided {
        let (divs, vm_targets) = state
            .resolution_vms()
            .last()
            .map(|v| (v.divisions.clone(), v.targets.clone()))
            .unwrap_or_default();
        for (t, a) in divs {
            if a > 0 && vm_targets.contains(&t) {
                packets.push((dmg_source, t, a));
            }
        }
    } else {
        // "It deals damage to each other creature": other than the one that deals it.
        let mut to = step.subject.clone();
        let mut others = false;
        if let (Some(_), Selector::All { filter }) = (source_sel, &mut to) {
            others = filter.flags.contains(magic_ir::FilterFlags::OTHER);
            filter.flags.remove(magic_ir::FilterFlags::OTHER);
        }
        let mut targets = resolve_selector_targets(state, &to);
        let deals = |t: &TargetRef| match t {
            TargetRef::Object { id } => sources.contains(&Some(*id)),
            _ => false,
        };
        targets.retain(|t| !(others && deals(t)));
        if targets.is_empty()
            && damage_attacked_target_by_self
            && let Some(src) = dmg_source
            && let Some(att) = state.combat().attackers.iter().find(|a| a.attacker == src)
        {
            targets.push(match att.target {
                crate::action::AttackTarget::Player { id } => TargetRef::Player { id },
                crate::action::AttackTarget::Planeswalker { id }
                | crate::action::AttackTarget::Battle { id } => TargetRef::Object { id },
            });
        }
        if let Some(pf) = also_players {
            let extra_players: Vec<TargetRef> = with_vm_eval(state, |ctx, _| {
                state
                    .players()
                    .iter()
                    .filter(|p| !p.lost && matches_player_filter(state, p.id, pf, ctx))
                    .map(|p| TargetRef::Player { id: p.id })
                    .collect()
            });
            for pt in extra_players {
                if !targets.contains(&pt) {
                    targets.push(pt);
                }
            }
        }
        let _ = or_planeswalker_controlled_by;
        for source in sources {
            let n = amount_for_each(state, step, source, 0).max(0) as u32;
            if n > 0 {
                packets.extend(targets.iter().map(|&t| (source, t, n)));
            }
        }
    }

    let src_has_trample = dmg_source.is_some_and(|s| has_trample(state, s));
    let do_excess = excess_to_controller || (excess_to_controller_if_trample && src_has_trample);
    let done = deal(state, packets, do_excess)?;
    name_the_damaged(state);
    Ok(done)
}

/// What the last damage was beyond what it took to kill it.
fn excess(state: &GameState) -> u32 {
    let vm = state.resolution_vms().last();
    vm.map_or(0, |vm| done(vm).excess().max(0) as u32)
}

/// "If excess damage was dealt this way, add that much {R}."
fn mana_for_excess(state: &mut GameState, color: ManaColor) -> Result<(), EngineError> {
    let symbols: SmallVec<[ManaColor; 4]> = (0..excess(state)).map(|_| color).collect();
    if symbols.is_empty() {
        return Ok(());
    }
    let (who, source) = (vm_controller(state), vm_source(state));
    let made = magic_ir::ManaProduction::Fixed { symbols };
    crate::mana::add_mana_from_production(
        state, who, source, &made, None, None, false, None, None, 1,
    )?;
    Ok(())
}

/// From what, to whom, and how much.
pub(crate) type Hit = (Option<ObjectId>, TargetRef, u32);

fn hit(state: &mut GameState, (source, target, amount): Hit) -> Result<(), Stop> {
    let out = replace::resolve_damage(state, source, target, amount, false, false)?;
    let out = ask::decided(state, out)?;
    apply_resolved_damage(state, &out)
}

pub(crate) fn deal(
    state: &mut GameState,
    hits: Vec<Hit>,
    excess_to_controller: bool,
) -> Result<StepExecOutcome, Stop> {
    crate::triggers::damage_begins(state);
    for one in hits {
        hit(state, one)?;
        let (source, target, _) = one;
        if excess_to_controller
            && let TargetRef::Object { id } = target
            && let Some(id) = state.object(id).map(|o| o.controller)
            && let rest @ 1.. = excess(state)
        {
            hit(state, (source, TargetRef::Player { id }, rest))?;
        }
    }
    replace::no_shields_now(state);
    Ok(StepExecOutcome::Done)
}

/// "A creature dealt damage this way": the ones that were, by a name of their own. What the step itself
/// is called means all it was about, also what the damage was prevented for.
fn name_the_damaged(state: &mut GameState) {
    let Some(vm) = state.resolution_vms().last() else {
        return;
    };
    let here = |d: &&did::Did| d.what == What::Damage && d.step == vm.step;
    let hit = vm.did.iter().filter(here);
    let (mut objects, mut lki) = (Vec::new(), Vec::new());
    for d in hit {
        objects.extend(d.which);
        lki.extend(d.was.clone());
    }
    if let Some(frame) = state.resolution_frames_mut().last_mut() {
        frame.bindings.retain(|b| b.name != magic_ir::DAMAGED);
        frame.bindings.push(ResolutionBinding {
            expected: false,
            name: magic_ir::DAMAGED.to_string(),
            objects,
            lki,
        });
    }
}

pub(crate) fn exec_fight(
    state: &mut GameState,
    step: &EffectStep,
    with_sel: &Selector,
    excess_damage_to_mana: Option<ManaColor>,
) -> Result<StepExecOutcome, Stop> {
    let a_opt = resolve_selector_objects(state, &step.subject)
        .into_iter()
        .next();
    let b_opt = resolve_selector_objects(state, with_sel)
        .into_iter()
        .next()
        .or_else(|| {
            resolve_selector_objects(state, &step.subject)
                .get(1)
                .copied()
        });
    let (Some(a), Some(b)) = (a_opt, b_opt) else {
        return Ok(StepExecOutcome::Done);
    };
    let (a_ok, b_ok, a_pow, b_pow) = {
        let cache = state.evaluate_board();
        let ae = cache.get(a);
        let be = cache.get(b);
        let a_ok = ae.is_some_and(|e| e.types.contains(CardTypeMask::CREATURE))
            && state
                .object(a)
                .is_some_and(|o| o.zone == magic_ir::Zone::Battlefield);
        let b_ok = be.is_some_and(|e| e.types.contains(CardTypeMask::CREATURE))
            && state
                .object(b)
                .is_some_and(|o| o.zone == magic_ir::Zone::Battlefield);
        let ap = ae.and_then(|e| e.pt.map(|p| p.power)).unwrap_or(0).max(0) as u32;
        let bp = be.and_then(|e| e.pt.map(|p| p.power)).unwrap_or(0).max(0) as u32;
        (a_ok, b_ok, ap, bp)
    };
    if !a_ok || !b_ok {
        return Ok(StepExecOutcome::Done);
    }
    if a_pow > 0 {
        hit(state, (Some(a), TargetRef::Object { id: b }, a_pow))?;
        if let Some(color) = excess_damage_to_mana {
            mana_for_excess(state, color)?;
        }
    }
    if b_pow > 0 {
        hit(state, (Some(b), TargetRef::Object { id: a }, b_pow))?;
    }
    replace::no_shields_now(state);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn gain_life(
    state: &mut GameState,
    player: PlayerId,
    amount: u32,
    source: Option<ObjectId>,
) -> Result<(), Stop> {
    let out = replace::resolve_life_gain(state, player, amount, source)?;
    let out = ask::decided(state, out)?;
    apply_resolved_life_gain(state, player, &out);
    Ok(())
}

pub(crate) fn lose_life(state: &mut GameState, player: PlayerId, amount: u32) {
    let board = state.evaluate_board();
    if board.player(player).is_some_and(|p| p.life_cant_change) {
        return;
    }
    let amount = amount as i32;
    if let Some(p) = state.player_mut(player) {
        p.life = p.life.saturating_sub(amount);
    }
    state.mark_dirty(DirtyMask::LIFE);
    let delta = -amount;
    emit_event(state, AtomicEventKind::LifeChange { player, delta });
    did::note_number(state, What::LostLife, player, amount);
}

/// CR 119.5: setting a life total is gaining or losing the difference.
pub(crate) fn set_life(state: &mut GameState, player: PlayerId, to: i32) -> Result<(), Stop> {
    let now = state.player(player).map_or(0, |p| p.life);
    let more = to.saturating_sub(now);
    if more > 0 {
        gain_life(state, player, more as u32, vm_source(state))?;
    } else if more < 0 {
        lose_life(state, player, more.unsigned_abs());
    }
    Ok(())
}

pub(crate) fn exec_gain_life(
    state: &mut GameState,
    step: &EffectStep,
    set_life_total: bool,
) -> Result<StepExecOutcome, Stop> {
    let amount = resolve_step_amount(state, step, 0);
    for player in resolve_target_players(state, step) {
        if set_life_total {
            set_life(state, player, amount)?;
        } else if amount > 0 {
            gain_life(state, player, amount as u32, vm_source(state))?;
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_lose_life(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let amount = resolve_step_amount(state, step, 0).max(0) as u32;
    if amount > 0 {
        for player in resolve_target_players(state, step) {
            lose_life(state, player, amount);
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_prevent_damage(
    state: &mut GameState,
    step: &EffectStep,
    spec: &DamagePreventionSpec,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = vm_controller(state);
    let mut about = replace::Prevention {
        amount: resolve_step_amount(state, step, 0).max(0) as u32,
        stack_item: vm_stack_item(state),
        made_by: vm_source(state),
        ..replace::Prevention::default()
    };
    match spec.from_source.as_deref() {
        None => {}
        Some(Selector::All { filter }) => about.from_filter = Some(filter.clone()),
        Some(one) => {
            about.from_object = resolve_selector_objects(state, one).first().copied();
            if about.from_object.is_none() {
                return Ok(StepExecOutcome::Done);
            }
        }
    }
    let each = spec.scope == magic_ir::PreventScope::Subject
        && !spec.you_and_planeswalkers_you_control
        && !spec.all_damage_to_you_and_perms;
    let whom: Vec<Option<TargetRef>> = match &step.subject {
        _ if !each => vec![None],
        Selector::None => vec![None],
        Selector::All { filter } if spec.mode == magic_ir::PreventMode::All => {
            about.to_filter = Some(filter.clone());
            vec![None]
        }
        who => {
            let all = resolve_selector_targets(state, who).into_iter();
            all.map(Some).collect()
        }
    };
    for one in whom {
        replace::create_prevention_shield(state, ctrl, spec, one, about.clone());
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_regenerate(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let objs = resolve_selector_objects(state, &step.subject);
    for id in objs {
        let rts = rare_turn_state_mut(state);
        if rts.cant_be_regenerated_this_turn.contains(&id) {
            continue;
        }
        if let Some((_, count)) = rts
            .regeneration_shields
            .iter_mut()
            .find(|(oid, _)| *oid == id)
        {
            *count = count.saturating_add(1);
        } else {
            rts.regeneration_shields.push((id, 1));
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_cant_regenerate(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let objs = resolve_selector_objects(state, &step.subject);
    let rts = rare_turn_state_mut(state);
    for id in objs {
        if !rts.cant_be_regenerated_this_turn.contains(&id) {
            rts.cant_be_regenerated_this_turn.push(id);
        }
        rts.regeneration_shields.retain(|(oid, _)| *oid != id);
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_exile_instead_of_dying(
    state: &mut GameState,
    step: &EffectStep,
    duration: Option<magic_ir::Duration>,
) -> Result<StepExecOutcome, Stop> {
    let objs = resolve_selector_objects(state, &step.subject);
    for id in objs {
        // "If it would leave the battlefield, exile it instead of putting it anywhere else."
        if duration == Some(magic_ir::Duration::Permanent) {
            if let Some(o) = state.object_mut(id) {
                o.flags
                    .insert(crate::state::ObjectFlags::EXILED_IF_IT_LEAVES);
            }
        } else if let Some(r) = state.rare_or_default(id) {
            r.exile_instead_of_dying_this_turn = true;
        }
    }
    state.mark_dirty(DirtyMask::DESIGNATIONS);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_gain_energy(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    let amt = resolve_step_amount(state, step, 1).max(0) as u16;
    if amt == 0 {
        return Ok(StepExecOutcome::Done);
    }
    for pid in players {
        if let Some(p) = state.player_mut(pid) {
            p.energy = p.energy.saturating_add(amt);
        }
        state.mark_dirty(DirtyMask::PLAYER_STATE);
        emit_event(
            state,
            AtomicEventKind::EnergyGained {
                player: pid,
                amount: amt,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

#[allow(dead_code)]
fn _keep_imports(_: ShieldRemaining, _: PlayerRef) {}
