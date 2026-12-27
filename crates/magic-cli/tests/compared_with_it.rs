//! "With the same name as that creature", "that shares a creature type with it", "less than its
//! power": what a card compares things with, played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::ObjectId;
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_it", "Test It", "{0}", "Instant", text)
}

fn enchantment(text: &str) -> RawCardInput {
    card("t_it", "Test It", "{0}", "Enchantment", text)
}

/// A creature of this type.
fn a(id: &str, kind: &str, size: &str) -> RawCardInput {
    let mut c = creature(id, &format!("Test {kind}"), size, "");
    c.type_line = format!("Creature — {kind}");
    c
}

fn black(mut card: RawCardInput) -> RawCardInput {
    card.colors = vec!["B".into()];
    card.mana_cost = "{B}".into();
    card
}

/// All of it is in my hand, and I play the creatures.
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

#[test]
fn an_aura_asks_for_the_types_of_its_creature() {
    let text = "Enchant creature\nEnchanted creature gets +1/+1 for each other creature that shares a creature type with it.";
    let aura = card("t_it", "Test It", "{0}", "Enchantment — Aura", text);
    let cards = [bear(), a("t_elf", "Elf", "1"), aura];
    let hand = ["t_bear", "t_bear", "t_elf", "t_it"];
    let mut t = with(&cards, &hand, &["t_bear", "t_bear", "t_elf"]);
    let host = one(&t, "t_bear");
    t.play(ME, "t_it", vec![object(host)]);
    assert_eq!(t.size(host), (3, 3));
}

/// Its own counters, not the creature's.
#[test]
fn an_aura_counts_what_is_on_itself() {
    let text = "Enchant creature\n{0}: Put a fuse counter on Test It.\nWhen enchanted creature dies, Test It deals X damage to target player, where X is the number of fuse counters on Test It.";
    let aura = card("t_it", "Test It", "{0}", "Enchantment — Aura", text);
    let hand = ["t_bear", "t_it", "t_kill"];
    let mut t = with(&[bear(), aura, kill()], &hand, &["t_bear"]);
    let host = one(&t, "t_bear");
    t.play(ME, "t_it", vec![object(host)]);
    let it = one(&t, "t_it");
    for _ in 0..3 {
        t.activate(ME, it, &[]);
        t.settle();
    }
    t.play(ME, "t_kill", vec![object(host)]);
    let before = t.life(ME) + t.life(THEM);
    t.finish();
    assert_eq!(t.life(ME) + t.life(THEM), before - 3);
}

/// "All others" are others than the one that entered.
#[test]
fn the_one_that_entered_stays() {
    let text =
        "Whenever a creature enters, destroy all other creatures that share a color with it.";
    let elf = black(a("t_elf", "Elf", "1"));
    let ogre = black(a("t_ogre", "Ogre", "4"));
    let cards = [bear(), elf, ogre, mana(), enchantment(text)];
    let hand = ["t_bear", "t_elf", "t_ogre", "t_mana", "t_it"];
    let mut t = with(&cards, &hand, &["t_bear"]);
    t.mana(ME);
    t.play(ME, "t_elf", vec![]);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_ogre", vec![]);
    assert_eq!(t.count(ME, "t_ogre"), 1);
    assert_eq!(t.count(ME, "t_elf"), 0);
    // It has no color.
    assert_eq!(t.count(ME, "t_bear"), 1);
}

#[test]
fn as_many_as_have_the_name_of_that_spell() {
    let text = "Whenever a player casts a spell, that player gains X life, where X is the number of cards in all graveyards with the same name as that spell.";
    let cards = [bear(), kill(), enchantment(text)];
    let hand = ["t_bear", "t_bear", "t_kill", "t_kill", "t_it"];
    let mut t = with(&cards, &hand, &["t_bear", "t_bear"]);
    t.play(ME, "t_it", vec![]);
    for gained in [0, 1] {
        let bear = one(&t, "t_bear");
        t.play(ME, "t_kill", vec![object(bear)]);
        assert_eq!(t.life(ME), 20 + gained);
    }
}

