//! Keywords that are played from the sentence they stand for, with what the sentence can't say.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, DecisionState, ObjectId, PlayerId, TargetRef,
};
use magic_ir::{GamePhase, Zone};
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    let name = format!("Test {}", &id[2..]);
    card(id, &name, "{0}", "Sorcery", text)
}

fn instant(id: &str, text: &str) -> RawCardInput {
    RawCardInput {
        type_line: "Instant".into(),
        ..spell(id, text)
    }
}

fn being(id: &str, size: &str, text: &str) -> RawCardInput {
    creature(id, &format!("Test {}", &id[2..]), size, text)
}

fn yes(value: bool) -> ChoiceAnswer {
    ChoiceAnswer::YesNo { value }
}

fn times(value: i32) -> ChoiceAnswer {
    ChoiceAnswer::PickNumber { value }
}

fn picks(id: ObjectId) -> ChoiceAnswer {
    ChoiceAnswer::PickObject { id }
}

fn at(id: PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

/// Casts it with these answers to what's asked, and these targets, and leaves it on the stack.
fn cast(t: &mut Table, who: PlayerId, id: &str, says: &[ChoiceAnswer], aims: &[TargetRef]) {
    let begin = Action::BeginCast {
        object: t.in_hand(who, id),
        option_id: 0,
        from_zone: Zone::Hand,
    };
    t.drv.step(who, begin).unwrap();
    let (mut says, mut aims) = (says.iter(), aims.iter());
    for _ in 0..40 {
        let legal = t.drv.session.legal_actions(who);
        let action = match t.drv.decision() {
            DecisionState::Priority => {
                assert!(says.next().is_none(), "something wasn't asked");
                return;
            }
            // What it's paid with is whatever comes first.
            DecisionState::Prompt { .. } => {
                match says.next() {
                    Some(answer) => t.say(answer.clone()),
                    None => {
                        t.pick();
                    }
                }
                continue;
            }
            _ if legal
                .iter()
                .any(|a| matches!(a, Action::SelectTarget { .. })) =>
            {
                let target = *aims.next().expect("another target");
                Action::SelectTarget { target }
            }
            _ => {
                let skip = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
                legal.iter().find(skip).unwrap().clone()
            }
        };
        t.drv.step(who, action).unwrap();
    }
    panic!("it's never cast: {:?}", t.drv.decision());
}

/// To the upkeep of this turn, with what triggers there resolving until something is asked.
fn upkeep(t: &mut Table, turn: u32) {
    t.drv.advance_to(turn, GamePhase::Upkeep, 64);
    t.settle();
}

fn has(t: &Table, id: ObjectId, keyword: &str) -> bool {
    let board = t.drv.session.state().evaluate_board();
    let keyword = t.db.keyword_id(keyword).unwrap();
    board.get(id).unwrap().keywords.contains(&keyword)
}

fn asked(t: &Table) -> bool {
    matches!(t.drv.decision(), DecisionState::Prompt { .. })
}

fn hits(t: &mut Table, turn: u32, with: &[ObjectId]) {
    t.main(turn);
    t.attack(with);
}

/// Everybody blocks nothing, and combat damage is dealt.
fn unblocked(t: &mut Table) {
    let phase = |t: &Table| t.drv.session.state().phase();
    while phase(t) != GamePhase::Main2 {
        match t.drv.decision() {
            DecisionState::DeclareBlockers => {
                let who = t.drv.session.current_actor().unwrap();
                t.drv.step(who, Action::ConfirmBlockers).unwrap();
            }
            DecisionState::Priority => {
                t.drv.pass_priority();
            }
            other => panic!("{other:?}"),
        }
    }
}

// ---- Storm, gravestorm, demonstrate ----

/// CR 702.40a: a copy for each spell cast before it, whoever cast it, and none for one cast in response.
#[test]
fn storm_counts_what_was_cast_before_it() {
    let storm = spell("t_storm", "You gain 1 life.\nStorm");
    let reply = instant("t_reply", "You gain 1 life.");
    let hand = ["t_storm", "t_reply"];
    let mut t = Table::new(&[storm, reply], &[&hand, &["t_reply"]]);
    t.main(1);
    t.play(ME, "t_reply", vec![]);
    t.cast(ME, "t_reply", vec![]);
    t.drv.pass_priority();
    t.cast(THEM, "t_reply", vec![]);
    t.settle();
    t.cast(ME, "t_storm", vec![]);
    t.drv.pass_priority();
    t.cast(THEM, "t_reply", vec![]);
    t.settle();
    // Two replies, the storm and three copies.
    assert_eq!((t.life(ME), t.life(THEM)), (26, 22));
}

/// CR 707.10c: each copy can go somewhere else, or where the first one goes.
#[test]
fn a_copy_gets_its_own_target() {
    let storm = spell("t_storm", "Test storm deals 1 damage to any target.\nStorm");
    let other = spell("t_other", "You gain 1 life.");
    let hand = ["t_storm", "t_other"];
    let mut t = Table::new(&[storm, other], &[&hand, &["t_other"], &["t_other"]]);
    t.main(1);
    t.play(ME, "t_other", vec![]);
    t.play(ME, "t_other", vec![]);
    t.cast(ME, "t_storm", vec![at(THEM)]);
    t.settle();
    let DecisionState::Prompt { .. } = t.drv.decision() else {
        panic!("a target for the first copy")
    };
    // Two copies: one at the third player, the other stays.
    let there_are = t.drv.session.legal_actions(ME).len();
    assert!(there_are >= 3, "three players: {there_are}");
    let players = [THEM, ME, THIRD];
    let third = players.iter().position(|p| *p == THIRD).unwrap() as u16;
    t.say(ChoiceAnswer::PickMode { index: third });
    t.say(ChoiceAnswer::PickMode { index: 0 });
    t.settle();
    assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), [22, 18, 19]);
}

