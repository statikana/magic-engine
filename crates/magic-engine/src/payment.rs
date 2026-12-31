//! Paying a list of costs outside of casting: for a mana ability, for "you may sacrifice a creature.
//! If you do ...", for "unless they discard a card". Everything there is to choose is asked first,
//! one question after another. Then all of it is paid. Nothing is chosen for the player. An effect
//! asks with `ask::pay`, everything else from here.

use std::sync::Arc;

use magic_ir::{CostDef, ManaCost, Zone};
use serde::{Deserialize, Serialize};

use crate::action::{ChoiceAnswer, ChoiceRequest, DecisionState};
use crate::costs::{self, CostListSelfContext};
use crate::eval::{BoardView, EvalContext, evaluate_amount, object_mana_value};
use crate::events::{AtomicEventKind, emit_event};
use crate::id::{ObjectId, PlayerId};
use crate::mana::{self, ManaSpendContext, ManaSpendContextKind};
use crate::state::{
    CostSelectionKind, DirtyMask, EngineError, GameState, LkiSnapshot, ObjectFlags,
    PendingPromptContext, PromptOwner,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payment {
    pub payer: PlayerId,
    pub source: ObjectId,
    /// A choice between costs is replaced by the one that was chosen.
    pub costs: Vec<CostDef>,
    /// What X is. `None` until it's asked for.
    pub x: Option<u32>,
    /// What goes for which of the costs, by its place.
    pub chosen: Vec<(usize, Vec<ObjectId>)>,
    /// Lands may be tapped for the mana in it. Not for a mana ability: that would go in circles.
    pub taps_for_mana: bool,
    /// For turning something face up or plotting it: some mana may only be spent on such things.
    pub special_action: bool,
    /// "X can't be 0."
    pub least_x: u32,
}

/// What the player is being asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Question {
    X {
        min: i32,
        max: i32,
    },
    /// Which of a cost's branches; these are the ones that can be paid.
    Branch {
        cost_index: usize,
        options: Vec<u16>,
    },
    Objects {
        cost_index: usize,
        kind: CostSelectionKind,
        candidates: Vec<ObjectId>,
        min: u16,
        max: u16,
        picked: Vec<ObjectId>,
        /// "Collect evidence 3": one card after another, until they're worth this much.
        worth: Option<u32>,
    },
}

impl Question {
    pub(crate) fn request(&self, prompt_id: u32) -> ChoiceRequest {
        match self {
            Self::X { min, max } => ChoiceRequest::ChooseNumber {
                prompt_id,
                min: *min,
                max: *max,
            },
            Self::Branch { options, .. } => ChoiceRequest::ChooseMode {
                prompt_id,
                option_count: options.len() as u16,
                min: 1,
                max: 1,
            },
            Self::Objects { min, max, .. } => ChoiceRequest::ChooseObjects {
                prompt_id,
                candidates: self.left(),
                min: *min,
                max: *max,
            },
        }
    }

    /// What can still be picked.
    fn left(&self) -> Vec<ObjectId> {
        let Self::Objects {
            candidates, picked, ..
        } = self
        else {
            return Vec::new();
        };
        let left = candidates.iter().filter(|id| !picked.contains(id));
        left.copied().collect()
    }

    pub(crate) fn answered_by(&self, said: &ChoiceAnswer) -> bool {
        match (self, said) {
            (Self::X { min, max }, ChoiceAnswer::PickNumber { value }) => {
                (*min..=*max).contains(value)
            }
            _ => self.answers().contains(said),
        }
    }

    pub(crate) fn answers(&self) -> Vec<ChoiceAnswer> {
        match self {
            Self::X { min, max } => crate::ask::numbers(*min, *max),
            Self::Branch { options, .. } => (0..options.len() as u16)
                .map(|index| ChoiceAnswer::PickMode { index })
                .collect(),
            Self::Objects {
                min, picked, worth, ..
            } => {
                let left = self.left().into_iter();
                let done = worth.is_none() && picked.len() >= usize::from(*min);
                left.map(|id| ChoiceAnswer::PickObject { id })
                    .chain(done.then_some(ChoiceAnswer::DonePicking))
                    .collect()
            }
        }
    }
}

