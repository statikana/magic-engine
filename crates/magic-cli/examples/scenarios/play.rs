//! Goes through a scenario. Each player's moves happen in order, one whenever that player has
//! priority in the step they're for. Every other decision is tried each way, what the script hints
//! at first.

use std::sync::Arc;
use std::time::{Duration, Instant};

use magic_engine::ask::Kind;
use magic_engine::legality::{enumerate_cast_options, resolve_activated_abilities};
use magic_engine::state::{
    CastingPromptKind, EtbInteractiveStep, PendingReplacementPrompt, PromptOwner, StackEntryKind,
};
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, ChoiceRequest, DecisionState, GameState, MatchSession,
    ObjectId, PlayerId, TargetRef,
};
use magic_ir::{AbilityDef, CardDatabase, GamePhase, ManaColor, Zone};

use crate::script::{Expect, Hints, Scenario, What};
use crate::table::{is_called, names, plain, seat, set_up, target_is, wrong};

/// Past this many decisions it's given up.
const MOST: usize = 6000;
const LONGEST: Duration = Duration::from_secs(4);

/// One way through, as far as it has come.
#[derive(Clone)]
struct Way {
    game: MatchSession,
    /// Which of the moves have been made.
    done: Vec<bool>,
    stage: usize,
    hints: Vec<Hints>,
    /// What the move that's being made aims at.
    aims: Vec<String>,
    wrong: Vec<String>,
    told: Vec<String>,
    steps: usize,
}

pub fn check(db: &Arc<CardDatabase>, s: &Scenario) -> (&'static str, String, Vec<String>) {
    if s.moves
        .iter()
        .any(|m| matches!(m.what, What::Counters {} | What::Concede {}))
    {
        return ("not played", "something we can't do by hand".into(), vec![]);
    }
    let game = match set_up(db, s) {
        Ok(game) => game,
        Err((why, what)) => return (why, what, vec![]),
    };
    let player = |i: u8| s.hints.get(&char::from(b'A' + i).to_string()).cloned();
    let mut ways = vec![Way {
        game,
        done: vec![false; s.moves.len()],
        stage: 0,
        hints: (0..s.players)
            .map(|i| player(i).unwrap_or_default())
            .collect(),
        aims: vec![],
        wrong: vec![],
        told: vec![],
        steps: 0,
    }];
    let mut best: Option<Way> = None;
    let (mut tried, began) = (0, Instant::now());
    while let Some(way) = ways.pop() {
        tried += 1;
        if tried > MOST || began.elapsed() > LONGEST {
            break;
        }
        match go_on(s, way) {
            // The likeliest is on top.
            Next::Ways(mut more) => {
                more.reverse();
                ways.extend(more);
            }
            Next::End(way) => {
                if way.wrong.is_empty() {
                    return ("same", String::new(), way.told);
                }
                if best
                    .as_ref()
                    .is_none_or(|b| way.wrong.len() < b.wrong.len())
                {
                    best = Some(*way);
                }
            }
            Next::Dead(why) if why == "by hand" => return ("by hand", String::new(), vec![]),
            Next::Dead(_) => {}
        }
    }
    let given_up = !ways.is_empty();
    match best {
        Some(b) if given_up => ("too many ways", b.wrong.join("; "), b.told),
        Some(b) => ("DIFFERENT", b.wrong.join("; "), b.told),
        None if given_up => ("too many ways", String::new(), vec![]),
        None => ("no way through", String::new(), vec![]),
    }
}

enum Next {
    Ways(Vec<Way>),
    End(Box<Way>),
    Dead(String),
}

const ORDER: [GamePhase; 13] = [
    GamePhase::Untap,
    GamePhase::Upkeep,
    GamePhase::Draw,
    GamePhase::Main1,
    GamePhase::BeginCombat,
    GamePhase::DeclareAttackers,
    GamePhase::DeclareBlockers,
    GamePhase::FirstStrikeDamage,
    GamePhase::CombatDamage,
    GamePhase::EndCombat,
    GamePhase::Main2,
    GamePhase::EndStep,
    GamePhase::Cleanup,
];

fn when(turn: u32, step: GamePhase) -> (u32, usize) {
    (turn, ORDER.iter().position(|p| *p == step).unwrap_or(0))
}

fn now(state: &GameState) -> (u32, usize) {
    when(state.turn_number(), state.phase())
}

impl Way {
    fn state(&self) -> &GameState {
        self.game.state()
    }

    fn expect(&mut self, all: &[Expect]) {
        for e in all {
            if let Some(w) = wrong(&self.game, e).filter(|w| !w.is_empty()) {
                self.wrong.push(w);
            }
        }
    }

