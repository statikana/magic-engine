//! How a copy differs: what comes after "except" in "create a token that's a copy of that creature,
//! except it's a 4/4 black Zombie and it has haste". All of it is read, or none of it is.

use magic_ir::{Amount, ColorMask, SupertypeMask};
use magic_ir::{CardTypeMask, ConditionalTypeCounter, CopyModificationSpec, RoundMode};

use super::ParseCtx;
use super::static_def::{
    extract_quoted_segments, lookup_static_counter, parse_fixed_pt_pair, parse_keyword_id_list,
    parse_num_word_or_int, parse_supertype_word, parse_type_description, replace_granted_self_refs,
};

/// Who each part is about: the copy.
const COPY: [&str; 13] = [
    "it",
    "they",
    "he",
    "she",
    "the token",
    "the tokens",
    "that token",
    "those tokens",
    "the copy",
    "the copies",
    "that creature",
    "those creatures",
    "~",
];

/// `None` if a part of it isn't understood.
pub(super) fn parse_copy_except(
    text: &str,
    ctx: &mut ParseCtx<'_>,
) -> Option<CopyModificationSpec> {
    let before = ctx.interner.checkpoint();
    let mut spec = CopyModificationSpec::default();
    let mut read = Reading::default();
    let all = parts(text.trim().trim_end_matches('.'));
    let ok = !all.is_empty()
        && all
            .iter()
            .all(|p| part(p, &mut spec, &mut read, ctx).is_some());
    if !ok || (read.only_these_types && spec.set_types.is_none() && spec.add_types.is_empty()) {
        ctx.interner.rollback(before);
        return None;
    }
    // "It's an artifact and it loses all other card types."
    if read.only_these_types {
        let types = spec.set_types.unwrap_or_default() | std::mem::take(&mut spec.add_types);
        spec.set_types = Some(types);
    }
    // Half of each is one thing here.
    if read.half_power != read.half_toughness {
        ctx.interner.rollback(before);
        return None;
    }
    if read.half_power {
        spec.halve_pt = Some(RoundMode::Up);
    }
    Some(spec)
}

#[derive(Default)]
struct Reading {
    only_these_types: bool,
    half_power: bool,
    half_toughness: bool,
}

/// Cuts at commas and at "and" outside quotes, where what follows can stand by itself: not in "a blue
/// and black Zombie" or "flying and haste".
fn parts(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    let mut cuts = Vec::new();
    for (i, c) in text.char_indices() {
        quoted ^= c == '"';
        for link in [", and ", ", ", " and "] {
            if !quoted && i >= start && text[i..].starts_with(link) {
                cuts.push((start, i));
                start = i + link.len();
            }
        }
    }
    cuts.push((start, text.len()));
    for (from, to) in cuts {
        let piece = text[from..to].trim();
        if piece.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last)
                if verb(piece).is_none() && name(piece).is_none() && half(piece).is_none() =>
            {
                last.push_str(" and ");
                last.push_str(piece);
            }
            _ => out.push(piece.to_string()),
        }
    }
    out
}

fn after<'a>(s: &'a str, start: &str) -> Option<&'a str> {
    let head = s.get(..start.len())?;
    head.eq_ignore_ascii_case(start).then(|| &s[start.len()..])
}

fn before<'a>(s: &'a str, end: &str) -> Option<&'a str> {
    let at = s.len().checked_sub(end.len())?;
    let tail = s.get(at..)?;
    tail.eq_ignore_ascii_case(end).then(|| &s[..at])
}