/// The copies come even when the spell itself was countered (CR 608.2h).
#[test]
fn a_countered_spell_still_storms() {
    let storm = spell("t_storm", "You gain 1 life.\nStorm");
    let other = spell("t_other", "You gain 1 life.");
    let no = instant("t_no", "Counter target sorcery spell.");
    let hand = ["t_storm", "t_other"];
    let mut t = Table::new(&[storm, other, no], &[&hand, &["t_no"]]);
    t.main(1);
    t.play(ME, "t_other", vec![]);
    t.cast(ME, "t_storm", vec![]);
    let it = t.drv.session.state().stack()[0];
    t.drv.pass_priority();
    t.cast(THEM, "t_no", vec![object(it)]);
    t.settle();
    assert_eq!(t.life(ME), 22);
}

/// The last one cast counts the other too.
#[test]
fn storm_from_something_else() {
    let gives = card(
        "t_gives",
        "Test Giver",
        "{0}",
        "Enchantment",
        "Instant and sorcery spells you cast have storm.",
    );
    let other = spell("t_other", "You gain 1 life.");
    let hand = ["t_gives", "t_other"];
    let mut t = Table::new(&[gives, other], &[&hand, &["t_other"]]);
    t.main(1);
    t.play(ME, "t_gives", vec![]);
    t.play(ME, "t_other", vec![]);
    assert_eq!(t.life(ME), 22);
}

/// CR 702.69a: tokens and other permanents count, a card discarded doesn't.
#[test]
fn gravestorm() {
    let storm = spell("t_storm", "You gain 1 life.\nGravestorm");
    let toss = spell("t_toss", "Discard a card.");
    let hand = ["t_storm", "t_bear", "t_kill", "t_toss"];
    let mut t = Table::new(&[storm, toss, bear(), kill()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    t.play(ME, "t_storm", vec![]);
    assert_eq!(t.life(ME), 22);
}

/// CR 702.144a: only if you copy it does an opponent of your choice.
#[test]
fn demonstrate() {
    for (copies, lives) in [(true, [22, 20, 21]), (false, [21, 20, 20])] {
        let it = spell("t_it", "You gain 1 life.\nDemonstrate");
        let hands: [&[&str]; 3] = [&["t_it"], &["t_bear"], &["t_bear"]];
        let mut t = Table::new(&[it, bear()], &hands);
        t.main(1);
        t.cast(ME, "t_it", vec![]);
        t.settle();
        t.say(yes(copies));
        if copies {
            t.say(ChoiceAnswer::PickMode { index: 1 });
        }
        t.settle();
        assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), lives);
    }
}

// ---- Cumulative upkeep ----

/// CR 702.24a: for each age counter, all of it or nothing.
#[test]
fn cumulative_upkeep() {
    let it = being("t_it", "2", "Cumulative upkeep—Pay 2 life.");
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    upkeep(&mut t, 3);
    t.say(yes(true));
    assert_eq!(t.life(ME), 18);
    upkeep(&mut t, 5);
    t.say(yes(true));
    assert_eq!(t.life(ME), 14);
    upkeep(&mut t, 7);
    t.say(yes(false));
    assert_eq!((t.life(ME), t.count(ME, "t_it")), (14, 0));
}

