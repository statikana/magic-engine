//! What cards give to others in quotes: "gains "When this creature dies, draw a card"", a token with
//! "Sacrifice this creature: Add {C}", an emblem. The cards keep only the text, so all of them are
//! compiled here, once each, into a table the engine looks them up in.
//!
//! Also the last look at a finished card: whether it asks for something the engine doesn't do yet.
//! Then the card says so, instead of leaving that part out without a word.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use magic_ir::{
    AbilityDef, COUNTER_RULES, CardDef, FACE_DOWN_WARD, HANDED_RULES, KeywordId, LayerMod,
    NAMED_TOKENS, Quoted, StaticBody, THE_RING, UnsupportedReason,
};
use serde_json::Value;

use crate::compile_card;
use crate::input::RawCardInput;
use crate::intern::Interner;
use crate::parser::card::{compile_quoted, unsupported_ability};
use crate::parser::shorthand::{Handed, handed, is_a_name};
use crate::parts;
use magic_ir::EventDetail;
use magic_ir::dungeon::{DUNGEONS, Dungeon, Room};

/// What the card language can say and the engine never looks at. `tests/engine_reads_all.rs` finds
/// these in the engine's source and keeps the list true.
static UNREAD: LazyLock<BTreeSet<&str>> =
    LazyLock::new(|| include_str!("unread.txt").lines().collect());

/// Compiles every ability that is given to something else, and marks the cards that give one
/// nobody can carry out.
pub(crate) fn compile_all(cards: &mut [CardDef], interner: &mut Interner) -> Quoted {
    let mut table = BTreeMap::new();
    let mut emblems: Vec<CardDef> = vec![emblem_card(THE_RING, interner)];
    let mut into_dungeons = false;
    let named = NAMED_TOKENS.iter().map(|(_, text)| text);
    let all = named.chain(&HANDED_RULES).chain(&magic_ir::JACE);
    for text in all.chain([&FACE_DOWN_WARD]) {
        let mut given = compile_quoted(text, interner);
        let more = given.iter().flat_map(|ab| said_by_static(ab, interner));
        let more: Vec<_> = more.collect();
        given.extend(more);
        table.insert((*text).to_string(), given);
    }
    for (_, text) in COUNTER_RULES {
        let given = compile_quoted(text, interner);
        let said = given.iter().flat_map(|ab| said_by_static(ab, interner));
        let said = said.collect();
        table.insert(text.to_string(), said);
    }
    for card in cards {
        for face in &mut card.faces {
            let more: Vec<AbilityDef> = face
                .abilities
                .iter()
                .flat_map(|ab| said_by_static(ab, interner))
                .collect();
            face.abilities.extend(more);
        }
        for face in &mut card.faces {
            let mut also = Vec::new();
            for ab in &mut face.abilities {
                if matches!(ab, AbilityDef::Unsupported(_)) {
                    card.fully_supported = false;
                    continue;
                }
                let Ok(mut all) = serde_json::to_value(&*ab) else {
                    continue;
                };
                let mut found = Found::default();
                let itself = format!("{}: {}", card.name, says(ab));
                let keeps_itself = this_ability(&mut all, &itself);
                if spell_out(&mut all, interner, &mut found.left_out) | keeps_itself {
                    match serde_json::from_value(all.clone()) {
                        Ok(more) => *ab = more,
                        Err(_) => found.left_out = true,
                    }
                }
                if keeps_itself {
                    table.insert(itself, vec![ab.clone()]);
                }
                walk(&all, &mut found);
                found.left_out |= says_something_unread(&*ab);
                let mut missing = false;
                let mut given = Given {
                    table: &mut table,
                    emblems: &mut emblems,
                    into_dungeons: &mut into_dungeons,
                    interner,
                };
                missing |= given.lacks(found, 0);
                if missing {
                    let (text, span) = match &*ab {
                        AbilityDef::Activated(a) => (a.text.clone(), a.span),
                        AbilityDef::Triggered(t) => (t.text.clone(), t.span),
                        AbilityDef::Spell(s) => (None, s.span),
                        _ => (None, magic_ir::Span::default()),
                    };
                    let left_out = unsupported_ability(
                        UnsupportedReason::Unparsed,
                        text.unwrap_or_default(),
                        span,
                        vec![span],
                    );
                    // A spell is played by hand then. Anything else does what it can, and says so.
                    if matches!(ab, AbilityDef::Spell(_)) {
                        *ab = left_out;
                    } else {
                        also.push(left_out);
                    }
                    card.fully_supported = false;
                }
            }
            // The same spell, cast another way: cleave, overload, with a gift.
            for other in [
                &face.cleaved_spell_spec,
                &face.gift_promised_spell_spec,
                &face.fused_spell_spec,
            ] {
                if let Some(spell) = other
                    && says_something_unread(spell)
                {
                    also.push(unsupported_ability(
                        UnsupportedReason::Unparsed,
                        String::new(),
                        spell.span,
                        vec![spell.span],
                    ));
                    card.fully_supported = false;
                }
            }
            face.abilities.extend(also);
        }
    }
    if into_dungeons {
        emblems.extend(DUNGEONS.iter().map(|d| dungeon_card(d, interner)));
    }
    table.retain(|_, abilities| {
        !abilities.is_empty()
            && !abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Unsupported(_)))
    });
    emblems.retain(|e| e.fully_supported);
    Quoted {
        abilities: table,
        emblems,
    }
}

