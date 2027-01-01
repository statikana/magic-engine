//! What used to be read but simplified, found by writing cards back in English (`in_words`): played
//! once where it must not happen and once where it must.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState};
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

/// "The chosen creature", though something else was sacrificed since.
#[test]
fn the_chosen_one() {
    let text = "Choose target creature an opponent controls. You may sacrifice a creature. If you do, \
                put a +1/+1 counter on the chosen creature.";
    let mut t = table_with(free("t_it", "Test It", "Sorcery", text));
    t.main(2);
    t.play(THEM, "t_bat", vec![]);
    t.main(3);
    t.play(ME, "t_bear", vec![]);
    let bat = t.on_table(THEM, "t_bat").unwrap();
    t.cast(ME, "t_it", vec![object(bat)]);
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert_eq!(t.size(bat), (4, 4));
}

/// What a card with this text will do, in words.
fn in_words(type_line: &str, text: &str) -> String {
    let it = free("t_it", "Test It", type_line, text);
    let it = RawCardInput {
        power: type_line.contains("Creature").then(|| "1".into()),
        toughness: type_line.contains("Creature").then(|| "1".into()),
        ..it
    };
    let bundle = magic_compiler::compile_bundle(&[it], Vec::new()).unwrap();
    let db = magic_ir::CardDatabase::from_bundle(bundle).unwrap();
    assert!(db.cards[0].fully_supported, "{text}");
    let words = magic_compiler::in_words::card(&db, &db.cards[0]);
    let words: Vec<_> = words.into_iter().map(|s| s.words).collect();
    words.join(" ")
}

/// Where only the reading was wrong.
#[test]
fn read_in_full() {
    let cases = [
        (
            "Sorcery",
            "Shuffle target creature card from your graveyard into your library.",
            "then shuffle",
        ),
        (
            "Sorcery",
            "Look at the top two cards of your library. Put one of them into your graveyard.",
            "the rest on top of the library",
        ),
        (
            "Instant",
            "Target creature gets +0/+X until end of turn, where X is its mana value.",
            "where Y is that one⟨target creature⟩'s mana value",
        ),
        (
            "Creature — Elf",
            "Whenever you cast a black spell, you may destroy target creature if it's tapped.",
            "if target creature is tapped",
        ),
        (
            "Sorcery",
            "Return target nonland permanent card from your graveyard to the battlefield.",
            "target nonland permanent card in your graveyard",
        ),
        (
            "Creature — Elf",
            "When this creature enters, search your library for a black card, a green card, and a \
             blue card. Put those cards into your graveyard, then shuffle.",
            "a black card and a green card and a blue card",
        ),
        (
            "Creature — Elf",
            "Whenever this creature deals combat damage to a player, you create a 2/2 green Wolf \
             creature token and that player mills ten cards.",
            "that player mills 10 cards",
        ),
        (
            "Instant",
            "Until end of turn, target artifact or creature becomes a 4/4 Angel artifact creature \
             and gains flying.",
            "that one⟨target artifact or creature⟩ gains flying until end of turn",
        ),
        (
            "Artifact",
            "{2}: Until end of turn, this artifact becomes a 3/2 Construct artifact creature and \
             loses flying.",
            "~ loses flying until end of turn",
        ),
        (
            "Creature — Elf",
            "{2}: This creature becomes a 2/2 blue Horror artifact creature until end of turn and \
             can't be blocked this turn.",
            "~ can't be blocked",
        ),
        (
            "Sorcery",
            "Exile the top X cards of your library, where X is one plus the number of spells cast \
             this turn.",
            "the number of spells cast this turn",
        ),
        (
            "Sorcery",
            "Sacrifice a creature. If you do, you may put a creature card and/or a land card from \
             your hand onto the battlefield.",
            "in your hand onto the battlefield, and put up to 1 land card",
        ),
        (
            "Instant",
            "Return target creature to its owner's hand. Then return another target creature to its \
             owner's hand unless its controller pays {1}.",
            "return another target creature to its owner's hand unless",
        ),
        (
            "Creature — Elf",
            "{T}: Add {G}{G}. Spend this mana only to cast kicked spells.",
            "only to cast a kicked spell",
        ),
    ];
    for (type_line, text, want) in cases {
        let words = in_words(type_line, text);
        assert!(words.contains(want), "{text}\n{words}");
    }
}

