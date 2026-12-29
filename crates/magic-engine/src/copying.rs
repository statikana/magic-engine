//! What a copy is (CR 707): what it copies, what's different about it, and the abilities it has on top.

use std::sync::Arc;

use magic_ir::{CopyModificationSpec, Duration, Layer, LayerMod, RoundMode, TokenSpec};
use smallvec::SmallVec;

use crate::id::{ObjectId, PlayerId};
use crate::layers::predicates::{ContinuousTarget, TimedContinuousEffect};
use crate::state::{
    CopiableState, DirtyMask, GameState, LkiSnapshot, ObjectFlags, TOKEN_CARD_DEF_ID,
};

/// What gets copied. A token has no card, only what it was made with.
#[derive(Clone)]
pub(crate) struct Original {
    pub copiable: Arc<CopiableState>,
    pub token: Option<Arc<TokenSpec>>,
}

/// As it is now, wherever it is.
pub(crate) fn of(
    state: &GameState,
    id: ObjectId,
    except: Option<&CopyModificationSpec>,
) -> Option<Original> {
    let object = state.object(id)?;
    let rare = state.rare(id);
    let transformed = object.flags.contains(ObjectFlags::TRANSFORMED);
    let merged = rare.map(|r| r.merged_components.iter().map(|m| m.card_def).collect());
    let printed = CopiableState {
        card_def: object.card_def,
        face_index: Some(object.active_face_index()),
        fused: rare.is_some_and(|r| r.fused),
        is_single_face_copy: transformed || rare.is_some_and(|r| r.is_single_face_copy),
        prototyped: object.flags.contains(ObjectFlags::PROTOTYPED),
        merged_components: merged.unwrap_or_default(),
        except: None,
        modifications: None,
    };
    let copied = rare.and_then(|r| r.copiable.as_deref()).cloned();
    let token = rare.and_then(|r| r.token_spec.clone());
    Some(changed(copied.unwrap_or(printed), token, except))
}

/// As it last was (CR 608.2h).
pub(crate) fn as_it_was(lki: &LkiSnapshot, except: Option<&CopyModificationSpec>) -> Original {
    let printed = CopiableState {
        card_def: lki.card_def,
        face_index: (lki.card_def != TOKEN_CARD_DEF_ID).then_some(lki.active_face_index),
        fused: false,
        is_single_face_copy: false,
        prototyped: false,
        merged_components: SmallVec::new(),
        except: None,
        modifications: None,
    };
    let copied = lki.copiable.as_deref().cloned();
    changed(copied.unwrap_or(printed), lki.token_spec.clone(), except)
}

/// "Except it's a Bird": on top of what the original was except (CR 707.9b).
fn changed(
    mut copiable: CopiableState,
    token: Option<Arc<TokenSpec>>,
    except: Option<&CopyModificationSpec>,
) -> Original {
    if let Some(next) = except {
        copiable.modifications = Some(match copiable.modifications.take() {
            Some(before) => compose(before, next.clone()),
            None => next.clone(),
        });
    }
    let token = token.filter(|_| copiable.card_def == TOKEN_CARD_DEF_ID);
    Original {
        copiable: Arc::new(copiable),
        token,
    }
}

pub(crate) fn become_copy(state: &mut GameState, id: ObjectId, of: &Original) {
    if let Some(rare) = state.rare_or_default(id) {
        rare.copiable = Some(Arc::clone(&of.copiable));
        rare.token_spec.clone_from(&of.token);
    }
    take_on(state, id);
    state.mark_dirty(DirtyMask::TOPOLOGY | DirtyMask::CONTINUOUS_EFFECTS);
}

/// Gives it the abilities it has on top of what a card says: what a token was made with, and "except it
/// has ...". They belong to what it is (CR 707.9a), so they're older than anything that takes abilities
/// away. What it had like that before is gone.
pub(crate) fn take_on(state: &mut GameState, id: ObjectId) {
    let (Some(object), Some(rare)) = (state.object(id), state.rare(id)) else {
        return;
    };
    let controller = object.controller;
    let before = rare.own_abilities.clone();
    let made_with = rare.token_spec.as_deref();
    let mut texts = made_with.map_or_else(Vec::new, token_abilities);
    let except = rare
        .copiable
        .as_ref()
        .and_then(|c| c.modifications.as_ref());
    texts.extend(
        except
            .into_iter()
            .flat_map(|e| e.added_ability_texts.iter().cloned()),
    );
    if before.is_empty() && texts.is_empty() {
        return;
    }
    state.retain_continuous_effects(|e| !before.contains(&e.id));
    let given = texts
        .iter()
        .filter_map(|t| state.db().quoted.abilities.get(t));
    let given: Vec<_> = given.flatten().cloned().collect();
    let given = given.into_iter().enumerate();
    let own = given.map(|(nth, ability)| give(state, id, controller, ability, nth as u64));
    let own: SmallVec<[u64; 2]> = own.collect();
    if let Some(rare) = state.rare_or_default(id) {
        rare.own_abilities = own;
    }
    state.mark_dirty(DirtyMask::CONTINUOUS_EFFECTS);
}

