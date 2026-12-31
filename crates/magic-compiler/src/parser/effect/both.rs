//! "Exile ~ and target creature", "return ~ and another target creature to their owners' hands": one verb
//! for two things, read as two sentences. Only the ones where the second doesn't go by the first, because
//! that has left by then ("target creature and all Auras attached to it").

use super::*;

const PLACES: [(&str, &str); 7] = [
    (" to their owners' hands", " to its owner's hand"),
    (" to their owner's hand", " to its owner's hand"),
    (
        " from your graveyard to your hand",
        " from your graveyard to your hand",
    ),
    (" to your hand", " to your hand"),
    (
        " from your graveyard to the battlefield tapped",
        " from your graveyard to the battlefield tapped",
    ),
    (
        " from your graveyard to the battlefield",
        " from your graveyard to the battlefield",
    ),
    ("", ""),
];

/// What the second thing can start with, and be a thing of its own.
const SECOND: [&str; 6] = [
    "target ",
    "another target ",
    "each ",
    "all ",
    "up to one ",
    "up to two ",
];

pub(super) fn both(clause: &str) -> Option<(String, String)> {
    let clause = trim_trailing_period(clause);
    let verb = ["exile ", "destroy ", "return "];
    let verb = verb.iter().find(|v| starts_with_ci(clause, v))?.trim_end();
    let rest = &clause[verb.len() + 1..];
    let (rest, one) = PLACES
        .iter()
        .find_map(|(of_both, of_one)| Some((strip_suffix_ci(rest, of_both)?, *of_one)))?;
    if (verb == "return") == one.is_empty() {
        return None;
    }
    let (first, second) = rest.split_once(" and ")?;
    let known = first == "~" || starts_with_ci(first, "target ");
    let alone = SECOND.iter().any(|s| starts_with_ci(second, s));
    let words = format!(" {second} ");
    let goes_by_it = [" it ", " that ", " its "]
        .iter()
        .any(|w| words.contains(w));
    if !known || !alone || goes_by_it {
        return None;
    }
    // "Return ~ from your graveyard": where it is goes with the card's own place.
    Some((
        format!("{verb} {first}{one}"),
        format!("{verb} {second}{one}"),
    ))
}
