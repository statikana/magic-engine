//! What attacking and blocking cost: "creatures can't attack you unless their controller pays {2} for
//! each of those creatures" (CR 508.1g, 509.1d). It's paid as the attack or the blocks are confirmed.

use magic_ir::{ManaCost, PriceToFight, RuleMod, WhoIsAttacked};

use crate::action::{AttackTarget, TargetRef};
use crate::eval::{BoardView, EvalContext, evaluate_amount};
use crate::id::{ObjectId, PlayerId};
use crate::layers::predicates::ActiveRuleModEntry;
use crate::mana::{ManaSpendContext, ManaSpendContextKind};
use crate::state::{EngineError, GameState, LayerCache};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FightPrice {
    pub mana: ManaCost,
    pub life: u32,
    /// There's no price for it: it can't.
    pub never: bool,
}

impl FightPrice {
    pub fn is_free(&self) -> bool {
        !self.never && self.life == 0 && self.mana.generic == 0 && self.mana.pips.is_empty()
    }

    pub(crate) fn add(&mut self, more: &Self) {
        self.life += more.life;
        self.never |= more.never;
        self.add_mana(&more.mana);
    }

    fn add_mana(&mut self, more: &ManaCost) {
        self.mana.generic = self.mana.generic.saturating_add(more.generic);
        self.mana.pips.extend(more.pips.iter().cloned());
    }
}

/// The rules of this kind that hold now, and whose they are.
fn all<'a>(
    state: &'a GameState,
    cache: &'a LayerCache,
) -> impl Iterator<Item = (PlayerId, &'a ActiveRuleModEntry, &'a PriceToFight)> {
    let of = |p: &crate::state::PlayerState| cache.player(p.id).map(|e| (p.id, e));
    let players = state.players().iter().filter_map(of);
    players.flat_map(|(who, e)| {
        e.active_rule_mods
            .iter()
            .filter_map(move |rm| match &rm.rule {
                RuleMod::PriceToFight { price } => Some((who, rm, &**price)),
                _ => None,
            })
    })
}

pub(crate) fn any(state: &GameState, cache: &LayerCache) -> bool {
    all(state, cache).next().is_some()
}

/// It's one of these, or one of these players controls it.
fn is_among(state: &GameState, creature: ObjectId, about: &[TargetRef]) -> bool {
    let whose = state.object(creature).map(|o| o.controller);
    about.iter().any(|one| match one {
        TargetRef::Object { id } => *id == creature,
        TargetRef::Player { id } => whose == Some(*id),
        TargetRef::Stack { .. } => false,
    })
}

fn total(
    state: &GameState,
    cache: &LayerCache,
    creature: ObjectId,
    applies: impl Fn(PlayerId, &PriceToFight) -> bool,
) -> FightPrice {
    let mut total = FightPrice::default();
    for (whose, rule, price) in all(state, cache) {
        let about = rule.about.as_ref();
        if !applies(whose, price) || !about.is_none_or(|about| is_among(state, creature, about)) {
            continue;
        }
        let source = rule.source;
        let mut ctx = match source {
            Some(source) => EvalContext::for_source(whose, source),
            None => EvalContext::new(whose),
        }
        .with_board(BoardView::Cached(cache));
        let it = match (&price.who, source) {
            (magic_ir::Affected::Filter { filter }, _) => {
                crate::filter::matches_object_filter(state, creature, filter, &ctx)
            }
            (who, Some(source)) => {
                crate::combat::affected_matches(state, cache, source, whose, who, creature)
            }
            _ => false,
        };
        if !it {
            continue;
        }
        if let Some(mana) = &price.mana {
            total.add_mana(mana);
        }
        if let Some(amount) = &price.generic {
            ctx.affected = Some(creature);
            let n = evaluate_amount(state, amount, &ctx).max(0).unsigned_abs();
            total.mana.generic = total.mana.generic.saturating_add(n);
        }
        total.life += u32::from(price.life);
        total.never |= price.never;
    }
    total
}

/// For this one to attack there, whose `defender` that is.
pub(crate) fn to_attack(
    state: &GameState,
    cache: &LayerCache,
    attacker: ObjectId,
    target: AttackTarget,
    defender: PlayerId,
) -> FightPrice {
    let player = matches!(target, AttackTarget::Player { .. });
    let walker = matches!(target, AttackTarget::Planeswalker { .. });
    total(state, cache, attacker, |whose, price| {
        let there = match price.whom {
            None => true,
            Some(_) if whose != defender => false,
            Some(WhoIsAttacked::You) => player,
            Some(WhoIsAttacked::YouOrYourPlaneswalkers) => player || walker,
            Some(WhoIsAttacked::YouOrYourPermanents) => true,
            Some(WhoIsAttacked::YourPlaneswalkers) => walker,
        };
        price.to_attack && there
    })
}

pub(crate) fn to_block(state: &GameState, cache: &LayerCache, blocker: ObjectId) -> FightPrice {
    total(state, cache, blocker, |_, price| price.to_block)
}

fn paying(player: PlayerId) -> ManaSpendContext {
    ManaSpendContext {
        player,
        kind: ManaSpendContextKind::WardOrCost,
        ..Default::default()
    }
}

pub(crate) fn could_pay(
    state: &GameState,
    cache: &LayerCache,
    player: PlayerId,
    price: &FightPrice,
) -> bool {
    if price.never {
        return false;
    }
    if price.is_free() {
        return true;
    }
    let ctx = paying(player);
    if price.life > 0 {
        // CR 119.4
        let has = state.player(player).map_or(0, |p| p.life);
        let cant = crate::mana::is_cant_pay_life_cached(state, player, &ctx, cache);
        if cant || i64::from(has) < i64::from(price.life) {
            return false;
        }
    }
    crate::auto_tap::could_pay(state, player, &price.mana, &ctx)
}

pub(crate) fn pay(
    state: &mut GameState,
    player: PlayerId,
    price: &FightPrice,
) -> Result<(), EngineError> {
    if price.is_free() {
        return Ok(());
    }
    crate::auto_tap::pay_or_tap(state, player, &price.mana, &paying(player))?;
    if price.life > 0 {
        crate::life::lose(state, player, price.life as i32);
    }
    Ok(())
}
