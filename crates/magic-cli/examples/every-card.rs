//! Plays every card in a card database once and reports what can't be right: a crash, a move that's
//! offered and then refused, nobody able to move, a permanent that's gone at once, "target" in the
//! text and nothing to choose. The card costs nothing and there's something of every kind to use it on.
//!
//!   cargo run --release -p magic-cli --example every-card -- cards.bin oracle-cards.jsonl [name] [--partly]
//!
//! With `--nothing` it plays each card many times, and lists what resolves without ever changing
//! anything: an ability that does nothing, a cost that buys nothing. Some only had no chance to, so
//! look for the kinds of effect where most of them are on the list. It also lists the abilities where
//! a word points at nothing each time ("it" is a spell that's gone, "that much" isn't known).

#[path = "../../magic-engine/tests/common/mod.rs"]
mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{SessionDriver, guaranteed_decks};
use magic_compiler::{RawCardInput, compile_bundle};
use magic_engine::pointing;
use magic_engine::world::world;
use magic_engine::{
    Action, DecisionState, GameConfig, GameState, ObjectId, PlayerId, StackEntryKind, StackItemId,
    TargetRef,
};
use magic_ir::{AbilityDef, CardDatabase, CardDefId, CardTypeMask, GamePhase, ManaCost, Zone};

/// How often `--nothing` plays each card.
const GAMES: u64 = 8;
const ME: PlayerId = PlayerId(0);
const THEM: PlayerId = PlayerId(1);
/// Something of every kind, color and state. The first pays for the rest, and the last is used up on
/// turn one and two, for the graveyards.
const THINGS: [(&str, &str, &str, &str); 8] = [
    (
        "zz_mana",
        "Artifact",
        "{T}: Add {W}{W}{W}{W}{U}{U}{U}{U}{B}{B}{B}{B}{R}{R}{R}{R}{G}{G}{G}{G}{C}{C}.",
        "{0}",
    ),
    ("zz_elf", "Creature — Elf Warrior", "", "{1}{G}"),
    (
        "zz_golem",
        "Legendary Artifact Creature — Golem",
        "This creature enters tapped.",
        "{3}{R}",
    ),
    ("zz_equipment", "Artifact — Equipment", "", "{1}"),
    ("zz_enchantment", "Enchantment", "", "{B}"),
    ("zz_vehicle", "Artifact — Vehicle", "", "{2}"),
    (
        "zz_bird",
        "Creature — Bird",
        "Flying\nThis creature enters with a +1/+1 counter on it.",
        "{W}{U}",
    ),
    ("zz_kill", "Instant", "Destroy target creature.", "{0}"),
];
const LANDS: [&str; 5] = ["Forest", "Island", "Swamp", "Mountain", "Plains"];

fn thing((id, type_line, text, cost): (&str, &str, &str, &str)) -> RawCardInput {
    let sized = type_line.contains("Creature") || type_line.contains("Vehicle");
    RawCardInput {
        oracle_id: id.into(),
        name: format!("Test {}", &id[3..]),
        mana_cost: cost.into(),
        colors: ["W", "U", "B", "R", "G"]
            .into_iter()
            .filter(|c| cost.contains(c))
            .map(Into::into)
            .collect(),
        type_line: type_line.into(),
        oracle_text: text.into(),
        power: sized.then(|| "3".into()),
        toughness: sized.then(|| "9".into()),
        layout: Some("normal".into()),
        ..Default::default()
    }
}

