//! What a copy is (CR 707): what it copies, what's different about it, and the abilities it has on top.

use std::sync::Arc;

use magic_ir::{
    CardDef, CardDefId, CardLayout, CardTypeMask, ColorMask, CopyModificationSpec, Duration,
    FACE_DOWN_WARD, Layer, LayerMod, RoundMode, TokenSpec,
};
use smallvec::SmallVec;

use crate::faces::{card_is_two_sided, two_sided};
use crate::id::{ObjectId, PlayerId};
use crate::layers::predicates::{ContinuousTarget, TimedContinuousEffect};
use crate::state::{
    CopiableState, DirtyMask, FaceDownSpec, GameState, LkiSnapshot, ObjectFlags, TOKEN_CARD_DEF_ID,
};

/// What gets copied. A token has no card, only what it was made with.
#[derive(Clone)]
pub(crate) struct Original {
    pub copiable: Arc<CopiableState>,
    pub token: Option<Arc<TokenSpec>>,
    /// It has two faces, and this one is up. A token that copies it has both (CR 707.8a).
    pub of_two: Option<u8>,
}

/// As it is now, wherever it is.
pub(crate) fn of(
    state: &GameState,
    id: ObjectId,
    except: Option<&CopyModificationSpec>,
) -> Option<Original> {
    let object = state.object(id)?;
    let rare = state.rare(id);
    if object.is_face_down() {
        let (copiable, token) = face_down(rare.and_then(|r| r.face_down.as_deref()));
        return Some(changed(copiable, Some(token), except));
    }
    let two_sided = two_sided(state, id);
    let own = object.active_face_index();
    let merged = rare.map(|r| r.merged_components.iter().map(|m| m.card_def).collect());
    let printed = CopiableState {
        fused: rare.is_some_and(|r| r.fused),
        prototyped: object.flags.contains(ObjectFlags::PROTOTYPED),
        merged_components: merged.unwrap_or_default(),
        ..face_of(state, object.card_def, own)
    };
    let copied = rare.and_then(|r| r.copiable.as_deref()).cloned();
    let copied = copied.map(|c| CopiableState {
        face_index: c.face_index.or(two_sided.then_some(own)),
        ..c
    });
    let token = rare.and_then(|r| r.token_spec.clone());
    Some(Original {
        of_two: two_sided.then_some(own),
        ..changed(copied.unwrap_or(printed), token, except)
    })
}

/// As it last was (CR 608.2h).
pub(crate) fn as_it_was(
    state: &GameState,
    lki: &LkiSnapshot,
    except: Option<&CopyModificationSpec>,
) -> Original {
    let own = lki.active_face_index;
    let copied = lki.copiable.as_deref().cloned();
    let one_face = copied.as_ref().is_some_and(|c| c.face_index.is_some());
    let two_sided = match &lki.token_spec {
        Some(token) => token.other_side.is_some(),
        None => !one_face && card_is_two_sided(state.db(), lki.card_def),
    };
    let shown = match copied {
        Some(c) => CopiableState {
            face_index: c.face_index.or(two_sided.then_some(own)),
            ..c
        },
        None => face_of(state, lki.card_def, own),
    };
    Original {
        of_two: two_sided.then_some(own),
        ..changed(shown, lki.token_spec.clone(), except)
    }
}

/// One face of a card, as it's printed.
fn face_of(state: &GameState, card: CardDefId, face: u8) -> CopiableState {
    // Being flipped is a status, and those aren't copied (CR 707.2). The copy can flip by itself.
    let flips = |c: &CardDef| c.layout == CardLayout::Flip;
    let flips = state.db().get(card).is_some_and(flips);
    let nothing = card == TOKEN_CARD_DEF_ID;
    CopiableState {
        card_def: card,
        face_index: (!nothing && !flips).then_some(face),
        fused: false,
        prototyped: false,
        merged_components: SmallVec::new(),
        except: None,
        modifications: None,
    }
}

/// What a face-down object has to copy: a creature without a name, face up (CR 707.2, 708.2). Not which card
/// it is.
pub(crate) fn face_down(looks: Option<&FaceDownSpec>) -> (CopiableState, Arc<TokenSpec>) {
    let plain = FaceDownSpec::default();
    let looks = looks.unwrap_or(&plain);
    let size = looks.pt;
    let ward = looks.ward_cost.is_some();
    let token = TokenSpec {
        name: String::new(),
        power: size.map_or(0, |s| s.power),
        toughness: size.map_or(0, |s| s.toughness),
        colors: looks.colors,
        types: looks.types,
        supertypes: looks.supertypes,
        subtypes: looks.subtypes.iter().copied().collect(),
        type_line: String::new(),
        keywords: SmallVec::new(),
        tapped: false,
        quoted_abilities: ward
            .then(|| FACE_DOWN_WARD.to_string())
            .into_iter()
            .collect(),
        legendary: false,
        other_side: None,
    };
    let copiable = CopiableState {
        card_def: TOKEN_CARD_DEF_ID,
        face_index: None,
        fused: false,
        prototyped: false,
        merged_components: SmallVec::new(),
        except: None,
        modifications: None,
    };
    (copiable, Arc::new(token))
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
        of_two: None,
    }
}

/// It's a copy now, of the face that's up only (CR 707.8a).
pub(crate) fn become_copy(state: &mut GameState, id: ObjectId, of: &Original) {
    let mut of = of.clone();
    if let Some(token) = of.token.as_mut().filter(|t| t.other_side.is_some()) {
        Arc::make_mut(token).other_side = None;
    }
    look_like(state, id, &of);
}

/// A double-faced token has its other side up now, with what that says (CR 701.27a).
pub(crate) fn turn_token_over(state: &mut GameState, id: ObjectId) {
    let Some(up) = state.rare(id).and_then(|r| r.token_spec.as_deref()) else {
        return;
    };
    let mut up = up.clone();
    let Some(mut other) = up.other_side.take() else {
        return;
    };
    other.other_side = Some(Box::new(up));
    if let Some(rare) = state.rare_or_default(id) {
        rare.token_spec = Some(Arc::new(*other));
    }
    take_on(state, id);
}

/// The other side of a token with this name (CR 111.10i).
pub(crate) fn other_side(state: &GameState, token: &TokenSpec) -> Option<Box<TokenSpec>> {
    (token.name == "Incubator" && token.other_side.is_none()).then(|| {
        let phyrexian = state.db().subtype_id("Phyrexian");
        Box::new(TokenSpec {
            name: "Phyrexian Token".into(),
            power: 0,
            toughness: 0,
            colors: ColorMask::empty(),
            types: CardTypeMask::ARTIFACT | CardTypeMask::CREATURE,
            supertypes: Default::default(),
            subtypes: phyrexian.into_iter().collect(),
            type_line: "Token Artifact Creature — Phyrexian".into(),
            keywords: SmallVec::new(),
            tapped: false,
            quoted_abilities: Vec::new(),
            legendary: false,
            other_side: None,
        })
    })
}

pub(crate) fn look_like(state: &mut GameState, id: ObjectId, of: &Original) {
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
        while_it_has: None,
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
