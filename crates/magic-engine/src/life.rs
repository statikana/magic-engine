//! Losing life, however it comes about: said by an effect, paid (CR 119.4) or as damage (CR 120.3a).

use magic_ir::RuleMod;

use crate::events::{AtomicEventKind, emit_event};
use crate::id::PlayerId;
use crate::state::{DirtyMask, GameState};

/// Takes this much from them, or what's lost instead, and says how much it was.
pub(crate) fn lose(state: &mut GameState, player: PlayerId, n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    let twice = {
        let board = state.evaluate_board();
        board.player(player).map_or(0, |p| {
            let rules = p.active_rule_mods.iter().map(|r| &r.rule);
            rules
                .filter(|r| matches!(r, RuleMod::LosesTwiceTheLife))
                .count() as u32
        })
    };
    let n = n.saturating_mul(2i32.saturating_pow(twice));
    if let Some(p) = state.player_mut(player) {
        p.life = p.life.saturating_sub(n);
    }
    state.mark_dirty(DirtyMask::LIFE);
    let delta = -n;
    emit_event(state, AtomicEventKind::LifeChange { player, delta });
    n
}