    /// The stage that ends now, and what's left of the script if it was the last.
    fn end_stage(&mut self, s: &Scenario) -> bool {
        self.told.push(format!(
            "-- {:?} of turn {} is over",
            self.state().phase(),
            self.state().turn_number()
        ));
        self.expect(&s.stages[self.stage].expect);
        self.stage += 1;
        if self.stage < s.stages.len() {
            return false;
        }
        for (m, _) in s.moves.iter().zip(&self.done).filter(|(_, done)| !**done) {
            if !matches!(m.what, What::Wait { .. }) {
                self.wrong
                    .push(format!("never came to: {} {:?}", m.who, m.what));
            }
        }
        true
    }

    fn act(&self, a: &Action) -> Option<Self> {
        let who = self.game.current_actor()?;
        let mut next = self.clone();
        next.game.apply_action(who, a.clone()).ok()?;
        next.steps += 1;
        if !matches!(a, Action::PassPriority) {
            next.told.push(format!(
                "{} {}",
                char::from(b'A' + who.0),
                told(self.state(), a)
            ));
        }
        Some(next)
    }
}

/// A move in words, for whoever looks at one scenario.
fn told(state: &GameState, a: &Action) -> String {
    let name = |id: &ObjectId| magic_engine::world::name(state, *id);
    match a {
        Action::BeginCast { object, .. } => format!("casts {}", name(object)),
        Action::BeginActivate {
            object,
            ability_index,
        } => format!("uses {} {ability_index}", name(object)),
        Action::PlayLand { object, .. } => format!("plays {}", name(object)),
        Action::TapMana { object, .. } => format!("taps {}", name(object)),
        Action::SelectTarget {
            target: TargetRef::Object { id },
        } => format!("targets {}", name(id)),
        Action::AssignAttacker { attacker, .. } => format!("attacks with {}", name(attacker)),
        Action::AssignBlocker { blocker, attacker } => {
            format!("blocks {} with {}", name(attacker), name(blocker))
        }
        Action::Answer {
            answer: ChoiceAnswer::PickObject { id },
            ..
        } => format!("picks {}", name(id)),
        Action::Answer { answer, .. } => format!("{answer:?}"),
        other => format!("{other:?}"),
    }
}

fn go_on(s: &Scenario, mut way: Way) -> Next {
    loop {
        if way.steps > 1500 {
            return Next::Dead("it never ends".into());
        }
        let Some(stage) = s.stages.get(way.stage) else {
            return Next::End(Box::new(way));
        };
        let until = when(stage.turn, stage.step);
        if matches!(way.state().decision(), DecisionState::GameOver { .. }) {
            while way.stage < s.stages.len() {
                way.end_stage(s);
            }
            // Whatever was to come after it doesn't matter.
            way.wrong.retain(|w| !w.starts_with("never came to"));
            return Next::End(Box::new(way));
        }
        // A step nobody gets priority in.
        if now(way.state()) > until {
            if way.end_stage(s) {
                return Next::End(Box::new(way));
            }
            continue;
        }
        let Some(who) = way.game.current_actor() else {
            return Next::Dead("nobody can move".into());
        };
        let legal: Vec<Action> = way
            .game
            .legal_actions(who)
            .into_iter()
            .filter(|a| !matches!(a, Action::Concede | Action::CancelCast))
            .collect();
        match way.state().decision().clone() {
            DecisionState::Priority => match priority(s, &mut way, who, &legal, until) {
                Some(next) => return next,
                None => continue,
            },
            DecisionState::DeclareAttackers => return declare(s, way, who, &legal, true),
            DecisionState::DeclareBlockers => return declare(s, way, who, &legal, false),
            DecisionState::CastingSequence => return casting(way, who, &legal),
            DecisionState::Prompt { request } => return asked(way, who, &legal, &request),
            _ => return each(&way, &legal),
        }
    }
}

/// All of these, in this order.
fn each(way: &Way, actions: &[Action]) -> Next {
    Next::Ways(actions.iter().filter_map(|a| way.act(a)).collect())
}

