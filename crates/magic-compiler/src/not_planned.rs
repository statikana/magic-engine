//! Which cards we don't mean to support, and why: `not_planned.txt`, which says how it works.

use std::sync::LazyLock;

use crate::input::RawCardInput;

const LIST: &str = include_str!("not_planned.txt");

enum Rule {
    Name(&'static str),
    Layout(&'static str),
    Type(&'static str),
    Set(&'static str),
    Text(String),
    NeverLegal,
}

static GROUPS: LazyLock<Vec<(&'static str, Vec<Rule>)>> = LazyLock::new(|| {
    let mut groups: Vec<(&str, Vec<Rule>)> = Vec::new();
    for line in LIST.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(reason) = line.strip_prefix("== ") {
            groups.push((reason, Vec::new()));
            continue;
        }
        let rule = match line.split_once(": ") {
            Some(("layout", x)) => Rule::Layout(x),
            Some(("type", x)) => Rule::Type(x),
            Some(("set", x)) => Rule::Set(x),
            Some(("text", x)) => Rule::Text(x.to_lowercase()),
            Some(("legal", "never")) => Rule::NeverLegal,
            // "Kaya: Ghost Hunter" would be a name.
            _ => Rule::Name(line),
        };
        let (_, rules) = groups.last_mut().expect("a reason comes first");
        rules.push(rule);
    }
    groups
});

/// Why we don't mean to support it. `None` if we do.
pub fn reason(card: &RawCardInput) -> Option<&'static str> {
    let mut inside = 0;
    let said = card.oracle_text.chars().filter(|c| {
        inside += i32::from(*c == '(');
        let keep = inside == 0;
        inside -= i32::from(*c == ')');
        keep
    });
    let text = said.collect::<String>().to_lowercase();
    let fits = |r: &Rule| match r {
        Rule::Name(n) => card.name == *n,
        Rule::Layout(l) => card.scryfall_layout == *l,
        Rule::Type(t) => card.type_line.split_whitespace().any(|w| w == *t),
        Rule::Set(s) => card.set_type == *s,
        Rule::Text(t) => text.contains(t),
        Rule::NeverLegal => card.never_legal,
    };
    let group = GROUPS.iter().find(|(_, rules)| rules.iter().any(fits));
    group.map(|(why, _)| *why)
}

/// The cards the list names, one by one.
pub fn names() -> impl Iterator<Item = &'static str> {
    let rules = GROUPS.iter().flat_map(|(_, rules)| rules);
    rules.filter_map(|r| match r {
        Rule::Name(n) => Some(*n),
        _ => None,
    })
}
