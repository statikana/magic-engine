//! More wordings that each stand on a card or a few, played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    let name = format!("Test {id}");
    card(id, &name, "{0}", "Instant", text)
}

fn enchantment(id: &str, text: &str) -> RawCardInput {
    let name = format!("Test {id}");
    card(id, &name, "{0}", "Enchantment", text)
}

/// One opponent has two of them, not all of them together.
#[test]
fn one_opponent_has_two() {
    let two = spell(
        "two",
        "If an opponent controls two or more creatures, you gain 5 life.",
    );
    let hands: [&[&str]; 3] = [&["two"; 2], &["t_bear"; 2], &["t_bear"]];
    let mut t = Table::new(&[two, bear()], &hands);
    let start = t.life(ME);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(THIRD, "t_bear", vec![]);
    t.main(4);
    t.play(ME, "two", vec![]);
    assert_eq!(t.life(ME), start);
    t.main(5);
    t.play(THEM, "t_bear", vec![]);
    t.main(7);
    t.play(ME, "two", vec![]);
    assert_eq!(t.life(ME), start + 5);
}

/// CR 701.35a: until your next turn, wherever its abilities are.
#[test]
fn detained() {
    let cards = [
        spell("detain", "Detain target creature an opponent controls."),
        creature("does", "Test Does", "2", "{0}: You gain 1 life."),
        creature("makes", "Test Makes", "2", "{0}: Add {C}."),
    ];
    for id in ["does", "makes"] {
        let mut t = Table::new(&cards, &[&["detain"], &[id; 2]]);
        t.main(2);
        t.play(THEM, id, vec![]);
        t.play(THEM, id, vec![]);
        t.main(3);
        let both = t.all(THEM, id);
        t.play(ME, "detain", vec![object(both[0])]);
        let can = |t: &Table, it| !t.offered(THEM, it).is_empty();
        t.main(4);
        assert!(!can(&t, both[0]) && can(&t, both[1]));
        t.main(5);
        t.drv.pass_priority();
        assert!(can(&t, both[0]) && can(&t, both[1]));
    }
}

