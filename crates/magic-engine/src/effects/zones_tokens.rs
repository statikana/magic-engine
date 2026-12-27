use std::borrow::Cow;
use std::sync::Arc;

use magic_ir::{
    CardTypeMask, CoerciveDiscardSpec, CopyModificationSpec, CountedThisWayKind, Duration,
    EffectOp, EffectStep, LibraryPosition, PartialRevealSpec, PerOpponentAttackMode, RoundMode,
    SelectionMod, Selector, TokenSpec, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::action::{AttackTarget, TargetRef};
use crate::ask::{self, About, Stop};
use crate::did::{self, What};
use crate::eval::{evaluate_amount, evaluate_condition};
use crate::events::{AtomicEventKind, emit_event, tokens_entered};
use crate::filter::matches_object_filter;
use crate::id::{ObjectId, PlayerId};
use crate::keywords::has_indestructible;
use crate::replace::{self, ReplacementOutcome};
use crate::state::{
    CopiableState, DirtyMask, EngineError, GameObject, GameState, LkiSnapshot, ObjectFlags,
    RareObjectState, TOKEN_CARD_DEF_ID, TimedCopiableBackup, UntilSourceLeavesReturn,
};
use crate::triggers::apnap_player_order;
use crate::zones::{
    self, CreateTokenOptions, MoveObjectOutcome, MoveRawOptions, MoveRawOutcome, ZonePosition,
};

use super::vm::{
    StepExecOutcome, append_step_binding, choose, note_moved, note_revealed, rare_turn_state_mut,
    record_step_bindings, resolve_selector_objects, resolve_selector_targets, resolve_step_actor,
    resolve_step_amount, resolve_target_players, vm_controller, vm_source, with_vm_eval,
};

fn try_regenerate_permanent(state: &mut GameState, id: ObjectId) -> bool {
    let cant = state
        .rare_turn_state()
        .is_some_and(|r| r.cant_be_regenerated_this_turn.contains(&id));
    if cant {
        return false;
    }
    let has_shield = state.rare_turn_state().is_some_and(|r| {
        r.regeneration_shields
            .iter()
            .any(|(oid, c)| *oid == id && *c > 0)
    });
    if !has_shield {
        return false;
    }
    let rts = rare_turn_state_mut(state);
    if let Some((_, c)) = rts
        .regeneration_shields
        .iter_mut()
        .find(|(oid, _)| *oid == id)
    {
        *c = c.saturating_sub(1);
    }
    rts.regeneration_shields.retain(|(_, c)| *c > 0);
    state.prune_rare_turn_state_if_empty();

    // CR 701.15a: Tap it, remove all damage marked on it, and remove it from combat.
    if let Some(obj) = state.object_mut(id) {
        obj.flags.insert(ObjectFlags::TAPPED);
        obj.damage_marked = 0;
        obj.deathtouch_damage_marked = false;
    }
    crate::combat::remove_from_combat(state, id);
    state.mark_dirty(DirtyMask::TAPPED | DirtyMask::COMBAT);
    true
}

fn can_be_sacrificed(state: &GameState, id: ObjectId, forced_by_opponent: bool) -> bool {
    let Some(obj) = state.object(id) else {
        return false;
    };
    if obj.zone != Zone::Battlefield || obj.is_phased_out() {
        return false;
    }
    let cache = state.evaluate_board();
    !(forced_by_opponent
        && cache
            .player(obj.controller)
            .is_some_and(|ep| ep.immune_to_opp_forced_sacrifice))
}

/// What goes with a card's new place, by the word for how it got there.
fn after_move(state: &mut GameState, step: &EffectStep, what: What, raw: &MoveRawOutcome) {
    let ctrl = vm_controller(state);
    let source = vm_source(state);
    let id = raw.new_id.unwrap_or(raw.old_id);
    let was = raw.lki.as_ref();
    let object = state.object(id);
    match (what, &step.op) {
        (What::Exiled, op) if !raw.ceased_to_exist && raw.to_zone == Zone::Exile => {
            if let Some(r) = state.rare_or_default(id) {
                r.exiled_by = source;
                if let EffectOp::Exile {
                    until_source_leaves: true,
                    ..
                } = op
                    && let Some(source) = source
                {
                    r.until_source_leaves_return = Some(UntilSourceLeavesReturn {
                        source,
                        return_zone: Zone::Battlefield,
                    });
                }
            }
            state.mark_dirty(DirtyMask::EXILE);
            if let EffectOp::Exile {
                exile_with_counters: Some((counter, n)),
                ..
            } = op
            {
                crate::events::put_counters(state, id, *counter, u32::from(*n), Some(ctrl));
            }
        }
        (What::Sacrificed, _) => {
            let player = was.map(|l| l.controller).or(object.map(|o| o.controller));
            let player = player.unwrap_or(ctrl);
            let lki = was.cloned();
            let lki = lki.unwrap_or_else(|| Arc::new(crate::picture::nothing(raw.old_id, player)));
            if let Some(vm) = state.resolution_vms_mut().last_mut() {
                vm.paid_with.push(Arc::clone(&lki));
            }
            emit_event(
                state,
                AtomicEventKind::Sacrificed {
                    player,
                    object: raw.old_id,
                    lki,
                },
            );
        }
        (What::Discarded, _) => {
            let player = was.map(|l| l.owner).or(object.map(|o| o.owner));
            emit_event(
                state,
                AtomicEventKind::Discard {
                    player: player.unwrap_or(ctrl),
                    object: id,
                    dest_zone: raw.to_zone,
                    cycled: None,
                    cause_controller: Some(ctrl),
                },
            );
        }
        (What::Moved, op @ EffectOp::Move { .. }) if !raw.ceased_to_exist => {
            after_the_move(state, op, id, raw);
        }
        _ => {}
    }
}

fn after_the_move(state: &mut GameState, op: &EffectOp, id: ObjectId, raw: &MoveRawOutcome) {
    let EffectOp::Move {
        tapped,
        under_your_control,
        enters_tapped_and_attacking,
        unearth,
        with_counters,
        ..
    } = op
    else {
        return;
    };
    let ctrl = vm_controller(state);
    if *unearth && let Some(o) = state.object_mut(id) {
        o.flags.insert(ObjectFlags::UNEARTH_LEAVE_EXILE);
    }
    if let Some((counter, n)) = *with_counters {
        crate::events::put_counters(state, id, counter, u32::from(n), Some(ctrl));
    }
    if raw.to_zone != Zone::Battlefield {
        return;
    }
    // "Enchant creature put onto the battlefield with this Aura" asks for it.
    let source = vm_source(state);
    if raw.from_zone == Zone::Graveyard
        && source.is_some()
        && let Some(r) = state.rare_or_default(id)
    {
        r.created_by_source = source;
    }
    if (*tapped || *enters_tapped_and_attacking)
        && let Some(o) = state.object_mut(id)
        && !o.flags.contains(ObjectFlags::TAPPED)
    {
        o.flags.insert(ObjectFlags::TAPPED);
        state.mark_dirty(DirtyMask::TAPPED);
    }
    if *under_your_control
        && let Some(o) = state.object(id)
        && o.zone == Zone::Battlefield
        && o.controller != ctrl
    {
        let _ = zones::transfer_control_raw(state, id, ctrl);
    }
    if *enters_tapped_and_attacking {
        attacks_too(state, id, ctrl);
    }
}

/// It enters attacking.
fn attacks_too(state: &mut GameState, attacker: ObjectId, controller: PlayerId) {
    let combat = state.combat();
    if !combat.active || combat.attackers.iter().any(|a| a.attacker == attacker) {
        return;
    }
    let mut players = state.players().iter();
    let Some(id) = players
        .find(|p| !p.lost && p.id != controller)
        .map(|p| p.id)
    else {
        return;
    };
    let target = AttackTarget::Player { id };
    let attackers = &mut state.combat_mut().attackers;
    attackers.push(crate::state::AttackerEntry { attacker, target });
    state.mark_dirty(DirtyMask::COMBAT);
}

/// Moves one card and notes what became of it. What it is now, unless something kept it where it is
/// or does something else instead.
pub(crate) fn move_one(
    state: &mut GameState,
    step: &EffectStep,
    id: ObjectId,
    what: What,
    to: Zone,
    opts: MoveRawOptions,
) -> Result<Option<ObjectId>, Stop> {
    if state.object(id).is_none() {
        return Ok(None);
    }
    let moved = zones::move_object(state, id, to, opts, None)?;
    match ask::settled(state, moved)? {
        MoveObjectOutcome::Moved(raw) => {
            let now = raw.new_id.unwrap_or(raw.old_id);
            append_step_binding(state, step.bind_as.as_deref(), now, raw.lki.clone());
            note_moved(state, what, &raw);
            after_move(state, step, what, &raw);
            Ok(Some(now))
        }
        MoveObjectOutcome::ExecuteInstead { object, steps, .. } => {
            ask::instead(state, object, steps);
            Ok(None)
        }
        MoveObjectOutcome::Skipped { zone, .. } => {
            if zone != Zone::Battlefield {
                did::note_number(state, What::LeftWhereItWas, None, 0);
            }
            Ok(None)
        }
        MoveObjectOutcome::Paused { .. } => Ok(None),
    }
}

/// Moves all of these at once.
pub(crate) fn move_all(
    state: &mut GameState,
    step: &EffectStep,
    ids: &[ObjectId],
    what: What,
    to: Zone,
    opts: &MoveRawOptions,
) -> Result<StepExecOutcome, Stop> {
    crate::events::begin_simultaneous_batch(state, ids);
    for &id in ids {
        move_one(state, step, id, what, to, opts.clone())?;
    }
    crate::events::end_batch_of_a_step(state);
    Ok(StepExecOutcome::Done)
}

fn sacrifice(
    state: &mut GameState,
    step: &EffectStep,
    ids: &[ObjectId],
) -> Result<StepExecOutcome, Stop> {
    let opts = MoveRawOptions::default();
    move_all(state, step, ids, What::Sacrificed, Zone::Graveyard, &opts)
}

pub(crate) fn discard(
    state: &mut GameState,
    step: &EffectStep,
    ids: &[ObjectId],
) -> Result<StepExecOutcome, Stop> {
    let opts = MoveRawOptions {
        is_discard: true,
        discard_caused_by: Some(vm_controller(state)),
        ..Default::default()
    };
    move_all(state, step, ids, What::Discarded, Zone::Graveyard, &opts)
}

fn move_these(
    state: &mut GameState,
    step: &EffectStep,
    ids: Vec<ObjectId>,
) -> Result<StepExecOutcome, Stop> {
    let EffectOp::Move {
        to,
        tapped,
        under_your_control,
        position,
        from_top,
        may_shuffle,
        random_order,
        entered_transformed,
        entered_flipped,
        enters_tapped_and_attacking,
        attached_to,
        ..
    } = &step.op
    else {
        return Ok(StepExecOutcome::Done);
    };
    let to = to.unwrap_or(Zone::Battlefield);
    let mut opts = MoveRawOptions {
        enter_tapped: *tapped || *enters_tapped_and_attacking,
        controller: under_your_control.then(|| vm_controller(state)),
        to_player: under_your_control.then(|| vm_controller(state)),
        entered_transformed: *entered_transformed,
        entered_flipped: *entered_flipped,
        together: ids.clone(),
        ..Default::default()
    };
    let onto = attached_to.as_deref();
    opts.onto = onto.map(|sel| resolve_selector_targets(state, sel));
    if to != Zone::Library {
        return move_all(state, step, &ids, What::Moved, to, &opts);
    }
    if *may_shuffle {
        let owners = who_shuffles(state, step, &ids);
        move_all(state, step, &ids, What::Moved, to, &opts)?;
        for player in owners {
            super::library_hand::shuffle(state, player)?;
        }
        return Ok(StepExecOutcome::Done);
    }
    let mut ids = ids;
    if *random_order {
        state.rng_mut().shuffle(&mut ids);
    }
    // CR 401.4: whoever owns them puts them in any order. At the bottom that's how they come.
    let mut first = Vec::new();
    let mut last = Vec::new();
    for owner in apnap_player_order(state) {
        let mut theirs = ids.clone();
        theirs.retain(|&id| state.object(id).is_some_and(|o| o.owner == owner));
        let bottom = match position {
            Some(LibraryPosition::Bottom) => true,
            Some(end @ (LibraryPosition::TopOrBottom | LibraryPosition::SecondOrBottom)) => {
                let top = match end {
                    LibraryPosition::SecondOrBottom => "second from the top",
                    _ => "on top",
                };
                let ends = vec![top.to_string(), "on the bottom".to_string()];
                !theirs.is_empty() && ask::word(state, owner, About::Mode, ends)? == 1
            }
            Some(LibraryPosition::Top) | None => false,
        };
        if bottom {
            last.extend(theirs);
        } else if *random_order {
            first.extend(theirs);
        } else {
            first.extend(ask::order(state, owner, About::OnTop, theirs)?);
        }
    }
    // The last one put there is above the others.
    first.reverse();
    opts.position = match (position, from_top) {
        (Some(LibraryPosition::SecondOrBottom), _) => ZonePosition::FromTop(1),
        (_, Some(nth)) => ZonePosition::FromTop(usize::from(*nth).saturating_sub(1)),
        _ => ZonePosition::Top,
    };
    move_all(state, step, &first, What::Moved, to, &opts)?;
    opts.position = ZonePosition::Bottom;
    move_all(state, step, &last, What::Moved, to, &opts)
}

/// "Shuffle them into their owners' libraries": also whoever had none of them (CR 701.24).
fn who_shuffles(state: &GameState, step: &EffectStep, ids: &[ObjectId]) -> Vec<PlayerId> {
    let mut owners: Vec<PlayerId> = Vec::new();
    for o in ids.iter().filter_map(|&id| state.object(id)) {
        if !owners.contains(&o.owner) {
            owners.push(o.owner);
        }
    }
    let ctrl = vm_controller(state);
    if let (true, Selector::All { filter }) = (owners.is_empty(), &step.subject) {
        owners = match filter.owner.or(filter.controller) {
            _ if step.actor.is_some() => vec![resolve_step_actor(state, step)],
            Some(magic_ir::RelativeControl::You) => vec![ctrl],
            whose => {
                let mut all = apnap_player_order(state).to_vec();
                all.retain(|&p| p != ctrl || whose != Some(magic_ir::RelativeControl::Opponent));
                all
            }
        };
    }
    // "Then shuffle": whoever searched has done that already.
    let vm = state.resolution_vms().last();
    let did = vm.map_or(&[][..], |vm| &vm.did);
    let shuffled = |p: &PlayerId| {
        let mut all = did.iter().filter(|d| d.what == What::Shuffled);
        all.any(|d| d.who == Some(*p))
    };
    if owners.is_empty() && !matches!(step.subject, Selector::All { .. }) {
        let players = resolve_selector_targets(state, &step.subject).into_iter();
        owners = players
            .filter_map(|t| match t {
                TargetRef::Player { id } if !shuffled(&id) => Some(id),
                _ => None,
            })
            .collect();
    }
    owners.retain(|&p| state.player(p).is_some_and(|p| !p.lost));
    owners
}

pub(crate) fn exec_destroy(
    state: &mut GameState,
    step: &EffectStep,
    cant_be_regenerated: bool,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let all = resolve_selector_objects(state, &step.subject);
    let actor = resolve_step_actor(state, step);
    let zone = ZoneMask::BATTLEFIELD;
    let mut ids = choose(state, all, select, (actor, About::Destroy), zone)?;
    if cant_be_regenerated {
        let marked = &mut rare_turn_state_mut(state).cant_be_regenerated_this_turn;
        for &id in &ids {
            if !marked.contains(&id) {
                marked.push(id);
            }
        }
    }
    ids.retain(|&id| {
        let there = state.object(id);
        there.is_some_and(|o| o.zone == Zone::Battlefield && !o.is_phased_out())
            && !has_indestructible(state, id)
    });
    ids.retain(|&id| !try_regenerate_permanent(state, id));
    let opts = MoveRawOptions::default();
    move_all(state, step, &ids, What::Destroyed, Zone::Graveyard, &opts)
}

fn exile_these(
    state: &mut GameState,
    step: &EffectStep,
    ids: Vec<ObjectId>,
) -> Result<StepExecOutcome, Stop> {
    let (face_down, look_only) = match &step.op {
        EffectOp::Exile {
            face_down,
            look_only,
            ..
        } => (*face_down, *look_only),
        _ => (false, false),
    };
    if look_only {
        let actor = resolve_step_actor(state, step);
        for &id in &ids {
            zones::reveal_to_player(state, id, actor);
        }
        note_revealed(state, &ids);
        let acted: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
        record_step_bindings(state, step.bind_as.as_deref(), &acted);
        return Ok(StepExecOutcome::Done);
    }
    if face_down {
        let source = vm_source(state);
        for id in ids {
            let raw = zones::exile_face_down(state, id, Default::default(), source)?;
            note_moved(state, What::Exiled, &raw);
            let now = raw.new_id.unwrap_or(raw.old_id);
            append_step_binding(state, step.bind_as.as_deref(), now, raw.lki);
        }
        return Ok(StepExecOutcome::Done);
    }
    let opts = MoveRawOptions::default();
    move_all(state, step, &ids, What::Exiled, Zone::Exile, &opts)
}

/// "Sacrifice two creatures", "exile a card from your hand": how many is the step's amount, and which
/// ones is a choice. Without it, it's all of them.
fn how_many<'a>(step: &EffectStep, select: &'a SelectionMod) -> Cow<'a, SelectionMod> {
    let mut select = Cow::Borrowed(select);
    if matches!(step.subject, Selector::All { .. }) && select.choice_count.is_none() {
        match step.amount.as_deref() {
            Some(magic_ir::Amount::AnyNumber) => select.to_mut().up_to = true,
            Some(n) => select.to_mut().choice_count = Some(Box::new(n.clone())),
            None => {}
        }
    }
    select
}

