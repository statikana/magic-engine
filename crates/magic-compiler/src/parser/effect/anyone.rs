//! "Any opponent may sacrifice a creature of their choice. If a player does, tap ~": each of them is asked
//! in turn order, also when somebody already did, and what comes of it happens once. "Each opponent who
//! does can't attack you" is about each of them.

use super::*;

const ANY: [(&str, &str); 3] = [
    ("any player may", "each player may"),
    ("any opponent may", "each opponent may"),
    ("any other player may", "each other player may"),
];
const SOMEBODY: [&str; 3] = [
    "if a player does,",
    "if they do,",
    "if one or more players do,",
];
const NOBODY: [&str; 3] = [
    "if no one does,",
    "if no player does,",
    "if no opponent does,",
];
const WHOEVER: [&str; 4] = [
    "each opponent who does",
    "each player who does",
    "for each opponent who does,",
    "for each player who does,",
];

pub(super) fn said(
    text: &str,
    offset: u32,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = text.trim();
    let after = |starts: &[&str]| starts.iter().find_map(|s| strip_prefix_word_ci(t, s));
    for (any, each) in ANY {
        if let Some(does) = strip_prefix_word_ci(t, any) {
            let each = format!("{each} {does}");
            let read = parse_clauses_into(&each, offset, ctx, state);
            if let Some(step) = state.steps.last_mut()
                && let EffectOp::ForEachPlayerLoop { until_one_does, .. } = &mut step.op
            {
                *until_one_does = starts_with_word_ci(does, "have you put that card");
            }
            return read;
        }
    }
    // "Each opponent may have it deal 4 damage to them": not to whatever was named last.
    if ANY.iter().any(|(_, each)| starts_with_word_ci(t, each))
        && contains_word_ci(t, "may have")
        && let Some(it) = strip_suffix_word_ci(trim_trailing_period(t), "damage to them")
    {
        let it = format!("{it} damage to that player");
        return parse_clauses_into(&it, offset, ctx, state);
    }
    let Some((at, others)) = a_round_of_may(state) else {
        return false;
    };
    let mark = state.mark(ctx);
    // What's about the one who did is done by each who did.
    let about_them = after(&SOMEBODY).filter(|t| contains_word_ci(t, "that player"));
    let whoever = after(&WHOEVER).map(|does| match starts_with_word_ci(t, "for") {
        true => does.trim().to_string(),
        false => format!("that player {}", does.trim()),
    });
    if let Some(does) = about_them.map(str::to_string).or(whoever) {
        let only_opponents = contains_word_ci(&t[..t.len() - does.len().min(t.len())], "opponent")
            || starts_with_word_ci(t, "each opponent");
        if each_who_did(&does, offset, only_opponents && !others, ctx, state).is_some() {
            return true;
        }
        state.rollback(mark, ctx);
        return false;
    }
    let (does, gate) = match (after(&SOMEBODY), after(&NOBODY)) {
        (Some(does), _) => (does, StepGate::IfPrecedingAccepted { step_index: at }),
        (_, Some(does)) => (does, StepGate::IfPrecedingDeclined { step_index: at }),
        _ => return false,
    };
    let from = state.steps.len();
    let read = parse_clauses_into(does.trim(), offset, ctx, state);
    let free = |s: &EffectStep| s.gate.is_none();
    if !read || state.steps.len() == from || !state.steps[from..].iter().all(free) {
        state.rollback(mark, ctx);
        return false;
    }
    for step in &mut state.steps[from..] {
        step.gate = Some(gate.clone());
    }
    true
}

/// The last thing said is what each of them may do: which step, and whether you're not one of them.
fn a_round_of_may(state: &ParserState<'_>) -> Option<(u16, bool)> {
    let last = state.steps.last()?;
    let EffectOp::ForEachPlayerLoop { players, steps, .. } = &last.op else {
        return None;
    };
    let [one] = &steps[..] else { return None };
    one.optional.as_ref()?;
    let others = matches!(
        players,
        LoopPlayersKind::EachOpponent | LoopPlayersKind::EachOtherPlayer
    );
    Some((state.steps.len() as u16 - 1, others))
}

fn each_who_did(
    does: &str,
    offset: u32,
    not_you: bool,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let mut inner = each::inside(state);
    if !parse_clauses_into(does, offset, ctx, &mut inner) || inner.steps.is_empty() {
        return None;
    }
    if inner.targets.len() > state.targets.len() {
        return None;
    }
    // You were asked too, and there's no harm in a rule about your own creatures not attacking you.
    let about_attacks = |s: &EffectStep| {
        let EffectOp::GiveRule { rule, .. } = &s.op else {
            return false;
        };
        matches!(**rule, magic_ir::RuleMod::PriceToFight { .. })
    };
    if not_you && !inner.steps.iter().all(about_attacks) {
        return None;
    }
    for step in &mut inner.steps {
        if step.gate.is_some() || !step_indices_are_free(&step.op) {
            return None;
        }
        step.gate = Some(StepGate::IfPrecedingAccepted { step_index: 0 });
    }
    let EffectOp::ForEachPlayerLoop { steps, .. } = &mut state.steps.last_mut()?.op else {
        return None;
    };
    steps.append(&mut inner.steps);
    Some(())
}

/// Nothing in it counts the steps before it.
fn step_indices_are_free(op: &EffectOp) -> bool {
    !matches!(
        op,
        EffectOp::ConditionalSequence { .. }
            | EffectOp::RepeatSequence { .. }
            | EffectOp::ForEachPlayerLoop { .. }
    )
}

/// "Tap ~, you gain 3 life, and you draw a card": three things or more, each a whole sentence. Only for what
/// nothing else reads.
pub(super) fn one_by_one(
    text: &str,
    offset: u32,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = trim_trailing_period(text.trim());
    if t.contains('"') {
        return false;
    }
    let all: Vec<&str> = t.split(", ").collect();
    let Some((last, firsts)) = all.split_last() else {
        return false;
    };
    let Some(last) = strip_prefix_word_ci(last, "and").filter(|_| firsts.len() > 1) else {
        return false;
    };
    let plain = |t: &&str| {
        !["if", "when", "whenever", "then", "where", "for", "until"]
            .iter()
            .any(|w| starts_with_word_ci(t, w))
    };
    if !firsts.iter().all(plain) {
        return false;
    }
    let all = firsts.iter().chain([&last]);
    all.into_iter().all(|one| {
        let from = state.steps.len();
        parse_clauses_into_depth(one, offset, 1, ctx, state) && state.steps.len() > from
    })
}
