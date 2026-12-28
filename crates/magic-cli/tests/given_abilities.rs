//! Abilities that aren't on the card itself: what tokens come with, what an effect hands out in
//! quotes, emblems. All of them were once only words, and a Treasure couldn't be used.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, AttackTarget, ChoiceAnswer, DecisionState, ObjectId, PlayerId};
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

/// I play the spell on turn 1. `more` is in my hand too.
fn after(text: &str, more: &[&str]) -> Table {
    let mut mine = vec!["t_spell"];
    mine.extend(more);
    let mut t = Table::new(
        &[bear(), kill(), mana(), spell(text)],
        &[&mine, &["t_bear", "t_kill"]],
    );
    t.main(1);
    t
}

fn last(t: &Table, who: PlayerId) -> ObjectId {
    *t.drv.session.state().players()[usize::from(who.0)]
        .battlefield
        .last()
        .unwrap()
}

/// What this permanent can do now.
fn uses(t: &Table, id: ObjectId) -> Vec<Action> {
    let mut all = t.drv.session.legal_actions(ME);
    all.retain(|a| {
        matches!(a, Action::TapMana { object, .. } | Action::BeginActivate { object, .. } if *object == id)
    });
    all
}

fn use_it(t: &mut Table, id: ObjectId) {
    let action = uses(t, id).first().cloned().expect("it can be used");
    t.drv.step(ME, action).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let legal = t.drv.session.legal_actions(ME);
        let skip = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
        t.drv
            .step(ME, legal.iter().find(skip).unwrap().clone())
            .unwrap();
    }
    t.settle();
}

fn life(t: &Table, who: PlayerId) -> i32 {
    t.drv.session.state().players()[usize::from(who.0)].life
}

fn hand(t: &Table) -> usize {
    t.drv.session.state().players()[0].hand.len()
}

#[test]
fn a_treasure_is_worth_a_mana_and_then_gone() {
    let mut t = after("Create two Treasure tokens.", &[]);
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.tokens(ME), 2);
    let treasure = last(&t, ME);
    use_it(&mut t, treasure);
    assert_eq!(t.tokens(ME), 1);
    let pool: u32 = t.drv.session.state().players()[0].mana_pool.iter().sum();
    assert_eq!(pool, 1);
}

#[test]
fn clues_draw_and_food_feeds() {
    for (text, draws, gains) in [("Investigate.", 1, 0), ("Create a Food token.", 0, 3)] {
        let mut t = after(text, &["t_mana"]);
        t.play(ME, "t_spell", vec![]);
        let token = last(&t, ME);
        t.mana(ME);
        let (cards, before) = (hand(&t), life(&t, ME));
        use_it(&mut t, token);
        assert_eq!(
            (hand(&t) - cards, life(&t, ME) - before),
            (draws, gains),
            "{text}"
        );
        assert_eq!(t.tokens(ME), 0);
    }
}

#[test]
fn a_token_does_what_its_quotes_say() {
    let mut t = after(
        "Create a 0/1 colorless Eldrazi Spawn creature token with \"Sacrifice this token: Add {C}.\"",
        &[],
    );
    t.play(ME, "t_spell", vec![]);
    let spawn = last(&t, ME);
    use_it(&mut t, spawn);
    assert_eq!(t.tokens(ME), 0);

    let mut t = after(
        "Create a 1/1 white Spirit creature token with \"When this token dies, you gain 2 life.\"",
        &["t_kill"],
    );
    t.play(ME, "t_spell", vec![]);
    let (spirit, before) = (last(&t, ME), life(&t, ME));
    t.play(ME, "t_kill", vec![object(spirit)]);
    t.settle();
    assert_eq!((t.tokens(ME), life(&t, ME) - before), (0, 2));
}

#[test]
fn what_a_spell_hands_out_in_quotes_works_and_ends() {
    let text =
        "Target creature gains \"When this creature dies, you gain 4 life\" until end of turn.";
    let mut t = after(text, &["t_bear", "t_kill"]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(bear)]);
    let before = life(&t, ME);
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    assert_eq!(life(&t, ME) - before, 4);

    let mut t = after(text, &["t_bear", "t_kill"]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(bear)]);
    t.main(3);
    let before = life(&t, ME);
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    assert_eq!(life(&t, ME) - before, 0, "it was only until end of turn");
}