fn give(
    state: &mut GameState,
    to: ObjectId,
    controller: PlayerId,
    ability: magic_ir::AbilityDef,
    timestamp: u64,
) -> u64 {
    let id = crate::effects::vm::allocate_continuous_effect_id(state);
    state.add_continuous_effect(TimedContinuousEffect {
        id,
        source: Some(to),
        controller,
        layer: Layer::Layer6,
        affected: ContinuousTarget::Objects(SmallVec::from_slice(&[to])),
        modifier: LayerMod::GrantAbility {
            names_giver: false,
            ability: Box::new(ability),
        },
        duration: Duration::Permanent,
        timestamp,
        expires_turn: None,
        expires_on_player: None,
        chosen_color: None,
        chosen_subtype: None,
        chosen_player: None,
        chosen_card_type: None,
        locked_pt: None,
        is_cda: false,
    });
    id
}

/// What a token says: what it was made with, or what its name stands for.
pub(crate) fn token_abilities(spec: &TokenSpec) -> Vec<String> {
    let mut named = magic_ir::NAMED_TOKENS.iter();
    match named.find(|(name, _)| *name == spec.name) {
        Some((_, text)) => vec![(*text).to_string()],
        None => spec.quoted_abilities.clone(),
    }
}

fn halve_copy_pt(v: i32, round: RoundMode) -> i32 {
    match round {
        RoundMode::Up => (v + 1).div_euclid(2),
        RoundMode::Down => v.div_euclid(2),
    }
}

fn compose(mut base: CopyModificationSpec, next: CopyModificationSpec) -> CopyModificationSpec {
    let (name, override_name) = if let Some(ov) = next.override_name {
        (next.name.or(base.name), Some(ov))
    } else if next.name.is_some() && !next.keep_self_name {
        (next.name, None)
    } else {
        (base.name, base.override_name)
    };

    let (set_types, add_types) = if next.set_types.is_some() {
        (next.set_types, next.add_types)
    } else {
        (base.set_types, base.add_types | next.add_types)
    };

    let add_supertypes = (base.add_supertypes & !next.remove_supertypes) | next.add_supertypes;
    let remove_supertypes =
        (base.remove_supertypes & !next.add_supertypes) | next.remove_supertypes;

    let (set_subtypes, add_subtypes) = if next.set_subtypes.is_some() {
        (next.set_subtypes, next.add_subtypes)
    } else {
        let mut merged = base.add_subtypes;
        for st in next.add_subtypes {
            if !merged.contains(&st) {
                merged.push(st);
            }
        }
        (base.set_subtypes, merged)
    };

    let (set_colors, add_colors) = if next.set_colors.is_some() {
        (next.set_colors, next.add_colors)
    } else {
        (base.set_colors, base.add_colors | next.add_colors)
    };

    let mut add_keywords = base.add_keywords;
    for kw in next.add_keywords {
        if !add_keywords.contains(&kw) {
            add_keywords.push(kw);
        }
    }

    if let Some(base_round) = base.halve_pt
        && (next.power.is_some() || next.toughness.is_some() || next.halve_pt.is_some())
    {
        base.power = base.power.map(|p| halve_copy_pt(p, base_round));
        base.toughness = base.toughness.map(|t| halve_copy_pt(t, base_round));
    }
    let power = next.power.or(base.power);
    let toughness = next.toughness.or(base.toughness);
    let halve_pt = if next.halve_pt.is_some() {
        next.halve_pt
    } else if next.power.is_none() && next.toughness.is_none() {
        base.halve_pt
    } else {
        None
    };

    let mut added_ability_texts = base.added_ability_texts;
    added_ability_texts.extend(next.added_ability_texts);

    CopyModificationSpec {
        name,
        keep_self_name: next.keep_self_name,
        override_name,
        power,
        toughness,
        set_colors,
        add_colors,
        add_types,
        set_types,
        add_subtypes,
        set_subtypes,
        add_supertypes,
        remove_supertypes,
        add_keywords,
        no_mana_cost: base.no_mana_cost || next.no_mana_cost,
        added_ability_texts,
        halve_pt,
        keep_this_ability: base.keep_this_ability || next.keep_this_ability,
        additional_counters: next.additional_counters,
        conditional_counters: next.conditional_counters,
        conditional_type_counters: next.conditional_type_counters,
    }
}