/// What it was for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum After {
    ManaAbility {
        ability_index: u16,
        color: Option<magic_ir::ManaColor>,
        bundle: Option<usize>,
    },
    TurnFaceUp,
    Plot,
    Suspend,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaymentPrompt {
    pub payment: Payment,
    pub question: Question,
    pub after: After,
    pub resume_decision: DecisionState,
    pub resume_priority_player: PlayerId,
}

/// What a payment took, for "equal to the sacrificed creature's power" and "for each counter removed".
#[derive(Debug, Clone, Default)]
pub struct Paid {
    pub gone: Vec<Arc<LkiSnapshot>>,
    pub life: u32,
    pub x: u32,
}

pub enum Outcome {
    /// There's something to ask first.
    Asks { prompt_id: u32, chooser: PlayerId },
    /// Everything is chosen: `pay` it.
    Ready(Payment),
}

/// "Collect evidence 3": how much the cards have to be worth.
fn evidence(cost: &CostDef) -> Option<u32> {
    match cost {
        CostDef::ExileFrom {
            min_total_mana_value,
            ..
        } => min_total_mana_value.map(u32::from),
        _ => None,
    }
}

impl Payment {
    pub fn new(payer: PlayerId, source: ObjectId, costs: Vec<CostDef>, x: Option<u32>) -> Self {
        Self {
            payer,
            source,
            costs,
            x,
            chosen: Vec::new(),
            taps_for_mana: true,
            special_action: false,
            least_x: 0,
        }
    }

    /// What the mana is spent on, for mana that isn't for everything.
    fn spending(&self, state: &GameState) -> ManaSpendContext {
        let mut ctx = ManaSpendContext::for_generic_cost(self.payer);
        if self.special_action
            && let Some(o) = state.object(self.source)
        {
            ctx.kind = ManaSpendContextKind::SpecialAction;
            ctx.source_object = Some(self.source);
            ctx.face_idx = o.active_face_index();
            ctx.from_zone = o.zone;
            ctx.is_commander = crate::commander::is_commander_object(state, self.source);
            ctx.is_face_down = o.is_face_down();
            ctx.has_x_in_cost = self.costs.iter().any(has_x_mana);
        }
        ctx
    }

    pub(crate) fn can_be_paid(&self, state: &GameState) -> bool {
        self.can_pay(state, &self.costs, self.x.unwrap_or(0))
    }

    fn can_pay(&self, state: &GameState, costs: &[CostDef], x: u32) -> bool {
        let ctx = self.spending(state);
        crate::effects::vm::can_pay_cost_list_with(state, self.source, costs, x, &ctx)
    }

    /// Takes an answer. The question again if there is more to say to it.
    pub(crate) fn hear(
        &mut self,
        state: &GameState,
        mut question: Question,
        said: ChoiceAnswer,
    ) -> Result<Option<Question>, EngineError> {
        let wrong = || EngineError::IllegalAction("that doesn't answer what was asked".into());
        match (&mut question, said) {
            (Question::X { min, max }, ChoiceAnswer::PickNumber { value })
                if (*min..=*max).contains(&value) =>
            {
                self.x = Some(value as u32);
            }
            (
                Question::Branch {
                    cost_index: at,
                    options,
                },
                ChoiceAnswer::PickMode { index },
            ) => {
                let which = usize::from(*options.get(usize::from(index)).ok_or_else(wrong)?);
                let branch = match &self.costs[*at] {
                    CostDef::Choice { options, .. } => options[which].clone(),
                    CostDef::Optional { cost } if which == 0 => cost.clone(),
                    _ => Vec::new(),
                };
                self.costs.splice(*at..=*at, branch);
            }
            (
                Question::Objects {
                    cost_index,
                    candidates,
                    min,
                    max,
                    picked,
                    worth,
                    ..
                },
                said,
            ) => {
                let done = match said {
                    ChoiceAnswer::PickObject { id }
                        if candidates.contains(&id) && !picked.contains(&id) =>
                    {
                        picked.push(id);
                        let all = picked.len() == candidates.len();
                        let ctx = EvalContext::for_source(self.payer, self.source);
                        let value = |&id: &ObjectId| object_mana_value(state, id, &ctx);
                        all || match *worth {
                            Some(n) => picked.iter().map(value).sum::<u32>() >= n,
                            None => picked.len() >= usize::from(*max),
                        }
                    }
                    ChoiceAnswer::DonePicking
                        if worth.is_none() && picked.len() >= usize::from(*min) =>
                    {
                        true
                    }
                    _ => return Err(wrong()),
                };
                if !done {
                    return Ok(Some(question));
                }
                self.chosen.push((*cost_index, std::mem::take(picked)));
            }
            _ => return Err(wrong()),
        }
        Ok(None)
    }

