//! The table a scenario starts with, and whether what it expects is true.

use std::sync::Arc;

use magic_engine::{
    Action, DecisionState, DeckSpec, GameConfig, GameState, MatchSession, ObjectFlags, ObjectId,
    PlayerId, TargetRef,
};
use magic_ir::{
    AbilityDef, Amount, CardDatabase, CardDefId, CardLayout, CardTypeMask, ColorMask, CounterId,
    ReplacementAbility, ReplacementWith, TriggerSubject, Zone,
};

use crate::script::{Expect, Scenario};

pub fn seat(who: &str) -> PlayerId {
    PlayerId(who.bytes().next().map_or(0, |b| b - b'A'))
}

/// Lower case, without "Token" and punctuation: names are written in different ways.
pub fn plain(name: &str) -> String {
    let name = name.trim().trim_end_matches(" Token");
    let letters = name.to_lowercase();
    let flat = |c| match c {
        'á' | 'â' | 'à' | 'ä' | 'ã' => 'a',
        'é' | 'ê' | 'è' | 'ë' => 'e',
        'í' | 'î' | 'ï' => 'i',
        'ó' | 'ô' | 'ö' => 'o',
        'ú' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        c => c,
    };
    letters
        .chars()
        .map(flat)
        .filter(|c| c.is_alphanumeric() || *c == '/')
        .collect()
}

fn find(db: &CardDatabase, name: &str) -> Option<CardDefId> {
    // "Fire // Ice" goes by its first half.
    let name = name.split(" // ").next().unwrap_or(name);
    let one_side = || {
        let want = plain(name);
        let is = |c: &&magic_ir::CardDef| {
            plain(&c.name) == want || c.faces.iter().any(|f| plain(&f.name) == want)
        };
        db.cards
            .iter()
            .find(is)
            .and_then(|c| db.id_by_name(&c.name))
    };
    db.id_by_name(name).or_else(one_side)
}

/// Whether a card that turns over is meant by its other side.
fn names_the_back(card: &magic_ir::CardDef, name: &str) -> bool {
    matches!(card.layout, CardLayout::Transform | CardLayout::ModalDfc)
        && card
            .faces
            .get(1)
            .is_some_and(|back| plain(&back.name) == plain(name))
}

/// Whether it's put there with a choice or counters that only entering brings.
fn enters_with_something(db: &CardDatabase, card: CardDefId) -> bool {
    let Some(face) = db.get(card).and_then(|c| c.faces.first()) else {
        return false;
    };
    const WITH_COUNTERS: [&str; 10] = [
        "modular",
        "graft",
        "vanishing",
        "fading",
        "sunburst",
        "bloodthirst",
        "unleash",
        "riot",
        "tribute",
        "dethrone",
    ];
    face.abilities.iter().any(|a| match a {
        AbilityDef::Keyword(k) => {
            let name = db.keyword_name(k.keyword.keyword);
            name.is_some_and(|n| WITH_COUNTERS.contains(&n))
        }
        AbilityDef::Replacement(r) if r.replacement.self_replacement => match &r.replacement.with {
            ReplacementWith::ZoneChange { mod_spec } => {
                !mod_spec.etb_choices.is_empty()
                    || mod_spec.copy.is_some()
                    || mod_spec.counters.is_some()
                    || mod_spec.additional_counters.is_some()
            }
            _ => false,
        },
        AbilityDef::Replacement(r) => {
            matches!(own_counters(r), Some(None))
        }
        _ => false,
    })
}

/// "This enters with three counters on it": which and how many. `Some(None)`: not a plain number.
fn own_counters(r: &ReplacementAbility) -> Option<Option<(CounterId, u32)>> {
    let r = &r.replacement;
    let itself = r.replaces.filter.object == Some(TriggerSubject::SelfObj);
    let ReplacementWith::ZoneChange { mod_spec } = &r.with else {
        return None;
    };
    let (counter, n) = mod_spec.counters.as_ref().filter(|_| itself)?;
    Some(match &**n {
        Amount::Const { n } if r.condition.is_none() => {
            u32::try_from(*n).ok().map(|n| (*counter, n))
        }
        _ => None,
    })
}

