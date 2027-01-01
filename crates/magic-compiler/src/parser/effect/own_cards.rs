//! "Each player may put a land card from their hand onto the battlefield", "return two creature cards
//! from your graveyard to your hand": players move cards of their own that aren't targets.

use super::*;

/// How many, and whether fewer will do.
pub(super) fn how_many(t: &str) -> Option<(i32, bool, &str)> {
    if let Some(rest) = strip_prefix_word_ci(t, "any number of") {
        return Some((99, true, rest));
    }
    let (up_to, t) = match strip_prefix_word_ci(t, "up to") {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (word, rest) = t.split_once(' ')?;
    let one = eq_ci(word, "a") || eq_ci(word, "an");
    let n = if one { 1 } else { parse_small_number(word)? };
    Some((n, up_to, rest))
}

/// `t` is what the player does, `whose` is how the text says "their".
fn read(
    t: &str,
    player: &PlayerRef,
    whose: &[&str],
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &ParserState<'_>,
) -> Option<EffectStep> {
    let may = strip_prefix_word_ci(t, "may");
    let t = may.unwrap_or(t);
    let t = ["puts", "put", "returns", "return"]
        .iter()
        .find_map(|verb| strip_prefix_word_ci(t, verb))?;
    let (n, up_to, t) = how_many(t)?;
    let at = find_word_ci(t, " from ")?;
    let (kind, t) = (t[..at].trim(), t[at + " from ".len()..].trim());
    let of_theirs = |t: &'_ str, what: &str| {
        let all = whose.iter();
        let mut all = all.filter_map(|w| strip_prefix_word_ci(t, &format!("{w} {what}")));
        all.next().map(str::to_string)
    };
    let (from, t) = match of_theirs(t, "hand") {
        Some(t) => (Zone::Hand, t),
        None => (Zone::Graveyard, of_theirs(t, "graveyard")?),
    };
    let (to, tapped) = match t.as_str() {
        "onto the battlefield" => (Zone::Battlefield, false),
        "onto the battlefield tapped" => (Zone::Battlefield, true),
        t if from == Zone::Graveyard => {
            let t = strip_prefix_word_ci(t, "to")?;
            (of_theirs(t, "hand")?.is_empty()).then_some((Zone::Hand, false))?
        }
        _ => return None,
    };
    let of = ZoneMask::from_zone(from);
    let opts = FilterOpts {
        default_zone: of,
        allow_plural_and_disjunction: true,
        strip_trailing_card: true,
        ..Default::default()
    };
    let is_card = |w: &str| eq_ci(w, "card") || eq_ci(w, "cards");
    if !is_card(kind.rsplit(' ').next()?) {
        return None;
    }
    let mut filter = if is_card(kind) {
        ObjectFilter::default()
    } else {
        let toks = tokenize(kind, 0);
        let (filter, used) = parse_object_filter(&toks, ctx, opts, state)?;
        (used == toks.len()).then_some(filter)?
    };
    filter.zones = of;
    if *player == PlayerRef::You {
        filter.owner = Some(RelativeControl::You);
    } else {
        let player = player.clone();
        filter.extra.push(ObjectPredicate::OwnerRef { player });
    }
    let select = SelectionMod {
        choice_count: Some(Box::new(Amount::Const { n })),
        up_to: up_to || may.is_some(),
        ..SelectionMod::default()
    };
    let op = EffectOp::Move {
        from: Some(from),
        to: Some(to),
        select,
        tapped,
        under_your_control: false,
        topmost_only: false,
        may_shuffle: false,
        position: None,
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
    let mut step = make_step(op, Selector::All { filter }, span);
    step.actor = (*player != PlayerRef::You).then(|| player.clone());
    Some(step)
}

/// What comes after "each player", "target opponent" and so on. Everybody chooses first, and then the
/// cards move at once (CR 101.4).
pub(super) fn of_a_player(
    subj: &Selector,
    pred: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let (players, player) = match subj {
        Selector::Player { filter } => match filter.relation {
            PlayerRelation::EachPlayer => {
                (Some(LoopPlayersKind::EachPlayer), PlayerRef::EachLoopPlayer)
            }
            PlayerRelation::EachOpponent => (
                Some(LoopPlayersKind::EachOpponent),
                PlayerRef::EachLoopPlayer,
            ),
            _ => return false,
        },
        Selector::PlayerRef { player } => (None, player.clone()),
        Selector::Target { index } => (None, PlayerRef::Target { index: *index }),
        _ => return false,
    };
    let whose = ["their", "that player's"];
    let Some(step) = read(
        trim_trailing_period(pred),
        &player,
        &whose,
        span,
        ctx,
        state,
    ) else {
        return false;
    };
    let Some(players) = players else {
        state.push_step(step, true);
        return true;
    };
    let each = EffectOp::ForEachPlayerLoop {
        players,
        steps: vec![step],
        choose_random_opponent: false,
        exclude_attacked_last_combat: false,
        exclude_event_player: false,
        each_chooses: None,
        own_targets: Vec::new(),
        until_one_does: false,
    };
    state.push_step(make_step(each, Selector::None, span), false);
    true
}

/// "Return two creature cards from your graveyard to your hand". One card alone is read elsewhere.
pub(super) fn of_yours(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = trim_trailing_period(t);
    let alone = ["put", "puts", "return", "returns"]
        .iter()
        .find_map(|verb| {
            strip_prefix_word_ci(strip_prefix_word_ci(t, "you may").unwrap_or(t), verb)
        })
        .and_then(how_many)
        .is_none_or(|(n, ..)| n == 1 || n == 99);
    if alone {
        return false;
    }
    let t = strip_prefix_word_ci(t, "you").unwrap_or(t);
    let Some(step) = read(t, &PlayerRef::You, &["your"], span, ctx, state) else {
        return false;
    };
    state.push_step(step, true);
    true
}

/// "Each opponent who didn't", right after what each of them did or didn't do with one card of their own.
pub(super) fn who_did<'t>(t: &'t str, steps: &[EffectStep]) -> Option<(LoopPlayersKind, &'t str)> {
    let EffectOp::ForEachPlayerLoop { steps, players, .. } = &steps.last()?.op else {
        return None;
    };
    // One after the other is more than one step.
    if *players == LoopPlayersKind::TurnOrderStartingWithYou {
        return None;
    }
    let [one] = &steps[..] else {
        return None;
    };
    let plain = one.optional.is_none() && one.gate.is_none();
    let cards = matches!(
        one.op,
        EffectOp::Move { .. } | EffectOp::Sacrifice { .. } | EffectOp::Discard { .. }
    );
    if !plain || !cards {
        return None;
    }
    for (who, opponents) in [("each player who", false), ("each opponent who", true)] {
        let Some(rest) = strip_prefix_word_ci(t, who) else {
            continue;
        };
        for (how, did) in [
            ("didn't", false),
            ("doesn't", false),
            ("does", true),
            ("did", true),
        ] {
            if let Some(rest) = strip_prefix_word_ci(rest, how) {
                return Some((LoopPlayersKind::WhoDid { did, opponents }, rest));
            }
        }
    }
    None
}
