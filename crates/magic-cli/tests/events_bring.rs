//! What a trigger knows of its event: which thing it was, whose, how much or how many, and X.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, AttackTarget, ChoiceAnswer, DecisionState};
use magic_ir::GamePhase;
use table::*;

fn enchantment(text: &str) -> RawCardInput {
    card("t_it", "Test It", "{0}", "Enchantment", text)
}

fn life(t: &Table, seat: usize) -> i32 {
    t.drv.session.state().players()[seat].life
}

/// Goes on until nothing is left to do: yes, and otherwise what's offered first.
fn finish(t: &mut Table) {
    for _ in 0..80 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let yes = |a: &&Action| {
            matches!(
                a,
                Action::Answer {
                    answer: ChoiceAnswer::YesNo { value: true },
                    ..
                }
            )
        };
        let a = if quiet {
            Action::PassPriority
        } else {
            legal.iter().find(yes).unwrap_or(&legal[0]).clone()
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends: {:?}", t.drv.decision());
}

/// Three bears and the enchantment, in turn 3. Then they all attack.
fn three_attack(text: &str) -> Table {
    let hand = ["t_bear", "t_bear", "t_bear", "t_it"];
    let mut t = Table::new(&[bear(), enchantment(text)], &[&hand, &["t_bear"]]);
    t.main(1);
    for id in hand {
        t.play(ME, id, vec![]);
    }
    t.drv.advance_to(3, GamePhase::DeclareAttackers, 64);
    let target = AttackTarget::Player { id: THEM };
    for attacker in t.all(ME, "t_bear") {
        t.drv
            .step(ME, Action::AssignAttacker { attacker, target })
            .unwrap();
    }
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    finish(&mut t);
    t
}

/// CR 508.3a, 603.2c: they attack together, and it's about each of them.
#[test]
fn each_attacker_counts() {
    let t = three_attack("Whenever a creature you control attacks, you gain 1 life.");
    assert_eq!(life(&t, 0), 23);
    let t =
        three_attack("Whenever a creature you control attacks, it gets +1/+0 until end of turn.");
    for bear in t.all(ME, "t_bear") {
        assert_eq!(t.size(bear), (3, 2));
    }
    // CR 508.3d
    let t = three_attack("Whenever you attack, you gain 1 life.");
    assert_eq!(life(&t, 0), 21);
}

/// "One or more" is once, and knows how many.
#[test]
fn one_or_more_are_counted() {
    for (text, gained) in [
        (
            "Whenever one or more creatures you control attack, you gain that much life.",
            3,
        ),
        (
            "Whenever you attack with one or more creatures, draw that many cards, then you gain 2 life.",
            2,
        ),
        (
            "Whenever you attack with two or more Bears, you gain 1 life.",
            1,
        ),
        (
            "Whenever you attack with two or more Walls, you gain 1 life.",
            0,
        ),
    ] {
        let t = three_attack(text);
        assert_eq!(life(&t, 0), 20 + gained, "{text}");
    }
}

/// Casts a sorcery with this text in turn 1, with the enchantment there.
fn after(text: &str, spell: &str) -> Table {
    let spell = card("t_spell", "Test Spell", "{0}", "Sorcery", spell);
    let hand = ["t_it", "t_spell", "t_bear", "t_bear"];
    let cards = [bear(), enchantment(text), spell];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_spell", vec![]);
    finish(&mut t);
    t
}

#[test]
fn what_happens_together_is_counted_together() {
    let gain = "you gain that much life.";
    let t = after(
        &format!("Whenever one or more tokens you control enter, {gain}"),
        "Create three 1/1 white Spirit creature tokens.",
    );
    assert_eq!(life(&t, 0), 23);
    let t = after(
        &format!("Whenever you discard one or more cards, {gain}"),
        "Discard two cards.",
    );
    assert_eq!(life(&t, 0), 22);
    let t = after(
        "Whenever a creature you control enters, you gain 1 life.",
        "Create three 1/1 white Spirit creature tokens.",
    );
    assert_eq!(life(&t, 0), 23);
}

/// They attack with a bear, and two bears block it.
fn two_block(text: &str, attacker: &str) -> Table {
    let it = creature("t_it", "Test It", "2", attacker);
    let cards = [
        bear(),
        it,
        card("t_rule", "Test Rule", "{0}", "Enchantment", text),
    ];
    let theirs = ["t_it", "t_rule"];
    let mut t = Table::new(&cards, &[&["t_bear", "t_bear"], &theirs]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    for id in theirs {
        t.play(THEM, id, vec![]);
    }
    t.drv.advance_to(4, GamePhase::DeclareAttackers, 64);
    let attacker = t.on_table(THEM, "t_it").unwrap();
    let target = AttackTarget::Player { id: ME };
    for a in [
        Action::AssignAttacker { attacker, target },
        Action::ConfirmAttackers,
    ] {
        t.drv.step(THEM, a).unwrap();
    }
    t.drv.advance_to(4, GamePhase::DeclareBlockers, 64);
    for blocker in t.all(ME, "t_bear") {
        t.drv
            .step(ME, Action::AssignBlocker { blocker, attacker })
            .unwrap();
    }
    t.drv.step(ME, Action::ConfirmBlockers).unwrap();
    finish(&mut t);
    t
}

/// CR 509.3a, c and d.
#[test]
fn blocks_are_counted_as_the_rules_say() {
    let nothing = "Creatures you control have reach.";
    for (rule, its_own, gained) in [
        (
            nothing,
            "Whenever Test It becomes blocked, you gain 1 life.",
            1,
        ),
        (
            nothing,
            "Whenever Test It becomes blocked by a creature, you gain 1 life.",
            2,
        ),
        ("Whenever a creature blocks, you gain 1 life.", "", 2),
    ] {
        let t = two_block(rule, its_own);
        assert_eq!(life(&t, 1), 20 + gained, "{rule} {its_own}");
    }
}

/// Uses or casts it with X = 3.
fn with_three(t: &mut Table, begin: impl Fn(&Action) -> bool) {
    let legal = t.drv.session.legal_actions(ME);
    let first = legal.into_iter().find(begin).expect("it can be done");
    t.drv.step(ME, first).unwrap();
    for _ in 0..60 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let three = |a: &&Action| {
            let said = format!("{a:?}");
            said.contains("x_value: 3")
                || said.contains("PickNumber { value: 3 }")
                || said.contains("SetX { value: 3 }")
        };
        let a = if quiet {
            Action::PassPriority
        } else {
            legal.iter().find(three).unwrap_or(&legal[0]).clone()
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends");
}

/// CR 107.3e, 701.37c.
#[test]
fn x_is_what_was_paid_for_what_happened() {
    let hand = ["t_mana", "t_it", "t_spell"];
    let play = |it: RawCardInput, spell: RawCardInput, uses: &str| {
        let mut t = Table::new(&[bear(), mana(), it, spell], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.mana(ME);
        let object = match uses {
            "t_it" => t.on_table(ME, "t_it").unwrap(),
            other => t.in_hand(ME, other),
        };
        with_three(&mut t, |a| match a {
            Action::BeginCast { object: o, .. } | Action::BeginActivate { object: o, .. } => {
                *o == object
            }
            _ => false,
        });
        t
    };
    let blast = card("t_spell", "Test Spell", "{X}", "Sorcery", "Draw a card.");
    let it = enchantment("Whenever you cast a spell with {X} in its mana cost, you gain X life.");
    assert_eq!(life(&play(it, blast.clone(), "t_spell"), 0), 23);
    let its_own = card(
        "t_spell",
        "Test Spell",
        "{X}",
        "Creature — Bear",
        "When you cast this spell, you gain X life.",
    );
    let its_own = RawCardInput {
        power: Some("1".into()),
        toughness: Some("1".into()),
        ..its_own
    };
    assert_eq!(life(&play(bear_named_it(), its_own, "t_spell"), 0), 23);
    let cycled = card(
        "t_spell",
        "Test Spell",
        "{9}",
        "Enchantment",
        "Cycling {X}{B}\nWhen you cycle this card, you gain X life.",
    );
    assert_eq!(life(&play(bear_named_it(), cycled, "t_spell"), 0), 23);
    let monster = creature(
        "t_it",
        "Test It",
        "2",
        "{X}{B}: Monstrosity X.\nWhen Test It becomes monstrous, you gain X life.",
    );
    assert_eq!(life(&play(monster, blast, "t_it"), 0), 23);
}

fn bear_named_it() -> RawCardInput {
    creature("t_it", "Test It", "2", "")
}

/// CR 603.6a: a token enters like anything else, and has abilities of its own.
#[test]
fn tokens_enter() {
    let three = "Create three 1/1 white Spirit creature tokens.";
    for (text, gained) in [
        (
            "Whenever a creature you control enters, you gain 1 life.",
            3,
        ),
        (
            "Whenever one or more creatures you control enter, you gain 1 life.",
            1,
        ),
        ("Whenever another creature enters, you gain 1 life.", 3),
        (
            "Whenever a creature you control enters, if you cast it, you gain 1 life.",
            0,
        ),
        (
            "Whenever a creature you control enters, if it wasn't cast, you gain 1 life.",
            3,
        ),
        ("Whenever a Bear you control enters, you gain 1 life.", 0),
        (
            "Whenever a creature an opponent controls enters, you gain 1 life.",
            0,
        ),
    ] {
        assert_eq!(life(&after(text, three), 0), 20 + gained, "{text}");
    }
    let mut t = {
        let cleric = creature(
            "t_it",
            "Test It",
            "2",
            "When Test It enters, you gain 1 life.",
        );
        let copy = "Create a token that's a copy of target creature you control.";
        let copy = card("t_spell", "Test Spell", "{0}", "Sorcery", copy);
        Table::new(
            &[bear(), cleric, copy],
            &[&["t_it", "t_spell"], &["t_bear"]],
        )
    };
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_spell", vec![object(it)]);
    finish(&mut t);
    assert_eq!(life(&t, 0), 22);
}
