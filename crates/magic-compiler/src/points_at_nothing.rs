//! Whether what a finished ability points at can be there at all: a target nobody chose, the "it" of
//! an event that isn't about a thing, a +1/+1 counter for a spell. In a game that counts as nothing
//! or as 0, without a word. So such a card isn't automatic.

use magic_ir::{AbilityDef, CardTypeMask, FaceDef, FilterFlags, ZoneMask};
use serde_json::Value;

use crate::intern::Interner;

/// "At the beginning of your upkeep", "whenever you gain life": nothing to call "it".
const NO_OBJECT: [&str; 30] = [
    "phaseBegin",
    "gainLife",
    "loseLife",
    "investigate",
    "surveil",
    "scry",
    "becameMonarch",
    "amass",
    "manifestDread",
    "committedCrime",
    "expended",
    "discover",
    "forage",
    "ringTempted",
    "dungeonRoomEntered",
    "dungeonCompleted",
    "tookInitiative",
    "stateTriggered",
    "dayNightChanged",
    "collectEvidence",
    "librarySearched",
    "libraryShuffled",
    "playerLostGame",
    "coinFlipped",
    "dieRolled",
    "energyGained",
    "proliferated",
    "playersFinishedVoting",
    "clash",
    "giftGiven",
];

/// The engine says how much or how many it was. Not yet how many of "one or more".
const HAS_AMOUNT: [&str; 27] = [
    "dealsDamage",
    "dealtDamage",
    "combatDamageBatchPlayer",
    "counterPlaced",
    "counterRemoved",
    "gainLife",
    "loseLife",
    "tappedForMana",
    "manaAddedByLandAbility",
    "turnFaceUp",
    "investigate",
    "surveil",
    "connive",
    "scry",
    "becomesCrewed",
    "becomesSaddled",
    "amass",
    "expended",
    "graveyardLeaveBatch",
    "discover",
    "collectEvidence",
    "classLevelGained",
    "ringTempted",
    "dungeonRoomEntered",
    "mutates",
    "dieRolled",
    "energyGained",
];

/// Only something on the battlefield can have this done to it.
const TO_A_PERMANENT: [&str; 25] = [
    "putCounters",
    "removeCounters",
    "pump",
    "animate",
    "tap",
    "untap",
    "tapOrUntap",
    "attach",
    "fight",
    "transform",
    "goad",
    "switchPt",
    "monstrosity",
    "adapt",
    "explore",
    "connive",
    "suspect",
    "regenerate",
    "detain",
    "gainControl",
    "freezeUntap",
    "combatRestriction",
    "removeFromCombat",
    "doubleOrTriple",
    "sacrifice",
];

/// What's wrong with it, if something is. `face` is the card it's on, or `None` when it's given to
/// something that isn't known here.
pub(crate) fn why(
    ability: &AbilityDef,
    face: Option<&FaceDef>,
    interner: &Interner,
) -> Option<&'static str> {
    let body = match ability {
        AbilityDef::Spell(s) => serde_json::to_value(s),
        AbilityDef::Activated(a) => serde_json::to_value(a),
        AbilityDef::Triggered(t) => serde_json::to_value(t),
        AbilityDef::Static(s) => serde_json::to_value(s),
        _ => return None,
    };
    let body = body.ok()?;
    if any(&body, &|v| names_no_counter(v, interner)) {
        return Some("a kind of counter that doesn't exist");
    }
    if matches!(ability, AbilityDef::Static(_)) {
        let way = &body["static_def"]["body"]["zonePlayPermission"];
        // CR 113.6f
        let from_elsewhere = way["self_only"] == true && way["zone"] != "battlefield";
        return from_elsewhere.then_some("works on the battlefield, about a card that's elsewhere");
    }
    if aims_at_nothing(&body, 0) {
        return Some("a target nobody chooses");
    }
    if means_nobody(&body, matches!(ability, AbilityDef::Triggered(_))) {
        return Some("somebody or something that nothing before it names");
    }
    let what = Ability {
        kind: ability,
        face,
        trigger: body.get("trigger"),
        cost: &body["cost"],
        body: ["effect", "modal", "condition"].map(|k| &body[k]),
        extra_cost: &body["additional_costs"],
    };
    what.as_a_whole().or_else(|| {
        let mut all = Vec::new();
        what.body.iter().for_each(|v| steps(v, &mut all));
        all.into_iter().find_map(|s| what.step(s))
    })
}

