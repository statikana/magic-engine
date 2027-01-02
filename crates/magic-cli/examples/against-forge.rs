//! Checks cards against Forge, another rules engine. Both play a card on the same board. This one
//! tries every choice; what Forge ends up with has to be among the results. See docs/forge.md.
//!
//!   cargo run --release -p magic-cli --example against-forge -- cards.bin board.txt forge.out [cast|die|use|round] [a card's name]
//!
//! With a name it lists every way it can end here. The situations are the ones of Duel.java.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use magic_engine::rng::RngState;
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, ChoiceRequest, DecisionState, GameConfig, MatchSession,
    ObjectFlags, ObjectId, PlayerId, TargetRef,
};
use magic_ir::{CardDatabase, CardDefId, CardTypeMask, GamePhase, Zone};

const ME: PlayerId = PlayerId(0);
const KEYWORDS: [&str; 14] = [
    "flying",
    "first strike",
    "double strike",
    "deathtouch",
    "haste",
    "hexproof",
    "indestructible",
    "lifelink",
    "menace",
    "reach",
    "trample",
    "vigilance",
    "defender",
    "shroud",
];
/// Past this many the card has too much to choose.
const MOST: usize = 3000;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Cast,
    Die,
    Use,
    Round,
}

type Board = Vec<(PlayerId, Zone, CardDefId)>;

fn read_board(db: &CardDatabase, text: &str) -> Board {
    text.lines()
        .map(|l| {
            let mut f = l.splitn(3, ' ');
            let who = PlayerId(f.next().unwrap().parse().unwrap());
            let zone = match f.next().unwrap() {
                "battlefield" => Zone::Battlefield,
                "graveyard" => Zone::Graveyard,
                "hand" => Zone::Hand,
                _ => Zone::Library,
            };
            let name = f.next().unwrap();
            (
                who,
                zone,
                db.id_by_name(name).unwrap_or_else(|| panic!("no {name}")),
            )
        })
        .collect()
}

fn describe(s: &MatchSession) -> String {
    let st = s.state();
    let db = st.db();
    let board = st.evaluate_board();
    let name = |id| magic_engine::world::name(st, id);
    let names = |ids: &[magic_engine::ObjectId]| {
        let mut l: Vec<String> = ids.iter().map(|&i| name(i)).collect();
        l.sort();
        l.join(", ")
    };
    let mut out = String::new();
    for p in st.players() {
        out += &format!(
            "life {} poison {} library {} hand [{}] graveyard [{}] exile [{}] table [",
            p.life,
            p.poison,
            p.library.len(),
            names(&p.hand),
            names(&p.graveyard),
            names(&p.exile)
        );
        let mut l: Vec<String> = Vec::new();
        for id in st
            .players()
            .iter()
            .flat_map(|q| q.battlefield.iter().copied())
        {
            if st.object(id).unwrap().is_phased_out()
                || board.get(id).is_none_or(|e| e.controller != p.id)
            {
                continue;
            }
            let o = st.object(id).unwrap();
            let e = board.get(id).unwrap();
            let mut s = name(id);
            if e.types.contains(CardTypeMask::CREATURE) {
                let (a, b) = e.pt.map_or((0, 0), |x| (x.power, x.toughness));
                s += &format!(" {a}/{b}");
            }
            if o.damage_marked > 0 {
                s += &format!(" damage {}", o.damage_marked);
            }
            if o.flags.contains(ObjectFlags::TAPPED) && !e.types.contains(CardTypeMask::LAND) {
                s += " tapped";
            }
            let mut counters: Vec<String> = st
                .counters(id)
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(c, n)| format!("{}:{n}", db.counter_name(*c).unwrap_or("?").to_lowercase()))
                .collect();
            counters.sort();
            for c in counters {
                s += &format!(" {c}");
            }
            let has: BTreeSet<String> = e
                .keywords
                .iter()
                .filter_map(|k| db.keyword_name(*k).map(str::to_lowercase))
                .collect();
            for k in KEYWORDS {
                if has.contains(k) {
                    s += &format!(" {k}");
                }
            }
            if let Some(h) = o.attached_to.filter(|h| st.object(*h).is_some()) {
                s += &format!(" on {}", name(h));
            }
            l.push(s);
        }
        l.sort();
        out += &format!("{}] || ", l.join("; "));
    }
    out
}