/// Everything that's given, by its text.
struct Given<'a> {
    table: &'a mut BTreeMap<String, Vec<AbilityDef>>,
    emblems: &'a mut Vec<CardDef>,
    into_dungeons: &'a mut bool,
    interner: &'a mut Interner,
}

impl Given<'_> {
    /// Compiles what isn't there yet, and what that gives in turn: a token with "When this token dies,
    /// create a token with 'When this token dies, …'". Says whether anything of it can't be carried out.
    fn lacks(&mut self, found: Found, depth: u8) -> bool {
        let mut missing = found.left_out;
        *self.into_dungeons |= found.into_dungeons;
        for (text, itself, names_giver) in found.texts_of_statics {
            let itself = serde_json::from_value(itself).ok();
            // On its own it would take the name for a creature type: "aim counters on Hankyu".
            if names_giver && let Some(ability) = itself {
                self.table.insert(text, vec![ability]);
                continue;
            }
            let given = self
                .table
                .entry(text)
                .or_insert_with_key(|t| compile_quoted(t, self.interner));
            let lost = |a: &AbilityDef| matches!(a, AbilityDef::Unsupported(_));
            if (given.is_empty() || given.iter().any(lost))
                && let Some(ability) = itself
            {
                *given = vec![ability];
            }
        }
        for emblem in found.emblems {
            let text = emblem.join("\n");
            if !self.emblems.iter().any(|e| e.oracle_id == text) {
                let mut card = emblem_card(&text, self.interner);
                for ab in card.faces.iter().flat_map(|f| &f.abilities) {
                    let mut gives = Found::default();
                    if let Ok(v) = serde_json::to_value(ab) {
                        walk(&v, &mut gives);
                    }
                    card.fully_supported &= depth >= 3 || !self.lacks(gives, depth + 1);
                }
                self.emblems.push(card);
            }
            let mut like_it = self.emblems.iter().filter(|e| e.oracle_id == text);
            missing |= like_it.any(|e| !e.fully_supported);
        }
        for text in found.texts {
            missing |= self.lacks_of(text, depth);
        }
        missing
    }

    fn lacks_of(&mut self, text: String, depth: u8) -> bool {
        if !self.table.contains_key(&text) {
            let mut all = compile_with_itself(&text, self.interner);
            for ab in &mut all {
                let Ok(mut v) = serde_json::to_value(&*ab) else {
                    continue;
                };
                let mut left_out = false;
                if spell_out(&mut v, self.interner, &mut left_out)
                    && let Ok(more) = serde_json::from_value(v)
                {
                    *ab = more;
                }
            }
            self.table.insert(text.clone(), all);
        }
        let given = &self.table[&text];
        let lost =
            |a: &AbilityDef| matches!(a, AbilityDef::Unsupported(_)) || says_something_unread(a);
        let mut missing = given.is_empty() || given.iter().any(lost);
        // "When it dies, create a token that's a copy of it" has itself in it again.
        if depth < 3 {
            for v in given
                .iter()
                .filter_map(|ab| serde_json::to_value(ab).ok())
                .collect::<Vec<_>>()
            {
                let mut found = Found::default();
                walk(&v, &mut found);
                missing |= self.lacks(found, depth + 1);
            }
        }
        missing
    }
}

