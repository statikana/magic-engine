//! What used to be read but simplified, found by writing cards back in English (`in_words`): played
//! once where it must not happen and once where it must.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, DecisionState};
use magic_ir::GamePhase;
use table::*;

fn free(id: &str, name: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, name, "{0}", type_line, text)
}

fn of_type(type_line: &str, c: RawCardInput) -> RawCardInput {
    RawCardInput {
        type_line: type_line.into(),
        ..c
    }
}

/// A game with this card in my hand and the usual around it, on my first turn.
fn table_with(it: RawCardInput) -> Table {
    let cards = [
        it,
        bear(),
        kill(),
        mana(),
        of_type("Creature — Vampire", creature("t_bat", "Test Bat", "3", "")),
        free("t_sip", "Test Sip", "Instant", "You gain 3 life."),
        free("t_twist", "Test Twist", "Sorcery", "Tap target creature."),
        free("t_loot", "Test Loot", "Sorcery", "Discard a card."),
        card("t_forest", "Forest", "", "Basic Land — Forest", ""),
    ];
    let mine = [
        "t_it", "t_bear", "t_bear", "t_bear", "t_kill", "t_kill", "t_kill", "t_kill", "t_kill",
        "t_sip", "t_sip", "t_twist", "t_loot", "t_forest",
    ];
    let theirs = ["t_bear", "t_bear", "t_bat", "t_mana", "t_sip", "t_kill"];
    let mut t = Table::new(&cards, &[&mine, &theirs]);
    t.main(1);
    t
}

fn kill_mine(t: &mut Table, id: &str) {
    let at = object(t.on_table(ME, id).unwrap());
    t.play(ME, "t_kill", vec![at]);
}

/// Until it's this player's turn to say something.
fn until_asked(t: &mut Table, who: magic_engine::PlayerId) {
    while t.drv.session.current_actor() != Some(who) {
        t.drv.pass_priority();
    }
}

/// Revolt: one of mine, not one of theirs.
#[test]
fn left_under_my_control() {
    let it = free(
        "t_it",
        "Test It",
        "Enchantment",
        "At the beginning of your end step, if a permanent left the battlefield under your control \
         this turn, you gain 5 life.",
    );
    let mut t = table_with(it);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let theirs = object(t.on_table(THEM, "t_bear").unwrap());
    t.play(ME, "t_kill", vec![theirs]);
    t.main(4);
    assert_eq!(t.life(ME), 20);
    t.main(5);
    t.play(ME, "t_bear", vec![]);
    kill_mine(&mut t, "t_bear");
    t.main(6);
    assert_eq!(t.life(ME), 25);
}

/// A creature spell before it doesn't make it the second.
#[test]
fn the_first_noncreature_spell() {
    let it = free(
        "t_it",
        "Test It",
        "Creature — Elf",
        "Whenever you cast your first noncreature spell each turn, you gain 5 life.",
    );
    let mut t = table_with(RawCardInput {
        power: Some("1".into()),
        toughness: Some("1".into()),
        ..it
    });
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(t.life(ME), 20);
    t.play(ME, "t_sip", vec![]);
    assert_eq!(t.life(ME), 28);
    t.play(ME, "t_sip", vec![]);
    assert_eq!(t.life(ME), 31);
}

#[test]
fn any_spell_but_the_first() {
    let text = "Whenever you cast a spell other than your first spell each turn, you gain 5 life.";
    let mut t = table_with(free("t_it", "Test It", "Enchantment", text));
    t.play(ME, "t_it", vec![]);
    t.main(3);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(t.life(ME), 20);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(t.life(ME), 25);
}

/// "Pays {X}, where X is" that number, and not nothing.
#[test]
fn unless_they_pay_that_much() {
    let text = "Counter target spell unless its controller pays {X}, where X is the greatest \
                power among creatures you control.";
    // With a 2/2 they have 3 of their 5 mana left. Without one it costs nothing.
    for (creatures, left) in [(1, 3), (0, 5)] {
        let mut t = table_with(free("t_it", "Test It", "Instant", text));
        for _ in 0..creatures {
            t.play(ME, "t_bear", vec![]);
        }
        t.main(2);
        t.mana(THEM);
        t.cast(THEM, "t_bear", vec![]);
        let spell = t.drv.session.state().stack()[0];
        until_asked(&mut t, ME);
        t.cast(ME, "t_it", vec![object(spell)]);
        t.finish();
        let pool = t.drv.session.state().player(THEM).unwrap().mana_pool;
        assert_eq!(pool.iter().sum::<u32>(), left);
        assert_eq!(t.count(THEM, "t_bear"), 1, "{creatures} creatures");
    }
}

/// The one that was dealt damage, not the one that dealt it.
#[test]
fn destroy_that_creature() {
    let it = RawCardInput {
        toughness: Some("7".into()),
        ..creature(
            "t_it",
            "Test It",
            "1",
            "Whenever this creature deals damage to a Vampire, destroy that creature.",
        )
    };
    let mut t = table_with(it);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    t.play(THEM, "t_bat", vec![]);
    t.main(3);
    let me = t.on_table(ME, "t_it").unwrap();
    let bat = t.on_table(THEM, "t_bat").unwrap();
    t.attack(&[me]);
    t.block(&[(bat, me)]);
    t.main(4);
    assert!(t.on_table(ME, "t_it").is_some());
    assert!(t.in_graveyard(THEM, "t_bat").is_some());
}

