//! "Each creature card in your graveyard has unearth {2}{B}", "target instant or sorcery card in your
//! graveyard gains flashback until end of turn. The flashback cost is equal to its mana cost." See
//! `GivenKeyword` and the engine's `given.rs`.

use magic_ir::{
    CostDef, GivenKeyword, GivenPrice, ObjectFilter, RelativeControl, StaticBody, ZoneMask,
};

use super::ParseCtx;
use super::cost::parse_cost_list;
use super::filter::FilterOpts;
use super::static_def::{
    contains_ci, eq_ci, parse_object_with_qualifiers, split_once_ci, strip_prefix_ci,
    strip_suffix_ci,
};

/// Those the engine asks for among what a card is given, and whether there's something to activate.
const CAN_BE: &[(&str, bool)] = &[
    ("flashback", false),
    ("escape", false),
    ("harmonize", false),
    ("mayhem", false),
    ("warp", false),
    ("foretell", false),
    ("miracle", false),
    ("jump-start", false),
    ("retrace", false),
    ("unearth", true),
    ("scavenge", true),
    ("embalm", true),
    ("eternalize", true),
    ("cycling", true),
    ("ninjutsu", true),
];

/// What these cost is on top of the mana cost.
const WITHOUT_PRICE: &[&str] = &["jump-start", "retrace"];

/// "Unearth {2}{B}", "encore {X}, where X is its mana value", and "escape" if the text says elsewhere
/// what that costs.
fn keyword(t: &str, ctx: &mut ParseCtx<'_>) -> Option<GivenKeyword> {
    let t = t.trim().trim_end_matches('.');
    let (name, cost) = t.split_once(' ').unwrap_or((t, ""));
    let name = name.to_ascii_lowercase();
    let (_, activated) = CAN_BE.iter().find(|(n, _)| *n == name)?;
    let price = if WITHOUT_PRICE.contains(&name.as_str()) {
        if !cost.is_empty() {
            return None;
        }
        None
    } else if cost.is_empty() {
        if !contains_ci(ctx.text(), &format!("{name} cost is equal to")) {
            return None;
        }
        Some(GivenPrice::ItsManaCost { less: 0 })
    } else if eq_ci(cost, "{X}, where X is its mana value") {
        Some(GivenPrice::ItsManaValue)
    } else {
        let paid = parse_cost_list(cost, 0, ctx);
        match paid.defs.as_slice() {
            [CostDef::Mana { cost, .. }] if paid.unparsed.is_empty() => {
                Some(GivenPrice::Mana { cost: cost.clone() })
            }
            _ => return None,
        }
    };
    Some(GivenKeyword {
        keyword: ctx.interner.intern_keyword(&name),
        price,
        plus: Vec::new(),
        ability: activated.then(|| format!("{name} {{0}}")),
    })
}

/// "Its miracle cost is equal to its mana cost reduced by {4}." Whether that's about this.
pub(super) fn its_cost(t: &str, given: &mut GivenKeyword, ctx: &mut ParseCtx<'_>) -> bool {
    let Some(GivenPrice::ItsManaCost { less }) = &mut given.price else {
        return false;
    };
    let name = ctx.interner.keyword_name(given.keyword).unwrap_or_default();
    let of = ["its", "the"].iter().find_map(|a| {
        let t = strip_prefix_ci(t, &format!("{a} {name} cost is equal to "))?;
        let whose = ["its", "the card's", "that card's"];
        whose
            .iter()
            .find_map(|w| strip_prefix_ci(t, &format!("{w} mana cost")))
    });
    let Some(rest) = of else {
        return false;
    };
    let rest = rest.trim().trim_end_matches('.');
    if rest.is_empty() {
        return true;
    }
    if let Some(also) = strip_prefix_ci(rest, "plus ") {
        let paid = parse_cost_list(also, 0, ctx);
        given.plus = paid.defs;
        return paid.unparsed.is_empty() && !given.plus.is_empty();
    }
    let n = strip_prefix_ci(rest, "reduced by {").or_else(|| strip_prefix_ci(rest, "minus {"));
    match n.and_then(|n| n.strip_suffix('}')?.parse().ok()) {
        Some(n) => {
            *less = n;
            true
        }
        None => false,
    }
}

/// Where the cards are, and what's left without that: "creature card in your graveyard that's a Cleric".
fn cards(what: &str, ctx: &mut ParseCtx<'_>) -> Option<ObjectFilter> {
    let places = [
        (" in your hand", ZoneMask::HAND, true),
        (" in each player's hand", ZoneMask::HAND, false),
        (" in your graveyard", ZoneMask::GRAVEYARD, true),
        (" in graveyards", ZoneMask::GRAVEYARD, false),
    ];
    let (before, after, zones, yours) = places.iter().find_map(|&(place, zones, yours)| {
        let (before, after) = split_once_ci(what, place)?;
        Some((before, after, zones, yours))
    })?;
    let before = strip_prefix_ci(before, "each ").unwrap_or(before);
    let mut what = format!("{before}{after}");
    for (many, one) in [
        (" and/or ", " or "),
        (" and ", " or "),
        ("cards", "card"),
        // One that has it keeps its own.
        (" without foretell", ""),
    ] {
        what = what.replace(many, one);
    }
    let mut filter = parse_object_with_qualifiers(&what, ctx, FilterOpts::default())?;
    filter.zones = zones;
    filter.owner = yours.then_some(RelativeControl::You);
    Some(filter)
}

/// "Instant and sorcery cards in your graveyard have retrace."
pub(super) fn by_a_permanent(t: &str, ctx: &mut ParseCtx<'_>) -> Option<StaticBody> {
    let (what, has) = split_once_ci(t, " has ").or_else(|| split_once_ci(t, " have "))?;
    let given = Box::new(keyword(has, ctx)?);
    let filter = Box::new(cards(what, ctx)?);
    Some(StaticBody::CardsHave { filter, given })
}

/// "... gains flashback until end of turn": who, and what.
pub(super) fn this_turn<'a>(t: &'a str, ctx: &mut ParseCtx<'_>) -> Option<(&'a str, GivenKeyword)> {
    let t = strip_suffix_ci(t.trim_end_matches('.'), " until end of turn")?;
    let (who, what) = split_once_ci(t, " gains ").or_else(|| split_once_ci(t, " gain "))?;
    if !contains_ci(who, "graveyard") {
        return None;
    }
    Some((who, keyword(what, ctx)?))
}
