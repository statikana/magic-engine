//! What has to be given up for something to enter at all: "If this land would enter, sacrifice two
//! untapped lands instead. If you do, put this land onto the battlefield. If you don't, put it into its
//! owner's graveyard."

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, ChoiceRequest, DecisionState};
use table::*;

fn only_for(price: &str, type_line: &str) -> RawCardInput {
    let text = format!(
        "If this permanent would enter, {price} instead. If you do, put this permanent onto the battlefield. If you don't, put it into its owner's graveyard.\n{{T}}: Add one mana of any color."
    );
    card("t_it", "Test It", "{0}", type_line, &text)
}

fn table(price: &str) -> Table {
    let it = only_for(price, "Artifact");
    let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "");
    let land = card("t_land", "Forest", "", "Basic Land — Forest", "");
    let mine = ["t_it", "t_it", "t_rock", "t_rock", "t_land", "t_land"];
    let mut t = Table::new(&[it, rock, land], &[&mine, &["t_rock"]]);
    t.main(1);
    t
}

fn answers(t: &Table) -> Vec<ChoiceAnswer> {
    let answer = |a| match a {
        Action::Answer { answer, .. } => Some(answer),
        _ => None,
    };
    t.drv
        .session
        .legal_actions(ME)
        .into_iter()
        .filter_map(answer)
        .collect()
}

/// How many have to be picked.
fn least(t: &Table) -> u16 {
    match t.drv.session.state().decision() {
        DecisionState::Prompt {
            request: ChoiceRequest::ChooseObjects { min, .. },
        } => *min,
        other => panic!("{other:?}"),
    }
}

/// It's gone without ever having been there, when there's nothing to pay with.
#[test]
fn sacrificed_for_it() {
    let mut t = table("sacrifice two artifacts");
    t.play(ME, "t_rock", vec![]);
    t.play(ME, "t_it", vec![]);
    assert!(t.on_table(ME, "t_it").is_none() && t.in_graveyard(ME, "t_it").is_some());
    assert!(t.on_table(ME, "t_rock").is_some(), "one isn't two");

    t.play(ME, "t_rock", vec![]);
    t.cast(ME, "t_it", vec![]);
    t.settle();
    for left in [2, 1] {
        let all = answers(&t);
        assert_eq!(all.len(), left, "{all:?}");
        assert_eq!(least(&t), 1);
        t.say(all[0].clone());
    }
    t.finish();
    assert!(t.on_table(ME, "t_it").is_some());
    assert_eq!((t.on_table(ME, "t_rock"), t.count(ME, "t_rock")), (None, 0));
}

/// "You may discard a land card instead."
#[test]
fn discarded_for_it() {
    let mut t = table("you may discard a land card");
    t.cast(ME, "t_it", vec![]);
    t.settle();
    assert!(answers(&t).contains(&ChoiceAnswer::DonePicking));
    assert_eq!(least(&t), 0);
    t.say(ChoiceAnswer::DonePicking);
    t.finish();
    assert!(t.on_table(ME, "t_it").is_none() && t.in_graveyard(ME, "t_it").is_some());

    t.cast(ME, "t_it", vec![]);
    t.settle();
    let land = t.in_hand(ME, "t_land");
    t.say(ChoiceAnswer::PickObject { id: land });
    t.finish();
    assert!(t.on_table(ME, "t_it").is_some() && t.in_graveyard(ME, "t_land").is_some());
}

/// "If this card is in your opening hand and you're not the starting player, you may begin the game with
/// it on the battlefield with a luck counter on it. If you do, exile a card from your hand."
#[test]
fn from_the_opening_hand() {
    let text = "If this card is in your opening hand and you're not the starting player, you may begin the game with Test Cavern on the battlefield with a luck counter on it. If you do, exile a card from your hand.\n{T}: Add {C}.";
    let it = card("t_cavern", "Test Cavern", "", "Land", text);
    let hand = ["t_cavern", "t_bear", "t_bear"];
    let mut t = Table::new(&[it, bear()], &[&hand, &hand]);
    // The one who starts isn't asked.
    let answer = |t: &Table, who| {
        let all = t.drv.session.legal_actions(who).into_iter();
        all.filter(|a| matches!(a, Action::Answer { .. }))
            .collect::<Vec<_>>()
    };
    assert_eq!(answer(&t, ME), []);
    let before = t.hand(THEM);
    let asked = answer(&t, THEM);
    let yes = |a: &&Action| {
        matches!(
            a,
            Action::Answer {
                answer: ChoiceAnswer::YesNo { value: true },
                ..
            }
        )
    };
    let yes = asked.iter().find(yes).expect("asked").clone();
    t.drv.step(THEM, yes).unwrap();
    let cards = answer(&t, THEM);
    assert_eq!(
        cards.len(),
        before - 1,
        "any of the others, and one has to go"
    );
    t.drv.step(THEM, cards[0].clone()).unwrap();
    assert_eq!(t.hand(THEM), before - 2);
    t.main(1);
    let there = t.on_table(THEM, "t_cavern").expect("there from the start");
    let state = t.drv.session.state();
    let luck = state.db().counter_id("luck").unwrap();
    assert_eq!(state.counter_count(there, luck), 1);
}
