//! The Ring tempts you (CR 701.54), and how fast a player is (CR 702.179).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use magic_ir::GamePhase;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn ring() -> RawCardInput {
    free("t_ring", "Sorcery", "The Ring tempts you.")
}

fn big() -> RawCardInput {
    let mut it = free("t_big", "Creature — Giant", "");
    it.power = Some("5".into());
    it
}

fn choose(t: &mut Table, id: ObjectId) {
    t.say(ChoiceAnswer::PickObject { id });
}

fn legendary(t: &Table, id: ObjectId) -> bool {
    let board = t.drv.session.state().evaluate_board();
    let e = board.get(id).unwrap();
    e.supertypes.contains(magic_ir::SupertypeMask::LEGENDARY)
}

#[test]
fn the_emblem_is_understood() {
    let t = Table::new(&[bear()], &[&["t_bear"], &["t_bear"]]);
    let emblem = t.db.emblem(&[magic_ir::THE_RING.to_string()]).unwrap();
    let card = t.db.get(emblem).unwrap();
    assert!(card.fully_supported);
    assert_eq!(card.faces[0].abilities.len(), 5);
}

/// CR 701.54a and c: tempted once, it's legendary and nothing bigger can block it. Another one takes
/// its place.
#[test]
fn a_ring_bearer_is_legendary_and_hard_to_block() {
    let hand = ["t_ring", "t_ring", "t_bear", "t_mid"];
    let mid = free("t_mid", "Creature — Elf", "");
    let mut t = Table::new(
        &[bear(), ring(), big(), mid],
        &[&hand, &["t_big", "t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_mid", vec![]);
    let (bear, mid) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(ME, "t_mid").unwrap(),
    );
    t.play(ME, "t_ring", vec![]);
    choose(&mut t, bear);
    assert!(legendary(&t, bear) && !legendary(&t, mid));
    let seen = t.drv.session.view_model(Some(THEM)).players[usize::from(ME.0)].clone();
    assert_eq!((seen.ring_tempted, seen.ring_bearer), (1, Some(bear)));
    t.main(2);
    t.play(THEM, "t_big", vec![]);
    t.play(THEM, "t_bear", vec![]);
    let (theirs, small) = (
        t.on_table(THEM, "t_big").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.main(3);
    t.attack(&[bear]);
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
    let can = t.drv.session.legal_actions(THEM);
    let blocks = |blocker| {
        can.contains(&Action::AssignBlocker {
            blocker,
            attacker: bear,
        })
    };
    assert!(!blocks(theirs));
    assert!(blocks(small));
    t.drv.advance_to(3, GamePhase::Main2, 64);
    t.play(ME, "t_ring", vec![]);
    choose(&mut t, mid);
    assert!(!legendary(&t, bear) && legendary(&t, mid));
    // One emblem, however often.
    let command = &t.drv.session.state().player(ME).unwrap().command;
    assert_eq!(command.len(), 1);
}

/// CR 701.54c: the second, third and fourth temptation each add an ability.
#[test]
fn each_temptation_adds_an_ability() {
    for times in 1..=4 {
        let mut hand = vec!["t_bear"];
        hand.extend(vec!["t_ring"; times]);
        let mut t = Table::new(&[bear(), ring()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        for _ in 0..times {
            t.play(ME, "t_ring", vec![]);
        }
        t.main(3);
        let graveyard = |t: &Table| t.drv.session.state().player(ME).unwrap().graveyard.len();
        let before = graveyard(&t);
        t.attack(&[bear]);
        t.finish();
        assert_eq!(graveyard(&t) - before, usize::from(times >= 2), "{times}");
        t.drv.advance_to(3, GamePhase::Main2, 64);
        assert_eq!(t.life(THEM), if times == 4 { 15 } else { 18 }, "{times}");
    }
}

#[test]
fn who_blocks_the_ring_bearer_is_sacrificed() {
    for times in [2, 3] {
        let mut hand = vec!["t_wall"];
        hand.extend(vec!["t_ring"; times]);
        let wall = |id: &str| {
            let mut it = free(id, "Creature — Wall", "");
            it.power = Some("0".into());
            it.toughness = Some("9".into());
            it
        };
        let mut t = Table::new(&[ring(), wall("t_wall")], &[&hand, &["t_wall"]]);
        t.main(1);
        t.play(ME, "t_wall", vec![]);
        let mine = t.on_table(ME, "t_wall").unwrap();
        for _ in 0..times {
            t.play(ME, "t_ring", vec![]);
        }
        t.main(2);
        t.play(THEM, "t_wall", vec![]);
        let theirs = t.on_table(THEM, "t_wall").unwrap();
        t.main(3);
        t.attack(&[mine]);
        t.finish();
        t.block(&[(theirs, mine)]);
        t.finish();
        assert_eq!(t.count(THEM, "t_wall"), 1, "not before the end of combat");
        t.drv.advance_to(3, GamePhase::Main2, 64);
        assert_eq!(t.count(THEM, "t_wall"), usize::from(times < 3), "{times}");
        assert_eq!(t.count(ME, "t_wall"), 1);
    }
}

/// CR 701.54a: under somebody else's control it's nobody's Ring-bearer, also once it's back.
#[test]
fn a_stolen_ring_bearer_is_one_no_more() {
    let take = free(
        "t_take",
        "Instant",
        "Gain control of target creature until end of turn.",
    );
    let mut t = Table::new(
        &[bear(), ring(), take],
        &[&["t_ring", "t_bear"], &["t_take"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_ring", vec![]);
    assert!(legendary(&t, bear));
    t.drv.pass_priority();
    t.play(THEM, "t_take", vec![object(bear)]);
    assert!(!legendary(&t, bear));
    t.main(3);
    assert_eq!(t.count(ME, "t_bear"), 1);
    assert!(!legendary(&t, bear));
}

/// CR 701.54d: also without a creature. "If you chose another creature" isn't true then.
#[test]
fn whenever_the_ring_tempts_you() {
    let rock = free(
        "t_rock",
        "Artifact",
        "Whenever the Ring tempts you, you gain 1 life.\n\
         Whenever you choose a creature as your Ring-bearer, you gain 10 life.",
    );
    let lord = free(
        "t_lord",
        "Creature — Elf",
        "Whenever the Ring tempts you, if you chose a creature other than Test t_lord as your Ring-bearer, you gain 100 life.\n\
         As long as Test t_lord is your Ring-bearer, creatures you control get +1/+1.",
    );
    let hand = ["t_rock", "t_ring", "t_ring", "t_ring", "t_lord", "t_bear"];
    let mut t = Table::new(&[bear(), ring(), rock, lord], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_rock", vec![]);
    t.play(ME, "t_ring", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 21);
    t.play(ME, "t_lord", vec![]);
    t.play(ME, "t_bear", vec![]);
    let (lord, bear) = (
        t.on_table(ME, "t_lord").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    t.play(ME, "t_ring", vec![]);
    choose(&mut t, lord);
    t.finish();
    assert_eq!(t.life(ME), 32);
    assert_eq!(t.size(lord), (4, 4));
    t.play(ME, "t_ring", vec![]);
    choose(&mut t, bear);
    t.finish();
    assert_eq!(t.life(ME), 143);
    assert_eq!(t.size(lord), (3, 3));
}

fn speed(t: &Table, who: magic_engine::PlayerId) -> u8 {
    t.drv.session.state().player(who).unwrap().speed
}

/// CR 702.179a and d: 1 with the first card, then once each of your turns when an opponent loses life,
/// up to 4. Losing the card doesn't matter.
#[test]
fn getting_faster() {
    let car = free(
        "t_car",
        "Artifact",
        "Start your engines!\nMax speed — You have hexproof.\nMax speed — {T}: You gain 5 life.",
    );
    let hit = free("t_hit", "Instant", "Each opponent loses 1 life.");
    let me = ["t_car", "t_hit", "t_hit", "t_hit", "t_hit", "t_hit"];
    let mut t = Table::new(&[bear(), car, hit], &[&me, &["t_bear", "t_hit"]]);
    t.main(1);
    t.play(ME, "t_hit", vec![]);
    assert_eq!(speed(&t, ME), 0);
    t.play(ME, "t_car", vec![]);
    assert_eq!(speed(&t, ME), 1);
    let car = t.on_table(ME, "t_car").unwrap();
    t.play(ME, "t_hit", vec![]);
    t.play(ME, "t_hit", vec![]);
    assert_eq!(speed(&t, ME), 2, "once each turn");
    t.main(2);
    t.drv.pass_priority();
    t.play(ME, "t_hit", vec![]);
    assert_eq!(speed(&t, ME), 2, "only in your own turn");
    assert_eq!(speed(&t, THEM), 0);
    t.main(3);
    assert!(t.offered(ME, car).is_empty());
    t.play(ME, "t_hit", vec![]);
    assert_eq!(speed(&t, ME), 3);
}

/// CR 702.178a and 702.179e.
#[test]
fn max_speed() {
    let car = free(
        "t_car",
        "Artifact",
        "Start your engines!\nMax speed — {T}: You gain 5 life.",
    );
    let ping = free(
        "t_ping",
        "Enchantment",
        "At the beginning of your upkeep, each opponent loses 1 life.",
    );
    let mut t = Table::new(&[bear(), car, ping], &[&["t_car", "t_ping"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_car", vec![]);
    t.play(ME, "t_ping", vec![]);
    let car = t.on_table(ME, "t_car").unwrap();
    for (turn, now) in [(3, 2), (5, 3), (7, 4), (9, 4)] {
        t.main(turn);
        assert_eq!(speed(&t, ME), now);
        assert_eq!(!t.offered(ME, car).is_empty(), now == 4);
    }
    t.activate(ME, car, &[]);
    t.settle();
    assert_eq!(t.life(ME), 25);
}
