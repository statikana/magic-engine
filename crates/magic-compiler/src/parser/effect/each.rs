//! "Each player shuffles the cards from their hand into their library, then draws that many cards",
//! "each opponent with no cards in hand loses 10 life": one player after the other does all of it, and
//! "they" is whoever's doing it. Only for what isn't read with all of them at once.

use super::*;

const VERBS: [&str; 20] = [
    "adds",
    "chooses",
    "copies",
    "creates",
    "discards",
    "draws",
    "exiles",
    "gains",
    "gets",
    "loses",
    "may",
    "mills",
    "puts",
    "returns",
    "reveals",
    "sacrifices",
    "searches",
    "shuffles",
    "taps",
    "untaps",
];

/// "Shuffles their hand into their library", "draws a card": each thing they do.
fn each_thing(rest: &str) -> Vec<&str> {
    let mut all = Vec::new();
    let mut from = 0;
    for (at, _) in rest.match_indices(' ') {
        if at < from {
            continue;
        }
        let Some((sep, after)) = [", then ", " then ", " and "].iter().find_map(|sep| {
            let comma = usize::from(sep.starts_with(','));
            let start = at.checked_sub(comma)?;
            Some((start, strip_prefix_ci(rest.get(start..)?, sep)?))
        }) else {
            continue;
        };
        let word = after.split(' ').next().unwrap_or("");
        if VERBS.contains(&word) {
            all.push(rest[from..sep].trim());
            from = rest.len() - after.len();
        }
    }
    all.push(rest[from..].trim());
    all
}

/// "Round up each time": said of each half there is.
pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let (last, all) = sentences.split_last()?;
    let how = ["up", "down"].into_iter().find(|how| {
        let said = format!("round {how} each time");
        eq_ci(trim_trailing_period(last.text.trim()), &said)
    })?;
    // `copy_except` reads "their power is half that creature's power" together with this.
    if all.iter().any(|s| contains_word_ci(&s.text, "except")) {
        return None;
    }
    let rounded = all.iter().map(|s| {
        let mut s = s.clone();
        let mut from = 0;
        while let Some(at) = find_word_ci(&s.text[from..], "half") {
            let half = from + at;
            let ends = [", then ", " and "];
            let end = ends.iter().filter_map(|e| s.text[half..].find(e)).min();
            let end = end.map_or(trim_trailing_period(&s.text).len(), |e| half + e);
            s.text.insert_str(end, &format!(", rounded {how}"));
            from = end;
        }
        s
    });
    Some(rounded.collect())
}

/// "Discards half the cards in their hand, rounded up": X of them, where X is half that number.
fn how_many_is_half(does: &str) -> Option<String> {
    let at = find_word_ci(does, "half")?;
    let verb = does[..at].trim();
    let rest = strip_prefix_word_ci(&does[at..], "half")?;
    let (rest, how) = ["up", "down"].into_iter().find_map(|how| {
        Some((
            strip_suffix_word_ci(rest, &format!(", rounded {how}"))?,
            how,
        ))
    })?;
    let last = verb.rsplit(' ').next()?.to_ascii_lowercase();
    let (of, some) = match last.as_str() {
        "mills" | "mill" => {
            let library = strip_suffix_word_ci(rest, "library")?;
            (format!("cards in {library} library"), "X cards".to_string())
        }
        "discards" | "discard" => {
            let of = strip_prefix_word_ci(rest, "the")?;
            strip_prefix_word_ci(of, "cards in")?;
            (of.to_string(), "X cards".to_string())
        }
        "sacrifices" | "sacrifice" => {
            let of = strip_prefix_word_ci(rest, "the")?;
            let (of, chosen) = match strip_suffix_word_ci(of, "of their choice") {
                Some(of) => (of, " of their choice"),
                None => (of, ""),
            };
            let what = strip_suffix_word_ci(of, "they control")
                .or_else(|| strip_suffix_word_ci(of, "you control"))?;
            (of.to_string(), format!("X {what}{chosen}"))
        }
        _ => return None,
    };
    Some(format!(
        "{verb} {some}, where X is half the number of {of}, rounded {how}"
    ))
}

