//! One test for each kind of mistake the comparison with Forge turned up (docs/forge.md). The rule
//! or the card's own words say what's right.

#[path = "table/mod.rs"]
mod table;

use mtg_compiler::RawCardInput;
use mtg_engine::{Action, ChoiceAnswer, ChoiceRequest, DecisionState, TargetRef};
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn life(t: &Table, seat: usize) -> i32 {
    t.drv.session.state().players()[seat].life
}

/// Plays the spell in turn 2, when both have a bear. The first choice offered is taken, unless
/// `pick` has a better one.
fn cast(t: &mut Table, pick: impl Fn(&[Action]) -> Option<Action>) {
    let object = t.in_hand(ME, "t_spell");
    let all = t.drv.session.legal_actions(ME);
    let begin = all
        .into_iter()
        .filter(|a| matches!(a, Action::BeginCast { object: o, .. } if *o == object));
    let begin: Vec<Action> = begin.collect();
    let first = pick(&begin).unwrap_or_else(|| begin[0].clone());
    t.drv.step(ME, first).unwrap();
    for _ in 0..60 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let a = if quiet {
            Action::PassPriority
        } else {
            pick(&legal).unwrap_or_else(|| legal[0].clone())
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends");
}

fn with_bears(text: &str, more: &[RawCardInput], hand: &[&str]) -> Table {
    let mut cards = vec![bear(), spell(text)];
    cards.extend(more.iter().cloned());
    let mut mine = vec!["t_bear", "t_spell"];
    mine.extend(hand);
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t
}

/// CR 700.2, 601.2c: each mode has targets of its own.
#[test]
fn the_second_mode_has_its_own_target() {
    let mut t = with_bears(
        "Choose two —\n• Put a +1/+1 counter on target creature you control.\n• Target creature an opponent controls gets -1/-1 until end of turn.",
        &[],
        &[],
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    cast(&mut t, |_| None);
    assert_eq!((t.size(mine), t.size(theirs)), ((3, 3), (1, 1)));
}

#[test]
fn the_top_three_cards_are_three() {
    let mut t = with_bears("Exile the top three cards of your library.", &[], &[]);
    cast(&mut t, |_| None);
    assert_eq!(t.drv.session.state().players()[0].exile.len(), 3);
}

/// "It" is the creature the sentence before was about, also when nothing was done to it.
#[test]
fn it_is_known_when_the_step_before_was_skipped() {
    let mut t = with_bears(
        "Put a +1/+1 counter on target creature you control if it's legendary. Then it fights target creature an opponent controls.",
        &[],
        &[],
    );
    cast(&mut t, |_| None);
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(THEM, "t_bear").is_none());
}

#[test]
fn x_is_the_power_of_what_it_goes_on() {
    let mut t = with_bears(
        "Put X +1/+1 counters on target creature you control, where X is that creature's power.",
        &[],
        &[],
    );
    let mine = t.on_table(ME, "t_bear").unwrap();
    cast(&mut t, |_| None);
    assert_eq!(t.size(mine), (4, 4));
}

/// CR 702.96b.
#[test]
fn overload_is_each_and_not_target() {
    let text = "Destroy target creature you don't control.\nOverload {0} (You may cast this spell for its overload cost. If you do, change \"target\" in its text to \"each.\")";
    let mut t = with_bears(text, &[], &[]);
    t.main(4);
    t.main(5);
    cast(&mut t, |all| {
        all.iter()
            .rfind(|a| matches!(a, Action::BeginCast { .. }))
            .cloned()
    });
    assert!(t.on_table(THEM, "t_bear").is_none());
    assert!(t.on_table(ME, "t_bear").is_some());
}

/// CR 118.9.
#[test]
fn a_card_can_say_what_else_pays_for_it() {
    let pitch = card(
        "t_pitch",
        "Test Pitch",
        "{5}{U}",
        "Instant",
        "You may pay 3 life rather than pay this spell's mana cost.\nYou gain 10 life.",
    );
    let mut t = Table::new(&[bear(), pitch], &[&["t_pitch"], &["t_bear"]]);
    t.main(1);
    let object = t.in_hand(ME, "t_pitch");
    let way = t.drv.session.legal_actions(ME).into_iter();
    let way = way.filter(|a| matches!(a, Action::BeginCast { object: o, .. } if *o == object));
    let way: Vec<Action> = way.collect();
    assert_eq!(way.len(), 1, "there's no mana for the other way");
    t.drv.step(ME, way[0].clone()).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let a = t.drv.session.legal_actions(ME)[0].clone();
        t.drv.step(ME, a).unwrap();
    }
    t.settle();
    assert_eq!(life(&t, 0), 27);
}

