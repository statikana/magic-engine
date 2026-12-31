//! "After this main phase, there is an additional combat phase followed by an additional main phase".

use magic_ir::{EffectOp, ExtraPhaseAfter};

use super::{eq_ci, strip_prefix_word_ci, strip_suffix_word_ci};
use crate::parser::value::parse_small_number;

fn which(text: &str) -> Option<ExtraPhaseAfter> {
    Some(match text.to_ascii_lowercase().as_str() {
        "this phase" | "this one" => ExtraPhaseAfter::ThisPhase,
        "this main phase" => ExtraPhaseAfter::ThisMainPhase,
        "this combat phase" => ExtraPhaseAfter::ThisCombatPhase,
        _ => return None,
    })
}

/// And how many, if it's more than one.
pub(super) fn reads(text: &str) -> Option<(EffectOp, Option<i32>)> {
    let said_first = strip_prefix_word_ci(text, "after").and_then(|t| t.split_once(", "));
    let (after, rest) = match said_first {
        Some((after, rest)) => (Some(which(after)?), rest),
        None => (None, text),
    };
    let main = strip_suffix_word_ci(rest, "followed by an additional main phase");
    let rest = main.map_or(rest, |r| r.trim_end_matches(','));
    let (rest, after) = match after {
        Some(after) => (rest, after),
        None => {
            let (rest, after) = rest.split_once(" after ")?;
            (rest, which(after)?)
        }
    };
    let what = strip_prefix_word_ci(rest, "there is")
        .or_else(|| strip_prefix_word_ci(rest, "there's"))
        .or_else(|| strip_prefix_word_ci(rest, "there are"))?;
    let n = if eq_ci(what, "an additional combat phase") {
        None
    } else {
        let n = strip_suffix_word_ci(what, "additional combat phases")?;
        Some(parse_small_number(n)?)
    };
    let op = EffectOp::ExtraCombatPhase {
        after,
        then_main: main.is_some(),
    };
    Some((op, n))
}
