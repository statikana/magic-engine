//! An effect that needs a decision asks for it, in the middle of what it does:
//!
//! ```ignore
//! let below = ask::which(state, player, About::Scry, looked_at, 0, n)?;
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

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::action::{Action, ChoiceAnswer, ChoiceRequest, DecisionState};
use crate::effects::vm::StepExecOutcome;
use crate::id::{ObjectId, PlayerId};
use crate::replace::{ReplacementResumeOutcome, resume_and_finalize_replacement};
use crate::state::{
    EngineError, GameState, GameStateSnapshot, PendingPromptContext, PendingReplacementPrompt,
    PromptOwner, ReplaceableEventKind, ReplacementSourceId,
};
use crate::view::PromptPurposeView;
use crate::zones::MoveObjectOutcome;

/// What a question is for. Whoever shows it puts it in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum About {
    /// Which of the cards looked at go to the bottom of the library, the last one at the very
    /// bottom.
    Scry,
    /// Which of the cards looked at go to the graveyard.
    Surveil,
    /// In what order they go on top, the first one on top.
    OnTop,
    Shuffle,
    /// What becomes of something that several effects change, or one that needs a decision.
    Replacement,
}

impl About {
    pub fn in_words(&self) -> &'static str {
        match self {
            Self::Scry => {
                "Choose any number to put on the bottom, the last one at the very bottom."
            }
            Self::Surveil => "Choose any number to put into your graveyard.",
            Self::OnTop => "Put them on top, the first one on top.",
            Self::Shuffle => "Shuffle your library?",
            Self::Replacement => "Choose what changes it first.",
        }
    }

    pub fn purpose(&self) -> PromptPurposeView {
        match self {
            Self::Scry | Self::Surveil | Self::OnTop | Self::Shuffle => {
                PromptPurposeView::ReorderLibrary
            }
            Self::Replacement => PromptPurposeView::ChooseReplacement,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Which {
        of: Vec<ObjectId>,
        min: u16,
        max: u16,
    },
    Order {
        of: Vec<ObjectId>,
    },
    YesNo,
    /// On the table as the state's pending replacement (CR 616.1).
    Replacement {
        event: Box<ReplaceableEventKind>,
        prompt: Box<PendingReplacementPrompt>,
        between: Vec<ReplacementSourceId>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub who: PlayerId,
    pub about: About,
    pub kind: Kind,
}

impl Question {
    /// The cards it's about, which whoever is asked gets to see.
    pub fn cards(&self) -> &[ObjectId] {
        match &self.kind {
            Kind::Which { of, .. } | Kind::Order { of } => of,
            Kind::YesNo | Kind::Replacement { .. } => &[],
        }
    }

    /// The answer, when there's only one.
    fn no_choice(&self) -> Option<Answer> {
        match &self.kind {
            Kind::Which { max: 0, .. } => Some(Answer::Objects(Vec::new())),
            Kind::Which { of, min, .. } if of.len() <= usize::from(*min) || of.is_empty() => {
                Some(Answer::Objects(of.clone()))
            }
            Kind::Order { of } if of.len() < 2 => Some(Answer::Objects(of.clone())),
            _ => None,
        }
    }

    /// `picked` is what was chosen so far, one by one.
    fn request(&self, prompt_id: u32, picked: &[ObjectId]) -> Option<ChoiceRequest> {
        Some(match &self.kind {
            Kind::Which { of, min, max } => ChoiceRequest::ChooseObjects {
                prompt_id,
                candidates: of.clone(),
                min: *min,
                max: *max,
            },
            Kind::Order { of } => ChoiceRequest::OrderObjects {
                prompt_id,
                objects: without(of, picked),
            },
            Kind::YesNo => ChoiceRequest::YesNo {
                prompt_id,
                label: self.about.in_words().into(),
            },
            Kind::Replacement { .. } => return None,
        })
    }

    fn answers(&self, picked: &[ObjectId]) -> Vec<ChoiceAnswer> {
        match &self.kind {
            Kind::Which { of, min, .. } => {
                let more = without(of, picked).into_iter();
                let mut all: Vec<_> = more.map(|id| ChoiceAnswer::PickObject { id }).collect();
                if picked.len() >= usize::from(*min) {
                    all.push(ChoiceAnswer::DonePicking);
                }
                all
            }
            Kind::Order { of } => {
                let more = without(of, picked).into_iter();
                more.map(|id| ChoiceAnswer::OrderNext { id }).collect()
            }
            Kind::YesNo => [true, false]
                .map(|value| ChoiceAnswer::YesNo { value })
                .to_vec(),
            Kind::Replacement { .. } => Vec::new(),
        }
    }

    /// What `said` makes of what was picked before it: the answer, or nothing yet.
    fn hear(&self, picked: &mut Vec<ObjectId>, said: &ChoiceAnswer) -> Option<Answer> {
        let complete = match (&self.kind, said) {
            (Kind::Which { of, max, .. }, ChoiceAnswer::PickObject { id }) => {
                picked.push(*id);
                picked.len() >= usize::from(*max).min(of.len())
            }
            (Kind::Which { .. }, _) => true,
            (Kind::Order { of }, ChoiceAnswer::OrderNext { id }) => {
                picked.push(*id);
                let left = without(of, picked);
                if left.len() == 1 {
                    picked.extend(left);
                }
                picked.len() == of.len()
            }
            (Kind::Replacement { .. }, _) => return Some(Answer::Replacement(said.clone())),
            (_, ChoiceAnswer::YesNo { value }) => return Some(Answer::Yes(*value)),
            _ => false,
        };
        complete.then(|| Answer::Objects(std::mem::take(picked)))
    }
}

fn without(of: &[ObjectId], picked: &[ObjectId]) -> Vec<ObjectId> {
    let left = of.iter().filter(|id| !picked.contains(id));
    left.copied().collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Objects(Vec<ObjectId>),
    Yes(bool),
    /// As it was said.
    Replacement(ChoiceAnswer),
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
    picked: Vec<ObjectId>,
    /// How many events of the log have been told: they happen again.
    told: usize,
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

/// Does a step that may ask.
pub(crate) fn run(
    state: &mut GameState,
    act: impl FnOnce(&mut GameState) -> Result<(), Stop>,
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
        })));
    }
    let done = match act(state) {
        Ok(()) => StepExecOutcome::Done,
        Err(Stop::Nobody) => StepExecOutcome::Declined,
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
    state.set_asking(None);
    Ok(done)
}

