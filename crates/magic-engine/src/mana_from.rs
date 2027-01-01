//! What kind of source mana came from: "if mana from a Treasure was spent to cast it", {S} (CR 107.4h).
//!
//! Mana in the pool is only counted by color. What came from a source that a card may ask about is
//! counted again in `PlayerManaState::from`, by everything that source was. Nobody says which green
//! mana is spent: it's what a card could ask about first, as that's what a player would pick.

use magic_ir::ManaSourceKind;

use crate::id::ObjectId;
use crate::state::{GameState, LkiSnapshot, PlayerManaState, RareObjectState};

/// How much of each `ManaSourceKind` there was. Mana from a Treasure is also from an artifact.
pub type SpentFrom = [u32; 6];

/// The mana that was spent to cast something.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ManaSpent {
    pub count: u32,
    pub colors: magic_ir::ColorMask,
    pub of_each: [u32; 6],
    pub from: SpentFrom,
}

/// On this, or on what it was before it went away (CR 608.2h).
pub(crate) fn spent_on(state: &GameState, id: ObjectId, last: Option<&LkiSnapshot>) -> ManaSpent {
    if state.object(id).is_some() {
        return state.rare(id).map(on_it).unwrap_or_default();
    }
    let last = last.filter(|l| l.object_id == id).or_else(|| state.lki(id));
    let spent = last.and_then(|l| l.mana_spent.as_deref());
    spent.cloned().unwrap_or_default()
}

pub(crate) fn on_it(r: &RareObjectState) -> ManaSpent {
    ManaSpent {
        count: r.mana_spent_count,
        colors: r.paid_mana_colors,
        of_each: r.mana_spent_counts,
        from: r.mana_spent_from,
    }
}

/// The same bits as in `RestrictedManaBucket::source_kind_flags`.
const BITS: [(ManaSourceKind, u8); 6] = [
    (ManaSourceKind::Creature, 1),
    (ManaSourceKind::Snow, 1 << 2),
    (ManaSourceKind::Treasure, 1 << 3),
    (ManaSourceKind::Artifact, 1 << 5),
    (ManaSourceKind::Cave, 1 << 6),
    (ManaSourceKind::Desert, 1 << 7),
];

pub(crate) const fn bit(of: ManaSourceKind) -> u8 {
    let mut i = 0;
    while i < BITS.len() {
        if BITS[i].0 as u8 == of as u8 {
            return BITS[i].1;
        }
        i += 1;
    }
    0
}

/// Snow mana is counted apart: a cost can ask for it, so it does matter which is spent.
const COUNTED: u8 = bit(ManaSourceKind::Creature)
    | bit(ManaSourceKind::Treasure)
    | bit(ManaSourceKind::Artifact)
    | bit(ManaSourceKind::Cave)
    | bit(ManaSourceKind::Desert);

pub(crate) fn count(spent: &mut SpentFrom, flags: u8, n: u32) {
    for (kind, bit) in BITS {
        if flags & bit != 0 {
            spent[kind as usize] += n;
        }
    }
}

/// Whether mana from such a source has to be counted again.
pub(crate) fn matters(flags: u8) -> bool {
    flags & COUNTED != 0
}

pub(crate) fn add(pool: &mut PlayerManaState, flags: u8, color: usize, n: u32) {
    let flags = flags & COUNTED;
    let at = pool.from.iter().position(|(f, _)| *f == flags);
    let at = at.unwrap_or_else(|| {
        pool.from.push((flags, [0; 6]));
        pool.from.len() - 1
    });
    pool.from[at].1[color] += n;
}

/// `n` mana of this color is spent.
pub(crate) fn take(pool: &mut PlayerManaState, color: usize, mut n: u32, spent: &mut SpentFrom) {
    // What's the most at once first: a Treasure is an artifact too.
    pool.from.sort_by_key(|(f, _)| (255 - f.count_ones(), *f));
    for (flags, there) in &mut pool.from {
        let now = there[color].min(n);
        there[color] -= now;
        n -= now;
        count(spent, *flags, now);
    }
    pool.from.retain(|(_, all)| *all != [0; 6]);
}

/// Only this much of each color is still there.
pub(crate) fn keep(pool: &mut PlayerManaState, left: [u32; 6]) {
    for (color, mut left) in left.into_iter().enumerate() {
        for (_, there) in &mut pool.from {
            there[color] = there[color].min(left);
            left -= there[color];
        }
    }
    pool.from.retain(|(_, all)| *all != [0; 6]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_treasure_is_an_artifact_too() {
        let treasure = bit(ManaSourceKind::Treasure) | bit(ManaSourceKind::Artifact);
        let mut pool = PlayerManaState::default();
        add(&mut pool, bit(ManaSourceKind::Artifact), 4, 2);
        add(&mut pool, treasure, 4, 1);
        let mut spent = [0; 6];
        take(&mut pool, 4, 2, &mut spent);
        assert_eq!(spent[ManaSourceKind::Treasure as usize], 1);
        assert_eq!(spent[ManaSourceKind::Artifact as usize], 2);
        take(&mut pool, 4, 5, &mut spent);
        assert_eq!(spent[ManaSourceKind::Artifact as usize], 3);
        assert!(pool.from.is_empty());
    }

    #[test]
    fn what_empties_isnt_from_anything() {
        let mut pool = PlayerManaState::default();
        add(&mut pool, bit(ManaSourceKind::Creature), 0, 3);
        keep(&mut pool, [1, 0, 0, 0, 0, 0]);
        let mut spent = [0; 6];
        take(&mut pool, 0, 3, &mut spent);
        assert_eq!(spent[ManaSourceKind::Creature as usize], 1);
    }
}
