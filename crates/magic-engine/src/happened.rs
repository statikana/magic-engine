//! What an action did, kept for a game log. [`MatchSession`](crate::MatchSession) clears its events
//! after every action, and the objects they speak of are often gone by then (a creature that died is
//! another object in the graveyard). So while the session is [watched](crate::MatchSession::watch),
//! each action leaves one [`Happened`]: its events, plus the names behind their ids and who may
//! know them.

use smallvec::SmallVec;

use crate::action::{Action, AttackTarget, TargetRef};
use crate::eval::{EvalContext, object_name_in_ctx};
use crate::events::{AtomicEvent, AtomicEventKind};
use crate::id::{ObjectId, PlayerId, StackItemId};
use crate::stack::recheck_targets;
use crate::state::{GameState, LkiSnapshot, StackEntry, StackEntryKind};
use crate::targets::TargetRevalidation;
use crate::triggers::trigger_intervening_if_holds_on_resolution;
use crate::zones::is_known_to;
use magic_ir::{GamePhase, Zone};

/// A card or token an event is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    /// Who may know which card it is. Everyone, for anything that's face up in a public zone.
    pub known_to: SmallVec<[PlayerId; 4]>,
    pub public: bool,
    pub face_down: bool,
}

impl Named {
    /// `None` is someone who only watches.
    pub fn is_known_to(&self, viewer: Option<PlayerId>) -> bool {
        self.public || viewer.is_some_and(|v| self.known_to.contains(&v))
    }
}

/// A spell or ability on the stack. `object` is the spell itself, or where the ability comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnStack {
    pub id: StackItemId,
    pub object: ObjectId,
    pub is_spell: bool,
    pub controller: PlayerId,
    /// What was chosen for X; 0 without one.
    pub x: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Resolves,
    /// CR 608.2b
    NoLegalTargets,
    /// CR 603.4
    ConditionNotMet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Happened {
    pub actor: PlayerId,
    pub action: Action,
    /// The players were still deciding which opening hands to keep.
    pub mulligan: bool,
    /// Turn and step before the action, and the turn after it.
    pub turn: u32,
    pub phase: GamePhase,
    pub turn_after: u32,
    /// What this action, the last pass, let resolve.
    pub resolved: Option<(OnStack, Resolution)>,
    pub events: Vec<AtomicEvent>,
    /// Triggered abilities this put on the stack.
    pub triggered: Vec<OnStack>,
    /// Everything that was on the stack before or after.
    pub stack: Vec<OnStack>,
    /// Life totals after the action, by seat.
    pub life: Vec<i32>,
    pub names: Vec<(ObjectId, Named)>,
}

impl Happened {
    pub fn named(&self, id: ObjectId) -> Option<&Named> {
        self.names.iter().find(|(o, _)| *o == id).map(|(_, n)| n)
    }

    pub fn on_stack(&self, id: StackItemId) -> Option<&OnStack> {
        self.stack.iter().find(|s| s.id == id)
    }
}

/// What has to be looked up before the action, because it's gone or changed after.
pub(crate) struct Before {
    mulligan: bool,
    turn: u32,
    phase: GamePhase,
    resolved: Option<(OnStack, Resolution)>,
    stack: Vec<OnStack>,
    names: Vec<(ObjectId, Named)>,
    /// What a player who loses takes along leaves no other trace (CR 800.4a).
    battlefield: Vec<(ObjectId, Named)>,
}

fn on_stack(e: &StackEntry) -> OnStack {
    let (object, is_spell) = match e.kind {
        StackEntryKind::Spell { object } => (object, true),
        StackEntryKind::Activated { source, .. } | StackEntryKind::Triggered { source, .. } => {
            (source, false)
        }
    };
    OnStack {
        id: e.id,
        object,
        is_spell,
        controller: e.controller,
        x: e.x_value,
    }
}

fn resolution(state: &GameState, e: &StackEntry) -> Resolution {
    if e.choices.resolution_started {
        return Resolution::Resolves;
    }
    if matches!(e.kind, StackEntryKind::Triggered { .. })
        && !trigger_intervening_if_holds_on_resolution(state, e.id)
    {
        return Resolution::ConditionNotMet;
    }
    // Bestow and mutate become plain creature spells instead.
    if !e.targets.is_empty()
        && !e.choices.bestowed
        && !e.choices.mutating
        && matches!(recheck_targets(state, e).2, TargetRevalidation::AllIllegal)
    {
        return Resolution::NoLegalTargets;
    }
    Resolution::Resolves
}

