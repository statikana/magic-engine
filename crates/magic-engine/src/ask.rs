//! An effect that needs a decision asks for it, in the middle of what it does:
//!
//! ```ignore
//! let below = ask::which(state, player, About::Scry, looked_at, 0..=n)?;
//! ```
//!
//! Without an answer it stops there (that's the `?`) and the player is asked. With the answer, the
//! game goes back to how it was before the step and the step runs again. It comes to the same
//! question, has its answer this time, and goes on to the next one or to the end. So a step reads
//! from top to bottom, and nothing keeps track of how far it got.
//!
//! This only works because a step does the same thing every time it runs: the random numbers and
//! the ids are part of the game it goes back to. While somebody thinks, the players see the game as
//! it is at the question. What the step did until then happens again.

use std::ops::RangeInclusive;
use std::sync::Arc;

use magic_ir::{CostDef, EffectStep, Zone};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::action::{Action, ChoiceAnswer, ChoiceRequest, DecisionState, GuidedOp, TargetRef};
use crate::effects::vm::StepExecOutcome;
use crate::id::{ObjectId, PlayerId};
use crate::payment::{self, Payment};
use crate::replace::{
    ReplacementOutcome, ReplacementResult, ReplacementResumeOutcome, legal_replacement_actions,
    resume_and_finalize_replacement,
};
use crate::state::{
    ControlFlowFrame, EngineError, GameState, GameStateSnapshot, NONE_OBJECT_ID,
    PendingPromptContext, PendingReplacementPrompt, PromptOwner, ReplaceableEventKind,
    ReplacementSourceId,
};
use crate::view::PromptPurposeView;
use crate::zones::MoveObjectOutcome;

/// What a question is for, and which of its words go with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum About {
    /// Which of the cards looked at go to the bottom of the library, the last one at the very
    /// bottom.
    Scry,
    /// Which of the cards looked at go to the graveyard.
    Surveil,
    /// In what order they go on top, the first one on top.
    OnTop,
    Shuffle,
    /// A card that is explored: into the graveyard, or not.
    Explored(ObjectId),
    /// Which creature becomes their Ring-bearer.
    RingBearer,
    /// Which dungeon they go into.
    Dungeon,
    /// Which room comes next: the words are what stands on the card.
    Room,
    /// Which of the coins counts: they came up differently, and one of them is ignored.
    Coin,
    Villainous,
    /// The first question, or one more vote.
    Vote {
        again: bool,
    },
    /// This many +1/+1 counters on it, instead of a Spirit of that size.
    Endure(ObjectId, i32),
    Search,
    /// Of the cards looked at or revealed from the library.
    Take(Zone),
    Put(Zone),
    Destroy,
    Sacrifice,
    Discard,
    /// "Artifact", if it has to be one, and what's said of the rest.
    Keep {
        what: String,
        rest: String,
    },
    /// Whose damage is prevented (CR 609.7).
    SourceOfDamage,
    Tap,
    Untap,
    CountersOn,
    /// What gets some of the counters of this permanent, and then how many.
    CountersFrom(ObjectId),
    /// What loses a counter.
    RemoveCounter,
    /// How many counters of this kind to take from it.
    Counters(Option<ObjectId>, String),
    Proliferate,
    Attach,
    TurnOver,
    Copy,
    /// What it targets from here on. If that needn't change, what it targets now comes first, also
    /// when that's gone.
    NewTarget {
        now: TargetRef,
        gone: bool,
        copy: bool,
        must_change: bool,
    },
    /// Which of its targets is changed.
    WhichTarget,
    PhaseOut,
    Reveal,
    Play,
    /// "You may cast it": which card, and then in which way.
    CastNow,
    CastHow,
    /// "For each opponent, you may create a token that's attacking them".
    AttackToo,
    /// This creature enters attacking: this player, or a planeswalker of theirs.
    Attacked(ObjectId),
    /// What this token goes on (CR 303.4f).
    Enchant(ObjectId),
    /// What goes on the first of two piles, which can be the face-down one.
    FirstPile {
        face_down: bool,
    },
    /// One of two piles, and all in them that isn't face down.
    Piles(Vec<ObjectId>),
    Opponent,
    /// One of these, and only then something happens to it.
    Chosen,
    Mode,
    Color,
    CreatureType,
    CardName,
    Ability,
    OddOrEven,
    PowerToughness,
    Draw,
    /// "You may", without a price.
    May,
    /// This price, for what comes of it.
    Pay(Vec<CostDef>),
    /// What stands after "unless", so that something doesn't happen.
    Unless(Vec<CostDef>),
    /// "Cumulative upkeep": this price for all its age counters, or it's sacrificed.
    Upkeep(Vec<CostDef>),
    EndTurn,
    /// What the players do themselves, because the compiler couldn't read it.
    ByHand,
    /// What becomes of something that several effects change, or one that needs a decision.
    Replacement,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Objects {
        of: Vec<ObjectId>,
        min: u16,
        max: u16,
    },
    Order {
        of: Vec<ObjectId>,
    },
    Players {
        of: Vec<PlayerId>,
        min: u16,
        max: u16,
    },
    /// One of these permanents and players.
    OneOf(Vec<TargetRef>),
    /// One of these words.
    Word(Vec<String>),
    YesNo,
    Number {
        min: i32,
        max: i32,
    },
    /// On the table as the state's pending replacement (CR 616.1).
    Replacement {
        event: Box<ReplaceableEventKind>,
        prompt: Box<PendingReplacementPrompt>,
        between: Vec<ReplacementSourceId>,
    },
    /// How to pay, one thing after another.
    Payment {
        payment: Box<Payment>,
        question: payment::Question,
    },
    ByHand {
        source: ObjectId,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub who: PlayerId,
    pub about: About,
    pub kind: Kind,
}

