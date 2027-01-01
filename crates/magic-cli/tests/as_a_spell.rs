//! What can be cast and what it costs goes by the spell it will be, not by the card: face down, bestowed,
//! bargained, its other half, from somewhere else.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, ChoiceAnswer, GameState, ObjectId, StackEntryKind, TargetRef};
use magic_ir::{CardTypeMask, GamePhase, Zone};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", type_line, text)
}

fn costs(c: RawCardInput, cost: &str) -> RawCardInput {
    RawCardInput {
        mana_cost: cost.into(),
        ..c
    }
}

/// A free sorcery with exactly this mana.
fn gives(mana: &str) -> RawCardInput {
    free("t_gives", "Sorcery", &format!("Add {mana}."))
}

fn rule(text: &str) -> RawCardInput {
    free("t_rule", "Enchantment", text)
}

/// Too expensive to cast face up.
fn hidden(type_line: &str, text: &str) -> RawCardInput {
    let mut it = costs(creature("t_it", "Test It", "5", text), "{9}{B}");
    it.type_line = type_line.into();
    if !type_line.contains("Creature") {
        it.power = None;
        it.toughness = None;
        it.mana_cost = String::new();
    }
    it
}

fn casts(t: &Table, who: magic_engine::PlayerId, of: ObjectId) -> Vec<Action> {
    let mut all = t.offered(who, of);
    all.retain(|a| matches!(a, Action::BeginCast { .. }));
    all
}

