//! Damage that is prevented (CR 615): which damage that is, for a static ability and for what a spell
//! or ability set up, and what follows it.

use std::sync::Arc;

use magic_ir::{
    Affected, AfterPrevented, CardTypeMask, CounterId, DamageBy, DamageFilter, DamageInstead,
    DamagePreventionSpec, MuchPrevented, ObjectFilter, PlayerFilter, PlayerRef,
    ReflexiveTriggerSpec, Selector, TriggerDef, Zone,
};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::action::TargetRef;
use crate::ask::{self, About, Stop};
use crate::effects::vm::{vm_controller, vm_source};
use crate::eval::{BoardView, EvalContext, evaluate_amount};
use crate::filter::{matches_lki_filter, matches_object_filter, matches_player_filter};
use crate::id::{ObjectId, PlayerId};
use crate::state::{
    DamagePreventionShield, DirtyMask, GameState, LayerCache, LkiSnapshot, ResolutionBinding,
    ShieldRemaining, StackEntryKind, opt_arc_serde,
};
use crate::triggers::{PendingReflexiveTrigger, PendingTrigger, TriggerMode, TriggerSourceKind};

/// When it's over, the sooner the less.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Until {
    EndOfCombat,
    EndOfTurn,
    /// The next turn of whoever made it, and not this one.
    TheirNextTurn {
        made: u32,
    },
}

impl Until {
    pub(crate) fn of(state: &GameState, duration: Option<magic_ir::Duration>) -> Self {
        match duration {
            Some(magic_ir::Duration::UntilEndOfCombat) => Self::EndOfCombat,
            Some(magic_ir::Duration::UntilYourNextTurn) => Self::TheirNextTurn {
                made: state.turn_number(),
            },
            _ => Self::EndOfTurn,
        }
    }
}

/// Damage that's about to be dealt.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Damage {
    pub by: Option<ObjectId>,
    pub to: TargetRef,
    pub combat: bool,
    pub amount: u32,
}

/// What follows, and what the spell or ability that said so knew.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Follows {
    pub then: AfterPrevented,
    pub source: ObjectId,
    #[serde(with = "opt_arc_serde")]
    pub source_lki: Option<Arc<LkiSnapshot>>,
    pub controller: PlayerId,
    /// What was targeted, by each of its targets.
    pub aimed: Vec<Vec<TargetRef>>,
    pub x_value: u32,
    pub bindings: Vec<ResolutionBinding>,
    pub became: Vec<(ObjectId, ObjectId)>,
    pub did: Vec<crate::did::Did>,
}

struct Whose<'a> {
    state: &'a GameState,
    cache: &'a LayerCache,
    about: EvalContext<'a>,
}

impl<'a> Whose<'a> {
    fn new(
        state: &'a GameState,
        cache: &'a LayerCache,
        made_by: Option<ObjectId>,
        you: PlayerId,
    ) -> Self {
        let about = EvalContext {
            source: made_by,
            ..EvalContext::new(you).with_board(BoardView::Cached(cache))
        };
        Self {
            state,
            cache,
            about,
        }
    }

    fn fits(&self, id: ObjectId, filter: &ObjectFilter) -> bool {
        match self.state.lki(id) {
            Some(gone) if self.cache.get(id).is_none() => {
                matches_lki_filter(self.state, gone, filter, &self.about)
            }
            _ => matches_object_filter(self.state, id, filter, &self.about),
        }
    }

    fn is(&self, id: ObjectId, one: &Affected) -> bool {
        let this = self.about.source;
        match one {
            Affected::SelfObj => this == Some(id),
            Affected::AttachedTo => {
                let this = this.and_then(|t| self.state.object(t));
                this.is_some_and(|t| t.attached_to == Some(id))
            }
            Affected::Filter { filter } => self.fits(id, filter),
        }
    }

    fn is_by(&self, id: Option<ObjectId>, by: &DamageBy) -> bool {
        let (Some(id), this) = (id, self.about.source) else {
            return false;
        };
        let mut blocks = self.state.combat().blockers.iter();
        match by {
            DamageBy::These { affected } => self.is(id, affected),
            DamageBy::BlockingThis => blocks.any(|b| Some(b.attacker) == this && b.blocker == id),
            DamageBy::BlockedByThis => blocks.any(|b| Some(b.blocker) == this && b.attacker == id),
        }
    }

