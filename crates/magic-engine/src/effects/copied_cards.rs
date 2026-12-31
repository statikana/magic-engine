//! Copies of cards that can be cast (CR 707.12). Each one is made in the zone its card is in, and is
//! gone when it isn't cast (CR 704.5e): like a token, it's no card.

use magic_ir::{EffectStep, SelectionMod, Zone, ZoneMask};

use super::StepExecOutcome;
use super::vm;
use crate::ask::{About, Stop};
use crate::id::{ObjectId, PlayerId};
use crate::state::{DirtyMask, GameObject, GameState, ObjectFlags};

pub(crate) fn exec(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
) -> Result<StepExecOutcome, Stop> {
    let who = vm::resolve_step_actor(state, step);
    let cards = vm::resolve_selector_objects(state, &step.subject);
    let cards = match cards.is_empty() {
        true => cards,
        false => vm::choose(state, cards, select, (who, About::Copy), ZoneMask::EXILE)?,
    };
    let each = vm::resolve_step_amount(state, step, 1).max(0);
    let mut copies = Vec::new();
    for card in cards {
        for _ in 0..each {
            copies.extend(copy(state, who, card).map(|id| (id, None)));
        }
    }
    vm::record_step_bindings(state, step.bind_as.as_deref(), &copies);
    Ok(StepExecOutcome::Done)
}

fn copy(state: &mut GameState, who: PlayerId, card: ObjectId) -> Option<ObjectId> {
    let object = state.object(card)?;
    let (def, zone) = (object.card_def, object.zone);
    if !matches!(zone, Zone::Exile | Zone::Graveyard | Zone::Hand) {
        return None;
    }
    let now = state.allocate_timestamp();
    let copy = GameObject::new(def, who, zone, now, ObjectFlags::IS_TOKEN);
    let copy = state.insert_object(copy, None);
    let player = state.player_mut(who)?;
    match zone {
        Zone::Graveyard => player.graveyard.push(copy),
        Zone::Hand => player.hand.push(copy),
        _ => player.exile.push(copy),
    }
    state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::EXILE | DirtyMask::GRAVEYARDS);
    Some(copy)
}