/// Who it's about: all of them, which of them, and what they do.
fn who<'t>(
    t: &'t str,
    ctx: &mut ParseCtx<'_>,
) -> Option<(LoopPlayersKind, Option<Condition>, &'t str)> {
    let t = strip_prefix_word_ci(t, "then").unwrap_or(t);
    let (players, rest) = [
        ("each player", LoopPlayersKind::EachPlayer),
        ("each opponent", LoopPlayersKind::EachOpponent),
        ("each of your opponents", LoopPlayersKind::EachOpponent),
        ("each other player", LoopPlayersKind::EachOtherPlayer),
    ]
    .into_iter()
    .find_map(|(said, players)| Some((players, strip_prefix_word_ci(t, said)?)))?;
    if let Some(does) = strip_prefix_word_ci(rest, "with no cards in hand") {
        let empty = Condition::Compare {
            left: Box::new(Amount::CardsIn {
                zone: Zone::Hand,
                of: PlayerRef::EachLoopPlayer,
            }),
            op: magic_ir::CompareOp::Eq,
            right: Box::new(Amount::Const { n: 0 }),
        };
        return Some((players, Some(empty), does));
    }
    if let Some(like) = strip_prefix_word_ci(rest, "who")
        .or_else(|| strip_prefix_word_ci(rest, "with").map(|_| rest))
    {
        let toks = tokenize(like, 0);
        let mut nobody = crate::parser::filter::NullScope;
        let (only, n) = crate::parser::counted::who(&toks, ctx, &mut nobody)?;
        let after = toks.get(n)?.span.start as usize;
        return Some((players, Some(only), like.get(after..)?));
    }
    Some((players, None, rest))
}

/// What one of them does, in a round: "that player" is them.
pub(super) fn inside<'a>(state: &ParserState<'a>) -> ParserState<'a> {
    let mut inner = ParserState::new(
        state.context,
        state.trigger,
        state.this,
        state.quoted_compiler,
    );
    inner.is_each_loop = true;
    inner.targets = state.targets.clone();
    inner.mentions = state.mentions.clone();
    inner.last_player = Some(Selector::PlayerRef {
        player: PlayerRef::EachLoopPlayer,
    });
    inner.defined_x = state.defined_x.clone();
    inner.bind_counter = state.bind_counter;
    inner
}

/// A whole sentence that nothing else reads.
pub(super) fn of_players(
    text: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = trim_trailing_period(text.trim());
    let Some((players, only, does)) = who(t, ctx) else {
        return one_player(t, span, ctx, state);
    };
    let mut inner = inside(state);
    let mut loops = Vec::new();
    for thing in each_thing(does) {
        // Everybody does the first thing, and then everybody does the next, unless it's about what
        // they did (CR 101.4).
        let goes_on = ["that", "those", "it", "them", "rest", "this way"];
        if !inner.steps.is_empty() && !goes_on.iter().any(|w| contains_word_ci(thing, w)) {
            loops.push(std::mem::take(&mut inner.steps));
        }
        let plain = how_many_is_half(thing);
        let thing = plain.as_deref().unwrap_or(thing);
        let before = inner.steps.len();
        let mark = inner.mark(ctx);
        let they = PlayerRef::EachLoopPlayer;
        let who = Selector::PlayerRef {
            player: they.clone(),
        };
        let mut read = parse_player_predicate(who, Some(they), thing, span, ctx, &mut inner);
        if !read || inner.steps.len() == before {
            inner.rollback(mark, ctx);
            if may_do_both(thing, span, ctx, &mut inner) {
                continue;
            }
            let said = format!("that player {thing}");
            read = parse_clauses_into_depth(&said, span.start, 1, ctx, &mut inner);
        }
        if !read || inner.steps.len() == before {
            return false;
        }
    }
    if inner.targets.len() > state.targets.len() {
        return false;
    }
    if let Some(only) = only {
        let ([one], true) = (&mut inner.steps[..], loops.is_empty()) else {
            return false;
        };
        attach_gate_condition(&mut one.gate, only);
    }
    state.bind_counter = inner.bind_counter;
    loops.push(inner.steps);
    for steps in loops {
        push_round(players, steps, span, state);
    }
    true
}

/// "Each player may discard their hand and draw seven cards": whoever does the one does the other.
pub(super) fn does_both(left: &str, right: &str) -> bool {
    let others = [
        "each player may",
        "each opponent may",
        "each other player may",
    ];
    let others = others.iter().any(|w| contains_word_ci(left, w));
    let does = [
        "draw",
        "gain",
        "lose",
        "create",
        "put",
        "sacrifice",
        "discard",
    ];
    others && does.iter().any(|v| starts_with_word_ci(right, v))
}

fn may_do_both(
    does: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    inner: &mut ParserState<'_>,
) -> bool {
    let they = PlayerRef::EachLoopPlayer;
    let who = Selector::PlayerRef {
        player: they.clone(),
    };
    let Some((one, other)) = does.split_once(" and ") else {
        return false;
    };
    if !starts_with_word_ci(one, "may") {
        return false;
    }
    let mark = inner.mark(ctx);
    let mut read = parse_player_predicate(who.clone(), Some(they.clone()), one, span, ctx, inner);
    let at = inner.steps.len();
    read = read && at > 0 && parse_player_predicate(who, Some(they), other, span, ctx, inner);
    if !read || inner.steps.len() == at {
        inner.rollback(mark, ctx);
        return false;
    }
    for st in &mut inner.steps[at..] {
        if st.gate.is_some() {
            return false;
        }
        st.gate = Some(StepGate::IfPrecedingAccepted {
            step_index: at as u16 - 1,
        });
    }
    true
}

