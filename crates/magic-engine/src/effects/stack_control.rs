use magic_ir::{
    Amount, CardTypeMask, ColorMask, Condition, CounterReplacementZone, DelayedInlineDuration,
    DelayedInlineTriggerSpec, DelayedTriggerPayload, Duration, EachChooses, EffectOp, EffectStep,
    ExtraPhaseAfter, GamePhase, GraveyardCastGrantSpec, LoopPlayersKind, ManaColor, ObjectFilter,
    PlayFromExileDuration, PlayFromExileSpec, PlayerFilter, PlayerRelation, PlayerRuleKind,
    PunisherPlayersKind, PunisherSpec, RedirectMode, RedirectTargetsSpec, RuleMod, SelectionMod,
    Selector, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::action::{DecisionState, TargetRef};
use crate::ask::{self, About, Stop};
use crate::eval::{evaluate_amount, evaluate_condition, resolve_player_ref};
use crate::events::{AtomicEventKind, emit_event};
use crate::id::{ObjectId, PlayerId, StackItemId};
use crate::layers::predicates::PlayerContinuousEffect;
use crate::payment::Payment;
use crate::stack::NewTargets;
use crate::state::{
    ControlFlowFrame, DirtyMask, GameState, NONE_OBJECT_ID, OwnTargets, PlayableFromExileState,
    StackEntryKind, TOKEN_CARD_DEF_ID,
};
use crate::triggers::{self, DelayedExpiry, DelayedTriggerEntry, FirstEvent};

use super::vm::{
    StepExecOutcome, allocate_continuous_effect_id, can_pay_cost_list, choose, note_paid,
    rare_turn_state_mut, resolve_selector_objects, resolve_selector_targets, resolve_step_actor,
    resolve_step_amount, resolve_target_players, vm_controller, vm_source, with_vm_eval,
};

fn resolve_stack_item_for_target(state: &GameState, tref: TargetRef) -> Option<StackItemId> {
    match tref {
        TargetRef::Stack { id } => Some(id),
        TargetRef::Object { id } => state.stack_entries().iter().find_map(|se| match se.kind {
            StackEntryKind::Spell { object } if object == id => Some(se.id),
            _ => None,
        }),
        TargetRef::Player { .. } => None,
    }
}

/// The spells and abilities it's about. "That spell or ability" is what the event was about.
fn stack_items(state: &GameState, step: &EffectStep) -> Vec<StackItemId> {
    let vm = state.resolution_vms().last();
    if let (Selector::EventObject, Some(item)) = (&step.subject, vm.and_then(|vm| vm.event_item)) {
        let there = state.stack_entries().iter().any(|e| e.id == item);
        return there.then_some(item).into_iter().collect();
    }
    let targets = resolve_selector_targets(state, &step.subject);
    let items = targets.into_iter();
    items
        .filter_map(|t| resolve_stack_item_for_target(state, t))
        .collect()
}

pub(crate) fn exec_copy_spell(
    state: &mut GameState,
    step: &EffectStep,
    count: Option<&magic_ir::Amount>,
    may_choose_new_targets: bool,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let n = count
        .map(|a| with_vm_eval(state, |ctx, _| evaluate_amount(state, a, ctx).max(0) as u32))
        .unwrap_or(1);
    let resolving = state.resolution_vms().last().map(|vm| vm.stack_item);
    let there = match &step.subject {
        Selector::None => {
            let mut entries = state.stack_entries().iter().rev();
            entries.find(|e| Some(e.id) != resolving).map(|e| e.id)
        }
        _ => stack_items(state, step).first().copied(),
    };
    // Countered by now: it's copied as it was (CR 608.2h).
    let about_it = matches!(step.subject, Selector::EventObject | Selector::SelfObj);
    let gone = resolving.filter(|_| there.is_none() && about_it);
    let gone = gone.and_then(|id| state.stack_trigger_meta(id)?.event_spell.clone());
    let mut copies = Vec::new();
    for _ in 0..n {
        copies.push(match (there, &gone) {
            (Some(id), _) => crate::stack::copy_stack_item(state, id, ctrl, None)?,
            (None, Some(spell)) => {
                crate::stack::copy_gone_spell(state, spell.as_ref().clone(), ctrl)
            }
            (None, None) => return Ok(StepExecOutcome::Done),
        });
    }
    for copy in copies {
        if may_choose_new_targets {
            crate::stack::choose_new_targets(state, copy, ctrl)?;
        }
        let entry = state.stack_entries().iter().find(|e| e.id == copy);
        let Some(entry) = entry else { continue };
        let by_spell = matches!(entry.kind, StackEntryKind::Spell { .. });
        for target in entry.targets.clone() {
            let now = AtomicEventKind::BecomesTarget {
                target,
                by_spell,
                controller: ctrl,
                stack_item: Some(copy),
            };
            emit_event(state, now);
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_counter_spell(
    state: &mut GameState,
    step: &EffectStep,
    replacement_zone: Option<CounterReplacementZone>,
    unless_pays_generic: Option<&magic_ir::Amount>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let items = stack_items(state, step);
    let Some(&first) = items.first() else {
        return Ok(StepExecOutcome::Done);
    };
    if let Some(amount) = unless_pays_generic {
        let generic = with_vm_eval(state, |ctx, _| evaluate_amount(state, amount, ctx));
        let cost = magic_ir::ManaCost {
            generic: generic.max(0) as u32,
            ..Default::default()
        };
        let price = magic_ir::CostDef::Mana {
            cost: cost.clone(),
            x_spend_colors: ColorMask::empty(),
            x_colored_only: false,
            x_max_one_per_color: false,
        };
        let entry = state.stack_entries().iter().find(|e| e.id == first);
        let payer = entry.map_or(ctrl, |e| e.controller);
        let spending = crate::mana::ManaSpendContext::for_generic_cost(payer);
        if cost.generic > 0
            && crate::auto_tap::could_pay(state, payer, &cost, &spending)
            && ask::yes(state, payer, About::Unless(vec![price]))?
        {
            crate::auto_tap::pay_or_tap(state, payer, &cost, &spending)?;
            return Ok(StepExecOutcome::Done);
        }
    }
    for item in items {
        crate::stack::counter_stack_item(state, item, replacement_zone, ctrl, src)?;
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_redirect_targets(
    state: &mut GameState,
    step: &EffectStep,
    spec: &RedirectTargetsSpec,
) -> Result<StepExecOutcome, Stop> {
    let Some(&sid) = stack_items(state, step).first() else {
        return Ok(StepExecOutcome::Done);
    };
    let who = resolve_step_actor(state, step);
    let how = match (spec.force_target_self, vm_source(state), spec.mode) {
        (true, Some(id), RedirectMode::ChangeOneTarget) => {
            NewTargets::OneTo(TargetRef::Object { id })
        }
        (true, Some(id), _) => NewTargets::This(TargetRef::Object { id }),
        (true, None, _) => return Ok(StepExecOutcome::Done),
        (false, _, RedirectMode::ChooseNewTargets) => NewTargets::OrTheSame,
        (false, _, RedirectMode::ChangeSingleTarget | RedirectMode::ChangeOneTarget) => {
            NewTargets::Another
        }
    };
    let new = crate::stack::change_targets(state, sid, who, how)?;
    let Some(entry) = state.stack_entries().iter().find(|e| e.id == sid) else {
        return Ok(StepExecOutcome::Done);
    };
    let by_spell = matches!(entry.kind, StackEntryKind::Spell { .. });
    let controller = entry.controller;
    for target in new {
        let now = AtomicEventKind::BecomesTarget {
            target,
            by_spell,
            controller,
            stack_item: Some(sid),
        };
        emit_event(state, now);
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_cast_name_lock(
    state: &mut GameState,
    step: &EffectStep,
    _name_ref: &magic_ir::Ref,
    duration: Option<Duration>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let chosen_name = src.and_then(|s| state.rare(s).and_then(|r| r.chosen_card_name.clone()));
    let id = allocate_continuous_effect_id(state);
    let ts = state.allocate_timestamp();
    let dur = duration.unwrap_or(Duration::EndOfTurn);
    let (expires_turn, expires_on_player) = crate::state::compute_timed_expiry(state, dur, ctrl);
    state.add_player_continuous_effect(PlayerContinuousEffect {
        id,
        source: src,
        controller: ctrl,
        who: PlayerFilter {
            relation: PlayerRelation::Any,
        },
        rule: RuleMod::CantCastChosenName,
        duration: dur,
        timestamp: ts,
        expires_turn,
        expires_on_player,
        chosen_card_name: chosen_name,
        chosen_card_type: None,
        linked_exile_names: SmallVec::new(),
        spell: None,
        about: None,
        while_it_has: None,
    });
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_for_each_player_loop(
    state: &mut GameState,
    step: &EffectStep,
    kind: LoopPlayersKind,
    steps: &[EffectStep],
    choose_random_opponent: bool,
    exclude_event_player: bool,
    each_chooses: Option<&EachChooses>,
) -> Result<StepExecOutcome, Stop> {
    let own_targets = match &step.op {
        EffectOp::ForEachPlayerLoop { own_targets, .. } => &own_targets[..],
        _ => &[],
    };
    let picks_opponent = matches!(
        kind,
        LoopPlayersKind::ChooseOpponent | LoopPlayersKind::ChooseRandomOpponent
    );
    if steps.is_empty() && !picks_opponent && each_chooses.is_none() {
        return Ok(StepExecOutcome::Done);
    }
    let ctrl = resolve_step_actor(state, step);
    let ev_player = super::vm::active_event_player(state);
    let total = state.players().len();
    if total == 0 {
        return Ok(StepExecOutcome::Done);
    }
    // CR 101.4: whoever's turn it is comes first, unless the text says who.
    let first = match kind {
        LoopPlayersKind::EachPlayer
        | LoopPlayersKind::EachOpponent
        | LoopPlayersKind::WithoutVotes
        | LoopPlayersKind::Subject
        | LoopPlayersKind::WhoDid { .. }
        | LoopPlayersKind::EachOtherPlayer => state.active_player(),
        _ => ctrl,
    };
    let start_seat = usize::from(first.0) % total;
    let mut ordered_alive: Vec<PlayerId> = Vec::with_capacity(total);
    for k in 0..total {
        let p = &state.players()[(start_seat + k) % total];
        if !p.lost {
            ordered_alive.push(p.id);
        }
    }

    let mut players: Vec<PlayerId> = match kind {
        LoopPlayersKind::EachPlayer | LoopPlayersKind::TurnOrderStartingWithYou => ordered_alive,
        LoopPlayersKind::EachOpponent | LoopPlayersKind::EachOtherPlayer => ordered_alive
            .into_iter()
            .filter(|&pid| pid != ctrl)
            .collect(),
        LoopPlayersKind::TurnOrderStartingWithNextOpponent => {
            let mut v: Vec<PlayerId> = ordered_alive
                .into_iter()
                .filter(|&pid| pid != ctrl)
                .collect();
            v.push(ctrl);
            v
        }
        LoopPlayersKind::Voters { n } => {
            with_vm_eval(state, |ctx, _| ctx.done.voters(i32::from(n)).collect())
        }
        LoopPlayersKind::WhoDid { did, opponents } => {
            let those = with_vm_eval(state, |ctx, _| ctx.done.did_the_last());
            ordered_alive.retain(|p| those.contains(p) == did && !(opponents && *p == ctrl));
            ordered_alive
        }
        LoopPlayersKind::WithoutVotes => with_vm_eval(state, |ctx, _| {
            let none = |p: &PlayerId| ctx.done.votes(i32::from(p.0)) == 0;
            ordered_alive.into_iter().filter(none).collect()
        }),
        LoopPlayersKind::Subject => {
            let those = super::vm::resolve_target_players(state, step);
            ordered_alive.retain(|p| those.contains(p));
            ordered_alive
        }
        LoopPlayersKind::OpponentsVoted { alike } => super::votes::opponents(state, ctrl, alike),
        LoopPlayersKind::ChooseOpponent | LoopPlayersKind::ChooseRandomOpponent => {
            let opps: Vec<PlayerId> = ordered_alive
                .into_iter()
                .filter(|&pid| pid != ctrl)
                .collect();
            if opps.is_empty() {
                Vec::new()
            } else if choose_random_opponent
                || matches!(kind, LoopPlayersKind::ChooseRandomOpponent)
            {
                let idx = state.rng_mut().next_index(opps.len());
                vec![opps[idx]]
            } else {
                ask::players(state, ctrl, About::Opponent, opps, 1..=1)?
            }
        }
    };

    if exclude_event_player && let Some(ep) = ev_player {
        players.retain(|&pid| pid != ep);
    }
    if let Some(what) = each_chooses {
        return each_of_them_chooses(state, step, &players, what);
    }
    if players.is_empty() {
        return Ok(StepExecOutcome::Done);
    }

    // "Starting with you" is one after the other.
    let in_turn = kind == LoopPlayersKind::TurnOrderStartingWithYou;
    if let ([one], false) = (steps, picks_opponent || in_turn || !own_targets.is_empty())
        && let Some(done) = super::zones_tokens::each_at_once(state, &players, one)?
    {
        return Ok(done);
    }
    let out = run_player_loop(state, players, steps, picks_opponent, own_targets);
    if let EffectOp::ForEachPlayerLoop { until_one_does, .. } = &step.op
        && let Some(vm) = state.resolution_vms_mut().last_mut()
        && let Some(ControlFlowFrame::ForEachPlayer {
            until_one_does: here,
            ..
        }) = vm.subframes.last_mut()
    {
        *here = *until_one_does;
    }
    out
}

/// One thing for each of these players, and nothing happens to it yet.
fn each_of_them_chooses(
    state: &mut GameState,
    step: &EffectStep,
    players: &[PlayerId],
    what: &EachChooses,
) -> Result<StepExecOutcome, Stop> {
    let you = resolve_step_actor(state, step);
    let mut chosen: Vec<ObjectId> = Vec::new();
    for &player in players {
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.each_loop_player = Some(player);
            // What "hasn't been chosen" goes by.
            vm.step_acted_ids = chosen.to_vec();
        }
        let all = with_vm_eval(state, |ctx, _| {
            crate::filter::find_objects(state, &what.filter, ctx)
        });
        let who = if what.you_choose { you } else { player };
        let least = usize::from(!what.may);
        chosen.extend(ask::which(state, who, About::Chosen, all, least..=1)?);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.each_loop_player = None;
    }
    // Two players can choose the same one.
    let mut once: Vec<(ObjectId, Option<std::sync::Arc<crate::state::LkiSnapshot>>)> = Vec::new();
    for id in chosen {
        if once.iter().all(|(other, _)| *other != id) {
            once.push((id, None));
        }
    }
    super::vm::record_step_bindings(state, step.bind_as.as_deref(), &once);
    Ok(StepExecOutcome::Done)
}

fn run_player_loop(
    state: &mut GameState,
    players: Vec<PlayerId>,
    steps: &[EffectStep],
    is_chosen_opponent: bool,
    own_targets: &[u16],
) -> Result<StepExecOutcome, Stop> {
    let first = players[0];
    let own_targets = with_vm_eval(state, |ctx, _| {
        let of = |&index: &u16| OwnTargets {
            index,
            all: ctx
                .targets_by_spec
                .get(usize::from(index))
                .map_or(Vec::new(), |all| {
                    let whose =
                        |&t: &TargetRef| (t, crate::targets::target_controller(state, t, ctx));
                    all.iter().map(whose).collect()
                }),
        };
        own_targets.iter().map(of).collect::<Vec<_>>()
    });
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        if is_chosen_opponent {
            vm.chosen_opponent = Some(first);
        }
        // "Choose an opponent." What happens to them is in the next sentences.
        if steps.is_empty() {
            return Ok(StepExecOutcome::Done);
        }
        vm.each_loop_player = Some(first);
        vm.subframes.push(ControlFlowFrame::ForEachPlayer {
            began: vm.step,
            players,
            next_player_idx: 0,
            own_targets,
            until_one_does: false,
            steps: steps.to_vec(),
            step_pc: 0,
        });
    }
    about_the_targets_of(state, Some(first));
    Ok(StepExecOutcome::EnterSubframe)
}

/// From here on it's only about the targets that are this player's, or about all of them again.
pub(crate) fn about_the_targets_of(state: &mut GameState, player: Option<PlayerId>) {
    let Some(vm) = state.resolution_vms_mut().last_mut() else {
        return;
    };
    let Some(ControlFlowFrame::ForEachPlayer { own_targets, .. }) = vm.subframes.last() else {
        return;
    };
    for own in own_targets {
        let theirs = own
            .all
            .iter()
            .filter(|(_, whose)| player.is_none() || *whose == player);
        if let Some(now) = vm.targets_by_spec.get_mut(usize::from(own.index)) {
            *now = theirs.map(|(t, _)| *t).collect();
        }
    }
}

pub(crate) fn exec_conditional_sequence(
    state: &mut GameState,
    condition: &Condition,
    then_steps: &[EffectStep],
    else_steps: &[EffectStep],
) -> Result<StepExecOutcome, Stop> {
    let cond_ok = with_vm_eval(state, |ctx, _| evaluate_condition(state, condition, ctx));
    let chosen = if cond_ok { then_steps } else { else_steps };
    if chosen.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.subframes.push(ControlFlowFrame::SubSteps {
            steps: chosen.to_vec(),
            step_pc: 0,
            event_object: None,
            event_player: None,
            event_amount: None,
            ends_step: true,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

/// CR 701.55. Whoever faces it more than once does all of the first before the second (701.55c).
pub(crate) fn villainous_choice(
    state: &mut GameState,
    step: &EffectStep,
    options: &[Vec<EffectStep>; 2],
    labels: &[String; 2],
    faced: u8,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let which = ask::word(state, player, About::Villainous, labels.to_vec())?;
    let mut steps = options[which].clone();
    let board = state.evaluate_board();
    let more = board
        .player(player)
        .map_or(0, |p| p.more_villainous_choices);
    if faced < more {
        let mut again = step.clone();
        if let EffectOp::VillainousChoice { faced, .. } = &mut again.op {
            *faced += 1;
        }
        steps.push(again);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.subframes.push(ControlFlowFrame::SubSteps {
            steps,
            step_pc: 0,
            event_object: None,
            event_player: None,
            event_amount: None,
            ends_step: true,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

pub(crate) fn exec_repeat_sequence(
    state: &mut GameState,
    steps: &[EffectStep],
    times: Option<&Amount>,
) -> Result<StepExecOutcome, Stop> {
    let times = times.map_or(1, |n| amount(state, n));
    if steps.is_empty() || times == 0 {
        return Ok(StepExecOutcome::Done);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.subframes.push(ControlFlowFrame::RepeatLoop {
            steps: steps.to_vec(),
            step_pc: 0,
            iterations: 0,
            times,
            again: false,
            did_before: 0,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

fn amount(state: &GameState, n: &Amount) -> u32 {
    with_vm_eval(state, |ctx, _| evaluate_amount(state, n, ctx)).max(0) as u32
}

pub(crate) fn exec_repeat_this(
    state: &mut GameState,
    at_most: Option<&Amount>,
) -> Result<StepExecOutcome, Stop> {
    let at_most = at_most.map_or(u32::MAX, |n| amount(state, n));
    let frames = state.resolution_vms_mut().last_mut();
    let frames = frames
        .into_iter()
        .flat_map(|vm| vm.subframes.iter_mut().rev());
    for frame in frames {
        if let ControlFlowFrame::RepeatLoop {
            iterations, again, ..
        } = frame
        {
            *again = *iterations < at_most;
            break;
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_punisher_choice(
    state: &mut GameState,
    step: &EffectStep,
    spec: &PunisherSpec,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    // "Each opponent ... unless they ...": every one of them is asked, one after the other.
    if let Some(kind @ (PunisherPlayersKind::EachOpponent | PunisherPlayersKind::EachPlayer)) =
        spec.players
    {
        let total = state.players().len();
        let everyone: Vec<PlayerId> = (0..total)
            .map(|k| &state.players()[(usize::from(ctrl.0) + k) % total])
            .filter(|p| !p.lost && (kind == PunisherPlayersKind::EachPlayer || p.id != ctrl))
            .map(|p| p.id)
            .collect();
        if everyone.is_empty() {
            return Ok(StepExecOutcome::Done);
        }
        // Whether it happens at all has been settled.
        let mut one = EffectStep {
            gate: None,
            optional: None,
            ..step.clone()
        };
        if let EffectOp::PunisherChoice { spec } = &mut one.op {
            spec.players = None;
            spec.unless_who = magic_ir::PlayerRef::EachLoopPlayer;
        }
        return run_player_loop(state, everyone, &[one], false, &[]);
    }
    let chooser = match spec.players {
        Some(PunisherPlayersKind::SubjectPlayer) => resolve_target_players(state, step)
            .first()
            .copied()
            .unwrap_or(ctrl),
        _ => with_vm_eval(state, |ctx, _| {
            resolve_player_ref(state, &spec.unless_who, ctx).unwrap_or(ctrl)
        }),
    };
    let source = vm_source(state).unwrap_or(NONE_OBJECT_ID);
    let x = state.resolution_vms().last().map_or(0, |v| v.x_value);
    let cost = super::vm::priced(state, &spec.unless_cost);
    // "Each opponent sacrifices a creature or planeswalker. Each who can't discards a card."
    let pays = can_pay_cost_list(state, chooser, source, &cost, x)
        && (spec.mandatory_if_able || ask::yes(state, chooser, About::Unless(cost.clone()))?);
    if pays && !cost.is_empty() {
        let payment = Payment::new(chooser, source, cost, Some(x));
        let payment = ask::pay(state, payment)?;
        note_paid(state, payment)?;
    }
    let steps = if pays {
        &spec.unless_effect
    } else {
        &spec.default_steps
    };
    if steps.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.subframes.push(ControlFlowFrame::SubSteps {
            steps: steps.clone(),
            step_pc: 0,
            event_object: None,
            event_player: Some(chooser),
            event_amount: None,
            ends_step: true,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

pub(crate) fn exec_delayed_trigger(
    state: &mut GameState,
    step: &EffectStep,
    delayed: Option<&DelayedTriggerPayload>,
    inline_delayed: Option<&DelayedInlineTriggerSpec>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let src_lki = src.and_then(|s| crate::picture::remembered(state, s));
    let card_def = src
        .and_then(|s| state.object(s).map(|o| o.card_def))
        .or(src_lki.as_ref().map(|l| l.card_def))
        .unwrap_or(TOKEN_CARD_DEF_ID);
    let watched: SmallVec<[ObjectId; 4]> = resolve_selector_objects(state, &step.subject)
        .into_iter()
        .collect();
    let x_value = state.resolution_vms().last().map_or(0, |v| v.x_value);
    let bindings = state
        .resolution_frames()
        .last()
        .map(|f| f.bindings.clone())
        .unwrap_or_default();
    let first_event = FirstEvent::of_this_ability(state);
    // "When a creature dealt damage this way dies", and nothing was dealt any.
    let only_these = delayed.is_some_and(|d| d.trigger.filter.watched_bound_object);
    if only_these && watched.is_empty() {
        return Ok(StepExecOutcome::Done);
    }

    if let Some(payload) = delayed {
        let expiry = if payload.next_turn {
            DelayedExpiry::NextUpkeep {
                target_player: ctrl,
                min_turn: state.turn_number() + 1,
            }
        } else {
            match payload.trigger.spell_delayed {
                // The next time that step comes, also when that isn't this turn (CR 603.7b).
                Some(magic_ir::SpellDelayedDuration::ThisTurn)
                    if payload.trigger.event == magic_ir::EventKind::PhaseBegin =>
                {
                    DelayedExpiry::OneShot
                }
                Some(magic_ir::SpellDelayedDuration::Next) => DelayedExpiry::OneShot,
                Some(magic_ir::SpellDelayedDuration::NextThisTurn) => DelayedExpiry::OnceThisTurn,
                Some(magic_ir::SpellDelayedDuration::ThisTurn) => DelayedExpiry::ThisTurn,
                Some(magic_ir::SpellDelayedDuration::NextUpkeep) => DelayedExpiry::NextUpkeep {
                    target_player: ctrl,
                    min_turn: state.turn_number() + 1,
                },
                Some(magic_ir::SpellDelayedDuration::UntilYourNextTurn) => {
                    DelayedExpiry::UntilYourNextTurn {
                        creator: ctrl,
                        created_turn: state.turn_number(),
                    }
                }
                None => DelayedExpiry::ThisTurn,
            }
        };
        triggers::register_delayed_trigger(
            state,
            DelayedTriggerEntry {
                id: 0,
                controller: ctrl,
                source_card: card_def,
                source_object: src,
                source_lki: src_lki.clone(),
                trigger: (*payload.trigger).clone(),
                condition: None,
                targets: payload.targets.clone(),
                effect: payload.effect.clone(),
                expiry,
                watched_objects: watched.clone(),
                first_event,
                x_value,
                bindings: bindings.clone(),
            },
        );
    } else if let Some(inline) = inline_delayed {
        let extracted = src
            .and_then(|sid| {
                state
                    .object(sid)
                    .map(|obj| (obj.card_def, usize::from(obj.active_face_index())))
            })
            .and_then(|(card_def, face_idx)| {
                let card = state.db().get(card_def)?;
                let face = card.faces.get(face_idx)?;
                let idx = usize::from(inline.sub_trigger_index.unwrap_or(0));
                let magic_ir::AbilityDef::Triggered(tr) = face.abilities.get(idx)? else {
                    return None;
                };
                Some((
                    card_def,
                    tr.trigger.clone(),
                    tr.condition.as_deref().cloned(),
                    tr.targets.clone(),
                    tr.effect.clone(),
                ))
            });
        if let Some((card_def, trigger, condition, targets, effect)) = extracted {
            let expiry = match inline.duration {
                DelayedInlineDuration::ThisTurn => DelayedExpiry::ThisTurn,
                DelayedInlineDuration::UntilYourNextTurn => DelayedExpiry::UntilYourNextTurn {
                    creator: ctrl,
                    created_turn: state.turn_number(),
                },
                DelayedInlineDuration::NextCombat => DelayedExpiry::NextCombat { creator: ctrl },
            };
            triggers::register_delayed_trigger(
                state,
                DelayedTriggerEntry {
                    id: 0,
                    controller: ctrl,
                    source_card: card_def,
                    source_object: src,
                    source_lki: src_lki,
                    trigger,
                    condition,
                    targets,
                    effect,
                    expiry,
                    watched_objects: watched,
                    first_event,
                    x_value,
                    bindings,
                },
            );
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_delayed_tap_mana_trigger(
    state: &mut GameState,
    step: &EffectStep,
    all_players: bool,
    land_subtype: Option<magic_ir::SubtypeId>,
    mana: &[ManaColor],
    to_tapping_player: bool,
) -> Result<StepExecOutcome, Stop> {
    if mana.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let ctrl = resolve_step_actor(state, step);
    let src = vm_source(state);
    let src_lki = src.and_then(|s| crate::picture::remembered(state, s));
    let card_def = src
        .and_then(|s| state.object(s).map(|o| o.card_def))
        .unwrap_or(TOKEN_CARD_DEF_ID);

    let mut subtypes_any = SmallVec::new();
    if let Some(st) = land_subtype {
        subtypes_any.push(st);
    }
    let land_filter = ObjectFilter {
        zones: ZoneMask::BATTLEFIELD,
        types_any: CardTypeMask::LAND,
        subtypes_any,
        ..Default::default()
    };

    let trigger = magic_ir::TriggerDef {
        event: magic_ir::EventKind::TappedForMana,
        filter: magic_ir::EventFilter {
            object: Some(magic_ir::TriggerSubject::Filter {
                filter: Box::new(land_filter),
            }),
            player: (!all_players).then_some(PlayerFilter {
                relation: PlayerRelation::You,
            }),
            ..Default::default()
        },
        scope: None,
        from_zones: None,
        only_once_per_turn: false,
        do_this_once_per_turn: false,
        is_state_trigger: false,
        or: Vec::new(),
        chapter_numbers: SmallVec::new(),
        is_chapter_ability: false,
        spell_delayed: None,
    };

    let effect = vec![EffectStep {
        op: magic_ir::EffectOp::AddMana {
            production: magic_ir::ManaProduction::Fixed {
                symbols: mana.iter().copied().collect(),
            },
            restriction: None,
            restriction_spec: None,
            retain_until_eot: false,
            delayed_rider: None,
        },
        subject: magic_ir::Selector::None,
        actor: to_tapping_player.then_some(magic_ir::PlayerRef::EventPlayer),
        amount: None,
        optional: None,
        gate: None,
        bind_as: None,
        do_this_once_per_turn: false,
        reflexive_trigger: None,
        span: magic_ir::Span::default(),
    }];

    triggers::register_delayed_trigger(
        state,
        DelayedTriggerEntry {
            id: 0,
            controller: ctrl,
            source_card: card_def,
            source_object: src,
            source_lki: src_lki,
            trigger,
            condition: None,
            targets: Vec::new(),
            effect,
            expiry: DelayedExpiry::ThisTurn,
            watched_objects: SmallVec::new(),
            first_event: FirstEvent::default(),
            x_value: 0,
            bindings: Vec::new(),
        },
    );
    Ok(StepExecOutcome::Done)
}

/// "Your opponents can't cast spells this turn."
pub(crate) fn exec_give_rule(
    state: &mut GameState,
    step: &EffectStep,
    rule: &RuleMod,
    duration: Duration,
    about: Option<(&Selector, bool)>,
) -> StepExecOutcome {
    let players = resolve_target_players(state, step);
    let source = vm_source(state);
    let mut rule = rule.clone();
    // "Costs {X} less, where X is the number of Wizards you control": as this resolves.
    if let RuleMod::NextSpell { gets, .. } = &mut rule
        && let magic_ir::StaticBody::CostModifier { delta, .. } = gets.as_mut()
        && let Some(per) = &mut delta.per
    {
        let n = super::vm::amount_about(state, per, None);
        **per = magic_ir::Amount::Const { n };
    }
    // The X that was paid for it.
    if let RuleMod::PriceToFight { price } = &mut rule
        && let Some(amount) = &mut price.generic
        && **amount == magic_ir::Amount::X
    {
        let n = super::vm::amount_about(state, amount, None);
        **amount = magic_ir::Amount::Const { n };
    }
    let Some((about, until_theirs)) = about else {
        give_rule(state, source, &players, &rule, duration, None);
        return StepExecOutcome::Done;
    };
    let mut whose = resolve_selector_targets(state, about);
    whose.retain(|one| matches!(one, TargetRef::Player { .. }));
    let these = resolve_selector_objects(state, about).into_iter();
    let about: Vec<TargetRef> = whose
        .into_iter()
        .chain(these.map(|id| TargetRef::Object { id }))
        .collect();
    if until_theirs {
        for one in about {
            if let TargetRef::Player { id } = one {
                let about = Some((vec![one], id));
                give_rule(state, source, &players, &rule, duration, about);
            }
        }
    } else if !about.is_empty() {
        let about = Some((about, vm_controller(state)));
        give_rule(state, source, &players, &rule, duration, about);
    }
    StepExecOutcome::Done
}

/// "Until your next turn" is about whoever gives the rule, not about those who have it.
fn give_rule(
    state: &mut GameState,
    source: Option<ObjectId>,
    players: &[PlayerId],
    rule: &RuleMod,
    duration: Duration,
    about: Option<(Vec<TargetRef>, PlayerId)>,
) {
    let (about, giver) = about.unzip();
    let giver = giver.unwrap_or_else(|| vm_controller(state));
    let (expires_turn, expires_on_player) =
        crate::state::compute_timed_expiry(state, duration, giver);
    let chosen = source.and_then(|s| state.rare(s)?.chosen_card_name.clone());
    for &controller in players {
        let id = allocate_continuous_effect_id(state);
        let timestamp = state.allocate_timestamp();
        state.add_player_continuous_effect(PlayerContinuousEffect {
            id,
            source,
            controller,
            who: PlayerFilter {
                relation: PlayerRelation::You,
            },
            rule: rule.clone(),
            duration,
            timestamp,
            expires_turn,
            expires_on_player,
            chosen_card_name: chosen.clone(),
            chosen_card_type: None,
            linked_exile_names: SmallVec::new(),
            spell: None,
            about: about.clone(),
            while_it_has: None,
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_grant_player(
    state: &mut GameState,
    step: &EffectStep,
    rules: &[PlayerRuleKind],
    duration: Option<Duration>,
    extra_land_plays: Option<u16>,
) -> Result<StepExecOutcome, Stop> {
    let src = vm_source(state);
    let players = resolve_target_players(state, step);
    let dur = duration.unwrap_or(Duration::EndOfTurn);

    for pid in &players {
        if let Some(extra) = extra_land_plays
            && let Some(p) = state.player_mut(*pid)
        {
            p.max_lands_per_turn = p.max_lands_per_turn.saturating_add(extra as u8);
            state.mark_dirty(DirtyMask::PLAYER_STATE);
        }
    }

    for &rule in rules {
        match rule {
            PlayerRuleKind::NoMaxHandSizeRestOfGame => {
                for &pid in &players {
                    if let Some(p) = state.player_mut(pid) {
                        p.no_max_hand_size_rest_of_game = true;
                    }
                }
                state.mark_dirty(DirtyMask::PLAYER_STATE);
            }
            PlayerRuleKind::ExtraLandPlay => {
                for &pid in &players {
                    if let Some(p) = state.player_mut(pid) {
                        p.max_lands_per_turn = p.max_lands_per_turn.saturating_add(1);
                    }
                }
                state.mark_dirty(DirtyMask::PLAYER_STATE);
            }
            PlayerRuleKind::DamageCantBePrevented => {
                state.set_damage_cant_be_prevented_this_turn(false);
            }
            PlayerRuleKind::CombatDamageCantBePrevented => {
                state.set_damage_cant_be_prevented_this_turn(true);
            }
            PlayerRuleKind::ProtectionFromEverything => {
                for &pid in &players {
                    if let Some(p) = state.player_mut(pid) {
                        p.protection_from_everything = Some(dur);
                    }
                }
                state.mark_dirty(DirtyMask::PLAYER_STATE);
            }
            _ => {
                let rm = match rule {
                    PlayerRuleKind::LifeTotalCantChange => Some(RuleMod::LifeTotalCantChange),
                    PlayerRuleKind::CannotLoseGame => Some(RuleMod::CantLose),
                    PlayerRuleKind::Hexproof => Some(RuleMod::PlayerHexproof),
                    PlayerRuleKind::CastAsThoughFlashThisTurn => Some(RuleMod::CastAsThoughFlash {
                        spells: None,
                        self_only: false,
                        first_matching_this_turn: false,
                        sacrifice_at_next_cleanup_if_non_sorcery: false,
                    }),
                    _ => None,
                };
                if let Some(rule) = rm {
                    give_rule(state, src, &players, &rule, dur, None);
                }
            }
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_grant_play_from_exile(
    state: &mut GameState,
    step: &EffectStep,
    spec: &PlayFromExileSpec,
    select: &SelectionMod,
    more_for_opponents: u16,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let more = match actor == vm_controller(state) {
        true => 0,
        false => more_for_opponents,
    };
    let all = resolve_selector_objects(state, &step.subject);
    let there = ZoneMask::EXILE | ZoneMask::GRAVEYARD;
    let ids = choose(state, all, select, (actor, About::Play), there)?;
    let turn = state.turn_number();
    let (expires_turn, until) = crate::state::PlayableUntil::of(spec.duration, turn);
    let one_of = spec.one_of_them.then(|| state.allocate_timestamp());
    let alt_cost = if spec.without_paying_mana_cost || spec.pay_life_equal_mana_value {
        Some(magic_ir::ManaCost::default())
    } else {
        spec.alternative_mana_cost.clone()
    };
    for id in ids {
        let there = state.object(id).map(|o| o.zone);
        let stayed = spec.exiled_first && there == Some(Zone::Graveyard);
        if matches!(there, Some(Zone::Exile | Zone::Graveyard))
            && !stayed
            && let Some(r) = state.rare_or_default(id)
        {
            r.let_play(
                PlayableFromExileState {
                    player: actor,
                    expires_turn,
                    until,
                    one_of,
                    cast_with_mana_cost: alt_cost.clone(),
                    spells_only: spec.spells_only,
                    for_life: spec.pay_life_equal_mana_value,
                    costs_more: spec.costs_more + more,
                    after_turn: (spec.duration == PlayFromExileDuration::AfterThisTurn)
                        .then_some(turn),
                    any_mana: spec.spend_mana_as_any_color,
                    exile_after: spec.exile_after,
                },
                turn,
            );
        }
    }
    state.mark_dirty(DirtyMask::EXILE | DirtyMask::GRAVEYARDS | DirtyMask::PLAYER_STATE);
    Ok(StepExecOutcome::Done)
}

/// "Gains flashback until end of turn."
pub(crate) fn exec_give_cards(
    state: &mut GameState,
    step: &EffectStep,
    given: &magic_ir::GivenKeyword,
) -> StepExecOutcome {
    let turn = state.turn_number();
    for id in resolve_selector_objects(state, &step.subject) {
        let there = state.object(id).map(|o| o.zone);
        if matches!(there, Some(Zone::Graveyard | Zone::Hand))
            && let Some(rare) = state.rare_or_default(id)
        {
            rare.given.retain(|(then, _)| *then == turn);
            rare.given.push((turn, given.clone()));
        }
    }
    state.mark_dirty(DirtyMask::GRAVEYARDS | DirtyMask::PLAYER_STATE);
    StepExecOutcome::Done
}

pub(crate) fn exec_may_play_this_turn(
    state: &mut GameState,
    step: &EffectStep,
    permission: &magic_ir::StaticBody,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let Some(source) = state.resolution_vms().last().and_then(|vm| vm.source) else {
        return Ok(StepExecOutcome::Done);
    };
    let may = crate::state::MayPlay {
        player,
        source,
        permission: Box::new(permission.clone()),
    };
    state.rare_turn_state_mut().may_play.push(may);
    state.mark_dirty(DirtyMask::GRAVEYARDS | DirtyMask::PLAYER_STATE);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_grant_graveyard_cast(
    state: &mut GameState,
    step: &EffectStep,
    spec: Option<&GraveyardCastGrantSpec>,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let targets = resolve_selector_objects(state, &step.subject);
    let how_long = match spec.is_some_and(|s| s.until_end_of_next_turn) {
        true => PlayFromExileDuration::UntilEndOfYourNextTurn,
        false => PlayFromExileDuration::ThisTurn,
    };
    let turn = state.turn_number();
    let (exp, until) = crate::state::PlayableUntil::of(how_long, turn);
    let alt = spec.and_then(|s| {
        if s.without_paying_mana_cost {
            Some(magic_ir::ManaCost::default())
        } else {
            s.alternative_mana_cost.clone()
        }
    });
    for id in targets {
        if state.object(id).is_some_and(|o| o.zone == Zone::Graveyard)
            && let Some(r) = state.rare_or_default(id)
        {
            r.let_play(
                PlayableFromExileState {
                    player: actor,
                    expires_turn: exp,
                    until,
                    one_of: None,
                    cast_with_mana_cost: alt.clone(),
                    spells_only: false,
                    for_life: false,
                    costs_more: 0,
                    after_turn: None,
                    any_mana: spec.is_some_and(|s| s.spend_mana_as_any_color),
                    exile_after: spec.is_some_and(|s| s.exile_if_would_enter_graveyard),
                },
                turn,
            );
        }
    }
    state.mark_dirty(DirtyMask::GRAVEYARDS | DirtyMask::PLAYER_STATE);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_extra_turn(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    let turns = crate::effects::vm::resolve_step_amount(state, step, 1).max(0) as usize;
    for pid in players {
        // Whether it's skipped is asked when it would begin.
        let queue = &mut rare_turn_state_mut(state).extra_turn_queue;
        queue.extend(std::iter::repeat_n(pid, turns));
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_skip_turn(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    let rts = rare_turn_state_mut(state);
    for pid in players {
        if let Some((_, c)) = rts.skip_next_turns.iter_mut().find(|(p, _)| *p == pid) {
            *c = c.saturating_add(1);
        } else {
            rts.skip_next_turns.push((pid, 1));
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_end_turn(
    state: &mut GameState,
    step: &EffectStep,
    active_player_may: bool,
) -> Result<StepExecOutcome, Stop> {
    if active_player_may {
        let player = state.active_player();
        if !ask::yes(state, player, About::EndTurn)? {
            return Ok(StepExecOutcome::Declined);
        }
    }
    let actor = resolve_step_actor(state, step);
    match crate::turn::end_the_turn_immediately(state, actor)? {
        crate::turn::TurnAdvanceOutcome::Continued => Ok(StepExecOutcome::Done),
        crate::turn::TurnAdvanceOutcome::Paused { prompt_id, chooser } => {
            Ok(StepExecOutcome::Paused { prompt_id, chooser })
        }
        crate::turn::TurnAdvanceOutcome::GameOver { winner } => {
            Ok(StepExecOutcome::GameOver { winner })
        }
    }
}

pub(crate) fn exec_extra_combat_phase(
    state: &mut GameState,
    step: &EffectStep,
    after: ExtraPhaseAfter,
    then_main: bool,
) -> Result<StepExecOutcome, Stop> {
    let main = matches!(state.phase(), GamePhase::Main1 | GamePhase::Main2);
    let fits = match after {
        ExtraPhaseAfter::ThisPhase => true,
        ExtraPhaseAfter::ThisMainPhase => main,
        ExtraPhaseAfter::ThisCombatPhase => crate::legality::is_combat_phase(state.phase()),
    };
    if !fits {
        return Ok(StepExecOutcome::Done);
    }
    let n = resolve_step_amount(state, step, 1).max(0);
    let rts = rare_turn_state_mut(state);
    // The last one comes first.
    if then_main {
        rts.extra_phases.push(GamePhase::Main2);
    }
    for _ in 0..n {
        rts.extra_phases.push(GamePhase::BeginCombat);
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_skip_combat_phase(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    let rts = rare_turn_state_mut(state);
    for pid in players {
        if let Some((_, c)) = rts
            .skip_next_combat_phases
            .iter_mut()
            .find(|(p, _)| *p == pid)
        {
            *c = c.saturating_add(1);
        } else {
            rts.skip_next_combat_phases.push((pid, 1));
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_end_combat_phase(state: &mut GameState) -> Result<StepExecOutcome, Stop> {
    let _ = crate::combat::end_combat_phase_immediately(state)?;
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_win(
    state: &mut GameState,
    step: &EffectStep,
    condition: Option<&Condition>,
) -> Result<StepExecOutcome, Stop> {
    if let Some(cond) = condition
        && !with_vm_eval(state, |ctx, _| evaluate_condition(state, cond, ctx))
    {
        return Ok(StepExecOutcome::Done);
    }
    let winner = resolve_target_players(state, step)
        .into_iter()
        .next()
        .unwrap_or_else(|| vm_controller(state));
    let blocked = {
        let cache = state.evaluate_board();
        state.players().iter().any(|p| {
            !p.lost && p.id != winner && cache.player(p.id).is_some_and(|ep| ep.opponents_cant_win)
        })
    };
    if blocked {
        return Ok(StepExecOutcome::Done);
    }
    state.set_decision(DecisionState::GameOver {
        winner: Some(winner),
    });
    Ok(StepExecOutcome::GameOver {
        winner: Some(winner),
    })
}

pub(crate) fn exec_lose(
    state: &mut GameState,
    step: &EffectStep,
    condition: Option<&Condition>,
) -> Result<StepExecOutcome, Stop> {
    if let Some(cond) = condition
        && !with_vm_eval(state, |ctx, _| evaluate_condition(state, cond, ctx))
    {
        return Ok(StepExecOutcome::Done);
    }
    let players = resolve_target_players(state, step);
    for pid in players {
        let cant_lose = state
            .evaluate_board()
            .player(pid)
            .is_some_and(|ep| ep.cant_lose);
        if cant_lose
            || crate::instead::how_many(state, magic_ir::EventKind::PlayerLostGame, pid, 1)? == 0
        {
            continue;
        }
        if let Some(p) = state.player_mut(pid)
            && !p.lost
        {
            p.lost = true;
            state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::PLAYER_STATE);
            emit_event(state, AtomicEventKind::PlayerLostGame { player: pid });
            crate::sba::cleanup_eliminated_player(state, pid);
        }
    }
    let alive: Vec<PlayerId> = state
        .players()
        .iter()
        .filter(|p| !p.lost)
        .map(|p| p.id)
        .collect();
    if alive.len() <= 1 {
        let winner = alive.first().copied();
        state.set_decision(DecisionState::GameOver { winner });
        return Ok(StepExecOutcome::GameOver { winner });
    }
    Ok(StepExecOutcome::Done)
}