#[test]
fn each_creature_can_hit_itself() {
    let mut t = with_bears(
        "Each creature deals damage to itself equal to its power.",
        &[],
        &[],
    );
    cast(&mut t, |_| None);
    assert_eq!((life(&t, 0), life(&t, 1)), (20, 20));
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(THEM, "t_bear").is_none());
}

/// Every creature type can be chosen, not the first few of the alphabet (CR 205.3m).
#[test]
fn any_creature_type_can_be_chosen() {
    // Twenty types that come before "Bear" and "Zebra".
    let crowd: Vec<RawCardInput> = (0..20)
        .map(|i| {
            let mut c = creature(&format!("t_c{i}"), &format!("Test {i}"), "1", "");
            c.type_line = format!("Creature — Aa{}", (b'a' + i) as char);
            c
        })
        .collect();
    let t = with_bears(
        "Choose a creature type. Destroy all creatures of the chosen type.",
        &crowd,
        &[],
    );
    let mut t = t;
    let object = t.in_hand(ME, "t_spell");
    t.drv
        .step(
            ME,
            Action::BeginCast {
                object,
                option_id: 0,
                from_zone: mtg_ir::Zone::Hand,
            },
        )
        .unwrap();
    while !matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
        let who = t.drv.session.current_actor().unwrap();
        let a = t.drv.session.legal_actions(who)[0].clone();
        t.drv.step(who, a).unwrap();
    }
    let DecisionState::Prompt {
        request: ChoiceRequest::ChooseMode { option_count, .. },
    } = t.drv.decision().clone()
    else {
        panic!("it asks for a type");
    };
    assert_eq!(option_count, 21, "twenty and Bear");
}

