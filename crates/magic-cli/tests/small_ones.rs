//! Eleven rules that were wrong in small ways, each played from a made-up card's text.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, AttackTarget, ChoiceRequest, DecisionState, PlayerId, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn free(id: &str, name: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, name, "{0}", type_line, text)
}

/// With a bear, so everyone can have a card.
fn table(cards: &[RawCardInput], hands: &[&[&str]]) -> Table {
    Table::new(&[cards, &[bear()]].concat(), hands)
}

fn instant(id: &str, name: &str, text: &str) -> RawCardInput {
    free(id, name, "Instant", text)
}

fn face(name: &str, cost: &str, text: &str) -> RawFaceInput {
    RawFaceInput {
        name: name.into(),
        mana_cost: cost.into(),
        type_line: "Creature — Bear".into(),
        oracle_text: text.into(),
        power: Some("2".into()),
        toughness: Some("2".into()),
        ..Default::default()
    }
}

/// A creature with this on its front, and a back that says nothing.
fn two_faced(text: &str) -> RawCardInput {
    RawCardInput {
        layout: Some("transform".into()),
        faces: vec![face("Test Front", "{0}", text), face("Test Back", "", "")],
        ..creature("t_two", "Test Front // Test Back", "2", "")
    }
}

fn spell_on_top(t: &Table) -> TargetRef {
    object(*t.drv.session.state().stack().last().unwrap())
}

fn exiled(t: &Table, who: PlayerId) -> usize {
    t.drv.session.state().player(who).unwrap().exile.len()
}

fn up_to(t: &mut Table, who: PlayerId) {
    while t.drv.session.current_actor() != Some(who) {
        t.drv.pass_priority();
    }
}

fn on(t: &Table, who: PlayerId, id: &str) -> TargetRef {
    object(t.on_table(who, id).unwrap())
}

// ---- 1. Transforming once ------------------------------------------------------------------------

fn side(t: &Table) -> u8 {
    let it = t.on_table(ME, "t_two").unwrap();
    t.drv
        .session
        .state()
        .object(it)
        .unwrap()
        .active_face_index()
}