    fn is_that(&self, damage: Damage, which: &DamageFilter) -> bool {
        if which.combat.is_some_and(|c| c != damage.combat)
            || which.at_most.is_some_and(|n| damage.amount > n.into())
            || which.at_least.is_some_and(|n| damage.amount < n.into())
            || which
                .by
                .as_ref()
                .is_some_and(|by| !self.is_by(damage.by, by))
        {
            return false;
        }
        let by_one = || {
            let (Some(by), Some(one)) = (damage.by, &which.to) else {
                return false;
            };
            which.both_ways && self.is(by, one)
        };
        let to_it = match damage.to {
            _ if which.to.is_none() && which.to_player.is_none() => true,
            TargetRef::Player { id } => which.to_player.is_some_and(|relation| {
                let who = PlayerFilter { relation };
                matches_player_filter(self.state, id, &who, &self.about)
            }),
            TargetRef::Object { id } => which.to.as_ref().is_some_and(|one| self.is(id, one)),
            TargetRef::Stack { .. } => false,
        };
        to_it || by_one()
    }

    fn much(&self, much: &MuchPrevented, amount: u32) -> u32 {
        match much {
            MuchPrevented::All => amount,
            MuchPrevented::AllBut { n } => amount.saturating_sub((*n).into()),
            MuchPrevented::UpTo { amount: n } => {
                amount.min(evaluate_amount(self.state, n, &self.about).max(0) as u32)
            }
            MuchPrevented::Half { rounded_up: true } => amount.div_ceil(2),
            MuchPrevented::Half { rounded_up: false } => amount / 2,
        }
    }
}

/// For a static ability of `made_by`.
pub(crate) fn fits(
    state: &GameState,
    cache: &LayerCache,
    (made_by, you): (ObjectId, PlayerId),
    which: &DamageFilter,
    damage: Damage,
) -> bool {
    Whose::new(state, cache, Some(made_by), you).is_that(damage, which)
}

pub(crate) fn much(
    state: &GameState,
    cache: &LayerCache,
    (made_by, you): (Option<ObjectId>, PlayerId),
    much: &MuchPrevented,
    amount: u32,
) -> u32 {
    Whose::new(state, cache, made_by, you).much(much, amount)
}

pub(crate) fn shield_fits(
    state: &GameState,
    cache: &LayerCache,
    shield: &DamagePreventionShield,
    damage: Damage,
) -> bool {
    if shield.remaining == ShieldRemaining::Finite(0) {
        return false;
    }
    let also_by =
        |one| shield.damage.both_ways && damage.by.map(|id| TargetRef::Object { id }) == Some(one);
    if shield.to.is_some_and(|to| damage.to != to && !also_by(to))
        || shield.by.is_some_and(|by| damage.by != Some(by))
    {
        return false;
    }
    Whose::new(state, cache, shield.made_by, shield.controller).is_that(damage, &shield.damage)
}

/// Who the damage goes to instead, if that's what this is about. `aimed`: who a spell said it is.
pub(crate) fn goes_to(
    state: &GameState,
    cache: &LayerCache,
    (made_by, you): (Option<ObjectId>, PlayerId),
    instead: &DamageInstead,
    aimed: Option<TargetRef>,
    damage: Damage,
) -> Option<TargetRef> {
    let to = match instead {
        DamageInstead::To { who } => aimed.or_else(|| match who {
            Selector::SelfObj => made_by.map(|id| TargetRef::Object { id }),
            Selector::AttachedTo => {
                let on = made_by.and_then(|t| state.object(t))?.attached_to?;
                Some(TargetRef::Object { id: on })
            }
            Selector::PlayerRef {
                player: PlayerRef::You,
            } => Some(TargetRef::Player { id: you }),
            _ => None,
        }),
        DamageInstead::ToWhose { source, owner } => {
            let of = match (source, damage.to) {
                (true, _) => damage.by?,
                (false, TargetRef::Object { id }) => id,
                (false, _) => return None,
            };
            let now = cache.get(of).map(|e| e.controller);
            let there = state.object(of);
            let gone = || state.lki(of).map(|l| (l.controller, l.owner));
            let (controller, owns) = there.map(|o| (o.controller, o.owner)).or_else(gone)?;
            let id = if *owner {
                owns
            } else {
                now.unwrap_or(controller)
            };
            Some(TargetRef::Player { id })
        }
        _ => None,
    }?;
    // CR 614.9a: it stays where it is if it can't be dealt there.
    let there = match to {
        TargetRef::Player { id } => state.player(id).is_some_and(|p| !p.lost),
        TargetRef::Object { id } => cache.get(id).is_some_and(|e| {
            let hurt = CardTypeMask::CREATURE | CardTypeMask::PLANESWALKER | CardTypeMask::BATTLE;
            e.types.intersects(hurt)
        }),
        TargetRef::Stack { .. } => false,
    };
    (there && to != damage.to).then_some(to)
}

