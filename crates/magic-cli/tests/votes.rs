//! Voting (CR 701.38).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::ask::{Kind, open_question};
use magic_engine::{Action, ChoiceAnswer, PlayerId};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

fn spell(text: &str) -> RawCardInput {
    free("t_vote", "Sorcery", text)
}

/// Who votes, and between which words.
fn between(t: &Table) -> (PlayerId, Vec<String>) {
    match open_question(t.drv.session.state()) {
        Some(q) => match &q.kind {
            Kind::Word(all) => (q.who, all.clone()),
            other => panic!("asked {other:?}"),
        },
        None => panic!("nothing is asked: {:?}", t.drv.decision()),
    }
}

/// This player votes for the option at this place.
fn votes(t: &mut Table, who: PlayerId, index: u16) {
    assert_eq!(between(t).0, who);
    t.say(ChoiceAnswer::PickMode { index });
}

fn pick(t: &mut Table, who: PlayerId, id: magic_engine::ObjectId) {
    assert_eq!(t.drv.session.current_actor(), Some(who));
    t.say(ChoiceAnswer::PickObject { id });
}

fn three(cards: &[RawCardInput], mine: &[&str]) -> Table {
    let mut t = Table::new(cards, &[mine, &["t_bear"], &["t_bear"]]);
    t.main(4);
    t
}

const EITHER: &str = "Starting with you, each player votes for death or torture. If death gets more votes, each \
                      opponent loses 1 life. If torture gets more votes or the vote is tied, each opponent loses 4 \
                      life.";

