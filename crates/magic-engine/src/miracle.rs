//! Miracle (CR 702.94).
//!
//! What's drawn as the first card of a turn waits here with each of its miracle costs. Its player is
//! asked, before anybody could do anything, whether they reveal it: if they do, an ability triggers
//! that lets them cast it. The rules let them reveal it as they draw it, so in the middle of an
//! effect; when the same effect takes it out of the hand again there's nothing left to cast, and
//! nobody is asked.

use magic_ir::{
    AbilityDef, CastFreeSpec, EffectOp, KeywordDef, ManaCost, NamedAltCostKind,
    ReflexiveTriggerSpec, Selector, StaticBody, Zone,
};
use serde::{Deserialize, Serialize};

use crate::action::{ChoiceRequest, DecisionState};
use crate::effects::keywords_do::does;
use crate::eval::{BoardView, EvalContext, evaluate_condition};
use crate::filter::matches_object_filter;
use crate::id::{ObjectId, PlayerId};
use crate::state::{
    EngineError, GameState, PendingPromptContext, PromptOwner, SbaPromptKind, StaticPresenceFlags,
};
use crate::triggers::{PendingReflexiveTrigger, queue_reflexive_trigger};

const NAME: &str = "miracle";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Miracle {
    pub player: PlayerId,
    pub card: ObjectId,
    pub cost: ManaCost,
}

/// When it's the first card this player has drawn this turn.
pub(crate) fn drawn(state: &mut GameState, player: PlayerId, card: ObjectId) {
    // Most cards ever printed have none, and nothing gives it.
    if state.db().keyword_id(NAME).is_none() {
        return;
    }
    let costs = costs(state, player, card);
    let all = costs.into_iter().map(|cost| Miracle { player, card, cost });
    state.miracles_mut().extend(all);
}

fn costs(state: &GameState, player: PlayerId, card: ObjectId) -> Vec<ManaCost> {
    let object = state.object(card);
    let there = object.filter(|o| o.zone == Zone::Hand && o.owner == player);
    let face = there.and_then(|o| state.db().get(o.card_def)?.faces.first());
    let Some(face) = face else {
        return Vec::new();
    };
    let named = |id| {
        let name = state.db().keyword_name(id);
        name.is_some_and(|n| n.eq_ignore_ascii_case(NAME))
    };
    let own = face.abilities.iter().filter_map(|a| match a {
        AbilityDef::Keyword(k) if named(k.keyword.keyword) => KeywordDef::mana_price(&k.keyword),
        _ => None,
    });
    let mut costs: Vec<ManaCost> = own.collect();
    let cache = state.evaluate_board();
    let any = StaticPresenceFlags::KEYWORDS_IN_HAND;
    let Some(p) = state
        .player(player)
        .filter(|_| cache.static_presence.contains(any))
    else {
        return costs;
    };
    for &source in p.battlefield.iter().chain(&p.command) {
        let here = state.object(source).is_some_and(|o| !o.is_phased_out());
        if !here || cache.get(source).is_some_and(|e| e.lost_all_abilities) {
            continue;
        }
        let ctx = EvalContext::for_source(player, source).with_board(BoardView::Cached(cache));
        for a in crate::faces::active_abilities_for_object(state, source, &ctx) {
            let AbilityDef::Static(st) = a.ability else {
                continue;
            };
            let StaticBody::GrantHandKeyword {
                keyword,
                filter,
                cost,
                reduce_generic,
            } = &st.static_def.body
            else {
                continue;
            };
            let when = st.static_def.condition.as_deref();
            if !named(*keyword)
                || !when.is_none_or(|c| evaluate_condition(state, c, &ctx))
                || !matches_object_filter(state, card, filter, &ctx)
            {
                continue;
            }
            costs.push(cost.clone().unwrap_or_else(|| {
                let mut own = face.characteristics.mana_cost.clone();
                own.generic = own.generic.saturating_sub(u32::from(*reduce_generic));
                own
            }));
        }
    }
    costs
}

/// Asks about the next one that's still in the hand. Whether somebody has to answer.
pub(crate) fn ask(state: &mut GameState) -> Option<(u32, PlayerId)> {
    while let Some(next) = state.miracles().first().cloned() {
        let there = state.object(next.card).is_some_and(|o| {
            o.zone == Zone::Hand && state.player(next.player).is_some_and(|p| !p.lost)
        });
        if !there {
            state.miracles_mut().remove(0);
            continue;
        }
        let def = state.object(next.card).map(|o| o.card_def);
        let name = def.and_then(|d| state.db().get(d));
        let name = name.map_or("it", |c| c.name.as_str()).to_string();
        let prompt_id = state.allocate_prompt_id();
        let request = ChoiceRequest::YesNo {
            prompt_id,
            label: format!("Reveal {name} for its miracle cost, {}?", next.cost),
        };
        state.set_pending_prompt(Some(PendingPromptContext {
            prompt_id,
            chooser: next.player,
            request: request.clone(),
            owner: PromptOwner::Sba(SbaPromptKind::Miracle { card: next.card }),
        }));
        state.set_decision(DecisionState::Prompt { request });
        return Some((prompt_id, next.player));
    }
    None
}

/// "When you reveal this card this way, you may cast it by paying [cost] rather than its mana cost."
pub(crate) fn answered(state: &mut GameState, reveals: bool) -> Result<(), EngineError> {
    if state.miracles().is_empty() {
        return Err(EngineError::IllegalAction("no miracle to reveal".into()));
    }
    let it = state.miracles_mut().remove(0);
    if !reveals {
        return Ok(());
    }
    crate::zones::reveal_to_all(state, it.card);
    let Some(source_lki) = crate::picture::remembered(state, it.card) else {
        return Ok(());
    };
    let spec = CastFreeSpec {
        up_to_count: Some(1),
        alternative_mana_cost: Some(it.cost),
        cast_for: Some(NamedAltCostKind::Miracle),
        ..Default::default()
    };
    let cast = EffectOp::CastFree {
        spec: Some(Box::new(spec)),
        at_random: false,
        cast_any_number_from_exiled: false,
    };
    let trigger = PendingReflexiveTrigger {
        became: Vec::new(),
        did: Vec::new(),
        id: 0,
        controller: it.player,
        source: it.card,
        source_lki,
        spec: ReflexiveTriggerSpec {
            targets: Vec::new(),
            effect: vec![does(cast, Selector::SelfObj)],
            modal: None,
            text: Some("You may cast it for its miracle cost.".to_string()),
            event_filter: None,
            object_filter: None,
        },
        event_object: None,
        event_lki: None,
        event_player: Some(it.player),
        event_amount: None,
        bindings: Vec::new(),
        x_value: 0,
        paid_with: Vec::new(),
    };
    queue_reflexive_trigger(state, trigger);
    Ok(())
}
