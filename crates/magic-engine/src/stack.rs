use std::borrow::Cow;
use std::sync::Arc;

use magic_ir::{
    AbilityDef, CardTypeMask, CounterReplacementZone, EffectStep, ModalDef, TargetSpec, Zone,
};
use serde::{Deserialize, Serialize};

use crate::action::{DecisionState, TargetRef};
use crate::ask::{self, About, Stop};
use crate::casting::prepare_next_untargeted_stack_trigger;
use crate::effects::{FrameOutcome, begin_guided_resolution_frame, begin_resolution_frame};
use crate::eval::{BoardView, EvalContext};
use crate::events::{AtomicEventKind, emit_event};
use crate::faces::{
    active_abilities_for_object, active_face_view, active_stack_spell_ability,
    face_opts_for_object, resolve_object_faces,
};
use crate::id::{ObjectId, PlayerId, StackItemId};
use crate::legality::resolve_activated_abilities;
use crate::sba::check_sbas;
use crate::state::{
    BUYBACK, DirtyMask, EngineError, GameObject, GameState, LkiSnapshot, MergedComponent,
    ObjectFlags, RareObjectState, ReplacementResumeHook, ResolutionBinding, StackChoices,
    StackEntry, StackEntryKind, TOKEN_CARD_DEF_ID,
};
use crate::targets::{
    TargetRevalidation, TargetSourceInfo, build_stack_entry_target_source_info,
    is_target_legal_for_spec, legal_targets_for_spec, revalidate_targets,
};
use crate::triggers::{
    StackTriggerMeta, flush_triggers, trigger_intervening_if_holds_on_resolution,
};
use crate::zones::{
    MoveObjectOutcome, MoveRawOptions, ZonePosition, create_token_copy_raw, move_object,
};

/// Resolves the top item of the stack (`CR 608.2`), keeping it on `state.stack` until resolution
/// finishes (`CR 608.2n`). Returns `Ok(true)` if the item finished resolving or fizzled, or `Ok(false)`
/// if the stack was empty or resolution paused on a prompt/replacement/game-over.
pub fn resolve_top_of_stack(state: &mut GameState) -> Result<bool, EngineError> {
    let Some(entry) = state.stack_entries().last().cloned() else {
        return Ok(false);
    };
    let stack_id = entry.id;

    // 1. CR 603.4: Intervening-if check on triggered ability resolution.
    if matches!(entry.kind, StackEntryKind::Triggered { .. })
        && !entry.choices.resolution_started
        && !trigger_intervening_if_holds_on_resolution(state, stack_id)
    {
        remove_stack_entry_by_id(state, stack_id);
        state.remove_stack_trigger_meta(stack_id);
        let _ = check_sbas(state)?;
        flush_triggers(state);
        let _ = prepare_next_untargeted_stack_trigger(state)?;
        return Ok(true);
    }

    // 2. CR 608.2b: Target revalidation upon resolution (skip if already started).
    if !entry.targets.is_empty() && !entry.choices.resolution_started {
        let (specs, chosen_by_spec, reval) = recheck_targets(state, &entry);
        match reval {
            TargetRevalidation::AllLegal => {}
            TargetRevalidation::AllIllegal => {
                // CR 702.103e: Bestow aura spell whose target became illegal resolves as a creature.
                if entry.choices.bestowed {
                    if let Some(pos) = state.stack_entries().iter().position(|e| e.id == stack_id) {
                        state.stack_entries_mut()[pos].choices.bestowed = false;
                        state.stack_entries_mut()[pos].targets.clear();
                        state.stack_entries_mut()[pos]
                            .choices
                            .targets_by_spec
                            .clear();
                    }
                    if let StackEntryKind::Spell { object } = entry.kind
                        && let Some(obj) = state.object_mut(object)
                    {
                        obj.flags.remove(ObjectFlags::BESTOWED);
                    }
                    state.mark_dirty(DirtyMask::DESIGNATIONS);
                } else if entry.choices.mutating {
                    // CR 702.140b: Mutate spell whose target became illegal resolves as a regular creature.
                    if let Some(pos) = state.stack_entries().iter().position(|e| e.id == stack_id) {
                        state.stack_entries_mut()[pos].choices.mutating = false;
                        state.stack_entries_mut()[pos].choices.mutate_target = None;
                        state.stack_entries_mut()[pos].targets.clear();
                        state.stack_entries_mut()[pos]
                            .choices
                            .targets_by_spec
                            .clear();
                    }
                    state.mark_dirty(DirtyMask::DESIGNATIONS);
                } else if resolves_anyway(state, &entry)? {
                    filter_illegal_targets_on_entry(state, stack_id, &specs, &chosen_by_spec);
                } else {
                    if !fizzle_stack_entry(state, &entry)? {
                        return Ok(false);
                    }
                    let _ = check_sbas(state)?;
                    flush_triggers(state);
                    let _ = prepare_next_untargeted_stack_trigger(state)?;
                    return Ok(true);
                }
            }
            TargetRevalidation::PartiallyIllegal { .. } => {
                filter_illegal_targets_on_entry(state, stack_id, &specs, &chosen_by_spec);
            }
        }
    }

    // Reload potentially updated entry and mark resolution_started = true.
    if let Some(pos) = state.stack_entries().iter().position(|e| e.id == stack_id) {
        let choices = &mut state.stack_entries_mut()[pos].choices;
        if !std::mem::replace(&mut choices.resolution_started, true) {
            crate::remembers::resolves(state, stack_id);
        }
    }
    let Some(entry) = state
        .stack_entries()
        .iter()
        .find(|e| e.id == stack_id)
        .cloned()
    else {
        return Ok(false);
    };

    // CR 702.131a: a spell with ascend.
    if let StackEntryKind::Spell { object } = entry.kind {
        let def = state.object(object).map(|o| o.card_def);
        let face = def.and_then(|def| {
            let faces = &state.db().get(def)?.faces;
            faces.get(usize::from(entry.choices.face_index))
        });
        let instant = CardTypeMask::INSTANT | CardTypeMask::SORCERY;
        let ascends = face.is_some_and(|f| {
            f.characteristics.types.intersects(instant)
                && crate::faces::face_has_keyword(state.db(), f, "ascend")
        });
        if ascends {
            crate::sba::get_citys_blessing(state, entry.controller);
        }
    }

    // 3. Gather EffectSteps, initial bindings, and optional guided fallback.
    let (steps, initial_bindings, guided_text, source_opt, source_lki) =
        extract_resolution_payload(state, &entry)?;

    if let Some((source_obj, text)) = guided_text {
        if state.config().allow_guided_fallback {
            match begin_guided_resolution_frame(
                state,
                stack_id,
                entry.controller,
                source_obj,
                text,
            )? {
                FrameOutcome::Completed => {}
                FrameOutcome::Paused { .. }
                | FrameOutcome::Casting
                | FrameOutcome::GameOver { .. } => return Ok(false),
            }
        } else {
            return Err(EngineError::NotImplemented(
                "unsupported ability without allow_guided_fallback",
            ));
        }
    } else if !steps.is_empty() {
        let targets_by_spec = if !entry.choices.targets_by_spec.is_empty() {
            entry.choices.targets_by_spec.clone()
        } else if !entry.targets.is_empty() {
            vec![entry.targets.clone()]
        } else {
            Vec::new()
        };
        match begin_resolution_frame(
            state,
            stack_id,
            entry.controller,
            source_opt,
            source_lki,
            entry.x_value,
            entry.targets.clone(),
            targets_by_spec,
            entry.choices.divisions.clone(),
            steps,
            initial_bindings,
        )? {
            FrameOutcome::Completed => {}
            FrameOutcome::Paused { .. } | FrameOutcome::Casting | FrameOutcome::GameOver { .. } => {
                return Ok(false);
            }
        }
    }

    // 4. Resolution completed synchronously; move/pop stack item and run SBAs + triggers.
    finalize_resolved_stack_entry(state, stack_id)
}

/// Completes a stack item after its [`ResolutionVmState`] finishes via [`resume_resolution_frame`]
/// or [`resume_after_replacement`].
pub fn finish_or_resume_stack_resolution(state: &mut GameState) -> Result<(), EngineError> {
    let top_resolving = state
        .stack_entries()
        .iter()
        .rev()
        .find(|e| e.choices.resolution_started)
        .map(|e| e.id);

    if let Some(stack_id) = top_resolving {
        let completed = finalize_resolved_stack_entry(state, stack_id)?;
        if !completed {
            return Ok(());
        }
    } else {
        let _ = check_sbas(state)?;
        flush_triggers(state);
        let _ = prepare_next_untargeted_stack_trigger(state)?;
    }

    if !matches!(state.decision(), DecisionState::GameOver { .. })
        && state.pending_prompt().is_none()
        && state.pending_replacement().is_none()
        && state.pending_trigger_order().is_none()
        && state.casting().is_none()
    {
        let active = active_or_next_alive_player(state);
        state.clear_passed_priority();
        state.set_priority_player(active);
        state.set_decision(DecisionState::Priority);
    }
    Ok(())
}

/// CR 701.5: Counters a spell or ability on the stack.
pub(crate) fn cant_be_countered(state: &mut GameState, spells: &[ObjectId]) {
    for entry in state.stack_entries_mut() {
        if matches!(entry.kind, StackEntryKind::Spell { object } if spells.contains(&object)) {
            entry.choices.cant_be_countered = true;
        }
    }
}

pub(crate) fn counter_stack_item(
    state: &mut GameState,
    target: StackItemId,
    replacement_zone: Option<CounterReplacementZone>,
    by_controller: PlayerId,
    by_source: Option<ObjectId>,
) -> Result<(), Stop> {
    let Some(pos) = state.stack_entries().iter().position(|e| e.id == target) else {
        return Ok(());
    };
    let entry = state.stack_entries()[pos].clone();

    if entry.choices.cant_be_countered || is_stack_item_uncounterable(state, &entry) {
        return Ok(());
    }

    let countered_lki = build_stack_entry_lki(state, &entry);
    remember(state, pos);
    state.stack_mut().remove(pos);
    state.stack_entries_mut().remove(pos);
    state.remove_stack_trigger_meta(target);
    state
        .resolution_vms_mut()
        .retain(|vm| vm.stack_item != target);
    state
        .resolution_frames_mut()
        .retain(|f| f.stack_item != target);

    if let StackEntryKind::Spell { object } = entry.kind {
        if entry.choices.is_copy {
            let _ = state.remove_object(object);
        } else {
            let (dest, pos_opt) = match replacement_zone {
                Some(CounterReplacementZone::Exile) => (Zone::Exile, ZonePosition::Default),
                Some(CounterReplacementZone::LibraryTop) => (Zone::Library, ZonePosition::Top),
                Some(CounterReplacementZone::LibraryBottom) => {
                    (Zone::Library, ZonePosition::Bottom)
                }
                None => {
                    if entry.choices.exile_on_leave_stack {
                        (Zone::Exile, ZonePosition::Default)
                    } else {
                        (Zone::Graveyard, ZonePosition::Default)
                    }
                }
            };
            let opts = MoveRawOptions {
                position: pos_opt,
                ..Default::default()
            };
            let moved = move_object(state, object, dest, opts, None)?;
            if let MoveObjectOutcome::ExecuteInstead { object, steps, .. } =
                ask::settled(state, moved)?
            {
                ask::instead(state, object, steps);
            }
        }
    }

    emit_event(
        state,
        AtomicEventKind::SpellCountered {
            stack_item: target,
            countered_lki: Arc::new(countered_lki),
            by_controller,
            by_source,
            by_spell_or_ability: true,
        },
    );
    state.mark_dirty(DirtyMask::TOPOLOGY);
    Ok(())
}