fn says(ab: &AbilityDef) -> &str {
    let text = match ab {
        AbilityDef::Activated(a) => a.text.as_deref(),
        AbilityDef::Triggered(t) => t.text.as_deref(),
        _ => None,
    };
    text.unwrap_or_default()
}

/// "It becomes a copy of that creature, except it has this ability": this one, by the name it has in
/// the table. Says whether there was one like that.
fn this_ability(v: &mut Value, name: &str) -> bool {
    match v {
        Value::Object(m) => {
            let mut any = false;
            if m.get("keep_this_ability") == Some(&Value::Bool(true))
                && let Some(Value::Array(texts)) = m.get_mut("added_ability_texts")
            {
                texts.push(name.into());
                m.insert("keep_this_ability".into(), false.into());
                any = true;
            }
            m.values_mut()
                .fold(any, |any, x| this_ability(x, name) | any)
        }
        Value::Array(a) => a
            .iter_mut()
            .fold(false, |any, x| this_ability(x, name) | any),
        _ => false,
    }
}

/// The keyword itself is given apart from what it stands for.
fn compile_said(text: &str, interner: &mut Interner) -> Vec<AbilityDef> {
    let mut all = compile_quoted(text, interner);
    // Exiled by what gives it this, and not by what has it.
    let exiled = "the exiled card";
    if text.contains(exiled) && !text.replace(exiled, "").to_lowercase().contains("exile") {
        return Vec::new();
    }
    if is_a_name(text) {
        all.retain(|a| !matches!(a, AbilityDef::Keyword(_)));
    }
    all
}

fn compile_with_itself(text: &str, interner: &mut Interner) -> Vec<AbilityDef> {
    let mut all = compile_said(text, interner);
    for ab in &mut all {
        if let Ok(mut v) = serde_json::to_value(&*ab)
            && this_ability(&mut v, text)
            && let Ok(again) = serde_json::from_value(v)
        {
            *ab = again;
        }
    }
    all
}

/// Whether it uses a part of the card language that no code in the engine reads.
fn says_something_unread<T: serde::Serialize>(what: &T) -> bool {
    !unread(what).is_empty()
}

pub(crate) fn unread<T: serde::Serialize>(what: &T) -> Vec<String> {
    let mut parts: Vec<String> = parts::used_by(what).into_iter().collect();
    parts.retain(|p| UNREAD.contains(p.as_str()));
    parts
}

/// Why this ability isn't automatic, if it isn't.
pub(crate) fn stops(ability: &AbilityDef) -> Vec<String> {
    match ability {
        AbilityDef::Unsupported(u) => {
            vec![format!("not compiled: {}", u.text.replace('\n', " / "))]
        }
        _ => {
            let parts = unread(ability).into_iter();
            parts
                .map(|p| format!("the engine doesn't do: {p}"))
                .collect()
        }
    }
}

fn emblem_card(text: &str, interner: &mut Interner) -> CardDef {
    let raw = RawCardInput {
        oracle_id: text.to_string(),
        name: "Emblem".to_string(),
        type_line: "Enchantment".to_string(),
        oracle_text: crate::parser::card::quotes_in_it(text).into_owned(),
        ..Default::default()
    };
    let mut card = compile_card(&raw, interner).unwrap_or_else(|_| CardDef {
        oracle_id: text.to_string(),
        compiler_version: crate::COMPILER_VERSION,
        text_hash: String::new(),
        name: "Emblem".to_string(),
        layout: magic_ir::CardLayout::Normal,
        faces: Vec::new(),
        fully_supported: false,
        not_planned: None,
    });
    let mut abilities = card.faces.iter().flat_map(|f| &f.abilities).peekable();
    card.fully_supported &= abilities.peek().is_some() && !abilities.any(says_something_unread);
    // It has no types, colors or cost (CR 114.3).
    for f in &mut card.faces {
        f.characteristics.types = magic_ir::CardTypeMask::EMBLEM;
    }
    card
}

