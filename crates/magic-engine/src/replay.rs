use serde::{Deserialize, Serialize};

use crate::action::{Action, DeckSpec};
use crate::config::GameConfig;
use crate::id::PlayerId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEntry {
    pub seq: u64,
    pub actor: PlayerId,
    pub action: Action,
}

/// Append-only deterministic replay stored by `magic-web` SQLite and used for bug repros / AI data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayLog {
    pub config: GameConfig,
    #[serde(default)]
    pub decks: Vec<DeckSpec>,
    pub seed: u64,
    pub entries: Vec<ReplayEntry>,
}
