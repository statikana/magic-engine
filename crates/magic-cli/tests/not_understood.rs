//! A card only counts as automatic when all of it was understood: every word was read
//! (`unread_words.rs`), and nothing in it points at what can't be there (`points_at_nothing.rs`).
//! And what those two turned up, played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use table::*;

fn artifact(text: &str) -> RawCardInput {
    card("t_it", "Test It", "{0}", "Artifact", text)
}

fn sorcery(text: &str) -> RawCardInput {
    card("t_it", "Test It", "{0}", "Sorcery", text)
}

fn automatic(card: RawCardInput) -> bool {
    let bundle = magic_compiler::compile_bundle(&[card], vec![]).unwrap();
    bundle.cards[0].fully_supported
}

#[test]
fn a_word_nobody_read_is_said() {
    let play = "{T}: Exile the top card of your library. You may play that card";
    assert!(automatic(artifact(&format!("{play} this turn."))));
    assert!(!automatic(artifact(&format!(
        "{play} until you exile another card with this artifact."
    ))));
    let dig = "Look at the top four cards of your library. Put one of them into your hand and the rest on the bottom of your library in";
    assert!(automatic(sorcery(&format!("{dig} any order."))));
    assert!(automatic(sorcery(&format!("{dig} a random order."))));
}

/// It's said on the card which part it was, and the rest still works.
#[test]
fn the_rest_of_the_card_still_works() {
    let text = "{T}: Exile the top card of your library. You may play that card until you exile another card with this artifact.\n{0}: You gain 1 life.";
    let bundle = magic_compiler::compile_bundle(&[artifact(text)], vec![]).unwrap();
    let all = &bundle.cards[0].faces[0].abilities;
    let left_out: Vec<_> = all
        .iter()
        .filter_map(|a| match a {
            magic_ir::AbilityDef::Unsupported(u) => Some(u.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(left_out.len(), 1);
    assert!(
        left_out[0].ends_with("another card with ~."),
        "{left_out:?}"
    );
    assert_eq!(all.len(), 3);
}

/// Each of these once called itself automatic and did something else.
#[test]
fn what_cant_be_done_yet_is_said() {
    let creature = |text: &str| creature("t_it", "Test It", "2", text);
    for said in [
        creature(
            "{T}: Choose target permanent you control. Creatures you control gain protection from \
             each of that permanent's colors until end of turn.",
        ),
        creature("Elves you control have protection from Ring-bearers."),
        creature(
            "As long as this card is in your graveyard, each Human creature you control enters \
             with an additional +1/+1 counter on it.",
        ),
        sorcery("Exile target attacking creature and all Equipment attached to it."),
        sorcery("You may cast a creature spell from your graveyard this turn."),
        sorcery(
            "Each player chooses a color. Then exile each permanent unless it's colorless or it's \
             only the color its controller chose.",
        ),
        creature(
            "When Test It enters, sacrifice it unless you sacrifice a creature, pay 3 life, and have \
             target opponent draw three cards.",
        ),
    ] {
        let text = said.oracle_text.clone();
        assert!(!automatic(said), "{text:?}");
    }
    assert!(automatic(sorcery(
        "Prevent all damage that would be dealt to you this turn."
    )));
    assert!(automatic(creature("Protection from Demons and from white")));
}

/// "Enchanted player's graveyard" isn't read, and then whatever went anywhere was exiled.
#[test]
fn half_a_rule_isnt_followed() {
    let odd = "If a card would be put into enchanted player's graveyard from anywhere, exile it \
               instead.";
    let bundle = magic_compiler::compile_bundle(&[artifact(odd)], vec![]).unwrap();
    let all = &bundle.cards[0].faces[0].abilities;
    assert!(matches!(all[..], [magic_ir::AbilityDef::Unsupported(_)]));
}

#[test]
fn what_points_at_nothing_is_said() {
    let creature = |text: &str| creature("t_it", "Test It", "2", text);
    for fine in [
        creature("When Test It dies, return it to its owner's hand."),
        creature("Whenever Test It attacks, put a +1/+1 counter on it."),
        creature("Whenever you gain life, put that many +1/+1 counters on Test It."),
        creature("Whenever you gain life, return Test It from your graveyard to your hand."),
        creature("You may cast Test It from your graveyard as long as you control a Swamp."),
        creature("{0}, Discard Test It: Shuffle Test It into your library from your graveyard."),
        artifact("{2}: Test It becomes a 3/3 Golem artifact creature until end of turn."),
        artifact("{T}: Remove all counters from target creature."),
        artifact("Exile Test It from your hand: Add {R}."),
    ] {
        assert!(automatic(fine.clone()), "{}", fine.oracle_text);
    }
    for odd in [
        // It's in exile by then, and looked for in the graveyard.
        creature("{2}, Exile Test It: Return it to the battlefield under its owner's control."),
        // There's no "that much" in attacking.
        creature("Whenever a creature you control attacks, you gain that much life."),
        creature("When Test It enters, create X 1/1 white Spirit creature tokens."),
        // Whoever that is then.
        artifact("{T}: Each player may sacrifice a creature. If they do, they gain 5 life."),
        // When that is, nobody reads yet, and it isn't part of the price.
        creature("Test It has haste and ward {1} as long as it was cast."),
        // Both, or only the second?
        artifact(
            "{T}: Tap Test It and up to one target creature. They don't untap during their controllers' next untap steps.",
        ),
        // "That creature" isn't this one, and nobody says which.
        creature("At the beginning of your upkeep, put a +1/+1 counter on that creature."),
        artifact(
            "{T}, Sacrifice Test It: Creatures that share a creature type with it get +1/+1 until end of turn.",
        ),
    ] {
        assert!(!automatic(odd.clone()), "{}", odd.oracle_text);
    }
}

fn with(cards: &[RawCardInput], hand: &[&str], theirs: &[&str]) -> Table {
    let mut all = vec![bear(), mana()];
    all.extend(cards.iter().cloned());
    let mut mine = vec!["t_bear"];
    mine.extend(hand);
    let mut other = vec!["t_bear"];
    other.extend(theirs);
    let mut t = Table::new(&all, &[&mine, &other]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t
}

fn life(t: &Table, seat: usize) -> i32 {
    t.drv.session.state().players()[seat].life
}

/// Goes on until nothing is left to do, saying yes, and otherwise whatever `pick` wants or what's
/// offered first.
fn finish(t: &mut Table, pick: impl Fn(&[Action]) -> Option<Action>) {
    for _ in 0..80 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let yes = |a: &&Action| {
            matches!(
                a,
                Action::Answer {
                    answer: ChoiceAnswer::YesNo { value: true },
                    ..
                }
            )
        };
        let a = if quiet {
            Action::PassPriority
        } else {
            pick(&legal)
                .or_else(|| legal.iter().find(yes).cloned())
                .unwrap_or_else(|| legal[0].clone())
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends: {:?}", t.drv.decision());
}

fn cast(t: &mut Table, pick: impl Fn(&[Action]) -> Option<Action>) {
    let object = t.in_hand(ME, "t_it");
    let from_zone = magic_ir::Zone::Hand;
    let begin = Action::BeginCast {
        object,
        option_id: 0,
        from_zone,
    };
    t.drv.step(ME, begin).unwrap();
    finish(t, pick);
}

/// Without a count of its own, "this way" once was 0 whenever it wasn't about cards drawn or milled.
#[test]
fn this_way_counts_what_was_done() {
    let gain = "You gain 2 life for each";
    for (text, gained) in [
        (format!("Draw two cards. {gain} card drawn this way."), 4),
        (format!("Mill three cards. {gain} card milled this way."), 6),
        (
            format!("Exile all creatures you control. {gain} creature exiled this way."),
            2,
        ),
        (
            format!("Sacrifice all creatures you control. {gain} creature sacrificed this way."),
            2,
        ),
        (
            format!("Tap all creatures you control. {gain} creature tapped this way."),
            2,
        ),
    ] {
        let mut t = with(&[sorcery(&text)], &["t_it"], &[]);
        t.main(3);
        cast(&mut t, |_| None);
        assert_eq!(life(&t, 0), 20 + gained, "{text}");
    }
}

/// All of what a copy is "except" was once looked for, but only some of it found.
#[test]
fn a_copy_is_different_in_every_way_it_says() {
    let copy = "Create a token that's a copy of target creature you control, except";
    let made = |except: &str| {
        let mut t = with(&[sorcery(&format!("{copy} {except}"))], &["t_it"], &[]);
        t.main(3);
        cast(&mut t, |_| None);
        let state = t.drv.session.state();
        let mine = &state.players()[0].battlefield;
        let token = mine.iter().find(|&&o| state.object(o).unwrap().is_token());
        let e = state.evaluate_board().get(*token.unwrap()).unwrap().clone();
        let size = e.pt.map(|pt| (pt.power, pt.toughness));
        (size, e.types, e.colors, e.subtypes.len())
    };
    use magic_ir::{CardTypeMask as T, ColorMask as C};
    let none = C::empty();
    assert_eq!(
        made("it's an artifact in addition to its other types."),
        (Some((2, 2)), T::ARTIFACT | T::CREATURE, none, 1)
    );
    assert_eq!(
        made("it's a 4/4 black Zombie in addition to its other types and it has flying."),
        (Some((4, 4)), T::CREATURE, C::B, 2)
    );
    assert_eq!(
        made("it isn't legendary and it's a 1/1 green Frog."),
        (Some((1, 1)), T::CREATURE, C::G, 1)
    );
    assert_eq!(
        made("it's an artifact and it loses all other card types.").1,
        T::ARTIFACT
    );
    assert!(!automatic(sorcery(&format!(
        "{copy} it doesn't copy that creature's color."
    ))));
    assert!(automatic(sorcery(&format!(
        "{copy} it has \"{{T}}: You gain 1 life.\""
    ))));
}

#[test]
fn it_becomes_as_big_as_its_mana_value() {
    let text = "Target noncreature artifact becomes an artifact creature with power and toughness each equal to its mana value until end of turn.";
    let rock = card("t_rock", "Test Rock", "{3}", "Artifact", "");
    let mut t = with(&[sorcery(text), rock], &["t_it", "t_mana", "t_rock"], &[]);
    t.main(3);
    t.mana(ME);
    t.play(ME, "t_rock", vec![]);
    let rock = t.on_table(ME, "t_rock").unwrap();
    let at = Action::SelectTarget {
        target: object(rock),
    };
    cast(&mut t, |all| all.contains(&at).then(|| at.clone()));
    assert_eq!(t.size(rock), (3, 3));
}

/// "You may choose both" once was "you have to".
#[test]
fn may_choose_both_is_up_to_you() {
    let modes = "\n• You gain 1 life.\n• You gain 5 life.";
    let may = format!(
        "Choose one. If you control a creature as you cast this spell, you may choose both instead.{modes}"
    );
    let must = format!(
        "Choose one. If you control a creature as you cast this spell, choose both instead.{modes}"
    );
    for (text, gained) in [(&may, 1), (&must, 6)] {
        let mut t = with(&[sorcery(text)], &["t_it"], &[]);
        t.main(3);
        cast(&mut t, |all| {
            let done = |a: &&Action| {
                matches!(
                    a,
                    Action::Answer {
                        answer: ChoiceAnswer::DonePicking,
                        ..
                    }
                )
            };
            all.iter().find(done).cloned()
        });
        assert_eq!(life(&t, 0), 20 + gained, "{text}");
    }
}

#[test]
fn an_artifact_and_an_enchantment_are_two_things() {
    let text = "If you control an artifact and an enchantment, you gain 3 life.";
    let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "");
    let song = card("t_song", "Test Song", "{0}", "Enchantment", "");
    let cards = [sorcery(text), rock, song];
    for (also, gained) in [(vec!["t_rock"], 0), (vec!["t_rock", "t_song"], 3)] {
        let hand = [vec!["t_it"], also.clone()].concat();
        let mut t = with(&cards, &hand, &[]);
        t.main(3);
        for id in also {
            t.play(ME, id, vec![]);
        }
        cast(&mut t, |_| None);
        assert_eq!(life(&t, 0), 20 + gained);
    }
}

/// "If a creature attacking causes ...": not whatever else does.
#[test]
fn only_what_it_names_triggers_again() {
    let twice = |what: &str| {
        let text = format!(
            "If {what} causes a triggered ability of a permanent you control to trigger, that ability triggers an additional time."
        );
        let cleric = creature(
            "t_cleric",
            "Test Cleric",
            "2",
            "When Test Cleric enters, you gain 1 life.",
        );
        let mut t = with(&[artifact(&text), cleric], &["t_it", "t_cleric"], &[]);
        t.main(3);
        t.play(ME, "t_it", vec![]);
        t.play(ME, "t_cleric", vec![]);
        life(&t, 0) - 20
    };
    assert_eq!(twice("a creature entering"), 2);
    assert_eq!(twice("an artifact or creature entering the battlefield"), 2);
    assert_eq!(twice("a land or Wall you control entering"), 1);
    assert_eq!(twice("a creature attacking"), 1);
    assert_eq!(twice("a creature dying"), 1);
    let odd = "If a creature being sold causes a triggered ability of a permanent you control to trigger, that ability triggers an additional time.";
    assert!(!automatic(artifact(odd)));
}

fn can_use(t: &Table, who: magic_engine::PlayerId, of: ObjectId) -> bool {
    t.drv.session.legal_actions(who).iter().any(|a| match a {
        Action::BeginActivate { object, .. } | Action::TapMana { object, .. } => *object == of,
        _ => false,
    })
}

/// Both halves of "can't cast spells or activate abilities", and only in your turn.
#[test]
fn opponents_cant_use_what_they_have_in_your_turn() {
    let text = "During your turn, your opponents can't cast spells or activate abilities of artifacts, creatures, or enchantments.";
    let well = card(
        "t_well",
        "Test Well",
        "{0}",
        "Artifact",
        "{0}: You gain 1 life.",
    );
    let mut t = with(
        &[creature("t_it", "Test It", "2", text), well],
        &["t_it"],
        &["t_well", "t_mana"],
    );
    t.play(THEM, "t_well", vec![]);
    t.play(THEM, "t_mana", vec![]);
    let theirs = [
        t.on_table(THEM, "t_well").unwrap(),
        t.on_table(THEM, "t_mana").unwrap(),
    ];
    t.main(3);
    let theirs_can = |t: &mut Table| {
        t.drv.step(ME, Action::PassPriority).unwrap();
        assert_eq!(t.drv.session.current_actor(), Some(THEM));
        theirs.map(|o| can_use(t, THEM, o))
    };
    assert_eq!(theirs_can(&mut t), [true, true]);
    t.main(5);
    t.play(ME, "t_it", vec![]);
    assert_eq!(theirs_can(&mut t), [false, false]);
    t.main(6);
    assert_eq!(theirs.map(|o| can_use(&t, THEM, o)), [true, true]);
}