/// What's left of the damage where it was going, when `much` of it is replaced.
pub(crate) fn becomes(
    state: &GameState,
    cache: &LayerCache,
    whose: (Option<ObjectId>, PlayerId),
    instead: &DamageInstead,
    (amount, much): (u32, u32),
) -> u32 {
    match instead {
        DamageInstead::To { .. } | DamageInstead::ToWhose { .. } | DamageInstead::Nothing => {
            amount - much
        }
        DamageInstead::Times { n } => amount.saturating_mul(u32::from(*n)),
        DamageInstead::Plus { amount: more } => {
            let about = Whose::new(state, cache, whose.0, whose.1).about;
            amount.saturating_add_signed(evaluate_amount(state, more, &about))
        }
        DamageInstead::Half { rounded_up: true } => amount.div_ceil(2),
        DamageInstead::Half { rounded_up: false } => amount / 2,
        DamageInstead::Exactly { n } => u32::from(*n),
    }
}

/// Sets up what a spell or ability prevents. `whom`: the one it's for, if it isn't what `spec.damage`
/// says.
pub fn create_prevention_shield(
    state: &mut GameState,
    controller: PlayerId,
    spec: &DamagePreventionSpec,
    whom: Option<TargetRef>,
    about: Prevention,
) -> Option<u32> {
    let remaining = match spec.next {
        false => ShieldRemaining::Infinite,
        true if about.amount == 0 => return None,
        true => ShieldRemaining::Finite(about.amount),
    };
    // "Is dealt to target creature instead": nothing, without that creature.
    let redirect_to = about.goes_to;
    if matches!(spec.instead, Some(DamageInstead::To { .. })) && redirect_to.is_none() {
        return None;
    }
    let until = Until::of(state, spec.duration);
    let id = state.allocate_shield_id();
    let shield = DamagePreventionShield {
        id,
        controller,
        made_by: about.made_by,
        damage: about.damage.unwrap_or_else(|| spec.damage.clone()),
        to: whom,
        by: about.by,
        much: spec.much.clone(),
        remaining,
        next_event_only: spec.once,
        until,
        redirect_to,
        instead: spec.instead.clone(),
        then: about.then,
    };
    state.prevention_shields_mut().push(shield);
    state.mark_dirty(DirtyMask::COMBAT | DirtyMask::PLAYER_STATE);
    Some(id)
}

/// What a prevention is about, as it resolves.
#[derive(Debug, Clone, Default)]
pub struct Prevention {
    /// Of a "next 3 damage".
    pub amount: u32,
    pub made_by: Option<ObjectId>,
    /// The one whose damage it is.
    pub by: Option<ObjectId>,
    /// Instead of what the ability says, when something about it was chosen.
    pub damage: Option<DamageFilter>,
    pub then: Option<Arc<Follows>>,
    /// The one it's dealt to instead.
    pub goes_to: Option<TargetRef>,
}

/// Every source there is to choose (CR 609.7a): permanents, spells, and what abilities are from.
fn sources(state: &GameState) -> Vec<ObjectId> {
    let players = state.players().iter();
    let on_table = players.flat_map(|p| p.battlefield.iter().copied());
    let on_stack = state.stack_entries().iter().rev().map(|e| match e.kind {
        StackEntryKind::Spell { object } => object,
        StackEntryKind::Activated { source, .. } | StackEntryKind::Triggered { source, .. } => {
            source
        }
    });
    let mut all: Vec<ObjectId> = Vec::new();
    for id in on_stack.chain(on_table) {
        if !all.contains(&id) {
            all.push(id);
        }
    }
    all
}

