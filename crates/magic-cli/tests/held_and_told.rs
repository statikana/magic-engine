//! What is held for as long as something else is there, what's told to block, who crews with how much, and
//! some keyword actions of one set.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ObjectId, PlayerId};
use magic_ir::Zone;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") || type_line.contains("Vehicle") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn where_is(t: &Table, who: PlayerId, id: &str) -> Vec<Zone> {
    let state = t.drv.session.state();
    let p = state.player(who).unwrap();
    let def = t.def(id);
    let mut out = Vec::new();
    for (zone, all) in [
        (Zone::Battlefield, &p.battlefield),
        (Zone::Graveyard, &p.graveyard),
        (Zone::Exile, &p.exile),
    ] {
        let here = all
            .iter()
            .filter(|&&o| state.object(o).unwrap().card_def == def);
        out.extend(here.map(|_| zone));
    }
    out
}

fn blocks(t: &Table, blocker: ObjectId, attacker: ObjectId) -> bool {
    let all = t.drv.session.legal_actions(THEM);
    all.contains(&Action::AssignBlocker { blocker, attacker })
}

#[test]
fn it_stays_tapped_for_as_long_as_you_have_this() {
    let text = "When this creature enters, tap up to one target creature. It doesn't untap during its controller's \
                untap step for as long as you control this creature.";
    let cards = [free("t_lee", "Creature — Human", text), bear(), kill()];
    let mut t = Table::new(&cards, &[&["t_lee", "t_kill"], &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.main(3);
    t.cast(ME, "t_lee", vec![]);
    t.settle();
    t.drv
        .step(
            ME,
            Action::SelectTarget {
                target: object(bear),
            },
        )
        .unwrap();
    t.finish();
    assert!(t.tapped(bear));
    for turn in [4, 6] {
        t.main(turn);
        assert!(t.tapped(bear), "turn {turn}");
    }
    t.main(7);
    let lee = t.on_table(ME, "t_lee").unwrap();
    t.play(ME, "t_kill", vec![object(lee)]);
    assert!(t.tapped(bear));
    t.main(8);
    assert!(!t.tapped(bear));
}

/// CR 702.84a: wherever it would go.
#[test]
fn what_was_unearthed_is_exiled_when_it_leaves() {
    let thing = free("t_thing", "Creature — Zombie", "Unearth {0}");
    let bounce = free(
        "t_bounce",
        "Instant",
        "Return target creature to its owner's hand.",
    );
    let cards = [thing, bounce, kill()];
    for how in ["t_kill", "t_bounce"] {
        let mut t = Table::new(&cards, &[&["t_thing", "t_kill", "t_bounce"], &["t_kill"]]);
        t.main(1);
        t.play(ME, "t_thing", vec![]);
        let one = t.on_table(ME, "t_thing").unwrap();
        t.play(ME, "t_kill", vec![object(one)]);
        assert_eq!(where_is(&t, ME, "t_thing"), [Zone::Graveyard]);
        let dead = t.in_graveyard(ME, "t_thing").unwrap();
        t.activate(ME, dead, &[]);
        t.finish();
        let back = t.on_table(ME, "t_thing").unwrap();
        t.play(ME, how, vec![object(back)]);
        assert_eq!(where_is(&t, ME, "t_thing"), [Zone::Exile], "{how}");
    }
}

#[test]
fn if_it_would_leave_exile_it() {
    let text = "Return target creature card from your graveyard to the battlefield. It gains haste. If it would leave \
                the battlefield, exile it instead of putting it anywhere else.";
    let cards = [free("t_whip", "Sorcery", text), bear(), kill()];
    let mut t = Table::new(&cards, &[&["t_whip", "t_bear", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let one = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(one)]);
    let dead = t.in_graveyard(ME, "t_bear").unwrap();
    t.play(ME, "t_whip", vec![object(dead)]);
    let back = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(back)]);
    assert_eq!(where_is(&t, ME, "t_bear"), [Zone::Exile]);
}

#[test]
fn a_pilot_crews_with_more_than_its_power() {
    let car = free("t_car", "Artifact — Vehicle", "Crew 5");
    let mount = free("t_mount", "Creature — Horse Mount", "Saddle 5");
    let vehicles = "This creature crews Vehicles as though its power were 2 greater.";
    let both =
        "This creature saddles Mounts and crews Vehicles as though its power were 2 greater.";
    for (text, saddles) in [("", false), (vehicles, false), (both, true)] {
        let cards = [
            car.clone(),
            mount.clone(),
            free("t_pilot", "Creature — Pilot", text),
        ];
        let mut t = Table::new(&cards, &[&["t_car", "t_mount", "t_pilot"], &["t_car"]]);
        t.main(1);
        for id in ["t_car", "t_mount", "t_pilot"] {
            t.play(ME, id, vec![]);
        }
        // The Mount has three power as well: it isn't here for the car.
        let mount = t.on_table(ME, "t_mount").unwrap();
        assert_eq!(!t.offered(ME, mount).is_empty(), saddles, "{text}");
        let car = t.on_table(ME, "t_car").unwrap();
        t.drv.advance_to(1, magic_ir::GamePhase::Main1, 4);
        assert!(!t.offered(ME, car).is_empty());
    }
    // Alone it needs those two.
    for (text, enough) in [("", false), (vehicles, true)] {
        let cards = [car.clone(), free("t_pilot", "Creature — Pilot", text)];
        let mut t = Table::new(&cards, &[&["t_car", "t_pilot"], &["t_car"]]);
        t.main(1);
        t.play(ME, "t_car", vec![]);
        t.play(ME, "t_pilot", vec![]);
        let car = t.on_table(ME, "t_car").unwrap();
        assert_eq!(!t.offered(ME, car).is_empty(), enough, "{text}");
        if enough {
            t.activate(ME, car, &[]);
            t.finish();
            let board = t.drv.session.state().evaluate_board();
            let types = board.get(car).unwrap().types;
            assert!(types.contains(magic_ir::CardTypeMask::CREATURE));
        }
    }
}

/// "Target creature blocks this creature this turn if able" (CR 509.1c).
#[test]
fn told_to_block_this_one() {
    let text = "{0}: Target creature blocks this creature this turn if able.";
    let cards = [free("t_lure", "Creature — Elf", text), bear()];
    let mut t = Table::new(&cards, &[&["t_lure", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_lure", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let (lure, mine) = (
        t.on_table(ME, "t_lure").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.activate(ME, lure, &[object(theirs)]);
    t.settle();
    t.attack(&[lure, mine]);
    while !matches!(
        t.drv.decision(),
        magic_engine::DecisionState::DeclareBlockers
    ) {
        t.drv.pass_priority();
    }
    assert!(t.drv.step(THEM, Action::ConfirmBlockers).is_err());
    t.block(&[(theirs, lure)]);
}

#[test]
fn told_not_to_block_this_one() {
    let text = "{0}: Target creature can't block this creature this turn.";
    let cards = [free("t_sneak", "Creature — Elf", text), bear()];
    let mut t = Table::new(&cards, &[&["t_sneak", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_sneak", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let (sneak, mine) = (
        t.on_table(ME, "t_sneak").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.activate(ME, sneak, &[object(theirs)]);
    t.settle();
    t.attack(&[sneak, mine]);
    while !matches!(
        t.drv.decision(),
        magic_engine::DecisionState::DeclareBlockers
    ) {
        t.drv.pass_priority();
    }
    assert!(!blocks(&t, theirs, sneak) && blocks(&t, theirs, mine));
    // Only that turn.
    t.main(5);
    t.attack(&[sneak]);
    t.block(&[(theirs, sneak)]);
}

#[test]
fn jace_gets_loyalty_or_comes_first() {
    let cards = [free("t_jace", "Sorcery", "Empower Jace 2.")];
    let mut t = Table::new(&cards, &[&["t_jace", "t_jace"], &["t_jace"]]);
    t.main(1);
    let loyalty = |t: &Table| -> Vec<u32> {
        let state = t.drv.session.state();
        let kind = state.db().counter_id("loyalty").unwrap();
        let mine = &state.player(ME).unwrap().battlefield;
        mine.iter().map(|&o| state.counter_count(o, kind)).collect()
    };
    t.play(ME, "t_jace", vec![]);
    assert_eq!((t.tokens(ME), loyalty(&t)), (1, vec![2]));
    t.play(ME, "t_jace", vec![]);
    assert_eq!((t.tokens(ME), loyalty(&t)), (1, vec![4]));
    // Draws a card for three of them.
    let jace = t.drv.session.state().player(ME).unwrap().battlefield[0];
    let (hand, all) = (t.hand(ME), t.offered(ME, jace));
    assert_eq!(all.len(), 2);
    t.drv.step(ME, all[1].clone()).unwrap();
    t.finish();
    assert_eq!((t.hand(ME), loyalty(&t)), (hand + 1, vec![1]));
}

#[test]
fn harnessed_once() {
    let text = "{T}: Harness ~.\n∞ — At the beginning of your upkeep, you gain 5 life.";
    let cards = [free("t_stone", "Artifact", text)];
    let mut t = Table::new(&cards, &[&["t_stone"], &["t_stone"]]);
    t.main(1);
    t.play(ME, "t_stone", vec![]);
    t.main(3);
    assert_eq!(t.life(ME), 20);
    let stone = t.on_table(ME, "t_stone").unwrap();
    t.activate(ME, stone, &[]);
    t.settle();
    t.main(5);
    assert_eq!(t.life(ME), 25);
    t.main(7);
    assert_eq!(t.life(ME), 30);
}

/// You choose for each player here, and there each player chooses.
#[test]
fn one_for_each_player() {
    let mine = "For each player, choose a creature that player controls. Destroy each creature chosen this way.";
    let theirs = "Starting with you, each player chooses a creature you don't control. Destroy the chosen creatures.";
    for (text, who, dead) in [(mine, [ME, ME], [1, 1]), (theirs, [ME, THEM], [0, 2])] {
        let cards = [free("t_each", "Sorcery", text), bear()];
        let mut t = Table::new(
            &cards,
            &[
                &["t_each", "t_bear", "t_bear"],
                &["t_bear", "t_bear", "t_bear"],
            ],
        );
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_bear", vec![]);
        t.main(2);
        for _ in 0..3 {
            t.play(THEM, "t_bear", vec![]);
        }
        t.main(3);
        t.cast(ME, "t_each", vec![]);
        t.settle();
        let first = t.pick().0;
        // Something else than the first one chose.
        let second = t.drv.session.current_actor().unwrap();
        let legal = t.drv.session.legal_actions(second);
        let picks: Vec<_> = legal
            .iter()
            .filter(|a| {
                matches!(
                    a,
                    Action::Answer {
                        answer: magic_engine::ChoiceAnswer::PickObject { .. },
                        ..
                    }
                )
            })
            .collect();
        t.drv.step(second, picks[1].clone()).unwrap();
        t.finish();
        assert_eq!([first, second], who, "{text}");
        let left = [t.count(ME, "t_bear"), t.count(THEM, "t_bear")];
        assert_eq!(left, [2 - dead[0], 3 - dead[1]], "{text}");
    }
}

/// What it has now, not what it came with (CR 306.5d, 118.3).
#[test]
fn a_planeswalker_pays_with_what_it_has_by_now() {
    let mut walker = free(
        "t_walker",
        "Planeswalker — Jace",
        "+2: Scry 1.\n−4: Draw a card.",
    );
    walker.loyalty = Some("3".into());
    walker.power = None;
    walker.toughness = None;
    let mut t = Table::new(&[walker], &[&["t_walker"], &["t_walker"]]);
    t.main(1);
    t.play(ME, "t_walker", vec![]);
    let it = t.on_table(ME, "t_walker").unwrap();
    assert_eq!(t.offered(ME, it).len(), 1);
    t.activate(ME, it, &[]);
    t.finish();
    t.main(3);
    let (hand, all) = (t.hand(ME), t.offered(ME, it));
    assert_eq!(all.len(), 2);
    t.drv.step(ME, all[1].clone()).unwrap();
    t.finish();
    assert_eq!(t.hand(ME), hand + 1);
    t.main(5);
    assert_eq!(t.offered(ME, it).len(), 1);
}

/// "Other" is about both kinds, and each kind is enough.
#[test]
fn other_snow_and_zombie_creatures() {
    let text = "Other snow and Zombie creatures you control get +1/+1.";
    let cards = [
        free("t_king", "Legendary Snow Creature — Zombie Wizard", text),
        free("t_snow", "Snow Creature — Bear", ""),
        free("t_dead", "Creature — Zombie", ""),
        bear(),
    ];
    let mine = ["t_king", "t_snow", "t_dead", "t_bear"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for id in mine {
        t.play(ME, id, vec![]);
    }
    let sizes = mine.map(|id| t.size(t.on_table(ME, id).unwrap()).0);
    assert_eq!(sizes, [3, 4, 4, 2]);
}

/// "That creature": the other one. A card calls itself by its name.
#[test]
fn the_one_it_fights_is_exiled() {
    let text = "When this creature enters, it fights up to one target creature an opponent controls. If that creature would die this turn, exile it instead.";
    let cards = [free("t_worm", "Creature — Wurm", text), bear()];
    let mut t = Table::new(&cards, &[&["t_worm"], &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.play(ME, "t_worm", vec![]);
    assert!(t.drv.session.state().object(bear).is_some());
    t.finish();
    assert_eq!(where_is(&t, THEM, "t_bear"), [Zone::Exile]);
    assert_eq!(where_is(&t, ME, "t_worm"), [Zone::Battlefield]);
}

/// "Target spell, nonland permanent, or card in a graveyard": a land will do once it's in a graveyard.
#[test]
fn a_land_only_from_the_graveyard() {
    let detour = free(
        "t_detour",
        "Instant",
        "The owner of target spell, nonland permanent, or card in a graveyard puts it on their choice of the top or \
         bottom of their library.",
    );
    let land = card("t_land", "Test Land", "", "Land", "");
    let hands: [&[&str]; 2] = [&["t_land", "t_bear", "t_detour"], &["t_bear"]];
    let mut t = Table::new(&[detour, land, bear()], &hands);
    t.main(1);
    let play = Action::PlayLand {
        object: t.in_hand(ME, "t_land"),
        from_zone: Zone::Hand,
        face_index: 0,
    };
    t.drv.step(ME, play).unwrap();
    t.play(ME, "t_bear", vec![]);
    let begin = Action::BeginCast {
        object: t.in_hand(ME, "t_detour"),
        option_id: 0,
        from_zone: Zone::Hand,
    };
    let can_take = |t: &Table, id: ObjectId| {
        let all = t.drv.session.legal_actions(ME);
        all.contains(&Action::SelectTarget { target: object(id) })
    };
    t.drv.step(ME, begin).unwrap();
    let on_table = t.on_table(ME, "t_land").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert!(can_take(&t, bear) && !can_take(&t, on_table));
}

#[test]
fn a_land_from_the_graveyard_goes_to_the_library() {
    let detour = free(
        "t_detour",
        "Instant",
        "The owner of target spell, nonland permanent, or card in a graveyard puts it on their choice of the top or \
         bottom of their library.",
    );
    let empty = free("t_empty", "Sorcery", "Each player discards their hand.");
    let land = card("t_land", "Test Land", "", "Land", "");
    let draw = free(
        "t_draw",
        "Artifact",
        "{T}: Return target instant card from your graveyard to your hand.",
    );
    let hands: [&[&str]; 2] = [&["t_empty", "t_detour", "t_draw"], &["t_land"]];
    let mut t = Table::new(&[detour, empty, land, draw], &hands);
    t.main(1);
    t.play(ME, "t_draw", vec![]);
    t.play(ME, "t_empty", vec![]);
    let back = t.on_table(ME, "t_draw").unwrap();
    let card = t.in_graveyard(ME, "t_detour").unwrap();
    t.activate(ME, back, &[object(card)]);
    t.settle();
    let land = t.in_graveyard(THEM, "t_land").unwrap();
    let before = t.drv.session.state().player(THEM).unwrap().library.len();
    t.play(ME, "t_detour", vec![object(land)]);
    t.finish();
    let they = t.drv.session.state().player(THEM).unwrap();
    assert_eq!(they.library.len(), before + 1);
    assert!(!they.graveyard.contains(&land));
}
