//! "You may cast it without paying its mana cost": right then, while the effect resolves (CR 608.2g).
//!
//! The step asks which card and remembers it ([`CastNow`]). The effect waits while the player casts
//! it like any other spell, with modes, targets and prices, but at any time. Then the same step runs
//! again: it may offer another card, or it's done. Taking the cast back asks again.

use magic_ir::{CastFreeSpec, EffectStep, ManaCost};

use crate::ask::{self, About, Stop};
use crate::casting::begin_cast_spell;
use crate::effects::vm::{self, StepExecOutcome, with_vm_eval};
use crate::eval::evaluate_amount;
use crate::id::{ObjectId, PlayerId};
use crate::state::{AltCastKind, CastHow, CastNow, CastOption, EngineError, GameState};

/// What this player may cast now because of the effect that's resolving, when it's this card.
pub(crate) fn allowed(state: &GameState, who: PlayerId, card: ObjectId) -> Option<&CastNow> {
    let now = state.resolution_vms().last()?.cast_now.as_deref()?;
    (now.who == who && now.card == card).then_some(now)
}

fn is_casting(state: &GameState) -> bool {
    let now = state.resolution_vms().last();
    let now = now.and_then(|vm| vm.cast_now.as_deref());
    now.is_some_and(|now| now.how == CastHow::Casting)
}

/// The spell is on the stack, or was taken back. Whether that was for an effect, which goes on then.
pub(crate) fn over(state: &mut GameState, spell: ObjectId, how: CastHow) -> bool {
    if !is_casting(state) {
        return false;
    }
    let Some(vm) = state.resolution_vms_mut().last_mut() else {
        return false;
    };
    let Some(now) = vm.cast_now.as_deref_mut() else {
        return false;
    };
    // It's the same card for the effect, wherever it is now.
    vm.became.push((now.card, spell));
    (now.how, now.card) = (how, spell);
    let exile = now.exile_afterwards;
    if how == CastHow::Done
        && let Some(at) = state.stack().iter().position(|id| *id == spell)
        && let Some(entry) = state.stack_entries_mut().get_mut(at)
    {
        entry.choices.exile_on_leave_stack |= exile;
    }
    true
}

/// The effect that waited for a cast goes on.
pub(crate) fn go_on(state: &mut GameState) -> Result<(), EngineError> {
    let now = state.resolution_vms().last();
    let waits = now.is_some_and(|vm| vm.cast_now.is_some());
    if !waits || is_casting(state) || state.casting().is_some() || state.asking().is_some() {
        return Ok(());
    }
    let outcome = super::run_vm_loop(state)?;
    crate::choices::after_resolution(state, outcome)
}

/// Before the step runs again: what was cast counts.
pub(crate) fn note(state: &mut GameState) {
    let Some(now) = state.resolution_vms_mut().last_mut() else {
        return;
    };
    let Some(now) = now.cast_now.take() else {
        return;
    };
    if now.how == CastHow::Done {
        let spell = state.evaluate_board().get(now.card);
        let mana_value = spell.map_or(0, |e| e.mana_value);
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.cast_so_far.push(mana_value);
        }
    }
}

/// Puts the chosen card on the stack. Whether that's all there was to do.
pub(crate) fn begin(state: &mut GameState) -> Result<bool, EngineError> {
    let now = state.resolution_vms().last();
    let now = now.and_then(|vm| vm.cast_now.as_deref()).cloned();
    let now = now.ok_or_else(|| EngineError::IllegalAction("nothing to cast".into()))?;
    let from = state.object(now.card).map(|o| o.zone);
    let from = from.ok_or_else(|| EngineError::IllegalAction("it's gone".into()))?;
    begin_cast_spell(state, now.who, now.card, now.option, from)?;
    Ok(!is_casting(state))
}

fn set(state: &mut GameState, now: Option<CastNow>) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.cast_now = now.map(Box::new);
    }
}

/// How this card can be cast now. "Without paying its mana cost" is an alternative cost, and there
/// can only be one of those (CR 118.9a).
fn ways(state: &mut GameState, now: &CastNow) -> Vec<CastOption> {
    set(state, Some(now.clone()));
    let all = crate::legality::enumerate_cast_options(state, now.who, now.card);
    let own_cost = |o: &CastOption| {
        use AltCastKind as K;
        let plain = [
            K::Normal,
            K::AdventureHalf,
            K::OmenHalf,
            K::SplitSecondHalf,
            K::ModalBackFace,
            K::Fuse,
            K::Spree,
        ];
        now.cost.is_none() || plain.contains(&o.alt_kind)
    };
    let can = |o: CastOption| {
        crate::legality::can_cast_spell_option(state, now.who, now.card, o.option_id)
    };
    let ways = all.into_iter().filter(own_cost).filter_map(can).collect();
    set(state, None);
    ways
}