/// "If that creature is attacking, you may put it on top instead": which creature that is.
#[test]
fn if_that_creature_is_attacking() {
    let text = "Return target creature to its owner's hand. If that creature is attacking, you may \
                put it on top of its owner's library instead.";
    let it = free("t_it", "Test It", "Instant", text);
    let cards = [it, bear()];
    for attacking in [false, true] {
        let mut t = Table::new(&cards, &[&["t_bear"], &["t_it"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.main(3);
        let bear = t.on_table(ME, "t_bear").unwrap();
        let hand = t.hand(ME);
        if attacking {
            t.attack(&[bear]);
        }
        until_asked(&mut t, THEM);
        t.cast(THEM, "t_it", vec![object(bear)]);
        t.finish();
        assert_eq!(t.count(ME, "t_bear"), 0);
        assert_eq!(t.hand(ME) - hand, usize::from(!attacking));
    }
}

/// Whoever cast the spell can still pay.
#[test]
fn may_counter_unless_they_pay() {
    let text = "When this creature enters, you may counter target spell unless its controller pays \
                {1}.";
    let it = RawCardInput {
        oracle_text: format!("Flash\n{text}"),
        ..creature("t_it", "Test It", "1", "")
    };
    let mut t = table_with(it);
    t.main(2);
    t.mana(THEM);
    t.cast(THEM, "t_bear", vec![]);
    let spell = t.drv.session.state().stack()[0];
    until_asked(&mut t, ME);
    t.cast(ME, "t_it", vec![]);
    let aim = Action::SelectTarget {
        target: object(spell),
    };
    while !t.drv.session.legal_actions(ME).contains(&aim) {
        t.drv.pass_priority();
    }
    t.drv.step(ME, aim).unwrap();
    t.finish();
    assert_eq!(t.count(THEM, "t_bear"), 1);
    let pool = t.drv.session.state().player(THEM).unwrap().mana_pool;
    assert_eq!(pool.iter().sum::<u32>(), 4);
}

/// The Auras on this creature, not those on what it's attached to (it isn't attached to anything).
#[test]
fn for_each_aura_attached_to_it() {
    let text = "This creature gets +2/+2 for each Aura attached to it.";
    let aura = free(
        "t_aura",
        "Test Aura",
        "Enchantment — Aura",
        "Enchant creature",
    );
    let cards = [creature("t_it", "Test It", "1", text), aura];
    let mut t = Table::new(&cards, &[&["t_it", "t_aura"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let me = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(me), (1, 1));
    t.play(ME, "t_aura", vec![object(me)]);
    assert_eq!(t.size(me), (3, 3));
}

/// Only as long as I control this, not as long as it's there.
#[test]
fn for_as_long_as_i_control_it() {
    let text = "When this creature enters, gain control of target artifact for as long as you \
                control this creature.";
    let steal = free(
        "t_steal",
        "Test Steal",
        "Sorcery",
        "Gain control of target creature.",
    );
    let cards = [creature("t_it", "Test It", "1", text), steal, mana()];
    let mut t = Table::new(&cards, &[&["t_it"], &["t_mana", "t_steal"]]);
    t.main(2);
    t.play(THEM, "t_mana", vec![]);
    let artifact = t.on_table(THEM, "t_mana").unwrap();
    t.main(3);
    t.cast(ME, "t_it", vec![]);
    t.finish();
    let whose = |t: &Table| {
        let board = t.drv.session.state().evaluate_board();
        board.get(artifact).unwrap().controller
    };
    assert_eq!(whose(&t), ME);
    t.main(4);
    let me = t.on_table(ME, "t_it").unwrap();
    t.play(THEM, "t_steal", vec![object(me)]);
    assert_eq!(whose(&t), THEM);
}

/// The same said about each creature.
#[test]
fn for_each_equipment_attached_to_it() {
    let text = "Each creature you control gets +2/+0 for each Equipment attached to it.";
    let blade = free("t_blade", "Test Blade", "Artifact — Equipment", "Equip {0}");
    let cards = [creature("t_it", "Test It", "1", text), bear(), blade];
    let mut t = Table::new(&cards, &[&["t_it", "t_bear", "t_blade"], &["t_bear"]]);
    t.main(1);
    for id in ["t_it", "t_bear", "t_blade"] {
        t.play(ME, id, vec![]);
    }
    let (me, bear) = (
        t.on_table(ME, "t_it").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    let blade = t.on_table(ME, "t_blade").unwrap();
    t.activate(ME, blade, &[object(bear)]);
    t.finish();
    assert_eq!((t.size(me), t.size(bear)), ((1, 1), (4, 2)));
}

/// "Until the end of your next turn" is over when that turn is, not before it begins.
#[test]
fn until_the_end_of_my_next_turn() {
    let text = "Exile the top card of your library. Until the end of your next turn, you may play \
                that card.";
    let it = free("t_it", "Test It", "Sorcery", text);
    let sip = free("t_sip", "Test Sip", "Instant", "You gain 3 life.");
    let mut t = Table::new(&[it, sip], &[&["t_it", "t_sip"], &["t_sip"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let card = t.drv.session.state().player(ME).unwrap().exile[0];
    let mut mine = Vec::new();
    for turn in [1, 3, 5] {
        t.main(turn);
        mine.push(!t.offered(ME, card).is_empty());
    }
    assert_eq!(mine, [true, true, false]);
}

/// Later this turn too, and only this turn.
#[test]
fn until_end_of_turn_i_may_cast() {
    let text = "Exile the top four cards of your library. Until end of turn, you may cast noncreature \
                spells from among those cards without paying their mana costs.";
    let words = in_words("Sorcery", text);
    assert!(
        words.contains("you may cast") && words.contains("this turn"),
        "{words}"
    );
    let mut t = table_with(free("t_it", "Test It", "Sorcery", text));
    t.play(ME, "t_it", vec![]);
    let may = |t: &Table| {
        let state = t.drv.session.state();
        let exile = state.player(ME).unwrap().exile.iter();
        let can = exile.filter(|id| {
            let r = state.rare(**id);
            r.is_some_and(|r| !r.playable.is_empty())
        });
        can.count()
    };
    let state = t.drv.session.state();
    let creature = |id: &&magic_engine::ObjectId| {
        let card = state.object(**id).unwrap().card_def;
        let face = &state.db().get(card).unwrap().faces[0];
        let spell = magic_ir::CardTypeMask::CREATURE | magic_ir::CardTypeMask::LAND;
        !face.characteristics.types.intersects(spell)
    };
    let noncreature = state
        .player(ME)
        .unwrap()
        .exile
        .iter()
        .filter(creature)
        .count();
    assert_eq!(may(&t), noncreature);
}

/// "A spell from among them": when I've cast one, the others stay.
#[test]
fn one_of_them_until_end_of_turn() {
    let text = "Exile the top three cards of your library. Until end of turn, you may cast a spell \
                from among those cards without paying its mana cost.";
    let it = free("t_it", "Test It", "Sorcery", text);
    let sip = card("t_sip", "Test Sip", "{5}", "Instant", "You gain 3 life.");
    let cheap = free("t_opt", "Test Opt", "Instant", "Draw a card.");
    let mut t = Table::new(
        &[it, sip, cheap],
        &[&["t_it", "t_sip", "t_sip"], &["t_opt"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let exile = t.drv.session.state().player(ME).unwrap().exile.clone();
    let can = |t: &Table| {
        exile
            .iter()
            .filter(|id| !t.offered(ME, **id).is_empty())
            .count()
    };
    assert_eq!(can(&t), 3);
    let cast = t.offered(ME, exile[0])[0].clone();
    t.drv.step(ME, cast).unwrap();
    t.finish();
    assert_eq!(can(&t), 0);
}

/// "Protection from" what the engine has to know: each one once was only words.
#[test]
fn protection_from_each_of_my_opponents() {
    let protected = |text: &str, from: &str| {
        let mut t = table_with(free("t_it", "Test It", "Instant", text));
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_it", vec![object(bear)]);
        let whose = |id: &str, who| {
            let hand = &t.drv.session.state().player(who).unwrap().hand;
            let def = t.def(id);
            let is = |o: &&magic_engine::ObjectId| {
                t.drv.session.state().object(**o).unwrap().card_def == def
            };
            *hand.iter().find(is).unwrap()
        };
        let source = match from {
            "their creature" => whose("t_bat", THEM),
            "their instant" => whose("t_kill", THEM),
            _ => whose("t_kill", ME),
        };
        magic_engine::keywords::has_protection_from(t.drv.session.state(), bear, source, false)
    };
    let all = "Target permanent you control gains protection from each of your opponents until end \
               of turn.";
    assert!(protected(all, "their creature"));
    assert!(protected(all, "their instant"));
    assert!(!protected(all, "my instant"));
    let creatures = "Target creature you control gains protection from creatures your opponents \
                     control until end of turn.";
    assert!(protected(creatures, "their creature"));
    assert!(!protected(creatures, "their instant"));
}

/// What there is to pick from, and who picks.
#[test]
fn protection_from_what_somebody_picks() {
    let asked = |text: &str, whose| {
        let mut t = table_with(free("t_it", "Test It", "Sorcery", text));
        if whose == THEM {
            t.main(2);
            t.play(THEM, "t_bear", vec![]);
            t.main(3);
        } else {
            t.play(ME, "t_bear", vec![]);
        }
        let bear = t.on_table(whose, "t_bear").unwrap();
        t.play(ME, "t_it", vec![object(bear)]);
        let DecisionState::Prompt {
            request: magic_engine::ChoiceRequest::ChooseMode { option_count, .. },
        } = t.drv.decision()
        else {
            panic!("{text}: nothing to choose, but {:?}", t.drv.decision());
        };
        (option_count, t.drv.session.current_actor().unwrap())
    };
    let of =
        |what: &str| format!("Target creature gains protection from {what} until end of turn.");
    assert_eq!(asked(&of("the color of your choice"), THEM), (5, ME));
    assert_eq!(
        asked(&of("the color of its controller's choice"), THEM),
        (5, THEM)
    );
    let more = of("colorless or from the color of your choice");
    assert_eq!(asked(&more, ME), (6, ME));
    let more = of("artifacts or from the color of your choice");
    assert_eq!(asked(&more, ME), (6, ME));
    assert_eq!(asked(&of("the card type of your choice"), ME), (9, ME));
}

/// "Creatures attacking you", and not whoever else is being attacked.
#[test]
fn only_those_that_attack_that_player() {
    let watch = creature(
        "t_watch",
        "Test Watch",
        "9",
        "All creatures attacking you get -1/-0.",
    );
    let shout = creature(
        "t_shout",
        "Test Shout",
        "9",
        "Whenever this creature attacks, each other creature that's attacking one of your opponents \
         gets +2/+0 until end of turn.",
    );
    let mut t = Table::new(
        &[watch, shout, bear()],
        &[&["t_bear", "t_bear", "t_shout"], &["t_watch"], &["t_bear"]],
    );
    t.main(1);
    for id in ["t_bear", "t_bear", "t_shout"] {
        t.play(ME, id, vec![]);
    }
    t.main(2);
    t.play(THEM, "t_watch", vec![]);
    t.main(4);
    let bears = t.all(ME, "t_bear");
    let shout = t.on_table(ME, "t_shout").unwrap();
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    for (attacker, id) in [(bears[0], THEM), (bears[1], THIRD), (shout, THIRD)] {
        let target = magic_engine::AttackTarget::Player { id };
        t.drv
            .step(ME, Action::AssignAttacker { attacker, target })
            .unwrap();
    }
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    assert_eq!(t.size(bears[0]).0, 1, "attacks who has the watch");
    assert_eq!(t.size(bears[1]).0, 2, "attacks the third player");
    t.settle();
    assert_eq!(t.size(bears[0]).0, 3);
    assert_eq!(t.size(bears[1]).0, 4);
}

/// "The chosen color" and "the chosen player" aren't qualities with that name.
#[test]
fn protection_from_what_was_chosen() {
    let from_theirs = |t: &Table, mine| {
        let state = t.drv.session.state();
        let theirs = state.player(THEM).unwrap().hand[0];
        magic_engine::keywords::has_protection_from(state, mine, theirs, false)
    };
    let green = |id: &str| RawCardInput {
        colors: vec!["G".into()],
        ..creature(id, "Test Green", "2", "")
    };
    let table = |it: RawCardInput| {
        let cards = [it, bear(), green("t_green")];
        let mut t = Table::new(&cards, &[&["t_it", "t_bear"], &["t_green"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t
    };

    // "As this creature enters, choose a player."
    let nemesis = "As this creature enters, choose a player.\nThis creature has protection from the \
                   chosen player.";
    for (index, protected) in [(0, false), (1, true)] {
        let mut t = table(creature("t_it", "Test Nemesis", "3", nemesis));
        t.cast(ME, "t_it", vec![]);
        t.settle();
        t.say(ChoiceAnswer::PickMode { index });
        t.settle();
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!(from_theirs(&t, it), protected, "player {index}");
    }

    let voice = "As this creature enters, choose a color.\nThis creature has protection from the \
                 chosen color.";
    let blessing = "Choose a color. Creatures you control gain protection from the chosen color \
                    until end of turn.";
    // White, blue, black, red, green.
    for (index, protected) in [(3, false), (4, true)] {
        let mut t = table(creature("t_it", "Test Voice", "2", voice));
        t.cast(ME, "t_it", vec![]);
        t.settle();
        t.say(ChoiceAnswer::PickMode { index });
        t.settle();
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!(
            from_theirs(&t, it),
            protected,
            "color {index}, as it enters"
        );

        let mut t = table(free("t_it", "Test Blessing", "Instant", blessing));
        t.cast(ME, "t_it", vec![]);
        t.settle();
        t.say(ChoiceAnswer::PickMode { index });
        t.settle();
        let bear = t.on_table(ME, "t_bear").unwrap();
        assert_eq!(
            from_theirs(&t, bear),
            protected,
            "color {index}, of a spell"
        );
        t.main(2);
        assert!(!from_theirs(&t, bear), "only this turn");
    }
}
