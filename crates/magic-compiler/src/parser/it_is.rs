//! What's asked about one thing: "if that creature has flying", "if the sacrificed creature was
//! legendary", "if it had no +1/+1 counters on it". The same words describe a thing anywhere else, as in
//! "a creature with flying", "a legendary creature", so that's what is read.

use magic_ir::{Condition, ObjectFilter, Ref};

use super::ParseCtx;
use super::filter::{FilterOpts, ParserScope, parse_object_filter};
use super::it::{Need, Noun, Word};
use super::static_def::{strip_prefix_ci, strip_suffix_ci};
use crate::lexer::tokenize;

/// The first word, and the rest.
fn word(text: &str) -> Option<(&str, &str)> {
    let (word, rest) = text.trim_start().split_once(' ')?;
    Some((word, rest.trim_start()))
}

/// "That creature", "enchanted land", "~".
fn one<'t>(text: &'t str, scope: &dyn ParserScope) -> Option<(Ref, &'t str)> {
    let (first, rest) = word(text)?;
    let noun = |rest: &'t str| {
        let (noun, rest) = word(rest)?;
        let of = match noun.to_ascii_lowercase().as_str() {
            "target" => Noun::Other,
            _ => Some(Noun::of(noun)).filter(|n| *n != Noun::Other)?,
        };
        Some((of, rest))
    };
    let said = |word| scope.meant(word, Need::Nothing);
    match first.to_ascii_lowercase().as_str() {
        "~" => Some((Ref::SelfObj, rest)),
        "it" => Some((said(Word::It)?, rest)),
        "that" => {
            let (noun, rest) = noun(rest)?;
            Some((said(Word::That(noun))?, rest))
        }
        "the" => {
            if let Some(rest) = strip_prefix_ci(rest, "sacrificed ") {
                let (_, rest) = noun(rest)?;
                return Some((Ref::Sacrificed, rest));
            }
            let rest = strip_prefix_ci(rest, "token ")?;
            Some((said(Word::That(Noun::Token))?, rest))
        }
        "enchanted" | "equipped" => {
            let (_, rest) = noun(rest)?;
            Some((Ref::AttachedTo, rest))
        }
        _ => None,
    }
}

/// How one says a thing that's so: "a creature with flying", "a legendary creature". And whether it's
/// asked if it isn't.
struct Like {
    said: String,
    /// "Creature" is only there to be able to say it.
    anything: bool,
    not: bool,
}

fn like(text: &str) -> Option<Like> {
    let verbs = [
        ("doesn't have ", true, true),
        ("didn't have ", true, true),
        ("has ", true, false),
        ("had ", true, false),
        ("isn't ", false, true),
        ("wasn't ", false, true),
        ("is not ", false, true),
        ("is ", false, false),
        ("was ", false, false),
    ];
    // "It didn't attack this turn".
    if strip_suffix_ci(text, " this turn").is_some() {
        let did = ["attacked", "blocked", "dealt", "entered"];
        let didnt = [
            ("didn't attack ", "attacked "),
            ("didn't block ", "blocked "),
        ];
        let said = |what: &str| format!("creature that {what}");
        if did.iter().any(|d| strip_prefix_ci(text, d).is_some()) {
            return Some(Like {
                said: said(text),
                anything: true,
                not: false,
            });
        }
        for (no, yes) in didnt {
            if let Some(rest) = strip_prefix_ci(text, no) {
                return Some(Like {
                    said: said(&format!("{yes}{rest}")),
                    anything: true,
                    not: true,
                });
            }
        }
    }
    let found = verbs
        .iter()
        .find_map(|(verb, has, not)| Some((strip_prefix_ci(text, verb)?, *has, *not)));
    let (what, has, mut not) = found?;
    let what = what.replace(" and/or ", " or ");
    // "It was dealt damage this turn".
    if !has && strip_suffix_ci(&what, " this turn").is_some() {
        return Some(Like {
            said: format!("creature that was {what}"),
            anything: true,
            not,
        });
    }
    let anything = |said, not| Like {
        said,
        anything: true,
        not,
    };
    if !has {
        let one = ["a ", "an "].iter().find_map(|a| strip_prefix_ci(&what, a));
        let other = strip_prefix_ci(&what, "another ").map(|_| what.as_str());
        if let Some(said) = one.or(other) {
            return Some(Like {
                said: said.to_string(),
                anything: false,
                not,
            });
        }
        return Some(anything(format!("{what} creature"), not));
    }
    // "No oil counters on it": not one with an oil counter on it.
    if let Some(none) = strip_prefix_ci(&what, "no ")
        && let Some(kind) = strip_suffix_ci(none, "counters on it")
    {
        not = !not;
        let kind = kind.trim();
        let counter = match kind {
            "" => "a counter".to_string(),
            kind => format!("a {kind} counter"),
        };
        return Some(anything(format!("creature with {counter} on it"), not));
    }
    Some(anything(format!("creature with {what}"), not))
}

pub(super) fn condition(
    text: &str,
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<Condition> {
    let text = text.trim().trim_end_matches('.');
    let (of, rest) = one(text, scope)?;
    let like = like(rest)?;
    let tokens = tokenize(&like.said, 0);
    let mark = ctx.interner.checkpoint();
    let options = FilterOpts::default();
    let read = parse_object_filter(&tokens, ctx, options, scope);
    let Some((mut filter, _)) = read.filter(|(_, used)| *used == tokens.len()) else {
        ctx.interner.rollback(mark);
        return None;
    };
    if like.anything {
        filter.types_any = magic_ir::CardTypeMask::empty();
    }
    filter.zones = magic_ir::ZoneMask::empty();
    if filter == ObjectFilter::default() {
        ctx.interner.rollback(mark);
        return None;
    }
    let is = Condition::MatchesFilter {
        target: Some(of),
        filter: Box::new(filter),
        any: false,
    };
    Some(match like.not {
        true => Condition::Not { of: Box::new(is) },
        false => is,
    })
}
