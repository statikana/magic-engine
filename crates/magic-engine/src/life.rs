//! Losing life, however it comes about: said by an effect, paid (CR 119.4) or as damage (CR 120.3a).

use magic_ir::RuleMod;

use crate::events::{AtomicEventKind, emit_event};
use crate::id::PlayerId;
use crate::state::{DirtyMask, GameState};

/// Damage was dealt to them (CR 120.3a).
pub(crate) fn lose_to_damage(state: &mut GameState, player: PlayerId, damage: u32) {
    let now = state.player(player).map_or(0, |p| p.life);
    let board = state.evaluate_board();
    let rules = board.player(player);
    if rules.is_some_and(|p| p.life_cant_change) {
        return;
    }
    let floor = rules.map(|p| i32::from(p.life_floor)).filter(|n| *n > 0);
    let damage = i32::try_from(damage).unwrap_or(i32::MAX);
    // Whoever has less than that already is no longer helped by it.
    let most = floor.map(|floor| now - floor).filter(|most| *most >= 0);
    lose(state, player, most.map_or(damage, |most| damage.min(most)));
}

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
