//! Damage that's prevented (CR 615), and what follows it.

#[path = "table/mod.rs"]
mod table;

use magic_engine::{Action, ChoiceAnswer, DecisionState, TargetRef};
use table::*;

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Instant", text)
}

/// Red, and it costs nothing.
fn burn() -> magic_compiler::RawCardInput {
    let text = "This spell deals 3 damage to any target.";
    let mut c = card("t_burn", "Test Burn", "{0}", "Instant", text);
    c.color_indicator = Some(vec!["R".into()]);
    c
}

fn player(id: magic_engine::id::PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

/// Whoever's turn it is, this player casts it.
fn cast(t: &mut Table, who: magic_engine::id::PlayerId, id: &str, at: Vec<TargetRef>) {
    if t.drv.session.current_actor() != Some(who) {
        t.drv.pass_priority();
    }
    t.cast(who, id, at);
}

fn play(t: &mut Table, who: magic_engine::id::PlayerId, id: &str, at: Vec<TargetRef>) {
    cast(t, who, id, at);
    t.settle();
}

/// Three of mine attack them after they cast this.
fn attacked(text: &str) -> Table {
    let hands: [&[&str]; 2] = [&["t_bear", "t_bear", "t_bear"], &["t_spell", "t_bear"]];
    let mut t = Table::new(&[spell(text), bear()], &hands);
    t.main(1);
    for _ in 0..3 {
        play(&mut t, ME, "t_bear", vec![]);
    }
    t.main(3);
    play(&mut t, THEM, "t_spell", vec![]);
    let all = t.all(ME, "t_bear");
    t.attack(&all);
    t
}

#[test]
fn a_token_for_each_damage_prevented() {
    let mut t = attacked(
        "Prevent all combat damage that would be dealt to you this turn. For each 1 damage \
         prevented this way, create a 2/1 white and black Inkling creature token with flying.",
    );
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!((t.life(THEM), t.tokens(THEM)), (20, 6));
}

/// Once for all of it when it's an ability, and everybody can answer that.
#[test]
fn what_follows_as_an_ability_of_its_own() {
    let mut t = attacked(
        "Prevent all combat damage that would be dealt to you this turn. When damage is prevented \
         this way, you gain that much life and draw a card.",
    );
    let hand = t.hand(THEM);
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!((t.life(THEM), t.hand(THEM)), (26, hand + 1));
}

#[test]
fn the_source_gets_it_back() {
    let text = "Prevent all combat damage that would be dealt to you this turn. If damage from a \
                creature source is prevented this way, this spell deals that much damage to that \
                creature. If damage from a noncreature source is prevented this way, this spell \
                deals that much damage to the source's controller.";
    let mut t = attacked(text);
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!((t.life(ME), t.life(THEM)), (20, 20));
    assert_eq!(t.count(ME, "t_bear"), 0);
}

/// "Another creature you control": the counters are on what would have been hit.
#[test]
fn counters_on_what_would_have_been_hit() {
    let text = "If damage would be dealt to another creature you control, prevent that damage. Put \
                a +1/+1 counter on that creature for each 1 damage prevented this way.";
    let guard = creature("t_guard", "Test Guard", "4", text);
    let mut t = Table::new(
        &[guard, bear(), burn()],
        &[&["t_guard", "t_bear"], &["t_burn", "t_burn"]],
    );
    t.main(1);
    play(&mut t, ME, "t_guard", vec![]);
    play(&mut t, ME, "t_bear", vec![]);
    let (guard, bear) = (
        t.on_table(ME, "t_guard").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    play(&mut t, THEM, "t_burn", vec![object(bear)]);
    assert_eq!((t.size(bear), t.size(guard)), ((5, 5), (4, 4)));
    play(&mut t, THEM, "t_burn", vec![object(guard)]);
    assert_eq!((t.size(bear), t.size(guard)), ((5, 5), (4, 4)));
}

/// The one I choose, and only the next time.
#[test]
fn a_source_of_my_choice() {
    let text = "The next time a red source of your choice would deal damage to you this turn, \
                prevent that damage. If damage is prevented this way, this spell deals that much \
                damage to that source's controller.";
    let mut t = Table::new(
        &[spell(text), burn(), bear()],
        &[&["t_spell", "t_bear"], &["t_burn", "t_burn"]],
    );
    t.main(2);
    cast(&mut t, THEM, "t_burn", vec![player(ME)]);
    cast(&mut t, ME, "t_spell", vec![]);
    t.settle();
    assert_eq!((t.life(ME), t.life(THEM)), (20, 17));
}

#[test]
fn the_next_few() {
    let text = "Prevent the next 4 damage that would be dealt to any target this turn. You gain life \
                equal to the damage prevented this way.";
    let mut t = Table::new(
        &[spell(text), burn()],
        &[&["t_spell"], &["t_burn", "t_burn"]],
    );
    t.main(2);
    play(&mut t, ME, "t_spell", vec![player(ME)]);
    play(&mut t, THEM, "t_burn", vec![player(ME)]);
    assert_eq!(t.life(ME), 23);
    play(&mut t, THEM, "t_burn", vec![player(ME)]);
    assert_eq!(t.life(ME), 23 - 2 + 1);
}

#[test]
fn how_long_it_lasts() {
    for (text, long) in [
        (
            "Prevent all damage that would be dealt to you this turn.",
            false,
        ),
        (
            "Prevent all damage that would be dealt to you until your next turn.",
            true,
        ),
    ] {
        let hands: [&[&str]; 2] = [&["t_spell"], &["t_burn", "t_burn"]];
        let mut t = Table::new(&[spell(text), burn()], &hands);
        t.main(1);
        play(&mut t, ME, "t_spell", vec![]);
        t.main(2);
        play(&mut t, THEM, "t_burn", vec![player(ME)]);
        assert_eq!(t.life(ME), if long { 20 } else { 17 }, "{text}");
        t.main(3);
        play(&mut t, THEM, "t_burn", vec![player(ME)]);
        assert_eq!(t.life(ME), if long { 17 } else { 14 }, "{text}");
    }
}

#[test]
fn whose_damage_and_how_much_of_it() {
    for (text, left) in [
        (
            "If a source would deal damage to you, prevent 1 of that damage.",
            18,
        ),
        (
            "If a source would deal damage to you, prevent all but 1 of that damage.",
            19,
        ),
        (
            "If a source would deal damage to you, prevent half that damage, rounded up.",
            19,
        ),
        (
            "If a spell would deal damage to you, prevent that damage.",
            20,
        ),
        (
            "If a creature would deal damage to you, prevent that damage.",
            17,
        ),
        (
            "If noncombat damage would be dealt to you, prevent that damage.",
            20,
        ),
        (
            "If a source would deal 2 or less damage to you, prevent that damage.",
            17,
        ),
        (
            "If a source would deal damage to you and/or one or more creatures you control, prevent 1 \
             of that damage.",
            18,
        ),
        (
            "If a source would deal 3 or more damage to you, prevent that damage.",
            20,
        ),
        ("Prevent all combat damage that would be dealt to you.", 17),
        (
            "Prevent all damage that would be dealt to you during your turn.",
            17,
        ),
        (
            "Prevent all damage that would be dealt to you by sources you don't control.",
            20,
        ),
        (
            "Prevent all damage that would be dealt to you and creatures you control.",
            20,
        ),
        (
            "Prevent all damage that would be dealt to creatures you control.",
            17,
        ),
    ] {
        let shield = card("t_shield", "Test Shield", "{0}", "Enchantment", text);
        let hands: [&[&str]; 2] = [&["t_shield"], &["t_burn"]];
        let mut t = Table::new(&[shield, burn()], &hands);
        t.main(1);
        play(&mut t, ME, "t_shield", vec![]);
        t.main(2);
        play(&mut t, THEM, "t_burn", vec![player(ME)]);
        assert_eq!(t.life(ME), left, "{text}");
    }
}

#[test]
fn what_cant_be_prevented() {
    let shield = "Prevent all damage that would be dealt to you.";
    let shield = card("t_shield", "Test Shield", "{0}", "Enchantment", shield);
    let text = "This spell deals 3 damage to any target. The damage can't be prevented.";
    let sure = card("t_sure", "Test Sure", "{0}", "Instant", text);
    let mut t = Table::new(
        &[shield, sure, burn()],
        &[&["t_shield"], &["t_sure", "t_burn"]],
    );
    t.main(1);
    play(&mut t, ME, "t_shield", vec![]);
    t.main(2);
    play(&mut t, THEM, "t_burn", vec![player(ME)]);
    assert_eq!(t.life(ME), 20);
    play(&mut t, THEM, "t_sure", vec![player(ME)]);
    assert_eq!(t.life(ME), 17);
}

/// With a target of its own, chosen after the damage was prevented.
#[test]
fn what_follows_has_a_target() {
    let text = "If damage would be dealt to this creature, prevent that damage. When damage is \
                prevented this way, this creature deals that much damage to any other target.";
    let back = creature("t_back", "Test Back", "3", text);
    let mut t = Table::new(&[back, burn()], &[&["t_back"], &["t_burn"]]);
    t.main(1);
    play(&mut t, ME, "t_back", vec![]);
    t.main(2);
    let back = t.on_table(ME, "t_back").unwrap();
    cast(&mut t, THEM, "t_burn", vec![object(back)]);
    t.settle();
    let target = player(THEM);
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.settle();
    assert_eq!(t.life(THEM), 17);
    assert_eq!(t.size(back), (3, 3));
}

#[test]
fn nobody_gains_life_this_turn() {
    let stop = card(
        "t_stop",
        "Test Stop",
        "{0}",
        "Instant",
        "Players can't gain life this turn.",
    );
    let life = card("t_life", "Test Life", "{0}", "Sorcery", "You gain 3 life.");
    let mut t = Table::new(
        &[stop, life],
        &[&["t_stop", "t_life", "t_life"], &["t_life"]],
    );
    t.main(1);
    play(&mut t, ME, "t_stop", vec![]);
    play(&mut t, ME, "t_life", vec![]);
    assert_eq!(t.life(ME), 20);
    t.main(3);
    play(&mut t, ME, "t_life", vec![]);
    assert_eq!(t.life(ME), 23);
}

/// "That creature" is still the one that was targeted, when it's damaged later.
#[test]
fn what_follows_is_about_the_target() {
    let text = "Prevent the next 2 damage that would be dealt to target creature this turn. For each \
                1 damage prevented this way, put a +1/+1 counter on that creature.";
    let big = creature("t_big", "Test Big", "4", "");
    let cards = [spell(text), burn(), big];
    let mut t = Table::new(&cards, &[&["t_big", "t_spell"], &["t_burn"]]);
    t.main(1);
    play(&mut t, ME, "t_big", vec![]);
    let big = t.on_table(ME, "t_big").unwrap();
    play(&mut t, ME, "t_spell", vec![object(big)]);
    play(&mut t, THEM, "t_burn", vec![object(big)]);
    assert_eq!(t.size(big), (6, 6));
    let marked = t.drv.session.state().object(big).unwrap().damage_marked;
    assert_eq!(marked, 1);
}

#[test]
fn only_what_blocks_it() {
    let text =
        "Prevent all combat damage that would be dealt to this creature by creatures blocking it.";
    let mut t = Table::new(
        &[creature("t_safe", "Test Safe", "2", text), bear()],
        &[&["t_safe"], &["t_bear"]],
    );
    t.main(1);
    play(&mut t, ME, "t_safe", vec![]);
    t.main(2);
    play(&mut t, THEM, "t_bear", vec![]);
    t.main(3);
    let (safe, bear) = (
        t.on_table(ME, "t_safe").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.attack(&[safe]);
    t.block(&[(bear, safe)]);
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!((t.count(ME, "t_safe"), t.count(THEM, "t_bear")), (1, 0));
}

/// "It" is what would have been dealt damage, not what would have dealt it.
#[test]
fn it_grows_by_what_it_was_spared() {
    let text = "If damage would be dealt to this creature, prevent that damage and put that many \
                +1/+1 counters on it.";
    let safe = creature("t_safe", "Test Safe", "1", text);
    let mut t = Table::new(&[safe, burn()], &[&["t_safe"], &["t_burn"]]);
    t.main(1);
    play(&mut t, ME, "t_safe", vec![]);
    let safe = t.on_table(ME, "t_safe").unwrap();
    play(&mut t, THEM, "t_burn", vec![object(safe)]);
    assert_eq!(t.size(safe), (4, 4));
}

/// What's dealt at once is prevented at once, for one counter.
#[test]
fn one_counter_for_damage_from_two() {
    let text = "This creature enters with a +1/+1 counter on it.\nIf damage would be dealt to this \
                creature while it has a +1/+1 counter on it, prevent that damage and remove a +1/+1 \
                counter from it.";
    let cards = [creature("t_safe", "Test Safe", "2", text), bear()];
    let mut t = Table::new(&cards, &[&["t_safe"], &["t_bear", "t_bear"]]);
    t.main(1);
    play(&mut t, ME, "t_safe", vec![]);
    t.main(2);
    play(&mut t, THEM, "t_bear", vec![]);
    play(&mut t, THEM, "t_bear", vec![]);
    t.main(3);
    let safe = t.on_table(ME, "t_safe").unwrap();
    let bears = t.all(THEM, "t_bear");
    t.attack(&[safe]);
    t.block(&[(bears[0], safe), (bears[1], safe)]);
    while matches!(t.drv.decision(), DecisionState::Priority) {
        t.drv.pass_priority();
    }
    t.say(ChoiceAnswer::PickNumber { value: 2 });
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!(t.size(safe), (2, 2));
}