struct Ability<'a> {
    kind: &'a AbilityDef,
    face: Option<&'a FaceDef>,
    trigger: Option<&'a Value>,
    cost: &'a Value,
    /// Effect, modes, condition.
    body: [&'a Value; 3],
    extra_cost: &'a Value,
}

impl Ability<'_> {
    fn event(&self) -> &str {
        self.trigger
            .map_or("", |t| t["event"].as_str().unwrap_or(""))
    }

    /// Where the event takes something from and to, when it's about that.
    fn moves(&self) -> Option<(ZoneMask, Option<&str>)> {
        let z = self.trigger?["filter"]["detail"].get("zoneChange")?;
        let from = ZoneMask::from_bits_truncate(u8::try_from(z["from"].as_u64()?).ok()?);
        Some((from, z["to"].as_str()))
    }

    /// Every event it waits for.
    fn events(&self) -> Vec<&str> {
        let mut all = vec![self.event()];
        let or = self.trigger.and_then(|t| t["or"].as_array());
        all.extend(or.into_iter().flatten().filter_map(|t| t["event"].as_str()));
        all
    }

    fn is_not_a_creature(&self) -> bool {
        self.face.is_some_and(|f| {
            !f.characteristics.types.contains(CardTypeMask::CREATURE)
                && f.characteristics.pt.is_none()
        })
    }

    fn as_a_whole(&self) -> Option<&'static str> {
        let [effect, modal, _] = self.body;
        let empty = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty);
        if !matches!(self.kind, AbilityDef::Spell(_)) && empty(effect) && empty(modal) {
            return Some("no effect");
        }
        if any(effect, &asks_a_loop) || any(modal, &asks_a_loop) {
            return Some("what a step inside a loop did");
        }
        let speaks_of_x = |v: &Value| any(v, &|v| v == "x");
        if (speaks_of_x(effect) || speaks_of_x(modal)) && !self.has_x() {
            return Some("X, and nothing says what X is");
        }
        let first = effect.as_array().and_then(|a| a.first());
        if self.trigger.is_some() && first.is_some_and(|s| uses(&s["amount"], "countedThisWay")) {
            return Some("\"this way\", with nothing before it");
        }
        None
    }

    fn has_x(&self) -> bool {
        let cost_has_x = |v: &Value| {
            any(v, &|v| {
                v == "x"
                    || v == "anyNumber"
                    || v["is_x"] == true
                    || v["x_count"].as_u64().is_some_and(|n| n > 0)
            })
        };
        let printed = self
            .face
            .is_some_and(|f| f.characteristics.mana_cost.x_count > 0);
        // "You may pay {X}. If you do, ..."
        let paid_later = self
            .body
            .iter()
            .any(|v| any(v, &|v| v.get("optional").is_some_and(cost_has_x)));
        printed
            || cost_has_x(self.cost)
            || cost_has_x(self.extra_cost)
            || paid_later
            || self.event() == "turnFaceUp"
    }

    fn step(&self, step: &Value) -> Option<&'static str> {
        let (op, how) = variant(&step["op"]);
        let subject = &step["subject"];
        let is_it = *subject == "eventObject";
        let about_itself = *subject == "selfObj";
        let events = self.events();
        let from = how["from"].as_str();

        if about_itself && op == "move" && from.is_some_and(|z| !self.is_there(z)) {
            return Some("moves its own card from where it doesn't work");
        }
        if op == "putCounters" && how["copy_counters_from"] == *subject {
            return Some("puts its own counters on itself");
        }
        if op == "dig" && how["spec"]["rest"] == "libraryTop" && how["spec"]["rest_order"] == "any"
        {
            return Some("not yet: in which order the rest goes on top");
        }
        let token = |f: &Value| {
            let flags = f["filter"]["flags"].as_u64().unwrap_or(0);
            flags & FilterFlags::TOKEN.bits() != 0
        };
        if op == "move" && how["to"] == "battlefield" && token(&subject["all"]) {
            return Some("puts a token onto the battlefield that isn't made");
        }
        if uses(step, "sharesCreatureTypeWithSelf") && self.is_not_a_creature() {
            return Some("the creature types of what isn't a creature");
        }
        let becomes = |k: &str| how[k].as_u64().unwrap_or(0) & creature() != 0;
        if op == "animate"
            && about_itself
            && (becomes("set_types") || becomes("add_types"))
            && how["set_power"].is_null()
            && self.is_not_a_creature()
        {
            return Some("becomes a creature without power and toughness");
        }

        let trigger = self.trigger?;
        let says_it = is_it
            || uses(&step["amount"], "eventObject")
            || uses(&how["copy_source"], "eventObject");
        if says_it && events.iter().all(|e| NO_OBJECT.contains(e)) {
            return Some("the \"it\" of an event that isn't about a thing");
        }
        let how_much = uses(&step["amount"], "eventAmount") || uses(how, "eventAmount");
        if how_much && !events.iter().any(|e| HAS_AMOUNT.contains(e)) {
            return Some("the \"that much\" of an event without an amount");
        }
        let cast = events.iter().all(|e| *e == "cast");
        if is_it && cast && (TO_A_PERMANENT.contains(&op) || op == "damage") {
            return Some("does to a spell what only a permanent can have");
        }
        let gone = self.moves().is_some_and(|(_, to)| to == Some("graveyard"));
        if is_it && gone && TO_A_PERMANENT.contains(&op) {
            return Some("does to a card in a graveyard what only a permanent can have");
        }
        if is_it && op == "move" && events == ["sacrificed"] {
            return Some("not yet: where a sacrificed card went");
        }
        let stat = &step["amount"]["stat"];
        if stat["of"] == "eventObject" && (stat["stat"] == "power" || stat["stat"] == "toughness") {
            let object = &trigger["filter"]["object"];
            let of = object["filter"]["filter"]["types_any"]
                .as_u64()
                .unwrap_or(0);
            let itself = *object == "selfObj" && self.is_not_a_creature();
            if itself || (cast && of & creature() == 0) {
                return Some("the power of what needn't be a creature");
            }
        }
        None
    }

    /// Whether this card can be in that zone when the ability moves it from there (CR 113.6m).
    fn is_there(&self, zone: &str) -> bool {
        let Some(zone) = named_zone(zone) else {
            return true;
        };
        let works_in = match self.kind {
            AbilityDef::Activated(a) => a.activation_zones,
            AbilityDef::Triggered(t) => t.trigger.from_zones.unwrap_or_default(),
            _ => return true,
        };
        let works_in = if works_in.is_empty() {
            ZoneMask::BATTLEFIELD
        } else {
            works_in
        };
        if works_in.contains(zone) {
            return true;
        }
        // A step before this one, or the cost, put it there.
        let there = |v: &Value| {
            let (op, how) = variant(&v["op"]);
            let puts = ["exile", "sacrifice", "destroy", "bounce", "mill"].contains(&op)
                || (op == "move" && how["to"].as_str().and_then(named_zone) == Some(zone));
            puts && v["subject"] == "selfObj"
        };
        if self.body.iter().any(|v| any(v, &there)) {
            return true;
        }
        // Not when it was discarded for the cost: the engine loses track of it then.
        let by_cost = |k: &str| any(self.cost, &|v| v[k]["target"] == "selfObj");
        if by_cost("sacrifice") || by_cost("exileFrom") {
            return true;
        }
        // It's about this card going there: "when this creature dies, return it".
        let Some(trigger) = self.trigger else {
            return false;
        };
        let about_it =
            trigger["filter"]["object"] == "selfObj" || trigger["filter"]["or_self"] == true;
        let goes = self.moves().is_some_and(|(from, to)| {
            from.contains(ZoneMask::BATTLEFIELD) || to.and_then(named_zone) == Some(zone)
        });
        about_it && (goes || ["discard", "cycle"].contains(&self.event()))
    }
}

