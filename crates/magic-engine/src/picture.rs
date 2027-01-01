//! How an object is at this moment, to know it by once it's gone (CR 603.10, 608.2h). Every
//! [`LkiSnapshot`] is made here.

use std::sync::Arc;

use magic_ir::{CardTypeMask, ColorMask, SupertypeMask, Zone};
use smallvec::SmallVec;

use crate::eval::{BoardView, EvalContext, OffBattlefieldChars, off_battlefield_characteristics};
use crate::id::{ObjectId, PlayerId};
use crate::state::{
    EvaluatedObject, GameObject, GameState, LkiSnapshot, ObjectFlags, TOKEN_CARD_DEF_ID,
};

/// As it is now, wherever it is.
pub(crate) fn of(state: &GameState, id: ObjectId) -> Option<LkiSnapshot> {
    let obj = state.object(id)?;
    if obj.zone == Zone::Battlefield
        && let Some(seen) = state.evaluate_board().get(id)
    {
        return on_the_battlefield(state, id, seen);
    }
    let ctx = EvalContext::new(obj.controller);
    let chars = off_battlefield_characteristics(state, id, obj, obj.zone, &ctx);
    elsewhere(state, id, chars)
}

/// A spell that was cast this turn, as it was then. Whoever asks says which board there is: while the
/// board is being worked out, asking for a new one would wait for itself.
pub(crate) fn of_cast(
    state: &GameState,
    spell: &crate::events::SpellCast,
    board: BoardView<'_>,
) -> LkiSnapshot {
    let mut flags = ObjectFlags::empty();
    flags.set(ObjectFlags::FACE_DOWN, spell.face_down);
    flags.set(ObjectFlags::IS_COMMANDER, spell.commander);
    let mut card = GameObject::new(spell.card, spell.who, Zone::Stack, 0, flags);
    card.active_face_index = spell.face;
    // Whatever has that id by now isn't this spell any more.
    let gone = crate::state::NONE_OBJECT_ID;
    let ctx = EvalContext::new(spell.who).with_board(board);
    let chars = off_battlefield_characteristics(state, gone, &card, Zone::Stack, &ctx);
    let x = u32::from(spell.x) * u32::from(chars.mana_cost.x_count);
    LkiSnapshot {
        card_def: spell.card,
        last_zone: Zone::Stack,
        is_commander: spell.commander,
        face_down: spell.face_down,
        active_face_index: spell.face,
        name: chars.name,
        pt: chars.pt,
        types: chars.types,
        subtypes: chars.subtypes,
        supertypes: chars.supertypes,
        colors: chars.colors,
        mana_value: chars.mana_value + x,
        keywords: chars.keywords,
        has_all_creature_types: chars.has_all_creature_types,
        ..nothing(spell.id, spell.who)
    }
}

/// As it last was, if it's gone already, and otherwise as it is now.
pub(crate) fn remembered(state: &GameState, id: ObjectId) -> Option<Arc<LkiSnapshot>> {
    match state.lki(id) {
        Some(last) => Some(Arc::new(last.clone())),
        None => of(state, id).map(Arc::new),
    }
}

/// When nobody can say what it was.
pub(crate) fn nothing(object_id: ObjectId, controller: PlayerId) -> LkiSnapshot {
    LkiSnapshot {
        object_id,
        card_def: TOKEN_CARD_DEF_ID,
        name: String::new(),
        owner: controller,
        controller,
        last_zone: Zone::Stack,
        pt: None,
        types: CardTypeMask::empty(),
        subtypes: SmallVec::new(),
        supertypes: SupertypeMask::empty(),
        colors: ColorMask::empty(),
        mana_value: 0,
        keywords: SmallVec::new(),
        counters: SmallVec::new(),
        damage_marked: 0,
        is_token: false,
        is_commander: false,
        tapped: false,
        phased_out: false,
        face_down: false,
        lost_all_abilities: false,
        has_all_creature_types: false,
        attached_ids: SmallVec::new(),
        attached_to: None,
        flags: magic_ir::FilterFlags::empty(),
        chosen_color: None,
        chosen_subtype: None,
        chosen_card_name: None,
        active_face_index: 0,
        copiable: None,
        token_spec: None,
        mana_spent: None,
    }
}