/// One player after the other does this. What happens to their cards has a name, and the next sentence can
/// speak of all of it.
fn push_round(
    players: LoopPlayersKind,
    mut steps: Vec<EffectStep>,
    span: Span,
    state: &mut ParserState<'_>,
) {
    let moved = steps
        .iter_mut()
        .rfind(|s| it::puts_somewhere(&s.op).is_some());
    let name = moved.map(|s| {
        let name = s.bind_as.take();
        let name = name.unwrap_or_else(|| state.alloc_bind_name("moved"));
        s.bind_as = Some(name.clone());
        format!("{name}{}", magic_ir::ALL_PLAYERS)
    });
    let each = EffectOp::ForEachPlayerLoop {
        players,
        steps,
        choose_random_opponent: false,
        exclude_attacked_last_combat: false,
        exclude_event_player: false,
        each_chooses: None,
        own_targets: Vec::new(),
        until_one_does: false,
    };
    let at = state.steps.len();
    state.push_step(make_step(each, Selector::None, span), false);
    if let Some(name) = name {
        state.set_last(Some((Ref::Binding { name }, at)));
    }
}

/// "Any number of target players each mill half their library": each as much as it is for them.
pub(super) fn their_own(steps: &mut [EffectStep], targets: &[TargetSpec]) {
    use serde_json::{Value, json};
    fn each(v: &mut Value, one: &Value) -> bool {
        if v == one {
            *v = json!("eachLoopPlayer");
            return true;
        }
        // All of them, so nothing that stops at the first.
        match v {
            Value::Array(a) => {
                a.iter_mut()
                    .filter_map(|v| each(v, one).then_some(()))
                    .count()
                    > 0
            }
            Value::Object(m) => {
                let found = m.values_mut().filter_map(|v| each(v, one).then_some(()));
                found.count() > 0
            }
            _ => false,
        }
    }
    for st in steps {
        let Selector::Target { index } = st.subject else {
            continue;
        };
        let many = |t: &&TargetSpec| {
            t.kind == TargetKind::Player && (t.max > 1 || t.dynamic_count.is_some())
        };
        if targets.get(usize::from(index)).filter(many).is_none() || st.amount.is_none() {
            continue;
        }
        let them = json!({ "target": { "index": index } });
        let amount = serde_json::to_value(&st.amount);
        let Ok(mut amount) = amount else { continue };
        if !each(&mut amount, &them) {
            continue;
        }
        let Ok(amount) = serde_json::from_value(amount) else {
            continue;
        };
        let mut one = st.clone();
        one.amount = amount;
        one.subject = Selector::PlayerRef {
            player: PlayerRef::EachLoopPlayer,
        };
        st.op = EffectOp::ForEachPlayerLoop {
            players: LoopPlayersKind::Subject,
            steps: vec![one],
            choose_random_opponent: false,
            exclude_attacked_last_combat: false,
            exclude_event_player: false,
            each_chooses: None,
            own_targets: Vec::new(),
            until_one_does: false,
        };
        (st.amount, st.bind_as, st.gate, st.optional) = (None, None, None, None);
    }
}

/// "Target player shuffles the cards from their hand into their library, then draws that many cards."
fn one_player(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> bool {
    let all = each_thing(t);
    let half = all.iter().any(|t| contains_word_ci(t, "half"));
    if all.len() < 2 && !half {
        return false;
    }
    let starts = |t: &str| {
        ["target", "that", "defending", "enchanted"]
            .iter()
            .any(|w| starts_with_word_ci(t, w))
            && VERBS.iter().any(|v| contains_word_ci(t, v))
    };
    let yours = half && !starts(t);
    if !yours && !all.first().is_some_and(|t| starts(t)) {
        return false;
    }
    for (i, thing) in all.into_iter().enumerate() {
        let plain = how_many_is_half(thing);
        let thing = plain.as_deref().unwrap_or(thing);
        let said = match i {
            0 => thing.to_string(),
            _ if yours => thing.to_string(),
            _ => format!("that player {thing}"),
        };
        let before = state.steps.len();
        let read = parse_clauses_into_depth(&said, span.start, 1, ctx, state);
        if !read || state.steps.len() == before {
            return false;
        }
    }
    true
}

/// "They" are all of them, and it was taken for the one the event is about.
pub(super) fn takes_them_for_one(does: &str, steps: &[EffectStep]) -> bool {
    fn is_there(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::String(s) => s == "eventPlayer",
            serde_json::Value::Array(a) => a.iter().any(is_there),
            serde_json::Value::Object(m) => m.values().any(is_there),
            _ => false,
        }
    }
    let theirs = contains_word_ci(does, "they") || contains_word_ci(does, "their");
    theirs && serde_json::to_value(steps).is_ok_and(|v| is_there(&v))
}