#[test]
fn the_most_votes_decide_and_a_tie_goes_as_the_card_says() {
    for (mine, theirs, life) in [(0, 0, 19), (1, 1, 16), (0, 1, 16), (1, 0, 16)] {
        let mut t = Table::new(&[spell(EITHER), bear()], &[&["t_vote"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_vote", vec![]);
        votes(&mut t, ME, mine);
        votes(&mut t, THEM, theirs);
        assert_eq!((t.life(ME), t.life(THEM)), (20, life), "{mine} {theirs}");
    }
}

/// Everybody sees how the vote stands, unless it's secret.
#[test]
fn whoever_votes_later_knows_more() {
    let secret = "Each player secretly votes for truth or consequences, then those votes are revealed. You draw cards \
                  equal to the number of truth votes.";
    let open = spell(EITHER);
    let mut secret = spell(secret);
    secret.oracle_id = "t_secret".into();
    secret.name = "Test Secret".into();
    let mut t = three(&[open, secret, bear()], &["t_vote", "t_secret"]);
    t.play(ME, "t_vote", vec![]);
    votes(&mut t, ME, 0);
    votes(&mut t, THEM, 0);
    assert_eq!(between(&t).1, ["death (2 votes so far)", "torture"]);
    votes(&mut t, THIRD, 1);
    assert_eq!(t.life(THIRD), 19);
    t.play(ME, "t_secret", vec![]);
    let before = t.hand(ME);
    votes(&mut t, ME, 0);
    votes(&mut t, THEM, 0);
    assert_eq!(between(&t).1, ["truth", "consequences"]);
    votes(&mut t, THIRD, 0);
    assert_eq!(t.hand(ME), before + 3);
}

/// CR 701.38d: the additional vote comes right after the first, and needn't be used.
#[test]
fn one_more_vote() {
    let text = "Starting with you, each player votes for evidence or bribery. For each evidence vote, you gain 1 life. \
                For each bribery vote, create a 1/1 white Soldier creature token.";
    let more = free(
        "t_more",
        "Artifact",
        "While voting, you may vote an additional time.",
    );
    let cards = [spell(text), more, bear()];
    for (again, life, tokens) in [(1, 21, 2), (2, 21, 1)] {
        let mut t = three(&cards, &["t_vote", "t_more"]);
        t.play(ME, "t_more", vec![]);
        t.play(ME, "t_vote", vec![]);
        votes(&mut t, ME, 0);
        assert_eq!(between(&t).1.len(), 3);
        votes(&mut t, ME, again);
        votes(&mut t, THEM, 1);
        votes(&mut t, THIRD, 1);
        assert_eq!((t.life(ME), t.tokens(ME)), (life, tokens + 1));
    }
}

/// Council's Judgment: all that are tied for the most, and only what may be voted for.
#[test]
fn permanents_with_the_most_votes() {
    let text = "Starting with you, each player votes for a nonland permanent you don't control. Exile each permanent \
                with the most votes or tied for most votes.";
    let cards = [spell(text), bear()];
    let hands: [&[&str]; 3] = [
        &["t_vote", "t_vote", "t_bear"],
        &["t_bear", "t_bear"],
        &["t_bear"],
    ];
    let mut t = Table::new(&cards, &hands);
    for (turn, who) in [(2, THEM), (3, THIRD)] {
        t.main(turn);
        t.play(who, "t_bear", vec![]);
    }
    t.main(4);
    t.play(ME, "t_bear", vec![]);
    let (theirs, third) = (
        t.on_table(THEM, "t_bear").unwrap(),
        t.on_table(THIRD, "t_bear").unwrap(),
    );
    t.play(ME, "t_vote", vec![]);
    let (asked, how_many) = t.pick();
    assert_eq!((asked, how_many), (ME, 2));
    pick(&mut t, THEM, third);
    pick(&mut t, THIRD, third);
    assert_eq!(t.on_table(THIRD, "t_bear"), None);
    assert_eq!(t.on_table(THEM, "t_bear"), Some(theirs));
    assert_eq!(t.count(ME, "t_bear"), 1);
}

/// Expropriate: you choose, among what whoever voted for it owns, once for each such vote.
#[test]
fn for_each_vote_something_of_the_voter() {
    let text = "Starting with you, each player votes for time or money. For each time vote, take an extra turn after \
                this one. For each money vote, choose a permanent owned by the voter and gain control of it.";
    let mut t = Table::new(
        &[spell(text), bear()],
        &[&["t_vote"], &["t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(THIRD, "t_bear", vec![]);
    t.main(4);
    t.play(ME, "t_vote", vec![]);
    votes(&mut t, ME, 0);
    votes(&mut t, THEM, 1);
    votes(&mut t, THIRD, 0);
    let bears = t.all(THEM, "t_bear");
    pick(&mut t, ME, bears[1]);
    t.settle();
    assert_eq!((t.count(ME, "t_bear"), t.count(THEM, "t_bear")), (1, 1));
    assert_eq!(t.count(THIRD, "t_bear"), 1);
    // Two votes for time.
    for turn in [5, 6] {
        t.main(turn);
        assert_eq!(t.drv.session.state().active_player(), ME);
    }
    t.main(7);
    assert_eq!(t.drv.session.state().active_player(), THEM);
}

/// Círdan: who got votes, and who got none.
#[test]
fn players_can_be_voted_for() {
    let text = "Each player secretly votes for a player, then those votes are revealed. Each player draws a card for \
                each vote they received. Each player who received no votes loses 2 life.";
    let mut t = three(&[spell(text), bear()], &["t_vote"]);
    t.play(ME, "t_vote", vec![]);
    let hands: Vec<usize> = [ME, THEM, THIRD].map(|p| t.hand(p)).to_vec();
    for (who, for_whom) in [(ME, ME), (THEM, ME), (THIRD, THEM)] {
        assert_eq!(t.drv.session.current_actor(), Some(who));
        let question = open_question(t.drv.session.state()).unwrap();
        let Kind::Players { of, .. } = &question.kind else {
            panic!("{question:?}");
        };
        let index = of.iter().position(|p| *p == for_whom).unwrap() as u16;
        t.say(ChoiceAnswer::PickMode { index });
    }
    let drew: Vec<usize> = [ME, THEM, THIRD].map(|p| t.hand(p)).to_vec();
    assert_eq!(drew, [hands[0] + 2, hands[1] + 1, hands[2]]);
    assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), [20, 20, 18]);
}

/// Grudge Keeper and its opposite.
#[test]
fn whoever_voted_for_something_else() {
    let keeper = free(
        "t_keeper",
        "Enchantment",
        "Whenever players finish voting, each opponent who voted for a choice you didn't vote for loses 2 life.\n\
         Whenever players finish voting, each opponent who voted for a choice you voted for gains 5 life.",
    );
    let nothing = "Starting with you, each player votes for this or that. You gain 1 life.";
    let mut t = three(&[spell(nothing), keeper, bear()], &["t_vote", "t_keeper"]);
    t.play(ME, "t_keeper", vec![]);
    t.play(ME, "t_vote", vec![]);
    votes(&mut t, ME, 0);
    votes(&mut t, THEM, 1);
    votes(&mut t, THIRD, 0);
    t.finish();
    assert_eq!([ME, THEM, THIRD].map(|p| t.life(p)), [21, 18, 25]);
}

/// Selvala's Stampede.
#[test]
fn as_many_creatures_as_votes() {
    let text = "Starting with you, each player votes for wild or free. Reveal cards from the top of your library until \
                you reveal a creature card for each wild vote. Put those creature cards onto the battlefield, then \
                shuffle the rest into your library. You may put a permanent card from your hand onto the battlefield \
                for each free vote.";
    let relic = free("t_relic", "Artifact", "");
    for (theirs, relics) in [([1, 1], 2), ([0, 1], 1)] {
        let cards = [spell(text), relic.clone(), bear()];
        let mut t = three(&cards, &["t_vote", "t_relic", "t_relic", "t_relic"]);
        t.play(ME, "t_vote", vec![]);
        votes(&mut t, ME, 0);
        votes(&mut t, THEM, theirs[0]);
        votes(&mut t, THIRD, theirs[1]);
        for _ in 0..relics {
            let relic = t.in_hand(ME, "t_relic");
            pick(&mut t, ME, relic);
        }
        t.finish();
        assert_eq!(t.count(ME, "t_relic"), relics);
        let legal = t.drv.session.legal_actions(ME);
        assert!(legal.contains(&Action::PassPriority));
    }
}
