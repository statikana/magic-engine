//! Voting (CR 701.38). What was voted for is in what the ability did, for whoever asks about it later.

use magic_ir::{EffectStep, VoteBetween, VoteSpec};

use crate::ask::{self, About, Stop};
use crate::did::{self, Did, What};
use crate::effects::vm::{self, StepExecOutcome};
use crate::events::{AtomicEventKind, Voted, emit_event};
use crate::id::PlayerId;
use crate::state::GameState;

/// All of a player's votes come at once (CR 701.38d), and you're first.
pub(crate) fn vote(
    state: &mut GameState,
    step: &EffectStep,
    spec: &VoteSpec,
) -> Result<StepExecOutcome, Stop> {
    let you = vm::resolve_step_actor(state, step);
    let seats = state.players().len();
    let voters: Vec<PlayerId> = (0..seats)
        .map(|k| &state.players()[(usize::from(you.0) + k) % seats])
        .filter(|p| !p.lost)
        .map(|p| p.id)
        .collect();
    let board = state.evaluate_board();
    let more = |p: PlayerId| board.player(p).map_or(0, |p| p.more_votes);
    let turns: Vec<(PlayerId, bool)> = voters
        .iter()
        .flat_map(|&p| (0..=more(p)).map(move |k| (p, k > 0)))
        .collect();
    let mut votes: Vec<(PlayerId, Voted, i32)> = Vec::new();
    for (player, again) in turns {
        let about = About::Vote { again };
        match &spec.between {
            VoteBetween::Words { words } => {
                let so_far = |n: usize| votes.iter().filter(|(_, _, v)| *v == n as i32).count();
                let mut of: Vec<String> = Vec::new();
                for (n, word) in words.iter().enumerate() {
                    of.push(match so_far(n) {
                        0 => word.clone(),
                        _ if spec.secret => word.clone(),
                        1 => format!("{word} (1 vote so far)"),
                        many => format!("{word} ({many} votes so far)"),
                    });
                }
                if again {
                    of.push("no more votes".into());
                }
                let n = ask::word(state, player, about, of)?;
                if let Some(word) = words.get(n) {
                    votes.push((player, Voted::Word(word.clone()), n as i32));
                }
            }
            VoteBetween::Objects { filter, up_to } => {
                let of = vm::with_vm_eval(state, |ctx, _| {
                    crate::filter::find_objects(state, filter, ctx)
                });
                let least = usize::from(!up_to && !again);
                let one = ask::which(state, player, about, of, least..=1)?;
                votes.extend(one.iter().map(|&id| (player, Voted::Card(id), 0)));
            }
            VoteBetween::Players { another } => {
                let mut of = voters.clone();
                of.retain(|&p| !another || p != player);
                let least = usize::from(!again);
                let one = ask::players(state, player, about, of, least..=1)?;
                let vote = |&p: &PlayerId| (player, Voted::Player(p), i32::from(p.0));
                votes.extend(one.iter().map(vote));
            }
        }
    }
    did::note_number(state, What::Voted, None, 0);
    for (player, choice, n) in &votes {
        let mut one = Did::number(What::Voted, Some(*player), *n);
        if let Voted::Card(id) = choice {
            one.which = Some(*id);
        }
        did::note(state, one);
        let (player, choice) = (*player, choice.clone());
        emit_event(state, AtomicEventKind::Voted { player, choice });
    }
    if votes.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    // An object as it was voted for, a word by its place: two votes for the same are equal.
    let choices = votes.iter().map(|(player, choice, n)| {
        let what = match choice {
            Voted::Card(id) => id.packed(),
            _ => *n as u64,
        };
        (*player, what)
    });
    state.rare_turn_state_mut().last_vote = choices.collect();
    let done = AtomicEventKind::PlayersFinishedVoting { controller: you };
    emit_event(state, done);
    Ok(StepExecOutcome::Done)
}

/// The opponents who voted for a choice this player voted for, or for one they didn't, in the last vote
/// there was.
pub(crate) fn opponents(state: &GameState, you: PlayerId, alike: bool) -> Vec<PlayerId> {
    let votes = state
        .rare_turn_state()
        .map_or(&[][..], |r| r.last_vote.as_slice());
    let mine = |what: u64| votes.iter().any(|&(p, w)| p == you && w == what);
    let of = |p: PlayerId| votes.iter().filter(move |(by, _)| *by == p);
    let players = state.players().iter().filter(|p| !p.lost && p.id != you);
    players
        .map(|p| p.id)
        .filter(|&p| of(p).any(|&(_, what)| mine(what) == alike))
        .collect()
}
