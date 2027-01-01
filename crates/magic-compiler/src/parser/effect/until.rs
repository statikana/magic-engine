//! "Reveal cards from the top of your library until you reveal a creature card. Put that card onto the
//! battlefield and the rest on the bottom of your library in a random order": turning the cards over is
//! a step, and what's done with the one it was about and with the others are steps after it.

use magic_ir::{ALL_TURNED, Compare, CompareOp, LeftTo};

use crate::parser::Those;

use super::own_cards::how_many;
use super::*;

/// Whether an effect does this at all.
fn speaks_of(text: &str) -> bool {
    let found = |who: &str, does: &str| contains_word_ci(text, &format!("until {who} {does}"));
    ["you", "they", "that player"]
        .iter()
        .any(|who| found(who, "reveal") || found(who, "exile"))
}

/// "If that spell's mana value is 8 or less": it's a card still, and the one this stopped at.
pub(super) fn if_that_spell(
    cond: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<Condition> {
    turned(state)?;
    let whose = ["that spell's", "the spell's", "the resulting spell's"];
    let rest = whose.iter().find_map(|w| strip_prefix_word_ci(cond, w))?;
    let than = [
        ("mana value is less than or equal to", CompareOp::Le),
        ("mana value is less than", CompareOp::Lt),
    ];
    let than = than
        .iter()
        .find_map(|(w, op)| Some((strip_prefix_word_ci(rest, w)?, *op)));
    let Some((most, op)) = than else {
        return parse_condition_str(&format!("its {rest}"), ctx, state);
    };
    let (at, ..) = turned(state)?;
    let name = state.steps[at].bind_as.clone()?;
    let most = parse_amount_str(trim_trailing_period(most), ctx, state)?;
    Some(Condition::Compare {
        left: Box::new(Amount::Stat {
            of: Ref::Binding { name },
            stat: StatKind::ManaValue,
            lki: true,
        }),
        op,
        right: Box::new(most),
    })
}

/// "Otherwise, put it into your hand", "If you don't cast that card this way, ...": the same as "if you
/// don't", whether or not it could have been cast.
pub(super) fn if_not_cast(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let casts = |s: &EffectStep| matches!(s.op, EffectOp::CastFree { .. });
    if ctx.turns_over.is_none()
        || !state.steps.last().is_some_and(casts)
        || !says_into_hand_if_not_cast(t)
    {
        return false;
    }
    let mark = state.mark(ctx);
    let same = "if you don't, put that card into your hand";
    if parse_clauses_into(same, span.start, ctx, state) {
        return true;
    }
    state.rollback(mark, ctx);
    false
}

/// What "those cards" are.
fn those(text: &str) -> Those {
    let others = ["the rest", "all other", "the other", "each other"];
    match others.iter().any(|w| contains_word_ci(text, w)) {
        true => Those::Found,
        false => Those::All,
    }
}

/// With a step of its own for it. What can't be read like that may still be known as a whole.
pub(super) fn either_way(
    text: &str,
    ctx: &mut ParseCtx<'_>,
    read: impl Fn(&mut ParseCtx<'_>) -> EffectParse,
) -> EffectParse {
    if ctx.turns_over.is_some() || !speaks_of(text) {
        return read(ctx);
    }
    let whole = |p: &EffectParse| p.unparsed.is_empty() && !p.steps.is_empty();
    let before = ctx.interner.checkpoint();
    ctx.turns_over = Some(those(text));
    let in_steps = read(ctx);
    ctx.turns_over = None;
    if whole(&in_steps) {
        return in_steps;
    }
    ctx.interner.rollback(before);
    read(ctx)
}

/// "When you reveal a nonland card this way, ...": once everything else has been done.
pub(super) fn when_it_turned_up(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<bool> {
    ctx.turns_over?;
    let does = ["when you reveal", "when you exile"];
    let t = does.iter().find_map(|w| strip_prefix_word_ci(t, w))?;
    let (what, then) = split_at_top_level_comma(t)?;
    let what = strip_suffix_word_ci(what, "this way")?;
    // What it went on for, and nothing else.
    let kind = strip_prefix_word_ci(what, "a").or_else(|| strip_prefix_word_ci(what, "an"))?;
    let (at, _, until) = turned(state)?;
    let until = until.clone();
    if cards(kind, ctx, state, true)? != until {
        return None;
    }
    let later = state.steps.split_off(at + 1);
    // "That card", whatever was done with it since.
    if let Some(name) = state.steps[at].bind_as.clone() {
        state.set_last(Some((Ref::Binding { name }, at)));
    }
    let when = ReflexiveEventFilter::WhenYouDo;
    let done = attach_reflexive_trigger(when, None, then.trim(), span, ctx, state);
    state.steps.extend(later);
    Some(done)
}

/// The last ones that were turned over: what they are called, whether they were exiled, and what it
/// went on for.
fn turned<'s>(state: &'s ParserState<'_>) -> Option<(usize, bool, &'s ObjectFilter)> {
    let of = |(i, s): (usize, &'s EffectStep)| match &s.op {
        EffectOp::TurnOver { until, exile, .. } => Some((i, *exile, &**until)),
        _ => None,
    };
    state.steps.iter().enumerate().rev().find_map(of)
}

fn cards(
    t: &str,
    ctx: &mut ParseCtx<'_>,
    state: &ParserState<'_>,
    either: bool,
) -> Option<ObjectFilter> {
    let words = t.trim();
    let last = words.rsplit(' ').next()?;
    let is_card = |w: &str| eq_ci(w, "card") || eq_ci(w, "cards");
    if is_card(words) {
        return Some(ObjectFilter::default());
    }
    if !is_card(last) && !contains_word_ci(words, "card") && !contains_word_ci(words, "cards") {
        return None;
    }
    let opts = FilterOpts {
        default_zone: ZoneMask::empty(),
        allow_plural_and_disjunction: true,
        strip_trailing_card: true,
        ..Default::default()
    };
    let read = |t: &str, ctx: &mut ParseCtx<'_>| parse_object_phrase_in(t, ctx, opts, state);
    let mut filter = read(words, ctx);
    if filter.is_none() && either && words.contains(',') {
        // "An instant, sorcery, or creature card".
        let words = words.replace(", or ", " or ").replace(", ", " or ");
        filter = read(&words, ctx);
    }
    let mut filter = filter?;
    filter.zones = ZoneMask::empty();
    Some(filter)
}

/// "Two land cards", "that many creature cards", "a number of Zombie cards equal to ...".
fn until_what(
    t: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<(Amount, ObjectFilter)> {
    if let Some(of) = strip_prefix_word_ci(t, "a number of") {
        let (of, many) = of.split_once(" equal to ")?;
        let of = cards(of, ctx, state, true)?;
        return Some((parse_amount_str(many, ctx, state)?, of));
    }
    for word in ["that many", "x"] {
        if let Some(of) = strip_prefix_word_ci(t, word) {
            let many = parse_amount_str(word, ctx, state)?;
            return Some((many, cards(of, ctx, state, true)?));
        }
    }
    // "A creature card for each wild vote".
    if let Some((n, of)) = crate::parser::votes::for_each_after(t, &ctx.vote_words) {
        let of = strip_prefix_word_ci(of, "a")?;
        return Some((Amount::Votes { n }, cards(of, ctx, state, true)?));
    }
    let (n, up_to, of) = how_many(t)?;
    if up_to {
        return None;
    }
    // "A legendary nonland card with lesser mana value": than what was spoken of last.
    let than = [
        ("with lesser mana value", CompareOp::Lt),
        ("with greater mana value", CompareOp::Gt),
        ("with equal or lesser mana value", CompareOp::Le),
    ];
    for (words, op) in than {
        if let Some(of) = strip_suffix_word_ci(of, words) {
            let other = state.it()?;
            let mut of = cards(of, ctx, state, true)?;
            let value = Amount::Stat {
                of: other,
                stat: StatKind::ManaValue,
                lki: true,
            };
            of.mana_value = Some(Compare {
                op,
                value: Box::new(value),
            });
            return Some((Amount::Const { n }, of));
        }
    }
    Some((Amount::Const { n }, cards(of, ctx, state, true)?))
}

/// `t` is what the player does.
fn turn(
    t: &str,
    whose: PlayerRef,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let verbs = [
        ("reveal", false),
        ("reveals", false),
        ("exile", true),
        ("exiles", true),
    ];
    let read = verbs.iter().find_map(|(verb, exile)| {
        let t = strip_prefix_word_ci(t, verb)?;
        let t = strip_prefix_word_ci(t, "cards from the top of")?;
        let libraries: &[&str] = match whose {
            PlayerRef::You => &["your library", "it"],
            _ => &["their library", "that player's library"],
        };
        let t = libraries.iter().find_map(|l| strip_prefix_word_ci(t, l))?;
        let t = strip_prefix_word_ci(t, "until")?;
        let whos = ["you", "they", "that player"];
        let t = whos.iter().find_map(|w| strip_prefix_word_ci(t, w))?;
        let t = ["reveal", "reveals", "exile", "exiles"]
            .iter()
            .find_map(|v| strip_prefix_word_ci(t, v))?;
        Some((*exile, t))
    });
    let Some((exile, what)) = read else {
        return false;
    };
    // "..., puts that card onto the battlefield, then shuffles": the same player.
    let next = |t: &str| {
        let t = strip_prefix_word_ci(t, "and").unwrap_or(t);
        let t = strip_prefix_word_ci(t, "then").unwrap_or(t);
        let does = [
            "put", "puts", "shuffle", "shuffles", "exile", "you", "they", "that",
        ];
        does.iter().any(|v| starts_with_word_ci(t, v))
    };
    let at = what
        .match_indices(", ")
        .find(|(at, _)| next(&what[at + 2..]));
    let (what, tail) = match at {
        Some((at, _)) => (&what[..at], Some(&what[at + 2..])),
        None => (what, None),
    };
    let mark = state.mark(ctx);
    let Some((many, until)) = until_what(what, ctx, state) else {
        state.rollback(mark, ctx);
        return false;
    };
    let until = Box::new(until);
    let subject = Selector::PlayerRef {
        player: whose.clone(),
    };
    let op = EffectOp::TurnOver {
        until,
        exile,
        together: false,
    };
    let mut step = make_step(op, subject, span);
    step.amount = Some(Box::new(many));
    let name = state.alloc_bind_name("turned");
    step.bind_as = Some(name.clone());
    let index = state.steps.len();
    state.push_step(step, false);
    state.set_last(Some((Ref::Binding { name }, index)));
    if whose != PlayerRef::You {
        state.last_player = Some(Selector::PlayerRef { player: whose });
    }
    if let Some(tail) = tail
        && !parse_clauses_into(tail, span.start, ctx, state)
    {
        state.rollback(mark, ctx);
        return false;
    }
    true
}

/// What comes after "target opponent", "that player", "its controller".
pub(super) fn of_a_player(
    subj: &Selector,
    pred: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    if ctx.turns_over.is_none() {
        return false;
    }
    let player = match subj {
        Selector::Player { filter } => match filter.relation {
            PlayerRelation::You => PlayerRef::You,
            PlayerRelation::EachPlayer => {
                return each(LoopPlayersKind::EachPlayer, pred, span, ctx, state);
            }
            PlayerRelation::EachOpponent => {
                return each(LoopPlayersKind::EachOpponent, pred, span, ctx, state);
            }
            _ => return false,
        },
        Selector::PlayerRef { player } => player.clone(),
        Selector::Target { index } => PlayerRef::Target { index: *index },
        _ => return false,
    };
    turn(trim_trailing_period(pred), player, span, ctx, state)
}

/// "Each player exiles cards from the top of their library until they exile a nonland card."
fn each(
    players: LoopPlayersKind,
    pred: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let from = state.steps.len();
    let whose = PlayerRef::EachLoopPlayer;
    if !turn(trim_trailing_period(pred), whose, span, ctx, state) {
        return false;
    }
    let mut steps = state.steps.split_off(from);
    let mut spoken_of = None;
    if let [
        EffectStep {
            op: EffectOp::TurnOver {
                until, together, ..
            },
            bind_as: Some(name),
            ..
        },
    ] = &mut steps[..]
    {
        *together = true;
        let a_spell = until.types_none == CardTypeMask::LAND;
        spoken_of = Some(match a_spell {
            true => name.clone(),
            false => format!("{name}{ALL_TURNED}"),
        });
    }
    let op = EffectOp::ForEachPlayerLoop {
        players,
        steps,
        choose_random_opponent: false,
        exclude_attacked_last_combat: false,
        exclude_event_player: false,
        each_chooses: None,
        own_targets: Vec::new(),
        until_one_does: false,
    };
    state.push_step(make_step(op, Selector::None, span), false);
    if let Some(name) = spoken_of {
        state.set_last(Some((Ref::Binding { name }, from)));
    }
    true
}

/// Which of them.
#[derive(Clone, Copy, PartialEq)]
enum Which {
    /// What it went on for.
    Found,
    /// Any number of those.
    SomeFound,
    Others,
}

fn which(t: &str, ctx: &mut ParseCtx<'_>, state: &ParserState<'_>) -> Option<Which> {
    let (_, _, until) = turned(state)?;
    let until = ObjectFilter {
        mana_value: None,
        ..until.clone()
    };
    let t = t.trim();
    if let Some(t) = strip_prefix_word_ci(t, "any number of") {
        return (which(t, ctx, state)? == Which::Found).then_some(Which::SomeFound);
    }
    let this_way = [" revealed this way", " exiled this way", " this way"];
    let ends = this_way
        .iter()
        .find_map(|w| strip_suffix_word_ci(t, w.trim()));
    // "All cards revealed this way that weren't put onto the battlefield": what's still there.
    let unused = [
        "not cast this way",
        "that weren't cast this way",
        "that weren't cast",
        "that weren't put onto the battlefield",
        "that weren't put onto the battlefield this way",
    ];
    if let Some(t) = unused.iter().find_map(|w| strip_suffix_word_ci(t, w)) {
        return which(t, ctx, state).map(|_| Which::Others);
    }
    let t = ends.unwrap_or(t).trim();
    if eq_ci(t, "those cards") && ctx.turns_over == Some(Those::All) {
        return Some(Which::Others);
    }
    let others = [
        "the rest",
        "the rest of the cards",
        "the rest of the revealed cards",
        "the rest of those cards",
        "the rest of the exiled cards",
        "the rest of those exiled cards",
        "the revealed cards",
        "the exiled cards",
        "the other cards",
        "the other cards they",
        "all other cards",
        "each other card",
        "all other revealed cards",
        "all revealed cards",
        "all exiled cards",
        "all cards",
        "the cards",
        "the other revealed cards",
        "all the cards",
    ];
    if others.iter().any(|w| eq_ci(t, w)) {
        return Some(Which::Others);
    }
    let found = ["it", "them", "the exiled card", "the revealed card"];
    if found.iter().any(|w| eq_ci(t, w)) {
        return Some(Which::Found);
    }
    let kind = ["that", "those", "the", "all", "each"]
        .iter()
        .find_map(|w| strip_prefix_word_ci(t, w))?;
    let kind = strip_prefix_word_ci(kind, "revealed").unwrap_or(kind);
    // "Those two cards".
    let first = kind.split(' ').next().unwrap_or_default();
    let kind = match parse_small_number(first) {
        Some(_) => kind[first.len()..].trim(),
        None => kind,
    };
    let kind = ObjectFilter {
        mana_value: None,
        ..cards(kind, ctx, state, false)?
    };
    (kind == ObjectFilter::default() || kind == until).then_some(Which::Found)
}

#[derive(Clone, Copy)]
struct There {
    to: Zone,
    bottom: bool,
    random: bool,
    tapped: bool,
    attacking: bool,
    yours: bool,
}

/// Where to, at the end of `t`.
fn there(t: &str) -> Option<(&str, There)> {
    let (t, yours) = match strip_suffix_word_ci(t, "under your control") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let place = |to| There {
        to,
        bottom: false,
        random: false,
        tapped: false,
        attacking: false,
        yours,
    };
    for whose in [
        "your",
        "their",
        "that player's",
        "its owner's",
        "that",
        "the",
    ] {
        for (order, random) in [
            ("in a random order", true),
            ("in any order", false),
            ("", false),
        ] {
            let end = format!("on the bottom of {whose} library {order}");
            if let Some(t) = strip_suffix_word_ci(t, end.trim()) {
                let bottom = There {
                    bottom: true,
                    random,
                    ..place(Zone::Library)
                };
                return Some((t, bottom));
            }
        }
        let ends = [
            ("hand", Zone::Hand),
            ("graveyard", Zone::Graveyard),
            ("library", Zone::Library),
        ];
        for (what, to) in ends {
            if let Some(t) = strip_suffix_word_ci(t, &format!("into {whose} {what}")) {
                return Some((t, place(to)));
            }
        }
    }
    if let Some(t) = strip_suffix_word_ci(t, "onto the battlefield tapped and attacking") {
        let attacking = There {
            attacking: true,
            ..place(Zone::Battlefield)
        };
        return Some((t, attacking));
    }
    if let Some(t) = strip_suffix_word_ci(t, "onto the battlefield tapped") {
        let tapped = There {
            tapped: true,
            ..place(Zone::Battlefield)
        };
        return Some((t, tapped));
    }
    let t = strip_suffix_word_ci(t, "onto the battlefield")?;
    Some((t, place(Zone::Battlefield)))
}

/// "[Put] that card into your hand and the rest on the bottom of your library in a random order".
pub(super) fn put(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    if ctx.turns_over.is_none() {
        return false;
    }
    let t = trim_trailing_period(t);
    let mark = state.mark(ctx);
    if !by_themselves(t, span, ctx, state) {
        state.rollback(mark, ctx);
        let one = |at: usize| state.steps[at].amount.as_deref() == Some(&Amount::Const { n: 1 });
        let all = |at: usize| one(at) || ctx.turns_over == Some(Those::All);
        if contains_word_ci(t, "those cards")
            && let Some((at, ..)) = turned(state).filter(|(at, ..)| all(*at))
            && let Some(name) = &state.steps[at].bind_as
        {
            let name = format!("{name}{ALL_TURNED}");
            state.set_last(Some((Ref::Binding { name }, at)));
        }
        return false;
    }
    true
}

fn by_themselves(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> bool {
    if ["reveal", "exile"]
        .iter()
        .any(|v| starts_with_word_ci(t, v))
        && turn(t, PlayerRef::You, span, ctx, state)
    {
        return true;
    }
    let Some((at, exile, _)) = turned(state) else {
        return false;
    };
    let Selector::PlayerRef { player: whose } = state.steps[at].subject.clone() else {
        return false;
    };
    let Some(name) = state.steps[at].bind_as.clone() else {
        return false;
    };
    let subjects = [
        ("you", PlayerRef::You),
        ("they", whose.clone()),
        ("that player", whose.clone()),
        ("the player", whose.clone()),
    ];
    let subject = subjects
        .iter()
        .find_map(|(w, p)| Some((strip_prefix_word_ci(t, w)?, p.clone())));
    let (t, who) = subject.unwrap_or((t, PlayerRef::You));
    let may = strip_prefix_word_ci(t, "may");
    let t = may.unwrap_or(t);
    let same = |t: &str, verbs: &[&str]| verbs.iter().any(|v| eq_ci(t, v));
    let of_them = Selector::Binding { name: name.clone() };
    let all = Selector::Binding {
        name: format!("{name}{ALL_TURNED}"),
    };
    if same(t, &["shuffle", "shuffles"]) && !exile {
        let to = LeftTo::Shuffled;
        state.push_step(make_step(EffectOp::PutLeft { to }, all, span), false);
        return true;
    }
    let exiles = ["exile", "exiles"];
    if let Some(what) = exiles.iter().find_map(|v| strip_prefix_word_ci(t, v)) {
        if exile || which(what, ctx, state) != Some(Which::Others) {
            return false;
        }
        let to = LeftTo::Exile;
        state.push_step(make_step(EffectOp::PutLeft { to }, all, span), false);
        return true;
    }
    let verbs = ["put", "puts", "shuffle", "shuffles"];
    let Some(t) = verbs.iter().find_map(|v| strip_prefix_word_ci(t, v)) else {
        return false;
    };
    let mut parts = vec![t];
    for between in [", and ", " and "] {
        for (at, _) in t.match_indices(between) {
            let rest = &t[at + between.len()..];
            let rest = strip_prefix_word_ci(rest, "put").unwrap_or(rest);
            let others = [
                "the rest",
                "all other",
                "the other",
                "each other",
                "exile the rest",
                "exile all other",
            ];
            if parts.len() == 1 && others.iter().any(|w| starts_with_word_ci(rest, w)) {
                parts = vec![&t[..at], rest];
            }
        }
    }
    for part in parts {
        if starts_with_word_ci(part, "exile") {
            if !by_themselves(part, span, ctx, state) {
                return false;
            }
            continue;
        }
        let Some((what, there)) = there(part) else {
            return false;
        };
        let Some(which) = which(what, ctx, state) else {
            return false;
        };
        if which == Which::Others {
            // What somebody may play later stays where it is, and "all of them" would take it along.
            let later = |s: &EffectStep| matches!(s.op, EffectOp::GrantPlayFromExile { .. });
            let rest = ["rest", "other"].iter().any(|w| contains_word_ci(what, w));
            if !rest && state.steps[at..].iter().any(later) {
                return false;
            }
            let to = match there.to {
                Zone::Library if there.bottom => LeftTo::LibraryBottom {
                    random: there.random,
                },
                Zone::Library => LeftTo::Shuffled,
                Zone::Graveyard => LeftTo::Graveyard,
                Zone::Hand => LeftTo::Hand,
                _ => return false,
            };
            let op = EffectOp::PutLeft { to };
            state.push_step(make_step(op, all.clone(), span), false);
            continue;
        }
        let some = which == Which::SomeFound;
        let select = SelectionMod {
            choice_count: (some || may.is_some()).then(|| {
                Box::new(Amount::Const {
                    n: if some { 99 } else { 1 },
                })
            }),
            up_to: some || may.is_some(),
            ..SelectionMod::default()
        };
        let op = EffectOp::Move {
            from: None,
            to: Some(there.to),
            select,
            tapped: there.tapped,
            under_your_control: there.yours,
            topmost_only: false,
            may_shuffle: false,
            position: there.bottom.then_some(LibraryPosition::Bottom),
            from_top: None,
            random_order: there.random,
            entered_transformed: false,
            entered_flipped: false,
            enters_tapped_and_attacking: there.attacking,
            unearth: false,
            with_counters: None,
            attached_to: None,
            condition: None,
            choose_at_random_from_exiled_with_self: false,
            leave_chosen_in_graveyard_rest_to_hand: false,
            split_exiled_cost_cards_to_bottom_and_battlefield: false,
        };
        let mut step = make_step(op, of_them.clone(), span);
        step.actor = (who != PlayerRef::You).then(|| who.clone());
        step.bind_as = Some(state.alloc_bind_name("moved"));
        state.push_step(step, true);
    }
    true
}