/// The next move of whoever has priority, or passing. `None`: look again.
fn priority(
    s: &Scenario,
    way: &mut Way,
    who: PlayerId,
    legal: &[Action],
    until: (u32, usize),
) -> Option<Next> {
    let here = now(way.state());
    let theirs = |(i, m): &(usize, &crate::script::Move)| {
        !way.done[*i] && seat(&m.who) == who && when(m.turn, m.step) == here
    };
    let next = s
        .moves
        .iter()
        .enumerate()
        .filter(|(_, m)| !matches!(m.what, What::Attack { .. } | What::Block { .. }))
        .find(theirs);
    let quiet = way.state().stack().is_empty();
    if let Some((i, m)) = next {
        match &m.what {
            What::Wait { .. } if quiet => {
                way.done[i] = true;
                return None;
            }
            What::Wait { one } => {
                way.done[i] = *one;
                return Some(each(way, &[Action::PassPriority]));
            }
            What::Check { expect } => {
                way.done[i] = true;
                let mut expect = expect.clone();
                // XMage's `checkExileCount` doesn't ask whose card it is.
                if let Expect::Count { zone, who, .. } = &mut expect
                    && zone == "exile"
                {
                    *who = None;
                }
                way.expect(&[expect]);
                return None;
            }
            What::Cast {
                stack: Some(on), ..
            }
            | What::Use {
                stack: Some(on), ..
            } if on_the_stack(way.state(), &on.spell) != on.there => {
                // Not yet.
            }
            _ => {
                let (can, aims) = matching(way, who, legal, &m.what);
                let mut ways: Vec<Way> = can.iter().filter_map(|a| way.act(a)).collect();
                for w in &mut ways {
                    w.done[i] = true;
                    w.aims = aims.clone();
                }
                if ways.is_empty() && matches!(m.what, What::Mana { .. }) {
                    // "{1}, {T}: Add {U}{R}" takes some mana first.
                    let taps = |a: &&Action| matches!(a, Action::TapMana { .. });
                    let taps: Vec<Action> = legal.iter().filter(taps).cloned().collect();
                    if !taps.is_empty() {
                        return Some(each(way, &distinct(way.state(), taps)));
                    }
                }
                if ways.is_empty() {
                    let all: Vec<String> = legal.iter().map(|a| told(way.state(), a)).collect();
                    way.told.push(format!("could: {}", all.join(", ")));
                    way.wrong.push(format!("{} can't {:?} here", m.who, m.what));
                    return Some(Next::End(Box::new(way.clone())));
                }
                return Some(Next::Ways(ways));
            }
        }
    }
    // Whether this step ends with it.
    let passed = way.act(&Action::PassPriority)?;
    if here == until && quiet && now(passed.state()) != here {
        if way.end_stage(s) {
            return Some(Next::End(Box::new(way.clone())));
        }
        return None;
    }
    *way = passed;
    None
}

/// Whether a spell with this name or an ability with these words waits to resolve.
fn on_the_stack(state: &GameState, text: &str) -> bool {
    let db = state.db();
    let name = text.strip_prefix("Cast ").unwrap_or(text);
    state.stack_entries().iter().any(|e| {
        let (source, triggered) = match &e.kind {
            StackEntryKind::Spell { object } => return is_called(state, *object, name),
            StackEntryKind::Activated { source, .. } => (*source, false),
            StackEntryKind::Triggered { source, .. } => (*source, true),
        };
        let called = names(state, source);
        let want = as_text(text, &called);
        let card = state.object(source).and_then(|o| db.get(o.card_def));
        let says = card
            .into_iter()
            .flat_map(|c| &c.faces)
            .flat_map(|f| &f.abilities);
        let said = says.filter_map(|a| match a {
            AbilityDef::Triggered(t) if triggered => t.text.as_deref(),
            AbilityDef::Activated(a) if !triggered => a.text.as_deref(),
            _ => None,
        });
        // The words aren't always the same, and a card that's gone or a token has none.
        let begins = ["When", "At the", "enter", "{this}", "Haunt", "Exploit"];
        let mut said = said.map(|t| as_text(t, &called));
        said.any(|t| t.contains(&want))
            || is_called(state, source, name)
            || (triggered && (begins.iter().any(|b| text.contains(b)) || !text.contains(' ')))
            || (!triggered && text.contains(':'))
    })
}

/// What this player could do that goes by this text: "Cast X", "{2}{B}, {T}:", "Equip {1}".
pub fn moves_like(game: &MatchSession, who: PlayerId, text: &str) -> Vec<Action> {
    let legal = game.legal_actions(who);
    if let Some(card) = text.strip_prefix("Cast ") {
        return casts(game, who, &legal, card);
    }
    if let Some(card) = text.strip_prefix("Play ") {
        let is = |a: &&Action| matches!(a, Action::PlayLand { object, .. } if is_called(game.state(), *object, card));
        return legal.iter().filter(is).cloned().collect();
    }
    uses(game, who, &legal, text, true)
}

