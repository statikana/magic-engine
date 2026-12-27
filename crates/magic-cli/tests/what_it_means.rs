//! "It", "that creature" and "them" are the last thing the text spoke of that fits (`parser/it.rs`),
//! played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ObjectId, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_it", "Test It", "{0}", "Instant", text)
}

fn it(size: &str, text: &str) -> RawCardInput {
    creature("t_it", "Test It", size, text)
}

fn with(cards: &[RawCardInput], mine: &[&str], play: &[&str]) -> Table {
    let mut t = Table::new(cards, &[mine, &["t_bear"]]);
    t.main(1);
    for id in play {
        t.play(ME, id, vec![]);
    }
    t
}

fn one(t: &Table, id: &str) -> ObjectId {
    t.on_table(ME, id).unwrap()
}

fn damage(t: &Table, id: ObjectId) -> i32 {
    t.drv.session.state().object(id).unwrap().damage_marked
}

const HER: TargetRef = TargetRef::Player { id: THEM };

/// A spell can't have counters, so it's the creature that is named after it.
#[test]
fn what_can_have_a_counter() {
    let text = "Whenever you cast a spell that targets Test It, put a +1/+1 counter on it.";
    let zap = card(
        "t_zap",
        "Test Zap",
        "{0}",
        "Instant",
        "Target creature gains flying until end of turn.",
    );
    let mut t = with(&[bear(), it("1", text), zap], &["t_it", "t_zap"], &["t_it"]);
    let it = one(&t, "t_it");
    t.play(ME, "t_zap", vec![object(it)]);
    assert_eq!(t.size(it), (2, 2));
}

/// A step has no "it", so it's what the condition is about.
#[test]
fn what_the_condition_speaks_of() {
    let text =
        "At the beginning of your end step, if Test It is untapped, put a +1/+1 counter on it.";
    let mut t = with(&[bear(), it("1", text)], &["t_it"], &["t_it"]);
    let it = one(&t, "t_it");
    t.main(2);
    assert_eq!(t.size(it), (2, 2));

    let text = "Enchant creature\nAt the beginning of your end step, if enchanted creature is untapped, tap it.";
    let aura = card("t_it", "Test It", "{0}", "Enchantment — Aura", text);
    let mut t = with(&[bear(), aura], &["t_bear", "t_it"], &["t_bear"]);
    let host = one(&t, "t_bear");
    t.play(ME, "t_it", vec![object(host)]);
    t.drv.advance_to(1, GamePhase::EndStep, 64);
    t.settle();
    assert!(t.tapped(host));
}

/// Not one of the milled cards.
#[test]
fn not_a_card_that_was_milled() {
    let text =
        "Choose target creature. Mill three cards, then put a +1/+1 counter on that creature.";
    let mut t = with(&[bear(), spell(text)], &["t_bear", "t_it"], &["t_bear"]);
    let bear = one(&t, "t_bear");
    t.play(ME, "t_it", vec![object(bear)]);
    assert_eq!(t.size(bear), (3, 3));
}

/// Whoever dealt the first part deals the second. It once was the target.
#[test]
fn it_deals_the_rest_too() {
    let text =
        "Lifelink\nWhen Test It enters, it deals 1 damage to target creature and 2 damage to you.";
    let t = {
        let mut t = with(&[bear(), it("1", text)], &["t_bear", "t_it"], &["t_bear"]);
        let bear = one(&t, "t_bear");
        t.play(ME, "t_it", vec![]);
        t.drv
            .step(
                ME,
                magic_engine::Action::SelectTarget {
                    target: object(bear),
                },
            )
            .ok();
        t.finish();
        t
    };
    // 3 gained by its lifelink, 2 lost.
    assert_eq!(t.life(ME), 21);
}

/// Damage is dealt to a creature or a player, so "them" is who did it.
#[test]
fn them_is_the_player() {
    let text = "Whenever an opponent casts a spell, Test It deals 2 damage to them.";
    let mut t = with(&[bear(), it("1", text)], &["t_it"], &["t_it"]);
    let it = one(&t, "t_it");
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    assert_eq!((t.life(THEM), damage(&t, it)), (18, 0));
}

/// Of the target, not of the creature that does it.
#[test]
fn that_creatures_power() {
    let text =
        "{T}: Target creature gets +X/+X until end of turn, where X is that creature's power.";
    let mut haste = it("1", &format!("Haste\n{text}"));
    haste.colors.clear();
    let mut t = with(&[bear(), haste], &["t_bear", "t_it"], &["t_bear", "t_it"]);
    let (bear, it) = (one(&t, "t_bear"), one(&t, "t_it"));
    t.activate(ME, it, &[object(bear)]);
    t.settle();
    assert_eq!(t.size(bear), (4, 4));
}

/// Of what was sacrificed for it.
#[test]
fn what_it_was_paid_with() {
    let text = "Sacrifice another creature: You gain life equal to that creature's power.";
    let mut t = with(
        &[bear(), it("1", text)],
        &["t_bear", "t_it"],
        &["t_bear", "t_it"],
    );
    let it = one(&t, "t_it");
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!((t.life(ME), t.count(ME, "t_bear")), (22, 0));
}

/// The card that was exiled to pay for it.
#[test]
fn the_exiled_card() {
    let text = "As an additional cost to cast this spell, exile a creature card from your graveyard.\nTest It deals damage equal to the exiled card's power to target player.";
    let cards = [bear(), kill(), spell(text)];
    let mut t = with(&cards, &["t_bear", "t_kill", "t_it"], &["t_bear"]);
    let bear = one(&t, "t_bear");
    t.play(ME, "t_kill", vec![object(bear)]);
    t.cast_and_pay(ME, "t_it", HER);
    assert_eq!(t.life(THEM), 18);
}

/// What happens each time is about what it happened to, not about what was spoken of before.
#[test]
fn each_time_its_own() {
    let text = "Destroy all tapped creatures. Until end of turn, whenever a creature becomes tapped, destroy it.";
    let tapper = card(
        "t_tap",
        "Test Tap",
        "{0}",
        "Instant",
        "Tap target creature.",
    );
    let hand = ["t_bear", "t_it", "t_tap"];
    let mut t = with(&[bear(), tapper, spell(text)], &hand, &["t_bear"]);
    let bear = one(&t, "t_bear");
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_tap", vec![object(bear)]);
    assert_eq!(t.count(ME, "t_bear"), 0);
}

/// All that were dealt damage.
#[test]
fn those_that_were_hit() {
    let text = "Test It deals 1 damage to each creature. Tap those creatures.";
    let mut t = with(&[bear(), spell(text)], &["t_bear", "t_it"], &["t_bear"]);
    let hit = one(&t, "t_bear");
    t.play(ME, "t_it", vec![]);
    assert!(t.tapped(hit) && damage(&t, hit) == 1);

    let text = "Test It deals 3 damage to each creature. If a creature dealt damage this way would die this turn, exile it instead.";
    let mut t = with(&[bear(), spell(text)], &["t_bear", "t_it"], &["t_bear"]);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert!(t.in_graveyard(ME, "t_bear").is_none());
}

/// The spell that is countered, not the one that does it.
#[test]
fn whether_that_spell_was_kicked() {
    let text = "Counter target spell if it was kicked.";
    let bundle = magic_compiler::compile_bundle(&[spell(text)], vec![]).unwrap();
    let body = serde_json::to_string(&bundle.cards[0].faces[0]).unwrap();
    assert!(!body.contains("\"kicked\":{"), "{body}");
    assert!(bundle.cards[0].fully_supported);
}
