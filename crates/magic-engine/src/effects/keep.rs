//! "Each player chooses a creature they control. Destroy the rest": everybody chooses in turn order,
//! knowing what was chosen before, and then the rest goes at once (CR 101.4).

use magic_ir::{
    ALL_PLAYERS, EffectOp, EffectStep, KeepSome, Kept, OTHER_PILE, ObjectFilter, Selector,
    WhoKeeps, Zone,
};

use super::vm::{
    self, StepExecOutcome, amount_about, resolve_step_actor, resolve_target_players, with_vm_eval,
};
use crate::ask::{self, About, Stop};
use crate::filter::find_objects;
use crate::id::{ObjectId, PlayerId};
use crate::state::GameState;
use crate::triggers;

pub(super) fn choose(
    state: &mut GameState,
    step: &EffectStep,
    keep: &KeepSome,
) -> Result<StepExecOutcome, Stop> {
    let you = resolve_step_actor(state, step);
    let who = resolve_target_players(state, step);
    let mut players = triggers::apnap_player_order(state).to_vec();
    players.retain(|p| who.contains(p));
    if keep.you_first {
        // The others stay in turn order after you.
        let n = state.players().len();
        let seat = |p: &PlayerId| usize::from(p.0);
        players.sort_by_key(|p| (seat(p) + n - seat(&you)) % n);
    }
    let by_you = match &keep.chosen_by {
        WhoKeeps::You => true,
        WhoKeeps::YouIf { condition } => with_vm_eval(state, |ctx, _| {
            crate::eval::evaluate_condition(state, condition, ctx)
        }),
        WhoKeeps::Themselves | WhoKeeps::Chance => false,
    };
    let before = state
        .resolution_vms()
        .last()
        .and_then(|vm| vm.each_loop_player);
    let (mut kept, mut rest) = (Vec::new(), Vec::new());
    for player in players {
        about(state, Some(player));
        let chooser = if by_you { you } else { player };
        kept.extend(theirs(state, keep, chooser)?);
        rest.extend(all(state, keep.rest.as_ref().unwrap_or(&keep.from)));
    }
    about(state, before);
    kept.sort_unstable();
    kept.dedup();
    let mut seen = Vec::new();
    rest.retain(|id| {
        let new = !kept.contains(id) && !seen.contains(id);
        seen.push(*id);
        new
    });
    let Some(name) = &step.bind_as else {
        return Ok(StepExecOutcome::Done);
    };
    for (name, ids) in [(format!("{name}{OTHER_PILE}"), rest), (name.clone(), kept)] {
        let ids: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
        vm::record_step_bindings(state, Some(&name), &ids);
        // Each player sacrifices theirs.
        vm::record_step_bindings(state, Some(&format!("{name}{ALL_PLAYERS}")), &ids);
    }
    Ok(StepExecOutcome::Done)
}

/// "They" are this player.
fn about(state: &mut GameState, player: Option<PlayerId>) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.each_loop_player = player;
    }
}

fn all(state: &GameState, filter: &ObjectFilter) -> Vec<ObjectId> {
    with_vm_eval(state, |ctx, _| find_objects(state, filter, ctx))
}

/// What's kept of one player's.
fn theirs(
    state: &mut GameState,
    keep: &KeepSome,
    chooser: PlayerId,
) -> Result<Vec<ObjectId>, Stop> {
    let from = all(state, &keep.from);
    let mut kept: Vec<ObjectId> = Vec::new();
    for one in &keep.which {
        let can = with_vm_eval(state, |ctx, _| {
            let is = |id: ObjectId| {
                let of = one.of.as_ref();
                of.is_none_or(|of| crate::filter::matches_object_filter(state, id, of, ctx))
            };
            let free = |id: &ObjectId| !keep.apart || !kept.contains(id);
            let can = from.iter().copied().filter(free);
            can.filter(|&id| is(id)).collect::<Vec<_>>()
        });
        let picked = match &keep.total_power {
            Some(most) => {
                let most = amount_about(state, most, None);
                weak_enough(state, keep, chooser, one, can, most)?
            }
            None => pick(state, keep, chooser, one, can)?,
        };
        kept.extend(picked);
    }
    Ok(kept)
}