/// "Prevent all damage a red source of your choice would deal this turn".
pub(crate) fn exec_prevent_damage(
    state: &mut GameState,
    spec: &DamagePreventionSpec,
    amount: u32,
    whom: Vec<Option<TargetRef>>,
    by_these: Option<Vec<ObjectId>>,
) -> Result<(), Stop> {
    let you = vm_controller(state);
    let made_by = vm_source(state);
    let mut damage = spec.damage.clone();
    if spec.chosen_color {
        let color = crate::effects::counters_mods::choose_color(state, you)?;
        if let Some(DamageBy::These {
            affected: Affected::Filter { filter },
        }) = &mut damage.by
        {
            filter.colors_any |= color;
        }
    }
    let by: Vec<Option<ObjectId>> = if spec.chosen {
        let all = sources(state);
        let board = state.evaluate_board();
        let whose = Whose::new(state, board, made_by, you);
        let by = |id: &ObjectId| {
            let by = damage.by.as_ref();
            by.is_none_or(|by| whose.is_by(Some(*id), by))
        };
        let fitting: Vec<ObjectId> = all.into_iter().filter(by).collect();
        let one = ask::which(state, you, About::SourceOfDamage, fitting, 1..=1)?;
        if one.is_empty() {
            return Ok(());
        }
        one.into_iter().map(Some).collect()
    } else if let Some(these) = by_these {
        these.into_iter().map(Some).collect()
    } else {
        vec![None]
    };
    let then = spec.then.as_deref().map(|then| {
        let vm = state.resolution_vms().last();
        let source = made_by.unwrap_or(crate::state::NONE_OBJECT_ID);
        let frame = state.resolution_frames().last();
        let all = |vm: &crate::state::ResolutionVmState| match vm.targets_by_spec.is_empty() {
            true => vm.targets.iter().map(|t| vec![*t]).collect(),
            false => vm.targets_by_spec.clone(),
        };
        Arc::new(Follows {
            then: then.clone(),
            source,
            source_lki: crate::picture::remembered(state, source),
            controller: you,
            aimed: vm.map(all).unwrap_or_default(),
            x_value: vm.map_or(0, |v| v.x_value),
            bindings: frame.map(|f| f.bindings.clone()).unwrap_or_default(),
            became: vm.map(|v| v.became.clone()).unwrap_or_default(),
            did: vm.map(|v| v.did.clone()).unwrap_or_default(),
        })
    });
    let goes_to = match &spec.instead {
        Some(DamageInstead::To { who }) => {
            let all = crate::effects::vm::resolve_selector_targets(state, who);
            all.first().copied()
        }
        _ => None,
    };
    for one in &whom {
        for by in &by {
            let about = Prevention {
                amount,
                made_by,
                by: *by,
                damage: (damage != spec.damage).then(|| damage.clone()),
                then: then.clone(),
                goes_to,
            };
            create_prevention_shield(state, you, spec, *one, about);
        }
    }
    Ok(())
}

/// For the follow-up of a static ability: it only knows what it's on.
pub(crate) fn of_static(
    state: &GameState,
    then: &AfterPrevented,
    source: ObjectId,
    controller: PlayerId,
) -> Follows {
    Follows {
        then: then.clone(),
        source,
        source_lki: crate::picture::remembered(state, source),
        controller,
        aimed: Vec::new(),
        x_value: 0,
        bindings: Vec::new(),
        became: Vec::new(),
        did: Vec::new(),
    }
}

