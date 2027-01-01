//! How things were as a spell was cast or an ability activated: "if you controlled a Dragon as you cast
//! this spell".

use magic_ir::AsCast;

use crate::eval::{BoardView, EvalContext, evaluate_amount, evaluate_condition};
use crate::state::{CastingState, GameState};

/// What was asked, and the answer: a number, or whether it was so.
pub(crate) type Noted = Vec<(AsCast, i32)>;

/// Everything this one wants to know later, now that its targets are chosen and nothing is paid.
pub(crate) fn note(state: &GameState, cs: &CastingState) -> Noted {
    let face = crate::casting::face_being_cast(state, cs);
    let Some(asked) = face.map(|f| &f.as_cast).filter(|a| !a.is_empty()) else {
        return Noted::new();
    };
    let ctx = EvalContext {
        source: Some(cs.object),
        targets: &cs.targets,
        x_value: cs.x_value,
        board: BoardView::Cached(state.evaluate_board()),
        ..EvalContext::new(cs.caster)
    };
    let answer = |asked: &AsCast| match asked {
        AsCast::Amount(a) => evaluate_amount(state, a, &ctx),
        AsCast::Condition(c) => i32::from(evaluate_condition(state, c, &ctx)),
    };
    asked.iter().map(|a| (a.clone(), answer(a))).collect()
}

/// A copy wasn't cast, so there was no such moment. Its numbers are the ones of the original (CR 707.10).
pub(crate) fn copied(noted: &mut Noted) {
    for (_, answer) in noted
        .iter_mut()
        .filter(|(w, _)| matches!(w, AsCast::Condition(_)))
    {
        *answer = 0;
    }
}

pub(crate) fn known(
    state: &GameState,
    ctx: &EvalContext<'_>,
    is: impl Fn(&AsCast) -> bool,
) -> Option<i32> {
    let rare = ctx.source.and_then(|id| state.rare(id));
    let of_stack = ctx.stack_item.map(|s| &s.choices.as_cast);
    let all = [of_stack, rare.map(|r| &r.as_cast)];
    let mut all = all.into_iter().flatten().flatten();
    all.find(|(what, _)| is(what)).map(|(_, answer)| *answer)
}