/// How it ended, and whether chance had a part in it.
type Ends = BTreeMap<String, bool>;

/// A game and what's done in it next.
type Start = (Arc<MatchSession>, Action);

/// Every end this can come to, or none if there are too many.
fn ends(first: Vec<Start>, mode: Mode, it: ObjectId) -> Result<Ends, String> {
    let Some((start, _)) = first.first() else {
        return Ok(Ends::new());
    };
    let until = start.state().turn_number() + 2;
    let dice: RngState = *start.state().rng();
    let mut out = Ends::new();
    let mut todo: Vec<(Arc<MatchSession>, Action, usize)> =
        first.into_iter().map(|(s, a)| (s, a, 0)).collect();
    let mut tried = 0;
    while let Some((s, a, depth)) = todo.pop() {
        tried += 1;
        if tried > MOST || depth > 80 {
            return Err("too many choices".into());
        }
        let mut s = Arc::unwrap_or_clone(s);
        let who = s.current_actor().ok_or("nobody can move")?;
        if s.apply_action(who, a).is_err() {
            continue;
        }
        loop {
            let over = matches!(s.state().decision(), DecisionState::GameOver { .. });
            let quiet = matches!(s.state().decision(), DecisionState::Priority);
            let round = mode == Mode::Round;
            let there =
                s.state().turn_number() == until && s.state().phase() == GamePhase::BeginCombat;
            if over || (round && there) || (!round && quiet && s.state().stack().is_empty()) {
                out.insert(describe(&s), *s.state().rng() != dice);
                break;
            }
            let who = s.current_actor().ok_or("nobody can move")?;
            if quiet {
                s.apply_action(who, Action::PassPriority)
                    .map_err(|e| format!("{e:?}"))?;
                continue;
            }
            if let DecisionState::Prompt {
                request: ChoiceRequest::GuidedResolution { .. },
            } = s.state().decision()
            {
                return Err("asks the players to do it by hand".into());
            }
            let mut all = s.legal_actions(who);
            match s.state().decision() {
                DecisionState::DeclareAttackers => {
                    // It attacks if it can, and nothing else has to.
                    let attack = |a: &&Action| matches!(a, Action::AssignAttacker { attacker, target: AttackTarget::Player { .. } } if *attacker == it);
                    let a = all.iter().find(attack).cloned();
                    all = vec![a.unwrap_or(Action::ConfirmAttackers)];
                }
                DecisionState::DeclareBlockers => all = vec![Action::ConfirmBlockers],
                _ => {}
            }
            all.retain(|a| {
                !matches!(
                    a,
                    Action::Concede | Action::CancelCast | Action::TapMana { .. }
                )
            });
            if all.contains(&Action::PayFromPool) {
                all.retain(|a| matches!(a, Action::PayFromPool | Action::SelectCostAid { .. }));
            }
            if all.len() == 1 {
                if s.apply_action(who, all.remove(0)).is_err() {
                    break;
                }
                continue;
            }
            let s = Arc::new(s);
            todo.extend(all.into_iter().map(|a| (Arc::clone(&s), a, depth + 1)));
            break;
        }
    }
    Ok(out)
}

