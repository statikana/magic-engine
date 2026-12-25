//! Cards compiled from their wording and then played: what a player would notice, not how it's done.
//! The compiler and the engine each had tests that passed while every Aura fell off the table.

#[path = "../../mtg-engine/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use common::{SessionDriver, guaranteed_decks};
use mtg_compiler::{RawCardInput, compile_bundle};
use mtg_engine::{
    Action, AttackTarget, ChoiceAnswer, ChoiceRequest, DecisionState, GameConfig, ObjectFlags,
    ObjectId, PlayerId, TargetRef,
};
use mtg_ir::{CardDatabase, CardDefId, CardTypeMask, GamePhase, Zone};

const ME: PlayerId = PlayerId(0);
const THEM: PlayerId = PlayerId(1);
const THIRD: PlayerId = PlayerId(2);

fn card(id: &str, name: &str, cost: &str, type_line: &str, text: &str) -> RawCardInput {
    RawCardInput {
        oracle_id: id.into(),
        name: name.into(),
        mana_cost: cost.into(),
        type_line: type_line.into(),
        oracle_text: text.into(),
        // As Scryfall has them: a hand-written card is only used for exactly the card it was made for.
        layout: Some("normal".into()),
        colors: if cost.contains('B') {
            vec!["B".into()]
        } else {
            vec![]
        },
        ..Default::default()
    }
}

fn creature(id: &str, name: &str, size: &str, text: &str) -> RawCardInput {
    let mut c = card(id, name, "{0}", "Creature — Bear", text);
    c.power = Some(size.into());
    c.toughness = Some(size.into());
    c
}

fn bear() -> RawCardInput {
    creature("t_bear", "Test Bear", "2", "")
}

/// Free, and enough black mana for anything here.
fn mana() -> RawCardInput {
    card(
        "t_mana",
        "Test Mana",
        "{0}",
        "Artifact",
        "{T}: Add {B}{B}{B}{B}{B}.",
    )
}

fn kill() -> RawCardInput {
    card(
        "t_kill",
        "Test Kill",
        "{0}",
        "Instant",
        "Destroy target creature.",
    )
}

fn shatter() -> RawCardInput {
    card(
        "t_shatter",
        "Test Shatter",
        "{0}",
        "Instant",
        "Destroy target enchantment.",
    )
}

struct Table {
    drv: SessionDriver,
    db: Arc<CardDatabase>,
}

impl Table {
    /// Each player starts with these cards in hand.
    fn new(cards: &[RawCardInput], hands: &[&[&str]]) -> Self {
        let db = CardDatabase::from_bundle(compile_bundle(cards, vec![]).unwrap()).unwrap();
        for c in cards {
            let id = db.id_by_oracle(&c.oracle_id).unwrap();
            assert!(db.get(id).unwrap().fully_supported, "{} compiles", c.name);
        }
        let ids: Vec<Vec<CardDefId>> = hands
            .iter()
            .map(|h| h.iter().map(|o| db.id_by_oracle(o).unwrap()).collect())
            .collect();
        let refs: Vec<&[CardDefId]> = ids.iter().map(Vec::as_slice).collect();
        let base = GameConfig {
            player_count: hands.len() as u8,
            ..GameConfig::standard_1v1()
        };
        let (cfg, decks) = guaranteed_decks(&refs, &vec![vec![]; hands.len()], 6, base);
        let db = Arc::new(db);
        let mut drv = SessionDriver::new(Arc::clone(&db), cfg, decks, 7).unwrap();
        drv.keep_all_hands();
        Self { drv, db }
    }

    fn def(&self, id: &str) -> CardDefId {
        self.db.id_by_oracle(id).unwrap()
    }

    fn main(&mut self, turn: u32) {
        self.drv.advance_to(turn, GamePhase::Main1, 64);
    }

    fn cast(&mut self, who: PlayerId, id: &str, targets: Vec<TargetRef>) {
        let def = self.def(id);
        self.drv
            .cast_from_hand(who, def, targets)
            .unwrap_or_else(|e| panic!("casting {id}: {e:?}"));
    }

    /// Passes until the stack is empty or someone has to choose.
    fn settle(&mut self) {
        while matches!(self.drv.decision(), DecisionState::Priority)
            && !self.drv.session.state().stack().is_empty()
        {
            self.drv.pass_priority();
        }
    }

    fn play(&mut self, who: PlayerId, id: &str, targets: Vec<TargetRef>) {
        self.cast(who, id, targets);
        self.settle();
    }

