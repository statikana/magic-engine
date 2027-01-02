//! Other than what? "Other creatures" on a permanent are the ones that aren't this one. A spell isn't
//! among them anyway, so there it's the ones the spell has just spoken of: "Create two tokens. Destroy
//! all other creatures", "Target creature gets +3/+3. Other creatures you control get +1/+1".

use magic_ir::{
    AbilityDef, Amount, Condition, CountedThisWayKind, EffectOp, EffectStep, FilterFlags,
    ObjectFilter, ObjectPredicate, Ref, Selector, StepGate, SubtypeId, TargetSpec, ZoneMask,
};

use crate::names;

/// What the spell spoke of last.
enum Last {
    Known(Ref),
    /// What this step did something to: it gets a name.
    Step(usize),
    /// "Zombies you control".
    Kind(Vec<SubtypeId>),
}

pub(crate) fn settle(ability: &mut AbilityDef) {
    let spell = match ability {
        AbilityDef::Spell(spell) => spell,
        AbilityDef::Triggered(t) => return than(&mut t.effect, exiled_with_it),
        AbilityDef::Activated(a) => return than(&mut a.effect, exiled_with_it),
        _ => return,
    };
    than(&mut spell.effect, asks);
    another_target(&mut spell.targets);
    for mode in spell.modal.iter_mut().flat_map(|m| &mut m.modes) {
        than(&mut mode.effect, asks);
        another_target(&mut mode.targets);
    }
}

/// CR 115.3: "return target creature. Then return another target creature" can't be the same twice.
fn another_target(targets: &mut [TargetSpec]) {
    for t in targets.iter_mut().skip(1) {
        if !t.other_target && t.filter.flags.contains(FilterFlags::OTHER) {
            t.filter.flags.remove(FilterFlags::OTHER);
            t.other_target = true;
        }
    }
}

/// Whether it says "other" and nothing else says than what.
fn asks(f: &ObjectFilter) -> bool {
    let says = |p: &ObjectPredicate| {
        matches!(
            p,
            ObjectPredicate::OtherThan { .. }
                | ObjectPredicate::SameNameAs { .. }
                | ObjectPredicate::SharesWith { .. }
        )
    };
    f.flags.contains(FilterFlags::OTHER) && !f.extra.iter().any(says)
}

/// "Exile target creature. Return each other card exiled with ~": ~ isn't one of those.
fn exiled_with_it(f: &ObjectFilter) -> bool {
    asks(f) && f.extra.contains(&ObjectPredicate::ExiledWithSelf)
}

/// "If you sacrificed a permanent this way, you may return another": it's by whoever did that.
fn after_a_sacrifice(step: &EffectStep) -> bool {
    let Some(StepGate::Condition { condition }) = &step.gate else {
        return false;
    };
    matches!(&**condition, Condition::Compare { left, .. }
        if matches!(&**left, Amount::CountedThisWay { kind: CountedThisWayKind::SacrificedThisWay, .. }))
}

fn than(steps: &mut Vec<EffectStep>, asks: fn(&ObjectFilter) -> bool) {
    let mut last = None;
    let mut to_name = Vec::new();
    for (i, step) in steps.iter_mut().enumerate() {
        // "Attacking creatures get +1/+0 for each other attacking creature": than each of them.
        if let (EffectOp::Pump { .. }, Some(Amount::Count { of })) =
            (&step.op, step.amount.as_deref_mut())
            && asks(of)
        {
            of.extra
                .push(ObjectPredicate::OtherThan { of: Ref::Affected });
        }
        let copied = match &step.op {
            EffectOp::BecomeCopy { copy_source, .. } => meant(copy_source).map(Last::Known),
            _ => None,
        };
        let sacrificed = after_a_sacrifice(step).then_some(Last::Known(Ref::Sacrificed));
        let last_here = copied.as_ref().or(sacrificed.as_ref()).or(last.as_ref());
        // Damage is dealt to the others than what deals it. The engine knows that, but not what "those
        // creatures" are in the next step.
        let deals = match &step.op {
            EffectOp::Damage { source, .. } => source.as_deref(),
            _ => None,
        };
        let dealer = deals.and_then(meant);
        if let Selector::All { filter } = &mut step.subject
            && deals.is_some()
        {
            if let Some(of) = dealer.filter(|_| self::asks(filter)) {
                filter.extra.push(ObjectPredicate::OtherThan { of });
            }
        } else if let Selector::All { filter } = &mut step.subject
            && asks(filter)
        {
            match last_here {
                Some(Last::Known(of)) => {
                    let of = of.clone();
                    filter.extra.push(ObjectPredicate::OtherThan { of });
                }
                Some(Last::Step(n)) => {
                    to_name.push(*n);
                    let of = Ref::Binding { name: name(*n) };
                    filter.extra.push(ObjectPredicate::OtherThan { of });
                }
                Some(Last::Kind(kind)) => filter.subtypes_none.extend(kind.iter().copied()),
                None => {}
            }
        }
        last = match (&step.op, &step.subject) {
            (EffectOp::CreateToken { .. } | EffectOp::Sacrifice { .. }, _)
            | (
                EffectOp::Reveal {
                    look_only: true, ..
                },
                _,
            ) => Some(match &step.bind_as {
                Some(name) => Last::Known(Ref::Binding { name: name.clone() }),
                None => Last::Step(i),
            }),
            // "Exile all cards from your hand. Put all other cards exiled with ~ into your hand".
            (EffectOp::Exile { .. }, Selector::All { filter })
                if !filter
                    .zones
                    .intersects(ZoneMask::BATTLEFIELD | ZoneMask::EXILE)
                    && !filter.zones.is_empty() =>
            {
                Some(match &step.bind_as {
                    Some(name) => Last::Known(Ref::Binding { name: name.clone() }),
                    None => Last::Step(i),
                })
            }
            (_, Selector::All { filter }) if only_a_kind(filter) => {
                Some(Last::Kind(filter.subtypes_any.to_vec()))
            }
            (_, subject) => meant(subject).map(Last::Known).or(last),
        };
    }
    if to_name.is_empty() {
        return;
    }
    for n in to_name {
        steps[n].bind_as = Some(name(n));
    }
    names::tidy(steps);
}

fn name(step: usize) -> String {
    format!("others{step}")
}

fn meant(subject: &Selector) -> Option<Ref> {
    match subject {
        Selector::Target { index } => Some(Ref::Target { index: *index }),
        Selector::Binding { name } => Some(Ref::Binding { name: name.clone() }),
        _ => None,
    }
}

fn only_a_kind(f: &ObjectFilter) -> bool {
    let kind = ObjectFilter {
        subtypes_any: f.subtypes_any.clone(),
        types_any: f.types_any,
        controller: f.controller,
        zones: f.zones,
        ..Default::default()
    };
    !f.subtypes_any.is_empty() && *f == kind
}