/// What's said with the question: what becomes of the others, as the steps after it have it.
fn to_keep(state: &GameState, keep: &KeepSome, one: &Kept) -> About {
    let steps = vm::steps_at_hand(state).iter();
    let others = |s: &&EffectStep| match &s.subject {
        Selector::Binding { name } => name.contains(OTHER_PILE),
        _ => false,
    };
    let rest = match steps.clone().find(others).map(|s| &s.op) {
        Some(EffectOp::Sacrifice { .. }) if keep.chosen_by == WhoKeeps::Themselves => {
            "You sacrifice the rest"
        }
        Some(EffectOp::Sacrifice { .. }) => "The rest is sacrificed",
        Some(EffectOp::Destroy { .. }) => "The rest is destroyed",
        Some(EffectOp::Exile { .. }) => "The rest is exiled",
        Some(EffectOp::Bounce { .. }) => "The rest goes back to its owner's hand",
        _ => "The rest goes",
    };
    About::Keep {
        what: one.word.clone(),
        rest: rest.to_string(),
    }
}

fn pick(
    state: &mut GameState,
    keep: &KeepSome,
    chooser: PlayerId,
    one: &Kept,
    can: Vec<ObjectId>,
) -> Result<Vec<ObjectId>, Stop> {
    let most = match &one.count {
        Some(n) => amount_about(state, n, None).max(0) as usize,
        None => can.len(),
    };
    if keep.chosen_by == WhoKeeps::Chance {
        let mut left = can;
        let mut picked = Vec::new();
        while picked.len() < most && !left.is_empty() {
            let at = state.rng_mut().next_index(left.len());
            picked.push(left.remove(at));
        }
        return Ok(picked);
    }
    let least = if one.up_to || one.count.is_none() {
        0
    } else {
        most
    };
    ask::which(state, chooser, to_keep(state, keep, one), can, least..=most)
}

/// "Any number of creatures with total power 4 or less": one after the other, as long as another fits.
fn weak_enough(
    state: &mut GameState,
    keep: &KeepSome,
    chooser: PlayerId,
    one: &Kept,
    mut can: Vec<ObjectId>,
    most: i32,
) -> Result<Vec<ObjectId>, Stop> {
    let mut picked = Vec::new();
    let mut left = most;
    loop {
        let power = |id: ObjectId| {
            let board = state.evaluate_board();
            board.get(id).and_then(|e| e.pt).map_or(0, |pt| pt.power)
        };
        let fits: Vec<_> = can
            .iter()
            .copied()
            .filter(|&id| power(id) <= left)
            .collect();
        let next = ask::which(state, chooser, to_keep(state, keep, one), fits, 0..=1)?;
        let Some(&next) = next.first() else {
            return Ok(picked);
        };
        let board = state.evaluate_board();
        left -= board.get(next).and_then(|e| e.pt).map_or(0, |pt| pt.power);
        can.retain(|&id| id != next);
        picked.push(next);
    }
}

/// "You choose a nonland card from it and a card with mana value 4 or greater".
pub(super) fn pick_some(
    state: &mut GameState,
    step: &EffectStep,
    which: &[Kept],
) -> Result<StepExecOutcome, Stop> {
    let from = vm::resolve_step_objects(state, step);
    let you = resolve_step_actor(state, step);
    let mut picked: Vec<ObjectId> = Vec::new();
    for one in which {
        let can: Vec<_> = with_vm_eval(state, |ctx, _| {
            let is = |id: &ObjectId| {
                let of = one.of.as_ref();
                of.is_none_or(|of| crate::filter::matches_object_filter(state, *id, of, ctx))
            };
            let free = from.iter().filter(|id| !picked.contains(id));
            free.filter(|id| is(id)).copied().collect()
        });
        let Some(n) = &one.count else {
            picked.extend(can);
            continue;
        };
        let most = amount_about(state, n, None).max(0) as usize;
        let least = if one.up_to { 0 } else { most };
        picked.extend(ask::which(
            state,
            you,
            to_do(state, step, one),
            can,
            least..=most,
        )?);
    }
    let ids: Vec<_> = picked.iter().map(|&id| (id, None)).collect();
    vm::record_step_bindings(state, step.bind_as.as_deref(), &ids);
    Ok(match ids.is_empty() {
        true => StepExecOutcome::Declined,
        false => StepExecOutcome::Done,
    })
}

/// What's said with the question: what becomes of it, as the steps after it have it.
fn to_do(state: &GameState, step: &EffectStep, one: &Kept) -> About {
    let it = |s: &&EffectStep| match (&s.subject, &step.bind_as) {
        (Selector::Binding { name }, Some(picked)) => name == picked,
        _ => false,
    };
    let then = match vm::steps_at_hand(state).iter().find(it).map(|s| &s.op) {
        Some(EffectOp::DiscardThese) => " to be discarded",
        Some(EffectOp::Exile { .. }) => " to be exiled",
        Some(EffectOp::Move {
            to: Some(Zone::Library),
            ..
        }) => " to go into the library",
        _ => "",
    };
    About::Pick {
        what: one.word.clone(),
        then: then.to_string(),
    }
}
