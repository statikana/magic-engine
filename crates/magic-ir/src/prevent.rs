//! Damage that is prevented (CR 615): which damage, how much of it, and what follows.

use serde::{Deserialize, Serialize};

use crate::effect::{EffectStep, Selector};
use crate::filter::PlayerRelation;
use crate::filter::TargetSpec;
use crate::static_def::Affected;
use crate::value::Amount;

/// "Combat damage that would be dealt to you and creatures you control by red sources".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageFilter {
    /// Only combat damage, or only other damage.
    #[serde(default)]
    pub combat: Option<bool>,
    /// What deals it, and that can be a spell.
    #[serde(default)]
    pub by: Option<DamageBy>,
    /// Who it's dealt to. With neither this nor `to` it's anybody and anything.
    #[serde(default)]
    pub to_player: Option<PlayerRelation>,
    #[serde(default)]
    pub to: Option<Affected>,
    /// "Dealt to and dealt by": `to`, or whatever one it's about, can also be what deals it.
    #[serde(default)]
    pub both_ways: bool,
    /// "3 or less damage".
    #[serde(default)]
    pub at_most: Option<u16>,
    /// "4 or more damage".
    #[serde(default)]
    pub at_least: Option<u16>,
}

/// What becomes of the damage if it isn't prevented but replaced by something (CR 614.1a).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum DamageInstead {
    /// It's dealt to this one (CR 614.9).
    To {
        who: Selector,
    },
    /// It's dealt to the player whose this is: what deals it, or what it would have been dealt to.
    ToWhose {
        source: bool,
        owner: bool,
    },
    Times {
        n: u16,
    },
    /// Less, if that's below 0.
    Plus {
        amount: Box<Amount>,
    },
    Half {
        rounded_up: bool,
    },
    Exactly {
        n: u16,
    },
    /// Nothing: only what follows happens.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum DamageBy {
    These {
        affected: Affected,
    },
    /// "Creatures blocking it".
    BlockingThis,
    /// "Creatures it's blocking".
    BlockedByThis,
}

/// How much of it, each time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum MuchPrevented {
    #[default]
    All,
    AllBut {
        n: u16,
    },
    UpTo {
        amount: Box<Amount>,
    },
    Half {
        rounded_up: bool,
    },
}

/// What follows damage that was prevented (CR 615.5). "That much" is how much that was, the event's
/// object is what would have dealt it, and the binding `HIT` what it would have been dealt to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AfterPrevented {
    pub effect: Vec<EffectStep>,
    /// "When damage is prevented this way": an ability of its own, with its own targets. Otherwise
    /// it's done right away, and nobody can answer it.
    #[serde(default)]
    pub triggers: bool,
    #[serde(default)]
    pub targets: Vec<TargetSpec>,
}

impl AfterPrevented {
    pub const HIT: &str = "hit";
}