    /// Asks what's still open.
    pub(crate) fn go_on(
        mut self,
        state: &mut GameState,
        after: After,
    ) -> Result<Outcome, EngineError> {
        match self.next_question(state)? {
            Some(question) => {
                let (prompt_id, chooser) = ask(state, self, question, after);
                Ok(Outcome::Asks { prompt_id, chooser })
            }
            None => Ok(Outcome::Ready(self)),
        }
    }

    pub(crate) fn next_question(
        &mut self,
        state: &GameState,
    ) -> Result<Option<Question>, EngineError> {
        for (cost_index, cost) in self.costs.iter().enumerate() {
            let branches: Vec<&[CostDef]> = match cost {
                CostDef::Choice { options, forage } if !*forage => {
                    options.iter().map(Vec::as_slice).collect()
                }
                // To pay it or not.
                CostDef::Optional { cost } => vec![cost.as_slice(), &[]],
                _ => continue,
            };
            let x = self.x.unwrap_or(0);
            let can = |b: &&[CostDef]| self.can_pay(state, b, x);
            let all = branches.iter().enumerate();
            let options: Vec<u16> = all.filter(|(_, b)| can(b)).map(|(i, _)| i as u16).collect();
            return match options.as_slice() {
                [] => Err(EngineError::IllegalAction(
                    "none of these can be paid".into(),
                )),
                [only] => {
                    let only = usize::from(*only);
                    let branch = branches[only].to_vec();
                    self.costs.splice(cost_index..=cost_index, branch);
                    self.next_question(state)
                }
                _ => Ok(Some(Question::Branch {
                    cost_index,
                    options,
                })),
            };
        }
        // Evidence is any number of cards too, but there it's what they're worth that counts.
        let uses_x = |c: &CostDef| costs::cost_uses_x(c) && evidence(c).is_none();
        if self.x.is_none() {
            let max = match self.costs.iter().any(uses_x) {
                true => self.max_x(state),
                false => 0,
            };
            if max > 0 {
                let min = self.least_x as i32;
                return Ok(Some(Question::X { min, max }));
            }
            self.x = Some(0);
        }
        for (cost_index, cost) in self.costs.iter().enumerate() {
            if self.chosen.iter().any(|(i, _)| *i == cost_index) {
                continue;
            }
            let asked = costs::non_mana_cost_candidates_in_list_with_ctx_cached(
                state,
                self.payer,
                self.source,
                cost,
                &self.costs,
                self.x,
                CostListSelfContext::default(),
                state.evaluate_board(),
            );
            let Some((kind, mut candidates, mut min, mut max)) = asked else {
                continue;
            };
            let worth = evidence(cost);
            if worth.is_some() {
                (min, max) = (1, 1);
            }
            // Something can get a counter twice, but it can't be sacrificed twice.
            if !matches!(cost, CostDef::PutCounters { .. }) {
                candidates.retain(|id| !self.chosen.iter().any(|(_, ids)| ids.contains(id)));
            }
            if max == 0 {
                continue;
            }
            if candidates.len() <= usize::from(min) && worth.is_none() {
                // There's nothing else.
                self.chosen.push((cost_index, candidates));
                continue;
            }
            return Ok(Some(Question::Objects {
                cost_index,
                kind,
                candidates,
                min,
                max,
                picked: Vec::new(),
                worth,
            }));
        }
        Ok(None)
    }