    /// Taps the mana artifact.
    fn mana(&mut self, who: PlayerId) {
        self.play(who, "t_mana", vec![]);
        let object = self.on_table(who, "t_mana").unwrap();
        self.drv
            .step(
                who,
                Action::TapMana {
                    object,
                    ability_index: 0,
                    preferred_color: None,
                },
            )
            .unwrap();
    }

    fn on_table(&self, who: PlayerId, id: &str) -> Option<ObjectId> {
        self.drv.find_battlefield_object(who, self.def(id))
    }

    fn in_graveyard(&self, who: PlayerId, id: &str) -> Option<ObjectId> {
        self.drv.find_graveyard_object(who, self.def(id))
    }

    fn count(&self, who: PlayerId, id: &str) -> usize {
        let (state, def) = (self.drv.session.state(), self.def(id));
        let p = state.player(who).unwrap();
        p.battlefield
            .iter()
            .filter(|&&o| state.object(o).unwrap().card_def == def)
            .count()
    }

    fn size(&self, id: ObjectId) -> (i32, i32) {
        let e = self.drv.session.state().evaluate_board();
        let pt = e.get(id).unwrap().pt.unwrap();
        (pt.power, pt.toughness)
    }

    fn attached_to(&self, id: ObjectId) -> Option<ObjectId> {
        self.drv.session.state().object(id).unwrap().attached_to
    }

    /// Who has to choose one of how many.
    fn pick(&mut self) -> (PlayerId, usize) {
        let who = self.drv.session.current_actor().unwrap();
        let DecisionState::Prompt {
            request:
                ChoiceRequest::ChooseObjects {
                    prompt_id,
                    candidates,
                    ..
                },
        } = self.drv.decision()
        else {
            panic!("expected a choice, got {:?}", self.drv.decision());
        };
        let answer = ChoiceAnswer::PickObject { id: candidates[0] };
        self.drv
            .step(who, Action::Answer { prompt_id, answer })
            .unwrap();
        (who, candidates.len())
    }
}

fn object(id: ObjectId) -> TargetRef {
    TargetRef::Object { id }
}

fn strength() -> RawCardInput {
    card(
        "t_strength",
        "Test Strength",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature gets +2/+3.",
    )
}

#[test]
fn an_aura_goes_on_what_its_caster_chose() {
    let cards = [bear(), strength(), kill()];
    let mut t = Table::new(&cards, &[&["t_bear", "t_strength", "t_kill"], &["t_bear"]]);
    t.main(1);
    // Nothing to enchant, so it can't be cast.
    let strength = t.def("t_strength");
    assert!(t.drv.cast_from_hand(ME, strength, vec![]).is_err());
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_strength", vec![object(bear)]);
    let aura = t.on_table(ME, "t_strength").expect("the Aura stays");
    assert_eq!(t.attached_to(aura), Some(bear));
    assert_eq!(t.size(bear), (4, 5));

    // It goes when the creature does.
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(t.on_table(ME, "t_strength").is_none());
    assert!(t.in_graveyard(ME, "t_strength").is_some());
}