impl Question {
    pub fn purpose(&self) -> PromptPurposeView {
        match self.about {
            About::Scry | About::Surveil | About::OnTop | About::Shuffle => {
                PromptPurposeView::ReorderLibrary
            }
            About::Search => PromptPurposeView::SearchLibrary,
            About::Take(_) => PromptPurposeView::DigPick,
            About::Replacement => PromptPurposeView::ChooseReplacement,
            About::ByHand => PromptPurposeView::GuidedResolution,
            _ if matches!(self.kind, Kind::Payment { .. }) => PromptPurposeView::CostPayment,
            _ => PromptPurposeView::ResolutionChoice,
        }
    }

    pub fn in_words(&self) -> String {
        let what_for = match self.about {
            About::Scry => "to put on the bottom, the last one at the very bottom",
            About::Surveil => "to put into your graveyard",
            About::Search => "to find",
            About::Take(Zone::Hand) => "to put into your hand",
            About::Put(Zone::Hand) => "to return to hand",
            About::Take(to) | About::Put(to) => match to {
                Zone::Battlefield => "to put onto the battlefield",
                Zone::Graveyard => "to put into the graveyard",
                Zone::Exile => "to exile",
                Zone::Library => "to put into the library",
                _ => "to move",
            },
            About::Destroy => "to destroy",
            About::Sacrifice => "to sacrifice",
            About::Discard => "to discard",
            About::Keep { ref what, ref rest } if what.is_empty() => &format!("to keep. {rest}"),
            About::Keep { ref what, ref rest } => {
                let up_to = matches!(self.list(), Some((_, 0, _)));
                let up_to = if up_to { "up to one" } else { "one" };
                return format!("Choose {up_to} {what} to keep. {rest}.");
            }
            About::Tap => "to tap",
            About::Untap => "to untap",
            About::CountersOn => "to put counters on",
            About::Proliferate => "to give another counter of each kind already there",
            About::Attach => "to attach",
            About::TurnOver => "to turn over",
            About::Copy => "to copy",
            About::PhaseOut => "to phase out",
            About::Reveal => "to reveal",
            About::Play => "to play",
            About::CastNow => "to cast now",
            About::FirstPile { face_down: false } => "for the first pile. The rest is the second",
            About::FirstPile { face_down: true } => "for the face-down pile. The rest is face up",
            About::Counters(_, ref kind) => return format!("Take how many {kind} counters?"),
            _ => return self.about.in_words().into(),
        };
        let how_many = match self.list() {
            Some((all, 0, max)) if max >= all && all > 1 => "any number".to_string(),
            Some((_, 0, max)) => format!("up to {max}"),
            Some((_, min, max)) if min < max => format!("{min} to {max}"),
            Some((_, _, max)) if max > 1 => max.to_string(),
            _ => "one".to_string(),
        };
        format!("Choose {how_many} {what_for}.")
    }
}

