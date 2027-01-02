//! What a comparison of all cards with another engine found: read right or wrong, each did something its
//! text and the rules don't say when it died, was used or went round a turn.

#[path = "table/mod.rs"]
mod table;

use magic_engine::{Action, ChoiceAnswer, ChoiceRequest, DecisionState, PlayerId, TargetRef};
use magic_ir::GamePhase;
use table::*;

const YES: ChoiceAnswer = ChoiceAnswer::YesNo { value: true };
const NO: ChoiceAnswer = ChoiceAnswer::YesNo { value: false };

fn enchantment(text: &str) -> magic_compiler::RawCardInput {
    card("t_it", "Test It", "{0}", "Enchantment", text)
}

fn artifact(text: &str) -> magic_compiler::RawCardInput {
    card("t_it", "Test It", "{0}", "Artifact", text)
}

fn it(size: &str, text: &str) -> magic_compiler::RawCardInput {
    creature("t_it", "Test It", size, text)
}

/// Goes on by one pass. Nobody attacks or blocks, and what's aimed is aimed at the first thing.
fn on(t: &mut Table) {
    if matches!(t.drv.decision(), DecisionState::Priority) {
        t.drv.pass_priority();
        return;
    }
    let who = t.drv.session.current_actor().unwrap();
    let legal = t.drv.session.legal_actions(who);
    let next = |a: &&Action| {
        matches!(
            a,
            Action::ConfirmAttackers | Action::ConfirmBlockers | Action::SelectTarget { .. }
        )
    };
    let a = legal.iter().find(next).unwrap_or(&legal[0]).clone();
    t.drv.step(who, a).unwrap();
}

/// Passes until somebody has to choose something.
fn until_asked(t: &mut Table) -> PlayerId {
    for _ in 0..60 {
        if matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
            return t.drv.session.current_actor().unwrap();
        }
        on(t);
    }
    panic!("nobody is asked anything");
}

/// To the main phase of that turn, and nobody does what they only may do.
fn without(t: &mut Table, turn: u32) {
    for _ in 0..300 {
        let state = t.drv.session.state();
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        let there = state.turn_number() == turn && state.phase() == GamePhase::Main1;
        if there && quiet && state.stack().is_empty() {
            return;
        }
        if let DecisionState::Prompt {
            request: ChoiceRequest::YesNo { .. },
        } = t.drv.decision()
        {
            t.say(NO);
        } else {
            on(t);
        }
    }
    panic!("never turn {turn}");
}

fn poison(t: &Table, who: PlayerId) -> u16 {
    t.drv.session.state().player(who).unwrap().poison
}

/// Mine are on the table from turn 1, theirs from turn 2, and it's my main phase in turn 3.
fn turn_three(
    others: &[magic_compiler::RawCardInput],
    mine: &[&str],
    hand: &[&str],
    theirs: &[&str],
) -> Table {
    let cards = [&[bear(), kill(), mana()], others].concat();
    let deal = [mine, hand].concat();
    let mut t = Table::new(&cards, &[&deal, &[theirs, &["t_kill"]].concat()]);
    without(&mut t, 1);
    for id in mine {
        t.play(ME, id, vec![]);
        t.finish();
    }
    without(&mut t, 2);
    for id in theirs {
        t.play(THEM, id, vec![]);
        t.finish();
    }
    without(&mut t, 3);
    t
}

fn with_it(the_card: magic_compiler::RawCardInput, hand: &[&str], theirs: &[&str]) -> Table {
    turn_three(&[the_card], &["t_it"], hand, theirs)
}