#[test]
fn and_all_others_of_that_name() {
    let text =
        "Destroy target creature and all other creatures with the same name as that creature.";
    let cards = [bear(), a("t_elf", "Elf", "1"), spell(text)];
    let hand = ["t_bear", "t_bear", "t_bear", "t_elf", "t_it"];
    let mut t = with(&cards, &hand, &["t_bear", "t_bear", "t_bear", "t_elf"]);
    let bear = one(&t, "t_bear");
    t.play(ME, "t_it", vec![object(bear)]);
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert_eq!(t.count(ME, "t_elf"), 1);
}

#[test]
fn a_card_with_the_name_of_what_died() {
    let text = "Whenever a creature you control dies, search your library for a card with the same name as that creature, reveal it, put it into your hand, then shuffle.";
    let cards = [bear(), a("t_elf", "Elf", "1"), kill(), enchantment(text)];
    let hand = ["t_elf", "t_it", "t_kill"];
    let mut t = with(&cards, &hand, &["t_elf", "t_it"]);
    let elf = one(&t, "t_elf");
    t.play(ME, "t_kill", vec![object(elf)]);
    let names = |t: &Table| {
        let state = t.drv.session.state();
        let hand = state.player(ME).unwrap().hand.iter();
        let elf = t.def("t_elf");
        hand.filter(|&&id| state.object(id).unwrap().card_def == elf)
            .count()
    };
    let before = (names(&t), t.hand(ME));
    t.finish();
    assert_eq!((names(&t), t.hand(ME)), (before.0 + 1, before.1 + 1));
}

#[test]
fn the_types_of_what_was_sacrificed() {
    let text = "As an additional cost to cast this spell, sacrifice a creature.\nDestroy all creatures that share a creature type with the sacrificed creature.";
    let mut changeling = a("t_any", "Shapeshifter", "1");
    changeling.oracle_text = "Changeling (This card is every creature type.)".into();
    let cards = [bear(), a("t_elf", "Elf", "1"), changeling, spell(text)];
    let hand = ["t_bear", "t_bear", "t_elf", "t_any", "t_it"];
    let mut t = with(&cards, &hand, &["t_bear", "t_bear", "t_elf", "t_any"]);
    let bear = one(&t, "t_bear");
    t.cast_and_pay(ME, "t_it", object(bear));
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert_eq!(t.count(ME, "t_any"), 0);
    assert_eq!(t.count(ME, "t_elf"), 1);
}

#[test]
fn the_power_of_what_was_revealed() {
    let text = "As an additional cost to cast this spell, reveal a creature card from your hand.\nTest It deals damage to target creature equal to the revealed card's power.";
    let cards = [
        bear(),
        a("t_ogre", "Ogre", "4"),
        a("t_elf", "Elf", "3"),
        spell(text),
    ];
    let mut t = with(&cards, &["t_ogre", "t_elf", "t_it"], &["t_ogre"]);
    let ogre = one(&t, "t_ogre");
    t.cast_and_pay(ME, "t_it", object(ogre));
    let hurt = t.drv.session.state().object(ogre).unwrap().damage_marked;
    assert_eq!(hurt, 3);
}

/// Not the one it exiled when it entered.
#[test]
fn the_card_exiled_this_time() {
    let text = "When Test It enters or dies, you may exile another creature card from your graveyard. When you do, put a +1/+1 counter on each creature you control other than Test It that shares a creature type with the exiled card.";
    let mut it = a("t_it", "Wall", "1");
    it.name = "Test It".into();
    it.oracle_text = text.into();
    let cards = [bear(), a("t_elf", "Elf", "1"), kill(), it];
    let hand = [
        "t_bear", "t_bear", "t_elf", "t_elf", "t_kill", "t_kill", "t_kill", "t_it",
    ];
    let mut t = with(&cards, &hand, &["t_bear", "t_bear", "t_elf", "t_elf"]);
    let kills = |t: &mut Table, id: &str| {
        let it = one(t, id);
        t.play(ME, "t_kill", vec![object(it)]);
        t.finish();
    };
    kills(&mut t, "t_bear");
    t.play(ME, "t_it", vec![]);
    t.finish();
    let (bear, elf) = (one(&t, "t_bear"), *t.all(ME, "t_elf").last().unwrap());
    assert_eq!((t.size(bear), t.size(elf)), ((3, 3), (1, 1)));

    let other = t.all(ME, "t_elf")[0];
    t.play(ME, "t_kill", vec![object(other)]);
    kills(&mut t, "t_it");
    let left = one(&t, "t_elf");
    assert_eq!((t.size(bear), t.size(left)), ((3, 3), (2, 2)));
}