/// "Akroma, Angel of Fury using Morph" is one way to cast it.
fn casts(game: &MatchSession, who: PlayerId, legal: &[Action], card: &str) -> Vec<Action> {
    let state = game.state();
    let whole = legal
        .iter()
        .any(|a| matches!(a, Action::BeginCast { object, .. } if is_called(state, *object, card)));
    let (card, how) = match [" using ", " with "]
        .iter()
        .find_map(|w| card.split_once(w))
    {
        Some((card, how)) if !whole => (card, Some(plain(how))),
        _ => (card, None),
    };
    let fused = card.strip_prefix("fused ");
    let card = fused.unwrap_or(card);
    let mut out = Vec::new();
    for a in legal {
        let Action::BeginCast {
            object, option_id, ..
        } = a
        else {
            continue;
        };
        if !is_called(state, *object, card) {
            continue;
        }
        let options = enumerate_cast_options(state, who, *object);
        let option = options.get(usize::from(*option_id));
        let way = option
            .map(|o| plain(&format!("{:?}", o.alt_kind)))
            .unwrap_or_default();
        let face = option.and_then(|o| {
            let card = state.db().get(state.object(*object)?.card_def)?;
            Some(plain(&card.faces.get(usize::from(o.face_idx))?.name))
        });
        // One half by its name is only that half.
        let half = state
            .object(*object)
            .and_then(|o| state.db().get(o.card_def));
        let mut halves = half.iter().flat_map(|c| &c.faces);
        if fused.is_none()
            && how.is_none()
            && halves.any(|f| plain(&f.name) == plain(card))
            && face.as_ref() != Some(&plain(card))
        {
            continue;
        }
        let fits = match &how {
            Some(how) => way.starts_with(how.as_str()) || way.contains(how.as_str()),
            None => fused.is_none() || option.is_some_and(|o| o.fused),
        };
        if fits {
            // The side with that name first, and the usual way before the others.
            let rank = (
                face != Some(plain(card)),
                how.is_none() && way != "none",
                *option_id,
            );
            out.push((rank, a.clone()));
        }
    }
    out.sort_by_key(|o| o.0);
    out.into_iter().map(|o| o.1).collect()
}

/// An ability as both write it: no spaces, no names, a plain minus.
fn as_text(text: &str, called: &[String]) -> String {
    let mut t = text.to_lowercase().replace(['−', '–', '—'], "-");
    for this in [
        "{this}",
        "{source}",
        "this creature",
        "this artifact",
        "this enchantment",
        "this land",
        "this permanent",
        "this equipment",
        "this card",
        "this token",
        "this vehicle",
        "this planeswalker",
    ] {
        t = t.replace(this, "~");
    }
    let mut t: String = t
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\'' && *c != ',')
        .collect();
    for name in called.iter().filter(|n| n.len() > 2) {
        t = t.replace(name.as_str(), "~");
    }
    t
}