/// The real cards, free, and the things among them.
fn table(real: &CardDatabase) -> CardDatabase {
    let things: Vec<_> = THINGS.into_iter().map(thing).collect();
    let extra = CardDatabase::from_bundle(compile_bundle(&things, vec![]).unwrap()).unwrap();
    let mut bundle = real.to_bundle();
    for c in &mut bundle.cards {
        for f in &mut c.faces {
            if f.characteristics.mana_cost.x_count == 0 {
                f.characteristics.mana_cost = ManaCost::default();
            }
        }
    }
    let extra = extra.to_bundle();
    for mut c in extra.cards {
        for f in &mut c.faces {
            for s in &mut f.characteristics.subtypes {
                *s = real
                    .subtype_id(&extra.tables.subtypes[usize::from(s.0)])
                    .unwrap();
            }
            for a in &mut f.abilities {
                if let magic_ir::AbilityDef::Keyword(k) = a {
                    let name = &extra.tables.keywords[usize::from(k.keyword.keyword.0)];
                    k.keyword.keyword = real.keyword_id(name).unwrap();
                }
            }
        }
        bundle.cards.push(c);
    }
    bundle.decks.clear();
    bundle
        .cards
        .sort_by(|a, b| (&a.oracle_id, &a.name).cmp(&(&b.oracle_id, &b.name)));
    CardDatabase::from_bundle(bundle).unwrap()
}

fn keep(d: &mut SessionDriver) {
    while matches!(d.session.state().decision(), DecisionState::Mulligan) {
        let who = d.session.current_actor().unwrap();
        d.step(who, Action::KeepHand).unwrap();
    }
}

/// Nobody does anything until then.
fn advance(d: &mut SessionDriver, turn: u32, phase: GamePhase) {
    while (d.session.state().turn_number(), d.session.state().phase()) != (turn, phase) {
        let who = d.session.current_actor().unwrap();
        let a = match d.session.state().decision() {
            DecisionState::DeclareAttackers => Action::ConfirmAttackers,
            DecisionState::DeclareBlockers => Action::ConfirmBlockers,
            DecisionState::Prompt { .. } => d.session.legal_actions(who)[0].clone(),
            _ => Action::PassPriority,
        };
        d.step(who, a).unwrap();
    }
}

/// With everything that can.
fn attack(d: &mut SessionDriver) {
    advance(d, 3, GamePhase::DeclareAttackers);
    while let Some(a) = d
        .session
        .legal_actions(ME)
        .into_iter()
        .find(|a| matches!(a, Action::AssignAttacker { .. }))
    {
        d.step(ME, a).unwrap();
    }
    d.step(ME, Action::ConfirmAttackers).unwrap();
}

/// Whether the text asks for a target no matter what: not up to one, not in one of several modes,
/// not when it's kicked, not in an ability it hands out.
fn must_target(text: &str) -> bool {
    let first = text.split('"').next().unwrap().to_lowercase();
    let maybe = [
        "up to",
        "any number of",
        "x target",
        "x cards",
        "•",
        "kicked",
        "may have",
        "+ {",
    ];
    let maybe = maybe.iter().any(|w| first.contains(w));
    let cycled = first.split("cycling").next().unwrap();
    !maybe && !cycled.contains("gift a") && cycled.contains("target ")
}

fn next(seed: &mut u64, n: usize) -> usize {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*seed >> 33) as usize) % n
}

/// What resolved of a card: how often, how often anything was different after, and how often each
/// word in it pointed at nothing.
type Did = BTreeMap<String, (u32, u32, BTreeMap<&'static str, u32>)>;

/// Follows what one card puts on the stack until it's done.
struct Watch<'a> {
    card: CardDefId,
    db: &'a CardDatabase,
    /// On top of the stack now: which it is, what it's called, how the world was.
    on_top: Option<(StackItemId, String, String)>,
    /// Mana being made: what it's called, and what was there.
    mana: Option<(String, u32)>,
    /// Words that pointed at nothing while it resolved.
    nothing: BTreeSet<&'static str>,
    did: &'a mut Did,
}

