//! "That many", "this way" and "if you do" are about what an ability has done so far, played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, PlayerId};
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

/// Everybody has a bear on the table, and it's my turn with `mine` in hand.
fn with_bears(cards: &[RawCardInput], mine: &[&str], players: usize) -> Table {
    let mut all = vec![bear()];
    all.extend(cards.iter().cloned());
    let mut hand = vec!["t_bear"];
    hand.extend(mine);
    let mut hands: Vec<&[&str]> = vec![&hand];
    hands.resize(players, &["t_bear"]);
    let mut t = Table::new(&all, &hands);
    for (turn, who) in [ME, THEM, THIRD][..players].iter().enumerate() {
        t.main(turn as u32 + 1);
        t.play(*who, "t_bear", vec![]);
    }
    t.main(players as u32 + 1);
    t
}

/// Goes on, and takes as much as it can of whatever is offered.
fn all_of_it(t: &mut Table) {
    for _ in 0..200 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let answer = |a: &Action| match a {
            Action::Answer { answer, .. } => Some(answer.clone()),
            _ => None,
        };
        let how_many = |a: &&Action| match answer(a) {
            Some(ChoiceAnswer::PickNumber { value }) => value + 1,
            Some(ChoiceAnswer::PickObject { .. } | ChoiceAnswer::YesNo { value: true }) => 1,
            _ => 0,
        };
        let a = if quiet {
            Action::PassPriority
        } else {
            // The first of the best ones.
            legal.iter().rev().max_by_key(how_many).unwrap().clone()
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends: {:?}", t.drv.decision());
}

fn cast(t: &mut Table, id: &str) {
    let object = t.in_hand(ME, id);
    let begin = t.offered(ME, object)[0].clone();
    t.drv.step(ME, begin).unwrap();
    all_of_it(t);
}

/// All of them together, not the last one's.
#[test]
fn what_everybody_lost() {
    for text in [
        "Each opponent loses 2 life. You gain life equal to the life lost this way.",
        "Test Spell deals 2 damage to each opponent. You gain life equal to the damage dealt this way.",
    ] {
        let mut t = with_bears(&[spell(text)], &["t_spell"], 3);
        cast(&mut t, "t_spell");
        assert_eq!(t.life(THIRD), 18, "{text}");
        assert_eq!(t.life(ME), 24, "{text}");
    }
}

#[test]
fn as_many_as_were_sacrificed_or_discarded() {
    let text = "Sacrifice any number of creatures. You gain that much life.";
    let mut t = with_bears(&[spell(text)], &["t_spell"], 2);
    cast(&mut t, "t_spell");
    assert_eq!(t.life(ME), 21);

    let text = "Sacrifice all creatures you control. You gain that much life.";
    let mut t = with_bears(&[spell(text)], &["t_spell"], 2);
    cast(&mut t, "t_spell");
    assert_eq!(t.life(ME), 21);

    let text =
        "Each other player discards a card. You draw a card for each card discarded this way.";
    let mut t = with_bears(&[spell(text)], &["t_spell"], 3);
    let before = t.hand(ME);
    cast(&mut t, "t_spell");
    assert_eq!(t.hand(ME), before - 1 + 2);
}

/// "Its controller": everybody for their own.
#[test]
fn everybody_for_their_own() {
    let text = "Destroy all creatures. For each creature destroyed this way, its controller creates a 1/1 white Spirit creature token.";
    let mut t = with_bears(&[spell(text)], &["t_spell"], 3);
    cast(&mut t, "t_spell");
    let tokens = [ME, THEM, THIRD].map(|p: PlayerId| t.tokens(p));
    assert_eq!(tokens, [1, 1, 1]);

    let text = "Destroy all creatures. Each player loses life equal to the number of creatures they controlled that were destroyed this way.";
    let hand = ["t_spell", "t_bear"];
    let mut t = with_bears(&[spell(text)], &hand, 2);
    t.play(ME, "t_bear", vec![]);
    cast(&mut t, "t_spell");
    assert_eq!((t.life(ME), t.life(THEM)), (18, 19));
}

/// "Each opponent" does it, not you.
#[test]
fn each_of_them_gets_one() {
    for (who, have) in [("player", [1, 1, 1]), ("opponent", [0, 1, 1])] {
        let text = format!("Each {who} creates a 1/1 white Spirit creature token.");
        let mut t = with_bears(&[spell(&text)], &["t_spell"], 3);
        cast(&mut t, "t_spell");
        assert_eq!(
            [ME, THEM, THIRD].map(|p: PlayerId| t.tokens(p)),
            have,
            "{text}"
        );
    }
}

/// Not everything that's in exile, only those, and only of that kind.
#[test]
fn only_of_that_kind() {
    let text = "{0}, Exile Test It: Exile target player's graveyard. You gain 1 life for each creature card exiled this way.";
    let it = creature("t_it", "Test It", "2", text);
    let hand = ["t_it", "t_it", "t_kill"];
    let mut t = with_bears(&[it, kill()], &hand, 2);
    for _ in 0..2 {
        t.play(ME, "t_it", vec![]);
    }
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    // The second time nothing is there to exile, and the first ones are still in exile.
    for exiles in [true, false] {
        let state = t.drv.session.state();
        let graveyard = state.player(ME).unwrap().graveyard.iter();
        let kill = t.def("t_kill");
        let creatures = graveyard.filter(|&&c| state.object(c).unwrap().card_def != kill);
        let creatures = creatures.count() as i32;
        assert_eq!(creatures > 0, exiles);
        let before = t.life(ME);
        let it = t.on_table(ME, "t_it").unwrap();
        let use_it = t.offered(ME, it).pop().unwrap();
        t.drv.step(ME, use_it).unwrap();
        let me = magic_engine::TargetRef::Player { id: ME };
        t.drv.step(ME, Action::SelectTarget { target: me }).unwrap();
        t.finish();
        assert_eq!(t.life(ME), before + creatures);
    }
}

/// What was paid for it counts, and what the ability before "when you do" did.
#[test]
fn paying_for_it_is_part_of_it() {
    let text = "Test It enters with three charge counters on it.\n{0}, Remove all charge counters from Test It: You gain that much life.";
    let it = card("t_it", "Test It", "{0}", "Artifact", text);
    let mut t = with_bears(&[it], &["t_it"], 2);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(t.life(ME), 23);

    let text = "{0}, Exile any number of cards from your graveyard: You gain X life, where X is the number of cards exiled this way.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = with_bears(&[it, kill()], &["t_it", "t_kill"], 2);
    t.play(ME, "t_it", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    let cards = t.drv.session.state().player(ME).unwrap().graveyard.len() as i32;
    let it = t.on_table(ME, "t_it").unwrap();
    let use_it = t.offered(ME, it).pop().unwrap();
    t.drv.step(ME, use_it).unwrap();
    all_of_it(&mut t);
    assert!(cards >= 2);
    assert_eq!(t.life(ME), 20 + cards);

    let text = "When Test It enters, you may exile one or more creature cards from your graveyard. When you do, you gain X life, where X is the number of cards exiled this way.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = with_bears(&[it, kill()], &["t_it", "t_kill"], 2);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    cast(&mut t, "t_it");
    assert_eq!(t.life(ME), 21);
}

/// "That many" may also be how many targets there are.
#[test]
fn up_to_that_many_targets() {
    let text = "Whenever Test It deals combat damage to a player, return up to that many target creatures that player controls to their owner's hand.";
    let it = creature("t_it", "Test It", "2", text);
    let mut t = with_bears(&[it], &["t_it"], 2);
    t.play(ME, "t_it", vec![]);
    t.main(5);
    let it = t.on_table(ME, "t_it").unwrap();
    t.attack(&[it]);
    t.block(&[]);
    while t.life(THEM) == 20 {
        t.drv.pass_priority();
    }
    let bear = object(t.on_table(THEM, "t_bear").unwrap());
    t.drv
        .step(ME, Action::SelectTarget { target: bear })
        .unwrap();
    all_of_it(&mut t);
    assert!(t.on_table(THEM, "t_bear").is_none());
}

/// In a loop everybody's answer counts for themselves.
#[test]
fn each_of_them_if_they_do() {
    let text =
        "Each player may draw a card, then each player who drew a card this way gains 5 life.";
    let mut t = with_bears(&[spell(text)], &["t_spell"], 2);
    let object = t.in_hand(ME, "t_spell");
    let begin = t.offered(ME, object)[0].clone();
    t.drv.step(ME, begin).unwrap();
    t.settle();
    // I do, they don't.
    for yes in [true, false] {
        while !matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
            t.drv.pass_priority();
        }
        let who = t.drv.session.current_actor().unwrap();
        let legal = t.drv.session.legal_actions(who);
        let said = |a: &&Action| matches!(a, Action::Answer { answer: ChoiceAnswer::YesNo { value }, .. } if *value == yes);
        let answer = legal.iter().find(said).unwrap().clone();
        t.drv.step(who, answer).unwrap();
    }
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (25, 20));
}