/// The board with the card where the situation wants it, what can be done, and the card itself.
fn start(
    db: &Arc<CardDatabase>,
    board: &Board,
    card: CardDefId,
    mode: Mode,
) -> (MatchSession, Vec<Start>, ObjectId) {
    let island = db.id_by_name("Island").unwrap();
    let deck = magic_engine::DeckSpec {
        commanders: vec![],
        mainboard: vec![island; 60],
        sideboard: vec![],
    };
    let config = GameConfig {
        allow_guided_fallback: true,
        ..GameConfig::standard_1v1()
    };
    let mut s = MatchSession::new(Arc::clone(db), config, vec![deck.clone(), deck], 7).unwrap();
    while s.state().phase() != GamePhase::Main1
        || !matches!(s.state().decision(), DecisionState::Priority)
    {
        let who = s.current_actor().unwrap();
        let a = if matches!(s.state().decision(), DecisionState::Mulligan) {
            Action::KeepHand
        } else if let DecisionState::Prompt { .. } = s.state().decision() {
            // It may begin on the battlefield (CR 103.6). It doesn't.
            let no = |a: &Action| {
                matches!(
                    a,
                    Action::Answer {
                        answer: ChoiceAnswer::YesNo { value: false },
                        ..
                    }
                )
            };
            s.legal_actions(who).into_iter().find(no).unwrap()
        } else {
            Action::PassPriority
        };
        s.apply_action(who, a).unwrap();
    }
    let mut cards = board.clone();
    let zone = if mode == Mode::Cast {
        Zone::Hand
    } else {
        Zone::Battlefield
    };
    cards.push((ME, zone, card));
    if mode == Mode::Die {
        cards.push((ME, Zone::Hand, db.id_by_name("Murder").unwrap()));
    }
    s.arrange(&cards, if mode == Mode::Round { 0 } else { 4 });
    let me = &s.state().players()[0];
    let last = |ids: &[ObjectId]| *ids.last().unwrap();
    let (object, it) = match mode {
        Mode::Cast => (last(&me.hand), last(&me.hand)),
        Mode::Die => (last(&me.hand), last(&me.battlefield)),
        Mode::Use | Mode::Round => (last(&me.battlefield), last(&me.battlefield)),
    };
    let now = Arc::new(s.clone());
    let mut first = s.legal_actions(ME);
    if mode == Mode::Round {
        first = vec![Action::PassPriority];
    } else {
        first.retain(|a| {
            matches!(a, Action::BeginCast { object: o, .. }
                | Action::PlayLand { object: o, .. }
                | Action::BeginActivate { object: o, .. } if *o == object)
                || matches!(a, Action::TapMana { object: o, .. } if *o == object && mode == Mode::Use)
        });
    }
    let first: Vec<Start> = first.into_iter().map(|a| (Arc::clone(&now), a)).collect();
    if mode == Mode::Die {
        return (s, aimed(first, it), it);
    }
    (s, first, it)
}

/// Murder, and the target is it. What else is asked on the way there (casualty) is tried both ways.
fn aimed(mut todo: Vec<Start>, it: ObjectId) -> Vec<Start> {
    let aim = Action::SelectTarget {
        target: TargetRef::Object { id: it },
    };
    let mut out = Vec::new();
    for _ in 0..50 {
        let Some((s, a)) = todo.pop() else { break };
        let mut s = Arc::unwrap_or_clone(s);
        if s.apply_action(ME, a).is_err() {
            continue;
        }
        let all = s.legal_actions(ME);
        let s = Arc::new(s);
        if all.contains(&aim) {
            out.push((s, aim.clone()));
        } else if matches!(s.state().decision(), DecisionState::CastingSequence) {
            let on = all.into_iter().filter(|a| {
                !matches!(
                    a,
                    Action::Concede | Action::CancelCast | Action::TapMana { .. }
                )
            });
            todo.extend(on.map(|a| (Arc::clone(&s), a)));
        }
    }
    out
}

/// Each thing with whose it is and where: "my table: Grizzly Bears 2/2".
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (who, player) in ["my", "their"].iter().zip(s.split(" || ")) {
        for part in player.split(']') {
            let (zone, list) = part.split_once('[').unwrap_or((part, ""));
            let mut zone = zone.trim();
            if let Some((numbers, z)) = zone.rsplit_once(' ').filter(|_| zone.contains("life")) {
                out.push(format!("{who} {numbers}"));
                zone = z;
            }
            // On the table a name may have a comma in it. Of what's under something face down,
            // Forge doesn't say a word.
            let between = if zone == "table" { ';' } else { ',' };
            let list = list.split(between).map(str::trim);
            let list = list.map(|w| w.strip_suffix(" on face down").unwrap_or(w));
            let list = list.map(|w| w.strip_suffix(" on").unwrap_or(w));
            // What's face down in exile Forge leaves out.
            out.extend(
                list.filter(|w| !w.is_empty() && !(zone == "exile" && *w == "face down"))
                    .map(|w| format!("{who} {zone}: {w}")),
            );
        }
    }
    out
}

