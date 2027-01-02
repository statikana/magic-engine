//! What keywords do that no sentence on a card says.

use magic_ir::{
    Amount, CardTypeMask, CastFreeSpec, ColorMask, Condition, CostDef, CostObjectTarget, EffectOp,
    EffectStep, EventDetail, EventFilter, EventKind, GamePhase, ManaCost, PlayFromExileDuration,
    PlayFromExileSpec, PlayerRef, Ref, SelectionMod, Selector, Span, TokenSpec, TriggerDef,
    TriggerScope, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::ask::{self, About, Stop};
use crate::effects::vm::{StepExecOutcome, can_pay_cost_list, note_paid};
use crate::effects::{vm, zones_tokens};
use crate::events::{AtomicEventKind, emit_event};
use crate::id::{ObjectId, PlayerId};
use crate::payment::Payment;
use crate::state::{AltCastKind, ControlFlowFrame, DirtyMask, GameState, ObjectFlags};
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

/// Its infinity ability works from now on.
pub(crate) fn harness(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    for object in vm::resolve_selector_objects(state, &step.subject) {
        if let Some(o) = state.object_mut(object)
            && o.zone == Zone::Battlefield
        {
            o.flags.insert(ObjectFlags::HARNESSED);
        }
    }
    state.mark_dirty(DirtyMask::DESIGNATIONS);
    Ok(StepExecOutcome::Done)
}

/// "Put two loyalty counters on a Jace token you control. If you don't control one, first create a blue
/// Jace planeswalker token."
pub(crate) fn empower_jace(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let who = vm::resolve_step_actor(state, step);
    let n = vm::resolve_step_amount(state, step, 1).max(0) as u32;
    let subtype = state.db().subtype_id("Jace");
    let all = |state: &GameState| -> Vec<ObjectId> {
        let board = state.evaluate_board();
        let is_one = |id: &ObjectId| {
            let is = board.get(*id).is_some_and(|e| {
                e.types.contains(CardTypeMask::PLANESWALKER)
                    && subtype.is_some_and(|jace| e.subtypes.contains(&jace))
            });
            is && state.object(*id).is_some_and(|o| o.is_token())
        };
        let mine = state.player(who).map_or(&[][..], |p| &p.battlefield);
        mine.iter().copied().filter(is_one).collect()
    };
    if all(state).is_empty() {
        let spec = TokenSpec {
            type_line: "Planeswalker — Jace".into(),
            name: "Jace".into(),
            power: 0,
            toughness: 0,
            colors: ColorMask::U,
            types: CardTypeMask::PLANESWALKER,
            supertypes: Default::default(),
            subtypes: subtype.into_iter().collect(),
            keywords: SmallVec::new(),
            tapped: false,
            quoted_abilities: magic_ir::JACE.map(str::to_string).to_vec(),
            legendary: false,
            other_side: None,
        };
        super::library_hand::make_tokens(state, step, who, spec, 1)?;
    }
    let one = ask::which(state, who, About::CountersOn, all(state), 1..=1)?;
    let loyalty = state.db().counter_id("loyalty");
    if let (Some(&jace), Some(loyalty), true) = (one.first(), loyalty, n > 0) {
        super::counters_mods::add_counters(state, jace, loyalty, n, who)?;
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.54a, c and d.
pub(crate) fn tempt_with_ring(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    for player in vm::resolve_target_players(state, step) {
        let first = state.player(player).is_some_and(|p| p.ring_tempted == 0);
        if first {
            zones_tokens::emblem(state, player, &[magic_ir::THE_RING.to_string()]);
        }
        let mut ring_level = 0;
        if let Some(p) = state.player_mut(player) {
            p.ring_tempted = p.ring_tempted.saturating_add(1);
            ring_level = p.ring_tempted;
        }
        let creatures: Vec<ObjectId> = {
            let board = state.evaluate_board();
            let theirs = state.player(player).map_or(&[][..], |p| &p.battlefield);
            let is_creature = |id: &&ObjectId| {
                let e = board.get(**id);
                e.is_some_and(|e| e.types.contains(CardTypeMask::CREATURE))
            };
            theirs.iter().filter(is_creature).copied().collect()
        };
        let one = ask::which(state, player, About::RingBearer, creatures, 1..=1)?;
        let ring_bearer = one.first().copied();
        if ring_bearer.is_some() {
            let theirs = state.player(player).map(|p| p.battlefield.clone());
            for id in theirs.unwrap_or_default() {
                if let Some(o) = state.object_mut(id) {
                    o.flags
                        .set(ObjectFlags::RING_BEARER, Some(id) == ring_bearer);
                }
            }
        }
        state.mark_dirty(DirtyMask::DESIGNATIONS | DirtyMask::PLAYER_STATE);
        let tempted = AtomicEventKind::RingTempted {
            player,
            ring_level,
            ring_bearer,
        };
        emit_event(state, tempted);
    }
    Ok(StepExecOutcome::Done)
}

/// CR 702.179c: without a speed it becomes that much.
pub(crate) fn increase_speed(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let by = vm::resolve_step_amount(state, step, 1).max(0) as u8;
    for player in vm::resolve_target_players(state, step) {
        if let Some(p) = state.player_mut(player) {
            p.speed = p.speed.saturating_add(by).min(4);
        }
    }
    state.mark_dirty(DirtyMask::PLAYER_STATE);
    Ok(StepExecOutcome::Done)
}

/// "At the beginning of ...", on somebody's turn or on anybody's.
pub(crate) fn at_the_beginning(phase: GamePhase, scope: Option<TriggerScope>) -> TriggerDef {
    TriggerDef {
        event: EventKind::PhaseBegin,
        filter: EventFilter {
            detail: Some(EventDetail::Phase {
                phase: Some(phase),
                any_main_phase: false,
                second_main: false,
                enchanted_controller_upkeep: false,
                enchanted_player_upkeep: false,
                enchanted_opponent_end_step: false,
                phase_chosen_player: false,
                turn_filter: None,
            }),
            ..Default::default()
        },
        scope,
        from_zones: Some(ZoneMask::ALL),
        only_once_per_turn: false,
        do_this_once_per_turn: false,
        is_state_trigger: false,
        or: Vec::new(),
        chapter_numbers: SmallVec::new(),
        is_chapter_ability: false,
        spell_delayed: None,
    }
}

pub(crate) fn does(op: EffectOp, subject: Selector) -> EffectStep {
    EffectStep {
        op,
        subject,
        actor: None,
        amount: None,
        optional: None,
        gate: None,
        bind_as: None,
        do_this_once_per_turn: false,
        reflexive_trigger: None,
        span: Span::default(),
    }
}

fn later(
    state: &mut GameState,
    source: ObjectId,
    controller: PlayerId,
    trigger: TriggerDef,
    effect: Vec<EffectStep>,
    expiry: DelayedExpiry,
) {
    later_if(state, source, controller, trigger, None, effect, expiry);
}

pub(crate) fn later_if(
    state: &mut GameState,
    source: ObjectId,
    controller: PlayerId,
    trigger: TriggerDef,
    condition: Option<Condition>,
    effect: Vec<EffectStep>,
    expiry: DelayedExpiry,
) {
    let Some(source_card) = state.object(source).map(|o| o.card_def) else {
        return;
    };
    let entry = DelayedTriggerEntry {
        id: 0,
        controller,
        source_card,
        source_object: Some(source),
        source_lki: crate::picture::remembered(state, source),
        trigger,
        condition,
        targets: Vec::new(),
        effect,
        expiry,
        watched_objects: SmallVec::new(),
        first_event: FirstEvent::default(),
        x_value: 0,
        bindings: Vec::new(),
    };
    triggers::register_delayed_trigger(state, entry);
}

/// CR 702.88a: "At the beginning of your next upkeep, you may cast this card from exile without paying
/// its mana cost."
pub(crate) fn rebound(state: &mut GameState, card: ObjectId, player: PlayerId) {
    let spec = CastFreeSpec {
        without_paying_mana_cost: true,
        up_to_count: Some(1),
        ..Default::default()
    };
    let cast = EffectOp::CastFree {
        spec: Some(Box::new(spec)),
        cast_any_number_from_exiled: false,
    };
    let trigger = at_the_beginning(GamePhase::Upkeep, Some(TriggerScope::ControllerTurn));
    let expiry = DelayedExpiry::NextUpkeep {
        target_player: player,
        min_turn: state.turn_number() + 1,
    };
    let effect = vec![does(cast, Selector::SelfObj)];
    later(state, card, player, trigger, effect, expiry);
}

/// What a spell became that was cast for its dash or warp cost: at the beginning of the next end step
/// it's returned to its owner's hand (CR 702.109a), or exiled, and its owner may cast it on a later
/// turn (CR 702.185a).
pub(crate) fn goes_at_the_end(state: &mut GameState, permanent: ObjectId) {
    let effect = match state.rare(permanent).map(|r| r.alt_cast_kind) {
        Some(AltCastKind::Dash) => {
            let back = EffectOp::Bounce {
                select: SelectionMod::default(),
            };
            vec![does(back, Selector::SelfObj)]
        }
        Some(AltCastKind::Warp) => {
            let exile = EffectOp::Exile {
                select: SelectionMod::default(),
                duration: None,
                until_source_leaves: false,
                until_opponent_becomes_monarch: false,
                exile_all_except_bottom: false,
                face_down: false,
                look_only: false,
                exile_with_counters: None,
            };
            let mut exile = does(exile, Selector::SelfObj);
            let name = "exiled".to_string();
            exile.bind_as = Some(name.clone());
            let spec = PlayFromExileSpec {
                exile_after: false,
                duration: PlayFromExileDuration::AfterThisTurn,
                spend_mana_as_any_color: false,
                spells_only: true,
                without_paying_mana_cost: false,
                alternative_mana_cost: None,
                pay_life_equal_mana_value: false,
                cost_reduction_generic: None,
                costs_more: 0,
                plotted: false,
                one_of_them: false,
                exiled_first: false,
                total_max_mv: None,
            };
            let may_cast = EffectOp::GrantPlayFromExile {
                spec,
                select: SelectionMod::default(),
                cast_spell_cost_tax_for_opponents: None,
            };
            let mut may_cast = does(may_cast, Selector::Binding { name: name.clone() });
            may_cast.actor = Some(PlayerRef::OwnerOf {
                of: Box::new(Ref::Binding { name }),
            });
            vec![exile, may_cast]
        }
        _ => return,
    };
    let Some(controller) = state.object(permanent).map(|o| o.controller) else {
        return;
    };
    let trigger = at_the_beginning(GamePhase::EndStep, None);
    let expiry = DelayedExpiry::OneShot;
    later(state, permanent, controller, trigger, effect, expiry);
}
