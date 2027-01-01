//! "Target player reveals their hand. You choose a nonland card from it. That player discards that card."
//! Which cards are seen, which of them is picked, and from there on it's "that card" for whatever
//! else is said.

use magic_ir::Kept;

use super::*;
use crate::parser::static_def::{find_ci, split_once_ci};

/// Joins two things in one sentence. Said with "then" each is a clause of its own.
const JOINED: [(&str, &str); 9] = [
    (" and you choose ", ", then you choose "),
    (", you choose ", ", then you choose "),
    (" and choose ", ", then you choose "),
    (", then choose ", ", then you choose "),
    (", and they discard ", ", then that player discards "),
    (" and that player discards ", ", then that player discards "),
    (" and discards ", ", then that player discards "),
    (", then discards ", ", then that player discards "),
    (" and exile ", ", then exile "),
];

/// What's said of somebody's hand once it has been seen, and how it's said elsewhere.
const SAID_OF_IT: [(&str, &str); 17] = [
    // One that has the same name as any of them.
    (
        "for each card exiled this way, search that player's",
        "search that player's",
    ),
    ("that creature card's", "that card's"),
    ("the revealed card's", "that card's"),
    (", then reveals ", ", then that player reveals "),
    ("the player discards", "that player discards"),
    ("that player exiles it", "exile it"),
    ("that player exiles that card", "exile that card"),
    (
        "that player shuffles that card into their library",
        "shuffle that card into its owner's library",
    ),
    (
        "that player puts that card into their library third from the top",
        "put that card into its owner's library third from the top",
    ),
    (
        "that player puts the chosen card on the bottom of their library",
        "put that card on the bottom of its owner's library",
    ),
    (
        "that player reveals the chosen card, puts it on the bottom of their library",
        "reveal that card, then put it on the bottom of its owner's library",
    ),
    (", then draws a card", ", then that player draws a card"),
    (
        "with that spell's mana value",
        "with mana value equal to that spell's mana value",
    ),
    (
        "the same name as the chosen card",
        "the same name as that card",
    ),
    (" card in it", " card in their hand"),
    (" cards in it", " cards in their hand"),
    ("exile the chosen cards", "exile them"),
];

/// "Choose a color", and then "of that color".
const CHOSEN: [(&str, &str, &str); 5] = [
    ("a color", "card of that color", "card of the chosen color"),
    (
        "a color",
        "cards of that color",
        "cards of the chosen color",
    ),
    (" card name", "with that name", "with the chosen name"),
    (
        "a number",
        "equal to that number",
        "equal to the chosen number",
    ),
    (
        "a number",
        "equal to the number",
        "equal to the chosen number",
    ),
];

/// "With that name", once a name has been chosen.
pub(super) fn the_chosen(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut chosen: Vec<&str> = Vec::new();
    let mut out = sentences.to_vec();
    let mut any = false;
    for s in &mut out {
        let low = s.text.to_ascii_lowercase();
        for (what, from, to) in CHOSEN {
            let is = |at: usize| {
                let (before, after) = (&low[..at], &low[at + what.len()..]);
                let starts = before.rfind("choose ").map(|at| &before[at..]);
                starts.is_some_and(|b| !b.contains(['.', ',']))
                    && (after.is_empty() || after.starts_with(['.', ',']))
            };
            let now = low.match_indices(what).map(|(at, _)| at).find(|at| is(*at));
            let from_here = match now {
                _ if chosen.contains(&what) => 0,
                Some(at) => at,
                None => continue,
            };
            if let Some(at) = find_ci(&s.text[from_here..], from) {
                let at = from_here + at;
                let more = s.text[at + from.len()..].chars().next();
                // "Equal to the number of ..." is counting something.
                if more.is_none_or(|c| {
                    c == '.' || c == ',' || (c == ' ' && !from.ends_with("the number"))
                }) {
                    s.text.replace_range(at..at + from.len(), to);
                    any = true;
                }
            }
            if now.is_some() {
                chosen.push(what);
            }
        }
    }
    any.then_some(out)
}

