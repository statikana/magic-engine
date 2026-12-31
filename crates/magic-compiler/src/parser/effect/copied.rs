//! "Exile target instant or sorcery card from your graveyard. Copy it. You may cast the copy without
//! paying its mana cost." A copy of a card that can be cast (CR 707.12), not one of a spell.
//!
//! Only the last sentence says which of the two it is. So before anything is read, "copy it" becomes
//! "create a castable copy of it" in the sentences before that one.

use super::*;
use crate::parser::static_def::find_ci;

const MAKE: &str = "create a castable copy of";
/// What the copies are called in the steps.
pub(super) const COPIES: &str = "copies";

/// Where the word is that says to copy, as something to do.
fn verb(text: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = find_word_ci(&text[from..], "copy").map(|n| n + from) {
        let before = text[..at].trim_end();
        let word = before.rsplit(' ').next().unwrap_or_default();
        let is_a_thing = ["the", "a", "that", "or"].iter().any(|w| eq_ci(word, w));
        let of_something = text[at + 4..].starts_with(' ');
        if !is_a_thing && of_something {
            return Some(at);
        }
        from = at + 4;
    }
    None
}

fn casts_it(text: &str) -> bool {
    let words = ["may cast the copy", "may cast the copies"];
    words.iter().any(|w| contains_word_ci(text, w))
}

/// The same sentences, with nothing left that could be about a spell. `None` if they aren't about this.
pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let casts = sentences.iter().rposition(|s| casts_it(&s.text))?;
    let mut all: Vec<NormalizedSentence> = Vec::with_capacity(sentences.len() + 1);
    let mut any = false;
    let mut push = |text: String, of: &NormalizedSentence| {
        let mut s = of.clone();
        s.text = text;
        all.push(s);
    };
    let mut skip = false;
    for (i, s) in sentences.iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        let Some(at) = (i <= casts).then(|| verb(&s.text)).flatten() else {
            push(s.text.clone(), s);
            continue;
        };
        any = true;
        let (before, after) = (&s.text[..at], &s.text[at + "copy".len()..]);
        // "For each card exiled this way, copy it, and you may cast the copy": all of them, and then each
        // of the copies or not (CR 707.12a).
        if eq_ci(before.trim(), "for each card exiled this way,")
            && let Some(cast) = strip_prefix_ci(after, " it, and ")
        {
            push(format!("{MAKE} those cards."), s);
            let cast = cast.replace("the copy", "the copies");
            let cast = cast.replace("its mana cost", "their mana costs");
            push(cast, s);
            continue;
        }
        let next = sentences.get(i + 1);
        // "Whenever ... this turn, copy the exiled card. You may cast the copy": each time.
        if starts_with_word_ci(before, "whenever")
            && let Some(next) = next.filter(|n| starts_with_word_ci(&n.text, "you may cast the"))
        {
            let copied = trim_trailing_period(after);
            push(format!("{before}{MAKE}{copied}, then {}", next.text), s);
            skip = true;
            continue;
        }
        // "Choose an instant or sorcery card exiled this way and copy it three times."
        if let Some(what) = strip_prefix_word_ci(before.trim_end(), "choose")
            && let Some(one) = strip_suffix_word_ci(what, "exiled this way and")
            && let Some(times) = strip_prefix_word_ci(after.trim_start(), "it")
        {
            push(format!("{MAKE} {one} exiled this way {}", times.trim()), s);
            continue;
        }
        let in_one = [", then you may cast the ", " and you may cast the "]
            .iter()
            .find_map(|w| find_ci(after, w).map(|n| (n, w)));
        // "You may copy it. If you do, you may cast the copy" is one thing to decide.
        let twice = next.is_some_and(|n| starts_with_ci(&n.text, "if you do, you may cast the "));
        let before = strip_suffix_ci(before, "you may ")
            .filter(|_| twice)
            .unwrap_or(before);
        match in_one {
            Some((n, w)) => {
                push(format!("{before}{MAKE}{}.", &after[..n]), s);
                let cast = w.trim_start_matches([',', ' ']);
                let cast = cast.trim_start_matches("then ").trim_start_matches("and ");
                push(format!("{cast}{}", &after[n + w.len()..]), s);
            }
            None => push(format!("{before}{MAKE}{after}"), s),
        }
    }
    let made: Vec<usize> = (1..all.len())
        .filter(|&i| contains_word_ci(&all[i - 1].text, MAKE))
        .collect();
    for i in made {
        if let Some(cast) = strip_prefix_ci(&all[i].text, "if you do, you may cast the ")
            && !contains_word_ci(&all[i - 1].text, "you may")
        {
            all[i].text = format!("you may cast the {cast}");
        }
    }
    any.then_some(all)
}

/// "That card three times": what, and how often.
fn times<'t>(
    t: &'t str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> (&'t str, Option<Amount>) {
    for (word, n) in [(" twice", 2), (" once", 1)] {
        if let Some(what) = strip_suffix_ci(t, word) {
            return (what, Some(Amount::Const { n }));
        }
    }
    if let Some(what) = strip_suffix_ci(t, " times")
        && let Some((what, n)) = what.rsplit_once(' ')
        && let Some(n) = parse_amount_str(n, ctx, state)
    {
        return (what, Some(n));
    }
    (t, None)
}

/// "Create a castable copy of it", and nothing else.
pub(super) fn makes_one(t: &str) -> bool {
    strip_prefix_word_ci(trim_trailing_period(t), MAKE).is_some_and(|what| eq_ci(what.trim(), "it"))
}

