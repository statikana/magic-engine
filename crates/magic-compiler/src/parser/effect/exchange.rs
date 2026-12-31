//! "Exchange control of target artifact you control and target artifact an opponent controls",
//! "exchange life totals with target opponent" (CR 701.12).

use magic_ir::{Compare, CompareOp, ExchangeKind, ExchangeSpec, StatKind};

use super::*;

/// What the second target of two has to do with the first, said behind it or in the middle.
#[derive(Clone, Copy)]
enum Like {
    SharesType,
    AtMost(StatKind),
}

fn like(t: &str) -> (Option<Like>, String) {
    let all = [
        (" that shares a card type with it", Like::SharesType),
        (
            " with equal or lesser mana value",
            Like::AtMost(StatKind::ManaValue),
        ),
        (
            " with power less than or equal to that creature's power",
            Like::AtMost(StatKind::Power),
        ),
    ];
    for (words, like) in all {
        if let Some(at) = find_word_ci(t, words) {
            let rest = [&t[..at], &t[at + words.len()..]].concat();
            return (Some(like), rest);
        }
    }
    (None, t.to_string())
}

fn push(
    kind: ExchangeKind,
    one: Selector,
    other: Option<Selector>,
    span: Span,
    state: &mut ParserState<'_>,
) {
    let spec = ExchangeSpec {
        kind,
        second: other.map(Box::new),
        duration: None,
    };
    let things = kind == ExchangeKind::Control;
    state.push_step(make_step(EffectOp::Exchange { spec }, one, span), things);
}