/// The card that died is still it for its own ability (CR 400.7e), so it isn't another one.
#[test]
fn what_died_isnt_another_card() {
    let text = "When ~ dies, return another target creature card from your graveyard to your hand.";
    let mut t = with_it(it("1", text), &["t_bear", "t_kill", "t_kill"], &[]);
    let this = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(this)]);
    t.finish();
    assert!(
        t.in_graveyard(ME, "t_it").is_some(),
        "nothing else is there"
    );

    let mut t = with_it(it("1", text), &["t_bear", "t_kill", "t_kill"], &[]);
    t.play(ME, "t_bear", vec![]);
    let (this, bear) = (
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    t.play(ME, "t_kill", vec![object(bear)]);
    t.play(ME, "t_kill", vec![object(this)]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_it").is_some());
    assert!(
        t.in_graveyard(ME, "t_bear").is_none(),
        "that one comes back"
    );
}

/// Two that die together are two cards: each is another one for the other.
#[test]
fn two_that_die_together_return_each_other() {
    let text = "When ~ dies, return another target creature card from your graveyard to your hand.";
    let sweep = card(
        "t_sweep",
        "Test Sweep",
        "{0}",
        "Sorcery",
        "Destroy all creatures.",
    );
    let mut t = turn_three(
        &[it("1", text), sweep],
        &["t_it", "t_it"],
        &["t_sweep"],
        &[],
    );
    let hand = t.hand(ME);
    t.play(ME, "t_sweep", vec![]);
    t.finish();
    assert_eq!(t.hand(ME), hand - 1 + 2);
}

/// "Another" in the same words about somebody else's death: not the one that died.
#[test]
fn another_than_the_one_that_died() {
    let text = "Whenever a creature you control dies, return another target creature card from your graveyard to your hand.";
    let mut t = with_it(enchantment(text), &["t_bear", "t_kill"], &[]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_bear").is_some());
}

/// CR 614.12: what a permanent says of how permanents enter isn't about itself as it enters, unless it
/// speaks of itself alone.
#[test]
fn a_group_it_belongs_to_enters_tapped_and_it_doesnt() {
    let mut t = turn_three(
        &[artifact("Permanents enter tapped.")],
        &[],
        &["t_it", "t_bear"],
        &[],
    );
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let (this, bear) = (
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    assert!(!t.tapped(this));
    assert!(t.tapped(bear));

    let counters = it(
        "1",
        "Creatures you control enter with an additional +1/+1 counter on them.",
    );
    let mut t = turn_three(&[counters], &[], &["t_it", "t_bear"], &[]);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    let (this, bear) = (
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    assert_eq!((t.size(this), t.size(bear)), ((1, 1), (3, 3)));

    let mut t = turn_three(&[artifact("~ enters tapped.")], &[], &["t_it"], &[]);
    t.play(ME, "t_it", vec![]);
    let this = t.on_table(ME, "t_it").unwrap();
    assert!(t.tapped(this), "that's about itself");
}

/// A price nobody can pay isn't paid (CR 118.3, 118.12): "if you do" is a no.
#[test]
fn there_was_no_counter_to_remove() {
    let text = "At the beginning of your end step, remove a hope counter from ~. If you do, you gain 5 life.";
    let mut t = with_it(enchantment(text), &[], &[]);
    let life = t.life(ME);
    without(&mut t, 5);
    assert_eq!(t.life(ME), life);

    let once = format!("~ enters with a hope counter on it.\n{text}");
    let mut t = with_it(enchantment(&once), &[], &[]);
    let life = t.life(ME);
    without(&mut t, 7);
    assert_eq!(life, 25, "there was one in turn 1");
    assert_eq!(t.life(ME), life);

    let any = "At the beginning of your end step, remove a counter from a creature you control. If you do, you gain 5 life.";
    let mut t = turn_three(&[enchantment(any)], &["t_it", "t_bear"], &[], &[]);
    let life = t.life(ME);
    without(&mut t, 5);
    assert_eq!(t.life(ME), life);
}

/// It's the one that comes back that has haste, not the card in exile.
#[test]
fn what_comes_back_later_gains_haste() {
    let text = "At the beginning of your end step, you may exile ~. If you do, return it to the battlefield under its owner's control at the beginning of your next upkeep. It gains haste.";
    let mut t = with_it(it("3", text), &[], &[]);
    until_asked(&mut t);
    t.say(YES);
    without(&mut t, 4);
    assert!(t.on_table(ME, "t_it").is_none());
    without(&mut t, 5);
    let life = t.life(THEM);
    let this = t.on_table(ME, "t_it").unwrap();
    t.attack(&[this]);
    without(&mut t, 6);
    assert_eq!(t.life(THEM), life - 3);
}

/// CR 120.3g: toxic is a result of the damage, so the counter is there before anything triggers.
#[test]
fn toxic_comes_with_the_damage() {
    let text = "Toxic 1\nWhenever ~ deals combat damage to a player, proliferate.";
    let mut t = with_it(it("2", text), &[], &[]);
    let this = t.on_table(ME, "t_it").unwrap();
    t.attack(&[this]);
    let who = until_asked(&mut t);
    assert_eq!((who, poison(&t, THEM)), (ME, 1));
    t.finish();
    assert_eq!(poison(&t, THEM), 2);
}

/// Nobody can answer it, and every toxic counts (CR 702.164b).
#[test]
fn toxic_isnt_an_ability_on_the_stack() {
    let more = enchantment("Creatures you control have toxic 1.");
    let snake = creature("t_snake", "Test Snake", "1", "Toxic 2");
    let mut t = turn_three(&[more, snake], &["t_it", "t_snake"], &[], &[]);
    let snake = t.on_table(ME, "t_snake").unwrap();
    t.attack(&[snake]);
    while t.life(THEM) == 20 {
        on(&mut t);
    }
    assert!(t.drv.session.state().stack().is_empty());
    assert_eq!(poison(&t, THEM), 3);
}

const BRAIDS: &str = "At the beginning of your end step, you may sacrifice an artifact, creature, enchantment, land, or planeswalker. If you do, each opponent may sacrifice a permanent of their choice that shares a card type with it. For each opponent who doesn't, that player loses 2 life and you draw a card.";

#[test]
fn each_opponent_who_doesnt_sacrifice_one_like_it() {
    for they_do in [false, true] {
        let mut t = turn_three(
            &[enchantment(BRAIDS)],
            &["t_it", "t_bear"],
            &[],
            &["t_bear"],
        );
        let (life, hand) = (t.life(THEM), t.hand(ME));
        assert_eq!(until_asked(&mut t), ME);
        t.say(YES);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.say(ChoiceAnswer::PickObject { id: bear });
        assert_eq!(until_asked(&mut t), THEM);
        t.say(if they_do { YES } else { NO });
        without(&mut t, 4);
        let gone = t.on_table(THEM, "t_bear").is_none();
        let lost = if they_do { 0 } else { 2 };
        assert_eq!((gone, life - t.life(THEM)), (they_do, lost));
        assert_eq!(t.hand(ME), hand + usize::from(!they_do));
    }
}

/// Who has nothing of the kind can't, and isn't asked.
#[test]
fn an_opponent_with_nothing_like_it_loses_life() {
    let mut t = turn_three(&[enchantment(BRAIDS)], &["t_it", "t_bear"], &[], &[]);
    let (life, hand) = (t.life(THEM), t.hand(ME));
    until_asked(&mut t);
    t.say(YES);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.say(ChoiceAnswer::PickObject { id: bear });
    without(&mut t, 4);
    assert_eq!((t.life(THEM), t.hand(ME)), (life - 2, hand + 1));
}

#[test]
fn life_paid_for_that_spells_mana_value() {
    let text = "Whenever you cast a noncreature spell, you may pay X life, where X is that spell's mana value. If you do, draw a card.";
    let three = card(
        "t_three",
        "Test Three",
        "{3}",
        "Sorcery",
        "You gain 1 life.",
    );
    let mut t = turn_three(
        &[enchantment(text), three],
        &["t_it"],
        &["t_mana", "t_three"],
        &[],
    );
    t.cast(ME, "t_mana", vec![]);
    assert_eq!(until_asked(&mut t), ME);
    t.say(NO);
    t.settle();
    let object = t.on_table(ME, "t_mana").unwrap();
    let tap = Action::TapMana {
        object,
        ability_index: 0,
        preferred_color: None,
    };
    t.drv.step(ME, tap).unwrap();
    let life = t.life(ME);
    t.cast(ME, "t_three", vec![]);
    until_asked(&mut t);
    t.say(YES);
    assert_eq!(t.life(ME), life - 3);
}

#[test]
fn a_token_unless_that_player_sacrifices() {
    let text = "Whenever ~ attacks, for each opponent, you create a 2/2 black Zombie creature token unless that player sacrifices a creature of their choice.";
    for they_do in [false, true] {
        let mut t = with_it(it("3", text), &[], &["t_bear"]);
        let this = t.on_table(ME, "t_it").unwrap();
        t.attack(&[this]);
        assert_eq!(until_asked(&mut t), THEM);
        t.say(if they_do { YES } else { NO });
        t.settle();
        assert_eq!(t.tokens(ME), usize::from(!they_do));
        assert_eq!(t.on_table(THEM, "t_bear").is_none(), they_do);
        assert!(t.on_table(ME, "t_it").is_some());
    }
}

#[test]
fn artifacts_the_defending_player_controls() {
    let text = "Whenever ~ attacks, it deals damage to defending player equal to the number of artifacts they control.";
    let relic = card("t_relic", "Test Relic", "{0}", "Artifact", "");
    let mut t = turn_three(
        &[it("1", text), relic],
        &["t_it", "t_relic", "t_relic", "t_relic"],
        &[],
        &["t_relic"],
    );
    let (this, life) = (t.on_table(ME, "t_it").unwrap(), t.life(THEM));
    t.attack(&[this]);
    t.settle();
    assert_eq!(t.life(THEM), life - 1);
}

#[test]
fn the_opponent_that_was_attacked() {
    let text = "Whenever a creature attacks one of your opponents, that player loses 1 life.";
    let mut t = with_it(it("1", text), &[], &[]);
    let (this, life) = (t.on_table(ME, "t_it").unwrap(), t.life(THEM));
    t.attack(&[this]);
    t.settle();
    assert_eq!((t.life(ME), t.life(THEM)), (20, life - 1));
}

#[test]
fn each_other_player_creates_their_own() {
    let text = "When ~ dies, exile it and each other player creates a 3/3 black Angel creature token with flying.";
    let mut t = with_it(it("3", text), &["t_kill"], &[]);
    let this = t.on_table(ME, "t_it").unwrap();
    t.play(ME, "t_kill", vec![object(this)]);
    t.finish();
    assert_eq!((t.tokens(ME), t.tokens(THEM)), (0, 1));
}

/// "Enchanted creature or enchantment creature": either of the two.
#[test]
fn enchanted_or_an_enchantment() {
    let text = "At the beginning of combat on your turn, target enchanted creature or enchantment creature you control gets +1/+1 until end of turn.";
    let mut this = it("2", text);
    this.type_line = "Enchantment Creature — Bear".into();
    let aura = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature",
    );
    let mut t = turn_three(
        &[this, aura],
        &["t_it", "t_bear", "t_bear"],
        &["t_aura"],
        &[],
    );
    let (this, bears) = (t.on_table(ME, "t_it").unwrap(), t.all(ME, "t_bear"));
    t.play(ME, "t_aura", vec![object(bears[0])]);
    while matches!(t.drv.decision(), DecisionState::Priority) {
        t.drv.pass_priority();
    }
    let legal = t.drv.session.legal_actions(ME);
    let can = |id| {
        legal.contains(&Action::SelectTarget { target: object(id) })
        || legal.iter().any(|a| matches!(a, Action::Answer { answer: ChoiceAnswer::PickObject { id: i }, .. } if *i == id))
    };
    assert!(can(this), "{legal:?}");
    assert!(can(bears[0]));
    assert!(!can(bears[1]));
}

#[test]
fn that_creature_is_what_it_became_attached_to() {
    let mut blade =
        artifact("Whenever ~ becomes attached to a creature, tap that creature.\nEquip {0}");
    blade.type_line = "Artifact — Equipment".into();
    let mut t = turn_three(&[blade], &["t_it", "t_bear"], &[], &[]);
    let (this, bear) = (
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    t.activate(ME, this, &[object(bear)]);
    t.finish();
    assert!(t.tapped(bear));
    assert!(!t.tapped(this));
}

#[test]
fn all_others_exiled_with_it_come_to_hand() {
    let text = "Whenever you draw a card, exile the top card of your library face down.\nAt the beginning of your upkeep, you may exile all cards from your hand face down. If you do, put all other cards you own exiled with ~ into your hand.";
    let mut t = with_it(artifact(text), &["t_bear", "t_bear"], &[]);
    // One from my draw in turn 3, and the two bears stay there.
    assert_eq!(t.drv.session.state().player(ME).unwrap().exile.len(), 1);
    assert_eq!(until_asked(&mut t), ME);
    let hand = t.hand(ME);
    t.say(YES);
    t.settle();
    assert_eq!(t.hand(ME), 1);
    assert_eq!(t.drv.session.state().player(ME).unwrap().exile.len(), hand);
}

#[test]
fn its_own_power_is_the_damage() {
    let text = "{0}, {T}: Tap target creature. ~ deals damage equal to its power to that creature.";
    let big = creature("t_big", "Test Big", "5", "");
    let mut t = turn_three(&[it("1", text), big], &["t_it"], &[], &["t_big"]);
    let (this, big) = (
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(THEM, "t_big").unwrap(),
    );
    t.activate(ME, this, &[object(big)]);
    t.finish();
    assert!(t.tapped(big));
    assert_eq!(t.drv.session.state().object(big).unwrap().damage_marked, 1);
}

/// What it was like when it was sacrificed, not when the ability triggered (CR 608.2h).
#[test]
fn counters_it_had_as_it_was_sacrificed() {
    let text = "Whenever ~ deals combat damage to a player, put a skewer counter on ~. Then you may sacrifice it. If you do, exile the top X cards of your library, where X is the number of skewer counters on ~. You may play those cards this turn.";
    let mut t = with_it(it("1", text), &[], &[]);
    let this = t.on_table(ME, "t_it").unwrap();
    t.attack(&[this]);
    until_asked(&mut t);
    t.say(YES);
    t.settle();
    let exile = t.drv.session.state().player(ME).unwrap().exile.len();
    assert_eq!(exile, 1);
}

/// "You may exile target creature card. If you do": a no is a no, and the copy is there until the end
/// step.
#[test]
fn whoever_may_exile_a_card_is_asked() {
    let text = "At the beginning of each upkeep, you may exile target creature card from your graveyard. If you do, create a token that's a copy of that card, except it's a Spirit in addition to its other types. Exile it at the beginning of the next end step.";
    for do_it in [false, true] {
        let mut t = with_it(enchantment(text), &["t_bear", "t_kill"], &[]);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_kill", vec![object(bear)]);
        until_asked(&mut t);
        if t.drv.session.legal_actions(ME).iter().any(|a| {
            matches!(
                a,
                Action::Answer {
                    answer: ChoiceAnswer::PickObject { .. },
                    ..
                }
            )
        }) {
            t.pick();
            until_asked(&mut t);
        }
        t.say(if do_it { YES } else { NO });
        t.settle();
        assert_eq!(t.tokens(ME), usize::from(do_it));
        assert_eq!(t.in_graveyard(ME, "t_bear").is_none(), do_it);
        // The end step takes the copy, and nothing else.
        without(&mut t, 5);
        assert_eq!(t.tokens(ME), 0);
        assert_eq!(t.in_graveyard(ME, "t_bear").is_none(), do_it);
    }
}

#[test]
fn every_graveyard_that_was_chosen() {
    let text =
        "{0}, {T}, Sacrifice ~: Exile any number of target players' graveyards. Draw a card.";
    let mut t = turn_three(
        &[artifact(text)],
        &["t_it", "t_bear"],
        &["t_kill", "t_kill"],
        &["t_bear"],
    );
    for who in [ME, THEM] {
        let bear = t.on_table(who, "t_bear").unwrap();
        t.play(ME, "t_kill", vec![object(bear)]);
    }
    let this = t.on_table(ME, "t_it").unwrap();
    let both = [TargetRef::Player { id: ME }, TargetRef::Player { id: THEM }];
    t.activate(ME, this, &both);
    t.finish();
    assert!(t.in_graveyard(ME, "t_bear").is_none());
    assert!(t.in_graveyard(THEM, "t_bear").is_none());
}

/// Another combat phase, and nobody left to attack.
#[test]
fn a_player_it_has_already_attacked() {
    let text = "Whenever ~ deals combat damage to a player, untap it. After this phase, there is an additional combat phase.\n~ can't attack a player it has already attacked this turn.";
    let mut t = with_it(it("3", text), &[], &[]);
    let (this, life) = (t.on_table(ME, "t_it").unwrap(), t.life(THEM));
    t.attack(&[this]);
    t.settle();
    while t.life(THEM) == life {
        on(&mut t);
    }
    t.settle();
    for _ in 0..40 {
        if t.drv.session.state().turn_number() > 3 {
            break;
        }
        if matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            let target = magic_engine::AttackTarget::Player { id: THEM };
            let again = Action::AssignAttacker {
                attacker: this,
                target,
            };
            assert!(!t.drv.session.legal_actions(ME).contains(&again));
        }
        on(&mut t);
    }
    assert_eq!(t.life(THEM), life - 3);

    // In the next turn it can.
    without(&mut t, 5);
    t.attack(&[this]);
}

/// "That player" is the one another ability of this card chose (CR 607.2), and nobody keeps that yet:
/// then the card says it isn't understood.
#[test]
fn that_player_of_another_ability() {
    let text = "When ~ enters, target player loses 3 life.\nWhen ~ leaves the battlefield, that player gains 3 life.";
    let all = magic_compiler::compile_bundle(&[it("3", text)], vec![]).unwrap();
    let db = magic_ir::CardDatabase::from_bundle(all).unwrap();
    let id = db.id_by_oracle("t_it").unwrap();
    assert!(!db.get(id).unwrap().fully_supported);
}

/// "You may draw a card and gain 2 life": whoever doesn't draw doesn't gain any.
#[test]
fn both_halves_or_neither() {
    let both = enchantment("{0}: You may draw a card and gain 2 life.");
    let mut t = Table::new(&[both, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let this = t.on_table(ME, "t_it").unwrap();
    for (says, life) in [(NO, 20), (YES, 22)] {
        let hand = t.hand(ME);
        t.activate(ME, this, &[]);
        t.settle();
        t.say(says);
        t.settle();
        assert_eq!(t.life(ME), life);
        assert_eq!(t.hand(ME) > hand, life == 22);
    }
}

/// "As long as you control enchanted creature, it gets +2/+2": the creature, and not if it's theirs.
#[test]
fn it_is_the_enchanted_creature() {
    let text = "Enchant creature\nAs long as you control enchanted creature, it gets +2/+2. Otherwise, \
                it can't block.";
    let aura = card("t_it", "Test It", "{0}", "Enchantment — Aura", text);
    let mut t = Table::new(&[aura, bear()], &[&["t_it", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let (mine, theirs) = (t.all(ME, "t_bear")[0], t.all(THEM, "t_bear")[0]);
    t.play(ME, "t_it", vec![object(theirs)]);
    assert_eq!((t.size(mine), t.size(theirs)), ((2, 2), (2, 2)));
    t.attack(&[mine]);
    while t.drv.session.state().phase() == GamePhase::DeclareAttackers {
        t.drv.pass_priority();
    }
    let block = Action::AssignBlocker {
        blocker: theirs,
        attacker: mine,
    };
    assert!(!t.drv.session.legal_actions(THEM).contains(&block));
    t.main(5);
    t.play(ME, "t_it", vec![object(mine)]);
    assert_eq!(t.size(mine), (4, 4));
}

/// "Whenever another card is put into a graveyard": a creature that died is another card than this one.
#[test]
fn what_died_is_another_card() {
    let void = enchantment(
        "Whenever another card is put into a graveyard from anywhere, exile that card.",
    );
    let mut t = Table::new(&[void, bear(), kill()], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    let player = |who| t.drv.session.state().player(who).unwrap();
    assert_eq!(
        (player(THEM).graveyard.len(), player(THEM).exile.len()),
        (0, 1)
    );
    assert_eq!((player(ME).graveyard.len(), player(ME).exile.len()), (0, 1));
}

/// "For each Equipment attached to this creature": with the creature gone it's how many were (CR 608.2h).
#[test]
fn as_many_as_were_attached_to_it() {
    let text =
        "{0}: Create a 2/2 white Cat creature token for each Equipment attached to this creature.";
    let cats = creature("t_cats", "Test Cats", "2", text);
    let sword = card(
        "t_sword",
        "Test Sword",
        "{0}",
        "Artifact — Equipment",
        "Equip {0}",
    );
    let mine: &[&str] = &["t_cats", "t_sword", "t_sword", "t_kill"];
    let mut t = Table::new(&[cats, sword, kill(), bear()], &[mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_cats", vec![]);
    let cats = t.on_table(ME, "t_cats").unwrap();
    for _ in 0..2 {
        t.play(ME, "t_sword", vec![]);
    }
    for sword in t.all(ME, "t_sword") {
        t.activate(ME, sword, &[object(cats)]);
        t.settle();
        assert_eq!(t.attached_to(sword), Some(cats));
    }
    t.activate(ME, cats, &[]);
    t.settle();
    assert_eq!(t.tokens(ME), 2);
    t.activate(ME, cats, &[]);
    t.cast(ME, "t_kill", vec![object(cats)]);
    t.settle();
    assert_eq!((t.count(ME, "t_cats"), t.tokens(ME)), (0, 4));
}

/// On an Aura, "other creatures" are other than the enchanted one.
#[test]
fn others_than_the_one_an_aura_is_on() {
    let text = "Enchant creature\nEnchanted creature gets +1/+1 for each other creature you control.\n\
                Other creatures you control get -1/-1.";
    let aura = card("t_it", "Test It", "{0}", "Enchantment — Aura", text);
    let mine: &[&str] = &["t_it", "t_bear", "t_bear", "t_bear"];
    let mut t = Table::new(&[aura, bear()], &[mine, &["t_bear"]]);
    t.main(1);
    for _ in 0..3 {
        t.play(ME, "t_bear", vec![]);
    }
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_it", vec![object(bears[0])]);
    let sizes: Vec<_> = bears.iter().map(|&b| t.size(b)).collect();
    assert_eq!(sizes, [(4, 4), (1, 1), (1, 1)]);
}

/// "You may exile it and collect evidence 4": it isn't evidence itself, and without enough of that it stays
/// in the graveyard.
#[test]
fn exiled_with_evidence_from_others() {
    let text = "When this creature dies, you may exile it and collect evidence 4. If you do, return this card \
                to the battlefield tapped.";
    let mut phoenix = creature("t_it", "Test It", "2", text);
    phoenix.mana_cost = "{4}".into();
    let dear = card("t_dear", "Test Dear", "{4}", "Instant", "You gain 1 life.");
    for (evidence, says) in [(false, YES), (true, NO), (true, YES)] {
        let cards = [phoenix.clone(), dear.clone(), kill(), mana(), bear()];
        let mine: &[&str] = &["t_it", "t_dear", "t_kill", "t_mana", "t_mana"];
        let mut t = Table::new(&cards, &[mine, &["t_bear"]]);
        t.main(1);
        t.mana(ME);
        t.play(ME, "t_mana", vec![]);
        t.play(ME, "t_it", vec![]);
        if evidence {
            let object = t.all(ME, "t_mana")[1];
            let tap = Action::TapMana {
                object,
                ability_index: 0,
                preferred_color: None,
            };
            t.drv.step(ME, tap).unwrap();
            t.play(ME, "t_dear", vec![]);
        }
        let it = t.on_table(ME, "t_it").unwrap();
        t.cast(ME, "t_kill", vec![object(it)]);
        t.settle();
        t.say(says.clone());
        t.finish();
        let back = evidence && says == YES;
        assert_eq!(t.count(ME, "t_it"), usize::from(back));
        assert_eq!(t.in_graveyard(ME, "t_it").is_some(), !back);
        if back {
            assert!(t.tapped(t.on_table(ME, "t_it").unwrap()));
            assert!(t.in_graveyard(ME, "t_dear").is_none());
        }
    }
}

/// "Exile it if it's an instant or sorcery card. You may cast that card": what wasn't exiled stays in the
/// graveyard.
#[test]
fn only_what_was_exiled_can_be_cast() {
    let text = "Whenever a creature you control dies, exile it if it's an artifact card. You may cast that \
                card until the end of your next turn.";
    let mut golem = creature("t_golem", "Test Golem", "2", "");
    golem.type_line = "Artifact Creature — Golem".into();
    let mine: &[&str] = &["t_it", "t_bear", "t_golem", "t_kill", "t_kill"];
    let mut t = Table::new(
        &[enchantment(text), golem, bear(), kill()],
        &[mine, &["t_bear"]],
    );
    t.main(1);
    for id in ["t_it", "t_bear", "t_golem"] {
        t.play(ME, id, vec![]);
    }
    for id in ["t_bear", "t_golem"] {
        let it = t.on_table(ME, id).unwrap();
        t.play(ME, "t_kill", vec![object(it)]);
        t.settle();
    }
    let castable = |id: magic_engine::ObjectId| {
        let all = t.drv.session.legal_actions(ME);
        all.iter()
            .any(|a| matches!(a, Action::BeginCast { object, .. } if *object == id))
    };
    let bear = t.in_graveyard(ME, "t_bear").unwrap();
    let exiled = t.drv.session.state().player(ME).unwrap().exile.to_vec();
    assert_eq!(exiled.len(), 1);
    assert_eq!((castable(exiled[0]), castable(bear)), (true, false));
}

/// Two effects that both prevent all of the damage: nobody has to say which one does (CR 616.1).
#[test]
fn prevented_twice_without_a_question() {
    let text = "Prevent all combat damage that would be dealt this turn.";
    let fog = card("t_fog", "Test Fog", "{0}", "Instant", text);
    let mut t = Table::new(
        &[fog, bear()],
        &[&["t_fog", "t_fog", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(3);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.attack(&[bear]);
    for _ in 0..2 {
        t.play(ME, "t_fog", vec![]);
    }
    while t.drv.session.state().phase() != GamePhase::Main2 {
        match t.drv.decision() {
            DecisionState::Priority => _ = t.drv.pass_priority(),
            DecisionState::DeclareBlockers => {
                t.drv.step(THEM, Action::ConfirmBlockers).unwrap();
            }
            other => panic!("asked {other:?}"),
        }
    }
    assert_eq!(t.life(THEM), 20);
}

/// "A copy of enchanted creature", and it died in response: a copy of what it was (CR 608.2h).
#[test]
fn a_copy_of_what_was_enchanted() {
    let text = "Enchant creature\n{0}: Create a token that's a copy of enchanted creature.";
    let aura = card("t_it", "Test It", "{0}", "Enchantment — Aura", text);
    let cards = [aura, kill(), bear()];
    let mut t = Table::new(&cards, &[&["t_it", "t_kill", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_it", vec![object(bear)]);
    let aura = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, aura, &[]);
    t.cast(ME, "t_kill", vec![object(bear)]);
    t.settle();
    assert_eq!((t.count(ME, "t_it"), t.tokens(ME)), (0, 1));
}
