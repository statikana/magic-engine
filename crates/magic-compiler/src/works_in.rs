//! In which zones an ability works (CR 113.6), decided in one place, once the ability is read.

use magic_ir::{
    AbilityDef, Condition, CostDef, CostObjectTarget, EventDetail, EventKind, TriggerDef,
    TriggerSubject, Zone, ZoneMask,
};
use serde_json::Value;

use crate::points_at_nothing::{any, named_zone, variant};

/// Puts down where it works, unless the card says so in as many words ("activate only if this card is
/// in your graveyard"): then it's there already.
pub(crate) fn settle(ability: &mut AbilityDef) {
    let taken = taken_from(ability).filter(|t| t.already_there.is_none());
    match ability {
        AbilityDef::Activated(a) if a.activation_zones == ZoneMask::BATTLEFIELD => {
            let zone = a.cost.iter().find_map(paid_from);
            if let Some(zone) = zone.or(taken.map(|t| t.zone)) {
                a.activation_zones = zone;
            }
        }
        AbilityDef::Triggered(t) => {
            let said = t.condition.as_deref().and_then(says_where);
            settle_trigger(&mut t.trigger, said, taken);
            // "When you cycle this card or cycle another card while this is on the battlefield": that
            // goes for the second half only.
            let on_the_battlefield = Condition::SelfInZone {
                zone: Zone::Battlefield,
            };
            if t.trigger.from_zones == Some(ZoneMask::ALL)
                && t.condition.as_deref() == Some(&on_the_battlefield)
            {
                t.condition = None;
            }
        }
        _ => {}
    }
}

fn settle_trigger(t: &mut TriggerDef, said: Option<ZoneMask>, taken: Option<Taken>) {
    if t.from_zones.is_none() {
        t.from_zones = said
            .or_else(|| not_from_the_battlefield(t))
            .or(taken.map(|t| t.zone));
    }
    for or in &mut t.or {
        settle_trigger(or, said, taken);
        // Each half has its own: the engine takes the first one's if there's none.
        if t.from_zones.is_some() && or.from_zones.is_none() {
            or.from_zones = Some(ZoneMask::BATTLEFIELD);
        }
    }
}

/// CR 113.6j: a cost that can only be paid somewhere else.
fn paid_from(cost: &CostDef) -> Option<ZoneMask> {
    match cost {
        CostDef::Discard {
            target: Some(CostObjectTarget::SelfObj),
            ..
        }
        | CostDef::RevealFromHand {
            target: Some(CostObjectTarget::SelfObj),
            ..
        }
        | CostDef::RevealSelfFromHand => Some(ZoneMask::HAND),
        CostDef::ExileFrom {
            zone,
            target: Some(CostObjectTarget::SelfObj),
            ..
        } if *zone != Zone::Battlefield => Some(ZoneMask::from_zone(*zone)),
        _ => None,
    }
}

/// CR 113.6b: "if this card is in your graveyard".
fn says_where(c: &Condition) -> Option<ZoneMask> {
    match c {
        Condition::SelfInZone { zone } if *zone != Zone::Battlefield => {
            Some(ZoneMask::from_zone(*zone))
        }
        Condition::GraveyardAbove { .. } => Some(ZoneMask::GRAVEYARD),
        Condition::IsSuspended => Some(ZoneMask::EXILE),
        Condition::And { of } => of.iter().find_map(says_where),
        _ => None,
    }
}

/// CR 113.6k: what can't happen to it on the battlefield.
fn not_from_the_battlefield(t: &TriggerDef) -> Option<ZoneMask> {
    if t.event == EventKind::HauntedCreatureDies {
        return Some(ZoneMask::EXILE);
    }
    if t.filter.object != Some(TriggerSubject::SelfObj) {
        return None;
    }
    match t.event {
        EventKind::Cycle | EventKind::Discard => Some(ZoneMask::ALL),
        EventKind::Plot => Some(ZoneMask::EXILE),
        EventKind::ZoneChange => match &t.filter.detail {
            Some(EventDetail::ZoneChange {
                from,
                to: Some(Zone::Graveyard),
                from_anywhere,
                ..
            }) if *from_anywhere || *from == ZoneMask::LIBRARY => Some(ZoneMask::GRAVEYARD),
            _ => None,
        },
        _ => None,
    }
}