fn uses(
    game: &MatchSession,
    who: PlayerId,
    legal: &[Action],
    text: &str,
    strict: bool,
) -> Vec<Action> {
    let state = game.state();
    let db = state.db();
    let word = plain(text.split([' ', '{', '—']).next().unwrap_or(""));
    let mut out = Vec::new();
    for a in legal {
        let rank = match a {
            Action::BeginActivate {
                object,
                ability_index,
            } => {
                let called = names(state, *object);
                let want = as_text(text, &called);
                let all = resolve_activated_abilities(state, *object);
                let Some(it) = all.iter().find(|x| x.ability_index == *ability_index) else {
                    continue;
                };
                let keyword = it
                    .ability
                    .cost_keyword
                    .and_then(|k| db.keyword_name(k))
                    .map(plain);
                let is = as_text(it.ability.text.as_deref().unwrap_or(""), &called);
                let cost = |t: &str| t.split_once(':').map(|(c, _)| c.to_string());
                if keyword.as_deref() == Some(word.as_str())
                    || (!is.is_empty() && (is.starts_with(&want) || want.starts_with(&is)))
                {
                    0
                } else if cost(&want).is_some() && cost(&want) == cost(&is) {
                    1
                } else {
                    3
                }
            }
            Action::SpecialAction { kind } => {
                let kind = plain(&format!("{kind:?}"));
                if !word.is_empty() && kind.starts_with(&word)
                    || kind.contains("turnfaceup") && text.to_lowercase().contains("turn this")
                {
                    0
                } else {
                    3
                }
            }
            Action::BeginCast {
                object, option_id, ..
            } => {
                let options = enumerate_cast_options(state, who, *object);
                let way = options
                    .get(usize::from(*option_id))
                    .map(|o| plain(&format!("{:?}", o.alt_kind)));
                if way.is_some_and(|w| !word.is_empty() && w.starts_with(&word)) {
                    0
                } else {
                    continue;
                }
            }
            Action::TapMana { object, .. } => {
                let called = names(state, *object);
                let want = as_text(text, &called);
                if want.contains(":add") && !strict {
                    2
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        out.push((rank, a.clone()));
    }
    // Only what fits best, unless nothing fits.
    let best = out.iter().map(|o| o.0).min().unwrap_or(9);
    out.retain(|o| o.0 == best && (!strict || o.0 < 3));
    out.into_iter().map(|o| o.1).collect()
}

/// The ways to make this move, and what it aims at.
fn matching(way: &Way, who: PlayerId, legal: &[Action], what: &What) -> (Vec<Action>, Vec<String>) {
    let state = way.state();
    match what {
        What::Cast { card, targets, .. } => (casts(&way.game, who, legal, card), targets.clone()),
        What::Use { text, targets, .. } => {
            let of_a_card = text.starts_with("Cast ") || text.starts_with("Play ");
            let can = match of_a_card {
                true => moves_like(&way.game, who, text),
                false => uses(&way.game, who, legal, text, false),
            };
            (can, targets.clone())
        }
        What::Land { card } => {
            let is = |a: &&Action| matches!(a, Action::PlayLand { object, .. } if is_called(state, *object, card));
            (legal.iter().filter(is).cloned().collect(), vec![])
        }
        What::Mana { text } => {
            // "{T}: Add {R}": whatever puts that in the pool.
            let made = text.split_once("Add").map_or("", |(_, m)| m);
            let colors = [
                ('W', ManaColor::W),
                ('U', ManaColor::U),
                ('B', ManaColor::B),
                ('R', ManaColor::R),
                ('G', ManaColor::G),
            ];
            let want: Vec<usize> = (0..5)
                .filter(|&i| made.contains(&format!("{{{}}}", colors[i].0)))
                .collect();
            let pool = |s: &GameState| s.player(who).map_or([0; 6], |p| p.mana_pool);
            let before = pool(state);
            let mut out = Vec::new();
            for a in legal.iter().filter(|a| matches!(a, Action::TapMana { .. })) {
                let Some(after) = way.act(a) else { continue };
                let gained: Vec<usize> = (0..6)
                    .filter(|&i| pool(after.state())[i] > before[i])
                    .collect();
                let wanted = match want.first() {
                    Some(w) => gained.contains(w) || gained.is_empty(),
                    None => true,
                };
                if wanted {
                    let Action::TapMana { object, .. } = a else {
                        continue;
                    };
                    // What says it that way first: "Sacrifice {this}".
                    let gives_up = text.contains("acrifice");
                    let stays = after
                        .state()
                        .object(*object)
                        .is_some_and(|o| o.zone == Zone::Battlefield);
                    out.push((gives_up == stays, gained.len(), a.clone()));
                }
            }
            out.sort_by_key(|o| (o.0, o.1));
            (
                distinct(state, out.into_iter().map(|o| o.2).collect()),
                vec![],
            )
        }
        _ => (vec![], vec![]),
    }
}

/// Only one of several that are the same in every way.
fn distinct(state: &GameState, actions: Vec<Action>) -> Vec<Action> {
    let mut seen = Vec::new();
    actions
        .into_iter()
        .filter(|a| {
            let id = match a {
                Action::TapMana { object, .. }
                | Action::BeginCast { object, .. }
                | Action::PlayLand { object, .. }
                | Action::BeginActivate { object, .. } => *object,
                Action::SelectTarget {
                    target: TargetRef::Object { id },
                } => *id,
                Action::Answer {
                    answer: ChoiceAnswer::PickObject { id },
                    ..
                } => *id,
                Action::AssignAttacker { attacker, .. } => *attacker,
                _ => return true,
            };
            let mut same = format!("{a:?}").replace(&format!("{id:?}"), "it");
            same += &looks(state, id);
            let new = !seen.contains(&same);
            seen.push(same);
            new
        })
        .collect()
}

fn looks(state: &GameState, id: ObjectId) -> String {
    let Some(o) = state.object(id) else {
        return format!("{id:?}");
    };
    let eval = state.evaluate_board();
    let e = eval
        .get(id)
        .map(|e| format!("{:?} {:?} {:?}", e.pt, e.controller, e.keywords));
    let on: usize = state
        .players()
        .iter()
        .flat_map(|p| p.battlefield.iter())
        .filter(|&&x| state.object(x).is_some_and(|x| x.attached_to == Some(id)))
        .count();
    let sick = o.flags.contains(magic_engine::ObjectFlags::SUMMONING_SICK);
    let tapped = o.flags.contains(magic_engine::ObjectFlags::TAPPED);
    format!(
        "{} {:?} {:?} {:?} {} {sick} {tapped} {on} {:?} {e:?}",
        magic_engine::world::name(state, id),
        o.zone,
        o.owner,
        state.counters(id),
        o.damage_marked,
        o.attached_to
    )
}

fn declare(s: &Scenario, mut way: Way, who: PlayerId, legal: &[Action], attack: bool) -> Next {
    let turn = way.state().turn_number();
    for (i, m) in s.moves.iter().enumerate() {
        if way.done[i] || seat(&m.who) != who || m.turn != turn {
            continue;
        }
        let state = way.state();
        let fits = |a: &&Action| match (&m.what, a) {
            (What::Attack { card, whom }, Action::AssignAttacker { attacker, target })
                if attack =>
            {
                is_called(state, *attacker, card)
                    && match (whom.as_deref(), target) {
                        (None, AttackTarget::Player { .. }) => true,
                        (Some(w), AttackTarget::Player { id }) => {
                            target_is(state, TargetRef::Player { id: *id }, w)
                        }
                        (
                            Some(w),
                            AttackTarget::Planeswalker { id } | AttackTarget::Battle { id },
                        ) => is_called(state, *id, w),
                        _ => false,
                    }
            }
            (What::Block { card, whom }, Action::AssignBlocker { blocker, attacker })
                if !attack =>
            {
                is_called(state, *blocker, card) && is_called(state, *attacker, whom)
            }
            _ => false,
        };
        if !matches!(
            (&m.what, attack),
            (What::Attack { .. }, true) | (What::Block { .. }, false)
        ) {
            continue;
        }
        let can: Vec<Action> = legal.iter().filter(fits).cloned().collect();
        // Of several with that name the last one that can: blockers are spread over attackers.
        let Some(next) = distinct(state, can).iter().find_map(|a| way.act(a)) else {
            // There a block that isn't allowed is dropped without a word, and an attack isn't.
            let said = format!("{} can't {:?} here", m.who, m.what);
            way.told.push(said);
            let all: Vec<String> = legal.iter().map(|a| told(way.state(), a)).collect();
            way.told.push(format!("could: {}", all.join(", ")));
            for id in crate::table::permanents(way.state(), None) {
                let seen = looks(way.state(), id);
                way.told.push(format!("there: {seen}"));
            }
            if attack {
                continue;
            }
            way.done[i] = true;
            return Next::Ways(vec![way]);
        };
        way = next;
        way.done[i] = true;
        return Next::Ways(vec![way]);
    }
    let confirm = if attack {
        Action::ConfirmAttackers
    } else {
        Action::ConfirmBlockers
    };
    // With banding they may attack together, and the script doesn't say whether they do.
    let bands = legal
        .iter()
        .filter(|a| matches!(a, Action::JoinBand { .. }));
    let mut bands = distinct(way.state(), bands.cloned().collect());
    if !bands.is_empty() {
        bands.push(confirm);
        return each(&way, &bands);
    }
    if let Some(next) = way.act(&confirm) {
        return Next::Ways(vec![next]);
    }
    // One that can't attack alone doesn't.
    let back: Vec<Action> = legal
        .iter()
        .filter(|a| matches!(a, Action::RemoveAttacker { .. }))
        .cloned()
        .collect();
    let without = back.iter().try_fold(way.clone(), |w, a| w.act(a));
    if !back.is_empty()
        && let Some(next) = without.and_then(|w| w.act(&confirm))
    {
        return Next::Ways(vec![next]);
    }
    // Something has to attack or block, and the script doesn't say so.
    let more: Vec<Action> = legal
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::AssignAttacker { .. } | Action::AssignBlocker { .. }
            )
        })
        .cloned()
        .collect();
    each(&way, &distinct(way.state(), more))
}