/// A spell as it was when it left the stack, for what still copies it (CR 608.2h).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeftStack {
    entry: StackEntry,
    object: GameObject,
    rare: Option<Box<RareObjectState>>,
}

impl LeftStack {
    fn of(state: &GameState, entry: &StackEntry) -> Option<Self> {
        let StackEntryKind::Spell { object } = entry.kind else {
            return None;
        };
        Some(Self {
            entry: entry.clone(),
            object: *state.object(object)?,
            rare: state.rare(object).cloned().map(Box::new),
        })
    }
}

/// What was decided about a spell that isn't on the stack any more, while something is about it.
pub(crate) fn gone_spell(state: &GameState, id: ObjectId) -> Option<&RareObjectState> {
    let waiting = state.stack_entries().iter();
    let mut gone = waiting.filter_map(|e| state.stack_trigger_meta(e.id)?.event_spell.as_deref());
    let spell = gone.find(|s| s.entry.kind == StackEntryKind::Spell { object: id })?;
    spell.rare.as_deref()
}

/// Before the spell at this place leaves: whatever was triggered by casting it can still copy it.
pub(crate) fn remember(state: &mut GameState, pos: usize) {
    let Some(entry) = state.stack_entries().get(pos) else {
        return;
    };
    let id = entry.id;
    let about_it = |meta: &StackTriggerMeta| meta.event_item == Some(id);
    let mut waiting = state.stack_entries().iter();
    if !waiting.any(|e| state.stack_trigger_meta(e.id).is_some_and(about_it)) {
        return;
    }
    let spell = LeftStack::of(state, entry).map(Box::new);
    for (_, meta) in state.stack_trigger_meta_mut() {
        if about_it(meta) {
            meta.event_spell.clone_from(&spell);
        }
    }
}

/// Puts a copy of this spell on the stack.
pub(crate) fn copy_gone_spell(
    state: &mut GameState,
    mut spell: LeftStack,
    new_controller: PlayerId,
) -> StackItemId {
    let id = state.allocate_stack_id();
    spell.entry.choices.is_copy = true;
    crate::as_cast::copied(&mut spell.entry.choices.as_cast);
    spell.entry.choices.resolution_started = false;
    copy_spell(state, id, spell, new_controller);
    id
}

fn copy_spell(state: &mut GameState, id: StackItemId, of: LeftStack, controller: PlayerId) {
    let mut rare = of.rare;
    // It wasn't cast, from anywhere, so no mana was spent on it: converge finds none.
    if let Some(r) = &mut rare {
        r.cast_from_zone = None;
        crate::as_cast::copied(&mut r.as_cast);
        r.paid_mana_colors = magic_ir::ColorMask::empty();
        r.mana_spent_count = 0;
        r.mana_spent_counts = [0; 6];
        r.mana_spent_from = [0; 6];
        r.granted_keywords.clear();
    }
    let ts = state.allocate_timestamp();
    let how_cast = of.object.flags & HOW_IT_WAS_CAST;
    let mut copy = GameObject::new(
        of.object.card_def,
        controller,
        Zone::Stack,
        ts,
        ObjectFlags::IS_TOKEN | how_cast,
    );
    copy.active_face_index = of.object.active_face_index();
    let object = state.insert_object(copy, rare.map(|r| Arc::new(*r)));
    state.stack_mut().push(object);
    state.stack_entries_mut().push(StackEntry {
        id,
        kind: StackEntryKind::Spell { object },
        controller,
        paid_mana_colors: magic_ir::ColorMask::empty(),
        ..of.entry
    });
    state.mark_dirty(DirtyMask::TOPOLOGY);
    let copied = AtomicEventKind::SpellCopied {
        player: controller,
        object,
        stack_item: id,
    };
    emit_event(state, copied);
}

/// "You may choose new targets for the copy" (CR 707.10c): of each target, another one or the same.
pub(crate) fn choose_new_targets(
    state: &mut GameState,
    copy: StackItemId,
    who: PlayerId,
) -> Result<(), Stop> {
    change_targets(state, copy, who, NewTargets::OrTheSame).map(drop)
}

/// How the targets of something on the stack are changed (CR 115.7).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewTargets {
    /// "Choose new targets": any number of them may stay (CR 115.7d).
    OrTheSame,
    /// "Change the target": to another one, if there is one (CR 115.7a).
    Another,
    /// "Change the target to ~", where that could be its target.
    This(TargetRef),
    /// "Change a target to ~" (CR 115.7b).
    OneTo(TargetRef),
}

/// Changes its targets, and says which are new.
pub(crate) fn change_targets(
    state: &mut GameState,
    copy: StackItemId,
    who: PlayerId,
    how: NewTargets,
) -> Result<Vec<TargetRef>, Stop> {
    let place = |state: &GameState| state.stack_entries().iter().position(|e| e.id == copy);
    let mut changed = Vec::new();
    let Some(at) = place(state) else {
        return Ok(changed);
    };
    let mut entry = state.stack_entries()[at].clone();
    if entry.targets.is_empty() {
        return Ok(changed);
    }
    let specs = target_specs_for_stack_entry(state, &entry);
    let mut all = match entry.choices.targets_by_spec.is_empty() {
        true => vec![entry.targets.clone()],
        false => entry.choices.targets_by_spec.clone(),
    };
    // Which one becomes that: those that could, and what they are now.
    let only = if let NewTargets::OneTo(to) = how {
        let mut could = Vec::new();
        for (si, spec) in specs.iter().enumerate().take(all.len()) {
            for ti in 0..all[si].len() {
                let mut others = all[si].clone();
                let now = others.remove(ti);
                let info = TargetSourceInfo {
                    targets_by_spec: &all[..si],
                    ..build_stack_entry_target_source_info(state, &entry, &all)
                };
                let legal = legal_targets_for_spec(state, spec, &info, &others);
                if now != to && legal.contains(&to) {
                    could.push(((si, ti), now));
                }
            }
        }
        let which = could.iter().map(|(_, now)| *now).collect();
        let picked = ask::one_of(state, who, About::WhichTarget, which)?;
        let Some(at) = could.into_iter().find(|(_, now)| Some(*now) == picked) else {
            return Ok(changed);
        };
        Some(at.0)
    } else {
        None
    };
    for (si, spec) in specs.iter().enumerate().take(all.len()) {
        for ti in 0..all[si].len() {
            if only.is_some_and(|at| at != (si, ti)) {
                continue;
            }
            let now = all[si][ti];
            let others: Vec<TargetRef> = {
                let mut others = all[si].clone();
                others.remove(ti);
                others
            };
            let info = build_stack_entry_target_source_info(state, &entry, &all);
            let info = TargetSourceInfo {
                targets_by_spec: &all[..si],
                ..info
            };
            let legal = legal_targets_for_spec(state, spec, &info, &others);
            let other = legal.into_iter().filter(|t| *t != now);
            let could: Vec<TargetRef> = match how {
                NewTargets::OrTheSame => std::iter::once(now).chain(other).collect(),
                NewTargets::Another => other.collect(),
                NewTargets::This(to) | NewTargets::OneTo(to) => {
                    other.filter(|t| *t == to).collect()
                }
            };
            let gone = matches!(now, TargetRef::Object { id } if state.object(id).is_none());
            let about = About::NewTarget {
                now,
                gone,
                copy: entry.choices.is_copy,
                must_change: how != NewTargets::OrTheSame,
            };
            let new = ask::one_of(state, who, about, could)?.unwrap_or(now);
            if new == now {
                continue;
            }
            changed.push(new);
            all[si][ti] = new;
            for (target, _) in &mut entry.choices.divisions {
                if *target == now {
                    *target = new;
                }
            }
        }
    }
    entry.targets = all.iter().flatten().copied().collect();
    entry.choices.targets_by_spec = all;
    if let Some(at) = place(state) {
        state.stack_entries_mut()[at] = entry;
    }
    Ok(changed)
}

/// What was decided about a spell, and its copy has too: bestowed, face down, cast for its evoke cost
/// (CR 707.10).
const HOW_IT_WAS_CAST: ObjectFlags = ObjectFlags::FACE_DOWN
    .union(ObjectFlags::BESTOWED)
    .union(ObjectFlags::PROTOTYPED)
    .union(ObjectFlags::TRANSFORMED)
    .union(ObjectFlags::EVOKED)
    .union(ObjectFlags::BLITZED)
    .union(ObjectFlags::DASHED)
    .union(ObjectFlags::PREPARED);

/// CR 707.10: Copies a spell or ability on the stack.
pub fn copy_stack_item(
    state: &mut GameState,
    source_stack_id: StackItemId,
    new_controller: PlayerId,
    new_targets: Option<Vec<TargetRef>>,
) -> Result<StackItemId, EngineError> {
    let mut entries = state.stack_entries().iter();
    let Some(orig) = entries.find(|e| e.id == source_stack_id).cloned() else {
        return Err(EngineError::IllegalAction(format!(
            "stack item {source_stack_id:?} not found to copy"
        )));
    };

    let new_sid = state.allocate_stack_id();
    let targets = new_targets.unwrap_or_else(|| orig.targets.clone());
    let mut choices = orig.choices.clone();
    choices.is_copy = true;
    crate::as_cast::copied(&mut choices.as_cast);
    choices.resolution_started = false;
    if targets != orig.targets {
        choices.targets_by_spec = if targets.is_empty() {
            Vec::new()
        } else {
            vec![targets.clone()]
        };
    }

    match &orig.kind {
        StackEntryKind::Spell { .. } => {
            let spell = LeftStack::of(state, &orig)
                .ok_or_else(|| EngineError::IllegalAction("stack spell object missing".into()))?;
            let spell = LeftStack {
                entry: StackEntry {
                    choices,
                    targets,
                    ..orig
                },
                ..spell
            };
            copy_spell(state, new_sid, spell, new_controller);
        }
        StackEntryKind::Activated { source, .. } => {
            state.stack_mut().push(*source);
            state.stack_entries_mut().push(StackEntry {
                id: new_sid,
                kind: orig.kind.clone(),
                controller: new_controller,
                choices,
                targets,
                x_value: orig.x_value,
                paid_mana_colors: orig.paid_mana_colors,
            });
            state.mark_dirty(DirtyMask::TOPOLOGY);
        }
        StackEntryKind::Triggered { source, .. } => {
            state.stack_mut().push(*source);
            state.stack_entries_mut().push(StackEntry {
                id: new_sid,
                kind: orig.kind.clone(),
                controller: new_controller,
                choices,
                targets,
                x_value: orig.x_value,
                paid_mana_colors: orig.paid_mana_colors,
            });
            if let Some(meta) = state.stack_trigger_meta(source_stack_id).cloned() {
                state.push_stack_trigger_meta(new_sid, meta);
            }
            state.mark_dirty(DirtyMask::TOPOLOGY);
        }
    }

    Ok(new_sid)
}

