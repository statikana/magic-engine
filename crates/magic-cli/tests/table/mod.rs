//! A table for tests that compile cards from their wording and play them.
#![allow(dead_code)]

#[path = "../../../magic-engine/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use common::{SessionDriver, guaranteed_decks};
use magic_compiler::{RawCardInput, compile_bundle};
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, ChoiceRequest, DecisionState, GameConfig, ObjectFlags,
    ObjectId, PlayerId, TargetRef,
};
use magic_ir::{CardDatabase, CardDefId, GamePhase};

pub const ME: PlayerId = PlayerId(0);
pub const THEM: PlayerId = PlayerId(1);
pub const THIRD: PlayerId = PlayerId(2);

pub fn card(id: &str, name: &str, cost: &str, type_line: &str, text: &str) -> RawCardInput {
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

pub fn creature(id: &str, name: &str, size: &str, text: &str) -> RawCardInput {
    let mut c = card(id, name, "{0}", "Creature — Bear", text);
    c.power = Some(size.into());
    c.toughness = Some(size.into());
    c
}

pub fn bear() -> RawCardInput {
    creature("t_bear", "Test Bear", "2", "")
}

/// Free, and enough black mana for anything here.
pub fn mana() -> RawCardInput {
    card(
        "t_mana",
        "Test Mana",
        "{0}",
        "Artifact",
        "{T}: Add {B}{B}{B}{B}{B}.",
    )
}

pub fn kill() -> RawCardInput {
    card(
        "t_kill",
        "Test Kill",
        "{0}",
        "Instant",
        "Destroy target creature.",
    )
}

pub fn shatter() -> RawCardInput {
    card(
        "t_shatter",
        "Test Shatter",
        "{0}",
        "Instant",
        "Destroy target enchantment.",
    )
}

/// Real cards that are played here though a part of them isn't done.
const NOT_ALL_OF_IT: &[&str] = &[
    // "If you cast it any time a sorcery couldn't have been cast"
    "Necromancy",
];

pub struct Table {
    pub drv: SessionDriver,
    pub db: Arc<CardDatabase>,
}

impl Table {
    /// Each player starts with these cards in hand.
    pub fn new(cards: &[RawCardInput], hands: &[&[&str]]) -> Self {
        Self::with_others(cards, &[], hands)
    }

    /// The others are only in the database, and needn't be automatic.
    pub fn with_others(cards: &[RawCardInput], others: &[RawCardInput], hands: &[&[&str]]) -> Self {
        let all = [cards, others].concat();
        let db = CardDatabase::from_bundle(compile_bundle(&all, vec![]).unwrap()).unwrap();
        for c in cards {
            let id = db.id_by_oracle(&c.oracle_id).unwrap();
            let whole = db.get(id).unwrap().fully_supported;
            assert!(
                whole || NOT_ALL_OF_IT.contains(&&*c.name),
                "{} compiles",
                c.name
            );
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

    pub fn def(&self, id: &str) -> CardDefId {
        self.db.id_by_oracle(id).unwrap()
    }

    pub fn main(&mut self, turn: u32) {
        self.drv.advance_to(turn, GamePhase::Main1, 64);
    }

    pub fn cast(&mut self, who: PlayerId, id: &str, targets: Vec<TargetRef>) {
        let def = self.def(id);
        self.drv
            .cast_from_hand(who, def, targets)
            .unwrap_or_else(|e| panic!("casting {id}: {e:?}"));
    }

    /// Passes until the stack is empty or someone has to choose.
    pub fn settle(&mut self) {
        while matches!(self.drv.decision(), DecisionState::Priority)
            && !self.drv.session.state().stack().is_empty()
        {
            self.drv.pass_priority();
        }
    }

    pub fn play(&mut self, who: PlayerId, id: &str, targets: Vec<TargetRef>) {
        self.cast(who, id, targets);
        self.settle();
    }

    /// Casts it, pays with the first thing offered each time, and lets it resolve.
    pub fn cast_and_pay(&mut self, who: PlayerId, id: &str, at: TargetRef) {
        self.begin_and_pay(who, id, at);
        self.settle();
    }

    /// The same, and it stays on the stack.
    pub fn begin_and_pay(&mut self, who: PlayerId, id: &str, at: TargetRef) {
        let object = self.in_hand(who, id);
        let begin = Action::BeginCast {
            object,
            option_id: 0,
            from_zone: magic_ir::Zone::Hand,
        };
        self.drv.step(who, begin).unwrap();
        for _ in 0..30 {
            if matches!(self.drv.decision(), DecisionState::Priority) {
                break;
            }
            let legal = self.drv.session.legal_actions(who);
            let aim = Action::SelectTarget { target: at };
            let a = if legal.contains(&aim) {
                aim
            } else {
                let skip = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
                legal.iter().find(skip).unwrap().clone()
            };
            self.drv.step(who, a).unwrap();
        }
    }

    /// Taps the mana artifact.
    pub fn mana(&mut self, who: PlayerId) {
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

    pub fn on_table(&self, who: PlayerId, id: &str) -> Option<ObjectId> {
        self.drv.find_battlefield_object(who, self.def(id))
    }

    pub fn in_graveyard(&self, who: PlayerId, id: &str) -> Option<ObjectId> {
        self.drv.find_graveyard_object(who, self.def(id))
    }

    pub fn in_hand(&self, who: PlayerId, id: &str) -> ObjectId {
        self.drv.find_hand_object(who, self.def(id)).unwrap()
    }

    pub fn all(&self, who: PlayerId, id: &str) -> Vec<ObjectId> {
        let (state, def) = (self.drv.session.state(), self.def(id));
        let mut out = state.player(who).unwrap().battlefield.clone();
        out.retain(|&o| state.object(o).unwrap().card_def == def);
        out
    }

    pub fn tokens(&self, who: PlayerId) -> usize {
        let state = self.drv.session.state();
        let p = state.player(who).unwrap();
        let token = |o: &&ObjectId| state.object(**o).unwrap().is_token();
        p.battlefield.iter().filter(token).count()
    }

    pub fn tapped(&self, id: ObjectId) -> bool {
        let flags = self.drv.session.state().object(id).unwrap().flags;
        flags.contains(ObjectFlags::TAPPED)
    }

    pub fn count(&self, who: PlayerId, id: &str) -> usize {
        self.all(who, id).len()
    }

    pub fn size(&self, id: ObjectId) -> (i32, i32) {
        let e = self.drv.session.state().evaluate_board();
        let pt = e.get(id).unwrap().pt.unwrap();
        (pt.power, pt.toughness)
    }

    /// These attack the other player.
    pub fn attack(&mut self, with: &[ObjectId]) {
        while !matches!(self.drv.decision(), DecisionState::DeclareAttackers) {
            self.drv.pass_priority();
        }
        for &attacker in with {
            let target = AttackTarget::Player { id: THEM };
            self.drv
                .step(ME, Action::AssignAttacker { attacker, target })
                .unwrap();
        }
        self.drv.step(ME, Action::ConfirmAttackers).unwrap();
    }

    /// Who blocks whom, for the other player.
    pub fn block(&mut self, blocks: &[(ObjectId, ObjectId)]) {
        while !matches!(self.drv.decision(), DecisionState::DeclareBlockers) {
            self.drv.pass_priority();
        }
        for &(blocker, attacker) in blocks {
            self.drv
                .step(THEM, Action::AssignBlocker { blocker, attacker })
                .unwrap();
        }
        self.drv.step(THEM, Action::ConfirmBlockers).unwrap();
    }

    pub fn hand(&self, who: PlayerId) -> usize {
        self.drv.session.state().player(who).unwrap().hand.len()
    }

    pub fn life(&self, who: PlayerId) -> i32 {
        self.drv.session.state().player(who).unwrap().life
    }

    /// What this player can do with it now.
    pub fn offered(&self, who: PlayerId, of: ObjectId) -> Vec<Action> {
        let mut all = self.drv.session.legal_actions(who);
        all.retain(|a| match a {
            Action::BeginCast { object, .. }
            | Action::PlayLand { object, .. }
            | Action::BeginActivate { object, .. }
            | Action::TapMana { object, .. } => *object == of,
            _ => false,
        });
        all
    }

    /// Uses its first ability, and answers with these targets.
    pub fn activate(&mut self, who: PlayerId, of: ObjectId, targets: &[TargetRef]) {
        let all = self.offered(who, of);
        let ability = |a: &&Action| matches!(a, Action::BeginActivate { .. });
        let a = all.iter().find(ability).expect("an ability").clone();
        self.drv.step(who, a).unwrap();
        for &target in targets {
            self.drv.step(who, Action::SelectTarget { target }).unwrap();
        }
    }

    /// Goes on until nothing is left to do: yes, and otherwise what's offered first.
    pub fn finish(&mut self) {
        for _ in 0..80 {
            let quiet = matches!(self.drv.decision(), DecisionState::Priority);
            if quiet && self.drv.session.state().stack().is_empty() {
                return;
            }
            let who = self.drv.session.current_actor().unwrap();
            let mut legal = self.drv.session.legal_actions(who);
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
                legal.iter().find(yes).unwrap_or(&legal[0]).clone()
            };
            self.drv.step(who, a).unwrap();
        }
        panic!("it never ends: {:?}", self.drv.decision());
    }

    pub fn attached_to(&self, id: ObjectId) -> Option<ObjectId> {
        self.drv.session.state().object(id).unwrap().attached_to
    }

    /// Whoever is asked says this.
    pub fn say(&mut self, answer: ChoiceAnswer) {
        let who = self.drv.session.current_actor().unwrap();
        let legal = self.drv.session.legal_actions(who).into_iter();
        let said = |a: &Action| matches!(a, Action::Answer { answer: a, .. } if *a == answer);
        let action = legal.clone().find(said);
        let action = action.unwrap_or_else(|| panic!("{answer:?} in {:?}", legal.as_slice()));
        self.drv.step(who, action).unwrap();
    }

    /// Who has to choose one of how many.
    pub fn pick(&mut self) -> (PlayerId, usize) {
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

pub fn object(id: ObjectId) -> TargetRef {
    TargetRef::Object { id }
}
