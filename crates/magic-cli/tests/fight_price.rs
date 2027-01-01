//! What attacking and blocking cost, and who can't be attacked at all.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, AttackTarget, ObjectId};
use table::*;

fn rule(text: &str) -> RawCardInput {
    card("t_rule", "Test Rule", "{0}", "Enchantment", text)
}

/// They have the rule, and I have two bears and mana from so many of these.
fn ready(rule: RawCardInput, mana: usize) -> (Table, Vec<ObjectId>) {
    let one = card("t_one", "Test One", "{0}", "Artifact", "{T}: Add {C}.");
    let mut mine = vec!["t_bear", "t_bear"];
    mine.extend(std::iter::repeat_n("t_one", mana));
    let kind = rule.oracle_id.clone();
    let mut t = Table::new(&[rule, bear(), one], &[&mine, &[&kind, "t_bear"]]);
    t.main(1);
    for id in mine {
        t.play(ME, id, vec![]);
    }
    t.main(2);
    t.play(THEM, &kind, vec![]);
    t.main(3);
    let bears = t.all(ME, "t_bear");
    (t, bears)
}

/// How many of them can attack together.
fn can_attack(t: &mut Table, with: &[ObjectId]) -> usize {
    t.drv
        .advance_to(3, magic_ir::GamePhase::DeclareAttackers, 64);
    let mut n = 0;
    for &attacker in with {
        let target = AttackTarget::Player { id: THEM };
        let attack = Action::AssignAttacker { attacker, target };
        if !t.drv.session.legal_actions(ME).contains(&attack) {
            break;
        }
        t.drv.step(ME, attack).unwrap();
        if !t
            .drv
            .session
            .legal_actions(ME)
            .contains(&Action::ConfirmAttackers)
        {
            break;
        }
        n += 1;
    }
    n
}

#[test]
fn as_much_as_it_counts() {
    let text = "Creatures can't attack you or planeswalkers you control unless their controller \
                pays {X} for each of those creatures, where X is the number of enchantments you \
                control.";
    for (mana, attackers) in [(0, 0), (1, 1), (2, 2)] {
        let (mut t, bears) = ready(rule(text), mana);
        assert_eq!(can_attack(&mut t, &bears), attackers, "{mana}");
    }
}

#[test]
fn its_paid_as_the_attack_begins() {
    let text =
        "Creatures can't attack you unless their controller pays {1} for each of those creatures.";
    let (mut t, bears) = ready(rule(text), 3);
    t.attack(&bears);
    let tapped = t.all(ME, "t_one").into_iter().filter(|id| t.tapped(*id));
    assert_eq!(tapped.count(), 2);
}

/// CR 119.4: life that isn't there can't be paid.
#[test]
fn life_is_paid_too() {
    let text = "Creatures can't attack you unless their controller pays 2 life for each of those creatures.";
    let (mut t, bears) = ready(rule(text), 0);
    t.attack(&bears);
    assert_eq!(t.life(ME), 16);
}

/// For as many as are on that one: the other attacks for nothing.
#[test]
fn for_each_counter_on_it() {
    let text = "Each creature with one or more counters on it can't attack you or planeswalkers \
                you control unless its controller pays {X}, where X is the number of counters on \
                that creature.";
    let one = card("t_one", "Test One", "{0}", "Artifact", "{T}: Add {C}.");
    let two = "Put two +1/+1 counters on target creature.";
    let two = card("t_two", "Test Two", "{0}", "Sorcery", two);
    let mine = ["t_bear", "t_bear", "t_two", "t_one"];
    let mut t = Table::new(&[rule(text), bear(), one, two], &[&mine, &["t_rule"]]);
    t.main(1);
    for id in ["t_bear", "t_bear", "t_one"] {
        t.play(ME, id, vec![]);
    }
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_two", vec![object(bears[1])]);
    t.main(2);
    t.play(THEM, "t_rule", vec![]);
    t.main(3);
    assert_eq!(can_attack(&mut t, &bears), 1);
}

/// "You" is whoever cast it, and it's over by their next turn.
#[test]
fn for_a_while() {
    let text = "Until your next turn, creatures can't attack you unless their controller pays {2} \
                for each of those creatures.";
    let spell = card("t_rule", "Test Rule", "{0}", "Sorcery", text);
    let (mut t, bears) = ready(spell, 3);
    assert_eq!(can_attack(&mut t, &bears), 1);
}

#[test]
fn not_at_all() {
    let text = "Creatures with power 2 or less can't attack you.";
    let (mut t, bears) = ready(rule(text), 3);
    assert_eq!(can_attack(&mut t, &bears), 0);
}

