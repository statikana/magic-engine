use std::borrow::Cow;
use std::sync::Arc;

use magic_ir::{
    CardTypeMask, CoerciveDiscardSpec, CopyModificationSpec, CountedThisWayKind, Duration,
    EffectOp, EffectStep, LibraryPosition, PartialRevealSpec, PerOpponentAttackMode, SelectionMod,
    Selector, TokenSpec, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::action::{AttackTarget, TargetRef};
use crate::ask::{self, About, Stop};
use crate::combat;
use crate::did::{self, What};
use crate::eval::{evaluate_amount, evaluate_condition};
use crate::events::{AtomicEventKind, emit_event, tokens_entered};
use crate::filter::matches_object_filter;
use crate::id::{ObjectId, PlayerId};
use crate::keywords::has_indestructible;
use crate::replace::{self, ReplacementOutcome};
use crate::state::{
    DirtyMask, EngineError, GameObject, GameState, LkiSnapshot, ObjectFlags,
    PlayableFromExileState, RareObjectState, TOKEN_CARD_DEF_ID, TimedCopiableBackup,
    UntilSourceLeavesReturn,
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

pub(crate) fn can_be_sacrificed(state: &GameState, id: ObjectId, forced_by_opponent: bool) -> bool {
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
            if matches!(op, EffectOp::Airbend) {
                cast_for_two(state, id);
            }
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
        o.flags.insert(ObjectFlags::EXILED_IF_IT_LEAVES);
    }
    if let Some((counter, n)) = *with_counters
        && raw.to_zone != Zone::Battlefield
    {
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
}

/// Whom "for each opponent, a token that's tapped and attacking that player" is about.
fn attacked_each(
    state: &mut GameState,
    player: PlayerId,
    mode: PerOpponentAttackMode,
) -> Result<Vec<PlayerId>, Stop> {
    let defending = state.resolution_vms().last();
    let defending = defending.and_then(|vm| vm.defending_player);
    let but = defending.filter(|_| mode != PerOpponentAttackMode::All);
    let players = state.players().iter();
    let others = players.filter(|p| !p.lost && p.id != player && Some(p.id) != but);
    let others: Vec<PlayerId> = others.map(|p| p.id).collect();
    match mode {
        PerOpponentAttackMode::OthersYouLike => {
            let all = others.len();
            ask::players(state, player, About::AttackToo, others, 0..=all)
        }
        PerOpponentAttackMode::All | PerOpponentAttackMode::Other => Ok(others),
    }
}

/// These enter attacking these players in turn, or a planeswalker of theirs (CR 508.4).
fn attack_each(
    state: &mut GameState,
    player: PlayerId,
    tokens: &[ObjectId],
    attacked: &[PlayerId],
) -> Result<(), Stop> {
    if !state.combat().active || attacked.is_empty() {
        return Ok(());
    }
    for (&attacker, &who) in tokens.iter().zip(attacked.iter().cycle()) {
        let board = state.evaluate_board();
        let theirs = state.player(who).map_or(&[][..], |p| &p.battlefield);
        let walks = |id: &&ObjectId| {
            let e = board.get(**id);
            e.is_some_and(|e| e.types.contains(CardTypeMask::PLANESWALKER))
        };
        let mut could = vec![TargetRef::Player { id: who }];
        could.extend(
            theirs
                .iter()
                .filter(walks)
                .map(|&id| TargetRef::Object { id }),
        );
        let target = match ask::one_of(state, player, About::Attacked(attacker), could)? {
            Some(TargetRef::Object { id }) => AttackTarget::Planeswalker { id },
            _ => AttackTarget::Player { id: who },
        };
        let attackers = &mut state.combat_mut().attackers;
        attackers.push(crate::state::AttackerEntry { attacker, target });
        state.mark_dirty(DirtyMask::COMBAT);
    }
    Ok(())
}

/// They enter attacking. Their controller chooses whom (CR 508.4), unless that comes with the price:
/// what's put onto the battlefield with ninjutsu attacks what the returned creature did (702.49c).
pub(super) fn attack_too(
    state: &mut GameState,
    player: PlayerId,
    attackers: &[ObjectId],
) -> Result<(), Stop> {
    for &attacker in attackers {
        let combat = state.combat();
        let there = combat::on_the_table(state, attacker);
        if !combat.active || !there || combat.attackers.iter().any(|a| a.attacker == attacker) {
            continue;
        }
        let paid = state
            .resolution_vms()
            .last()
            .map_or(&[][..], |vm| &vm.paid_with);
        let same = combat.no_longer_attacking.iter().rev().find(|gone| {
            let mut paid = paid.iter();
            paid.any(|p| p.object_id == gone.attacker)
        });
        let same = same.map(|gone| gone.target);
        let could = combat::could_be_attacked(state, player);
        let target = match same.filter(|t| could.contains(t)) {
            Some(target) => target,
            None => {
                let could = could.into_iter().filter_map(combat::attack_target_to_ref);
                let which = ask::one_of(state, player, About::Attacked(attacker), could.collect())?;
                let all = combat::could_be_attacked(state, player);
                let mut all = all.into_iter();
                let picked = |t: &AttackTarget| combat::attack_target_to_ref(*t) == which;
                let Some(target) = all.find(picked) else {
                    return Ok(());
                };
                target
            }
        };
        let attackers = &mut state.combat_mut().attackers;
        attackers.push(crate::state::AttackerEntry { attacker, target });
        state.mark_dirty(DirtyMask::COMBAT);
    }
    Ok(())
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
            if let EffectOp::Move {
                enters_tapped_and_attacking: true,
                ..
            } = step.op
            {
                let player = vm_controller(state);
                attack_too(state, player, &[now])?;
            }
            Ok(Some(now))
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
    if to == Zone::Battlefield {
        super::as_they_enter(state, step)?;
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
        with_counters,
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
        with_counters: with_counters.map(|(c, n)| (c, u32::from(n))),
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
    ids.retain(|&id| !replace::shield_goes(state, id) && !try_regenerate_permanent(state, id));
    for id in &mut ids {
        *id = crate::sba::umbra_armor(state, *id).unwrap_or(*id);
    }
    ids.dedup();
    let opts = MoveRawOptions::default();
    move_all(state, step, &ids, What::Destroyed, Zone::Graveyard, &opts)
}

fn exile_these(
    state: &mut GameState,
    step: &EffectStep,
    ids: Vec<ObjectId>,
) -> Result<StepExecOutcome, Stop> {
    // CR 610.3a and b: what would give it back has left already.
    if let EffectOp::Exile {
        until_source_leaves: true,
        ..
    } = &step.op
    {
        let source = vm_source(state).and_then(|s| state.object(s));
        if source.is_none_or(|s| s.zone != Zone::Battlefield) {
            return Ok(StepExecOutcome::Done);
        }
    }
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

/// CR 701.65a: for as long as it's exiled, its owner may cast it for {2}.
fn cast_for_two(state: &mut GameState, id: ObjectId) {
    let turn = state.turn_number();
    let Some(player) = state.object(id).map(|o| o.owner) else {
        return;
    };
    if let Some(r) = state.rare_or_default(id) {
        let may = PlayableFromExileState {
            player,
            expires_turn: None,
            until: None,
            one_of: None,
            cast_with_mana_cost: Some(magic_ir::ManaCost::parse("{2}")),
            spells_only: true,
            for_life: false,
            after_turn: None,
            any_mana: false,
            exile_after: false,
        };
        r.let_play(may, turn);
    }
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

pub(super) fn choose_sacrifice(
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
        // What was picked for each of them: everyone sacrifices theirs, all at once.
        Selector::Binding { name } if name.ends_with(magic_ir::ALL_PLAYERS) => {
            let can = |id| {
                let whose = state.object(id).map(|o| o.controller);
                whose.is_some_and(|p| can_be_sacrificed(state, id, p != ctrl))
            };
            raw_cands.retain(|&id| can(id));
            return Ok(raw_cands);
        }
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
        | Selector::Giver { .. }
        | Selector::EventObject
        | Selector::Target { .. }
        | Selector::AttachedTo => {
            // CR 701.21a: it may be somebody else's by now.
            if step.actor.is_none() {
                let mine = |id| state.object(id).is_some_and(|o| o.controller == ctrl);
                raw_cands.retain(|&id| mine(id));
            }
        }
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

pub(crate) fn discard_these(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let you = vm_controller(state);
    let mut ids = super::vm::resolve_step_objects(state, step);
    let board = state.evaluate_board();
    ids.retain(|id| {
        let Some(card) = state.object(*id).filter(|c| c.zone == Zone::Hand) else {
            return false;
        };
        let immune = board.player(card.owner);
        card.owner == you || !immune.is_some_and(|p| p.immune_to_opp_forced_discard)
    });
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
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let mut ids = Vec::new();
    for player in resolve_target_players(state, step) {
        let n = crate::instead::how_many(state, magic_ir::EventKind::MillReplacement, player, n)?
            as usize;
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

/// The tokens something makes instead of those that were to be created, or along with them.
fn tokens_besides(
    state: &mut GameState,
    player: PlayerId,
    out: &ReplacementOutcome,
) -> Result<Vec<ObjectId>, Stop> {
    let opts = out.mods.token_opts.clone().unwrap_or_default();
    let mut made = Vec::new();
    for (token, n) in out.mods.replace_tokens.iter().chain(&out.mods.extra_tokens) {
        let token = Arc::new(token.clone());
        for _ in 0..*n {
            let id = zones::create_token_arc_raw(state, player, Arc::clone(&token), opts.clone())?;
            made.push(id);
        }
    }
    Ok(made)
}

fn never_was(state: &mut GameState, controller: PlayerId, token: ObjectId) {
    if let Some(p) = state.player_mut(controller) {
        p.battlefield.retain(|&id| id != token);
    }
    let _ = state.remove_object(token);
    state.mark_dirty(DirtyMask::TOPOLOGY);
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

    if out.mods.replace_tokens.is_empty()
        && let Some(base_spec) = spec.as_deref()
    {
        let arc_spec = Arc::new(base_spec.clone());
        for _ in 0..*count {
            let tid = zones::create_token_arc_raw(
                state,
                *controller,
                Arc::clone(&arc_spec),
                opts.clone(),
            )?;
            if let Some(host) = opts.onto {
                // CR 303.4g: where it can't be, it isn't created.
                if replace::can_go_on(state, tid, Some(&[host])).is_empty() {
                    never_was(state, *controller, tid);
                    continue;
                }
                crate::stack::attach_as_it_enters(state, tid, Some(host));
            }
            created_ids.push(tid);
        }
    }
    created_ids.extend(tokens_besides(state, *controller, out)?);

    let created_ids = tokens_enter(state, *controller, created_ids)?;
    if opts.attacking {
        attack_too(state, *controller, &created_ids)?;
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
    attached_to: Option<&Selector>,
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

    let attacked = match per_opponent_tapped_attacking {
        Some(mode) => Some(attacked_each(state, ctrl, mode)?),
        None => None,
    };
    let eff_count = attacked.as_ref().map_or(count, |a| a.len() as u32);
    if eff_count == 0 {
        return Ok(StepExecOutcome::Done);
    }
    let tapped = tapped_and_attacking || per_opponent_tapped_attacking.is_some();
    let opts = CreateTokenOptions {
        tapped,
        attacking: tapped && attacked.is_none(),
        created_by_source: src,
        owner: Some(ctrl),
        onto: None,
    };
    let bind_as = step.bind_as.as_deref();
    if let Some(on) = attached_to {
        let mut made = Vec::new();
        for host in resolve_selector_targets(state, on) {
            let onto = Some(host);
            let opts = CreateTokenOptions { onto, ..opts };
            let one = create_tokens(state, ctrl, eff_spec.clone(), eff_count, opts, None)?;
            made.extend(one.into_iter().map(|id| (id, None)));
        }
        record_step_bindings(state, bind_as, &made);
        return Ok(StepExecOutcome::Done);
    }
    let made = create_tokens(state, ctrl, eff_spec, eff_count, opts, bind_as)?;
    if let Some(attacked) = attacked {
        attack_each(state, ctrl, &made, &attacked)?;
    }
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
    if mods.skipped || to != Zone::Battlefield {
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
        crate::prepared::prepare(state, token);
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

/// Creates copies of these. A copy of an Aura asks what it enchants (CR 303.4f).
/// What a copy of this is created as, for whatever looks at the tokens being created.
fn as_a_token(
    state: &GameState,
    of: ObjectId,
    changes: Option<&CopyModificationSpec>,
) -> TokenSpec {
    let was = crate::picture::remembered(state, of);
    let was = was.unwrap_or_else(|| Arc::new(crate::picture::nothing(of, PlayerId(0))));
    let mut looks = TokenSpec {
        name: was.name.clone(),
        power: was.pt.map_or(0, |pt| pt.power),
        toughness: was.pt.map_or(0, |pt| pt.toughness),
        colors: was.colors,
        types: was.types,
        supertypes: was.supertypes,
        subtypes: was.subtypes.iter().copied().collect(),
        type_line: String::new(),
        keywords: was.keywords.iter().copied().collect(),
        tapped: false,
        quoted_abilities: Vec::new(),
        legendary: false,
        other_side: None,
    };
    if let Some(m) = changes {
        looks.types = m.set_types.unwrap_or(looks.types) | m.add_types;
        if let Some(only) = &m.set_subtypes {
            looks.subtypes = only.iter().copied().collect();
        }
        looks.subtypes.extend(m.add_subtypes.iter().copied());
        looks.colors = m.set_colors.unwrap_or(looks.colors) | m.add_colors;
        looks.supertypes = (looks.supertypes | m.add_supertypes) - m.remove_supertypes;
    }
    looks.legendary = looks
        .supertypes
        .contains(magic_ir::SupertypeMask::LEGENDARY);
    looks
}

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
    let attacked = match per_opponent_tapped_attacking {
        Some(mode) => Some(attacked_each(state, ctrl, *mode)?),
        None => None,
    };
    let each = match &attacked {
        Some(attacked) => attacked.len(),
        None => resolve_step_amount(state, step, 1).max(0) as usize,
    };
    if each == 0 {
        // "Exile those tokens": none, and not what would have been copied.
        record_step_bindings(state, step.bind_as.as_deref(), &[]);
        return Ok(StepExecOutcome::Declined);
    }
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
    // They're created like any other token, so there may be twice as many.
    let mut to_copy = Vec::new();
    for &id in &ids {
        let source = vm_source(state);
        let opts = CreateTokenOptions {
            tapped,
            attacking: false,
            created_by_source: source,
            owner: Some(ctrl),
            onto: None,
        };
        let looks = as_a_token(state, id, changes.as_ref());
        let out =
            replace::resolve_create_token(state, ctrl, Some(looks), each as u32, source, opts)?;
        let out = ask::decided(state, out)?;
        if let crate::state::ReplaceableEventKind::CreateToken { count, .. } = out.event
            && !out.mods.skipped
        {
            if out.mods.replace_tokens.is_empty() {
                to_copy.extend(std::iter::repeat_n(id, count as usize));
            }
            made.extend(tokens_besides(state, ctrl, &out)?);
        }
    }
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
                never_was(state, ctrl, token);
                continue;
            };
            crate::stack::attach_as_it_enters(state, token, Some(host));
        }
        made.push(token);
    }
    let made = tokens_enter(state, ctrl, made)?;
    if let Some(attacked) = &attacked {
        attack_each(state, ctrl, &made, attacked)?;
    } else if *tapped_and_attacking {
        attack_too(state, ctrl, &made)?;
    }
    let made: Vec<_> = made.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &made);
    Ok(StepExecOutcome::Done)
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
    let there = state.object(donor).map(|o| o.zone);
    let was = resolve_copy_lki(state, donor).filter(|_| there != Some(Zone::Battlefield));
    let of = match was {
        Some(was) => Some(crate::copying::as_it_was(state, &was, copy_mod)),
        None => crate::copying::of(state, donor, copy_mod),
    };
    let Some(of) = of else {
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
        crate::copying::become_copy(state, id, &of);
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
    let oid = emblem(state, ctrl, abilities);
    append_step_binding(state, step.bind_as.as_deref(), oid, None);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn emblem(state: &mut GameState, ctrl: PlayerId, abilities: &[String]) -> ObjectId {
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
        other_side: None,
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
    oid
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
    super::vm::all_together(state, step.bind_as.as_deref());
    Ok(Some(done))
}

fn set_loop_player(state: &mut GameState, player: Option<PlayerId>) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.each_loop_player = player;
    }
}
