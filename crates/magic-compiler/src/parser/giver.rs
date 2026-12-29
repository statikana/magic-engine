//! "Equipped creature has "{T}, Sacrifice Blazing Torch: Blazing Torch deals 2 damage to any target"":
//! a card's own name in an ability it gives to something else is the card that gives it (CR 201.5a),
//! and "this creature" is what has the ability. The rest of the parser only knows "~". So the name is
//! kept apart as [`GIVER`] in quotes, read as "~", and what came of it is turned into the giver here.
//! Where it isn't clear which is which, the card isn't automatic.

use magic_ir::{AbilityDef, CostDef, EffectStep, TargetSpec, UnsupportedReason};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::card::unsupported_ability;
use crate::normalize::{GIVER, NormalizedLine};

pub(crate) fn plain(text: &str) -> String {
    text.replace(GIVER, "~")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Means {
    Giver,
    Holder,
    /// "It", after something else was spoken of.
    Unknown,
}

#[derive(Debug, Clone, Copy)]
struct Mention {
    at: usize,
    end: usize,
    who: Means,
    /// Not just "it".
    named: bool,
}

/// Everything in a text that is the giver or what has the ability. "It" is the last one named, as
/// long as nothing else came between. `spoken_of` goes on from one part of an ability to the next.
fn mentions(text: &str, spoken_of: &mut Means) -> Vec<Mention> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let named = match c {
            GIVER => Some(Means::Giver),
            '~' => Some(Means::Holder),
            _ => None,
        };
        if let Some(who) = named {
            *spoken_of = who;
            out.push(Mention {
                at,
                end: at + 1,
                who,
                named: true,
            });
            at += 1;
            continue;
        }
        if !c.is_alphabetic() {
            at += c.len_utf8();
            continue;
        }
        let rest = &text[at..];
        let end = at
            + rest
                .find(|c: char| !c.is_alphabetic())
                .unwrap_or(rest.len());
        match text[at..end].to_ascii_lowercase().as_str() {
            "it" | "its" | "itself" => out.push(Mention {
                at,
                end,
                who: *spoken_of,
                named: false,
            }),
            "a" | "an" | "any" | "all" | "another" | "each" | "target" | "that" | "those" => {
                *spoken_of = Means::Unknown;
            }
            _ => {}
        }
        at = end;
    }
    out
}

fn giver() -> Value {
    json!({"giver": {"id": 0}})
}

/// An effect's step inside another one says its own words.
fn is_step(m: &Map<String, Value>) -> bool {
    ["op", "subject", "span"].iter().all(|k| m.contains_key(*k))
}

/// How often this means "~", without the steps inside it.
fn count(v: &Value) -> usize {
    match v {
        Value::String(s) => usize::from(s == "selfObj" || s == "unattachSelf"),
        Value::Array(a) => a.iter().map(count).sum(),
        Value::Object(m) if is_step(m) => 0,
        Value::Object(m) => m.values().map(count).sum(),
        _ => 0,
    }
}

fn turn(v: &mut Value) {
    match v {
        Value::String(s) if s == "selfObj" => *v = giver(),
        Value::String(s) if s == "unattachSelf" => *v = json!({"unattachGiver": {"id": 0}}),
        Value::Array(a) => a.iter_mut().for_each(turn),
        Value::Object(m) if !is_step(m) => m.values_mut().for_each(turn),
        _ => {}
    }
}

/// "The number of aim counters on ~": those, or how many there are.
fn counters_on(v: &mut Value, into_giver: bool) -> usize {
    match v {
        Value::Array(a) => a.iter_mut().map(|x| counters_on(x, into_giver)).sum(),
        Value::Object(m) if !is_step(m) => {
            let mut n = 0;
            for (key, x) in m {
                if key == "countersOn" && x["of"] == "selfObj" {
                    n += 1;
                    if into_giver {
                        x["of"] = giver();
                    }
                }
                n += counters_on(x, into_giver);
            }
            n
        }
        _ => 0,
    }
}

/// How often it speaks of something the parser took "it" for, that isn't "~".
fn other_its(v: &Value) -> usize {
    match v {
        Value::String(s) => usize::from(matches!(
            s.as_str(),
            "eventObject" | "affected" | "attachedTo"
        )),
        Value::Array(a) => a.iter().map(other_its).sum(),
        Value::Object(m) if is_step(m) => 0,
        Value::Object(m) => {
            usize::from(m.contains_key("binding")) + m.values().map(other_its).sum::<usize>()
        }
        _ => 0,
    }
}

