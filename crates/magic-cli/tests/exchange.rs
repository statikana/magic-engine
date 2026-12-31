//! Exchanging control, life totals, and life with power or toughness (CR 701.12).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ObjectId, PlayerId, TargetRef};
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Sorcery", text)
}

fn creature(id: &str, text: &str, (power, toughness): (i32, i32)) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", "Creature — Drake", text);
    it.power = Some(power.to_string());
    it.toughness = Some(toughness.to_string());
    it
}

fn who(id: PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

/// What the trigger aims at.
fn target(t: &mut Table, at: Option<ObjectId>) {
    if let Some(target) = at.map(object) {
        t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    }
    let done = Action::DoneTargets;
    if t.drv.session.legal_actions(ME).contains(&done) {
        t.drv.step(ME, done).unwrap();
    }
}

const SWITCH: &str = "Exchange control of two target creatures.";

/// Switcheroo.
#[test]
fn two_creatures_change_hands() {
    let other = creature("t_drake", "", (3, 3));
    let hands: [&[&str]; 2] = [&["t_bear", "t_switch"], &["t_drake"]];
    let mut t = Table::new(&[spell("t_switch", SWITCH), other, bear()], &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_drake", vec![]);
    t.main(3);
    let mine = t.on_table(ME, "t_bear").unwrap();
    let theirs = t.on_table(THEM, "t_drake").unwrap();
    t.play(ME, "t_switch", vec![object(mine), object(theirs)]);
    assert_eq!(t.on_table(THEM, "t_bear"), Some(mine));
    assert_eq!(t.on_table(ME, "t_drake"), Some(theirs));
}

/// CR 701.12b: whoever has both keeps both.
#[test]
fn nothing_with_ones_own_two() {
    let text = "Exchange control of two target creatures. If you do, draw a card.";
    let hands: [&[&str]; 2] = [&["t_bear", "t_drake", "t_switch"], &["t_bear"]];
    let other = creature("t_drake", "", (3, 3));
    let mut t = Table::new(&[spell("t_switch", text), other, bear()], &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_drake", vec![]);
    let both = [t.on_table(ME, "t_bear"), t.on_table(ME, "t_drake")].map(|id| object(id.unwrap()));
    let before = t.hand(ME);
    t.play(ME, "t_switch", both.to_vec());
    assert_eq!((t.count(ME, "t_bear"), t.count(ME, "t_drake")), (1, 1));
    assert_eq!(t.hand(ME), before - 1);
}

const DRAKE: &str = "When this creature enters, exchange control of this creature and up to one target creature an \
                     opponent controls. If you don't or can't make an exchange, sacrifice this creature. This ability \
                     still resolves if its target becomes illegal.";

/// Gilded Drake.
#[test]
fn a_drake_for_a_bear() {
    let hands: [&[&str]; 2] = [&["t_drake", "t_drake"], &["t_bear"]];
    let mut t = Table::new(&[creature("t_drake", DRAKE, (3, 3)), bear()], &hands);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.play(ME, "t_drake", vec![]);
    target(&mut t, Some(bear));
    t.finish();
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_drake")), (1, 1));
    // Nothing to get for the second one but the first.
    t.play(ME, "t_drake", vec![]);
    target(&mut t, None);
    t.finish();
    assert_eq!((t.count(ME, "t_drake"), t.count(THEM, "t_drake")), (0, 1));
}

/// The target is gone when it resolves, and it still resolves.
#[test]
fn a_drake_without_its_target() {
    let kill = card(
        "t_kill",
        "Test kill",
        "{0}",
        "Instant",
        "Destroy target creature.",
    );
    let hands: [&[&str]; 2] = [&["t_drake"], &["t_bear", "t_kill"]];
    let mut t = Table::new(&[creature("t_drake", DRAKE, (3, 3)), kill, bear()], &hands);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.cast(ME, "t_drake", vec![]);
    t.settle();
    target(&mut t, Some(bear));
    t.drv.pass_priority();
    t.cast(THEM, "t_kill", vec![object(bear)]);
    t.finish();
    assert!(t.in_graveyard(THEM, "t_bear").is_some());
    assert!(t.in_graveyard(ME, "t_drake").is_some());
}

/// Tree of Perdition: the opponent has as much life as the toughness was, and the other way round.
#[test]
fn life_and_toughness() {
    let text = "{0}: Exchange target opponent's life total with this creature's toughness.";
    let hands: [&[&str]; 2] = [&["t_tree"], &["t_tree"]];
    let mut t = Table::new(&[creature("t_tree", text, (0, 13))], &hands);
    t.main(1);
    t.play(ME, "t_tree", vec![]);
    let tree = t.on_table(ME, "t_tree").unwrap();
    t.activate(ME, tree, &[who(THEM)]);
    t.settle();
    assert_eq!((t.life(THEM), t.size(tree)), (13, (0, 20)));
}

/// CR 701.12c: a player who can't gain life can't get the higher total, so nothing happens.
#[test]
fn life_totals() {
    let text = "Exchange life totals with target opponent.";
    let hurt = spell("t_hurt", "You lose 6 life.");
    let no_gain = card(
        "t_no",
        "Test no",
        "{0}",
        "Artifact",
        "Players can't gain life.",
    );
    let hands: [&[&str]; 2] = [&["t_hurt", "t_swap", "t_swap", "t_no"], &["t_hurt"]];
    let mut t = Table::new(&[spell("t_swap", text), hurt, no_gain], &hands);
    t.main(1);
    t.play(ME, "t_hurt", vec![]);
    t.play(ME, "t_swap", vec![who(THEM)]);
    assert_eq!((t.life(ME), t.life(THEM)), (20, 14));
    t.play(ME, "t_no", vec![]);
    t.play(ME, "t_swap", vec![who(THEM)]);
    assert_eq!((t.life(ME), t.life(THEM)), (20, 14));
}

/// Reins of Power: all of them, and they go back.
#[test]
fn all_creatures_until_end_of_turn() {
    let text = "Untap all creatures you control and all creatures target opponent controls. You and that opponent each \
                gain control of all creatures the other controls until end of turn. Those creatures gain haste until \
                end of turn.";
    let hands: [&[&str]; 2] = [&["t_bear", "t_reins"], &["t_drake", "t_drake"]];
    let other = creature("t_drake", "", (3, 3));
    let mut t = Table::new(&[spell("t_reins", text), other, bear()], &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_drake", vec![]);
    t.play(THEM, "t_drake", vec![]);
    t.main(3);
    t.play(ME, "t_reins", vec![who(THEM)]);
    assert_eq!((t.count(ME, "t_drake"), t.count(THEM, "t_bear")), (2, 1));
    t.main(4);
    assert_eq!((t.count(THEM, "t_drake"), t.count(ME, "t_bear")), (2, 1));
}

/// Oko: for good. Turn to Frog: it stays an artifact.
#[test]
fn becoming_something_without_abilities() {
    let elk = "Target artifact or creature loses all abilities and becomes a green Elk creature with base power and \
               toughness 3/3.";
    let frog = "Until end of turn, target creature loses all abilities and becomes a blue Frog with base power and \
                toughness 1/1.";
    let mut golem = creature("t_golem", "Flying", (5, 5));
    golem.type_line = "Artifact Creature — Golem".into();
    let hands: [&[&str]; 2] = [&["t_golem", "t_elk", "t_frog"], &["t_golem"]];
    let mut t = Table::new(&[golem, spell("t_elk", elk), spell("t_frog", frog)], &hands);
    t.main(1);
    t.play(ME, "t_golem", vec![]);
    let golem = t.on_table(ME, "t_golem").unwrap();
    let artifact = |t: &Table| {
        let board = t.drv.session.state().evaluate_board();
        let types = board.get(golem).unwrap().types;
        types.contains(magic_ir::CardTypeMask::ARTIFACT)
    };
    t.play(ME, "t_frog", vec![object(golem)]);
    assert_eq!((t.size(golem), artifact(&t)), ((1, 1), true));
    t.main(3);
    assert_eq!(t.size(golem), (5, 5));
    t.play(ME, "t_elk", vec![object(golem)]);
    assert_eq!((t.size(golem), artifact(&t)), ((3, 3), false));
    t.main(5);
    assert_eq!(t.size(golem), (3, 3));
}
