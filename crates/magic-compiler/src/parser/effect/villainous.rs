//! "Each opponent faces a villainous choice — They lose 5 life, or you draw a card." (CR 701.55)

use super::*;

/// Who faces it: everybody in turn, or this one player.
fn who(
    t: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<(Option<LoopPlayersKind>, PlayerRef)> {
    let t = strip_prefix_word_ci(t, "then").unwrap_or(t);
    if eq_ci(t, "each opponent") {
        let each = Some(LoopPlayersKind::EachOpponent);
        return Some((each, PlayerRef::EachLoopPlayer));
    }
    if eq_ci(t, "defending player") {
        return Some((None, PlayerRef::DefendingPlayer));
    }
    match parse_player_selector(t, ctx, state)? {
        Selector::PlayerRef { player } => Some((None, player)),
        Selector::Target { index } => Some((None, PlayerRef::Target { index })),
        _ => None,
    }
}

pub(super) fn choice(
    text: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    const FACES: &str = " faces a villainous choice — ";
    let t = trim_trailing_period(text);
    let Some(at) = t.find(FACES) else {
        return false;
    };
    let Some((first, second)) = t[at + FACES.len()..].split_once(", or ") else {
        return false;
    };
    let mark = state.mark(ctx);
    let Some((each, player)) = who(t[..at].trim(), ctx, state) else {
        state.rollback(mark, ctx);
        return false;
    };
    let mut options = [Vec::new(), Vec::new()];
    for (option, text) in options.iter_mut().zip([first, second]) {
        let mut inner = ParserState::new(
            state.context,
            state.trigger,
            state.this,
            state.quoted_compiler,
        );
        inner.is_each_loop = each.is_some();
        inner.targets = state.targets.clone();
        inner.mentions = state.mentions.clone();
        inner.last_player = Some(Selector::PlayerRef {
            player: player.clone(),
        });
        inner.defined_x = state.defined_x.clone();
        inner.bind_counter = state.bind_counter;
        let read = parse_clauses_into(text.trim(), span.start, ctx, &mut inner);
        if !read || inner.steps.is_empty() || inner.targets.len() > state.targets.len() {
            state.rollback(mark, ctx);
            return false;
        }
        state.bind_counter = inner.bind_counter;
        *option = inner.steps;
    }
    let labels = [first.trim().to_string(), second.trim().to_string()];
    let op = EffectOp::VillainousChoice {
        options,
        labels,
        faced: 0,
    };
    let mut step = make_step(op, Selector::None, span);
    step.actor = Some(player);
    if let Some(players) = each {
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
        step = make_step(each, Selector::None, span);
    }
    state.push_step(step, false);
    true
}
