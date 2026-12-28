//! "Distribute three +1/+1 counters among one, two, or three target creatures you control": like
//! damage "divided as you choose", at least one for each target (CR 601.2d).

use super::*;

pub(super) fn parse(
    text: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let (text, x) = match split_where_x_is(text) {
        Some((text, x)) => (text, Some(parse_amount_str(x, ctx, state)?)),
        None => (text, None),
    };
    let text = strip_prefix_word_ci(text, "distribute")?;
    let at = find_word_ci(text, " among ")?;
    let (counters, among) = (&text[..at], text[at + " among ".len()..].trim());
    let counters = strip_suffix_word_ci(counters, "counters")
        .or_else(|| strip_suffix_word_ci(counters, "counter"))?;
    let (how_many, kind) = counters.trim().rsplit_once(' ')?;
    // Others that change power and toughness don't exist in play: "-2/-1".
    if kind.contains('/') && !matches!(kind, "+1/+1" | "-1/-1") {
        return None;
    }
    let mut how_many = parse_amount_str(how_many.trim(), ctx, state)?;
    if let (Amount::X, Some(x)) = (&how_many, x) {
        how_many = x;
    }
    let tokens = tokenize(among, 0);
    let (mut targets, used) = parse_target_spec(&tokens, ctx, state)?;
    if used != tokens.len() {
        return None;
    }
    targets.divide_total = Some(Box::new(how_many.clone()));
    let index = state.add_target(targets);
    let op = EffectOp::PutCounters {
        counter: Some(ctx.interner.intern_counter(kind)),
        multi_counters: Vec::new(),
        select: SelectionMod::default(),
        divided: true,
        allow_exile_counters: false,
        remove_instead_of_add: false,
        copy_counters_from: None,
        choose_counter_on_subject_and_add_one: false,
        conditional_counter_on_type: None,
        cast_bolas_bonus_loyalty: false,
    };
    let mut step = make_step(op, Selector::Target { index }, span);
    step.amount = Some(Box::new(how_many));
    state.push_step(step, true);
    Some(())
}
