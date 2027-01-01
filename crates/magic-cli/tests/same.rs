//! "The same is true for": other keywords, and cards that aren't on the battlefield.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_ir::GamePhase;
use table::*;

fn cards() -> Vec<RawCardInput> {
    vec![
        bear(),
        creature(
            "t_odric",
            "Odric",
            "2",
            "At the beginning of each combat, creatures you control gain first strike until end of turn if a creature you control has first strike. The same is true for flying, trample, and vigilance.",
        ),
        creature("t_flier", "Flier", "1", "Flying\nVigilance"),
        card(
            "t_plane",
            "Plane",
            "{0}",
            "Enchantment",
            "Creatures you control are artifacts in addition to their other types. The same is true for creature spells you control and creature cards you own that aren't on the battlefield.\nWhenever you cast an artifact spell, you gain 1 life.",
        ),
        card(
            "t_dig",
            "Dig",
            "{0}",
            "Sorcery",
            "Return target artifact card from your graveyard to your hand.",
        ),
        card(
            "t_paint",
            "Paint",
            "{0}",
            "Artifact",
            "As this artifact enters, choose a color.\nAll cards that aren't on the battlefield, spells, and permanents are the chosen color in addition to their other colors.\nWhenever a player casts a blue spell, you gain 1 life.",
        ),
        kill(),
        mana(),
    ]
}

#[test]
fn what_one_has_all_have() {
    let mut t = Table::new(&cards(), &[&["t_odric", "t_flier", "t_bear"], &["t_mana"]]);
    for id in ["t_odric", "t_flier", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    t.main(3);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.attack(&[bear]);
    assert!(!t.tapped(bear), "vigilance");
    t.drv.advance_to(3, GamePhase::Main2, 64);
    assert_eq!(t.life(THEM), 18, "no first strike, and no damage twice");
}

#[test]
fn spells_and_cards_too() {
    let hand = ["t_plane", "t_bear", "t_kill", "t_dig"];
    let mut t = Table::new(&cards(), &[&hand, &["t_bear"]]);
    t.play(ME, "t_plane", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 21, "the bear was an artifact spell");
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    let bear = t.in_graveyard(ME, "t_bear").unwrap();
    t.play(ME, "t_dig", vec![object(bear)]);
    t.in_hand(ME, "t_bear");
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 21, "theirs isn't");
}

#[test]
fn everything_is_blue() {
    let mut t = Table::new(&cards(), &[&["t_paint", "t_bear"], &["t_bear"]]);
    t.play(ME, "t_paint", vec![]);
    // White comes first.
    t.say(magic_engine::ChoiceAnswer::PickMode { index: 1 });
    t.play(ME, "t_bear", vec![]);
    t.finish();
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 22);
}
