//! What ability words stand for, played once: each condition when it isn't true and when it is, each
//! trigger, and the actions that cards only call by name.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, ObjectId};
use magic_ir::GamePhase;
use table::*;

/// What the tests play around the card they look at.
fn around() -> Vec<RawCardInput> {
    let free = |id: &str, name: &str, line: &str, text: &str| card(id, name, "{0}", line, text);
    vec![
        bear(),
        kill(),
        // So there are Armies.
        free(
            "t_host",
            "Test Host",
            "Sorcery",
            "Create a 1/1 black Orc Army creature token.",
        ),
        free("t_relic", "Test Relic", "Artifact", ""),
        free("t_glow", "Test Glow", "Enchantment", ""),
        free("t_opt", "Test Opt", "Instant", "Draw a card."),
        free("t_loot", "Test Loot", "Sorcery", "Discard a card."),
        free("t_dump", "Test Dump", "Sorcery", "Discard your hand."),
        free(
            "t_shock",
            "Test Shock",
            "Sorcery",
            "~ deals 1 damage to target creature.",
        ),
        free("t_sip", "Test Sip", "Sorcery", "You gain 3 life."),
        free(
            "t_drain",
            "Test Drain",
            "Sorcery",
            "Each player loses 16 life.",
        ),
        free(
            "t_sting",
            "Test Sting",
            "Sorcery",
            "Each opponent gets three poison counters.",
        ),
        free(
            "t_grow",
            "Test Grow",
            "Sorcery",
            "Put a +1/+1 counter on target creature.",
        ),
        free("t_twist", "Test Twist", "Sorcery", "Tap target creature."),
        creature("t_one", "Test One", "1", ""),
        creature("t_three", "Test Three", "3", ""),
        creature("t_big", "Test Big", "5", ""),
        card("t_forest", "Forest", "", "Basic Land — Forest", ""),
        card(
            "t_grove",
            "Test Grove",
            "",
            "Land — Forest Island",
            "({T}: Add {G} or {U}.)",
        ),
    ]
}

fn at_the_table(it: RawCardInput) -> Table {
    let mut cards = around();
    let mut hand: Vec<String> = cards.iter().map(|c| c.oracle_id.clone()).collect();
    hand.extend(["t_it", "t_loot", "t_loot", "t_loot", "t_big"].map(String::from));
    cards.push(it);
    let hand: Vec<&str> = hand.iter().map(String::as_str).collect();
    let mut t = Table::new(&cards, &[&hand, &["t_bear", "t_kill"]]);
    t.main(1);
    t
}

/// Puts it from my hand into my graveyard.
fn bin(t: &mut Table, id: &str) {
    t.cast(ME, "t_loot", vec![]);
    t.settle();
    let card = t.in_hand(ME, id);
    t.say(ChoiceAnswer::PickObject { id: card });
    t.finish();
}

fn put(t: &mut Table, ids: &[&str]) {
    for id in ids {
        t.play(ME, id, vec![]);
    }
}

fn aim(t: &mut Table, id: &str, at: &str) {
    let at = t.on_table(ME, at).unwrap();
    t.play(ME, id, vec![object(at)]);
    t.finish();
}

fn attack_with(t: &mut Table, turn: u32, ids: &[&str]) {
    t.main(turn);
    let all: Vec<ObjectId> = ids.iter().map(|id| t.on_table(ME, id).unwrap()).collect();
    t.attack(&all);
    t.drv.advance_to(turn, GamePhase::Main2, 64);
}

fn land(t: &mut Table, id: &str) {
    let object = t.in_hand(ME, id);
    let all = t.drv.session.legal_actions(ME);
    let play = all
        .into_iter()
        .find(|a| matches!(a, Action::PlayLand { object: o, .. } if *o == object));
    t.drv.step(ME, play.expect("a land drop")).unwrap();
    t.finish();
}

type Before = fn(&mut Table);