#[test]
fn an_aura_whose_creature_is_gone_never_enters() {
    let cards = [bear(), strength(), kill()];
    let mut t = Table::new(&cards, &[&["t_bear", "t_strength", "t_kill"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.cast(ME, "t_strength", vec![object(bear)]);
    t.play(ME, "t_kill", vec![object(bear)]);
    assert!(t.on_table(ME, "t_strength").is_none());
    assert!(t.in_graveyard(ME, "t_strength").is_some());
}

#[test]
fn an_aura_says_what_it_can_enchant() {
    let mine = card(
        "t_mine",
        "Test Mine",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature you control\nEnchanted creature gets +1/+1.",
    );
    let cards = [bear(), mine];
    let mut t = Table::new(&cards, &[&["t_bear", "t_mine"], &["t_bear", "t_mine"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.main(2);
    let mine = t.def("t_mine");
    assert!(
        t.drv
            .cast_from_hand(THEM, mine, vec![object(bear)])
            .is_err()
    );
}

#[test]
fn a_land_that_becomes_an_island_is_still_a_land() {
    let seas = card(
        "t_seas",
        "Test Seas",
        "{0}",
        "Enchantment — Aura",
        "Enchant land\nEnchanted land is an Island.",
    );
    let land = card("t_land", "Test Land", "", "Land", "{T}: Add {G}.");
    let mut t = Table::new(&[land, seas], &[&["t_land", "t_seas"], &["t_land"]]);
    t.main(1);
    let object_id = t.drv.find_hand_object(ME, t.def("t_land")).unwrap();
    t.drv
        .step(
            ME,
            Action::PlayLand {
                object: object_id,
                from_zone: Zone::Hand,
                face_index: 0,
            },
        )
        .unwrap();
    let land = t.on_table(ME, "t_land").unwrap();
    t.play(ME, "t_seas", vec![object(land)]);
    assert!(t.on_table(ME, "t_seas").is_some());
    let board = t.drv.session.state().evaluate_board();
    let land = board.get(land).unwrap();
    assert!(land.types.contains(CardTypeMask::LAND));
    assert!(land.subtypes.contains(&t.db.subtype_id("Island").unwrap()));
}

#[test]
fn a_curse_goes_on_a_player() {
    let curse = card(
        "t_curse",
        "Test Curse",
        "{0}",
        "Enchantment — Aura Curse",
        "Enchant player\nAt the beginning of enchanted player's upkeep, this Aura deals 1 damage to that player.",
    );
    let mut t = Table::new(&[bear(), curse], &[&["t_bear", "t_curse"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_curse", vec![TargetRef::Player { id: THEM }]);
    assert!(t.on_table(ME, "t_curse").is_some(), "the Curse stays");
    let life = |t: &Table, p| t.drv.session.state().player(p).unwrap().life;
    let before = (life(&t, ME), life(&t, THEM));
    t.main(3);
    assert_eq!((life(&t, ME), life(&t, THEM)), (before.0, before.1 - 1));
}

fn grave_pact() -> RawCardInput {
    card(
        "6f4ac4a4-53ec-4bc9-8f5c-d4b801d867b2",
        "Grave Pact",
        "{1}{B}{B}{B}",
        "Enchantment",
        "Whenever a creature you control dies, each other player sacrifices a creature of their choice.",
    )
}

#[test]
fn grave_pact_takes_a_creature_from_everyone_else() {
    let pact = "6f4ac4a4-53ec-4bc9-8f5c-d4b801d867b2";
    let cards = [bear(), grave_pact(), kill(), mana()];
    let two: &[&str] = &["t_bear", "t_bear"];
    let mut t = Table::new(&cards, &[&["t_bear", "t_kill", "t_mana", pact], two, two]);
    for (turn, who) in [(2, THEM), (3, THIRD)] {
        t.main(turn);
        t.play(who, "t_bear", vec![]);
        t.play(who, "t_bear", vec![]);
    }
    t.main(4);
    t.play(ME, "t_bear", vec![]);
    t.mana(ME);
    t.play(ME, pact, vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    assert_eq!(t.pick(), (THEM, 2));
    assert_eq!(t.pick(), (THIRD, 2));
    t.settle();
    assert_eq!((t.count(THEM, "t_bear"), t.count(THIRD, "t_bear")), (1, 1));
}

const ANIMATE_DEAD: &str = "c0d8fef4-65f4-4769-982d-b397d2b7e977";
const DANCE: &str = "15d5b198-edbe-40f3-87e2-d72f7f0c58ab";
const NECROMANCY: &str = "699b192c-f3f2-4ac5-9ca9-e35bcf08ad8a";

fn reanimator(id: &str) -> RawCardInput {
    match id {
        ANIMATE_DEAD => card(
            id,
            "Animate Dead",
            "{1}{B}",
            "Enchantment — Aura",
            "Enchant creature card in a graveyard\nWhen this Aura enters, if it's on the battlefield, it loses \"enchant creature card in a graveyard\" and gains \"enchant creature put onto the battlefield with this Aura.\" Return enchanted creature card to the battlefield under your control and attach this Aura to it. When this Aura leaves the battlefield, that creature's controller sacrifices it.\nEnchanted creature gets -1/-0.",
        ),
        DANCE => card(
            id,
            "Dance of the Dead",
            "{1}{B}",
            "Enchantment — Aura",
            "Enchant creature card in a graveyard\nWhen this Aura enters, if it's on the battlefield, it loses \"enchant creature card in a graveyard\" and gains \"enchant creature put onto the battlefield with this Aura.\" Put enchanted creature card onto the battlefield tapped under your control and attach this Aura to it. When this Aura leaves the battlefield, that creature's controller sacrifices it.\nEnchanted creature gets +1/+1 and doesn't untap during its controller's untap step.\nAt the beginning of the upkeep of enchanted creature's controller, that player may pay {1}{B}. If the player does, untap that creature.",
        ),
        _ => card(
            id,
            "Necromancy",
            "{2}{B}",
            "Enchantment",
            "You may cast this spell as though it had flash. If you cast it any time a sorcery couldn't have been cast, the controller of the permanent it becomes sacrifices it at the beginning of the next cleanup step.\nWhen this enchantment enters, if it's on the battlefield, it becomes an Aura with \"enchant creature put onto the battlefield with Necromancy.\" Put target creature card from a graveyard onto the battlefield under your control and attach this enchantment to it. When this enchantment leaves the battlefield, that creature's controller sacrifices it.",
        ),
    }
}

/// My turn 3: a big creature of theirs is in their graveyard, and I have mana.
fn reanimating(id: &str) -> (Table, ObjectId) {
    let big = creature("t_big", "Test Big", "6", "");
    let cards = [bear(), big, kill(), mana(), shatter(), reanimator(id)];
    let mut t = Table::new(
        &cards,
        &[
            &["t_bear", "t_kill", "t_mana", "t_shatter", id],
            &["t_big", "t_bear", "t_kill"],
        ],
    );
    t.main(2);
    t.play(THEM, "t_big", vec![]);
    let big = t.on_table(THEM, "t_big").unwrap();
    t.play(THEM, "t_kill", vec![object(big)]);
    t.main(3);
    t.mana(ME);
    let dead = t.in_graveyard(THEM, "t_big").unwrap();
    (t, dead)
}

fn returns_and_goes_with_it(id: &str, size: (i32, i32)) {
    let (mut t, dead) = reanimating(id);
    if id == NECROMANCY {
        // It isn't an Aura yet when it's cast. What it returns is chosen when it enters.
        t.cast(ME, id, vec![]);
        while matches!(t.drv.decision(), DecisionState::Priority) && t.on_table(ME, id).is_none() {
            t.drv.pass_priority();
        }
        if let DecisionState::CastingSequence = t.drv.decision() {
            t.drv
                .step(
                    ME,
                    Action::SelectTarget {
                        target: object(dead),
                    },
                )
                .unwrap();
            if let DecisionState::CastingSequence = t.drv.decision() {
                t.drv.step(ME, Action::DoneTargets).unwrap();
            }
        }
        t.settle();
    } else {
        t.play(ME, id, vec![object(dead)]);
    }
    let big = t.on_table(ME, "t_big").expect("I have the creature");
    let aura = t.on_table(ME, id).expect("the Aura stays");
    assert_eq!(t.attached_to(aura), Some(big));
    assert_eq!(t.size(big), size);
    assert_eq!(
        t.drv
            .session
            .state()
            .object(big)
            .unwrap()
            .flags
            .contains(ObjectFlags::TAPPED),
        id == DANCE
    );

    t.play(ME, "t_shatter", vec![object(aura)]);
    assert!(t.in_graveyard(ME, id).is_some());
    assert!(t.on_table(ME, "t_big").is_none(), "it goes with the Aura");
    assert!(t.in_graveyard(THEM, "t_big").is_some());
}

#[test]
fn animate_dead_returns_a_creature_and_takes_it_along() {
    returns_and_goes_with_it(ANIMATE_DEAD, (5, 6));
}

#[test]
fn dance_of_the_dead_returns_it_tapped() {
    returns_and_goes_with_it(DANCE, (7, 7));
}

#[test]
fn necromancy_returns_a_creature_and_takes_it_along() {
    returns_and_goes_with_it(NECROMANCY, (6, 6));
}

#[test]
fn animate_dead_goes_when_its_creature_does() {
    let (mut t, dead) = reanimating(ANIMATE_DEAD);
    t.play(ME, ANIMATE_DEAD, vec![object(dead)]);
    let big = t.on_table(ME, "t_big").unwrap();
    t.play(ME, "t_kill", vec![object(big)]);
    assert!(t.in_graveyard(ME, ANIMATE_DEAD).is_some());
    assert!(t.in_graveyard(THEM, "t_big").is_some());
}

#[test]
fn everything_able_to_has_to_block_a_lured_creature() {
    let lure = card(
        "t_lure",
        "Test Lure",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nAll creatures able to block enchanted creature do so.",
    );
    let mut t = Table::new(
        &[bear(), lure],
        &[&["t_bear", "t_lure"], &["t_bear", "t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let attacker = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_lure", vec![object(attacker)]);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    let target = AttackTarget::Player { id: THEM };
    t.drv
        .step(ME, Action::AssignAttacker { attacker, target })
        .unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
    let (demands, needed) = mtg_engine::block_demands(t.drv.session.state(), THEM);
    assert_eq!((demands.len(), needed), (2, 2));
    for blocker in demands.iter().map(|d| d[0].0) {
        let legal = t.drv.session.legal_actions(THEM);
        assert!(!legal.contains(&Action::ConfirmBlockers));
        t.drv
            .step(THEM, Action::AssignBlocker { blocker, attacker })
            .unwrap();
    }
    t.drv.step(THEM, Action::ConfirmBlockers).unwrap();
}
