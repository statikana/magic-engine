//! What cards only call by name, and the rules have to do: counters with a meaning, being suspected,
//! goaded or exerted. Kicking was free and the monarch drew nothing, and no card said so.

#[path = "table/mod.rs"]
mod table;

use std::sync::Arc;

use magic_engine::{Action, ChoiceAnswer, ChoiceRequest, DecisionState, ObjectId, PlayerId};
use magic_ir::GamePhase;
use table::*;

fn spell(id: &str, text: &str) -> magic_compiler::RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Sorcery", text)
}

/// My bear and theirs are on the table, it's my turn 3, and these are in my hand.
fn with_bears(spells: &[(&str, &str)]) -> (Table, ObjectId, ObjectId) {
    let mut cards = vec![bear(), kill()];
    cards.extend(spells.iter().map(|(id, text)| spell(id, text)));
    let mut mine = vec!["t_bear", "t_kill"];
    mine.extend(spells.iter().map(|s| s.0));
    let mut t = Table::new(&cards, &[&mine, &["t_bear", "t_kill"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let (me, them) = (t.on_table(ME, "t_bear"), t.on_table(THEM, "t_bear"));
    let (mine, theirs) = (me.unwrap(), them.unwrap());
    (t, mine, theirs)
}

fn there(t: &Table, id: ObjectId) -> bool {
    let object = t.drv.session.state().object(id);
    object.is_some_and(|o| o.zone == magic_ir::Zone::Battlefield)
}

/// CR 122.1d
#[test]
fn a_stun_counter_goes_instead_of_untapping() {
    let text = "Tap target creature and put a stun counter on it.";
    let (mut t, _, bear) = with_bears(&[("t_stun", text)]);
    t.play(ME, "t_stun", vec![object(bear)]);
    assert!(t.tapped(bear));
    t.main(4);
    assert!(t.tapped(bear), "the counter went");
    t.main(6);
    assert!(!t.tapped(bear));
}

/// CR 122.1c
#[test]
fn a_shield_counter_goes_instead_of_dying() {
    let text = "Put a shield counter on target creature.";
    let hit = "This spell deals 5 damage to target creature.";
    let (mut t, bear, _) = with_bears(&[("t_shield", text), ("t_hit", hit)]);
    t.play(ME, "t_shield", vec![object(bear)]);
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(there(&t, bear), "destroying it only takes the counter");
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(!there(&t, bear));

    let (mut t, bear, _) = with_bears(&[("t_shield", text), ("t_hit", hit)]);
    t.play(ME, "t_shield", vec![object(bear)]);
    t.play(ME, "t_hit", vec![object(bear)]);
    assert!(there(&t, bear), "damage too");
}

/// CR 122.1b
#[test]
fn a_keyword_counter_gives_the_keyword() {
    let text = "Put an indestructible counter on target creature.";
    // So there is such a keyword.
    let word = "Target creature gains indestructible until end of turn.";
    let (mut t, bear, _) = with_bears(&[("t_hard", text), ("t_word", word)]);
    t.play(ME, "t_hard", vec![object(bear)]);
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(there(&t, bear));
}

/// CR 122.1h
#[test]
fn a_finality_counter_exiles() {
    let text = "Put a finality counter on target creature.";
    let (mut t, bear, _) = with_bears(&[("t_last", text)]);
    t.play(ME, "t_last", vec![object(bear)]);
    t.play(ME, "t_kill", vec![object(bear)]);
    assert_eq!(t.drv.session.state().player(ME).unwrap().exile.len(), 1);
}

/// Whether `blocker` can block `attacker`, on my turn, and that's allowed by itself.
fn can_block(t: &mut Table, attacker: ObjectId, blocker: ObjectId) -> bool {
    t.attack(&[attacker]);
    for _ in 0..10 {
        if matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
            let block = Action::AssignBlocker { blocker, attacker };
            return t.drv.step(THEM, block).is_ok()
                && t.drv.step(THEM, Action::ConfirmBlockers).is_ok();
        }
        if t.drv.session.state().phase() == GamePhase::Main2 {
            break;
        }
        t.drv.pass_priority();
    }
    false
}

/// CR 701.60c: it has menace and can't block.
#[test]
fn suspected() {
    let sus = ("t_sus", "Suspect target creature.");
    let word = ("t_word", "Target creature gains menace until end of turn.");
    let (mut t, mine, theirs) = with_bears(&[sus, word]);
    assert!(can_block(&mut t, mine, theirs), "as a rule it can");
    let (mut t, mine, theirs) = with_bears(&[sus, word]);
    t.play(ME, "t_sus", vec![object(theirs)]);
    assert!(!can_block(&mut t, mine, theirs));
    let (mut t, mine, theirs) = with_bears(&[sus, word]);
    t.play(ME, "t_sus", vec![object(mine)]);
    assert!(!can_block(&mut t, mine, theirs), "menace");
}

/// CR 701.15b: goaded creatures attack if able.
#[test]
fn goaded() {
    let (mut t, _, theirs) = with_bears(&[("t_goad", "Goad target creature.")]);
    t.play(ME, "t_goad", vec![object(theirs)]);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers)
        || t.drv.session.current_actor() != Some(THEM)
    {
        assert!(t.drv.session.state().turn_number() < 6, "nobody asks them");
        match t.drv.decision() {
            DecisionState::DeclareAttackers => t.attack(&[]),
            _ => {
                t.drv.pass_priority();
            }
        }
    }
    let stays = t.drv.step(THEM, Action::ConfirmAttackers);
    assert!(stays.is_err(), "it has to attack");
}

/// CR 122.1j
#[test]
fn a_hone_counter_sharpens_what_it_is_on() {
    let sword = card(
        "t_sword",
        "Test Sword",
        "{0}",
        "Artifact — Equipment",
        "When this Equipment enters, put two hone counters on it.\nEquip {0}",
    );
    let mut t = Table::new(&[bear(), sword], &[&["t_bear", "t_sword"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_sword", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let sword = t.on_table(ME, "t_sword").unwrap();
    assert_eq!(t.size(bear), (2, 2));
    t.activate(ME, sword, &[object(bear)]);
    t.settle();
    assert_eq!(t.size(bear), (4, 2));
}

/// CR 702.147a: it can't block, and is sacrificed at the end of a combat it attacked in.
#[test]
fn decayed() {
    let text = "Create a 2/2 black Zombie creature token with decayed.";
    let (mut t, _, _) = with_bears(&[("t_rot", text)]);
    t.play(ME, "t_rot", vec![]);
    t.main(5);
    let state = t.drv.session.state();
    let mine = state.player(ME).unwrap().battlefield.iter().copied();
    let zombie = mine
        .filter(|id| state.object(*id).unwrap().is_token())
        .last()
        .unwrap();
    t.attack(&[zombie]);
    assert_eq!(t.tokens(ME), 1);
    t.main(6);
    assert_eq!(t.tokens(ME), 0);
}

/// CR 111.10: cards only say the name. Walkers are creatures, and Incubators and Roles are made apart.
#[test]
fn tokens_known_by_name() {
    for name in [
        "Treasure",
        "Food",
        "Gold",
        "Shard",
        "Clue",
        "Blood",
        "Powerstone",
        "Map",
        "Junk",
        "Lander",
        "Mutagen",
        "Vibranium",
        "Heartwood",
    ] {
        let text = magic_ir::NAMED_TOKENS.iter().find(|(n, _)| *n == name);
        assert!(text.is_some(), "what does a {name} token do?");
        let make = spell("t_make", &format!("Create a {name} token."));
        let mut t = Table::new(&[bear(), make], &[&["t_make"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_make", vec![]);
        assert_eq!(t.tokens(ME), 1, "{name}");
        let db = &t.db.quoted.abilities;
        assert!(db.contains_key(text.unwrap().1), "{name} can't be read");
    }
}

/// Eighty tokens and an anthem. Each Food's own ability is an effect in the same layer as "have
/// flying", and once every pair of them was tried out on a copy of the board for each token that
/// entered: this took two seconds, and a minute in a test.
#[test]
fn a_board_full_of_tokens() {
    let anthem = card(
        "t_wind",
        "Test Wind",
        "{0}",
        "Enchantment",
        "Creatures you control have flying.",
    );
    let feast = card(
        "t_feast",
        "Test Feast",
        "{0}",
        "Sorcery",
        "Create forty 1/1 white Halfling creature tokens and forty Food tokens.",
    );
    let mut t = Table::new(
        &[anthem, feast, bear()],
        &[&["t_wind", "t_feast"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_wind", vec![]);
    t.play(ME, "t_feast", vec![]);
    assert_eq!(t.tokens(ME), 80);
    let state = t.drv.session.state();
    let board = state.evaluate_board();
    let flying = state.db().keyword_id("flying");
    let flies = |id: &&magic_engine::ObjectId| {
        let eval = board.get(**id).unwrap();
        eval.keywords.iter().any(|k| Some(*k) == flying)
    };
    let mine = &state.player(ME).unwrap().battlefield;
    assert_eq!(mine.iter().filter(flies).count(), 40);
}

/// What an Aura or "until end of turn" takes is its new controller's in every way. It stayed in its
/// owner's list, and nobody could attack, block, sacrifice or use abilities with it.
#[test]
fn what_is_taken_can_be_used() {
    let aura = card(
        "t_aura",
        "Test Aura",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nYou control enchanted creature.",
    );
    let treason = spell(
        "t_treason",
        "Gain control of target creature until end of turn. Untap that creature. It gains haste \
         until end of turn.",
    );
    let pinger = creature("t_pinger", "Test Pinger", "2", "{T}: You gain 1 life.");
    let altar = card(
        "t_altar",
        "Test Altar",
        "{0}",
        "Artifact",
        "Sacrifice a creature: You gain 5 life.",
    );
    let shatter = spell("t_shatter", "Destroy target enchantment.");
    let table = || {
        let cards = [
            aura.clone(),
            treason.clone(),
            pinger.clone(),
            altar.clone(),
            shatter.clone(),
            bear(),
        ];
        let mine = ["t_aura", "t_treason", "t_altar"];
        let theirs = ["t_pinger", "t_bear", "t_shatter"];
        let mut t = Table::new(&cards, &[&mine, &theirs]);
        t.main(2);
        t.play(THEM, "t_pinger", vec![]);
        t.main(3);
        t.play(ME, "t_altar", vec![]);
        let it = t.on_table(THEM, "t_pinger").unwrap();
        (t, it)
    };

    // For a turn, and with haste.
    let (mut t, it) = table();
    t.play(ME, "t_treason", vec![object(it)]);
    t.attack(&[it]);
    t.block(&[]);
    t.drv.advance_to(3, GamePhase::Main2, 64);
    assert_eq!(t.life(THEM), 18);
    let altar = t.on_table(ME, "t_altar").unwrap();
    t.activate(ME, altar, &[]);
    t.finish();
    assert_eq!(t.life(ME), 25, "I can sacrifice it");
    assert!(t.in_graveyard(THEM, "t_pinger").is_some());

    // Back with its owner, who can use it on their next turn.
    let (mut t, it) = table();
    t.play(ME, "t_treason", vec![object(it)]);
    t.main(4);
    assert!(t.offered(ME, it).is_empty());
    assert!(!t.offered(THEM, it).is_empty());

    // With an Aura it's sick at first, then it's mine until the Aura goes.
    let (mut t, it) = table();
    t.play(ME, "t_aura", vec![object(it)]);
    assert!(t.offered(ME, it).is_empty(), "it only just came to me");
    t.main(5);
    assert_eq!(t.on_table(ME, "t_pinger"), Some(it));
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(t.life(ME), 21);
    t.main(6);
    assert!(t.offered(THEM, it).is_empty());
    let aura = t.on_table(ME, "t_aura").unwrap();
    t.play(THEM, "t_shatter", vec![object(aura)]);
    assert_eq!(t.on_table(THEM, "t_pinger"), Some(it));
}

/// CR 117.4: whoever passed gets another chance when something is done after that. I cast a creature
/// and pass, they answer, and I couldn't answer that in my own turn.
#[test]
fn an_answer_can_be_answered() {
    let bolt = card(
        "t_bolt",
        "Test Bolt",
        "{0}",
        "Instant",
        "Test Bolt deals 3 damage to target creature.",
    );
    let grow = card(
        "t_grow",
        "Test Grow",
        "{0}",
        "Instant",
        "Target creature gets +3/+3 until end of turn.",
    );
    for turn in [1, 2] {
        let cards = [bear(), bolt.clone(), grow.clone()];
        let hands: [&[&str]; 2] = [&["t_bear", "t_grow"], &["t_bolt"]];
        let mut t = Table::new(&cards, &hands);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let it = t.on_table(ME, "t_bear").unwrap();
        t.main(turn);
        while t.drv.session.current_actor() != Some(THEM) {
            t.drv.pass_priority();
        }
        t.cast(THEM, "t_bolt", vec![object(it)]);
        t.drv.pass_priority();
        assert_eq!(t.drv.session.current_actor(), Some(ME), "turn {turn}");
        assert_eq!(t.drv.session.state().stack().len(), 1);
        t.play(ME, "t_grow", vec![object(it)]);
        t.settle();
        assert_eq!(t.size(it), (5, 5), "turn {turn}");
    }
}

/// CR 508.1g: attacking someone who asks for it costs mana, and nobody has to pay for a creature that
/// has to attack (CR 508.1d).
#[test]
fn attacking_can_cost_mana() {
    let tax = card(
        "t_tax",
        "Test Tax",
        "{0}",
        "Enchantment",
        "Creatures can't attack you unless their controller pays {2} for each creature they control \
         that's attacking you.",
    );
    let must = creature(
        "t_must",
        "Test Must",
        "3",
        "Test Must attacks each combat if able.",
    );
    let table = |mine: &[&str]| {
        let cards = [bear(), tax.clone(), must.clone(), mana()];
        let mut t = Table::new(&cards, &[mine, &["t_tax"]]);
        t.main(1);
        for id in mine.iter().filter(|id| **id != "t_mana") {
            t.play(ME, id, vec![]);
        }
        t.main(2);
        t.play(THEM, "t_tax", vec![]);
        t.main(3);
        t
    };
    let confirm = |t: &Table| {
        t.drv
            .session
            .legal_actions(ME)
            .contains(&Action::ConfirmAttackers)
    };
    let to_attackers = |t: &mut Table| {
        while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            t.drv.pass_priority();
        }
    };
    let assign = |t: &mut Table, attacker| {
        let target = magic_engine::AttackTarget::Player { id: THEM };
        t.drv
            .step(ME, Action::AssignAttacker { attacker, target })
            .unwrap();
    };

    let mut t = table(&["t_bear", "t_must"]);
    to_attackers(&mut t);
    assert!(confirm(&t), "it would have to attack, and that costs");
    let it = t.on_table(ME, "t_bear").unwrap();
    assign(&mut t, it);
    assert!(!confirm(&t), "there's no mana");

    let mut t = table(&["t_bear", "t_bear", "t_mana"]);
    t.play(ME, "t_mana", vec![]);
    to_attackers(&mut t);
    let bears = t.all(ME, "t_bear");
    assign(&mut t, bears[0]);
    assign(&mut t, bears[1]);
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    let source = t.on_table(ME, "t_mana").unwrap();
    assert!(t.tapped(source), "four mana for two");
    t.block(&[]);
    t.drv.advance_to(3, GamePhase::Main2, 64);
    assert_eq!(t.life(THEM), 16);
}

/// CR 603.10a: a copy that dies had the abilities of what it copied, and an attacking creature that
/// dies was attacking.
#[test]
fn it_dies_as_what_it_was() {
    let cards = [
        creature(
            "t_martyr",
            "Test Martyr",
            "2",
            "When Test Martyr dies, you gain 5 life.",
        ),
        creature(
            "t_clone",
            "Test Clone",
            "1",
            "You may have Test Clone enter as a copy of any creature on the battlefield.",
        ),
        creature(
            "t_mourner",
            "Test Mourner",
            "7",
            "Whenever an attacking creature dies, you gain 1 life.",
        ),
        bear(),
        kill(),
    ];
    let mut t = Table::new(&cards, &[&["t_clone", "t_kill"], &["t_martyr"]]);
    t.main(2);
    t.play(THEM, "t_martyr", vec![]);
    t.main(3);
    t.play(ME, "t_clone", vec![]);
    t.finish();
    let copy = t.on_table(ME, "t_clone").unwrap();
    assert_eq!(t.size(copy), (2, 2));
    t.play(ME, "t_kill", vec![object(copy)]);
    t.finish();
    assert_eq!(t.life(ME), 25);

    let mine = ["t_mourner", "t_bear", "t_kill"];
    let mut t = Table::new(&cards, &[&mine, &["t_kill"]]);
    t.main(1);
    t.play(ME, "t_mourner", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(3);
    let it = t.on_table(ME, "t_bear").unwrap();
    t.attack(&[it]);
    t.play(ME, "t_kill", vec![object(it)]);
    t.finish();
    assert_eq!(t.life(ME), 21);
}

/// CR 109.4, 608.2h: a card in exile has no controller. "Its controller" is who had it last.
#[test]
fn its_controller_is_who_had_it_last() {
    let mut cards = vec![bear()];
    cards.push(spell(
        "t_treason",
        "Gain control of target creature until end of turn.",
    ));
    cards.push(spell(
        "t_exile",
        "Exile target creature. Its controller gains 4 life.",
    ));
    let mut t = Table::new(&cards, &[&["t_treason", "t_exile"], &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let it = t.on_table(THEM, "t_bear").unwrap();
    t.play(ME, "t_treason", vec![object(it)]);
    t.play(ME, "t_exile", vec![object(it)]);
    assert_eq!((t.life(ME), t.life(THEM)), (24, 20));
}

/// The first turn has an upkeep, and what's on the table by then can trigger.
#[test]
fn the_first_upkeep_counts() {
    let ley = card(
        "t_ley",
        "Test Ley",
        "{0}",
        "Enchantment",
        "If this card is in your opening hand, you may begin the game with it on the battlefield.\n\
         At the beginning of your upkeep, you gain 1 life.",
    );
    let mut t = Table::new(&[ley], &[&["t_ley"], &["t_ley"]]);
    t.say(ChoiceAnswer::YesNo { value: true });
    t.say(ChoiceAnswer::YesNo { value: true });
    t.main(1);
    assert_eq!(t.life(ME), 21);
}

/// A Leyline with nothing else on it.
fn ley() -> magic_compiler::RawCardInput {
    card(
        "t_plain_ley",
        "Test Plain Ley",
        "{0}",
        "Enchantment",
        "If this card is in your opening hand, you may begin the game with it on the battlefield.",
    )
}

/// Who is asked, and what.
fn the_question(t: &Table) -> (PlayerId, String) {
    let who = t.drv.session.current_actor().unwrap();
    let DecisionState::Prompt {
        request: ChoiceRequest::YesNo { label, .. },
    } = t.drv.session.view_model(Some(who)).decision
    else {
        panic!("expected a yes or no, got {:?}", t.drv.decision());
    };
    (who, label)
}

/// CR 103.6: it's the owner's choice, once for each card.
#[test]
fn a_leyline_is_a_question() {
    let mut t = Table::new(&[ley()], &[&["t_plain_ley"], &["t_plain_ley"]]);
    assert!(matches!(t.drv.decision(), DecisionState::Prompt { .. }));
    t.say(ChoiceAnswer::YesNo { value: true });
    t.say(ChoiceAnswer::YesNo { value: false });
    assert!(matches!(t.drv.decision(), DecisionState::Priority));
    let first = t.drv.session.state().active_player();
    let other = PlayerId(1 - first.0);
    assert!(t.on_table(first, "t_plain_ley").is_some());
    assert!(t.on_table(other, "t_plain_ley").is_none());
    // The one left in hand is cast like any other card.
    t.main(2);
    t.play(other, "t_plain_ley", vec![]);
    assert!(t.on_table(other, "t_plain_ley").is_some());
}

/// Two in one hand are two questions.
#[test]
fn two_leylines_are_two_questions() {
    let mut t = Table::new(&[ley(), bear()], &[&["t_plain_ley"; 2], &["t_bear"]]);
    let (who, _) = the_question(&t);
    let def = t.def("t_plain_ley");
    let state = t.drv.session.state();
    let in_hand = (state.player(who).unwrap().hand.iter())
        .filter(|&&o| state.object(o).unwrap().card_def == def)
        .count();
    assert!(in_hand >= 2, "a hand with several of them");
    for i in 0..in_hand {
        assert_eq!(the_question(&t).0, who, "question {i}");
        t.say(ChoiceAnswer::YesNo { value: i == 0 });
    }
    assert!(matches!(t.drv.decision(), DecisionState::Priority));
    assert_eq!(t.count(who, "t_plain_ley"), 1);
}

/// CR 103.6: the starting player takes all of theirs, then the others in turn order.
#[test]
fn the_starting_player_is_asked_first() {
    let mut t = Table::new(
        &[ley()],
        &[&["t_plain_ley"], &["t_plain_ley"], &["t_plain_ley"]],
    );
    let first = t.drv.session.state().active_player();
    let mut asked = Vec::new();
    for _ in 0..3 {
        asked.push(the_question(&t).0);
        t.say(ChoiceAnswer::YesNo { value: true });
    }
    let n = 3;
    let order: Vec<PlayerId> = (0..n).map(|i| PlayerId((first.0 + i) % n)).collect();
    assert_eq!(asked, order);
}

/// A Leyline that asks something as it enters, and what it does once that's known.
fn asking_ley() -> magic_compiler::RawCardInput {
    card(
        "t_asking_ley",
        "Test Asking Ley",
        "{0}",
        "Enchantment",
        "If this card is in your opening hand, you may begin the game with it on the battlefield.\n\
         As this enchantment enters, choose a color.\n\
         At the beginning of your upkeep, you gain 1 life.",
    )
}

/// What it asks is asked before the next card's turn comes, and before the first turn.
#[test]
fn a_leyline_that_asks_something() {
    let hand: &[&str] = &["t_asking_ley", "t_asking_ley"];
    let mut t = Table::new(&[asking_ley()], &[hand, hand]);
    let first = t.drv.session.state().active_player();
    let mut asked = Vec::new();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        asked.push(the_question(&t).0);
        t.say(ChoiceAnswer::YesNo { value: true });
        assert!(
            t.drv.session.state().pending_replacement().is_some(),
            "which color"
        );
        t.say(ChoiceAnswer::PickMode { index: 0 });
    }
    let other = PlayerId(1 - first.0);
    let each = |who| asked.iter().filter(|w| **w == who).count();
    assert!(each(first) >= 2 && each(other) >= 2, "{asked:?}");
    assert!(asked[..each(first)].iter().all(|w| *w == first));
    for who in [first, other] {
        assert_eq!(t.count(who, "t_asking_ley"), each(who));
    }
    t.main(1);
    assert_eq!(t.life(first), 20 + each(first) as i32);
}

/// Conceding at that question leaves the others theirs.
#[test]
fn conceding_at_what_a_leyline_asks() {
    let hand: &[&str] = &["t_asking_ley"];
    let mut t = Table::new(&[asking_ley()], &[hand, hand, hand]);
    let (who, _) = the_question(&t);
    t.say(ChoiceAnswer::YesNo { value: true });
    t.drv.step(who, Action::Concede).unwrap();
    let (next, _) = the_question(&t);
    assert_eq!(next, PlayerId((who.0 + 1) % 3));
}

/// Somebody who concedes while asked takes the others' questions with them; the game goes on.
#[test]
fn conceding_while_asked() {
    let mut t = Table::new(
        &[ley()],
        &[&["t_plain_ley"], &["t_plain_ley"], &["t_plain_ley"]],
    );
    let (who, _) = the_question(&t);
    t.drv.step(who, Action::Concede).unwrap();
    let (next, _) = the_question(&t);
    assert_ne!(next, who);
    t.say(ChoiceAnswer::YesNo { value: true });
    let (last, _) = the_question(&t);
    assert!(last != who && last != next);
    // A player who isn't asked concedes: no question for them.
    t.drv.step(last, Action::Concede).unwrap();
    assert!(matches!(t.drv.decision(), DecisionState::GameOver { .. }));
    assert_eq!(t.count(who, "t_plain_ley"), 0);
}

/// The one who conceded first was the starting player: the game starts with the next one.
#[test]
fn the_starting_player_concedes() {
    let mut t = Table::new(
        &[ley()],
        &[&["t_plain_ley"], &["t_plain_ley"], &["t_plain_ley"]],
    );
    let (who, _) = the_question(&t);
    t.drv.step(who, Action::Concede).unwrap();
    t.say(ChoiceAnswer::YesNo { value: false });
    t.say(ChoiceAnswer::YesNo { value: false });
    assert!(matches!(t.drv.decision(), DecisionState::Priority));
    assert_eq!(t.drv.session.state().turn_number(), 1);
    assert_ne!(t.drv.session.state().active_player(), who);
}

/// Another player's view doesn't say which card is asked about, as it's still in their hand.
#[test]
fn the_others_dont_see_which_card() {
    let t = Table::new(&[ley()], &[&["t_plain_ley"], &["t_plain_ley"]]);
    let (who, label) = the_question(&t);
    assert!(label.contains("Test Plain Ley"), "{label}");
    let other = PlayerId(1 - who.0);
    let seen = t.drv.session.view_model(Some(other));
    let prompt = seen.prompt.expect("the question is shown");
    assert!(prompt.is_redacted);
    let ChoiceRequest::YesNo { label, .. } = &prompt.request else {
        panic!("{:?}", prompt.request);
    };
    assert!(label.is_empty());
    let DecisionState::Prompt {
        request: ChoiceRequest::YesNo { label, .. },
    } = &seen.decision
    else {
        panic!("{:?}", seen.decision);
    };
    assert!(label.is_empty());
    // The one asked sees it.
    let mine = t.drv.session.view_model(Some(who));
    assert!(!mine.prompt.unwrap().is_redacted);
}

/// A game that's asking can be kept and picked up again.
#[test]
fn a_game_can_be_picked_up_while_asking() {
    let mut t = Table::new(&[ley()], &[&["t_plain_ley"], &["t_plain_ley"]]);
    t.say(ChoiceAnswer::YesNo { value: true });
    let log = t.drv.session.replay_log().clone();
    let mut again = magic_engine::MatchSession::from_replay(Arc::clone(&t.db), log).unwrap();
    assert_eq!(again.current_actor(), t.drv.session.current_actor());
    let who = again.current_actor().unwrap();
    let yes = ChoiceAnswer::YesNo { value: true };
    let say = again
        .legal_actions(who)
        .into_iter()
        .find(|a| matches!(a, Action::Answer { answer, .. } if *answer == yes))
        .expect("it still asks");
    again.apply_action(who, say).unwrap();
    assert!(matches!(
        again.decision_info().state_kind,
        magic_engine::DecisionKind::Priority
    ));
}

/// "Can't draw more than one card each turn": the first of three is drawn, on any turn.
#[test]
fn one_card_is_still_drawn() {
    let mut cards = vec![card(
        "t_limit",
        "Test Limit",
        "{0}",
        "Enchantment",
        "Each player can't draw more than one card each turn.",
    )];
    cards.push(spell("t_three", "Draw three cards."));
    let mut t = Table::new(&cards, &[&["t_limit", "t_three"], &["t_three"]]);
    t.main(1);
    t.play(ME, "t_limit", vec![]);
    let before = t.hand(ME);
    t.play(ME, "t_three", vec![]);
    assert_eq!(t.hand(ME), before, "one for the spell");
    // They have drawn theirs for the turn.
    t.main(2);
    let before = t.hand(THEM);
    t.play(THEM, "t_three", vec![]);
    assert_eq!(t.hand(THEM), before - 1);
}

/// CR 608.2h: how big it becomes is decided once. X was forgotten, and it was 0/0.
#[test]
fn it_becomes_x_x() {
    let cards = [
        bear(),
        mana(),
        card(
            "t_grow",
            "Test Grow",
            "{X}",
            "Sorcery",
            "Creatures you control have base power and toughness X/X until end of turn.",
        ),
        card(
            "t_staff",
            "Test Staff",
            "{0}",
            "Artifact",
            "{0}: Test Staff becomes an X/X Construct artifact creature until end of turn, where X is \
             the number of cards in your hand.",
        ),
    ];
    let hand = ["t_bear", "t_staff", "t_grow", "t_mana"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_staff", vec![]);
    let staff = t.on_table(ME, "t_staff").unwrap();
    let n = t.hand(ME) as i32;
    t.activate(ME, staff, &[]);
    t.finish();
    assert_eq!(t.size(staff), (n, n));
    t.mana(ME);
    assert_eq!(t.size(staff), (n, n), "one card fewer by now");
}

/// "Whenever another card is put into a graveyard" (Planar Void): not for itself.
#[test]
fn another_card_is_not_this_one() {
    let v = card(
        "t_void",
        "Test Void",
        "{0}",
        "Enchantment",
        "Whenever another card is put into a graveyard from anywhere, exile that card.",
    );
    let k = card(
        "t_kill",
        "Test Kill",
        "{0}",
        "Instant",
        "Destroy target enchantment.",
    );
    let mut t = Table::new(&[v, k, bear()], &[&["t_void", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_void", vec![]);
    let v = t.on_table(ME, "t_void").unwrap();
    t.play(
        ME,
        "t_kill",
        vec![magic_engine::TargetRef::Object { id: v }],
    );
    t.finish();
    assert!(t.in_graveyard(ME, "t_void").is_some());
}

/// CR 508.8: a turn without attackers has an end of combat too.
#[test]
fn combat_ends_without_attackers() {
    let text = "At end of combat, you gain 1 life.";
    let it = card("t_it", "Test It", "{0}", "Enchantment", text);
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let life = t.life(ME);
    t.drv.advance_to(1, GamePhase::EndStep, 64);
    assert_eq!(t.life(ME), life + 1);
    t.drv.advance_to(2, GamePhase::EndStep, 64);
    assert_eq!(t.life(ME), life + 2, "in their turn too");
}
