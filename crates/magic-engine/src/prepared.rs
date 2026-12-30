//! Preparation cards (CR 723). While a permanent is prepared there's a copy of its prepare spell in exile,
//! and whoever controls the permanent may cast that copy.
//!
//! The copy is like a token: it isn't a card. `created_by_source` says which permanent it belongs to, and
//! it's marked `PREPARED` itself, so that it can be told apart as a prepare spell on the stack too.

use std::sync::Arc;

use magic_ir::{CardDefId, CardLayout, Zone};
use smallvec::SmallVec;

use crate::effects::vm::{StepExecOutcome, append_step_binding, resolve_selector_objects};
use crate::id::{ObjectId, PlayerId};
use crate::state::{CopiableState, DirtyMask, GameObject, GameState, ObjectFlags, RareObjectState};

/// Its prepare spell, by the card that has it. A copy of something prepared has one too, and something face
/// down doesn't (CR 723.2a, 723.3c).
fn spell_of(state: &GameState, permanent: ObjectId) -> Option<CardDefId> {
    if state.object(permanent)?.is_face_down() {
        return None;
    }
    let (card, _) = crate::faces::shown(state, permanent)?;
    let has = |c: &magic_ir::CardDef| c.layout == CardLayout::Prepare && c.faces.len() > 1;
    state.db().get(card).is_some_and(has).then_some(card)
}

fn is_prepared(state: &GameState, permanent: ObjectId) -> bool {
    state.object(permanent).is_some_and(|o| {
        o.zone == Zone::Battlefield && !o.is_phased_out() && o.flags.contains(ObjectFlags::PREPARED)
    })
}

/// It's a prepare spell, in exile or on the stack.
pub(crate) fn is_copy(state: &GameState, id: ObjectId) -> bool {
    state.object(id).is_some_and(|o| {
        let there = matches!(o.zone, Zone::Exile | Zone::Stack);
        there && o.is_token() && o.flags.contains(ObjectFlags::PREPARED)
    })
}

/// The permanent this is the prepare spell of, for as long as that's there and prepared.
pub(crate) fn belongs_to(state: &GameState, copy: ObjectId) -> Option<ObjectId> {
    if !is_copy(state, copy) {
        return None;
    }
    let permanent = state.rare(copy)?.created_by_source?;
    is_prepared(state, permanent).then_some(permanent)
}

fn copy_of(state: &GameState, permanent: ObjectId) -> Option<ObjectId> {
    let exiled = state.players().iter().flat_map(|p| p.exile.iter());
    let mut exiled = exiled.copied();
    exiled.find(|&id| belongs_to(state, id) == Some(permanent))
}

/// It becomes prepared, if it has a prepare spell and isn't prepared yet (CR 723.3a).
pub(crate) fn prepare(state: &mut GameState, permanent: ObjectId) -> bool {
    if is_prepared(state, permanent) || spell_of(state, permanent).is_none() {
        return false;
    }
    let Some(object) = state.object_mut(permanent) else {
        return false;
    };
    object.flags.insert(ObjectFlags::PREPARED);
    state.mark_dirty(DirtyMask::DESIGNATIONS);
    put_in_exile(state, permanent);
    true
}

/// The copy, when it becomes prepared or phases in prepared (CR 723.3c). It has nothing of what a copy of the
/// permanent is except.
pub(crate) fn put_in_exile(state: &mut GameState, permanent: ObjectId) {
    if !is_prepared(state, permanent) || copy_of(state, permanent).is_some() {
        return;
    }
    let Some(card) = spell_of(state, permanent) else {
        return;
    };
    let board = state.evaluate_board().get(permanent).map(|e| e.controller);
    let Some(player) = board.or(state.object(permanent).map(|o| o.controller)) else {
        return;
    };
    let only_the_spell = CopiableState {
        card_def: card,
        face_index: Some(1),
        fused: false,
        prototyped: false,
        merged_components: SmallVec::new(),
        except: None,
        modifications: None,
    };
    let rare = RareObjectState {
        created_by_source: Some(permanent),
        copiable: Some(Arc::new(only_the_spell)),
        ..Default::default()
    };
    let flags = ObjectFlags::IS_TOKEN | ObjectFlags::PREPARED;
    let now = state.allocate_timestamp();
    let copy = GameObject::new(card, player, Zone::Exile, now, flags);
    let copy = state.insert_object(copy, Some(Arc::new(rare)));
    if let Some(p) = state.player_mut(player) {
        p.exile.push(copy);
    }
    state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::EXILE);
}

/// It isn't prepared any more, so the copy in exile is gone (CR 723.3b, 723.3c). One that's on the stack
/// stays there.
pub(crate) fn unprepare(state: &mut GameState, permanent: ObjectId) -> bool {
    if !is_prepared(state, permanent) {
        return false;
    }
    if let Some(copy) = copy_of(state, permanent) {
        for seat in 0..state.players().len() {
            if let Some(p) = state.player_mut(PlayerId(seat as u8)) {
                p.exile.retain(|&id| id != copy);
            }
        }
        let _ = state.remove_object(copy);
        state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::EXILE);
    }
    if let Some(object) = state.object_mut(permanent) {
        object.flags.remove(ObjectFlags::PREPARED);
    }
    state.mark_dirty(DirtyMask::DESIGNATIONS);
    true
}

/// "Becomes prepared" and "becomes unprepared".
pub(crate) fn exec(
    state: &mut GameState,
    step: &magic_ir::EffectStep,
    prepared: bool,
) -> StepExecOutcome {
    for id in resolve_selector_objects(state, &step.subject) {
        let did = if prepared {
            prepare(state, id)
        } else {
            unprepare(state, id)
        };
        if did {
            append_step_binding(state, step.bind_as.as_deref(), id, None);
        }
    }
    StepExecOutcome::Done
}
