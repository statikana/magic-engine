//! What damage does besides being marked: what it triggers and how often, who dealt it and who was
//! dealt it, and what prevents it. The words of all of these were read right, and the play was wrong.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ObjectId, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn instant(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Instant", text)
}

fn counters(t: &Table, id: ObjectId, kind: &str) -> u32 {
    let state = t.drv.session.state();
    state.counter_count(id, state.db().counter_id(kind).unwrap())
}

fn there(t: &Table, id: ObjectId) -> bool {
    let object = t.drv.session.state().object(id);
    object.is_some_and(|o| o.zone == magic_ir::Zone::Battlefield)
}

fn player(id: magic_engine::PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

/// Mine are played on turn 1, theirs on turn 2, and it's my turn 3.
fn on_the_table(cards: &[RawCardInput], mine: &[&str], theirs: &[&str], then: &[&str]) -> Table {
    let hand: Vec<&str> = mine.iter().chain(then).copied().collect();
    // Everybody needs a hand.
    let idle = [*hand.last().unwrap()];
    let other = if theirs.is_empty() { &idle } else { theirs };
    let mut t = Table::new(cards, &[&hand, other]);
    t.main(1);
    for id in mine {
        t.play(ME, id, vec![]);
        t.finish();
    }
    t.main(2);
    for id in theirs {
        t.play(THEM, id, vec![]);
    }
    t.main(3);
    t
}

fn to_the_second_main_phase(t: &mut Table) {
    t.finish();
    while t.drv.session.state().phase() != GamePhase::Main2 {
        t.drv.pass_priority();
        t.finish();
    }
}

/// CR 603.2c: "whenever it deals damage" is once however many it's dealt to, and "whenever it's
/// dealt damage" is once however many deal it at the same time.
#[test]
fn damage_at_once_triggers_once() {
    let cards = [
        creature(
            "t_dealer",
            "Test Dealer",
            "6",
            "Whenever Test Dealer deals combat damage, put a charge counter on it.",
        ),
        creature(
            "t_dealt",
            "Test Dealt",
            "6",
            "Whenever Test Dealt is dealt damage, put a charge counter on it.",
        ),
        creature(
            "t_each",
            "Test Each",
            "6",
            "Whenever Test Each deals combat damage to a creature, put a charge counter on it.",
        ),
        creature(
            "t_life",
            "Test Life",
            "6",
            "Whenever Test Life deals damage, you gain that much life.",
        ),
        bear(),
    ];
    for (id, times) in [
        ("t_dealer", 1),
        ("t_dealt", 1),
        ("t_each", 2),
        ("t_life", 0),
    ] {
        let mut t = on_the_table(&cards, &[id], &["t_bear", "t_bear"], &[]);
        let it = t.on_table(ME, id).unwrap();
        let bears = t.all(THEM, "t_bear");
        t.attack(&[it]);
        t.block(&[(bears[0], it), (bears[1], it)]);
        to_the_second_main_phase(&mut t);
        assert_eq!(counters(&t, it, "charge"), times, "{id}");
        if id == "t_life" {
            assert_eq!(t.life(ME), 26);
        }
    }
}

/// A creature "that was dealt damage this turn" is the one that took it, in combat too.
#[test]
fn it_was_dealt_damage_this_turn() {
    let finish = instant(
        "t_finish",
        "Destroy target creature that was dealt damage this turn.",
    );
    let cards = [
        creature("t_big", "Test Big", "6", ""),
        creature("t_wall", "Test Wall", "7", "Defender"),
        creature("t_quick", "Test Quick", "4", "First strike"),
        creature("t_slow", "Test Slow", "4", ""),
        finish,
    ];
    let mut t = on_the_table(&cards, &["t_quick"], &["t_slow"], &["t_finish"]);
    let (quick, slow) = (t.on_table(ME, "t_quick"), t.on_table(THEM, "t_slow"));
    t.attack(&[quick.unwrap()]);
    t.block(&[(slow.unwrap(), quick.unwrap())]);
    to_the_second_main_phase(&mut t);
    assert!(!there(&t, slow.unwrap()));
    // It dealt damage and took none.
    assert!(
        !t.offered(ME, t.in_hand(ME, "t_finish"))
            .iter()
            .any(|_| true)
    );

    let mut t = on_the_table(&cards, &["t_big"], &["t_wall"], &["t_finish"]);
    let (big, wall) = (t.on_table(ME, "t_big"), t.on_table(THEM, "t_wall"));
    t.attack(&[big.unwrap()]);
    t.block(&[(wall.unwrap(), big.unwrap())]);
    to_the_second_main_phase(&mut t);
    t.play(ME, "t_finish", vec![object(wall.unwrap())]);
    assert!(!there(&t, wall.unwrap()));
}

/// "If a creature dealt damage by this creature this turn would die, exile it instead."
#[test]
fn what_it_dealt_combat_damage_is_exiled() {
    let cards = [
        creature(
            "t_exiler",
            "Test Exiler",
            "3",
            "If a creature dealt damage by Test Exiler this turn would die, exile it instead.",
        ),
        bear(),
    ];
    let mut t = on_the_table(&cards, &["t_exiler"], &["t_bear"], &[]);
    let (it, bear) = (t.on_table(ME, "t_exiler"), t.on_table(THEM, "t_bear"));
    t.attack(&[it.unwrap()]);
    t.block(&[(bear.unwrap(), it.unwrap())]);
    to_the_second_main_phase(&mut t);
    assert!(!there(&t, bear.unwrap()));
    assert!(t.in_graveyard(THEM, "t_bear").is_none());
}

/// CR 611.2c: it keeps looking at who deals it and to whom.
#[test]
fn only_what_it_names_is_prevented() {
    let bolt = instant("t_bolt", "This spell deals 3 damage to any target.");
    let quake = instant("t_quake", "This spell deals 1 damage to each creature.");
    let cards = [
        creature("t_ant", "Test Ant", "1", ""),
        creature("t_bird", "Test Bird", "2", "Flying"),
        bear(),
        bolt,
        quake,
        instant(
            "t_haze",
            "Prevent all damage that would be dealt by creatures this turn.",
        ),
        instant(
            "t_carpet",
            "Prevent all damage that would be dealt to you this turn by creatures with flying.",
        ),
        instant(
            "t_fog",
            "Prevent all damage that would be dealt to creatures this turn.",
        ),
        instant(
            "t_two",
            "Prevent all damage that would be dealt this turn to up to two target creatures.",
        ),
    ];
    // By creatures: a spell still does.
    let mut t = on_the_table(&cards, &["t_bear"], &[], &["t_haze", "t_bolt"]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_haze", vec![]);
    t.play(ME, "t_bolt", vec![player(THEM)]);
    assert_eq!(t.life(THEM), 17);
    t.attack(&[bear]);
    t.block(&[]);
    to_the_second_main_phase(&mut t);
    assert_eq!(t.life(THEM), 17);

    // Only by those with flying, and only to me.
    let mine = ["t_bear", "t_bird"];
    let mut t = Table::new(&cards, &[&mine, &["t_carpet"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bird", vec![]);
    t.main(3);
    let both = [
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(ME, "t_bird").unwrap(),
    ];
    t.attack(&both);
    t.drv.pass_priority();
    t.play(THEM, "t_carpet", vec![]);
    t.block(&[]);
    to_the_second_main_phase(&mut t);
    assert_eq!(t.life(THEM), 18);

    // To every creature.
    let three = ["t_ant", "t_ant", "t_ant"];
    let mut t = on_the_table(&cards, &three, &[], &["t_fog", "t_quake"]);
    t.play(ME, "t_fog", vec![]);
    t.play(ME, "t_quake", vec![]);
    assert_eq!(t.count(ME, "t_ant"), 3);

    // To both targets, and to nothing if there are none.
    for n in 0..3 {
        let mut t = on_the_table(&cards, &three, &[], &["t_two", "t_quake"]);
        let targets = t.all(ME, "t_ant").into_iter().take(n).map(object).collect();
        t.play(ME, "t_two", targets);
        t.play(ME, "t_quake", vec![]);
        assert_eq!(t.count(ME, "t_ant"), n);
    }
}

/// "Prevent all damage that would be dealt by enchanted creature", to anybody.
#[test]
fn an_aura_can_make_it_harmless() {
    let cards = [
        card(
            "t_calm",
            "Test Calm",
            "{0}",
            "Enchantment — Aura",
            "Enchant creature\nPrevent all damage that would be dealt by enchanted creature.",
        ),
        bear(),
    ];
    let mut t = on_the_table(&cards, &["t_bear", "t_bear"], &[], &["t_calm"]);
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_calm", vec![object(bears[0])]);
    t.attack(&bears);
    t.block(&[]);
    to_the_second_main_phase(&mut t);
    assert_eq!(t.life(THEM), 18);
}

/// CR 702.15b, CR 120.4a: a spell has the keywords it's given.
#[test]
fn a_spell_has_the_keywords_its_given() {
    let cards = [
        creature(
            "t_giver",
            "Test Giver",
            "2",
            "Instant and sorcery spells you control have lifelink.",
        ),
        creature(
            "t_deadly",
            "Test Deadly",
            "2",
            "Instant and sorcery spells you control have deathtouch.",
        ),
        creature("t_big", "Test Big", "6", ""),
        instant("t_bolt", "This spell deals 3 damage to any target."),
    ];
    let mut t = on_the_table(&cards, &["t_giver"], &["t_big"], &["t_bolt"]);
    t.play(ME, "t_bolt", vec![player(THEM)]);
    assert_eq!((t.life(ME), t.life(THEM)), (23, 17));
    let mut t = on_the_table(&cards, &["t_deadly"], &["t_big"], &["t_bolt"]);
    let big = t.on_table(THEM, "t_big").unwrap();
    t.play(ME, "t_bolt", vec![object(big)]);
    assert!(!there(&t, big));
}
