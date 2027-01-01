//! Abilities of the game itself. They have no source, and the rules say who controls them (CR 113.8):
//! what being the monarch and having the initiative does, what rad counters do, and how a player gets
//! faster.

use std::sync::Arc;

use magic_ir::{
    Amount, CardTypeMask, CountedThisWayKind, EffectOp, EffectStep, GamePhase, ObjectFilter,
    PlayerCounterKind, PlayerRef, ReflexiveTriggerSpec, Selector,
};

use smallvec::SmallVec;

use crate::action::TargetRef;
use crate::events::AtomicEventKind;
use crate::id::{ObjectId, PlayerId};
use crate::state::{GameState, NONE_OBJECT_ID};
use crate::triggers::{PendingReflexiveTrigger, queue_reflexive_trigger};

pub(crate) fn hear(state: &mut GameState, event: &AtomicEventKind) {
    match *event {
        AtomicEventKind::PhaseStepEntered {
            phase: GamePhase::EndStep,
            active_player,
        } if state.monarch() == Some(active_player) => {
            let draw = step(EffectOp::Draw {
                up_to: false,
                reveal_drawn: false,
            });
            put_up(
                state,
                active_player,
                None,
                "The monarch draws a card.",
                vec![draw],
            );
        }
        AtomicEventKind::DamageDealt {
            source: Some(source),
            source_controller,
            target: TargetRef::Player { id },
            is_combat: true,
            ..
        } if state.monarch() == Some(id) && is_creature(state, source) => {
            let crown = EffectStep {
                subject: Selector::PlayerRef {
                    player: PlayerRef::EventPlayer,
                },
                ..step(EffectOp::BecomeMonarch)
            };
            let text = "A creature dealt combat damage to the monarch: its controller becomes the monarch.";
            put_up(state, id, Some(source_controller), text, vec![crown]);
        }
        AtomicEventKind::PhaseStepEntered {
            phase: GamePhase::Main1,
            active_player,
        } if state.player(active_player).is_some_and(|p| p.rad > 0) => {
            let text = "Mill a card for each rad counter you have. For each nonland card milled this way, you lose 1 life and a rad counter.";
            put_up(state, active_player, None, text, radiation());
        }
        AtomicEventKind::PhaseStepEntered {
            phase: GamePhase::Upkeep,
            active_player,
        } if state.initiative() == Some(active_player) => into_undercity(state, active_player),
        AtomicEventKind::TookInitiative { player } => into_undercity(state, player),
        AtomicEventKind::CombatDamageBatchPlayer {
            damaged_player,
            ref attackers,
        } if state.initiative() == Some(damaged_player) => {
            take_it_from(state, damaged_player, attackers);
        }
        AtomicEventKind::LifeChange { player, delta } if delta < 0 => speed_up(state, player),
        _ => {}
    }
}

fn into_undercity(state: &mut GameState, player: PlayerId) {
    let venture = step(EffectOp::VentureIntoDungeon { undercity: true });
    let text = "The initiative: venture into Undercity.";
    put_up(state, player, None, text, vec![venture]);
}

/// Once for each player whose creatures they were, not for each creature (CR 726.2).
fn take_it_from(state: &mut GameState, from: PlayerId, attackers: &[(ObjectId, u32)]) {
    let mut takers: SmallVec<[PlayerId; 2]> = SmallVec::new();
    for &(id, _) in attackers.iter().filter(|(id, _)| is_creature(state, *id)) {
        let now = state.evaluate_board().get(id).map(|e| e.controller);
        let whose = now.or_else(|| state.lki(id).map(|l| l.controller));
        takers.extend(whose.filter(|p| !takers.contains(p)));
    }
    for taker in takers {
        let take = EffectStep {
            subject: Selector::PlayerRef {
                player: PlayerRef::EventPlayer,
            },
            ..step(EffectOp::TakeInitiative)
        };
        let text = "Creatures dealt combat damage to the player who has the initiative: their controller takes it.";
        put_up(state, from, Some(taker), text, vec![take]);
    }
}

/// CR 702.179d: "Whenever one or more opponents lose life during your turn, if your speed is less than
/// 4, your speed increases by 1. This ability triggers only once each turn."
fn speed_up(state: &mut GameState, loser: PlayerId) {
    let you = state.active_player();
    let faster = |p: &crate::state::PlayerState| (1..4).contains(&p.speed) && !p.sped_up_this_turn;
    if loser == you || !state.player(you).is_some_and(faster) {
        return;
    }
    if let Some(p) = state.player_mut(you) {
        p.sped_up_this_turn = true;
    }
    let text = "An opponent lost life during your turn: your speed increases by 1.";
    put_up(state, you, None, text, vec![step(EffectOp::IncreaseSpeed)]);
}

fn is_creature(state: &GameState, id: ObjectId) -> bool {
    let now = state.evaluate_board().get(id).map(|e| e.types);
    let types = now.or_else(|| state.lki(id).map(|l| l.types));
    types.is_some_and(|t| t.contains(CardTypeMask::CREATURE))
}

/// CR 729.1.
fn radiation() -> Vec<EffectStep> {
    let nonland = Amount::CountedThisWay {
        kind: CountedThisWayKind::MilledThisWay,
        whose: None,
        of: Some(Box::new(ObjectFilter {
            types_none: CardTypeMask::LAND,
            ..Default::default()
        })),
        sharing: None,
    };
    let of = |amount: Amount, op| EffectStep {
        amount: Some(Box::new(amount)),
        ..step(op)
    };
    vec![
        of(
            Amount::PlayerCounters {
                counter: PlayerCounterKind::Rad,
                player: PlayerRef::You,
                players: None,
            },
            EffectOp::Mill,
        ),
        of(nonland.clone(), EffectOp::LoseLife),
        of(
            nonland,
            EffectOp::PutPlayerCounters {
                counter: PlayerCounterKind::Rad,
                lose: true,
            },
        ),
    ]
}

/// Done by whoever controls the ability.
pub(crate) fn step(op: EffectOp) -> EffectStep {
    EffectStep {
        op,
        subject: Selector::PlayerRef {
            player: PlayerRef::You,
        },
        actor: None,
        amount: None,
        optional: None,
        gate: None,
        bind_as: None,
        do_this_once_per_turn: false,
        reflexive_trigger: None,
        span: Default::default(),
    }
}

fn put_up(
    state: &mut GameState,
    controller: PlayerId,
    about: Option<PlayerId>,
    text: &str,
    effect: Vec<EffectStep>,
) {
    let nothing = crate::picture::nothing(NONE_OBJECT_ID, controller);
    queue_reflexive_trigger(
        state,
        PendingReflexiveTrigger {
            became: Vec::new(),
            did: Vec::new(),
            id: 0,
            controller,
            source: NONE_OBJECT_ID,
            source_lki: Arc::new(nothing),
            spec: ReflexiveTriggerSpec {
                targets: Vec::new(),
                effect,
                modal: None,
                text: Some(text.to_string()),
                event_filter: None,
                object_filter: None,
            },
            event_object: None,
            event_lki: None,
            event_player: about,
            event_amount: None,
            bindings: Vec::new(),
            x_value: 0,
            paid_with: Vec::new(),
        },
    );
}