fn in_words(state: &GameState, card: ObjectId, way: &CastOption) -> String {
    let def = state.object(card).and_then(|o| state.db().get(o.card_def));
    let face = def.and_then(|d| d.faces.get(usize::from(way.face_idx)));
    let name = face.map_or("It", |f| f.name.as_str());
    match way.alt_kind {
        _ if way.is_kicked => format!("{name}, kicked"),
        AltCastKind::Fuse => "Both halves".to_string(),
        AltCastKind::Normal
        | AltCastKind::AdventureHalf
        | AltCastKind::OmenHalf
        | AltCastKind::SplitSecondHalf
        | AltCastKind::ModalBackFace
        | AltCastKind::Spree => name.to_string(),
        other => format!("{name}, {other:?}").to_lowercase(),
    }
}

pub(crate) fn exec_cast_free(
    state: &mut GameState,
    step: &EffectStep,
    spec: Option<&CastFreeSpec>,
    any_number: bool,
) -> Result<StepExecOutcome, Stop> {
    let who = vm::resolve_step_actor(state, step);
    let none = CastFreeSpec::default();
    let spec = spec.unwrap_or(&none);
    let mut cards = vm::resolve_selector_objects(state, &step.subject);
    if let Some(filter) = spec.filter.as_deref() {
        if cards.is_empty() {
            cards = with_vm_eval(state, |ctx, _| {
                crate::filter::find_objects(state, filter, ctx)
            });
        } else {
            let fits = |id: &ObjectId| {
                with_vm_eval(state, |ctx, _| {
                    crate::filter::matches_object_filter(state, *id, filter, ctx)
                })
            };
            cards.retain(fits);
        }
    }
    let so_far = state
        .resolution_vms()
        .last()
        .map(|vm| vm.cast_so_far.clone());
    let so_far = so_far.unwrap_or_default();
    let most = match spec.up_to_count {
        _ if any_number => usize::MAX,
        Some(n) => usize::from(n),
        None => 1,
    };
    let left = spec.total_max_mv.as_deref().map(|total| {
        let total = with_vm_eval(state, |ctx, _| evaluate_amount(state, total, ctx));
        u32::try_from(total)
            .unwrap_or(0)
            .saturating_sub(so_far.iter().sum())
    });
    let offer = |card: ObjectId| CastNow {
        who,
        card,
        cost: match &spec.alternative_mana_cost {
            None if spec.without_paying_mana_cost => Some(ManaCost::default()),
            other => other.clone(),
        },
        transformed: spec.transformed,
        exile_afterwards: spec.exile_if_put_into_graveyard,
        option: 0,
        how: CastHow::Asking,
    };
    let mut all: Vec<(ObjectId, Vec<CastOption>)> = Vec::new();
    if so_far.len() < most {
        for card in cards {
            let small = left.is_none_or(|left| {
                let value = with_vm_eval(state, |ctx, _| {
                    crate::eval::object_mana_value(state, card, ctx)
                });
                value <= left
            });
            let ways = if small {
                ways(state, &offer(card))
            } else {
                Vec::new()
            };
            if !ways.is_empty() {
                all.push((card, ways));
            }
        }
    }
    let of = all.iter().map(|(card, _)| *card).collect();
    let picked = ask::which(state, who, About::CastNow, of, 0..=1)?;
    let picked = picked
        .first()
        .and_then(|id| all.iter().find(|(card, _)| card == id));
    let Some((card, ways)) = picked else {
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.cast_so_far.clear();
        }
        return Ok(if so_far.is_empty() {
            StepExecOutcome::Declined
        } else {
            StepExecOutcome::Done
        });
    };
    let way = if ways.len() > 1 {
        let words = ways.iter().map(|w| in_words(state, *card, w)).collect();
        ask::word(state, who, About::CastHow, words)?
    } else {
        0
    };
    let now = CastNow {
        option: ways[way].option_id,
        how: CastHow::Casting,
        ..offer(*card)
    };
    set(state, Some(now));
    Ok(StepExecOutcome::Casting)
}
