//! "Until end of turn, whenever a creature you control dies, exile the top card of your library. You may
//! play it until the end of your next turn": what's said about "it" then happens each time as well, so
//! it's read together with the sentence before it.

use super::*;

/// Whether this sets up something that happens later, more than once or not.
fn waits(sentence: &str) -> bool {
    let for_now = ["until end of turn,", "until your next turn,"];
    let after = for_now
        .iter()
        .find_map(|w| strip_prefix_word_ci(sentence, w));
    let when = after.unwrap_or(sentence);
    if !["when", "whenever"]
        .iter()
        .any(|w| starts_with_word_ci(when, w))
    {
        return false;
    }
    let head = split_at_top_level_comma(when).map(|(head, _)| head);
    after.is_some() || head.is_some_and(|h| strip_suffix_word_ci(h, "this turn").is_some())
}

/// Whether this is about what the sentence before it did.
fn goes_on(sentence: &str) -> bool {
    let words = [
        "it",
        "its",
        "them",
        "that card",
        "those cards",
        "that creature",
        "that token",
        "those tokens",
        "this way",
        "the rest",
    ];
    let ifs = ["if you do", "if you don't", "if they do"];
    // "Target creature you control fights that creature": that's done now.
    !waits(sentence)
        && !contains_word_ci(sentence, "target")
        && (ifs.iter().any(|w| starts_with_word_ci(sentence, w))
            || words.iter().any(|w| contains_word_ci(sentence, w)))
}

pub(super) fn kept_together(all: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut out: Vec<NormalizedSentence> = Vec::new();
    for sentence in all {
        match out.last_mut() {
            Some(before) if waits(&before.text) && goes_on(&sentence.text) => {
                let first = trim_trailing_period(before.text.trim());
                before.text = format!("{first}. {}", sentence.text.trim());
                before.span.end = sentence.span.end;
            }
            _ => out.push(sentence.clone()),
        }
    }
    (out.len() < all.len()).then_some(out)
}