/// Its rooms are its abilities, in order: "When you move your venture marker into this room, ..."
/// (CR 309.4c).
fn dungeon_card(dungeon: &Dungeon, interner: &mut Interner) -> CardDef {
    let line = |room: &Room| {
        let (first, rest) = room.does.split_at(1);
        let does = first.to_lowercase() + rest;
        format!("Whenever you venture into the dungeon, {does}")
    };
    let lines: Vec<String> = dungeon.rooms.iter().map(line).collect();
    let mut card = emblem_card(&lines.join("\n"), interner);
    card.oracle_id = dungeon.text();
    card.name = dungeon.name.to_string();
    for face in &mut card.faces {
        face.characteristics.types = magic_ir::CardTypeMask::DUNGEON;
        face.name = dungeon.name.to_string();
        let rooms = dungeon.rooms.iter().zip(0..);
        for (ability, (room, n)) in face.abilities.iter_mut().zip(rooms) {
            if let AbilityDef::Triggered(t) = ability {
                t.text = Some(room.printed());
                t.trigger.from_zones = Some(magic_ir::ZoneMask::COMMAND);
                t.trigger.filter.detail = Some(EventDetail::Misc {
                    amass_subtype: None,
                    expend_threshold: None,
                    class_level: None,
                    this_door_face_index: None,
                    day_night_direction: None,
                    final_chapter: false,
                    won: None,
                    room: Some(n),
                });
            }
        }
    }
    card
}

/// Keywords that stand for a sentence (see `parser::shorthand`), when they're given to something:
/// puts the sentences next to them, where the quoted abilities go. Says whether it added any.
fn spell_out(v: &mut Value, interner: &Interner, left_out: &mut bool) -> bool {
    let mut added = false;
    match v {
        Value::Object(m) => {
            for (key, x) in m {
                let (from, into) = match key.as_str() {
                    "grant" => ("keywords", Some("granted_ability_texts")),
                    "token" => ("keywords", Some("quoted_abilities")),
                    "animate" => ("add_keywords", Some("granted_ability_texts")),
                    "spellGrantKeyword" => ("keywords", None),
                    // What a copy is "except".
                    "copy_mod" | "modifications" => ("add_keywords", Some("added_ability_texts")),
                    _ => {
                        added |= spell_out(x, interner, left_out);
                        continue;
                    }
                };
                let mut lines = Vec::new();
                for id in x.get(from).and_then(Value::as_array).into_iter().flatten() {
                    match handed_id(id, interner) {
                        Handed::Known => {}
                        Handed::Says(more) => lines.extend(more),
                        Handed::NotPlayed => *left_out = true,
                    }
                }
                if !lines.is_empty() {
                    match into
                        .and_then(|f| x.get_mut(f))
                        .and_then(Value::as_array_mut)
                    {
                        Some(texts) => {
                            texts.extend(lines.into_iter().map(Value::String));
                            added = true;
                        }
                        None => *left_out = true,
                    }
                }
                added |= spell_out(x, interner, left_out);
            }
        }
        Value::Array(a) => {
            for x in a {
                added |= spell_out(x, interner, left_out);
            }
        }
        _ => {}
    }
    added
}

fn handed_id(id: &Value, interner: &Interner) -> Handed {
    id.as_u64()
        .and_then(|id| u16::try_from(id).ok())
        .and_then(|id| interner.keyword_name(KeywordId(id)))
        .map_or(Handed::Known, handed)
}