/// Everything in its place before the first turn begins, and nobody has a hand but what's given.
pub fn set_up(
    db: &Arc<CardDatabase>,
    s: &Scenario,
) -> Result<MatchSession, (&'static str, String)> {
    let mountain = find(db, "Mountain").unwrap();
    let deck = DeckSpec {
        commanders: vec![],
        mainboard: vec![mountain; 71],
        sideboard: vec![],
    };
    let config = GameConfig {
        player_count: s.players,
        ..GameConfig::standard_1v1()
    };
    let decks = vec![deck; usize::from(s.players)];
    let mut game = MatchSession::new(Arc::clone(db), config, decks, 7)
        .map_err(|e| ("can't start", format!("{e:?}")))?;
    let mut cards: Vec<(PlayerId, Zone, CardDefId)> = Vec::new();
    let mut tapped = Vec::new();
    let mut turned = Vec::new();
    // The last one put on a library is its top card, and a list goes down from the top.
    let (library, rest): (Vec<_>, Vec<_>) = s.setup.iter().partition(|p| p.zone == "library");
    for p in library.into_iter().rev().chain(rest) {
        let Some(card) = find(db, &p.card) else {
            return Err(("no such card", p.card.clone()));
        };
        let def = db.get(card).unwrap();
        if !def.fully_supported {
            return Err(("not automatic", p.card.clone()));
        }
        let zone = match p.zone.as_str() {
            "battlefield" => Zone::Battlefield,
            "hand" => Zone::Hand,
            "library" => Zone::Library,
            "graveyard" => Zone::Graveyard,
            "exile" => Zone::Exile,
            _ => Zone::Command,
        };
        if zone == Zone::Battlefield && enters_with_something(db, card) {
            return Err(("enters with something", p.card.clone()));
        }
        let aura = db.subtype_id("Aura");
        let aura = def
            .faces
            .iter()
            .any(|f| f.characteristics.subtypes.iter().any(|s| Some(*s) == aura));
        if zone == Zone::Battlefield && aura {
            return Err(("enters with something", p.card.clone()));
        }
        for _ in 0..p.n {
            cards.push((seat(&p.who), zone, card));
            tapped.push(p.tapped && zone == Zone::Battlefield);
            turned.push(zone == Zone::Battlefield && names_the_back(def, &p.card));
        }
    }
    for i in 0..s.players {
        let who = PlayerId(i);
        let name = char::from(b'A' + i);
        if !s.cleared.contains(&format!("{name} library")) {
            cards.extend(std::iter::repeat_n((who, Zone::Library, mountain), 71));
        }
    }
    game.arrange(&cards, 0);
    for i in 0..tapped.len() {
        let (who, zone, card) = cards[i];
        if zone != Zone::Battlefield {
            continue;
        }
        // Which one of a player's permanents this is, in the order they were put there.
        let on_table = |c: &(PlayerId, Zone, CardDefId)| c.0 == who && c.1 == Zone::Battlefield;
        let nth = cards[..i].iter().filter(|c| on_table(c)).count();
        let id = game.state().player(who).unwrap().battlefield[nth];
        if tapped[i] {
            game.arrange_tapped(id);
        }
        if turned[i] {
            game.arrange_turned(id);
        }
        for a in &db.get(card).unwrap().faces[usize::from(turned[i])].abilities {
            if let AbilityDef::Replacement(r) = a
                && let Some(Some((counter, n))) = own_counters(r)
            {
                game.arrange_with(id, counter, n);
            }
        }
    }
    game.arrange_counters();
    for (who, life) in &s.life {
        game.arrange_life(seat(who), *life);
    }
    while matches!(game.state().decision(), DecisionState::Mulligan) {
        let who = game.current_actor().ok_or(("can't start", String::new()))?;
        game.apply_action(who, Action::KeepHand)
            .map_err(|e| ("can't start", format!("{e:?}")))?;
    }
    if game.state().active_player() != PlayerId(0) {
        return Err(("can't start", "somebody else begins".into()));
    }
    Ok(game)
}