/// By me, and from my hand.
#[test]
fn no_spell_from_my_hand() {
    let text = "At the beginning of your end step, if you haven't cast a spell from your hand this \
                turn, you gain 5 life.";
    let mut t = table_with(free("t_it", "Test It", "Enchantment", text));
    t.play(ME, "t_it", vec![]);
    t.main(2);
    assert_eq!(t.life(ME), 20);
    t.main(3);
    until_asked(&mut t, THEM);
    t.play(THEM, "t_sip", vec![]);
    t.main(4);
    assert_eq!(t.life(ME), 25);
}

/// All of them, not just one.
#[test]
fn everybody_blocks_it() {
    let text = "All creatures able to block target creature this turn do so.";
    let mut t = table_with(free("t_it", "Test It", "Sorcery", text));
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bat", vec![]);
    t.main(3);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_it", vec![object(bear)]);
    t.attack(&[bear]);
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
    for id in ["t_bear", "t_bat"] {
        assert!(t.drv.step(THEM, Action::ConfirmBlockers).is_err());
        let blocker = t.on_table(THEM, id).unwrap();
        let block = Action::AssignBlocker {
            blocker,
            attacker: bear,
        };
        t.drv.step(THEM, block).unwrap();
    }
    t.drv.step(THEM, Action::ConfirmBlockers).unwrap();
}

/// "It" is the card in the graveyard, not the land.
#[test]
fn return_it_from_the_graveyard() {
    let text = "Whenever a land you control enters, if this card is in your graveyard, you may \
                return it to your hand.";
    let mut t = table_with(creature("t_it", "Test It", "1", text));
    t.play(ME, "t_it", vec![]);
    kill_mine(&mut t, "t_it");
    let object = t.in_hand(ME, "t_forest");
    let (from_zone, face_index) = (magic_ir::Zone::Hand, 0);
    t.drv
        .step(
            ME,
            Action::PlayLand {
                object,
                from_zone,
                face_index,
            },
        )
        .unwrap();
    t.finish();
    t.in_hand(ME, "t_it");
    assert_eq!(t.count(ME, "t_forest"), 1);
}

/// Of the creature that becomes tapped.
#[test]
fn not_declared_as_an_attacker() {
    let text = "Whenever a creature becomes tapped, if it isn't being declared as an attacker, you \
                gain 5 life.";
    let mut t = table_with(free("t_it", "Test It", "Enchantment", text));
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_bear", vec![]);
    t.main(3);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.attack(&[bear]);
    t.main(4);
    assert_eq!(t.life(ME), 20);
    t.main(5);
    t.play(ME, "t_twist", vec![object(bear)]);
    assert_eq!(t.life(ME), 25);
}

/// Cards above it in the graveyard, not creatures on the battlefield.
#[test]
fn creature_cards_above_it() {
    let text = "At the beginning of your upkeep, if this card is in your graveyard with three or \
                more creature cards above it, you may put this card onto the battlefield.";
    for above in [2, 3] {
        let mut t = table_with(creature("t_it", "Test It", "1", text));
        t.play(ME, "t_it", vec![]);
        for _ in 0..3 {
            t.play(ME, "t_bear", vec![]);
        }
        kill_mine(&mut t, "t_it");
        for _ in 0..above {
            kill_mine(&mut t, "t_bear");
        }
        t.drv.advance_to(3, GamePhase::Upkeep, 64);
        t.finish();
        let back = t.on_table(ME, "t_it").is_some();
        assert_eq!(back, above == 3, "{above} above it");
    }
}

/// Both halves come back.
#[test]
fn all_others_with_that_name() {
    let text = "When this creature enters, exile target nonland permanent an opponent controls and \
                all other nonland permanents that player controls with the same name as that \
                permanent until this creature leaves the battlefield.";
    let mut t = table_with(creature("t_it", "Test It", "1", text));
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bat", vec![]);
    t.main(3);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.cast(ME, "t_it", vec![]);
    let aim = Action::SelectTarget {
        target: object(bear),
    };
    while !t.drv.session.legal_actions(ME).contains(&aim) {
        t.drv.pass_priority();
    }
    t.drv.step(ME, aim).unwrap();
    t.finish();
    assert_eq!((t.count(THEM, "t_bear"), t.count(THEM, "t_bat")), (0, 1));
    kill_mine(&mut t, "t_it");
    t.finish();
    assert_eq!(t.count(THEM, "t_bear"), 2);
}

/// "Until this leaves the battlefield": then it's back.
#[test]
fn until_it_leaves() {
    let text = "When this creature enters, exile target creature an opponent controls until this \
                creature leaves the battlefield.";
    let mut t = table_with(creature("t_it", "Test It", "1", text));
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    t.cast(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.count(THEM, "t_bear"), 0);
    kill_mine(&mut t, "t_it");
    t.finish();
    assert_eq!(t.count(THEM, "t_bear"), 1);
}

/// What comes back may ask something first, and the rest comes after that.
#[test]
fn a_copy_comes_back() {
    let text = "When this creature enters, exile all other creatures until this creature leaves the \
                battlefield.";
    let twin = creature(
        "t_twin",
        "Test Twin",
        "0",
        "You may have this creature enter as a copy of any creature on the battlefield.",
    );
    let cards = [creature("t_it", "Test It", "1", text), twin, bear(), kill()];
    let mine = ["t_it", "t_bear", "t_twin", "t_bear", "t_kill"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.cast(ME, "t_twin", vec![]);
    t.finish();
    t.cast(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.count(ME, "t_bear") + t.count(ME, "t_twin"), 0);
    // A creature for the twin to be a copy of.
    t.play(ME, "t_bear", vec![]);
    kill_mine(&mut t, "t_it");
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 2);
    let twin = t.on_table(ME, "t_twin").unwrap();
    assert_eq!(t.size(twin), (2, 2));
}