/// Where a step begins in the text it was read from, if that's known.
type At = Option<usize>;

/// Every step, also those inside of others: "When you do, ..." counts from its own beginning, and
/// says what it's read from. `text` is in small letters.
fn each_step(v: &mut Value, text: &str, from: At, f: &mut impl FnMut(At, &mut Map<String, Value>)) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| each_step(x, text, from, f)),
        Value::Object(m) => {
            let mut inside = from;
            if is_step(m) {
                let start = m["span"]["start"].as_u64().map(|n| n as usize);
                f(from.zip(start).map(|(a, b)| a + b), m);
                inside = None;
            }
            if m.contains_key("effect") {
                let own = m.get("text").and_then(Value::as_str);
                inside = own.and_then(|own| text.find(&own.to_ascii_lowercase()));
            }
            m.values_mut().for_each(|x| each_step(x, text, inside, f));
        }
        _ => {}
    }
}

fn rewrite<T: Serialize + DeserializeOwned>(
    what: &mut T,
    how: impl FnOnce(&mut Value) -> bool,
) -> bool {
    let Ok(mut v) = serde_json::to_value(&*what) else {
        return false;
    };
    // Where the card language has no word for the giver, this doesn't read back.
    match how(&mut v).then(|| serde_json::from_value(v)) {
        Some(Ok(new)) => {
            *what = new;
            true
        }
        _ => false,
    }
}

/// How an ability says who is meant, from its cost to its last sentence.
pub(super) struct Reading(Means);

impl Reading {
    pub(super) fn new() -> Self {
        Self(Means::Unknown)
    }

    /// Words that have no place for the giver. Whether they do without.
    pub(super) fn nothing_in(&mut self, said: &str) -> bool {
        mentions(said, &mut self.0)
            .iter()
            .all(|m| m.who != Means::Giver)
    }

    /// Whether every place in the cost that names the giver now is the giver.
    pub(super) fn cost(&mut self, cost: &mut Vec<CostDef>, said: &str) -> bool {
        let all = mentions(said, &mut self.0);
        let named = said.matches(GIVER).count();
        if all.iter().all(|m| m.who != Means::Giver) {
            return true;
        }
        all.iter().all(|m| m.who == Means::Giver)
            && rewrite(cost, |v| {
                let n = v.as_array().map_or(0, |a| a.iter().map(count).sum());
                turn(v);
                n == named
            })
    }

    /// The same for the effect. `said` is what its steps' spans count in.
    pub(super) fn effect(&mut self, steps: &mut Vec<EffectStep>, said: &str) -> bool {
        let all = mentions(said, &mut self.0);
        if all.iter().all(|m| m.who != Means::Giver) {
            return true;
        }
        rewrite(steps, |v| point(v, said, &all))
    }
}

/// Sentence by sentence, as far as the steps tell where they begin.
fn point(steps: &mut Value, said: &str, all: &[Mention]) -> bool {
    let text = plain(said).to_ascii_lowercase();
    let mut starts: Vec<usize> = Vec::new();
    let mut lost = false;
    each_step(steps, &text, Some(0), &mut |at, m| match at {
        Some(at) if starts.contains(&at) => {}
        Some(at) => starts.push(at),
        None => lost |= m.values().map(count).sum::<usize>() > 0,
    });
    if lost {
        return false;
    }
    // Only the giver is spoken of: "Remove a task counter from Heliod's Punishment. Then if it has no
    // task counters on it, destroy Heliod's Punishment."
    let deals = |m: &Mention| said[m.end..].starts_with(" deal");
    if all.iter().all(|m| m.who == Means::Giver && !deals(m)) {
        let (mut there, mut others) = (0, 0);
        each_step(steps, &text, Some(0), &mut |_, m| {
            there += m.values().map(count).sum::<usize>();
            others += m.values().map(other_its).sum::<usize>();
        });
        let named = all.iter().filter(|m| m.named).count();
        if named > 0 && (named..=all.len()).contains(&there) && others == 0 {
            each_step(steps, &text, Some(0), &mut |_, m| {
                m.values_mut().for_each(turn);
            });
            return true;
        }
    }
    // Each mention belongs to the last step that began before it.
    let mut of_start: Vec<Vec<Mention>> = vec![Vec::new(); starts.len()];
    for m in all {
        let before = |(_, at): &(usize, &usize)| **at <= m.at;
        let last = starts.iter().enumerate().filter(before);
        match last.max_by_key(|(_, at)| **at) {
            Some((i, _)) => of_start[i].push(*m),
            None if m.who == Means::Giver => return false,
            None => {}
        }
    }
    starts
        .iter()
        .zip(of_start)
        .all(|(at, here)| point_in(steps, *at, said, &text, here))
}