impl About {
    /// The sentences that don't depend on how many there are.
    fn in_words(&self) -> &'static str {
        match self {
            Self::OnTop => "Put them on top, the first one on top.",
            Self::Shuffle => "Shuffle your library?",
            Self::Explored(_) => "Put it into your graveyard?",
            Self::RingBearer => "Choose your Ring-bearer.",
            Self::Dungeon => "Venture into which dungeon?",
            Self::Room => "Go to which room?",
            Self::Villainous => "Choose which of these happens.",
            Self::Vote { again: false } => "Vote for one.",
            Self::Vote { again: true } => "Vote again, if you like.",
            Self::Endure(..) => {
                "Put the counters on it? If you don't, you create a Spirit of that size."
            }
            Self::RemoveCounter => "Remove a counter from what?",
            Self::CountersFrom(_) => "Move counters onto what, and how many?",
            Self::Enchant(_) => "Choose what it goes on.",
            Self::AttackToo => "Choose the other opponents a copy attacks.",
            Self::Attacked(_) => "Choose what it attacks.",
            Self::NewTarget {
                must_change: true, ..
            } => "Choose a new target.",
            Self::NewTarget { copy: false, .. } => {
                "Choose a new target. The first one is what it has now."
            }
            Self::NewTarget { .. } => {
                "Choose a target for the copy. The first one is what it has now."
            }
            Self::WhichTarget => "Change which of its targets?",
            Self::Piles(_) => "Choose a pile.",
            Self::Opponent => "Choose an opponent.",
            Self::Mode | Self::PowerToughness => "Choose one.",
            Self::CastHow => "Cast it how?",
            Self::Color => "Choose a color.",
            Self::SourceOfDamage => "Choose whose damage is prevented.",
            Self::CreatureType => "Choose a creature type.",
            Self::CardName => "Choose a card name.",
            Self::Ability => "Choose an ability.",
            Self::OddOrEven => "Choose odd or even.",
            Self::Draw => "Draw how many cards?",
            Self::May => "Do it?",
            Self::Pay(_) => "Pay?",
            Self::Unless(_) => "Do it, so the other thing doesn't happen?",
            Self::Upkeep(_) => "Pay its cumulative upkeep? If you don't, you sacrifice it.",
            Self::EndTurn => "End the turn?",
            Self::Replacement => "Choose what changes it first.",
            _ => "Choose.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    /// Which ones of the list that was asked about, in the order they were picked.
    These(Vec<u16>),
    Yes(bool),
    Number(i32),
    /// What it means is known where it was asked.
    Said(ChoiceAnswer),
}

impl Question {
    /// How many there are to pick from, and how many of them.
    fn list(&self) -> Option<(usize, usize, usize)> {
        match &self.kind {
            Kind::Objects { of, min, max } => Some((of.len(), (*min).into(), (*max).into())),
            Kind::Players { of, min, max } => Some((of.len(), (*min).into(), (*max).into())),
            Kind::Order { of } => Some((of.len(), of.len(), of.len())),
            Kind::OneOf(of) => Some((of.len(), 1, 1)),
            Kind::Word(of) => Some((of.len(), 1, 1)),
            Kind::YesNo
            | Kind::Number { .. }
            | Kind::Replacement { .. }
            | Kind::Payment { .. }
            | Kind::ByHand { .. } => None,
        }
    }

    /// The cards it's about, which whoever is asked gets to see.
    pub fn cards(&self) -> &[ObjectId] {
        match (&self.kind, &self.about) {
            (Kind::Objects { of, .. } | Kind::Order { of }, _) => of,
            (
                Kind::Payment {
                    question: payment::Question::Objects { candidates, .. },
                    ..
                },
                _,
            ) => candidates,
            (_, About::Piles(seen)) => seen,
            (
                _,
                About::Explored(id)
                | About::Attacked(id)
                | About::CountersFrom(id)
                | About::Counters(Some(id), _),
            ) => std::slice::from_ref(id),
            _ => &[],
        }
    }

    /// The answer, when there's only one.
    fn no_choice(&self) -> Option<Answer> {
        let all = |n: usize| Some(Answer::These((0..n as u16).collect()));
        match (&self.kind, self.list()) {
            (Kind::Order { .. }, Some((n, ..))) => (n < 2).then(|| all(n)).flatten(),
            (_, Some((_, _, 0))) => all(0),
            (_, Some((n, min, _))) if n <= min => all(n),
            (Kind::Number { min, max }, _) if min >= max => Some(Answer::Number(*max)),
            _ => None,
        }
    }

    /// How the one that's `n`th on the list is picked.
    fn pick(&self, n: usize) -> ChoiceAnswer {
        let index = n as u16;
        match &self.kind {
            Kind::Objects { of, .. } => ChoiceAnswer::PickObject { id: of[n] },
            Kind::Order { of } => ChoiceAnswer::OrderNext { id: of[n] },
            Kind::OneOf(of) => match (of[n], self.all_there(of)) {
                (TargetRef::Object { id }, Some(_)) => ChoiceAnswer::PickObject { id },
                _ => ChoiceAnswer::PickMode { index },
            },
            _ => ChoiceAnswer::PickMode { index },
        }
    }