fn finalize_resolved_stack_entry(
    state: &mut GameState,
    stack_id: StackItemId,
) -> Result<bool, EngineError> {
    // Verify stack_id is still on stack (e.g., EndTurn or CounterSpell might have removed it!).
    let Some(pos) = state.stack_entries().iter().position(|e| e.id == stack_id) else {
        let _ = check_sbas(state)?;
        flush_triggers(state);
        let _ = prepare_next_untargeted_stack_trigger(state)?;
        return Ok(true);
    };
    let entry = state.stack_entries()[pos].clone();

    state.stack_mut().remove(pos);
    state.stack_entries_mut().remove(pos);
    let chapter = state
        .stack_trigger_meta(stack_id)
        .and_then(|m| match m.kind {
            crate::triggers::TriggerSourceKind::SagaChapter { chapter, .. } => {
                Some((chapter, m.face_index))
            }
            _ => None,
        });
    state.remove_stack_trigger_meta(stack_id);

    match entry.kind {
        StackEntryKind::Triggered {
            source, ref lki, ..
        } if chapter.is_some() => {
            let (chapter, face) = chapter.unwrap_or_default();
            let last = crate::faces::saga_final_chapter(state.db(), lki.card_def, face);
            emit_event(
                state,
                AtomicEventKind::SagaChapterResolved {
                    object: source,
                    controller: entry.controller,
                    chapters: smallvec::smallvec![chapter],
                    is_final: chapter == last,
                },
            );
        }
        StackEntryKind::Spell { object } => {
            let is_permanent = spell_resolves_as_permanent(state, object, &entry.choices);
            let attach_target = if entry.choices.bestowed || is_aura_spell(state, object) {
                entry.targets.first().copied()
            } else {
                None
            };
            if entry.choices.is_copy {
                if is_permanent {
                    let token_id =
                        create_token_copy_raw(state, entry.controller, object, None, false)?;
                    let how = state.object(object).map(|o| o.flags & HOW_IT_WAS_CAST);
                    if let (Some(how), Some(token)) = (how, state.object_mut(token_id)) {
                        // It's face up, but still looks like what it copied (CR 707.2).
                        token.flags |= how - ObjectFlags::FACE_DOWN;
                    }
                    if let Some(rare) = state.rare_or_default(token_id) {
                        rare.alt_cast_kind = entry.choices.alt_cast_kind;
                    }
                    attach_as_it_enters(state, token_id, attach_target);
                    enters_as_a_token(state, token_id, entry.controller)?;
                    crate::effects::keywords_do::goes_at_the_end(state, token_id);
                }
                let _ = state.remove_object(object);
            } else if is_permanent {
                if entry.choices.mutating
                    && let Some(target_perm) = entry.choices.mutate_target
                    && state
                        .object(target_perm)
                        .is_some_and(|o| o.zone == Zone::Battlefield && !o.is_phased_out())
                {
                    apply_mutate_merge(
                        state,
                        object,
                        target_perm,
                        entry.controller,
                        entry.choices.mutate_under,
                    )?;
                } else {
                    let opts = MoveRawOptions {
                        controller: Some(entry.controller),
                        preserve_cast_state: false,
                        onto: attach_target
                            .filter(|_| !entry.choices.bestowed)
                            .map(|t| vec![t]),
                        ..Default::default()
                    };
                    let attach_target = attach_target.filter(|_| entry.choices.bestowed);
                    let mv = move_object(state, object, Zone::Battlefield, opts, None)?;
                    if matches!(mv, MoveObjectOutcome::Paused { .. }) {
                        state.set_pending_replacement_resume(Some(
                            ReplacementResumeHook::StackResolutionFinish {
                                attach_target,
                                is_adventure: false,
                                shuffle: None,
                            },
                        ));
                        return Ok(false);
                    }
                    complete_stack_resolution_after_replacement(
                        state,
                        mv,
                        attach_target,
                        false,
                        None,
                    )?;
                    return Ok(true);
                }
            } else {
                // Instant / Sorcery / AdventureHalf / OmenHalf
                let (is_adventure, is_omen) = which_half(state, object, &entry.choices);
                // CR 702.27a
                let bought_back = entry.choices.kicked_tags.iter().any(|t| t == BUYBACK);
                let rebounds = entry.choices.from_zone == Zone::Hand
                    && !is_adventure
                    && !bought_back
                    && crate::keywords::has_keyword(state, object, "rebound");
                let dest = if is_adventure || entry.choices.exile_on_leave_stack || rebounds {
                    Zone::Exile
                } else if is_omen {
                    Zone::Library
                } else if bought_back {
                    Zone::Hand
                } else {
                    Zone::Graveyard
                };
                let owner = state.object(object).map_or(entry.controller, |o| o.owner);
                let shuffle = (dest == Zone::Library).then_some(owner);
                let mv = move_object(state, object, dest, MoveRawOptions::default(), None)?;
                if matches!(mv, MoveObjectOutcome::Paused { .. }) {
                    state.set_pending_replacement_resume(Some(
                        ReplacementResumeHook::StackResolutionFinish {
                            attach_target: None,
                            is_adventure,
                            shuffle,
                        },
                    ));
                    return Ok(false);
                }
                if let MoveObjectOutcome::Moved(raw) = &mv
                    && rebounds
                    && raw.to_zone == Zone::Exile
                    && let Some(card) = raw.new_id
                {
                    crate::effects::keywords_do::rebound(state, card, entry.controller);
                }
                complete_stack_resolution_after_replacement(
                    state,
                    mv,
                    None,
                    is_adventure,
                    shuffle,
                )?;
                return Ok(true);
            }
        }
        StackEntryKind::Activated { .. } | StackEntryKind::Triggered { .. } => {}
    }

    state.mark_dirty(DirtyMask::TOPOLOGY);
    let _ = check_sbas(state)?;
    flush_triggers(state);
    let _ = prepare_next_untargeted_stack_trigger(state)?;
    Ok(true)
}

/// CR 303.4b: a resolving Aura enters attached to what its spell targeted: a permanent, a card in
/// a graveyard ("enchant creature card in a graveyard") or a player, who is then its chosen player.
pub(crate) fn attach_as_it_enters(state: &mut GameState, id: ObjectId, target: Option<TargetRef>) {
    let bestowed = |o: &GameObject| o.flags.contains(ObjectFlags::BESTOWED);
    match target {
        Some(TargetRef::Object { id: host })
            if state.object(host).is_some_and(|h| {
                h.zone == Zone::Battlefield
                    || (h.zone == Zone::Graveyard && !state.object(id).is_some_and(bestowed))
            }) =>
        {
            if let Some(obj) = state.object_mut(id) {
                obj.attached_to = Some(host);
            }
            state.mark_dirty(DirtyMask::TOPOLOGY);
            emit_event(
                state,
                AtomicEventKind::AttachmentChanged {
                    attachment: id,
                    host,
                    attached: true,
                },
            );
        }
        Some(TargetRef::Player { id: player }) => {
            if let Some(rare) = state.rare_or_default(id) {
                rare.chosen_player = Some(player);
            }
            state.mark_dirty(DirtyMask::DESIGNATIONS | DirtyMask::TOPOLOGY);
        }
        Some(_) if state.object(id).is_some_and(bestowed) => {
            if let Some(obj) = state.object_mut(id) {
                obj.flags.remove(ObjectFlags::BESTOWED);
            }
            state.mark_dirty(DirtyMask::DESIGNATIONS);
        }
        _ => {}
    }
}

pub(crate) fn complete_stack_resolution_after_replacement(
    state: &mut GameState,
    mv: MoveObjectOutcome,
    attach_target: Option<TargetRef>,
    is_adventure: bool,
    shuffle: Option<PlayerId>,
) -> Result<(), EngineError> {
    // An Omen goes into its owner's library and is shuffled in, wherever it ended up.
    if let Some(owner) = shuffle {
        crate::zones::shuffle_library(state, owner, 0)?;
    }
    if let MoveObjectOutcome::Moved(raw) = mv {
        if raw.to_zone == Zone::Battlefield
            && let Some(new_id) = raw.new_id
        {
            attach_as_it_enters(state, new_id, attach_target);
            crate::effects::keywords_do::goes_at_the_end(state, new_id);
        }
        if is_adventure
            && raw.to_zone == Zone::Exile
            && let Some(nid) = raw.new_id
            && let Some(rare) = state.rare_or_default(nid)
        {
            rare.on_an_adventure = true;
            state.mark_dirty(DirtyMask::DESIGNATIONS);
        }
    }

    state.mark_dirty(DirtyMask::TOPOLOGY);
    let _ = check_sbas(state)?;
    flush_triggers(state);
    let _ = prepare_next_untargeted_stack_trigger(state)?;
    Ok(())
}

fn resolves_anyway(state: &mut GameState, entry: &StackEntry) -> Result<bool, EngineError> {
    let (steps, ..) = extract_resolution_payload(state, entry)?;
    Ok(crate::effects::exchange::resolves_anyway(&steps))
}

/// CR 608.2b: which of the targets chosen for `entry` are still legal.
pub(crate) fn recheck_targets(
    state: &GameState,
    entry: &StackEntry,
) -> (Vec<TargetSpec>, Vec<Vec<TargetRef>>, TargetRevalidation) {
    let specs = target_specs_for_stack_entry(state, entry);
    let chosen_by_spec: Vec<Vec<TargetRef>> = if entry.choices.targets_by_spec.is_empty() {
        vec![entry.targets.clone()]
    } else {
        entry.choices.targets_by_spec.clone()
    };
    let info = build_stack_entry_target_source_info(state, entry, &chosen_by_spec);
    let reval = revalidate_targets(state, &specs, &info, &chosen_by_spec);
    (specs, chosen_by_spec, reval)
}

/// Says whether it's done: which replacement effect goes first may be asked (CR 616.1).
fn fizzle_stack_entry(state: &mut GameState, entry: &StackEntry) -> Result<bool, EngineError> {
    remove_stack_entry_by_id(state, entry.id);
    state.remove_stack_trigger_meta(entry.id);
    if let StackEntryKind::Spell { object } = entry.kind {
        if entry.choices.is_copy {
            let _ = state.remove_object(object);
        } else {
            let dest = if entry.choices.exile_on_leave_stack {
                Zone::Exile
            } else {
                Zone::Graveyard
            };
            let moved = move_object(state, object, dest, MoveRawOptions::default(), None)?;
            if matches!(moved, MoveObjectOutcome::Paused { .. }) {
                state.set_pending_replacement_resume(Some(
                    ReplacementResumeHook::StackResolutionFinish {
                        attach_target: None,
                        is_adventure: false,
                        shuffle: None,
                    },
                ));
                return Ok(false);
            }
        }
    }
    state.mark_dirty(DirtyMask::TOPOLOGY);
    Ok(true)
}

