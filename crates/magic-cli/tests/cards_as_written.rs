//! Cards compiled from their wording and then played: what a player would notice, not how it's done.
//! The compiler and the engine each had tests that passed while every Aura fell off the table.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, DecisionState, ObjectFlags, ObjectId, TargetRef,
};
use magic_ir::{CardTypeMask, Zone};
use table::*;

fn strength() -> RawCardInput {
    card(
        "t_strength",
        "Test Strength",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature gets +2/+3.",
    )
}

#[test]
fn an_aura_goes_on_what_its_caster_chose() {
    let cards = [bear(), strength(), kill()];
    let mut t = Table::new(&cards, &[&["t_bear", "t_strength", "t_kill"], &["t_bear"]]);
    t.main(1);
    // Nothing to enchant, so it can't be cast.
    let strength = t.def("t_strength");
    assert!(t.drv.cast_from_hand(ME, strength, vec![]).is_err());
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_strength", vec![object(bear)]);
    let aura = t.on_table(ME, "t_strength").expect("the Aura stays");
    assert_eq!(t.attached_to(aura), Some(bear));
    assert_eq!(t.size(bear), (4, 5));

    // It goes when the creature does.
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(t.on_table(ME, "t_strength").is_none());
    assert!(t.in_graveyard(ME, "t_strength").is_some());
}

