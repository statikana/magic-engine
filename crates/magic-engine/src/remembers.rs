//! What an ability knows of its own past: how often it has resolved this turn, and which of its modes
//! were chosen ("choose one that hasn't been chosen"). It's about this object only: once it has left and
//! come back it's a new one, and nothing has been chosen (CR 400.7, 700.2).

use magic_ir::{ModalDef, NotAgain};
use serde::{Deserialize, Serialize};

use crate::id::{ObjectId, StackItemId};
use crate::state::{GameState, StackEntry, StackEntryKind};
use crate::triggers::TriggerSourceKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Which {
    Activated(usize),
    Triggered(TriggerSourceKind),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbilityPast {
    pub of: ObjectId,
    pub which: Which,
    /// How often it has resolved this turn.
    pub resolved: u16,
    /// Its modes, a bit for each.
    pub chosen_this_turn: u32,
    pub chosen: u32,
}

/// The ability that's there on the stack.
pub(crate) fn which(state: &GameState, item: StackItemId) -> Option<(ObjectId, Which)> {
    let entry = state.stack_entries().iter().find(|e| e.id == item)?;
    of_entry(state, entry)
}

fn of_entry(state: &GameState, entry: &StackEntry) -> Option<(ObjectId, Which)> {
    match &entry.kind {
        StackEntryKind::Spell { .. } => None,
        StackEntryKind::Activated {
            source,
            ability_idx,
            ..
        } => Some((*source, Which::Activated(*ability_idx))),
        StackEntryKind::Triggered { source, .. } => {
            let kind = state.stack_trigger_meta(entry.id)?.kind;
            Some((*source, Which::Triggered(kind)))
        }
    }
}

fn past<'a>(state: &'a GameState, of: ObjectId, which: &Which) -> Option<&'a AbilityPast> {
    let mut all = state.ability_past().iter();
    all.find(|p| p.of == of && p.which == *which)
}

fn past_mut(state: &mut GameState, of: ObjectId, which: Which) -> &mut AbilityPast {
    let all = state.ability_past_mut();
    let at = all.iter().position(|p| p.of == of && p.which == which);
    let at = at.unwrap_or_else(|| {
        all.push(AbilityPast {
            of,
            which,
            resolved: 0,
            chosen_this_turn: 0,
            chosen: 0,
        });
        all.len() - 1
    });
    &mut all[at]
}

/// The modes it can't choose any more.
pub(crate) fn taken(state: &GameState, modal: &ModalDef, of: ObjectId, which: &Which) -> u32 {
    let Some(for_how_long) = modal.not_again else {
        return 0;
    };
    past(state, of, which).map_or(0, |p| match for_how_long {
        NotAgain::ThisTurn => p.chosen_this_turn,
        NotAgain::Ever => p.chosen,
    })
}

pub(crate) fn chose(state: &mut GameState, item: StackItemId, modes: &[u16]) {
    let Some((of, which)) = which(state, item) else {
        return;
    };
    let past = past_mut(state, of, which);
    for mode in modes {
        let bit = 1u32.checked_shl(u32::from(*mode)).unwrap_or(0);
        past.chosen_this_turn |= bit;
        past.chosen |= bit;
    }
}

/// It starts to resolve. This time counts, too.
pub(crate) fn resolves(state: &mut GameState, item: StackItemId) {
    if let Some((of, which)) = which(state, item) {
        past_mut(state, of, which).resolved += 1;
    }
}

/// How often what's resolving now has resolved this turn.
pub(crate) fn times(state: &GameState, entry: &StackEntry) -> u16 {
    of_entry(state, entry)
        .and_then(|(of, which)| past(state, of, &which))
        .map_or(0, |p| p.resolved)
}

pub(crate) fn turn_ends(state: &mut GameState) {
    let all = state.ability_past_mut();
    all.retain(|p| p.chosen != 0);
    for past in all {
        past.resolved = 0;
        past.chosen_this_turn = 0;
    }
}