fn sorted(mut words: Vec<String>) -> Vec<String> {
    words.sort();
    words
}

/// What only the first has, and what only the second has.
fn apart(a: &[String], b: &[String]) -> (Vec<String>, Vec<String>) {
    let mut b = b.to_vec();
    let mut only = a.to_vec();
    only.retain(|w| b.iter().position(|x| x == w).map(|i| b.remove(i)).is_none());
    (only, b)
}

/// The same without what chance decides: which cards were drawn, found or discarded, and with
/// `amounts` also how many and how much (a die).
fn blurred(s: &str, hidden: &BTreeSet<&str>, amounts: bool) -> Vec<String> {
    let mut out: Vec<String> = words(s)
        .into_iter()
        .map(|w| match w.split_once(": ") {
            Some((zone, _)) if !zone.ends_with("table") => format!("{zone}: ?"),
            Some((zone, thing)) if hidden.iter().any(|h| thing.starts_with(h)) => {
                format!("{zone}: ?")
            }
            _ => w,
        })
        .collect();
    if amounts {
        for w in &mut out {
            *w = w.chars().filter(|c| !c.is_ascii_digit()).collect();
        }
    }
    out.sort();
    if amounts {
        out.dedup();
    }
    out
}

/// Somebody lost, or `None`. What's left on the table then is nobody's business.
fn over(s: &str) -> Option<Vec<String>> {
    let lives: Vec<String> = s
        .split(" || ")
        .filter_map(|p| p.split_once(" library").map(|(l, _)| l.to_string()))
        .collect();
    let lost = lives.iter().any(|l| {
        let mut n = l.split(' ').filter_map(|w| w.parse::<i32>().ok());
        n.next().is_some_and(|life| life <= 0) || n.next().is_some_and(|poison| poison >= 10)
    });
    lost.then_some(lives)
}

/// Without what was tapped or exiled from the graveyard for the cost. Here there's enough mana.
fn however_paid(s: &str) -> Vec<String> {
    let all = words(s).into_iter();
    let all = all.map(|w| w.replace(" tapped", "").replace("exile: ", "graveyard: "));
    sorted(all.collect())
}

