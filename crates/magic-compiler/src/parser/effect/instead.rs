//! "~ deals 2 damage to any target. If ~ was kicked, it deals 4 damage instead": to the same one, which
//! is said once more here. What "instead" does is read where the sentences are.

use crate::normalize::NormalizedSentence;
use crate::parser::static_def::split_once_ci;

use super::*;

/// What the sentence before dealt damage to, as the next one would say it.
fn to_the_same(before: &str) -> Option<String> {
    let at = find_word_ci(before, " damage to ")?;
    let to = trim_trailing_period(before[at + " damage to ".len()..].trim());
    let more = [",", ". ", " and ", " unless ", " if ", " where "];
    if more.iter().any(|m| find_word_ci(to, m).is_some()) {
        return None;
    }
    if eq_ci(to, "any target") {
        return Some("that permanent or player".into());
    }
    if let Some(what) = strip_prefix_word_ci(to, "target") {
        let what = what.split(" an opponent ").next().unwrap_or(what);
        let player = contains_word_ci(what, "player") || contains_word_ci(what, "opponent");
        let planeswalker = contains_word_ci(what, "planeswalker");
        return Some(
            match (player, planeswalker) {
                (true, true) => "that permanent or player",
                (true, false) => "that player",
                (false, true) => "that permanent",
                (false, false) if contains_word_ci(what, "creature") => "that creature",
                _ => return None,
            }
            .into(),
        );
    }
    (!contains_word_ci(to, "target")).then(|| to.to_string())
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut out: Option<Vec<NormalizedSentence>> = None;
    for (at, sentence) in sentences.iter().enumerate() {
        // One of them was the target.
        let either = "that creature or planeswalker";
        if let Some((a, b)) = split_once_ci(&sentence.text, either) {
            let all = out.get_or_insert_with(|| sentences.to_vec());
            all[at].text = format!("{a}that permanent{b}");
        }
    }
    for at in 1..sentences.len() {
        let now = out.as_deref().unwrap_or(sentences);
        let text = now[at].text.clone();
        // "Mills X cards", and then "mills twice that many cards instead".
        if let Some((does, rest)) = split_once_ci(&text, " mills twice that many cards instead")
            && let Some((_, many)) = split_once_ci(&sentences[at - 1].text, " mills ")
            && let Some(many) = strip_suffix_word_ci(trim_trailing_period(many), "cards")
            && !many.contains(' ')
        {
            let all = out.get_or_insert_with(|| sentences.to_vec());
            all[at].text = format!("{does} mills twice {many} cards instead{rest}");
            continue;
        }
        let Some((does, rest)) = split_once_ci(&text, " damage instead") else {
            continue;
        };
        if let Some(to) = to_the_same(&sentences[at - 1].text) {
            let all = out.get_or_insert_with(|| sentences.to_vec());
            all[at].text = format!("{does} damage to {to} instead{rest}");
        }
    }
    out
}
