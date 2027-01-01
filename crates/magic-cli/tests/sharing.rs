//! What has a creature type in common.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::ObjectId;
use magic_ir::GamePhase;
use table::*;

fn of(id: &str, types: &str, text: &str) -> RawCardInput {
    let mut c = creature(id, id, "2", text);
    c.type_line = format!("Creature — {types}");
    c
}

fn cards() -> Vec<RawCardInput> {
    vec![
        of("t_elf", "Elf Warrior", ""),
        of("t_elf2", "Elf Druid", ""),
        of("t_orc", "Orc Warrior", ""),
        of("t_bird", "Bird", ""),
        of("t_all", "Shapeshifter", "Changeling"),
        of(
            "t_kin",
            "Elf Shaman",
            "Kinship — At the beginning of your upkeep, you may look at the top card of your library. If it shares a creature type with this creature, you may reveal it. If you do, you gain 4 life.",
        ),
        of(
            "t_seeker",
            "Shapeshifter",
            "Changeling\nWhen this creature enters, if you control three or more creatures that share a creature type, you gain 3 life.",
        ),
        of(
            "t_volo",
            "Human",
            "Whenever you cast a creature spell that doesn't share a creature type with a creature you control or a creature card in your graveyard, you gain 1 life.",
        ),
        card(
            "t_coat",
            "Coat",
            "{0}",
            "Artifact",
            "Each creature gets +1/+1 for each other creature on the battlefield that shares at least one creature type with it.",
        ),
        card(
            "t_back",
            "Back",
            "{0}",
            "Instant",
            "Tap two target creatures that share a creature type.",
        ),
        card(
            "t_rays",
            "Rays",
            "{0}",
            "Instant",
            "Radiance — This spell deals 1 damage to target creature and each other creature that shares a color with it.",
        ),
        card(
            "t_under",
            "Under",
            "{0}",
            "Sorcery",
            "Put a card from your hand on top of your library.",
        ),
        with_color("t_red", &["R"]),
        with_color("t_gold", &["R", "W"]),
        mana(),
    ]
}

fn with_color(id: &str, colors: &[&str]) -> RawCardInput {
    let mut c = creature(id, id, "1", "");
    c.colors = colors.iter().map(ToString::to_string).collect();
    c
}

fn here(t: &Table, id: &str) -> ObjectId {
    t.on_table(ME, id).unwrap()
}

#[test]
fn each_other_one_like_it() {
    let mut t = Table::new(
        &cards(),
        &[
            &["t_coat", "t_elf", "t_elf2", "t_orc", "t_bird", "t_all"],
            &["t_mana"],
        ],
    );
    for id in ["t_elf", "t_elf2", "t_orc", "t_bird", "t_all", "t_coat"] {
        t.play(ME, id, vec![]);
        t.finish();
    }
    let size = |id| t.size(here(&t, id));
    // The other elf, the other warrior, and the one that's everything.
    assert_eq!(size("t_elf"), (5, 5));
    assert_eq!(size("t_elf2"), (4, 4));
    assert_eq!(size("t_orc"), (4, 4));
    assert_eq!(size("t_bird"), (3, 3));
    assert_eq!(size("t_all"), (6, 6));
}

#[test]
fn three_that_have_one_in_common() {
    for (third, life) in [("t_bird", 20), ("t_orc", 23)] {
        let mine: [&str; 3] = ["t_elf", third, "t_seeker"];
        let mut t = Table::new(&cards(), &[&mine, &["t_mana"]]);
        for id in mine {
            t.play(ME, id, vec![]);
            t.finish();
        }
        assert_eq!(t.life(ME), life, "{third}");
    }
}

#[test]
fn one_that_is_new() {
    let mut t = Table::new(
        &cards(),
        &[&["t_volo", "t_elf", "t_orc", "t_bird"], &["t_mana"]],
    );
    for (id, life) in [("t_volo", 20), ("t_elf", 21), ("t_orc", 21), ("t_bird", 22)] {
        t.play(ME, id, vec![]);
        t.finish();
        assert_eq!(t.life(ME), life, "{id}");
    }
}

/// The orc has something in common with the elf, and the bird with nobody.
#[test]
fn two_targets_that_go_together() {
    let hand = ["t_back", "t_orc", "t_bird", "t_elf"];
    let mut t = Table::new(&cards(), &[&hand, &["t_mana"]]);
    let back = t.in_hand(ME, "t_back");
    for id in ["t_orc", "t_bird"] {
        t.play(ME, id, vec![]);
    }
    assert!(t.offered(ME, back).is_empty(), "nothing goes together");
    t.play(ME, "t_elf", vec![]);
    assert!(!t.offered(ME, back).is_empty());
    let [orc, bird, elf] = ["t_orc", "t_bird", "t_elf"].map(|id| here(&t, id));
    let def = t.def("t_back");
    let apart = t
        .drv
        .cast_from_hand(ME, def, vec![object(elf), object(bird)]);
    assert!(apart.is_err(), "an elf and a bird");
    drop(apart);
    let mut t = Table::new(&cards(), &[&hand, &["t_mana"]]);
    for id in ["t_orc", "t_bird", "t_elf"] {
        t.play(ME, id, vec![]);
    }
    t.play(ME, "t_back", vec![object(elf), object(orc)]);
    assert!(t.tapped(elf) && t.tapped(orc) && !t.tapped(bird));
}

#[test]
fn of_the_same_color() {
    let mut t = Table::new(
        &cards(),
        &[&["t_elf", "t_gold", "t_red", "t_rays"], &["t_mana"]],
    );
    for id in ["t_elf", "t_gold", "t_red"] {
        t.play(ME, id, vec![]);
        t.finish();
    }
    let gold = here(&t, "t_gold");
    t.play(ME, "t_rays", vec![object(gold)]);
    t.finish();
    assert!(t.on_table(ME, "t_elf").is_some(), "it has no color");
    assert!(t.on_table(ME, "t_gold").is_none() && t.on_table(ME, "t_red").is_none());
}

#[test]
fn kin() {
    for (top, life) in [("t_orc", 20), ("t_elf", 24)] {
        let mut t = Table::new(&cards(), &[&["t_kin", "t_under", top], &["t_mana"]]);
        t.play(ME, "t_kin", vec![]);
        t.finish();
        t.play(ME, "t_under", vec![]);
        t.finish();
        t.drv.advance_to(3, GamePhase::Upkeep, 64);
        t.finish();
        assert_eq!(t.life(ME), life, "{top}");
    }
}