/// What to exile. Everyone chooses their own, before any of it goes.
fn choose_exile(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<Vec<ObjectId>, Stop> {
    let actor = resolve_step_actor(state, step);
    if let EffectOp::Exile {
        exile_all_except_bottom: true,
        ..
    } = &step.op
    {
        let library = state.player(actor).map_or(&[][..], |p| &p.library);
        return Ok(library.get(1..).unwrap_or_default().to_vec());
    }
    let all = super::vm::resolve_step_objects(state, step);
    let select = how_many(step, select);
    let about = About::Put(Zone::Exile);
    let first = all.first().and_then(|&id| state.object(id));
    if first.is_none_or(|o| o.zone != Zone::Hand) || select.choice_count.is_none() {
        return choose(state, all, &select, (actor, about), ZoneMask::BATTLEFIELD);
    }
    // Who exiles from their hand chooses; nobody else gets to look.
    let mut ids = Vec::new();
    for owner in apnap_player_order(state) {
        let mut theirs = all.clone();
        theirs.retain(|&id| state.object(id).is_some_and(|o| o.owner == owner));
        if !theirs.is_empty() {
            let who = (owner, about.clone());
            ids.extend(choose(state, theirs, &select, who, ZoneMask::HAND)?);
        }
    }
    Ok(ids)
}

pub(crate) fn exec_exile(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let ids = choose_exile(state, step, select)?;
    exile_these(state, step, ids)
}

pub(crate) fn exec_bounce(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let ids = choose_bounce(state, step, select)?;
    let opts = MoveRawOptions::default();
    move_all(state, step, &ids, What::Moved, Zone::Hand, &opts)
}

fn choose_bounce(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<Vec<ObjectId>, Stop> {
    let all = resolve_selector_objects(state, &step.subject);
    let select = how_many(step, select);
    let who = (resolve_step_actor(state, step), About::Put(Zone::Hand));
    choose(state, all, &select, who, ZoneMask::BATTLEFIELD)
}

pub(crate) fn exec_move(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let ids = choose_move(state, step, select)?;
    move_these(state, step, ids)
}

fn choose_move(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<Vec<ObjectId>, Stop> {
    let EffectOp::Move {
        from,
        to,
        topmost_only,
        condition,
        ..
    } = &step.op
    else {
        return Ok(Vec::new());
    };
    if let Some(cond) = condition.as_deref()
        && !with_vm_eval(state, |ctx, _| evaluate_condition(state, cond, ctx))
    {
        return Ok(Vec::new());
    }
    let actor = resolve_step_actor(state, step);
    let mut all = resolve_selector_objects(state, &step.subject);
    if let Some(from) = from {
        all.retain(|&id| state.object(id).is_some_and(|o| o.zone == *from));
    }
    if *topmost_only {
        all.truncate(1);
    }
    let mut select = select.clone();
    if select.choice_count.is_none() {
        select.choice_count = step.amount.clone();
    }
    let zones = from.map_or(ZoneMask::ALL, ZoneMask::from_zone);
    let who = (actor, About::Put(to.unwrap_or(Zone::Battlefield)));
    choose(state, all, &select, who, zones)
}

/// They're sacrificed at once, except what an effect protects from it.
pub(crate) fn sacrifice_these(
    state: &mut GameState,
    step: &EffectStep,
    mut ids: Vec<ObjectId>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = vm_controller(state);
    ids.retain(|&id| {
        let by_opponent = state.object(id).is_some_and(|o| o.controller != ctrl);
        can_be_sacrificed(state, id, by_opponent)
    });
    sacrifice(state, step, &ids)
}

fn choose_sacrifice(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<Vec<ObjectId>, Stop> {
    let ctrl = vm_controller(state);
    let players = resolve_target_players(state, step);
    let chooser = players.first().copied().unwrap_or(ctrl);
    let forced_by_opp = chooser != ctrl;

    let mut raw_cands = resolve_selector_objects(state, &step.subject);
    let select = how_many(step, select);
    match &step.subject {
        Selector::All { filter } => {
            // CR 701.21a: players sacrifice only what they control. Where the text says whose
            // ("that creature's controller sacrifices it"), the filter has it.
            if filter.controller.is_none() {
                raw_cands.retain(|&id| state.object(id).is_some_and(|o| o.controller == chooser));
            }
        }
        // It's gone already, or was never there.
        Selector::Binding { .. }
        | Selector::SelfObj
        | Selector::EventObject
        | Selector::Target { .. }
        | Selector::AttachedTo => {}
        _ if raw_cands.is_empty() => {
            raw_cands = state
                .player(chooser)
                .map(|p| p.battlefield.clone())
                .unwrap_or_default();
        }
        _ => {}
    }
    raw_cands.retain(|&id| can_be_sacrificed(state, id, forced_by_opp));

    let who = (chooser, About::Sacrifice);
    choose(state, raw_cands, &select, who, ZoneMask::BATTLEFIELD)
}

pub(crate) fn exec_sacrifice(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let ids = choose_sacrifice(state, step, select)?;
    sacrifice(state, step, &ids)
}

/// In turn order from whoever's turn it is, as they choose (CR 101.4).
fn in_turn_order(state: &GameState, mut players: Vec<PlayerId>) -> Vec<PlayerId> {
    let order = apnap_player_order(state);
    players.sort_by_key(|p| order.iter().position(|o| o == p));
    players
}

/// What everyone discards. They all choose before any of it goes.
fn choose_discard(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<Vec<ObjectId>, Stop> {
    let ctrl = vm_controller(state);
    let amount = resolve_step_amount(state, step, 1).max(0);
    let mut select = select.clone();
    if select.choice_count.is_none() {
        if amount == 0 {
            return Ok(Vec::new());
        }
        select.choice_count = Some(Box::new(magic_ir::Amount::Const { n: amount }));
    }
    let mut all = Vec::new();
    let players = resolve_target_players(state, step);
    for player in in_turn_order(state, players) {
        let board = state.evaluate_board();
        let immune = board.player(player);
        if player != ctrl && immune.is_some_and(|p| p.immune_to_opp_forced_discard) {
            continue;
        }
        let hand = state.player(player).map(|p| p.hand.clone());
        let hand = hand.unwrap_or_default();
        let picked = if hand.is_empty() {
            Vec::new()
        } else {
            let who = (player, About::Discard);
            choose(state, hand, &select, who, ZoneMask::HAND)?
        };
        if picked.is_empty() {
            did::note_number(state, What::DiscardedNothing, player, 0);
        }
        all.extend(picked);
    }
    Ok(all)
}

pub(crate) fn exec_discard(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let ids = choose_discard(state, step, select)?;
    discard(state, step, &ids)
}

pub(crate) fn exec_discard_hand(
    state: &mut GameState,
    step: &EffectStep,
    draw_that_many: bool,
    draw_after: Option<&magic_ir::Amount>,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    discard_hands(state, step, players, draw_that_many, draw_after)
}

/// Everyone's hand goes at once. Then they draw, one after the other.
fn discard_hands(
    state: &mut GameState,
    step: &EffectStep,
    players: Vec<PlayerId>,
    draw_that_many: bool,
    draw_after: Option<&magic_ir::Amount>,
) -> Result<StepExecOutcome, Stop> {
    let mut hands = Vec::new();
    for player in in_turn_order(state, players) {
        let hand = state.player(player).map(|p| p.hand.clone());
        hands.push((player, hand.unwrap_or_default()));
    }
    let all: Vec<ObjectId> = hands.iter().flat_map(|(_, hand)| hand).copied().collect();
    discard(state, step, &all)?;
    for (player, hand) in hands {
        if !hand.is_empty() {
            did::note_number(state, What::DiscardedHand, player, 0);
        }
        let n = match draw_after {
            _ if draw_that_many => hand.len() as u32,
            Some(n) => with_vm_eval(state, |ctx, _| evaluate_amount(state, n, ctx)).max(0) as u32,
            None => 0,
        };
        if n > 0 {
            super::library_hand::draw(state, player, n, false, None)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_reveal_and_discard(
    state: &mut GameState,
    step: &EffectStep,
    spec: Option<&CoerciveDiscardSpec>,
    partial_reveal: Option<&PartialRevealSpec>,
    coercive_count: Option<&magic_ir::Amount>,
    include_graveyard: bool,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    let Some(target_pid) = players.first().copied() else {
        return Ok(StepExecOutcome::Done);
    };
    let mut hand = state
        .player(target_pid)
        .map(|p| p.hand.clone())
        .unwrap_or_default();
    if include_graveyard && let Some(p) = state.player(target_pid) {
        hand.extend(p.graveyard.iter().copied());
    }
    if hand.is_empty() {
        return Ok(StepExecOutcome::Done);
    }

    // Reveal hand (or partial subset).
    let shown: Vec<ObjectId> = match partial_reveal {
        Some(PartialRevealSpec::RandomOne) => {
            let idx = state.rng_mut().next_index(hand.len());
            vec![hand[idx]]
        }
        Some(PartialRevealSpec::Count { amount }) => {
            let n = with_vm_eval(state, |ctx, _| {
                evaluate_amount(state, amount, ctx).max(0) as usize
            });
            hand.iter().copied().take(n).collect()
        }
        None => hand.clone(),
    };
    for &id in &shown {
        zones::reveal_to_all(state, id);
    }
    note_revealed(state, &shown);

    let Some(cs) = spec else {
        return Ok(StepExecOutcome::Done);
    };
    let chooser = with_vm_eval(state, |ctx, _| {
        crate::eval::resolve_player_ref(state, &cs.chooser, ctx).unwrap_or(ctx.controller)
    });
    let matching: Vec<ObjectId> = if let Some(f) = cs.filter.as_deref() {
        with_vm_eval(state, |ctx, _| {
            hand.iter()
                .copied()
                .filter(|&id| matches_object_filter(state, id, f, ctx))
                .collect()
        })
    } else {
        hand
    };
    if matching.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let count = coercive_count
        .map(|a| with_vm_eval(state, |ctx, _| evaluate_amount(state, a, ctx).max(0) as u16))
        .unwrap_or(1);
    let least = if cs.optional_choice { 0 } else { count.into() };
    let to = cs.destination;
    let about = if to == Zone::Exile {
        About::Put(to)
    } else {
        About::Discard
    };
    let picked = ask::which(state, chooser, about, matching, least..=count.into())?;
    if to == Zone::Exile {
        let opts = MoveRawOptions::default();
        return move_all(state, step, &picked, What::Exiled, to, &opts);
    }
    discard(state, step, &picked)
}

pub(crate) fn exec_mill(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    let n = resolve_step_amount(state, step, 1).max(0) as usize;
    let mut ids = Vec::new();
    for player in resolve_target_players(state, step) {
        ids.extend(super::library_hand::top_cards(state, player, n));
    }
    let opts = MoveRawOptions::default();
    move_all(state, step, &ids, What::Milled, Zone::Graveyard, &opts)
}

pub(crate) fn exec_phase_out(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let all = resolve_selector_objects(state, &step.subject);
    let who = (resolve_step_actor(state, step), About::PhaseOut);
    let ids = choose(state, all, select, who, ZoneMask::BATTLEFIELD)?;
    let mut acted = Vec::new();
    for id in ids {
        if zones::phase_out_permanent(state, id) {
            acted.push((id, None));
        }
    }
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

fn apply_resolved_create_token(
    state: &mut GameState,
    bind_as: Option<&str>,
    out: &ReplacementOutcome,
) -> Result<Vec<ObjectId>, Stop> {
    if out.mods.skipped {
        return Ok(Vec::new());
    }
    let crate::state::ReplaceableEventKind::CreateToken {
        controller,
        spec,
        count,
        source,
    } = &out.event
    else {
        return Ok(Vec::new());
    };
    let opts = out.mods.token_opts.clone().unwrap_or_default();
    let mut created_ids = Vec::new();

    if !out.mods.replace_tokens.is_empty() {
        for (rep_spec, rep_cnt) in &out.mods.replace_tokens {
            let arc_spec = Arc::new(rep_spec.clone());
            for _ in 0..*rep_cnt {
                let tid = zones::create_token_arc_raw(
                    state,
                    *controller,
                    Arc::clone(&arc_spec),
                    opts.clone(),
                )?;
                created_ids.push(tid);
            }
        }
    } else if let Some(base_spec) = spec.as_deref() {
        let arc_spec = Arc::new(base_spec.clone());
        for _ in 0..*count {
            let tid = zones::create_token_arc_raw(
                state,
                *controller,
                Arc::clone(&arc_spec),
                opts.clone(),
            )?;
            created_ids.push(tid);
        }
    }

    for (extra_spec, extra_cnt) in &out.mods.extra_tokens {
        let arc_spec = Arc::new(extra_spec.clone());
        for _ in 0..*extra_cnt {
            let tid = zones::create_token_arc_raw(
                state,
                *controller,
                Arc::clone(&arc_spec),
                opts.clone(),
            )?;
            created_ids.push(tid);
        }
    }

    let created_ids = tokens_enter(state, *controller, created_ids)?;
    if opts.attacking && state.combat().active {
        let def = state
            .players()
            .iter()
            .find(|p| !p.lost && p.id != *controller)
            .map(|p| p.id);
        if let Some(did) = def {
            for &tid in &created_ids {
                state
                    .combat_mut()
                    .attackers
                    .push(crate::state::AttackerEntry {
                        attacker: tid,
                        target: AttackTarget::Player { id: did },
                    });
            }
            state.mark_dirty(DirtyMask::COMBAT);
        }
    }

    let _ = source;
    let acted: Vec<_> = created_ids.iter().map(|&id| (id, None)).collect();
    record_step_bindings(state, bind_as, &acted);
    Ok(created_ids)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_create_token(
    state: &mut GameState,
    step: &EffectStep,
    token: Option<&TokenSpec>,
    dynamic_pt: Option<&(Box<magic_ir::Amount>, Box<magic_ir::Amount>)>,
    tapped_and_attacking: bool,
    per_opponent_tapped_attacking: Option<PerOpponentAttackMode>,
    multiply_by_opponents_did_this_way: bool,
    _benthic_anomaly_clone: bool,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let mut count = resolve_step_amount(state, step, 1).max(0) as u32;
    if multiply_by_opponents_did_this_way {
        let did = with_vm_eval(state, |ctx, _| {
            ctx.done
                .this_way(CountedThisWayKind::OpponentsDidThisWay, ctx.controller)
        });
        count = count.saturating_mul(did.unwrap_or(0).max(0) as u32);
    }
    let mut eff_spec = token.cloned();
    if let (Some(spec), Some((p_amt, t_amt))) = (eff_spec.as_mut(), dynamic_pt) {
        let (p, t) = with_vm_eval(state, |ctx, _| {
            (
                evaluate_amount(state, p_amt, ctx),
                evaluate_amount(state, t_amt, ctx),
            )
        });
        spec.power = p;
        spec.toughness = t;
    }

    let eff_count = if let Some(mode) = per_opponent_tapped_attacking {
        let opp_count = state
            .players()
            .iter()
            .filter(|p| !p.lost && p.id != ctrl)
            .count() as u32;
        match mode {
            PerOpponentAttackMode::All => opp_count,
            PerOpponentAttackMode::Other => opp_count.saturating_sub(1),
        }
    } else {
        count
    };
    if eff_count == 0 {
        return Ok(StepExecOutcome::Done);
    }
    let tapped = tapped_and_attacking || per_opponent_tapped_attacking.is_some();
    let opts = CreateTokenOptions {
        tapped,
        attacking: tapped,
        created_by_source: src,
        owner: Some(ctrl),
    };
    let bind_as = step.bind_as.as_deref();
    create_tokens(state, ctrl, eff_spec, eff_count, opts, bind_as)?;
    Ok(StepExecOutcome::Done)
}

pub(crate) fn create_tokens(
    state: &mut GameState,
    player: PlayerId,
    token: Option<TokenSpec>,
    count: u32,
    opts: CreateTokenOptions,
    bind_as: Option<&str>,
) -> Result<Vec<ObjectId>, Stop> {
    let source = opts.created_by_source;
    let out = replace::resolve_create_token(state, player, token, count, source, opts)?;
    let out = ask::decided(state, out)?;
    apply_resolved_create_token(state, bind_as, &out)
}

/// These tokens have been made, all at once. Each enters like anything else: tapped, with counters, or
/// not at all, if something says so. Gives those that did.
pub(crate) fn tokens_enter(
    state: &mut GameState,
    player: PlayerId,
    made: Vec<ObjectId>,
) -> Result<Vec<ObjectId>, Stop> {
    let mut entered = Vec::new();
    for &token in &made {
        let how = replace::resolve_token_entering(state, token, player, &made)?;
        let how = ask::decided(state, how)?;
        if let Some(counters) = as_it_enters(state, token, &how) {
            for (counter, n) in counters {
                super::counters_mods::add_counters(state, token, counter, n, player)?;
            }
            entered.push(token);
        }
    }
    tokens_entered(state, player, &entered);
    Ok(entered)
}

/// The counters it enters with, or nothing if it isn't created after all.
pub(crate) fn as_it_enters(
    state: &mut GameState,
    token: ObjectId,
    how: &ReplacementOutcome,
) -> Option<Vec<(magic_ir::CounterId, u32)>> {
    let crate::state::ReplaceableEventKind::ZoneChange { to, controller, .. } = how.event else {
        return None;
    };
    let mods = &how.mods;
    let host = state.object(token)?.controller;
    if mods.skipped || mods.execute_instead.is_some() || to != Zone::Battlefield {
        if let Some(p) = state.player_mut(host) {
            p.battlefield.retain(|&id| id != token);
        }
        let _ = state.remove_object(token);
        state.mark_dirty(DirtyMask::TOPOLOGY);
        return None;
    }
    if host != controller {
        if let Some(p) = state.player_mut(host) {
            p.battlefield.retain(|&id| id != token);
        }
        if let Some(p) = state.player_mut(controller) {
            p.battlefield.push(token);
        }
        if let Some(rare) = state.rare_or_default(token) {
            rare.default_controller = Some(controller);
        }
    }
    let o = state.object_mut(token)?;
    o.controller = controller;
    if let Some(tapped) = mods.enter_tapped {
        o.flags.set(ObjectFlags::TAPPED, tapped);
    }
    if mods.enters_prepared {
        o.flags.insert(ObjectFlags::PREPARED);
    }
    if mods.becomes_day_if_neither && state.day_night().is_none() {
        state.set_day_night(Some(false));
    }
    state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::TAPPED | DirtyMask::DESIGNATIONS);
    let mut counters = zones::compute_intrinsic_etb_counters(state, token).to_vec();
    counters.extend(mods.extra_counters.iter().copied());
    Some(counters)
}

fn resolve_copy_lki(state: &GameState, target: ObjectId) -> Option<Arc<LkiSnapshot>> {
    if let Some(vm) = state.resolution_vms().last() {
        if let Some(ref lki) = vm.source_lki
            && lki.object_id == target
        {
            return Some(Arc::clone(lki));
        }
        if let Some(ref lki) = vm.event_lki
            && (lki.object_id == target || vm.event_object == Some(target))
        {
            return Some(Arc::clone(lki));
        }
    }
    if let Some(frame) = state.resolution_frames().last()
        && let Some(lki) = frame.bindings.iter().rev().find_map(|b| {
            b.objects
                .iter()
                .position(|&id| id == target)
                .and_then(|i| b.lki.get(i))
                .cloned()
        })
    {
        return Some(lki);
    }
    state.lki(target).cloned().map(Arc::new)
}

fn halve_copy_pt(v: i32, round: RoundMode) -> i32 {
    match round {
        RoundMode::Up => (v + 1).div_euclid(2),
        RoundMode::Down => v.div_euclid(2),
    }
}

fn compose_copy_modifications(
    mut base: CopyModificationSpec,
    next: CopyModificationSpec,
) -> CopyModificationSpec {
    let (name, override_name) = if let Some(ov) = next.override_name {
        (next.name.or(base.name), Some(ov))
    } else if next.name.is_some() && !next.keep_self_name {
        (next.name, None)
    } else {
        (base.name, base.override_name)
    };

    let (set_types, add_types) = if next.set_types.is_some() {
        (next.set_types, next.add_types)
    } else {
        (base.set_types, base.add_types | next.add_types)
    };

    let add_supertypes = (base.add_supertypes & !next.remove_supertypes) | next.add_supertypes;
    let remove_supertypes =
        (base.remove_supertypes & !next.add_supertypes) | next.remove_supertypes;

    let (set_subtypes, add_subtypes) = if next.set_subtypes.is_some() {
        (next.set_subtypes, next.add_subtypes)
    } else {
        let mut merged = base.add_subtypes;
        for st in next.add_subtypes {
            if !merged.contains(&st) {
                merged.push(st);
            }
        }
        (base.set_subtypes, merged)
    };

    let (set_colors, add_colors) = if next.set_colors.is_some() {
        (next.set_colors, next.add_colors)
    } else {
        (base.set_colors, base.add_colors | next.add_colors)
    };

    let mut add_keywords = base.add_keywords;
    for kw in next.add_keywords {
        if !add_keywords.contains(&kw) {
            add_keywords.push(kw);
        }
    }

    if let Some(base_round) = base.halve_pt
        && (next.power.is_some() || next.toughness.is_some() || next.halve_pt.is_some())
    {
        base.power = base.power.map(|p| halve_copy_pt(p, base_round));
        base.toughness = base.toughness.map(|t| halve_copy_pt(t, base_round));
    }
    let power = next.power.or(base.power);
    let toughness = next.toughness.or(base.toughness);
    let halve_pt = if next.halve_pt.is_some() {
        next.halve_pt
    } else if next.power.is_none() && next.toughness.is_none() {
        base.halve_pt
    } else {
        None
    };

    let mut added_ability_texts = base.added_ability_texts;
    added_ability_texts.extend(next.added_ability_texts);

    CopyModificationSpec {
        name,
        keep_self_name: next.keep_self_name,
        override_name,
        power,
        toughness,
        set_colors,
        add_colors,
        add_types,
        set_types,
        add_subtypes,
        set_subtypes,
        add_supertypes,
        remove_supertypes,
        add_keywords,
        no_mana_cost: base.no_mana_cost || next.no_mana_cost,
        added_ability_texts,
        halve_pt,
        keep_this_ability: base.keep_this_ability || next.keep_this_ability,
        additional_counters: next.additional_counters,
        conditional_counters: next.conditional_counters,
        conditional_type_counters: next.conditional_type_counters,
    }
}

/// Creates copies of these. A copy of an Aura asks what it enchants (CR 303.4f).
pub(crate) fn exec_copy_permanent(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let EffectOp::CopyPermanent {
        not_legendary,
        tapped,
        tapped_and_attacking,
        copy_mod,
        except_pt,
        per_opponent_tapped_attacking,
        ..
    } = &step.op
    else {
        return Ok(StepExecOutcome::Done);
    };
    let ctrl = resolve_step_actor(state, step);
    let all = resolve_selector_objects(state, &step.subject);
    let who = (ctrl, About::Copy);
    let ids = choose(state, all, select, who, ZoneMask::BATTLEFIELD)?;
    let each = if per_opponent_tapped_attacking.is_some() {
        let players = state.players().iter();
        players.filter(|p| !p.lost && p.id != ctrl).count()
    } else {
        resolve_step_amount(state, step, 1).max(0) as usize
    };
    let to_copy = ids.iter().flat_map(|&id| std::iter::repeat_n(id, each));
    let mut made = Vec::new();
    let mut changes = copy_mod.as_deref().cloned();
    if *not_legendary {
        let m = changes.get_or_insert_with(CopyModificationSpec::default);
        m.remove_supertypes |= magic_ir::SupertypeMask::LEGENDARY;
    }
    if let Some((power, toughness)) = *except_pt {
        let m = changes.get_or_insert_with(CopyModificationSpec::default);
        m.power = Some(power);
        m.toughness = Some(toughness);
    }
    let tapped = *tapped || *tapped_and_attacking;
    for target in to_copy {
        let there = state.object(target).map(|o| o.zone);
        let changes = changes.clone();
        let token = match resolve_copy_lki(state, target) {
            Some(lki) if there != Some(Zone::Battlefield) => {
                zones::create_token_copy_from_lki_raw(state, ctrl, &lki, changes, tapped)?
            }
            _ if there.is_some() => {
                zones::create_token_copy_raw(state, ctrl, target, changes, tapped)?
            }
            _ => {
                let what = format!("source {target:?} does not exist");
                return Err(EngineError::IllegalAction(what).into());
            }
        };
        if replace::is_aura(state, token) {
            let on = replace::can_go_on(state, token, None);
            let on = ask::one_of(state, ctrl, About::Enchant(token), on)?;
            let Some(host) = on else {
                // CR 303.4g: then it isn't created.
                if let Some(p) = state.player_mut(ctrl) {
                    p.battlefield.retain(|&id| id != token);
                }
                let _ = state.remove_object(token);
                state.mark_dirty(DirtyMask::TOPOLOGY);
                continue;
            };
            crate::stack::attach_as_it_enters(state, token, Some(host));
        }
        if *tapped_and_attacking {
            attacks_too(state, token, ctrl);
        }
        made.push(token);
    }
    let made = tokens_enter(state, ctrl, made)?;
    let made: Vec<_> = made.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &made);
    Ok(StepExecOutcome::Done)
}

fn copiable_from_live_object(
    state: &GameState,
    donor: ObjectId,
    donor_obj: &GameObject,
    copy_mod: Option<&CopyModificationSpec>,
) -> (Arc<CopiableState>, Option<Arc<TokenSpec>>) {
    let donor_rare = state.rare(donor).cloned();
    let copiable = if let Some(existing) = donor_rare.as_ref().and_then(|r| r.copiable.as_deref()) {
        let composed_mods = match (existing.modifications.clone(), copy_mod.cloned()) {
            (Some(base), Some(next)) => Some(compose_copy_modifications(base, next)),
            (Some(base), None) => Some(base),
            (None, Some(next)) => Some(next),
            (None, None) => None,
        };
        Arc::new(CopiableState {
            modifications: composed_mods,
            ..existing.clone()
        })
    } else {
        Arc::new(CopiableState {
            card_def: donor_obj.card_def,
            face_index: Some(donor_obj.active_face_index()),
            fused: donor_rare.as_ref().is_some_and(|r| r.fused),
            is_single_face_copy: donor_obj.flags.contains(ObjectFlags::TRANSFORMED)
                || donor_rare.as_ref().is_some_and(|r| r.is_single_face_copy),
            prototyped: donor_obj.flags.contains(ObjectFlags::PROTOTYPED),
            merged_components: donor_rare
                .as_ref()
                .map(|r| r.merged_components.iter().map(|m| m.card_def).collect())
                .unwrap_or_default(),
            except: None,
            modifications: copy_mod.cloned(),
        })
    };
    let ts = (copiable.card_def == TOKEN_CARD_DEF_ID)
        .then(|| {
            donor_rare
                .as_ref()
                .and_then(|r| r.token_spec.as_ref().map(Arc::clone))
        })
        .flatten();
    (copiable, ts)
}

pub(crate) fn exec_become_copy(
    state: &mut GameState,
    step: &EffectStep,
    copy_source: &Selector,
    duration: Option<Duration>,
    copy_mod: Option<&CopyModificationSpec>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let subjects = resolve_selector_objects(state, &step.subject);
    let Some(donor) = resolve_selector_objects(state, copy_source)
        .into_iter()
        .next()
    else {
        return Ok(StepExecOutcome::Done);
    };
    let (copiable, donor_token_spec) = if let Some(donor_obj) = state
        .object(donor)
        .filter(|o| o.zone == Zone::Battlefield)
        .cloned()
    {
        copiable_from_live_object(state, donor, &donor_obj, copy_mod)
    } else if let Some(lki) = resolve_copy_lki(state, donor) {
        let copiable = Arc::new(CopiableState {
            card_def: lki.card_def,
            face_index: Some(lki.active_face_index),
            fused: false,
            is_single_face_copy: false,
            prototyped: false,
            merged_components: SmallVec::new(),
            except: None,
            modifications: copy_mod.cloned(),
        });
        let ts = (lki.card_def == TOKEN_CARD_DEF_ID).then(|| {
            let (power, toughness) = lki.pt.map_or((0, 0), |p| (p.power, p.toughness));
            Arc::new(TokenSpec {
                name: lki.name.clone(),
                power,
                toughness,
                colors: lki.colors,
                types: lki.types,
                supertypes: lki.supertypes,
                subtypes: lki.subtypes.iter().copied().collect(),
                type_line: String::new(),
                keywords: lki.keywords.iter().copied().collect(),
                tapped: false,
                quoted_abilities: Vec::new(),
                legendary: lki.supertypes.contains(magic_ir::SupertypeMask::LEGENDARY),
            })
        });
        (copiable, ts)
    } else if let Some(donor_obj) = state.object(donor).cloned() {
        copiable_from_live_object(state, donor, &donor_obj, copy_mod)
    } else {
        return Ok(StepExecOutcome::Done);
    };

    let timed_dur = duration.filter(|&d| d != Duration::Permanent);
    let mut acted = Vec::new();
    for id in subjects {
        if state.object(id).is_none() {
            continue;
        }
        if let Some(dur) = timed_dur {
            let prev_copiable = state.rare(id).and_then(|r| r.copiable.clone());
            let prev_token_spec = state.rare(id).and_then(|r| r.token_spec.clone());
            let (expires_turn, expires_on_player) =
                crate::state::compute_timed_expiry(state, dur, ctrl);
            rare_turn_state_mut(state)
                .timed_copiable_backups
                .push(TimedCopiableBackup {
                    object: id,
                    source: src,
                    prev_copiable,
                    prev_token_spec,
                    duration: dur,
                    expires_turn,
                    expires_on_player,
                });
        }
        if let Some(rare) = state.rare_or_default(id) {
            rare.copiable = Some(Arc::clone(&copiable));
            if let Some(ts) = donor_token_spec.as_ref() {
                rare.token_spec = Some(Arc::clone(ts));
            } else if copiable.card_def != TOKEN_CARD_DEF_ID {
                rare.token_spec = None;
            }
        }
        state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::CONTINUOUS_EFFECTS);
        acted.push((id, None));
    }
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_create_emblem(
    state: &mut GameState,
    step: &EffectStep,
    abilities: &[String],
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let ts = state.allocate_timestamp();
    let spec = TokenSpec {
        name: "Emblem".into(),
        power: 0,
        toughness: 0,
        colors: magic_ir::ColorMask::empty(),
        types: CardTypeMask::EMBLEM,
        supertypes: magic_ir::SupertypeMask::empty(),
        subtypes: SmallVec::new(),
        type_line: "Emblem".into(),
        keywords: SmallVec::new(),
        tapped: false,
        quoted_abilities: abilities.to_vec(),
        legendary: false,
    };
    let rare = RareObjectState {
        token_spec: Some(Arc::new(spec)),
        ..Default::default()
    };
    let card = state.db().emblem(abilities);
    let obj = GameObject::new(
        card.unwrap_or(TOKEN_CARD_DEF_ID),
        ctrl,
        Zone::Command,
        ts,
        ObjectFlags::IS_EMBLEM,
    );
    let oid = state.insert_object(obj, card.is_none().then(|| Arc::new(rare)));
    if let Some(p) = state.player_mut(ctrl) {
        p.command.push(oid);
    }
    state.mark_dirty(DirtyMask::TOPOLOGY);
    append_step_binding(state, step.bind_as.as_deref(), oid, None);
    Ok(StepExecOutcome::Done)
}

/// "Each player sacrifices a creature": they all choose, and then it all goes at once (CR 101.4).
/// Nothing if the step isn't like that.
pub(crate) fn each_at_once(
    state: &mut GameState,
    players: &[PlayerId],
    step: &EffectStep,
) -> Result<Option<StepExecOutcome>, Stop> {
    let plain = step.optional.is_none()
        && step.gate.is_none()
        && step.reflexive_trigger.is_none()
        && !step.do_this_once_per_turn;
    let moves = matches!(
        step.op,
        EffectOp::Sacrifice { .. }
            | EffectOp::Discard { .. }
            | EffectOp::Exile { .. }
            | EffectOp::Bounce { .. }
            | EffectOp::Move { .. }
    );
    if let (
        true,
        EffectOp::DiscardHand {
            draw_that_many,
            draw_after,
        },
    ) = (plain, &step.op)
        // Another amount would be about one of them.
        && matches!(draw_after.as_deref(), None | Some(magic_ir::Amount::Const { .. }))
    {
        let (players, after) = (players.to_vec(), draw_after.as_deref());
        return discard_hands(state, step, players, *draw_that_many, after).map(Some);
    }
    if !plain || !moves {
        return Ok(None);
    }
    let mut ids = Vec::new();
    for &player in players {
        set_loop_player(state, Some(player));
        ids.extend(match &step.op {
            EffectOp::Sacrifice { select } => choose_sacrifice(state, step, select)?,
            EffectOp::Discard { select } => choose_discard(state, step, select)?,
            EffectOp::Exile { select, .. } => choose_exile(state, step, select)?,
            EffectOp::Bounce { select } => choose_bounce(state, step, select)?,
            EffectOp::Move { select, .. } => choose_move(state, step, select)?,
            _ => Vec::new(),
        });
    }
    set_loop_player(state, None);
    let done = match &step.op {
        EffectOp::Sacrifice { .. } => sacrifice(state, step, &ids)?,
        EffectOp::Discard { .. } => discard(state, step, &ids)?,
        EffectOp::Exile { .. } => exile_these(state, step, ids)?,
        EffectOp::Bounce { .. } => {
            let opts = MoveRawOptions::default();
            move_all(state, step, &ids, What::Moved, Zone::Hand, &opts)?
        }
        _ => move_these(state, step, ids)?,
    };
    did::note_nothing(state, &step.op);
    Ok(Some(done))
}

fn set_loop_player(state: &mut GameState, player: Option<PlayerId>) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.each_loop_player = player;
    }
}
