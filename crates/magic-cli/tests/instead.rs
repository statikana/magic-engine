//! "If … would …, … instead" (CR 614): what happens, and what doesn't.

#[path = "table/mod.rs"]
mod table;

use magic_engine::{ChoiceAnswer, TargetRef};
use table::*;

fn says(text: &str) -> magic_compiler::RawCardInput {
    card("t_says", "Test Says", "{0}", "Enchantment", text)
}

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn player(id: magic_engine::id::PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

/// The enchantment is mine and on the battlefield. Then I cast the spell.
fn with(text: &str, then: &str, at: Vec<TargetRef>) -> Table {
    with_hand(text, then, at).0
}

/// And how many more cards I have in hand after that.
fn with_hand(text: &str, then: &str, at: Vec<TargetRef>) -> (Table, usize) {
    let cards = [says(text), spell(then), bear(), kill()];
    let hands: [&[&str]; 2] = [&["t_says", "t_spell", "t_bear", "t_kill"], &["t_bear"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_says", vec![]);
    let hand = t.hand(ME) - 1;
    t.cast(ME, "t_spell", at);
    t.settle();
    let more = t.hand(ME) - hand;
    (t, more)
}

#[test]
fn what_would_hit_me_hits_my_creature() {
    let cards = [
        card(
            "t_shield",
            "Test Shield",
            "{0}",
            "Creature — Wall",
            "All damage that would be dealt to you is dealt to ~ instead.",
        ),
        spell("~ deals 3 damage to target player."),
    ];
    let mut shield = cards[0].clone();
    shield.power = Some("0".into());
    shield.toughness = Some("5".into());
    let hands: [&[&str]; 2] = [&["t_shield", "t_spell"], &["t_shield"]];
    let mut t = Table::new(&[shield, cards[1].clone()], &hands);
    t.main(1);
    t.play(ME, "t_shield", vec![]);
    t.play(ME, "t_spell", vec![player(ME)]);
    assert_eq!(t.life(ME), 20);
    let shield = t.on_table(ME, "t_shield").unwrap();
    assert_eq!(
        t.drv.session.state().object(shield).unwrap().damage_marked,
        3
    );
}

#[test]
fn twice_the_damage_but_only_from_mine() {
    let t = with(
        "If a source you control would deal damage to an opponent, it deals double that damage \
         instead.",
        "~ deals 3 damage to target player.",
        vec![player(THEM)],
    );
    assert_eq!(t.life(THEM), 14);
}

/// Two cards each time, and none of the two is replaced again by the same one (CR 614.5).
#[test]
fn each_card_drawn_is_two() {
    let (_, drawn) = with_hand(
        "If you would draw a card, draw two cards instead.",
        "Draw two cards.",
        vec![],
    );
    assert_eq!(drawn, 4);
}

/// The draw is gone, and the cards after it are still drawn.
#[test]
fn something_else_for_each_card() {
    let (t, drawn) = with_hand(
        "If you would draw a card, you gain 2 life instead.",
        "Draw three cards.",
        vec![],
    );
    assert_eq!((t.life(ME), drawn), (26, 0));
}

#[test]
fn only_the_next_one() {
    let (t, drawn) = with_hand(
        "You have no maximum hand size.",
        "The next time you would draw a card this turn, you gain 5 life instead. Draw two cards.",
        vec![],
    );
    assert_eq!((t.life(ME), drawn), (25, 1));
}

#[test]
fn a_loss_that_doesnt_come() {
    let t = with(
        "If you would lose the game, instead exile ~ and your life total becomes equal to your \
         starting life total.",
        "You lose 25 life.",
        vec![],
    );
    assert_eq!(t.life(ME), 20);
    assert!(t.on_table(ME, "t_says").is_none());
    assert!(t.in_graveyard(ME, "t_says").is_none());
}

#[test]
fn life_they_would_gain_is_lost() {
    let t = with(
        "If an opponent would gain life, that player loses that much life instead.",
        "Target player gains 4 life.",
        vec![player(THEM)],
    );
    assert_eq!(t.life(THEM), 16);
}

#[test]
fn twice_as_many_milled() {
    let t = with(
        "If an opponent would mill one or more cards, they mill twice that many cards instead.",
        "Each player mills three cards.",
        vec![],
    );
    let in_graveyard = |who| t.drv.session.state().player(who).unwrap().graveyard.len();
    // Mine: the spell too.
    assert_eq!((in_graveyard(ME), in_graveyard(THEM)), (4, 6));
}

#[test]
fn cards_instead_of_scrying() {
    let (_, drawn) = with_hand(
        "If you would scry a number of cards, draw that many cards instead.",
        "Scry 2.",
        vec![],
    );
    assert_eq!(drawn, 2);
}

/// It's exiled, so it never died. What's done then is done once.
#[test]
fn a_creature_exiled_instead_of_dying() {
    let text = "If a creature an opponent controls would die, exile it instead. When you do, create \
                a 2/2 green Wolf creature token.";
    let cards = [says(text), bear(), kill()];
    let hands: [&[&str]; 2] = [&["t_says", "t_kill"], &["t_bear"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_says", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.main(3);
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(t.in_graveyard(THEM, "t_bear").is_none());
    assert_eq!((t.count(THEM, "t_bear"), t.tokens(ME)), (0, 1));
}

#[test]
fn back_on_top_instead_of_dying() {
    let text = "If ~ would die, put it on top of its owner's library instead.";
    let cards = [creature("t_zombie", "Test Zombie", "3", text), kill()];
    let mut t = Table::new(&cards, &[&["t_zombie", "t_kill"], &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_zombie", vec![]);
    let it = t.on_table(ME, "t_zombie").unwrap();
    t.play(ME, "t_kill", vec![object(it)]);
    let state = t.drv.session.state();
    let top = *state.player(ME).unwrap().library.last().unwrap();
    assert_eq!(state.object(top).unwrap().card_def, t.def("t_zombie"));
}

/// "You may … instead" is asked each time, and no is an answer.
#[test]
fn only_if_you_want() {
    for (answer, life, hand) in [(true, 23, 0), (false, 20, 1)] {
        let cards = [
            says("If you would draw a card, you may instead gain 3 life."),
            spell("Draw a card."),
        ];
        let mut t = Table::new(&cards, &[&["t_says", "t_spell"], &["t_spell"]]);
        t.main(1);
        t.play(ME, "t_says", vec![]);
        let before = t.hand(ME) - 1;
        t.cast(ME, "t_spell", vec![]);
        t.drv.pass_priority();
        t.drv.pass_priority();
        t.say(ChoiceAnswer::YesNo { value: answer });
        t.settle();
        assert_eq!((t.life(ME), t.hand(ME) - before), (life, hand), "{answer}");
    }
}

/// The card that was drawn, and no other one.
#[test]
fn the_drawn_card_is_discarded() {
    let t = with(
        "You have no maximum hand size.",
        "Draw a card and reveal it. If it isn't an artifact card, discard it.",
        vec![],
    );
    for id in ["t_bear", "t_kill"] {
        t.in_hand(ME, id);
    }
}

/// Mine are exiled, and theirs aren't.
#[test]
fn nothing_goes_to_my_graveyard() {
    let text =
        "If a card or token would be put into your graveyard from anywhere, exile it instead.";
    let t = with(text, "Each player mills two cards.", vec![]);
    let of = |who| {
        let p = t.drv.session.state().player(who).unwrap();
        (p.graveyard.len(), p.exile.len())
    };
    // The spell too.
    assert_eq!((of(ME), of(THEM)), ((0, 3), (2, 0)));
}

/// From the hand it says nothing yet.
#[test]
fn discarded_it_goes_to_the_graveyard() {
    let text = "If a card or token would be put into a graveyard from anywhere, exile it instead.";
    let cards = [says(text), spell("Discard your hand.")];
    let mut t = Table::new(&cards, &[&["t_says", "t_spell"], &["t_spell"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    assert!(t.in_graveyard(ME, "t_says").is_some());
}

/// Exiled instead, and back at the end of the turn. Theirs isn't.
#[test]
fn exiled_and_returned_at_the_end_of_the_turn() {
    let text = "If a permanent you control would be put into a graveyard from the battlefield this \
                turn, exile it instead. Return it to the battlefield under its owner's control at \
                the beginning of the next end step.";
    let cards = [spell(text), bear(), kill()];
    let hands: [&[&str]; 2] = [&["t_spell", "t_bear", "t_kill"], &["t_bear"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_spell", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    assert_eq!(t.on_table(ME, "t_bear"), None);
    assert_eq!(t.in_graveyard(ME, "t_bear"), None);
    t.main(2);
    assert!(t.on_table(ME, "t_bear").is_some());
}

#[test]
fn the_counters_of_the_one_that_died() {
    let heir = "Whenever another creature you control dies, if it had counters on it, put its \
                counters on ~.";
    let cards = [
        creature("t_heir", "Test Heir", "3", heir),
        creature(
            "t_big",
            "Test Big",
            "1",
            "~ enters with two +1/+1 counters on it.",
        ),
        kill(),
    ];
    let mut t = Table::new(&cards, &[&["t_heir", "t_big", "t_kill"], &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_heir", vec![]);
    t.play(ME, "t_big", vec![]);
    let big = t.on_table(ME, "t_big").unwrap();
    t.play(ME, "t_kill", vec![object(big)]);
    let heir = t.on_table(ME, "t_heir").unwrap();
    assert_eq!(t.size(heir), (5, 5));
}

/// With three players each of the two others sacrifices one, not two.
#[test]
fn whoever_doesnt_pay_sacrifices_once() {
    let cards = [
        spell("Each player creates three 1/1 white Soldier creature tokens."),
        card(
            "t_toll",
            "Test Toll",
            "{0}",
            "Sorcery",
            "Each opponent sacrifices a permanent of their choice unless they pay {3}.",
        ),
    ];
    let hands: [&[&str]; 3] = [&["t_spell", "t_toll"], &["t_spell"], &["t_spell"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    t.cast(ME, "t_toll", vec![]);
    t.finish();
    let all = [ME, THEM, THIRD].map(|who| t.tokens(who));
    assert_eq!(all, [3, 2, 2]);
}

/// What it exiled is "exiled with" it.
#[test]
fn exiled_with_it() {
    let text = "If a nontoken creature an opponent controls would die, exile it instead.\n\
                {0}: Return a creature card exiled with ~ to the battlefield under your control.";
    let cards = [says(text), bear(), kill()];
    let hands: [&[&str]; 2] = [&["t_says"], &["t_bear", "t_kill"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_says", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.play(THEM, "t_kill", vec![object(bear)]);
    t.main(3);
    let it = t.on_table(ME, "t_says").unwrap();
    t.activate(ME, it, &[]);
    t.finish();
    assert!(t.on_table(ME, "t_bear").is_some());
}
