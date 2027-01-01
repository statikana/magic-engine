//! How a creature in combat divides its damage: who says so, among what, and how much each can get
//! (CR 510.1c and d, 702.19b, 702.22j and k).

use smallvec::SmallVec;

use crate::action::{AttackTarget, ChoiceRequest, DecisionState, TargetRef};
use crate::combat::{
    CombatOutcome, attacker_has_any_trample, current_controller, make_combat_packet, on_the_table,
    push_trample_packet_for_attacker,
};
use crate::commander::is_commander_object;
use crate::id::{ObjectId, PlayerId};
use crate::keywords::{has_banding, has_deathtouch};
use crate::state::{
    CombatPromptKind, GameState, PendingCombatDamageState, PendingPromptContext, PromptOwner,
};

/// A creature that deals combat damage now.
#[derive(Clone, Copy)]
pub(crate) struct Dealer {
    pub id: ObjectId,
    /// It attacks. Otherwise it blocks.
    pub attacks: bool,
}

impl Dealer {
    /// Those it's in combat with.
    pub fn among(self, state: &GameState) -> SmallVec<[ObjectId; 4]> {
        let pairs = state.combat().blockers.iter();
        let mine = pairs.filter_map(|b| match self.attacks {
            true => (b.attacker == self.id).then_some(b.blocker),
            false => (b.blocker == self.id).then_some(b.attacker),
        });
        mine.filter(|&id| on_the_table(state, id)).collect()
    }

    /// Who says how it's divided. With banding on the other side, that side does.
    pub fn decider(self, state: &GameState) -> PlayerId {
        let among = self.among(state);
        let banding = among.iter().find(|&&id| has_banding(state, id));
        let side = banding.map(|&id| current_controller(state, id));
        side.unwrap_or_else(|| current_controller(state, self.id))
    }

    /// What's left over goes past the blockers. Whoever has banding wouldn't let it.
    fn tramples(self, state: &GameState) -> bool {
        self.attacks
            && attacker_has_any_trample(state, self.id)
            && self.decider(state) == current_controller(state, self.id)
    }
}

/// What it takes to kill this one, with the damage that's already meant for it (CR 702.19b).
fn lethal(
    state: &GameState,
    pending: &PendingCombatDamageState,
    dealer: Dealer,
    to: ObjectId,
) -> u32 {
    let meant = pending.packets.iter();
    let meant = meant.filter(|p| p.target == TargetRef::Object { id: to } && p.amount > 0);
    if meant.clone().any(|p| p.has_deathtouch) {
        return 0;
    }
    let board = state.evaluate_board();
    let toughness = board
        .get(to)
        .and_then(|e| e.pt)
        .map_or(0, |pt| pt.toughness);
    let marked = state.object(to).map_or(0, |o| o.damage_marked);
    let meant: u32 = meant.map(|p| p.amount).sum();
    let needed = (toughness - marked).max(0) as u32;
    let needed = needed.saturating_sub(meant);
    if has_deathtouch(state, dealer.id) {
        needed.min(1)
    } else {
        needed
    }
}

/// How little and how much the next one can get. All of it goes somewhere, and past the blockers only what's
/// left once each of them has enough.
fn range(
    state: &GameState,
    pending: &PendingCombatDamageState,
    dealer: Dealer,
    among: &[ObjectId],
    next: usize,
    left: u32,
) -> (u32, u32) {
    if next + 1 < among.len() {
        return (0, left);
    }
    let lethal = |id| lethal(state, pending, dealer, id);
    let enough = among[..next].iter().all(|&id| lethal(id) == 0);
    let least = lethal(among[next]);
    if !dealer.tramples(state) || !enough || least > left {
        return (left, left);
    }
    if among.len() == 1 {
        // Nobody is asked whether a lone blocker should get more than it takes.
        return (least, least);
    }
    (least, left)
}

fn deal(
    state: &GameState,
    pending: &mut PendingCombatDamageState,
    dealer: Dealer,
    to: ObjectId,
    amount: u32,
) {
    if amount == 0 {
        return;
    }
    let by = current_controller(state, dealer.id);
    let commander = dealer.attacks && is_commander_object(state, dealer.id);
    let to = TargetRef::Object { id: to };
    let packet = make_combat_packet(state, dealer.id, by, to, amount, commander);
    pending.packets.push(packet);
}