fn creature() -> u64 {
    u64::from(CardTypeMask::CREATURE.bits())
}

fn named_zone(name: &str) -> Option<ZoneMask> {
    serde_json::from_value::<magic_ir::Zone>(name.into())
        .ok()
        .map(ZoneMask::from_zone)
}

/// `{"putCounters": {..}}` and `"scry"` to the name and what's in it.
fn variant(v: &Value) -> (&str, &Value) {
    match v {
        Value::String(s) => (s, &Value::Null),
        Value::Object(m) if m.len() == 1 => {
            let (k, inner) = m.iter().next().expect("one");
            (k, inner)
        }
        _ => ("", &Value::Null),
    }
}

fn any(v: &Value, is: &impl Fn(&Value) -> bool) -> bool {
    is(v)
        || match v {
            Value::Object(m) => m.values().any(|x| any(x, is)),
            Value::Array(a) => a.iter().any(|x| any(x, is)),
            _ => false,
        }
}

/// Whether it's in there, but not in a trigger of its own.
fn uses(v: &Value, name: &str) -> bool {
    match v {
        Value::String(s) => s == name,
        Value::Object(m) => m.iter().any(|(k, x)| {
            !["trigger", "reflexive_trigger", "text"].contains(&k.as_str())
                && (k == name || uses(x, name))
        }),
        Value::Array(a) => a.iter().any(|x| uses(x, name)),
        _ => false,
    }
}

