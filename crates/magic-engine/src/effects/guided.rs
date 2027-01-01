//! What a player carries out by hand for an ability the compiler doesn't know
//! ([`crate::action::ChoiceRequest::GuidedResolution`], casual tables only). Each operation goes
//! through the same replacement and event code as an automatic one, so triggers and static
//! abilities still see it.

use magic_ir::Zone;

use crate::action::GuidedOp;
use crate::ask::{self, Stop};
use crate::effects::vm::{StepExecOutcome, vm_controller, vm_source};
use crate::effects::{counters_mods, damage_life, library_hand, zones_tokens};
use crate::events::{AtomicEventKind, emit_event};
use crate::state::{DirtyMask, GameState, ObjectFlags};
use crate::zones;

/// Asks what `text` did, and does that.
pub(crate) fn do_by_hand(state: &mut GameState, text: String) -> Result<StepExecOutcome, Stop> {
    for op in ask::by_hand(state, text)? {
        do_one(state, op)?;
    }
    Ok(StepExecOutcome::Done)
}

fn do_one(state: &mut GameState, op: GuidedOp) -> Result<(), Stop> {
    let controller = vm_controller(state);
    let source = vm_source(state);
    match op {
        GuidedOp::Draw { player, count } => library_hand::draw(state, player, count, false, None)?,
        GuidedOp::Life { player, delta } if delta >= 0 => {
            damage_life::gain_life(state, player, delta as u32, source)?;
        }
        GuidedOp::Life { player, delta } => {
            damage_life::lose_life(state, player, delta.unsigned_abs());
        }
        GuidedOp::Damage { target, amount } => {
            damage_life::deal(state, vec![(source, target, amount)], false, false)?;
        }
        GuidedOp::Mill { player, count } => {
            for id in library_hand::top_cards(state, player, count as usize) {
                library_hand::place(state, id, Zone::Graveyard, Default::default())?;
            }
        }
        GuidedOp::Counter {
            object,
            ref counter,
            delta,
        } => {
            let Some(counter) = state.db().counter_id(counter) else {
                return Ok(());
            };
            if state.object(object).is_none() {
                return Ok(());
            }
            let n = delta.unsigned_abs();
            if delta < 0 {
                counters_mods::take_counters(state, object, counter, n, controller);
            } else {
                counters_mods::add_counters(state, object, counter, n, controller)?;
            }
        }
        GuidedOp::SetTapped { object, tapped } => {
            let there = state.object_mut(object);
            if let Some(o) = there.filter(|o| o.zone == Zone::Battlefield)
                && o.flags.contains(ObjectFlags::TAPPED) != tapped
            {
                o.flags.set(ObjectFlags::TAPPED, tapped);
                state.mark_dirty(DirtyMask::TAPPED);
                emit_event(
                    state,
                    AtomicEventKind::TapStateChanged {
                        object,
                        now_tapped: tapped,
                        actor: Some(controller),
                    },
                );
            }
        }
        GuidedOp::Token {
            ref name,
            power,
            toughness,
            count,
        } => {
            let token = magic_ir::TokenSpec {
                name: name.clone(),
                power,
                toughness,
                colors: magic_ir::ColorMask::empty(),
                types: magic_ir::CardTypeMask::CREATURE,
                supertypes: magic_ir::SupertypeMask::empty(),
                subtypes: Default::default(),
                type_line: format!("Token Creature — {name}"),
                keywords: Default::default(),
                tapped: false,
                quoted_abilities: Vec::new(),
                legendary: false,
                other_side: None,
            };
            let opts = zones::CreateTokenOptions {
                created_by_source: source,
                owner: Some(controller),
                ..Default::default()
            };
            let count = count.min(100);
            zones_tokens::create_tokens(state, controller, Some(token), count, opts, None)?;
        }
        GuidedOp::Move { object, to } => {
            if state.object(object).is_none_or(|o| o.zone == to) {
                return Ok(());
            }
            let opts = zones::MoveRawOptions {
                controller: (to == Zone::Battlefield).then_some(controller),
                ..Default::default()
            };
            library_hand::place(state, object, to, opts)?;
        }
    }
    Ok(())
}
