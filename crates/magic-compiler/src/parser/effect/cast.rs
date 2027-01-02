//! "You may cast up to two instant and/or sorcery spells with mana value 3 or less from among them
//! without paying their mana costs."
//!
//! Read as pieces that combine: how many, which spells, from where, and what for. Each piece takes
//! what it knows and hands back the rest. If anything is left over at the end, it isn't read.

use super::*;

/// How many of them, at most. `None` is any number.
struct HowMany(Option<u16>);

fn how_many(text: &str) -> (HowMany, &str) {
    if let Some(rest) = strip_prefix_word_ci(text, "any number of") {
        return (HowMany(None), rest);
    }
    if let Some(after) = strip_prefix_word_ci(text, "up to") {
        let word = after.split_whitespace().next().unwrap_or("");
        if let Some(n) = parse_small_number(word).and_then(|n| u16::try_from(n).ok()) {
            return (HowMany(Some(n)), after[word.len()..].trim_start());
        }
    }
    for one in ["a", "an", "one"] {
        if let Some(rest) = strip_prefix_word_ci(text, one) {
            return (HowMany(Some(1)), rest);
        }
    }
    // "Instant and sorcery spells from among them": as many as there are.
    (HowMany(None), text)
}

enum Price {
    ItsOwn,
    Nothing,
    Life,
}

fn price(text: &str) -> (Price, &str) {
    let free = [
        "without paying its mana cost",
        "without paying their mana cost",
        "without paying their mana costs",
    ];
    let life = [
        "by paying life equal to its mana value rather than paying its mana cost",
        "by paying life equal to the spell's mana value rather than paying its mana cost",
    ];
    if let Some(rest) = free.iter().find_map(|f| strip_suffix_word_ci(text, f)) {
        return (Price::Nothing, rest);
    }
    match life.iter().find_map(|l| strip_suffix_word_ci(text, l)) {
        Some(rest) => (Price::Life, rest),
        None => (Price::ItsOwn, text),
    }
}

/// Where the cards are: the ones the text spoke of, or all in a zone.
enum Place {
    These(Selector),
    In(ZoneMask),
    ExiledWithThis { own: bool },
}

/// The place, what was said before it, and what comes after.
fn place<'t>(
    text: &'t str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<(Place, &'t str, &'t str)> {
    let zones = [
        (
            " from your hand or your graveyard",
            ZoneMask::HAND | ZoneMask::GRAVEYARD,
        ),
        (
            " from your hand or graveyard",
            ZoneMask::HAND | ZoneMask::GRAVEYARD,
        ),
        (" from your graveyard", ZoneMask::GRAVEYARD),
        (" from your hand", ZoneMask::HAND),
    ];
    for (words, zone) in zones {
        if let Some(at) = find_word_ci(text, words) {
            let after = &text[at + words.len()..];
            return Some((Place::In(zone), text[..at].trim(), after.trim()));
        }
    }
    let at = find_word_ci(text, " from among ")?;
    let (before, after) = (text[..at].trim(), text[at + " from among ".len()..].trim());
    for (words, own) in [
        ("cards you own exiled with ~", true),
        ("cards exiled with ~", false),
        ("the cards exiled with ~", false),
    ] {
        if let Some(rest) = strip_prefix_word_ci(after, words) {
            return Some((Place::ExiledWithThis { own }, before, rest));
        }
    }
    if let Some(rest) = strip_prefix_word_ci(after, "the other pile") {
        let pile = parse_object_selector("the other pile", ZoneMask::EXILE, ctx, state)?;
        return Some((Place::These(pile.into_selector()), before, rest));
    }
    let these = [
        "them",
        "those cards",
        "those exiled cards",
        "those nonland cards",
        "the exiled cards",
        "cards exiled this way",
        "the cards exiled this way",
        "the nonland cards exiled this way",
    ];
    let rest = these.iter().find_map(|w| strip_prefix_word_ci(after, w))?;
    // "That player reveals their hand. You may cast a spell from among those cards."
    let shown = state
        .steps
        .last()
        .filter(|s| matches!(s.op, EffectOp::Reveal { .. }));
    let shown = shown.map(|s| s.subject.clone());
    let them = match shown {
        Some(cards) => cards,
        None => parse_object_selector("them", ZoneMask::EXILE, ctx, state)?.into_selector(),
    };
    // Several cards are never the one that says this.
    (them != Selector::SelfObj).then_some((Place::These(them), before, rest))
}