/// Every name it goes by.
pub fn names(state: &GameState, id: ObjectId) -> Vec<String> {
    let mut out = vec![plain(&magic_engine::world::name(state, id))];
    let Some(o) = state.object(id) else {
        return out;
    };
    // Foretold cards and the like keep their name for the script.
    if o.is_face_down() && matches!(o.zone, Zone::Battlefield | Zone::Stack) {
        return vec!["nameless".into()];
    }
    let rare = state.rare(id);
    if let Some(e) = state.evaluate_board().get(id)
        && let Some(n) = &e.name_override
    {
        out = vec![plain(n)];
    } else if rare.is_none_or(|r| r.token_spec.is_none()) {
        let copied = rare.and_then(|r| r.copiable.as_ref());
        let card = state.db().get(copied.map_or(o.card_def, |c| c.card_def));
        // On the table it's only the side that's up.
        if o.zone != Zone::Battlefield
            && let Some(c) = card
        {
            out.push(plain(&c.name));
            let both: Vec<&str> = c.faces.iter().map(|f| &*f.name).collect();
            out.push(plain(&both.join(" // ")));
            out.extend(c.faces.iter().map(|f| plain(&f.name)));
        }
    }
    out
}

pub fn is_called(state: &GameState, id: ObjectId, name: &str) -> bool {
    // "Silvercoat Lion:1", "Silvercoat Lion[no copy]".
    let copy = name
        .rsplit_once(':')
        .filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit()));
    let name = copy.map_or(name, |(name, _)| name);
    let name = name
        .split('[')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(name);
    let want = plain(name);
    names(state, id).contains(&want)
}

pub fn target_is(state: &GameState, target: TargetRef, name: &str) -> bool {
    let name = name.trim_start_matches("targetPlayer=");
    match target {
        TargetRef::Player { id } => name == format!("Player{}", char::from(b'A' + id.0)),
        TargetRef::Object { id } => is_called(state, id, name),
        TargetRef::Stack { id } => state
            .stack_entries()
            .iter()
            .position(|e| e.id == id)
            .and_then(|i| state.stack().get(i).copied())
            .is_some_and(|o| is_called(state, o, name)),
    }
}

/// All that's on the table under this player's control, or anybody's.
pub fn permanents(state: &GameState, who: Option<PlayerId>) -> Vec<ObjectId> {
    let board = state.evaluate_board();
    let all = state.players().iter().flat_map(|p| p.battlefield.iter());
    all.copied()
        .filter(|&id| !state.object(id).is_none_or(|o| o.is_phased_out()))
        .filter(|&id| who.is_none_or(|w| board.get(id).is_some_and(|e| e.controller == w)))
        .collect()
}

fn called(state: &GameState, who: Option<&String>, card: &str) -> Vec<ObjectId> {
    let mut all = permanents(state, who.map(|w| seat(w)));
    all.retain(|&id| is_called(state, id, card));
    all
}

fn is_tapped(state: &GameState, id: ObjectId) -> bool {
    let o = state.object(id);
    o.is_some_and(|o| o.flags.contains(ObjectFlags::TAPPED))
}

