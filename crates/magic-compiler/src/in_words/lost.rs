//! Which words that matter are in a card's text and not in what it was compiled to, or the other way
//! round. It's rough: it shows where to look, and whoever looks decides.

use std::collections::BTreeSet;

/// Words that change what a card does, with the other ways to write them.
const MATTER: &[(&str, &str)] = &[
    ("opponent", "opponents opponent's opponents'"),
    ("other", "another others"),
    ("nontoken", ""),
    ("token", "tokens"),
    ("tapped", ""),
    ("untapped", ""),
    ("attacking", ""),
    ("blocking", ""),
    ("legendary", ""),
    ("basic", ""),
    ("snow", ""),
    ("historic", ""),
    ("multicolored", ""),
    ("colorless", ""),
    ("artifact", "artifacts"),
    ("enchantment", "enchantments"),
    ("instant", "instants"),
    ("sorcery", "sorceries"),
    ("planeswalker", "planeswalkers"),
    ("battle", "battles"),
    ("land", "lands"),
    ("creature", "creatures"),
    ("white", ""),
    ("blue", ""),
    ("black", ""),
    ("red", ""),
    ("green", ""),
    ("graveyard", "graveyards"),
    ("hand", "hands"),
    ("library", "libraries"),
    ("may", ""),
    ("until", ""),
    ("target", "targets"),
    ("only", ""),
    ("next", ""),
    ("combat", ""),
    ("noncombat", ""),
    ("random", ""),
    ("half", ""),
    ("twice", "double"),
    ("chosen", ""),
    ("commander", "commanders"),
    ("equipped", ""),
    ("enchanted", ""),
    ("kicked", ""),
    ("power", ""),
    ("toughness", ""),
    ("mana value", ""),
    ("up to", ""),
    ("in addition", ""),
    ("under your control", ""),
    ("face down", "face-down"),
    ("face up", "face-up"),
    ("draw", "draws drew drawn"),
    ("discard", "discards discarded"),
    ("sacrifice", "sacrifices sacrificed"),
    ("destroy", "destroyed"),
    ("exile", "exiled exiles"),
    ("shuffle", "shuffles"),
    ("reveal", "reveals revealed"),
    ("search", "searches"),
    ("prevent", "prevented"),
    ("regenerate", "regenerated"),
    ("attack", "attacks attacked"),
    ("block", "blocks blocked"),
    ("this turn", ""),
    ("each turn", ""),
    ("end step", ""),
    ("upkeep", ""),
];

/// Two ways to say the same.
const SAME: &[(&str, &str)] = &[
    ("for each opponent, up to one", "any number of"),
    (
        "for each opponent, you create a token that's a copy of up to one",
        "any number of",
    ),
    ("if you don't control", "if there are no"),
    (
        "during turns other than yours",
        "as long as it's not your turn",
    ),
    ("loses all other", "loses all"),
    ("lose all other", "loses all"),
    ("and all other", "and all"),
    ("each other player", "each opponent"),
    ("the rest", "the other"),
    ("the others", "the other"),
    ("until end of turn", "this turn"),
    ("it's still a land", ""),
    ("they're still lands", ""),
    ("that's still a land", ""),
    ("enters under your control", "you control enters"),
    ("enter under your control", "you control enter"),
    (
        "without paying their mana cost",
        "without paying its mana cost",
    ),
    ("in addition to its other", "in addition to its"),
    ("in addition to their other", "in addition to its"),
    ("has base power and toughness", "becomes"),
    ("have base power and toughness", "becomes"),
    ("with base power and toughness", "becomes"),
    ("is put into a graveyard from the battlefield", "dies"),
    ("are put into a graveyard from the battlefield", "die"),
    ("you don't control", "an opponent controls"),
    ("your opponents control", "an opponent controls"),
    ("for the first time each turn", "each turn"),
    ("equal to twice", "twice"),
];

const NUMBERS: [&str; 11] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
];

/// Words that are only on one side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Differs {
    /// On the card, and not in what it was compiled to.
    pub lost: Vec<String>,
    /// The other way round.
    pub added: Vec<String>,
}

impl Differs {
    pub fn is_empty(&self) -> bool {
        self.lost.is_empty() && self.added.is_empty()
    }
}

/// Without what stands in brackets: reminders in the text, notes in the words.
pub(super) fn without_notes(text: &str) -> String {
    let mut depth = 0u32;
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '(' | '⟨' | '⟦' => depth += 1,
            ')' | '⟩' | '⟧' => depth = depth.saturating_sub(1),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn that_matter(text: &str) -> BTreeSet<String> {
    let mut text = without_notes(text).to_lowercase().replace('’', "'");
    for (long, short) in SAME {
        text = text.replace(long, short);
    }
    let mut words: Vec<String> = Vec::new();
    for w in text.split(|c: char| !(c.is_alphanumeric() || "'-+/{}".contains(c))) {
        let w = w.trim_matches(['\'', '/']).trim_end_matches('-');
        let negative = w
            .strip_prefix('-')
            .is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()));
        let w = if negative {
            w
        } else {
            w.trim_start_matches('-')
        };
        if !w.is_empty() {
            let n = NUMBERS.iter().position(|n| *n == w);
            words.push(n.map_or(w.to_string(), |n| n.to_string()));
        }
    }
    let line = format!(" {} ", words.join(" "));
    let mut out = BTreeSet::new();
    for (word, more) in MATTER {
        let has = |w: &str| line.contains(&format!(" {w} "));
        if has(word) || more.split_whitespace().any(has) {
            out.insert((*word).to_string());
        }
    }
    for w in &words {
        // Numbers from two on, sizes, mana, and everything with "non".
        let number = w.parse::<u32>().is_ok_and(|n| n > 1);
        let size = w.contains('/') && !w.contains('x') && w.chars().any(|c| c.is_ascii_digit());
        let non = w.starts_with("non") && w.len() > 4;
        if number || size || w.starts_with('{') || non {
            out.insert(w.clone());
        }
    }
    out
}

pub fn differs(text: &str, words: &str) -> Differs {
    // "+X/+X, where X is" the number of them, and "+1/+1 for each" of them.
    let with_x = text.contains("X/");
    let (text, words) = (that_matter(text), that_matter(words));
    let mut out = Differs {
        lost: text.difference(&words).cloned().collect(),
        added: words.difference(&text).cloned().collect(),
    };
    // "You may put a card" and "put up to one card" are the same.
    let (may, up_to) = (|w: &String| w == "may", |w: &String| w == "up to");
    if out.lost.iter().any(may) && out.added.iter().any(up_to) {
        out.lost.retain(|w| !may(w));
        out.added.retain(|w| !up_to(w));
    }
    if with_x {
        out.added
            .retain(|w| !w.starts_with(['+', '-']) || !w.contains('/'));
    }
    // What the words only say more clearly.
    out.added
        .retain(|w| !matches!(w.as_str(), "in addition" | "graveyard"));
    out
}
