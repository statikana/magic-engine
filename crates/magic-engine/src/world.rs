//! What a game looks like, without the bookkeeping around it: to tell whether something that
//! resolved did anything at all, and whether a game goes as it went before. For the tools in
//! magic-cli (`every-card`, `against-forge`).

use std::fmt::Write;

use crate::action::TargetRef;
use crate::id::ObjectId;
use crate::state::{GameState, GameStateSnapshot, StackEntryKind};
use magic_ir::{CardDefId, Zone};

/// What's printed on it, or what it's a copy of. A token's is without "Token".
pub fn name(state: &GameState, id: ObjectId) -> String {
    let Some(o) = state.object(id) else {
        return "something that's gone".into();
    };
    if o.is_face_down() {
        return "face down".into();
    }
    let rare = state.rare(id);
    if let Some(t) = rare.and_then(|r| r.token_spec.as_ref()) {
        let name = t.name.trim_end_matches(" Token");
        return if name.is_empty() { "nameless" } else { name }.to_string();
    }
    // "Except its name is ..."
    let copy = rare.and_then(|r| r.copiable.as_ref()?.modifications.as_ref());
    if let Some(other) = copy.and_then(|m| m.override_name.as_ref()) {
        return other.clone();
    }
    let (card, side) = crate::faces::shown(state, id).unwrap_or((o.card_def, 0));
    state.db().get(card).map_or_else(String::new, |c| {
        let up = c.faces.get(usize::from(side));
        up.or(c.faces.first())
            .map_or(&c.name, |f| &f.name)
            .to_string()
    })
}

/// What is on the table, in hands and so on, a line for each thing, in words that stay the same when
/// the engine keeps track of it another way.
pub fn seen(state: &GameState) -> Vec<String> {
    let db = state.db();
    let board = state.evaluate_board();
    let named = |ids: &[ObjectId]| {
        let names: Vec<String> = ids.iter().map(|&i| name(state, i)).collect();
        names.join(", ")
    };
    let phase = format!("turn {} {:?}", state.turn_number(), state.phase());
    let mut out = vec![phase];
    for p in state.players() {
        let who = p.id.0;
        out.push(format!("{who} life {}", p.life));
        let counted = [
            ("poison", p.poison),
            ("energy", p.energy),
            ("experience", p.experience),
            ("rad", p.rad),
        ];
        for (what, n) in counted.iter().filter(|c| c.1 > 0) {
            out.push(format!("{who} {what} {n}"));
        }
        if p.lost {
            out.push(format!("{who} lost"));
        }
        if p.mana_pool.iter().any(|&n| n > 0) {
            out.push(format!("{who} mana {:?}", p.mana_pool));
        }
        // Its order is a secret, but it's part of what happened.
        let order = named(&p.library)
            .bytes()
            .fold(0_u32, |h, b| h.wrapping_mul(16_777_619) ^ u32::from(b));
        out.push(format!("{who} library {} ({order:x})", p.library.len()));
        for (zone, ids) in [
            ("hand", &p.hand),
            ("graveyard", &p.graveyard),
            ("exile", &p.exile),
            ("command", &p.command),
        ] {
            out.extend(
                ids.iter()
                    .map(|&i| format!("{who} {zone}: {}", name(state, i))),
            );
        }
        for &id in &p.battlefield {
            let (Some(o), Some(e)) = (state.object(id), board.get(id)) else {
                continue;
            };
            let mut s = format!("{} table: {}", e.controller.0, name(state, id));
            if e.controller != o.owner {
                let _ = write!(s, " (owned by {})", o.owner.0);
            }
            if let Some(pt) = e.pt {
                let _ = write!(s, " {}/{}", pt.power, pt.toughness);
            }
            let kinds = e.subtypes.iter().filter_map(|&t| db.subtype_name(t));
            let mut kinds: Vec<&str> = kinds.collect();
            kinds.sort_unstable();
            let _ = write!(
                s,
                " {:?} {:?} {:?} {}",
                e.supertypes,
                e.types,
                e.colors,
                kinds.join(" ")
            );
            let has = e.keywords.iter().filter_map(|&k| db.keyword_name(k));
            let mut has: Vec<String> = has.map(str::to_lowercase).collect();
            has.sort();
            has.dedup();
            let _ = write!(s, " [{}]", has.join(", "));
            let mut counters: Vec<_> = state.counters(id).iter().filter(|c| c.1 > 0).collect();
            counters.sort_by_key(|c| db.counter_name(c.0));
            for (kind, n) in counters {
                let _ = write!(s, " {n} {}", db.counter_name(*kind).unwrap_or("?"));
            }
            if o.damage_marked > 0 {
                let _ = write!(s, " damage {}", o.damage_marked);
            }
            if o.flags.contains(crate::state::ObjectFlags::TAPPED) {
                s += " tapped";
            }
            if o.is_phased_out() {
                s += " phased out";
            }
            if let Some(on) = o.attached_to {
                let _ = write!(s, " on {}", name(state, on));
            }
            out.push(s);
        }
    }
    for (i, e) in state.stack_entries().iter().enumerate() {
        let what = match &e.kind {
            StackEntryKind::Spell { object } => name(state, *object),
            StackEntryKind::Activated {
                lki, ability_idx, ..
            } => format!("ability {ability_idx} of {}", lki.name),
            StackEntryKind::Triggered {
                lki, ability_idx, ..
            } => format!("trigger {ability_idx} of {}", lki.name),
        };
        let at: Vec<String> = e.targets.iter().map(|t| target(state, t)).collect();
        let (who, at, x) = (e.controller.0, at.join(", "), e.x_value);
        out.push(format!("stack {i}: {what} by {who} at [{at}] x {x}"));
    }
    out
}

fn target(state: &GameState, t: &TargetRef) -> String {
    match t {
        TargetRef::Object { id } => name(state, *id),
        TargetRef::Player { id } => format!("player {}", id.0),
        TargetRef::Stack { id } => {
            let all = state.stack_entries();
            let at = all.iter().position(|e| e.id == *id);
            at.map_or("a spell that's gone".into(), |i| format!("stack {i}"))
        }
    }
}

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
        arrivals: _,
        turn_history: _,
        batch_triggered_keys: _,
        pending_triggers: _,
        delayed_triggers,
        pending_reflexive_triggers: _,
        mana_to_choose: _,
        miracles: _,
        stack_trigger_meta: _,
        pending_trigger_order: _,
        triggered_once_this_turn: _,
        do_this_once_taken_this_turn: _,
        ability_past: _,
        next_trigger_order: _,
        next_delayed_id: _,
        inline_mana_depth: _,
        monarch,
        blessed,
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
        asking: _,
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
         {combat_damage_cant_be_prevented_this_turn} {delayed_triggers:?} {monarch:?} {blessed:?} \
         {day_night:?} {mana_riders:?} {combat:?} {continuous_effects:?} \
         {player_continuous_effects:?} {additional_combat_phases} {additional_main_after_combat} \
         {initiative:?} {rare_turn_state:?}"
    );
    out
}
