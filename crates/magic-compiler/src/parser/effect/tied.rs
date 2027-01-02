//! "Destroy the creature with the least power. If two or more creatures are tied for least power, you
//! choose one of them": a creature with the least power, since whoever does it chooses anyway.

use crate::normalize::NormalizedSentence;
use crate::parser::static_def::find_ci;

use super::*;

/// What is said of it, and what then is said of the ties: "the creature with the least power".
fn of_ties(extreme: &str) -> [(String, String, String); 2] {
    let choose = |what: &str| {
        format!("if two or more {what} are tied for {extreme}, you choose one of them")
    };
    [
        (
            format!("the creature with the {extreme}"),
            format!("a creature with the {extreme}"),
            choose("creatures"),
        ),
        (
            format!("to your hand the creature card in your graveyard with the {extreme}"),
            format!(
                "a creature card in your graveyard with the {extreme} among creature cards in your graveyard to your hand"
            ),
            choose("cards"),
        ),
    ]
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let tied = |s: &NormalizedSentence| find_ci(&s.text, " are tied for ").is_some();
    let at = sentences.iter().position(tied)?;
    let said = trim_trailing_period(&sentences[at].text);
    let extremes = ["least", "greatest"].into_iter();
    let all = extremes.flat_map(|e| ["power", "toughness"].map(|stat| format!("{e} {stat}")));
    let (the, one, _) = all
        .flat_map(|extreme| of_ties(&extreme))
        .find(|(_, _, choose)| eq_ci(choose, said))?;
    let (which, start) = (0..at)
        .rev()
        .find_map(|i| Some((i, find_ci(&sentences[i].text, &the)?)))?;
    let mut out = sentences.to_vec();
    out[which]
        .text
        .replace_range(start..start + the.len(), &one);
    out.remove(at);
    Some(out)
}
