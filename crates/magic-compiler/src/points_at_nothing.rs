//! Whether what a finished ability points at can be there at all: a target nobody chose, the "it" of
//! an event that isn't about a thing, a +1/+1 counter for a spell. In a game that counts as nothing
//! or as 0, without a word. So such a card isn't automatic.

use magic_ir::{
    AbilityDef, Brings, CardTypeMask, EventKind, FaceDef, FilterFlags, ObjectFilter, ZoneMask,
};
use serde_json::{Value, json};

use crate::intern::Interner;
use crate::works_in;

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
        AbilityDef::Keyword(k) => {
            let protection = interner.keyword_name(k.keyword.keyword) == Some("protection");
            let from = k.keyword.param.as_deref().filter(|_| protection)?;
            return (!is_a_quality(from)).then_some(NO_QUALITY);
        }
        _ => return None,
    };
    let body = body.ok()?;
    if any(&body, &|v| names_no_counter(v, interner)) {
        return Some("a kind of counter that doesn't exist");
    }
    if any(&body, &|v| protects_from_nothing(v, interner)) {
        return Some(NO_QUALITY);
    }
    if matches!(ability, AbilityDef::Static(_)) {
        return None;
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
        body: ["effect", "modal", "condition", "targets"].map(|k| &body[k]),
        extra_cost: &body["additional_costs"],
        text: body["text"].as_str(),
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
    /// Effect, modes, condition, targets.
    body: [&'a Value; 4],
    extra_cost: &'a Value,
    /// Not of a spell.
    text: Option<&'a str>,
}

impl Ability<'_> {
    fn event(&self) -> &str {
        self.trigger
            .map_or("", |t| t["event"].as_str().unwrap_or(""))
    }

    /// Whether any event it waits for brings this along.
    fn brings(&self, what: impl Fn(Brings) -> bool) -> bool {
        let known = |e: &str| serde_json::from_value::<EventKind>(e.into()).ok();
        let kinds = self.events();
        kinds
            .iter()
            .filter_map(|e| known(e))
            .any(|e| what(e.brings()))
    }

    /// "One or more": those are always counted.
    fn counts(&self) -> bool {
        let one_or_more = |t: &Value| t["filter"]["one_or_more"] == true;
        let or = self.trigger.and_then(|t| t["or"].as_array());
        self.trigger.is_some_and(one_or_more) || or.is_some_and(|o| o.iter().any(one_or_more))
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
        if let AbilityDef::Activated(a) = self.kind
            && a.is_mana
            && uses(self.body[0], "countedThisWay")
        {
            return Some("not yet: as much mana as the ability itself has done something");
        }
        if let Some(taken) = works_in::taken_from(self.kind) {
            let named = match taken.zone {
                ZoneMask::GRAVEYARD => "graveyard",
                ZoneMask::HAND => "hand",
                ZoneMask::EXILE => "exile",
                _ => "library",
            };
            // "Put this creature on the bottom of its owner's library" says no such thing.
            if !taken.already_there && !self.text.is_some_and(|t| t.contains(named)) {
                return Some("moves its own card from where it needn't be");
            }
        }
        let [effect, modal, ..] = self.body;
        let empty = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty);
        if !matches!(self.kind, AbilityDef::Spell(_)) && empty(effect) && empty(modal) {
            return Some("no effect");
        }
        let with_its_types =
            |v: &Value| v["sharesWith"] == json!({"what": "creatureType", "of": "selfObj"});
        if self.is_not_a_creature() && self.body.iter().any(|v| any(v, &with_its_types)) {
            return Some("the creature types of what isn't a creature");
        }
        if outside_a_loop(effect) || outside_a_loop(modal) {
            return Some("\"they\", after everybody had their turn");
        }
        let rolls = |v: &Value| {
            any(v, &|v| {
                ["rollDie", "flipCoin"].contains(&variant(&v["op"]).0)
            })
        };
        if self.body.iter().any(|v| uses(v, "rolled")) && !self.body.iter().any(|v| rolls(v)) {
            return Some("the result of a roll or a flip that nothing before it makes");
        }
        let speaks_of_x = |v: &Value| any(v, &|v| v == "x");
        if (speaks_of_x(effect) || speaks_of_x(modal)) && !self.has_x() {
            return Some("X, and nothing says what X is");
        }
        // "When ~ leaves the battlefield, that player gains 3 life": whoever another of its abilities was
        // about (CR 607.2), and nothing keeps that.
        let its_own = self.events() == ["zoneChange"]
            && self
                .trigger
                .is_some_and(|t| t["filter"]["object"] == "selfObj");
        let says = |what: &str| self.text.is_some_and(|t| t.contains(what));
        if its_own
            && uses(effect, "eventPlayer")
            && says("that player")
            && !says(" player controls")
        {
            return Some("not yet: \"that player\" of another ability");
        }
        let first = effect.as_array().and_then(|a| a.first());
        let counts = |v: &Value| uses(v, "countedThisWay") || uses(v, "lastEffectAmount");
        let targets = || any(self.body[3], &|v| counts(&v["dynamic_count"]));
        let first = first.is_some_and(|s| counts(&s["amount"]));
        if self.trigger.is_some() && (first || targets()) {
            return Some("\"this way\", with nothing before it");
        }
        None
    }

    fn has_x(&self) -> bool {
        // "Where X is the number of ...": then it's that, and none that was paid.
        let text = self.text.unwrap_or("").to_lowercase();
        if text.contains("where x is") {
            return false;
        }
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
            || self.brings(|b| b.x)
    }

    /// Whether that's the name of cards that were milled or discarded.
    fn is_a_card_gone(&self, name: &str) -> bool {
        self.body.iter().any(|v| {
            any(v, &|v| {
                let (op, _) = variant(&v["op"]);
                v["bind_as"] == name && (op == "mill" || op == "discard")
            })
        })
    }

    fn step(&self, step: &Value) -> Option<&'static str> {
        let (op, how) = variant(&step["op"]);
        let subject = &step["subject"];
        let is_it = *subject == "eventObject";
        let about_itself = *subject == "selfObj";
        let events = self.events();

        // "Mill four cards, then put a counter on that creature": not on one of those.
        let named = subject["binding"]["name"].as_str();
        if named.is_some_and(|n| self.is_a_card_gone(n)) && TO_A_PERMANENT.contains(&op) {
            return Some("does to a card in a graveyard what only a permanent can have");
        }
        let gone = |c: &Value| c["sacrifice"]["target"] == "selfObj";
        let paid = self.cost.as_array().is_some_and(|all| all.iter().any(gone));
        if paid && how["protection_color"] == "chosen" {
            return Some("a color chosen for something that was sacrificed");
        }
        // "Choose a card exiled this way" isn't any card in exile.
        let any_exiled = ObjectFilter {
            zones: ZoneMask::EXILE,
            ..Default::default()
        };
        let all = &subject["all"]["filter"];
        if op == "exile" && serde_json::to_value(any_exiled).is_ok_and(|any| *all == any) {
            return Some("chooses among all that's in exile");
        }
        if op == "putCounters" && how["copy_counters_from"] == *subject {
            return Some("puts its own counters on itself");
        }
        let token = |f: &Value| {
            let flags = f["filter"]["flags"].as_u64().unwrap_or(0);
            flags & FilterFlags::TOKEN.bits() != 0
        };
        if op == "move" && how["to"] == "battlefield" && token(&subject["all"]) {
            return Some("puts a token onto the battlefield that isn't made");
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
        if says_it && !self.brings(|b| b.object) {
            return Some("the \"it\" of an event that isn't about a thing");
        }
        let how_much = uses(&step["amount"], "eventAmount") || uses(how, "eventAmount");
        if how_much && !self.counts() && !self.brings(|b| b.amount) {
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
}

fn creature() -> u64 {
    u64::from(CardTypeMask::CREATURE.bits())
}

pub(crate) fn named_zone(name: &str) -> Option<ZoneMask> {
    serde_json::from_value::<magic_ir::Zone>(name.into())
        .ok()
        .map(ZoneMask::from_zone)
}

/// `{"putCounters": {..}}` and `"scry"` to the name and what's in it.
pub(crate) fn variant(v: &Value) -> (&str, &Value) {
    match v {
        Value::String(s) => (s, &Value::Null),
        Value::Object(m) if m.len() == 1 => {
            let (k, inner) = m.iter().next().expect("one");
            (k, inner)
        }
        _ => ("", &Value::Null),
    }
}

pub(crate) fn any(v: &Value, is: &impl Fn(&Value) -> bool) -> bool {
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
                && !follows_prevented(x)
                && (k == name || uses(x, name))
        }),
        Value::Array(a) => a.iter().any(|x| uses(x, name)),
        _ => false,
    }
}

