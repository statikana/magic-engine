//! Turning cards over until there's one of a kind, and what's done with it and with the others.

#[path = "table/mod.rs"]
mod table;

use magic_engine::{Action, ChoiceAnswer, TargetRef};
use magic_ir::Zone;
use table::*;

/// `library`: what's on top, the topmost last. The sorcery with this text is cast.
fn cast(text: &str, library: &[&str], targets: Vec<TargetRef>) -> Table {
    let mut elf = card("t_elf", "Test Elf", "{1}", "Creature — Elf", "");
    elf.power = Some("1".into());
    elf.toughness = Some("1".into());
    let top = "Put a card from your hand on top of your library.";
    let cards = [
        card("t_spell", "Test Spell", "{0}", "Sorcery", text),
        card("t_top", "Test Top", "{0}", "Sorcery", top),
        card("t_land", "Test Land", "", "Land", ""),
        card("t_life", "Test Life", "{3}", "Sorcery", "You gain 5 life."),
        elf,
        bear(),
    ];
    let tops = vec!["t_top"; library.len()];
    let hand = [&["t_spell"], &tops[..], library].concat();
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    for id in library {
        let it = t.in_hand(ME, id);
        t.play(ME, "t_top", vec![]);
        t.say(ChoiceAnswer::PickObject { id: it });
        t.settle();
    }
    t.cast(ME, "t_spell", targets);
    t
}

/// How many cards are in this zone of mine.
fn there(t: &Table, zone: Zone) -> usize {
    let state = t.drv.session.state();
    let me = state.player(ME).unwrap();
    match zone {
        Zone::Hand => me.hand.len(),
        Zone::Library => me.library.len(),
        Zone::Graveyard => me.graveyard.len(),
        _ => me.exile.len(),
    }
}

#[test]
fn the_one_onto_the_battlefield_and_the_rest_below() {
    let text = "Reveal cards from the top of your library until you reveal a creature card. Put that card onto the battlefield and the rest on the bottom of your library in a random order.";
    let mut t = cast(text, &["t_elf", "t_bear", "t_land", "t_land"], vec![]);
    let library = there(&t, Zone::Library);
    t.settle();
    assert_eq!((t.count(ME, "t_bear"), t.count(ME, "t_elf")), (1, 0));
    assert_eq!(there(&t, Zone::Library), library - 1);
    // The elf is on top now, and the lands are at the bottom.
    let state = t.drv.session.state();
    let me = state.player(ME).unwrap();
    let last = *me.library.last().unwrap();
    let first = *me.library.first().unwrap();
    let is = |id, what| state.object(id).unwrap().card_def == t.def(what);
    assert!(is(last, "t_elf") || is(first, "t_elf"));
    assert!(is(last, "t_land") || is(first, "t_land"));
}

#[test]
fn as_many_as_it_says_and_the_others_into_the_graveyard() {
    let text = "Reveal cards from the top of your library until you reveal two land cards. Put those land cards into your hand and the rest into your graveyard.";
    let mut t = cast(text, &["t_land", "t_elf", "t_land", "t_bear"], vec![]);
    let (hand, graveyard) = (there(&t, Zone::Hand), there(&t, Zone::Graveyard));
    t.settle();
    assert_eq!(there(&t, Zone::Hand), hand + 2);
    // The two creatures, and the spell itself.
    assert_eq!(there(&t, Zone::Graveyard), graveyard + 3);
}

#[test]
fn those_cards_are_all_of_them() {
    let text = "Target opponent reveals cards from the top of their library until they reveal a creature card, then puts those cards into their graveyard.";
    let mut t = cast(text, &[], vec![TargetRef::Player { id: THEM }]);
    let grave = |t: &Table| {
        let them = t.drv.session.state().player(THEM).unwrap();
        them.graveyard.len()
    };
    let before = grave(&t);
    t.settle();
    // Their library starts with whatever it starts with; the creature goes with the others.
    let state = t.drv.session.state();
    let them = state.player(THEM).unwrap();
    assert!(grave(&t) > before);
    let last = *them.graveyard.last().unwrap();
    let is = |id| [t.def("t_bear"), t.def("t_elf")].contains(&state.object(id).unwrap().card_def);
    assert!(is(last) || them.graveyard.iter().any(|&id| is(id)));
}

