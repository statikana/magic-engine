//! "As you cast this spell": what has to be known later of that moment.

use magic_ir::{Amount, Condition};

use super::ParseCtx;
use super::filter::ParserScope;
use super::value::{parse_amount, parse_condition};
use crate::lexer::{Token, TokenKind};

/// Where "as you cast this spell" starts, and where it ends.
fn moment(tokens: &[Token<'_>]) -> Option<(usize, usize)> {
    let at = |i: usize, words: &[&str]| {
        let here = tokens.get(i..i + words.len());
        here.is_some_and(|h| h.iter().zip(words).all(|(t, w)| t.eq_ci(w)))
    };
    (1..tokens.len()).find_map(|i| {
        if at(i, &["as", "you", "activate", "this", "ability"]) {
            return Some((i, i + 5));
        }
        let cast = at(i, &["as", "you", "cast"]);
        let it = || {
            let t = tokens.get(i + 3);
            t.is_some_and(|t| matches!(t.kind, TokenKind::SelfRef))
        };
        match () {
            () if cast && it() => Some((i, i + 4)),
            () if cast && at(i + 3, &["this", "spell"]) => Some((i, i + 5)),
            () => None,
        }
    })
}

/// "Creatures you controlled": said of then, so that's what they control.
fn said_now<'a>(tokens: &[Token<'a>]) -> Vec<Token<'a>> {
    let mut out = tokens.to_vec();
    for t in out.iter_mut().filter(|t| t.eq_ci("controlled")) {
        t.raw = "control";
        t.kind = TokenKind::Word("control");
    }
    out
}

/// "The greatest power among creatures you controlled as you cast this spell".
pub(super) fn amount(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    let (start, end) = moment(tokens)?;
    let before = ctx.interner.checkpoint();
    let targets = scope.prior_targets_len();
    match parse_amount(&said_now(&tokens[..start]), ctx, scope) {
        Some((of, used)) if used == start => Some((Amount::AsCast { of: Box::new(of) }, end)),
        _ => {
            scope.truncate_targets(targets);
            ctx.interner.rollback(before);
            None
        }
    }
}

/// "You revealed a Dragon card or controlled a Dragon as you cast this spell".
pub(super) fn condition(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Condition, usize)> {
    let (start, end) = moment(tokens)?;
    let skip = usize::from(tokens[0].eq_ci("if"));
    let said = &tokens[skip..start];
    let word = |i: usize, w: &str| said.get(i).is_some_and(|t| t.eq_ci(w));
    word(0, "you").then_some(())?;
    // That card was shown to pay an additional cost, and there's only one such cost.
    let shown = (word(1, "revealed") && (word(2, "a") || word(2, "an")))
        .then(|| said.iter().take(6).position(|t| t.eq_ci("card")))
        .flatten();
    let paid = Condition::AdditionalCostPaid { mana_cost: None };
    // And it's the same kind of thing: "a Dragon card", "a Dragon".
    let same = |at: usize| {
        let (shown, had) = (&said[3..at], said.get(at + 4..).unwrap_or_default());
        shown.len() == had.len() && shown.iter().zip(had).all(|(a, b)| a.eq_ci(b.raw))
    };
    let rest = match shown {
        Some(at) if word(at + 1, "or") && word(at + 2, "controlled") && same(at) => &said[at + 2..],
        Some(_) => return None,
        None if word(1, "controlled") => &said[1..],
        None => return None,
    };
    let mut then = vec![said[0].clone()];
    then.extend(said_now(rest));
    let before = ctx.interner.checkpoint();
    let targets = scope.prior_targets_len();
    let (of, used) = parse_condition(&then, ctx, scope)?;
    if used != then.len() {
        scope.truncate_targets(targets);
        ctx.interner.rollback(before);
        return None;
    }
    let had = Condition::AsCast { of: Box::new(of) };
    let all = match shown {
        Some(_) => Condition::Or {
            of: vec![paid, had],
        },
        None => had,
    };
    Some((all, end))
}
