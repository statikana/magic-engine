//! Who crewed or saddled what, and what waits for that (CR 702.122, 702.171).

mod table;

use magic_compiler::RawCardInput;
use magic_engine::ObjectId;
use table::*;

fn free(id: &str, types: &str, text: &str) -> RawCardInput {
    let mut c = card(id, &format!("Test {id}"), "{0}", types, text);
    if types.contains("Creature") || types.contains("Vehicle") {
        c.power = Some("3".into());
        c.toughness = Some("3".into());
    }
    c
}

/// Mine are all on the table and can attack.
fn ready(cards: &[RawCardInput], mine: &[&str]) -> (Table, Vec<ObjectId>) {
    let mut t = Table::new(cards, &[mine, &[mine[0]]]);
    t.main(1);
    for id in mine {
        t.play(ME, id, vec![]);
    }
    t.main(3);
    let all = mine.iter().map(|id| t.on_table(ME, id).unwrap()).collect();
    (t, all)
}

#[test]
fn whoever_crews_it_makes_it_stronger() {
    let text = "Whenever ~ crews a Vehicle, that Vehicle gets +1/+1 until end of turn.";
    let cards = [
        free("t_car", "Artifact — Vehicle", "Crew 1"),
        free("t_driver", "Creature — Human", text),
    ];
    let (mut t, all) = ready(&cards, &["t_car", "t_driver"]);
    t.activate(ME, all[0], &[]);
    t.finish();
    assert!(t.tapped(all[1]));
    assert_eq!((t.size(all[0]), t.size(all[1])), ((4, 4), (3, 3)));
}

#[test]
fn a_vehicle_becomes_crewed() {
    let first = "Whenever ~ becomes crewed for the first time each turn, you gain 1 life.\nCrew 1";
    let each = "Whenever ~ becomes crewed, you gain 10 life.\nCrew 1";
    let cards = [
        free("t_first", "Artifact — Vehicle", first),
        free("t_each", "Artifact — Vehicle", each),
        bear(),
    ];
    let bears = ["t_bear"; 4];
    let mine: Vec<&str> = ["t_each", "t_first"].into_iter().chain(bears).collect();
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for id in &mine[..2] {
        t.play(ME, id, vec![]);
    }
    let (each, first) = (t.on_table(ME, "t_each"), t.on_table(ME, "t_first"));
    let mut life = Vec::new();
    // The first time for this one isn't the first time that any Vehicle was crewed.
    for car in [each, each, first, first] {
        t.play(ME, "t_bear", vec![]);
        t.activate(ME, car.unwrap(), &[]);
        t.finish();
        life.push(t.life(ME));
    }
    assert_eq!(life, [30, 40, 41, 41]);
}

#[test]
fn those_that_crewed_it_this_turn() {
    let text = "Whenever ~ attacks, return each creature that crewed it this turn to its owner's hand.\nCrew 3";
    let cards = [free("t_car", "Artifact — Vehicle", text), bear()];
    let hands: [&[&str]; 2] = [&["t_car", "t_bear", "t_bear", "t_bear"], &["t_bear"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    for id in &hands[0][..3] {
        t.play(ME, id, vec![]);
    }
    t.main(3);
    let car = t.on_table(ME, "t_car").unwrap();
    t.activate(ME, car, &[]);
    t.finish();
    t.play(ME, "t_bear", vec![]);
    let hand = t.hand(ME);
    t.attack(&[car]);
    t.settle();
    // Not the one that came later.
    assert_eq!((t.count(ME, "t_bear"), t.hand(ME)), (1, hand + 2));
}

#[test]
fn saddled_until_end_of_turn() {
    let text = "Whenever ~ attacks while saddled, put a +1/+1 counter on target creature that saddled it this turn.\nSaddle 2";
    let cards = [free("t_mount", "Creature — Horse Mount", text), bear()];
    let (mut t, all) = ready(&cards, &["t_mount", "t_bear"]);
    t.activate(ME, all[0], &[]);
    t.finish();
    assert!(t.tapped(all[1]) && !t.tapped(all[0]));
    t.attack(&[all[0]]);
    t.finish();
    assert_eq!(t.size(all[1]), (3, 3));
    // It's a sorcery's timing, and it's over by the next turn.
    t.main(5);
    assert!(!t.offered(ME, all[0]).is_empty());
    t.attack(&[all[0]]);
    t.finish();
    assert_eq!(t.size(all[1]), (3, 3));
}

#[test]
fn a_mount_becomes_saddled_by_itself() {
    let text = "Whenever a Mount you control enters, it becomes saddled until end of turn.";
    let first = "Whenever ~ becomes saddled for the first time each turn, draw a card.\nSaddle 9";
    let cards = [
        free("t_caster", "Creature — Human", text),
        free("t_mount", "Creature — Horse Mount", first),
    ];
    let mut t = Table::new(&cards, &[&["t_caster", "t_mount"], &["t_mount"]]);
    t.main(1);
    t.play(ME, "t_caster", vec![]);
    let hand = t.hand(ME);
    t.play(ME, "t_mount", vec![]);
    assert_eq!(t.hand(ME), hand);
}
