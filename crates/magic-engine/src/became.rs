//! What a card became when it moved. It's a new object then and nobody finds it any more (CR 400.7),
//! except the ability whose event, cost or effect moved it, and only where everybody can see it
//! (CR 400.7e, f and j).

use magic_ir::Zone;

use crate::id::{ObjectId, StackItemId};
use crate::state::{GameState, ObjectFlags};

/// An object, and what it is after its next move.
pub(crate) type Became = (ObjectId, ObjectId);

fn is_public(zone: Zone) -> bool {
    !matches!(zone, Zone::Hand | Zone::Library)
}

/// A card keeps its slot when it moves. A token's slot is free afterwards, for something else.
pub(crate) fn next(state: &GameState, id: ObjectId) -> Option<ObjectId> {
    if state.object(id).is_some() {
        return None;
    }
    let next = ObjectId {
        generation: id.generation + 1,
        ..id
    };
    let other = ObjectFlags::IS_TOKEN | ObjectFlags::IS_EMBLEM;
    let found = state.object(next)?;
    (is_public(found.zone) && !found.flags.intersects(other)).then_some(next)
}

/// Paying for something has just moved these.
pub(crate) fn by_cost(state: &GameState, ids: impl Iterator<Item = ObjectId>) -> Vec<Became> {
    let mut out = Vec::new();
    for id in ids {
        if let Some(new) = next(state, id)
            && !out.contains(&(id, new))
        {
            out.push((id, new));
        }
    }
    out
}

/// What this ability knows from the start: what paying for it moved, what the ability that set it up
/// had moved, and what its event did.
pub(crate) fn from_the_start(state: &GameState, item: StackItemId) -> Vec<Became> {
    let entry = state.stack_entries().iter().find(|e| e.id == item);
    let mut out = entry.map_or_else(Vec::new, |e| e.choices.became.clone());
    let Some(meta) = state.stack_trigger_meta(item) else {
        return out;
    };
    let Some(left) = &meta.event_lki else {
        return out;
    };
    if let Some(new) = meta.event_object.filter(|new| *new != left.object_id) {
        out.push((left.object_id, new));
    }
    // An Aura goes to the graveyard when what it's on has left (CR 704.5m).
    let auras = left.attached_ids.iter().filter_map(|&aura| {
        let new = next(state, aura)?;
        let there = state.object(new)?.zone == Zone::Graveyard;
        there.then_some((aura, new))
    });
    out.extend(auras);
    out
}

/// The ability that's resolving has moved this.
pub(crate) fn note(state: &mut GameState, old: ObjectId, new: ObjectId, to: Zone) {
    if old != new
        && is_public(to)
        && let Some(vm) = state.resolution_vms_mut().last_mut()
    {
        vm.became.push((old, new));
    }
}

/// What this is by now, for the ability that's resolving.
pub(crate) fn now(state: &GameState, mut id: ObjectId) -> ObjectId {
    let Some(vm) = state.resolution_vms().last() else {
        return id;
    };
    while state.object(id).is_none()
        && let Some((_, new)) = vm.became.iter().find(|(old, _)| *old == id)
    {
        id = *new;
    }
    id
}