    /// The largest X there's enough of everything for.
    fn max_x(&self, state: &GameState) -> i32 {
        let cache = state.evaluate_board();
        let things =
            costs::max_x_for_cost_list_cached(state, self.payer, self.source, &self.costs, cache);
        if !self.costs.iter().any(has_x_mana) {
            return if things == i32::MAX { 0 } else { things };
        }
        let can = |x: i32| self.can_pay(state, &self.costs, x as u32);
        (1..=things.min(500))
            .take_while(|&x| can(x))
            .last()
            .unwrap_or(0)
    }

    /// Takes what everything was chosen for. What it's tapped for comes first (CR 118.3): a creature
    /// can't be tapped for its own ability twice, or be gone before.
    pub(crate) fn pay(self, state: &mut GameState) -> Result<Paid, EngineError> {
        let (payer, source) = (self.payer, self.source);
        let mut paid = Paid {
            x: self.x.unwrap_or(0),
            ..Paid::default()
        };
        let gone = self.chosen.iter().flat_map(|(_, ids)| ids);
        paid.gone = gone
            .filter_map(|&id| crate::picture::remembered(state, id))
            .collect();
        for cost in &self.costs {
            match cost {
                CostDef::TapSelf => tap_for_it(state, source, payer, true)?,
                CostDef::UntapSelf { .. } => untap_for_it(state, source, payer)?,
                CostDef::Mana { cost, .. } => {
                    let cost = with_x(cost, paid.x);
                    let ctx = self.spending(state);
                    if self.taps_for_mana {
                        crate::auto_tap::pay_or_tap(state, payer, &cost, &ctx)?;
                    } else {
                        mana::deduct_mana_for_context(state, payer, &cost, &ctx, &[])?;
                    }
                }
                _ => {}
            }
        }
        for (cost_index, cost) in self.costs.iter().enumerate() {
            match cost {
                CostDef::TapSelf | CostDef::UntapSelf { .. } | CostDef::Mana { .. } => {}
                CostDef::PayLife {
                    amount,
                    half_life_rounded_up,
                } => {
                    let life = state.player(payer).map_or(0, |p| p.life).max(0);
                    let n = if *half_life_rounded_up {
                        (life + 1) / 2
                    } else {
                        let cache = state.evaluate_board();
                        let mut ctx = EvalContext::for_source(payer, source)
                            .with_board(BoardView::Cached(cache));
                        ctx.x_value = Some(paid.x);
                        evaluate_amount(state, amount, &ctx).max(0)
                    };
                    lose_for_it(state, payer, n);
                    paid.life = paid.life.saturating_add(n as u32);
                }
                other => {
                    let with = self.chosen.iter().find(|(i, _)| *i == cost_index);
                    // One that waits for a replacement effect is done all the same: the question
                    // is what becomes of the thing, not whether it was paid.
                    costs::execute_non_mana_cost_step(
                        state,
                        payer,
                        source,
                        other,
                        with.map_or(&[], |(_, ids)| ids),
                        Some(paid.x),
                        None,
                    )?;
                }
            }
        }
        Ok(paid)
    }
}

fn has_x_mana(cost: &CostDef) -> bool {
    matches!(cost, CostDef::Mana { cost, .. } if cost.x_count > 0)
}

fn with_x(cost: &ManaCost, x: u32) -> ManaCost {
    let mut cost = cost.clone();
    cost.generic = cost
        .generic
        .saturating_add(x.saturating_mul(u32::from(cost.x_count)));
    cost.x_count = 0;
    cost
}

