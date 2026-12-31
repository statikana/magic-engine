//! Whether every word of a card was looked at. Each word is swapped for a nonsense one and the card is
//! compiled again. If it still compiles in full, to the same thing, nobody read that word: "cloak the
//! top card of your library, then attach this Equipment to it" once cloaked and never attached.
//!
//! A card with such a word isn't automatic, unless the word only says again what the rest says: those
//! are in `harmless.txt`, each with its reason. What this can't see is a word that's recognized and
//! then simplified.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use magic_ir::{AbilityDef, CardDef, Span, UnsupportedReason, is_in_the_rules};
use serde_json::Value;

use crate::compile_card;
use crate::input::{RawCardInput, get_card_faces, is_character_legend};
use crate::intern::Interner;
use crate::normalize::normalize_face;
use crate::parser::card::{compile_quoted, unsupported_ability};
use crate::parser::filter::singular_word;
use crate::quoted;

const NONSENSE: &str = "zorblax";
/// And one where a subtype is, as if there were such a type: other nonsense isn't understood there,
/// even when what's read is then forgotten.
const NONSENSE_TYPE: &str = "Zorblax";

/// What only repeats the text, or says where it is.
const ECHOES: [&str; 9] = [
    "text",
    "span",
    "id",
    "unparsed",
    "description",
    "labels",
    "keep_label",
    "quality",
    "cycling_desc",
];

/// Words in a row that nobody read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub face: usize,
    /// Which line of the face, counted from 0.
    pub line: usize,
    /// The line, or the quoted ability in it.
    pub text: String,
    /// In lower case, with N for every number but one: what comes before, they, and what comes after.
    pub before: String,
    pub words: String,
    pub after: String,
    /// They are inside quotes, in an ability that is given to something.
    pub quoted: bool,
}

struct Harmless {
    before: Vec<&'static str>,
    words: Vec<&'static str>,
    after: Vec<&'static str>,
}

static HARMLESS: LazyLock<HashMap<String, Vec<Harmless>>> = LazyLock::new(|| {
    let mut all: HashMap<String, Vec<Harmless>> = HashMap::new();
    for line in include_str!("harmless.txt").lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with("== ") {
            continue;
        }
        let (before, rest) = line.split_once('[').expect("[ around what nobody reads");
        let (words, after) = rest.split_once(']').expect("] around what nobody reads");
        let split = |s: &'static str| s.split_whitespace().collect::<Vec<_>>();
        let entry = Harmless {
            before: split(before),
            words: split(words),
            after: split(after),
        };
        all.entry(entry.words.join(" ")).or_default().push(entry);
    }
    all
});

impl Harmless {
    fn is(&self, unread: &Unread) -> bool {
        let before: Vec<&str> = unread.before.split(' ').collect();
        let after: Vec<&str> = unread.after.split(' ').collect();
        self.words.join(" ") == unread.words
            && before.ends_with(&self.before)
            && after.starts_with(&self.after)
    }
}

impl Unread {
    pub fn is_harmless(&self) -> bool {
        let same = HARMLESS.get(&self.words);
        same.is_some_and(|all| all.iter().any(|h| h.is(self)))
    }
}

/// Phrases in `harmless.txt` that none of these are. If they're read now, they can go.
pub fn not_needed(found: &[Vec<Unread>]) -> Vec<String> {
    let mut out = Vec::new();
    for (words, all) in &*HARMLESS {
        let same: Vec<_> = found
            .iter()
            .flatten()
            .filter(|u| u.words == *words)
            .collect();
        for h in all.iter().filter(|h| !same.iter().any(|u| h.is(u))) {
            let line = format!("{} [{words}] {}", h.before.join(" "), h.after.join(" "));
            out.push(line.trim().to_string());
        }
    }
    out.sort();
    out
}

/// Where the words are. Not those in reminder text, which nobody has to read.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    for (i, c) in text.char_indices() {
        depth += i32::from(c == '(');
        let word = depth == 0 && (c.is_alphanumeric() || "'’+-/−".contains(c));
        depth -= i32::from(c == ')');
        match (word, start) {
            (true, None) => start = Some(i),
            (false, Some(b)) => {
                out.push((b, i));
                start = None;
            }
            _ => {}
        }
    }
    out.extend(start.map(|b| (b, text.len())));
    out
}