const MAY_CAST: &str = "Exile cards from the top of your library until you exile a nonland card. You may cast that card without paying its mana cost if that spell's mana value is 3 or less. If you don't, put that card into your hand.";

#[test]
fn cast_for_nothing() {
    let mut t = cast(MAY_CAST, &["t_life", "t_land"], vec![]);
    let (life, hand) = (t.life(ME), there(&t, Zone::Hand));
    t.settle();
    t.pick();
    t.settle();
    assert_eq!((t.life(ME), there(&t, Zone::Hand)), (life + 5, hand));
    assert_eq!(there(&t, Zone::Exile), 1, "the land stays there");
}

#[test]
fn not_cast_and_into_the_hand() {
    let mut t = cast(MAY_CAST, &["t_life", "t_land"], vec![]);
    let (life, hand) = (t.life(ME), there(&t, Zone::Hand));
    t.settle();
    t.say(ChoiceAnswer::DonePicking);
    t.settle();
    assert_eq!((t.life(ME), there(&t, Zone::Hand)), (life, hand + 1));
}

#[test]
fn too_big_to_cast_and_into_the_hand() {
    let text = MAY_CAST.replace("3 or less", "2 or less");
    let mut t = cast(&text, &["t_life", "t_land"], vec![]);
    let (life, hand) = (t.life(ME), there(&t, Zone::Hand));
    t.settle();
    assert_eq!((t.life(ME), there(&t, Zone::Hand)), (life, hand + 1));
}

#[test]
fn a_target_that_was_chosen_before() {
    let text = "Choose any target. Reveal cards from the top of your library until you reveal a nonland card. Test Spell deals damage equal to that card's mana value to that permanent or player. Put the nonland card into your hand and the rest on the bottom of your library in any order.";
    let mut t = cast(
        text,
        &["t_life", "t_land"],
        vec![TargetRef::Player { id: THEM }],
    );
    let (life, hand) = (t.life(THEM), there(&t, Zone::Hand));
    t.settle();
    assert_eq!((t.life(THEM), there(&t, Zone::Hand)), (life - 3, hand + 1));
}

#[test]
fn a_target_chosen_once_its_there() {
    let text = "Reveal cards from the top of your library until you reveal a nonland card. Put the revealed cards on the bottom of your library in a random order. When you reveal a nonland card this way, Test Spell deals damage equal to that card's mana value to any target.";
    let mut t = cast(text, &["t_life", "t_land"], vec![]);
    let life = t.life(THEM);
    t.settle();
    let target = TargetRef::Player { id: THEM };
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.settle();
    assert_eq!(t.life(THEM), life - 3);
}

#[test]
fn how_big_it_was_after_it_went_to_the_hand() {
    let text = "Reveal cards from the top of your library until you reveal a creature card. Put that card into your hand and the rest on the bottom of your library in a random order. When you reveal a creature card this way, target opponent loses X life, where X is the mana value of that card.";
    let mut t = cast(text, &["t_elf", "t_land"], vec![]);
    let (life, hand) = (t.life(THEM), there(&t, Zone::Hand));
    t.settle();
    let target = TargetRef::Player { id: THEM };
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.settle();
    assert_eq!((t.life(THEM), there(&t, Zone::Hand)), (life - 1, hand + 1));
}

#[test]
fn what_may_be_cast_later_stays_in_exile() {
    let text = "Exile cards from the top of your library until you exile a nonland card. Until end of turn, you may cast that card without paying its mana cost. Put each other card exiled this way on the bottom of your library in a random order.";
    let mut t = cast(text, &["t_life", "t_land", "t_land"], vec![]);
    let library = there(&t, Zone::Library);
    t.settle();
    assert_eq!(there(&t, Zone::Exile), 1);
    assert_eq!(there(&t, Zone::Library), library - 1);
    let state = t.drv.session.state();
    let life = state.player(ME).unwrap().exile[0];
    assert_eq!(t.offered(ME, life).len(), 1);
}

#[test]
fn as_many_as_were_exiled_before() {
    let text = "Exile all creatures you control, then reveal cards from the top of your library until you reveal that many creature cards. Put all creature cards revealed this way onto the battlefield, then shuffle the rest of the revealed cards into your library.";
    let mut t = cast(text, &["t_elf", "t_bear", "t_land"], vec![]);
    t.settle();
    assert_eq!(
        t.count(ME, "t_bear") + t.count(ME, "t_elf"),
        0,
        "none were exiled"
    );
}