/// The steps of one sentence.
fn point_in(
    steps: &mut Value,
    start: usize,
    said: &str,
    text: &str,
    mut here: Vec<Mention>,
) -> bool {
    let mut mine = |f: &mut dyn FnMut(&mut Map<String, Value>)| {
        each_step(steps, text, Some(0), &mut |at, m| {
            if at == Some(start) {
                f(m);
            }
        });
    };
    let is_giver = |m: &Mention| m.who == Means::Giver;
    if !here.iter().any(is_giver) {
        return true;
    }

    // "Blazing Torch deals 2 damage", "attach Nettlevine Blight to a creature": where nothing is
    // said there, it's what has the ability.
    let deals = |m: &Mention| said[m.end..].starts_with(" deal");
    let moves =
        |m: &Mention| text[..m.at].ends_with("attach ") && said[m.end..].starts_with(" to ");
    let left_out = [
        ("damage", "source", here.iter().find(|m| deals(m))),
        ("attach", "attach_object", here.iter().find(|m| moves(m))),
    ]
    .map(|(op, field, m)| (op, field, m.filter(|m| is_giver(m)).map(|m| m.at)));
    for (op, field, at) in left_out {
        let Some(at) = at else {
            continue;
        };
        let mut done = 0;
        mine(&mut |m| {
            if let Some(op) = m["op"].get_mut(op).and_then(Value::as_object_mut) {
                let it = op.entry(field).or_insert(Value::Null);
                if it.is_null() || it == "selfObj" {
                    *it = giver();
                    done += 1;
                }
            }
        });
        if done != 1 {
            return false;
        }
        here.retain(|m| m.at != at);
    }

    // "Where X is the number of arrow counters on Archery Training", next to "this creature".
    let counted = |m: &Mention| {
        let before = &said[..m.at];
        before.ends_with("counters on ") || before.ends_with("counter on ")
    };
    if here.iter().any(|m| !is_giver(m)) {
        let mut there = 0;
        mine(&mut |m| {
            m.values_mut().for_each(|v| there += counters_on(v, false));
        });
        let said: Vec<&Mention> = here.iter().filter(|m| counted(m)).collect();
        if there > 0 && said.len() == there && said.iter().all(|m| is_giver(m)) {
            mine(&mut |m| {
                m.values_mut().for_each(|v| {
                    counters_on(v, true);
                });
            });
            here.retain(|m| !(counted(m) && is_giver(m)));
        }
    }

    let mut each = Vec::new();
    let mut others = 0;
    mine(&mut |m| {
        each.push(m.values().map(count).sum::<usize>());
        others += m.values().map(other_its).sum::<usize>();
    });
    let there: usize = each.iter().sum();
    let givers = here.iter().filter(|m| is_giver(m)).count();
    let named = here.iter().filter(|m| is_giver(m) && m.named).count();
    if givers == 0 {
        return true;
    }
    if here.iter().all(is_giver) {
        // "If it has no task counters on it" is one thing, not two.
        let fits = (named.max(1)..=givers).contains(&there);
        if !fits || (givers > named && others > 0) {
            return false;
        }
        mine(&mut |m| m.values_mut().for_each(turn));
        return true;
    }
    // "Whenever this creature attacks, you may have it fight Grothama": the event says what "it" is.
    let holders = here.len() - givers;
    let only_it = here.iter().all(|m| is_giver(m) || !m.named);
    if only_it && holders == others && named == givers && there == named {
        mine(&mut |m| m.values_mut().for_each(turn));
        return true;
    }
    // "Sacrifice this permanent and attach Nettlevine Blight to a creature": one after the other.
    if here.iter().all(|m| m.named) && each.iter().all(|n| *n <= 1) && there == here.len() {
        let mut next = here.iter();
        mine(&mut |m| {
            let one = m.values().map(count).sum::<usize>() == 1;
            if one && next.next().is_some_and(is_giver) {
                m.values_mut().for_each(turn);
            }
        });
        return true;
    }
    false
}