/// An ability that moves its own card out of a zone.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken {
    pub zone: ZoneMask,
    /// Not from where it works: something put it there first.
    pub already_there: Option<Because>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Because {
    /// "Exile it, then return it", "when this creature dies, return it".
    ItsOwnDoing,
    /// It was discarded to pay for it, it was sacrificed, or it's an Aura and what it enchanted has
    /// left. All fine, but the engine doesn't know yet which card it is then.
    LostTrackOf,
}

/// CR 113.6m. An ability that "returns this card from your graveyard to your hand" works there and
/// nowhere else, unless something before that says it's put there.
pub(crate) fn taken_from(ability: &AbilityDef) -> Option<Taken> {
    let body = match ability {
        AbilityDef::Activated(a) => serde_json::to_value(a),
        AbilityDef::Triggered(t) => serde_json::to_value(t),
        _ => return None,
    };
    let body = body.ok()?;
    let trigger = &body["trigger"];
    let or = trigger["or"].as_array().into_iter().flatten();
    let mut events: Vec<&Value> = std::iter::once(trigger).chain(or).collect();
    // "When this creature attacks, exile it": that's this card too.
    let it_is_this = trigger["filter"]["object"] == "selfObj";
    let this =
        |s: &Value| s["subject"] == "selfObj" || (it_is_this && s["subject"] == "eventObject");
    let mut all = Vec::new();
    every_step(&body["effect"], None, &mut all);
    every_step(&body["modal"], None, &mut all);
    let (at, zone) = all.iter().enumerate().find_map(|(at, (s, _))| {
        let (op, how) = variant(&s["op"]);
        let zone = how["from"].as_str().and_then(named_zone)?;
        let own = op == "move" && this(s) && zone != ZoneMask::BATTLEFIELD;
        own.then_some((at, zone))
    })?;
    // "When it dies this turn, return it": set up for later, with an event of its own.
    events.extend(all[at].1);
    let puts_it_there = |(s, _): &(&Value, Option<&Value>)| {
        let (op, how) = variant(&s["op"]);
        let there = match op {
            "exile" => ZoneMask::EXILE,
            "sacrifice" | "destroy" | "mill" => ZoneMask::GRAVEYARD,
            "bounce" => ZoneMask::HAND,
            "move" => how["to"].as_str().and_then(named_zone).unwrap_or_default(),
            _ => return false,
        };
        this(s) && there == zone
    };
    let paid = |k: &str| any(&body["cost"], &|v| v[k]["target"] == "selfObj");
    let goes = |t: &&Value, whom: &str| {
        let f = &t["filter"];
        let z = &f["detail"]["zoneChange"];
        let from = z["from"].as_u64().unwrap_or(0);
        let left = from & u64::from(ZoneMask::BATTLEFIELD.bits()) != 0;
        let there = z["to"].as_str().and_then(named_zone) == Some(zone);
        let own = whom == "selfObj" && f["or_self"] == true;
        (f["object"] == whom || own) && (left || there)
    };
    let given_up = |t: &&Value| {
        let gone = t["event"] == "discard" || t["event"] == "cycle";
        gone && t["filter"]["object"] == "selfObj"
    };
    let already_there = if all[..at].iter().any(puts_it_there)
        || paid("sacrifice")
        || paid("exileFrom") && zone == ZoneMask::EXILE
        || events.iter().any(|t| goes(t, "selfObj") || given_up(t))
    {
        Some(Because::ItsOwnDoing)
    } else if paid("discard")
        || events.iter().any(|t| {
            let sacrificed = t["event"] == "sacrificed" && t["filter"]["object"] == "selfObj";
            sacrificed || goes(t, "attachedTo")
        })
    {
        Some(Because::LostTrackOf)
    } else {
        None
    };
    Some(Taken {
        zone,
        already_there,
    })
}

/// Also those of a trigger that's set up for later, with that trigger: it counts as this ability's
/// doing.
fn every_step<'a>(
    v: &'a Value,
    of: Option<&'a Value>,
    out: &mut Vec<(&'a Value, Option<&'a Value>)>,
) {
    match v {
        Value::Object(m) => {
            if m.contains_key("op") && m.contains_key("subject") {
                out.push((v, of));
            }
            let of = m.get("trigger").filter(|t| t.is_object()).or(of);
            m.values().for_each(|x| every_step(x, of, out));
        }
        Value::Array(a) => a.iter().for_each(|x| every_step(x, of, out)),
        _ => {}
    }
}
