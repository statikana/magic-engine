//! A net under changes that aren't meant to change any card. `--record FILE` writes down the moves of
//! each card and what the board looks like after them. `--against FILE` makes the same moves again,
//! and lists where something else happens. Four in five of the abilities that use the stack come up.
//! A change nobody sees on the table isn't noticed.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, BufWriter, Write};

use magic_engine::{Action, DecisionState, GameState, ObjectId, world};
use serde::{Deserialize, Serialize};

/// How many games of each card.
pub const GAMES: u64 = 2;
const PASS: &str = "PassPriority";

#[derive(Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub games: Vec<Game>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Game {
    pub seed: u64,
    pub steps: Vec<Step>,
    /// What looked wrong, if something did.
    pub end: Option<String>,
    #[serde(skip)]
    board: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Step {
    did: String,
    /// Which of the moves that sound the same: two triggers of one creature, say.
    #[serde(default, skip_serializing_if = "is_first")]
    which: usize,
    /// How many moves there were to choose from, and a number that says which. Not when somebody only
    /// passes on.
    offered: Option<(usize, u64)>,
    /// "- 0 life 40", "+ 0 life 38"
    board: Vec<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_first(which: &usize) -> bool {
    *which == 0
}

impl Game {
    pub fn new(state: &GameState) -> Self {
        Self {
            board: world::seen(state),
            ..Self::default()
        }
    }

    pub fn passes(&mut self) {
        self.steps.push(Step {
            did: PASS.into(),
            which: 0,
            offered: None,
            board: Vec::new(),
        });
    }

    /// Before the move is made.
    pub fn moves(&mut self, state: &GameState, all: &[Action], did: &Action) {
        let names = Names::new(state);
        let said = names.say(did);
        let before = all.iter().take_while(|a| *a != did);
        self.steps.push(Step {
            which: before.filter(|a| names.say(a) == said).count(),
            did: said,
            offered: Some(offered(&names, all)),
            board: Vec::new(),
        });
    }

    pub fn moved(&mut self, state: &GameState) {
        let now = world::seen(state);
        let changed = changes(&self.board, &now);
        self.board = now;
        if let Some(s) = self.steps.last_mut() {
            s.board = changed;
        }
    }
}

/// What each thing is called: "Test elf (0 hand)", and "#2" when there are more of those.
struct Names {
    of: HashMap<ObjectId, String>,
    stack: Vec<u32>,
}

impl Names {
    fn new(state: &GameState) -> Self {
        let mut of = HashMap::new();
        for p in state.players() {
            for (zone, ids) in [
                ("hand", &p.hand),
                ("table", &p.battlefield),
                ("graveyard", &p.graveyard),
                ("exile", &p.exile),
                ("command", &p.command),
                ("library", &p.library),
            ] {
                let mut seen: BTreeMap<String, u32> = BTreeMap::new();
                for &id in ids {
                    let name = format!("{} ({} {zone})", world::name(state, id), p.id.0);
                    let n = seen.entry(name.clone()).or_default();
                    *n += 1;
                    let more = if *n > 1 {
                        format!(" #{n}")
                    } else {
                        String::new()
                    };
                    of.insert(id, name + &more);
                }
            }
        }
        let stack = state.stack_entries().iter().map(|e| e.id.0).collect();
        Self { of, stack }
    }

    /// A move in words, without the numbers the engine gives things.
    fn say(&self, a: &Action) -> String {
        let raw = format!("{a:?}");
        let mut rest = raw.as_str();
        let mut out = String::with_capacity(raw.len());
        let number = |s: &str| {
            let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            (s[..end].parse::<u32>().unwrap_or(0), end)
        };
        while let Some((at, what)) = ["ObjectId { index: ", "StackItemId(", "prompt_id: "]
            .iter()
            .filter_map(|w| Some((rest.find(w)?, *w)))
            .min()
        {
            out.push_str(&rest[..at]);
            rest = &rest[at + what.len()..];
            let (first, end) = number(rest);
            rest = &rest[end..];
            match what {
                "prompt_id: " => rest = rest.strip_prefix(", ").unwrap_or(rest),
                "StackItemId(" => {
                    let place = self.stack.iter().position(|&s| s == first);
                    out.push_str(&format!("{place:?} on the stack"));
                    rest = rest.strip_prefix(')').unwrap_or(rest);
                }
                _ => {
                    rest = rest.strip_prefix(", generation: ").unwrap_or(rest);
                    let (generation, end) = number(rest);
                    rest = rest[end..].strip_prefix(" }").unwrap_or(rest);
                    let id = ObjectId {
                        index: first,
                        generation,
                    };
                    let known = self.of.get(&id);
                    out.push_str(known.map_or("something else", String::as_str));
                }
            }
        }
        out + rest
    }
}

fn offered(names: &Names, all: &[Action]) -> (usize, u64) {
    let mut said: Vec<String> = all.iter().map(|a| names.say(a)).collect();
    said.sort();
    let hash = said.join("\n").bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    (all.len(), hash)
}

fn changes(was: &[String], now: &[String]) -> Vec<String> {
    let mut count: BTreeMap<&str, i32> = BTreeMap::new();
    for l in now {
        *count.entry(l).or_default() += 1;
    }
    for l in was {
        *count.entry(l).or_default() -= 1;
    }
    let mut out = Vec::new();
    for (l, n) in count {
        let sign = if n < 0 { '-' } else { '+' };
        out.extend((0..n.abs()).map(|_| format!("{sign} {l}")));
    }
    out
}

/// Makes the same moves in the same game. Says where it goes another way, and each move on the way there
/// when that's asked.
pub fn again(was: &Game, d: &mut super::SessionDriver, each: bool) -> Option<String> {
    let mut board = world::seen(d.session.state());
    let mut other_moves = None;
    for (i, step) in was.steps.iter().enumerate() {
        let state = d.session.state();
        let Some(who) = d.session.current_actor() else {
            return Some(format!("nobody can move, before: {}", step.did));
        };
        let same = if step.offered.is_none() {
            matches!(state.decision(), DecisionState::Priority).then_some(Action::PassPriority)
        } else {
            let all = d.session.legal_actions(who);
            let names = Names::new(state);
            let now = offered(&names, &all);
            if let Some(was) = step.offered.filter(|&o| o != now && other_moves.is_none()) {
                if each {
                    let all: Vec<String> = all.iter().map(|a| names.say(a)).collect();
                    println!("    offered now: {}", all.join("; "));
                }
                other_moves = Some(format!(
                    "other moves: {} instead of {}, before: {}",
                    now.0, was.0, step.did
                ));
            }
            all.into_iter()
                .filter(|a| names.say(a) == step.did)
                .nth(step.which)
        };
        let Some(same) = same else {
            if each {
                println!("    asked now: {:?}", state.decision());
            }
            return Some(format!("not offered any more: {}", step.did));
        };
        if let Err(e) = d.step(who, same) {
            // It may have been refused before too. Then that was the end.
            let last = i + 1 == was.steps.len() && was.end.is_some();
            return (!last).then(|| format!("refused: {}: {e:?}", step.did));
        }
        let after = world::seen(d.session.state());
        let changed = changes(&board, &after);
        if each && !changed.is_empty() {
            println!("    {}: {}", step.did, changed.join("; "));
        }
        if changed != step.board {
            if each {
                println!("    was: {}", step.board.join("; "));
            }
            let only = |a: &[String], b: &[String]| {
                let mut b = b.to_vec();
                let mut a = a.to_vec();
                a.retain(|l| b.iter().position(|x| x == l).map(|i| b.remove(i)).is_none());
                a.join("; ")
            };
            return Some(format!(
                "after {}: was [{}] now [{}]",
                step.did,
                only(&step.board, &changed),
                only(&changed, &step.board)
            ));
        }
        board = after;
    }
    other_moves
}

pub fn write(file: &str, mut cards: Vec<Card>) {
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    let out = BufWriter::new(std::fs::File::create(file).unwrap());
    let mut out = zstd::Encoder::new(out, 6).unwrap();
    for c in &cards {
        writeln!(out, "{}", serde_json::to_string(c).unwrap()).unwrap();
    }
    out.finish().unwrap().flush().unwrap();
    println!("{} cards written down", cards.len());
}

pub fn read(file: &str) -> Vec<Card> {
    let from = zstd::Decoder::new(std::fs::File::open(file).unwrap()).unwrap();
    BufReader::new(from)
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect()
}

/// The cards something else happens to, by what it is.
pub fn report(cards: usize, mut found: Vec<(String, String)>) {
    found.sort();
    println!("{cards} cards again, {} go another way", found.len());
    for (name, what) in found {
        println!("  {name}: {what}");
    }
}
