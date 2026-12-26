//! What `MatchSession::watch` keeps for a game log, and the effects whose log gave them away:
//! "sacrifices a creature" took every creature, "exiles a card from their hand" the whole hand.

mod common;

use common::{SessionDriver, SynthBundleBuilder, effect_step, guaranteed_decks, target_player};
use magic_engine::{
    Action, AtomicEventKind, ChoiceAnswer, ChoiceRequest, DecisionState, GameConfig, PlayerId,
    Resolution, TargetRef,
};
use magic_ir::{
    Amount, CardDefId, CardTypeMask, EffectOp, EffectStep, GamePhase, ManaColor, ObjectFilter,
    ObjectPredicate, PlayerRef, SelectionMod, Selector, ZoneMask,
};

const ME: PlayerId = PlayerId(0);
const THEM: PlayerId = PlayerId(1);

fn theirs(filter: ObjectFilter) -> Selector {
    Selector::All {
        filter: Box::new(filter),
    }
}

/// Two players with two bears each on the battlefield, and `spell` in my hand.
fn table(effect: Vec<EffectStep>) -> (SessionDriver, CardDefId, CardDefId) {
    let mut b = SynthBundleBuilder::new();
    let forest = b.add_synth_basic_land("synth_forest_l", "Synth Forest", "Forest", ManaColor::G);
    let bear = b.add_synth_vanilla("synth_bear_l", "Synth Bear", "{0}", 2, 2);
    let spell = b.add_card("synth_spell_l", "Synth Spell", |c| {
        c.mana_cost("{0}")
            .types(CardTypeMask::SORCERY)
            .spell_effect(vec![target_player()], effect);
    });
    let (cfg, decks) = guaranteed_decks(
        &[&[bear, bear, spell], &[bear, bear, forest]],
        &[vec![], vec![]],
        3,
        GameConfig::standard_1v1(),
    );
    let mut drv = SessionDriver::new(b.build_db(), cfg, decks, 7).unwrap();
    drv.session.watch(true);
    drv.keep_all_hands();
    for (turn, player) in [(1, ME), (2, THEM)] {
        drv.advance_to(turn, GamePhase::Main1, 64);
        for _ in 0..2 {
            drv.cast_from_hand(player, bear, vec![]).unwrap();
            drv.resolve_all_stack(8);
        }
    }
    drv.advance_to(3, GamePhase::Main1, 64);
    drv.session.take_happened();
    (drv, spell, bear)
}

fn bears(drv: &SessionDriver, player: PlayerId, bear: CardDefId) -> usize {
    let state = drv.session.state();
    let p = state.player(player).unwrap();
    p.battlefield
        .iter()
        .filter(|&&id| state.object(id).unwrap().card_def == bear)
        .count()
}

/// Casts the spell at the opponent and passes until someone has to choose.
fn cast(drv: &mut SessionDriver, spell: CardDefId) {
    drv.cast_from_hand(ME, spell, vec![TargetRef::Player { id: THEM }])
        .unwrap();
    while matches!(drv.decision(), DecisionState::Priority)
        && !drv.session.state().stack().is_empty()
    {
        drv.pass_priority();
    }
}

fn pick(drv: &mut SessionDriver) -> usize {
    let DecisionState::Prompt {
        request:
            ChoiceRequest::ChooseObjects {
                prompt_id,
                candidates,
                max: 1,
                ..
            },
    } = drv.decision()
    else {
        panic!("expected a choice of one, got {:?}", drv.decision());
    };
    let answer = ChoiceAnswer::PickObject { id: candidates[0] };
    drv.step(THEM, Action::Answer { prompt_id, answer })
        .unwrap();
    candidates.len()
}

#[test]
fn an_edict_takes_one_creature_of_its_owners_choice() {
    let mut step = effect_step(
        EffectOp::Sacrifice {
            select: SelectionMod::default(),
        },
        theirs(ObjectFilter {
            zones: ZoneMask::BATTLEFIELD,
            types_any: CardTypeMask::CREATURE,
            ..Default::default()
        }),
        Some(Amount::Const { n: 1 }),
    );
    step.actor = Some(PlayerRef::Target { index: 0 });
    let (mut drv, spell, bear) = table(vec![step]);
    cast(&mut drv, spell);
    // Mine can't be sacrificed by someone else, so they aren't on offer.
    assert_eq!(pick(&mut drv), 2);
    assert_eq!((bears(&drv, ME, bear), bears(&drv, THEM, bear)), (2, 1));

    let happened = drv.session.take_happened();
    let resolved = happened.iter().find_map(|h| h.resolved.as_ref()).unwrap();
    assert_eq!(resolved.1, Resolution::Resolves);
    let (h, victim) = happened
        .iter()
        .find_map(|h| {
            h.events.iter().find_map(|e| match e.kind {
                AtomicEventKind::Sacrificed { object, .. } => Some((h, object)),
                _ => None,
            })
        })
        .unwrap();
    let named = h.named(victim).unwrap();
    assert_eq!(named.name, "Synth Bear");
    assert!(named.is_known_to(None));
}

#[test]
fn exiling_a_card_from_a_hand_takes_one_and_its_owner_chooses() {
    let step = effect_step(
        EffectOp::Exile {
            select: SelectionMod::default(),
            duration: None,
            until_source_leaves: false,
            until_opponent_becomes_monarch: false,
            exile_all_except_bottom: false,
            face_down: false,
            look_only: false,
            exile_with_counters: None,
        },
        theirs(ObjectFilter {
            zones: ZoneMask::HAND,
            extra: vec![ObjectPredicate::OwnerRef {
                player: PlayerRef::Target { index: 0 },
            }],
            ..Default::default()
        }),
        Some(Amount::Const { n: 1 }),
    );
    let (mut drv, spell, _) = table(vec![step]);
    let hand = |drv: &SessionDriver| drv.session.state().player(THEM).unwrap().hand.len();
    let before = hand(&drv);
    assert!(before > 1);
    cast(&mut drv, spell);
    assert_eq!(pick(&mut drv), before);
    assert_eq!(hand(&drv), before - 1);
}

#[test]
fn a_drawn_card_is_known_to_who_drew_it() {
    let (mut drv, ..) = table(vec![]);
    drv.advance_to(4, GamePhase::Main1, 64);
    let happened = drv.session.take_happened();
    let drawn = happened.iter().find_map(|h| {
        h.events.iter().find_map(|e| match e.kind {
            AtomicEventKind::DrawCard { player, object, .. } => Some((player, h.named(object)?)),
            _ => None,
        })
    });
    let (player, card) = drawn.unwrap();
    assert_eq!(player, THEM);
    assert!(card.is_known_to(Some(THEM)));
    assert!(!card.is_known_to(Some(ME)));
    assert!(!card.is_known_to(None));

    // Searches and simulations don't pay for it.
    drv.session.watch(false);
    drv.advance_to(5, GamePhase::Main1, 64);
    assert!(drv.session.take_happened().is_empty());
}