/// An experience counter isn't a poison counter.
#[test]
fn counters_for_players_keep_their_kind() {
    for (kind, have) in [("an experience", (0, 1)), ("a poison", (1, 0))] {
        let text = format!("You get {kind} counter.");
        let mut t = with_bears(&[spell(&text)], &["t_spell"], 2);
        cast(&mut t, "t_spell");
        let me = t.drv.session.state().player(ME).unwrap();
        assert_eq!((me.poison, me.experience), have, "{kind}");
    }
}

/// "If that creature dies this way": it, and not anything else that did.
#[test]
fn if_that_one_died() {
    let text = "Destroy target creature. If that creature dies this way, its controller creates two tokens that \
                are copies of that creature, except their power is half that creature's power and their toughness \
                is half that creature's toughness. Round up each time.";
    for (keywords, tokens) in [("", 2), ("Indestructible", 0)] {
        let mut big = creature("t_big", "Test Big", "5", keywords);
        big.toughness = Some("3".into());
        let half = card("t_half", "Test Half", "{0}", "Sorcery", text);
        let mut t = Table::new(&[half, big], &[&["t_half"], &["t_big"]]);
        t.main(2);
        t.play(THEM, "t_big", vec![]);
        t.main(3);
        let it = t.on_table(THEM, "t_big").unwrap();
        t.play(ME, "t_half", vec![object(it)]);
        let theirs = t.all(THEM, "t_big");
        let sizes: Vec<_> = theirs.iter().map(|&id| t.size(id)).collect();
        match tokens {
            0 => assert_eq!(sizes, [(5, 3)]),
            _ => assert_eq!(sizes, [(3, 2), (3, 2)]),
        }
    }
}
