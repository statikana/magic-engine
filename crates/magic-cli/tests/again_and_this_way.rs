//! Doing the same again ("repeat this process"), what an ability remembers of the times before (how
//! often it resolved, which modes were chosen), and "if ... this way".

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ChoiceAnswer, ObjectId, TargetRef};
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

fn spell(text: &str) -> RawCardInput {
    free("t_spell", "Sorcery", text)
}

fn face(who: magic_engine::PlayerId) -> TargetRef {
    TargetRef::Player { id: who }
}

/// How many of these are in the library.
fn library(t: &Table, who: magic_engine::PlayerId) -> usize {
    let state = t.drv.session.state();
    state.player(who).unwrap().library.len()
}

fn uses(t: &mut Table, id: &str, at: &[TargetRef]) {
    let it: ObjectId = t.on_table(ME, id).unwrap();
    t.activate(ME, it, at);
    t.finish();
}

#[test]
fn again_so_many_times() {
    for (text, gained) in [
        ("You gain 2 life. Repeat this process once.", 4),
        ("You gain 2 life. Repeat this process two more times.", 6),
        (
            "Repeat the following process three times. You gain 1 life. Draw a card.",
            3,
        ),
    ] {
        let mut t = Table::new(&[bear(), spell(text)], &[&["t_spell"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_spell", vec![]);
        assert_eq!(t.life(ME), 20 + gained, "{text}");
    }
}

/// Until it isn't so any more, and it's asked about this time round only.
#[test]
fn again_as_long_as_it_is_so() {
    for (n, again) in [("two", true), ("four", false)] {
        let text = format!(
            "Target player mills two cards. If {n} creature cards were milled this way, repeat this \
             process."
        );
        let mut t = Table::new(&[bear(), spell(&text)], &[&["t_spell"], &["t_bear"]]);
        t.main(1);
        let before = library(&t, THEM);
        t.play(ME, "t_spell", vec![face(THEM)]);
        // Every card in their library is a creature.
        let left = if again { 0 } else { before - 2 };
        assert_eq!(library(&t, THEM), left, "{text}");
    }
}

#[test]
fn again_only_if_they_want() {
    let text = "Draw a card. You lose 1 life. You may repeat this process any number of times.";
    let mut t = Table::new(&[bear(), spell(text)], &[&["t_spell"], &["t_bear"]]);
    t.main(1);
    t.cast(ME, "t_spell", vec![]);
    t.settle();
    for again in [true, true, false] {
        t.say(ChoiceAnswer::YesNo { value: again });
        t.settle();
    }
    t.finish();
    assert_eq!(t.life(ME), 17);
}

/// The first, the second and the third time it resolves in a turn.
#[test]
fn the_second_time_this_turn() {
    let text = "{0}: You gain 1 life. If this is the second time this ability has resolved this turn, \
                you gain 10 life.";
    let it = free("t_it", "Artifact", text);
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    for life in [21, 32, 33] {
        uses(&mut t, "t_it", &[]);
        assert_eq!(t.life(ME), life);
    }
    t.main(3);
    uses(&mut t, "t_it", &[]);
    uses(&mut t, "t_it", &[]);
    assert_eq!(t.life(ME), 33 + 12);
}

/// Each of them once: this turn, or ever.
#[test]
fn modes_that_were_not_chosen_yet() {
    for (when, again) in [(" this turn", true), ("", false)] {
        let text = format!(
            "{{0}}: Choose one that hasn't been chosen{when} —\n• You gain 1 life.\n• You gain 10 life."
        );
        let it = free("t_it", "Artifact", &text);
        let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        uses(&mut t, "t_it", &[]);
        uses(&mut t, "t_it", &[]);
        assert_eq!(t.life(ME), 31, "{when}");
        let it = t.on_table(ME, "t_it").unwrap();
        assert!(t.offered(ME, it).is_empty(), "{when}");
        t.main(3);
        assert_eq!(!t.offered(ME, it).is_empty(), again, "{when}");
    }
}

/// "Each player who can't": they do it if they can, and it's only for those who don't.
#[test]
fn for_those_who_cannot() {
    let text = "Each opponent sacrifices a creature of their choice. Each opponent who can't loses 5 life.";
    let mut t = Table::new(
        &[bear(), spell(text)],
        &[&["t_spell", "t_spell"], &["t_bear"]],
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_spell", vec![]);
    assert_eq!((t.count(THEM, "t_bear"), t.life(THEM)), (0, 20));
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.life(THEM), 15);
}

#[test]
fn how_much_was_done_to_what() {
    let bolt = spell(
        "Test t_spell deals 5 damage to any target. If excess damage was dealt to a permanent this \
         way, you gain that much life.",
    );
    let mut t = Table::new(
        &[bear(), bolt],
        &[&["t_spell", "t_spell", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(bear)]);
    assert_eq!(t.life(ME), 23);
    t.play(ME, "t_spell", vec![face(THEM)]);
    assert_eq!((t.life(ME), t.life(THEM)), (23, 15));

    let fire = spell(
        "Test t_spell deals 2 damage to any target. If a player is dealt damage this way, you gain 1 \
         life.",
    );
    let mut t = Table::new(
        &[table::bear(), fire],
        &[&["t_spell", "t_spell", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(bear)]);
    assert_eq!(t.life(ME), 20);
    t.play(ME, "t_spell", vec![face(THEM)]);
    assert_eq!(t.life(ME), 21);
}

/// Paying for it is part of it.
#[test]
fn what_was_sacrificed_for_it() {
    let altar = free(
        "t_altar",
        "Artifact",
        "Sacrifice another creature: You gain 1 life. If a Goblin was sacrificed this way, you gain 5 \
         life.",
    );
    let goblin = free("t_goblin", "Creature — Goblin", "");
    let mut t = Table::new(
        &[bear(), goblin, altar],
        &[&["t_altar", "t_bear", "t_goblin"], &["t_bear"]],
    );
    t.main(1);
    for id in ["t_altar", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    uses(&mut t, "t_altar", &[]);
    assert_eq!(t.life(ME), 21);
    t.play(ME, "t_goblin", vec![]);
    uses(&mut t, "t_altar", &[]);
    assert_eq!(t.life(ME), 27);
}

/// The one that was just sacrificed isn't "another".
#[test]
fn another_one_than_the_sacrificed_one() {
    let text = "Each player sacrifices a creature of their choice. If you sacrificed a creature this \
                way, you may return another permanent card from your graveyard to the battlefield.";
    let mut t = Table::new(
        &[bear(), spell(text)],
        &[&["t_spell", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    for returned in [0, 1] {
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_spell", vec![]);
        t.finish();
        assert_eq!(t.count(ME, "t_bear"), returned);
    }
}

/// The target is there also when it turns out that nothing is done to it.
#[test]
fn a_target_does_not_wait_for_what_nobody_knows_yet() {
    let text = "Discard a card. If a creature card was discarded this way, Test t_spell deals 4 damage \
                to target player.";
    for (id, life) in [("t_bear", 16), ("t_mana", 20)] {
        let mut t = Table::new(
            &[bear(), mana(), spell(text)],
            &[&["t_spell", id], &["t_bear"]],
        );
        t.main(1);
        t.cast(ME, "t_spell", vec![face(THEM)]);
        t.settle();
        let card = t.in_hand(ME, id);
        t.say(ChoiceAnswer::PickObject { id: card });
        t.finish();
        assert_eq!(t.life(THEM), life, "{id}");
    }
}

/// "Otherwise" is if none was, and "its" is still the first one's.
#[test]
fn otherwise() {
    let text = "Destroy target permanent. If a creature was destroyed this way, its controller gains 1 \
                life. Otherwise, its controller gains 10 life.";
    let rock = costs("t_rock", "{0}", "Artifact", "");
    let mut t = Table::new(
        &[bear(), rock, spell(text)],
        &[&["t_spell", "t_spell"], &["t_bear", "t_rock"]],
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_rock", vec![]);
    t.main(3);
    for (id, life) in [("t_bear", 21), ("t_rock", 31)] {
        let it = t.on_table(THEM, id).unwrap();
        t.play(ME, "t_spell", vec![object(it)]);
        assert_eq!(t.life(THEM), life, "{id}");
    }
}

#[test]
fn the_difference() {
    let text = "Target opponent discards two cards. If fewer than two cards were discarded this way, \
                you draw cards equal to the difference.";
    let one = free(
        "t_one",
        "Sorcery",
        "Target player discards their hand, then draws a card.",
    );
    let mut t = Table::new(
        &[bear(), one, spell(text)],
        &[&["t_spell", "t_one"], &["t_bear"]],
    );
    t.main(1);
    for (id, more) in [("t_spell", 0), ("t_one", 0), ("t_spell", 1), ("t_spell", 2)] {
        let before = t.hand(ME);
        t.play(ME, id, vec![face(THEM)]);
        t.finish();
        assert_eq!(t.hand(ME), before - 1 + more);
    }
}

/// "Exile it until this leaves. Return each other card exiled with this."
#[test]
fn each_other_card_exiled_with_it() {
    let it = free(
        "t_it",
        "Artifact",
        "{0}: Exile target creature until Test t_it leaves the battlefield. If a creature is put into \
         exile this way, return each other card exiled with Test t_it to the battlefield under its \
         owner's control.",
    );
    let mut t = Table::new(&[bear(), it], &[&["t_it", "t_bear", "t_bear"], &["t_bear"]]);
    t.main(1);
    for id in ["t_it", "t_bear", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    for _ in 0..3 {
        let bear = t.on_table(ME, "t_bear").unwrap();
        uses(&mut t, "t_it", &[object(bear)]);
        assert_eq!(t.count(ME, "t_bear"), 1);
    }
}