/// Divides what's left, from this one on. Stops where there's something to decide.
pub(crate) fn divide(
    state: &mut GameState,
    pending: &mut PendingCombatDamageState,
    is_first_strike: bool,
    dealer: Dealer,
    next: usize,
    mut left: u32,
) -> Option<CombatOutcome> {
    let among = dealer.among(state);
    for (at, &to) in among.iter().enumerate().skip(next) {
        if left == 0 {
            return None;
        }
        let (min, max) = range(state, pending, dealer, &among, at, left);
        if min == max {
            deal(state, pending, dealer, to, max);
            left -= max;
            continue;
        }
        let chooser = dealer.decider(state);
        let owner = if dealer.attacks {
            CombatPromptKind::AttackerDamageDivide {
                is_first_strike,
                attacker: dealer.id,
                blocker_idx: at,
                remaining_damage: left,
            }
        } else {
            CombatPromptKind::BlockerDamageDivide {
                is_first_strike,
                blocker: dealer.id,
                attacker_idx: at,
                remaining_damage: left,
            }
        };
        let prompt_id = state.allocate_prompt_id();
        let request = ChoiceRequest::ChooseNumber {
            prompt_id,
            min: min as i32,
            max: max as i32,
        };
        state.combat_mut().pending_damage = Some(Box::new(std::mem::take(pending)));
        state.set_decision(DecisionState::Prompt {
            request: request.clone(),
        });
        state.set_pending_prompt(Some(PendingPromptContext {
            prompt_id,
            chooser,
            request,
            owner: PromptOwner::Combat(owner),
        }));
        return Some(CombatOutcome::Paused { prompt_id, chooser });
    }
    if left > 0 && dealer.tramples(state) {
        push_trample_packet_for_attacker(state, pending, dealer.id, left);
    }
    None
}

/// This many for the one that was asked about, and on with the rest.
pub(crate) fn decided(
    state: &mut GameState,
    pending: &mut PendingCombatDamageState,
    is_first_strike: bool,
    dealer: Dealer,
    at: usize,
    left: u32,
    amount: u32,
) -> Option<CombatOutcome> {
    let to = dealer.among(state).get(at).copied()?;
    deal(state, pending, dealer, to, amount);
    let left = left.saturating_sub(amount);
    divide(state, pending, is_first_strike, dealer, at + 1, left)
}

/// What's being divided, for whoever shows the question.
pub struct Division {
    pub dealer: ObjectId,
    /// Who gets the damage that's asked about.
    pub to: ObjectId,
    /// What it takes to kill that one, or all there is.
    pub usual: u32,
    pub left: u32,
    /// It's an attacker, and what no blocker gets goes to this.
    pub past: Option<AttackTarget>,
}

pub fn division(state: &GameState) -> Option<Division> {
    let PromptOwner::Combat(kind) = &state.pending_prompt()?.owner else {
        return None;
    };
    let (dealer, at, left) = match *kind {
        CombatPromptKind::AttackerDamageDivide {
            attacker,
            blocker_idx,
            remaining_damage,
            ..
        } => (attacker, blocker_idx, remaining_damage),
        CombatPromptKind::BlockerDamageDivide {
            blocker,
            attacker_idx,
            remaining_damage,
            ..
        } => (blocker, attacker_idx, remaining_damage),
        _ => return None,
    };
    let dealer = Dealer {
        id: dealer,
        attacks: matches!(kind, CombatPromptKind::AttackerDamageDivide { .. }),
    };
    let to = *dealer.among(state).get(at)?;
    let pending = state.combat().pending_damage.as_deref()?;
    let attack = state.combat().attackers.iter();
    let mut attack = attack.filter(|a| a.attacker == dealer.id);
    Some(Division {
        dealer: dealer.id,
        to,
        usual: lethal(state, pending, dealer, to).min(left),
        left,
        past: attack
            .next()
            .map(|a| a.target)
            .filter(|t| !matches!(t, AttackTarget::Gone { .. }) && dealer.tramples(state)),
    })
}
