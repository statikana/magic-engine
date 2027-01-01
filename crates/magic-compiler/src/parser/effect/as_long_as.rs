//! "That land is an Island for as long as it has a flood counter on it", and the same the other way
//! around: "For as long as that creature has a bounty counter on it, it has …".

use super::*;

/// What's true, and while which counter is there.
fn said(t: &str) -> Option<(&str, &str)> {
    let t = trim_trailing_period(t.trim());
    if let Some(rest) = strip_prefix_word_ci(t, "for as long as") {
        let (head, what) = split_at_top_level_comma(rest)?;
        let it = ["that creature has ", "that land has ", "it has "];
        let counter = it.iter().find_map(|it| strip_prefix_ci(head, it))?;
        return Some((what.trim(), one_counter(counter)?));
    }
    let end = find_word_ci(t, "for as long as it has ")?;
    let counter = &t[end + "for as long as it has ".len()..];
    Some((t[..end].trim(), one_counter(counter)?))
}

/// "A flood counter on it".
fn one_counter(text: &str) -> Option<&str> {
    let text = strip_prefix_word_ci(text, "a").or_else(|| strip_prefix_word_ci(text, "an"))?;
    let kind = strip_suffix_word_ci(text.trim(), "counter on it")?.trim();
    (!kind.is_empty() && !kind.contains(' ')).then_some(kind)
}

/// "That land is an Island": what's true for a while is what it becomes, or gains.
fn in_other_words(what: &str) -> Vec<String> {
    let mut all = vec![what.to_string()];
    for (is, becomes) in [
        ("it's ", "it becomes "),
        ("that creature is ", "that creature becomes "),
        ("that land is ", "that land becomes "),
        ("each of those lands is ", "each of those lands becomes "),
        ("it has ", "it gains "),
        ("that creature has ", "that creature gains "),
        (
            "each of those creatures has ",
            "each of those creatures gains ",
        ),
    ] {
        if let Some(rest) = strip_prefix_ci(what, is) {
            all.push(format!("{becomes}{rest}"));
        }
    }
    all
}

/// Only these begin something that lasts, and that the engine can end for one of them.
fn lasts(op: &EffectOp) -> bool {
    matches!(
        op,
        EffectOp::Animate { .. }
            | EffectOp::Grant { .. }
            | EffectOp::GainControl { .. }
            | EffectOp::CombatRestriction { .. }
            | EffectOp::GiveRule { .. }
    )
}

pub(super) fn it_has(
    text: &str,
    offset: u32,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let Some((what, kind)) = said(text) else {
        return false;
    };
    let span = Span {
        start: offset,
        end: offset + text.len() as u32,
    };
    let op = |counter| make_step(EffectOp::AsLongAsItHas { counter }, Selector::None, span);
    for what in in_other_words(what) {
        let mark = state.mark(ctx);
        let counter = ctx.interner.intern_counter(kind);
        state.push_step(op(Some(counter)), false);
        let from = state.steps.len();
        // How long that really is, the steps around it say.
        let what = format!("{what} until end of turn");
        if parse_clauses_into_depth(&what, offset, 0, ctx, state)
            && state.steps.len() > from
            && state.steps[from..].iter().all(|s| lasts(&s.op))
        {
            state.push_step(op(None), false);
            return true;
        }
        state.rollback(mark, ctx);
    }
    false
}
