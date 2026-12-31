//! Sentences that say what another way of putting it says too, and that one is read already.

use super::*;

/// "Pay {2}{B}. If you don't, you lose the game" is losing it unless that's paid. "An opponent gains
/// control of ~" is choosing one, and that player gaining control of it.
pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut out: Vec<NormalizedSentence> = Vec::new();
    let mut any = false;
    for sentence in sentences {
        let text = trim_trailing_period(sentence.text.trim());
        if eq_ci(text, "if you don't, you lose the game")
            && let Some(before) = out.last_mut()
            && let Some((when, cost)) = trim_trailing_period(before.text.trim())
                .rsplit_once(", ")
                .map_or_else(
                    || Some(("", before.text.trim())),
                    |(when, does)| Some((when, does)),
                )
            && let Some(cost) = strip_prefix_word_ci(cost, "pay")
        {
            let comma = if when.is_empty() { "" } else { ", " };
            let cost = trim_trailing_period(cost);
            before.text = format!("{when}{comma}you lose the game unless you pay {cost}.");
            before.span.end = sentence.span.end;
            any = true;
            continue;
        }
        let mut sentence = sentence.clone();
        if let Some(does) = strip_prefix_word_ci(text, "an opponent gains control of") {
            let what = does.to_string();
            let mut chosen = sentence.clone();
            chosen.text = "Choose an opponent.".into();
            out.push(chosen);
            sentence.text = format!("That player gains control of {what}.");
            any = true;
        }
        out.push(sentence);
    }
    any.then_some(out)
}
