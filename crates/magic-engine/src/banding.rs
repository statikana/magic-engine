//! Attacking bands (CR 702.22). What banding does to dividing damage is in `dividing.rs`.
//!
//! A band is formed while attackers are declared: one attacker after the other joins another one's.
//! "Bands with other" isn't known.

use crate::action::Action;
use crate::id::{ObjectId, PlayerId};
use crate::keywords::has_banding;
use crate::state::{BlockerEntry, DirtyMask, EngineError, GameState};

/// The attackers in a band with this one, itself among them. None, if it isn't in one.
pub(crate) fn band_of(state: &GameState, attacker: ObjectId) -> &[ObjectId] {
    let mut bands = state.combat().bands.iter();
    let band = bands.find(|b| b.contains(&attacker));
    band.map_or(&[], Vec::as_slice)
}

/// One attacker without banding at most, and all after the same (CR 702.22c and d).
fn can_join(state: &GameState, attacker: ObjectId, with: ObjectId) -> bool {
    let after = |id| {
        let mut all = state.combat().attackers.iter();
        all.find(|a| a.attacker == id).map(|a| a.target)
    };
    if attacker == with || after(attacker).is_none() || after(attacker) != after(with) {
        return false;
    }
    if !band_of(state, attacker).is_empty() {
        return false;
    }
    let band = match band_of(state, with) {
        [] => &[with],
        band => band,
    };
    let both = band.iter().chain([&attacker]);
    let without = both.filter(|&&id| !has_banding(state, id)).count();
    without <= 1
}

/// Every way to put one more attacker in a band. Two that aren't in one are offered once.
pub(crate) fn ways(state: &GameState) -> Vec<Action> {
    let attackers = &state.combat().attackers;
    if !attackers.iter().any(|a| has_banding(state, a.attacker)) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (at, a) in attackers.iter().enumerate() {
        for (other, b) in attackers.iter().enumerate() {
            let band = band_of(state, b.attacker);
            let once = match band.first() {
                Some(&first) => first == b.attacker,
                None => other < at,
            };
            if once && can_join(state, a.attacker, b.attacker) {
                out.push(Action::JoinBand {
                    attacker: a.attacker,
                    with: b.attacker,
                });
            }
        }
    }
    out
}

pub(crate) fn join(
    state: &mut GameState,
    attacker: ObjectId,
    with: ObjectId,
) -> Result<(), EngineError> {
    if !can_join(state, attacker, with) {
        let what = "these two can't attack in a band";
        return Err(EngineError::IllegalAction(what.into()));
    }
    let bands = &mut state.combat_mut().bands;
    match bands.iter_mut().find(|b| b.contains(&with)) {
        Some(band) => band.push(attacker),
        None => bands.push(vec![with, attacker]),
    }
    state.mark_dirty(DirtyMask::COMBAT);
    Ok(())
}

/// It doesn't attack after all. Those that are left have to be a band without it.
pub(crate) fn leave(state: &mut GameState, attacker: ObjectId) {
    let bands = &mut state.combat_mut().bands;
    let Some(at) = bands.iter().position(|b| b.contains(&attacker)) else {
        return;
    };
    let mut band = bands.remove(at);
    band.retain(|&id| id != attacker);
    if band.len() > 1 {
        state.combat_mut().bands.push(band);
    }
}

/// Whoever blocks one of a band blocks all of it, also those it couldn't block alone (CR 702.22h).
pub(crate) fn block_the_whole_band(state: &mut GameState, defender: PlayerId) {
    if state.combat().bands.is_empty() {
        return;
    }
    let combat = state.combat();
    let mut more: Vec<BlockerEntry> = Vec::new();
    for block in &combat.blockers {
        let theirs = state.object(block.blocker);
        if theirs.is_none_or(|o| o.controller != defender) {
            continue;
        }
        for &attacker in band_of(state, block.attacker) {
            let also = BlockerEntry {
                blocker: block.blocker,
                attacker,
            };
            let attacks = combat.attackers.iter().any(|a| a.attacker == attacker);
            if attacks && !combat.blockers.contains(&also) && !more.contains(&also) {
                more.push(also);
            }
        }
    }
    state.combat_mut().blockers.extend(more);
    state.mark_dirty(DirtyMask::COMBAT);
}