/// What's done when damage is prevented: the damage is its event.
fn follows_prevented(v: &Value) -> bool {
    v.get("triggers").is_some() && v.get("effect").is_some()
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
                .filter(|(k, x)| !own.contains(&k.as_str()) && !follows_prevented(x))
                .for_each(|(_, x)| steps(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| steps(x, out)),
        _ => {}
    }
}

/// "Each player may ... If they do, they gain 5 life": who that is, only the loop knows.
fn outside_a_loop(v: &Value) -> bool {
    match v {
        Value::String(s) => s == "eachLoopPlayer",
        Value::Array(a) => a.iter().any(outside_a_loop),
        Value::Object(m) => {
            let loops = [
                "forEachPlayerLoop",
                "punisherChoice",
                "opponentsLike",
                "chooseToKeep",
            ];
            let mut inside = m.iter().filter(|(k, _)| !loops.contains(&k.as_str()));
            inside.any(|(_, v)| outside_a_loop(v))
        }
        _ => false,
    }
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

const NO_QUALITY: &str = "protection from something the engine doesn't know";

/// Whether it gives protection from something that's only words to the engine
/// (`source_matches_single_protection_quality`).
fn protects_from_nothing(v: &Value, interner: &Interner) -> bool {
    let given = ["keywords", "add_keywords", "choose_keyword_options"];
    let ids = given.iter().filter_map(|k| v.get(k)?.as_array()).flatten();
    ids.filter_map(|id| u16::try_from(id.as_u64()?).ok())
        .filter_map(|id| interner.keyword_name(magic_ir::KeywordId(id)))
        .filter_map(|name| {
            Some(
                name.to_ascii_lowercase()
                    .strip_prefix("protection from ")?
                    .to_string(),
            )
        })
        .any(|from| !is_a_quality(&from))
}

fn is_a_quality(from: &str) -> bool {
    const SEVERAL_WORDS: [&str; 13] = [
        "all colors",
        "each color",
        "each of its colors",
        "each of your opponents",
        "creatures your opponents control",
        "activated and triggered abilities",
        "activated abilities",
        "enemy-colored multicolored",
        "spells that are one or more colors",
        "permanents that were cast this turn",
        "modified creatures",
        "legendary creatures",
        "god creatures",
    ];
    // One word is a color, a card type or a creature type, but for these.
    const NOT_A_TYPE: [&str; 6] = [
        "common",
        "ring-bearer",
        "ring-bearers",
        "watermarks",
        "wordy",
        "nothing",
    ];
    let from = from.trim().to_ascii_lowercase();
    if SEVERAL_WORDS.contains(&from.as_str()) {
        return true;
    }
    for and in [
        ", and from ",
        " and from ",
        ", from ",
        ", and ",
        ", ",
        " and ",
    ] {
        if from.contains(and) {
            return from.split(and).all(is_a_quality);
        }
    }
    let type_of_creature = from.strip_prefix("non-").map(|t| {
        let t = t.strip_suffix(" creatures").unwrap_or(t);
        !t.contains(' ')
    });
    let counted = from.starts_with("mana value ")
        || (from.starts_with("permanents with ") && from.ends_with(" counters on them"));
    type_of_creature.unwrap_or(!from.contains(' ') && !NOT_A_TYPE.contains(&from.as_str()))
        || counted
}

/// Whether an ability speaks of a target it never asks for. "You gain life equal to target
/// creature's power" once compiled to gaining nothing.
fn aims_at_nothing(v: &Value, mut targets: u64) -> bool {
    match v {
        Value::Object(m) => {
            if let Some(Value::Array(own)) = m.get("targets") {
                targets += own.len() as u64;
            }
            // What a target is compared with was chosen before it.
            let itself = m
                .get("targets")
                .and_then(Value::as_array)
                .is_some_and(|own| {
                    let before = targets - own.len() as u64;
                    (before..).zip(own).any(|(i, t)| aims_at_nothing(t, i))
                });
            if itself {
                return true;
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
        if follows_prevented(v) {
            let hit = magic_ir::AfterPrevented::HIT.to_string();
            let names = [names, &[hit]].concat();
            return walk(&v["effect"], true, &names) || walk(&v["targets"], true, &names);
        }
        match v {
            // A trigger in it has an event of its own.
            Value::Object(m) if m.contains_key("trigger") && !has_event => walk(v, true, names),
            Value::Object(m) => {
                let name = m.get("binding").and_then(|b| b["name"].as_str());
                let name = name.map(magic_ir::given_name);
                name.is_some_and(|n| n != magic_ir::DAMAGED && !names.iter().any(|k| k == n))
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
