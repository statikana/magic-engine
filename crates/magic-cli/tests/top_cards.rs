//! What's done with the top cards of a library: all of a kind taken, one of them chosen to be played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ObjectId};
use table::*;

fn sorcery(text: &str) -> RawCardInput {
    card("t_top", "Test Top", "{0}", "Sorcery", text)
}

fn table(text: &str) -> Table {
    let hands: [&[&str]; 2] = [&["t_top", "t_away", "t_bear"], &["t_bear"]];
    let away = "Exile the top three cards of your library.";
    let away = card("t_away", "Test Away", "{0}", "Sorcery", away);
    let bear = RawCardInput {
        mana_cost: "{0}".into(),
        ..bear()
    };
    let mut t = Table::new(&[sorcery(text), away, bear], &hands);
    t.main(1);
    t
}

fn bears(t: &Table, among: &[ObjectId]) -> usize {
    let state = t.drv.session.state();
    let bear = Some(t.def("t_bear"));
    let is = |id: &&ObjectId| state.object(**id).map(|o| o.card_def) == bear;
    among.iter().filter(is).count()
}

/// Bears in the library, other cards in it, bears in the hand, and cards in the graveyard.
fn mine(t: &Table) -> [usize; 4] {
    let me = &t.drv.session.state().players()[0];
    let library = me.library.to_vec();
    let hand = me.hand.to_vec();
    let b = bears(t, &library);
    [b, library.len() - b, bears(t, &hand), me.graveyard.len()]
}

#[test]
fn all_of_a_kind_go_to_your_hand() {
    let mut t = table(
        "Reveal the top six cards of your library. Put all creature cards revealed this way into your \
         hand and the rest into your graveyard.",
    );
    let before = mine(&t);
    t.play(ME, "t_top", vec![]);
    let after = mine(&t);
    let (creatures, others) = (before[0] - after[0], before[1] - after[1]);
    assert_eq!(creatures + others, 6);
    assert!(creatures > 0 && others > 0);
    assert_eq!(after[2], before[2] + creatures);
    assert_eq!(after[3], before[3] + others + 1);
}

/// Only those, whatever else is in exile.
#[test]
fn what_was_exiled_this_way_enters() {
    let mut t = table(
        "Exile the top three cards of your library. Put all creature cards exiled this way onto the \
         battlefield.",
    );
    t.play(ME, "t_away", vec![]);
    let there = t.drv.session.state().player(ME).unwrap().exile.to_vec();
    assert!(bears(&t, &there) > 0);
    let before = mine(&t);
    t.play(ME, "t_top", vec![]);
    let creatures = before[0] - mine(&t)[0];
    assert!(creatures > 0);
    assert_eq!(t.count(ME, "t_bear"), creatures);
}

/// All of them are exiled, and only the chosen one may be played.
#[test]
fn one_of_them_may_be_played() {
    let mut t = table(
        "Exile the top three cards of your library. Choose one of them. Until the end of your next \
         turn, you may play that card.",
    );
    t.play(ME, "t_top", vec![]);
    let (who, n) = t.pick();
    assert_eq!((who, n), (ME, 3));
    let exile = t.drv.session.state().player(ME).unwrap().exile.to_vec();
    assert_eq!(exile.len(), 3);
    let may = exile.iter().filter(|&&id| {
        t.offered(ME, id)
            .iter()
            .any(|a| matches!(a, Action::BeginCast { .. } | Action::PlayLand { .. }))
    });
    assert_eq!(may.count(), 1);
}

/// "If you do" and "unless" are both asked.
#[test]
fn if_you_do_and_only_then() {
    let text = "When ~ enters, you may sacrifice another creature. If you do, draw two cards, then draw \
                another card if the sacrificed creature was legendary.";
    for (legend, drawn) in [(false, 2), (true, 3)] {
        let asks = RawCardInput {
            mana_cost: "{0}".into(),
            ..creature("t_asks", "Test Asks", "2", text)
        };
        let food = RawCardInput {
            mana_cost: "{0}".into(),
            type_line: if legend {
                "Legendary Creature — Bear".into()
            } else {
                "Creature — Bear".into()
            },
            ..creature("t_food", "Test Food", "1", "")
        };
        let hands: [&[&str]; 2] = [&["t_asks", "t_food"], &["t_bear"]];
        let mut t = Table::new(&[asks, food, bear()], &hands);
        t.main(1);
        t.play(ME, "t_food", vec![]);
        let before = t.hand(ME);
        t.play(ME, "t_asks", vec![]);
        t.finish();
        assert!(t.on_table(ME, "t_food").is_none());
        assert_eq!(t.hand(ME), before - 1 + drawn);
    }
}