/// Every step, in modes and loops too, but not those of a trigger that's set up: it has an event of
/// its own.
fn steps<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if m.contains_key("op") && m.contains_key("subject") {
                out.push(v);
            }
            let own = ["reflexive_trigger", "delayed"];
            m.iter()
                .filter(|(k, _)| !own.contains(&k.as_str()))
                .for_each(|(_, x)| steps(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| steps(x, out)),
        _ => {}
    }
}

/// "Each player may ... If they do": in a loop the engine doesn't know what the step before did.
fn asks_a_loop(v: &Value) -> bool {
    const LOOPS: [&str; 4] = [
        "forEachPlayerLoop",
        "conditionalSequence",
        "repeatSequence",
        "punisherChoice",
    ];
    let asks = |v: &Value| {
        ["ifPrecedingAccepted", "ifPrecedingDeclined"]
            .iter()
            .any(|k| v["gate"].get(k).is_some())
    };
    LOOPS
        .iter()
        .any(|l| v.get(l).is_some_and(|l| any(l, &asks)))
}

/// "Remove a counter of any kind" once meant a counter called "any". When all of them go it doesn't
/// matter.
fn names_no_counter(v: &Value, interner: &Interner) -> bool {
    if v["remove_all_from_target_or_player"] == true || v["all"] == true {
        return false;
    }
    let id = v.get("counter").and_then(|c| match c {
        Value::Number(n) => n.as_u64(),
        c => c.get("specific")?.as_u64(),
    });
    id.and_then(|n| u16::try_from(n).ok())
        .and_then(|n| interner.counter_name(magic_ir::CounterId(n)))
        .is_some_and(|name| name == "any")
}

/// Whether an ability speaks of a target it never asks for. "You gain life equal to target
/// creature's power" once compiled to gaining nothing.
fn aims_at_nothing(v: &Value, mut targets: u64) -> bool {
    match v {
        Value::Object(m) => {
            if let Some(Value::Array(own)) = m.get("targets") {
                targets += own.len() as u64;
            }
            let index = m.get("target").and_then(|t| t.get("index")?.as_u64());
            index.is_some_and(|i| i >= targets) || m.values().any(|x| aims_at_nothing(x, targets))
        }
        Value::Array(a) => a.iter().any(|x| aims_at_nothing(x, targets)),
        _ => false,
    }
}

/// Whether it says "that player" or "those cards" and nothing before it says who or which: an
/// event's player in a spell, which has no event, or a binding no step makes.
fn means_nobody(ability: &Value, has_event: bool) -> bool {
    fn made(v: &Value, names: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(name)) = m.get("bind_as") {
                    names.push(name.clone());
                }
                m.values().for_each(|x| made(x, names));
            }
            Value::Array(a) => a.iter().for_each(|x| made(x, names)),
            _ => {}
        }
    }
    fn walk(v: &Value, has_event: bool, names: &[String]) -> bool {
        const OF_AN_EVENT: [&str; 3] = ["eventPlayer", "eventObject", "eventAmount"];
        match v {
            // A trigger in it has an event of its own.
            Value::Object(m) if m.contains_key("trigger") => false,
            Value::Object(m) => {
                let name = m.get("binding").and_then(|b| b["name"].as_str());
                name.is_some_and(|n| !names.iter().any(|k| k == n))
                    || (!has_event && m.keys().any(|k| OF_AN_EVENT.contains(&k.as_str())))
                    || m.iter().any(|(k, x)| {
                        // "When you do": what was done is its event.
                        walk(x, has_event || k == "reflexive_trigger", names)
                    })
            }
            Value::Array(a) => a.iter().any(|x| walk(x, has_event, names)),
            Value::String(s) => !has_event && OF_AN_EVENT.contains(&s.as_str()),
            _ => false,
        }
    }
    let mut names = Vec::new();
    made(ability, &mut names);
    let parts = ["effect", "targets", "modal", "cost", "additional_costs"];
    parts.iter().any(|p| walk(&ability[p], has_event, &names))
}