/// Targets, modes and payment.
fn casting(mut way: Way, who: PlayerId, legal: &[Action]) -> Next {
    if legal
        .iter()
        .any(|a| matches!(a, Action::SelectTarget { .. } | Action::DoneTargets))
    {
        let state = way.state();
        let options = distinct(state, legal.to_vec());
        let target = |a: &Action| match a {
            Action::SelectTarget { target } => Some(*target),
            _ => None,
        };
        let hint = &way.hints[usize::from(who.0)];
        let lists = [&way.aims, &hint.targets, &hint.choices];
        let said = lists.iter().enumerate().find_map(|(l, list)| {
            list.iter().enumerate().find_map(|(at, h)| {
                let h = h.split("^X=").next().unwrap_or(h);
                let a = options
                    .iter()
                    .find(|a| target(a).is_some_and(|t| target_is(state, t, h)));
                a.map(|_| (l, at, h.to_string()))
            })
        });
        let Some((list, at, name)) = said else {
            // Nothing more is named: that's all, if it can be.
            let (done, rest): (Vec<_>, Vec<_>) =
                options.into_iter().partition(|a| *a == Action::DoneTargets);
            return each(&way, &[done, rest].concat());
        };
        let (named, rest): (Vec<_>, Vec<_>) = options
            .into_iter()
            .partition(|a| target(a).is_some_and(|t| target_is(state, t, &name)));
        let unhinted = way.clone();
        match list {
            0 => drop(way.aims.remove(at)),
            1 => drop(way.hints[usize::from(who.0)].targets.remove(at)),
            _ => drop(way.hints[usize::from(who.0)].choices.remove(at)),
        }
        let mut ways: Vec<Way> = named.iter().filter_map(|a| way.act(a)).collect();
        ways.extend(rest.iter().filter_map(|a| unhinted.act(a)));
        return Next::Ways(ways);
    }
    let pays = |a: &&Action| matches!(a, Action::AutoPayMana | Action::PayFromPool);
    let aids = |a: &&Action| matches!(a, Action::SelectCostAid { .. });
    let mut first: Vec<Action> = legal.iter().filter(pays).cloned().collect();
    // What's floating is there to be used.
    first.sort_by_key(|a| !matches!(a, Action::PayFromPool));
    let mut rest: Vec<Action> = legal.iter().filter(aids).cloned().collect();
    if first.is_empty() && rest.is_empty() {
        let other = |a: &&Action| !matches!(a, Action::TapMana { .. } | Action::SpendMana { .. });
        rest = legal.iter().filter(other).cloned().collect();
        rest.sort_by_key(|a| !matches!(a, Action::DoneOptionalCosts));
    }
    first.append(&mut rest);
    each(&way, &distinct(way.state(), first))
}

