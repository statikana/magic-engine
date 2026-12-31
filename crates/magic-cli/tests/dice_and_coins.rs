//! Rolling dice and flipping coins (CR 705 and 706). What comes up isn't known here, so every test
//! compares what happened with what was rolled.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    let mut it = card(id, &format!("Test {id}"), "{0}", type_line, text);
    if type_line.contains("Creature") {
        it.power = Some("3".into());
        it.toughness = Some("3".into());
    }
    it
}

/// Counts what is rolled, and how often.
fn watcher() -> RawCardInput {
    free(
        "t_watch",
        "Artifact",
        "Whenever you roll one or more dice, put a number of charge counters on this artifact equal to the result.\n\
         Whenever you roll one or more dice, put a study counter on this artifact.\n\
         Whenever you roll a die, put an oil counter on this artifact.\n\
         Whenever you win a coin flip, put a lore counter on this artifact.\n\
         Whenever you lose a coin flip, put a fuse counter on this artifact.",
    )
}

/// One of me, the watcher on the table, and this many of a card in my hand.
fn with(cards: &[RawCardInput], id: &str, n: usize) -> Table {
    let mut hand = vec!["t_watch"];
    hand.extend(vec![id; n]);
    let mut all = vec![watcher(), bear()];
    all.extend_from_slice(cards);
    let mut t = Table::new(&all, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_watch", vec![]);
    t
}

fn counters(t: &Table, kind: &str) -> i32 {
    let watch = t.on_table(ME, "t_watch").unwrap();
    let kind = t.drv.session.state().db().counter_id(kind).unwrap();
    t.drv.session.state().counter_count(watch, kind) as i32
}

#[test]
fn the_result_is_what_was_rolled() {
    let text = "Roll a d20. You gain life equal to the result.";
    let mut t = with(&[free("t_roll", "Sorcery", text)], "t_roll", 6);
    let mut seen = std::collections::BTreeSet::new();
    let mut before = (20, 0);
    for _ in 0..6 {
        t.play(ME, "t_roll", vec![]);
        t.finish();
        let now = (t.life(ME), counters(&t, "charge"));
        let rolled = now.1 - before.1;
        assert!((1..=20).contains(&rolled));
        assert_eq!(now.0 - before.0, rolled);
        seen.insert(rolled);
        before = now;
    }
    assert!(seen.len() > 2, "{seen:?}");
}

/// CR 706.3: only the row with the result happens, with everything it says.
#[test]
fn one_row_of_the_table() {
    let text = "Roll a d20 and add the number of creatures you control.\n\
                1—9 | You gain 1 life and draw a card.\n\
                10—19 | Oh no! — You lose 1 life.\n\
                20+ | Create two 1/1 white Soldier creature tokens. Create one of those tokens.";
    let mut t = with(&[free("t_table", "Sorcery", text)], "t_table", 12);
    let mut rows = [0; 3];
    for _ in 0..12 {
        let before = (t.life(ME), counters(&t, "charge"), t.tokens(ME));
        t.play(ME, "t_table", vec![]);
        t.finish();
        let result = counters(&t, "charge") - before.1;
        let row = match result {
            ..=9 => 0,
            10..=19 => 1,
            20.. => 2,
        };
        rows[row] += 1;
        assert_eq!(t.life(ME) - before.0, [1, -1, 0][row], "{result}");
        assert_eq!(t.tokens(ME) - before.2, [0, 0, 3][row], "{result}");
    }
    assert!(rows[0] > 0 && rows[1] > 0, "{rows:?}");
}

/// Several at once are one roll of one or more dice, and as many of "a die".
#[test]
fn several_dice_at_once() {
    let text = "Roll three six-sided dice. Create a 1/1 white Soldier creature token for each even result. \
                For each odd result, you gain 1 life.";
    let mut t = with(&[free("t_three", "Sorcery", text)], "t_three", 1);
    t.play(ME, "t_three", vec![]);
    t.finish();
    assert_eq!(counters(&t, "study"), 1);
    assert_eq!(counters(&t, "oil"), 3);
    assert!((3..=18).contains(&counters(&t, "charge")));
    assert_eq!(t.tokens(ME) as i32 + t.life(ME) - 20, 3);
}

/// CR 706.6: the roll that's ignored never happened.
#[test]
fn one_more_die_and_the_lowest_ignored() {
    let lucky = free(
        "t_roll",
        "Artifact",
        "If you would roll one or more dice, instead roll that many dice plus one and ignore the lowest roll.\n\
         {0}: Roll a d6. You gain life equal to the result.",
    );
    let mut t = with(&[lucky], "t_roll", 2);
    t.play(ME, "t_roll", vec![]);
    t.play(ME, "t_roll", vec![]);
    let it = t.on_table(ME, "t_roll").unwrap();
    for _ in 0..30 {
        t.activate(ME, it, &[]);
        t.finish();
    }
    assert_eq!(counters(&t, "oil"), 30);
    let sum = t.life(ME) - 20;
    assert_eq!(counters(&t, "charge"), sum);
    // The highest of three is 4.96 on average, one die 3.5.
    assert!(sum > 130, "{sum}");
}

#[test]
fn a_flip_is_won_or_lost() {
    let text = "Flip a coin. If you win the flip, you gain 1 life. If you lose the flip, create a 1/1 white Soldier creature token.";
    let mut t = with(&[free("t_flip", "Sorcery", text)], "t_flip", 12);
    for _ in 0..12 {
        t.play(ME, "t_flip", vec![]);
        t.finish();
    }
    let (won, lost) = (t.life(ME) - 20, t.tokens(ME) as i32);
    assert_eq!(won + lost, 12);
    assert!(won > 0 && lost > 0);
    assert_eq!((counters(&t, "lore"), counters(&t, "fuse")), (won, lost));
}

#[test]
fn until_you_lose() {
    let text = "Flip a coin until you lose a flip. You gain 1 life for each flip you won.";
    let mut t = with(&[free("t_flip", "Sorcery", text)], "t_flip", 8);
    for _ in 0..8 {
        t.play(ME, "t_flip", vec![]);
        t.finish();
    }
    assert_eq!(counters(&t, "fuse"), 8);
    assert_eq!(counters(&t, "lore"), t.life(ME) - 20);
    assert!(t.life(ME) > 20);
}

/// Two coins that come up differently: whoever flips says which one counts.
#[test]
fn two_coins_and_one_ignored() {
    let thumb = free(
        "t_thumb",
        "Artifact",
        "If you would flip a coin, instead flip two coins and ignore one.\n{0}: Flip a coin.",
    );
    let mut t = with(&[thumb], "t_thumb", 1);
    t.play(ME, "t_thumb", vec![]);
    let it = t.on_table(ME, "t_thumb").unwrap();
    let mut asked = 0;
    for _ in 0..200 {
        t.activate(ME, it, &[]);
        loop {
            let quiet = matches!(t.drv.decision(), DecisionState::Priority);
            if quiet && t.drv.session.state().stack().is_empty() {
                break;
            }
            if quiet {
                t.drv.pass_priority();
            } else {
                asked += 1;
                t.say(ChoiceAnswer::YesNo { value: true });
            }
        }
    }
    let (won, lost) = (counters(&t, "lore"), counters(&t, "fuse"));
    assert_eq!(won + lost, 200);
    assert!(
        (70..130).contains(&asked) && (30..70).contains(&lost),
        "{asked} {won} {lost}"
    );
}

/// Also as somebody else, who then does what comes of it.
#[test]
fn who_casts_flips() {
    let chaos = free(
        "t_flip",
        "Enchantment",
        "Whenever a player casts a spell, that player flips a coin. If they lose the flip, counter that spell.",
    );
    let me = ["t_watch", "t_flip"];
    let them = ["t_bear"; 6];
    let mut t = Table::new(&[watcher(), bear(), chaos], &[&me, &them]);
    t.main(1);
    t.play(ME, "t_watch", vec![]);
    t.play(ME, "t_flip", vec![]);
    t.main(2);
    for _ in 0..6 {
        t.play(THEM, "t_bear", vec![]);
        t.finish();
    }
    let bears = t.count(THEM, "t_bear");
    assert!((1..6).contains(&bears), "{bears}");
    assert_eq!(
        counters(&t, "lore") + counters(&t, "fuse"),
        0,
        "not my flips"
    );
}

/// "When you do" is about the roll, also with a target chosen only then.
#[test]
fn when_you_do() {
    let text =
        "Roll a d6. When you do, put X +1/+1 counters on target creature, where X is the result.";
    let mut t = with(&[free("t_roll", "Sorcery", text)], "t_roll", 1);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.main(3);
    t.play(ME, "t_roll", vec![]);
    t.settle();
    t.finish();
    assert_eq!(t.size(bear).0 - 2, counters(&t, "charge"));
}

/// A mana ability that rolls, too (CR 605.1a).
#[test]
fn a_roll_for_mana() {
    let rock = free("t_rock", "Artifact", "{T}: Add {G}. Roll a d20.");
    let mut t = with(&[rock], "t_rock", 1);
    t.play(ME, "t_rock", vec![]);
    let rock = t.on_table(ME, "t_rock").unwrap();
    let tap = t.offered(ME, rock).remove(0);
    assert!(matches!(tap, Action::TapMana { .. }));
    t.drv.step(ME, tap).unwrap();
    let pool = t.drv.session.state().player(ME).unwrap().mana_pool;
    assert_eq!(pool.iter().sum::<u32>(), 1);
    t.finish();
    assert!((1..=20).contains(&counters(&t, "charge")));
}

/// Whoever doesn't flip has neither won nor lost.
#[test]
fn a_flip_declined() {
    let text = "You may flip a coin. If you win the flip, you gain 1 life. If you lose the flip, you lose 1 life.";
    let mut t = with(&[free("t_flip", "Sorcery", text)], "t_flip", 3);
    for _ in 0..3 {
        t.play(ME, "t_flip", vec![]);
        t.say(ChoiceAnswer::YesNo { value: false });
        t.finish();
        assert_eq!(t.life(ME), 20);
    }
}

/// What a mana ability triggers is on the stack before anybody passes (CR 117.5).
#[test]
fn tapped_for_mana_and_on_the_stack() {
    let brass = free(
        "t_brass",
        "Artifact",
        "Whenever this artifact becomes tapped, it deals 1 damage to you.\n{T}: Add {G}.",
    );
    let mut t = with(&[brass], "t_brass", 1);
    t.play(ME, "t_brass", vec![]);
    let brass = t.on_table(ME, "t_brass").unwrap();
    let tap = t.offered(ME, brass).remove(0);
    t.drv.step(ME, tap).unwrap();
    assert_eq!(t.drv.session.state().stack().len(), 1);
    assert_eq!(t.drv.session.current_actor(), Some(ME));
    t.finish();
    assert_eq!(t.life(ME), 19);
}