impl Watch<'_> {
    fn is_mine(&self, state: &GameState, id: ObjectId) -> bool {
        state.object(id).is_some_and(|o| o.card_def == self.card)
    }

    fn note(&mut self, what: String, changed: bool) {
        let n = self.did.entry(what).or_default();
        n.0 += 1;
        n.1 += u32::from(changed);
        for word in std::mem::take(&mut self.nothing) {
            *n.2.entry(word).or_default() += 1;
        }
    }

    /// The kinds of effect in it, to sort by.
    fn effects(&self, face: u8, index: usize) -> String {
        let face = self.db.get(self.card).unwrap().faces.get(usize::from(face));
        let ability = face.and_then(|f| f.abilities.get(index));
        let v = serde_json::to_value(ability).unwrap();
        let mut ops: Vec<String> = Vec::new();
        let effect = v.as_object().and_then(|m| m.values().next());
        for step in effect
            .and_then(|b| b["effect"].as_array())
            .into_iter()
            .flatten()
        {
            ops.push(match &step["op"] {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Object(m) => m.keys().next().unwrap().clone(),
                _ => "?".into(),
            });
        }
        ops.dedup();
        ops.join("+")
    }

    fn before(&mut self, state: &GameState, action: &Action) {
        pointing::take();
        if let Action::TapMana {
            object,
            ability_index,
            ..
        } = action
            && self.is_mine(state, *object)
        {
            let pool = pool(state);
            self.mana = Some((format!("mana {ability_index}"), pool));
        }
        if !matches!(state.decision(), DecisionState::Priority) {
            return;
        }
        self.on_top = state.stack_entries().last().and_then(|e| {
            let face = e.choices.face_index;
            let (what, spell) = match &e.kind {
                StackEntryKind::Spell { object } => {
                    let types = self.db.get(self.card)?.faces[0].characteristics.types;
                    let once = CardTypeMask::INSTANT | CardTypeMask::SORCERY;
                    if !self.is_mine(state, *object) || !types.intersects(once) {
                        return None;
                    }
                    let index = self.db.get(self.card)?.faces.get(usize::from(face))?;
                    let is_spell = |a: &AbilityDef| matches!(a, AbilityDef::Spell(_));
                    let index = index.abilities.iter().position(is_spell)?;
                    (format!("spell: {}", self.effects(face, index)), true)
                }
                StackEntryKind::Activated {
                    source,
                    ability_idx,
                    lki,
                } if self.is_mine(state, *source) || lki.card_def == self.card => {
                    let ops = self.effects(face, *ability_idx);
                    (format!("activated {ability_idx}: {ops}"), false)
                }
                StackEntryKind::Triggered {
                    source,
                    ability_idx,
                    lki,
                } if self.is_mine(state, *source) || lki.card_def == self.card => {
                    let ops = self.effects(face, *ability_idx);
                    (format!("triggered {ability_idx}: {ops}"), false)
                }
                _ => return None,
            };
            Some((e.id, what, world(state, spell.then_some(self.card))))
        });
    }

    fn after(&mut self, state: &GameState) {
        if self.on_top.is_some() {
            self.nothing.extend(pointing::take());
        } else {
            self.nothing.clear();
        }
        if matches!(state.decision(), DecisionState::Prompt { .. }) {
            return;
        }
        if let Some((what, had)) = self.mana.take() {
            self.note(what, pool(state) > had);
        }
        let Some((id, what, was)) = self.on_top.take() else {
            return;
        };
        if state.stack_entries().iter().any(|e| e.id == id) {
            self.on_top = Some((id, what, was));
            return;
        }
        let spell = what.starts_with("spell").then_some(self.card);
        self.note(what, world(state, spell) != was);
    }
}

fn pool(state: &GameState) -> u32 {
    let p = &state.players()[0];
    let kept = p
        .restricted_mana()
        .iter()
        .map(|b| b.colors.iter().sum::<u32>());
    p.mana_pool.iter().sum::<u32>() + kept.sum::<u32>()
}

