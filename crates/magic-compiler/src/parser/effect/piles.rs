//! Two piles (CR 700.3): "An opponent separates those cards into two piles. Put one pile into your hand
//! and the other into your graveyard." Every way of saying that is said again as one sentence for the
//! split and one for each pile, and then "the chosen pile" and "the other pile" are things like others.

use magic_ir::{OTHER_PILE, PileSide, PileSplitSpec};

use crate::normalize::NormalizedSentence;
use crate::parser::static_def::split_once_ci;

use super::*;

const APART: &str = "into two piles";
const ONE_FACE_DOWN: &str = "into a face-down pile and a face-up pile";

/// "[...] and separate them into two piles", and whether one of them is face down.
fn splits<'t>(text: &'t str, does: &str) -> Option<(&'t str, bool)> {
    let ends = [(APART, false), (ONE_FACE_DOWN, true)];
    ends.into_iter().find_map(|(end, down)| {
        let rest = strip_suffix_word_ci(text, end)?;
        Some((strip_suffix_word_ci(rest, does)?, down))
    })
}

fn split_by(maker: &str, what: &str, down: bool, chooser: &str) -> String {
    let how = if down { ONE_FACE_DOWN } else { APART };
    format!("{maker} separates {what} {how} and {chooser} chooses one.")
}

/// "Put one pile into your hand and the other into your graveyard": what's done with each.
fn put_each(text: &str, one: &str) -> Option<[String; 2]> {
    let (to, other) = split_once_ci(strip_prefix_ci(text, one)?, " and the other ")?;
    Some([
        format!("Put the chosen pile {to}."),
        format!("Put the other pile {other}."),
    ])
}

const EACH_SACRIFICES: &str = "each of them sacrifices the chosen piles";

/// The sentences from `at` on, said again, and how many they were.
fn said_again(sentences: &[NormalizedSentence]) -> Option<(Vec<String>, usize)> {
    let text = |n: usize| {
        sentences
            .get(n)
            .map_or("", |s| trim_trailing_period(s.text.trim()))
    };
    let (first, second, third) = (text(0), text(1), text(2));
    let mut out = Vec::new();

    // "An opponent separates those cards into two piles."
    if let Some(maker) = strip_suffix_word_ci(first, "separates those cards into two piles") {
        out.push(split_by(maker, "those cards", false, "you"));
        if let Some(puts) = put_each(second, "Put one pile ") {
            out.extend(puts);
            return Some((out, 2));
        }
        let to = strip_prefix_ci(second, "Put all cards from the pile of your choice ")?;
        let (to, rest) = split_once_ci(to, " and the rest ")?;
        out.push(format!("Put the chosen pile {to}."));
        out.push(format!("Put the other pile {rest}."));
        return Some((out, 2));
    }

    // "Target opponent looks at the top four cards of your library and separates them into ..."
    for (they, does) in [("separates", "looks"), ("separate", "look")] {
        let Some((looks, down)) = splits(first, &format!("and {they} them")) else {
            continue;
        };
        let Some((who, at)) = split_once_ci(looks, &format!(" {does} at ")) else {
            continue;
        };
        out.push(format!("{who} looks at {at}."));
        out.push(split_by("that player", "those cards", down, "you"));
        out.extend(put_each(second, "Put one pile ")?);
        return Some((out, 2));
    }

    // "Reveal the top five cards of your library and separate them into two piles. An opponent chooses
    // one of those piles."
    if let Some((does, down)) = splits(first, "and separate them") {
        let ends = ["chooses one of those piles", "chooses one of the piles"];
        let who = ends.iter().find_map(|e| strip_suffix_word_ci(second, e))?;
        out.push(format!("{does}."));
        out.push(split_by("you", "those cards", down, who));
        out.extend(put_each(third, "Put that pile ")?);
        return Some((out, 3));
    }

    // "Each opponent separates the creatures they control into two piles. For each opponent, you choose
    // one of their piles. Each opponent sacrifices the creatures in their chosen pile."
    if let Some(kind) = strip_prefix_word_ci(first, "each opponent separates the")
        .and_then(|r| strip_suffix_word_ci(r, "they control into two piles"))
    {
        let chooses = "for each opponent, you choose one of their piles";
        let sacrifices = format!("each opponent sacrifices the {kind} in their chosen pile");
        if !eq_ci(second, chooses) || !eq_ci(third, &sacrifices) {
            return None;
        }
        let what = format!("all {kind} that player controls");
        let split = split_by("that player", &what, false, "you");
        out.push(format!("For each opponent, {split}"));
        out.push(EACH_SACRIFICES.into());
        return Some((out, 3));
    }

    // "Separate all creatures target player controls into two piles."
    let what = strip_suffix_word_ci(strip_prefix_word_ci(first, "separate")?, APART)?;
    if let Some((who, does)) = split_once_ci(second, " sacrifices all ") {
        let who = &who.to_ascii_lowercase();
        let kind = strip_suffix_word_ci(does, "in the pile of their choice")?;
        strip_prefix_word_ci(strip_prefix_word_ci(what, "all")?, kind)?;
        out.push(split_by("you", what, false, who));
        out.push(format!("{who} sacrifices the chosen pile."));
    } else if let Some(who) = strip_prefix_ci(second, "Destroy all creatures in the pile of ") {
        out.push(split_by("you", what, false, of_whose_choice(who)?));
        out.push("Destroy the chosen pile.".into());
    } else {
        let (who, other) = strip_prefix_ci(second, "Exile the pile of ")
            .and_then(|r| split_once_ci(r, " and return the other "))?;
        out.push(split_by("you", what, false, of_whose_choice(who)?));
        out.push("Exile the chosen pile.".into());
        out.push(format!("Return the other pile {other}."));
    }
    Some((out, 2))
}