/// CR 101.4: the greatest among what that player controls, and every opponent does it.
#[test]
fn each_opponent_gives_up_their_greatest() {
    let big = creature("t_big", "Test Big", "5", "");
    let doom = spell(
        "Each opponent sacrifices a creature with the greatest power among creatures that player controls.",
    );
    let mut t = Table::new(
        &[bear(), big, doom],
        &[&["t_big", "t_spell"], &["t_bear", "t_big"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_big", vec![]);
    let third = mtg_engine::PlayerId(2);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_big", vec![]);
    t.main(3);
    t.play(third, "t_bear", vec![]);
    t.main(4);
    cast(&mut t, |_| None);
    assert!(t.on_table(ME, "t_big").is_some());
    assert!(t.on_table(THEM, "t_bear").is_some() && t.on_table(THEM, "t_big").is_none());
    assert!(t.on_table(third, "t_bear").is_none());
}

/// Whoever casts it says which opponent, when there's more than one.
#[test]
fn choose_an_opponent_asks_which() {
    let offer = spell("Choose an opponent. You and that player each draw three cards.");
    let mut t = Table::new(&[bear(), offer], &[&["t_spell"], &["t_bear"], &["t_bear"]]);
    t.main(1);
    let hands = |t: &Table| -> Vec<usize> {
        t.drv
            .session
            .state()
            .players()
            .iter()
            .map(|p| p.hand.len())
            .collect()
    };
    let before = hands(&t);
    cast(&mut t, |all| {
        all.iter()
            .find(|a| {
                matches!(
                    a,
                    Action::Answer {
                        answer: ChoiceAnswer::PickMode { index: 1 },
                        ..
                    }
                )
            })
            .cloned()
    });
    let after = hands(&t);
    assert_eq!(after[1], before[1]);
    assert_eq!(after[2], before[2] + 3);
}

#[test]
fn if_you_dont_put_it_there_you_get_it() {
    let mut t = with_bears(
        "Look at the top card of your library. If it's a land card, you may put it onto the battlefield tapped. If you don't put the card onto the battlefield, put it into your hand.",
        &[],
        &[],
    );
    let before = t.drv.session.state().players()[0].hand.len();
    cast(&mut t, |_| None);
    // One card played, one found.
    assert_eq!(t.drv.session.state().players()[0].hand.len(), before);
}

/// CR 201.2: the name it last had, once it's destroyed.
#[test]
fn others_of_its_name_go_with_it() {
    let mut t = with_bears(
        "Destroy target creature an opponent controls and all other permanents with the same name as that permanent.",
        &[],
        &[],
    );
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    cast(&mut t, |all| {
        let aim = Action::SelectTarget {
            target: TargetRef::Object { id: theirs },
        };
        all.contains(&aim).then_some(aim)
    });
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(THEM, "t_bear").is_none());
}

/// CR 508.1d: with three at the table, only the attack on that player counts, so only that is offered.
#[test]
fn it_attacks_the_player_it_has_to() {
    let mut ruhan = creature(
        "t_ruhan",
        "Test Ruhan",
        "7",
        "At the beginning of combat on your turn, choose an opponent at random. This creature attacks that player this combat if able.",
    );
    ruhan.name = "Test Ruhan".into();
    let mut t = Table::new(&[bear(), ruhan], &[&["t_ruhan"], &["t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_ruhan", vec![]);
    t.main(4);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    let all = t.drv.session.legal_actions(ME);
    let attacks: Vec<&Action> = all
        .iter()
        .filter(|a| matches!(a, Action::AssignAttacker { .. }))
        .collect();
    assert_eq!(attacks.len(), 1);
    assert!(!all.contains(&Action::ConfirmAttackers));
    t.drv.step(ME, attacks[0].clone()).unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
}

/// Attacks with it on turn 3, unblocked, to the end of combat. The first choice is taken.
fn hits(text: &str, theirs: &[&str]) -> Table {
    let hitter = creature("t_hitter", "Test Hitter", "3", text);
    let mut t = Table::new(&[bear(), mana(), hitter], &[&["t_hitter"], theirs]);
    t.main(1);
    t.play(ME, "t_hitter", vec![]);
    t.main(2);
    for id in theirs {
        t.play(THEM, id, vec![]);
    }
    t.main(3);
    let it = t.on_table(ME, "t_hitter").unwrap();
    let mut attacked = false;
    while t.drv.session.state().phase() != mtg_ir::GamePhase::Main2 {
        let who = t.drv.session.current_actor().unwrap();
        let all = t.drv.session.legal_actions(who);
        let attack =
            |a: &&Action| matches!(a, Action::AssignAttacker { attacker, .. } if *attacker == it);
        let a = match t.drv.decision() {
            DecisionState::DeclareAttackers if !attacked => {
                attacked = true;
                all.iter().find(attack).unwrap().clone()
            }
            DecisionState::DeclareAttackers => Action::ConfirmAttackers,
            DecisionState::DeclareBlockers => Action::ConfirmBlockers,
            DecisionState::Priority => Action::PassPriority,
            _ => all[0].clone(),
        };
        t.drv.step(who, a).unwrap();
    }
    t
}

/// CR 608.2b: the target is still "that player's" when the ability resolves.
#[test]
fn a_target_that_player_controls_stays_legal() {
    let t = hits(
        "Whenever this creature deals combat damage to a player, destroy target artifact that player controls.",
        &["t_mana"],
    );
    assert!(t.on_table(THEM, "t_mana").is_none());
}

/// It was the player who was dealt damage.
#[test]
fn dealing_damage_is_not_being_dealt_damage() {
    let t = hits(
        "Whenever this creature is dealt damage, you gain 50 life.",
        &["t_bear"],
    );
    assert_eq!((life(&t, 0), life(&t, 1)), (20, 17));
}

#[test]
fn that_much_is_the_damage_and_not_the_attackers() {
    let t = hits(
        "Whenever one or more creatures you control deal combat damage to a player, you gain that much life.",
        &["t_bear"],
    );
    assert_eq!(life(&t, 0), 23);
}

/// CR 605.3a: mana abilities can be used to pay for what's asked while something resolves.
#[test]
fn unless_they_pay_can_be_paid_from_lands() {
    let tax = card(
        "t_tax",
        "Test Tax",
        "{0}",
        "Enchantment",
        "Whenever an opponent casts a spell, you may draw a card unless that player pays {1}.",
    );
    for pays in [true, false] {
        let mut t = Table::new(
            &[bear(), mana(), tax.clone()],
            &[&["t_tax"], &["t_mana", "t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_tax", vec![]);
        t.main(2);
        t.play(THEM, "t_mana", vec![]);
        // Without mana there's nothing to ask, so the first one draws.
        while !(matches!(t.drv.decision(), DecisionState::Priority)
            && t.drv.session.state().stack().is_empty())
        {
            let who = t.drv.session.current_actor().unwrap();
            let a = t.drv.session.legal_actions(who)[0].clone();
            t.drv.step(who, a).unwrap();
        }
        let before = t.drv.session.state().players()[0].hand.len();
        t.cast(THEM, "t_bear", vec![]);
        let mut asked = false;
        while !(matches!(t.drv.decision(), DecisionState::Priority)
            && t.drv.session.state().stack().is_empty())
        {
            let who = t.drv.session.current_actor().unwrap();
            let all = t.drv.session.legal_actions(who);
            let wanted = |a: &&Action| match a {
                Action::Answer {
                    answer: ChoiceAnswer::PickMode { index },
                    ..
                } => *index == u16::from(pays),
                Action::Answer {
                    answer: ChoiceAnswer::YesNo { value },
                    ..
                } => *value,
                _ => false,
            };
            asked |= who == THEM && matches!(t.drv.decision(), DecisionState::Prompt { .. });
            let a = all.iter().find(wanted).unwrap_or(&all[0]).clone();
            t.drv.step(who, a).unwrap();
        }
        assert!(asked, "they have an artifact that makes mana");
        let drew = t.drv.session.state().players()[0].hand.len() - before;
        assert_eq!(drew, usize::from(!pays));
    }
}