/// What each condition needs, and what comes before it isn't true.
#[test]
fn conditions() {
    let all: &[(&str, Before)] = &[
        ("you control three or more artifacts", |t| {
            put(t, &["t_relic", "t_relic", "t_relic"]);
        }),
        ("there are seven or more cards in your graveyard", |t| {
            for id in ["t_bear", "t_relic", "t_glow", "t_big"] {
                bin(t, id);
            }
        }),
        (
            "there are four or more card types among cards in your graveyard",
            |t| {
                for id in ["t_bear", "t_relic", "t_glow"] {
                    bin(t, id);
                }
            },
        ),
        (
            "there are four or more permanent cards in your graveyard",
            |t| {
                for id in ["t_bear", "t_relic", "t_glow", "t_big"] {
                    bin(t, id);
                }
            },
        ),
        ("you descended this turn", |t| bin(t, "t_relic")),
        (
            "there are two or more instant and/or sorcery cards in your graveyard",
            |t| put(t, &["t_opt", "t_sip"]),
        ),
        ("a creature died this turn", |t| {
            put(t, &["t_bear"]);
            aim(t, "t_kill", "t_bear");
        }),
        (
            "a permanent left the battlefield under your control this turn",
            |t| {
                put(t, &["t_bear"]);
                aim(t, "t_kill", "t_bear");
            },
        ),
        ("you attacked this turn", |t| {
            put(t, &["t_bear"]);
            attack_with(t, 3, &["t_bear"]);
        }),
        ("you control a creature with power 4 or greater", |t| {
            put(t, &["t_big"]);
        }),
        ("creatures you control have total power 8 or greater", |t| {
            put(t, &["t_big", "t_three"]);
        }),
        (
            "you control three or more creatures with different powers",
            |t| put(t, &["t_one", "t_bear", "t_three"]),
        ),
        ("an opponent has three or more poison counters", |t| {
            put(t, &["t_sting"]);
        }),
        ("you have 5 or less life", |t| put(t, &["t_drain"])),
        ("an opponent lost life this turn", |t| put(t, &["t_drain"])),
        ("you gained life this turn", |t| put(t, &["t_sip"])),
        ("you gained 3 or more life this turn", |t| {
            put(t, &["t_sip"])
        }),
        ("you've drawn two or more cards this turn", |t| {
            put(t, &["t_opt", "t_opt"]);
        }),
        ("you control a creature with a counter on it", |t| {
            put(t, &["t_bear"]);
            aim(t, "t_grow", "t_bear");
        }),
        (
            "two or more nonland permanents entered the battlefield under your control this turn",
            |t| put(t, &["t_relic", "t_glow"]),
        ),
        ("you've cast another spell this turn", |t| {
            put(t, &["t_sip"])
        }),
        ("you've cast a creature spell this turn", |t| {
            put(t, &["t_bear"]);
        }),
        ("you discarded a card this turn", |t| bin(t, "t_bear")),
        ("you control an artifact and an enchantment", |t| {
            put(t, &["t_relic", "t_glow"]);
        }),
        (
            "a land entered the battlefield under your control this turn",
            |t| {
                land(t, "t_forest");
            },
        ),
        ("you control a tapped creature", |t| {
            put(t, &["t_bear"]);
            aim(t, "t_twist", "t_bear");
        }),
    ];
    let mut wrong = vec![];
    for (text, before) in all {
        // Some are only read in a trigger.
        let spell = format!("If {text}, you gain 10 life.");
        let spell = card("t_it", "Test It", "{0}", "Sorcery", &spell);
        let enters = format!("When this artifact enters, if {text}, you gain 10 life.");
        let enters = card("t_it", "Test It", "{0}", "Artifact", &enters);
        let read =
            |it: &&RawCardInput| std::panic::catch_unwind(|| at_the_table((*it).clone())).is_ok();
        let Some(it) = [&spell, &enters].into_iter().find(read) else {
            wrong.push(format!("{text}: not automatic"));
            continue;
        };
        for (is_true, gained) in [(false, 0), (true, 10)] {
            let mut t = at_the_table(it.clone());
            if is_true {
                before(&mut t);
            }
            let life = t.life(ME);
            put(&mut t, &["t_it"]);
            t.finish();
            if t.life(ME) - life != gained {
                wrong.push(format!("{text}, {is_true}: {}", t.life(ME) - life));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// How often each trigger happens.
#[test]
fn triggers() {
    let all: &[(&str, &str, Before, i32)] = &[
        (
            "Artifact",
            "Whenever a land you control enters",
            |t| land(t, "t_forest"),
            1,
        ),
        (
            "Creature — Bear",
            "Whenever you cast a spell that targets this creature",
            |t| {
                aim(t, "t_grow", "t_it");
                put(t, &["t_sip"]);
            },
            1,
        ),
        (
            "Artifact",
            "Whenever an enchantment you control enters",
            |t| put(t, &["t_glow", "t_relic"]),
            1,
        ),
        (
            "Artifact",
            "Whenever you cast or copy an instant or sorcery spell",
            |t| put(t, &["t_opt", "t_relic"]),
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature is dealt damage",
            |t| aim(t, "t_shock", "t_it"),
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature becomes untapped",
            |t| {
                aim(t, "t_twist", "t_it");
                t.main(3);
            },
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature becomes tapped",
            |t| aim(t, "t_twist", "t_it"),
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature and at least two other creatures attack",
            |t| {
                put(t, &["t_bear", "t_one"]);
                attack_with(t, 3, &["t_it", "t_bear", "t_one"]);
            },
            1,
        ),
        (
            "Creature — Bear",
            "Whenever another creature you control enters",
            |t| put(t, &["t_bear", "t_one", "t_relic"]),
            2,
        ),
        (
            "Artifact",
            "Whenever you cast your second spell each turn",
            |t| put(t, &["t_relic", "t_glow", "t_sip"]),
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature becomes the target of a spell or ability you control for the first time each turn",
            |t| {
                aim(t, "t_grow", "t_it");
                aim(t, "t_twist", "t_it");
            },
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature attacks, if you attacked with creatures with total power 6 or greater this combat",
            |t| {
                put(t, &["t_big"]);
                attack_with(t, 3, &["t_it", "t_big"]);
            },
            1,
        ),
        (
            "Artifact",
            "Whenever you gain life",
            |t| put(t, &["t_sip"]),
            1,
        ),
        (
            "Artifact",
            "Whenever you discard a card",
            |t| bin(t, "t_bear"),
            1,
        ),
        (
            "Artifact",
            "Whenever you draw your second card each turn",
            |t| put(t, &["t_opt", "t_opt", "t_opt"]),
            1,
        ),
        (
            "Artifact",
            "Whenever one or more +1/+1 counters are put on a creature you control",
            |t| {
                put(t, &["t_bear"]);
                aim(t, "t_grow", "t_bear");
            },
            1,
        ),
        (
            "Artifact",
            "Whenever an opponent loses life",
            |t| put(t, &["t_drain"]),
            1,
        ),
        (
            "Creature — Bear",
            "Whenever this creature mutates",
            |_| {},
            0,
        ),
    ];
    let mut wrong = vec![];
    for (line, when, then, times) in all {
        // Each of them loses a life, so that the life I gain is nobody else's.
        let text = format!("{when}, each opponent mills two cards.");
        let it = RawCardInput {
            type_line: (*line).into(),
            ..creature("t_it", "Test It", "2", &text)
        };
        let made = std::panic::catch_unwind(|| at_the_table(it.clone()));
        let Ok(mut t) = made else {
            wrong.push(format!("{when}: not automatic"));
            continue;
        };
        put(&mut t, &["t_it"]);
        then(&mut t);
        t.finish();
        let gone = t.drv.session.state().player(THEM).unwrap().graveyard.len();
        if gone as i32 != 2 * times {
            wrong.push(format!("{when}: {gone} cards"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn how_many() {
    let all: &[(&str, Before, i32)] = &[
        (
            "creature cards in your graveyard",
            |t| {
                bin(t, "t_bear");
                bin(t, "t_big");
            },
            2,
        ),
        (
            "basic land types among lands you control",
            |t| land(t, "t_grove"),
            2,
        ),
        (
            "card types among cards in your graveyard",
            |t| bin(t, "t_bear"),
            2,
        ),
        ("opponents you have", |_| {}, 1),
        (
            "spells you've cast this turn",
            |t| put(t, &["t_relic", "t_glow"]),
            3,
        ),
        (
            "artifacts you control",
            |t| put(t, &["t_relic", "t_relic"]),
            2,
        ),
        ("colors among permanents you control", |_| {}, 0),
    ];
    let mut wrong = vec![];
    for (each, before, many) in all {
        let it = card(
            "t_it",
            "Test It",
            "{0}",
            "Sorcery",
            &format!("You gain X life, where X is the number of {each}."),
        );
        let made = std::panic::catch_unwind(|| at_the_table(it.clone()));
        let Ok(mut t) = made else {
            wrong.push(format!("{each}: not automatic"));
            continue;
        };
        before(&mut t);
        let life = t.life(ME);
        put(&mut t, &["t_it"]);
        t.finish();
        if t.life(ME) - life != *many {
            wrong.push(format!("{each}: {} instead of {many}", t.life(ME) - life));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What I have on the table after a sorcery that says this: how many creatures, their power, and the
/// counters on them.
fn after(text: &str, before: Before) -> Option<(usize, i32, u32)> {
    let it = card("t_it", "Test It", "{0}", "Sorcery", text);
    let mut t = std::panic::catch_unwind(|| at_the_table(it)).ok()?;
    before(&mut t);
    put(&mut t, &["t_it"]);
    t.finish();
    let state = t.drv.session.state();
    let board = state.evaluate_board();
    let mine = &state.player(ME).unwrap().battlefield;
    let power = |id: &ObjectId| board.get(*id).and_then(|e| e.pt).map(|pt| pt.power);
    let powers: Vec<i32> = mine.iter().filter_map(power).collect();
    let counters = mine.iter().flat_map(|id| state.counters(*id).to_vec());
    let counters = counters.map(|(_, n)| n).sum();
    Some((powers.len(), powers.iter().sum(), counters))
}

/// Actions that cards only call by name.
#[test]
fn actions() {
    let grown: Before = |t| {
        put(t, &["t_bear"]);
        aim(t, "t_grow", "t_bear");
    };
    let bear: Before = |t| put(t, &["t_bear"]);
    let nothing: Before = |_| {};
    let all: &[(&str, Before, (usize, i32, u32))] = &[
        ("Proliferate.", grown, (1, 4, 2)),
        ("Manifest the top card of your library.", nothing, (1, 2, 0)),
        ("Manifest dread.", nothing, (1, 2, 0)),
        ("Cloak the top card of your library.", nothing, (1, 2, 0)),
        (
            "Create a 1/1 green Bear creature token, then populate.",
            nothing,
            (2, 2, 0),
        ),
        ("Incubate 2.", nothing, (0, 0, 2)),
        ("Bolster 2.", bear, (1, 4, 2)),
        ("Amass Orcs 2.", nothing, (1, 2, 2)),
        ("Investigate.", nothing, (0, 0, 0)),
        (
            "Double the number of +1/+1 counters on each creature you control.",
            grown,
            (1, 4, 2),
        ),
    ];
    let mut wrong = vec![];
    for (text, before, wanted) in all {
        match after(text, *before) {
            None => wrong.push(format!("{text} not automatic")),
            Some(got) if got != *wanted => wrong.push(format!("{text} {got:?} not {wanted:?}")),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The face-down creature is what the Equipment goes on.
#[test]
fn cloaked_and_dressed() {
    for how in ["cloak", "manifest"] {
        let text = format!(
            "When this Equipment enters, {how} the top card of your library, then attach this Equipment to it.\nEquipped creature gets +3/+3.\nEquip {{9}}"
        );
        let coat = card("t_it", "Test It", "{0}", "Artifact — Equipment", &text);
        let mut t = at_the_table(coat);
        put(&mut t, &["t_it"]);
        t.finish();
        let coat = t.on_table(ME, "t_it").unwrap();
        let who = t.attached_to(coat).expect("it's on somebody");
        assert_eq!(t.size(who), (5, 5), "{how}");
    }
}

/// What an opponent does doesn't count, what's gone does, and the kind matters.
#[test]
fn what_i_did_this_turn() {
    let look = |text: &str, before: Before| {
        let it = format!("When this artifact enters, if {text}, you gain 10 life.");
        let it = card("t_it", "Test It", "{0}", "Artifact", &it);
        let mut t = at_the_table(it);
        before(&mut t);
        let life = t.life(ME);
        put(&mut t, &["t_it"]);
        t.finish();
        t.life(ME) - life == 10
    };
    let two = "you've cast two or more noncreature spells this turn";
    // The artifact that asks is one.
    assert!(look(two, |t| put(t, &["t_sip"])));
    assert!(!look(two, |t| put(t, &["t_bear"])));
    let another = "you've cast another spell this turn";
    assert!(!look(another, |_| {}));
    let entered =
        "two or more nonland permanents entered the battlefield under your control this turn";
    // The artifact itself and a creature that has died since.
    assert!(look(entered, |t| {
        put(t, &["t_bear"]);
        aim(t, "t_kill", "t_bear");
    }));
    assert!(!look(entered, |t| land(t, "t_forest")));
}

/// Somebody else's spells aren't mine.
#[test]
fn their_spells_dont_count() {
    let it = creature(
        "t_it",
        "Test It",
        "1",
        "This creature gets +5/+5 as long as you've cast two or more spells this turn.",
    );
    let trick = card(
        "t_trick",
        "Test Trick",
        "{0}",
        "Instant",
        "You gain 1 life.",
    );
    let mut t = Table::new(
        &[bear(), it, trick],
        &[&["t_it", "t_trick"], &["t_trick", "t_trick", "t_trick"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let me = t.on_table(ME, "t_it").unwrap();
    while t.drv.session.current_actor() != Some(THEM) {
        t.drv.pass_priority();
    }
    t.play(THEM, "t_trick", vec![]);
    assert_eq!(t.size(me), (1, 1));
    t.main(3);
    t.play(ME, "t_trick", vec![]);
    assert_eq!(t.size(me), (1, 1));
    t.play(ME, "t_trick", vec![]);
    assert_eq!(t.size(me), (6, 6));
}

/// The same asked by something that's always there, while the board is worked out.
#[test]
fn as_long_as_ive_cast_one() {
    let it = creature(
        "t_it",
        "Test It",
        "1",
        "This creature gets +5/+5 as long as you've cast a noncreature spell this turn.",
    );
    let mut t = at_the_table(it);
    put(&mut t, &["t_it", "t_bear"]);
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (1, 1));
    put(&mut t, &["t_sip"]);
    assert_eq!(t.size(it), (6, 6));
    t.main(3);
    assert_eq!(t.size(it), (1, 1));
}

/// CR 702.131: with ten permanents, for the rest of the game.
#[test]
fn the_citys_blessing() {
    let it = creature(
        "t_it",
        "Test It",
        "1",
        "Ascend (If you control ten or more permanents, you get the city's blessing for the rest of the game.)\nThis creature gets +5/+5 as long as you have the city's blessing.",
    );
    let crowd = card(
        "t_crowd",
        "Test Crowd",
        "{0}",
        "Sorcery",
        "Create eight 1/1 green Bear creature tokens.",
    );
    let hand = ["t_it", "t_crowd", "t_bear", "t_kill"];
    let mut t = Table::new(&[bear(), kill(), it, crowd], &[&hand, &["t_bear"]]);
    t.main(1);
    put(&mut t, &["t_it", "t_crowd"]);
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (1, 1), "nine");
    put(&mut t, &["t_bear"]);
    assert_eq!(t.size(it), (6, 6), "ten");
    aim(&mut t, "t_kill", "t_bear");
    assert_eq!(t.size(it), (6, 6), "it stays");
}

/// At least one for each, and as I like.
#[test]
fn distribute() {
    for (text, shares) in [
        (
            "Distribute three +1/+1 counters among one, two, or three target creatures you control.",
            vec![1, 2],
        ),
        (
            "Distribute two +1/+1 counters among up to two target creatures.",
            vec![1, 1],
        ),
        (
            "Distribute four +1/+1 counters among any number of target creatures.",
            vec![4],
        ),
    ] {
        let it = card("t_it", "Test It", "{0}", "Sorcery", text);
        let mut t = at_the_table(it);
        put(&mut t, &["t_bear", "t_one"]);
        let both = [
            t.on_table(ME, "t_bear").unwrap(),
            t.on_table(ME, "t_one").unwrap(),
        ];
        let sizes = both.map(|id| t.size(id).0);
        let spell = t.in_hand(ME, "t_it");
        let way = t.offered(ME, spell).remove(0);
        t.drv.step(ME, way).unwrap();
        for id in both.iter().take(shares.len()) {
            t.drv
                .step(
                    ME,
                    Action::SelectTarget {
                        target: object(*id),
                    },
                )
                .unwrap();
        }
        if t.drv
            .session
            .legal_actions(ME)
            .contains(&Action::DoneTargets)
        {
            t.drv.step(ME, Action::DoneTargets).unwrap();
        }
        for (id, n) in both.iter().zip(&shares) {
            let share = Action::AssignDivision {
                target: object(*id),
                amount: *n,
            };
            // The last one gets what's left.
            if t.drv.session.legal_actions(ME).contains(&share) {
                t.drv.step(ME, share).unwrap();
            }
        }
        t.finish();
        for ((id, before), n) in both.iter().zip(sizes).zip(&shares) {
            assert_eq!(t.size(*id).0, before + *n as i32, "{text}");
        }
    }
}

/// "Those creatures get +2/+2 instead", and "you may ... instead" when I don't.
#[test]
fn instead() {
    let dead: Before = |t| {
        put(t, &["t_bear", "t_one"]);
        aim(t, "t_kill", "t_bear");
    };
    let alive: Before = |t| put(t, &["t_one"]);
    let text = "Creatures you control get +1/+1 until end of turn. If a creature died this turn, those creatures get +4/+4 until end of turn instead.";
    for (before, size) in [(alive, 2), (dead, 5)] {
        let it = card("t_it", "Test It", "{0}", "Sorcery", text);
        let mut t = at_the_table(it);
        before(&mut t);
        put(&mut t, &["t_it"]);
        let one = t.on_table(ME, "t_one").unwrap();
        assert_eq!(t.size(one), (size, size));
    }
    let text = "Destroy target creature. If you gained life this turn, you may return that creature to its owner's hand instead.";
    for (gained, yes) in [(false, true), (true, true), (true, false)] {
        let it = card("t_it", "Test It", "{0}", "Sorcery", text);
        let mut t = at_the_table(it);
        put(&mut t, &["t_one"]);
        if gained {
            put(&mut t, &["t_sip"]);
        }
        let (one, hand) = (t.on_table(ME, "t_one").unwrap(), t.hand(ME));
        t.play(ME, "t_it", vec![object(one)]);
        if gained {
            t.say(ChoiceAnswer::YesNo { value: yes });
        }
        t.finish();
        assert!(t.on_table(ME, "t_one").is_none());
        let back = usize::from(gained && yes);
        assert_eq!(t.hand(ME), hand - 1 + back, "{gained} {yes}");
    }
}
