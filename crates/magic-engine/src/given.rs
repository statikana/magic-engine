//! Keywords that cards have while they're in a hand or a graveyard, because something gives them: "each
//! creature card in your graveyard has unearth {2}{B}", "target instant card in your graveyard gains
//! flashback until end of turn". What they do is the same as when they're printed on the card.

use std::borrow::Cow;

use magic_ir::{
    AbilityDef, ActivatedAbility, ColorMask, CostDef, FaceDef, GivenKeyword, GivenPrice,
    KeywordDef, ManaCost, StaticBody, Zone,
};

use crate::eval::{BoardView, EvalContext, evaluate_condition};
use crate::filter::matches_object_filter;
use crate::id::ObjectId;
use crate::legality::{ResolvedActivatedAbility, find_keyword};
use crate::state::{GameState, LayerCache, StaticPresenceFlags};

/// The abilities a card is given are counted from here, so that they're never taken for its own.
const FIRST: u16 = 10_000;

/// Everything this card is given where it is.
fn to_card<'a>(
    state: &'a GameState,
    cache: &'a LayerCache,
    card: ObjectId,
) -> Vec<&'a GivenKeyword> {
    let mut out = Vec::new();
    let Some(object) = state.object(card) else {
        return out;
    };
    if !matches!(object.zone, Zone::Hand | Zone::Graveyard) {
        return out;
    }
    let now = state.turn_number();
    if let Some(rare) = state.rare(card) {
        let this_turn = rare.given.iter().filter(|(turn, _)| *turn == now);
        out.extend(this_turn.map(|(_, given)| given));
    }
    if !cache
        .static_presence
        .contains(StaticPresenceFlags::CARDS_HAVE)
    {
        return out;
    }
    let players = state.players().iter();
    for &source in players.flat_map(|p| p.battlefield.iter().chain(&p.command)) {
        let Some(giver) = state.object(source).filter(|o| !o.is_phased_out()) else {
            continue;
        };
        let evaluated = cache.get(source);
        if evaluated.is_some_and(|e| e.lost_all_abilities) {
            continue;
        }
        let controller = evaluated.map_or(giver.controller, |e| e.controller);
        let ctx = EvalContext::for_source(controller, source).with_board(BoardView::Cached(cache));
        for ability in crate::faces::active_abilities_for_object(state, source, &ctx) {
            let AbilityDef::Static(st) = ability.ability else {
                continue;
            };
            let StaticBody::CardsHave { filter, given } = &st.static_def.body else {
                continue;
            };
            let when = st.static_def.condition.as_deref();
            if when.is_none_or(|c| evaluate_condition(state, c, &ctx))
                && matches_object_filter(state, card, filter, &ctx)
            {
                out.push(given);
            }
        }
    }
    out
}

/// The mana of its price, for this card.
fn mana(given: &GivenKeyword, face: &FaceDef) -> Option<ManaCost> {
    let own = &face.characteristics.mana_cost;
    Some(match given.price.as_ref()? {
        GivenPrice::Mana { cost } => cost.clone(),
        GivenPrice::ItsManaCost { less } => {
            let mut cost = own.clone();
            cost.generic = cost.generic.saturating_sub(u32::from(*less));
            cost
        }
        GivenPrice::ItsManaValue => ManaCost {
            generic: own.mana_value(),
            ..Default::default()
        },
    })
}

/// Each time this card has the keyword: printed on it, and given to it.
pub(crate) fn keywords<'a>(
    state: &'a GameState,
    cache: &'a LayerCache,
    card: ObjectId,
    face: &'a FaceDef,
    name: &str,
) -> Vec<Cow<'a, KeywordDef>> {
    let db = state.db();
    let own = find_keyword(face, db, name).map(Cow::Borrowed);
    let mut out: Vec<Cow<'a, KeywordDef>> = own.into_iter().collect();
    for given in to_card(state, cache, card) {
        let called = db.keyword_name(given.keyword);
        if called.is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            out.push(Cow::Owned(KeywordDef {
                cost: mana(given, face),
                cost_defs: given.plus.clone(),
                ..KeywordDef::of(given.keyword)
            }));
        }
    }
    out
}

/// What can be activated because of it: unearth, embalm, scavenge, cycling, ninjutsu.
pub(crate) fn abilities<'a>(
    state: &'a GameState,
    cache: &'a LayerCache,
    card: ObjectId,
) -> Vec<ResolvedActivatedAbility<'a>> {
    let Some(object) = state.object(card) else {
        return Vec::new();
    };
    let face = state.db().get(object.card_def);
    let Some(face) = face.and_then(|c| c.faces.first()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for given in to_card(state, cache, card) {
        let Some(text) = &given.ability else {
            continue;
        };
        let all = state.db().quoted.abilities.get(text).into_iter().flatten();
        for ability in all {
            let AbilityDef::Activated(ability) = ability else {
                continue;
            };
            let mut ability: ActivatedAbility = ability.clone();
            ability.text = Some(text.clone());
            if let Some(cost) = mana(given, face) {
                ability.cost.retain(|c| !matches!(c, CostDef::Mana { .. }));
                let mana = CostDef::Mana {
                    cost,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                };
                ability.cost.insert(0, mana);
            }
            out.push(ResolvedActivatedAbility {
                given_by: None,
                ability_index: FIRST + out.len() as u16,
                ability: Cow::Owned(ability),
                source_card_def: object.card_def,
                face_index: 0,
                mana_as_any_color: false,
                grant_once_each_turn: false,
            });
        }
    }
    out
}

/// Whether anything may be given to cards at all: most games have nothing like that.
pub(crate) fn could_be(state: &GameState, cache: &LayerCache, card: ObjectId) -> bool {
    let all = StaticPresenceFlags::CARDS_HAVE;
    cache.static_presence.contains(all) || state.rare(card).is_some_and(|r| !r.given.is_empty())
}

/// "Has foretell. Its foretell cost is equal to its mana cost reduced by {2}."
#[cfg(test)]
pub(crate) fn for_less(keyword: magic_ir::KeywordId, less: u16) -> Box<GivenKeyword> {
    Box::new(GivenKeyword {
        keyword,
        price: Some(GivenPrice::ItsManaCost { less }),
        plus: Vec::new(),
        ability: None,
    })
}
