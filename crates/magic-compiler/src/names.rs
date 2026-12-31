//! The names steps give to what they did something to, so that a later step can speak of it: "exile
//! that card. Return *it* ...". Only the ones that are asked for stay, as b0, b1, ... in the order
//! they are given.

use std::collections::{BTreeMap, BTreeSet};

use magic_ir::{ALL_TURNED, EffectStep};
use serde_json::{Map, Value};

/// Every place in a step can hold such a name, so this looks at a step as data instead of knowing
/// each kind of step.
pub(crate) fn tidy(steps: &mut Vec<EffectStep>) {
    let Ok(mut all) = serde_json::to_value(&*steps) else {
        return;
    };
    let (mut given, mut asked) = (false, BTreeSet::new());
    each(&mut all, &mut |m| {
        given |= m.get("bind_as").is_some_and(Value::is_string);
        asked.extend(asked_for(m).map(|name| name.trim_end_matches(ALL_TURNED).to_string()));
    });
    if !given {
        return;
    }
    let mut new = BTreeMap::new();
    each(&mut all, &mut |m| {
        if let Some(name @ Value::String(_)) = m.get_mut("bind_as") {
            let old = name.as_str().unwrap_or_default().to_string();
            let next = new.len();
            *name = match asked.contains(&old) {
                true => {
                    let n: &mut String = new.entry(old).or_insert_with(|| format!("b{next}"));
                    n.clone().into()
                }
                false => Value::Null,
            };
        }
    });
    each(&mut all, &mut |m| {
        if let Some(name) = asked_for(m) {
            let one = name.trim_end_matches(ALL_TURNED);
            let all = &name[one.len()..];
            if let Some(new) = new.get(one) {
                *name = format!("{new}{all}");
            }
        }
    });
    match serde_json::from_value(all) {
        Ok(done) => *steps = done,
        Err(e) => debug_assert!(false, "a step can't be read back: {e}"),
    }
}

/// The same names in two lists of steps are two different things.
pub(crate) fn apart(steps: &mut Value, prefix: &str) {
    each(steps, &mut |m| {
        if let Some(Value::String(name)) = m.get_mut("bind_as") {
            name.insert_str(0, prefix);
        }
        if let Some(name) = asked_for(m) {
            name.insert_str(0, prefix);
        }
    });
}

fn asked_for(m: &mut Map<String, Value>) -> Option<&mut String> {
    let (what, name) = match m.contains_key("binding") {
        true => ("binding", "name"),
        false => ("resultCount", "of"),
    };
    match m.get_mut(what)?.get_mut(name)? {
        Value::String(name) => Some(name),
        _ => None,
    }
}

/// Everything in it. An ability it gives to something has names of its own.
fn each(v: &mut Value, see: &mut impl FnMut(&mut Map<String, Value>)) {
    match v {
        Value::Object(m) => {
            see(m);
            let inner = m.iter_mut().filter(|(k, _)| *k != "grantAbility");
            inner.for_each(|(_, x)| each(x, see));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| each(x, see)),
        _ => {}
    }
}
