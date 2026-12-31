//! Both halves of a split card with fuse, cast as one spell (CR 702.102): first what the left one
//! says, then the right one. Each half has its own targets.

use magic_ir::{CardLayout, EffectStep, FaceDef, SpellAbility, StepGate};
use serde_json::Value;

use crate::names;

/// Whether that worked out.
pub(super) fn fuse(layout: CardLayout, faces: &mut [FaceDef]) -> bool {
    let [left, right] = faces else { return false };
    let fused = spell(left).zip(spell(right));
    let fused = fused.filter(|_| layout == CardLayout::Split);
    left.fused_spell_spec = fused.and_then(|(l, r)| both(l, r)).map(Box::new);
    left.fused_spell_spec.is_some()
}

fn spell(face: &FaceDef) -> Option<&SpellAbility> {
    face.abilities.iter().find_map(|a| match a {
        magic_ir::AbilityDef::Spell(s) => Some(s),
        _ => None,
    })
}

fn both(left: &SpellAbility, right: &SpellAbility) -> Option<SpellAbility> {
    if left.modal.is_some() || right.modal.is_some() {
        return None;
    }
    let mut second = serde_json::to_value(right).ok()?;
    further_targets(&mut second, left.targets.len());
    names::apart(&mut second, "f");
    let mut second: SpellAbility = serde_json::from_value(second).ok()?;
    moved_down(&mut second.effect, left.effect.len() as u16);
    let mut all = left.clone();
    all.additional_costs.extend(second.additional_costs);
    all.targets.extend(second.targets);
    all.effect.extend(second.effect);
    all.cast_restrictions.extend(second.cast_restrictions);
    all.x_cant_be_zero |= second.x_cant_be_zero;
    if all.cast_condition.is_some() && second.cast_condition.is_some() {
        return None;
    }
    all.cast_condition = all.cast_condition.or(second.cast_condition);
    names::tidy(&mut all.effect);
    Some(all)
}

/// These steps come after `by` others now, and some say which step they're about.
pub(super) fn moved_down(steps: &mut [EffectStep], by: u16) {
    for step in steps {
        match &mut step.gate {
            Some(
                StepGate::IfPrecedingAccepted { step_index }
                | StepGate::IfPrecedingDeclined { step_index },
            ) => *step_index += by,
            Some(StepGate::Combined {
                if_preceding_accepted: yes,
                if_preceding_declined: no,
                ..
            }) => {
                for i in yes.iter_mut().chain(no) {
                    *i += by;
                }
            }
            _ => {}
        }
    }
}

/// The second half's first target comes after all of the first half's.
fn further_targets(v: &mut Value, by: usize) {
    match v {
        Value::Object(m) => {
            if let Some(index) = m.get_mut("target").and_then(|t| t.get_mut("index"))
                && let Some(n) = index.as_u64()
            {
                *index = (n + by as u64).into();
            }
            m.values_mut().for_each(|x| further_targets(x, by));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| further_targets(x, by)),
        _ => {}
    }
}