/// A permanent, with everything that applies to it (CR 613).
pub(crate) fn on_the_battlefield(
    state: &GameState,
    id: ObjectId,
    seen: &EvaluatedObject,
) -> Option<LkiSnapshot> {
    let obj = state.object(id)?;
    let name = match &seen.name_override {
        Some(name) => name.clone(),
        None => {
            let ctx = EvalContext::new(obj.controller).with_board(BoardView::BaseOnly);
            crate::eval::object_name_in_ctx(state, id, &ctx)
        }
    };
    let mut out = itself(state, id)?;
    if obj.zone == Zone::Battlefield {
        let all = state.players().iter().flat_map(|p| &p.battlefield);
        let on_it = |c: &&ObjectId| {
            let on = state.object(**c);
            on.is_some_and(|o| o.attached_to == Some(id))
        };
        out.attached_ids = all.filter(on_it).copied().collect();
    }
    out.name = name;
    out.controller = seen.controller;
    out.pt = seen.pt;
    out.types = seen.types;
    out.subtypes = seen.subtypes.clone();
    out.supertypes = seen.supertypes;
    out.colors = seen.colors;
    out.mana_value = seen.mana_value;
    out.keywords = seen.keywords.clone();
    out.lost_all_abilities = seen.lost_all_abilities;
    out.flags = crate::filter::flags_now(state, id);
    out.has_all_creature_types = seen.has_all_creature_types;
    Some(out)
}

/// A card in a hand or a graveyard, a spell and so on.
pub(crate) fn elsewhere(
    state: &GameState,
    id: ObjectId,
    chars: OffBattlefieldChars,
) -> Option<LkiSnapshot> {
    let mut out = itself(state, id)?;
    out.name = chars.name;
    out.pt = chars.pt;
    out.types = chars.types;
    out.subtypes = chars.subtypes;
    out.supertypes = chars.supertypes;
    out.colors = chars.colors;
    out.mana_value = chars.mana_value;
    out.keywords = chars.keywords;
    out.has_all_creature_types = chars.has_all_creature_types;
    Some(out)
}

/// What doesn't depend on anything else: where it is, its counters, what was chosen for it.
fn itself(state: &GameState, id: ObjectId) -> Option<LkiSnapshot> {
    let obj = state.object(id)?;
    let rare = state.rare(id);
    let (copiable, token_spec) = if obj.is_face_down() {
        let looks = rare.and_then(|r| r.face_down.as_deref());
        let (copiable, token) = crate::copying::face_down(looks);
        (Some(Arc::new(copiable)), Some(token))
    } else {
        let copiable = rare.and_then(|r| r.copiable.clone());
        (copiable, rare.and_then(|r| r.token_spec.clone()))
    };
    Some(LkiSnapshot {
        card_def: obj.card_def,
        owner: obj.owner,
        last_zone: obj.zone,
        counters: state.counters(id).iter().copied().collect(),
        damage_marked: obj.damage_marked,
        is_token: obj.is_token(),
        is_commander: obj.is_commander(),
        tapped: obj.flags.contains(ObjectFlags::TAPPED),
        phased_out: obj.is_phased_out(),
        face_down: obj.is_face_down(),
        attached_to: obj.attached_to,
        chosen_color: rare.and_then(|r| r.chosen_color),
        chosen_subtype: rare.and_then(|r| r.chosen_subtype),
        chosen_card_name: rare.and_then(|r| r.chosen_card_name.clone()),
        active_face_index: obj.active_face_index(),
        copiable,
        token_spec,
        mana_spent: rare
            .filter(|r| r.mana_spent_count > 0)
            .map(|r| Arc::new(crate::mana_from::on_it(r))),
        ..nothing(id, obj.controller)
    })
}