/// The words of a choice among words, if it has any.
fn words(state: &GameState) -> Vec<String> {
    if let Some(q) = magic_engine::ask::open_question(state) {
        return match &q.kind {
            Kind::Word(words) => words.clone(),
            Kind::Players { of, .. } => of
                .iter()
                .map(|p| format!("Player{}", char::from(b'A' + p.0)))
                .collect(),
            Kind::OneOf(of) => of
                .iter()
                .map(|t| match t {
                    TargetRef::Object { id } => magic_engine::world::name(state, *id),
                    TargetRef::Player { id } => format!("Player{}", char::from(b'A' + id.0)),
                    TargetRef::Stack { .. } => String::new(),
                })
                .collect(),
            _ => vec![],
        };
    }
    let db = state.db();
    let color = |c: &ManaColor| {
        let name = match c {
            ManaColor::W => "White",
            ManaColor::U => "Blue",
            ManaColor::B => "Black",
            ManaColor::R => "Red",
            ManaColor::G => "Green",
            ManaColor::C => "Colorless",
        };
        name.to_string()
    };
    if let Some(PromptOwner::ManaAbility(m)) = state.pending_prompt().map(|p| &p.owner) {
        return m.single_colors.iter().map(color).collect();
    }
    let step = match state.pending_replacement().map(|r| &r.prompt_kind) {
        Some(PendingReplacementPrompt::EtbChoice { step, .. }) => step,
        _ => return vec![],
    };
    match step {
        EtbInteractiveStep::ChooseSubType { options } => options
            .iter()
            .map(|s| db.subtype_name(*s).unwrap_or("").to_string())
            .collect(),
        EtbInteractiveStep::ChooseColor { colors }
        | EtbInteractiveStep::ChooseTwoColors { colors, .. } => colors.iter().map(color).collect(),
        EtbInteractiveStep::ChooseCardName { candidates } => candidates.clone(),
        EtbInteractiveStep::ChooseAnchorWord { words } => words.to_vec(),
        EtbInteractiveStep::ChooseCounter { options } => options
            .iter()
            .map(|c| db.counter_name(*c).unwrap_or("").to_string())
            .collect(),
        EtbInteractiveStep::ChoosePlayer { candidates }
        | EtbInteractiveStep::ChooseTwoPlayers { candidates, .. } => candidates
            .iter()
            .map(|p| format!("Player{}", char::from(b'A' + p.0)))
            .collect(),
        _ => vec![],
    }
}