/// `None` when nothing looks wrong.
fn play(
    db: &Arc<CardDatabase>,
    card: CardDefId,
    text: &str,
    seed: u64,
    did: Option<&mut Did>,
) -> Option<String> {
    let mut watch = did.map(|did| Watch {
        card,
        db,
        on_top: None,
        mana: None,
        nothing: BTreeSet::new(),
        did,
    });
    let mut seed = seed;
    let def = db.get(card).unwrap();
    let types = def.faces[0].characteristics.types;
    let things: Vec<_> = THINGS
        .iter()
        .map(|t| db.id_by_oracle(t.0).unwrap())
        .collect();
    let mut mine = things.clone();
    mine.push(card);
    mine.extend(LANDS.iter().map(|l| db.id_by_name(l).unwrap()));
    let base = GameConfig {
        allow_guided_fallback: true,
        starting_life: 40,
        ..GameConfig::standard_1v1()
    };
    let (cfg, decks) = guaranteed_decks(&[&mine, &things], &[vec![], vec![]], 12, base);
    let mut d = SessionDriver::new(Arc::clone(db), cfg, decks, seed).unwrap();
    keep(&mut d);
    for (turn, who) in [(1, ME), (2, THEM), (3, ME)] {
        advance(&mut d, turn, GamePhase::Main1);
        if who == ME {
            let land = db.id_by_name(LANDS[next(&mut seed, 5)]).unwrap();
            let object = d.find_hand_object(ME, land).unwrap();
            let _ = d.step(
                ME,
                Action::PlayLand {
                    object,
                    from_zone: Zone::Hand,
                    face_index: 0,
                },
            );
        }
        if turn == 3 {
            break;
        }
        for &t in &things[..7] {
            d.cast_from_hand(who, t, vec![]).unwrap();
            d.resolve_all_stack(8);
        }
        let id = d.find_battlefield_object(who, things[1]).unwrap();
        d.cast_from_hand(who, things[7], vec![TargetRef::Object { id }])
            .unwrap();
        d.resolve_all_stack(8);
        d.cast_from_hand(who, things[1], vec![]).unwrap();
        d.resolve_all_stack(8);
    }

    // Every other game there are attackers, and after that they're tapped.
    if watch.is_some() && seed & 1 == 1 && !types.contains(CardTypeMask::LAND) {
        attack(&mut d);
        if !types.contains(CardTypeMask::INSTANT) {
            advance(&mut d, 3, GamePhase::Main2);
        }
    }
    let object = d.find_hand_object(ME, card)?;
    let first = if types.contains(CardTypeMask::LAND) {
        // One land a turn: the next one.
        advance(&mut d, 5, GamePhase::Main1);
        let object = d.find_hand_object(ME, card)?;
        Action::PlayLand {
            object,
            from_zone: Zone::Hand,
            face_index: 0,
        }
    } else {
        Action::BeginCast {
            object,
            option_id: 0,
            from_zone: Zone::Hand,
        }
    };
    if !d.session.legal_actions(ME).contains(&first) {
        // What asks for something that isn't here may well be uncastable.
        let picky = [
            "target",
            "Target",
            "additional cost",
            "Cast this spell only",
            "Enchant ",
        ];
        let picky = picky.iter().any(|w| text.contains(w));
        return (!picky).then(|| "can't be cast, for no reason in its text".into());
    }
    d.step(ME, first).ok()?;
    let most = if watch.is_some() { 260 } else { 120 };
    let mut targeted = false;
    let mut resolved = false;
    for step in 0..most {
        if !resolved
            && matches!(
                d.session.state().decision().clone(),
                DecisionState::Priority
            )
            && d.session.state().stack().is_empty()
        {
            resolved = true;
            let st = d.session.state();
            let there = st
                .players()
                .iter()
                .flat_map(|p| p.battlefield.iter())
                .any(|&o| st.object(o).is_some_and(|o| o.card_def == card));
            let stays = types.intersects(CardTypeMask::PERMANENT) && !text.contains("acrifice");
            if stays && !there {
                return Some("gone at once".into());
            }
            let spell = types.intersects(CardTypeMask::INSTANT | CardTypeMask::SORCERY);
            if spell && !targeted && must_target(text) {
                return Some("says target, asked for none".into());
            }
        }
        let Some(who) = d.session.current_actor() else {
            break;
        };
        let all = d.session.legal_actions(who);
        let casting = matches!(
            d.session.state().decision().clone(),
            DecisionState::CastingSequence
        );
        let moves: Vec<_> = all
            .iter()
            .filter(|a| {
                !matches!(
                    a,
                    Action::Concede | Action::CancelCast | Action::RemoveAttacker { .. }
                )
            })
            .collect();
        if moves.is_empty() {
            if casting && all.contains(&Action::CancelCast) {
                if !resolved {
                    return Some("can't finish casting".into());
                }
                d.step(who, Action::CancelCast).ok()?;
                continue;
            }
            return Some(format!(
                "nobody can move: {}",
                kind(&d.session.state().decision().clone())
            ));
        }
        // Until it has resolved nothing else is played, so what goes wrong is this card's doing.
        let quiet = |a: &&&Action| {
            matches!(
                a,
                Action::PassPriority | Action::ConfirmAttackers | Action::ConfirmBlockers
            )
        };
        // The card's own abilities are what this is about.
        let own = |a: &&&Action| {
            let (Action::BeginActivate { object, .. } | Action::TapMana { object, .. }) = a else {
                return false;
            };
            let there = d.session.state().object(*object);
            there.is_some_and(|o| o.card_def == card)
        };
        // One thing after another: with ten on the stack, the targets are dead before it's their turn.
        let waits = watch.is_some() && !d.session.state().stack().is_empty();
        let choice = if (!resolved || waits) && !casting && moves.iter().any(|a| quiet(&a)) {
            moves.iter().find(quiet).unwrap()
        } else if watch.is_some() && moves.iter().any(|a| own(&a)) && next(&mut seed, 3) > 0 {
            let own: Vec<_> = moves.iter().filter(own).collect();
            own[next(&mut seed, own.len())]
        } else {
            &moves[next(&mut seed, moves.len())]
        };
        let a = (*choice).clone();
        targeted |= matches!(a, Action::SelectTarget { .. });
        let was = kind(&d.session.state().decision().clone());
        if let Some(w) = &mut watch {
            w.before(d.session.state(), &a);
        }
        let done = d.step(who, a.clone());
        if let Some(w) = &mut watch {
            w.after(d.session.state());
        }
        if let Err(e) = done {
            let name = format!("{a:?}");
            let name = name.split([' ', '{', '(']).next().unwrap();
            let e = format!("{e:?}")
                .chars()
                .filter(|c| !c.is_ascii_digit())
                .take(110)
                .collect::<String>();
            let when = if resolved { "later, " } else { "" };
            return Some(format!("{when}{name} refused ({was}): {e}"));
        }
        if step > 60 && resolved && d.session.state().turn_number() > 8 {
            break;
        }
    }
    (!resolved).then(|| "never resolves".into())
}

