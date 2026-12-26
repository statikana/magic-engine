//! What a game looks like, without the bookkeeping around it: to tell whether something that
//! resolved did anything at all. `every-card` (magic-cli) looks for abilities that never do.

use std::fmt::Write;

use crate::id::ObjectId;
use crate::state::{GameState, GameStateSnapshot, StackEntryKind};
use magic_ir::{CardDefId, Zone};

/// Everything but the stack, whose turn it is to speak, and what's only counted or remembered.
/// `spell` is a card that is resolving: that it goes to the graveyard isn't its effect.
pub fn world(state: &GameState, spell: Option<CardDefId>) -> String {
    // Written out, so a new part of the state has to be sorted into one or the other.
    let GameStateSnapshot {
        config: _,
        rng: _,
        objects,
        rare_states,
        object_counters,
        mut players,
        stack: _,
        stack_entries,
        turn_number,
        active_player: _,
        priority_player: _,
        phase,
        decision: _,
        next_timestamp: _,
        event_seq: _,
        layer_rev: _,
        dirty_since_eval: _,
        pending_replacement: _,
        prevention_shields,
        next_shield_id: _,
        damage_cant_be_prevented_this_turn,
        combat_damage_cant_be_prevented_this_turn,
        event_log: _,
        event_action_depth: _,
        defer_flush: _,
        batch_lki_scopes: _,
        turn_history: _,
        batch_triggered_keys: _,
        pending_triggers: _,
        delayed_triggers,
        pending_reflexive_triggers: _,
        stack_trigger_meta: _,
        pending_trigger_order: _,
        triggered_once_this_turn: _,
        do_this_once_taken_this_turn: _,
        next_trigger_order: _,
        next_delayed_id: _,
        inline_mana_depth: _,
        monarch,
        day_night,
        casting: _,
        pending_prompt: _,
        pending_land_play: _,
        mana_riders,
        combat,
        resolution_frames: _,
        lki_records: _,
        next_stack_id: _,
        next_prompt_id: _,
        continuous_effects,
        player_continuous_effects,
        resolution_vms: _,
        mulligan_bottom_remaining: _,
        passed_priority_mask: _,
        last_normal_turn_player: _,
        additional_combat_phases,
        additional_main_after_combat,
        combat_phases_this_turn: _,
        turn_serial: _,
        initiative,
        next_continuous_effect_id: _,
        pending_replacement_resume: _,
        pending_sba_batch: _,
        pending_sba_in_cleanup: _,
        rare_turn_state,
    } = state.to_snapshot();
    let gone = |id: ObjectId| {
        state.object(id).is_none_or(|o| {
            o.zone == Zone::Stack
                || (Some(o.card_def) == spell && matches!(o.zone, Zone::Graveyard | Zone::Exile))
        })
    };
    let mut out = String::new();
    for p in &mut players {
        for zone in [&mut p.graveyard, &mut p.exile] {
            zone.retain(|&id| !gone(id));
        }
        let _ = writeln!(out, "{p:?}");
    }
    let ids = players.iter().flat_map(|p| {
        let zones = [&p.battlefield, &p.graveyard, &p.exile, &p.hand, &p.command];
        zones.into_iter().flatten().copied()
    });
    for id in ids.collect::<Vec<_>>() {
        let _ = writeln!(
            out,
            "{:?} {:?} {:?}",
            state.object(id),
            state.rare(id),
            state.counters(id)
        );
    }
    let _ = (objects, rare_states, object_counters);
    // What another spell on the stack was turned into, or aimed at.
    for e in &stack_entries {
        if let StackEntryKind::Spell { object } = e.kind
            && state.object(object).map(|o| o.card_def) != spell
        {
            let _ = writeln!(out, "{:?} {:?} {:?}", e.id, e.controller, e.targets);
        }
    }
    let _ = write!(
        out,
        "{turn_number} {phase:?} {prevention_shields:?} {damage_cant_be_prevented_this_turn} \
         {combat_damage_cant_be_prevented_this_turn} {delayed_triggers:?} {monarch:?} \
         {day_night:?} {mana_riders:?} {combat:?} {continuous_effects:?} \
         {player_continuous_effects:?} {additional_combat_phases} {additional_main_after_combat} \
         {initiative:?} {rare_turn_state:?}"
    );
    out
}