#[test]
fn an_aura_whose_creature_is_gone_never_enters() {
    let cards = [bear(), strength(), kill()];
    let mut t = Table::new(&cards, &[&["t_bear", "t_strength", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.cast(ME, "t_strength", vec![object(bear)]);
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(t.on_table(ME, "t_strength").is_none());
    assert!(t.in_graveyard(ME, "t_strength").is_some());
}

#[test]
fn an_aura_says_what_it_can_enchant() {
    let mine = card(
        "t_mine",
        "Test Mine",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature you control\nEnchanted creature gets +1/+1.",
    );
    let cards = [bear(), mine];
    let mut t = Table::new(&cards, &[&["t_bear", "t_mine"], &["t_bear", "t_mine"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.main(2);
    let mine = t.def("t_mine");
    assert!(
        t.drv
            .cast_from_hand(THEM, mine, vec![object(bear)])
            .is_err()
    );
}

#[test]
fn a_land_that_becomes_an_island_is_still_a_land() {
    let seas = card(
        "t_seas",
        "Test Seas",
        "{0}",
        "Enchantment — Aura",
        "Enchant land\nEnchanted land is an Island.",
    );
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let mut t = Table::new(&[land, seas], &[&["t_land", "t_seas"], &["t_land"]]);
    t.main(1);
    let object_id = t.drv.find_hand_object(ME, t.def("t_land")).unwrap();
    t.drv
        .step(
            ME,
            Action::PlayLand {
                object: object_id,
                from_zone: Zone::Hand,
                face_index: 0,
            },
        )
        .unwrap();
    let land = t.on_table(ME, "t_land").unwrap();
    t.play(ME, "t_seas", vec![object(land)]);
    assert!(t.on_table(ME, "t_seas").is_some());
    let board = t.drv.session.state().evaluate_board();
    let land = board.get(land).unwrap();
    assert!(land.types.contains(CardTypeMask::LAND));
    assert!(land.subtypes.contains(&t.db.subtype_id("Island").unwrap()));
}

#[test]
fn a_curse_goes_on_a_player() {
    let curse = card(
        "t_curse",
        "Test Curse",
        "{0}",
        "Enchantment — Aura Curse",
        "Enchant player\nAt the beginning of enchanted player's upkeep, this Aura deals 1 damage to that player.",
    );
    let mut t = Table::new(&[bear(), curse], &[&["t_bear", "t_curse"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_curse", vec![TargetRef::Player { id: THEM }]);
    assert!(t.on_table(ME, "t_curse").is_some(), "the Curse stays");
    let life = |t: &Table, p| t.drv.session.state().player(p).unwrap().life;
    let before = (life(&t, ME), life(&t, THEM));
    t.main(3);
    assert_eq!((life(&t, ME), life(&t, THEM)), (before.0, before.1 - 1));
}

fn grave_pact() -> RawCardInput {
    card(
        "6f4ac4a4-53ec-4bc9-8f5c-d4b801d867b2",
        "Grave Pact",
        "{1}{B}{B}{B}",
        "Enchantment",
        "Whenever a creature you control dies, each other player sacrifices a creature of their choice.",
    )
}

#[test]
fn grave_pact_takes_a_creature_from_everyone_else() {
    let pact = "6f4ac4a4-53ec-4bc9-8f5c-d4b801d867b2";
    let cards = [bear(), grave_pact(), kill(), mana()];
    let two: &[&str] = &["t_bear", "t_bear"];
    let mut t = Table::new(&cards, &[&["t_bear", "t_kill", "t_mana", pact], two, two]);
    for (turn, who) in [(2, THEM), (3, THIRD)] {
        t.main(turn);
        t.play(who, "t_bear", vec![]);
        t.play(who, "t_bear", vec![]);
    }
    t.main(4);
    t.play(ME, "t_bear", vec![]);
    t.mana(ME);
    t.play(ME, pact, vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    assert_eq!(t.pick(), (THEM, 2));
    assert_eq!(t.pick(), (THIRD, 2));
    t.settle();
    assert_eq!((t.count(THEM, "t_bear"), t.count(THIRD, "t_bear")), (1, 1));
}

const ANIMATE_DEAD: &str = "c0d8fef4-65f4-4769-982d-b397d2b7e977";
const DANCE: &str = "15d5b198-edbe-40f3-87e2-d72f7f0c58ab";
const NECROMANCY: &str = "699b192c-f3f2-4ac5-9ca9-e35bcf08ad8a";

fn reanimator(id: &str) -> RawCardInput {
    match id {
        ANIMATE_DEAD => card(
            id,
            "Animate Dead",
            "{1}{B}",
            "Enchantment — Aura",
            "Enchant creature card in a graveyard\nWhen this Aura enters, if it's on the battlefield, it loses \"enchant creature card in a graveyard\" and gains \"enchant creature put onto the battlefield with this Aura.\" Return enchanted creature card to the battlefield under your control and attach this Aura to it. When this Aura leaves the battlefield, that creature's controller sacrifices it.\nEnchanted creature gets -1/-0.",
        ),
        DANCE => card(
            id,
            "Dance of the Dead",
            "{1}{B}",
            "Enchantment — Aura",
            "Enchant creature card in a graveyard\nWhen this Aura enters, if it's on the battlefield, it loses \"enchant creature card in a graveyard\" and gains \"enchant creature put onto the battlefield with this Aura.\" Put enchanted creature card onto the battlefield tapped under your control and attach this Aura to it. When this Aura leaves the battlefield, that creature's controller sacrifices it.\nEnchanted creature gets +1/+1 and doesn't untap during its controller's untap step.\nAt the beginning of the upkeep of enchanted creature's controller, that player may pay {1}{B}. If the player does, untap that creature.",
        ),
        _ => card(
            id,
            "Necromancy",
            "{2}{B}",
            "Enchantment",
            "You may cast this spell as though it had flash. If you cast it any time a sorcery couldn't have been cast, the controller of the permanent it becomes sacrifices it at the beginning of the next cleanup step.\nWhen this enchantment enters, if it's on the battlefield, it becomes an Aura with \"enchant creature put onto the battlefield with Necromancy.\" Put target creature card from a graveyard onto the battlefield under your control and attach this enchantment to it. When this enchantment leaves the battlefield, that creature's controller sacrifices it.",
        ),
    }
}

/// My turn 3: a big creature of theirs is in their graveyard, and I have mana.
fn reanimating(id: &str) -> (Table, ObjectId) {
    let big = creature("t_big", "Test Big", "6", "");
    let cards = [bear(), big, kill(), mana(), shatter(), reanimator(id)];
    let mut t = Table::new(
        &cards,
        &[
            &["t_bear", "t_kill", "t_mana", "t_shatter", id],
            &["t_big", "t_bear", "t_kill"],
        ],
    );
    t.main(2);
    t.play(THEM, "t_big", vec![]);
    let big = t.on_table(THEM, "t_big").unwrap();
    t.play(THEM, "t_kill", vec![object(big)]);
    t.main(3);
    t.mana(ME);
    let dead = t.in_graveyard(THEM, "t_big").unwrap();
    (t, dead)
}

fn returns_and_goes_with_it(id: &str, size: (i32, i32)) {
    let (mut t, dead) = reanimating(id);
    if id == NECROMANCY {
        // It isn't an Aura yet when it's cast. What it returns is chosen when it enters.
        t.cast(ME, id, vec![]);
        while matches!(t.drv.decision(), DecisionState::Priority) && t.on_table(ME, id).is_none() {
            t.drv.pass_priority();
        }
        if let DecisionState::CastingSequence = t.drv.decision() {
            t.drv
                .step(
                    ME,
                    Action::SelectTarget {
                        target: object(dead),
                    },
                )
                .unwrap();
            if let DecisionState::CastingSequence = t.drv.decision() {
                t.drv.step(ME, Action::DoneTargets).unwrap();
            }
        }
        t.settle();
    } else {
        t.play(ME, id, vec![object(dead)]);
    }
    let big = t.on_table(ME, "t_big").expect("I have the creature");
    let aura = t.on_table(ME, id).expect("the Aura stays");
    assert_eq!(t.attached_to(aura), Some(big));
    assert_eq!(t.size(big), size);
    assert_eq!(
        t.drv
            .session
            .state()
            .object(big)
            .unwrap()
            .flags
            .contains(ObjectFlags::TAPPED),
        id == DANCE
    );

    t.play(ME, "t_shatter", vec![object(aura)]);
    assert!(t.in_graveyard(ME, id).is_some());
    assert!(t.on_table(ME, "t_big").is_none(), "it goes with the Aura");
    assert!(t.in_graveyard(THEM, "t_big").is_some());
}

#[test]
fn animate_dead_returns_a_creature_and_takes_it_along() {
    returns_and_goes_with_it(ANIMATE_DEAD, (5, 6));
}

#[test]
fn dance_of_the_dead_returns_it_tapped() {
    returns_and_goes_with_it(DANCE, (7, 7));
}

#[test]
fn necromancy_returns_a_creature_and_takes_it_along() {
    returns_and_goes_with_it(NECROMANCY, (6, 6));
}

#[test]
fn animate_dead_goes_when_its_creature_does() {
    let (mut t, dead) = reanimating(ANIMATE_DEAD);
    t.play(ME, ANIMATE_DEAD, vec![object(dead)]);
    let big = t.on_table(ME, "t_big").unwrap();
    t.play(ME, "t_kill", vec![object(big)]);
    assert!(t.in_graveyard(ME, ANIMATE_DEAD).is_some());
    assert!(t.in_graveyard(THEM, "t_big").is_some());
}

#[test]
fn everything_able_to_has_to_block_a_lured_creature() {
    let lure = card(
        "t_lure",
        "Test Lure",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nAll creatures able to block enchanted creature do so.",
    );
    let mut t = Table::new(
        &[bear(), lure],
        &[&["t_bear", "t_lure"], &["t_bear", "t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let attacker = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_lure", vec![object(attacker)]);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    let target = AttackTarget::Player { id: THEM };
    t.drv
        .step(ME, Action::AssignAttacker { attacker, target })
        .unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
    let (demands, needed) = magic_engine::block_demands(t.drv.session.state(), THEM);
    assert_eq!((demands.len(), needed), (2, 2));
    for blocker in demands.iter().map(|d| d[0].0) {
        let legal = t.drv.session.legal_actions(THEM);
        assert!(!legal.contains(&Action::ConfirmBlockers));
        t.drv
            .step(THEM, Action::AssignBlocker { blocker, attacker })
            .unwrap();
    }
    t.drv.step(THEM, Action::ConfirmBlockers).unwrap();
}

#[test]
fn a_fling_hits_as_hard_as_what_was_thrown() {
    let fling = card(
        "t_fling",
        "Test Fling",
        "{0}",
        "Instant",
        "As an additional cost to cast this spell, sacrifice a creature.\nTest Fling deals damage equal to the sacrificed creature's power to any target.",
    );
    let mut t = Table::new(&[bear(), fling], &[&["t_bear", "t_fling"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let life = |t: &Table| t.drv.session.state().player(THEM).unwrap().life;
    let before = life(&t);
    t.cast_and_pay(ME, "t_fling", TargetRef::Player { id: THEM });
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert_eq!(life(&t), before - 2);
}

#[test]
fn next_upkeep_comes_once() {
    let pact = card(
        "t_pact",
        "Test Pact",
        "{0}",
        "Instant",
        "At the beginning of your next upkeep, you lose 3 life.",
    );
    let mut t = Table::new(&[bear(), pact], &[&["t_bear", "t_pact"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_pact", vec![]);
    let life = |t: &Table| t.drv.session.state().player(ME).unwrap().life;
    let before = life(&t);
    t.main(3);
    assert_eq!(life(&t), before - 3);
    t.main(7);
    assert_eq!(life(&t), before - 3);
}

#[test]
fn a_sorcery_can_watch_the_rest_of_the_turn() {
    let glimpse = card(
        "t_glimpse",
        "Test Glimpse",
        "{0}",
        "Sorcery",
        "Whenever you cast a creature spell this turn, you gain 1 life.",
    );
    let hand: &[&str] = &["t_bear", "t_bear", "t_glimpse"];
    let mut t = Table::new(&[bear(), glimpse], &[hand, &["t_bear"]]);
    t.main(1);
    let life = |t: &Table| t.drv.session.state().player(ME).unwrap().life;
    let before = life(&t);
    t.play(ME, "t_glimpse", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(life(&t), before + 2);
    t.main(3);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(life(&t), before + 2);
}

#[test]
fn a_siege_stays_and_can_be_attacked() {
    let mut siege = card("t_siege", "Test Siege", "{0}", "Battle — Siege", "");
    siege.defense = Some("4".into());
    let mut t = Table::new(&[bear(), siege], &[&["t_bear", "t_siege"], &["t_bear"]]);
    t.main(1);
    t.cast(ME, "t_siege", vec![]);
    t.settle();
    let siege = t.on_table(ME, "t_siege").expect("it stays");
    assert_eq!(t.drv.session.state().counters(siege).len(), 1);
}

#[test]
fn a_spell_that_never_asks_for_its_target_is_not_automatic() {
    let grace = card(
        "t_grace",
        "Test Grace",
        "{0}",
        "Instant",
        "You gain life equal to target creature's power.",
    );
    let bundle = magic_compiler::compile_bundle(&[grace], vec![]).unwrap();
    assert!(!bundle.cards[0].fully_supported);
}

#[test]
fn when_you_do_also_follows_what_was_not_optional() {
    let trick = card(
        "t_trick",
        "Test Trick",
        "{0}",
        "Sorcery",
        "Create a 1/1 blue Faerie creature token. When you do, tap target creature an opponent controls.",
    );
    let mut t = Table::new(&[bear(), trick], &[&["t_bear", "t_trick"], &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.cast(ME, "t_trick", vec![]);
    t.settle();
    t.drv
        .step(
            ME,
            Action::SelectTarget {
                target: object(theirs),
            },
        )
        .unwrap();
    t.settle();
    assert!(t.tapped(theirs));
}

#[test]
fn an_aura_that_comes_back_asks_what_it_enchants() {
    let aura = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature gets +2/+2.",
    );
    let back = card(
        "t_back",
        "Test Back",
        "{0}",
        "Sorcery",
        "Return target enchantment card from your graveyard to the battlefield.",
    );
    let twin = card(
        "t_twin",
        "Test Twin",
        "{0}",
        "Sorcery",
        "Create a token that's a copy of target enchantment.",
    );
    let mut t = Table::new(
        &[bear(), kill(), shatter(), aura, back, twin],
        &[
            &[
                "t_bear",
                "t_aura",
                "t_shatter",
                "t_back",
                "t_twin",
                "t_kill",
            ],
            &["t_bear"],
        ],
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_bear", vec![]);
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.play(ME, "t_aura", vec![object(mine)]);
    let on_table = t.on_table(ME, "t_aura").unwrap();
    t.play(ME, "t_shatter", vec![object(on_table)]);
    let gone = t.in_graveyard(ME, "t_aura").unwrap();
    for (spell, target, wanted) in [("t_back", None, theirs), ("t_twin", Some(()), mine)] {
        let target = if target.is_none() {
            gone
        } else {
            t.on_table(ME, "t_aura").unwrap()
        };
        t.play(ME, spell, vec![object(target)]);
        assert!(
            matches!(t.drv.decision(), DecisionState::Prompt { .. }),
            "{:?}",
            t.drv.decision()
        );
        let pick = t.drv.session.legal_actions(ME).into_iter()
            .find(|a| matches!(a, Action::Answer { answer: ChoiceAnswer::PickObject { id }, .. } if *id == wanted)).unwrap();
        t.drv.step(ME, pick).unwrap();
        assert_eq!(t.size(wanted), (4, 4));
    }
    // It doesn't look for another when its creature dies.
    t.play(ME, "t_kill", vec![object(theirs)]);
    assert!(matches!(t.drv.decision(), DecisionState::Priority));
    assert!(t.in_graveyard(ME, "t_aura").is_some());
}

#[test]
fn one_ability_at_two_prices() {
    let shard = card(
        "t_shard",
        "Test Shard",
        "{0}",
        "Artifact",
        "{3}, {T} or {B}, {T}: You gain 1 life.",
    );
    let mut t = Table::new(
        &[bear(), mana(), shard],
        &[&["t_shard", "t_mana"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_shard", vec![]);
    t.mana(ME);
    let shard = t.on_table(ME, "t_shard").unwrap();
    let mut ways = t.drv.session.legal_actions(ME);
    ways.retain(|a| matches!(a, Action::BeginActivate { object, .. } if *object == shard));
    assert_eq!(ways.len(), 2);
    let before = t.drv.session.state().players()[0].life;
    t.drv.step(ME, ways[1].clone()).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        t.drv.step(ME, Action::PayFromPool).unwrap();
    }
    t.settle();
    let me = &t.drv.session.state().players()[0];
    assert_eq!(me.life, before + 1);
    assert_eq!(me.mana_pool.iter().sum::<u32>(), 4);
}

#[test]
fn it_is_the_enchanted_creature() {
    let aura = card(
        "t_mutation",
        "Test Mutation",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature is a Turtle with base power and toughness 0/1. It can't attack and loses all abilities.",
    );
    let flyer = creature("t_flyer", "Test Flyer", "2", "Flying");
    let mut t = Table::new(
        &[bear(), aura, flyer],
        &[&["t_flyer", "t_mutation"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_flyer", vec![]);
    let flyer = t.on_table(ME, "t_flyer").unwrap();
    t.play(ME, "t_mutation", vec![object(flyer)]);
    assert!(t.on_table(ME, "t_mutation").is_some());
    assert_eq!(t.size(flyer), (0, 1));
    let board = t.drv.session.state().evaluate_board();
    assert!(board.get(flyer).unwrap().keywords.is_empty());
}