fn kind(d: &DecisionState) -> String {
    format!("{d:?}")
        .chars()
        .take_while(|c| *c != ' ' && *c != '{')
        .collect::<String>()
        + &match d {
            DecisionState::Prompt { request } => {
                let r = format!("{request:?}");
                format!(" {}", r.split([' ', '{']).next().unwrap())
            }
            _ => String::new(),
        }
}

/// By kind of effect, with the share that never did anything. Then each of them.
fn list_the_lazy(all: Vec<(String, Did)>) {
    let mut kinds: BTreeMap<String, (u32, Vec<String>)> = BTreeMap::new();
    let mut seen = 0;
    for (name, did) in &all {
        for (what, &(times, changed, ref nothing)) in did {
            seen += 1;
            for (word, &n) in nothing {
                let k = kinds.entry(format!("\"{word}\" is nothing")).or_default();
                k.0 += 1;
                if n == times && times >= 2 {
                    k.1.push(format!("{name} ({what}, {times} times)"));
                }
            }
            let kind = what.split_once(": ").map_or("mana", |(_, ops)| ops);
            for op in kind.split('+') {
                let k = kinds.entry(op.to_string()).or_default();
                k.0 += 1;
                if changed == 0 && times >= 2 {
                    k.1.push(format!("{name} ({what}, {times} times)"));
                }
            }
        }
    }
    println!("{} cards, {seen} things of theirs resolved", all.len());
    let mut kinds: Vec<_> = kinds.into_iter().filter(|k| !k.1.1.is_empty()).collect();
    kinds.sort_by_key(|(_, (n, bad))| std::cmp::Reverse(bad.len() * 1000 / *n as usize));
    for (op, (n, mut bad)) in kinds {
        bad.sort();
        let what = if op.starts_with('"') {
            "each time"
        } else {
            "never did anything"
        };
        println!("\n{op}: {} of {n} {what}", bad.len());
        for b in bad.iter() {
            println!("  {b}");
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let partly = args.iter().any(|a| a == "--partly");
    let nothing = args.iter().any(|a| a == "--nothing");
    let only = args.get(2).filter(|a| !a.starts_with("--"));
    let real = CardDatabase::decode_bytes(&std::fs::read(&args[0]).unwrap()).unwrap();
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    for line in std::io::BufReader::new(std::fs::File::open(&args[1]).unwrap()).lines() {
        let v: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        // Reminder text explains what isn't this card's own.
        let raw = v["oracle_text"].as_str().unwrap_or("");
        let mut depth = 0;
        let text = raw.chars().filter(|c| {
            depth += i32::from(*c == '(');
            let keep = depth == 0;
            depth -= i32::from(*c == ')');
            keep
        });
        texts.insert(v["oracle_id"].as_str().unwrap_or("").into(), text.collect());
    }
    let db = Arc::new(table(&real));
    // EVERY=50 plays one card in fifty.
    let every: usize = std::env::var("EVERY").map_or(1, |n| n.parse().unwrap());
    // With PART=7 the seventh of each, so fifty runs make a whole.
    let part: usize = std::env::var("PART").map_or(0, |n| n.parse().unwrap());
    let cards: Vec<(CardDefId, String, String)> = real
        .to_bundle()
        .cards
        .iter()
        .filter(|c| (c.fully_supported || partly) && only.is_none_or(|n| *n == c.name))
        .skip(part)
        .step_by(every)
        .map(|c| {
            let text = texts.get(&c.oracle_id).cloned().unwrap_or_default();
            (db.id_by_oracle(&c.oracle_id).unwrap(), c.name.clone(), text)
        })
        .collect();
    std::panic::set_hook(Box::new(|_| {}));
    let found: Mutex<BTreeMap<String, Vec<String>>> = Mutex::default();
    let lazy: Mutex<Vec<(String, Did)>> = Mutex::default();
    let at = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from) {
            s.spawn(|| {
                while let Some((id, name, text)) = cards.get(at.fetch_add(1, Ordering::Relaxed)) {
                    if nothing {
                        let mut did = Did::new();
                        for n in 0..GAMES {
                            let seed = u64::from(id.0) * GAMES + n;
                            let _ = catch_unwind(AssertUnwindSafe(|| {
                                play(&db, *id, text, seed, Some(&mut did))
                            }));
                        }
                        lazy.lock().unwrap().push((name.clone(), did));
                        continue;
                    }
                    let r = catch_unwind(AssertUnwindSafe(|| {
                        play(&db, *id, text, u64::from(id.0) + 1, None)
                    }));
                    let wrong = r.unwrap_or_else(|e| {
                        let m = e.downcast_ref::<String>().cloned();
                        let m = m.or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_string()));
                        let m = m
                            .unwrap_or_default()
                            .replace(|c: char| c.is_ascii_digit(), "");
                        Some(format!("CRASH {}", m.chars().take(120).collect::<String>()))
                    });
                    if let Some(w) = wrong {
                        found
                            .lock()
                            .unwrap()
                            .entry(w)
                            .or_default()
                            .push(name.clone());
                    }
                }
            });
        }
    });
    if nothing {
        return list_the_lazy(lazy.into_inner().unwrap());
    }
    let mut found: Vec<_> = found.into_inner().unwrap().into_iter().collect();
    found.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    let bad: usize = found.iter().map(|f| f.1.len()).sum();
    println!(
        "{} cards played, {bad} with something to look at",
        cards.len()
    );
    for (what, mut names) in found {
        names.sort();
        println!(
            "\n{what}: {}\n  {}",
            names.len(),
            names
                .iter()
                .take(200)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}