fn remove_stack_entry_by_id(state: &mut GameState, stack_id: StackItemId) {
    if let Some(pos) = state.stack_entries().iter().position(|e| e.id == stack_id) {
        state.stack_mut().remove(pos);
        state.stack_entries_mut().remove(pos);
    }
}

fn target_specs_for_stack_entry(state: &GameState, entry: &StackEntry) -> Vec<TargetSpec> {
    match &entry.kind {
        StackEntryKind::Spell { object } => {
            let mut out = Vec::new();
            if entry.choices.bestowed {
                out.push(crate::legality::bestow_target_spec());
            }
            if let Some(obj) = state.object(*object)
                && let Some(opts) = face_opts_for_object(state, *object)
            {
                let eff_def = opts.copiable_state.map_or(obj.card_def, |c| c.card_def);
                if !entry.choices.bestowed && !obj.is_face_down() {
                    out.extend(crate::legality::aura_target_spec(
                        state.db(),
                        eff_def,
                        entry.choices.face_index,
                    ));
                }
                if let Some(spell) = active_stack_spell_ability(state.db(), eff_def, &opts) {
                    out.extend(spell.targets.iter().cloned());
                    if let Some(modal) = &spell.modal {
                        for &m_idx in &entry.choices.modes {
                            if let Some(mode) = modal.modes.get(usize::from(m_idx)) {
                                out.extend(mode.targets.iter().cloned());
                            }
                        }
                    }
                }
            }
            out
        }
        StackEntryKind::Activated {
            source,
            ability_idx,
            lki,
        } => {
            if state.object(*source).is_some()
                && let Some(res) = resolve_activated_abilities(state, *source)
                    .into_iter()
                    .find(|a| usize::from(a.ability_index) == *ability_idx)
                    .filter(|a| still_that_one(a, &entry.choices))
            {
                let mut out = res.ability.targets.clone();
                if let Some(modal) = &res.ability.modal {
                    for &m_idx in &entry.choices.modes {
                        if let Some(mode) = modal.modes.get(usize::from(m_idx)) {
                            out.extend(mode.targets.iter().cloned());
                        }
                    }
                }
                return out;
            }
            if let Some(ab) = fallback_activated_ability_from_lki(
                state,
                *source,
                lki,
                &entry.choices,
                *ability_idx,
            ) {
                let mut out = ab.targets.clone();
                if let Some(modal) = &ab.modal {
                    for &m_idx in &entry.choices.modes {
                        if let Some(mode) = modal.modes.get(usize::from(m_idx)) {
                            out.extend(mode.targets.iter().cloned());
                        }
                    }
                }
                return out;
            }
            Vec::new()
        }
        StackEntryKind::Triggered { .. } => {
            if let Some(meta) = state.stack_trigger_meta(entry.id) {
                let mut out = meta.targets.clone();
                if let Some(modal) = &meta.modal {
                    for &m_idx in &entry.choices.modes {
                        if let Some(mode) = modal.modes.get(usize::from(m_idx)) {
                            out.extend(mode.targets.iter().cloned());
                        }
                    }
                }
                return out;
            }
            Vec::new()
        }
    }
}

fn filter_illegal_targets_on_entry(
    state: &mut GameState,
    stack_id: StackItemId,
    specs: &[TargetSpec],
    chosen_by_spec: &[Vec<TargetRef>],
) {
    let filtered_by_spec: Vec<Vec<TargetRef>> = {
        let Some(entry) = state.stack_entries().iter().find(|e| e.id == stack_id) else {
            return;
        };
        let info = build_stack_entry_target_source_info(state, entry, chosen_by_spec);
        let mut out = Vec::with_capacity(chosen_by_spec.len());
        for (si, chosen) in chosen_by_spec.iter().enumerate() {
            let Some(spec) = specs.get(si) else {
                out.push(Vec::new());
                continue;
            };
            let local_info = TargetSourceInfo {
                targets_by_spec: &chosen_by_spec[..si],
                ..info.clone()
            };
            let mut accepted: Vec<TargetRef> = Vec::new();
            for &t in chosen {
                if is_target_legal_for_spec(state, spec, &local_info, &accepted, t) {
                    accepted.push(t);
                }
            }
            out.push(accepted);
        }
        out
    };
    let flat: Vec<TargetRef> = filtered_by_spec.iter().flatten().copied().collect();
    if let Some(pos) = state.stack_entries().iter().position(|e| e.id == stack_id) {
        state.stack_entries_mut()[pos].targets = flat.clone();
        state.stack_entries_mut()[pos].choices.targets_by_spec = filtered_by_spec;
        state.stack_entries_mut()[pos]
            .choices
            .divisions
            .retain(|(t, _)| flat.contains(t));
    }
}

/// CR 603.7: "Whenever you cast a creature spell this turn, draw a card" on a sorcery is set up when
/// it resolves.
fn delayed_by_spell(state: &GameState, card: magic_ir::CardDefId, face: u8) -> Vec<EffectStep> {
    let face = state
        .db()
        .get(card)
        .and_then(|c| c.faces.get(usize::from(face)));
    let Some(face) = face.filter(|f| {
        let spell = CardTypeMask::INSTANT | CardTypeMask::SORCERY;
        f.characteristics.types.intersects(spell)
    }) else {
        return Vec::new();
    };
    let delayed = face.abilities.iter().filter_map(|ab| match ab {
        AbilityDef::Triggered(t) if t.trigger.spell_delayed.is_some() => Some(EffectStep {
            op: magic_ir::EffectOp::DelayedTrigger {
                delayed: Some(magic_ir::DelayedTriggerPayload {
                    trigger: Box::new(t.trigger.clone()),
                    effect: t.effect.clone(),
                    targets: t.targets.clone(),
                    next_turn: false,
                    at_once: false,
                }),
                inline_delayed: None,
                return_target_and_sacrificed_at_upkeep: false,
            },
            subject: magic_ir::Selector::None,
            actor: None,
            amount: None,
            optional: None,
            gate: None,
            bind_as: None,
            do_this_once_per_turn: false,
            reflexive_trigger: None,
            span: t.span,
        }),
        _ => None,
    });
    delayed.collect()
}

type ExtractedResolutionPayload = (
    Vec<EffectStep>,
    Vec<ResolutionBinding>,
    Option<(ObjectId, String)>,
    Option<ObjectId>,
    Option<Arc<LkiSnapshot>>,
);

fn extract_resolution_payload(
    state: &GameState,
    entry: &StackEntry,
) -> Result<ExtractedResolutionPayload, EngineError> {
    match &entry.kind {
        StackEntryKind::Spell { object } => {
            let obj = state.object(*object).ok_or_else(|| {
                EngineError::IllegalAction("resolving spell object missing".into())
            })?;
            let opts = face_opts_for_object(state, *object);
            let eff_def = opts
                .as_ref()
                .and_then(|o| o.copiable_state.map(|c| c.card_def))
                .unwrap_or(obj.card_def);
            let delayed = if obj.is_face_down() {
                Vec::new()
            } else {
                delayed_by_spell(state, eff_def, entry.choices.face_index)
            };
            let spell = opts
                .as_ref()
                .and_then(|opts| active_stack_spell_ability(state.db(), eff_def, opts));
            if spell.is_some() || !delayed.is_empty() {
                let mut steps = spell.map_or_else(Vec::new, |spell| {
                    assemble_modal_steps(spell.modal.as_ref(), &entry.choices.modes, &spell.effect)
                });
                steps.extend(delayed);
                return Ok((steps, Vec::new(), None, Some(*object), None));
            }
            if !obj.is_face_down()
                && let Some(card) = state.db().get(eff_def)
                && let Some(face) = card.faces.get(usize::from(entry.choices.face_index))
                && let Some(u) = face.abilities.iter().find_map(|ab| match ab {
                    AbilityDef::Unsupported(u) => Some(u),
                    _ => None,
                })
                && !spell_resolves_as_permanent(state, *object, &entry.choices)
            {
                return Ok((
                    Vec::new(),
                    Vec::new(),
                    Some((*object, u.text.clone())),
                    Some(*object),
                    None,
                ));
            }
            Ok((Vec::new(), Vec::new(), None, Some(*object), None))
        }
        StackEntryKind::Activated {
            source,
            ability_idx,
            lki,
        } => {
            if state.object(*source).is_some()
                && let Some(res) = resolve_activated_abilities(state, *source)
                    .into_iter()
                    .find(|a| usize::from(a.ability_index) == *ability_idx)
                    .filter(|a| still_that_one(a, &entry.choices))
            {
                let steps = assemble_modal_steps(
                    res.ability.modal.as_ref(),
                    &entry.choices.modes,
                    &res.ability.effect,
                );
                return Ok((
                    steps,
                    Vec::new(),
                    None,
                    Some(*source),
                    Some(Arc::clone(lki)),
                ));
            }
            if let Some(ab) = fallback_activated_ability_from_lki(
                state,
                *source,
                lki,
                &entry.choices,
                *ability_idx,
            ) {
                let steps =
                    assemble_modal_steps(ab.modal.as_ref(), &entry.choices.modes, &ab.effect);
                return Ok((
                    steps,
                    Vec::new(),
                    None,
                    Some(*source),
                    Some(Arc::clone(lki)),
                ));
            }
            Ok((
                Vec::new(),
                Vec::new(),
                None,
                Some(*source),
                Some(Arc::clone(lki)),
            ))
        }
        StackEntryKind::Triggered { source, lki, .. } => {
            if let Some(meta) = state.stack_trigger_meta(entry.id) {
                let steps =
                    assemble_modal_steps(meta.modal.as_ref(), &entry.choices.modes, &meta.effect);
                return Ok((
                    steps,
                    meta.bindings.clone(),
                    None,
                    Some(*source),
                    Some(Arc::clone(lki)),
                ));
            }
            Ok((
                Vec::new(),
                Vec::new(),
                None,
                Some(*source),
                Some(Arc::clone(lki)),
            ))
        }
    }
}

/// The steps of the modes that were chosen, one after the other.
fn assemble_modal_steps(
    modal: Option<&ModalDef>,
    chosen_modes: &[u16],
    base_effect: &[EffectStep],
) -> Vec<EffectStep> {
    let Some(modal) = modal else {
        return base_effect.to_vec();
    };
    let mut out = Vec::new();
    let mut targets = 0;
    out.extend(modal.prefix_effect.iter().cloned());
    for &idx in chosen_modes {
        if let Some(mode) = modal.modes.get(usize::from(idx)) {
            let steps = out.len();
            let moved = |step: &EffectStep| renumbered(step, targets, steps);
            out.extend(mode.effect.iter().map(moved));
            targets += mode.targets.len();
        }
    }
    out.extend(modal.suffix_effect.iter().cloned());
    if !base_effect.is_empty() && out.is_empty() {
        out.extend(base_effect.iter().cloned());
    }
    out
}

