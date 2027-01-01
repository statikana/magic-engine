//! "That many counters plus one", "twice that many", "half that many": on what, on whom, put by whom.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use table::*;

fn enchantment(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Enchantment", text)
}

fn spell(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Instant", text)
}

fn cards() -> Vec<RawCardInput> {
    vec![
        bear(),
        enchantment(
            "twice",
            "If you would put one or more counters on a permanent or player, put twice that many of each of those kinds of counters on that permanent or player instead.",
        ),
        enchantment(
            "half",
            "If an opponent would put one or more counters on a permanent or player, they put half that many of each of those kinds of counters on that permanent or player instead, rounded down.",
        ),
        enchantment(
            "mine",
            "If you would get one or more counters, you get that many plus one of each of those kinds of counters instead.",
        ),
        enchantment(
            "less",
            "If one or more -1/-1 counters would be put on a creature you control, that many -1/-1 counters minus one are put on it instead.",
        ),
        creature(
            "itself",
            "Test Itself",
            "2",
            "If one or more +1/+1 counters would be put on Test Itself, that many plus one +1/+1 counters are put on it instead.",
        ),
        creature("sick", "Test Sick", "2", "Haste, infect"),
        spell("grow", "Put three +1/+1 counters on target creature."),
        spell("shrink", "Put a -1/-1 counter on target creature."),
        spell("poison", "Each opponent gets three poison counters."),
        spell("power", "You get {E}{E}{E}."),
    ]
}

fn poison(t: &Table, who: magic_engine::PlayerId) -> u16 {
    t.drv.session.state().player(who).unwrap().poison
}

fn energy(t: &Table, who: magic_engine::PlayerId) -> u16 {
    t.drv.session.state().player(who).unwrap().energy
}

#[test]
fn twice_what_i_put_there() {
    let hands: [&[&str]; 2] = [
        &["twice", "t_bear", "grow", "poison", "power"],
        &["grow", "poison", "power", "t_bear", "t_bear"],
    ];
    let mut t = Table::new(&cards(), &hands);
    t.main(1);
    for id in ["twice", "t_bear", "poison", "power"] {
        t.play(ME, id, vec![]);
    }
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "grow", vec![object(bear)]);
    assert_eq!(t.size(bear), (8, 8));
    assert_eq!((poison(&t, THEM), energy(&t, ME)), (6, 6));
    // What the other one puts there isn't mine to double.
    t.main(2);
    t.play(THEM, "grow", vec![object(bear)]);
    t.play(THEM, "poison", vec![]);
    t.play(THEM, "power", vec![]);
    assert_eq!(t.size(bear), (11, 11));
    assert_eq!((poison(&t, ME), energy(&t, THEM)), (3, 3));
}

#[test]
fn half_of_what_they_put_there() {
    let hands: [&[&str]; 2] = [&["half", "t_bear", "grow"], &["grow", "poison", "power"]];
    let mut t = Table::new(&cards(), &hands);
    t.main(1);
    t.play(ME, "half", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "grow", vec![object(bear)]);
    assert_eq!(t.size(bear), (5, 5));
    t.main(2);
    t.play(THEM, "grow", vec![object(bear)]);
    t.play(THEM, "poison", vec![]);
    t.play(THEM, "power", vec![]);
    assert_eq!(t.size(bear), (6, 6));
    assert_eq!((poison(&t, ME), energy(&t, THEM)), (1, 1));
}

/// Whoever gives them to me; not what my permanents get.
#[test]
fn one_more_for_me() {
    let hands: [&[&str]; 2] = [&["mine", "t_bear", "grow", "power"], &["poison"; 4]];
    let mut t = Table::new(&cards(), &hands);
    t.main(1);
    for id in ["mine", "t_bear", "power"] {
        t.play(ME, id, vec![]);
    }
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "grow", vec![object(bear)]);
    assert_eq!((t.size(bear), energy(&t, ME)), ((5, 5), 4));
    t.main(2);
    t.play(THEM, "poison", vec![]);
    assert_eq!(poison(&t, ME), 4);
}

/// Damage that comes as counters (CR 120.3b, 120.3d).
#[test]
fn damage_in_counters() {
    let hands: [&[&str]; 2] = [&["twice", "sick", "sick"], &["t_bear", "less", "less"]];
    let mut t = Table::new(&cards(), &hands);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "less", vec![]);
    t.main(3);
    for id in ["twice", "sick", "sick"] {
        t.play(ME, id, vec![]);
    }
    let (sick, bear) = (t.all(ME, "sick"), t.on_table(THEM, "t_bear").unwrap());
    let grown = t.life(THEM);
    t.attack(&sick);
    t.block(&[(bear, sick[0])]);
    t.drv.advance_to(3, magic_ir::GamePhase::Main2, 64);
    assert_eq!((poison(&t, THEM), t.life(THEM)), (4, grown));
    // Twice two and one less is three.
    assert!(t.on_table(THEM, "t_bear").is_none());
}

#[test]
fn one_less_and_only_itself() {
    let hands: [&[&str]; 2] = [
        &["less", "itself", "t_bear", "grow", "grow", "shrink"],
        &["t_bear"],
    ];
    let mut t = Table::new(&cards(), &hands);
    t.main(1);
    for id in ["less", "itself", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    let of = |t: &Table, id| t.on_table(ME, id).unwrap();
    let (itself, bear) = (of(&t, "itself"), of(&t, "t_bear"));
    t.play(ME, "shrink", vec![object(bear)]);
    assert_eq!(t.size(bear), (2, 2));
    for it in [itself, bear] {
        t.play(ME, "grow", vec![object(it)]);
    }
    assert_eq!((t.size(itself), t.size(bear)), ((6, 6), (5, 5)));
}