/// CR 701.27g: two delayed triggers, made before it transformed.
#[test]
fn two_delayed_triggers_transform_it_once() {
    let text = "Whenever another creature you control dies, transform this creature at the beginning \
                of the next upkeep.";
    let sweep = instant("t_sweep", "Test Sweep", "Destroy all tokens.");
    let two = instant(
        "t_make",
        "Test Make",
        "Create two 1/1 white Soldier creature tokens.",
    );
    let hand = ["t_two", "t_make", "t_sweep"];
    let mut t = table(&[two_faced(text), sweep, two], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    t.play(ME, "t_make", vec![]);
    t.play(ME, "t_sweep", vec![]);
    assert_eq!((t.tokens(ME), side(&t)), (0, 0));
    t.main(2);
    assert_eq!(side(&t), 1);
}

/// The same for an activated ability, but only for what was there before, and only for its own.
#[test]
fn its_own_ability_is_too_late_once_it_has_transformed() {
    let moon = instant("t_moon", "Test Moon", "Transform target creature.");
    let hand = ["t_two", "t_moon"];
    let mut t = table(&[two_faced("Vigilance"), moon], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    let at = on(&t, ME, "t_two");
    t.play(ME, "t_moon", vec![at]);
    assert_eq!(side(&t), 1);

    let turn = "{0}: Transform this creature.";
    let moon = instant("t_moon", "Test Moon", "Transform target creature.");
    let mut both = two_faced(turn);
    both.faces[1].oracle_text = turn.into();
    let mut t = table(&[both, moon], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_two", vec![]);
    let it = t.on_table(ME, "t_two").unwrap();
    t.activate(ME, it, &[]);
    t.activate(ME, it, &[]);
    t.settle();
    assert_eq!(side(&t), 1, "the second one was there already");
    t.activate(ME, it, &[]);
    t.settle();
    assert_eq!(side(&t), 0, "this one is new");
    // Another card's spell always does.
    t.activate(ME, it, &[]);
    t.cast(ME, "t_moon", vec![object(it)]);
    t.settle();
    assert_eq!(side(&t), 1, "the spell, and then not the ability");
}

// ---- 2. Counters that are abilities --------------------------------------------------------------

/// CR 122.1b, 702.83a: each exalted counter is one more.
#[test]
fn exalted_counters_count() {
    let mark = instant(
        "t_mark",
        "Test Mark",
        "Put an exalted counter on target creature.",
    );
    let hand = ["t_bear", "t_bear", "t_mark", "t_mark"];
    let mut t = Table::new(&[bear(), mark], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let both = t.all(ME, "t_bear");
    t.play(ME, "t_mark", vec![object(both[0])]);
    t.play(ME, "t_mark", vec![object(both[0])]);
    t.main(3);
    // Not only for the one that has them.
    t.attack(&both[1..]);
    t.settle();
    assert_eq!(t.size(both[1]), (4, 4));
    assert_eq!(t.size(both[0]), (2, 2));
}

/// CR 702.147a: can't block, and is sacrificed after it attacks.
#[test]
fn a_decayed_counter_is_both_abilities() {
    let mark = instant(
        "t_mark",
        "Test Mark",
        "Put a decayed counter on target creature.",
    );
    let mut t = Table::new(
        &[bear(), mark],
        &[&["t_bear", "t_bear", "t_mark"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let mine = t.all(ME, "t_bear");
    t.play(ME, "t_mark", vec![object(mine[0])]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.drv.advance_to(4, GamePhase::DeclareAttackers, 64);
    let target = AttackTarget::Player { id: ME };
    let attacker = theirs;
    let attack = Action::AssignAttacker { attacker, target };
    t.drv.step(THEM, attack).unwrap();
    t.drv.step(THEM, Action::ConfirmAttackers).unwrap();
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
    let blocks = |blocker| Action::AssignBlocker { blocker, attacker };
    let legal = t.drv.session.legal_actions(ME);
    assert!(!legal.contains(&blocks(mine[0])) && legal.contains(&blocks(mine[1])));
    t.drv.step(ME, Action::ConfirmBlockers).unwrap();
    t.main(5);
    t.attack(&mine);
    t.drv.advance_to(5, GamePhase::Main2, 64);
    assert_eq!(t.all(ME, "t_bear"), mine[1..]);
}

// ---- 3. The defending player ---------------------------------------------------------------------

/// CR 508.5: who it was attacking before it left combat.
#[test]
fn the_defending_player_stays_who_it_was() {
    for text in [
        "Afflict 2",
        "Whenever this creature becomes blocked, defending player loses 2 life.",
        "Whenever this creature attacks, defending player loses 2 life.",
    ] {
        let it = creature("t_it", "Test It", "3", text);
        let hand = ["t_it", "t_kill"];
        let mut t = Table::new(&[it, bear(), kill()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        t.main(3);
        let it = t.on_table(ME, "t_it").unwrap();
        t.attack(&[it]);
        if !text.contains("attacks") {
            let blocker = t.on_table(THEM, "t_bear").unwrap();
            t.block(&[(blocker, it)]);
        }
        t.play(ME, "t_kill", vec![object(it)]);
        assert_eq!((t.count(ME, "t_it"), t.life(THEM)), (0, 18), "{text}");
    }
}

/// An ability of the creature itself, activated while it attacks.
#[test]
fn an_ability_of_what_no_longer_attacks() {
    let text = "{0}: Defending player loses 2 life. Activate only if this creature is attacking.";
    let it = creature("t_it", "Test It", "3", text);
    let mut t = table(&[it, kill()], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(3);
    let it = t.on_table(ME, "t_it").unwrap();
    t.attack(&[it]);
    t.activate(ME, it, &[]);
    t.play(ME, "t_kill", vec![object(it)]);
    assert_eq!((t.count(ME, "t_it"), t.life(THEM)), (0, 18));
}

/// CR 508.5a: for each attacker the player it attacks.
#[test]
fn each_attacker_has_its_own_defending_player() {
    let rush = instant(
        "t_rush",
        "Test Rush",
        "Each attacking creature gets +1/+0 until end of turn for each creature defending player \
         controls.",
    );
    let hand = ["t_bear", "t_bear", "t_rush"];
    let mut t = Table::new(
        &[bear(), rush],
        &[&hand, &["t_bear"], &["t_bear", "t_bear", "t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    for _ in 0..3 {
        t.play(THIRD, "t_bear", vec![]);
    }
    t.drv.advance_to(4, GamePhase::DeclareAttackers, 64);
    let mine = t.all(ME, "t_bear");
    for (&attacker, id) in mine.iter().zip([THEM, THIRD]) {
        let target = AttackTarget::Player { id };
        let attack = Action::AssignAttacker { attacker, target };
        t.drv.step(ME, attack).unwrap();
    }
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    t.play(ME, "t_rush", vec![]);
    assert_eq!((t.size(mine[0]), t.size(mine[1])), ((3, 2), (5, 2)));
}

// ---- 4. Exiled with this -------------------------------------------------------------------------

fn gisa(id: &str, name: &str) -> RawCardInput {
    let text = "If a creature an opponent controls would die, exile it instead.\nAt the beginning of \
                your upkeep, put all creature cards exiled with this enchantment onto the battlefield \
                under your control.";
    free(id, name, "Enchantment", text)
}

/// CR 614.14: what its replacement effect exiled, and nothing another one did.
#[test]
fn what_its_replacement_exiled_comes_back() {
    let cards = [
        gisa("t_one", "Test One"),
        gisa("t_other", "Test Other"),
        bear(),
        kill(),
        shatter(),
    ];
    // Whether the one that exiled it is gone by then, and another one is there instead.
    for (gone, back) in [(false, 1), (true, 0)] {
        let hand = ["t_one", "t_other", "t_kill", "t_shatter"];
        let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_one", vec![]);
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        up_to(&mut t, ME);
        let at = on(&t, THEM, "t_bear");
        t.play(ME, "t_kill", vec![at]);
        assert_eq!(exiled(&t, THEM), 1);
        if gone {
            up_to(&mut t, ME);
            let at = on(&t, ME, "t_one");
            t.play(ME, "t_shatter", vec![at]);
        }
        t.drv.advance_to(3, GamePhase::Upkeep, 64);
        t.settle();
        t.main(3);
        assert_eq!(t.count(ME, "t_bear"), back, "gone: {gone}");
        if gone {
            t.play(ME, "t_other", vec![]);
            t.main(5);
            assert_eq!(t.count(ME, "t_bear"), 0);
        }
    }
}

// ---- 5. For the first time each turn ---------------------------------------------------------------

/// "This creature becomes the target for the first time each turn" is about the creature, not about
/// who targets it, and not about another creature.
#[test]
fn the_first_time_is_each_creatures_own() {
    let kira = free(
        "t_kira",
        "Test Kira",
        "Enchantment",
        "Creatures you control have \"Whenever this creature becomes the target of a spell or ability \
         for the first time each turn, counter that spell or ability.\"",
    );
    let grow = instant(
        "t_grow",
        "Test Grow",
        "Target creature gets +3/+3 until end of turn.",
    );
    let mine = ["t_kira", "t_bear", "t_bear", "t_grow", "t_grow"];
    let mut t = Table::new(&[kira, grow, bear()], &[&mine, &["t_grow"]]);
    t.main(1);
    for id in ["t_kira", "t_bear", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    let bears = t.all(ME, "t_bear");
    up_to(&mut t, THEM);
    t.play(THEM, "t_grow", vec![object(bears[0])]);
    assert_eq!(t.size(bears[0]), (2, 2), "countered");
    up_to(&mut t, ME);
    t.play(ME, "t_grow", vec![object(bears[0])]);
    assert_eq!(t.size(bears[0]), (5, 5), "the second time, whoever does it");
    t.play(ME, "t_grow", vec![object(bears[1])]);
    assert_eq!(t.size(bears[1]), (2, 2), "the first time for this one");
}

/// "One or more land cards ... for the first time each turn": other cards don't use it up.
#[test]
fn the_first_time_for_that_kind_of_card() {
    let it = free(
        "t_it",
        "Test It",
        "Enchantment",
        "Whenever one or more land cards are put into your graveyard from anywhere for the first time \
         each turn, you gain 1 life.",
    );
    let land = card("t_land", "Test Land", "", "Land", "");
    let toss = instant("t_toss", "Test Toss", "Discard a card.");
    let hand = ["t_it", "t_toss", "t_toss", "t_land", "t_land"];
    let mut t = table(&[it, land, toss], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let land = t.in_hand(ME, "t_land");
    for life in [21, 21] {
        t.cast(ME, "t_toss", vec![]);
        // Which one to discard: a land each time.
        while !matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
            t.drv.pass_priority();
        }
        let legal = t.drv.session.legal_actions(ME);
        let is_land = |a: &&Action| {
            let state = t.drv.session.state();
            let land = state.object(land).map_or(t.def("t_land"), |o| o.card_def);
            matches!(a, Action::Answer { answer: magic_engine::ChoiceAnswer::PickObject { id }, .. }
                if state.object(*id).is_some_and(|o| o.card_def == land))
        };
        let pick = legal.iter().find(is_land).unwrap().clone();
        t.drv.step(ME, pick).unwrap();
        t.finish();
        assert_eq!(t.life(ME), life);
    }
}

// ---- 6. Other than what ----------------------------------------------------------------------------

/// "Create two tokens. Destroy all other creatures."
#[test]
fn all_other_creatures_than_the_tokens() {
    let it = instant(
        "t_it",
        "Test It",
        "Create two 1/1 white Soldier creature tokens. Destroy all other creatures.",
    );
    let mut t = Table::new(&[it, bear()], &[&["t_bear", "t_it", "t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![]);
    assert_eq!((t.tokens(ME), t.count(ME, "t_bear")), (2, 0));
    // The ones from before are others too.
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.tokens(ME), 2);
}

/// "Other creatures" after a target, after a kind, and for each of them.
#[test]
fn other_creatures_than_the_ones_it_spoke_of() {
    let ghoul = RawCardInput {
        type_line: "Creature — Zombie".into(),
        ..creature("t_ghoul", "Test Ghoul", "2", "")
    };
    let cases = [
        (
            "Target creature you control gets +3/+3 until end of turn. Other creatures you control \
             get +1/+1 until end of turn.",
            true,
            [(5, 5), (3, 3)],
        ),
        (
            "Zombies you control get +2/+1 until end of turn. Other creatures you control get +1/+1 \
             until end of turn.",
            false,
            [(4, 3), (3, 3)],
        ),
    ];
    for (text, targets, sizes) in cases {
        let it = instant("t_it", "Test It", text);
        let hand = ["t_ghoul", "t_bear", "t_it"];
        let mut t = Table::new(&[it, bear(), ghoul.clone()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_ghoul", vec![]);
        t.play(ME, "t_bear", vec![]);
        let at = on(&t, ME, "t_ghoul");
        t.play(ME, "t_it", if targets { vec![at] } else { vec![] });
        let both = ["t_ghoul", "t_bear"].map(|id| t.size(t.on_table(ME, id).unwrap()));
        assert_eq!(both, sizes, "{text}");
    }
    let text = "Attacking creatures you control get +1/+0 until end of turn for each other attacking \
                creature.";
    let it = instant("t_it", "Test It", text);
    let mut t = Table::new(&[it, bear()], &[&["t_bear", "t_bear", "t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(3);
    let both = t.all(ME, "t_bear");
    t.attack(&both);
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.size(both[0]), (3, 2));
}

/// "Another target creature" isn't the same one again (CR 115.3).
#[test]
fn another_target_is_another_one() {
    let text = "Return target creature to its owner's hand. Then return another target creature to its \
                owner's hand unless its controller pays {1}.";
    let it = instant("t_it", "Test It", text);
    let mut t = Table::new(&[it, bear()], &[&["t_bear", "t_bear", "t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let begin = |t: &Table| {
        let object = t.in_hand(ME, "t_it");
        let legal = t.drv.session.legal_actions(ME);
        let it = |a: &Action| matches!(a, Action::BeginCast { object: o, .. } if *o == object);
        legal.into_iter().find(it)
    };
    assert_eq!(begin(&t), None, "there's only one creature");
    t.play(ME, "t_bear", vec![]);
    assert!(begin(&t).is_some());
}

// ---- 7. Which replacement goes first -----------------------------------------------------------------

fn peace(id: &str, name: &str) -> RawCardInput {
    let text = "If a card would be put into a graveyard from anywhere, exile it instead.";
    free(id, name, "Enchantment", text)
}

fn counterspell() -> RawCardInput {
    instant("t_counter", "Test Counter", "Counter target spell.")
}

/// CR 614.5: one of them exiles it, and there's nothing to ask.
#[test]
fn two_that_exile_it_exile_it() {
    let hand = ["t_peace", "t_peace", "t_bear"];
    let cards = [peace("t_peace", "Test Peace"), bear(), counterspell()];
    let mut t = Table::new(&cards, &[&hand, &["t_counter"]]);
    t.main(1);
    t.play(ME, "t_peace", vec![]);
    t.play(ME, "t_peace", vec![]);
    t.cast(ME, "t_bear", vec![]);
    let at = spell_on_top(&t);
    up_to(&mut t, THEM);
    t.play(THEM, "t_counter", vec![at]);
    assert!(matches!(t.drv.decision(), DecisionState::Priority));
    assert_eq!((exiled(&t, ME), exiled(&t, THEM)), (1, 1));
}

/// CR 616.1: when it matters which one it is, its owner chooses: for a countered spell, and for one
/// whose target is gone.
#[test]
fn its_owner_chooses_what_happens_to_the_spell() {
    let keep = free(
        "t_keep",
        "Test Keep",
        "Enchantment",
        "If a card or token would be put into a graveyard from anywhere, exile it instead.\nAt the \
         beginning of your upkeep, put all creature cards exiled with this enchantment onto the \
         battlefield under your control.",
    );
    let grow = instant(
        "t_grow",
        "Test Grow",
        "Target creature gets +3/+3 until end of turn.",
    );
    let bounce = instant(
        "t_bounce",
        "Test Bounce",
        "Return target creature to its owner's hand.",
    );
    for counter in [true, false] {
        let cards = [
            peace("t_peace", "Test Peace"),
            keep.clone(),
            bear(),
            counterspell(),
            grow.clone(),
            bounce.clone(),
        ];
        let hand = ["t_peace", "t_keep", "t_bear", "t_grow"];
        let mut t = Table::new(&cards, &[&hand, &["t_counter", "t_bounce"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_peace", vec![]);
        t.play(ME, "t_keep", vec![]);
        let bear = on(&t, ME, "t_bear");
        t.cast(ME, "t_grow", vec![bear]);
        let spell = spell_on_top(&t);
        up_to(&mut t, THEM);
        match counter {
            true => t.cast(THEM, "t_counter", vec![spell]),
            false => t.cast(THEM, "t_bounce", vec![bear]),
        }
        let mut asked = Vec::new();
        for _ in 0..30 {
            match t.drv.decision().clone() {
                DecisionState::Prompt {
                    request: ChoiceRequest::ChooseReplacement { .. },
                } => {
                    let who = t.drv.session.current_actor().unwrap();
                    asked.push(who);
                    let first = t.drv.session.legal_actions(who)[0].clone();
                    t.drv.step(who, first).unwrap();
                }
                _ if t.drv.session.state().stack().is_empty() => break,
                _ => {
                    t.drv.pass_priority();
                }
            }
        }
        asked.sort();
        assert_eq!(asked, [ME, THEM], "countered: {counter}");
        assert!(matches!(t.drv.decision(), DecisionState::Priority));
        assert_eq!(t.in_graveyard(ME, "t_grow"), None);
    }
}

// ---- 8. The next main phase ----------------------------------------------------------------------

/// "At the beginning of your next main phase": the second one, when it's cast before that.
#[test]
fn mana_comes_in_the_next_main_phase() {
    let drain = |phase: &str| {
        let text = format!(
            "Counter target spell. At the beginning of your next {phase}, add an amount of {{C}} equal \
             to that spell's mana value."
        );
        instant("t_drain", "Test Drain", &text)
    };
    let two = card("t_two", "Test Two", "{2}", "Instant", "Draw a card.");
    // Whose turn, when, and where the mana comes.
    let cases = [
        ("main phase", 1, GamePhase::Main1, (1, GamePhase::Main2)),
        (
            "main phase",
            1,
            GamePhase::BeginCombat,
            (1, GamePhase::Main2),
        ),
        ("main phase", 1, GamePhase::Main2, (3, GamePhase::Main1)),
        ("main phase", 2, GamePhase::Main1, (3, GamePhase::Main1)),
        (
            "first main phase",
            1,
            GamePhase::Main1,
            (3, GamePhase::Main1),
        ),
        (
            "first main phase",
            2,
            GamePhase::Main1,
            (3, GamePhase::Main1),
        ),
    ];
    for (which, turn, phase, comes) in cases {
        let hand = ["t_mana", "t_two", "t_drain"];
        let mut t = table(&[drain(which), two.clone(), mana()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_mana", vec![]);
        t.drv.advance_to(turn, phase, 64);
        up_to(&mut t, ME);
        let object = t.on_table(ME, "t_mana").unwrap();
        let tap = Action::TapMana {
            object,
            ability_index: 0,
            preferred_color: None,
        };
        t.drv.step(ME, tap).unwrap();
        t.cast(ME, "t_two", vec![]);
        let at = spell_on_top(&t);
        t.play(ME, "t_drain", vec![at]);
        let mut came = Vec::new();
        for _ in 0..80 {
            let s = t.drv.session.state();
            let now = (s.turn_number(), s.phase());
            if now.0 > 3 {
                break;
            }
            // What's left of the five is black.
            let p = s.player(ME).unwrap();
            if p.mana_pool[5] == 2 && !came.contains(&now) {
                came.push(now);
            }
            let who = t.drv.session.current_actor().unwrap();
            let on = match t.drv.decision() {
                DecisionState::DeclareAttackers => Action::ConfirmAttackers,
                DecisionState::DeclareBlockers => Action::ConfirmBlockers,
                _ => Action::PassPriority,
            };
            t.drv.step(who, on).unwrap();
        }
        assert_eq!(came, [comes], "next {which}, cast in {turn} {phase:?}");
    }
}

/// "At the beginning of that turn's end step" isn't about this turn (CR 603.7b).
#[test]
fn the_end_step_of_the_extra_turn() {
    let it = card(
        "t_it",
        "Test It",
        "{0}",
        "Sorcery",
        "Take an extra turn after this one. At the beginning of that turn's end step, you lose 5 life.",
    );
    let mut t = table(&[it], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    let turn = t.drv.session.state().active_player();
    assert_eq!((turn, t.life(ME)), (ME, 20));
    t.main(3);
    assert_eq!(t.life(ME), 15);
}

// ---- 9. What it is as it enters ------------------------------------------------------------------------

/// CR 611.2e: "it's a Zombie" counts as it enters, "it becomes" and "it gains" only after that.
#[test]
fn what_it_is_counts_as_it_enters() {
    let watcher = free(
        "t_watcher",
        "Test Watcher",
        "Enchantment",
        "Whenever a Zombie you control enters, you gain 1 life.",
    );
    let back = "Return target creature card from your graveyard to the battlefield.";
    for (then, life) in [
        ("It's a Zombie in addition to its other types.", 21),
        (
            "That creature is a black Zombie in addition to its other colors and types.",
            21,
        ),
        ("It becomes a Zombie in addition to its other types.", 20),
    ] {
        let raise = instant("t_raise", "Test Raise", &format!("{back} {then}"));
        let hand = ["t_watcher", "t_bear", "t_kill", "t_raise"];
        let mut t = table(&[watcher.clone(), raise, kill()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_watcher", vec![]);
        t.play(ME, "t_bear", vec![]);
        let at = on(&t, ME, "t_bear");
        t.play(ME, "t_kill", vec![at]);
        let card = object(t.in_graveyard(ME, "t_bear").unwrap());
        t.play(ME, "t_raise", vec![card]);
        assert_eq!(t.life(ME), life, "{then}");
        // Either way it's one now, and once.
        let it = t.on_table(ME, "t_bear").unwrap();
        let state = t.drv.session.state();
        let zombie = state.db().subtype_id("Zombie").unwrap();
        let board = state.evaluate_board();
        let types = &board.get(it).unwrap().subtypes;
        assert_eq!(types.iter().filter(|s| **s == zombie).count(), 1);
        assert_eq!(types.len(), 2, "still a Bear");
    }
}

// ---- 10. "If an effect would put counters" ----------------------------------------------------------

/// CR 614.16: a cost isn't an effect, and what something enters with is.
#[test]
fn an_effect_and_not_a_cost() {
    let by_effect = "If an effect would put one or more counters on a permanent you control, it puts \
                     twice that many of those counters on that permanent instead.";
    let any = "If one or more +1/+1 counters would be put on a creature you control, that many plus \
               one +1/+1 counters are put on it instead.";
    let it = creature(
        "t_it",
        "Test It",
        "2",
        "This creature enters with a +1/+1 counter on it.\nPut a +1/+1 counter on this creature: You \
         gain 1 life.\n{0}: Put a +1/+1 counter on this creature.",
    );
    // With what it enters, after the cost, and after the effect.
    for (says, sizes) in [(by_effect, [4, 5, 7]), (any, [4, 6, 8])] {
        let double = free("t_double", "Test Double", "Enchantment", says);
        let mut t = table(&[double, it.clone()], &[&["t_double", "t_it"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_double", vec![]);
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        let mut had = vec![t.size(it).0];
        for n in 0..2 {
            let all = t.offered(ME, it);
            let ability = |a: &&Action| matches!(a, Action::BeginActivate { .. });
            let a = all.iter().filter(ability).nth(n).unwrap().clone();
            t.drv.step(ME, a).unwrap();
            t.finish();
            had.push(t.size(it).0);
        }
        assert_eq!(had, sizes, "{says}");
        assert_eq!(t.life(ME), 21);
    }
}

/// CR 714.3c: the lore counter in the main phase is nobody's effect. The first one is.
#[test]
fn a_saga_goes_on_one_by_one() {
    let double = free(
        "t_double",
        "Test Double",
        "Enchantment",
        "If an effect would put one or more counters on a permanent you control, it puts twice that \
         many of those counters on that permanent instead.",
    );
    let saga = free(
        "t_saga",
        "Test Saga",
        "Enchantment — Saga",
        "I, II, III, IV, V — You gain 1 life.",
    );
    let mut t = table(&[double, saga], &[&["t_double", "t_saga"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_double", vec![]);
    t.play(ME, "t_saga", vec![]);
    let saga = t.on_table(ME, "t_saga").unwrap();
    let lore = |t: &Table| {
        let state = t.drv.session.state();
        state.counter_count(saga, state.db().counter_id("lore").unwrap())
    };
    assert_eq!(lore(&t), 2);
    t.main(3);
    assert_eq!(lore(&t), 3);
}

// ---- 11. A creature dealt damage this way ---------------------------------------------------------------

/// CR 603.7b: it waits for the rest of the turn, and only for the ones that were dealt damage.
#[test]
fn it_waits_until_what_was_damaged_dies() {
    let spell = instant(
        "t_it",
        "Test It",
        "This spell deals 1 damage to target creature. When a creature dealt damage this way dies this \
         turn, you gain 3 life.",
    );
    let hand = ["t_it", "t_kill", "t_bear", "t_bear", "t_kill"];
    let cards = [spell, kill(), bear()];
    let start = || {
        let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_bear", vec![]);
        let both = t.all(ME, "t_bear");
        t.play(ME, "t_it", vec![object(both[0])]);
        assert_eq!(
            (t.count(ME, "t_bear"), t.life(ME)),
            (2, 20),
            "nothing has died"
        );
        (t, both)
    };
    let (mut t, both) = start();
    t.play(ME, "t_kill", vec![object(both[1])]);
    assert_eq!(t.life(ME), 20, "the other one");
    t.play(ME, "t_kill", vec![object(both[0])]);
    assert_eq!(t.life(ME), 23);

    let (mut t, both) = start();
    t.main(3);
    t.play(ME, "t_kill", vec![object(both[0])]);
    assert_eq!(t.life(ME), 20, "another turn");
}

/// "Whenever" is once for each of them, also when the damage itself kills them.
#[test]
fn each_of_the_damaged_ones() {
    let spell = instant(
        "t_it",
        "Test It",
        "This spell deals 2 damage to each creature. Whenever a creature you control dealt damage this \
         way dies this turn, you gain 1 life.",
    );
    let hand = ["t_it", "t_bear", "t_bear", "t_late", "t_kill"];
    let late = creature("t_late", "Test Late", "3", "");
    let cards = [spell, bear(), kill(), late];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_it", vec![]);
    assert_eq!(
        (t.count(THEM, "t_bear"), t.life(ME)),
        (0, 22),
        "both of mine"
    );
    t.play(ME, "t_late", vec![]);
    let at = on(&t, ME, "t_late");
    t.play(ME, "t_kill", vec![at]);
    assert_eq!(t.life(ME), 22, "that one wasn't there");
}

/// "When that creature dies this turn" is about that one too.
#[test]
fn when_that_creature_dies() {
    let spell = instant(
        "t_it",
        "Test It",
        "Target creature gets +1/+0 until end of turn. When that creature dies this turn, you gain 3 \
         life.",
    );
    let hand = ["t_it", "t_kill", "t_kill", "t_bear", "t_bear"];
    let mut t = Table::new(&[spell, kill(), bear()], &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let both = t.all(ME, "t_bear");
    t.play(ME, "t_it", vec![object(both[0])]);
    t.play(ME, "t_kill", vec![object(both[1])]);
    assert_eq!(t.life(ME), 20);
    t.play(ME, "t_kill", vec![object(both[0])]);
    assert_eq!(t.life(ME), 23);
}

/// "When that token leaves the battlefield", without "this turn", waits for as long as it's there.
#[test]
fn it_waits_longer_than_the_turn() {
    let spell = instant(
        "t_it",
        "Test It",
        "Create a 1/1 white Soldier creature token. When that token leaves the battlefield, you gain 3 \
         life.",
    );
    let mut t = table(&[spell, kill()], &[&["t_it", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(3);
    let token = t.drv.session.state().player(ME).unwrap().battlefield[0];
    t.play(ME, "t_kill", vec![object(token)]);
    assert_eq!((t.tokens(ME), t.life(ME)), (0, 23));
}

/// "Tap that creature" is about it also when the damage was prevented, "dealt damage this way" isn't.
#[test]
fn what_was_prevented_was_not_dealt() {
    let spell = instant(
        "t_it",
        "Test It",
        "This spell deals 1 damage to target creature. Tap that creature. When a creature dealt damage \
         this way dies this turn, you gain 3 life.",
    );
    let no = instant(
        "t_no",
        "Test No",
        "Prevent all damage that would be dealt to target creature this turn.",
    );
    for (prevented, life) in [(true, 20), (false, 23)] {
        let cards = [spell.clone(), no.clone(), kill()];
        let hand = ["t_it", "t_no", "t_kill", "t_bear"];
        let mut t = table(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        if prevented {
            t.play(ME, "t_no", vec![object(bear)]);
        }
        t.play(ME, "t_it", vec![object(bear)]);
        assert!(t.tapped(bear));
        t.play(ME, "t_kill", vec![object(bear)]);
        assert_eq!(t.life(ME), life, "prevented: {prevented}");
    }
}

/// "If it has a counter on it" is about all that comes after it.
#[test]
fn its_condition_is_for_all_of_it() {
    let spell = instant(
        "t_it",
        "Test It",
        "Put a charge counter on target creature. When that creature dies, if it has a charge counter on \
         it, you gain 3 life and create a 1/1 white Soldier creature token.",
    );
    let clean = instant(
        "t_clean",
        "Test Clean",
        "Remove all counters from target creature.",
    );
    for (cleaned, life, tokens) in [(false, 23, 1), (true, 20, 0)] {
        let cards = [spell.clone(), clean.clone(), kill()];
        let hand = ["t_it", "t_clean", "t_kill", "t_bear"];
        let mut t = table(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = on(&t, ME, "t_bear");
        t.play(ME, "t_it", vec![bear]);
        if cleaned {
            t.play(ME, "t_clean", vec![bear]);
        }
        t.play(ME, "t_kill", vec![bear]);
        assert_eq!((t.life(ME), t.tokens(ME)), (life, tokens));
    }
}