/// "That creature", and none was chosen: then it isn't this one.
#[test]
fn nothing_is_not_this_card() {
    let text = "When Test It enters, tap up to one target creature an opponent controls. If you control that creature, draw two cards.";
    let mut t = with(
        &[bear(), creature("t_it", "Test It", "1", text)],
        &["t_it"],
        &["t_it"],
    );
    let before = t.hand(ME);
    t.finish();
    assert_eq!(t.hand(ME), before);
}

/// It wasn't a Demon the first time.
#[test]
fn how_it_was_when_it_died() {
    let text = "When Test It dies, if it wasn't a Demon, return it to the battlefield under its owner's control. It's a Demon in addition to its other types.";
    let cards = [creature("t_it", "Test It", "1", text), kill(), bear()];
    let mut t = with(&cards, &["t_it", "t_kill", "t_kill"], &["t_it"]);
    for there in [1, 0] {
        let it = one(&t, "t_it");
        t.play(ME, "t_kill", vec![object(it)]);
        t.finish();
        assert_eq!(t.count(ME, "t_it"), there);
    }
}

#[test]
fn a_spell_smaller_than_its_power() {
    let text = "Whenever you cast a noncreature spell with mana value less than Test It's power, you gain 1 life.";
    let small = card("t_small", "Test Small", "{1}", "Artifact", "");
    let big = card("t_big", "Test Big", "{2}", "Artifact", "");
    let cards = [
        bear(),
        mana(),
        small,
        big,
        creature("t_it", "Test It", "2", text),
    ];
    let hand = ["t_mana", "t_small", "t_big", "t_it"];
    let mut t = with(&cards, &hand, &["t_it"]);
    // That's one for the mana, which costs nothing.
    t.mana(ME);
    t.play(ME, "t_big", vec![]);
    assert_eq!(t.life(ME), 21);
    t.play(ME, "t_small", vec![]);
    assert_eq!(t.life(ME), 22);
}

#[test]
fn that_player_or_that_planeswalkers_controller() {
    let text = "Test It deals 4 damage to target player or planeswalker and 1 damage to each creature that player or that planeswalker's controller controls.";
    let cards = [a("t_bear", "Bear", "1"), spell(text)];
    let mut t = Table::new(&cards, &[&["t_bear", "t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let them = magic_engine::TargetRef::Player { id: THEM };
    t.drv.pass_priority();
    t.play(ME, "t_it", vec![them]);
    assert_eq!(t.life(THEM), 16);
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (1, 0));
}

#[test]
fn both_cant_be_regenerated() {
    let text = "Destroy target creature and target enchantment. They can't be regenerated.";
    let bundle = magic_compiler::compile_bundle(&[spell(text)], vec![]).unwrap();
    let body = serde_json::to_string(&bundle.cards[0].faces[0]).unwrap();
    assert_eq!(body.matches("\"cant_be_regenerated\":true").count(), 2);
}

fn automatic(card: RawCardInput) -> bool {
    let bundle = magic_compiler::compile_bundle(&[card], vec![]).unwrap();
    bundle.cards[0].fully_supported
}

/// These once compared with the wrong thing, or only with one of two.
#[test]
fn what_isnt_understood_says_so() {
    for text in [
        "For each creature you control, you may search your library for a creature card with the same name as that creature. Put those cards onto the battlefield, then shuffle.",
        "Tap target creature and up to one other target creature. They don't untap during their controllers' next untap steps.",
        "Untap target creature and each other creature that shares a color with it. Those creatures get +2/+0 until end of turn.",
    ] {
        assert!(!automatic(spell(text)), "{text}");
    }
}