/// In lower case, and N for a number. "One" stays: it's what is meant when nobody says how many.
fn plain(word: &str) -> String {
    const NUMBERS: [&str; 12] = [
        "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
        "thirteen",
    ];
    let w = word.to_lowercase().replace('’', "'").replace('−', "-");
    if NUMBERS.contains(&w.as_str()) {
        return "N".into();
    }
    let mut out = String::new();
    for c in w.chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('N') {
            out.push('N');
        }
    }
    out
}

fn without_echoes(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.retain(|k, _| !ECHOES.contains(&k.as_str()));
            m.values_mut().for_each(without_echoes);
        }
        Value::Array(a) => a.iter_mut().for_each(without_echoes),
        _ => {}
    }
}

/// What a card or an ability says, apart from the text it came from.
fn meaning<T: serde::Serialize>(what: &T) -> Option<Value> {
    let mut v = serde_json::to_value(what).ok()?;
    without_echoes(&mut v);
    Some(v)
}

/// Where a name for what follows is: "Landfall — ...", "II — Ultimate Jecht Shot — ...", the modes of
/// "• Cura — {1} — ..." and the rows of "2—9 | Trapped! — ...".
fn label(line: &str) -> std::ops::Range<usize> {
    if let Some((row, name)) = line.split_once(" | ")
        && let Some(end) = name.find("! — ")
    {
        let start = row.len() + " | ".len();
        return start..start + end;
    }
    let Some(first) = line.find(" — ") else {
        return 0..0;
    };
    let after = first + " — ".len();
    let chapter = line[..first]
        .chars()
        .all(|c| matches!(c, 'I' | 'V' | 'X' | ',' | ' '));
    if chapter {
        return line[after..]
            .find(" — ")
            .map_or(0..0, |second| after..after + second);
    }
    let named = line.starts_with('•')
        || normalize_face("~", line, false)
            .lines
            .first()
            .is_some_and(|l| l.ability_word.is_some());
    if named { 0..first } else { 0..0 }
}

/// Words that can be anything: `same` says whether a text still means what this one does.
fn unread_in(text: &str, mut same: impl FnMut(&str) -> bool) -> Vec<Unread> {
    let mut out: Vec<Unread> = Vec::new();
    let mut begin = 0;
    for (line_no, line) in text.split('\n').enumerate() {
        let label = label(line);
        let all = words(line);
        let plain: Vec<String> = all.iter().map(|&(b, e)| plain(&line[b..e])).collect();
        let mut run = None;
        for i in 0..=all.len() {
            let unread = all.get(i).is_some_and(|&(b, e)| {
                !label.contains(&b) && {
                    let (b, e) = (begin + b, begin + e);
                    let mut without = |new: &str| same(&[&text[..b], new, &text[e..]].concat());
                    without(NONSENSE)
                        || is_in_the_rules(&singular_word(&text[b..e])) && without(NONSENSE_TYPE)
                }
            });
            match (unread, run) {
                (true, None) => run = Some(i),
                (false, Some(from)) => {
                    out.push(Unread {
                        face: 0,
                        line: line_no,
                        text: line.to_string(),
                        before: plain[..from].join(" "),
                        words: plain[from..i].join(" "),
                        after: plain[i..].join(" "),
                        quoted: false,
                    });
                    run = None;
                }
                _ => {}
            }
        }
        begin += line.len() + 1;
    }
    out
}

/// The same card with its text in one place, so there's one place to change it.
fn by_face(card: &RawCardInput) -> RawCardInput {
    let mut faces = get_card_faces(card);
    if faces.len() == 2 && faces[0].oracle_text == faces[1].oracle_text && faces[0] == faces[1] {
        faces.truncate(1);
    }
    RawCardInput {
        faces,
        back_face: None,
        oracle_text: String::new(),
        ..card.clone()
    }
}

struct Reader {
    /// It knows every name already, so their numbers stay what they are.
    interner: Interner,
    quotes: HashMap<String, Vec<Unread>>,
}

impl Reader {
    /// `None` when a part of it isn't understood.
    fn compile(&mut self, card: &RawCardInput) -> Option<Value> {
        let before = self.interner.checkpoint();
        let def = compile_card(card, &mut self.interner).ok();
        self.interner.rollback(before);
        def.filter(|c| c.fully_supported)
            .and_then(|c| meaning(&c.faces))
    }

    fn compile_quote(&mut self, text: &str) -> Option<Value> {
        let before = self.interner.checkpoint();
        let all = compile_quoted(text, &mut self.interner);
        self.interner.rollback(before);
        let odd = |a: &AbilityDef| matches!(a, AbilityDef::Unsupported(_));
        (!all.iter().any(odd)).then(|| meaning(&all))?
    }