fn check(
    db: &Arc<CardDatabase>,
    board: &Board,
    name: &str,
    theirs: &BTreeSet<String>,
    mode: Mode,
) -> (String, String) {
    let Some(card) = db.id_by_name(name) else {
        return ("not in our cards".into(), String::new());
    };
    let (_, first, it) = start(db, board, card, mode);
    if first.is_empty() {
        return ("DIFFERENT: we can't cast it".into(), String::new());
    }
    // Forge gives both halves of a card's name, and this one the half that's there.
    let other_half = name.split_once(" // ").map(|(_, b)| format!(" // {b}"));
    let theirs: BTreeSet<String> = theirs
        .iter()
        .map(|t| match &other_half {
            Some(h) => t.replace(h, ""),
            None => t.clone(),
        })
        .collect();
    match ends(first, mode, it) {
        Err(e) => (format!("not compared: {e}"), String::new()),
        // It has to be blocked, and nobody blocks here.
        Ok(ours) if ours.is_empty() => ("not compared: never ends".into(), String::new()),
        Ok(ours) => {
            let plain: BTreeSet<Vec<String>> = ours.keys().map(|o| sorted(words(o))).collect();
            let odd: Vec<&String> = theirs
                .iter()
                .filter(|t| !plain.contains(&sorted(words(t))))
                .collect();
            if odd.is_empty() {
                return ("same".into(), String::new());
            }
            let hidden: BTreeSet<&str> = board
                .iter()
                .filter(|(_, zone, _)| matches!(zone, Zone::Hand | Zone::Library))
                .map(|(_, _, c)| db.get(*c).unwrap().name.as_str())
                .collect();
            let ended: BTreeSet<Vec<String>> = ours.keys().filter_map(|o| over(o)).collect();
            if odd
                .iter()
                .all(|t| over(t).is_some_and(|t| ended.contains(&t)))
            {
                return ("same".into(), String::new());
            }
            let def = format!("{:?}", db.get(card).unwrap());
            let has = |k: &str| {
                let id = db.keyword_id(k);
                id.is_some_and(|id| def.contains(&format!("{id:?}"))) || def.contains(k)
            };
            if ["improvise", "delve", "Waterbend", "waterbend"]
                .into_iter()
                .any(has)
            {
                let ours: BTreeSet<Vec<String>> = ours.keys().map(|o| however_paid(o)).collect();
                if odd.iter().all(|t| ours.contains(&however_paid(t))) {
                    return ("same but for how it's paid".into(), String::new());
                }
            }
            for amounts in [false, true] {
                let chance: BTreeSet<Vec<String>> = ours
                    .iter()
                    .filter(|(_, by_chance)| **by_chance)
                    .map(|(o, _)| blurred(o, &hidden, amounts))
                    .collect();
                if odd
                    .iter()
                    .all(|t| chance.contains(&blurred(t, &hidden, amounts)))
                {
                    return ("same but for chance".into(), String::new());
                }
            }
            // What sets the nearest of ours apart.
            let (a, b) = ours
                .keys()
                .map(|o| apart(&words(odd[0]), &words(o)))
                .min_by_key(|(a, b)| a.len() + b.len())
                .unwrap_or_default();
            (
                "DIFFERENT".into(),
                format!(
                    "Forge: {} | we: {} ({} ends)",
                    a.join("; "),
                    b.join("; "),
                    ours.len()
                ),
            )
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db = Arc::new(CardDatabase::decode_bytes(&std::fs::read(&args[0]).unwrap()).unwrap());
    let board = read_board(&db, &std::fs::read_to_string(&args[1]).unwrap());
    // With a card's name: how it can end here, as what changed.
    let mode = match args.get(3).map(String::as_str) {
        None | Some("cast") => Mode::Cast,
        Some("die") => Mode::Die,
        Some("use") => Mode::Use,
        Some("round") => Mode::Round,
        Some(other) => panic!("cast, die, use or round, not {other}"),
    };
    if let Some(name) = args.get(4) {
        let card = db.id_by_name(name).expect("a card's name");
        let (s, first, it) = start(&db, &board, card, mode);
        let was: Vec<String> = words(&describe(&s));
        println!("{} ways to play it", first.len());
        for end in ends(first, mode, it).unwrap_or_default().into_keys() {
            let (gone, new) = apart(&was, &words(&end));
            println!("+ {}  - {}", new.join("; "), gone.join("; "));
        }
        return;
    }
    let mut theirs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut failed: BTreeMap<String, String> = BTreeMap::new();
    for l in std::fs::read_to_string(&args[2]).unwrap().lines() {
        let f: Vec<&str> = l.splitn(3, '\t').collect();
        if let Some(e) = f[2].strip_prefix("ERROR ") {
            failed.insert(f[0].into(), e.into());
        } else {
            theirs.entry(f[0].into()).or_default().insert(f[2].into());
        }
    }
    failed.retain(|c, _| !theirs.contains_key(c));
    std::panic::set_hook(Box::new(|_| {}));
    let cards: Vec<_> = theirs.iter().collect();
    let next = AtomicUsize::new(0);
    let found = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from) {
            scope.spawn(|| {
                while let Some((name, ends)) = cards.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let r = catch_unwind(AssertUnwindSafe(|| check(&db, &board, name, ends, mode)))
                        .unwrap_or_else(|_| ("CRASH".into(), String::new()));
                    found.lock().unwrap().insert((*name).clone(), r);
                }
            });
        }
    });
    let found = found.into_inner().unwrap();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (kind, _) in found.values() {
        *count.entry(kind).or_default() += 1;
    }
    for (name, (kind, detail)) in &found {
        if !kind.starts_with("same") {
            let auto = db
                .id_by_name(name)
                .and_then(|i| db.get(i))
                .is_some_and(|c| c.fully_supported);
            println!(
                "{name}\t{}\t{kind}\t{detail}",
                if auto { "automatic" } else { "partly" }
            );
        }
    }
    eprintln!(
        "{} cards. {count:#?} Forge couldn't: {}",
        found.len(),
        failed.len()
    );
}
