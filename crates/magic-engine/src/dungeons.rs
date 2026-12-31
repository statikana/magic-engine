//! Dungeons and the initiative (CR 309, 701.49, 726). A dungeon is an emblem-like object in the
//! command zone whose abilities are its rooms, in order; `PlayerState::room` is the venture marker.

use magic_ir::dungeon::{DUNGEONS, Dungeon, UNDERCITY};
use magic_ir::{CardTypeMask, EffectStep};
use smallvec::SmallVec;

use crate::ask::{self, About, Stop};
use crate::effects::vm::{StepExecOutcome, resolve_target_players};
use crate::effects::zones_tokens;
use crate::events::{AtomicEventKind, emit_event};
use crate::id::{ObjectId, PlayerId};
use crate::state::{DirtyMask, GameState, PlayerState};

/// The dungeon this player is in, and its place in [`DUNGEONS`].
pub(crate) fn entered(state: &GameState, player: PlayerId) -> Option<(ObjectId, usize)> {
    let command = &state.player(player)?.command;
    command.iter().find_map(|&id| {
        let card = state.db().get(state.object(id)?.card_def)?;
        let face = card.faces.first()?;
        let is_dungeon = face.characteristics.types.contains(CardTypeMask::DUNGEON);
        let which = DUNGEONS.iter().position(|d| d.name == card.name);
        Some((id, which.filter(|_| is_dungeon)?))
    })
}

pub(crate) fn venture(
    state: &mut GameState,
    step: &EffectStep,
    undercity: bool,
) -> Result<StepExecOutcome, Stop> {
    for player in resolve_target_players(state, step) {
        if may_venture(state, player) {
            go_on(state, player, undercity)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

/// "Can't venture into the dungeon more than once each turn."
fn may_venture(state: &GameState, player: PlayerId) -> bool {
    let board = state.evaluate_board();
    let once = board.player(player).is_some_and(|p| p.ventures_once);
    !once || state.player(player).is_some_and(|p| !p.ventured_this_turn)
}

fn go_on(state: &mut GameState, player: PlayerId, undercity: bool) -> Result<(), Stop> {
    let room = state.player(player).map_or(0, |p| p.room);
    if let Some((_, which)) = entered(state, player) {
        let rooms = DUNGEONS[which].rooms;
        let next = rooms[usize::from(room)].leads_to;
        if !next.is_empty() {
            let names = next.iter().map(|&n| rooms[usize::from(n)].printed());
            let to = match next {
                [only] => *only,
                _ => next[ask::word(state, player, About::Room, names.collect())?],
            };
            enter(state, player, which, to);
            return Ok(());
        }
    }
    let which = if undercity {
        UNDERCITY
    } else {
        let names = DUNGEONS[..UNDERCITY].iter().map(|d| d.name.to_string());
        ask::word(state, player, About::Dungeon, names.collect())?
    };
    if let Some((id, done)) = entered(state, player) {
        complete(state, player, id, done);
    }
    bring(state, player, &DUNGEONS[which]);
    enter(state, player, which, 0);
    Ok(())
}

/// From outside the game into the command zone (CR 309.2a).
fn bring(state: &mut GameState, player: PlayerId, dungeon: &Dungeon) {
    zones_tokens::emblem(state, player, &[dungeon.text()]);
}

fn enter(state: &mut GameState, player: PlayerId, dungeon: usize, room: u8) {
    if let Some(p) = state.player_mut(player) {
        p.room = room;
        p.ventured_this_turn = true;
    }
    state.mark_dirty(DirtyMask::PLAYER_STATE);
    let entered = AtomicEventKind::DungeonRoomEntered {
        player,
        dungeon: dungeon as u8,
        room_index: room,
    };
    emit_event(state, entered);
}

pub(crate) fn completed(player: &PlayerState, name: &str) -> bool {
    let which = DUNGEONS
        .iter()
        .position(|d| d.name.eq_ignore_ascii_case(name));
    which.is_some_and(|n| player.dungeons_completed & (1 << n) != 0)
}

/// CR 309.7.
fn complete(state: &mut GameState, player: PlayerId, id: ObjectId, which: usize) {
    if let Some(p) = state.player_mut(player) {
        p.command.retain(|c| *c != id);
        p.dungeons_completed |= 1 << which;
        p.room = 0;
    }
    state.remove_object(id);
    state.mark_dirty(DirtyMask::PLAYER_STATE);
    let dungeon = which as u8;
    emit_event(state, AtomicEventKind::DungeonCompleted { player, dungeon });
}

/// In the last room, and none of its abilities is still to come (CR 309.6).
pub(crate) fn complete_finished(state: &mut GameState) -> bool {
    let players: SmallVec<[PlayerId; 4]> = state.players().iter().map(|p| p.id).collect();
    let mut any = false;
    for player in players {
        let Some((id, which)) = entered(state, player) else {
            continue;
        };
        let room = state.player(player).map_or(0, |p| p.room);
        let last = DUNGEONS[which].rooms[usize::from(room)].leads_to.is_empty();
        let to_come =
            state.pending_triggers().iter().any(|t| t.source == id) || state.stack().contains(&id);
        if last && !to_come {
            complete(state, player, id, which);
            any = true;
        }
    }
    any
}

pub(crate) fn take_initiative(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    if let Some(&player) = resolve_target_players(state, step).first() {
        emit_event(state, AtomicEventKind::TookInitiative { player });
    }
    Ok(StepExecOutcome::Done)
}
