//! "Target creature and each other creature that shares a color with it get +1/+1 until end of turn": said
//! of the one, and then of those.

use super::{contains_word_ci, starts_with_word_ci};
use crate::normalize::NormalizedSentence;

const ONE: [&str; 2] = ["target ", "enchanted creature"];
const THOSE: [&str; 3] = ["each other ", "all other ", "other "];

/// Where the one begins, where "and" is, and where what's said of both begins.
fn both(text: &str) -> Option<(usize, usize, usize)> {
    let low = text.to_ascii_lowercase();
    let (and, those) = THOSE.iter().find_map(|those| {
        let and = low.find(&format!(" and {those}"))?;
        Some((and, and + " and ".len()))
    })?;
    let one = ONE.iter().filter_map(|one| low[..and].rfind(one)).max()?;
    if one > 0 && !low[..one].ends_with(' ') {
        return None;
    }
    let like = low[those..].find(" that share").map(|n| those + n);
    let called = low[those..]
        .find(" with the same name as ")
        .map(|n| those + n);
    let ends = [" with it", " with that creature", " as that creature"];
    let end = |from: usize| {
        let ends = ends
            .iter()
            .filter_map(|e| Some(from + low[from..].find(e)? + e.len()));
        ends.min()
    };
    let end = end(like.or(called)?)?;
    // "Destroy target creature and all other creatures with the same name" is read as it is.
    let says = low[end..].trim_start();
    if low.starts_with("prevent ") {
        return None;
    }
    let of_both = ["get ", "gain "].iter().any(|v| says.starts_with(v));
    let hits = low[..one].contains(" deals ");
    (like.is_some() || of_both || hits).then_some((one, and, end))
}

fn of_one(says: &str) -> String {
    for (many, one) in [(" get ", " gets "), (" gain ", " gains ")] {
        if let Some(rest) = says.strip_prefix(many) {
            return format!("{one}{}", rest.replace(" and gain ", " and gains "));
        }
    }
    says.to_string()
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let (at, (one, and, end)) = sentences
        .iter()
        .enumerate()
        .find_map(|(at, s)| Some((at, both(&s.text)?)))?;
    // "Those creatures", "the damage dealt this way": of both again.
    let back = |s: &NormalizedSentence| {
        starts_with_word_ci(s.text.trim(), "those") || contains_word_ci(&s.text, "this way")
    };
    if sentences[at + 1..].iter().any(back) {
        return None;
    }
    let text = &sentences[at].text;
    let (before, says) = (&text[..one], &text[end..]);
    let those = &text[and + " and ".len()..end];
    let each = starts_with_word_ci(those, "each");
    let begins = before.trim().is_empty();
    let those = match those.get(..1) {
        Some(first) if begins => format!("{}{}", first.to_uppercase(), &those[1..]),
        _ => those.to_string(),
    };
    let of_those = if each { of_one(says) } else { says.to_string() };
    let said = [
        format!("{before}{}{}", &text[one..and], of_one(says)),
        format!("{before}{those}{of_those}"),
    ];
    let mut all = sentences[..at].to_vec();
    all.extend(said.map(|text| NormalizedSentence {
        text,
        ..sentences[at].clone()
    }));
    all.extend_from_slice(&sentences[at + 1..]);
    Some(all)
}