enum Says<'a> {
    Is(&'a str),
    IsNot(&'a str),
    Has(&'a str),
    Loses(&'a str),
    EntersWith(&'a str),
}

/// "it's ...", "the tokens aren't ...", "has ..."
fn verb(part: &str) -> Option<Says<'_>> {
    for short in ["it's ", "they're ", "he's ", "she's "] {
        if let Some(rest) = after(part, short) {
            return Some(match after(rest, "not ") {
                Some(what) => Says::IsNot(what),
                None => Says::Is(rest),
            });
        }
    }
    let said = COPY
        .iter()
        .find_map(|c| after(part, c)?.strip_prefix(' '))
        .unwrap_or(part);
    let of = |starts: &[&str]| starts.iter().find_map(|s| after(said, s));
    if let Some(what) = of(&["isn't ", "aren't ", "is not ", "are not "]) {
        return Some(Says::IsNot(what));
    }
    if let Some(what) = of(&["is ", "are "]) {
        return Some(Says::Is(what));
    }
    if let Some(what) = of(&["has ", "have ", "gains ", "gain "]) {
        return Some(Says::Has(what));
    }
    if let Some(what) = of(&["loses ", "lose "]) {
        return Some(Says::Loses(what));
    }
    of(&["enters with ", "enter with "]).map(Says::EntersWith)
}

/// "its name is ~"
fn name(part: &str) -> Option<&str> {
    ["its name is ", "his name is ", "her name is "]
        .iter()
        .find_map(|s| after(part, s))
}

/// "their power is half that creature's power": power, or toughness.
fn half(part: &str) -> Option<bool> {
    let rest = after(part, "their ").or_else(|| after(part, "its "))?;
    match rest.to_ascii_lowercase().as_str() {
        "power is half that creature's power" => Some(true),
        "toughness is half that creature's toughness" => Some(false),
        _ => None,
    }
}

fn part(
    text: &str,
    spec: &mut CopyModificationSpec,
    read: &mut Reading,
    ctx: &mut ParseCtx<'_>,
) -> Option<()> {
    if let Some(power) = half(text) {
        read.half_power |= power;
        read.half_toughness |= !power;
        return Some(());
    }
    if let Some(name) = name(text) {
        // "~'s Warform" is Mishra's, and not Mishra, Eminent One's.
        let full = ctx.card_name();
        let short = full.split(',').next().unwrap_or(full);
        spec.override_name = Some(match name {
            "~" => full.to_string(),
            name => name.replace('~', short),
        });
        return Some(());
    }
    match verb(text)? {
        Says::IsNot(what) => {
            what.eq_ignore_ascii_case("legendary").then_some(())?;
            spec.remove_supertypes |= SupertypeMask::LEGENDARY;
        }
        Says::Loses(what) => {
            what.eq_ignore_ascii_case("all other card types")
                .then_some(())?;
            read.only_these_types = true;
        }
        Says::Has(what) => has(what, spec, ctx)?,
        Says::EntersWith(what) => enters_with(what, spec, ctx)?,
        Says::Is(what) => is(what, spec, ctx)?,
    }
    Some(())
}

/// "flying and haste", "this ability", "\"{T}: Add {U}.\"", "no mana cost"
fn has(what: &str, spec: &mut CopyModificationSpec, ctx: &mut ParseCtx<'_>) -> Option<()> {
    if what.eq_ignore_ascii_case("no mana cost") {
        spec.no_mana_cost = true;
        return Some(());
    }
    let mut rest = what.to_string();
    for quote in extract_quoted_segments(what) {
        spec.added_ability_texts
            .push(replace_granted_self_refs(quote));
        rest = rest.replace(&format!("\"{quote}\""), "");
    }
    // What's between the quotes, without the "and"s that joined it.
    let mut keywords = Vec::new();
    for p in rest.split(',').flat_map(|p| p.split(" and ")) {
        let p = p.trim();
        let p = after(p, "and ").unwrap_or(p).trim();
        if p.eq_ignore_ascii_case("this ability") {
            spec.keep_this_ability = true;
        } else if !p.is_empty() && !p.eq_ignore_ascii_case("and") {
            keywords.push(p);
        }
    }
    if !keywords.is_empty() {
        spec.add_keywords
            .extend(parse_keyword_id_list(&keywords.join(", "), ctx)?);
    }
    Some(())
}

/// "an additional +1/+1 counter on it if it's a creature"
fn enters_with(what: &str, spec: &mut CopyModificationSpec, ctx: &mut ParseCtx<'_>) -> Option<()> {
    let (counters, only) = match what.split_once(" on it if it's a") {
        Some((c, t)) => (c, Some(t.strip_prefix('n').unwrap_or(t).trim())),
        None => (before(what, " on it")?, None),
    };
    let (count, kind) = counters.split_once(" additional ")?;
    let amount = match count {
        "a" | "an" => Amount::Const { n: 1 },
        c if c.eq_ignore_ascii_case("x") => Amount::X,
        c => Amount::Const {
            n: parse_num_word_or_int(c)?,
        },
    };
    let kind = before(kind, " counters").or_else(|| before(kind, " counter"))?;
    let counter = lookup_static_counter(kind, ctx)?;
    let Some(only) = only else {
        spec.additional_counters = Some((counter, Box::new(amount)));
        return Some(());
    };
    let card_type = parse_type_description(only, ctx)?.types;
    let Amount::Const { n } = amount else {
        return None;
    };
    spec.conditional_type_counters.push(ConditionalTypeCounter {
        card_type,
        counter,
        count: u16::try_from(n).ok()?,
    });
    (!card_type.is_empty()).then_some(())
}

/// "a legendary 4/4 black Zombie creature with flying in addition to its other types"
fn is(what: &str, spec: &mut CopyModificationSpec, ctx: &mut ParseCtx<'_>) -> Option<()> {
    let mut rest = what.trim().to_string();
    // What it stays besides.
    let (mut types_too, mut colors_too) = (false, false);
    if let Some((left, right)) = rest.clone().split_once(" in addition to ") {
        let (others, more) = match right.split_once(" with ") {
            Some((others, more)) => (others, format!(" with {more}")),
            None => (right, String::new()),
        };
        let others = ["its other ", "their other ", "his other ", "her other "]
            .iter()
            .find_map(|s| after(others, s))?;
        (types_too, colors_too) = match others.trim() {
            "types" | "creature types" => (true, false),
            "colors and types" | "types and colors" => (true, true),
            "colors" => (false, true),
            _ => return None,
        };
        rest = format!("{left}{more}");
    }
    if let Some((left, right)) = rest.clone().split_once(" with ") {
        has(right, spec, ctx)?;
        rest = left.to_string();
    }
    if let Some((left, right)) = rest.clone().split_once(" named ") {
        spec.override_name = Some(right.trim().to_string());
        rest = left.to_string();
    }
    let rest = after(&rest, "a ")
        .or_else(|| after(&rest, "an "))
        .unwrap_or(&rest);
    let rest = before(rest, " token").unwrap_or(rest);
    if rest.eq_ignore_ascii_case("all colors") {
        spec.set_colors = Some(ColorMask::ALL_COLORS);
        return Some(());
    }
    let mut left = Vec::new();
    for word in rest.split_whitespace() {
        if let Some((power, toughness)) = parse_fixed_pt_pair(word) {
            spec.power = Some(power);
            spec.toughness = Some(toughness);
        } else if let Some(t) = parse_supertype_word(word) {
            spec.add_supertypes |= t;
        } else if !(left.is_empty() && word == "and") {
            left.push(word);
        }
    }
    if left.is_empty() {
        return Some(());
    }
    let is = parse_type_description(&left.join(" "), ctx)?;
    if types_too {
        spec.add_types |= is.types;
        spec.add_subtypes.extend(is.subtypes);
    } else {
        if is.types != CardTypeMask::empty() {
            spec.set_types = Some(is.types);
        }
        if !is.subtypes.is_empty() {
            spec.set_subtypes = Some(is.subtypes);
        }
    }
    match is.colors {
        Some(c) if colors_too => spec.add_colors |= c,
        Some(c) => spec.set_colors = Some(c),
        None if is.colorless => spec.set_colors = Some(ColorMask::empty()),
        None => {}
    }
    Some(())
}