/// Which of these. No question when it's all of them or none.
pub(crate) fn which(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<ObjectId>,
    min: usize,
    max: usize,
) -> Result<Vec<ObjectId>, Stop> {
    let kind = Kind::Which {
        max: max.min(of.len()) as u16,
        min: min.min(of.len()) as u16,
        of,
    };
    objects(ask(state, Question { who, about, kind })?)
}

pub(crate) fn order(
    state: &mut GameState,
    who: PlayerId,
    about: About,
    of: Vec<ObjectId>,
) -> Result<Vec<ObjectId>, Stop> {
    let kind = Kind::Order { of };
    objects(ask(state, Question { who, about, kind })?)
}

pub(crate) fn yes(state: &mut GameState, who: PlayerId, about: About) -> Result<bool, Stop> {
    let kind = Kind::YesNo;
    Ok(ask(state, Question { who, about, kind })? == Answer::Yes(true))
}

fn objects(answer: Answer) -> Result<Vec<ObjectId>, Stop> {
    match answer {
        Answer::Objects(ids) => Ok(ids),
        _ => Err(broken("objects were asked for").into()),
    }
}

/// Which effect changes what happens first, or what one of them needs to know (CR 616.1).
pub(crate) fn replacement(state: &mut GameState) -> Result<ReplacementResumeOutcome, Stop> {
    loop {
        let pending = state.pending_replacement();
        let pending = pending.ok_or_else(|| broken("nothing to choose between"))?;
        let (who, prompt_id) = (pending.chooser, pending.prompt_id);
        let kind = Kind::Replacement {
            event: Box::new(pending.event.clone()),
            prompt: Box::new(pending.prompt_kind.clone()),
            between: pending.candidates.clone(),
        };
        let about = About::Replacement;
        let Answer::Replacement(said) = ask(state, Question { who, about, kind })? else {
            return Err(broken("a replacement was asked for").into());
        };
        let done = resume_and_finalize_replacement(state, who, prompt_id, said)?;
        if !matches!(done, ReplacementResumeOutcome::Paused { .. }) {
            return Ok(done);
        }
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

fn broken(what: &str) -> EngineError {
    EngineError::IllegalAction(what.into())
}

fn ask(state: &mut GameState, mut question: Question) -> Result<Answer, Stop> {
    let there = who_answers(state, question.who).ok_or(Stop::Nobody)?;
    if !matches!(question.kind, Kind::Replacement { .. }) {
        question.who = there;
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

/// What `player` gets to see of it.
pub(crate) fn shows(state: &GameState, player: PlayerId, id: ObjectId) -> bool {
    open_question(state).is_some_and(|q| q.who == player && q.cards().contains(&id))
}

pub(crate) fn legal_actions(state: &GameState, player: PlayerId) -> Vec<Action> {
    if state.pending_replacement().is_some() {
        return crate::replace::legal_replacement_actions(state, player);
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
    // An answer about a replacement is checked where it's used.
    if !matches!(question.kind, Kind::Replacement { .. })
        && !question.answers(&asking.picked).contains(said)
    {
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
    let outcome = crate::effects::do_step_again(&mut again)?;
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
    if crate::effects::do_step_again(&mut again).is_err() {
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