    /// If they can be picked as objects.
    fn all_there(&self, of: &[TargetRef]) -> Option<Vec<ObjectId>> {
        match self.about {
            About::NewTarget {
                gone: true,
                must_change: false,
                ..
            } => None,
            _ => all_objects(of),
        }
    }

    /// `picked` is what was picked for it so far, one by one.
    fn request(&self, prompt_id: u32, picked: &[u16]) -> Option<ChoiceRequest> {
        let objects =
            |candidates: Vec<ObjectId>, min: u16, max: u16| ChoiceRequest::ChooseObjects {
                prompt_id,
                candidates,
                min,
                max,
            };
        let options = |option_count: usize, min: u16, max: u16| ChoiceRequest::ChooseMode {
            prompt_id,
            option_count: option_count as u16,
            min,
            max,
        };
        Some(match &self.kind {
            Kind::Objects { of, min, max } => objects(of.clone(), *min, *max),
            Kind::Players { of, min, max } => options(of.len(), *min, *max),
            Kind::Word(of) => options(of.len(), 1, 1),
            Kind::OneOf(of) => match self.all_there(of) {
                Some(of) => objects(of, 1, 1),
                None => options(of.len(), 1, 1),
            },
            Kind::Order { of } => {
                let left = (0..of.len()).filter(|&n| !picked.contains(&(n as u16)));
                ChoiceRequest::OrderObjects {
                    prompt_id,
                    objects: left.map(|n| of[n]).collect(),
                }
            }
            Kind::YesNo => ChoiceRequest::YesNo {
                prompt_id,
                label: self.in_words(),
            },
            Kind::Number { min, max } => ChoiceRequest::ChooseNumber {
                prompt_id,
                min: *min,
                max: *max,
            },
            Kind::Payment { question, .. } => question.request(prompt_id),
            Kind::ByHand { source, text } => ChoiceRequest::GuidedResolution {
                prompt_id,
                source: *source,
                text: text.clone(),
            },
            Kind::Replacement { .. } => return None,
        })
    }

    /// Everything that can be said now, except that of many numbers it's only the first and the
    /// last.
    fn answers(&self, picked: &[u16]) -> Vec<ChoiceAnswer> {
        if let Some((all, min, _)) = self.list() {
            let left = (0..all).filter(|&n| !picked.contains(&(n as u16)));
            let done = picked.len() >= min && !matches!(self.kind, Kind::Order { .. });
            let done = done.then_some(ChoiceAnswer::DonePicking);
            return left.map(|n| self.pick(n)).chain(done).collect();
        }
        match &self.kind {
            Kind::Number { min, max } => numbers(*min, *max),
            Kind::Payment { question, .. } => question.answers(),
            Kind::YesNo | Kind::ByHand { .. } => [true, false]
                .map(|value| ChoiceAnswer::YesNo { value })
                .to_vec(),
            _ => Vec::new(),
        }
    }

    fn can_say(&self, picked: &[u16], said: &ChoiceAnswer) -> bool {
        match (&self.kind, said) {
            (Kind::Number { min, max }, ChoiceAnswer::PickNumber { value }) => {
                (min..=max).contains(&value)
            }
            // That's checked where it's used.
            (Kind::Replacement { .. }, _) => true,
            (Kind::Payment { question, .. }, said) => question.answered_by(said),
            (Kind::ByHand { .. }, ChoiceAnswer::Guided { .. }) => true,
            _ => self.answers(picked).contains(said),
        }
    }

    fn is_heard_where_it_is_asked(&self) -> bool {
        matches!(
            self.kind,
            Kind::Replacement { .. } | Kind::Payment { .. } | Kind::ByHand { .. }
        )
    }