fn other_words(t: &str, whole_hand: bool) -> String {
    let mut out = t.to_string();
    let mut say = |from: &str, to: &str| {
        while let Some(at) = find_ci(&out, from) {
            let capital = out[at..].starts_with(|c: char| c.is_ascii_uppercase());
            out.replace_range(at..at + from.len(), to);
            if capital {
                out[at..=at].make_ascii_uppercase();
            }
        }
    };
    for (from, to) in SAID_OF_IT {
        if !to.to_ascii_lowercase().contains(from) {
            say(from, to);
        }
    }
    let asks = find_ci(t, "is revealed this way").is_some();
    if whole_hand && !asks && find_ci(t, "choose").is_none() {
        say("revealed this way", "in their hand");
    }
    out
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let shows = |t: &str| {
        let low = t.to_ascii_lowercase();
        low.contains(" hand")
            && (low.contains("reveal") || low.contains("look at"))
            && !low.contains("your hand")
            // "Reveal it, put it into their hand": something they looked for.
            && !low.contains("into their hand")
    };
    let first = sentences.iter().position(|s| shows(&s.text))?;
    let mut out = sentences[..first].to_vec();
    let whole_hand = find_ci(&sentences[first].text, " from their hand").is_none();
    for s in &sentences[first..] {
        // "..., where X is the number of Faeries you control."
        let (seen, more) = match find_word_ci(&s.text, " hand") {
            Some(at) if shows(&s.text) => s.text.split_at(at + " hand".len()),
            _ if ["you", "choose"]
                .iter()
                .any(|w| starts_with_word_ci(&s.text, w)) =>
            {
                ("", &s.text[..])
            }
            _ => {
                let text = other_words(&s.text, whole_hand);
                out.push(NormalizedSentence { text, span: s.span });
                continue;
            }
        };
        let more = JOINED
            .iter()
            .fold(more.to_string(), |t, (and, then)| t.replace(and, then));
        let text = other_words(&format!("{seen}{more}"), whole_hand);
        // What an "if" is about stays one sentence.
        let one = ["if", "when you do"]
            .iter()
            .any(|w| starts_with_word_ci(&text, w))
            || find_ci(&text, " from their graveyard").is_some();
        let parts: Vec<_> = match one {
            true => vec![text],
            false => text
                .split(", then ")
                .map(|t| format!("{}.", trim_trailing_period(t.trim())))
                .collect(),
        };
        out.extend(
            parts
                .into_iter()
                .map(|text| NormalizedSentence { text, span: s.span }),
        );
    }
    Some(out)
}

