//! Several things that happen at the same time, and tokens that are gone.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{ChoiceAnswer, DecisionState};
use magic_ir::Zone;
use table::*;

fn free(id: &str, name: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, name, "{0}", type_line, text)
}

fn sweep() -> RawCardInput {
    free("t_sweep", "Test Sweep", "Sorcery", "Destroy all creatures.")
}

fn dawn() -> RawCardInput {
    let text = "Return all creature cards from your graveyard to the battlefield.";
    free("t_dawn", "Test Dawn", "Sorcery", text)
}

/// Two of these come back from the graveyard at once. How much life that brings.
fn two_come_back(text: &str) -> i32 {
    let it = creature("t_it", "Test It", "2", text);
    let hand = ["t_it", "t_it", "t_sweep", "t_dawn"];
    let mut t = Table::new(&[it, sweep(), dawn(), bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_it", vec![]);
    t.finish();
    t.play(ME, "t_sweep", vec![]);
    t.finish();
    assert_eq!(t.count(ME, "t_it"), 0);
    let before = t.life(ME);
    t.play(ME, "t_dawn", vec![]);
    t.finish();
    assert_eq!(t.count(ME, "t_it"), 2);
    t.life(ME) - before
}

/// CR 603.6a: what enters is seen by what enters with it.
#[test]
fn they_see_each_other() {
    let each = "Whenever another creature you control enters, you gain 1 life.";
    assert_eq!(two_come_back(each), 2);
    let all = "Whenever a creature you control enters, you gain 1 life.";
    assert_eq!(two_come_back(all), 4);
}

/// CR 603.2c: once for all of them.
#[test]
fn one_or_more_enter() {
    let text = "Whenever one or more other creatures you control enter, you gain 1 life.";
    assert_eq!(two_come_back(text), 2);
}

/// The counters they came with, too (CR 122.6).
#[test]
fn they_see_each_others_counters() {
    let text = "This creature enters with a +1/+1 counter on it.\n\
                Whenever one or more +1/+1 counters are put on a creature you control, you gain 1 \
                life.";
    assert_eq!(two_come_back(text), 4);
}

/// CR 603.4: "if you control another one" is true for both of them.
#[test]
fn lands_found_together_count_each_other() {
    let volcano = free(
        "t_volcano",
        "Test Volcano",
        "Enchantment",
        "Whenever a Mountain you control enters, if you control at least one other Mountain, you \
         gain 1 life.",
    );
    let search = free(
        "t_search",
        "Test Search",
        "Sorcery",
        "Search your library for up to two Mountain cards, put them onto the battlefield, then \
         shuffle.",
    );
    let mountain = card("t_mountain", "Mountain", "", "Basic Land — Mountain", "");
    let hand = [
        "t_volcano",
        "t_search",
        "t_mountain",
        "t_mountain",
        "t_mountain",
    ];
    let cards = [volcano, search, mountain, bear()];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_volcano", vec![]);
    t.play(ME, "t_search", vec![]);
    t.finish();
    assert_eq!((t.count(ME, "t_mountain"), t.life(ME)), (2, 22));
}

/// "One or more cards" is once for all that go there, also when they were only looked at.
#[test]
fn the_rest_goes_to_the_graveyard_at_once() {
    for text in [
        "Look at the top four cards of your library. Put one of them into your hand and the rest \
         into your graveyard.",
        "Mill three cards.",
    ] {
        let watch = free(
            "t_watch",
            "Test Watch",
            "Enchantment",
            "Whenever one or more cards are put into your graveyard from your library, you gain 1 \
             life.",
        );
        let look = free("t_look", "Test Look", "Sorcery", text);
        let mut t = Table::new(
            &[watch, look, bear()],
            &[&["t_watch", "t_look"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_watch", vec![]);
        let before = t.life(ME);
        t.play(ME, "t_look", vec![]);
        t.finish();
        assert_eq!(t.life(ME) - before, 1, "{text}");
    }
}

/// CR 111.8: a token that has left doesn't come back. A card does.
#[test]
fn a_token_stays_away() {
    let make = free(
        "t_make",
        "Test Make",
        "Sorcery",
        "Create a 1/1 white Soldier creature token.",
    );
    let blink = free(
        "t_blink",
        "Test Blink",
        "Instant",
        "Exile target creature you control, then return that card to the battlefield under your \
         control.",
    );
    let hand = ["t_make", "t_blink", "t_blink", "t_bear"];
    let mut t = Table::new(&[make, blink, bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_make", vec![]);
    assert_eq!(t.tokens(ME), 1);
    let state = t.drv.session.state();
    let mine = &state.player(ME).unwrap().battlefield;
    let token = *mine
        .iter()
        .find(|&&o| state.object(o).unwrap().is_token())
        .unwrap();
    t.play(ME, "t_blink", vec![object(token)]);
    assert_eq!(t.tokens(ME), 0);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_blink", vec![object(bear)]);
    let again = t.on_table(ME, "t_bear").unwrap();
    assert_ne!(bear, again);
}

/// CR 702.133a: a card is discarded on top of the mana cost, and it's exiled afterwards.
#[test]
fn jump_start_costs_a_card() {
    let it = free("t_it", "Test It", "Sorcery", "You gain 1 life.\nJump-start");
    let empty = free("t_empty", "Test Empty", "Sorcery", "Discard your hand.");
    let hand = ["t_it", "t_bear", "t_empty"];
    let mut t = Table::new(&[it, empty, bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    let way = t.offered(ME, it).first().expect("cast it again").clone();
    let before = t.hand(ME);
    t.drv.step(ME, way).unwrap();
    let card = t.in_hand(ME, "t_bear");
    assert!(!matches!(t.drv.decision(), DecisionState::Priority));
    t.say(ChoiceAnswer::PickObject { id: card });
    t.finish();
    assert_eq!((t.life(ME), t.hand(ME)), (22, before - 1));
    assert!(t.in_graveyard(ME, "t_bear").is_some());
    let state = t.drv.session.state();
    let gone = |o: &&magic_engine::ObjectId| state.object(**o).unwrap().zone == Zone::Exile;
    assert_eq!(
        state.player(ME).unwrap().exile.iter().filter(gone).count(),
        1
    );

    // Without a card in hand it can't be cast.
    let it = free("t_it", "Test It", "Sorcery", "You gain 1 life.\nJump-start");
    let empty = free("t_empty", "Test Empty", "Sorcery", "Discard your hand.");
    let mut t = Table::new(&[it, empty, bear()], &[&["t_it", "t_empty"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_empty", vec![]);
    assert_eq!(t.hand(ME), 0);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    assert!(t.offered(ME, it).is_empty());
}