/// "Instant or sorcery spells with total mana value 6 or less": which cards, and the total.
fn which(
    text: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<(ObjectFilter, Option<Amount>)> {
    let (text, total) = match find_word_ci(text, " with total mana value ") {
        Some(at) => {
            let most =
                strip_suffix_word_ci(&text[at + " with total mana value ".len()..], "or less");
            let most = parse_amount_str(most?.trim(), ctx, state)?;
            (text[..at].trim(), Some(most))
        }
        None => (text, None),
    };
    let tokens = tokenize(text, 0);
    let opts = FilterOpts {
        default_zone: ZoneMask::empty(),
        allow_spell_noun: true,
        strip_trailing_card: true,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let mark = ctx.interner.checkpoint();
    let read = parse_object_filter(&tokens, ctx, opts, state);
    let Some((mut filter, _)) = read.filter(|(_, used)| *used == tokens.len()) else {
        ctx.interner.rollback(mark);
        return None;
    };
    let anything = filter.types_any.is_empty() && filter.types_all.is_empty();
    if anything && contains_word_ci(text, "permanent") {
        filter.types_any = CardTypeMask::CREATURE
            | CardTypeMask::ARTIFACT
            | CardTypeMask::ENCHANTMENT
            | CardTypeMask::PLANESWALKER
            | CardTypeMask::BATTLE;
    }
    filter.types_none |= CardTypeMask::LAND;
    Some((filter, total))
}

pub(super) fn parse(
    text: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<EffectStep> {
    let text = strip_prefix_word_ci(text, "you may cast")?;
    if says_when(text) {
        return None;
    }
    let (price, text) = price(text.trim());
    let (HowMany(most), text) = how_many(text.trim());
    let (place, before, after) = place(text, ctx, state)?;
    // "a spell from among them with mana value 3 or less"
    let spells = format!("{before} {after}");
    let (mut filter, total) = which(spells.trim(), ctx, state)?;
    let subject = match place {
        Place::These(cards) => cards,
        Place::In(zone) => {
            filter.zones = zone;
            filter.owner = Some(RelativeControl::You);
            you_sel()
        }
        Place::ExiledWithThis { own } => {
            filter.zones = ZoneMask::EXILE;
            filter.extra.push(ObjectPredicate::ExiledWithSelf);
            filter.owner = own.then_some(RelativeControl::You);
            you_sel()
        }
    };
    let spec = CastFreeSpec {
        without_paying_mana_cost: matches!(price, Price::Nothing),
        pay_life_equal_mana_value: matches!(price, Price::Life),
        filter: Some(Box::new(filter)),
        up_to_count: most,
        total_max_mv: total.map(Box::new),
        ..Default::default()
    };
    let op = EffectOp::CastFree {
        spec: Some(Box::new(spec)),
        cast_any_number_from_exiled: most.is_none(),
    };
    Some(make_step(op, subject, span))
}

/// "Until end of turn, you may ...", "you may ... this turn": for how long, and the rest.
fn how_long(text: &str) -> Option<(PlayFromExileDuration, &str)> {
    use PlayFromExileDuration as D;
    let times = [
        ("until end of turn", D::ThisTurn),
        ("this turn", D::ThisTurn),
        ("until the end of your next turn", D::UntilEndOfYourNextTurn),
        ("until end of your next turn", D::UntilEndOfYourNextTurn),
        ("until your next turn", D::UntilYourNextTurn),
        ("until your next end step", D::UntilYourNextEndStep),
    ];
    times.into_iter().find_map(|(words, time)| {
        let first = strip_prefix_word_ci(text, &format!("{words},"));
        let rest = first.or_else(|| strip_suffix_word_ci(text, words))?;
        Some((time, rest.trim()))
    })
}

/// "Until end of turn, you may cast spells from among them": a permission for later, not a question
/// for now.
pub(super) fn for_a_while(
    text: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<EffectStep> {
    // The price is the last that's said, or the time is.
    let (said_last, text) = price(text.trim());
    let theirs = text.replace("the end of their next turn", "the end of your next turn");
    let (until, text) = how_long(&theirs)?;
    // "They may play those cards": whoever the text spoke of.
    let others = ["they may", "that player may", "the player may"];
    let others = others.iter().find_map(|w| strip_prefix_word_ci(text, w));
    let who = match others {
        None => None,
        Some(_) => match parse_player_selector("that player", ctx, state)? {
            Selector::PlayerRef { player } => Some(player),
            _ => return None,
        },
    };
    let yours = others.map(|does| format!("you may {does}"));
    let text = yours.as_deref().unwrap_or(text);
    let (text, spells_only) = match strip_prefix_word_ci(text, "you may play") {
        Some(text) => (text, false),
        None => (strip_prefix_word_ci(text, "you may cast")?, true),
    };
    let (price, text) = match said_last {
        Price::ItsOwn => price(text.trim()),
        _ => (said_last, text),
    };
    let text = match strip_prefix_word_ci(text, "lands and cast spells from among") {
        Some(them) if !spells_only => them,
        _ => text,
    };
    let (mut one_of_them, text) = match strip_prefix_word_ci(text, "one of") {
        Some(them) => (true, them),
        None => (false, text),
    };
    let those = [
        "those cards",
        "those exiled cards",
        "cards exiled this way",
        "the cards exiled this way",
        "the exiled cards",
        "the exiled card",
        "that card",
        "it",
        "them",
    ];
    let (subject, filter) = if those.iter().any(|w| eq_ci(text.trim(), w)) {
        let word = if ["that card", "it", "the exiled card"].contains(&text.trim()) {
            "it"
        } else {
            "them"
        };
        let them = parse_object_selector(word, ZoneMask::EXILE, ctx, state)?;
        (them.into_selector(), None)
    } else if one_of_them {
        return None;
    } else if eq_ci(text.trim(), "a card exiled with ~") {
        one_of_them = true;
        let filter = Box::new(ObjectFilter {
            zones: ZoneMask::EXILE,
            extra: vec![ObjectPredicate::ExiledWithSelf],
            ..Default::default()
        });
        (Selector::All { filter }, None)
    } else if !spells_only {
        return None;
    } else {
        let (HowMany(most), text) = how_many(text.trim());
        if most.is_some_and(|n| n > 1) {
            return None;
        }
        one_of_them = most == Some(1);
        let (from, before, after) = place(text, ctx, state)?;
        let (mut filter, None) = which(format!("{before} {after}").trim(), ctx, state)? else {
            return None;
        };
        match from {
            Place::These(them) => (them, Some(filter)),
            Place::ExiledWithThis { own } => {
                filter.zones = ZoneMask::EXILE;
                filter.extra.push(ObjectPredicate::ExiledWithSelf);
                filter.owner = own.then_some(RelativeControl::You);
                let filter = Box::new(filter);
                (Selector::All { filter }, None)
            }
            Place::In(_) => return None,
        }
    };
    let there = match &subject {
        Selector::Binding { name } => was_exiled(&state.steps, magic_ir::given_name(name)),
        Selector::All { .. } => true,
        _ => false,
    };
    if !there {
        return None;
    }
    let spec = PlayFromExileSpec {
        exile_after: false,
        duration: until,
        spend_mana_as_any_color: false,
        spells_only,
        one_of_them,
        without_paying_mana_cost: matches!(price, Price::Nothing),
        alternative_mana_cost: None,
        pay_life_equal_mana_value: matches!(price, Price::Life),
        cost_reduction_generic: None,
        costs_more: 0,
        plotted: false,
        exiled_first: false,
        total_max_mv: None,
    };
    let op = EffectOp::GrantPlayFromExile {
        spec,
        select: SelectionMod {
            filter: filter.map(Box::new),
            ..Default::default()
        },
        cast_spell_cost_tax_for_opponents: None,
    };
    let mut step = make_step(op, subject, span);
    step.actor = who;
    Some(step)
}

/// Whether the last that goes by this name was exiled, and isn't this card, a token or what was milled.
fn was_exiled(steps: &[EffectStep], name: &str) -> bool {
    let found =
        steps.iter().rev().find_map(|s| {
            if let EffectOp::ForEachPlayerLoop { steps, .. } = &s.op
                && steps.iter().any(|s| s.bind_as.as_deref() == Some(name))
            {
                return Some(was_exiled(steps, name));
            }
            (s.bind_as.as_deref() == Some(name)).then_some(matches!(
            s.op,
            EffectOp::Exile { .. }
                | EffectOp::Search { .. }
                | EffectOp::TurnOver { exile: true, .. }
        ) || matches!(&s.op, EffectOp::Dig { spec, .. } if spec.keep_to == DigKeepTo::Exile))
        });
    found == Some(true)
}

/// "If you cast a spell this way, pay life equal to its mana value rather than pay its mana cost", as
/// a sentence of its own.
pub(super) fn says_for_life(text: &str) -> bool {
    let Some(rest) = strip_prefix_word_ci(text, "if you cast a spell this way,") else {
        return false;
    };
    let rest = strip_prefix_word_ci(rest, "you").unwrap_or(rest);
    let whose = ["its", "that spell's", "the spell's"];
    let pays = ["pay", "paying"];
    whose.iter().any(|w| {
        pays.iter().any(|p| {
            let all = format!("pay life equal to {w} mana value rather than {p} its mana cost");
            eq_ci(rest.trim(), &all)
        })
    })
}

/// Lets the last of these be paid for with life.
pub(super) fn with_life(steps: &mut Vec<EffectStep>) -> bool {
    let last = steps.iter_mut().rev().find_map(|step| match &mut step.op {
        EffectOp::MayPlayThisTurn { permission } => {
            let instead = super::super::static_def::for_life_instead(permission)?;
            Some((step.subject.clone(), instead, step.span))
        }
        _ => None,
    });
    if let Some((who, instead, span)) = last {
        let permission = Box::new(instead);
        steps.push(make_step(
            EffectOp::MayPlayThisTurn { permission },
            who,
            span,
        ));
        return true;
    }
    steps.iter_mut().rev().any(|step| match &mut step.op {
        EffectOp::GrantPlayFromExile { spec, .. } => {
            spec.pay_life_equal_mana_value = true;
            true
        }
        EffectOp::ForEachPlayerLoop { steps, .. } => with_life(steps),
        _ => false,
    })
}

/// "Put the rest on the bottom of your library in a random order", after a cast from among them:
/// what's still in exile.
pub(super) fn the_rest(sentence: &str, span: Span, state: &mut ParserState<'_>) -> bool {
    let last = state.steps.last();
    let from = last.filter(|s| matches!(s.op, EffectOp::CastFree { .. }));
    let by_itself = |s: &EffectStep| matches!(s.op, EffectOp::TurnOver { .. });
    if state.steps.iter().any(by_itself) {
        return false;
    }
    let Some(Selector::Binding { name }) = from.map(|s| s.subject.clone()) else {
        return false;
    };
    if !says_the_rest_goes_to_the_bottom(sentence) {
        return false;
    }
    let op = EffectOp::Move {
        from: Some(Zone::Exile),
        to: Some(Zone::Library),
        select: SelectionMod::default(),
        tapped: false,
        under_your_control: false,
        topmost_only: false,
        may_shuffle: false,
        position: Some(LibraryPosition::Bottom),
        from_top: None,
        random_order: true,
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
    state.push_step(make_step(op, Selector::Binding { name }, span), false);
    true
}

/// "... to cast that spell": what comes after "mana of any type can be spent" and the like.
fn to_cast_it(text: &str) -> bool {
    let what = strip_prefix_word_ci(text, "to cast").unwrap_or("").trim();
    let what = what.trim_end_matches('.');
    let all = [
        "it",
        "them",
        "that card",
        "that spell",
        "those spells",
        "spells this way",
        "a spell this way",
    ];
    all.iter().any(|w| eq_ci(what, w))
}

/// "... and mana of any type can be spent to cast that spell": what's before that.
fn before_any_mana(text: &str) -> Option<&str> {
    let ways = [
        " and mana of any type can be spent ",
        " and you may spend mana as though it were mana of any color ",
        " and you may spend mana as though it were mana of any type ",
        " and they may spend mana as though it were mana of any color ",
    ];
    ways.iter().find_map(|w| {
        let at = find_word_ci(text, w)?;
        let before = text[..at].trim_end().trim_end_matches(',');
        to_cast_it(&text[at + w.len()..]).then_some(before)
    })
}

/// "Mana of any type can be spent to cast spells this way", as a sentence of its own.
pub(super) fn says_any_mana(text: &str) -> bool {
    let ways = [
        "mana of any type can be spent ",
        "you may spend mana as though it were mana of any color ",
        "you may spend mana as though it were mana of any type ",
        "if you cast a spell this way, you may spend mana as though it were mana of any color ",
        "if you cast a spell this way, you may spend mana as though it were mana of any type ",
    ];
    let rest = ways.iter().find_map(|w| strip_prefix_ci(text, w));
    rest.is_some_and(to_cast_it)
}

/// The same sentences, with that in one of its own.
pub(super) fn any_mana_apart(all: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let has = |s: &NormalizedSentence| before_any_mana(&s.text).is_some();
    if !all.iter().any(has) {
        return None;
    }
    let mut out = Vec::new();
    for sentence in all {
        let Some(before) = before_any_mana(&sentence.text) else {
            out.push(sentence.clone());
            continue;
        };
        let at = before.len() as u32;
        let mut first = sentence.clone();
        let mut then = sentence.clone();
        first.text = before.into();
        first.span.end = first.span.start + at;
        then.text = "mana of any type can be spent to cast it".into();
        then.span.start += at;
        out.extend([first, then]);
    }
    Some(out)
}

/// Lets the last of these that lets someone cast something be paid with any mana.
pub(super) fn with_any_mana(steps: &mut [EffectStep]) -> bool {
    steps.iter_mut().rev().any(|step| {
        let any = match &mut step.op {
            EffectOp::GrantPlayFromExile { spec, .. } => &mut spec.spend_mana_as_any_color,
            EffectOp::CastFree {
                spec: Some(spec), ..
            } => &mut spec.spend_mana_as_any_color,
            EffectOp::GrantGraveyardCast {
                spec: Some(spec), ..
            } => &mut spec.spend_mana_as_any_color,
            EffectOp::Dig { spec, .. } => match &mut spec.play_from_exile {
                Some(play) => &mut play.spend_mana_as_any_color,
                None => return false,
            },
            EffectOp::ForEachPlayerLoop { steps, .. } => return with_any_mana(steps),
            EffectOp::ConditionalSequence { then_steps, .. } => return with_any_mana(then_steps),
            _ => return false,
        };
        *any = true;
        true
    })
}

/// "Choose an instant or sorcery card in your graveyard", for what's done with it next.
pub(super) fn picks_from_the_graveyard(
    text: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let text = strip_prefix_word_ci(text, "then").unwrap_or(text);
    let what = strip_prefix_word_ci(text, "choose").and_then(|t| {
        let one = ["a", "an"]
            .iter()
            .find_map(|w| strip_prefix_word_ci(t, w))?;
        strip_suffix_word_ci(one, "card in your graveyard")
    });
    let Some(what) = what.filter(|w| !contains_word_ci(w, "target")) else {
        return false;
    };
    let mark = state.mark(ctx);
    let all = format!("all {what} cards in your graveyard");
    let Some(all) = parse_object_selector(&all, ZoneMask::GRAVEYARD, ctx, state) else {
        state.rollback(mark, ctx);
        return false;
    };
    let one = magic_ir::Kept {
        of: None,
        word: String::new(),
        count: Some(Box::new(Amount::Const { n: 1 })),
        up_to: false,
    };
    let op = EffectOp::Pick { which: vec![one] };
    state.push_step(make_step(op, all.into_selector(), span), true);
    true
}

/// "For as long as that card remains exiled, its owner may play it", and the other way round.
pub(super) fn owner_may(t: &str, span: Span, state: &mut ParserState<'_>) -> bool {
    let long = ["it remains exiled", "that card remains exiled"];
    let t = long.iter().find_map(|long| {
        strip_prefix_word_ci(t, &format!("for as long as {long},"))
            .or_else(|| strip_suffix_word_ci(t, &format!("for as long as {long}")))
    });
    let Some(does) = t.and_then(|t| strip_prefix_word_ci(t, "its owner may")) else {
        return false;
    };
    let (does, free) = match strip_suffix_word_ci(does, "without paying its mana cost") {
        Some(does) => (does, true),
        None => (does, false),
    };
    let any = |ways: [&str; 2]| ways.iter().any(|w| eq_ci(does, w));
    let spells_only = any(["cast it", "cast that card"]);
    if !spells_only && !any(["play it", "play that card"]) {
        return false;
    }
    let Some(it) = state.it() else {
        return false;
    };
    let spec = PlayFromExileSpec {
        duration: PlayFromExileDuration::AsLongAsExiled,
        spend_mana_as_any_color: false,
        spells_only,
        without_paying_mana_cost: free,
        alternative_mana_cost: None,
        pay_life_equal_mana_value: false,
        cost_reduction_generic: None,
        costs_more: 0,
        plotted: false,
        exile_after: false,
        one_of_them: false,
        exiled_first: false,
        total_max_mv: None,
    };
    let grant = EffectOp::GrantPlayFromExile {
        spec,
        select: SelectionMod::default(),
        cast_spell_cost_tax_for_opponents: None,
    };
    let mut step = make_step(grant, ref_to_selector(&it), span);
    step.actor = Some(PlayerRef::OwnerOf { of: Box::new(it) });
    state.push_step(step, false);
    true
}
