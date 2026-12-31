//! Suspend (CR 702.62) and split second (CR 702.61).
//!
//! A suspended card is in exile, has suspend and a time counter on it. The two triggers that go with
//! it are set up when it becomes suspended, so it's the same for a card that says "suspend 3—{R}" and
//! for one that was exiled by something and "gains suspend".

use magic_ir::{
    AbilityDef, Amount, CastFreeSpec, Condition, CostDef, CounterId, EffectOp, EventDetail,
    EventFilter, EventKind, GamePhase, KeywordDef, ManaCost, NamedAltCostKind, Selector,
    TriggerDef, TriggerScope, TriggerSubject, Zone,
};

use crate::effects::keywords_do::{at_the_beginning, does, later_if};
use crate::events::{AtomicEventKind, emit_event};
use crate::id::{ObjectId, PlayerId};
use crate::legality::find_keyword;
use crate::state::{DirtyMask, EngineError, GameState, LayerCache, ObjectFlags};
use crate::triggers::DelayedExpiry;
use crate::zones::{MoveObjectOutcome, MoveRawOptions, move_object};

fn time(state: &GameState) -> Option<CounterId> {
    state.db().counter_id("time")
}

fn keyword(state: &GameState, card: ObjectId) -> Option<&KeywordDef> {
    let def = state.object(card)?.card_def;
    find_keyword(state.db().get(def)?.faces.first()?, state.db(), "suspend")
}

/// What it costs to suspend this card from the player's hand, when they may do that now: whenever they
/// could begin to cast it (CR 702.62a).
pub(crate) fn price(
    state: &GameState,
    cache: &LayerCache,
    player: PlayerId,
    card: ObjectId,
) -> Option<Vec<CostDef>> {
    let object = state.object(card)?;
    if object.owner != player || object.zone != Zone::Hand {
        return None;
    }
    let suspend = keyword(state, card)?;
    let face = state.db().get(object.card_def)?.faces.first()?;
    let instant = magic_ir::CardTypeMask::INSTANT;
    let any_time = face.characteristics.types.contains(instant)
        || find_keyword(face, state.db(), "flash").is_some();
    let main = matches!(state.phase(), GamePhase::Main1 | GamePhase::Main2);
    let like_a_sorcery = main && state.active_player() == player && state.stack().is_empty();
    if (!any_time && !like_a_sorcery) || split_second(state, cache) {
        return None;
    }
    Some(suspend.whole_price())
}

/// The least X can be: "Suspend X—{X}{R}. X can't be 0."
pub(crate) fn least_x(state: &GameState, card: ObjectId) -> u32 {
    u32::from(keyword(state, card).is_some_and(|k| k.suspend_x))
}

/// When it's paid for.
pub(crate) fn from_hand(
    state: &mut GameState,
    player: PlayerId,
    card: ObjectId,
    x: u32,
) -> Result<(), EngineError> {
    let Some(suspend) = keyword(state, card) else {
        return Err(EngineError::IllegalAction("it has no suspend".into()));
    };
    let n = match suspend.suspend_x {
        true => x,
        false => u32::try_from(suspend.n.unwrap_or(0)).unwrap_or(0),
    };
    let moved = move_object(state, card, Zone::Exile, MoveRawOptions::default(), None)?;
    let MoveObjectOutcome::Moved(raw) = moved else {
        return Ok(());
    };
    let card = raw.new_id.unwrap_or(raw.old_id);
    emit_event(
        state,
        AtomicEventKind::Suspend {
            player,
            object: card,
        },
    );
    if let Some(time) = time(state) {
        crate::events::put_counters(state, card, time, n, Some(player));
    }
    gains(state, card);
    Ok(())
}

