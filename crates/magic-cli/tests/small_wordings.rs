//! Wordings that each stand on a card or a few, played.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn spell(id: &str, text: &str) -> RawCardInput {
    let name = format!("Test {id}");
    card(id, &name, "{0}", "Instant", text)
}

/// The phases still to come this turn, up to the end step.
fn to_come(t: &mut Table) -> Vec<GamePhase> {
    let mut out = vec![t.drv.session.state().phase()];
    while out.last() != Some(&GamePhase::EndStep) {
        if matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            t.attack(&[]);
        } else {
            t.drv.pass_priority();
        }
        let now = t.drv.session.state().phase();
        if out.last() != Some(&now) {
            out.push(now);
        }
    }
    let of_combat =
        |p: &GamePhase| !matches!(p, GamePhase::DeclareAttackers | GamePhase::EndCombat);
    out.retain(of_combat);
    out
}

/// Another combat and another main phase, right after the one it's said in (CR 500.8).
#[test]
fn another_combat() {
    use GamePhase::*;
    let again = spell(
        "again",
        "Untap all creatures that attacked this turn. After this main phase, there is an \
         additional combat phase followed by an additional main phase.",
    );
    let runs = creature("runs", "Test Runs", "2", "Haste\n{T}: You gain 1 life.");
    let cards = [again, runs, bear()];
    let mut t = Table::new(&cards, &[&["again", "runs"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "again", vec![]);
    assert_eq!(
        to_come(&mut t),
        [Main1, BeginCombat, Main2, BeginCombat, Main2, EndStep]
    );

    let mut t = Table::new(&cards, &[&["again", "runs", "runs"], &["t_bear"; 3]]);
    t.main(1);
    t.play(ME, "runs", vec![]);
    t.play(ME, "runs", vec![]);
    let both = t.all(ME, "runs");
    t.activate(ME, both[1], &[]);
    t.settle();
    t.attack(&both[..1]);
    t.drv.advance_to(1, Main2, 64);
    assert!(t.tapped(both[0]) && t.tapped(both[1]));
    t.play(ME, "again", vec![]);
    assert!(!t.tapped(both[0]) && t.tapped(both[1]));
    assert_eq!(to_come(&mut t), [Main2, BeginCombat, Main2, EndStep]);
}

#[test]
fn what_it_did_this_turn() {
    let cards = [
        bear(),
        creature("runs", "Test Runs", "3", "Haste"),
        spell(
            "grow",
            "Put a +1/+1 counter on each creature that blocked or was blocked this turn.",
        ),
        spell(
            "idle",
            "Destroy each creature that didn't attack this turn.",
        ),
        spell(
            "hurt",
            "Return each creature that dealt damage this turn to its owner's hand.",
        ),
    ];
    let hands: [&[&str]; 2] = [&["runs", "runs", "grow", "idle", "hurt"], &["t_bear"; 5]];
    let on = |last: &str| {
        let mut t = Table::new(&cards, &hands);
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        t.play(THEM, "t_bear", vec![]);
        t.main(3);
        t.play(ME, "runs", vec![]);
        t.play(ME, "runs", vec![]);
        let (runs, bears) = (t.all(ME, "runs"), t.all(THEM, "t_bear"));
        t.attack(&runs[..1]);
        t.block(&[(bears[0], runs[0])]);
        if last == "grow" {
            t.cast(ME, last, vec![]);
            t.settle();
            let sizes = [runs[0], runs[1], bears[0], bears[1]].map(|o| t.size(o).0);
            return sizes.to_vec();
        }
        t.drv.advance_to(3, GamePhase::Main2, 64);
        t.play(ME, last, vec![]);
        vec![t.count(ME, "runs") as i32, t.count(THEM, "t_bear") as i32]
    };
    assert_eq!(on("grow"), [4, 3, 3, 2]);
    // The bear that blocked is dead already.
    assert_eq!(on("idle"), [1, 0]);
    assert_eq!(on("hurt"), [1, 1]);
}

#[test]
fn flash_if() {
    let text = "If you control an Elf, you may cast Test Late as though it had flash.";
    let late = creature("late", "Test Late", "2", text);
    let mut elf = creature("elf", "Test Elf", "1", "");
    elf.type_line = "Creature — Elf".into();
    for with in [false, true] {
        let cards = [bear(), late.clone(), elf.clone()];
        let mut t = Table::new(&cards, &[&["late", "elf"], &["t_bear"; 2]]);
        t.main(1);
        if with {
            t.play(ME, "elf", vec![]);
        }
        t.main(2);
        t.drv.pass_priority();
        let it = t.in_hand(ME, "late");
        assert_eq!(!t.offered(ME, it).is_empty(), with);
    }
}

#[test]
fn the_first_turns_of_the_game() {
    let text = "{0}: You gain 1 life. Activate only if it's your first, second, or third turn of the game.";
    let clock = card("clock", "Test Clock", "{0}", "Artifact", text);
    let mut t = Table::new(&[clock, bear()], &[&["clock"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "clock", vec![]);
    let it = t.on_table(ME, "clock").unwrap();
    for (turn, can) in [(1, true), (3, true), (5, true), (7, false)] {
        t.main(turn);
        assert_eq!(!t.offered(ME, it).is_empty(), can, "turn {turn}");
    }
}

/// Of all creatures, not only of your own.
#[test]
fn the_greatest_power() {
    let boast = spell(
        "boast",
        "If you control the creature with the greatest power, draw a card.",
    );
    let big = creature("big", "Test Big", "5", "");
    let cards = [bear(), boast, big];
    let mut t = Table::new(&cards, &[&["t_bear", "boast", "boast"], &["big"; 3]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let before = t.hand(ME);
    t.play(ME, "boast", vec![]);
    assert_eq!(t.hand(ME), before);
    t.main(2);
    t.play(THEM, "big", vec![]);
    t.main(3);
    let before = t.hand(ME);
    t.play(ME, "boast", vec![]);
    assert_eq!(t.hand(ME), before - 1);
}

#[test]
fn every_creature_type_and_none() {
    let cards = [
        bear(),
        spell(
            "all",
            "Target creature gains all creature types until end of turn.",
        ),
        spell(
            "none",
            "Target creature loses all creature types until end of turn.",
        ),
        card(
            "lord",
            "Test Lord",
            "{0}",
            "Enchantment",
            "Elves get +1/+1.",
        ),
    ];
    let mut t = Table::new(
        &cards,
        &[&["t_bear", "all", "none", "lord"], &["t_bear"; 4]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "lord", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    let mut sizes = vec![t.size(it).0];
    for id in ["all", "none"] {
        t.play(ME, id, vec![object(it)]);
        sizes.push(t.size(it).0);
    }
    assert_eq!(sizes, [2, 3, 2]);
}

/// Said, dealt or paid: it's all losing life (CR 119.3, 119.4).
#[test]
fn twice_the_life() {
    let text =
        "If an opponent would lose life during your turn, they lose twice that much life instead.";
    let cards = [
        card("twice", "Test Twice", "{0}", "Enchantment", text),
        spell("lose", "Target player loses 1 life."),
        spell("hit", "Test hit deals 1 damage to target player."),
        creature("pays", "Test Pays", "1", "Pay 1 life: Draw a card."),
    ];
    let mut t = Table::new(&cards, &[&["twice", "lose", "hit"], &["pays"; 3]]);
    t.main(1);
    t.play(ME, "twice", vec![]);
    let them = vec![TargetRef::Player { id: THEM }];
    let start = t.life(THEM);
    t.play(ME, "lose", them.clone());
    assert_eq!(t.life(THEM), start - 2);
    t.play(ME, "hit", them);
    assert_eq!(t.life(THEM), start - 4);
    t.main(2);
    t.play(THEM, "pays", vec![]);
    let it = t.on_table(THEM, "pays").unwrap();
    t.activate(THEM, it, &[]);
    assert_eq!(t.life(THEM), start - 5);
    t.main(3);
    t.drv.pass_priority();
    t.activate(THEM, it, &[]);
    assert_eq!(t.life(THEM), start - 7);
}

/// One of the targets becomes this one, and whose turn it is to say which.
#[test]
fn takes_one_target() {
    let cards = [
        creature(
            "takes",
            "Test Takes",
            "1",
            "{0}: Change a target of target spell or ability to Test Takes.",
        ),
        bear(),
        spell(
            "both",
            "Target creature gets +1/+1 until end of turn. Another target creature gets +2/+2 until end of turn.",
        ),
    ];
    let mut t = Table::new(
        &cards,
        &[&["takes", "t_bear", "t_bear", "both"], &["t_bear"; 4]],
    );
    t.main(1);
    for id in ["takes", "t_bear", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    let (takes, bears) = (t.on_table(ME, "takes").unwrap(), t.all(ME, "t_bear"));
    t.cast(ME, "both", vec![object(bears[0]), object(bears[1])]);
    let it = t.drv.session.state().stack()[0];
    t.activate(ME, takes, &[object(it)]);
    t.settle();
    t.say(ChoiceAnswer::PickObject { id: bears[1] });
    t.settle();
    let sizes = [bears[0], bears[1], takes].map(|o| t.size(o).0);
    assert_eq!(sizes, [3, 2, 3]);
}

#[test]
fn pay_or_lose() {
    let pact = spell(
        "pact",
        "You gain 1 life.\nAt the beginning of your next upkeep, pay {1}. If you don't, you lose the game.",
    );
    for pays in [true, false] {
        let cards = [pact.clone(), mana(), bear()];
        let mut t = Table::new(&cards, &[&["pact", "t_mana"], &["t_bear"; 2]]);
        t.main(1);
        if pays {
            t.play(ME, "t_mana", vec![]);
        }
        t.play(ME, "pact", vec![]);
        t.main(2);
        t.drv.advance_to(3, GamePhase::Upkeep, 64);
        t.drv.pass_priority();
        t.drv.pass_priority();
        // Pays when there's something to pay with.
        while !matches!(
            t.drv.decision(),
            DecisionState::Priority | DecisionState::GameOver { .. }
        ) {
            let mut legal = t.drv.session.legal_actions(ME);
            legal.retain(|a| *a != Action::Concede);
            let yes = ChoiceAnswer::YesNo { value: pays };
            let said = |a: &&Action| matches!(a, Action::Answer { answer, .. } if *answer == yes);
            let a = legal.iter().find(said).unwrap_or(&legal[0]).clone();
            t.drv.step(ME, a).unwrap();
        }
        let over = matches!(t.drv.decision(), DecisionState::GameOver { .. });
        assert_eq!(over, !pays);
    }
}

#[test]
fn given_away() {
    let text = "{0}: An opponent gains control of Test Gift.";
    let gift = card("gift", "Test Gift", "{0}", "Artifact", text);
    let mut t = Table::new(&[gift, bear()], &[&["gift"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "gift", vec![]);
    let it = t.on_table(ME, "gift").unwrap();
    t.activate(ME, it, &[]);
    t.finish();
    assert!(t.on_table(THEM, "gift").is_some());
}

#[test]
fn hexproof_from_a_color() {
    let of = |id: &str, color: &str| {
        let mut c = spell(id, "Target player loses 1 life.");
        c.colors = vec![color.into()];
        c
    };
    let cards = [
        spell(
            "veil",
            "You gain hexproof from blue and from black until end of turn.",
        ),
        of("blue", "U"),
        of("red", "R"),
    ];
    let mut t = Table::new(&cards, &[&["veil", "blue"], &["blue", "red"]]);
    t.main(1);
    t.play(ME, "veil", vec![]);
    t.drv.pass_priority();
    let me = TargetRef::Player { id: ME };
    let (blue, red) = (t.def("blue"), t.def("red"));
    assert!(t.drv.cast_from_hand(THEM, blue, vec![me]).is_err());
    assert!(t.drv.cast_from_hand(THEM, red, vec![me]).is_ok());
    t.settle();
    // Your own can.
    t.play(ME, "blue", vec![me]);
    assert_eq!(t.life(ME), t.life(THEM) - 2);
}

/// Two spells of one opponent, not one each of two.
#[test]
fn an_opponent_cast_two() {
    let cards = [
        spell(
            "many",
            "If an opponent cast two or more spells this turn, you gain 3 life.",
        ),
        spell("idle", "You gain 1 life."),
    ];
    for third_too in [false, true] {
        let hands: [&[&str]; 3] = [&["many", "many"], &["idle", "idle"], &["idle", "idle"]];
        let mut t = Table::new(&cards, &hands);
        t.main(1);
        t.drv.pass_priority();
        t.play(THEM, "idle", vec![]);
        t.drv.pass_priority();
        if third_too {
            t.drv.pass_priority();
        }
        t.play(if third_too { THIRD } else { THEM }, "idle", vec![]);
        let before = t.life(ME);
        t.play(ME, "many", vec![]);
        assert_eq!(t.life(ME) - before, if third_too { 0 } else { 3 });
    }
}

/// What it would be is asked of the creature itself, before anything happened to it.
#[test]
fn instead_if_it_is_one() {
    let text = "Put a +1/+1 counter on target creature. If that creature is an Elf, put two +1/+1 \
                counters on it instead.";
    let mut elf = creature("elf", "Test Elf", "2", "");
    elf.type_line = "Creature — Elf".into();
    let cards = [spell("grow", text), bear(), elf];
    for (on, size) in [("t_bear", 3), ("elf", 4)] {
        let mut t = Table::new(&cards, &[&["grow", "t_bear", "elf"], &["t_bear"]]);
        t.main(1);
        t.play(ME, on, vec![]);
        let it = t.on_table(ME, on).unwrap();
        t.play(ME, "grow", vec![object(it)]);
        assert_eq!(t.size(it).0, size);
    }
}

/// CR 505.1b: a third main phase isn't the second one, but it does come after combat.
#[test]
fn only_the_second_main_phase() {
    let again = "After this main phase, there is an additional combat phase followed by an additional \
                 main phase.";
    let at = |id: &str, phase: &str| {
        let text = format!("At the beginning of your {phase} main phase, you gain 1 life.");
        card(id, &format!("Test {id}"), "{0}", "Enchantment", &text)
    };
    for (phase, times) in [("second", 1), ("postcombat", 2)] {
        let cards = [spell("again", again), at("at", phase)];
        let mut t = Table::new(&cards, &[&["again", "at"], &["at"]]);
        t.main(1);
        t.play(ME, "at", vec![]);
        t.play(ME, "again", vec![]);
        let before = t.life(ME);
        t.drv.advance_to(1, GamePhase::EndStep, 64);
        assert_eq!(t.life(ME), before + times, "{phase}");
        t.main(2);
        t.main(3);
        t.drv.advance_to(3, GamePhase::EndStep, 64);
        assert_eq!(t.life(ME), before + times + 1, "{phase}");
    }
}

/// What's given can give something in turn: the quotes inside the quotes.
#[test]
fn a_token_from_an_ability_it_was_given() {
    let text = "{0}: This artifact gains \"{0}: Create a 0/0 colorless Construct artifact creature token with 'This token gets +1/+1 for each artifact you control.'\"";
    let mut t = Table::new(
        &[card("t_it", "Test It", "{0}", "Artifact", text)],
        &[&["t_it"], &["t_it"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    t.activate(ME, it, &[]);
    t.finish();
    let given = t.offered(ME, it).last().unwrap().clone();
    t.drv.step(ME, given).unwrap();
    t.finish();
    let mine = &t.drv.session.state().player(ME).unwrap().battlefield;
    let token = *mine.iter().find(|&&id| id != it).unwrap();
    assert_eq!(t.size(token), (2, 2));
}

/// "With mana cost {0} or {1}": {G} is worth as much and isn't one, and a land has none (CR 202.1b).
#[test]
fn a_card_with_a_mana_cost() {
    let find = card(
        "t_find",
        "Test Find",
        "{0}",
        "Sorcery",
        "Return target card with mana cost {0} or {1} from your graveyard to your hand.",
    );
    let mill = card(
        "t_mill",
        "Test Mill",
        "{0}",
        "Sorcery",
        "Discard three cards.",
    );
    let of = |id: &str, name: &str, cost: &str| card(id, name, cost, "Artifact", "");
    let cards = [
        find,
        mill,
        of("t_one", "Test One", "{1}"),
        of("t_green", "Test Green", "{G}"),
        of("t_none", "Test None", ""),
    ];
    let mut t = Table::new(
        &cards,
        &[
            &["t_find", "t_mill", "t_one", "t_green", "t_none"],
            &["t_one"],
        ],
    );
    t.main(1);
    t.cast(ME, "t_mill", vec![]);
    t.settle();
    for id in ["t_one", "t_green", "t_none"] {
        let card = t.in_hand(ME, id);
        t.say(magic_engine::ChoiceAnswer::PickObject { id: card });
    }
    t.finish();
    let find = t.in_hand(ME, "t_find");
    let cast = t.offered(ME, find)[0].clone();
    t.drv.step(ME, cast).unwrap();
    let target = |a: magic_engine::Action| match a {
        magic_engine::Action::SelectTarget { target } => Some(target),
        _ => None,
    };
    let all: Vec<_> = t
        .drv
        .session
        .legal_actions(ME)
        .into_iter()
        .filter_map(target)
        .collect();
    // The other one is what they were discarded with.
    let fits = ["t_one", "t_mill"].map(|id| object(t.in_graveyard(ME, id).unwrap()));
    assert!(
        all.len() == 2 && fits.iter().all(|f| all.contains(f)),
        "{all:?}"
    );
}

/// "At least 7 life more than your starting life total", "half your starting life total, rounded up", and
/// one verb for two things.
#[test]
fn the_life_you_started_with() {
    let cards = [
        creature(
            "t_high",
            "Test High",
            "3",
            "As long as you have at least 7 life more than your starting life total, this creature gets an additional +2/+2.",
        ),
        creature(
            "t_low",
            "Test Low",
            "3",
            "As long as your life total is less than or equal to half your starting life total, this creature gets +1/+1.",
        ),
        spell("t_gain", "You gain 7 life."),
        spell(
            "t_half",
            "Your life total becomes half your starting life total, rounded up.",
        ),
        spell(
            "t_back",
            "If your life total is less than your starting life total, it becomes equal to your starting life total.",
        ),
        creature(
            "t_pair",
            "Test Pair",
            "3",
            "{0}: Exile this creature and target creature.",
        ),
    ];
    let hand = ["t_high", "t_low", "t_gain", "t_half", "t_back", "t_pair"];
    let mut t = Table::new(&cards, &[&hand, &["t_gain"]]);
    t.main(1);
    t.play(ME, "t_high", vec![]);
    t.play(ME, "t_low", vec![]);
    let start = t.life(ME);
    let sizes = |t: &Table| ["t_high", "t_low"].map(|id| t.size(t.on_table(ME, id).unwrap()));
    assert_eq!(sizes(&t), [(3, 3), (3, 3)]);
    t.play(ME, "t_gain", vec![]);
    assert_eq!(sizes(&t), [(5, 5), (3, 3)]);
    t.play(ME, "t_half", vec![]);
    assert_eq!(t.life(ME), start / 2);
    assert_eq!(sizes(&t), [(3, 3), (4, 4)]);
    t.play(ME, "t_back", vec![]);
    assert_eq!(t.life(ME), start);

    t.play(ME, "t_pair", vec![]);
    let pair = t.on_table(ME, "t_pair").unwrap();
    let other = object(t.on_table(ME, "t_low").unwrap());
    t.activate(ME, pair, &[other]);
    t.finish();
    assert!(t.on_table(ME, "t_pair").is_none() && t.on_table(ME, "t_low").is_none());
    assert_eq!(t.count(ME, "t_high"), 1);
}