/// A mode counts its targets as if it were the only one chosen, and its steps from zero. Behind another mode's they come later.
fn renumbered(step: &EffectStep, targets: usize, steps: usize) -> EffectStep {
    #[derive(Clone, Copy)]
    struct By {
        targets: u64,
        steps: u64,
        /// Bindings get this behind their name: another mode has a "b0" too.
        mode: usize,
    }
    fn walk(v: &mut serde_json::Value, by: By) {
        match v {
            serde_json::Value::Object(m) => {
                // An ability in the step ("when you do, destroy target creature") counts its own
                // steps, and its own targets if it has any.
                let mut by = by;
                if m.contains_key("effect") {
                    by.steps = 0;
                    let own = m.get("targets").and_then(serde_json::Value::as_array);
                    if own.is_some_and(|t| !t.is_empty()) {
                        by.targets = 0;
                    }
                }
                for (key, x) in m {
                    // engine_reads_all.rs (NUMBERED) knows every field that counts these.
                    let more = match key.as_str() {
                        "index" | "target_index" => by.targets,
                        "step_index" | "if_preceding_accepted" | "if_preceding_declined" => {
                            by.steps
                        }
                        _ => 0,
                    };
                    match x.as_u64() {
                        Some(n) if more > 0 => *x = (n + more).into(),
                        _ => walk(x, by),
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(|x| walk(x, by)),
            serde_json::Value::String(s)
                if s.strip_prefix('b')
                    .is_some_and(|n| n.parse::<u32>().is_ok()) =>
            {
                *s = format!("{s}_{}", by.mode);
            }
            _ => {}
        }
    }
    if targets == 0 && steps == 0 {
        return step.clone();
    }
    let moved = serde_json::to_value(step).and_then(|mut v| {
        let by = By {
            targets: targets as u64,
            steps: steps as u64,
            mode: steps,
        };
        walk(&mut v, by);
        serde_json::from_value(v)
    });
    // What was read from this form can be written in it. With the old numbers the second mode would
    // hit the first one's target.
    moved.expect("an effect step survives being written and read")
}

/// CR 113.7a: an ability on the stack doesn't change when its source loses it. With one Blazing Torch
/// sacrificed, what the creature has in its place is the next one's.
fn still_that_one(
    now: &crate::legality::ResolvedActivatedAbility<'_>,
    choices: &StackChoices,
) -> bool {
    choices.given_ability.as_ref().is_none_or(|given| {
        now.ability.text.as_ref() == Some(&given.text) && now.given_by == given.by
    })
}

fn fallback_activated_ability_from_lki<'a>(
    state: &'a GameState,
    source: ObjectId,
    lki: &LkiSnapshot,
    choices: &StackChoices,
    ability_idx: usize,
) -> Option<Cow<'a, magic_ir::ActivatedAbility>> {
    if let Some(given) = &choices.given_ability {
        let all = state.db().quoted.abilities.get(&given.text)?;
        let ability = all.iter().find_map(|ab| match ab {
            AbilityDef::Activated(a) => Some(a),
            _ => None,
        })?;
        return Some(match given.by {
            Some(by) => Cow::Owned(crate::giver::pointing_at(ability, by)),
            None => Cow::Borrowed(ability),
        });
    }
    let face_index = choices.face_index;
    let card_def = if lki.card_def != TOKEN_CARD_DEF_ID {
        Some(lki.card_def)
    } else {
        state.lki(source).map(|s| s.card_def)
    }?;
    let card = state.db().get(card_def)?;
    let face = card
        .faces
        .get(usize::from(face_index))
        .or_else(|| card.faces.first())?;
    match face.abilities.get(ability_idx) {
        Some(AbilityDef::Activated(a)) => Some(Cow::Borrowed(a)),
        Some(AbilityDef::Keyword(k)) => {
            crate::keywords::synthesize_keyword_activated_ability(state.db(), k, ability_idx)
                .map(Cow::Owned)
        }
        _ => face
            .abilities
            .iter()
            .enumerate()
            .find_map(|(i, ab)| match ab {
                AbilityDef::Activated(a) => Some(Cow::Borrowed(a)),
                AbilityDef::Keyword(k) => {
                    crate::keywords::synthesize_keyword_activated_ability(state.db(), k, i)
                        .map(Cow::Owned)
                }
                _ => None,
            }),
    }
}

/// Whether it's the Adventure of its card, and whether it's the Omen, whatever was paid for it.
fn which_half(state: &GameState, spell: ObjectId, choices: &StackChoices) -> (bool, bool) {
    let Some((card, _)) = crate::faces::shown(state, spell) else {
        return (false, false);
    };
    let halves = crate::faces::castable_faces(state.db(), card, Zone::Hand);
    let this = halves.iter().find(|h| h.face_index == choices.face_index);
    this.map_or((false, false), |h| (h.is_adventure, h.is_omen))
}

fn spell_resolves_as_permanent(
    state: &GameState,
    object: ObjectId,
    choices: &StackChoices,
) -> bool {
    if let (true, _) | (_, true) = which_half(state, object, choices) {
        return false;
    }
    if choices.bestowed || choices.mutating {
        return true;
    }
    if let Some(obj) = state.object(object) {
        if obj.is_face_down() {
            return true;
        }
        if let Some(view) = active_face_view(state, object) {
            return view.types.intersects(CardTypeMask::PERMANENT);
        }
        if let Some(opts) = face_opts_for_object(state, object)
            && let Some(view) = resolve_object_faces(state.db(), obj.card_def, &opts)
        {
            return view.types.intersects(CardTypeMask::PERMANENT);
        }
    }
    false
}

pub(crate) fn is_aura_spell(state: &GameState, object: ObjectId) -> bool {
    let Some(aura_sid) = state.db().subtype_id("Aura") else {
        return false;
    };
    active_face_view(state, object).is_some_and(|v| {
        v.types.contains(CardTypeMask::ENCHANTMENT) && v.subtypes.contains(&aura_sid)
    })
}

/// A copy of a permanent spell becomes a token (CR 707.10f). It enters like any other, except that
/// nobody can be asked anything here.
fn enters_as_a_token(
    state: &mut GameState,
    token: ObjectId,
    player: PlayerId,
) -> Result<(), EngineError> {
    let mut asked = state.clone();
    let how = crate::replace::resolve_token_entering(&mut asked, token, player, &[token])?;
    if let crate::ReplacementResult::Resolved(how) = how {
        *state = asked;
        let counters = crate::effects::zones_tokens::as_it_enters(state, token, &how);
        let Some(counters) = counters else {
            return Ok(());
        };
        for (counter, n) in counters {
            crate::events::put_counters(state, token, counter, n, Some(player));
        }
    }
    crate::events::tokens_entered(state, player, &[token]);
    Ok(())
}

fn apply_mutate_merge(
    state: &mut GameState,
    spell_obj: ObjectId,
    target_perm: ObjectId,
    controller: PlayerId,
    mutate_under: bool,
) -> Result<(), EngineError> {
    let Some(spell_card_def) = state.object(spell_obj).map(|o| o.card_def) else {
        return Ok(());
    };
    let spell_is_token = state.object(spell_obj).is_some_and(GameObject::is_token);
    let spell_fi = state.object(spell_obj).map_or(0, |o| o.active_face_index());

    let mutate_count = {
        let existing_card_def = state
            .object(target_perm)
            .map_or(TOKEN_CARD_DEF_ID, |o| o.card_def);
        let existing_is_token = state.object(target_perm).is_some_and(GameObject::is_token);
        let rare = state
            .rare_or_default(target_perm)
            .ok_or_else(|| EngineError::IllegalAction("mutate target missing".into()))?;
        if rare.merged_components.is_empty() && existing_card_def != TOKEN_CARD_DEF_ID {
            rare.merged_components.push(MergedComponent {
                card_def: existing_card_def,
                is_token: existing_is_token,
            });
        }
        let new_comp = MergedComponent {
            card_def: spell_card_def,
            is_token: spell_is_token,
        };
        if mutate_under {
            rare.merged_components.push(new_comp);
        } else {
            rare.merged_components.insert(0, new_comp);
        }
        let len = rare.merged_components.len() as u16;
        if !mutate_under && let Some(perm) = state.object_mut(target_perm) {
            perm.card_def = spell_card_def;
            perm.active_face_index = spell_fi;
        }
        len
    };

    let _ = state.remove_object(spell_obj);
    state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::DESIGNATIONS);
    emit_event(
        state,
        AtomicEventKind::Mutates {
            player: controller,
            object: target_perm,
            mutate_count,
        },
    );
    Ok(())
}

fn is_stack_item_uncounterable(state: &GameState, entry: &StackEntry) -> bool {
    let StackEntryKind::Spell { object } = entry.kind else {
        return false;
    };
    let cache = state.evaluate_board();
    if let Some(extras) = cache.extra(object)
        && extras
            .granted_abilities
            .iter()
            .any(|g| matches!(g, crate::layers::predicates::GrantedAbilityEntry::Inline { ability, .. } if matches!(ability.as_ref(), AbilityDef::Static(st) if matches!(st.static_def.body, magic_ir::StaticBody::Restriction { restriction: magic_ir::RestrictionKind::CantBeCountered, .. }))))
    {
        return true;
    }
    let ctx =
        EvalContext::for_source(entry.controller, object).with_board(BoardView::Cached(cache));
    let owner = cache.player(entry.controller);
    let next = owner.is_some_and(|p| {
        let mut gets = p.next_spell_gets(state, cache, object, entry.controller);
        let safe = |gets: &magic_ir::StaticBody| {
            matches!(gets, magic_ir::StaticBody::RuleModifier { rule, .. }
                if matches!(rule, magic_ir::RuleMod::SpellsCantBeCountered { .. }))
        };
        gets.any(|(gets, _)| safe(gets))
    });
    if next {
        return true;
    }
    let rules = owner.map(|p| &p.active_rule_mods);
    let safe = |rm: &crate::layers::predicates::ActiveRuleModEntry| match &rm.rule {
        magic_ir::RuleMod::SpellsCantBeCountered { filter } => {
            let ctx = EvalContext {
                source: rm.source,
                ..ctx
            };
            let is =
                |f: &magic_ir::ObjectFilter| crate::matches_object_filter(state, object, f, &ctx);
            filter.as_deref().is_none_or(is)
        }
        _ => false,
    };
    if rules.into_iter().flatten().any(safe) {
        return true;
    }
    active_abilities_for_object(state, object, &ctx)
        .iter()
        .any(|ab| {
            matches!(
                ab.ability,
                AbilityDef::Static(st)
                    if matches!(
                        st.static_def.body,
                        magic_ir::StaticBody::Restriction {
                            restriction: magic_ir::RestrictionKind::CantBeCountered,
                            ..
                        }
                    )
            )
        })
}