/// Whether it can be cast with this rule on the table and this much mana. Casts it, if so.
fn castable(it: RawCardInput, says: &str, mana: &str) -> Option<Table> {
    let cards = [it, rule(says), gives(mana)];
    let mut t = Table::new(&cards, &[&["t_it", "t_rule", "t_gives"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_rule", vec![]);
    t.play(ME, "t_gives", vec![]);
    let it = t.in_hand(ME, "t_it");
    let way = casts(&t, ME, it).pop()?;
    t.drv.step(ME, way).unwrap();
    t.finish();
    Some(t)
}

const NOTHING: &str = "Creatures you control have trample.";

/// CR 702.37c: any card with morph, also one that isn't a creature or can't be cast at all.
#[test]
fn a_land_with_morph() {
    let land = || hidden("Land", "{T}: Add {C}.\nMorph {2}");
    assert!(castable(land(), NOTHING, "{C}{C}").is_none());
    let t = castable(land(), NOTHING, "{C}{C}{C}").unwrap();
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (2, 2));
    let board = t.drv.session.state().evaluate_board();
    assert_eq!(board.get(it).unwrap().types, CardTypeMask::CREATURE);
}

/// CR 708.4: what counts is a colorless creature spell without a name.
#[test]
fn face_down_it_is_what_rules_see() {
    let it = || hidden("Creature — Bear", "Morph {2}");
    let land = || hidden("Land", "{T}: Add {C}.\nMorph {2}");
    let less = "Face-down creature spells you cast cost {1} less to cast.";
    let creatures = "Creature spells you cast cost {1} less to cast.";
    let black = "Black spells you cast cost {1} less to cast.";
    assert!(castable(it(), less, "{C}{C}").is_some());
    assert!(castable(land(), creatures, "{C}{C}").is_some());
    assert!(castable(it(), black, "{C}{C}").is_none());
}

/// Its own words don't count either (CR 708.2).
#[test]
fn face_down_it_says_nothing() {
    let price = "As an additional cost to cast this spell, sacrifice a creature.\nMorph {2}";
    assert!(castable(hidden("Creature — Bear", price), NOTHING, "{C}{C}{C}").is_some());
    let cheap = "This spell costs {3} less to cast.\nMorph {2}";
    assert!(castable(hidden("Creature — Bear", cheap), NOTHING, "{C}{C}").is_none());
}

/// "Spend this mana only to cast creature spells", for one that's a land face up.
#[test]
fn mana_for_creature_spells() {
    let only = |what: &str| format!("{{C}}{{C}}{{C}}. Spend this mana only to cast {what} spells");
    let land = || hidden("Land", "{T}: Add {C}.\nMorph {2}");
    assert!(castable(land(), NOTHING, &only("creature")).is_some());
    assert!(castable(land(), NOTHING, &only("instant")).is_none());
}

/// CR 601.3b: "you may cast colorless spells as though they had flash".
#[test]
fn flash_for_colorless_spells() {
    let it = hidden("Creature — Bear", "Morph {2}");
    let says = "You may cast colorless spells as though they had flash.";
    let cards = [it, rule(says), gives("{C}{C}{C}").with_type("Instant")];
    let mut t = Table::new(&cards, &[&["t_it", "t_rule", "t_gives"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_rule", vec![]);
    t.drv.advance_to(1, GamePhase::EndStep, 64);
    t.play(ME, "t_gives", vec![]);
    let it = t.in_hand(ME, "t_it");
    assert_eq!(casts(&t, ME, it).len(), 1);
}

trait WithType {
    fn with_type(self, line: &str) -> Self;
}

impl WithType for RawCardInput {
    fn with_type(self, line: &str) -> Self {
        Self {
            type_line: line.into(),
            ..self
        }
    }
}

/// "You may cast creature spells from the top of your library" goes for a land with morph.
#[test]
fn face_down_from_the_library() {
    let land = hidden("Land", "{T}: Add {C}.\nMorph {2}");
    let up = free(
        "t_up",
        "Sorcery",
        "Put a card from your hand on top of your library.",
    );
    let says = "You may cast creature spells from the top of your library.";
    for (says, can) in [(says, true), (&*says.replace("creature", "instant"), false)] {
        let cards = [land.clone(), rule(says), gives("{C}{C}{C}"), up.clone()];
        let hand = ["t_rule", "t_gives", "t_up", "t_it"];
        let mut t = Table::new(&cards, &[&hand, &["t_it"]]);
        t.main(1);
        t.play(ME, "t_rule", vec![]);
        t.play(ME, "t_gives", vec![]);
        t.play(ME, "t_up", vec![]);
        t.finish();
        let top = *t
            .drv
            .session
            .state()
            .player(ME)
            .unwrap()
            .library
            .last()
            .unwrap();
        assert_eq!(!casts(&t, ME, top).is_empty(), can, "{says}");
    }
}

fn on_stack(state: &GameState) -> TargetRef {
    match state.stack_entries().last().unwrap().kind {
        StackEntryKind::Spell { object: spell } => object(spell),
        _ => panic!("no spell"),
    }
}

/// Face down it has no "can't be countered".
#[test]
fn face_down_it_can_be_countered() {
    let text = "This spell can't be countered.\nMorph {2}";
    let no = free("t_no", "Instant", "Counter target spell.");
    for (mana, gone) in [
        ("{C}{C}{C}", true),
        ("{C}{C}{C}{C}{C}{C}{C}{C}{C}{B}", false),
    ] {
        let cards = [hidden("Creature — Bear", text), gives(mana), no.clone()];
        let mut t = Table::new(&cards, &[&["t_it", "t_gives", "t_no"], &["t_it"]]);
        t.main(1);
        t.play(ME, "t_gives", vec![]);
        let it = t.in_hand(ME, "t_it");
        // Face up is the first way, and with three mana there's only the other one.
        let way = casts(&t, ME, it).swap_remove(0);
        t.drv.step(ME, way).unwrap();
        while t.drv.session.state().casting().is_some() {
            let legal = t.drv.session.legal_actions(ME);
            let on = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
            let next = legal.iter().find(on).unwrap().clone();
            t.drv.step(ME, next).unwrap();
        }
        let at = on_stack(t.drv.session.state());
        t.play(ME, "t_no", vec![at]);
        t.finish();
        assert_eq!(t.in_graveyard(ME, "t_it").is_some(), gone);
    }
}

/// CR 702.103b and d: bestowed it's an Aura spell and no creature spell.
#[test]
fn bestowed_it_is_an_aura_spell() {
    let it = || {
        let it = creature(
            "t_it",
            "Test It",
            "5",
            "Bestow {2}\nEnchanted creature gets +3/+3.",
        );
        costs(it, "{9}").with_type("Enchantment Creature — Bear")
    };
    let aura = free("t_aura", "Enchantment — Aura", "Enchant creature");
    let less = "Aura spells you cast cost {1} less to cast.";
    let creatures = "Creature spells you cast cost {1} less to cast.";
    for (says, can) in [(less, true), (creatures, false)] {
        let cards = [it(), rule(says), gives("{C}"), aura.clone(), bear()];
        let hand = ["t_it", "t_rule", "t_gives", "t_bear"];
        let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
        t.main(1);
        for what in ["t_rule", "t_gives", "t_bear"] {
            t.play(ME, what, vec![]);
        }
        let it = t.in_hand(ME, "t_it");
        let ways = casts(&t, ME, it);
        assert_eq!(!ways.is_empty(), can, "{says}");
        if let Some(way) = ways.first() {
            t.drv.step(ME, way.clone()).unwrap();
            t.finish();
            assert_eq!(t.size(t.on_table(ME, "t_bear").unwrap()), (5, 5));
        }
    }
}

/// CR 601.2b, 702.166b: it's bargained once you say so, before you pay.
#[test]
fn cheaper_if_bargained() {
    let text = "Bargain\nThis spell costs {2} less to cast if it's bargained.";
    let it = costs(creature("t_it", "Test It", "5", text), "{5}");
    let stone = free("t_stone", "Artifact", "");
    let cards = [it, stone, gives("{C}{C}{C}")];
    let mut t = Table::new(&cards, &[&["t_it", "t_stone", "t_gives"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_gives", vec![]);
    let it = t.in_hand(ME, "t_it");
    assert!(casts(&t, ME, it).is_empty());
    t.play(ME, "t_stone", vec![]);
    let way = casts(&t, ME, it).pop().expect("three is enough now");
    // Taken back, it isn't bargained any more.
    t.drv.step(ME, way).unwrap();
    t.drv.step(ME, Action::CancelCast).unwrap();
    let it = t.in_hand(ME, "t_it");
    let mut ways = casts(&t, ME, it);
    assert_eq!(ways.len(), 1);
    t.drv.step(ME, ways.remove(0)).unwrap();
    t.finish();
    assert_eq!((t.count(ME, "t_it"), t.count(ME, "t_stone")), (1, 0));
}

/// "Kicked spells you cast cost {1} less to cast."
#[test]
fn cheaper_if_kicked() {
    let text = "Kicker {2}\nIf this spell was kicked, you gain 4 life.";
    let it = || costs(free("t_it", "Sorcery", text), "{1}");
    let says = "Kicked spells you cast cost {1} less to cast.";
    let t = castable(it(), says, "{C}{C}").unwrap();
    assert_eq!(t.life(ME), 24);
    let t = castable(it(), NOTHING, "{C}{C}").unwrap();
    assert_eq!(t.life(ME), 20);
}

/// CR 702.33d: what a kicked spell aims at besides is chosen with its other targets, before it's paid for.
#[test]
fn kicked_it_has_more_targets() {
    let text = "Kicker {2}\nYou gain 1 life. If this spell was kicked, target player loses 4 life.";
    let it = || costs(free("t_it", "Sorcery", text), "{1}");
    let t = castable(it(), NOTHING, "{C}{C}{C}").unwrap();
    assert_eq!(t.life(ME) + t.life(THEM), 37);
    let t = castable(it(), NOTHING, "{C}{C}").unwrap();
    assert_eq!(t.life(ME) + t.life(THEM), 41);
}

fn adventurer() -> RawCardInput {
    let face = |name: &str, cost: &str, line: &str, text: &str| RawFaceInput {
        name: name.into(),
        mana_cost: cost.into(),
        type_line: line.into(),
        oracle_text: text.into(),
        power: line.contains("Creature").then(|| "2".into()),
        toughness: line.contains("Creature").then(|| "2".into()),
        ..Default::default()
    };
    RawCardInput {
        oracle_id: "t_it".into(),
        name: "Test Bear // Test Trip".into(),
        layout: Some("adventure".into()),
        mana_cost: "{2}".into(),
        type_line: "Creature — Bear".into(),
        faces: vec![
            face("Test Bear", "{2}", "Creature — Bear", ""),
            face(
                "Test Trip",
                "{2}",
                "Sorcery — Adventure",
                "You gain 4 life.",
            ),
        ],
        ..Default::default()
    }
}

/// CR 715.3a, 712.8c: only the half that's cast counts.
#[test]
fn the_half_that_is_cast_counts() {
    let less = |what: &str| format!("{what} spells you cast cost {{1}} less to cast.");
    let t = castable(adventurer(), &less("Sorcery"), "{C}").unwrap();
    assert_eq!((t.life(ME), t.count(ME, "t_it")), (24, 0));
    let t = castable(adventurer(), &less("Creature"), "{C}").unwrap();
    assert_eq!((t.life(ME), t.count(ME, "t_it")), (20, 1));
    let only = "{C}{C}. Spend this mana only to cast sorcery spells";
    let t = castable(adventurer(), NOTHING, only).unwrap();
    assert_eq!((t.life(ME), t.count(ME, "t_it")), (24, 0));
}

/// "Spells you cast from anywhere other than your hand cost {2} less to cast."
#[test]
fn cheaper_from_elsewhere() {
    let says = "Spells you cast from anywhere other than your hand cost {2} less to cast.";
    let it = free("t_it", "Sorcery", "You gain 4 life.\nFlashback {2}");
    let mut t = Table::new(&[it, rule(says)], &[&["t_it", "t_rule"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    assert!(casts(&t, ME, it).is_empty());
    t.play(ME, "t_rule", vec![]);
    let way = casts(&t, ME, it).pop().expect("it's free now");
    t.drv.step(ME, way).unwrap();
    t.finish();
    assert_eq!(t.life(ME), 28);
    let exile = &t.drv.session.state().player(ME).unwrap().exile;
    assert_eq!(exile.len(), 1);
    assert_eq!(
        t.drv.session.state().object(exile[0]).unwrap().zone,
        Zone::Exile
    );
}

/// Only its flashback is cheaper, and not the spell from your hand.
#[test]
fn flashback_for_less() {
    let text = "You gain 4 life.\nFlashback {2}. This spell costs {X} less to cast this way, where X is the greatest power among creatures you control.";
    let it = free("t_it", "Sorcery", text);
    let dear = costs(free("t_dear", "Sorcery", text), "{2}");
    let cards = [it, dear, table::creature("t_2", "Two", "2", "")];
    let mut t = Table::new(&cards, &[&["t_it", "t_dear", "t_2"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    assert!(casts(&t, ME, it).is_empty());
    t.play(ME, "t_2", vec![]);
    assert!(casts(&t, ME, t.in_hand(ME, "t_dear")).is_empty());
    let way = casts(&t, ME, it).pop().expect("it's free now");
    t.drv.step(ME, way).unwrap();
    t.finish();
    assert_eq!(t.life(ME), 28);
}

/// "Players can't cast noncreature spells from graveyards or exile."
#[test]
fn not_from_there() {
    let says = "Players can't cast noncreature spells from graveyards or exile.";
    let it = free("t_it", "Sorcery", "You gain 4 life.\nFlashback {0}");
    let mut t = Table::new(&[it, rule(says)], &[&["t_it", "t_rule"], &["t_it"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.in_graveyard(ME, "t_it").unwrap();
    assert_eq!(casts(&t, ME, it).len(), 1);
    t.play(ME, "t_rule", vec![]);
    assert!(casts(&t, ME, it).is_empty());
}

/// CR 601.2b, 601.2f: what makes it cheaper is taken from what X makes it cost.
#[test]
fn cheaper_with_x() {
    for (less, most) in [(1, 3), (4, 6)] {
        let text = format!("Sorcery spells you cast cost {{{less}}} less to cast.");
        let it = costs(
            free("t_it", "Sorcery", "You gain X life. X can't be 0."),
            "{X}{C}",
        );
        let hands: [&[&str]; 2] = [&["t_less", "t_mana", "t_it"], &["t_it"]];
        let cards = [
            free("t_less", "Artifact", &text),
            free("t_mana", "Artifact", "{T}: Add {C}{C}{C}."),
            it,
        ];
        let mut t = Table::new(&cards, &hands);
        t.main(1);
        t.play(ME, "t_less", vec![]);
        t.play(ME, "t_mana", vec![]);
        let it = t.in_hand(ME, "t_it");
        let way = t.offered(ME, it).remove(0);
        t.drv.step(ME, way).unwrap();
        let number = |a| match a {
            Action::Answer {
                answer: ChoiceAnswer::PickNumber { value },
                ..
            } => Some(value),
            _ => None,
        };
        let legal = t.drv.session.legal_actions(ME).into_iter();
        let all: Vec<i32> = legal.filter_map(number).collect();
        assert_eq!(all, (1..=most).collect::<Vec<_>>());
        t.say(ChoiceAnswer::PickNumber { value: most });
        t.finish();
        assert_eq!(t.life(ME), 20 + most);
    }
}