    /// What `said` makes of what was picked before it: the answer, or nothing yet.
    fn hear(&self, picked: &mut Vec<u16>, said: &ChoiceAnswer) -> Option<Answer> {
        match said {
            _ if self.is_heard_where_it_is_asked() => return Some(Answer::Said(said.clone())),
            ChoiceAnswer::YesNo { value } => return Some(Answer::Yes(*value)),
            ChoiceAnswer::PickNumber { value } => return Some(Answer::Number(*value)),
            _ => {}
        }
        let (all, _, max) = self.list()?;
        let left: Vec<usize> = (0..all)
            .filter(|&n| !picked.contains(&(n as u16)))
            .collect();
        match left.iter().find(|&&n| self.pick(n) == *said) {
            Some(&n) => picked.push(n as u16),
            None => return Some(Answer::These(std::mem::take(picked))),
        }
        // The last one of an order goes where it's left.
        if let (Kind::Order { .. }, [a, b]) = (&self.kind, &left[..]) {
            let last = if picked.contains(&(*a as u16)) {
                *b
            } else {
                *a
            };
            picked.push(last as u16);
        }
        (picked.len() >= max.min(all)).then(|| Answer::These(std::mem::take(picked)))
    }
}

/// The first and the last of them, when there are many.
pub(crate) fn numbers(min: i32, max: i32) -> Vec<ChoiceAnswer> {
    let last = (i64::from(max) - i64::from(min) >= 64).then_some(max);
    let all = (min..=max).take(64).chain(last);
    all.map(|value| ChoiceAnswer::PickNumber { value })
        .collect()
}

fn all_objects(of: &[TargetRef]) -> Option<Vec<ObjectId>> {
    let object = |t: &TargetRef| match t {
        TargetRef::Object { id } => Some(*id),
        _ => None,
    };
    of.iter().map(object).collect()
}

/// A step that may ask, from when it starts until it's done.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asking {
    #[serde(with = "crate::state::arc_serde")]
    before: Arc<GameStateSnapshot>,
    answered: Vec<(Question, Answer)>,
    /// Which of the answers is next.
    next: usize,
    open: Option<Question>,
    /// What has been picked for the open question, one by one.
    picked: Vec<u16>,
    /// How many events of the log have been told: they happen again.
    told: usize,
    /// What an effect does instead of a move, once the step is done, and to what.
    instead: Vec<(ObjectId, Vec<EffectStep>)>,
}

/// Why a step stopped before its end.
#[derive(Debug)]
pub(crate) enum Stop {
    /// Somebody is asked.
    Asked,
    /// Whoever should answer has left the game.
    Nobody,
    Error(EngineError),
}

impl From<EngineError> for Stop {
    fn from(e: EngineError) -> Self {
        Self::Error(e)
    }
}