/// Everybody did the last thing at once.
pub(super) fn all_did(who: &Selector, state: &ParserState<'_>) -> bool {
    let everybody = |s: &Selector| matches!(s, Selector::Player { filter } if filter.relation != PlayerRelation::You);
    // `put_right` does it for those.
    let chosen = |s: &EffectStep| matches!(s.op, EffectOp::Discard { .. });
    let last = state.steps.last();
    everybody(who) && last.is_some_and(|s| everybody(&s.subject) && !chosen(s))
}

/// "Shuffles the cards from their hand into their library", "puts the cards in their hand on the
/// bottom of their library in any order".
pub(super) fn whole_hand(who: &Selector, does: &str, span: Span) -> Option<EffectStep> {
    let mut filter = ObjectFilter::default();
    let mut everybody = false;
    let whose: &[&str] = match who {
        Selector::Player { filter: f } => match f.relation {
            PlayerRelation::You => {
                filter.owner = Some(RelativeControl::You);
                &["your"]
            }
            PlayerRelation::EachPlayer => {
                everybody = true;
                &["their"]
            }
            _ => return None,
        },
        Selector::PlayerRef { player } => {
            let player = player.clone();
            filter.extra.push(ObjectPredicate::OwnerRef { player });
            &["their", "that player's"]
        }
        Selector::Target { index } => {
            let player = PlayerRef::Target { index: *index };
            filter.extra.push(ObjectPredicate::OwnerRef { player });
            &["their"]
        }
        _ => return None,
    };
    let (shuffles, what) = [
        ("shuffles", true),
        ("shuffle", true),
        ("puts", false),
        ("put", false),
    ]
    .into_iter()
    .find_map(|(verb, shuffles)| Some((shuffles, strip_prefix_word_ci(does, verb)?)))?;
    let (zones, position) = whose.iter().find_map(|w| {
        let is = |said: &str, ends: &str| eq_ci(what, &format!("{said} {w} {ends}"));
        if shuffles {
            if eq_ci(what, &format!("{w} hand and graveyard into {w} library")) {
                return Some((ZoneMask::HAND | ZoneMask::GRAVEYARD, None));
            }
            let into = format!("hand into {w} library");
            let hand = is("the cards from", &into) || is("the cards in", &into);
            let hand = hand || eq_ci(what, &format!("{w} {into}"));
            return hand.then_some((ZoneMask::HAND, None));
        }
        let under = format!("hand on the bottom of {w} library in any order");
        let all = is("the cards in", &under) || is("all the cards in", &under);
        all.then_some((ZoneMask::HAND, Some(magic_ir::LibraryPosition::Bottom)))
    })?;
    // As many as each of them had: one after the other.
    if everybody && zones == ZoneMask::HAND {
        return None;
    }
    filter.zones = zones;
    let op = EffectOp::Move {
        from: None,
        to: Some(Zone::Library),
        select: SelectionMod::default(),
        tapped: false,
        under_your_control: false,
        topmost_only: false,
        may_shuffle: position.is_none(),
        position,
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
    let filter = Box::new(filter);
    Some(make_step(op, Selector::All { filter }, span))
}

/// "For each opponent, exile up to one target creature that player controls": all of them are chosen
/// together (CR 601.2c), each another player's. False if it isn't about that player's things.
pub(super) fn has_one_of_theirs(spec: &mut TargetSpec, players: LoopPlayersKind) -> bool {
    let theirs = |p: &ObjectPredicate| {
        let (ObjectPredicate::ControllerRef { player } | ObjectPredicate::OwnerRef { player }) = p
        else {
            return false;
        };
        *player == PlayerRef::EachLoopPlayer
    };
    let Some(at) = spec.filter.extra.iter().position(theirs) else {
        return false;
    };
    let in_graveyard = matches!(spec.filter.extra[at], ObjectPredicate::OwnerRef { .. });
    match players {
        LoopPlayersKind::EachOpponent => {
            spec.per_opponent = true;
            let whose = Some(RelativeControl::Opponent);
            match in_graveyard {
                true => spec.filter.owner = whose,
                false => spec.filter.controller = whose,
            }
        }
        LoopPlayersKind::EachPlayer => spec.per_player = true,
        _ => return false,
    }
    spec.filter.extra.remove(at);
    spec.max = 99;
    true
}
