//! Keywords that cards get while they're in a hand or a graveyard ("each creature card in your graveyard
//! has unearth"), and what may be cast from there or from exile, with which mana.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ObjectId, PlayerId, TargetRef};
use magic_ir::Zone;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn costs(id: &str, cost: &str, type_line: &str, text: &str) -> RawCardInput {
    RawCardInput {
        mana_cost: cost.into(),
        ..free(id, type_line, text)
    }
}

fn face(who: PlayerId) -> TargetRef {
    TargetRef::Player { id: who }
}

/// "You gain 3 life" for nothing, and something that puts it into the graveyard.
fn gain() -> RawCardInput {
    free("t_gain", "Sorcery", "You gain 3 life.")
}

fn begin(t: &mut Table, of: ObjectId) {
    let all = t.offered(ME, of);
    let first = all.first().expect("something to do with it").clone();
    t.drv.step(ME, first).unwrap();
}

fn zone(t: &Table, id: &str) -> Vec<Zone> {
    let state = t.drv.session.state();
    let me = state.player(ME).unwrap();
    let all = me.graveyard.iter().chain(&me.exile).chain(&me.battlefield);
    let mine = all.filter(|&&o| state.object(o).unwrap().card_def == t.def(id));
    mine.map(|&o| state.object(o).unwrap().zone).collect()
}

