//! Targets are chosen before anything happens, so what a target waits for has to be known by then: "if
//! this was kicked, destroy target land" (CR 601.2c). "If you win", "if you discarded a land card this
//! way" and "if you control a Swamp" aren't: the target is chosen all the same, and nothing is done to
//! it if that isn't so.

use magic_ir::{AbilityDef, Amount, Condition, TargetSpec};

pub(crate) fn settle(ability: &mut AbilityDef) {
    match ability {
        AbilityDef::Spell(s) => {
            always(&mut s.targets);
            let modes = s.modal.iter_mut().flat_map(|m| &mut m.modes);
            modes.for_each(|m| always(&mut m.targets));
        }
        AbilityDef::Activated(a) => always(&mut a.targets),
        AbilityDef::Triggered(t) => always(&mut t.targets),
        _ => {}
    }
}

fn always(targets: &mut [TargetSpec]) {
    for t in targets {
        if t.condition.as_deref().is_some_and(|c| !known(c)) {
            t.condition = None;
        }
    }
}

/// How it was cast.
fn known(c: &Condition) -> bool {
    match c {
        Condition::Not { of } => known(of),
        Condition::And { of } | Condition::Or { of } => of.iter().all(known),
        Condition::Compare { left, .. } => matches!(
            **left,
            Amount::X
                | Amount::KickedCount { .. }
                | Amount::ManaSpentToCast { .. }
                | Amount::ColorsOfManaSpentToCast
                | Amount::CostPaidCount { .. }
        ),
        _ => matches!(
            c,
            Condition::Kicked { .. }
                | Condition::GiftPromised
                | Condition::SpellWasBargained
                | Condition::AltCostPaid { .. }
                | Condition::AdditionalCostPaid { .. }
                | Condition::PaidNamedAltCost { .. }
                | Condition::ManaColorSpentToCast { .. }
                | Condition::SameColorManaSpentAtLeast { .. }
                | Condition::TreasureManaSpentToCast
        ),
    }
}
