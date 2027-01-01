//! "Whenever you cast a creature spell, that creature enters with an additional +1/+1 counter on it",
//! "return that card to the battlefield. If it enters as a creature, it enters with …".

use super::*;
use crate::parser::static_def::enters_with::{self, Entering, Reads};
use magic_ir::EntersWith;

const KINDS: [&str; 6] = [
    "creature",
    "artifact",
    "artifact creature",
    "planeswalker",
    "permanent",
    "card",
];

/// Amounts are known when it's said, and what it is only as it enters.
struct Said<'a, 'b>(&'a mut ParserState<'b>);

impl Reads for Said<'_, '_> {
    fn amount(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Amount> {
        parse_amount_str(t, ctx, self.0)
    }

    fn condition(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
        as_it_is(t, ctx)
    }
}

fn as_it_is(t: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
    parse_condition_str(t, ctx, &mut Entering(Ref::Affected))
}

/// "If it enters as a creature, it …", "if a Hero enters this way, it …": what it has to be.
fn only_if(t: &str) -> Option<(String, &str)> {
    let (what, rest) = strip_prefix_ci(t, "if ")?.split_once(", ")?;
    let kind = strip_prefix_ci(what, "it enters as ")
        .or_else(|| strip_suffix_ci(what, " enters this way"))?;
    Some((format!("it's {kind}"), rest))
}

fn puts_onto_the_battlefield(step: &EffectStep) -> bool {
    matches!(
        &step.op,
        EffectOp::Move {
            to: None | Some(Zone::Battlefield),
            ..
        }
    )
}

pub(super) fn it_enters_with(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    // "It enters with an additional +1/+1 counter on it and gains hexproof until your next turn".
    if let Some((with, gains)) = t.split_once(" on it and gains ") {
        let mark = state.mark(ctx);
        let gains = format!("it gains {gains}");
        if it_enters_with(&format!("{with} on it"), span, ctx, state)
            && parse_damage_or_object_predicate(&gains, span, ctx, state)
        {
            return true;
        }
        state.rollback(mark, ctx);
    }
    let (only, said) = match only_if(t) {
        Some((only, rest)) => (Some(only), rest),
        None => (None, t),
    };
    let Some(at) = find_word_ci(said, " enters with ") else {
        return false;
    };
    let who = said[..at].trim();
    let it = ["it", "each of them"].iter().any(|w| eq_ci(who, w))
        || strip_prefix_ci(who, "that ")
            .is_some_and(|what| KINDS.iter().any(|kind| eq_ci(what, kind)));
    if !it {
        return false;
    }
    let mark = state.mark(ctx);
    let Some(step) = read(&said[at + " enters with ".len()..], only, span, ctx, state) else {
        state.rollback(mark, ctx);
        return false;
    };
    // "At the beginning of the next end step, return that card …": then, and not now.
    if let Some(EffectOp::DelayedTrigger {
        delayed: Some(later),
        ..
    }) = state.steps.last_mut().map(|s| &mut s.op)
        && let Some(moved) = later
            .effect
            .iter()
            .rev()
            .find(|s| puts_onto_the_battlefield(s))
    {
        let subject = moved.subject.clone();
        later.effect.push(EffectStep { subject, ..step });
        return true;
    }
    if state.steps.iter().any(puts_onto_the_battlefield) {
        let before = state.steps.len();
        let them = if eq_ci(who, "each of them") {
            "each of them"
        } else {
            "it"
        };
        let put = format!("put a +1/+1 counter on {them}");
        if parse_put_clause(&put, span, ctx, state) && state.steps.len() == before + 1 {
            let subject = state.steps[before].subject.clone();
            state.steps[before] = EffectStep { subject, ..step };
            return true;
        }
        state.rollback(mark, ctx);
        return false;
    }
    let cast = state
        .trigger
        .map_or(state.steps.is_empty(), |t| t.event == EventKind::Cast);
    if !state.in_trigger_context() || !cast {
        state.rollback(mark, ctx);
        return false;
    }
    state.push_step(step, false);
    true
}

fn read(
    with: &str,
    only: Option<String>,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<EffectStep> {
    let only = match only {
        Some(only) => Some(Box::new(as_it_is(&only, ctx)?)),
        None => None,
    };
    let read = enters_with::read(with, &mut Said(state), ctx)?;
    if read.choice.is_some() {
        return None;
    }
    let mut with: Vec<EntersWith> = read.with;
    for w in &mut with {
        match (&w.when, &only) {
            (None, Some(_)) => w.when.clone_from(&only),
            (Some(_), Some(_)) => return None,
            _ => {}
        }
    }
    Some(make_step(
        EffectOp::EntersWith { with },
        Selector::EventObject,
        span,
    ))
}
