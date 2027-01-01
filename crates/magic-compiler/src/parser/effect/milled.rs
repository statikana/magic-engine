//! "Mill four cards. You may put a land card from among them into your hand": what's done with some of
//! the cards that were just milled. "Exile the top four cards of your library. Put all permanent cards
//! exiled this way onto the battlefield" is the same with exile.

use super::own_cards::how_many;
use super::*;

const MILLED: [&str; 5] = [
    " from among the cards milled this way",
    " from among the milled cards",
    " from among those cards",
    " from among them",
    " milled this way",
];

const EXILED: [&str; 2] = [" from among the cards exiled this way", " exiled this way"];

struct Said {
    /// None: all of them.
    count: Option<i32>,
    up_to: bool,
    kind: ObjectFilter,
    to: Zone,
    tapped: bool,
    yours: bool,
}

fn read(t: &str, among: &[&str], ctx: &mut ParseCtx<'_>, state: &ParserState<'_>) -> Option<Said> {
    let may = strip_prefix_word_ci(t, "may");
    let t = may.unwrap_or(t);
    let t = ["puts", "put", "returns", "return"]
        .iter()
        .find_map(|verb| strip_prefix_word_ci(t, verb))?;
    let every = ["all", "each"]
        .iter()
        .find_map(|w| strip_prefix_word_ci(t, w));
    let (count, up_to, t) = match every {
        Some(rest) => (None, false, rest),
        None => {
            let (n, up_to, rest) = how_many(t)?;
            (Some(n), up_to || may.is_some(), rest)
        }
    };
    let (at, among) = among.iter().find_map(|w| Some((find_word_ci(t, w)?, w)))?;
    let (kind, t) = (t[..at].trim(), t[at + among.len()..].trim());
    let t = strip_prefix_word_ci(t, "from your graveyard").unwrap_or(t);
    let (t, yours) = match strip_suffix_word_ci(t, "under your control") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let (to, tapped) = match t.trim() {
        "into your hand" | "to your hand" | "into their hand" | "to their hand" => {
            (Zone::Hand, false)
        }
        "onto the battlefield" | "to the battlefield" => (Zone::Battlefield, false),
        "onto the battlefield tapped" | "to the battlefield tapped" => (Zone::Battlefield, true),
        "on top of your library" => (Zone::Library, false),
        _ => return None,
    };
    let is_card = |w: &str| eq_ci(w, "card") || eq_ci(w, "cards");
    let mut filter = if is_card(kind) {
        ObjectFilter::default()
    } else {
        let opts = FilterOpts {
            default_zone: ZoneMask::empty(),
            allow_plural_and_disjunction: true,
            strip_trailing_card: true,
            ..Default::default()
        };
        parse_object_phrase_in(kind, ctx, opts, state)?
    };
    filter.zones = ZoneMask::empty();
    Some(Said {
        count,
        up_to,
        kind: filter,
        to,
        tapped,
        yours,
    })
}

/// `actor`: whoever does it, if it isn't you.
pub(super) fn put_some(
    t: &str,
    actor: Option<PlayerRef>,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let last = |was: fn(&EffectStep) -> bool| state.steps.iter().rposition(was);
    let milled = last(|s| matches!(s.op, EffectOp::Mill));
    let exiled = last(|s| matches!(s.op, EffectOp::Exile { .. }));
    let (at, among, from) = match (milled, exiled) {
        (Some(at), _) if !contains_word_ci(t, "exiled this way") => {
            (at, &MILLED[..], Zone::Graveyard)
        }
        (_, Some(at)) => (at, &EXILED[..], Zone::Exile),
        _ => return false,
    };
    let t = trim_trailing_period(t);
    let t = strip_prefix_word_ci(t, "you").unwrap_or(t);
    let mark = state.mark(ctx);
    let Some(said) = read(t, among, ctx, state) else {
        state.rollback(mark, ctx);
        return false;
    };
    let name = match state.steps[at].bind_as.clone() {
        Some(name) => name,
        None => state.alloc_bind_name("milled"),
    };
    state.steps[at].bind_as = Some(name.clone());
    let select = SelectionMod {
        choice_count: said.count.map(|n| Box::new(Amount::Const { n })),
        up_to: said.up_to,
        filter: Some(Box::new(said.kind)),
        ..SelectionMod::default()
    };
    let op = EffectOp::Move {
        from: Some(from),
        to: Some(said.to),
        select,
        tapped: said.tapped,
        under_your_control: said.yours,
        topmost_only: false,
        may_shuffle: false,
        position: (said.to == Zone::Library).then_some(LibraryPosition::Top),
        from_top: None,
        random_order: false,
        entered_transformed: false,
        entered_flipped: false,
        enters_tapped_and_attacking: false,
        unearth: false,
        with_counters: None,
        attached_to: None,
        condition: None,
        choose_at_random_from_exiled_with_self: false,
        leave_chosen_in_graveyard_rest_to_hand: false,
        split_exiled_cost_cards_to_bottom_and_battlefield: false,
    };
    let mut step = make_step(op, Selector::Binding { name }, span);
    step.actor = actor;
    step.bind_as = Some(state.alloc_bind_name("moved"));
    state.push_step(step, true);
    true
}