/// "An opponent's choice".
fn of_whose_choice(text: &str) -> Option<&str> {
    strip_suffix_ci(text, "'s choice")
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let at = (0..sentences.len()).find(|&n| {
        contains_word_ci(&sentences[n].text, "separate")
            || contains_word_ci(&sentences[n].text, "separates")
    })?;
    let (said, used) = said_again(&sentences[at..])?;
    let mut span = sentences[at].span;
    span.end = sentences[at + used - 1].span.end;
    let said = said
        .into_iter()
        .map(|text| NormalizedSentence { text, span });
    let mut out = sentences[..at].to_vec();
    out.extend(said);
    out.extend_from_slice(&sentences[at + used..]);
    Some(out)
}

fn side(who: &str, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<PileSide> {
    if eq_ci(who, "you") {
        return Some(PileSide::You);
    }
    if eq_ci(who, "an opponent") {
        return Some(PileSide::Opponent);
    }
    let player = match parse_player_selector(who, ctx, state)? {
        Selector::PlayerRef { player } => player,
        Selector::Target { index } => PlayerRef::Target { index },
        _ => return None,
    };
    Some(PileSide::Player { player })
}

/// "[Who] separates [what] into two piles and [who] chooses one".
pub(super) fn separate(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    if eq_ci(trim_trailing_period(t), EACH_SACRIFICES) {
        let round = state.steps.last().map(|s| &s.op);
        let Some(EffectOp::ForEachPlayerLoop { steps, .. }) = round else {
            return false;
        };
        let split = |s: &&EffectStep| matches!(s.op, EffectOp::PileSplit { .. });
        let Some(name) = steps.iter().find(split).and_then(|s| s.bind_as.as_ref()) else {
            return false;
        };
        let name = format!("{name}{}", magic_ir::ALL_PLAYERS);
        let op = EffectOp::Sacrifice {
            select: SelectionMod::default(),
        };
        state.push_step(make_step(op, Selector::Binding { name }, span), true);
        return true;
    }
    if let Some((maker, picks)) = split_once_ci(t, super::picked::PICKS) {
        return picked(maker, picks, span, ctx, state);
    }
    let Some((maker, rest)) = split_once_ci(t, " separates ") else {
        return false;
    };
    let ends = [(APART, false), (ONE_FACE_DOWN, true)];
    let found = ends.into_iter().find_map(|(how, down)| {
        let (what, rest) = split_once_ci(rest, &format!(" {how} and "))?;
        Some((what, strip_suffix_word_ci(rest, "chooses one")?, down))
    });
    let Some((what, chooser, face_down)) = found else {
        return false;
    };
    let mark = state.mark(ctx);
    let cards = parse_object_selector(what, ZoneMask::BATTLEFIELD, ctx, state);
    if let Some(cards) = cards
        && let Some(maker) = side(maker, ctx, state)
        && let Some(chooser) = side(chooser, ctx, state)
    {
        let spec = PileSplitSpec {
            maker,
            chooser,
            face_down,
            of: None,
        };
        let op = EffectOp::PileSplit { spec };
        let mut step = make_step(op, cards.into_selector(), span);
        step.bind_as = Some("pile".to_string());
        state.push_step(step, true);
        return true;
    }
    state.rollback(mark, ctx);
    false
}

/// "[An opponent] picks a pile of [two] of [those cards]": what [`super::picked`] makes of it.
fn picked(
    maker: &str,
    picks: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let Some((n, what)) = split_once_ci(picks, " of ") else {
        return false;
    };
    let mark = state.mark(ctx);
    let of = parse_small_number(n).and_then(|n| u16::try_from(n).ok());
    let cards = parse_object_selector(what, ZoneMask::BATTLEFIELD, ctx, state);
    if let Some(cards) = cards
        && let Some(maker) = side(maker, ctx, state)
        && of.is_some()
    {
        let spec = PileSplitSpec {
            chooser: maker.clone(),
            maker,
            face_down: false,
            of,
        };
        let op = EffectOp::PileSplit { spec };
        let mut step = make_step(op, cards.into_selector(), span);
        step.bind_as = Some("pile".to_string());
        state.push_step(step, true);
        return true;
    }
    state.rollback(mark, ctx);
    false
}

/// "The chosen pile", "the other pile": the name of what's in it.
pub(super) fn pile(t: &str, state: &ParserState<'_>) -> Option<String> {
    let other = match t {
        "the chosen pile" => false,
        "the other pile" => true,
        _ => return None,
    };
    let split = |s: &&EffectStep| matches!(s.op, EffectOp::PileSplit { .. });
    let name = state.steps.iter().rev().find(split)?.bind_as.as_ref()?;
    Some(match other {
        true => format!("{name}{OTHER_PILE}"),
        false => name.clone(),
    })
}
