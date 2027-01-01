//! "With the greatest power among creatures they control", "with the lowest toughness".

use magic_ir::{ObjectFilter, ObjectPredicate, StatKind, ZoneMask};

use super::filter::{FilterOpts, ParserScope, parse_object_filter};
use crate::lexer::Token;

/// Whether these words come next, and then what's after them.
fn after<'t, 'a>(tokens: &'t [Token<'a>], words: &[&str]) -> Option<&'t [Token<'a>]> {
    let here = tokens.len() >= words.len();
    let all = || tokens.iter().zip(words).all(|(t, w)| t.eq_ci(w));
    (here && all()).then(|| &tokens[words.len()..])
}

fn extreme<'t, 'a>(tokens: &'t [Token<'a>]) -> Option<(bool, StatKind, &'t [Token<'a>])> {
    let (least, rest) = [
        ("greatest", false),
        ("highest", false),
        ("least", true),
        ("lowest", true),
    ]
    .into_iter()
    .find_map(|(w, least)| Some((least, after(tokens, &[w])?)))?;
    let (stat, rest) = [
        (&["power"][..], StatKind::Power),
        (&["toughness"], StatKind::Toughness),
        (&["mana", "value"], StatKind::ManaValue),
    ]
    .into_iter()
    .find_map(|(w, stat)| Some((stat, after(rest, w)?)))?;
    Some((least, stat, rest))
}

/// What's asked of something that is `so_far`, and how many words say so.
pub(super) fn of_all(
    tokens: &[Token<'_>],
    so_far: &ObjectFilter,
    ctx: &mut super::ParseCtx<'_>,
    scope: &dyn ParserScope,
) -> Option<(ObjectPredicate, usize)> {
    let rest = after(tokens, &["with", "the"])?;
    let (least, stat, mut rest) = extreme(rest)?;
    // "With the greatest power or tied for the greatest power": ties are in it anyway.
    for tied in [&["or", "tied", "for"][..], &["or", "is", "tied", "for"]] {
        if let Some(again) = after(rest, tied) {
            let again = after(again, &["the"]).unwrap_or(again);
            let (_, _, left) = extreme(again).filter(|(l, s, _)| (*l, *s) == (least, stat))?;
            rest = left;
        }
    }
    let used = |rest: &[Token<'_>]| tokens.len() - rest.len();
    let owns = |p: &ObjectPredicate| {
        matches!(
            p,
            ObjectPredicate::ControllerRef { .. } | ObjectPredicate::OwnerRef { .. }
        )
    };
    let Some(among) = after(rest, &["among"]) else {
        // Among all that are like it so far.
        let mut among = so_far.clone();
        let theirs = among.controller.take().is_some() || among.extra.iter().any(owns);
        among.extra.retain(|p| !owns(p));
        let of = ObjectPredicate::Most {
            stat,
            least,
            among: Box::new(among),
            theirs,
        };
        return Some((of, used(rest)));
    };
    let whose = [
        (&["they", "control"][..], ZoneMask::BATTLEFIELD),
        (&["that", "player", "controls"], ZoneMask::BATTLEFIELD),
        (&["in", "their", "hand"], ZoneMask::HAND),
        (&["in", "their", "graveyard"], ZoneMask::GRAVEYARD),
    ];
    let found = (1..among.len().min(8)).find_map(|n| {
        let it = whose
            .iter()
            .find(|(w, _)| after(&among[n..], w).is_some())?;
        Some((n, it.0.len(), it.1))
    });
    let (words, zone) = match found {
        Some((n, _, zone)) => (&among[..n], zone),
        None => (among, ZoneMask::BATTLEFIELD),
    };
    let opts = FilterOpts {
        default_zone: zone,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let before = ctx.interner.checkpoint();
    let (mut filter, n) = parse_object_filter(words, ctx, opts, scope)?;
    if found.is_some() && n != words.len() {
        ctx.interner.rollback(before);
        return None;
    }
    if filter.zones.is_empty() {
        filter.zones = zone;
    }
    let of = ObjectPredicate::Most {
        stat,
        least,
        among: Box::new(filter),
        theirs: found.is_some(),
    };
    let left = &among[n + found.map_or(0, |f| f.1)..];
    Some((of, used(left)))
}
