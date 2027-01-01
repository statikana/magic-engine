//! What something enters with, when it isn't just a number of counters that's printed on it: lists, a
//! choice, what another permanent says of it, and what was said of it while it was still a spell.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use magic_ir::GamePhase;
use table::*;

fn with(t: &Table, id: ObjectId, kind: &str) -> u32 {
    let kind = t.db.counter_id(kind).unwrap();
    t.drv.session.state().counter_count(id, kind)
}

fn artifact(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Artifact", text)
}

/// The first answer to everything that's asked.
fn finish(t: &mut Table) {
    while !matches!(t.drv.session.state().decision(), DecisionState::Priority)
        || !t.drv.session.state().stack().is_empty()
    {
        if matches!(t.drv.session.state().decision(), DecisionState::Priority) {
            t.drv.pass_priority();
            continue;
        }
        let who = t.drv.session.state().priority_player();
        let legal = t.drv.session.legal_actions(who);
        t.drv.step(who, legal[0].clone()).unwrap();
    }
}

#[test]
fn several_kinds_and_a_choice() {
    let all = creature(
        "t_all",
        "Test All",
        "1",
        "This creature enters with two +1/+1 counters, a flying counter, and a shield counter on it.",
    );
    let pick = creature(
        "t_pick",
        "Test Pick",
        "1",
        "This creature enters with your choice of a +1/+1, first strike, or vigilance counter on it.",
    );
    let mut t = Table::new(&[all, pick], &[&["t_all", "t_pick"], &["t_all"]]);
    t.main(1);
    t.play(ME, "t_all", vec![]);
    let it = t.on_table(ME, "t_all").unwrap();
    assert_eq!(t.size(it), (3, 3));
    assert_eq!((with(&t, it, "flying"), with(&t, it, "shield")), (1, 1));

    t.cast(ME, "t_pick", vec![]);
    t.settle();
    t.say(ChoiceAnswer::PickMode { index: 2 });
    let it = t.on_table(ME, "t_pick").unwrap();
    assert_eq!((with(&t, it, "vigilance"), t.size(it)), (1, (1, 1)));
}

/// "It" is what enters, and "this creature" what says so. Neither counts what's only just entering.
#[test]
fn what_another_says_of_it() {
    let tough = creature(
        "t_tough",
        "Test Tough",
        "3",
        "Each other creature you control enters with a number of additional +1/+1 counters on it equal to this creature's toughness.",
    );
    let many = creature(
        "t_many",
        "Test Many",
        "1",
        "Each other creature you control enters with an additional +1/+1 counter on it for each creature you already control.",
    );
    let small = creature(
        "t_small",
        "Test Small",
        "1",
        "Each other creature you control enters with an additional flying counter on it if its power is 2 or greater.",
    );
    for (says, size, flies) in [("t_tough", 5, 0), ("t_many", 3, 0), ("t_small", 2, 1)] {
        let cards = [tough.clone(), many.clone(), small.clone(), bear()];
        let mut t = Table::new(&cards, &[&[says, "t_bear"], &["t_bear"]]);
        t.main(1);
        t.play(ME, says, vec![]);
        t.play(ME, "t_bear", vec![]);
        let it = t.on_table(ME, "t_bear").unwrap();
        assert_eq!(t.size(it), (size, size), "{says}");
        let flying = t.db.counter_id("flying");
        let n = flying.map_or(0, |k| t.drv.session.state().counter_count(it, k));
        assert_eq!(n, flies, "{says}");
    }
}

