//! "An opponent chooses two of those cards. Put the chosen cards into your graveyard and the rest into
//! your hand": somebody picks that many of them, and then those and the others are two piles.

use crate::normalize::NormalizedSentence;
use crate::parser::static_def::split_once_ci;

use super::*;

/// What stands between how many and "of them" once it's said as one pile: read by [`super::piles`].
pub(super) const PICKS: &str = " picks a pile of ";

/// How a search ends when its cards wait there for what's chosen of them.
pub(super) const ONLY_REVEALED: &str = "and only reveal them";

const THOSE: [&str; 5] = [
    "of those cards",
    "of them",
    "of those creatures",
    "of the exiled cards",
    "of the revealed cards",
];

/// "An opponent chooses two of those cards": who, and how many.
fn picks(text: &str) -> Option<(&str, &str)> {
    let (who, how_many) = split_once_ci(text, " chooses ")?;
    let n = THOSE.iter().find_map(|t| strip_suffix_word_ci(how_many, t));
    parse_small_number(n.unwrap_or(how_many))?;
    Some((who.trim(), how_many))
}

/// "Put the chosen cards into your graveyard and the rest into your hand": of the one and the other.
fn each(text: &str) -> Option<Vec<String>> {
    let text = trim_trailing_period(text);
    if let Some((does, other)) = split_once_ci(text, " that creature, and the other ") {
        return Some(vec![
            format!("{does} the chosen pile."),
            format!("The other pile {other}."),
        ]);
    }
    let one = [
        "the chosen cards",
        "the chosen card",
        "those cards",
        "that card",
        "that creature",
    ];
    let (does, rest) = ["Put ", "Shuffle ", "Return ", "Exile "]
        .iter()
        .find_map(|d| Some((d.trim(), strip_prefix_ci(text, d)?)))?;
    let to = one.iter().find_map(|o| strip_prefix_word_ci(rest, o))?;
    let others = ["the rest", "the other"];
    // What's done after that is said after that.
    let (to, more) = match split_once_ci(to, ", then ") {
        Some((to, more)) => (to, Some(more)),
        None => (to, None),
    };
    let mut out = Vec::new();
    let split = others.iter().find_map(|o| {
        let and = format!(" and {o} ");
        if let Some((to, other)) = split_once_ci(to, &and) {
            return Some((to, format!("{does} the other pile {other}.")));
        }
        let does = ["put", "exile", "shuffle", "return"].iter();
        does.into_iter().find_map(|d| {
            let (to, other) = split_once_ci(to, &format!(" and {d} {o} "))?;
            Some((to, format!("{} the other pile {other}.", capital(d))))
        })
    });
    match split {
        Some((to, other)) => {
            out.push(format!("{does} the chosen pile {to}."));
            out.push(other);
        }
        None => out.push(format!("{does} the chosen pile {to}.")),
    }
    out.extend(more.map(|m| format!("{}.", capital(m))));
    Some(out)
}

fn capital(word: &str) -> String {
    let mut all = word.chars();
    let first = all.next().into_iter().flat_map(char::to_uppercase);
    first.chain(all).collect()
}

/// "Return the other to the battlefield under your control", "you may cast the other cards".
fn of_the_others(text: &str) -> Option<String> {
    if let Some(how) = strip_prefix_ci(text, "you may cast the other cards ") {
        return Some(format!(
            "You may cast any number of spells from among the other pile {how}"
        ));
    }
    for other in ["the other cards", "the rest", "the other"] {
        if let Some((does, how)) = split_once_ci(text, &format!("{other} ")) {
            return Some(format!("{does}the other pile {how}"));
        }
    }
    None
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let text = |n: usize| {
        let s: &NormalizedSentence = sentences.get(n)?;
        Some(trim_trailing_period(s.text.trim()))
    };
    let (at, (who, n)) = (1..sentences.len()).find_map(|at| Some((at, picks(text(at)?)?)))?;
    // "Target opponent chooses one."
    let of = match parse_small_number(n) {
        Some(_) => " of those cards",
        None => "",
    };
    let mut said = vec![(format!("{who}{PICKS}{n}{of}."), at)];
    let next = text(at + 1)?;
    said.extend(each(next)?.into_iter().map(|t| (t, at + 1)));
    let mut used = 2;
    if said.iter().all(|(t, _)| !t.contains("the other pile"))
        && let Some(others) = text(at + 2).and_then(of_the_others)
    {
        said.push((format!("{others}."), at + 2));
        used = 3;
    }
    let mut out = sentences[..at].to_vec();
    if let Some(search) = out.last_mut()
        && starts_with_word_ci(&search.text, "search")
        && let Some(what) =
            strip_suffix_word_ci(trim_trailing_period(search.text.trim()), "and reveal them")
    {
        search.text = format!("{what} {ONLY_REVEALED}.");
    }
    out.extend(said.into_iter().map(|(text, at)| NormalizedSentence {
        text,
        span: sentences[at].span,
    }));
    out.extend_from_slice(&sentences[at + used..]);
    Some(out)
}