/// "FirstStrike" as "first strike".
fn spaced(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

const KEYWORDS: [&str; 24] = [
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
    "fear",
    "intimidate",
    "shadow",
    "flash",
    "skulk",
    "horsemanship",
    "infect",
    "wither",
    "changeling",
    "prowess",
];

/// What isn't as expected, or nothing. `None` if we can't tell.
pub fn wrong(game: &MatchSession, e: &Expect) -> Option<String> {
    let state = game.state();
    let db = state.db();
    let board = state.evaluate_board();
    let differ = |what: String, want: String, is: String| {
        Some(if want == is {
            String::new()
        } else {
            format!("{what}: {want}, here {is}")
        })
    };
    match e {
        Expect::Life { who, n } => {
            let life = state.player(seat(who))?.life;
            differ(format!("life of {who}"), n.to_string(), life.to_string())
        }
        Expect::Count {
            zone,
            who,
            card,
            n,
            token,
        } => {
            let all: Vec<ObjectId> = match zone.as_str() {
                "battlefield" => permanents(state, who.as_deref().map(seat)),
                z => {
                    let whose = who.as_deref().map(seat);
                    let players = state.players().iter();
                    players
                        .filter(|p| whose.is_none_or(|w| w == p.id))
                        .flat_map(|p| match z {
                            "graveyard" => &p.graveyard,
                            "hand" => &p.hand,
                            "library" => &p.library,
                            "exile" => &p.exile,
                            _ => &p.command,
                        })
                        .copied()
                        .collect()
                }
            };
            let is = |id: &&ObjectId| {
                card.as_ref().is_none_or(|c| is_called(state, **id, c))
                    && (!token || state.object(**id).is_some_and(|o| o.is_token()))
            };
            let what = card.as_deref().unwrap_or("cards");
            let whose = who.as_deref().unwrap_or("all");
            let count = all.iter().filter(is).count();
            differ(
                format!("{what} in {whose}'s {zone}"),
                n.to_string(),
                count.to_string(),
            )
        }
        Expect::Size {
            who,
            card,
            size,
            every,
        } => {
            let sizes: Vec<(i32, i32)> = called(state, Some(who), card)
                .into_iter()
                .filter_map(|id| Some(board.get(id)?.pt.map_or((0, 0), |p| (p.power, p.toughness))))
                .collect();
            let fits = match every {
                true => !sizes.is_empty() && sizes.iter().all(|s| s == size),
                false => sizes.contains(size),
            };
            Some(match fits {
                true => String::new(),
                false => format!("size of {who}'s {card}: {size:?}, here {sizes:?}"),
            })
        }
        Expect::Counters {
            who,
            card,
            counter,
            n,
        } => {
            let id = counter_named(db, counter);
            let all = called(state, who.as_ref(), card);
            let counts: Vec<u32> = all
                .iter()
                .map(|&o| id.map_or(0, |c| state.counter_count(o, c)))
                .collect();
            Some(match counts.contains(n) {
                true => String::new(),
                false => format!("{counter} on {card}: {n}, here {counts:?}"),
            })
        }
        Expect::PlayerCounters { who, counter, n } => {
            let p = state.player(seat(who))?;
            let is = match counter.as_str() {
                "POISON" => p.poison,
                "ENERGY" => p.energy,
                "EXPERIENCE" => p.experience,
                "RAD" => p.rad,
                _ => return None,
            };
            differ(format!("{counter} of {who}"), n.to_string(), is.to_string())
        }
        Expect::Tapped {
            who,
            card,
            tapped,
            n,
        } => {
            let all = called(state, who.as_ref(), card);
            let count = all
                .iter()
                .filter(|&&id| is_tapped(state, id) == *tapped)
                .count();
            let word = if *tapped { "tapped" } else { "untapped" };
            match n {
                Some(n) => differ(format!("{word} {card}"), n.to_string(), count.to_string()),
                None if all.is_empty() => Some(format!("{word} {card}: there is none")),
                None => differ(
                    format!("{word} {card}"),
                    all.len().to_string(),
                    count.to_string(),
                ),
            }
        }
        Expect::Keyword {
            who,
            card,
            keyword,
            has,
            n,
        } => {
            let word = spaced(keyword);
            if !KEYWORDS.contains(&word.as_str()) {
                return None;
            }
            let all = called(state, Some(who), card);
            if let Some(n) = n.filter(|n| *n != all.len()) {
                return Some(format!("{card} of {who}: {n}, here {}", all.len()));
            }
            let id = db.keyword_id(&word);
            let with = |o: &ObjectId| {
                board
                    .get(*o)
                    .is_some_and(|e| e.keywords.iter().any(|k| Some(*k) == id))
            };
            let fits = !all.is_empty() && all.iter().any(with) == *has;
            Some(match fits {
                true => String::new(),
                false => format!("{card} has {word}: {has}, here {} of them", all.len()),
            })
        }
        Expect::Type { card, what, has } => {
            let all = called(state, None, card);
            let want = plain(what);
            let is = |o: &ObjectId| {
                let Some(e) = board.get(*o) else { return false };
                let types = [
                    ("artifact", CardTypeMask::ARTIFACT),
                    ("creature", CardTypeMask::CREATURE),
                    ("enchantment", CardTypeMask::ENCHANTMENT),
                    ("land", CardTypeMask::LAND),
                    ("planeswalker", CardTypeMask::PLANESWALKER),
                    ("battle", CardTypeMask::BATTLE),
                    ("kindred", CardTypeMask::KINDRED),
                ];
                types
                    .iter()
                    .any(|(n, t)| *n == want && e.types.contains(*t))
                    || e.subtypes
                        .iter()
                        .any(|s| db.subtype_name(*s).is_some_and(|s| plain(s) == want))
                    || (e.has_all_creature_types && !types.iter().any(|(n, _)| *n == want))
            };
            let fits = !all.is_empty() && all.iter().any(is) == *has;
            Some(match fits {
                true => String::new(),
                false => format!("{card} is {what}: {has}, here not so, of {}", all.len()),
            })
        }
        Expect::Color {
            who,
            card,
            colors,
            has,
        } => {
            let all = called(state, Some(who), card);
            let of = |c: char| match c.to_ascii_uppercase() {
                'W' => ColorMask::W,
                'U' => ColorMask::U,
                'B' => ColorMask::B,
                'R' => ColorMask::R,
                'G' => ColorMask::G,
                _ => ColorMask::empty(),
            };
            let want = colors.chars().fold(ColorMask::empty(), |m, c| m | of(c));
            let is = |o: &ObjectId| board.get(*o).is_some_and(|e| e.colors.contains(want));
            let fits = !all.is_empty() && all.iter().any(is) == *has;
            Some(match fits {
                true => String::new(),
                false => format!("{card} is {colors}: {has}, here not so, of {}", all.len()),
            })
        }
        Expect::Attached { who, card, to, has } => {
            let on = |o: &ObjectId| state.object(*o).and_then(|o| o.attached_to);
            let all = called(state, Some(who), card);
            let is = all.iter().filter_map(on).any(|h| is_called(state, h, to));
            differ(format!("{card} on {to}"), has.to_string(), is.to_string())
        }
        Expect::Damage { who, card, n } => {
            let all = called(state, Some(who), card);
            let damage: Vec<u32> = all
                .iter()
                .filter_map(|&o| state.object(o).map(|o| o.damage_marked as u32))
                .collect();
            Some(match damage.contains(n) {
                true => String::new(),
                false => format!("damage on {card}: {n}, here {damage:?}"),
            })
        }
        Expect::Stack { n } => {
            let is = state.stack().len();
            differ("on the stack".into(), n.to_string(), is.to_string())
        }
        Expect::Playable { who, text, has } => {
            let who = seat(who);
            let is = !crate::play::moves_like(game, who, text).is_empty();
            differ(format!("could \"{text}\""), has.to_string(), is.to_string())
        }
        Expect::Over { who, won, has } => {
            let winner = match state.decision() {
                DecisionState::GameOver { winner } => *winner,
                _ => None,
            };
            let lost = state.player(seat(who))?.lost;
            let is = if *won {
                winner == Some(seat(who))
            } else {
                lost || winner.is_some_and(|w| w != seat(who))
            };
            let word = if *won { "won" } else { "lost" };
            differ(format!("{who} has {word}"), has.to_string(), is.to_string())
        }
    }
}

/// "P1P1" is "+1/+1", "M1M1" is "-1/-1", and the others are called what they are.
fn counter_named(db: &CardDatabase, name: &str) -> Option<magic_ir::CounterId> {
    let sized = |s: &str| {
        let b = s.as_bytes();
        let sign = |c: u8| match c {
            b'P' => Some('+'),
            b'M' => Some('-'),
            _ => None,
        };
        (b.len() == 4).then_some(())?;
        let (p, t) = (sign(b[0])?, sign(b[2])?);
        Some(format!("{p}{}/{t}{}", char::from(b[1]), char::from(b[3])))
    };
    let want = sized(name).unwrap_or_else(|| name.replace('_', " "));
    let is = |c: &&String| {
        c.eq_ignore_ascii_case(&want) || plain(c) == plain(&want) && !want.contains('/')
    };
    let there = db.tables.counters.iter().find(is)?;
    db.counter_id(there)
}
