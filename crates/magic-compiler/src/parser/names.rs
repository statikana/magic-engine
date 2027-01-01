//! "Choose a nonland card name": which names there are to choose from.

use magic_ir::{CardTypeMask, DesignationKind, NameOf};

use super::static_def::{eq_ci, strip_prefix_ci, strip_suffix_ci};

/// "Choose a card name", "choose a card type", "choose a number greater than 0".
pub(crate) fn chosen(t: &str) -> Option<DesignationKind> {
    let what = strip_prefix_ci(t, "choose ")?;
    Some(match what {
        "a card type" => DesignationKind::CardType,
        "a number" => DesignationKind::Number { min: 0 },
        "a number greater than 0" => DesignationKind::Number { min: 1 },
        _ => DesignationKind::CardName { of: name_of(what)? },
    })
}

/// "A card name other than a basic land card name", "a nonartifact, nonland card name".
pub(crate) fn name_of(what: &str) -> Option<NameOf> {
    let mut of = NameOf::default();
    let what = match strip_suffix_ci(what, " other than a basic land card name") {
        Some(what) => {
            of.not_basic_land = true;
            what
        }
        None => what,
    };
    let kinds = strip_suffix_ci(what, " card name")?;
    let (a, kinds) = kinds.split_once(' ').unwrap_or((kinds, ""));
    if !["a", "an", "any"].iter().any(|w| eq_ci(a, w)) {
        return None;
    }
    for kind in kinds.split([' ', ',']).filter(|w| !w.is_empty()) {
        if eq_ci(kind, "nonbasic") {
            of.not_basic_land = true;
        } else if let Some(not) = strip_prefix_ci(kind, "non") {
            of.not |= card_type(not)?;
        } else {
            of.types |= card_type(kind)?;
        }
    }
    Some(of)
}

pub(crate) fn card_type(word: &str) -> Option<CardTypeMask> {
    Some(match word.to_ascii_lowercase().as_str() {
        "artifact" => CardTypeMask::ARTIFACT,
        "creature" => CardTypeMask::CREATURE,
        "enchantment" => CardTypeMask::ENCHANTMENT,
        "instant" => CardTypeMask::INSTANT,
        "land" => CardTypeMask::LAND,
        "planeswalker" => CardTypeMask::PLANESWALKER,
        "sorcery" => CardTypeMask::SORCERY,
        _ => return None,
    })
}
