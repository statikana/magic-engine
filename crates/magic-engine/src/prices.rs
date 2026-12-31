//! When a keyword's price may be paid instead of the mana cost.

use magic_ir::{FaceDef, NamedAltCostKind, Zone};

use crate::events::HitPlayer;
use crate::id::{ObjectId, PlayerId};
use crate::state::{AltCastKind, GameState};

pub(crate) fn may_pay(
    state: &GameState,
    player: PlayerId,
    from: Zone,
    face: &FaceDef,
    kind: AltCastKind,
) -> bool {
    let turn = state.turn_history();
    let hit = |what: &dyn Fn(&HitPlayer) -> bool| {
        let mut all = turn.hit_players_in_combat.iter();
        all.any(|h| h.by == player && what(h))
    };
    match kind {
        // CR 702.185a
        AltCastKind::Warp => from == Zone::Hand,
        // CR 702.117a
        AltCastKind::Surge => state
            .player(player)
            .is_some_and(|p| p.spells_cast_this_turn > 0),
        // CR 702.137a
        AltCastKind::Spectacle => {
            let mut lost = turn.life_lost_this_turn.iter();
            lost.any(|&(who, n)| who != player && n > 0)
        }
        // CR 702.76a
        AltCastKind::Prowl => {
            let mut kinds = face.characteristics.subtypes.iter();
            hit(&|h| h.all_creature_types) || kinds.any(|k| hit(&|h| h.subtypes.contains(k)))
        }
        // CR 702.173a
        AltCastKind::Freerunning => {
            let assassin = state.db().subtype_id("Assassin");
            let is_one = |h: &HitPlayer| assassin.is_some_and(|a| h.subtypes.contains(&a));
            hit(&|h| h.commander || h.all_creature_types || is_one(h))
        }
        _ => true,
    }
}

pub(crate) fn named(kind: NamedAltCostKind) -> AltCastKind {
    match kind {
        NamedAltCostKind::Surge => AltCastKind::Surge,
        NamedAltCostKind::Spectacle => AltCastKind::Spectacle,
        NamedAltCostKind::Prowl => AltCastKind::Prowl,
        NamedAltCostKind::Freerunning => AltCastKind::Freerunning,
        NamedAltCostKind::WebSlinging => AltCastKind::WebSlinging,
        NamedAltCostKind::Mayhem => AltCastKind::Mayhem,
        NamedAltCostKind::Madness => AltCastKind::Madness,
        NamedAltCostKind::Miracle => AltCastKind::Miracle,
        NamedAltCostKind::Suspend => AltCastKind::Suspend,
    }
}

/// CR 702.187a: "if you discarded it this turn".
pub(crate) fn discarded_now(state: &GameState, card: ObjectId) -> bool {
    let turn = state.rare(card).and_then(|r| r.discarded_in);
    turn == Some(state.turn_number())
}