/// What it asks for can also be something to do.
#[test]
fn cumulative_upkeep_with_something_to_do() {
    let gift = being("t_it", "2", "Cumulative upkeep—An opponent gains 1 life.");
    let mut t = Table::new(&[gift, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    for (turn, life) in [(3, 21), (5, 23)] {
        upkeep(&mut t, turn);
        t.say(yes(true));
        t.settle();
        assert_eq!((t.life(THEM), t.count(ME, "t_it")), (life, 1));
    }

    let fire = being("t_it", "2", "Cumulative upkeep—Add {R}.");
    let mut t = Table::new(&[fire, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    upkeep(&mut t, 3);
    t.say(yes(true));
    let pool = |t: &Table| t.drv.session.state().player(ME).unwrap().mana_pool;
    assert_eq!(pool(&t).iter().sum::<u32>(), 1);
}

/// A counter on a creature of theirs, the same one twice: it can't be paid without one.
#[test]
fn cumulative_upkeep_for_a_creature_of_theirs() {
    let text = "Cumulative upkeep—Put a +1/+1 counter on a creature an opponent controls.";
    let it = being("t_it", "2", text);
    let mut t = Table::new(&[it, bear(), kill()], &[&["t_it"], &["t_bear", "t_kill"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    upkeep(&mut t, 3);
    t.say(yes(true));
    upkeep(&mut t, 5);
    t.say(yes(true));
    assert_eq!(t.size(theirs), (5, 5));
    t.main(6);
    t.play(THEM, "t_kill", vec![object(theirs)]);
    upkeep(&mut t, 7);
    assert_eq!(t.count(ME, "t_it"), 0, "nobody to put it on");
}

/// Given in quotes, and for whoever controls what has it.
#[test]
fn cumulative_upkeep_from_an_aura() {
    let aura = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature has \"Cumulative upkeep {1}.\"",
    );
    let mut t = Table::new(&[aura, bear()], &[&["t_aura"], &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let it = t.on_table(THEM, "t_bear").unwrap();
    t.main(3);
    t.play(ME, "t_aura", vec![object(it)]);
    upkeep(&mut t, 4);
    assert_eq!(t.count(THEM, "t_bear"), 0, "no mana");
}

// ---- Exploit, renown, backup ----

/// CR 702.110b: also when it's the one that's sacrificed, and not when nothing is.
#[test]
fn exploit() {
    let text = "Exploit\nWhen this creature exploits a creature, you gain 3 life.";
    for (which, life) in [(Some("t_it"), 23), (Some("t_bear"), 23), (None, 20)] {
        let it = being("t_it", "2", text);
        let mut t = Table::new(&[it, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_it", vec![]);
        t.say(yes(which.is_some()));
        if let Some(id) = which {
            let id = t.on_table(ME, id).unwrap();
            t.say(picks(id));
            assert_eq!(t.drv.session.state().object(id).map(|o| o.zone), None);
        }
        t.settle();
        assert_eq!(t.life(ME), life, "{which:?}");
    }
}

/// From another card, and "whenever a creature you control exploits a creature".
#[test]
fn exploit_from_something_else() {
    let text = "Other creatures you control have exploit.\nWhenever a creature you control exploits a \
                creature, you gain 3 life.";
    let gives = being("t_gives", "2", text);
    let mut t = Table::new(&[gives, bear()], &[&["t_gives", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_gives", vec![]);
    assert!(!asked(&t), "it doesn't have it itself");
    t.play(ME, "t_bear", vec![]);
    t.say(yes(true));
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.say(picks(bear));
    t.settle();
    assert_eq!(t.life(ME), 23);
}

/// CR 702.112a: once, and it stays renowned.
#[test]
fn renown() {
    let text = "Renown 2\nWhenever this creature attacks, if it's renowned, you gain 1 life.";
    let it = being("t_it", "2", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    for (turn, size, life) in [(3, 4, 20), (5, 4, 21)] {
        hits(&mut t, turn, &[it]);
        unblocked(&mut t);
        assert_eq!((t.size(it), t.life(ME)), ((size, size), life));
    }
}

#[test]
fn renown_from_something_else() {
    let text = "Attacking creatures you control have renown 1.";
    let gives = being("t_gives", "2", text);
    let mut t = Table::new(&[gives, bear()], &[&["t_gives", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_gives", vec![]);
    t.play(ME, "t_bear", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    hits(&mut t, 3, &[it]);
    unblocked(&mut t);
    assert_eq!(t.size(it), (3, 3));
}

/// CR 702.165a: what's below it, to another creature and until end of turn.
#[test]
fn backup() {
    let text = "Vigilance\nBackup 1\nFlying\nWhen this creature dies, you gain 3 life.";
    for on_itself in [false, true] {
        let it = being("t_it", "2", text);
        let hand = ["t_it", "t_bear", "t_kill"];
        let mut t = Table::new(&[it, bear(), kill()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.cast(ME, "t_it", vec![]);
        while !matches!(t.drv.decision(), DecisionState::CastingSequence) {
            t.drv.pass_priority();
        }
        let bear = t.on_table(ME, "t_bear").unwrap();
        let it = t.on_table(ME, "t_it").unwrap();
        let target = if on_itself { it } else { bear };
        let aim = Action::SelectTarget {
            target: object(target),
        };
        t.drv.step(ME, aim).unwrap();
        t.settle();
        assert_eq!(t.size(target), (3, 3));
        let has = (has(&t, bear, "flying"), has(&t, bear, "vigilance"));
        assert_eq!(has, (!on_itself, false));
        t.play(ME, "t_kill", vec![object(target)]);
        assert_eq!(t.life(ME), 23);
    }
}

// ---- What's done as it enters ----

/// CR 702.82: the counters, and what it devoured.
#[test]
fn devour() {
    let text =
        "Devour 2\nWhen this creature enters, you gain 3 life for each creature it devoured.";
    let it = being("t_it", "1", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    while t.hand(ME) > 0 && t.count(ME, "t_bear") < 2 {
        t.main(t.drv.session.state().turn_number() + 2);
        let bear = t.def("t_bear");
        if t.drv.find_hand_object(ME, bear).is_some() {
            t.play(ME, "t_bear", vec![]);
        }
    }
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_it", vec![]);
    t.say(picks(bears[0]));
    if asked(&t) {
        t.say(picks(bears[1]));
    }
    if asked(&t) {
        t.say(ChoiceAnswer::DonePicking);
    }
    t.settle();
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!((t.size(it), t.life(ME)), ((5, 5), 26));
    assert_eq!(t.count(ME, "t_bear"), 0);
}

/// None is fine too, and then it devoured nothing.
#[test]
fn devour_nothing() {
    let text = "Devour 1\nThis creature has flying if it devoured a creature.";
    for eats in [false, true] {
        let it = being("t_it", "1", text);
        let mut t = Table::new(&[it, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_it", vec![]);
        t.say(match eats {
            true => picks(bear),
            false => ChoiceAnswer::DonePicking,
        });
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!(has(&t, it, "flying"), eats);
        assert_eq!(t.size(it).0, 1 + i32::from(eats));
    }
}

/// CR 702.104: an opponent decides, and it's only for the one who says no.
#[test]
fn tribute() {
    let text = "Tribute 3\nWhen this creature enters, if tribute wasn't paid, you gain 4 life.";
    for (paid, size, life) in [(true, 5, 20), (false, 2, 24)] {
        let it = being("t_it", "2", text);
        let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        assert_eq!(t.drv.session.current_actor(), Some(THEM));
        t.say(yes(paid));
        t.settle();
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!((t.size(it), t.life(ME)), ((size, size), life));
    }
}

/// CR 702.38a: cards that share a creature type with it, from the hand.
#[test]
fn amplify() {
    let it = being("t_it", "1", "Amplify 2");
    let mut elf = being("t_elf", "1", "");
    elf.type_line = "Creature — Elf".into();
    let mut t = Table::new(
        &[it, bear(), elf],
        &[&["t_it", "t_bear", "t_elf"], &["t_bear"]],
    );
    t.main(1);
    let had = t.hand(ME);
    t.play(ME, "t_it", vec![]);
    let legal = t.drv.session.legal_actions(ME);
    let elf = t.in_hand(ME, "t_elf");
    let offers = |id| {
        legal
            .iter()
            .any(|a| matches!(a, Action::Answer { answer, .. } if *answer == picks(id)))
    };
    assert!(!offers(elf));
    let bear = t.in_hand(ME, "t_bear");
    t.say(picks(bear));
    if asked(&t) {
        t.say(ChoiceAnswer::DonePicking);
    }
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!((t.size(it), t.hand(ME)), ((3, 3), had - 1));
}

// ---- In combat ----

/// CR 702.25: each instance, and not against flanking.
#[test]
fn flanking() {
    for (theirs, survives) in [("", false), ("Flanking", true)] {
        let mine = being("t_mine", "1", "Flanking, flanking");
        let theirs = being("t_theirs", "2", theirs);
        let mut t = Table::new(&[mine, theirs], &[&["t_mine"], &["t_theirs"]]);
        t.main(1);
        t.play(ME, "t_mine", vec![]);
        t.main(2);
        t.play(THEM, "t_theirs", vec![]);
        let (mine, theirs) = (t.on_table(ME, "t_mine"), t.on_table(THEM, "t_theirs"));
        let (mine, theirs) = (mine.unwrap(), theirs.unwrap());
        hits(&mut t, 3, &[mine]);
        t.block(&[(theirs, mine)]);
        t.settle();
        assert_eq!(t.count(THEM, "t_theirs") == 1, survives);
        assert_eq!(t.size(mine), (1, 1));
    }
}

/// CR 702.23a: for each creature beyond the first.
#[test]
fn rampage() {
    for (blockers, size) in [(1, 2), (2, 5)] {
        let mine = being("t_mine", "2", "Rampage 3");
        let mut t = Table::new(&[mine, bear()], &[&["t_mine"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_mine", vec![]);
        let mine = t.on_table(ME, "t_mine").unwrap();
        for turn in [2, 4] {
            t.main(turn);
            t.play(THEM, "t_bear", vec![]);
        }
        hits(&mut t, 5, &[mine]);
        let bears = t.all(THEM, "t_bear");
        let blocks: Vec<_> = bears
            .into_iter()
            .take(blockers)
            .map(|b| (b, mine))
            .collect();
        t.block(&blocks);
        t.settle();
        assert_eq!(t.size(mine), (size, size));
    }
}

fn attack_both(t: &mut Table, who: &[(ObjectId, PlayerId)]) {
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    for &(attacker, id) in who {
        let target = AttackTarget::Player { id };
        let assign = Action::AssignAttacker { attacker, target };
        t.drv.step(ME, assign).unwrap();
    }
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
}

/// CR 702.121a: for each opponent attacked, and not for each creature.
#[test]
fn melee() {
    let mine = being("t_mine", "2", "Melee");
    let hands: [&[&str]; 3] = [&["t_mine", "t_bear"], &["t_bear"], &["t_bear"]];
    for (second, size) in [(THEM, 3), (THIRD, 4)] {
        let mut t = Table::new(&[mine.clone(), bear()], &hands);
        t.main(1);
        t.play(ME, "t_mine", vec![]);
        t.play(ME, "t_bear", vec![]);
        let (mine, bear) = (t.on_table(ME, "t_mine"), t.on_table(ME, "t_bear"));
        let (mine, bear) = (mine.unwrap(), bear.unwrap());
        t.main(4);
        attack_both(&mut t, &[(mine, THEM), (bear, second)]);
        t.settle();
        assert_eq!(t.size(mine), (size, size));
    }
}

/// CR 702.116a: a copy for each other opponent, if you like, attacking them and gone afterwards.
#[test]
fn myriad() {
    let sword = card(
        "t_sword",
        "Test Sword",
        "{0}",
        "Artifact — Equipment",
        "Equipped creature has myriad.\nEquip {0}",
    );
    for (itself, copies) in [(true, true), (true, false), (false, true)] {
        let text = if itself { "Myriad" } else { "" };
        let mine = being("t_mine", "2", text);
        let hands: [&[&str]; 3] = [&["t_mine", "t_sword"], &["t_bear"], &["t_bear"]];
        let mut t = Table::new(&[mine, bear(), sword.clone()], &hands);
        t.main(1);
        t.play(ME, "t_mine", vec![]);
        let mine = t.on_table(ME, "t_mine").unwrap();
        t.main(4);
        if !itself {
            t.play(ME, "t_sword", vec![]);
            let sword = t.on_table(ME, "t_sword").unwrap();
            t.activate(ME, sword, &[object(mine)]);
            t.settle();
        }
        attack_both(&mut t, &[(mine, THEM)]);
        t.settle();
        t.say(match copies {
            true => ChoiceAnswer::PickMode { index: 0 },
            false => ChoiceAnswer::DonePicking,
        });
        assert_eq!(t.tokens(ME), usize::from(copies));
        unblocked(&mut t);
        let third = if copies { 18 } else { 20 };
        assert_eq!([THEM, THIRD].map(|p| t.life(p)), [18, third]);
        assert_eq!(t.tokens(ME), 0);
    }
}

/// With one opponent there's nobody else to attack, and it stays.
#[test]
fn myriad_with_two_players() {
    let mine = being("t_mine", "2", "Myriad");
    let mut t = Table::new(&[mine, bear()], &[&["t_mine"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_mine", vec![]);
    let mine = t.on_table(ME, "t_mine").unwrap();
    hits(&mut t, 3, &[mine]);
    unblocked(&mut t);
    assert_eq!((t.count(ME, "t_mine"), t.tokens(ME)), (1, 0));
}

/// CR 702.191a: more mana than the smaller of the two.
#[test]
fn increment() {
    let it = being("t_it", "2", "Increment");
    let mut two = being("t_two", "2", "");
    two.mana_cost = "{2}".into();
    let mut three = being("t_three", "2", "");
    three.mana_cost = "{3}".into();
    let hand = ["t_it", "t_two", "t_three", "t_mana"];
    let mut t = Table::new(&[it, two, three, mana()], &[&hand, &["t_two"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.mana(ME);
    cast(&mut t, ME, "t_two", &[], &[]);
    t.settle();
    assert_eq!(t.size(it), (2, 2));
    cast(&mut t, ME, "t_three", &[], &[]);
    t.settle();
    assert_eq!(t.size(it), (3, 3));
}

// ---- Paid on top ----

/// CR 702.157a: as often as there's mana for it.
#[test]
fn squad() {
    for (n, tokens) in [(0, 0), (2, 2)] {
        let it = being("t_it", "2", "Squad {2}");
        let mut t = Table::new(&[it, mana()], &[&["t_it", "t_mana"], &["t_mana"]]);
        t.main(1);
        t.mana(ME);
        cast(&mut t, ME, "t_it", &[times(n)], &[]);
        t.settle();
        assert_eq!((t.tokens(ME), t.count(ME, "t_it")), (tokens, 1 + tokens));
    }
}

/// CR 702.175b: each is paid for itself.
#[test]
fn offspring_twice() {
    let it = being("t_it", "3", "Offspring {1}\nOffspring {2}");
    for (first, second) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut t = Table::new(&[it.clone(), mana()], &[&["t_it", "t_mana"], &["t_mana"]]);
        t.main(1);
        t.mana(ME);
        cast(&mut t, ME, "t_it", &[yes(first), yes(second)], &[]);
        t.settle();
        assert_eq!(t.tokens(ME), usize::from(first) + usize::from(second));
        let small = t
            .all(ME, "t_it")
            .into_iter()
            .filter(|&id| t.size(id) == (1, 1));
        assert_eq!(small.count(), t.tokens(ME));
    }
}

/// From another card: only for what that is about, and only what it was paid for.
#[test]
fn offspring_from_something_else() {
    let gives = card(
        "t_gives",
        "Test Giver",
        "{0}",
        "Enchantment",
        "Creature spells you cast have offspring {2}.",
    );
    let hand = ["t_gives", "t_bear", "t_mana"];
    for paid in [true, false] {
        let mut t = Table::new(&[gives.clone(), bear(), mana()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_gives", vec![]);
        t.mana(ME);
        cast(&mut t, ME, "t_bear", &[yes(paid)], &[]);
        t.settle();
        assert_eq!(t.tokens(ME), usize::from(paid));
    }
}

/// CR 702.56a, and each copy with its own target.
#[test]
fn replicate() {
    let it = spell(
        "t_it",
        "Replicate {1}\nTest it deals 1 damage to any target.",
    );
    let mut t = Table::new(&[it, mana()], &[&["t_it", "t_mana"], &["t_mana"]]);
    t.main(1);
    t.mana(ME);
    cast(&mut t, ME, "t_it", &[times(3)], &[at(THEM)]);
    t.settle();
    for _ in 0..3 {
        t.say(ChoiceAnswer::PickMode { index: 0 });
    }
    t.settle();
    assert_eq!(t.life(THEM), 16);
}

/// "The replicate cost is equal to its mana cost."
#[test]
fn replicate_for_its_mana_cost() {
    let gives = card(
        "t_gives",
        "Test Giver",
        "{0}",
        "Enchantment",
        "Each instant and sorcery spell you cast has replicate. The replicate cost is equal to its \
         mana cost.",
    );
    let mut it = spell("t_it", "You gain 1 life.");
    it.mana_cost = "{2}".into();
    let hand = ["t_gives", "t_it", "t_mana"];
    let mut t = Table::new(&[gives, it, mana()], &[&hand, &["t_mana"]]);
    t.main(1);
    t.play(ME, "t_gives", vec![]);
    t.mana(ME);
    cast(&mut t, ME, "t_it", &[times(1)], &[]);
    t.settle();
    assert_eq!(t.life(ME), 22);
}

/// CR 702.153a: only a creature with that much power.
#[test]
fn casualty() {
    for (size, asks) in [("1", false), ("2", true)] {
        let it = spell("t_it", "Casualty 2\nYou gain 1 life.");
        let mine = being("t_mine", size, "");
        let mut t = Table::new(&[it, mine], &[&["t_it", "t_mine"], &["t_mine"]]);
        t.main(1);
        t.play(ME, "t_mine", vec![]);
        let answers = [yes(true)];
        cast(&mut t, ME, "t_it", &answers[..usize::from(asks)], &[]);
        t.settle();
        assert_eq!(t.life(ME), 21 + i32::from(asks));
        assert_eq!(t.count(ME, "t_mine") == 0, asks);
    }
}

/// CR 702.78a: two creatures that share a color with the spell.
#[test]
fn conspire() {
    for (color, asks) in [("B", true), ("R", false)] {
        let mut it = spell("t_it", "Conspire\nYou gain 1 life.");
        it.colors = vec!["B".into()];
        let mut mine = being("t_mine", "1", "");
        mine.colors = vec![color.into()];
        let mut other = being("t_other", "1", "");
        other.colors = vec!["B".into()];
        let hand = ["t_it", "t_mine", "t_other"];
        let mut t = Table::new(&[it, mine, other], &[&hand, &["t_mine"]]);
        t.main(1);
        t.play(ME, "t_mine", vec![]);
        t.play(ME, "t_other", vec![]);
        let answers = [yes(true)];
        cast(&mut t, ME, "t_it", &answers[..usize::from(asks)], &[]);
        t.settle();
        assert_eq!(t.life(ME), 21 + i32::from(asks));
        let mine = t.on_table(ME, "t_mine").unwrap();
        assert_eq!(t.tapped(mine), asks);
    }
}

// ---- Rebound, dredge, hideaway, living metal ----

/// CR 702.88a: from exile in the next upkeep, once.
#[test]
fn rebound() {
    let it = spell("t_it", "You gain 1 life.\nRebound");
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let state = t.drv.session.state();
    assert_eq!(state.player(ME).unwrap().exile.len(), 1);
    upkeep(&mut t, 3);
    let card = t.drv.session.state().player(ME).unwrap().exile[0];
    t.say(picks(card));
    t.settle();
    assert_eq!(t.life(ME), 22);
    assert!(t.in_graveyard(ME, "t_it").is_some());
    upkeep(&mut t, 5);
    assert!(!asked(&t));
}

/// It isn't for a spell cast from somewhere else.
#[test]
fn rebound_only_from_the_hand() {
    let it = spell("t_it", "You gain 1 life.\nRebound\nFlashback {0}");
    let toss = spell("t_toss", "Discard your hand.");
    let mut t = Table::new(&[it, toss, bear()], &[&["t_it", "t_toss"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_toss", vec![]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    let begin = t.offered(ME, it)[0].clone();
    t.drv.step(ME, begin).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let pay = t.drv.session.legal_actions(ME);
        let skip = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
        t.drv
            .step(ME, pay.iter().find(skip).unwrap().clone())
            .unwrap();
    }
    t.settle();
    assert_eq!(t.life(ME), 21);
    upkeep(&mut t, 3);
    assert!(!asked(&t));
}

/// CR 702.52a: for the draw of the turn and for one of several.
#[test]
fn dredge() {
    let it = being("t_it", "2", "Dredge 2");
    let draw = spell("t_draw", "Draw two cards.");
    let cards = [it, draw, bear(), kill()];
    let hand = ["t_it", "t_kill", "t_draw"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    let library = |t: &Table| t.drv.session.state().player(ME).unwrap().library.len();
    let gone = |t: &mut Table| {
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        t.play(ME, "t_kill", vec![object(it)]);
        t.in_graveyard(ME, "t_it").unwrap()
    };
    t.main(1);
    let it = gone(&mut t);
    let (had, there) = (t.hand(ME), library(&t));
    t.play(ME, "t_draw", vec![]);
    t.say(picks(it));
    // Another one may have been milled.
    if asked(&t) {
        t.say(ChoiceAnswer::DonePicking);
    }
    assert_eq!((t.hand(ME), library(&t)), (had - 1 + 2, there - 3));
}

#[test]
fn dredge_in_the_draw_step() {
    let it = being("t_it", "2", "Dredge 1");
    let mut t = Table::new(&[it, kill()], &[&["t_it", "t_kill"], &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    let had = t.hand(ME);
    while !asked(&t) {
        match t.drv.decision() {
            DecisionState::DeclareAttackers => {
                let who = t.drv.session.current_actor().unwrap();
                t.drv.step(who, Action::ConfirmAttackers).unwrap();
            }
            _ => {
                t.drv.pass_priority();
            }
        }
    }
    assert_eq!(t.drv.session.state().phase(), GamePhase::Draw);
    t.say(picks(it));
    assert_eq!(t.hand(ME), had + 1);
    assert!(t.drv.find_hand_object(ME, t.def("t_it")).is_some());
    t.main(3);
}

/// CR 702.52b: not with too few cards in the library.
#[test]
fn dredge_needs_enough_cards() {
    let it = being("t_it", "2", "Dredge 40");
    let draw = spell("t_draw", "Draw a card.");
    let hand = ["t_it", "t_kill", "t_draw"];
    let mut t = Table::new(&[it, kill(), draw], &[&hand, &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    t.play(ME, "t_draw", vec![]);
    assert!(!asked(&t));
}

/// CR 702.75a: face down, and played later, a land only in your own turn.
#[test]
fn hideaway() {
    let text = "Hideaway 8\n{T}: You may play the exiled card without paying its mana cost.";
    let it = card("t_it", "Test It", "{0}", "Artifact", text);
    let swamp = card("t_swamp", "Swamp", "", "Basic Land — Swamp", "");
    for hides in ["t_big", "t_swamp"] {
        let mut big = being("t_big", "7", "");
        big.mana_cost = "{7}".into();
        let hand = ["t_it", hides];
        let mut t = Table::new(&[it.clone(), swamp.clone(), big], &[&hand, &["t_swamp"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        let def = t.def(hides);
        let state = t.drv.session.state();
        let top = state.player(ME).unwrap().library.iter().rev().take(8);
        let one = top
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == def);
        // One of three is nearly always it: another seed otherwise.
        let one = one.expect("one of them");
        t.say(picks(one));
        let exile = t.drv.session.state().player(ME).unwrap().exile.clone();
        assert_eq!(exile.len(), 1);
        assert!(
            t.drv
                .session
                .state()
                .object(exile[0])
                .unwrap()
                .is_face_down()
        );
        let it = t.on_table(ME, "t_it").unwrap();
        t.activate(ME, it, &[]);
        t.settle();
        t.say(picks(exile[0]));
        t.settle();
        assert_eq!(t.count(ME, hides), 1, "{hides}");
    }
}

/// It gives the keyword to others, not to itself.
#[test]
fn casts_what_gives_replicate() {
    let text = "Flying\nEach instant and sorcery spell you cast has replicate. The replicate cost is \
                equal to its mana cost.";
    let it = being("t_it", "2", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(3);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.count(ME, "t_it"), 2);
}

/// CR 702.161a
#[test]
fn living_metal() {
    let mut it = card(
        "t_it",
        "Test It",
        "{0}",
        "Artifact — Vehicle",
        "Living metal",
    );
    it.power = Some("3".into());
    it.toughness = Some("3".into());
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    let creature = |t: &Table| {
        let board = t.drv.session.state().evaluate_board();
        let types = board.get(it).unwrap().types;
        types.contains(magic_ir::CardTypeMask::CREATURE)
    };
    assert!(creature(&t));
    t.main(2);
    assert!(!creature(&t));
}

/// A spell that gains it on the stack.
#[test]
fn rebound_from_something_else() {
    let whenever =
        "Whenever you cast an instant or sorcery spell from your hand, that spell gains rebound.";
    let always = "Instant and sorcery spells you control have rebound.";
    for text in [whenever, always] {
        let gives = card("t_gives", "Test Giver", "{0}", "Enchantment", text);
        let it = spell("t_it", "You gain 1 life.");
        let mut t = Table::new(&[gives, it, bear()], &[&["t_gives", "t_it"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_gives", vec![]);
        t.play(ME, "t_it", vec![]);
        let exile = &t.drv.session.state().player(ME).unwrap().exile;
        assert_eq!(exile.len(), 1, "{text}");
        upkeep(&mut t, 3);
        assert!(asked(&t));
    }
}

/// CR 707.10f: a copy of a creature spell becomes a token.
#[test]
fn a_creature_with_storm() {
    let it = being("t_it", "2", "Storm");
    let mut t = Table::new(&[it, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![]);
    assert_eq!((t.count(ME, "t_it"), t.tokens(ME)), (2, 1));
}

/// CR 400.7: what comes back is another one, and nothing was paid for it.
#[test]
fn a_token_wasnt_paid_for() {
    let it = being("t_it", "2", "Squad {1}");
    let blink = instant(
        "t_blink",
        "Exile target creature you control, then return it to the battlefield under your control.",
    );
    let hand = ["t_it", "t_mana", "t_blink"];
    let mut t = Table::new(&[it, mana(), blink], &[&hand, &["t_mana"]]);
    t.main(1);
    t.mana(ME);
    cast(&mut t, ME, "t_it", &[times(1)], &[]);
    t.settle();
    assert_eq!(t.tokens(ME), 1);
    let state = t.drv.session.state();
    let all = t.all(ME, "t_it");
    let token = |id: &&ObjectId| state.object(**id).unwrap().is_token();
    let own = *all.iter().find(|id| !token(id)).unwrap();
    t.play(ME, "t_blink", vec![object(own)]);
    assert_eq!(t.tokens(ME), 1);
}

/// "The exiled card" is the one another ability of the same card exiled (CR 607.2a), from a search too.
#[test]
fn the_exiled_card_comes_back() {
    let text = "When this creature enters, search your library for a creature card, exile it, then \
                shuffle.\nWhen this creature dies, put the exiled card into its owner's hand.";
    let it = being("t_it", "2", text);
    let hand = ["t_it", "t_kill"];
    let mut t = Table::new(&[it, kill()], &[&hand, &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.finish();
    let it = t.on_table(ME, "t_it").unwrap();
    let exile = |t: &Table| t.drv.session.state().player(ME).unwrap().exile.len();
    assert_eq!(exile(&t), 1);
    let had = t.hand(ME);
    t.play(ME, "t_kill", vec![object(it)]);
    t.finish();
    assert_eq!((exile(&t), t.hand(ME)), (0, had));
}

/// Each of two copies that are made one after the other.
#[test]
fn new_targets_for_both_copies() {
    let text = "When you cast this spell, copy it if you control a creature, then copy it if you control \
                an artifact. You may choose new targets for the copies.\nTest it deals 1 damage to any \
                target.";
    let it = spell("t_it", text);
    let hand = ["t_it", "t_bear", "t_mana"];
    let mut t = Table::new(&[it, bear(), mana()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_mana", vec![]);
    t.cast(ME, "t_it", vec![at(THEM)]);
    t.settle();
    for _ in 0..2 {
        t.say(ChoiceAnswer::PickMode { index: 0 });
        t.settle();
    }
    assert_eq!(t.life(THEM), 17);
}

/// A copied ability goes somewhere else as well.
#[test]
fn a_copied_ability() {
    let shoots = card(
        "t_shoots",
        "Test Gun",
        "{0}",
        "Artifact",
        "{0}: This artifact deals 1 damage to any target.",
    );
    let copies = card(
        "t_copies",
        "Test Copier",
        "{0}",
        "Artifact",
        "{0}: Copy target activated ability you control. You may choose new targets for the copy.",
    );
    let hand = ["t_shoots", "t_copies"];
    let hands: [&[&str]; 3] = [&hand, &["t_shoots"], &["t_shoots"]];
    let mut t = Table::new(&[shoots, copies], &hands);
    t.main(1);
    t.play(ME, "t_shoots", vec![]);
    t.play(ME, "t_copies", vec![]);
    let shoots = t.on_table(ME, "t_shoots").unwrap();
    let copies = t.on_table(ME, "t_copies").unwrap();
    t.activate(ME, shoots, &[at(THEM)]);
    let ability = t.drv.session.state().stack_entries()[0].id;
    t.activate(ME, copies, &[TargetRef::Stack { id: ability }]);
    t.settle();
    let index = 2;
    t.say(ChoiceAnswer::PickMode { index });
    t.settle();
    assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), [20, 19, 19]);
}

/// Attackers by the number: "that many" tokens.
#[test]
fn that_many_for_the_attackers() {
    let text = "Whenever you attack with one or more creatures, create that many 1/1 green Citizen \
                creature tokens.";
    let it = being("t_it", "2", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let all = [
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    ];
    hits(&mut t, 3, &all);
    t.settle();
    assert_eq!(t.tokens(ME), 2);
}