#[test]
fn an_emblem_counts() {
    let mut t = after(
        "You get an emblem with \"Creatures you control get +2/+2.\"",
        &["t_bear"],
    );
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(t.size(bear), (2, 2));
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.size(bear), (4, 4));
    let seen = t.drv.session.view_model(Some(ME));
    let emblem = &seen.players[0].command[0];
    assert!(emblem.is_emblem);
    assert_eq!(
        emblem.token_text.as_deref(),
        Some("Creatures you control get +2/+2.")
    );

    let mut t = after(
        "You get an emblem with \"Whenever you cast a creature spell, you gain 1 life.\"",
        &["t_bear"],
    );
    t.play(ME, "t_spell", vec![]);
    let before = life(&t, ME);
    t.play(ME, "t_bear", vec![]);
    t.settle();
    assert_eq!(life(&t, ME) - before, 1);
}

#[test]
fn a_card_nobody_can_carry_out_says_so() {
    let automatic = |text: &str| {
        magic_compiler::compile_bundle(&[spell(text)], vec![])
            .unwrap()
            .cards[0]
            .fully_supported
    };
    assert!(automatic("Create a Treasure token."));
    assert!(!automatic(
        "Create a 1/1 white Spirit creature token with \"Flibber the wobbly things twice.\""
    ));
    assert!(!automatic(
        "Target land becomes the basic land type of your choice until end of turn."
    ));
}

/// A two player game on turn 3, with a creature on each side that has been there since turn 1 or 2.
fn at_attackers(more: &[RawCardInput], mine: &[&str], prepare: impl Fn(&mut Table)) -> Table {
    let mut cards = vec![bear()];
    cards.extend(more.iter().cloned());
    let mut t = Table::new(&cards, &[mine, &["t_bear"]]);
    t.main(1);
    for id in mine.iter().filter(|id| **id != "t_spell") {
        t.play(ME, id, vec![]);
    }
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    prepare(&mut t);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    t
}

fn attack(t: &mut Table, attacker: ObjectId) {
    let target = AttackTarget::Player { id: THEM };
    t.drv
        .step(ME, Action::AssignAttacker { attacker, target })
        .unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
}

#[test]
fn a_spell_can_make_creatures_attack_and_be_blocked() {
    let may_stay_home = |t: &Table| {
        t.drv
            .session
            .legal_actions(ME)
            .contains(&Action::ConfirmAttackers)
    };
    let aim = |t: &mut Table| {
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_spell", vec![object(bear)]);
    };
    let wall = creature(
        "t_wall",
        "Test Wall",
        "2",
        "Defender\n{0}: This creature can attack this turn as though it didn't have defender.",
    );

    // Without anything, both choices are free.
    let harmless = spell("Target creature gains vigilance until end of turn.");
    let mut t = at_attackers(&[harmless], &["t_bear", "t_spell"], aim);
    assert!(may_stay_home(&t));
    let bear = t.on_table(ME, "t_bear").unwrap();
    attack(&mut t, bear);
    assert!(
        t.drv
            .session
            .legal_actions(THEM)
            .contains(&Action::ConfirmBlockers)
    );

    let forced = spell("Target creature attacks this turn if able.");
    let t = at_attackers(&[forced], &["t_bear", "t_spell"], aim);
    assert!(!may_stay_home(&t));

    let lure = spell(
        "Target creature gets +7/+7 and gains trample until end of turn. It must be blocked this turn if able.",
    );
    let mut t = at_attackers(&[lure], &["t_bear", "t_spell"], aim);
    let bear = t.on_table(ME, "t_bear").unwrap();
    attack(&mut t, bear);
    assert!(
        !t.drv
            .session
            .legal_actions(THEM)
            .contains(&Action::ConfirmBlockers)
    );

    for used in [false, true] {
        let t = at_attackers(std::slice::from_ref(&wall), &["t_wall"], |t| {
            if used {
                let wall = t.on_table(ME, "t_wall").unwrap();
                use_it(t, wall);
            }
        });
        let wall = t.on_table(ME, "t_wall").unwrap();
        let target = AttackTarget::Player { id: THEM };
        assert_eq!(
            magic_engine::combat::can_creature_attack(t.drv.session.state(), wall, target),
            used
        );
    }
}

