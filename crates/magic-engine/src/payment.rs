//! Paying a list of costs outside of casting: for a mana ability, for "you may sacrifice a creature.
//! If you do ...", for "unless they discard a card". Everything there is to choose is asked first,
//! one question after another. Then all of it is paid. Nothing is chosen for the player.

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
}

/// What the player is being asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Question {
    X {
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

/// What it was for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum After {
    ManaAbility {
        ability_index: u16,
        color: Option<magic_ir::ManaColor>,
        bundle: Option<usize>,
    },
    /// The step that is resolving: what's optional in it, or its "unless".
    Optional {
        is_unless: bool,
    },
    Unless,
    TurnFaceUp,
    Plot,
}

impl After {
    /// Whether something on the stack is waiting for it.
    pub(crate) fn is_resolving(&self) -> bool {
        matches!(self, After::Optional { .. } | After::Unless)
    }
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

    fn can_pay(&self, state: &GameState, costs: &[CostDef], x: u32) -> bool {
        let ctx = self.spending(state);
        crate::effects::vm::can_pay_cost_list_with(state, self.source, costs, x, &ctx)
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

    fn next_question(&mut self, state: &GameState) -> Result<Option<Question>, EngineError> {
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
                return Ok(Some(Question::X { max }));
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
            candidates.retain(|id| !self.chosen.iter().any(|(_, ids)| ids.contains(id)));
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
            .filter_map(|&id| crate::effects::vm::snapshot_for_binding(state, id))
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
    let request = match &question {
        Question::X { max } => ChoiceRequest::ChooseNumber {
            prompt_id,
            min: 0,
            max: *max,
        },
        Question::Branch { options, .. } => ChoiceRequest::ChooseMode {
            prompt_id,
            option_count: options.len() as u16,
            min: 1,
            max: 1,
        },
        Question::Objects {
            candidates,
            min,
            max,
            picked,
            ..
        } => ChoiceRequest::ChooseObjects {
            prompt_id,
            candidates: candidates
                .iter()
                .filter(|id| !picked.contains(id))
                .copied()
                .collect(),
            min: *min,
            max: *max,
        },
    };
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
) -> Result<(PaymentPrompt, Outcome), EngineError> {
    let wrong = || EngineError::IllegalAction("that doesn't answer what was asked".into());
    let pending = state.pending_prompt().ok_or_else(wrong)?;
    let PromptOwner::Payment(prompt) = &pending.owner else {
        return Err(wrong());
    };
    if pending.prompt_id != prompt_id || pending.chooser != actor {
        return Err(wrong());
    }
    let mut prompt = (**prompt).clone();
    let back = (
        prompt.resume_decision.clone(),
        prompt.resume_priority_player,
    );
    match (&mut prompt.question, answer) {
        (Question::X { max }, ChoiceAnswer::PickNumber { value })
            if (0..=*max).contains(&value) =>
        {
            prompt.payment.x = Some(value as u32);
        }
        (
            Question::Branch {
                cost_index,
                options,
            },
            ChoiceAnswer::PickMode { index },
        ) => {
            let which = usize::from(*options.get(usize::from(index)).ok_or_else(wrong)?);
            let at = *cost_index;
            let branch = match &prompt.payment.costs[at] {
                CostDef::Choice { options, .. } => options[which].clone(),
                CostDef::Optional { cost } if which == 0 => cost.clone(),
                _ => Vec::new(),
            };
            prompt.payment.costs.splice(at..=at, branch);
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
            answer,
        ) => {
            let done = match answer {
                ChoiceAnswer::PickObject { id }
                    if candidates.contains(&id) && !picked.contains(&id) =>
                {
                    picked.push(id);
                    let all = picked.len() == candidates.len();
                    match *worth {
                        Some(n) => {
                            let p = &prompt.payment;
                            let ctx = EvalContext::for_source(p.payer, p.source);
                            let value = |&id: &ObjectId| object_mana_value(state, id, &ctx);
                            all || picked.iter().map(value).sum::<u32>() >= n
                        }
                        None => all || picked.len() >= usize::from(*max),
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
                let again = prompt.clone();
                let (prompt_id, chooser) =
                    ask_and_return_to(state, again.payment, again.question, again.after, back);
                return Ok((prompt, Outcome::Asks { prompt_id, chooser }));
            }
            let chosen = (*cost_index, std::mem::take(picked));
            prompt.payment.chosen.push(chosen);
        }
        _ => return Err(wrong()),
    }
    state.take_pending_prompt();
    state.set_decision(back.0);
    state.set_priority_player(back.1);
    let outcome = prompt.payment.clone().go_on(state, prompt.after.clone())?;
    Ok((prompt, outcome))
}