fn cards_of(
    who: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<(PlayerRef, ObjectFilter)> {
    let player = match parse_player_selector(who.trim(), ctx, state)? {
        Selector::PlayerRef { player } => player,
        Selector::Target { index } => PlayerRef::Target { index },
        Selector::Player { filter } if filter.relation == PlayerRelation::You => PlayerRef::You,
        _ => return None,
    };
    let cards = ObjectFilter {
        zones: ZoneMask::HAND,
        extra: vec![ObjectPredicate::ControllerRef {
            player: player.clone(),
        }],
        ..Default::default()
    };
    Some((player, cards))
}

/// "Nonland card", "cards of that color", wherever they are.
pub(super) fn kind(
    t: &str,
    ctx: &mut ParseCtx<'_>,
    state: &ParserState<'_>,
) -> Option<ObjectFilter> {
    let t = t.trim();
    let whole = t;
    if eq_ci(t, "card") || eq_ci(t, "cards") {
        return Some(ObjectFilter::default());
    }
    let t = strip_suffix_word_ci(t, "cards").map(|t| format!("{} card", t.trim()));
    let t = t.as_deref().unwrap_or(whole);
    let words = tokenize(t, 0);
    let opts = FilterOpts {
        default_zone: ZoneMask::empty(),
        allow_plural_and_disjunction: true,
        strip_trailing_card: true,
        ..Default::default()
    };
    let (filter, used) = parse_object_filter(&words, ctx, opts, state)?;
    (used == words.len() && !words.is_empty()).then_some(filter)
}

/// The cards this filter wants, of those.
fn of_those(mut wanted: ObjectFilter, those: ObjectFilter) -> ObjectFilter {
    wanted.zones = those.zones;
    wanted.extra.extend(those.extra);
    wanted
}

fn all(filter: ObjectFilter) -> Selector {
    Selector::All {
        filter: Box::new(filter),
    }
}

/// "Target player reveals their hand", "look at all nonland cards in target player's hand", "that
/// player reveals three cards from their hand".
pub(super) fn shows(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let mark = state.mark(ctx);
    let read = seen(t, span, ctx, state);
    if read.is_none() {
        state.rollback(mark, ctx);
    }
    read.is_some()
}

fn seen(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    let mut select = SelectionMod::default();
    let (look_only, actor, cards) = if let Some(at) = strip_prefix_word_ci(t, "look at") {
        let at = strip_suffix_word_ci(at, "'s hand")?;
        let (what, who) = match split_once_ci(at, " in ") {
            Some((what, who)) => (Some(every(what)?), who),
            None => (None, at),
        };
        let (_, cards) = cards_of(who, ctx, state)?;
        let cards = match what {
            Some(what) => of_those(kind(what, ctx, state)?, cards),
            None => cards,
        };
        (true, None, cards)
    } else if let Some(what) = strip_prefix_word_ci(t, "reveal")
        && let Some(what) = strip_suffix_word_ci(what, "at random from your hand")
    {
        let (n, _, noun) = some_cards(&format!("{what} from their hand"))?;
        let mut cards = kind(&noun, ctx, state)?;
        cards.zones = ZoneMask::HAND;
        cards.owner = Some(RelativeControl::You);
        select.choice_count = Some(Box::new(parse_amount_str(&n, ctx, state)?));
        select.at_random = true;
        (false, Some(PlayerRef::You), cards)
    } else {
        let (who, what) = split_once_ci(t, " reveals ").or_else(|| split_once_ci(t, " reveal "))?;
        let (player, mut cards) = cards_of(who, ctx, state)?;
        if let Some((what, more)) = split_once_ci(what, " in their hand")
            .or_else(|| Some((strip_suffix_word_ci(what, "in their hand")?, "")))
        {
            let what = format!("{} {}", every(what)?, more.trim());
            cards = of_those(kind(what.trim(), ctx, state)?, cards);
        } else if !eq_ci(what.trim(), "their hand") {
            // They choose which, or chance does.
            let (n, at_random, noun) = some_cards(what)?;
            cards = of_those(kind(&noun, ctx, state)?, cards);
            select.choice_count = Some(Box::new(parse_amount_str(&n, ctx, state)?));
            select.at_random = at_random;
        }
        let actor = select.choice_count.is_some().then_some(player);
        (false, actor, cards)
    };
    let op = EffectOp::Reveal {
        select,
        look_only,
        special_tag: None,
    };
    let mut step = make_step(op, all(cards), span);
    // "Reveals a card at random from their hand. If it's a land card": that one.
    let some = actor.is_some();
    step.bind_as = some.then(|| state.alloc_bind_name("shown"));
    step.actor = actor;
    state.push_step(step, some);
    Some(())
}

/// "Each nonland card", "all nonland cards".
fn every(what: &str) -> Option<&str> {
    strip_prefix_word_ci(what.trim(), "all").or_else(|| strip_prefix_word_ci(what.trim(), "each"))
}

/// "Three cards from their hand", "a number of cards from their hand equal to the number of Swamps you
/// control", "X cards at random from their hand": how many, and whether by chance.
fn some_cards(what: &str) -> Option<(String, bool, String)> {
    let (n, more) = split_once_ci(what, " from their hand")?;
    let more = more.trim();
    let (n, at_random) = match strip_suffix_word_ci(n, "at random") {
        Some(n) => (n, true),
        None => (n, false),
    };
    if let Some(noun) = strip_prefix_word_ci(n, "a number of") {
        let n = strip_prefix_word_ci(more, "equal to")?;
        return Some((n.to_string(), at_random, noun.to_string()));
    }
    let (n, noun) = n.trim().split_once(' ')?;
    let n = if eq_ci(n, "a") { "1" } else { n };
    Some((how_many(n, more)?, at_random, noun.to_string()))
}

/// "X" and ", where X is the number of Goblins you control".
fn how_many(n: &str, more: &str) -> Option<String> {
    let more = more.trim();
    if more.is_empty() {
        return Some(n.to_string());
    }
    let x = strip_prefix_word_ci(more.trim_start_matches(',').trim(), "where X is")?;
    eq_ci(n, "x").then(|| x.to_string())
}

/// The cards seen last, if nothing else has been done since.
fn last_seen(state: &ParserState<'_>) -> Option<usize> {
    let at = state.steps.len().checked_sub(1)?;
    let seen = &state.steps[at];
    let EffectOp::Reveal { special_tag, .. } = &seen.op else {
        return None;
    };
    let in_hand = matches!(&seen.subject, Selector::All { filter }
        if filter.zones == ZoneMask::HAND && !filter.extra.is_empty());
    (in_hand && special_tag.is_none()).then_some(at)
}

/// "You may choose a nonland card from it", "you choose one of those cards", "exile a nonland card from it
/// until ~ leaves the battlefield".
pub(super) fn picks(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let Some(at) = last_seen(state) else {
        return false;
    };
    let mark = state.mark(ctx);
    let before = state.steps[at].clone();
    let read = picked(t, at, span, ctx, state);
    if read.is_none() {
        state.rollback(mark, ctx);
        state.steps[at] = before;
    }
    read.is_some()
}

fn picked(
    t: &str,
    at: usize,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let t = trim_trailing_period(t.trim());
    let t = strip_prefix_word_ci(t, "you").unwrap_or(t);
    let (t, may) = match strip_prefix_word_ci(t, "may") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let (what, then) = match strip_prefix_word_ci(t, "choose") {
        Some(what) => (what, None),
        None => {
            let (verb, what) = ["exile", "put"]
                .iter()
                .find_map(|verb| Some((verb, strip_prefix_word_ci(t, verb)?)))?;
            let of = [" from it", " of those cards"];
            let end = of
                .iter()
                .find_map(|w| find_word_ci(what, w).map(|at| at + w.len()))?;
            let (what, long) = what.split_at(end);
            (what, Some(format!("{verb} that card{long}")))
        }
    };
    let Selector::All { filter: seen } = state.steps[at].subject.clone() else {
        return None;
    };
    let (mut from, which) = what_of(what.trim(), &seen, ctx, state)?;
    if let EffectOp::Reveal { select, .. } = &state.steps[at].op
        && !select.is_empty()
    {
        // Only what they chose to show.
        let name = state.steps[at].bind_as.clone()?;
        from = Selector::Binding { name };
    }
    let which = which.into_iter().map(|one| Kept {
        up_to: one.up_to || may,
        ..one
    });
    let op = EffectOp::Pick {
        which: which.collect(),
    };
    state.push_step(make_step(op, from, span), true);
    if may {
        state.last_optional_step = Some(state.steps.len() - 1);
    }
    match then {
        Some(then) => parse_clauses_into(&then, span.start, ctx, state).then_some(()),
        None => Some(()),
    }
}

/// What's chosen, and from where.
fn what_of(
    what: &str,
    seen: &ObjectFilter,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<(Selector, Vec<Kept>)> {
    let those = [
        "of them",
        "of those cards",
        "card revealed this way",
        "card from among those cards",
    ];
    if let Some(n) = those.iter().find_map(|w| strip_suffix_word_ci(what, w)) {
        let one = counted(&format!("{n} card"), "", ctx, state)?;
        return Some((all(seen.clone()), vec![one]));
    }
    let and_graveyard = ObjectFilter {
        zones: ZoneMask::HAND | ZoneMask::GRAVEYARD,
        ..seen.clone()
    };
    for both in [
        "from that player's graveyard or hand",
        "from their graveyard or hand",
        "from their hand or graveyard",
    ] {
        if let Some(what) = strip_suffix_word_ci(what, both) {
            return Some((all(and_graveyard), vec![counted(what, "", ctx, state)?]));
        }
    }
    // "A nonland card from it or a card from their graveyard", "an artifact card from it, then you
    // choose an artifact card from their graveyard".
    if let Some(what) = strip_suffix_word_ci(what, "from their graveyard") {
        let there = |mut one: Kept, zone| {
            one.of.get_or_insert_default().zones = zone;
            one
        };
        let both = split_once_ci(what, " from it, then you choose ");
        let either = split_once_ci(what, " from it or ");
        let (hand, graveyard) = both.or(either)?;
        let hand = there(counted(hand, "", ctx, state)?, ZoneMask::HAND);
        let graveyard = there(counted(graveyard, "", ctx, state)?, ZoneMask::GRAVEYARD);
        if both.is_some() {
            return Some((all(and_graveyard), vec![hand, graveyard]));
        }
        let of = ObjectFilter {
            extra: vec![ObjectPredicate::AnyOf {
                filters: vec![*hand.of?, *graveyard.of?],
            }],
            ..Default::default()
        };
        let one = Kept {
            of: Some(Box::new(of)),
            word: what.to_string(),
            ..hand
        };
        return Some((all(and_graveyard), vec![one]));
    }
    let which = if let Some(several) = strip_prefix_word_ci(what, "from it") {
        let each = several.split(" and a ").enumerate();
        let each = each.map(|(n, one)| match n {
            0 => one.to_string(),
            _ => format!("a {one}"),
        });
        each.collect::<Vec<_>>()
            .iter()
            .map(|one| counted(one, "", ctx, state))
            .collect::<Option<_>>()?
    } else {
        let (what, more) = split_once_ci(what, " from it").or_else(|| {
            let what = strip_suffix_word_ci(what, "from it")?;
            Some((what, ""))
        })?;
        vec![counted(what, more, ctx, state)?]
    };
    Some((all(seen.clone()), which))
}

/// "Up to two cards", "a nonland card" and "with mana value 3 or less", "X cards" and ", where X is ...", "a
/// nonland card" and "for each card discarded this way".
fn counted(
    what: &str,
    more: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<Kept> {
    let what = what.trim();
    let more = more.trim();
    let (what, up_to) = match strip_prefix_word_ci(what, "up to") {
        Some(what) => (what, true),
        None => (what, false),
    };
    let (n, noun) = what.split_once(' ')?;
    let (mut noun, mut n) = (noun.to_string(), n.to_string());
    if ["a", "an", "one"].iter().any(|one| eq_ci(&n, one)) {
        n = "1".into();
    }
    if starts_with_word_ci(more, "for each") {
        if n != "1" {
            return None;
        }
        n = more.to_string();
    } else if starts_with_word_ci(more, "with") || starts_with_word_ci(more, "of") {
        noun = format!("{noun} {more}");
    } else {
        n = how_many(&n, more)?;
    }
    let count = parse_amount_str(&n, ctx, state)?;
    let of = kind(&noun, ctx, state)?;
    Some(Kept {
        of: (of != ObjectFilter::default()).then(|| Box::new(of)),
        word: noun,
        count: Some(Box::new(count)),
        up_to,
    })
}

/// "That player discards all nonland cards", after they've shown their hand.
pub(super) fn discards_all(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let Some(at) = last_seen(state) else {
        return false;
    };
    let t = trim_trailing_period(t.trim());
    if let Some(what) = strip_prefix_word_ci(t, "exile").and_then(every) {
        let both = [
            "from that player's hand and graveyard",
            "from their hand and graveyard",
        ];
        let what = both.iter().find_map(|w| strip_suffix_word_ci(what, w));
        let Selector::All { filter: seen } = state.steps[at].subject.clone() else {
            return false;
        };
        let Some(wanted) = what.and_then(|what| kind(what, ctx, state)) else {
            return false;
        };
        let mut these = of_those(wanted, *seen);
        these.zones |= ZoneMask::GRAVEYARD;
        let exile = EffectOp::Exile {
            select: SelectionMod::default(),
            duration: None,
            until_source_leaves: false,
            until_opponent_becomes_monarch: false,
            exile_all_except_bottom: false,
            face_down: false,
            look_only: false,
            exile_with_counters: None,
        };
        state.push_step(make_step(exile, all(these), span), true);
        return true;
    }
    let what = ["that player discards", "discards", "they discard"]
        .iter()
        .find_map(|w| strip_prefix_word_ci(t, w));
    let Some(what) = what.and_then(every) else {
        return false;
    };
    let Selector::All { filter: seen } = state.steps[at].subject.clone() else {
        return false;
    };
    let mark = state.mark(ctx);
    let what = strip_suffix_word_ci(what, "in their hand").unwrap_or(what);
    let shown = strip_suffix_word_ci(what, "revealed this way");
    let Some(wanted) = kind(shown.unwrap_or(what), ctx, state) else {
        state.rollback(mark, ctx);
        return false;
    };
    let partly =
        matches!(&state.steps[at].op, EffectOp::Reveal { select, .. } if !select.is_empty());
    if partly {
        // The binding has no filter: a pick of all of them does.
        let Some(name) = state.steps[at].bind_as.clone() else {
            return false;
        };
        let op = EffectOp::Pick {
            which: vec![Kept {
                of: Some(Box::new(wanted)),
                word: String::new(),
                count: None,
                up_to: false,
            }],
        };
        state.push_step(make_step(op, Selector::Binding { name }, span), true);
        let Some(name) = state.steps.last().and_then(|s| s.bind_as.clone()) else {
            return false;
        };
        let picked = Selector::Binding { name };
        state.push_step(make_step(EffectOp::DiscardThese, picked, span), true);
        return true;
    }
    let these = all(of_those(wanted, *seen));
    state.push_step(make_step(EffectOp::DiscardThese, these, span), true);
    true
}