/// A target is described by what has the ability. By the giver, there's no telling.
pub(super) fn plain_targets(targets: &[TargetSpec], said: &str) -> bool {
    !said.contains(GIVER)
        || targets.is_empty()
        || serde_json::to_value(targets).is_ok_and(|v| count(&v) == 0)
}

/// Whether it points at what gives it.
pub(super) fn has_giver(ability: &AbilityDef) -> bool {
    serde_json::to_value(ability).is_ok_and(|v| givers(&v) > 0)
}

fn givers(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.iter().map(givers).sum(),
        Value::Object(m) => m
            .iter()
            .map(|(k, x)| usize::from(k == "giver" || k == "unattachGiver") + givers(x))
            .sum(),
        _ => 0,
    }
}

/// Abilities that are kept as text: given by a spell or a trigger, or a token's.
const QUOTES: [&str; 4] = [
    "granted_ability_texts",
    "quoted_abilities",
    "added_ability_texts",
    "abilities",
];

#[derive(Default)]
struct Found {
    /// Names that turned out right.
    right: usize,
    /// Names in an ability that something else gets as text. Nothing there can point back.
    lost: bool,
}

/// Puts "~" back where the name was kept apart. `itself`: whether the ability is given to the card
/// it's on, where the name means the same as "this creature".
fn put_back(v: &mut Value, itself: bool, quoted: bool, found: &mut Found) {
    match v {
        Value::String(s) => {
            let n = s.matches(GIVER).count();
            if n > 0 {
                if quoted && itself {
                    found.right += n;
                }
                found.lost |= quoted && !itself;
                *s = plain(s);
            }
        }
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| put_back(x, itself, quoted, found)),
        Value::Object(m) => {
            let itself = match m.get("subject").or_else(|| m.get("affected")) {
                Some(who) => who == "selfObj",
                // "You may have this creature enter as a copy ..., except it has "..."".
                None => match m.get("replaces") {
                    Some(event) => event["filter"]["object"] == "selfObj",
                    None => itself,
                },
            };
            for (key, x) in m {
                put_back(x, itself, QUOTES.contains(&key.as_str()), found);
            }
        }
        _ => {}
    }
}

/// The last look at a card with its name in quotes: each of them has to have come out somewhere. If
/// not, the card says that it isn't automatic.
pub(super) fn settle(abilities: &mut Vec<AbilityDef>, lines: &[NormalizedLine]) {
    let mut found: Vec<(u32, Found)> = Vec::new();
    for ab in abilities.iter_mut() {
        let mut f = Found::default();
        let at = match &*ab {
            AbilityDef::Spell(a) => a.span,
            AbilityDef::Activated(a) => a.span,
            AbilityDef::Triggered(a) => a.span,
            AbilityDef::Static(a) => a.span,
            AbilityDef::Replacement(a) => a.span,
            AbilityDef::Keyword(a) => a.span,
            AbilityDef::Unsupported(a) => a.span,
        };
        rewrite(ab, |v| {
            // A static or a replacement says whom it's about further in.
            put_back(v, false, false, &mut f);
            f.right += givers(v) + if gives_itself(v) { usize::MAX / 2 } else { 0 };
            true
        });
        if matches!(ab, AbilityDef::Unsupported(_)) {
            f.right = usize::MAX / 2;
        }
        found.push((at.start, f));
    }
    for line in lines {
        let named = line.text.matches(GIVER).count();
        let here = |at: u32| line.span.start <= at && at <= line.span.end;
        let mine = || found.iter().filter(|(at, _)| here(*at)).map(|(_, f)| f);
        let right = mine().fold(0usize, |n, f| n.saturating_add(f.right));
        if named > 0 && (right < named || mine().any(|f| f.lost)) {
            abilities.push(unsupported_ability(
                UnsupportedReason::Unparsed,
                plain(&line.text),
                line.span,
                vec![line.span],
            ));
        }
    }
}

/// "Kosei has "Whenever Kosei deals combat damage ..."", from a static.
fn gives_itself(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            let to_itself = m.get("affected").is_some_and(|a| a == "selfObj");
            let given = m.get("modifier").and_then(|x| x.get("grantAbility"));
            (to_itself && given.is_some()) || m.values().any(gives_itself)
        }
        Value::Array(a) => a.iter().any(gives_itself),
        _ => false,
    }
}