/// A spell keeps what was said of it, and what it is counts as it enters.
#[test]
fn said_of_it_as_a_spell() {
    let more = artifact(
        "more",
        "Whenever you cast a creature spell, that creature enters with X additional +1/+1 counters on it, where X is the number of cards in your graveyard plus 1.",
    );
    let next = artifact(
        "next",
        "{T}: When you next cast a creature spell this turn, that creature enters with two additional +1/+1 counters on it.",
    );
    let mut t = Table::new(
        &[more, next, bear()],
        &[&["more", "next", "t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "next", vec![]);
    let id = t.on_table(ME, "next").unwrap();
    t.activate(ME, id, &[]);
    finish(&mut t);
    t.play(ME, "t_bear", vec![]);
    finish(&mut t);
    let first = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(t.size(first), (4, 4));

    t.play(ME, "more", vec![]);
    t.play(ME, "t_bear", vec![]);
    finish(&mut t);
    let sizes: Vec<_> = t.all(ME, "t_bear").iter().map(|id| t.size(*id)).collect();
    assert!(
        sizes.contains(&(4, 4)) && sizes.contains(&(3, 3)),
        "{sizes:?}"
    );
}

/// What the mana was spent on, and not whatever made it.
#[test]
fn what_the_mana_was_spent_on() {
    let text = "{T}: Add {C}{C}. If any of that mana is spent on a creature spell, it gains haste until end of turn.";
    let haste = artifact("haste", text);
    let text = "{T}: Add {C}. If this mana is spent to cast a creature spell, that creature enters with an additional +1/+1 counter on it.";
    let more = artifact("more", text);
    let mut dear = creature("t_dear", "Test Dear", "2", "");
    dear.mana_cost = "{1}".into();
    for (source, size) in [("haste", 2), ("more", 3)] {
        let cards = [haste.clone(), more.clone(), dear.clone()];
        let mut t = Table::new(&cards, &[&[source, "t_dear"], &["t_dear"]]);
        t.main(1);
        t.play(ME, source, vec![]);
        let object = t.on_table(ME, source).unwrap();
        let tap = Action::TapMana {
            object,
            ability_index: 0,
            preferred_color: None,
        };
        t.drv.step(ME, tap).unwrap();
        let begin = Action::BeginCast {
            object: t.in_hand(ME, "t_dear"),
            option_id: 0,
            from_zone: magic_ir::Zone::Hand,
        };
        t.drv.step(ME, begin).unwrap();
        t.drv.step(ME, Action::PayFromPool).unwrap();
        finish(&mut t);
        let it = t.on_table(ME, "t_dear").unwrap();
        assert_eq!(t.size(it), (size, size), "{source}");
        let haste = t.db.keyword_id("haste").unwrap();
        let board = t.drv.session.state().evaluate_board();
        let has = |id| board.get(id).unwrap().keywords.contains(&haste);
        assert_eq!(has(it), source == "haste");
        assert!(!has(object));
    }
}

/// "You may cast … by paying 3 life in addition to paying their other costs. If you cast a spell this
/// way, that creature enters with a finality counter on it."
#[test]
fn cast_this_way() {
    let may = artifact(
        "may",
        "You may cast creature spells from your graveyard by paying 3 life in addition to paying their other costs. If you cast a spell this way, that creature enters with a finality counter on it.",
    );
    let mut t = Table::new(
        &[may, bear(), kill()],
        &[&["may", "t_bear", "t_kill"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "may", vec![]);
    t.play(ME, "t_bear", vec![]);
    let first = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(with(&t, first, "finality"), 0);
    t.play(ME, "t_kill", vec![object(first)]);
    let dead = t.in_graveyard(ME, "t_bear").unwrap();
    let begin = t.offered(ME, dead).remove(0);
    t.drv.step(ME, begin).unwrap();
    finish(&mut t);
    let again = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(with(&t, again, "finality"), 1);
    assert_eq!(t.life(ME), 17);
}

/// "If it enters as a creature": when it comes back, and only then.
#[test]
fn when_it_comes_back() {
    let twist = card(
        "t_twist",
        "Test Twist",
        "{0}",
        "Instant",
        "Exile target permanent you control. Return that card to the battlefield under its owner's control at the beginning of the next end step. If it enters as a creature, it enters with an additional +1/+1 counter on it.",
    );
    for (id, n) in [("t_bear", 1), ("t_mana", 0)] {
        let cards = [twist.clone(), bear(), mana()];
        let mut t = Table::new(&cards, &[&["t_twist", id], &["t_bear"]]);
        t.main(1);
        t.play(ME, id, vec![]);
        let it = t.on_table(ME, id).unwrap();
        t.play(ME, "t_twist", vec![object(it)]);
        assert!(t.on_table(ME, id).is_none());
        t.drv.advance_to(1, GamePhase::EndStep, 64);
        finish(&mut t);
        let back = t.on_table(ME, id).unwrap();
        assert_eq!(with(&t, back, "+1/+1"), n, "{id}");
    }
}

/// All of it is one event (CR 122.6, 614.5): what adds one more does so once.
#[test]
fn whoever_says_so_its_put_on_it_at_once() {
    let back = card(
        "t_back",
        "Test Back",
        "{0}",
        "Sorcery",
        "Return target creature card from your graveyard to the battlefield. That creature enters with an additional +1/+1 counter on it.",
    );
    let more = artifact(
        "more",
        "Each other creature you control enters with an additional +1/+1 counter on it.",
    );
    let scales = artifact(
        "scales",
        "If one or more +1/+1 counters would be put on a creature you control, that many plus one +1/+1 counters are put on it instead.",
    );
    let cards = [back, more, scales, bear(), kill()];
    let hand = ["t_back", "more", "scales", "t_bear", "t_kill"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    t.play(ME, "more", vec![]);
    t.play(ME, "scales", vec![]);
    let it = t.in_graveyard(ME, "t_bear").unwrap();
    t.play(ME, "t_back", vec![object(it)]);
    let it = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(with(&t, it, "+1/+1"), 3);
}
