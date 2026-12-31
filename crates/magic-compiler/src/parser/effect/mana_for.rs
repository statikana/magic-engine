//! What mana can be spent on, and "any color among" some objects.

use magic_ir::{
    AllowAbilitiesRestriction, AllowSpellsRestriction, ManaProduction, ManaSpendingRestriction,
    PlainManaFilter, SupertypeMask, ZoneMask,
};

use super::super::ParseCtx;
use super::super::filter::{
    FilterOpts, NullScope, object_filter_to_plain_mana_filter, parse_object_filter,
    parse_object_phrase_in,
};

use super::{ParserState, find_word_ci, strip_prefix_word_ci, strip_suffix_word_ci};
use crate::lexer::tokenize;

/// " among legendary permanents you control", " that a Gate you control could produce".
pub(super) fn any_color_of(
    text: &str,
    ctx: &mut ParseCtx<'_>,
    state: &ParserState<'_>,
) -> Option<ManaProduction> {
    let made = strip_prefix_word_ci(text, "that a")
        .and_then(|of| strip_suffix_word_ci(of, "could produce"));
    let could_produce = made.is_some();
    // There's a kind of its own for those.
    if made.is_some_and(|of| strip_prefix_word_ci(of, "land").is_some()) {
        return None;
    }
    let of = made.or_else(|| strip_prefix_word_ci(text, "among"))?;
    let on_board = FilterOpts {
        default_zone: ZoneMask::BATTLEFIELD,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let mut among = parse_object_phrase_in(of, ctx, on_board, state)?;
    // "Legendary creatures and planeswalkers": both.
    if strip_prefix_word_ci(of, "legendary").is_some() {
        among.supertypes_any |= SupertypeMask::LEGENDARY;
    }
    let known = among.zones == ZoneMask::BATTLEFIELD || among.zones == ZoneMask::GRAVEYARD;
    known.then(|| ManaProduction::AnyColorAmong {
        among: Box::new(among),
        could_produce,
    })
}

fn plain(text: &str, ctx: &mut ParseCtx<'_>) -> Option<PlainManaFilter> {
    let text = ["a", "an"]
        .iter()
        .find_map(|a| strip_prefix_word_ci(text, a))
        .unwrap_or(text);
    // "A spell that has freerunning".
    let text = text.trim().replacen(" that has ", " with ", 1);
    let tokens = tokenize(&text, 0);
    let opts = FilterOpts {
        default_zone: ZoneMask::empty(),
        allow_plural_and_disjunction: true,
        allow_spell_noun: true,
        strip_trailing_card: true,
        expand_outlaw_subtypes: true,
    };
    let (of, used) = parse_object_filter(&tokens, ctx, opts, &NullScope)?;
    let of = object_filter_to_plain_mana_filter(&of)?;
    (used == tokens.len()).then_some(of)
}

/// One kind of spell, and whether there has to be {X} in its cost.
fn one_kind(text: &str, ctx: &mut ParseCtx<'_>) -> Option<(Option<PlainManaFilter>, bool)> {
    let with_x = ["with {x} in its mana cost", "with {x} in their mana costs"];
    let of = with_x.iter().find_map(|x| strip_suffix_word_ci(text, x));
    let has_x = of.is_some();
    let text = of.unwrap_or(text).trim();
    let any = ["spells", "a spell"];
    if has_x && any.iter().any(|a| text.eq_ignore_ascii_case(a)) {
        return Some((None, true));
    }
    if text.eq_ignore_ascii_case("spells you don't own") {
        let not_owned = PlainManaFilter {
            not_owned: true,
            ..Default::default()
        };
        return Some((Some(not_owned), has_x));
    }
    let spell = |t: &str| {
        let words = ["spell", "spells"];
        words.iter().any(|w| find_word_ci(t, w).is_some())
    };
    if !spell(text) {
        return None;
    }
    if let Some(of) = strip_suffix_word_ci(text, "of that color") {
        let mut of = plain(of, ctx)?;
        of.of_chosen_color = true;
        return Some((Some(of), has_x));
    }
    Some((Some(plain(text, ctx)?), has_x))
}

fn spells(text: &str, ctx: &mut ParseCtx<'_>) -> Option<AllowSpellsRestriction> {
    if let Some((filter, has_x_in_cost)) = one_kind(text, ctx) {
        return Some(AllowSpellsRestriction {
            filter,
            has_x_in_cost,
            ..Default::default()
        });
    }
    let mut ors = text.match_indices(" or ");
    ors.find_map(|(at, or)| {
        let (filter, has_x_in_cost) = one_kind(&text[..at], ctx)?;
        let (alt_filter, alt_has_x_in_cost) = one_kind(&text[at + or.len()..], ctx)?;
        Some(AllowSpellsRestriction {
            filter,
            has_x_in_cost,
            alt_filter,
            alt_has_x_in_cost,
            ..Default::default()
        })
    })
}

/// "Activate abilities", "activate an ability of a Cleric or Wizard", "turn permanents face up".
fn abilities(text: &str, ctx: &mut ParseCtx<'_>) -> Option<AllowAbilitiesRestriction> {
    if text.eq_ignore_ascii_case("turn permanents face up") {
        return Some(AllowAbilitiesRestriction {
            turn_face_up: true,
            ..Default::default()
        });
    }
    let rest = strip_prefix_word_ci(text, "activate")?;
    let of = strip_prefix_word_ci(rest, "abilities")
        .or_else(|| strip_prefix_word_ci(rest, "an ability"))?;
    if of.is_empty() {
        return Some(AllowAbilitiesRestriction {
            any_ability: true,
            ..Default::default()
        });
    }
    let of = strip_prefix_word_ci(of, "of")?;
    let of = ["source", "sources"]
        .iter()
        .find_map(|s| strip_suffix_word_ci(of, s))
        .unwrap_or(of);
    Some(AllowAbilitiesRestriction {
        source_filter: Some(plain(of, ctx)?),
        ..Default::default()
    })
}

/// "Spend this mana only to cast creature spells or activate abilities of creatures."
pub(super) fn only_for(text: &str, ctx: &mut ParseCtx<'_>) -> Option<ManaSpendingRestriction> {
    let what = strip_prefix_word_ci(text, "spend this mana only")?;
    if what.eq_ignore_ascii_case("on costs that contain {x}") {
        return Some(ManaSpendingRestriction {
            allow_spells: Some(AllowSpellsRestriction {
                has_x_in_cost: true,
                ..Default::default()
            }),
            allow_abilities: Some(AllowAbilitiesRestriction {
                any_ability: true,
                has_x_in_cost: true,
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    let what = strip_prefix_word_ci(what, "to")?;
    let safe = strip_suffix_word_ci(what, ", and that spell can't be countered");
    let on_spend_cant_be_countered = safe.is_some();
    let what = safe.unwrap_or(what);
    let cast = |t: &str, ctx: &mut ParseCtx<'_>| spells(strip_prefix_word_ci(t, "cast")?, ctx);
    let mut out = ManaSpendingRestriction {
        on_spend_cant_be_countered,
        ..Default::default()
    };
    // Both, in either order.
    let joins = [", or to ", " or to ", " and to ", ", or ", " or ", " and "];
    for join in joins {
        let mut from = 0;
        while let Some(at) = what[from..].find(join).map(|at| from + at) {
            let (one, other) = (&what[..at], &what[at + join.len()..]);
            from = at + join.len();
            let (cast_what, other) = match strip_prefix_word_ci(one, "cast") {
                Some(_) => (one, other),
                None => (other, one),
            };
            let starts = ["activate", "turn"];
            if !starts
                .iter()
                .any(|w| strip_prefix_word_ci(other, w).is_some())
            {
                continue;
            }
            out.allow_spells = cast(cast_what, ctx);
            out.allow_abilities = abilities(other, ctx);
            if out.allow_spells.is_some() && out.allow_abilities.is_some() {
                return Some(out);
            }
        }
    }
    out.allow_spells = cast(what, ctx);
    out.allow_abilities = match out.allow_spells {
        Some(_) => None,
        None => abilities(what, ctx),
    };
    (out.allow_spells.is_some() || out.allow_abilities.is_some()).then_some(out)
}