/// "Creatures you control have prowess": the same static again, for each ability the keyword
/// stands for.
fn said_by_static(ab: &AbilityDef, interner: &mut Interner) -> Vec<AbilityDef> {
    let AbilityDef::Static(st) = ab else {
        return Vec::new();
    };
    let StaticBody::Continuous {
        modifier: LayerMod::AddKeywords { keywords, .. },
        ..
    } = &st.static_def.body
    else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for id in keywords {
        match interner.keyword_name(*id).map(handed) {
            Some(Handed::Says(more)) => lines.extend(more),
            Some(Handed::NotPlayed) => {
                let text = interner.keyword_name(*id).unwrap_or_default().to_string();
                return vec![unsupported_ability(
                    UnsupportedReason::Unparsed,
                    text,
                    st.span,
                    vec![st.span],
                )];
            }
            _ => {}
        }
    }
    let given: Vec<AbilityDef> = lines
        .iter()
        .flat_map(|text| compile_said(text, interner))
        .collect();
    // "Ward {10} as long as it was cast": that's no price.
    let odd = given
        .iter()
        .find(|a| matches!(a, AbilityDef::Unsupported(_)));
    if let Some(odd) = odd {
        return vec![odd.clone()];
    }
    given
        .into_iter()
        .map(|ability| {
            let mut st = st.clone();
            if let StaticBody::Continuous { modifier, .. } = &mut st.static_def.body {
                *modifier = LayerMod::GrantAbility {
                    names_giver: false,
                    ability: Box::new(ability),
                };
            }
            AbilityDef::Static(st)
        })
        .collect()
}

/// What an ability gives to something else, as text.
pub(crate) fn given(ab: &AbilityDef) -> Vec<String> {
    let mut found = Found::default();
    if let Ok(v) = serde_json::to_value(ab) {
        walk(&v, &mut found);
    }
    let emblems = found.emblems.into_iter().map(|e| e.join("\n"));
    found.texts.into_iter().chain(emblems).collect()
}

#[derive(Default)]
struct Found {
    texts: Vec<String>,
    /// Fine if they can't be compiled on their own: the card has them compiled, and here they are.
    /// Whether they point at what gives them, too.
    texts_of_statics: Vec<(String, Value, bool)>,
    emblems: Vec<Vec<String>>,
    /// It ventures or takes the initiative, or gives something that does.
    into_dungeons: bool,
    left_out: bool,
}

fn is_about_dungeons(text: &str) -> bool {
    text.contains("ungeon") || text.contains("nitiative")
}

fn walk(v: &Value, found: &mut Found) {
    match v {
        Value::Object(m) => {
            for (key, x) in m {
                found.into_dungeons |= is_about_dungeons(key);
                let texts = |v: &Value| -> Vec<String> {
                    let all = v.as_array().into_iter().flatten();
                    all.filter_map(|t| t.as_str().map(str::to_string)).collect()
                };
                // Targets are chosen before anyone goes round the players.
                if key == "targets" && x.to_string().contains("eachLoopPlayer") {
                    found.left_out = true;
                }
                if matches!(
                    key.as_str(),
                    "granted_ability_texts" | "quoted_abilities" | "added_ability_texts"
                ) {
                    found.texts.extend(texts(x));
                }
                if key == "given"
                    && let Some(text) = x.get("ability").and_then(Value::as_str)
                {
                    found.texts.push(text.to_string());
                }
                if key == "createEmblem" {
                    found
                        .emblems
                        .push(x.get("abilities").map(texts).unwrap_or_default());
                }
                // "Creatures you control have "..."" holds its ability itself, but it's also looked
                // for by its text, once its source is gone.
                if key == "grantAbility"
                    && let Some(ability) = x.get("ability")
                    && let Some(a) = ability.get("activated")
                    && let Some(t) = a.get("text").and_then(Value::as_str)
                {
                    let names_giver = x.get("names_giver") == Some(&Value::Bool(true));
                    let given = (t.to_string(), ability.clone(), names_giver);
                    found.texts_of_statics.push(given);
                }
                walk(x, found);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, found)),
        Value::String(text) => found.into_dungeons |= is_about_dungeons(text),
        _ => {}
    }
}