/// `prevented` damage was: what comes of that waits until the rest of it has been dealt.
pub(crate) fn follow_up(state: &mut GameState, what: &Follows, prevented: u32, damage: Damage) {
    let n = prevented as i32;
    let id = |t: TargetRef| match t {
        TargetRef::Object { id } => Some(id),
        _ => None,
    };
    let source_lki = what.source_lki.clone();
    let source_lki = source_lki
        .unwrap_or_else(|| Arc::new(crate::picture::nothing(what.source, what.controller)));
    let event_lki = damage.by.and_then(|s| crate::picture::remembered(state, s));
    let event_player = match damage.to {
        TargetRef::Player { id } => Some(id),
        _ => None,
    };
    let mut bindings = what.bindings.clone();
    if let Some(hit) = id(damage.to) {
        bindings.push(ResolutionBinding {
            name: AfterPrevented::HIT.into(),
            objects: vec![hit],
            lki: crate::picture::remembered(state, hit).into_iter().collect(),
            expected: false,
        });
    }
    if what.then.triggers {
        // Once for all the damage that was prevented at the same time (CR 615.13).
        let mut waiting = state.pending_reflexive_triggers_mut().iter_mut();
        let same = waiting.find(|t| {
            t.source == what.source
                && t.controller == what.controller
                && t.spec.effect == what.then.effect
        });
        if let Some(same) = same {
            same.event_amount = same.event_amount.map(|a| a.saturating_add(n));
            return;
        }
        crate::triggers::queue_reflexive_trigger(
            state,
            PendingReflexiveTrigger {
                became: what.became.clone(),
                did: what.did.clone(),
                id: 0,
                controller: what.controller,
                source: what.source,
                source_lki,
                spec: ReflexiveTriggerSpec {
                    targets: what.then.targets.clone(),
                    effect: what.then.effect.clone(),
                    modal: None,
                    text: None,
                    event_filter: None,
                    object_filter: None,
                },
                event_object: damage.by,
                event_lki,
                event_player,
                event_amount: Some(n),
                bindings,
                x_value: what.x_value,
                paid_with: Vec::new(),
            },
        );
        return;
    }
    let order = state.allocate_trigger_order();
    let on_what: SmallVec<[magic_ir::ManaColor; 6]> = SmallVec::new();
    state.pending_triggers_mut().push(PendingTrigger {
        order,
        mode: TriggerMode::AtOnce,
        source: what.source,
        source_lki,
        controller: what.controller,
        kind: TriggerSourceKind::Reflexive { reflexive_id: 0 },
        trigger_def: TriggerDef::of(magic_ir::EventKind::DealsDamage),
        condition: None,
        targets: Vec::new(),
        effect: what.then.effect.clone(),
        modal: None,
        event_object: damage.by,
        event_lki,
        event_player,
        event_amount: Some(n),
        event_item: None,
        defending_player: None,
        last_tapped_mana_colors: on_what,
        is_look_back: false,
        x_value: what.x_value,
        bindings,
        batch: None,
        aimed: what.aimed.clone(),
        became: what.became.clone(),
        did: what.did.clone(),
    });
}

/// What is for one that isn't there any more, or for damage of something that isn't (CR 400.7).
pub fn prune_stale_prevention_shields(state: &mut GameState) {
    let mut shields = std::mem::take(state.prevention_shields_mut());
    shields.retain(|s| {
        let gone = match s.to {
            Some(TargetRef::Object { id }) => {
                let there = state
                    .object(id)
                    .is_some_and(|o| o.zone == Zone::Battlefield);
                !there
            }
            _ => false,
        };
        let by_nothing = s.by.is_some_and(|by| state.object(by).is_none());
        s.remaining != ShieldRemaining::Finite(0) && !gone && !by_nothing
    });
    *state.prevention_shields_mut() = shields;
}

pub(crate) fn combat_is_over(state: &mut GameState) {
    state
        .prevention_shields_mut()
        .retain(|s| s.until != Until::EndOfCombat);
    state.for_now_while(|f| f.until != Until::EndOfCombat);
}

/// `who` begins a turn.
pub(crate) fn turn_begins(state: &mut GameState, who: PlayerId) {
    let now = state.turn_number();
    let goes_on = |until, of| match until {
        Until::TheirNextTurn { made } => of != who || made == now,
        _ => true,
    };
    let shields = state.prevention_shields_mut();
    shields.retain(|s| goes_on(s.until, s.controller));
    state.for_now_while(|f| goes_on(f.until, f.controller));
}

/// "While it has a +1/+1 counter on it": or had one when this damage began to be dealt.
pub(crate) fn has_the_counter(state: &GameState, of: &TargetRef, counter: CounterId) -> bool {
    let TargetRef::Object { id } = of else {
        return false;
    };
    state.counter_count(*id, counter) > 0 || taken_already(state, *id, counter)
}

fn taken_already(state: &GameState, id: ObjectId, counter: CounterId) -> bool {
    let now = state.rare_turn_state();
    now.is_some_and(|r| r.shielded_by_a_counter.contains(&(id, counter)))
}

/// How many "remove a +1/+1 counter from it" still takes: damage from several creatures at once is
/// prevented at once, for one counter.
pub(crate) fn one_counter(state: &mut GameState, id: ObjectId, counter: CounterId) -> u32 {
    if taken_already(state, id, counter) {
        return 0;
    }
    let now = state.rare_turn_state_mut();
    now.shielded_by_a_counter.push((id, counter));
    1
}