/// "Enchanted creature … and can't attack you": whoever put it there.
#[test]
fn a_vow() {
    let vow = card(
        "t_vow",
        "Test Vow",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature gets +2/+2, has vigilance, and can't attack you or planeswalkers you control.",
    );
    let mut t = Table::new(&[vow, bear()], &[&["t_bear", "t_bear"], &["t_vow"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    let bears = t.all(ME, "t_bear");
    t.play(THEM, "t_vow", vec![object(bears[0])]);
    t.main(3);
    assert_eq!(t.size(bears[0]), (4, 4));
    assert_eq!(can_attack(&mut t, &bears[..1]), 0);
    assert_eq!(can_attack(&mut t, &bears[1..]), 1);
}

/// Whoever's creature it is: the Aura has to be mine.
#[test]
fn enchanted_by_an_aura_of_mine() {
    let text = "Each creature that's enchanted by an Aura you control can't attack you or planeswalkers you control.";
    let aura = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature",
    );
    let mut t = Table::new(
        &[rule(text), aura, bear()],
        &[&["t_bear", "t_bear", "t_aura"], &["t_rule", "t_aura"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_aura", vec![object(bears[0])]);
    t.main(2);
    t.play(THEM, "t_rule", vec![]);
    t.play(THEM, "t_aura", vec![object(bears[1])]);
    t.main(3);
    assert_eq!(can_attack(&mut t, &bears[1..]), 0);
    assert_eq!(can_attack(&mut t, &bears[..1]), 1);
}

/// CR 506.4c: it goes on attacking nobody, and whose planeswalker it was can still block it.
#[test]
fn the_planeswalker_is_gone() {
    let mut walker = card(
        "t_walker",
        "Test Walker",
        "{0}",
        "Planeswalker — Test",
        "+1: Scry 1.",
    );
    walker.loyalty = Some("3".into());
    let gone = card(
        "t_gone",
        "Test Gone",
        "{0}",
        "Instant",
        "Exile target planeswalker.",
    );
    let hands: [&[&str]; 2] = [&["t_bear", "t_gone"], &["t_walker", "t_bear"]];
    let mut t = Table::new(&[walker, gone, bear()], &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_walker", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    let walker = t.on_table(THEM, "t_walker").unwrap();
    t.drv
        .advance_to(3, magic_ir::GamePhase::DeclareAttackers, 64);
    let target = AttackTarget::Planeswalker { id: walker };
    t.drv
        .step(
            ME,
            Action::AssignAttacker {
                attacker: mine,
                target,
            },
        )
        .unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    t.play(ME, "t_gone", vec![object(walker)]);
    assert_eq!(t.on_table(THEM, "t_walker"), None);
    t.block(&[(theirs, mine)]);
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (0, 0));
}

/// Also when it's gone: what was on it then counts.
#[test]
fn what_an_aura_of_mine_is_on_does_something() {
    let text = "Whenever a creature that's enchanted by an Aura you control dies, you gain 2 life.\n\
                Whenever one or more creatures that are enchanted by an Aura you control attack, you \
                gain 1 life.";
    let aura = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature",
    );
    let hands: [&[&str]; 2] = [
        &["t_rule", "t_bear", "t_bear", "t_aura", "t_kill", "t_kill"],
        &["t_bear"],
    ];
    let mut t = Table::new(&[rule(text), aura, bear(), kill()], &hands);
    t.main(1);
    t.play(ME, "t_rule", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_aura", vec![object(bears[0])]);
    t.main(3);
    t.attack(&bears);
    t.settle();
    assert_eq!(t.life(ME), 21);
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    t.play(ME, "t_kill", vec![object(bears[1])]);
    assert_eq!(t.life(ME), 21);
    t.play(ME, "t_kill", vec![object(bears[0])]);
    assert_eq!(t.life(ME), 23);
}

/// The price is on an ability that the creature was given: whoever controls the creature pays.
#[test]
fn a_given_ability_with_a_price() {
    let give = "{0}: Until end of turn, target creature gains \"This creature can't attack or block \
                unless its controller pays {1} for each Bear on the battlefield.\"";
    let mut t = Table::new(
        &[rule(give), bear(), mana()],
        &[&["t_bear", "t_rule", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_rule", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bears = t.all(ME, "t_bear");
    t.main(3);
    let rule = t.on_table(ME, "t_rule").unwrap();
    t.activate(ME, rule, &[object(bears[0])]);
    t.settle();
    t.drv
        .advance_to(3, magic_ir::GamePhase::DeclareAttackers, 64);
    let costs = magic_engine::attack_costs(t.drv.session.state());
    let costs: Vec<_> = costs.iter().map(|c| (c.0, c.2.mana.mana_value())).collect();
    assert_eq!(costs, vec![(bears[0], 2)]);
}

/// Only the one it's on.
#[test]
fn abilities_of_the_enchanted_creature_cost_more() {
    let aura = card(
        "t_rays",
        "Test Rays",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nActivated abilities of enchanted creature cost {3} more to activate.",
    );
    let other = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature",
    );
    let able = creature("t_able", "Test Able", "2", "{0}: You gain 1 life.");
    let hands: [&[&str]; 2] = [&["t_able", "t_able", "t_rays", "t_aura"], &["t_able"]];
    let mut t = Table::new(&[aura, other, able], &hands);
    t.main(1);
    t.play(ME, "t_able", vec![]);
    t.play(ME, "t_able", vec![]);
    let able = t.all(ME, "t_able");
    t.play(ME, "t_rays", vec![object(able[0])]);
    t.play(ME, "t_aura", vec![object(able[1])]);
    assert_eq!(t.offered(ME, able[0]).len(), 0);
    assert_eq!(t.offered(ME, able[1]).len(), 1);
}