fn asked(mut way: Way, who: PlayerId, legal: &[Action], request: &ChoiceRequest) -> Next {
    if matches!(request, ChoiceRequest::GuidedResolution { .. }) {
        return Next::Dead("by hand".into());
    }
    let me = usize::from(who.0);
    let state = way.state();
    let options = distinct(state, legal.to_vec());
    let answer = |a: &Action| match a {
        Action::Answer { answer, .. } => Some(answer.clone()),
        _ => None,
    };
    let is_modal = matches!(
        state.pending_prompt().map(|p| &p.owner),
        Some(PromptOwner::Casting(CastingPromptKind::CastModes { .. }))
    );
    let words = words(state);
    // Whether this hint is about that option.
    let says = |h: &str, a: &Action| match answer(a) {
        Some(ChoiceAnswer::YesNo { value }) => h == if value { "Yes" } else { "No" },
        Some(ChoiceAnswer::PickObject { id } | ChoiceAnswer::OrderNext { id }) => {
            h.split('^').any(|h| is_called(state, id, h))
        }
        Some(ChoiceAnswer::PickNumber { value }) => {
            h.strip_prefix("X=") == Some(&value.to_string())
        }
        Some(ChoiceAnswer::PickMode { index }) => {
            let word = words.get(usize::from(index));
            word.is_some_and(|w| plain(w) == plain(h))
                || h.strip_prefix("X=") == Some(&index.to_string())
        }
        Some(ChoiceAnswer::DonePicking) => matches!(h, "[CHOICE_SKIP]" | "[TARGET_SKIP]"),
        _ => false,
    };
    if is_modal && !way.hints[me].modes.is_empty() {
        let mode = way.hints[me].modes.remove(0);
        let want = match mode.parse::<u16>() {
            Ok(n) => ChoiceAnswer::PickMode {
                index: n.saturating_sub(1),
            },
            Err(_) => ChoiceAnswer::DonePicking,
        };
        let (named, rest): (Vec<_>, Vec<_>) = options
            .into_iter()
            .partition(|a| answer(a).as_ref() == Some(&want));
        return each(&way, &[named, rest].concat());
    }
    // "mode=2Silvercoat Lion".
    if is_modal && let Some(at) = way.aims.iter().position(|a| a.starts_with("mode=")) {
        let aim = way.aims[at].clone();
        let digits: String = aim[5..].chars().take_while(char::is_ascii_digit).collect();
        let left = aim[5 + digits.len()..].to_string();
        way.aims[at] = left;
        way.aims.retain(|a| !a.is_empty());
        let index = digits.parse::<u16>().unwrap_or(1).saturating_sub(1);
        let (named, rest): (Vec<_>, Vec<_>) = options
            .into_iter()
            .partition(|a| answer(a) == Some(ChoiceAnswer::PickMode { index }));
        return each(&way, &[named, rest].concat());
    }
    let hint = &way.hints[me];
    for (l, list) in [&hint.choices, &hint.targets].into_iter().enumerate() {
        let Some(at) = list.iter().position(|h| options.iter().any(|a| says(h, a))) else {
            continue;
        };
        let said = list[at].clone();
        let (named, rest): (Vec<_>, Vec<_>) = options.iter().cloned().partition(|a| says(&said, a));
        let mut next = way.clone();
        let list = if l == 0 {
            &mut next.hints[me].choices
        } else {
            &mut next.hints[me].targets
        };
        // "Lion^Bears" are two answers in one.
        let mut parts: Vec<&str> = said.split('^').collect();
        if parts.len() > 1
            && let Some(a) = named.first()
            && let Some(p) = parts.iter().position(|p| says(p, a))
        {
            parts.remove(p);
            list[at] = parts.join("^");
        } else {
            list.remove(at);
        }
        let mut ways: Vec<Way> = named.iter().filter_map(|a| next.act(a)).collect();
        // Any card's name is 30,000 answers.
        ways.extend(rest.iter().take(40).filter_map(|a| way.act(a)));
        return Next::Ways(ways);
    }
    // Nothing is said. Yes before no, and something before nothing.
    let mut options = options;
    options.sort_by_key(|a| match answer(a) {
        Some(ChoiceAnswer::YesNo { value }) => !value,
        Some(ChoiceAnswer::DonePicking) => true,
        _ => false,
    });
    if options.len() > 40 {
        options.truncate(40);
    }
    each(&way, &options)
}