/// This card in exile has suspend from now on, unless it already goes by it.
pub(crate) fn gains(state: &mut GameState, card: ObjectId) {
    let Some(time) = time(state) else {
        return;
    };
    let Some(o) = state.object_mut(card) else {
        return;
    };
    if o.zone != Zone::Exile || o.flags.contains(ObjectFlags::IS_SUSPENDED) {
        return;
    }
    o.flags.insert(ObjectFlags::IS_SUSPENDED);
    let owner = o.owner;
    state.mark_dirty(DirtyMask::DESIGNATIONS | DirtyMask::EXILE);

    // "At the beginning of your upkeep, if this card is suspended, remove a time counter from it."
    let take = EffectOp::RemoveCounters {
        counter: Some(time),
        up_to: false,
        if_unable_sacrifice_self: false,
        remove_all_from_target_or_player: false,
        among: false,
    };
    let mut take = does(take, Selector::SelfObj);
    take.amount = Some(Box::new(Amount::Const { n: 1 }));
    let upkeep = at_the_beginning(GamePhase::Upkeep, Some(TriggerScope::ControllerTurn));
    let always = DelayedExpiry::Permanent;
    let suspended = Some(Condition::IsSuspended);
    later_if(state, card, owner, upkeep, suspended, vec![take], always);

    // "When the last time counter is removed from this card, if it's exiled, you may cast it without
    // paying its mana cost."
    let last = TriggerDef {
        event: EventKind::CounterRemoved,
        filter: EventFilter {
            object: Some(TriggerSubject::SelfObj),
            detail: Some(EventDetail::Counter {
                counter: Some(time),
                last_counter: true,
                put_by_player: None,
                nth_counter_on_self: None,
            }),
            ..Default::default()
        },
        scope: None,
        ..at_the_beginning(GamePhase::Upkeep, None)
    };
    let spec = CastFreeSpec {
        without_paying_mana_cost: true,
        up_to_count: Some(1),
        cast_for: Some(NamedAltCostKind::Suspend),
        ..Default::default()
    };
    let cast = EffectOp::CastFree {
        spec: Some(Box::new(spec)),
        at_random: false,
        cast_any_number_from_exiled: false,
    };
    let cast = vec![does(cast, Selector::SelfObj)];
    later_if(state, card, owner, last, None, cast, always);
}

/// Whether this card in exile is suspended.
pub(crate) fn is_suspended(state: &GameState, card: ObjectId) -> bool {
    let there = state
        .object(card)
        .is_some_and(|o| o.zone == Zone::Exile && o.flags.contains(ObjectFlags::IS_SUSPENDED));
    there && time(state).is_some_and(|time| state.counter_count(card, time) > 0)
}

/// CR 702.61b: while a spell with split second is on the stack, nobody can cast spells or activate
/// abilities that aren't mana abilities.
pub(crate) fn split_second(state: &GameState, cache: &LayerCache) -> bool {
    const NAME: &str = "split second";
    if state.db().keyword_id(NAME).is_none() {
        return false;
    }
    let mut items = state.stack().iter().zip(state.stack_entries());
    items.any(|(&id, item)| {
        let Some(spell) = state.object(id).filter(|o| o.zone == Zone::Stack) else {
            return false;
        };
        if spell.is_face_down() {
            return false;
        }
        let def = state.rare(id).and_then(|r| r.copiable.as_deref());
        let card = state.db().get(def.map_or(spell.card_def, |c| c.card_def));
        let face = card.and_then(|c| c.faces.get(usize::from(spell.active_face_index())));
        let printed = face.is_some_and(|f| {
            f.abilities.iter().any(|a| {
                matches!(a, AbilityDef::Keyword(k)
                    if state.db().keyword_name(k.keyword.keyword)
                        .is_some_and(|n| n.eq_ignore_ascii_case(NAME)))
            })
        });
        printed || crate::keywords::given_to_spells(state, cache, id, item.controller, NAME)
    })
}

/// A price with X in it, for the smallest X there can be.
pub(crate) fn with_least_x(mut price: Vec<CostDef>, x: u32) -> Vec<CostDef> {
    for one in &mut price {
        if let CostDef::Mana { cost, .. } = one {
            let more = x.saturating_mul(u32::from(cost.x_count));
            *cost = ManaCost {
                generic: cost.generic.saturating_add(more),
                x_count: 0,
                ..cost.clone()
            };
        }
    }
    price
}
