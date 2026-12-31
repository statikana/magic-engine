//! Rolling dice and flipping coins (CR 705 and 706). Whoever asks about the results afterwards finds
//! them in what the ability did.

use magic_ir::{Amount, DiceKept, DieRollBranch, EffectStep};
use smallvec::SmallVec;

use crate::ask::{self, About, Stop};
use crate::did::{What, note_number};
use crate::effects::vm::{self, StepExecOutcome};
use crate::events::{self, AtomicEventKind, emit_event};
use crate::id::PlayerId;
use crate::state::{ControlFlowFrame, GameState};

/// No card means more than this. A number like "X" can be anything.
const AT_MOST: usize = 1000;

pub(crate) fn roll(
    state: &mut GameState,
    step: &EffectStep,
    sides: u16,
    keep: DiceKept,
    bonus: Option<&Amount>,
    table: &[DieRollBranch],
) -> Result<StepExecOutcome, Stop> {
    let player = vm::resolve_step_actor(state, step);
    let wanted = vm::resolve_step_amount(state, step, 1).max(0) as usize;
    let wanted = wanted.min(AT_MOST);
    let board = state.evaluate_board();
    let more = board.player(player).map_or(0, |p| p.more_dice);
    // Who rolls nothing isn't lucky either.
    let more = if wanted == 0 { 0 } else { usize::from(more) };
    let mut rolls: SmallVec<[i32; 8]> = (0..wanted + more)
        .map(|_| state.rng_mut().next_index(usize::from(sides)) as i32 + 1)
        .collect();
    // CR 706.6: a roll that's ignored never happened.
    let kept = match keep {
        DiceKept::All => wanted,
        DiceKept::Highest => wanted.min(1),
    };
    while rolls.len() > kept {
        let lowest = (0..rolls.len()).min_by_key(|&i| rolls[i]);
        rolls.remove(lowest.unwrap_or(0));
    }
    let bonus = bonus.map_or(0, |b| vm::amount_about(state, b, None));
    note_number(state, What::Rolled, None, 0);
    events::begin_simultaneous_batch(state, &[]);
    let count = rolls.len() as u16;
    for &natural_result in &rolls {
        let result = natural_result + bonus;
        note_number(state, What::Rolled, player, result);
        let rolled = AtomicEventKind::DieRolled {
            player,
            result,
            natural_result,
            sides,
            count,
        };
        emit_event(state, rolled);
    }
    events::end_batch_of_a_step(state);
    let [natural] = rolls[..] else {
        return Ok(StepExecOutcome::Done);
    };
    let row = |r: &&DieRollBranch| (r.min..=r.max).contains(&(natural + bonus));
    let Some(row) = table.iter().find(row) else {
        return Ok(StepExecOutcome::Done);
    };
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.subframes.push(ControlFlowFrame::SubSteps {
            steps: row.effect.clone(),
            step_pc: 0,
            event_object: None,
            event_player: None,
            event_amount: None,
            ends_step: true,
        });
    }
    Ok(StepExecOutcome::EnterSubframe)
}

pub(crate) fn flip(
    state: &mut GameState,
    step: &EffectStep,
    until_lose: bool,
) -> Result<StepExecOutcome, Stop> {
    let player = vm::resolve_step_actor(state, step);
    let flips = vm::resolve_step_amount(state, step, 1).max(0) as usize;
    let flips = if until_lose {
        AT_MOST
    } else {
        flips.min(AT_MOST)
    };
    let board = state.evaluate_board();
    let more = board.player(player).map_or(0, |p| p.more_coins);
    let coins = 1usize << more.min(10);
    note_number(state, What::Flipped, None, 0);
    events::begin_simultaneous_batch(state, &[]);
    for _ in 0..flips {
        let won = one_flip(state, player, coins)?;
        note_number(state, What::Flipped, player, won.into());
        emit_event(
            state,
            AtomicEventKind::CoinFlipped {
                player,
                won,
                flips: 1,
                wins: won.into(),
            },
        );
        if until_lose && !won {
            break;
        }
    }
    events::end_batch_of_a_step(state);
    Ok(StepExecOutcome::Done)
}

fn one_flip(state: &mut GameState, player: PlayerId, coins: usize) -> Result<bool, Stop> {
    let won = (0..coins)
        .filter(|_| state.rng_mut().next_index(2) == 1)
        .count();
    if won == 0 || won == coins {
        return Ok(won > 0);
    }
    ask::yes(state, player, About::Coin)
}
