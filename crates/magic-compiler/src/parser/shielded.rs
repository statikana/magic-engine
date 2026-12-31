//! Players that have hexproof or shroud: "you gain hexproof until your next turn", "you and permanents
//! you control gain hexproof from blue and from black until end of turn".

use magic_ir::{ColorMask, PlayerRelation, RuleMod};

use super::filter::parse_color_word;
use super::static_def::{eq_ci, strip_prefix_ci};

/// "Hexproof and hexproof from black", "from" said once or each time.
pub(super) fn rules(says: &str) -> Option<Vec<RuleMod>> {
    let mut out = Vec::new();
    let mut from = ColorMask::empty();
    let items = says.replace(", and ", ", ").replace(" and ", ", ");
    let mut any_from = false;
    for item in items.split(", ").map(str::trim) {
        let color = strip_prefix_ci(item, "hexproof from ")
            .or_else(|| strip_prefix_ci(item, "from ").filter(|_| any_from));
        if let Some(color) = color {
            from |= parse_color_word(color)?;
            any_from = true;
        } else if eq_ci(item, "hexproof") {
            out.push(RuleMod::PlayerHexproof);
        } else if eq_ci(item, "shroud") {
            out.push(RuleMod::PlayerShroud);
        } else {
            return None;
        }
    }
    if any_from {
        out.push(RuleMod::PlayerHexproofFrom { colors: from });
    }
    Some(out)
}

/// Which players, and the permanents that have it too.
pub(super) fn who(said: &str) -> Option<(PlayerRelation, Option<&str>)> {
    match said.to_ascii_lowercase().as_str() {
        "you" => return Some((PlayerRelation::You, None)),
        "players" | "each player" => return Some((PlayerRelation::EachPlayer, None)),
        _ => {}
    }
    Some((
        PlayerRelation::You,
        Some(strip_prefix_ci(said, "you and ")?),
    ))
}

/// "Hexproof from blue and from black" with the word before each "from", as keywords are listed.
pub(super) fn said_each_time(keywords: &str) -> String {
    let mut out = keywords.to_string();
    for keyword in ["hexproof", "protection"] {
        for color in ["white", "blue", "black", "red", "green"] {
            for before in [" and", ","] {
                let first = format!("{keyword} from ");
                let short = format!("{before} from {color}");
                if let Some(at) = out.find(&first)
                    && let Some(also) = out[at..].find(&short)
                {
                    let word = at + also + before.len() + 1;
                    out.insert_str(word, &format!("{keyword} "));
                }
            }
        }
    }
    out
}
