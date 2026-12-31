//! A scenario, as `read_tests.py` writes it.

use std::collections::BTreeMap;

use magic_ir::GamePhase;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Scenario {
    pub id: String,
    pub players: u8,
    pub setup: Vec<Placed>,
    pub life: BTreeMap<String, i32>,
    /// "A library", "B hand": nothing is there but what the setup puts there.
    pub cleared: Vec<String>,
    #[serde(rename = "do")]
    pub moves: Vec<Move>,
    pub hints: BTreeMap<String, Hints>,
    pub stages: Vec<Stage>,
}

#[derive(Debug, Deserialize)]
pub struct Placed {
    pub who: String,
    pub zone: String,
    pub card: String,
    pub n: usize,
    pub tapped: bool,
}

/// What a player will answer, in the order they'll be asked.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Hints {
    pub choices: Vec<String>,
    pub targets: Vec<String>,
    pub modes: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Move {
    pub who: String,
    pub turn: u32,
    pub step: GamePhase,
    #[serde(flatten)]
    pub what: What,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum What {
    Cast {
        card: String,
        targets: Vec<String>,
        stack: Option<OnStack>,
    },
    Use {
        text: String,
        targets: Vec<String>,
        stack: Option<OnStack>,
    },
    Mana {
        text: String,
    },
    Land {
        card: String,
    },
    Attack {
        card: String,
        whom: Option<String>,
    },
    Block {
        card: String,
        whom: String,
    },
    Wait {
        one: bool,
    },
    Check {
        expect: Expect,
    },
    Counters {},
    Concede {},
}

/// Only while this spell is on the stack, or isn't.
#[derive(Debug, Deserialize)]
pub struct OnStack {
    pub spell: String,
    pub there: bool,
}

/// When this step is over, all of this holds.
#[derive(Debug, Deserialize)]
pub struct Stage {
    pub turn: u32,
    pub step: GamePhase,
    pub expect: Vec<Expect>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "is", rename_all = "camelCase")]
pub enum Expect {
    Life {
        who: String,
        n: i32,
    },
    Count {
        zone: String,
        who: Option<String>,
        card: Option<String>,
        n: usize,
        #[serde(default)]
        token: bool,
    },
    Size {
        who: String,
        card: String,
        size: (i32, i32),
        every: bool,
    },
    Counters {
        who: Option<String>,
        card: String,
        counter: String,
        n: u32,
    },
    PlayerCounters {
        who: String,
        counter: String,
        n: u32,
    },
    Tapped {
        who: Option<String>,
        card: String,
        tapped: bool,
        n: Option<usize>,
    },
    Keyword {
        who: String,
        card: String,
        keyword: String,
        has: bool,
        n: Option<usize>,
    },
    Type {
        card: String,
        #[serde(rename = "type")]
        what: String,
        has: bool,
    },
    Color {
        who: String,
        card: String,
        colors: String,
        has: bool,
    },
    Attached {
        who: String,
        card: String,
        to: String,
        has: bool,
    },
    Damage {
        who: String,
        card: String,
        n: u32,
    },
    Stack {
        n: usize,
    },
    Playable {
        who: String,
        text: String,
        has: bool,
    },
    Over {
        who: String,
        won: bool,
        has: bool,
    },
}
