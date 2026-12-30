//! What a subtype is (CR 205.3): what can be chosen, what a changeling is, and which words of a
//! card's text are taken for one.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, compile_bundle};
use magic_engine::Action;
use magic_engine::ask::{self, Kind};
use magic_ir::CardDatabase;
use table::*;

fn sorcery(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Sorcery", text)
}

fn a_planeswalker(id: &str) -> RawCardInput {
    let line = "Legendary Planeswalker — Jace";
    let mut c = card(id, "Test Walker", "{0}", line, "+1: You gain 1 life.");
    c.loyalty = Some("3".into());
    c
}

/// The database and whether each card, in the order given, is automatic.
fn compiled(cards: &[RawCardInput]) -> (CardDatabase, Vec<bool>) {
    let db = CardDatabase::from_bundle(compile_bundle(cards, vec![]).unwrap()).unwrap();
    let whole = |c: &RawCardInput| {
        let id = db.id_by_oracle(&c.oracle_id).unwrap();
        db.get(id).unwrap().fully_supported
    };
    let all = cards.iter().map(whole).collect();
    (db, all)
}

/// CR 205.3e: one that exists, and a creature type.
#[test]
fn only_creature_types_can_be_chosen() {
    let cards = [
        sorcery(
            "t_it",
            "Choose a creature type. Destroy all creatures of the chosen type.",
        ),
        bear(),
        a_planeswalker("t_walker"),
        sorcery("t_sap", "Create a 1/1 green Saproling creature token."),
        sorcery("t_clue", "Investigate."),
        sorcery(
            "t_until",
            "Until end of turn, target creature gains flying. That creature can't block this turn.",
        ),
        sorcery(
            "t_when",
            "Exile target creature. Return That card to the battlefield under its owner's control.",
        ),
        card("t_swamp", "Swamp", "", "Basic Land — Swamp", ""),
    ];
    let others = [sorcery("t_florbs", "Destroy all Florbs.")];
    let hands: [&[&str]; 2] = [&["t_it", "t_bear"], &["t_bear"]];
    let mut t = Table::with_others(&cards, &others, &hands);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let Some(Kind::Word(options)) = ask::open_question(t.drv.session.state()).map(|q| &q.kind)
    else {
        panic!("it asks for a type");
    };
    assert_eq!(options, &["Bear", "Saproling"]);
}