/// The first of each turn, and only from there.
#[test]
fn the_first_one_each_turn() {
    let gain = "You gain 1 life.";
    let cards = [
        bear(),
        enchantment(
            "first",
            "The first instant spell you cast each turn has demonstrate.",
        ),
        spell("gain", gain),
    ];
    let mut t = Table::new(&cards, &[&["first", "gain", "gain", "gain"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "first", vec![]);
    let before = t.life(ME);
    t.cast(ME, "gain", vec![]);
    t.finish();
    assert_eq!(t.life(ME), before + 2);
    t.cast(ME, "gain", vec![]);
    t.finish();
    assert_eq!(t.life(ME), before + 3);
    t.main(3);
    t.cast(ME, "gain", vec![]);
    t.finish();
    assert_eq!(t.life(ME), before + 5);
}

#[test]
fn what_it_is_and_is_not() {
    let mut great = creature("great", "Test Great", "3", "");
    great.type_line = "Legendary Creature — Bear".into();
    let cards = [
        bear(),
        great,
        spell("most", "Destroy each creature that isn't legendary."),
        spell(
            "back",
            "Return target creature that's legendary or white to its owner's hand.",
        ),
    ];
    let mut t = Table::new(&cards, &[&["great", "t_bear", "most", "back"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "great", vec![]);
    t.play(ME, "t_bear", vec![]);
    let of = |t: &Table, id| object(t.on_table(ME, id).unwrap());
    let (bear, great, back) = (of(&t, "t_bear"), of(&t, "great"), t.def("back"));
    assert!(t.drv.cast_from_hand(ME, back, vec![bear]).is_err());
    t.play(ME, "most", vec![]);
    assert_eq!((t.count(ME, "great"), t.count(ME, "t_bear")), (1, 0));
    t.play(ME, "back", vec![great]);
    assert_eq!(t.count(ME, "great"), 0);
}

#[test]
fn came_in_tapped() {
    let cards = [
        bear(),
        enchantment(
            "wakes",
            "Whenever a permanent you control enters tapped, untap it.",
        ),
        creature("slow", "Test Slow", "2", "Test Slow enters tapped."),
    ];
    for with in [false, true] {
        let mut t = Table::new(&cards, &[&["wakes", "slow"], &["t_bear"]]);
        t.main(1);
        if with {
            t.play(ME, "wakes", vec![]);
        }
        t.play(ME, "slow", vec![]);
        let slow = t.on_table(ME, "slow").unwrap();
        assert_eq!(t.tapped(slow), !with);
    }
}

#[test]
fn four_to_one_and_three_to_others() {
    let text =
        "Test burns deals 4 damage to any target and 3 damage to each of up to two other targets.";
    let cards = [spell("burns", text), creature("four", "Test Four", "4", "")];
    let mut t = Table::new(&cards, &[&["burns"], &["four"; 3]]);
    t.main(2);
    for _ in 0..3 {
        t.play(THEM, "four", vec![]);
    }
    t.main(3);
    let all = t.all(THEM, "four");
    let start = t.life(THEM);
    let them = TargetRef::Player { id: THEM };
    t.play(ME, "burns", vec![object(all[0]), object(all[1]), them]);
    assert_eq!((t.count(THEM, "four"), t.life(THEM)), (2, start - 3));
}

#[test]
fn nothing_left_in_the_library() {
    let empty = spell(
        "empty",
        "Mill five cards. Then if your library has no cards in it, you gain 5 life.",
    );
    let mut t = Table::new(&[empty, bear()], &[&["empty"; 2], &["t_bear"]]);
    t.main(1);
    let start = t.life(ME);
    t.play(ME, "empty", vec![]);
    assert_eq!(t.life(ME), start);
    t.play(ME, "empty", vec![]);
    assert_eq!(t.life(ME), start + 5);
}

#[test]
fn a_spell_that_targets_mine() {
    let cards = [
        spell(
            "guards",
            "Counter target spell that targets you or a creature you control.",
        ),
        enchantment(
            "glad",
            "Whenever a spell or ability you control counters a spell, you gain 2 life.",
        ),
        kill(),
        bear(),
    ];
    let mut t = Table::new(
        &cards,
        &[
            &["guards", "glad", "t_bear"],
            &["t_kill", "t_kill", "t_bear"],
        ],
    );
    t.main(1);
    t.play(ME, "glad", vec![]);
    t.play(ME, "t_bear", vec![]);
    let mine = t.on_table(ME, "t_bear").unwrap();
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    let guards = t.def("guards");
    let start = t.life(ME);

    t.cast(THEM, "t_kill", vec![object(theirs)]);
    let it = t.drv.session.state().stack()[0];
    t.drv.pass_priority();
    assert!(t.drv.cast_from_hand(ME, guards, vec![object(it)]).is_err());
    t.settle();

    t.cast(THEM, "t_kill", vec![object(mine)]);
    let it = t.drv.session.state().stack()[0];
    t.drv.pass_priority();
    t.play(ME, "guards", vec![object(it)]);
    assert!(t.on_table(ME, "t_bear").is_some());
    assert_eq!(t.life(ME), start + 2);
}

/// Playing this one itself isn't another land.
#[test]
fn another_land() {
    let city = card(
        "city",
        "Test City",
        "",
        "Land",
        "When you play another land, sacrifice Test City.",
    );
    let plain = card("plain", "Test Plain", "", "Land", "{T}: Add {C}.");
    let mut t = Table::new(&[city, plain, bear()], &[&["city", "plain"], &["t_bear"]]);
    let land = |t: &mut Table, id| {
        let object = t.in_hand(ME, id);
        let play = t.offered(ME, object)[0].clone();
        t.drv.step(ME, play).unwrap();
        t.settle();
    };
    t.main(1);
    land(&mut t, "city");
    assert_eq!(t.count(ME, "city"), 1);
    t.main(3);
    land(&mut t, "plain");
    assert_eq!((t.count(ME, "city"), t.count(ME, "plain")), (0, 1));
}

#[test]
fn they_may_tap_it() {
    let text = "Whenever a creature an opponent controls enters untapped, they may tap that permanent. If they don't, you create a 1/1 white Vampire creature token.";
    for taps in [true, false] {
        let cards = [enchantment("bows", text), bear()];
        let mut t = Table::new(&cards, &[&["bows"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "bows", vec![]);
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        assert_eq!(t.drv.session.current_actor(), Some(THEM));
        t.say(ChoiceAnswer::YesNo { value: taps });
        t.settle();
        let it = t.on_table(THEM, "t_bear").unwrap();
        assert_eq!((t.tapped(it), t.tokens(ME)), (taps, usize::from(!taps)));
    }
}

/// The cards are in the graveyard of the player that's chosen.
#[test]
fn from_their_graveyard() {
    let text =
        "Target player shuffles up to two target cards from their graveyard into their library.";
    let cards = [spell("back", text), kill(), bear()];
    let mut t = Table::new(&cards, &[&["back", "t_kill", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let mine = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(mine)]);
    let mine = object(t.in_graveyard(ME, "t_bear").unwrap());
    let back = t.def("back");
    let who = |id| TargetRef::Player { id };
    let theirs = t.drv.cast_from_hand(ME, back, vec![who(THEM), mine]);
    assert!(theirs.is_err());
}

#[test]
fn a_smaller_hand() {
    let less = enchantment(
        "less",
        "Each opponent's maximum hand size is reduced by ten.",
    );
    let mut t = Table::new(&[less, bear()], &[&["less"], &["t_bear"; 3]]);
    t.main(1);
    t.play(ME, "less", vec![]);
    t.main(2);
    // The test's own rules let them keep more than seven.
    let keeps = usize::from(t.drv.session.state().config().max_hand_size) - 10;
    assert!(t.hand(THEM) > keeps);
    t.drv.advance_to(2, GamePhase::EndStep, 64);
    t.drv.pass_priority();
    t.drv.pass_priority();
    while t.drv.session.current_actor() == Some(THEM) && t.hand(THEM) > keeps {
        let mut legal = t.drv.session.legal_actions(THEM);
        legal.retain(|a| *a != Action::Concede);
        t.drv.step(THEM, legal[0].clone()).unwrap();
    }
    t.main(3);
    assert_eq!(t.hand(THEM), keeps);
}

/// Either of the two, not both of what's on either side of the "or".
#[test]
fn a_card_thats_one_or_the_other() {
    let text = "Exile target card that's an instant or sorcery from your graveyard.";
    let cards = [
        card("t_exile", "Test Exile", "{0}", "Sorcery", text),
        card("t_fast", "Test Fast", "{0}", "Instant", "You gain 1 life."),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_exile", "t_fast", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_fast", vec![]);
    let fast = t.in_graveyard(ME, "t_fast").unwrap();
    t.play(ME, "t_exile", vec![object(fast)]);
    assert!(t.in_graveyard(ME, "t_fast").is_none());
}