/// One of these at random.
pub(super) fn any_of(
    these: Selector,
    only_if: Option<Condition>,
    span: Span,
    state: &mut ParserState<'_>,
) {
    let select = SelectionMod {
        at_random: true,
        ..Default::default()
    };
    let mut step = make_step(EffectOp::CopyCards { select }, these, span);
    if let Some(condition) = only_if {
        attach_gate_condition(&mut step.gate, condition);
    }
    made(step, state);
}

fn made(mut step: EffectStep, state: &mut ParserState<'_>) {
    step.bind_as = Some(COPIES.to_string());
    state.push_step(step, false);
    let of = Ref::Binding {
        name: COPIES.to_string(),
    };
    state.set_last(Some((of, state.steps.len() - 1)));
}

pub(super) fn copy(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let Some(rest) = strip_prefix_word_ci(t, MAKE) else {
        return false;
    };
    let mark = state.mark(ctx);
    let (what, times) = times(rest.trim(), ctx, state);
    let (what, at_random) = match strip_suffix_word_ci(what, "at random") {
        Some(what) => (what, true),
        None => (what, false),
    };
    let one = ["a ", "an "].iter().any(|a| starts_with_ci(what, a));
    let mut filter = None;
    let cards = if let Some(kind) = strip_suffix_word_ci(what, "exiled this way").filter(|_| one) {
        let exiled = |s: &&EffectStep| matches!(s.op, EffectOp::Exile { .. });
        let at = state.steps.iter().rposition(|s| exiled(&s));
        let kind = kind.split_once(' ').map_or("", |(_, kind)| kind);
        let words = tokenize(kind, 0);
        let opts = FilterOpts {
            default_zone: ZoneMask::EXILE,
            allow_plural_and_disjunction: true,
            strip_trailing_card: true,
            ..Default::default()
        };
        let which = parse_object_filter(&words, ctx, opts, state);
        let which = which.filter(|(_, used)| *used == words.len());
        at.zip(which).map(|(at, (which, _))| {
            filter = Some(Box::new(which));
            let name = match state.steps[at].bind_as.clone() {
                Some(name) => name,
                None => state.alloc_bind_name("exiled"),
            };
            state.steps[at].bind_as = Some(name.clone());
            Selector::Binding { name }
        })
    } else if eq_ci(what, "the exiled card") {
        Some(match it::exiled_card(state) {
            Ref::LinkedExile => Selector::All {
                filter: Box::new(ObjectFilter {
                    zones: ZoneMask::EXILE,
                    extra: vec![ObjectPredicate::ExiledWithSelf],
                    ..Default::default()
                }),
            },
            of => ref_to_selector(&of),
        })
    } else {
        parse_object_selector(what, ZoneMask::EXILE, ctx, state).map(ParsedObj::into_selector)
    };
    let Some(cards) = cards else {
        state.rollback(mark, ctx);
        return false;
    };
    let select = SelectionMod {
        choice_count: (one || at_random).then(|| Box::new(Amount::Const { n: 1 })),
        at_random,
        filter,
        ..Default::default()
    };
    let mut step = make_step(EffectOp::CopyCards { select }, cards, span);
    step.amount = times.map(Box::new);
    made(step, state);
    true
}

/// "You may cast the copies without paying their mana costs."
pub(super) fn cast(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let made = |s: &EffectStep| matches!(s.op, EffectOp::CopyCards { .. });
    if !state.steps.iter().any(made) {
        return false;
    }
    let Some(t) = strip_prefix_word_ci(t, "you may cast") else {
        return false;
    };
    let (most, t) = match strip_prefix_word_ci(t, "up to") {
        Some(rest) => {
            let word = rest.split(' ').next().unwrap_or_default();
            let n = parse_small_number(word).and_then(|n| u16::try_from(n).ok());
            (n, strip_prefix_ci(rest[word.len()..].trim_start(), "of "))
        }
        None => (None, Some(t)),
    };
    let Some(t) = t else { return false };
    let (each, how) = if let Some(how) = strip_prefix_word_ci(t, "the copies") {
        (most.unwrap_or(u16::MAX), how)
    } else if let Some(how) = strip_prefix_word_ci(t, "the copy") {
        (1, how)
    } else {
        return false;
    };
    let how = how.trim();
    let mut spec = CastFreeSpec {
        up_to_count: Some(each),
        ..Default::default()
    };
    let free = [
        "without paying its mana cost",
        "without paying their mana costs",
    ];
    if free.iter().any(|f| eq_ci(how, f)) {
        spec.without_paying_mana_cost = true;
    } else if eq_ci(how, "and mana of any type can be spent to cast it") {
        spec.spend_mana_as_any_color = true;
    } else if let Some(price) = strip_prefix_word_ci(how, "by paying")
        && let Some(price) = strip_suffix_word_ci(price, "rather than paying its mana cost")
    {
        let parsed = crate::parser::cost::parse_cost_list(price.trim(), span.start, ctx);
        let ([magic_ir::CostDef::Mana { cost, .. }], true) =
            (parsed.defs.as_slice(), parsed.unparsed.is_empty())
        else {
            return false;
        };
        spec.alternative_mana_cost = Some(cost.clone());
    } else if !how.is_empty() {
        return false;
    }
    let op = EffectOp::CastFree {
        spec: Some(Box::new(spec)),
        cast_any_number_from_exiled: false,
    };
    let copies = Selector::Binding {
        name: COPIES.to_string(),
    };
    state.push_step(make_step(op, copies, span), false);
    true
}