fn build_stack_entry_lki(state: &GameState, entry: &StackEntry) -> LkiSnapshot {
    match &entry.kind {
        StackEntryKind::Spell { object } => {
            crate::picture::of(state, *object).unwrap_or_else(|| LkiSnapshot {
                active_face_index: entry.choices.face_index,
                ..crate::picture::nothing(*object, entry.controller)
            })
        }
        StackEntryKind::Activated { lki, .. } | StackEntryKind::Triggered { lki, .. } => {
            (**lki).clone()
        }
    }
}

fn active_or_next_alive_player(state: &GameState) -> PlayerId {
    let active = state.active_player();
    if state.player(active).is_some_and(|p| !p.lost) {
        return active;
    }
    let n = state.players().len();
    for offset in 1..=n {
        let seat = (usize::from(active.0) + offset) % n;
        let pid = PlayerId(seat as u8);
        if state.player(pid).is_some_and(|p| !p.lost) {
            return pid;
        }
    }
    active
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::DeckSpec;
    use crate::config::GameConfig;
    use crate::state::AltCastKind;
    use magic_ir::{
        AbilityDef, Affected, CardDatabase, CardDef, CardDefId, CardLayout, CardTypeMask,
        Characteristics, ColorMask, EffectOp, EffectStep, FaceDef, IR_V2_VERSION, InternTables,
        IrV2Bundle, ManaCost, ObjectFilter, RestrictionKind, SpellAbility, StaticAbility,
        StaticBody, StaticDef, SupertypeMask, TargetKind, TargetSpec,
    };
    use smallvec::SmallVec;
    use std::sync::Arc;

    fn synth_stack_state() -> GameState {
        let spell = CardDef {
            oracle_id: "synth_bolt".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Bolt".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Bolt".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::INSTANT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![
                    AbilityDef::Static(StaticAbility {
                        static_def: StaticDef {
                            condition: None,
                            body: StaticBody::Restriction {
                                affected: Affected::SelfObj,
                                restriction: RestrictionKind::CantBeCountered,
                            },
                        },
                        span: Default::default(),
                    }),
                    AbilityDef::Spell(SpellAbility {
                        id: None,
                        additional_costs: vec![],
                        targets: vec![TargetSpec {
                            kind: TargetKind::Object,
                            filter: ObjectFilter::default(),
                            player: None,
                            min: 1,
                            max: 1,
                            same_owner: false,
                            condition: None,
                            other_target: false,
                            divide_total: None,
                            with_single_target: false,
                            dynamic_count: None,
                            dynamic_up_to: false,
                            max_total_mana_value: None,
                            also_spells: false,
                            per_opponent: false,
                            per_player: false,
                            different_controllers: false,
                            chosen_by_event_player: false,
                            shares_card_type_with_target: None,
                            sharing: None,
                            zones: magic_ir::ZoneMask::BATTLEFIELD,
                        }],
                        effect: vec![EffectStep {
                            op: EffectOp::GainLife {
                                set_life_total: false,
                            },
                            subject: magic_ir::Selector::PlayerRef {
                                player: magic_ir::PlayerRef::You,
                            },
                            actor: None,
                            amount: Some(Box::new(magic_ir::Amount::Const { n: 2 })),
                            optional: None,
                            gate: None,
                            bind_as: None,
                            do_this_once_per_turn: false,
                            reflexive_trigger: None,
                            span: Default::default(),
                        }],
                        modal: None,
                        cast_restrictions: vec![],
                        cast_condition: None,
                        x_cant_be_zero: false,
                        span: Default::default(),
                    }),
                ],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let land = CardDef {
            oracle_id: "synth_stack_land".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Stack Land".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Stack Land".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables: InternTables::default(),
                cards: vec![land, spell],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 37).unwrap()
    }

    #[test]
    fn synth_spell_fizzle_cant_be_countered_and_copy() {
        let mut state = synth_stack_state();
        let card_oid = state.player(PlayerId(0)).unwrap().hand[0];
        state.object_mut(card_oid).unwrap().card_def = CardDefId(1);
        let mv = move_object(
            &mut state,
            card_oid,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap();
        let stack_oid = match mv {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected stack move"),
        };

        // Pick an invalid / non-battlefield target -> spell fizzles on resolution (`CR 608.2b`).
        let dead_target = state.player(PlayerId(1)).unwrap().library[0];
        let sid = state.stack_entries().last().unwrap().id;
        assert_eq!(
            state.stack_entries().last().unwrap().kind,
            StackEntryKind::Spell { object: stack_oid }
        );
        state.stack_entries_mut().last_mut().unwrap().targets =
            vec![TargetRef::Object { id: dead_target }];

        // CantBeCountered keeps spell on the stack.
        counter_stack_item(&mut state, sid, None, PlayerId(1), None).unwrap();
        assert_eq!(state.stack().len(), 1);

        // Copy stack item creates a second copy above it.
        let copy_id = copy_stack_item(&mut state, sid, PlayerId(1), None).unwrap();
        assert_eq!(state.stack().len(), 2);
        assert_eq!(state.stack_entries().last().unwrap().id, copy_id);

        // Resolve top (copy) -> fizzles because dead_target is not on battlefield; life stays 20!
        assert!(resolve_top_of_stack(&mut state).unwrap());
        assert_eq!(state.player(PlayerId(1)).unwrap().life, 20);
        assert_eq!(state.stack().len(), 1);

        // Resolve original -> fizzles to graveyard!
        assert!(resolve_top_of_stack(&mut state).unwrap());
        assert!(state.stack().is_empty());
        assert_eq!(state.player(PlayerId(0)).unwrap().life, 20);
    }

    fn empty_kw_def(keyword: magic_ir::KeywordId, cost: Option<ManaCost>) -> magic_ir::KeywordDef {
        magic_ir::KeywordDef {
            keyword,
            cost,
            param: None,
            n: None,
            cost_defs: vec![],
            kicker_costs: vec![],
            equip_filter: None,
            enchant_filter: None,
            enchant_player: None,
            affinity_filter: None,
            cycling_filter: None,
            cycling_desc: None,
            prototype_spec: None,
            awaken_n: None,
            emerge_filter: None,
            champion_filter: None,
            devour_filter: None,
            devour_x: false,
            equip_allow_planeswalker: false,
            backup_ability_start_index: None,
            gift_kind: None,
            craft_materials: vec![],
            craft_any_number: false,
            craft_share_card_type: false,
            splice_filter: None,
            impending_n: None,
            landwalk_filter: None,
            suspend_x: false,
            equip_cost_reduction: None,
            dynamic_amount: None,
        }
    }

    fn simple_target_spec(kind: TargetKind, zones: magic_ir::ZoneMask) -> TargetSpec {
        TargetSpec {
            kind,
            filter: ObjectFilter::default(),
            player: None,
            min: 1,
            max: 1,
            same_owner: false,
            condition: None,
            other_target: false,
            divide_total: None,
            with_single_target: false,
            dynamic_count: None,
            dynamic_up_to: false,
            max_total_mana_value: None,
            also_spells: false,
            per_opponent: false,
            per_player: false,
            different_controllers: false,
            chosen_by_event_player: false,
            shares_card_type_with_target: None,
            sharing: None,
            zones,
        }
    }

    #[test]
    fn synth_bestow_target_revalidation_and_etb_replacement_pause() {
        let mut tables = InternTables::default();
        let kw_bestow = magic_ir::KeywordId(tables.keywords.len() as u16);
        tables.keywords.push("bestow".into());

        let land = CardDef {
            oracle_id: "synth_bestow_land".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Bestow Land".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Bestow Land".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let host_bear = CardDef {
            oracle_id: "synth_bestow_host".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Bestow Host".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Bestow Host".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let bestow_card = CardDef {
            oracle_id: "synth_bestow_aura".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Bestow Aura".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Bestow Aura".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{W}"),
                    types: CardTypeMask::ENCHANTMENT | CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 1,
                        toughness: 1,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![
                    AbilityDef::Keyword(magic_ir::KeywordAbility {
                        keyword: empty_kw_def(kw_bestow, Some(ManaCost::parse("{1}{W}"))),
                        id: None,
                        span: Default::default(),
                    }),
                    AbilityDef::Replacement(magic_ir::ReplacementAbility {
                        replacement: magic_ir::ReplacementDef {
                            replaces: magic_ir::EventPattern {
                                event: magic_ir::EventKind::ZoneChange,
                                filter: magic_ir::EventFilter {
                                    or_self: true,
                                    detail: Some(magic_ir::EventDetail::ZoneChange {
                                        from: magic_ir::ZoneMask::empty(),
                                        to: Some(Zone::Battlefield),
                                        from_anywhere: false,
                                        not_from_zone: None,
                                        not_to_zone: None,
                                        enters_untapped: false,
                                        dealt_damage_by_self_this_turn: false,
                                    }),
                                    ..Default::default()
                                },
                            },
                            with: magic_ir::ReplacementWith::ZoneChange {
                                mod_spec: Box::new(magic_ir::ZoneChangeMod {
                                    pay_life_or_enter_tapped: Some(2),
                                    ..Default::default()
                                }),
                            },
                            self_replacement: true,
                            who: None,
                            condition: None,
                        },
                        span: Default::default(),
                    }),
                ],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };

        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables,
                cards: vec![land, host_bear, bestow_card],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 41).unwrap();
        state.set_phase(magic_ir::GamePhase::Main1);
        state.set_decision(DecisionState::Priority);

        let host_hand = state.player(PlayerId(0)).unwrap().hand[0];
        state.object_mut(host_hand).unwrap().card_def = CardDefId(1);
        let host = match move_object(
            &mut state,
            host_hand,
            Zone::Battlefield,
            MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected host on BF"),
        };

        // Case A: Bestow with legal host pauses on ETB replacement, then attaches after resume.
        let bestow_hand = state.player(PlayerId(0)).unwrap().hand[1];
        state.object_mut(bestow_hand).unwrap().card_def = CardDefId(2);
        state.mark_dirty(DirtyMask::TOPOLOGY);
        let stack_oid = match move_object(
            &mut state,
            bestow_hand,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected stack move"),
        };
        state
            .object_mut(stack_oid)
            .unwrap()
            .flags
            .insert(ObjectFlags::BESTOWED);
        state.mark_dirty(DirtyMask::DESIGNATIONS | DirtyMask::TOPOLOGY);
        {
            let se = state.stack_entries_mut().last_mut().unwrap();
            se.choices.bestowed = true;
            se.choices.alt_cast_kind = AltCastKind::Bestow;
            se.targets = vec![TargetRef::Object { id: host }];
            se.choices.targets_by_spec = vec![vec![TargetRef::Object { id: host }]];
        }

        assert!(!resolve_top_of_stack(&mut state).unwrap());
        let pr = state
            .pending_replacement()
            .expect("expected ETB pay-life replacement prompt")
            .clone();
        assert_eq!(
            state.pending_replacement_resume(),
            Some(ReplacementResumeHook::StackResolutionFinish {
                attach_target: Some(TargetRef::Object { id: host }),
                is_adventure: false,
                shuffle: None,
            })
        );
        crate::choices::apply_choice_answer(
            &mut state,
            pr.chooser,
            pr.prompt_id,
            crate::action::ChoiceAnswer::YesNo { value: false },
        )
        .unwrap();

        let aura_bf = *state
            .player(PlayerId(0))
            .unwrap()
            .battlefield
            .iter()
            .find(|&&id| id != host)
            .expect("bestowed aura should be on battlefield");
        assert_eq!(state.object(aura_bf).unwrap().attached_to, Some(host));
        assert!(state.event_log().iter().any(|ev| matches!(
            ev.kind,
            AtomicEventKind::AttachmentChanged {
                attachment,
                host: h,
                attached: true
            } if attachment == aura_bf && h == host
        )));

        // Case B: Bestow whose target leaves BF before resolution strips bestowed and resolves as creature.
        let bestow_hand2 = state.player(PlayerId(0)).unwrap().hand[2];
        state.object_mut(bestow_hand2).unwrap().card_def = CardDefId(2);
        state.mark_dirty(DirtyMask::TOPOLOGY);
        let stack_oid2 = match move_object(
            &mut state,
            bestow_hand2,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected stack move"),
        };
        state
            .object_mut(stack_oid2)
            .unwrap()
            .flags
            .insert(ObjectFlags::BESTOWED);
        state.mark_dirty(DirtyMask::DESIGNATIONS | DirtyMask::TOPOLOGY);
        let dead_id = state.player(PlayerId(1)).unwrap().library[0];
        {
            let se = state.stack_entries_mut().last_mut().unwrap();
            se.choices.bestowed = true;
            se.choices.alt_cast_kind = AltCastKind::Bestow;
            se.targets = vec![TargetRef::Object { id: dead_id }];
            se.choices.targets_by_spec = vec![vec![TargetRef::Object { id: dead_id }]];
        }
        assert!(!resolve_top_of_stack(&mut state).unwrap());
        let pr2 = state.pending_replacement().unwrap().clone();
        assert_eq!(
            state.pending_replacement_resume(),
            Some(ReplacementResumeHook::StackResolutionFinish {
                attach_target: None,
                is_adventure: false,
                shuffle: None,
            })
        );
        crate::choices::apply_choice_answer(
            &mut state,
            pr2.chooser,
            pr2.prompt_id,
            crate::action::ChoiceAnswer::YesNo { value: false },
        )
        .unwrap();
        let unbestowed = state
            .player(PlayerId(0))
            .unwrap()
            .battlefield
            .iter()
            .copied()
            .find(|&id| id != host && id != aura_bf)
            .expect("should resolve as creature");
        assert_eq!(state.object(unbestowed).unwrap().attached_to, None);
        assert!(
            !state
                .object(unbestowed)
                .unwrap()
                .flags
                .contains(ObjectFlags::BESTOWED)
        );
    }

    #[test]
    fn synth_modal_plus_base_target_order_and_activated_lki_modal() {
        let mut tables = InternTables::default();
        tables.counters.push("+1/+1".into());
        let land = CardDef {
            oracle_id: "synth_modal_land".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Modal Land".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Modal Land".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let modal_def = ModalDef {
            min: 1,
            max: 1,
            allow_repeat: false,
            not_again: None,
            up_to: false,
            conditional_choose_all: None,
            modes: vec![magic_ir::ModalMode {
                targets: vec![simple_target_spec(
                    TargetKind::Player,
                    magic_ir::ZoneMask::empty(),
                )],
                effect: vec![EffectStep {
                    op: EffectOp::GainLife {
                        set_life_total: false,
                    },
                    subject: magic_ir::Selector::Target { index: 1 },
                    actor: None,
                    amount: Some(Box::new(magic_ir::Amount::Const { n: 3 })),
                    optional: None,
                    gate: None,
                    bind_as: None,
                    do_this_once_per_turn: false,
                    reflexive_trigger: None,
                    span: Default::default(),
                }],
                span: Default::default(),
            }],
            per_mode_costs: vec![],
            opponent_chooses: None,
            pawprint_budget: None,
            pawprint_costs: vec![],
            dynamic_max: None,
            random_mode: false,
            prefix_effect: vec![],
            suffix_effect: vec![],
            conditional_choose_range: None,
            conditional_not_random: None,
            different_player_targets_per_mode: false,
        };
        let modal_spell = CardDef {
            oracle_id: "synth_modal_spell".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Modal Spell".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Modal Spell".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::INSTANT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![simple_target_spec(
                        TargetKind::Object,
                        magic_ir::ZoneMask::BATTLEFIELD,
                    )],
                    effect: vec![],
                    modal: Some(modal_def.clone()),
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let modal_creature = CardDef {
            oracle_id: "synth_modal_creature".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Modal Creature".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Modal Creature".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                    id: "act0".into(),
                    cost: vec![],
                    targets: vec![],
                    effect: vec![],
                    modal: Some(ModalDef {
                        modes: vec![magic_ir::ModalMode {
                            targets: vec![simple_target_spec(
                                TargetKind::Player,
                                magic_ir::ZoneMask::empty(),
                            )],
                            effect: vec![EffectStep {
                                op: EffectOp::GainLife {
                                    set_life_total: false,
                                },
                                subject: magic_ir::Selector::Target { index: 0 },
                                actor: None,
                                amount: Some(Box::new(magic_ir::Amount::Const { n: 4 })),
                                optional: None,
                                gate: None,
                                bind_as: None,
                                do_this_once_per_turn: false,
                                reflexive_trigger: None,
                                span: Default::default(),
                            }],
                            span: Default::default(),
                        }],
                        ..modal_def
                    }),
                    timing: magic_ir::Timing::Instant,
                    is_mana: false,
                    activation_restrictions: vec![],
                    activation_condition: None,
                    activator_who: None,
                    power_up_reduction: false,
                    x_cant_be_zero: false,
                    activation_cost_reduction: None,
                    activation_zones: magic_ir::ZoneMask::BATTLEFIELD,
                    cost_keyword: None,
                    intrinsic: false,
                    text: None,
                    grant_condition: None,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    span: Default::default(),
                })],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };

        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables,
                cards: vec![land, modal_spell, modal_creature],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 42).unwrap();

        // (a) Base target illegal (library card) + modal player target legal -> PartiallyIllegal keeps player!
        let card_oid = state.player(PlayerId(0)).unwrap().hand[0];
        state.object_mut(card_oid).unwrap().card_def = CardDefId(1);
        move_object(
            &mut state,
            card_oid,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap();
        let dead_bf = state.player(PlayerId(1)).unwrap().library[0];
        {
            let se = state.stack_entries_mut().last_mut().unwrap();
            se.choices.modes.push(0);
            se.targets = vec![
                TargetRef::Object { id: dead_bf },
                TargetRef::Player { id: PlayerId(0) },
            ];
            se.choices.targets_by_spec = vec![
                vec![TargetRef::Object { id: dead_bf }],
                vec![TargetRef::Player { id: PlayerId(0) }],
            ];
        }
        let specs = target_specs_for_stack_entry(&state, state.stack_entries().last().unwrap());
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].kind, TargetKind::Object);
        assert_eq!(specs[1].kind, TargetKind::Player);
        assert!(resolve_top_of_stack(&mut state).unwrap());
        assert_eq!(state.player(PlayerId(0)).unwrap().life, 23);

        // (b) Activated modal ability whose source left BF (LKI fallback) still revalidates modal target.
        let src_hand = state.player(PlayerId(0)).unwrap().hand[1];
        state.object_mut(src_hand).unwrap().card_def = CardDefId(2);
        state.mark_dirty(DirtyMask::TOPOLOGY);
        let src_bf = match move_object(
            &mut state,
            src_hand,
            Zone::Battlefield,
            MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected BF move"),
        };
        let lki = Arc::new(crate::picture::of(&state, src_bf).unwrap());
        move_object(
            &mut state,
            src_bf,
            Zone::Graveyard,
            MoveRawOptions::default(),
            None,
        )
        .unwrap();
        let mut act_choices = StackChoices::default();
        act_choices.modes.push(0);
        act_choices.targets_by_spec = vec![vec![TargetRef::Player { id: PlayerId(0) }]];
        let act_sid = state.allocate_stack_id();
        state.stack_mut().push(src_bf);
        state.stack_entries_mut().push(StackEntry {
            id: act_sid,
            kind: StackEntryKind::Activated {
                source: src_bf,
                ability_idx: 0,
                lki,
            },
            controller: PlayerId(0),
            choices: act_choices,
            targets: vec![TargetRef::Player { id: PlayerId(0) }],
            x_value: 0,
            paid_mana_colors: ColorMask::empty(),
        });
        state.mark_dirty(DirtyMask::TOPOLOGY);
        assert!(resolve_top_of_stack(&mut state).unwrap());
        assert_eq!(state.player(PlayerId(0)).unwrap().life, 27);
    }

    #[test]
    fn synth_adventure_replacement_pause_sets_on_an_adventure() {
        let tables = InternTables::default();
        let land = CardDef {
            oracle_id: "synth_adv_land".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Adv Land".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Adv Land".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let adv = CardDef {
            oracle_id: "synth_adv_card".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Adv Knight".into(),
            layout: CardLayout::Adventure,
            faces: vec![
                FaceDef {
                    name: "Synth Adv Knight".into(),
                    characteristics: Characteristics {
                        mana_cost: ManaCost::parse("{1}{W}"),
                        types: CardTypeMask::CREATURE,
                        subtypes: SmallVec::new(),
                        supertypes: SupertypeMask::empty(),
                        colors: ColorMask::W,
                        color_indicator: None,
                        pt: Some(magic_ir::PrintedPt::Fixed {
                            power: 2,
                            toughness: 2,
                        }),
                        loyalty: None,
                        defense: None,
                    },
                    abilities: vec![],
                    has_read_ahead: false,
                    prototype_spec: None,
                    cleaved_spell_spec: None,
                    fused_spell_spec: None,
                    gift_promised_spell_spec: None,
                    counts_which_mana: false,
                    as_cast: Vec::new(),
                },
                FaceDef {
                    name: "Synth Adv Quest".into(),
                    characteristics: Characteristics {
                        mana_cost: ManaCost::parse("{W}"),
                        types: CardTypeMask::SORCERY,
                        subtypes: SmallVec::new(),
                        supertypes: SupertypeMask::empty(),
                        colors: ColorMask::W,
                        color_indicator: None,
                        pt: None,
                        loyalty: None,
                        defense: None,
                    },
                    abilities: vec![AbilityDef::Spell(SpellAbility {
                        id: None,
                        additional_costs: vec![],
                        targets: vec![],
                        effect: vec![EffectStep {
                            op: EffectOp::GainLife {
                                set_life_total: false,
                            },
                            subject: magic_ir::Selector::PlayerRef {
                                player: magic_ir::PlayerRef::You,
                            },
                            actor: None,
                            amount: Some(Box::new(magic_ir::Amount::Const { n: 2 })),
                            optional: None,
                            gate: None,
                            bind_as: None,
                            do_this_once_per_turn: false,
                            reflexive_trigger: None,
                            span: Default::default(),
                        }],
                        modal: None,
                        cast_restrictions: vec![],
                        cast_condition: None,
                        x_cant_be_zero: false,
                        span: Default::default(),
                    })],
                    has_read_ahead: false,
                    prototype_spec: None,
                    cleaved_spell_spec: None,
                    fused_spell_spec: None,
                    gift_promised_spell_spec: None,
                    counts_which_mana: false,
                    as_cast: Vec::new(),
                },
            ],
            fully_supported: true,
            not_planned: None,
        };
        let make_exile_rep = |name: &str, tapped: bool| CardDef {
            oracle_id: name.to_ascii_lowercase(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: name.into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: name.into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::ENCHANTMENT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Replacement(magic_ir::ReplacementAbility {
                    replacement: magic_ir::ReplacementDef {
                        replaces: magic_ir::EventPattern {
                            event: magic_ir::EventKind::ZoneChange,
                            filter: magic_ir::EventFilter {
                                detail: Some(magic_ir::EventDetail::ZoneChange {
                                    from: magic_ir::ZoneMask::empty(),
                                    to: Some(Zone::Exile),
                                    from_anywhere: false,
                                    not_from_zone: None,
                                    not_to_zone: None,
                                    enters_untapped: false,
                                    dealt_damage_by_self_this_turn: false,
                                }),
                                ..Default::default()
                            },
                        },
                        with: magic_ir::ReplacementWith::ZoneChange {
                            mod_spec: Box::new(magic_ir::ZoneChangeMod {
                                to: Some(Zone::Exile),
                                tapped: Some(tapped),
                                ..Default::default()
                            }),
                        },
                        self_replacement: false,
                        who: None,
                        condition: None,
                    },
                    span: Default::default(),
                })],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };

        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables,
                cards: vec![
                    land,
                    adv,
                    make_exile_rep("Synth Exile Tapper", true),
                    make_exile_rep("Synth Exile Untapper", false),
                ],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 43).unwrap();
        for (idx, def_id) in [CardDefId(2), CardDefId(3)].into_iter().enumerate() {
            let h = state.player(PlayerId(0)).unwrap().hand[idx];
            state.object_mut(h).unwrap().card_def = def_id;
            move_object(
                &mut state,
                h,
                Zone::Battlefield,
                MoveRawOptions::default(),
                None,
            )
            .unwrap();
        }
        let adv_h = state.player(PlayerId(0)).unwrap().hand[2];
        state.object_mut(adv_h).unwrap().card_def = CardDefId(1);
        move_object(
            &mut state,
            adv_h,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap();
        {
            let se = state.stack_entries_mut().last_mut().unwrap();
            se.choices.alt_cast_kind = AltCastKind::AdventureHalf;
            se.choices.face_index = 1;
        }
        assert!(!resolve_top_of_stack(&mut state).unwrap());
        let pr = state
            .pending_replacement()
            .expect("expected exile replacement prompt")
            .clone();
        assert_eq!(
            state.pending_replacement_resume(),
            Some(ReplacementResumeHook::StackResolutionFinish {
                attach_target: None,
                is_adventure: true,
                shuffle: None,
            })
        );
        crate::choices::apply_choice_answer(
            &mut state,
            pr.chooser,
            pr.prompt_id,
            crate::action::ChoiceAnswer::PickReplacement { index: 0 },
        )
        .unwrap();
        let ex_id = state.player(PlayerId(0)).unwrap().exile[0];
        assert!(state.rare(ex_id).is_some_and(|r| r.on_an_adventure));
    }

    #[test]
    fn synth_divided_partial_illegality_cr608_2b() {
        let mut tables = InternTables::default();
        tables.keywords.push("hexproof".into());
        tables.counters.push("+1/+1".into());
        let kw_hexproof = magic_ir::KeywordId(0);
        let plus_counter = magic_ir::CounterId(0);

        let land = CardDef {
            oracle_id: "synth_div_cr608_land".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Div Land".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Div Land".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let bear = CardDef {
            oracle_id: "synth_div_cr608_bear".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Div Bear".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Div Bear".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{1}{G}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::G,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 3,
                        toughness: 3,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let mut div_spec = simple_target_spec(TargetKind::Object, magic_ir::ZoneMask::BATTLEFIELD);
        div_spec.filter.types_any = CardTypeMask::CREATURE;
        div_spec.min = 1;
        div_spec.max = 4;
        div_spec.divide_total = Some(Box::new(magic_ir::Amount::Const { n: 4 }));

        let div_dmg_spell = CardDef {
            oracle_id: "synth_div_cr608_dmg".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Divided Bolt".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Divided Bolt".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{R}"),
                    types: CardTypeMask::INSTANT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![div_spec.clone()],
                    effect: vec![EffectStep {
                        op: EffectOp::Damage {
                            source: None,
                            also_players: None,
                            divided: true,
                            excess_to_controller: false,
                            excess_to_controller_if_trample: false,
                            or_planeswalker_controlled_by: None,
                            damage_attacked_target_by_self: false,
                            soulfire_exile_damage_per_target: false,
                            cant_be_prevented: false,
                            each_creature_deals: None,
                        },
                        subject: magic_ir::Selector::Target { index: 0 },
                        actor: None,
                        amount: Some(Box::new(magic_ir::Amount::Const { n: 4 })),
                        optional: None,
                        gate: None,
                        bind_as: None,
                        do_this_once_per_turn: false,
                        reflexive_trigger: None,
                        span: Default::default(),
                    }],
                    modal: None,
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };

        let div_ctr_spell = CardDef {
            oracle_id: "synth_div_cr608_ctr".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Divided Counters".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Divided Counters".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{G}"),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::G,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![div_spec],
                    effect: vec![EffectStep {
                        op: EffectOp::PutCounters {
                            counter: Some(plus_counter),
                            multi_counters: vec![],
                            select: magic_ir::SelectionMod::default(),
                            divided: true,
                            allow_exile_counters: false,
                            remove_instead_of_add: false,
                            copy_counters_from: None,
                            choose_counter_on_subject_and_add_one: false,
                            conditional_counter_on_type: None,
                            cast_bolas_bonus_loyalty: false,
                        },
                        subject: magic_ir::Selector::Target { index: 0 },
                        actor: None,
                        amount: Some(Box::new(magic_ir::Amount::Const { n: 4 })),
                        optional: None,
                        gate: None,
                        bind_as: None,
                        do_this_once_per_turn: false,
                        reflexive_trigger: None,
                        span: Default::default(),
                    }],
                    modal: None,
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };

        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables,
                cards: vec![land, bear, div_dmg_spell, div_ctr_spell],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 707).unwrap();

        let spawn_p1_bear = |state: &mut GameState, idx: usize| -> ObjectId {
            let h = state.player(PlayerId(1)).unwrap().hand[idx];
            state.object_mut(h).unwrap().card_def = CardDefId(1);
            state.mark_dirty(DirtyMask::TOPOLOGY);
            match move_object(state, h, Zone::Battlefield, MoveRawOptions::default(), None).unwrap()
            {
                MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
                _ => panic!("expected BF move"),
            }
        };
        let bear_a = spawn_p1_bear(&mut state, 0);
        let bear_b = spawn_p1_bear(&mut state, 1);

        // Put Synth Divided Bolt on stack targeting [bear_a, bear_b] with divisions [(bear_a, 2), (bear_b, 2)].
        let bolt_h = state.player(PlayerId(0)).unwrap().hand[0];
        state.object_mut(bolt_h).unwrap().card_def = CardDefId(2);
        state.mark_dirty(DirtyMask::TOPOLOGY);
        let bolt_stack = match move_object(
            &mut state,
            bolt_h,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected Stack move"),
        };
        {
            let se = state.stack_entries_mut().last_mut().unwrap();
            assert_eq!(se.kind, StackEntryKind::Spell { object: bolt_stack });
            se.targets = vec![
                TargetRef::Object { id: bear_a },
                TargetRef::Object { id: bear_b },
            ];
            se.choices.targets_by_spec = vec![se.targets.clone()];
            se.choices.divisions = smallvec::smallvec![
                (TargetRef::Object { id: bear_a }, 2),
                (TargetRef::Object { id: bear_b }, 2),
            ];
        }

        // Grant bear_a hexproof before resolution -> bear_a becomes illegal, bear_b stays legal.
        let ts = state.allocate_timestamp();
        state.add_continuous_effect(crate::layers::predicates::TimedContinuousEffect {
            id: 1,
            source: None,
            controller: PlayerId(1),
            layer: magic_ir::Layer::Layer6,
            affected: crate::layers::predicates::ContinuousTarget::Objects(smallvec::smallvec![
                bear_a
            ]),
            modifier: magic_ir::LayerMod::AddKeywords {
                keywords: smallvec::smallvec![kw_hexproof],
                protection_attachment_exemption: None,
            },
            duration: magic_ir::Duration::EndOfTurn,
            timestamp: ts,
            expires_turn: None,
            expires_on_player: None,
            chosen_color: None,
            chosen_subtype: None,
            chosen_player: None,
            chosen_card_type: None,
            locked_pt: None,
            is_cda: false,
            while_it_has: None,
        });

        assert!(resolve_top_of_stack(&mut state).unwrap());
        assert_eq!(state.object(bear_a).unwrap().damage_marked, 0);
        assert_eq!(
            state.object(bear_b).unwrap().damage_marked,
            2,
            "CR 608.2b: legal target keeps locked-in 2 damage, never redistributed to 4"
        );

        // Also test divided PutCounters under partial illegality (bear_a still has hexproof).
        let ctr_h = state.player(PlayerId(0)).unwrap().hand[1];
        state.object_mut(ctr_h).unwrap().card_def = CardDefId(3);
        state.mark_dirty(DirtyMask::TOPOLOGY);
        let _ctr_stack = match move_object(
            &mut state,
            ctr_h,
            Zone::Stack,
            MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            MoveObjectOutcome::Moved(r) => r.new_id.unwrap(),
            _ => panic!("expected Stack move"),
        };
        {
            let se = state.stack_entries_mut().last_mut().unwrap();
            se.targets = vec![
                TargetRef::Object { id: bear_a },
                TargetRef::Object { id: bear_b },
            ];
            se.choices.targets_by_spec = vec![se.targets.clone()];
            se.choices.divisions = smallvec::smallvec![
                (TargetRef::Object { id: bear_a }, 2),
                (TargetRef::Object { id: bear_b }, 2),
            ];
        }
        assert!(resolve_top_of_stack(&mut state).unwrap());
        assert_eq!(state.counter_count(bear_a, plus_counter), 0);
        assert_eq!(state.counter_count(bear_b, plus_counter), 2);
    }
}