#[test]
fn an_emblem_can_have_two_abilities() {
    let mut t = after(
        "You get an emblem with \"Creatures you control get +1/+1\" and \"Whenever you cast a creature spell, you gain 1 life.\"",
        &["t_bear"],
    );
    t.play(ME, "t_spell", vec![]);
    let before = life(&t, ME);
    t.play(ME, "t_bear", vec![]);
    t.settle();
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert_eq!((life(&t, ME) - before, t.size(bear)), (1, (3, 3)));
}

#[test]
fn a_copy_of_a_treasure_is_a_treasure() {
    let copy = card(
        "t_copy",
        "Test Copy",
        "{0}",
        "Sorcery",
        "Create a token that's a copy of target artifact you control.",
    );
    let mut t = Table::new(
        &[bear(), copy, spell("Create a Treasure token.")],
        &[&["t_spell", "t_copy"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let treasure = last(&t, ME);
    t.play(ME, "t_copy", vec![object(treasure)]);
    let copy = last(&t, ME);
    assert_ne!(copy, treasure);
    use_it(&mut t, copy);
    assert_eq!(t.tokens(ME), 1);
}

#[test]
fn a_keyword_given_to_something_does_what_it_does_on_a_card() {
    // Prowess on a token, from a spell, and from a permanent.
    let growing = [
        "Create a 1/1 red Monk creature token with prowess.",
        "Target creature gains prowess until end of turn.",
    ];
    for text in growing {
        let mut t = after(text, &["t_bear", "t_mana"]);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        let aim = if text.starts_with("Target") {
            vec![object(bear)]
        } else {
            vec![]
        };
        t.play(ME, "t_spell", aim);
        let it = last(&t, ME);
        let (power, _) = t.size(it);
        t.play(ME, "t_mana", vec![]);
        assert_eq!(t.size(it).0, power + 1, "{text}");
    }

    let lord = card(
        "t_lord",
        "Test Lord",
        "{0}",
        "Enchantment",
        "Creatures you control have undying.",
    );
    let mut t = Table::new(
        &[bear(), kill(), lord],
        &[&["t_lord", "t_bear", "t_kill"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_lord", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    let back = t.on_table(ME, "t_bear").expect("it came back");
    assert_eq!(t.size(back), (3, 3));
}

fn copies(what: &str) -> RawCardInput {
    creature("t_copy", "Test Copy", "1", what)
}

/// A giant with an ability of its own, a bear, and these in my hand and on my side.
fn among_giants(copy: RawCardInput, more: &[RawCardInput], times: usize) -> Table {
    let giant = creature("t_giant", "Test Giant", "7", "{0}: You gain 1 life.");
    let mut cards = vec![bear(), kill(), giant, copy];
    cards.extend_from_slice(more);
    let mut hand = vec!["t_giant", "t_bear", "t_kill"];
    hand.extend(vec!["t_copy"; times]);
    hand.extend(more.iter().map(|c| &*c.oracle_id));
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_giant", vec![]);
    t.play(ME, "t_bear", vec![]);
    t
}

/// The last thing it can do, aimed at this.
fn use_last(t: &mut Table, id: ObjectId, at: ObjectId) {
    let action = uses(t, id).pop().unwrap();
    t.drv.step(ME, action).unwrap();
    let target = object(at);
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.settle();
}

/// CR 707.9a: "except it has this ability". What copies the copy has it too, and when it becomes
/// something else, only what's said then counts.
#[test]
fn a_copy_keeps_this_ability() {
    let text =
        "{0}: This creature becomes a copy of another target creature, except it has this ability.";
    let mut t = among_giants(copies(text), &[], 2);
    t.play(ME, "t_copy", vec![]);
    t.play(ME, "t_copy", vec![]);
    let [one, two] = t.all(ME, "t_copy")[..] else {
        panic!("two of them")
    };
    let giant = t.on_table(ME, "t_giant").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();

    use_last(&mut t, one, giant);
    assert_eq!((t.size(one), uses(&t, one).len()), ((7, 7), 2));
    // The giant's, the one the copy has, and its own.
    use_last(&mut t, two, one);
    assert_eq!((t.size(two), uses(&t, two).len()), ((7, 7), 3));
    use_last(&mut t, one, bear);
    assert_eq!((t.size(one), uses(&t, one).len()), ((2, 2), 1));
    use_last(&mut t, one, giant);
    assert_eq!((t.size(one), uses(&t, one).len()), ((7, 7), 2));
}

/// "Except it has "..."", as it enters.
#[test]
fn a_clone_has_what_was_quoted() {
    let text = "You may have this creature enter as a copy of any creature on the battlefield, except it has \"When this creature becomes the target of a spell or ability, you gain 5 life.\"";
    let mut t = among_giants(copies(text), &[], 1);
    let giant = t.on_table(ME, "t_giant").unwrap();
    t.play(ME, "t_copy", vec![]);
    t.say(ChoiceAnswer::PickObject { id: giant });
    t.finish();
    let copy = t.on_table(ME, "t_copy").unwrap();
    assert_eq!((t.size(copy), uses(&t, copy).len()), ((7, 7), 1));
    let before = life(&t, ME);
    t.play(ME, "t_kill", vec![object(copy)]);
    assert_eq!(life(&t, ME), before + 5);
}

/// The same for a token, and what copies the token.
#[test]
fn a_token_copy_has_what_was_quoted() {
    let make = |id: &str, text: &str| card(id, &format!("Test {id}"), "{0}", "Sorcery", text);
    let more = [
        make(
            "t_make",
            "Create a token that's a copy of target creature, except it has \"{0}: You gain 9 life.\"",
        ),
        make(
            "t_again",
            "Create a token that's a copy of target creature.",
        ),
    ];
    let mut t = among_giants(copies(""), &more, 0);
    let giant = t.on_table(ME, "t_giant").unwrap();
    t.play(ME, "t_make", vec![object(giant)]);
    let token = last(&t, ME);
    assert_eq!((t.size(token), uses(&t, token).len()), ((7, 7), 2));
    t.play(ME, "t_again", vec![object(token)]);
    let again = last(&t, ME);
    assert!(again != token);
    assert_eq!((t.size(again), uses(&t, again).len()), ((7, 7), 2));
}

/// It's gone when it stops being a copy.
#[test]
fn what_a_copy_has_ends_with_it() {
    let text = "{0}: This creature becomes a copy of another target creature until end of turn, except it has \"{0}: You gain 9 life.\"";
    let mut t = among_giants(copies(text), &[], 1);
    t.play(ME, "t_copy", vec![]);
    let copy = t.on_table(ME, "t_copy").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();
    use_last(&mut t, copy, bear);
    assert_eq!((t.size(copy), uses(&t, copy).len()), ((2, 2), 1));
    let before = life(&t, ME);
    use_it(&mut t, copy);
    assert_eq!(life(&t, ME), before + 9);
    t.main(3);
    assert_eq!((t.size(copy), uses(&t, copy).len()), ((1, 1), 1));
    let life_now = life(&t, ME);
    use_last(&mut t, copy, bear);
    assert_eq!(life(&t, ME), life_now, "that's becoming a copy again");
}

/// "And equip {0}", given to something that isn't an Equipment by itself. It could be used, and
/// nothing happened.
#[test]
fn equip_attaches_it() {
    let text = "Noncreature artifacts you control are Equipment in addition to their other types and \
                have \"Equipped creature gets +2/+0\" and equip {0}.";
    let it = card("t_it", "Test It", "{0}", "Enchantment", text);
    let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "");
    let mut t = Table::new(
        &[it, rock, bear()],
        &[&["t_it", "t_rock", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    for id in ["t_it", "t_rock", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    let (rock, bear) = (
        t.on_table(ME, "t_rock").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    t.activate(ME, rock, &[object(bear)]);
    t.finish();
    assert_eq!(t.attached_to(rock), Some(bear));
    assert_eq!(t.size(bear), (4, 2));
}
