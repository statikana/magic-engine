//! What a spell or an ability costs can go by what it targets: "costs {2} less to cast if it targets a
//! creature", "spells that target this creature cost {2} more", strive. The targets are chosen before the
//! cost is known (CR 601.2c, 601.2f), so whether it can be cast at all goes by the cheapest targets there
//! are, and while they're chosen only those are offered that can still be paid for.

use magic_ir::{
    AbilityDef, Amount, Condition, CostDelta, ObjectFilter, ObjectPredicate, SpellOrAbilityFilter,
    StaticBody, StaticDef, TargetSpec, Zone,
};

use crate::costs::{EffectiveCostBreakdown, object_might_have_static};
use crate::observe::given_statics;
use crate::state::{GameState, LayerCache, StackEntry, StackEntryKind};
use crate::targets::{
    TargetSourceInfo, effective_target_bounds_cached, legal_targets_for_spec_cached,
};
use crate::{ObjectId, PlayerId, StackItemId, TargetRef};

fn filter_asks(filter: &ObjectFilter) -> bool {
    use ObjectPredicate as P;
    filter.extra.iter().any(|p| match p {
        P::Targets { .. }
        | P::TargetsFilter { .. }
        | P::TargetsYouOrFilter { .. }
        | P::TargetsPlayer { .. }
        | P::WithSingleTarget
        | P::SingleTargetFilter { .. }
        | P::SingleTargetPlayer { .. } => true,
        P::AnyOf { filters } | P::NoneOf { filters } => filters.iter().any(filter_asks),
        _ => false,
    })
}

fn condition_asks(condition: &Condition) -> bool {
    match condition {
        Condition::And { of } | Condition::Or { of } => of.iter().any(condition_asks),
        Condition::Not { of } | Condition::AsCast { of } => condition_asks(of),
        Condition::MatchesFilter { filter, .. } => filter_asks(filter),
        Condition::AbilityTargetsFilter { .. } | Condition::TargetsStackSpell { .. } => true,
        _ => false,
    }
}

fn amount_asks(amount: &Amount) -> bool {
    match amount {
        Amount::TargetsBeyondFirst
        | Amount::TargetsCount
        | Amount::TargetsMatchingCount { .. }
        | Amount::TargetColorsCount
        | Amount::TargetCounterCount { .. }
        | Amount::TargetPower
        | Amount::TargetsTotalManaValue => true,
        Amount::Negate { of }
        | Amount::AsCast { of }
        | Amount::Mul { of, .. }
        | Amount::Half { of, .. } => amount_asks(of),
        Amount::Sum { args } | Amount::Min { args } | Amount::Max { args } => {
            args.iter().any(amount_asks)
        }
        Amount::Difference { left, right } => amount_asks(left) || amount_asks(right),
        _ => false,
    }
}

fn delta_asks(delta: &CostDelta) -> bool {
    delta.per_target_life.is_some() || delta.per.as_deref().is_some_and(amount_asks)
}

fn static_asks(st: &StaticDef) -> bool {
    let StaticBody::CostModifier { affects, delta, .. } = &st.body else {
        return false;
    };
    let whose = match affects {
        SpellOrAbilityFilter::SelfObj => false,
        SpellOrAbilityFilter::Spell { filter, .. } => filter_asks(filter),
        SpellOrAbilityFilter::Ability {
            targets_self,
            targets_attached,
            targets_filter,
            ..
        } => *targets_self || *targets_attached || targets_filter.is_some(),
    };
    whose || delta_asks(delta) || st.condition.as_deref().is_some_and(condition_asks)
}

/// Whether anything here makes the cost of this spell, or of this object's abilities, go by targets.
pub(crate) fn asked_about(state: &GameState, object: ObjectId, cache: &LayerCache) -> bool {
    let by_itself = |ability: &AbilityDef| {
        let AbilityDef::Activated(act) = ability else {
            return false;
        };
        let less = act.activation_cost_reduction.as_ref();
        less.is_some_and(|r| {
            delta_asks(&r.delta) || r.condition.as_deref().is_some_and(condition_asks)
        })
    };
    let card = state
        .object(object)
        .and_then(|o| state.db().get(o.card_def));
    let mut faces = card.into_iter().flat_map(|c| &c.faces);
    if faces.any(|f| f.abilities.iter().any(by_itself))
        || object_might_have_static(state, object, static_asks)
    {
        return true;
    }
    let playing = state.players().iter().filter(|p| !p.lost);
    let mut around = playing
        .flat_map(|p| p.battlefield.iter().chain(&p.command))
        .chain(state.stack());
    around.any(|&id| {
        object_might_have_static(state, id, static_asks)
            || given_statics(state, id, cache).any(static_asks)
    })
}

/// The game as it is once this spell has these targets. `None` when no cost asks about them.
pub(crate) fn at(
    state: &GameState,
    caster: PlayerId,
    spell: ObjectId,
    targets: &[TargetRef],
    cache: &LayerCache,
) -> Option<GameState> {
    if targets.is_empty() || !asked_about(state, spell, cache) {
        return None;
    }
    let mut then = state.clone();
    let on_stack = then.object_mut(spell)?;
    on_stack.zone = Zone::Stack;
    on_stack.controller = caster;
    let is_it =
        |e: &&mut StackEntry| matches!(e.kind, StackEntryKind::Spell { object } if object == spell);
    if let Some(entry) = then.stack_entries_mut().iter_mut().find(is_it) {
        entry.targets = targets.to_vec();
    } else {
        then.stack_entries_mut().push(StackEntry {
            id: StackItemId(u32::MAX),
            kind: StackEntryKind::Spell { object: spell },
            controller: caster,
            choices: Default::default(),
            targets: targets.to_vec(),
            x_value: 0,
            paid_mana_colors: Default::default(),
        });
    }
    Some(then)
}

/// How dear it is, to compare one choice of targets with another.
type Price = (u32, usize);

pub(crate) fn price(cost: &EffectiveCostBreakdown) -> Price {
    (cost.locked_mana.mana_value(), cost.non_mana_costs.len())
}

/// What's chosen already, and of the rest as many as it must have, those that make it cheapest. One it
/// needn't have is in it when that makes it cheaper still. The targets before `from` are settled.
pub(crate) fn cheapest(
    state: &GameState,
    specs: &[TargetSpec],
    info: &TargetSourceInfo<'_>,
    chosen: &[Vec<TargetRef>],
    from: usize,
    cache: &LayerCache,
    price: &dyn Fn(&[TargetRef]) -> Option<Price>,
) -> Vec<TargetRef> {
    let mut all: Vec<TargetRef> = chosen.iter().flatten().copied().collect();
    for (i, spec) in specs.iter().enumerate().skip(from) {
        let picked = chosen.get(i).map_or(&[][..], Vec::as_slice);
        let (min, max) = effective_target_bounds_cached(state, spec, info, cache);
        let mut left = legal_targets_for_spec_cached(state, spec, info, picked, cache);
        for n in picked.len()..usize::from(max) {
            let with = |t: &TargetRef| {
                let mut with = all.clone();
                with.push(*t);
                price(&with)
            };
            let each = left.iter().enumerate();
            let best = each.filter_map(|(at, t)| Some((with(t)?, at))).min();
            let Some((cost, at)) = best else { break };
            if n >= usize::from(min) && price(&all).is_some_and(|now| now <= cost) {
                break;
            }
            all.push(left.remove(at));
        }
    }
    all
}