fn live(state: &GameState, id: ObjectId) -> Option<Named> {
    let obj = state.object(id)?;
    let known_to: SmallVec<[PlayerId; 4]> = state
        .players()
        .iter()
        .map(|p| p.id)
        .filter(|&p| is_known_to(state, id, p))
        .collect();
    let mut name = object_name_in_ctx(state, id, &EvalContext::new(obj.controller));
    if name.is_empty()
        && let Some(def) = state.db().get(obj.card_def)
    {
        name = def.name.clone();
    }
    (!name.is_empty()).then(|| Named {
        name,
        public: known_to.len() == state.players().len(),
        known_to,
        face_down: obj.is_face_down(),
    })
}

fn last_known(state: &GameState, lki: &LkiSnapshot) -> Option<Named> {
    let public = !lki.face_down && !matches!(lki.last_zone, Zone::Hand | Zone::Library);
    let known_to = match lki.last_zone {
        _ if public => SmallVec::new(),
        Zone::Hand => SmallVec::from_slice(&[lki.owner]),
        Zone::Battlefield | Zone::Stack => SmallVec::from_slice(&[lki.controller]),
        // Face down in exile: not always even for whoever owns it.
        _ => SmallVec::new(),
    };
    let name = if lki.name.is_empty() {
        state.db().get(lki.card_def)?.name.clone()
    } else {
        lki.name.clone()
    };
    Some(Named {
        name,
        known_to,
        public,
        face_down: lki.face_down,
    })
}

fn stack_name(state: &GameState, e: &StackEntry) -> Option<(ObjectId, Named)> {
    let object = on_stack(e).object;
    let named = live(state, object)
        .or_else(|| state.lki(object).and_then(|lki| last_known(state, lki)))
        .or_else(|| match &e.kind {
            StackEntryKind::Spell { .. } => None,
            StackEntryKind::Activated { lki, .. } | StackEntryKind::Triggered { lki, .. } => {
                last_known(state, lki)
            }
        })?;
    Some((object, named))
}

/// `last_pass`: the action is a pass after which everyone has passed.
pub(crate) fn before(state: &GameState, last_pass: bool) -> Before {
    let top = state.stack_entries().last().filter(|_| last_pass);
    Before {
        mulligan: matches!(state.decision(), crate::action::DecisionState::Mulligan),
        turn: state.turn_number(),
        phase: state.phase(),
        resolved: top.map(|e| (on_stack(e), resolution(state, e))),
        stack: state.stack_entries().iter().map(on_stack).collect(),
        names: state
            .stack_entries()
            .iter()
            .filter_map(|e| stack_name(state, e))
            .collect(),
        battlefield: state
            .players()
            .iter()
            .flat_map(|p| &p.battlefield)
            .filter_map(|&id| Some((id, live(state, id)?)))
            .collect(),
    }
}

