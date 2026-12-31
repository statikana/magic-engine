//! Who can't cast which spells, and whose spells can't be countered. The same words are the rule of a
//! permanent ("Players can't cast spells during combat") and an effect that lasts a while ("Your
//! opponents can't cast noncreature spells this turn").

use magic_ir::{
    CardTypeMask, ObjectFilter, PlayerFilter, PlayerRelation, RelativeControl, RuleMod, ZoneMask,
};

use super::ParseCtx;
use super::filter::FilterOpts;
use super::static_def::{
    parse_object_with_qualifiers, split_once_ci, strip_prefix_ci, strip_suffix_ci,
};

/// "Your opponents can't cast ...": who, and what's left.
pub(super) fn who(text: &str) -> Option<(PlayerFilter, &str)> {
    let all = [
        ("your opponents ", PlayerRelation::EachOpponent),
        ("opponents ", PlayerRelation::EachOpponent),
        ("each opponent ", PlayerRelation::EachOpponent),
        ("players ", PlayerRelation::EachPlayer),
        ("each player ", PlayerRelation::EachPlayer),
        ("you ", PlayerRelation::You),
    ];
    all.into_iter().find_map(|(who, relation)| {
        let rest = strip_prefix_ci(text, who)?;
        Some((PlayerFilter { relation }, rest))
    })
}

/// "Can't cast creature spells", "can't cast more than one spell each turn".
pub(super) fn cant_cast(text: &str, ctx: &mut ParseCtx<'_>) -> Option<RuleMod> {
    let what = strip_prefix_ci(text, "can't cast ")?.trim();
    if let Some(kind) = strip_prefix_ci(what, "more than one ")
        .and_then(|r| strip_suffix_ci(r, " each turn"))
        .and_then(|r| strip_suffix_ci(r, "spell"))
    {
        return Some(match kind.trim() {
            "" => RuleMod::OneSpellPerTurn,
            kind => RuleMod::FilteredSpellCapPerTurn {
                filter: Some(Box::new(spells(&format!("{kind} spells"), ctx)?)),
                max: 1,
            },
        });
    }
    lock(what, ctx)
}

/// "Spells with the chosen name can't be cast": by anyone.
pub(super) fn cant_be_cast(text: &str, ctx: &mut ParseCtx<'_>) -> Option<RuleMod> {
    lock(strip_suffix_ci(text, " can't be cast")?, ctx)
}

fn lock(what: &str, ctx: &mut ParseCtx<'_>) -> Option<RuleMod> {
    match what.to_ascii_lowercase().as_str() {
        "spells during combat" => return Some(RuleMod::CantCastDuringCombat),
        "spells with the chosen name" => return Some(RuleMod::CantCastChosenName),
        "spells from anywhere other than their hands"
        | "spells from anywhere other than their hand"
        | "spells from anywhere other than your hand" => return Some(RuleMod::CastOnlyFromHand),
        _ => {}
    }
    let (what, from_zones) = match split_once_ci(what, " from ") {
        Some((what, zones)) => (what, places(zones)?),
        None => (what, ZoneMask::empty()),
    };
    let filter = match what.to_ascii_lowercase().as_str() {
        "spells" | "additional spells" => None,
        _ => Some(Box::new(spells(what, ctx)?)),
    };
    Some(RuleMod::CantCastMatchingSpells { filter, from_zones })
}

pub(super) fn places(text: &str) -> Option<ZoneMask> {
    let text = text.replace(" and ", " or ").replace(", ", " or ");
    let mut all = ZoneMask::empty();
    for one in text.split(" or ") {
        all |= match one.trim() {
            "graveyards" => ZoneMask::GRAVEYARD,
            "libraries" => ZoneMask::LIBRARY,
            "exile" => ZoneMask::EXILE,
            _ => return None,
        };
    }
    Some(all)
}

/// "Can cast spells only during their own turns", "can cast spells only any time they could cast a
/// sorcery".
pub(super) fn cast_only(text: &str) -> Option<RuleMod> {
    let when = strip_prefix_ci(text, "can cast spells only ")?;
    Some(match when.to_ascii_lowercase().as_str() {
        "during their own turns" | "during their own turn" | "during your turn" => {
            RuleMod::CastOnlyDuringOwnTurn
        }
        "any time they could cast a sorcery" | "any time you could cast a sorcery" => {
            RuleMod::CastOnlySorcerySpeed
        }
        _ => return None,
    })
}

/// "Creature and enchantment spells you control can't be countered": which of them, `None` for all.
pub(super) fn cant_be_countered(text: &str, ctx: &mut ParseCtx<'_>) -> Option<RuleMod> {
    let whose = strip_suffix_ci(text, " can't be countered")?;
    let whose = [" you control", " you cast"]
        .iter()
        .find_map(|w| strip_suffix_ci(whose, w))?;
    let filter = match whose {
        w if w.eq_ignore_ascii_case("spells") => None,
        kind => Some(Box::new(spells(kind, ctx)?)),
    };
    Some(RuleMod::SpellsCantBeCountered { filter })
}

/// "Noncreature spells", "instant, sorcery, and Dragon spells", "spells with mana value 4 or greater".
pub(super) fn spells(text: &str, ctx: &mut ParseCtx<'_>) -> Option<ObjectFilter> {
    if text.eq_ignore_ascii_case("permanent spells") {
        return Some(ObjectFilter {
            types_any: CardTypeMask::PERMANENT,
            ..ObjectFilter::default()
        });
    }
    let cp = ctx.interner.checkpoint();
    let all = text
        .replace("with even mana values", "with an even mana value")
        .replace("with odd mana values", "with an odd mana value")
        .replace("with {X} in their mana costs", "with {X} in its mana cost")
        .replace(", and ", " or ")
        .replace(" and ", " or ")
        .replace(", ", " or ");
    let options = FilterOpts {
        default_zone: ZoneMask::empty(),
        allow_plural_and_disjunction: true,
        allow_spell_noun: true,
        ..FilterOpts::default()
    };
    let read = parse_object_with_qualifiers(&all, ctx, options);
    let Some(mut f) = read.filter(|f| f.controller != Some(RelativeControl::Opponent)) else {
        ctx.interner.rollback(cp);
        return None;
    };
    f.zones = ZoneMask::empty();
    f.stack_kind = None;
    if f == ObjectFilter::default() || f.types_any == CardTypeMask::LAND {
        ctx.interner.rollback(cp);
        return None;
    }
    Some(f)
}
