//! More of something (mana, tokens, triggers, damage, cards), and what players can't do: spells they
//! can't cast or counter, for as long as a permanent is there, for a turn, or for the next spell.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ObjectId, PlayerId, TargetRef};
use magic_ir::Zone;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn costs(id: &str, cost: &str, type_line: &str, text: &str) -> RawCardInput {
    RawCardInput {
        mana_cost: cost.into(),
        ..free(id, type_line, text)
    }
}

fn can_cast(t: &Table, who: PlayerId, id: &str) -> bool {
    let card = t.in_hand(who, id);
    !t.offered(who, card).is_empty()
}

fn counter() -> RawCardInput {
    free("t_no", "Instant", "Counter target spell.")
}

/// Casts it, and the other player tries to counter it.
fn against_a_counter(t: &mut Table, id: &str) {
    t.cast(ME, id, vec![]);
    let spell = *t.drv.session.state().stack().last().unwrap();
    t.drv.pass_priority();
    t.cast(THEM, "t_no", vec![object(spell)]);
    t.finish();
}

fn black_mana(t: &Table) -> u32 {
    let pool = &t.drv.session.state().player(ME).unwrap().mana_pool;
    pool.iter().sum()
}

#[test]
fn twice_and_three_times_as_much_mana() {
    for (words, n) in [("twice", 10), ("three times", 15)] {
        let text = format!(
            "If you tap a permanent for mana, it produces {words} as much of that mana instead."
        );
        let more = free("t_more", "Enchantment", &text);
        let mut t = Table::new(
            &[bear(), mana(), more],
            &[&["t_more", "t_mana"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_more", vec![]);
        t.mana(ME);
        assert_eq!(black_mana(&t), n);
    }
}

#[test]
fn a_token_besides_and_twice_as_many() {
    let besides = free(
        "t_food",
        "Enchantment",
        "If one or more tokens would be created under your control, those tokens plus an additional \
         Food token are created instead.",
    );
    let twice = free(
        "t_twice",
        "Enchantment",
        "If one or more tokens would be created under your control, twice that many of those tokens \
         are created instead.",
    );
    let make = free(
        "t_make",
        "Sorcery",
        "Create a 1/1 white Soldier creature token.",
    );
    let all = [bear(), besides, twice, make];
    let mut t = Table::new(&all, &[&["t_food", "t_make"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_food", vec![]);
    t.play(ME, "t_make", vec![]);
    assert_eq!(t.tokens(ME), 2);

    let mut t = Table::new(&all, &[&["t_twice", "t_food", "t_make"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_twice", vec![]);
    t.play(ME, "t_food", vec![]);
    t.play(ME, "t_make", vec![]);
    t.finish();
    // Its controller chooses the order (CR 616.1): one twice and the Food, or both twice.
    assert!((3..=4).contains(&t.tokens(ME)), "{}", t.tokens(ME));
}

#[test]
fn another_creature_of_the_type_triggers_again() {
    let again = free(
        "t_again",
        "Creature — Golem",
        "If a triggered ability of another Bear you control triggers, that ability triggers an \
         additional time.",
    );
    let enters = |id, kind| free(id, kind, "When ~ enters, you gain 1 life.");
    let all = [
        bear(),
        again,
        enters("t_one", "Creature — Bear"),
        enters("t_other", "Creature — Elk"),
    ];
    let mut t = Table::new(&all, &[&["t_again", "t_one", "t_other"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_again", vec![]);
    t.play(ME, "t_other", vec![]);
    assert_eq!(t.life(ME), 21);
    t.play(ME, "t_one", vec![]);
    assert_eq!(t.life(ME), 23);
}

#[test]
fn triple_damage() {
    let more = free(
        "t_more",
        "Enchantment",
        "If a source you control would deal damage to a permanent or player, it deals triple that \
         damage instead.",
    );
    let hit = free("t_hit", "Instant", "~ deals 2 damage to any target.");
    let mut t = Table::new(&[bear(), more, hit], &[&["t_more", "t_hit"], &["t_hit"]]);
    t.main(1);
    t.play(ME, "t_more", vec![]);
    t.play(ME, "t_hit", vec![TargetRef::Player { id: THEM }]);
    assert_eq!(t.life(THEM), 14);
    t.drv.pass_priority();
    t.play(THEM, "t_hit", vec![TargetRef::Player { id: ME }]);
    assert_eq!(t.life(ME), 18);
}

/// Not the first one in the draw step.
#[test]
fn two_cards_for_one() {
    let more = free(
        "t_more",
        "Enchantment",
        "If you would draw a card except the first one you draw in each of your draw steps, draw two \
         cards instead.",
    );
    let draw = free("t_draw", "Sorcery", "Draw a card.");
    let mut t = Table::new(&[bear(), more, draw], &[&["t_more", "t_draw"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_more", vec![]);
    let before = t.hand(ME);
    t.play(ME, "t_draw", vec![]);
    assert_eq!(t.hand(ME), before + 1);
    t.main(2);
    let before = t.hand(ME);
    t.main(3);
    assert_eq!(t.hand(ME), before + 1);
}

#[test]
fn not_during_my_turn() {
    let lock = free(
        "t_lock",
        "Enchantment",
        "Your opponents can't cast spells during your turn.",
    );
    let mut t = Table::new(
        &[bear(), lock, kill()],
        &[&["t_lock", "t_bear", "t_kill"], &["t_kill"]],
    );
    t.main(1);
    t.play(ME, "t_lock", vec![]);
    t.play(ME, "t_bear", vec![]);
    assert!(can_cast(&t, ME, "t_kill"));
    t.drv.pass_priority();
    assert!(!can_cast(&t, THEM, "t_kill"));
    t.main(2);
    assert!(can_cast(&t, THEM, "t_kill"));
}

#[test]
fn creature_spells_of_some_kinds() {
    let lock = free(
        "t_lock",
        "Enchantment",
        "Noncreature spells with mana value 2 or greater can't be cast.",
    );
    let small = costs("t_small", "{B}", "Sorcery", "You gain 1 life.");
    let big = costs("t_big", "{1}{B}", "Sorcery", "You gain 1 life.");
    let big_bear = costs("t_elk", "{1}{B}", "Creature — Elk", "");
    let all = [bear(), mana(), lock, small, big, big_bear];
    let mut t = Table::new(
        &all,
        &[
            &["t_lock", "t_mana", "t_small", "t_big", "t_elk"],
            &["t_bear"],
        ],
    );
    t.main(1);
    t.mana(ME);
    assert!(can_cast(&t, ME, "t_big"));
    t.play(ME, "t_lock", vec![]);
    assert!(!can_cast(&t, ME, "t_big"));
    assert!(can_cast(&t, ME, "t_small") && can_cast(&t, ME, "t_elk"));
}

/// "Until your next turn" is about whoever gives the rule.
#[test]
fn until_my_next_turn() {
    let lock = free(
        "t_lock",
        "Sorcery",
        "Until your next turn, your opponents can't cast noncreature spells.",
    );
    let life = free("t_life", "Instant", "You gain 1 life.");
    let mut t = Table::new(
        &[bear(), lock, life],
        &[&["t_lock", "t_life"], &["t_life", "t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_lock", vec![]);
    assert!(can_cast(&t, ME, "t_life"));
    t.main(2);
    assert!(!can_cast(&t, THEM, "t_life"));
    assert!(can_cast(&t, THEM, "t_bear"));
    t.main(3);
    t.drv.pass_priority();
    assert!(can_cast(&t, THEM, "t_life"));
}

#[test]
fn only_mana_abilities() {
    let lock = free(
        "t_lock",
        "Sorcery",
        "Until end of turn, target player can't cast instant or sorcery spells, and that player \
         can't activate abilities that aren't mana abilities.",
    );
    let life = free("t_life", "Artifact", "{0}: You gain 1 life.");
    let mut t = Table::new(
        &[bear(), mana(), lock, life],
        &[&["t_lock", "t_life", "t_mana"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_life", vec![]);
    t.play(ME, "t_mana", vec![]);
    let life = t.on_table(ME, "t_life").unwrap();
    assert!(!t.offered(ME, life).is_empty());
    t.play(ME, "t_lock", vec![TargetRef::Player { id: ME }]);
    assert!(t.offered(ME, life).is_empty());
    let mana = t.on_table(ME, "t_mana").unwrap();
    assert!(!t.offered(ME, mana).is_empty());
}

#[test]
fn only_at_a_sorcerys_time() {
    let lock = free(
        "t_lock",
        "Enchantment",
        "Each opponent can cast spells only any time they could cast a sorcery.",
    );
    let life = free("t_life", "Instant", "You gain 1 life.");
    let mut t = Table::new(&[bear(), lock, life], &[&["t_lock"], &["t_life"]]);
    t.main(1);
    t.play(ME, "t_lock", vec![]);
    t.drv.pass_priority();
    assert!(!can_cast(&t, THEM, "t_life"));
    t.main(2);
    assert!(can_cast(&t, THEM, "t_life"));
}

#[test]
fn some_of_my_spells_cant_be_countered() {
    let safe = free(
        "t_safe",
        "Enchantment",
        "Creature and enchantment spells you control can't be countered.",
    );
    let life = free("t_life", "Sorcery", "You gain 1 life.");
    let all = [bear(), counter(), safe, life];
    for (id, there) in [("t_bear", true), ("t_life", false)] {
        let mut t = Table::new(&all, &[&["t_safe", "t_bear", "t_life"], &["t_no"]]);
        t.main(1);
        t.play(ME, "t_safe", vec![]);
        against_a_counter(&mut t, id);
        let done = t.count(ME, "t_bear") == 1 || t.life(ME) == 21;
        assert_eq!(done, there, "{id}");
    }
}

/// The next one that's of the kind, and no other: not one before it, and not the one after.
#[test]
fn the_next_spell_cant_be_countered() {
    let next = free(
        "t_next",
        "Sorcery",
        "The next creature spell you cast this turn can't be countered.",
    );
    let life = free("t_life", "Sorcery", "You gain 1 life.");
    let all = [bear(), counter(), next, life];
    let hands: [&[&str]; 2] = [
        &["t_next", "t_life", "t_bear", "t_bear"],
        &["t_no", "t_no", "t_no"],
    ];
    let mut t = Table::new(&all, &hands);
    t.main(1);
    t.play(ME, "t_next", vec![]);
    against_a_counter(&mut t, "t_life");
    assert_eq!(t.life(ME), 20);
    against_a_counter(&mut t, "t_bear");
    assert_eq!(t.count(ME, "t_bear"), 1);
    against_a_counter(&mut t, "t_bear");
    assert_eq!(t.count(ME, "t_bear"), 1);
}

#[test]
fn the_next_spell_is_over_with_the_turn() {
    let next = free(
        "t_next",
        "Sorcery",
        "The next spell you cast this turn can't be countered.",
    );
    let all = [bear(), counter(), next];
    let mut t = Table::new(&all, &[&["t_next", "t_bear"], &["t_no"]]);
    t.main(1);
    t.play(ME, "t_next", vec![]);
    t.main(3);
    against_a_counter(&mut t, "t_bear");
    assert_eq!(t.count(ME, "t_bear"), 0);
}

fn tap(t: &mut Table, id: ObjectId) {
    let tap = Action::TapMana {
        object: id,
        ability_index: 0,
        preferred_color: None,
    };
    t.drv.step(ME, tap).unwrap();
}

/// The price is looked at when it resolves, and it's off one spell.
#[test]
fn the_next_spell_costs_less() {
    let next = free(
        "t_next",
        "Sorcery",
        "The next sorcery spell you cast this turn costs {X} less to cast, where X is the number of \
         creatures you control as this ability resolves.",
    );
    let life = costs("t_life", "{6}", "Sorcery", "You gain 1 life.");
    let all = [bear(), mana(), next, life];
    let hand: &[&str] = &["t_next", "t_bear", "t_bear", "t_mana", "t_life", "t_life"];
    let mut t = Table::new(&all, &[hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_mana", vec![]);
    let mana = t.on_table(ME, "t_mana").unwrap();
    tap(&mut t, mana);
    assert!(!can_cast(&t, ME, "t_life"), "six, with five mana");
    t.play(ME, "t_next", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_life", vec![]);
    assert_eq!(t.life(ME), 21);
    assert_eq!(black_mana(&t), 0, "one less, not two");
    assert!(!can_cast(&t, ME, "t_life"));
}

#[test]
fn the_next_spell_has_convoke_or_flash() {
    let convoke = free(
        "t_next",
        "Sorcery",
        "The next spell you cast this turn has convoke.",
    );
    let life = costs("t_life", "{1}", "Sorcery", "You gain 1 life.");
    let hand: &[&str] = &["t_next", "t_bear", "t_life"];
    let mut t = Table::new(&[bear(), convoke, life.clone()], &[hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    assert!(!can_cast(&t, ME, "t_life"));
    t.play(ME, "t_next", vec![]);
    assert!(can_cast(&t, ME, "t_life"));
    let helper = t.on_table(ME, "t_bear").unwrap();
    t.cast_and_pay(ME, "t_life", object(helper));
    assert_eq!(t.life(ME), 21);
    assert!(t.tapped(helper));

    let flash = free(
        "t_next",
        "Instant",
        "The next sorcery spell you cast this turn can be cast as though it had flash.",
    );
    let life = free("t_life", "Sorcery", "You gain 1 life.");
    let hand: &[&str] = &["t_next", "t_life", "t_life"];
    let mut t = Table::new(&[bear(), flash, life], &[hand, &["t_bear"]]);
    t.main(2);
    t.drv.pass_priority();
    assert!(!can_cast(&t, ME, "t_life"));
    t.play(ME, "t_next", vec![]);
    t.drv.pass_priority();
    t.play(ME, "t_life", vec![]);
    assert_eq!(t.life(ME), 21);
    t.drv.pass_priority();
    assert!(!can_cast(&t, ME, "t_life"));
}

#[test]
fn when_i_next_cast_one() {
    let twice = "When you next cast a sorcery spell this turn, copy it twice. You may choose new \
                 targets for the copies.";
    let once = "Copy the next sorcery spell you cast this turn when you cast it. You may choose new \
                targets for the copy.";
    let life = free("t_life", "Sorcery", "You gain 1 life.");
    for (text, gained) in [(twice, 3), (once, 2)] {
        let next = free("t_next", "Instant", text);
        let hand: &[&str] = &["t_next", "t_bear", "t_life", "t_life"];
        let mut t = Table::new(&[bear(), next.clone(), life.clone()], &[hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_next", vec![]);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_life", vec![]);
        t.finish();
        assert_eq!(t.life(ME), 20 + gained);
        t.play(ME, "t_life", vec![]);
        t.finish();
        assert_eq!(t.life(ME), 21 + gained, "only once");

        // And not in a later turn.
        let mut t = Table::new(&[bear(), next, life.clone()], &[hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_next", vec![]);
        t.main(3);
        t.play(ME, "t_life", vec![]);
        assert_eq!(t.life(ME), 21);
    }
}

#[test]
fn no_more_spells_if_i_cast_it() {
    let it = free(
        "t_it",
        "Artifact",
        "{T}: Choose target nonland permanent card in your graveyard. If you haven't cast a spell \
         this turn, you may cast that card. If you do, you can't cast additional spells this turn. \
         Activate only as a sorcery.",
    );
    let hand: &[&str] = &["t_it", "t_bear", "t_bear", "t_kill"];
    let mut t = Table::new(&[bear(), it, kill()], &[hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    t.main(3);
    let it = t.on_table(ME, "t_it").unwrap();
    let dead = t.in_graveyard(ME, "t_bear").unwrap();
    assert!(can_cast(&t, ME, "t_bear"));
    t.activate(ME, it, &[object(dead)]);
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 1);
    assert!(!can_cast(&t, ME, "t_bear"));
}

#[test]
fn cards_stay_in_graveyards() {
    let cage = free(
        "t_cage",
        "Artifact",
        "Creature cards in graveyards can't enter the battlefield.\nPlayers can't cast spells from \
         graveyards.",
    );
    let back = free(
        "t_back",
        "Sorcery",
        "Return target creature card from your graveyard to the battlefield.",
    );
    let again = free("t_again", "Sorcery", "You gain 1 life.\nFlashback {0}");
    let hand: &[&str] = &["t_cage", "t_bear", "t_kill", "t_back", "t_again"];
    let mut t = Table::new(&[bear(), kill(), cage, back, again], &[hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    t.play(ME, "t_again", vec![]);
    let again = t.in_graveyard(ME, "t_again").unwrap();
    let from_there = |a: &Action| {
        matches!(
            a,
            Action::BeginCast {
                from_zone: Zone::Graveyard,
                ..
            }
        )
    };
    assert!(t.offered(ME, again).iter().any(from_there));
    t.play(ME, "t_cage", vec![]);
    assert!(t.offered(ME, again).is_empty());
    let dead = t.in_graveyard(ME, "t_bear").unwrap();
    t.play(ME, "t_back", vec![object(dead)]);
    assert_eq!(t.count(ME, "t_bear"), 0);
}

/// "Its controller" is whoever casts the spell, not whose permanent says so.
#[test]
fn more_except_in_your_own_turn() {
    let text = "Each spell costs {3} more to cast except during its controller's turn.";
    let grid = card("t_grid", "Test Grid", "{0}", "Artifact", text);
    let fast = card("t_fast", "Test Fast", "{0}", "Instant", "You gain 1 life.");
    let mut t = Table::new(&[grid, fast], &[&["t_grid", "t_fast"], &["t_fast"]]);
    t.main(1);
    t.play(ME, "t_grid", vec![]);
    let (mine, theirs) = (t.in_hand(ME, "t_fast"), t.in_hand(THEM, "t_fast"));
    assert!(!t.offered(ME, mine).is_empty());
    t.drv.pass_priority();
    assert!(t.offered(THEM, theirs).is_empty());
    t.main(2);
    assert!(!t.offered(THEM, theirs).is_empty());
    t.drv.pass_priority();
    assert!(t.offered(ME, mine).is_empty());
}