fn tap_for_it(
    state: &mut GameState,
    object: ObjectId,
    payer: PlayerId,
    tap: bool,
) -> Result<(), EngineError> {
    let ready = |o: &crate::state::GameObject| {
        o.zone == Zone::Battlefield && o.flags.contains(ObjectFlags::TAPPED) != tap
    };
    if !state.object(object).is_some_and(ready) {
        return Err(EngineError::IllegalAction(
            "it can't be tapped for it".into(),
        ));
    }
    if let Some(obj) = state.object_mut(object) {
        obj.flags.set(ObjectFlags::TAPPED, tap);
    }
    state.mark_dirty(DirtyMask::TAPPED);
    emit_event(
        state,
        AtomicEventKind::TapStateChanged {
            object,
            now_tapped: tap,
            actor: Some(payer),
        },
    );
    Ok(())
}

fn untap_for_it(
    state: &mut GameState,
    object: ObjectId,
    payer: PlayerId,
) -> Result<(), EngineError> {
    match crate::replace::resolve_untap(state, object)? {
        crate::replace::ReplacementResult::Resolved(out) if !out.mods.skipped => {
            tap_for_it(state, object, payer, false)
        }
        _ => Ok(()),
    }
}

fn lose_for_it(state: &mut GameState, payer: PlayerId, n: i32) {
    if let Some(p) = state.player_mut(payer) {
        p.life -= n;
    }
    state.mark_dirty(DirtyMask::LIFE);
    if n > 0 {
        emit_event(
            state,
            AtomicEventKind::LifeChange {
                player: payer,
                delta: -n,
            },
        );
    }
}

fn ask(
    state: &mut GameState,
    payment: Payment,
    question: Question,
    after: After,
) -> (u32, PlayerId) {
    let back = (state.decision().clone(), state.priority_player());
    ask_and_return_to(state, payment, question, after, back)
}

fn ask_and_return_to(
    state: &mut GameState,
    payment: Payment,
    question: Question,
    after: After,
    (resume_decision, resume_priority_player): (DecisionState, PlayerId),
) -> (u32, PlayerId) {
    let prompt_id = state.allocate_prompt_id();
    let request = question.request(prompt_id);
    let chooser = payment.payer;
    state.set_pending_prompt(Some(PendingPromptContext {
        prompt_id,
        chooser,
        request: request.clone(),
        owner: PromptOwner::Payment(Box::new(PaymentPrompt {
            payment,
            question,
            after,
            resume_decision,
            resume_priority_player,
        })),
    }));
    state.set_decision(DecisionState::Prompt { request });
    state.set_priority_player(chooser);
    (prompt_id, chooser)
}

/// Takes an answer, and asks the next thing. When all is said, paying and what it was for are the
/// caller's.
pub(crate) fn answer(
    state: &mut GameState,
    actor: PlayerId,
    prompt_id: u32,
    answer: ChoiceAnswer,
) -> Result<(After, Outcome), EngineError> {
    let wrong = || EngineError::IllegalAction("that doesn't answer what was asked".into());
    let pending = state.pending_prompt().ok_or_else(wrong)?;
    let PromptOwner::Payment(prompt) = &pending.owner else {
        return Err(wrong());
    };
    if pending.prompt_id != prompt_id || pending.chooser != actor {
        return Err(wrong());
    }
    let prompt = (**prompt).clone();
    let back = (prompt.resume_decision, prompt.resume_priority_player);
    let (mut payment, after) = (prompt.payment, prompt.after);
    if let Some(question) = payment.hear(state, prompt.question, answer)? {
        let (prompt_id, chooser) = ask_and_return_to(state, payment, question, after.clone(), back);
        return Ok((after, Outcome::Asks { prompt_id, chooser }));
    }
    state.take_pending_prompt();
    state.set_decision(back.0);
    state.set_priority_player(back.1);
    let outcome = payment.go_on(state, after.clone())?;
    Ok((after, outcome))
}