/// Does a step, which may ask.
pub(crate) fn run(
    state: &mut GameState,
    act: impl FnOnce(&mut GameState) -> Result<StepExecOutcome, Stop>,
) -> Result<StepExecOutcome, EngineError> {
    if state.asking().is_none() {
        let before = Arc::new(state.to_snapshot());
        state.set_asking(Some(Box::new(Asking {
            before,
            answered: Vec::new(),
            next: 0,
            open: None,
            picked: Vec::new(),
            told: 0,
            instead: Vec::new(),
        })));
    }
    let done = match act(state) {
        Ok(done) => done,
        // Then none of it happens.
        Err(Stop::Nobody) => {
            if let Some(asking) = state.asking() {
                *state = state.back_to(&asking.before);
            }
            StepExecOutcome::Declined
        }
        Err(Stop::Asked) => {
            let told = state.event_log().len();
            if let Some(asking) = state.asking_mut() {
                asking.told = told;
            }
            let (prompt_id, chooser) = put(state)?;
            return Ok(StepExecOutcome::Paused { prompt_id, chooser });
        }
        Err(Stop::Error(e)) => return Err(e),
    };
    let instead = state.asking_mut().map(|a| std::mem::take(&mut a.instead));
    state.set_asking(None);
    let instead = instead.unwrap_or_default();
    let (Some(vm), false, StepExecOutcome::Done) = (
        state.resolution_vms_mut().last_mut(),
        instead.is_empty(),
        &done,
    ) else {
        return Ok(done);
    };
    let last = instead.len() - 1;
    for (n, (object, steps)) in instead.into_iter().enumerate().rev() {
        vm.subframes.push(ControlFlowFrame::SubSteps {
            steps,
            step_pc: 0,
            event_object: Some(object),
            event_player: None,
            event_amount: None,
            ends_step: n == last,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

/// These steps happen instead of the move that `object` was to make (CR 614.6).
pub(crate) fn instead(state: &mut GameState, object: ObjectId, steps: Vec<EffectStep>) {
    if let Some(asking) = state.asking_mut() {
        asking.instead.push((object, steps));
    }
}

/// Which of these. No question when it's all of them or none.
pub(crate) fn which(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<ObjectId>,
    how_many: RangeInclusive<usize>,
) -> Result<Vec<ObjectId>, Stop> {
    let kind = Kind::Objects {
        min: (*how_many.start()).min(of.len()) as u16,
        max: (*how_many.end()).min(of.len()) as u16,
        of: of.clone(),
    };
    these(state, Question { who, about, kind }, &of)
}

pub(crate) fn order(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<ObjectId>,
) -> Result<Vec<ObjectId>, Stop> {
    let kind = Kind::Order { of: of.clone() };
    these(state, Question { who, about, kind }, &of)
}

pub(crate) fn players(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<PlayerId>,
    how_many: RangeInclusive<usize>,
) -> Result<Vec<PlayerId>, Stop> {
    let kind = Kind::Players {
        min: (*how_many.start()).min(of.len()) as u16,
        max: (*how_many.end()).min(of.len()) as u16,
        of: of.clone(),
    };
    these(state, Question { who, about, kind }, &of)
}

pub(crate) fn one_of(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<TargetRef>,
) -> Result<Option<TargetRef>, Stop> {
    let kind = Kind::OneOf(of.clone());
    Ok(these(state, Question { who, about, kind }, &of)?.pop())
}

/// Which of these words, by its place.
pub(crate) fn word(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<String>,
) -> Result<usize, Stop> {
    let all: Vec<usize> = (0..of.len()).collect();
    let kind = Kind::Word(of);
    let picked = these(state, Question { who, about, kind }, &all)?;
    let picked = picked.first().copied();
    picked.ok_or_else(|| broken("there was nothing to choose").into())
}

pub(crate) fn yes(state: &mut GameState, who: PlayerId, about: About) -> Result<bool, Stop> {
    let kind = Kind::YesNo;
    Ok(ask(state, Question { who, about, kind })? == Answer::Yes(true))
}

pub(crate) fn number(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    between: RangeInclusive<i32>,
) -> Result<i32, Stop> {
    let (min, max) = between.into_inner();
    let kind = Kind::Number { min, max };
    match ask(state, Question { who, about, kind })? {
        Answer::Number(n) => Ok(n),
        _ => Err(broken("a number was asked for").into()),
    }
}

fn these<T: Copy>(state: &mut GameState, question: Question, of: &[T]) -> Result<Vec<T>, Stop> {
    match ask(state, question)? {
        Answer::These(picked) => {
            let picked = picked.into_iter();
            Ok(picked
                .filter_map(|n| of.get(usize::from(n)).copied())
                .collect())
        }
        _ => Err(broken("one of a list was asked for").into()),
    }
}

/// Which effect changes what happens first, or what one of them needs to know (CR 616.1).
fn replacement(state: &mut GameState) -> Result<ReplacementResumeOutcome, Stop> {
    loop {
        let pending = state.pending_replacement();
        let pending = pending.ok_or_else(|| broken("nothing to choose between"))?;
        let (who, prompt_id) = (pending.chooser, pending.prompt_id);
        let said = if state.player(who).is_some_and(|p| !p.lost) {
            let kind = Kind::Replacement {
                event: Box::new(pending.event.clone()),
                prompt: Box::new(pending.prompt_kind.clone()),
                between: pending.candidates.clone(),
            };
            let about = About::Replacement;
            match ask(state, Question { who, about, kind })? {
                Answer::Said(said) => said,
                _ => return Err(broken("a replacement was asked for").into()),
            }
        } else {
            // Whoever would choose has left: any of them will do.
            let first = legal_replacement_actions(state, who).into_iter().next();
            let Some(Action::Answer { answer, .. }) = first else {
                return Err(Stop::Nobody);
            };
            answer
        };
        let done = resume_and_finalize_replacement(state, who, prompt_id, said)?;
        if !matches!(done, ReplacementResumeOutcome::Paused { .. }) {
            return Ok(done);
        }
    }
}

/// The payment, with everything chosen for it that there is to choose.
pub(crate) fn pay(state: &mut GameState, mut payment: Payment) -> Result<Payment, Stop> {
    let mut open = None;
    loop {
        let next = match open.take() {
            None => payment.next_question(state)?,
            more => more,
        };
        let Some(question) = next else {
            return Ok(payment);
        };
        let kind = Kind::Payment {
            payment: Box::new(payment.clone()),
            question: question.clone(),
        };
        let (who, about) = (payment.payer, About::Pay(payment.costs.clone()));
        match ask(state, Question { who, about, kind })? {
            Answer::Said(said) => open = payment.hear(state, question, said)?,
            _ => return Err(broken("how to pay was asked").into()),
        }
    }
}

/// What the players did for `text`, which nobody could read.
pub(crate) fn by_hand(state: &mut GameState, text: String) -> Result<Vec<GuidedOp>, Stop> {
    let vm = state.resolution_vms().last();
    let vm = vm.ok_or_else(|| broken("nothing is resolving"))?;
    let (who, source) = (vm.controller, vm.source.unwrap_or(NONE_OBJECT_ID));
    let kind = Kind::ByHand { source, text };
    let about = About::ByHand;
    match ask(state, Question { who, about, kind })? {
        Answer::Said(ChoiceAnswer::Guided { ops }) => Ok(ops),
        _ => Ok(Vec::new()),
    }
}

/// A move, with everything decided about what becomes of it.
pub(crate) fn settled(
    state: &mut GameState,
    moved: MoveObjectOutcome,
) -> Result<MoveObjectOutcome, Stop> {
    if !matches!(moved, MoveObjectOutcome::Paused { .. }) {
        return Ok(moved);
    }
    match replacement(state)? {
        ReplacementResumeOutcome::ZoneMove(moved) => Ok(moved),
        _ => Err(broken("it was a move").into()),
    }
}

/// The same for everything that isn't a move.
pub(crate) fn decided(
    state: &mut GameState,
    result: ReplacementResult,
) -> Result<Box<ReplacementOutcome>, Stop> {
    match result {
        ReplacementResult::Resolved(out) => Ok(out),
        ReplacementResult::Paused { .. } => match replacement(state)? {
            ReplacementResumeOutcome::EffectResolved(out) => Ok(out),
            _ => Err(broken("it wasn't a move").into()),
        },
    }
}

fn broken(what: &str) -> EngineError {
    EngineError::IllegalAction(what.into())
}

fn ask(state: &mut GameState, mut question: Question) -> Result<Answer, Stop> {
    let who = who_answers(state, question.who).ok_or(Stop::Nobody)?;
    if who != question.who {
        match question.kind {
            // Nobody else does or pays it for them.
            Kind::YesNo => return Ok(Answer::Yes(false)),
            Kind::Payment { .. } => return Err(Stop::Nobody),
            _ => question.who = who,
        }
    }
    if let Some(answer) = question.no_choice() {
        return Ok(answer);
    }
    let asking = state.asking_mut();
    let asking = asking.ok_or_else(|| broken("a step that asks starts with ask::run"))?;
    if let Some((asked, answer)) = asking.answered.get(asking.next) {
        if *asked == question {
            asking.next += 1;
            return Ok(answer.clone());
        }
        // Somebody has left the game since, so it isn't the same question any more.
        asking.answered.truncate(asking.next);
    }
    asking.open = Some(question);
    asking.picked.clear();
    Err(Stop::Asked)
}

/// CR 800.4g: the choice of a player who left falls to the controller.
fn who_answers(state: &GameState, who: PlayerId) -> Option<PlayerId> {
    let there = |id: PlayerId| state.player(id).is_some_and(|p| !p.lost);
    let controller = state.resolution_vms().last().map(|vm| vm.controller);
    [Some(who), controller]
        .into_iter()
        .flatten()
        .find(|&p| there(p))
}

/// Puts the open question to whoever it's for.
fn put(state: &mut GameState) -> Result<(u32, PlayerId), EngineError> {
    if let Some(pending) = state.pending_replacement() {
        return Ok((pending.prompt_id, pending.chooser));
    }
    let prompt_id = state.allocate_prompt_id();
    let put = state.asking().and_then(|a| {
        let question = a.open.as_ref()?;
        Some((question.who, question.request(prompt_id, &a.picked)?))
    });
    let (who, request) = put.ok_or_else(|| broken("nothing was asked"))?;
    state.set_pending_prompt(Some(PendingPromptContext {
        prompt_id,
        chooser: who,
        request: request.clone(),
        owner: PromptOwner::Step,
    }));
    state.set_decision(DecisionState::Prompt { request });
    state.set_priority_player(who);
    Ok((prompt_id, who))
}

/// The question that waits for an answer.
pub fn open_question(state: &GameState) -> Option<&Question> {
    state.asking().and_then(|a| a.open.as_ref())
}

/// What `player` was asked about in this step: they get to see it, wherever it is.
pub(crate) fn shows(state: &GameState, player: PlayerId, id: ObjectId) -> bool {
    let Some(asking) = state.asking() else {
        return false;
    };
    let before = asking.answered.iter().map(|(question, _)| question);
    let mut all = before.chain(&asking.open);
    all.any(|q| q.who == player && q.cards().contains(&id))
}

pub(crate) fn legal_actions(state: &GameState, player: PlayerId) -> Vec<Action> {
    if state.pending_replacement().is_some() {
        return legal_replacement_actions(state, player);
    }
    let (Some(asking), Some(prompt)) = (state.asking(), state.pending_prompt()) else {
        return Vec::new();
    };
    let Some(question) = asking.open.as_ref().filter(|q| q.who == player) else {
        return Vec::new();
    };
    let prompt_id = prompt.prompt_id;
    let answers = question.answers(&asking.picked).into_iter();
    answers
        .map(|answer| Action::Answer { prompt_id, answer })
        .chain([Action::Concede])
        .collect()
}

/// Hears `said`. When that completes the answer the step runs again, and what comes after it.
pub(crate) fn answer(
    state: &mut GameState,
    actor: PlayerId,
    prompt_id: u32,
    said: &ChoiceAnswer,
) -> Result<crate::effects::FrameOutcome, EngineError> {
    let asked = match (state.pending_replacement(), state.pending_prompt()) {
        (Some(pending), _) => Some(pending.prompt_id),
        (None, prompt) => prompt.map(|p| p.prompt_id),
    };
    if asked != Some(prompt_id) {
        return Err(broken("that isn't what was asked"));
    }
    let mut asking = state
        .asking()
        .cloned()
        .ok_or_else(|| broken("no step asked"))?;
    let question = asking.open.take().filter(|q| q.who == actor);
    let question = question.ok_or_else(|| broken("somebody else is asked"))?;
    if !question.can_say(&asking.picked, said) {
        return Err(EngineError::IllegalAction(format!(
            "{said:?} is no answer to {:?}",
            question.about
        )));
    }
    let Some(answer) = question.hear(&mut asking.picked, said) else {
        asking.open = Some(question);
        state.set_asking(Some(Box::new(asking)));
        let (prompt_id, chooser) = put(state)?;
        return Ok(crate::effects::FrameOutcome::Paused { prompt_id, chooser });
    };
    asking.answered.push((question, answer));
    let told = asking.told;
    let mut again = back(state, asking);
    let outcome = crate::effects::run_vm_loop(&mut again)?;
    // What the step did before the question has been told.
    let log = again.event_log_mut();
    let news = log.split_off(told.min(log.len()));
    *log = state.event_log().to_vec();
    log.extend(news);
    *state = again;
    Ok(outcome)
}

/// The game from before the step, with the answers there are.
fn back(state: &GameState, mut asking: Asking) -> GameState {
    let mut again = state.back_to(&asking.before);
    asking.open = None;
    asking.picked.clear();
    asking.instead.clear();
    asking.next = 0;
    again.set_asking(Some(Box::new(asking)));
    again
}

/// Somebody leaves while a step asks: they leave the game from before it, and it runs again.
pub(crate) fn go_back(state: &mut GameState) -> bool {
    let Some(asking) = state.asking().cloned() else {
        return false;
    };
    *state = back(state, asking);
    true
}

/// The rest of [`go_back`]: `before` is without them now too.
pub(crate) fn go_on(state: &mut GameState) {
    let before = state.asking().is_some().then(|| {
        let mut before = state.to_snapshot();
        before.asking = None;
        Arc::new(before)
    });
    if let (Some(asking), Some(before)) = (state.asking_mut(), before) {
        asking.before = before;
    }
}

/// A guess at the game for one player, whose unknown cards `resample` deals out again. The step
/// runs again from `before`, so that has to be a guess too, and the step runs on it: to the same
/// question, unless that is about cards the player hasn't seen.
pub(crate) fn guess(
    state: &GameState,
    mut resample: impl FnMut(&GameState) -> GameState,
) -> Option<GameState> {
    let mut asking = state.asking()?.clone();
    let (open, picked) = (asking.open.clone(), std::mem::take(&mut asking.picked));
    let guess = resample(&state.back_to(&asking.before));
    asking.before = Arc::new(guess.to_snapshot());
    let mut again = back(&guess, asking.clone());
    if crate::effects::run_vm_loop(&mut again).is_err() {
        again = resample(state);
        again.set_asking(Some(Box::new(asking)));
    }
    if let Some(asking) = again.asking_mut().filter(|a| a.open == open) {
        asking.picked = picked;
        again.same_prompt(state);
    }
    Some(again)
}

/// The objects the open question is about, for what is remembered of them.
pub(crate) fn mentioned(state: &GameState) -> SmallVec<[ObjectId; 8]> {
    let cards = open_question(state).map_or(&[][..], Question::cards);
    SmallVec::from_slice(cards)
}