#[test]
fn flashback_for_a_turn() {
    let gives = free(
        "t_gives",
        "Instant",
        "Target instant or sorcery card in your graveyard gains flashback until end of turn. The flashback cost is equal to its mana cost.",
    );
    let mut t = Table::new(
        &[bear(), gain(), gives],
        &[&["t_gain", "t_gives"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_gain", vec![]);
    let gone = t.in_graveyard(ME, "t_gain").unwrap();
    assert!(t.offered(ME, gone).is_empty());
    t.play(ME, "t_gives", vec![object(gone)]);
    assert_eq!(t.offered(ME, gone).len(), 1);
    begin(&mut t, gone);
    t.finish();
    assert_eq!(t.life(ME), 26);
    assert_eq!(zone(&t, "t_gain"), [Zone::Exile]);

    t.play(ME, "t_gain", vec![]);
    let gone = t.in_graveyard(ME, "t_gain").unwrap();
    t.play(ME, "t_gives", vec![object(gone)]);
    t.main(3);
    assert!(t.offered(ME, gone).is_empty());
}

#[test]
fn escape_from_a_permanent() {
    let breach = free(
        "t_breach",
        "Enchantment",
        "Each nonland card in your graveyard has escape. The escape cost is equal to the card's mana cost plus exile three other cards from your graveyard.",
    );
    let mill = free("t_mill", "Sorcery", "Mill two cards.");
    let hand: &[&str] = &["t_gain", "t_breach", "t_mill"];
    let mut t = Table::new(&[bear(), gain(), breach, mill], &[hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_breach", vec![]);
    t.play(ME, "t_gain", vec![]);
    let one = t.in_graveyard(ME, "t_gain").unwrap();
    assert!(t.offered(ME, one).is_empty(), "no others");
    t.play(ME, "t_mill", vec![]);
    begin(&mut t, one);
    t.finish();
    let me = t.drv.session.state().player(ME).unwrap();
    assert_eq!((me.life, me.exile.len()), (26, 3));
    // It's not exiled itself, unlike with flashback.
    assert!(zone(&t, "t_gain").contains(&Zone::Graveyard));
}

#[test]
fn jump_start_and_retrace() {
    for (keyword, comes_back) in [("jump-start", false), ("retrace", true)] {
        let gives = free(
            "t_gives",
            "Enchantment",
            &format!("Instant and sorcery cards in your graveyard have {keyword}."),
        );
        let land = card("t_land", "Test Land", "", "Basic Land — Swamp", "");
        let mut t = Table::new(
            &[bear(), gain(), gives, land],
            &[&["t_gain", "t_gives", "t_land"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_gain", vec![]);
        let gone = t.in_graveyard(ME, "t_gain").unwrap();
        assert!(t.offered(ME, gone).is_empty());
        t.play(ME, "t_gives", vec![]);
        let hand = t.hand(ME);
        begin(&mut t, gone);
        t.finish();
        assert_eq!((t.life(ME), t.hand(ME)), (26, hand - 1), "{keyword}");
        let back = zone(&t, "t_gain").contains(&Zone::Exile);
        assert_eq!(back, !comes_back, "{keyword}");
    }
}

#[test]
fn unearth_goes_on_without_what_gave_it() {
    let gives = free(
        "t_gives",
        "Enchantment",
        "Each creature card in your graveyard has unearth {0}.",
    );
    let mut t = Table::new(
        &[bear(), kill(), shatter(), gives],
        &[&["t_bear", "t_kill", "t_shatter", "t_gives"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    t.play(ME, "t_gives", vec![]);
    let gone = t.in_graveyard(ME, "t_bear").unwrap();
    t.activate(ME, gone, &[]);
    let gives = t.on_table(ME, "t_gives").unwrap();
    t.play(ME, "t_shatter", vec![object(gives)]);
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 1, "it was on the stack already");
    t.main(2);
    assert_eq!(t.count(ME, "t_bear"), 0, "exiled at the end of the turn");
    assert!(t.in_graveyard(ME, "t_bear").is_none());
}

#[test]
fn cycling_and_scavenge() {
    let cycle = free(
        "t_cycle",
        "Enchantment",
        "Each creature card in your hand has cycling {0}.\nWhenever you cycle a card, you gain 1 life.",
    );
    let scavenge = free(
        "t_scavenge",
        "Enchantment",
        "Each creature card in your graveyard has scavenge. The scavenge cost is equal to its mana cost.",
    );
    let mut t = Table::new(
        &[bear(), cycle, scavenge],
        &[&["t_bear", "t_cycle", "t_scavenge"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_cycle", vec![]);
    t.play(ME, "t_scavenge", vec![]);
    t.play(ME, "t_bear", vec![]);
    let hand = t.hand(ME);
    let card = t.in_hand(ME, "t_bear");
    t.activate(ME, card, &[]);
    t.finish();
    assert_eq!((t.hand(ME), t.life(ME)), (hand, 21));
    let gone = t.in_graveyard(ME, "t_bear").unwrap();
    let on = t.on_table(ME, "t_bear").unwrap();
    t.activate(ME, gone, &[object(on)]);
    t.finish();
    assert_eq!(t.size(on), (4, 4));
    assert_eq!(
        zone(&t, "t_bear")
            .iter()
            .filter(|z| **z == Zone::Exile)
            .count(),
        1
    );
}

#[test]
fn a_card_without_a_mana_cost_has_no_price_equal_to_it() {
    let vision = RawCardInput {
        mana_cost: String::new(),
        ..free("t_vision", "Sorcery", "Suspend 4—{B}\nYou gain 3 life.")
    };
    let gives = free(
        "t_gives",
        "Enchantment",
        "Instant and sorcery cards in your hand have miracle {0}.\nEach instant and sorcery card in your graveyard has flashback. The flashback cost is equal to its mana cost.",
    );
    let discard = free("t_discard", "Artifact", "Discard a card: You gain 1 life.");
    let mut t = Table::new(
        &[bear(), vision, gives, discard],
        &[&["t_vision", "t_gives", "t_discard"], &["t_bear"]],
    );
    t.main(1);
    let casts = |t: &Table, id| {
        let all = t.offered(ME, id);
        all.iter().any(|a| matches!(a, Action::BeginCast { .. }))
    };
    let card = t.in_hand(ME, "t_vision");
    assert!(!casts(&t, card), "from the hand");
    t.play(ME, "t_gives", vec![]);
    t.play(ME, "t_discard", vec![]);
    let from = t.on_table(ME, "t_discard").unwrap();
    t.activate(ME, from, &[]);
    t.finish();
    for id in ["t_vision", "t_gives", "t_discard"] {
        if let Some(gone) = t.in_graveyard(ME, id) {
            assert!(!casts(&t, gone), "{id}");
        }
    }
}

#[test]
fn any_mana_for_what_was_exiled() {
    for (text, lets) in [
        (
            "Exile target creature. You may cast that card for as long as it remains exiled.",
            false,
        ),
        (
            "Exile target creature. You may cast that card for as long as it remains exiled, and mana of any type can be spent to cast that spell.",
            true,
        ),
        (
            "Exile target creature. You may cast that card this turn, and you may spend mana as though it were mana of any color to cast that spell.",
            true,
        ),
        (
            "Exile target creature. You may cast that card for as long as it remains exiled. Mana of any type can be spent to cast spells this way.",
            true,
        ),
    ] {
        let blue = RawCardInput {
            power: Some("5".into()),
            toughness: Some("5".into()),
            ..costs("t_blue", "{U}{U}", "Creature — Beast", "")
        };
        let theirs = free(
            "t_put",
            "Instant",
            "Put a creature card from your hand onto the battlefield.",
        );
        let mut t = Table::new(
            &[
                bear(),
                blue,
                theirs,
                mana(),
                free("t_take", "Sorcery", text),
            ],
            &[&["t_take", "t_mana"], &["t_blue", "t_put"]],
        );
        t.main(1);
        t.drv.pass_priority();
        t.play(THEM, "t_put", vec![]);
        t.finish();
        t.main(3);
        let it = t.on_table(THEM, "t_blue").unwrap();
        t.play(ME, "t_take", vec![object(it)]);
        t.mana(ME);
        let state = t.drv.session.state();
        let gone = state.player(THEM).unwrap().exile[0];
        assert_eq!(!t.offered(ME, gone).is_empty(), lets, "{text}");
        if lets {
            begin(&mut t, gone);
            t.finish();
            assert_eq!(t.count(ME, "t_blue"), 1, "{text}");
        }
    }
}

#[test]
fn cast_from_the_graveyard_this_turn() {
    let lets = free(
        "t_lets",
        "Sorcery",
        "You may cast Zombie spells from your graveyard this turn.",
    );
    let zombie = free("t_zombie", "Creature — Zombie", "");
    let mut t = Table::new(
        &[bear(), kill(), zombie, lets],
        &[&["t_zombie", "t_bear", "t_kill", "t_lets"], &["t_bear"]],
    );
    t.main(1);
    for id in ["t_zombie", "t_bear"] {
        t.play(ME, id, vec![]);
        let it = t.on_table(ME, id).unwrap();
        t.play(ME, "t_kill", vec![object(it)]);
    }
    let zombie = t.in_graveyard(ME, "t_zombie").unwrap();
    let bear = t.in_graveyard(ME, "t_bear").unwrap();
    assert!(t.offered(ME, zombie).is_empty());
    t.play(ME, "t_lets", vec![]);
    assert!(t.offered(ME, bear).is_empty());
    begin(&mut t, zombie);
    t.finish();
    assert_eq!(t.count(ME, "t_zombie"), 1);
    let _ = face(THEM);
}

/// Court of Locthwain: the card it exiled can be cast for its price from now on, and one of all it
/// exiled for nothing this turn. One way doesn't take the other away.
#[test]
fn two_ways_to_cast_what_was_exiled() {
    let it = free(
        "t_it",
        "Artifact",
        "{0}: Exile the top card of your library. You may play that card for as long as it remains exiled.\n\
         {T}: Until end of turn, you may cast a spell from among cards exiled with Test t_it without paying its mana cost.",
    );
    let dear = costs("t_dear", "{1}", "Sorcery", "You gain 3 life.");
    let mut t = Table::new(
        &[it, dear, mana()],
        &[&["t_it", "t_mana", "t_dear"], &["t_dear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    let exiled = |t: &Table| -> Vec<ObjectId> {
        let state = t.drv.session.state();
        let all = state.player(ME).unwrap().exile.iter().copied();
        all.filter(|&o| state.object(o).unwrap().card_def == t.def("t_dear"))
            .collect()
    };
    for _ in 0..30 {
        if exiled(&t).len() >= 2 {
            break;
        }
        let first = t.offered(ME, it)[0].clone();
        t.drv.step(ME, first).unwrap();
        t.finish();
    }
    let [one, other] = exiled(&t)[..] else {
        unreachable!()
    };
    assert!(t.offered(ME, one).is_empty(), "there's no mana");
    let tap = t.offered(ME, it).pop().unwrap();
    t.drv.step(ME, tap).unwrap();
    t.finish();
    assert_eq!(t.offered(ME, other).len(), 1);
    begin(&mut t, one);
    t.finish();
    assert_eq!(t.life(ME), 23);
    assert!(t.offered(ME, other).is_empty(), "only one for nothing");
    t.mana(ME);
    assert_eq!(
        t.offered(ME, other).len(),
        1,
        "it's still there to be paid for"
    );
}