/// "Two target creatures", "two other target creatures controlled by different players", "two target
/// permanents that share a card type".
fn two_of_a_kind(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let other = strip_prefix_word_ci(t, "two other target");
    let t = other.or_else(|| strip_prefix_word_ci(t, "two target"))?;
    let alike = strip_suffix_word_ci(t, "that share a card type");
    let t = alike.unwrap_or(t);
    let apart = strip_suffix_word_ci(t, "controlled by different players");
    let kind = apart.unwrap_or(t).replace(',', " ");
    let toks = tokenize(&kind, 0);
    let opts = FilterOpts {
        default_zone: ZoneMask::BATTLEFIELD,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let (mut filter, used) = parse_object_filter(&toks, ctx, opts, state)?;
    if used != toks.len() || toks.is_empty() {
        return None;
    }
    filter.zones = ZoneMask::BATTLEFIELD;
    if other.is_some() {
        filter.flags |= FilterFlags::OTHER;
    }
    let mut both = default_target_spec();
    both.kind = TargetKind::Object;
    both.filter = filter;
    both.different_controllers = apart.is_some();
    if alike.is_some() {
        let index = state.add_target(both.clone());
        both.other_target = true;
        both.shares_card_type_with_target = Some(index);
        let second = state.add_target(both);
        let [one, other] = [index, second].map(|index| Selector::Target { index });
        push(ExchangeKind::Control, one, Some(other), span, state);
    } else {
        (both.min, both.max) = (2, 2);
        let index = state.add_target(both);
        let both = Selector::Target { index };
        push(ExchangeKind::Control, both, None, span, state);
    }
    Some(())
}

fn control(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    if starts_with_word_ci(t, "two") {
        return two_of_a_kind(t, span, ctx, state);
    }
    let (one, other) = t.split_once(" and ")?;
    let (like, other) = like(other);
    let table = ZoneMask::BATTLEFIELD;
    let one = parse_object_selector(one.trim(), table, ctx, state)?.into_selector();
    let other = parse_object_selector(other.trim(), table, ctx, state)?.into_selector();
    if let Some(like) = like {
        let (Selector::Target { index: first }, Selector::Target { index }) = (&one, &other) else {
            return None;
        };
        let second = state.targets.get_mut(usize::from(*index))?;
        match like {
            Like::SharesType => second.shares_card_type_with_target = Some(*first),
            Like::AtMost(stat) => {
                let value = Amount::Stat {
                    of: Ref::Target { index: *first },
                    stat,
                    lki: false,
                };
                let at_most = Some(Compare {
                    op: CompareOp::Le,
                    value: Box::new(value),
                });
                match stat {
                    StatKind::Power => second.filter.power = at_most,
                    _ => second.filter.mana_value = at_most,
                }
            }
        }
    }
    push(ExchangeKind::Control, one, Some(other), span, state);
    Some(())
}

fn player(t: &str, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<Selector> {
    let all = parse_player_selector(t.trim(), ctx, state)?;
    let one = match &all {
        Selector::Player { filter } => filter.relation == PlayerRelation::You,
        _ => true,
    };
    one.then_some(all)
}

fn life(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    if eq_ci(t, "two target players exchange life totals") {
        let mut both = default_target_spec();
        both.kind = TargetKind::Player;
        both.player = Some(PlayerFilter {
            relation: PlayerRelation::Any,
        });
        (both.min, both.max) = (2, 2);
        let index = state.add_target(both);
        let both = Selector::Target { index };
        push(ExchangeKind::LifeTotals, both, None, span, state);
        return Some(());
    }
    if let Some(who) = strip_prefix_word_ci(t, "exchange life totals with") {
        let who = player(who, ctx, state)?;
        push(ExchangeKind::LifeTotals, you_sel(), Some(who), span, state);
        return Some(());
    }
    let t = strip_prefix_word_ci(t, "exchange")?;
    let (one, other) = t.split_once(" life total with ")?;
    let one = if eq_ci(one, "your") {
        you_sel()
    } else {
        player(one.strip_suffix("'s")?, ctx, state)?
    };
    let (kind, other) = if let Some(who) = other.strip_suffix("'s life total") {
        (ExchangeKind::LifeTotals, player(who, ctx, state)?)
    } else {
        let (what, kind) = [
            (other.strip_suffix("'s power"), ExchangeKind::LifeAndPower),
            (
                other.strip_suffix("'s toughness"),
                ExchangeKind::LifeAndToughness,
            ),
        ]
        .into_iter()
        .find_map(|(what, kind)| Some((what?, kind)))?;
        let what = parse_object_selector(what, ZoneMask::BATTLEFIELD, ctx, state)?;
        (kind, what.into_selector())
    };
    push(kind, one, Some(other), span, state);
    Some(())
}

/// "You and that opponent each gain control of all creatures the other controls until end of turn."
fn all_creatures(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let (t, duration) = parse_duration_suffix(t);
    let who = strip_prefix_word_ci(t, "you and")?;
    let who = strip_suffix_word_ci(who, "each gain control of all creatures the other controls")?;
    let who = player(who, ctx, state)?;
    let name = state.alloc_bind_name("b");
    let at = state.steps.len();
    push(
        ExchangeKind::SwapAllControlledCreatures,
        you_sel(),
        Some(who),
        span,
        state,
    );
    let step = state.steps.last_mut()?;
    step.bind_as = Some(name.clone());
    if let EffectOp::Exchange { spec } = &mut step.op {
        spec.duration = duration;
    }
    state.set_last(Some((Ref::Binding { name }, at)));
    Some(())
}

pub(super) fn clause(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = trim_trailing_period(t);
    let mark = state.mark(ctx);
    let read = match strip_prefix_word_ci(t, "exchange control of") {
        Some(rest) => control(rest, span, ctx, state),
        None if starts_with_word_ci(t, "you") => all_creatures(t, span, ctx, state),
        None => life(t, span, ctx, state),
    };
    if read.is_none() {
        state.rollback(mark, ctx);
    }
    read.is_some()
}

/// "This ability still resolves if its target becomes illegal."
pub(super) fn resolves_anyway(t: &str, span: Span, state: &mut ParserState<'_>) -> bool {
    let says = "this ability still resolves if its target becomes illegal";
    if !eq_ci(trim_trailing_period(t), says) || state.steps.is_empty() {
        return false;
    }
    let step = make_step(EffectOp::ResolvesAnyway, Selector::None, span);
    state.push_step(step, false);
    true
}
