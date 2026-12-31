//! What's done with some of the cards that were just milled.

#[path = "table/mod.rs"]
mod table;

use magic_engine::ChoiceAnswer;
use table::*;

/// `library`: what's on top, the topmost last. The sorcery with this text is cast.
fn cast(text: &str, library: &[&str]) -> Table {
    let mut elf = card("t_elf", "Test Elf", "{0}", "Creature — Elf", "");
    elf.power = Some("1".into());
    elf.toughness = Some("1".into());
    let cards = [
        card("t_spell", "Test Spell", "{0}", "Sorcery", text),
        card(
            "t_top",
            "Test Top",
            "{0}",
            "Sorcery",
            "Put a card from your hand on top of your library.",
        ),
        card("t_land", "Test Land", "", "Land", ""),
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
    t.cast(ME, "t_spell", vec![]);
    t
}

/// How many lands, elves and bears are in hand.
fn held(t: &Table) -> [usize; 3] {
    let state = t.drv.session.state();
    let hand = &state.player(ME).unwrap().hand;
    ["t_land", "t_elf", "t_bear"].map(|id| {
        let is = |o: &&magic_engine::ObjectId| state.object(**o).unwrap().card_def == t.def(id);
        hand.iter().filter(is).count()
    })
}

fn more(had: [usize; 3], by: [usize; 3]) -> [usize; 3] {
    std::array::from_fn(|k| had[k] + by[k])
}

#[test]
fn one_of_them() {
    let text = "Mill three cards. You may put an Elf or land card from among the milled cards into your hand.";
    let mut t = cast(text, &["t_elf", "t_bear", "t_land"]);
    let had = held(&t);
    t.settle();
    let land = t.in_graveyard(ME, "t_land").unwrap();
    t.say(ChoiceAnswer::PickObject { id: land });
    t.finish();
    assert_eq!(held(&t), more(had, [1, 0, 0]));
    assert!(t.in_graveyard(ME, "t_elf").is_some());
    assert!(t.in_graveyard(ME, "t_land").is_none());
}

#[test]
fn all_of_them() {
    let text =
        "Mill three cards. Put all creature cards from among them onto the battlefield tapped.";
    let mut t = cast(text, &["t_elf", "t_bear", "t_land"]);
    t.finish();
    assert_eq!((t.count(ME, "t_elf"), t.count(ME, "t_bear")), (1, 1));
    assert_eq!(t.count(ME, "t_land"), 0);
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert!(t.tapped(bear));
}

const OR_LIFE: &str = "Mill two cards. You may put a land card from among them into your hand. If you don't, you gain 3 life.";

#[test]
fn if_you_dont() {
    let mut t = cast(OR_LIFE, &["t_elf", "t_land"]);
    let had = held(&t);
    t.settle();
    t.say(ChoiceAnswer::DonePicking);
    t.finish();
    assert_eq!((held(&t), t.life(ME)), (more(had, [0, 0, 0]), 23));

    let mut t = cast(OR_LIFE, &["t_elf", "t_land"]);
    let had = held(&t);
    t.settle();
    let land = t.in_graveyard(ME, "t_land").unwrap();
    t.say(ChoiceAnswer::PickObject { id: land });
    t.finish();
    assert_eq!((held(&t), t.life(ME)), (more(had, [1, 0, 0]), 20));

    // There's none to put there.
    let mut t = cast(OR_LIFE, &["t_elf", "t_bear"]);
    let had = held(&t);
    t.finish();
    assert_eq!((held(&t), t.life(ME)), (more(had, [0, 0, 0]), 23));
}

#[test]
fn if_you_cant() {
    let text = "Mill two cards. Put a land card from among the milled cards into your hand. If you can't, you gain 3 life.";
    let mut t = cast(text, &["t_elf", "t_land"]);
    let had = held(&t);
    t.finish();
    assert_eq!((held(&t), t.life(ME)), (more(had, [1, 0, 0]), 20));
    let mut t = cast(text, &["t_elf", "t_bear"]);
    let had = held(&t);
    t.finish();
    assert_eq!((held(&t), t.life(ME)), (more(had, [0, 0, 0]), 23));
}

/// Gyruda: also from what the others milled.
#[test]
fn from_every_graveyard() {
    let text = "Each player mills two cards. Put a creature card from among the milled cards onto the battlefield under \
                your control.";
    let mut t = cast(text, &["t_elf", "t_bear"]);
    t.settle();
    let elf = t.in_graveyard(ME, "t_elf").unwrap();
    t.say(ChoiceAnswer::PickObject { id: elf });
    t.finish();
    assert_eq!(t.count(ME, "t_elf"), 1);
}

/// What was there before isn't among them.
#[test]
fn only_the_milled_ones() {
    let text = "Mill a card. Return a creature card milled this way to your hand.";
    let mut t = cast(text, &["t_bear", "t_elf"]);
    let had = held(&t);
    t.finish();
    assert!(t.in_graveyard(ME, "t_elf").is_none());
    assert_eq!(held(&t), more(had, [0, 1, 0]));
}

#[test]
fn back_on_top() {
    let text = "Mill three cards, then you may put a creature or land card from among the milled cards on top of your \
                library.";
    let mut t = cast(text, &["t_elf", "t_bear", "t_land"]);
    t.settle();
    let elf = t.in_graveyard(ME, "t_elf").unwrap();
    t.say(ChoiceAnswer::PickObject { id: elf });
    t.finish();
    let state = t.drv.session.state();
    let top = *state.player(ME).unwrap().library.last().unwrap();
    assert_eq!(state.object(top).unwrap().card_def, t.def("t_elf"));
}