fn mentions(kind: &AtomicEventKind, out: &mut Vec<ObjectId>) {
    use AtomicEventKind as K;
    let target = |t: &TargetRef, out: &mut Vec<ObjectId>| {
        if let TargetRef::Object { id } = *t {
            out.push(id);
        }
    };
    match kind {
        K::ZoneChange { object, new_id, .. } => {
            out.push(*object);
            out.extend(*new_id);
        }
        K::Cast {
            object, targets, ..
        } => {
            out.push(*object);
            targets.iter().for_each(|t| target(t, out));
        }
        K::SpellCountered { by_source, .. } => out.extend(*by_source),
        K::AttackDeclared { attackers, .. } => {
            for a in attackers {
                out.push(a.attacker);
                if let AttackTarget::Planeswalker { id } | AttackTarget::Battle { id } = a.target {
                    out.push(id);
                }
            }
        }
        K::BlockersDeclared { blocks, .. } => {
            out.extend(blocks.iter().flat_map(|b| [b.blocker, b.attacker]));
        }
        K::DamageDealt {
            source, target: t, ..
        } => {
            out.extend(*source);
            target(t, out);
        }
        K::BecomesTarget { target: t, .. } => target(t, out),
        K::AttachmentChanged {
            attachment, host, ..
        } => out.extend([*attachment, *host]),
        K::BecomesCrewed {
            vehicle, crewed_by, ..
        } => {
            out.push(*vehicle);
            out.extend(crewed_by);
        }
        K::BecomesSaddled {
            mount, saddled_by, ..
        } => {
            out.push(*mount);
            out.extend(saddled_by);
        }
        K::AbilityActivated { source: object, .. }
        | K::SpellCopied { object, .. }
        | K::CounterChanged { object, .. }
        | K::DrawCard { object, .. }
        | K::Discard { object, .. }
        | K::LandPlayed { object, .. }
        | K::Transformed { object, .. }
        | K::TurnedFaceUp { object, .. }
        | K::PhasedIn { object, .. }
        | K::TokenCreated { object, .. }
        | K::Sacrificed { object, .. }
        | K::Explore { object, .. }
        | K::Connive { object, .. }
        | K::Exerted { object, .. }
        | K::BecameMonstrous { object, .. }
        | K::ClassLevelGained { object, .. }
        | K::CaseSolved { object, .. }
        | K::BecameRenowned { object, .. }
        | K::DoorUnlocked { object, .. }
        | K::Mutates { object, .. }
        | K::Foretell { object, .. }
        | K::Plot { object, .. } => out.push(*object),
        K::RingTempted {
            ring_bearer: Some(object),
            ..
        }
        | K::Discover {
            hit_object: Some(object),
            ..
        } => out.push(*object),
        _ => {}
    }
}

/// Call before the events and the last known information are cleared.
pub(crate) fn after(state: &GameState, actor: PlayerId, action: &Action, was: Before) -> Happened {
    let events = state.event_log().to_vec();
    let mut names = was.names;
    let mut known = |id: ObjectId, named: Option<Named>| {
        if let Some(n) = named
            && !names.iter().any(|(o, _)| *o == id)
        {
            names.push((id, n));
        }
    };
    for ev in &events {
        // As it last was where it left, or as it was countered or sacrificed.
        match &ev.kind {
            AtomicEventKind::ZoneChange {
                object,
                lki: Some(lki),
                ..
            }
            | AtomicEventKind::Sacrificed { object, lki, .. } => {
                known(*object, last_known(state, lki))
            }
            AtomicEventKind::SpellCountered { countered_lki, .. } => {
                known(countered_lki.object_id, last_known(state, countered_lki));
            }
            _ => {}
        }
    }
    let mut ids = Vec::new();
    for ev in &events {
        mentions(&ev.kind, &mut ids);
    }
    for id in ids {
        known(
            id,
            live(state, id)
                .or_else(|| state.lki(id).and_then(|lki| last_known(state, lki)))
                .or_else(|| {
                    let there = was.battlefield.iter().find(|(o, _)| *o == id);
                    there.map(|(_, n)| n.clone())
                }),
        );
    }
    for e in state.stack_entries() {
        if let Some((id, n)) = stack_name(state, e) {
            known(id, Some(n));
        }
    }
    // A card that moved is a new object. Whoever knows one knows the other.
    let moves = events.iter().filter_map(|e| match e.kind {
        AtomicEventKind::ZoneChange {
            object,
            new_id: Some(new_id),
            ..
        } => Some((object, new_id)),
        _ => None,
    });
    for (old, new) in moves {
        let find = |id| names.iter().find(|(o, _)| *o == id).map(|(_, n)| n.clone());
        match (find(old), find(new)) {
            (None, Some(n)) => names.push((old, n)),
            (Some(n), None) => names.push((new, n)),
            _ => {}
        }
    }

    let mut stack = was.stack;
    let mut triggered = Vec::new();
    for e in state.stack_entries() {
        if stack.iter().any(|s| s.id == e.id) {
            continue;
        }
        let item = on_stack(e);
        if matches!(e.kind, StackEntryKind::Triggered { .. }) {
            triggered.push(item.clone());
        }
        stack.push(item);
    }
    Happened {
        actor,
        action: action.clone(),
        mulligan: was.mulligan,
        turn: was.turn,
        phase: was.phase,
        turn_after: state.turn_number(),
        resolved: was.resolved,
        events,
        triggered,
        stack,
        life: state.players().iter().map(|p| p.life).collect(),
        names,
    }
}
