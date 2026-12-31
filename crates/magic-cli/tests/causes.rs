//! One test for each kind of mistake the comparison with Forge turned up (docs/forge.md). The rule
//! or the card's own words say what's right.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{
    Action, ChoiceAnswer, ChoiceRequest, DecisionState, ObjectId, PlayerId, SpecialActionKind,
    TargetRef,
};
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn life(t: &Table, seat: usize) -> i32 {
    t.drv.session.state().players()[seat].life
}

/// Plays the spell in turn 2, when both have a bear. The first choice offered is taken, unless
/// `pick` has a better one.
fn cast(t: &mut Table, pick: impl Fn(&[Action]) -> Option<Action>) {
    let object = t.in_hand(ME, "t_spell");
    let all = t.drv.session.legal_actions(ME);
    let begin = all
        .into_iter()
        .filter(|a| matches!(a, Action::BeginCast { object: o, .. } if *o == object));
    let begin: Vec<Action> = begin.collect();
    let first = pick(&begin).unwrap_or_else(|| begin[0].clone());
    t.drv.step(ME, first).unwrap();
    for _ in 0..60 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let mut legal = t.drv.session.legal_actions(who);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        let a = if quiet {
            Action::PassPriority
        } else {
            pick(&legal).unwrap_or_else(|| legal[0].clone())
        };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends");
}

fn with_bears(text: &str, more: &[RawCardInput], hand: &[&str]) -> Table {
    let mut cards = vec![bear(), spell(text)];
    cards.extend(more.iter().cloned());
    let mut mine = vec!["t_bear", "t_spell"];
    mine.extend(hand);
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t
}

/// CR 700.2, 601.2c: each mode has targets of its own.
#[test]
fn the_second_mode_has_its_own_target() {
    let mut t = with_bears(
        "Choose two —\n• Put a +1/+1 counter on target creature you control.\n• Target creature an opponent controls gets -1/-1 until end of turn.",
        &[],
        &[],
    );
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    cast(&mut t, |_| None);
    assert_eq!((t.size(mine), t.size(theirs)), ((3, 3), (1, 1)));
}

#[test]
fn the_top_three_cards_are_three() {
    let mut t = with_bears("Exile the top three cards of your library.", &[], &[]);
    cast(&mut t, |_| None);
    assert_eq!(t.drv.session.state().players()[0].exile.len(), 3);
}

/// "It" is the creature the sentence before was about, also when nothing was done to it.
#[test]
fn it_is_known_when_the_step_before_was_skipped() {
    let mut t = with_bears(
        "Put a +1/+1 counter on target creature you control if it's legendary. Then it fights target creature an opponent controls.",
        &[],
        &[],
    );
    cast(&mut t, |_| None);
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(THEM, "t_bear").is_none());
}

#[test]
fn x_is_the_power_of_what_it_goes_on() {
    let mut t = with_bears(
        "Put X +1/+1 counters on target creature you control, where X is that creature's power.",
        &[],
        &[],
    );
    let mine = t.on_table(ME, "t_bear").unwrap();
    cast(&mut t, |_| None);
    assert_eq!(t.size(mine), (4, 4));
}

/// CR 702.96b.
#[test]
fn overload_is_each_and_not_target() {
    let text = "Destroy target creature you don't control.\nOverload {0} (You may cast this spell for its overload cost. If you do, change \"target\" in its text to \"each.\")";
    let mut t = with_bears(text, &[], &[]);
    t.main(4);
    t.main(5);
    cast(&mut t, |all| {
        all.iter()
            .rfind(|a| matches!(a, Action::BeginCast { .. }))
            .cloned()
    });
    assert!(t.on_table(THEM, "t_bear").is_none());
    assert!(t.on_table(ME, "t_bear").is_some());
}

/// CR 118.9.
#[test]
fn a_card_can_say_what_else_pays_for_it() {
    let pitch = card(
        "t_pitch",
        "Test Pitch",
        "{5}{U}",
        "Instant",
        "You may pay 3 life rather than pay this spell's mana cost.\nYou gain 10 life.",
    );
    let mut t = Table::new(&[bear(), pitch], &[&["t_pitch"], &["t_bear"]]);
    t.main(1);
    let object = t.in_hand(ME, "t_pitch");
    let way = t.drv.session.legal_actions(ME).into_iter();
    let way = way.filter(|a| matches!(a, Action::BeginCast { object: o, .. } if *o == object));
    let way: Vec<Action> = way.collect();
    assert_eq!(way.len(), 1, "there's no mana for the other way");
    t.drv.step(ME, way[0].clone()).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let a = t.drv.session.legal_actions(ME)[0].clone();
        t.drv.step(ME, a).unwrap();
    }
    t.settle();
    assert_eq!(life(&t, 0), 27);
}

#[test]
fn each_creature_can_hit_itself() {
    let mut t = with_bears(
        "Each creature deals damage to itself equal to its power.",
        &[],
        &[],
    );
    cast(&mut t, |_| None);
    assert_eq!((life(&t, 0), life(&t, 1)), (20, 20));
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(THEM, "t_bear").is_none());
}

/// Every creature type can be chosen, not the first few of the alphabet (CR 205.3m).
#[test]
fn any_creature_type_can_be_chosen() {
    // Twenty types that come before "Zombie".
    let crowd: Vec<RawCardInput> = (0..20)
        .map(|i| {
            let mut c = creature(&format!("t_c{i}"), &format!("Test {i}"), "1", "");
            c.type_line = format!("Creature — {}", magic_ir::CREATURE_TYPES[i]);
            c
        })
        .collect();
    let t = with_bears(
        "Choose a creature type. Destroy all creatures of the chosen type.",
        &crowd,
        &[],
    );
    let mut t = t;
    let object = t.in_hand(ME, "t_spell");
    t.drv
        .step(
            ME,
            Action::BeginCast {
                object,
                option_id: 0,
                from_zone: magic_ir::Zone::Hand,
            },
        )
        .unwrap();
    while !matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
        let who = t.drv.session.current_actor().unwrap();
        let a = t.drv.session.legal_actions(who)[0].clone();
        t.drv.step(who, a).unwrap();
    }
    let DecisionState::Prompt {
        request: ChoiceRequest::ChooseMode { option_count, .. },
    } = t.drv.decision().clone()
    else {
        panic!("it asks for a type");
    };
    assert_eq!(option_count, 21, "twenty and Bear");
}