/// CR 702.73a: every creature type, and no other subtype.
#[test]
fn a_changeling_is_no_planeswalker() {
    let cards = [
        creature("t_it", "Test Changeling", "2", "Changeling"),
        sorcery("t_bears", "You gain 1 life for each Bear you control."),
        sorcery("t_jaces", "You gain 1 life for each Jace you control."),
        sorcery("t_clues", "You gain 1 life for each Clue you control."),
        a_planeswalker("t_walker"),
    ];
    let mine = ["t_it", "t_bears", "t_jaces", "t_clues"];
    let mut t = Table::new(&cards, &[&mine, &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    for (spell, life) in [("t_bears", 21), ("t_jaces", 21), ("t_clues", 21)] {
        t.play(ME, spell, vec![]);
        assert_eq!(t.life(ME), life, "{spell}");
    }
}

const OF_A_FLORB: &[&str] = &[
    "Destroy all Florbs.",
    "Destroy target Florb.",
    "Create a 1/1 green Florb creature token.",
    "Destroy all creatures that aren't Florbs.",
    "Destroy all non-Florb creatures.",
    "Amass Florbs 2.",
    "Return all creatures to their owners' hands except for Florbs and Bears.",
    "Target creature becomes a 3/3 Florb until end of turn.",
    "Target creature becomes a Florb in addition to its other types until end of turn.",
];

/// A word that isn't a subtype is said, and a joke card's own types are ones too.
#[test]
fn a_word_that_is_no_subtype() {
    let texts = OF_A_FLORB.iter().enumerate();
    let cards = |word: &str| -> Vec<RawCardInput> {
        let text =
            |(i, t): (usize, &&str)| sorcery(&format!("t_{i:02}"), &t.replace("Florb", word));
        texts.clone().map(text).collect()
    };
    let said = |cards: &[RawCardInput]| -> Vec<bool> { compiled(cards).1 };
    let all = vec![true; OF_A_FLORB.len()];
    assert_eq!(said(&cards("Goblin")), all);
    assert_eq!(said(&cards("Florb")), vec![false; all.len()]);

    let mut with_one = cards("Florb");
    let mut florb = bear();
    florb.type_line = "Creature — Florb".into();
    with_one.push(florb);
    let (db, whole) = compiled(&with_one);
    assert_eq!(whole[..all.len()], all);
    assert!(db.subtype_id("Florb").is_some() && db.subtype_id("Florbs").is_none());
}

/// CR 205.3m: the one creature type of two words.
#[test]
fn a_time_lord_is_one_type() {
    let mut lord = bear();
    lord.type_line = "Creature — Time Lord Doctor".into();
    let cards = [
        lord,
        sorcery("t_it", "You gain 1 life for each Time Lord you control."),
    ];
    let mut t = Table::new(&cards, &[&["t_bear", "t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.life(ME), 21);
    assert!(t.db.subtype_id("Time").is_none());
}

/// Several of them, whatever their plural is.
#[test]
fn what_more_than_one_is_called() {
    let of = |t: &str| {
        sorcery(
            t,
            &format!("You gain 1 life for each creature that isn't an {t}. Destroy all {t}."),
        )
    };
    let cards = [
        "Oxen",
        "Pegasi",
        "Nautiluses",
        "Custodes",
        "Mice",
        "Time Lords",
    ]
    .map(of);
    let (db, whole) = compiled(&cards);
    assert_eq!(whole, [true; 6]);
    let names = [
        "Custodes",
        "Mouse",
        "Nautilus",
        "Ox",
        "Pegasus",
        "Time Lord",
    ];
    assert_eq!(db.tables.subtypes, names);
}

/// A Forest is a land (CR 205.3d): it can be tapped for mana.
#[test]
fn a_token_that_is_a_land_too() {
    let it = sorcery(
        "t_it",
        "Create a 1/1 green Forest Dryad land creature token.",
    );
    let fall = card(
        "t_fall",
        "Test Fall",
        "{0}",
        "Enchantment",
        "Landfall — Whenever a land you control enters, you gain 1 life.",
    );
    let mut t = Table::new(&[it, fall], &[&["t_it", "t_fall"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_fall", vec![]);
    t.play(ME, "t_it", vec![]);
    assert_eq!((t.tokens(ME), t.life(ME)), (1, 21));
    let state = t.drv.session.state();
    let mine = &state.player(ME).unwrap().battlefield;
    let token = mine.iter().find(|&&o| state.object(o).unwrap().is_token());
    let token = *token.unwrap();
    assert!(t.offered(ME, token).is_empty(), "it only just came");
    t.main(3);
    assert!(!t.offered(ME, token).is_empty(), "{{T}}: Add {{G}}");
}

/// "Except for Bears and lands."
#[test]
fn a_card_type_among_the_types_left_out() {
    let it = sorcery(
        "t_it",
        "Return all permanents to their owners' hands except for Elves, Bears, and lands.",
    );
    let forest = card("t_forest", "Forest", "", "Basic Land — Forest", "");
    let mut t = Table::new(
        &[it, bear(), mana(), forest],
        &[&["t_it", "t_bear", "t_mana", "t_forest"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_mana", vec![]);
    let object = t.in_hand(ME, "t_forest");
    let face_index = 0;
    t.drv
        .step(
            ME,
            Action::PlayLand {
                object,
                from_zone: magic_ir::Zone::Hand,
                face_index,
            },
        )
        .unwrap();
    t.play(ME, "t_it", vec![]);
    let there = ["t_bear", "t_mana", "t_forest"].map(|c| t.count(ME, c));
    assert_eq!(there, [1, 0, 1]);
}

/// Equipment that's a creature for a turn, and not Equipment.
#[test]
fn no_longer_an_equipment() {
    let it = card(
        "t_it",
        "Test Mail",
        "{0}",
        "Artifact — Equipment",
        "{0}: Until end of turn, this permanent becomes a 4/4 Spirit artifact creature that's no longer an Equipment.\nEquip {4}",
    );
    let mut t = Table::new(&[it], &[&["t_it"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, it, &[]);
    t.settle();
    assert_eq!(t.size(it), (4, 4));
    let types = |t: &Table| {
        let board = t.drv.session.state().evaluate_board();
        let mine = board.get(it).unwrap().subtypes.clone();
        let names = mine
            .iter()
            .map(|s| t.db.subtype_name(*s).unwrap().to_string());
        names.collect::<Vec<_>>()
    };
    assert_eq!(types(&t), ["Spirit"]);
    t.main(2);
    assert_eq!(types(&t), ["Equipment"]);
}

/// An Angel instead of the Spirit, and not another Spirit.
#[test]
fn another_token_instead() {
    let it = card(
        "t_it",
        "Test Court",
        "{0}",
        "Enchantment",
        "When this enchantment enters, you become the monarch.\nAt the beginning of your upkeep, create a 1/1 white Spirit creature token with flying. If you're the monarch, create a 4/4 white Angel creature token with flying instead.",
    );
    for monarch in [true, false] {
        let mut it = it.clone();
        if !monarch {
            it.oracle_text = it.oracle_text.split_once('\n').unwrap().1.into();
        }
        let mut t = Table::new(&[it], &[&["t_it"], &["t_it"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.main(3);
        let state = t.drv.session.state();
        let mine = &state.player(ME).unwrap().battlefield;
        let tokens = mine
            .iter()
            .filter(|&&o| state.object(o).unwrap().is_token());
        let sizes: Vec<_> = tokens.map(|&o| t.size(o)).collect();
        assert_eq!(sizes, [if monarch { (4, 4) } else { (1, 1) }]);
    }
}

/// A token's ability that calls it by its name is about that token.
#[test]
fn a_token_that_speaks_of_itself() {
    let it = sorcery(
        "t_it",
        "Create Florb, a legendary 2/2 green Cat creature token with \"Whenever you gain life, put a +1/+1 counter on Florb.\"",
    );
    let sip = sorcery("t_sip", "You gain 1 life.");
    let mut t = Table::new(&[it, sip], &[&["t_it", "t_sip"], &["t_sip"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_sip", vec![]);
    let state = t.drv.session.state();
    let mine = &state.player(ME).unwrap().battlefield;
    let token = mine.iter().find(|&&o| state.object(o).unwrap().is_token());
    assert_eq!(t.size(*token.unwrap()), (3, 3));
}

/// The same for what makes up its size: it isn't a 0/0.
#[test]
fn a_token_as_large_as_it_says() {
    let it = sorcery(
        "t_it",
        "Create Florb, a legendary blue Ox creature token with \"Florb's power and toughness are each equal to the number of creatures you control.\"",
    );
    let mut t = Table::new(&[it, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![]);
    let state = t.drv.session.state();
    let mine = &state.player(ME).unwrap().battlefield;
    let token = mine.iter().find(|&&o| state.object(o).unwrap().is_token());
    assert_eq!(t.size(*token.expect("it's still there")), (2, 2));
}
