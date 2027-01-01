//! "Search target player's graveyard, hand, and library for any number of cards with that name and exile
//! them": somebody searches what isn't theirs. The cards stay where they are until the next words say
//! what becomes of them, and that player shuffles when it's said (CR 701.23).

use super::*;
use crate::parser::static_def::split_once_ci;

const WHERE: [(&str, ZoneMask); 4] = [
    (
        " graveyard, hand, and library for ",
        ZoneMask::GRAVEYARD
            .union(ZoneMask::HAND)
            .union(ZoneMask::LIBRARY),
    ),
    (
        " library, graveyard, and hand for ",
        ZoneMask::GRAVEYARD
            .union(ZoneMask::HAND)
            .union(ZoneMask::LIBRARY),
    ),
    (
        " library and graveyard for ",
        ZoneMask::GRAVEYARD.union(ZoneMask::LIBRARY),
    ),
    (" library for ", ZoneMask::LIBRARY),
];

/// What they are called from then on.
pub(super) const FOUND: &str = "found";

pub(super) fn searches(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let mark = state.mark(ctx);
    let read = search(t, span, ctx, state);
    if read.is_none() {
        state.rollback(mark, ctx);
    }
    read.is_some()
}

fn search(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    let t = strip_prefix_word_ci(trim_trailing_period(t.trim()), "search")?;
    let (at, len, zones) = WHERE
        .iter()
        .find_map(|(w, zones)| Some((find_word_ci(t, w)?, w.len(), *zones)))?;
    let whose = strip_suffix_word_ci(&t[..at], "'s").or_else(|| {
        let owner = ["its owner's", "its controller's"];
        owner
            .iter()
            .any(|w| eq_ci(&t[..at], w))
            .then(|| &t[..at - 2])
    })?;
    let (what, then) = ends(&t[at + len..]);
    let (what, x) = match split_once_ci(what, ", where X is ") {
        Some((what, x)) => (what, Some(x.trim_end_matches(','))),
        None => (what, None),
    };
    let player = match parse_player_selector(whose, ctx, state)? {
        Selector::PlayerRef { player } if player != PlayerRef::You => player,
        Selector::Target { index } => PlayerRef::Target { index },
        _ => return None,
    };
    let (what, n, up_to) = how_many(what)?;
    let amount = match n {
        Some(_) => None,
        None => Some(parse_amount_str(x.unwrap_or("X"), ctx, state)?),
    };
    let named = ["with that name", "with the chosen name"];
    let filter = match named.iter().find_map(|w| strip_suffix_word_ci(what, w)) {
        Some(cards) => {
            let mut of = hand::kind(cards, ctx, state)?;
            of.extra.push(if has_chosen_a_name(state) {
                ObjectPredicate::OfChosenName
            } else {
                ObjectPredicate::SameNameAs { of: state.it()? }
            });
            of
        }
        None => hand::kind(what, ctx, state)?,
    };
    let spec = SearchSpec {
        // CR 701.23b: not if it's any card at all.
        stated_quality: filter != ObjectFilter::default(),
        filter: Box::new(filter),
        and_one: Vec::new(),
        share_land_type: false,
        count: n.unwrap_or(ANY_NUMBER),
        up_to,
        destinations: Vec::new(),
        reveal: false,
        description: Some(what.to_string()),
        zones,
        different_names: false,
        shuffle_only_if_library: false,
        searched_player: Some(player.clone()),
        cast_free: false,
        target_controller_as_actor: false,
    };
    let op = EffectOp::Search {
        spec: Box::new(spec),
        tapped: false,
    };
    let mut step = make_step(op, Selector::None, span);
    step.bind_as = Some(state.alloc_bind_name(FOUND));
    step.amount = amount.map(Box::new);
    state.push_step(step, true);
    let then = then.map(|then| {
        let theirs = [" into that player's graveyard", " into their graveyard"];
        let put = theirs.iter().find_map(|w| strip_suffix_word_ci(then, w));
        put.map_or(then.to_string(), |put| {
            format!("{put} into its owner's graveyard")
        })
    });
    let read = then.is_none_or(|then| parse_clauses_into(&then, span.start, ctx, state));
    state.last_player = Some(Selector::PlayerRef { player });
    read.then_some(())
}

fn has_chosen_a_name(state: &ParserState<'_>) -> bool {
    let name = |s: &EffectStep| {
        let op = &s.op;
        matches!(
            op,
            EffectOp::ChooseDesignation {
                kind: DesignationKind::CardName { .. }
            }
        )
    };
    state.steps.iter().any(name)
}

/// What's looked for, and what's done with it.
fn ends(t: &str) -> (&str, Option<&str>) {
    let then = [" and exile ", ", exile ", " and put ", ", put "];
    let at = then.iter().filter_map(|w| {
        let verb = w.rfind(" exile").or(w.rfind(" put"))? + 1;
        find_word_ci(t, w).map(|at| (at, at + verb))
    });
    match at.min() {
        Some((end, then)) => (t[..end].trim(), Some(t[then..].trim())),
        None => (t.trim(), None),
    }
}

/// How many is none for X. "All cards", "any number of cards", "up to four cards", "three cards", "a creature card".
fn how_many(t: &str) -> Option<(&str, Option<u16>, bool)> {
    if let Some(what) = strip_prefix_word_ci(t, "all") {
        return Some((what, Some(ANY_NUMBER), false));
    }
    if let Some(what) = strip_prefix_word_ci(t, "any number of") {
        return Some((what, Some(ANY_NUMBER), true));
    }
    let (t, up_to) = match strip_prefix_word_ci(t, "up to") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let (n, what) = t.split_once(' ')?;
    if eq_ci(n, "x") {
        return Some((what, None, up_to));
    }
    let n = match ["a", "an"].iter().any(|w| eq_ci(n, w)) {
        true => 1,
        false => parse_small_number(n)?,
    };
    Some((what, Some(u16::try_from(n).ok()?), up_to))
}
