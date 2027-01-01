//! What has a creature type in common: with it, with a creature you control, or with each other.

use magic_ir::{
    Amount, CompareOp, Condition, ObjectFilter, ObjectPredicate, Ref, RelativeControl, Shared,
    ZoneMask,
};

use super::ParseCtx;
use super::filter::{CursorExt, FilterOpts, NullScope, ParserScope, parse_object_filter};
use super::it::{Need, Noun, Word};
use super::value::{is_self_noun, parse_compared_with, parse_small_number};
use crate::lexer::{Token, TokenCursor, TokenKind};

fn what(c: &mut TokenCursor<'_>, many: bool) -> Option<Shared> {
    if c.eat_ci("color") {
        return Some(Shared::Color);
    }
    let what = match () {
        () if c.eat_ci("creature") => Shared::CreatureType,
        () if c.eat_ci("card") => Shared::CardType,
        () => return None,
    };
    (c.eat_ci("type") || (many && c.eat_ci("types"))).then_some(what)
}

/// "A creature type", "at least one creature type"; or "no creature types".
fn one(c: &mut TokenCursor<'_>) -> Option<(Shared, bool)> {
    if c.eat_ci("no") {
        return Some((what(c, true)?, true));
    }
    (c.eat_ci("a") || c.eat_words(&["at", "least", "one"])).then_some(())?;
    Some((what(c, false)?, false))
}

/// "[That] shares a creature type with it", "doesn't share a creature type with a creature you control".
fn with(
    c: &mut TokenCursor<'_>,
    ctx: &mut ParseCtx<'_>,
    scope: &dyn ParserScope,
) -> Option<ObjectPredicate> {
    let negative = c.eat_ci("doesn't") || c.eat_ci("don't");
    (c.eat_ci("shares") || c.eat_ci("share")).then_some(())?;
    let (what, none) = one(c)?;
    c.eat_ci("with").then_some(())?;
    let with_it = c.try_parse(|c| parse_compared_with(c, scope));
    let all = match with_it {
        Some(of) => vec![ObjectPredicate::SharesWith { what, of }],
        None => {
            let mut all = Vec::new();
            while let Some(with) = c.try_parse(|c| {
                if !all.is_empty() {
                    c.eat_ci("or").then_some(())?;
                }
                let _ = c.eat_ci("a") || c.eat_ci("an");
                let mark = ctx.interner.checkpoint();
                let options = FilterOpts {
                    default_zone: ZoneMask::BATTLEFIELD,
                    ..Default::default()
                };
                let Some((with, n)) = parse_object_filter(c.remaining(), ctx, options, &NullScope)
                else {
                    ctx.interner.rollback(mark);
                    return None;
                };
                (0..n).for_each(|_| {
                    c.bump();
                });
                Some(Box::new(with))
            }) {
                all.push(ObjectPredicate::SharesWithAny { what, with });
            }
            all
        }
    };
    let like = |p: &ObjectPredicate| ObjectFilter {
        extra: vec![p.clone()],
        ..ObjectFilter::default()
    };
    let filters = || all.iter().map(like).collect();
    match all.len() {
        0 => None,
        _ if negative || none => Some(ObjectPredicate::NoneOf { filters: filters() }),
        1 => all.first().cloned(),
        _ => Some(ObjectPredicate::AnyOf { filters: filters() }),
    }
}

pub(super) fn that_shares(
    c: &mut TokenCursor<'_>,
    ctx: &mut ParseCtx<'_>,
    scope: &dyn ParserScope,
) -> Option<ObjectPredicate> {
    c.eat_ci("that").then_some(())?;
    with(c, ctx, scope)
}

/// "[Two target creatures] that share a creature type": with each other.
pub(super) fn each_other(c: &mut TokenCursor<'_>) -> Option<Shared> {
    (c.eat_words(&["that", "share"])).then_some(())?;
    let (what, none) = one(c)?;
    (!none && !c.peek().is_some_and(|t| t.eq_ci("with"))).then_some(what)
}

/// "It shares a creature type with ~", "you control three or more creatures that share a creature type".
pub(super) fn condition(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Condition, usize)> {
    let mut c = TokenCursor::new(tokens);
    if c.eat_words(&["you", "control"]) {
        let at_least = c.eat_words(&["at", "least"]);
        let n = parse_small_number(c.bump()?.raw)?;
        (at_least || c.eat_words(&["or", "more"])).then_some(())?;
        let (mut filter, what) = sharing(&mut c, ctx, scope, |c| {
            let names = c.eat_words(&["with", "different", "names"]);
            names.then_some(None).or_else(|| each_other(c).map(Some))
        })?;
        filter.controller = Some(RelativeControl::You);
        let filter = Box::new(filter);
        let most = match what {
            Some(what) => Amount::MostSharing { what, filter },
            None => Amount::DistinctNamesCount { of: filter },
        };
        let enough = Condition::Compare {
            left: Box::new(most),
            op: CompareOp::Ge,
            right: Box::new(Amount::Const { n }),
        };
        return Some((enough, c.pos()));
    }
    let it = match c.peek()? {
        t if matches!(t.kind, TokenKind::SelfRef) => {
            c.bump();
            Ref::SelfObj
        }
        t if t.eq_ci("it") => {
            c.bump();
            scope.meant(Word::It, Need::Nothing)?
        }
        t if t.eq_ci("that") => {
            c.bump();
            let noun = c.peek().filter(|t| is_self_noun(t.raw))?.raw;
            c.bump();
            scope.meant(Word::That(Noun::of(noun)), Need::Nothing)?
        }
        _ => return None,
    };
    let shares = with(&mut c, ctx, scope)?;
    // "If it shares a color with that permanent", with only one thing those words can mean.
    if matches!(&shares, ObjectPredicate::SharesWith { of, .. } if *of == it) {
        return None;
    }
    let filter = ObjectFilter {
        extra: vec![shares],
        ..ObjectFilter::default()
    };
    let is = Condition::MatchesFilter {
        target: Some(it),
        filter: Box::new(filter),
        any: false,
    };
    Some((is, c.pos()))
}

/// These, up to what says what they share.
fn sharing<T>(
    c: &mut TokenCursor<'_>,
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
    then: impl Fn(&mut TokenCursor<'_>) -> Option<T>,
) -> Option<(ObjectFilter, T)> {
    let mark = ctx.interner.checkpoint();
    let options = FilterOpts {
        default_zone: ZoneMask::BATTLEFIELD,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let found = c.try_parse(|c| {
        let (filter, n) = parse_object_filter(c.remaining(), ctx, options, scope)?;
        (0..n).for_each(|_| {
            c.bump();
        });
        Some((filter, then(c)?))
    });
    if found.is_none() {
        ctx.interner.rollback(mark);
    }
    found
}

/// "The greatest number of creatures you control that have a creature type in common".
pub(super) fn most(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    let mut c = TokenCursor::new(tokens);
    let _ = c.eat_ci("the");
    c.eat_words(&["greatest", "number", "of"]).then_some(())?;
    let in_common = |c: &mut TokenCursor<'_>| {
        c.eat_words(&["that", "have"]).then_some(())?;
        let (what, none) = one(c)?;
        (!none && c.eat_words(&["in", "common"])).then_some(what)
    };
    let (filter, what) = sharing(&mut c, ctx, scope, in_common)?;
    let filter = Box::new(filter);
    Some((Amount::MostSharing { what, filter }, c.pos()))
}