    fn card(&mut self, raw: &RawCardInput, def: &CardDef) -> Vec<Unread> {
        let mut card = by_face(raw);
        // One that's written by hand is what whoever wrote it says.
        let Some(full) = self.compile(&card).filter(|_| def.fully_supported) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for face in 0..card.faces.len() {
            let text = card.faces[face].oracle_text.clone();
            let found = unread_in(&text, |changed| {
                card.faces[face].oracle_text = changed.to_string();
                self.compile(&card).as_ref() == Some(&full)
            });
            card.faces[face].oracle_text = text;
            out.extend(found.into_iter().map(|u| Unread { face, ..u }));
        }
        for (face, f) in def.faces.iter().enumerate() {
            for text in f.abilities.iter().flat_map(quoted::given) {
                let found = self.quote(&text);
                out.extend(found.into_iter().map(|u| Unread { face, ..u }));
            }
        }
        out
    }

    fn quote(&mut self, text: &str) -> Vec<Unread> {
        if let Some(known) = self.quotes.get(text) {
            return known.clone();
        }
        let full = self.compile_quote(text);
        let found = unread_in(text, |changed| {
            full.is_some() && self.compile_quote(changed) == full
        });
        let found: Vec<Unread> = found
            .into_iter()
            .map(|u| Unread { quoted: true, ..u })
            .collect();
        self.quotes.insert(text.to_string(), found.clone());
        found
    }
}

/// What nobody read on each of these cards, harmless or not.
pub(crate) fn find(
    raw: &[RawCardInput],
    cards: &[CardDef],
    interner: &Interner,
) -> Vec<Vec<Unread>> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut interner = interner.clone();
        interner.note_made_up_subtype(NONSENSE_TYPE);
        let mut reader = Reader {
            interner,
            quotes: HashMap::new(),
        };
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let (Some(r), Some(c)) = (raw.get(i), cards.get(i)) else {
                return done;
            };
            if c.fully_supported {
                done.push((i, reader.card(r, c)));
            }
        }
    };
    let mut out = vec![Vec::new(); cards.len()];
    let found = if cards.len() < 100 {
        work()
    } else {
        std::thread::scope(|s| {
            let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
            let done = all.into_iter().map(|t| t.join().expect("it compiled once"));
            done.flatten().collect()
        })
    };
    for (i, unread) in found {
        out[i] = unread;
    }
    out
}

/// Cards that have words nobody read aren't automatic.
pub(crate) fn mark(raw: &[RawCardInput], cards: &mut [CardDef], interner: &Interner) {
    let found = find(raw, cards, interner);
    for ((raw, card), unread) in raw.iter().zip(cards).zip(found) {
        let faces = get_card_faces(raw);
        for u in unread.iter().filter(|u| !u.is_harmless()) {
            card.fully_supported = false;
            let (Some(def), Some(face)) = (card.faces.get_mut(u.face), faces.get(u.face)) else {
                continue;
            };
            let legend = is_character_legend(&def.characteristics);
            let lines = normalize_face(&face.name, &face.oracle_text, legend).lines;
            let holds = |l: &crate::normalize::NormalizedLine| {
                if u.quoted {
                    l.text.contains(&u.text)
                } else {
                    l.raw_index == u.line
                }
            };
            let (text, span) = lines
                .iter()
                .find(|l| holds(l))
                .map_or((u.text.clone(), Default::default()), |l| {
                    (l.text.clone(), l.span)
                });
            let says_so = |a: &AbilityDef| matches!(a, AbilityDef::Unsupported(x) if x.span == span && x.text == text);
            if def.abilities.iter().any(says_so) {
                continue;
            }
            let left_out = unsupported_ability(UnsupportedReason::Unparsed, text, span, vec![span]);
            // A spell is played by hand then, and so is a rule: half of it is often more than all of
            // it. "Your graveyard" lost, and everything is exiled that goes anywhere. What is
            // triggered or activated does what it can, and says so.
            let within = |s: Span| span.start <= s.start && s.end <= span.end;
            let by_hand = |a: &AbilityDef| match a {
                AbilityDef::Spell(s) => s.span.start <= span.start && span.end <= s.span.end,
                AbilityDef::Static(s) => !u.quoted && within(s.span),
                AbilityDef::Replacement(r) => !u.quoted && within(r.span),
                _ => false,
            };
            match def.abilities.iter().position(by_hand) {
                Some(at) => {
                    def.abilities[at] = left_out;
                    def.abilities.retain(|a| !by_hand(a));
                }
                None => def.abilities.push(left_out),
            }
        }
    }
}