/// CR 101.4: the greatest among what that player controls, and every opponent does it.
#[test]
fn each_opponent_gives_up_their_greatest() {
    let big = creature("t_big", "Test Big", "5", "");
    let doom = spell(
        "Each opponent sacrifices a creature with the greatest power among creatures that player controls.",
    );
    let mut t = Table::new(
        &[bear(), big, doom],
        &[&["t_big", "t_spell"], &["t_bear", "t_big"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_big", vec![]);
    let third = magic_engine::PlayerId(2);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_big", vec![]);
    t.main(3);
    t.play(third, "t_bear", vec![]);
    t.main(4);
    cast(&mut t, |_| None);
    assert!(t.on_table(ME, "t_big").is_some());
    assert!(t.on_table(THEM, "t_bear").is_some() && t.on_table(THEM, "t_big").is_none());
    assert!(t.on_table(third, "t_bear").is_none());
}

/// Whoever casts it says which opponent, when there's more than one.
#[test]
fn choose_an_opponent_asks_which() {
    let offer = spell("Choose an opponent. You and that player each draw three cards.");
    let mut t = Table::new(&[bear(), offer], &[&["t_spell"], &["t_bear"], &["t_bear"]]);
    t.main(1);
    let hands = |t: &Table| -> Vec<usize> {
        t.drv
            .session
            .state()
            .players()
            .iter()
            .map(|p| p.hand.len())
            .collect()
    };
    let before = hands(&t);
    cast(&mut t, |all| {
        all.iter()
            .find(|a| {
                matches!(
                    a,
                    Action::Answer {
                        answer: ChoiceAnswer::PickMode { index: 1 },
                        ..
                    }
                )
            })
            .cloned()
    });
    let after = hands(&t);
    assert_eq!(after[1], before[1]);
    assert_eq!(after[2], before[2] + 3);
}

#[test]
fn if_you_dont_put_it_there_you_get_it() {
    let mut t = with_bears(
        "Look at the top card of your library. If it's a land card, you may put it onto the battlefield tapped. If you don't put the card onto the battlefield, put it into your hand.",
        &[],
        &[],
    );
    let before = t.drv.session.state().players()[0].hand.len();
    cast(&mut t, |_| None);
    // One card played, one found.
    assert_eq!(t.drv.session.state().players()[0].hand.len(), before);
}

/// CR 201.2: the name it last had, once it's destroyed.
#[test]
fn others_of_its_name_go_with_it() {
    let mut t = with_bears(
        "Destroy target creature an opponent controls and all other permanents with the same name as that permanent.",
        &[],
        &[],
    );
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    cast(&mut t, |all| {
        let aim = Action::SelectTarget {
            target: TargetRef::Object { id: theirs },
        };
        all.contains(&aim).then_some(aim)
    });
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(THEM, "t_bear").is_none());
}

/// CR 508.1d: with three at the table, only the attack on that player counts, so only that is offered.
#[test]
fn it_attacks_the_player_it_has_to() {
    let mut ruhan = creature(
        "t_ruhan",
        "Test Ruhan",
        "7",
        "At the beginning of combat on your turn, choose an opponent at random. This creature attacks that player this combat if able.",
    );
    ruhan.name = "Test Ruhan".into();
    let mut t = Table::new(&[bear(), ruhan], &[&["t_ruhan"], &["t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_ruhan", vec![]);
    t.main(4);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    let all = t.drv.session.legal_actions(ME);
    let attacks: Vec<&Action> = all
        .iter()
        .filter(|a| matches!(a, Action::AssignAttacker { .. }))
        .collect();
    assert_eq!(attacks.len(), 1);
    assert!(!all.contains(&Action::ConfirmAttackers));
    t.drv.step(ME, attacks[0].clone()).unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
}

/// Attacks with it on turn 3, unblocked, to the end of combat. The first choice is taken.
fn hits(text: &str, theirs: &[&str]) -> Table {
    let hitter = creature("t_hitter", "Test Hitter", "3", text);
    let mut t = Table::new(&[bear(), mana(), hitter], &[&["t_hitter"], theirs]);
    t.main(1);
    t.play(ME, "t_hitter", vec![]);
    t.main(2);
    for id in theirs {
        t.play(THEM, id, vec![]);
    }
    t.main(3);
    let it = t.on_table(ME, "t_hitter").unwrap();
    let mut attacked = false;
    while t.drv.session.state().phase() != magic_ir::GamePhase::Main2 {
        let who = t.drv.session.current_actor().unwrap();
        let all = t.drv.session.legal_actions(who);
        let attack =
            |a: &&Action| matches!(a, Action::AssignAttacker { attacker, .. } if *attacker == it);
        let a = match t.drv.decision() {
            DecisionState::DeclareAttackers if !attacked => {
                attacked = true;
                all.iter().find(attack).unwrap().clone()
            }
            DecisionState::DeclareAttackers => Action::ConfirmAttackers,
            DecisionState::DeclareBlockers => Action::ConfirmBlockers,
            DecisionState::Priority => Action::PassPriority,
            _ => all[0].clone(),
        };
        t.drv.step(who, a).unwrap();
    }
    t
}

/// CR 608.2b: the target is still "that player's" when the ability resolves.
#[test]
fn a_target_that_player_controls_stays_legal() {
    let t = hits(
        "Whenever this creature deals combat damage to a player, destroy target artifact that player controls.",
        &["t_mana"],
    );
    assert!(t.on_table(THEM, "t_mana").is_none());
}

/// It was the player who was dealt damage.
#[test]
fn dealing_damage_is_not_being_dealt_damage() {
    let t = hits(
        "Whenever this creature is dealt damage, you gain 50 life.",
        &["t_bear"],
    );
    assert_eq!((life(&t, 0), life(&t, 1)), (20, 17));
}

#[test]
fn that_much_is_the_damage_and_not_the_attackers() {
    let t = hits(
        "Whenever one or more creatures you control deal combat damage to a player, you gain that much life.",
        &["t_bear"],
    );
    assert_eq!(life(&t, 0), 23);
}

/// CR 605.3a: mana abilities can be used to pay for what's asked while something resolves.
#[test]
fn unless_they_pay_can_be_paid_from_lands() {
    let tax = card(
        "t_tax",
        "Test Tax",
        "{0}",
        "Enchantment",
        "Whenever an opponent casts a spell, you may draw a card unless that player pays {1}.",
    );
    for pays in [true, false] {
        let mut t = Table::new(
            &[bear(), mana(), tax.clone()],
            &[&["t_tax"], &["t_mana", "t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_tax", vec![]);
        t.main(2);
        t.play(THEM, "t_mana", vec![]);
        // Without mana there's nothing to ask, so the first one draws.
        while !(matches!(t.drv.decision(), DecisionState::Priority)
            && t.drv.session.state().stack().is_empty())
        {
            let who = t.drv.session.current_actor().unwrap();
            let a = t.drv.session.legal_actions(who)[0].clone();
            t.drv.step(who, a).unwrap();
        }
        let before = t.drv.session.state().players()[0].hand.len();
        t.cast(THEM, "t_bear", vec![]);
        let mut asked = false;
        while !(matches!(t.drv.decision(), DecisionState::Priority)
            && t.drv.session.state().stack().is_empty())
        {
            let who = t.drv.session.current_actor().unwrap();
            let all = t.drv.session.legal_actions(who);
            let wanted = |a: &&Action| match a {
                Action::Answer {
                    answer: ChoiceAnswer::YesNo { value },
                    ..
                } => *value == (pays || who == ME),
                _ => false,
            };
            asked |= who == THEM && matches!(t.drv.decision(), DecisionState::Prompt { .. });
            let a = all.iter().find(wanted).unwrap_or(&all[0]).clone();
            t.drv.step(who, a).unwrap();
        }
        assert!(asked, "they have an artifact that makes mana");
        let drew = t.drv.session.state().players()[0].hand.len() - before;
        assert_eq!(drew, usize::from(!pays));
    }
}

fn rock(color: char) -> RawCardInput {
    let id = format!("t_{color}");
    let text = format!("{{T}}: Add {{{color}}}.");
    card(&id, &format!("Test Rock {color}"), "{0}", "Artifact", &text)
}

/// Turn 1 with these rocks on the table, the spell being cast, and nothing paid yet.
fn paying(cost: &str, text: &str, rocks: &[char]) -> Table {
    let mut cards: Vec<RawCardInput> = ['W', 'U', 'R'].map(rock).to_vec();
    cards.push(card("t_spell", "Test Spell", cost, "Sorcery", text));
    let ids: Vec<String> = rocks.iter().map(|c| format!("t_{c}")).collect();
    let mut hand: Vec<&str> = ids.iter().map(String::as_str).collect();
    hand.push("t_spell");
    let mut t = Table::new(&cards, &[&hand, &["t_W"]]);
    t.main(1);
    for id in &ids {
        t.play(ME, id, vec![]);
    }
    t
}

fn begin(t: &mut Table) {
    let begin = Action::BeginCast {
        object: t.in_hand(ME, "t_spell"),
        option_id: 0,
        from_zone: magic_ir::Zone::Hand,
    };
    t.drv.step(ME, begin).unwrap();
}

fn tap(t: &mut Table, color: char) {
    let rocks = t.all(ME, &format!("t_{color}"));
    let object = rocks.into_iter().find(|&o| !t.tapped(o)).unwrap();
    let tap = Action::TapMana {
        object,
        ability_index: 0,
        preferred_color: None,
    };
    t.drv.step(ME, tap).unwrap();
}

const CONVERGE: &str =
    "Converge — You gain X life, where X is the number of colors of mana spent to cast this spell.";

#[test]
fn what_to_pay_with_is_asked_when_the_spell_counts_it() {
    for (taps, gained) in [("WW", 1), ("WU", 2)] {
        let mut t = paying("{2}", CONVERGE, &['W', 'W', 'U']);
        begin(&mut t);
        assert!(t.drv.session.asks_which_mana());
        for c in taps.chars() {
            tap(&mut t, c);
        }
        assert!(!t.drv.session.asks_which_mana(), "it's all there");
        t.drv.step(ME, Action::PayFromPool).unwrap();
        t.settle();
        assert_eq!(life(&t, 0), 20 + gained);
    }
}

#[test]
fn floating_mana_is_asked_about_too() {
    use magic_ir::ManaColor::{U, W};
    for (second, gained) in [(W, 1), (U, 2)] {
        let mut t = paying("{2}", CONVERGE, &['W', 'W', 'U']);
        for c in ['W', 'W', 'U'] {
            tap(&mut t, c);
        }
        begin(&mut t);
        for color in [W, second] {
            assert!(t.drv.session.asks_which_mana());
            t.drv.step(ME, Action::SpendMana { color }).unwrap();
        }
        assert!(!t.drv.session.asks_which_mana());
        t.drv.step(ME, Action::PayFromPool).unwrap();
        t.settle();
        assert_eq!(life(&t, 0), 20 + gained);
    }
}

#[test]
fn nothing_is_asked_when_it_cant_matter() {
    for (cost, text, rocks) in [
        ("{2}", "You gain 1 life.", "WWU"),
        ("{2}", CONVERGE, "WWW"),
        ("{2}", CONVERGE, "WU"),
        ("{W}{U}", CONVERGE, "WWU"),
    ] {
        let rocks: Vec<char> = rocks.chars().collect();
        let mut t = paying(cost, text, &rocks);
        begin(&mut t);
        assert!(!t.drv.session.asks_which_mana(), "{cost} {text} {rocks:?}");
        t.drv.step(ME, Action::AutoPayMana).unwrap();
    }
}

/// Three of that color, not three mana with that color among it.
#[test]
fn adamant_counts_each_color() {
    let text =
        "Adamant — If at least three red mana was spent to cast this spell, you gain 3 life.";
    for (taps, gained) in [("RUU", 0), ("RRU", 0), ("RRR", 3)] {
        let mut t = paying("{2}{R}", text, &['R', 'R', 'R', 'U', 'U']);
        begin(&mut t);
        assert!(t.drv.session.asks_which_mana());
        for c in taps.chars() {
            tap(&mut t, c);
        }
        t.drv.step(ME, Action::PayFromPool).unwrap();
        t.settle();
        assert_eq!(life(&t, 0), 20 + gained, "{taps}");
    }
}

/// Turn 1: this artifact is on the table and "You gain 10 life" is paid for with it.
fn paid_with(text: &str, cost: &str) -> Table {
    let source = card("t_source", "Test Source", "{0}", "Artifact", text);
    let gain = card(
        "t_spell",
        "Test Spell",
        cost,
        "Sorcery",
        "You gain 10 life.",
    );
    let mut t = Table::new(&[source, gain], &[&["t_source", "t_spell"], &["t_source"]]);
    t.main(1);
    t.play(ME, "t_source", vec![]);
    begin(&mut t);
    t.drv.step(ME, Action::AutoPayMana).unwrap();
    t.settle();
    t
}

/// CR 605.1a: it's a mana ability whatever else it does, and 605.3b: all of it happens at once.
#[test]
fn a_painland_pays_for_spells() {
    let pain = "{T}: Add {C}.\n{T}: Add {U} or {R}. This artifact deals 1 damage to you.";
    assert_eq!(life(&paid_with(pain, "{R}"), 0), 29);
    assert_eq!(life(&paid_with(pain, "{1}"), 0), 30, "no need to be hurt");
    let sphere = paid_with(
        "{T}, Sacrifice this artifact: Add one mana of any color. Draw a card.",
        "{G}",
    );
    assert_eq!(life(&sphere, 0), 30);
    let state = sphere.drv.session.state();
    let (mine, theirs) = (&state.players()[0], &state.players()[1]);
    assert_eq!(mine.library.len() + 1, theirs.library.len());
}

#[test]
fn mana_for_devotion_is_mana() {
    let t = paid_with(
        "{T}: Choose a color. Add an amount of mana of that color equal to your devotion to that color.\n{T}: Add {C}.",
        "{1}",
    );
    assert_eq!(life(&t, 0), 30);
}

#[test]
fn a_land_that_stays_tapped_does() {
    let mut t = paid_with(
        "{T}: Add {B} or {R}. This artifact doesn't untap during your next untap step.",
        "{B}",
    );
    let source = t.on_table(ME, "t_source").unwrap();
    t.main(3);
    assert!(t.tapped(source));
    t.main(5);
    assert!(!t.tapped(source));
}

/// A wrong pick would leave the lands tapped and the spell unpaid.
#[test]
fn only_what_still_pays_is_offered() {
    let mut t = paying("{1}{R}", CONVERGE, &['W', 'U', 'R']);
    begin(&mut t);
    let offers = |t: &Table| -> Vec<String> {
        let legal = t.drv.session.legal_actions(ME);
        let all = t.drv.session.pays_with(&legal);
        all.into_iter().map(|p| p.adds).collect()
    };
    assert_eq!(offers(&t), ["{W}", "{U}", "{R}"]);
    tap(&mut t, 'W');
    assert_eq!(offers(&t), Vec::<String>::new(), "only red is left to pay");
    assert!(!t.drv.session.asks_which_mana());
}

/// Passes until the stack is empty, taking the first choice whenever something is asked.
fn finish(t: &mut Table) {
    for _ in 0..40 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return;
        }
        let who = t.drv.session.current_actor().unwrap();
        let first = t.drv.session.legal_actions(who)[0].clone();
        let a = if quiet { Action::PassPriority } else { first };
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends");
}

fn respond(t: &mut Table, id: &str) {
    let begin = Action::BeginCast {
        object: t.in_hand(ME, id),
        option_id: 0,
        from_zone: magic_ir::Zone::Hand,
    };
    t.drv.step(ME, begin).unwrap();
}

/// Which creature is the player's to say.
#[test]
fn an_altar_asks_what_to_sacrifice() {
    let altar = card(
        "t_altar",
        "Test Altar",
        "{0}",
        "Artifact",
        "Sacrifice a creature: Add an amount of {B} equal to the sacrificed creature's power.",
    );
    let big = creature("t_big", "Test Big", "9", "");
    let hand = ["t_big", "t_bear", "t_altar"];
    for (id, left, mana) in [("t_bear", "t_big", 2), ("t_big", "t_bear", 9)] {
        let cards = [bear(), big.clone(), altar.clone()];
        let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        for id in hand {
            t.play(ME, id, vec![]);
        }
        let tap = Action::TapMana {
            object: t.on_table(ME, "t_altar").unwrap(),
            ability_index: 0,
            preferred_color: None,
        };
        t.drv.step(ME, tap).unwrap();
        let DecisionState::Prompt { request } = t.drv.decision() else {
            panic!("it asks");
        };
        let ChoiceRequest::ChooseObjects { prompt_id, .. } = request else {
            panic!("it asks for a creature");
        };
        let pick = Action::Answer {
            prompt_id,
            answer: ChoiceAnswer::PickObject {
                id: t.on_table(ME, id).unwrap(),
            },
        };
        t.drv.step(ME, pick).unwrap();
        assert!(t.on_table(ME, id).is_none() && t.on_table(ME, left).is_some());
        assert_eq!(t.drv.session.state().players()[0].mana_pool[2], mana);
    }
}

/// CR 115.5.
#[test]
fn a_spell_cant_target_itself() {
    let no = card("t_no", "Test No", "{0}", "Instant", "Counter target spell.");
    let cards = [spell("You gain 3 life."), no];
    let mut t = Table::new(&cards, &[&["t_spell", "t_no"], &["t_spell"]]);
    t.main(1);
    begin(&mut t);
    respond(&mut t, "t_no");
    let all = t.drv.session.legal_actions(ME);
    let aims = all
        .iter()
        .filter(|a| matches!(a, Action::SelectTarget { .. }));
    assert_eq!(aims.count(), 1);
}

/// CR 707.10: it's on the stack until it resolves. Nothing was paid for it, so converge is zero.
#[test]
fn a_copy_of_a_spell_resolves() {
    let fork = card(
        "t_fork",
        "Test Fork",
        "{0}",
        "Instant",
        "Copy target instant or sorcery spell you control.",
    );
    for (cost, text, gained) in [("{0}", "You gain 3 life.", 6), ("{2}", CONVERGE, 2)] {
        let sorcery = card("t_spell", "Test Spell", cost, "Sorcery", text);
        let cards = [rock('W'), rock('U'), sorcery, fork.clone()];
        let hand = ["t_W", "t_U", "t_spell", "t_fork"];
        let mut t = Table::new(&cards, &[&hand, &["t_W"]]);
        t.main(1);
        t.play(ME, "t_W", vec![]);
        t.play(ME, "t_U", vec![]);
        begin(&mut t);
        if cost != "{0}" {
            t.drv.step(ME, Action::AutoPayMana).unwrap();
        }
        respond(&mut t, "t_fork");
        finish(&mut t);
        assert_eq!(life(&t, 0), 20 + gained, "{text}");
    }
}

/// A mana ability happens at once, but "you may" has to be asked: then it waits on the stack.
#[test]
fn a_choice_after_making_mana_is_still_asked() {
    let mut t = paid_with("{T}: Add {G}. You may draw a card.", "{G}");
    let hand = t.drv.session.state().players()[0].hand.len();
    assert!(matches!(t.drv.decision(), DecisionState::Prompt { .. }));
    finish(&mut t);
    let me = &t.drv.session.state().players()[0];
    assert_eq!((me.life, me.hand.len()), (30, hand + 1));
}

/// Turn 1: three bears and this artifact. Taps it for mana with these answers: a number, or a bear.
fn mana_with(text: &str, x: i32) -> Table {
    let source = card("t_x", "Test X", "{0}", "Artifact", text);
    let hand = ["t_bear", "t_bear", "t_bear", "t_x"];
    let mut t = Table::new(&[bear(), source], &[&hand, &["t_bear"]]);
    t.main(1);
    for id in hand {
        t.play(ME, id, vec![]);
    }
    let source = t.on_table(ME, "t_x").unwrap();
    let legal = t.drv.session.legal_actions(ME);
    let index = legal.iter().find_map(|a| match a {
        Action::TapMana {
            object,
            ability_index,
            ..
        } if *object == source => Some(*ability_index),
        _ => None,
    });
    let tap = Action::TapMana {
        object: source,
        ability_index: index.unwrap(),
        preferred_color: Some(magic_ir::ManaColor::G),
    };
    t.drv.step(ME, tap).unwrap();
    while let DecisionState::Prompt { request } = t.drv.decision() {
        let (prompt_id, answer) = match request {
            ChoiceRequest::ChooseNumber { prompt_id, max, .. } => {
                assert_eq!(max, 3, "{text}");
                (prompt_id, ChoiceAnswer::PickNumber { value: x })
            }
            ChoiceRequest::ChooseObjects {
                prompt_id,
                candidates,
                ..
            } => (prompt_id, ChoiceAnswer::PickObject { id: candidates[0] }),
            other => panic!("{other:?}"),
        };
        let answer = Action::Answer { prompt_id, answer };
        t.drv.step(ME, answer).unwrap();
    }
    t
}

/// X is the player's to say. It once took everything there was, and gave nothing.
#[test]
fn mana_that_costs_x_asks_for_x() {
    let green = |t: &Table| t.drv.session.state().players()[0].mana_pool[4];
    for x in 0..=3 {
        let gone = mana_with(
            "{T}, Sacrifice X creatures: Add X mana of any one color. You gain X life.",
            x,
        );
        let left = gone.count(ME, "t_bear");
        assert_eq!((green(&gone), left as i32), (x as u32, 3 - x));
        assert_eq!(life(&gone, 0), 20 + x);
        let tapped = mana_with(
            "{T}, Tap X untapped creatures you control: Add X mana of any one color.",
            x,
        );
        let bears = tapped.all(ME, "t_bear");
        let down = bears.iter().filter(|&&b| tapped.tapped(b)).count();
        assert_eq!((green(&tapped), down as i32), (x as u32, x));
        let counters = mana_with(
            "This artifact enters with three charge counters on it.\n{T}, Remove any number of charge counters from this artifact: Add {G} for each charge counter removed this way.",
            x,
        );
        assert_eq!(green(&counters), x as u32);
    }
}

/// CR 701.59a: any number of cards worth three together. Not the whole graveyard, and not none.
#[test]
fn evidence_for_mana_is_picked_card_by_card() {
    let source = card(
        "t_x",
        "Test X",
        "{0}",
        "Artifact",
        "{T}, Collect evidence 3: Add one mana of any color.",
    );
    let clue = card(
        "t_clue",
        "Test Clue",
        "{B}{B}",
        "Sorcery",
        "You gain 1 life.",
    );
    let hand = ["t_mana", "t_clue", "t_clue", "t_clue", "t_x"];
    let mut t = Table::new(&[mana(), clue, source], &[&hand, &["t_x"]]);
    t.main(1);
    t.play(ME, "t_mana", vec![]);
    t.play(ME, "t_clue", vec![]);
    t.play(ME, "t_clue", vec![]);
    t.main(3);
    t.play(ME, "t_clue", vec![]);
    t.play(ME, "t_x", vec![]);
    let tap = Action::TapMana {
        object: t.on_table(ME, "t_x").unwrap(),
        ability_index: 0,
        preferred_color: Some(magic_ir::ManaColor::G),
    };
    t.drv.step(ME, tap).unwrap();
    let mut asked = 0;
    while matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
        asked += 1;
        let first = t.drv.session.legal_actions(ME)[0].clone();
        t.drv.step(ME, first).unwrap();
    }
    let me = &t.drv.session.state().players()[0];
    assert_eq!((asked, me.graveyard.len(), me.exile.len()), (2, 1, 2));
    assert_eq!(me.mana_pool[4], 1);
}

/// CR 119.4: being dealt damage isn't paying life.
#[test]
fn a_painland_works_when_life_cant_be_paid() {
    let pain = "{T}: Add {B}. This artifact deals 1 damage to you.";
    let lock = "Until your next turn, your life total can't change and you gain protection from everything.";
    let cards = [
        card("t_pain", "Test Pain", "{0}", "Artifact", pain),
        card("t_lock", "Test Lock", "{0}", "Instant", lock),
        card("t_spell", "Test Spell", "{B}", "Sorcery", "Draw a card."),
    ];
    let hand = ["t_pain", "t_lock", "t_spell"];
    let mut t = Table::new(&cards, &[&hand, &["t_pain"]]);
    t.main(1);
    t.play(ME, "t_pain", vec![]);
    t.play(ME, "t_lock", vec![]);
    begin(&mut t);
    t.drv.step(ME, Action::AutoPayMana).unwrap();
    assert_eq!(life(&t, 0), 20);
}

/// The card that was discarded for it isn't the creature that was sacrificed for it.
#[test]
fn the_sacrificed_creature_is_only_that() {
    let text = "As an additional cost to cast this spell, sacrifice a creature and discard a card.\nYou gain life equal to the sacrificed creature's power.";
    let big = creature("t_big", "Test Big", "9", "");
    let cards = [bear(), big, spell(text)];
    let hand = ["t_bear", "t_big", "t_spell"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let big = t.in_hand(ME, "t_big");
    cast(&mut t, |all| {
        let wanted = |a: &&Action| matches!(a, Action::Answer { answer: ChoiceAnswer::PickObject { id }, .. } if *id == big);
        all.iter().find(wanted).cloned()
    });
    assert_eq!(life(&t, 0), 22);
}

/// Its own target is its first one, whatever the modes before it had.
#[test]
fn an_ability_inside_a_mode_keeps_its_own_numbers() {
    let text = "Choose two —\n• Target creature you control gets +1/+1 until end of turn.\n• Sacrifice a creature. When you do, destroy target creature an opponent controls.";
    let mut t = with_bears(text, &[], &[]);
    cast(&mut t, |_| None);
    assert!(t.on_table(ME, "t_bear").is_none());
    assert!(t.on_table(THEM, "t_bear").is_none());
}

/// What the engine doesn't read counts in quotes too.
#[test]
fn a_token_with_something_unread_isnt_automatic() {
    let says = |quoted: &str| {
        let text = format!("Create a 1/1 colorless Pilot creature token with \"{quoted}\"");
        let bundle = magic_compiler::compile_bundle(&[spell(&text)], vec![]).unwrap();
        bundle.cards[0].fully_supported
    };
    assert!(says("When this creature dies, draw a card."));
    assert!(!says(
        "When this creature enters, clash with an opponent. If you win, draw a card."
    ));
}

/// "That player" in a spell was once "the player of the event", and a spell has no event.
#[test]
fn whoever_a_card_means_is_there() {
    let text = "Destroy target creature an opponent controls. Each other creature that player controls gets -2/-0 until end of turn.";
    let bundle = magic_compiler::compile_bundle(&[spell(text)], vec![]).unwrap();
    let json = serde_json::to_string(&bundle.cards[0]).unwrap();
    assert!(!bundle.cards[0].fully_supported || !json.contains("eventPlayer"));
}

/// In turn 3, with cards in hand and on the table, casts the spell and answers whatever it asks: yes,
/// this number, or the thing with this name. Says what it was asked.
fn answering(text: &str, want: &[&str], number: i32) -> (Table, Vec<String>) {
    let big = creature("t_big", "Test Big", "9", "");
    let mut t = with_bears(text, &[big, mana()], &["t_big", "t_big", "t_mana"]);
    t.play(ME, "t_big", vec![]);
    t.play(ME, "t_mana", vec![]);
    respond(&mut t, "t_spell");
    let asked = answer_all(&mut t, want, number);
    (t, asked)
}

/// Answers everything until nothing is left to resolve. "2 ChooseObjects": what player 2 was asked.
fn answer_all(t: &mut Table, want: &[&str], number: i32) -> Vec<String> {
    let wanted: Vec<_> = want.iter().map(|w| t.def(w)).collect();
    let mut asked = Vec::new();
    for _ in 0..60 {
        let quiet = matches!(t.drv.decision(), DecisionState::Priority);
        if quiet && t.drv.session.state().stack().is_empty() {
            return asked;
        }
        let who = t.drv.session.current_actor().unwrap();
        let all = t.drv.session.legal_actions(who);
        let is = |a: &&Action| match a {
            Action::Answer { answer, .. } => match answer {
                ChoiceAnswer::YesNo { value } => *value,
                ChoiceAnswer::PickNumber { value } => *value == number,
                ChoiceAnswer::PickObject { id } => {
                    let o = t.drv.session.state().object(*id).unwrap();
                    wanted.contains(&o.card_def)
                }
                ChoiceAnswer::PickMode { index } => *index == 1,
                _ => false,
            },
            _ => false,
        };
        let a = if quiet {
            Action::PassPriority
        } else {
            all.iter().find(is).unwrap_or(&all[0]).clone()
        };
        if let DecisionState::Prompt { request } = t.drv.decision() {
            asked.push(format!("{request:?}").split(' ').next().unwrap().into());
        }
        t.drv.step(who, a).unwrap();
    }
    panic!("it never ends");
}

/// "You may sacrifice a creature": which one is up to whoever does it, and it's remembered.
#[test]
fn what_you_may_pay_with_is_yours_to_pick() {
    let text = "You may sacrifice a creature. If you do, you gain life equal to the sacrificed creature's power.";
    for (what, gained) in [("t_bear", 2), ("t_big", 9)] {
        let (t, asked) = answering(text, &[what], 0);
        assert_eq!(asked, ["YesNo", "ChooseObjects"], "{text}");
        assert_eq!(life(&t, 0), 20 + gained);
        assert!(t.on_table(ME, what).is_none());
    }
    // The same after "when you do", which is an ability of its own.
    let text = "You may sacrifice a creature. When you do, you gain life equal to the sacrificed creature's power.";
    let (t, _) = answering(text, &["t_big"], 0);
    assert_eq!(life(&t, 0), 29);
    let text = "You may discard a card. If you do, you gain 4 life.";
    let (t, asked) = answering(text, &["t_big"], 0);
    assert_eq!((life(&t, 0), asked.len()), (24, 2));
    assert!(t.in_graveyard(ME, "t_big").is_some());
}

/// "Draw three cards. Then discard two unless you discard an artifact."
#[test]
fn what_an_unless_costs_is_yours_to_pick() {
    let text = "You lose 5 life unless you sacrifice a creature.";
    let (t, asked) = answering(text, &["t_bear"], 0);
    assert_eq!(asked, ["YesNo", "ChooseObjects"]);
    assert_eq!(life(&t, 0), 20);
    assert!(t.on_table(ME, "t_bear").is_none() && t.on_table(ME, "t_big").is_some());
}

#[test]
fn you_may_pay_x_asks_for_x() {
    let text = "You may pay {X}. If you do, you gain X life.";
    let (t, asked) = answering(text, &[], 3);
    assert_eq!(asked, ["YesNo", "ChooseNumber"]);
    assert_eq!(life(&t, 0), 23);
}

/// A creature that's too expensive to cast any other way, face down on the table in turn 3.
fn face_down(text: &str) -> (Table, ObjectId) {
    let mut hidden = creature("t_hidden", "Test Hidden", "4", text);
    hidden.mana_cost = "{20}".into();
    let cards = [hidden, creature("t_big", "Test Big", "9", ""), mana()];
    let hand = ["t_hidden", "t_big", "t_mana", "t_mana"];
    let mut t = with_bears("You gain 1 life.", &cards, &hand);
    for _ in 0..2 {
        t.play(ME, "t_mana", vec![]);
    }
    t.play(ME, "t_big", vec![]);
    let object = t.in_hand(ME, "t_hidden");
    let legal = t.drv.session.legal_actions(ME);
    let begin = legal
        .into_iter()
        .find(|a| matches!(a, Action::BeginCast { object: o, .. } if *o == object));
    t.drv.step(ME, begin.unwrap()).unwrap();
    answer_all(&mut t, &[], 0);
    let id = t.on_table(ME, "t_hidden").unwrap();
    assert_eq!(t.size(id), (2, 2));
    (t, id)
}

fn turn_up(t: &mut Table, object: ObjectId, want: &[&str], number: i32) -> Vec<String> {
    let kind = SpecialActionKind::TurnFaceUp { object };
    t.drv.step(ME, Action::SpecialAction { kind }).unwrap();
    answer_all(t, want, number)
}

/// CR 702.37e: turning it face up costs what the card says, and what it costs is asked first.
#[test]
fn what_turning_it_face_up_costs_is_yours_to_pick() {
    for what in ["t_bear", "t_big"] {
        let (mut t, it) = face_down("Morph—Sacrifice another creature.");
        assert_eq!(turn_up(&mut t, it, &[what], 0), ["ChooseObjects"]);
        assert!(t.in_graveyard(ME, what).is_some());
        assert_eq!(t.size(it), (4, 4));
    }
    let (mut t, it) =
        face_down("Morph {X}{B}\nWhen this creature is turned face up, you gain X life.");
    assert_eq!(turn_up(&mut t, it, &[], 3), ["ChooseNumber"]);
    assert_eq!((t.size(it), life(&t, 0)), ((4, 4), 23));
}

/// "Each player": all of them, each for their own things, and it goes at once.
#[test]
fn everyone_picks_what_they_keep() {
    let text = "Each player chooses a creature they control, then sacrifices the rest.";
    let up_to = "Each player chooses up to two creatures they control, then sacrifices the rest.";
    for (text, left) in [
        (text.replace("a creature", "one creature"), [1, 1]),
        (up_to.to_string(), [2, 1]),
    ] {
        let big = creature("t_big", "Test Big", "9", "");
        let mut t = with_bears(&text, &[big], &["t_big", "t_big"]);
        t.play(ME, "t_big", vec![]);
        t.play(ME, "t_big", vec![]);
        respond(&mut t, "t_spell");
        let asked = answer_all(&mut t, &["t_big"], 0);
        let mine = t.count(ME, "t_bear") + t.count(ME, "t_big");
        assert_eq!([mine, t.count(THEM, "t_bear")], left, "{text}: {asked:?}");
        assert_eq!(t.count(ME, "t_bear"), 0, "{text}");
    }
}

/// "Of an opponent's choice": you say which opponent.
#[test]
fn you_say_which_opponent_chooses() {
    let text = "Return a creature card of an opponent's choice from your graveyard to your hand.";
    let cards = [
        bear(),
        spell(text),
        kill(),
        creature("t_big", "Test Big", "9", ""),
    ];
    let hand = ["t_bear", "t_big", "t_kill", "t_kill", "t_spell"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"], &["t_bear"]]);
    t.main(1);
    for what in ["t_bear", "t_big"] {
        t.play(ME, what, vec![]);
        let it = object(t.on_table(ME, what).unwrap());
        t.play(ME, "t_kill", vec![it]);
    }
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.drv.session.current_actor(), Some(ME));
    let DecisionState::Prompt { request } = t.drv.decision() else {
        panic!("nobody was asked");
    };
    let ChoiceRequest::ChooseMode { prompt_id, .. } = request else {
        panic!("{request:?}");
    };
    let answer = ChoiceAnswer::PickMode { index: 1 };
    t.drv
        .step(ME, Action::Answer { prompt_id, answer })
        .unwrap();
    assert_eq!(t.pick(), (THIRD, 2));
}

/// "That player" is whose end step it is, and only they sacrifice.
#[test]
fn whose_end_step_it_is_picks_what_they_keep() {
    let text = "At the beginning of each opponent's end step, that player chooses up to two creatures they control, then sacrifices the rest.";
    let cards = [bear(), creature("t_fiend", "Test Fiend", "5", text)];
    let mut t = Table::new(&cards, &[&["t_fiend", "t_bear"], &["t_bear"; 3]]);
    t.main(1);
    t.play(ME, "t_fiend", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    for _ in 0..3 {
        t.play(THEM, "t_bear", vec![]);
    }
    t.drv.advance_to(2, magic_ir::GamePhase::EndStep, 64);
    let asked = answer_all(&mut t, &["t_bear"], 0);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(t.count(THEM, "t_bear"), 2);
    assert_eq!((t.count(ME, "t_fiend"), t.count(ME, "t_bear")), (1, 1));
}

fn aura(id: &str, enchant: &str, text: &str) -> RawCardInput {
    let text = format!("Enchant {enchant}\n{text}");
    card(
        id,
        &format!("Test {id}"),
        "{0}",
        "Enchantment — Aura",
        &text,
    )
}

const RAISE: &str = "Return target enchantment card from your graveyard to the battlefield.";

/// Both have a bear, and what `id` names went from hand to my graveyard.
fn with_an_aura_gone(text: &str, id: &str, more: &[RawCardInput], hand: &[&str]) -> Table {
    let toss = card("t_toss", "Test Toss", "{0}", "Sorcery", "Discard a card.");
    let mut cards = vec![toss];
    cards.extend(more.iter().cloned());
    let mut mine = vec!["t_toss", id];
    mine.extend(hand);
    let mut t = with_bears(text, &cards, &mine);
    respond(&mut t, "t_toss");
    answer_all(&mut t, &[id], 0);
    assert!(t.in_graveyard(ME, id).is_some());
    t
}

fn big_aura() -> RawCardInput {
    aura("t_aura", "creature", "Enchanted creature gets +2/+2.")
}

/// CR 303.4f: an Aura that enters without being cast enchants what its controller chooses, as it
/// enters, and it isn't aimed at anything.
#[test]
fn an_aura_that_comes_back_asks_what_it_enchants() {
    for whose in [ME, THEM] {
        let mut t = with_an_aura_gone(RAISE, "t_aura", &[big_aura()], &[]);
        let host = t.on_table(whose, "t_bear").unwrap();
        let gone = t.in_graveyard(ME, "t_aura").unwrap();
        t.play(ME, "t_spell", vec![object(gone)]);
        // It isn't on the battlefield before it's on something.
        assert!(t.on_table(ME, "t_aura").is_none());
        choose(&mut t, host);
        let it = t.on_table(ME, "t_aura").unwrap();
        assert_eq!((t.attached_to(it), t.size(host)), (Some(host), (4, 4)));
    }
}

fn choose(t: &mut Table, id: ObjectId) {
    let who = t.drv.session.current_actor().unwrap();
    let legal = t.drv.session.legal_actions(who);
    let pick = legal.into_iter().find(
        |a| matches!(a, Action::Answer { answer: ChoiceAnswer::PickObject { id: i }, .. } if *i == id),
    );
    t.drv.step(who, pick.expect("it's offered")).unwrap();
    t.settle();
}

/// CR 303.4g: with nothing to enchant it stays where it is, and never entered.
#[test]
fn an_aura_with_nothing_to_enchant_stays_where_it_is() {
    let seer = creature(
        "t_seer",
        "Test Seer",
        "9",
        "Whenever an enchantment you control enters, you gain 3 life.",
    );
    let lone = aura(
        "t_aura",
        "planeswalker",
        "Enchanted planeswalker has flying.",
    );
    let mut t = with_an_aura_gone(RAISE, "t_aura", &[lone, seer], &["t_seer"]);
    t.play(ME, "t_seer", vec![]);
    let gone = t.in_graveyard(ME, "t_aura").unwrap();
    t.play(ME, "t_spell", vec![object(gone)]);
    finish(&mut t);
    // The same card, not one that left and came back.
    assert_eq!(t.in_graveyard(ME, "t_aura"), Some(gone));
    assert_eq!(life(&t, 0), 20);
}

/// Exiled and returned with nothing to enchant, it stays in exile.
#[test]
fn a_flickered_aura_can_go_on_something_else() {
    let text =
        "Exile target enchantment, then return it to the battlefield under its owner's control.";
    let mut t = with_bears(text, &[big_aura()], &["t_aura"]);
    let (mine, theirs) = (
        t.on_table(ME, "t_bear").unwrap(),
        t.on_table(THEM, "t_bear").unwrap(),
    );
    t.play(ME, "t_aura", vec![object(mine)]);
    let it = t.on_table(ME, "t_aura").unwrap();
    t.play(ME, "t_spell", vec![object(it)]);
    choose(&mut t, theirs);
    assert_eq!((t.size(mine), t.size(theirs)), ((2, 2), (4, 4)));
}

/// "Enchant player" asks for a player.
#[test]
fn a_curse_that_comes_back_asks_whom_it_enchants() {
    let curse = aura(
        "t_curse",
        "player",
        "At the beginning of enchanted player's upkeep, that player loses 1 life.",
    );
    let mut t = with_an_aura_gone(RAISE, "t_curse", &[curse], &[]);
    respond(&mut t, "t_spell");
    let asked = answer_all(&mut t, &[], 0);
    assert_eq!(asked.last().map(String::as_str), Some("ChooseMode"));
    assert!(t.on_table(ME, "t_curse").is_some());
    t.main(4);
    assert_eq!((life(&t, 0), life(&t, 1)), (20, 19));
}

/// All at once: they can't go on what enters with them.
#[test]
fn an_aura_cant_go_on_what_enters_with_it() {
    let text = "Return all artifact and enchantment cards from your graveyard to the battlefield.";
    let plate = aura("t_plate", "artifact", "Enchanted artifact has flying.");
    let mut t = with_an_aura_gone(text, "t_plate", &[plate, mana()], &["t_mana", "t_toss"]);
    respond(&mut t, "t_toss");
    answer_all(&mut t, &["t_mana"], 0);
    respond(&mut t, "t_spell");
    answer_all(&mut t, &[], 0);
    assert!(t.on_table(ME, "t_mana").is_some());
    assert!(t.in_graveyard(ME, "t_plate").is_some());
}

/// "Attached to a creature you control": which one is yours to say, also for Equipment.
#[test]
fn what_it_returns_attached_to_is_yours_to_pick() {
    let text = "Return target Aura or Equipment card from your graveyard to the battlefield attached to a creature you control.";
    let sword = card(
        "t_sword",
        "Test Sword",
        "{0}",
        "Artifact — Equipment",
        "Equipped creature gets +2/+2.\nEquip {1}",
    );
    let big = creature("t_big", "Test Big", "9", "");
    for what in ["t_aura", "t_sword"] {
        let cards = [big_aura(), sword.clone(), big.clone()];
        let mut t = with_an_aura_gone(text, what, &cards, &["t_big"]);
        t.play(ME, "t_big", vec![]);
        for (host, size) in [("t_big", 11), ("t_bear", 2)] {
            let host = t.on_table(ME, host).unwrap();
            if size == 11 {
                let gone = t.in_graveyard(ME, what).unwrap();
                t.play(ME, "t_spell", vec![object(gone)]);
                choose(&mut t, host);
            }
            assert_eq!(t.size(host), (size, size), "{what}");
        }
    }
}

/// CR 303.4i: told to go on what it can't enchant, it stays where it is.
#[test]
fn an_aura_put_on_what_it_cant_enchant_stays_where_it_is() {
    let text = "Return target Aura card from your graveyard to the battlefield attached to target creature.";
    let plate = aura("t_plate", "artifact", "Enchanted artifact has flying.");
    let mut t = with_an_aura_gone(text, "t_plate", &[plate, mana()], &["t_mana"]);
    t.play(ME, "t_mana", vec![]);
    let gone = t.in_graveyard(ME, "t_plate").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(gone), object(bear)]);
    finish(&mut t);
    assert_eq!(t.in_graveyard(ME, "t_plate"), Some(gone));
}

/// What a search says it's attached to isn't left out.
#[test]
fn a_search_puts_it_where_it_says() {
    let giant = creature(
        "t_giant",
        "Test Giant",
        "4",
        "When this creature enters, you may search your graveyard, hand, and/or library for an Aura card and put it onto the battlefield attached to this creature. If you search your library this way, shuffle.",
    );
    let mut t = with_an_aura_gone(
        "You gain 1 life.",
        "t_aura",
        &[big_aura(), giant],
        &["t_giant"],
    );
    respond(&mut t, "t_giant");
    let asked = answer_all(&mut t, &["t_aura"], 0);
    let it = t.on_table(ME, "t_giant").unwrap();
    assert_eq!(t.size(it), (6, 6), "{asked:?}");
}

/// CR 707.2, 303.4f: a copy that enters as an Aura is asked about too, as a token or not.
#[test]
fn a_copy_of_an_aura_asks_what_it_enchants() {
    let twin = "Create a token that's a copy of target enchantment.";
    let mirror = card(
        "t_mirror",
        "Test Mirror",
        "{0}",
        "Enchantment",
        "You may have this enchantment enter as a copy of an enchantment on the battlefield.",
    );
    for token in [true, false] {
        let mut t = with_bears(twin, &[big_aura(), mirror.clone()], &["t_aura", "t_mirror"]);
        let (mine, theirs) = (
            t.on_table(ME, "t_bear").unwrap(),
            t.on_table(THEM, "t_bear").unwrap(),
        );
        t.play(ME, "t_aura", vec![object(mine)]);
        let it = t.on_table(ME, "t_aura").unwrap();
        if token {
            t.play(ME, "t_spell", vec![object(it)]);
        } else {
            t.play(ME, "t_mirror", vec![]);
            choose(&mut t, it);
        }
        choose(&mut t, theirs);
        assert_eq!(
            (t.size(mine), t.size(theirs)),
            ((4, 4), (4, 4)),
            "token: {token}"
        );
    }
}

/// CR 303.4g: a token Aura with nothing to enchant isn't created.
#[test]
fn a_copy_of_an_aura_with_nothing_to_enchant_isnt_made() {
    let text = "Destroy all creatures. Create a token that's a copy of target enchantment.";
    let mut t = with_bears(text, &[big_aura()], &["t_aura"]);
    let mine = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_aura", vec![object(mine)]);
    let it = t.on_table(ME, "t_aura").unwrap();
    t.play(ME, "t_spell", vec![object(it)]);
    finish(&mut t);
    assert_eq!(t.tokens(ME), 0);
    assert!(t.in_graveyard(ME, "t_aura").is_some());
}

/// "It" after "enchanted creature" is that creature.
#[test]
fn it_is_the_enchanted_creature() {
    let turtle = aura(
        "t_turtle",
        "creature",
        "Enchanted creature is a Turtle with base power and toughness 0/1. It can't attack and loses all abilities.",
    );
    let flyer = creature("t_flyer", "Test Flyer", "2", "Flying");
    let mut t = with_bears(
        "You gain 1 life.",
        &[turtle, flyer],
        &["t_flyer", "t_turtle"],
    );
    t.play(ME, "t_flyer", vec![]);
    let flyer = t.on_table(ME, "t_flyer").unwrap();
    t.play(ME, "t_turtle", vec![object(flyer)]);
    assert!(t.on_table(ME, "t_turtle").is_some());
    assert_eq!(t.size(flyer), (0, 1));
    let board = t.drv.session.state().evaluate_board();
    assert!(board.get(flyer).unwrap().keywords.is_empty());
}

/// It's cast, and dies. More cards of the test are in hand.
fn it_dies(size: &str, text: &str, more: &[RawCardInput], hand: &[&str]) -> Table {
    let mut cards = vec![creature("t_it", "Test It", size, text), kill()];
    cards.extend(more.iter().cloned());
    let mut mine = vec!["t_it", "t_kill"];
    mine.extend(hand);
    let mut t = with_bears("You gain 1 life.", &cards, &mine);
    respond(&mut t, "t_it");
    answer_all(&mut t, &[], 0);
    let it = t.on_table(ME, "t_it").unwrap();
    t.cast(ME, "t_kill", vec![object(it)]);
    answer_all(&mut t, &["t_bear"], 0);
    t
}

/// CR 608.2h: what left is as it last was, with its counters and its power.
#[test]
fn what_left_still_counts_as_it_was() {
    let enters = "This creature enters with two +1/+1 counters on it.\n";
    let bear = |t: &Table| t.size(t.on_table(ME, "t_bear").unwrap());
    let text = "When this creature dies, put its counters on target creature you control.";
    let t = it_dies("1", &format!("{enters}{text}"), &[], &[]);
    assert_eq!(bear(&t), (4, 4));
    let squirrels = "When this creature dies, create a 1/1 green Squirrel creature token for each +1/+1 counter on it.";
    let that_many = "When this creature dies, create X 1/1 green Squirrel creature tokens, where X is the number of +1/+1 counters on it.";
    for text in [squirrels, that_many] {
        let t = it_dies("1", &format!("{enters}{text}"), &[], &[]);
        assert_eq!(t.tokens(ME), 2, "{text}");
    }
    let text = "When this creature enters, if it isn't a token, create two tokens that are copies of it.\nWhen this creature dies, put a number of +1/+1 counters equal to its power on each creature you control named Test It.";
    let t = it_dies("3", text, &[], &[]);
    let state = t.drv.session.state();
    let on_table = &state.player(ME).unwrap().battlefield;
    let copies = on_table
        .iter()
        .filter(|&&o| state.object(o).unwrap().is_token());
    let sizes: Vec<_> = copies.map(|&o| t.size(o)).collect();
    assert_eq!(sizes, [(6, 6), (6, 6)]);
}

/// CR 400.7: "this card" after "when it dies" is the card in the graveyard.
#[test]
fn what_died_can_still_be_moved() {
    let hand = "When Test It dies, return this card to your hand.";
    let t = it_dies("1", hand, &[], &[]);
    assert!(t.in_graveyard(ME, "t_it").is_none());
    t.in_hand(ME, "t_it");
    let library = "When Test It is put into your graveyard from the battlefield, you may shuffle Test It into your library.";
    let t = it_dies("1", library, &[], &[]);
    assert!(t.in_graveyard(ME, "t_it").is_none());
}

/// ... but an ability that was used while it lived doesn't reach into the graveyard for it.
#[test]
fn what_died_in_response_stays_dead() {
    let it = creature(
        "t_it",
        "Test It",
        "1",
        "{0}: Return this creature to its owner's hand.",
    );
    let mut t = with_bears("You gain 1 life.", &[it, kill()], &["t_it", "t_kill"]);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    activate(&mut t, it, None);
    t.cast(ME, "t_kill", vec![object(it)]);
    t.settle();
    assert!(t.in_graveyard(ME, "t_it").is_some());
}

/// Uses the one ability it has, and leaves it on the stack.
fn activate(t: &mut Table, of: ObjectId, at: Option<ObjectId>) {
    let who = t.drv.session.current_actor().unwrap();
    let legal = t.drv.session.legal_actions(who);
    let begin = legal
        .into_iter()
        .find(|a| matches!(a, Action::BeginActivate { object, .. } if *object == of));
    t.drv.step(who, begin.expect("it can be used")).unwrap();
    if let Some(at) = at
        && !matches!(t.drv.decision(), DecisionState::Priority)
    {
        let target = object(at);
        t.drv.step(who, Action::SelectTarget { target }).unwrap();
    }
}

/// CR 608.2h: "enchanted creature" is what it was on, also when the Aura itself was the price.
#[test]
fn a_gone_aura_knows_what_it_was_on() {
    let bounce = "Return enchanted creature to its owner's hand.";
    for price in [
        "Sacrifice this Aura",
        "Return this Aura to its owner's hand",
    ] {
        let cards = [aura("t_aura", "creature", &format!("{price}: {bounce}"))];
        let mut t = with_bears("You gain 1 life.", &cards, &["t_aura"]);
        let theirs = t.on_table(THEM, "t_bear").unwrap();
        t.play(ME, "t_aura", vec![object(theirs)]);
        let it = t.on_table(ME, "t_aura").unwrap();
        activate(&mut t, it, None);
        t.settle();
        assert!(t.on_table(THEM, "t_bear").is_none(), "{price}");
        assert!(t.on_table(ME, "t_bear").is_some(), "{price}");
    }
    let text = "When this Equipment is put into a graveyard from the battlefield, exile equipped creature.\nEquip {0}";
    let sword = card("t_sword", "Test Sword", "{0}", "Artifact — Equipment", text);
    let mut t = with_bears("Destroy target artifact.", &[sword], &["t_sword"]);
    t.play(ME, "t_sword", vec![]);
    let (it, bear) = (
        t.on_table(ME, "t_sword").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    activate(&mut t, it, Some(bear));
    t.settle();
    t.play(ME, "t_spell", vec![object(it)]);
    assert!(t.on_table(ME, "t_bear").is_none());
}

/// "All cards exiled with it" are in exile, whatever ended it.
#[test]
fn what_it_exiled_comes_back() {
    let exile = "{T}: Exile target creature you control.";
    let gone = "When Test Vault is put into a graveyard from the battlefield, return all cards exiled with it to the battlefield under their owners' control.";
    let vault = card(
        "t_vault",
        "Test Vault",
        "{0}",
        "Artifact",
        &format!("{exile}\n{gone}"),
    );
    let mut t = with_bears("Destroy target artifact.", &[vault], &["t_vault"]);
    t.play(ME, "t_vault", vec![]);
    let it = t.on_table(ME, "t_vault").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();
    activate(&mut t, it, Some(bear));
    t.settle();
    assert!(t.on_table(ME, "t_bear").is_none());
    t.play(ME, "t_spell", vec![object(it)]);
    assert!(t.on_table(ME, "t_bear").is_some());
}

/// "Each creature you control deals damage equal to its power": every one of them, and its own.
#[test]
fn each_creature_deals_its_own_damage() {
    let big = creature("t_big", "Test Giant", "9", "");
    let volley = card(
        "t_volley",
        "Test Volley",
        "{0}",
        "Sorcery",
        "Choose target creature you don't control. Each creature you control deals damage equal to its power to that creature. You gain 1 life.",
    );
    let small = creature("t_small", "Test Cub", "1", "");
    let mut t = Table::new(
        &[bear(), small, big, volley],
        &[&["t_bear", "t_small", "t_volley"], &["t_big"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_small", vec![]);
    t.main(2);
    t.play(THEM, "t_big", vec![]);
    t.main(3);
    let big = t.on_table(THEM, "t_big").unwrap();
    t.play(ME, "t_volley", vec![object(big)]);
    let state = t.drv.session.state();
    assert_eq!(state.object(big).unwrap().damage_marked, 3);
}

/// Looking at a card doesn't show it to anybody.
#[test]
fn looking_is_not_revealing() {
    let peek = card(
        "t_peek",
        "Test Peek",
        "{0}",
        "Sorcery",
        "Look at the top card of your library. You may reveal it if it's an artifact card. Create a 1/1 blue Fish creature token if you revealed it this way.",
    );
    let mut t = Table::new(&[bear(), peek], &[&["t_peek", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_peek", vec![]);
    t.finish();
    assert_eq!(t.tokens(ME), 0);
}

/// "{3}, {T} or {B}, {T}": one of the two, whichever can be paid.
#[test]
fn one_price_or_the_other() {
    let shard = card(
        "t_shard",
        "Test Shard",
        "{0}",
        "Artifact",
        "{3}, {T} or {B}, {T}: You gain 1 life.",
    );
    let one = card("t_one", "Test Ritual", "{0}", "Sorcery", "Add {B}.");
    for (mana, enough) in [(0, false), (1, true)] {
        let mut hand = vec!["t_shard"];
        hand.extend(vec!["t_one"; mana]);
        let mut t = Table::new(&[bear(), shard.clone(), one.clone()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_shard", vec![]);
        for _ in 0..mana {
            t.play(ME, "t_one", vec![]);
        }
        let shard = t.on_table(ME, "t_shard").unwrap();
        assert_eq!(!t.offered(ME, shard).is_empty(), enough);
        if enough {
            let life = t.life(ME);
            t.activate(ME, shard, &[]);
            t.finish();
            assert_eq!((t.life(ME), t.tapped(shard)), (life + 1, true));
        }
    }
}

/// "If that player has more cards in hand than you": that one, not somebody else.
#[test]
fn the_chosen_opponent_has_more_cards() {
    let text = "Choose an opponent. If that player has more cards in hand than you, draw cards equal to the difference.";
    let it = card("t_it", "Test It", "{0}", "Sorcery", text);
    let mut t = Table::new(&[bear(), it], &[&["t_it"], &["t_bear"; 4]]);
    t.main(1);
    let theirs = t.hand(THEM);
    t.play(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.hand(ME), theirs);
}

/// "For each card you've discarded this turn": not what the others discarded.
#[test]
fn only_what_i_discarded() {
    let all = card(
        "t_all",
        "Test All",
        "{0}",
        "Sorcery",
        "Each player discards a card.",
    );
    let text = "You gain 1 life for each card you've discarded this turn.";
    let it = card("t_it", "Test It", "{0}", "Sorcery", text);
    let mine = ["t_all", "t_it", "t_bear"];
    let mut t = Table::new(&[bear(), all, it], &[&mine, &["t_bear"; 4]]);
    t.main(1);
    t.play(ME, "t_all", vec![]);
    t.finish();
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.life(ME), life + 1);
}

fn token(t: &Table, who: PlayerId) -> Vec<ObjectId> {
    let player = t.drv.session.state().player(who).unwrap();
    let on_table = player.battlefield.iter().copied();
    let made = |id: &ObjectId| t.drv.session.state().object(*id).unwrap().is_token();
    on_table.filter(made).collect()
}

/// CR 614.12: a token enters like anything else, so "enters tapped" is about it too.
#[test]
fn tokens_enter_the_way_things_enter() {
    let ruler = |id: &str, text: &str| card(id, &format!("Test {id}"), "{0}", "Enchantment", text);
    let slow = ruler("t_slow", "Creatures your opponents control enter tapped.");
    let more = ruler(
        "t_more",
        "Each creature you control enters with an additional +1/+1 counter on it.",
    );
    let make = card(
        "t_make",
        "Test Make",
        "{0}",
        "Sorcery",
        "Create two 1/1 white Soldier creature tokens.",
    );
    let mine = ["t_slow", "t_more", "t_make"];
    let mut t = Table::new(&[bear(), slow, more, make], &[&mine, &["t_make", "t_bear"]]);
    t.main(1);
    t.play(ME, "t_slow", vec![]);
    t.play(ME, "t_more", vec![]);
    t.play(ME, "t_make", vec![]);
    t.main(2);
    t.play(THEM, "t_make", vec![]);
    let (ours, theirs) = (token(&t, ME), token(&t, THEM));
    assert_eq!((ours.len(), theirs.len()), (2, 2));
    for id in ours {
        assert_eq!((t.size(id), t.tapped(id)), ((2, 2), false));
    }
    for id in theirs {
        assert_eq!((t.size(id), t.tapped(id)), ((1, 1), true));
    }
}

/// A copy enters the way the card says. What enters with it doesn't help it.
#[test]
fn a_token_copy_enters_as_the_card_says() {
    let lord = creature(
        "t_lord",
        "Test Lord",
        "1",
        "This creature enters with two +1/+1 counters on it.\n\
         Each other creature you control enters with an additional +1/+1 counter on it.",
    );
    let twice = card(
        "t_twice",
        "Test Twice",
        "{0}",
        "Sorcery",
        "Create two tokens that are copies of target creature you control.",
    );
    let mut t = Table::new(
        &[bear(), lord, twice],
        &[&["t_lord", "t_twice"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_lord", vec![]);
    let lord = t.on_table(ME, "t_lord").unwrap();
    assert_eq!(t.size(lord), (3, 3));
    t.play(ME, "t_twice", vec![object(lord)]);
    let made = token(&t, ME);
    let sizes: Vec<_> = made.iter().map(|&id| t.size(id)).collect();
    assert_eq!(sizes, [(4, 4), (4, 4)]);
}

/// "As this enters, choose": a token copy asks as well.
#[test]
fn a_token_copy_asks_as_it_enters() {
    let guard = creature(
        "t_guard",
        "Test Guard",
        "1",
        "As this creature enters, choose a color.\nThis creature has protection from the chosen color.",
    );
    let twin = card(
        "t_twin",
        "Test Twin",
        "{0}",
        "Sorcery",
        "Create a token that's a copy of target creature you control. You gain 1 life.",
    );
    let mut t = Table::new(
        &[bear(), guard, twin],
        &[&["t_guard", "t_twin"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_guard", vec![]);
    t.finish();
    let guard = t.on_table(ME, "t_guard").unwrap();
    let life = t.life(ME);
    t.play(ME, "t_twin", vec![object(guard)]);
    assert!(
        matches!(t.drv.decision(), DecisionState::Prompt { .. }),
        "which color?"
    );
    t.finish();
    let made = token(&t, ME)[0];
    let color = t.drv.session.state().rare(made).unwrap().chosen_color;
    assert!(color.is_some());
    assert_eq!(t.life(ME), life + 1);
}
