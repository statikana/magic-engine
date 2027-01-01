//! "The same is true for": other keywords, and what isn't on the battlefield.

use magic_ir::{
    Affected, Amount, CardTypeMask, ColorMask, CompareOp, Condition, Layer, LayerMod, ObjectFilter,
    StaticBody, ZoneMask,
};
use smallvec::SmallVec;

use super::ParseCtx;
use super::filter::{FilterOpts, parse_object_phrase};
use super::static_def::{split_once_ci, strip_prefix_ci};
use crate::normalize::NormalizedSentence;

const SAME: &str = "the same is true for ";

/// Each of these is all there is to it. Protection and landwalk aren't: those are from something.
const PLAIN: [&str; 17] = [
    "flying",
    "first strike",
    "double strike",
    "deathtouch",
    "haste",
    "hexproof",
    "indestructible",
    "lifelink",
    "menace",
    "reach",
    "trample",
    "vigilance",
    "skulk",
    "fear",
    "shroud",
    "intimidate",
    "wither",
];

/// "It gains flying until end of turn if you control a creature with flying. The same is true for
/// trample": said again with trample.
pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let at = sentences.iter().position(|s| {
        let for_what = strip_prefix_ci(s.text.trim(), SAME);
        for_what.is_some_and(|w| PLAIN.iter().any(|k| w.starts_with(k)))
    })?;
    let first = sentences.get(at.checked_sub(1)?)?;
    let more = strip_prefix_ci(sentences[at].text.trim(), SAME)?;
    let more = more
        .trim_end_matches('.')
        .replace(", and ", ", ")
        .replace(" and ", ", ");
    let more: Vec<&str> = more.split(", ").map(str::trim).collect();
    if !more.iter().all(|k| PLAIN.contains(k)) {
        return None;
    }
    // Said of all of them together: `LayerMod::CopyKeywordsFromExiled`.
    if first.text.contains(" as long as a card exiled with ") {
        return None;
    }
    let twice = |k: &&&str| first.text.matches(**k).count() == 2;
    let of = PLAIN.iter().find(twice)?;
    let mut all = sentences[..at].to_vec();
    all.extend(more.iter().map(|k| NormalizedSentence {
        text: first.text.replace(of, k),
        span: sentences[at].span,
    }));
    all.extend_from_slice(&sentences[at + 1..]);
    Some(all)
}

/// "A creature you control has flying", "a creature card in your graveyard has flying".
pub(super) fn one_has(text: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
    let (those, keyword) = text.trim().trim_end_matches('.').rsplit_once(" has ")?;
    PLAIN.contains(&keyword).then_some(())?;
    let mut any = Vec::new();
    for one in those.split(" or ") {
        let one = strip_prefix_ci(one, "a ").or_else(|| strip_prefix_ci(one, "an "))?;
        let options = FilterOpts {
            default_zone: ZoneMask::BATTLEFIELD,
            ..Default::default()
        };
        let of = parse_object_phrase(&format!("{one} with {keyword}"), ctx, options)?;
        any.push(Condition::Compare {
            left: Box::new(Amount::Count { of: Box::new(of) }),
            op: CompareOp::Ge,
            right: Box::new(Amount::Const { n: 1 }),
        });
    }
    match any.len() {
        1 => any.pop(),
        _ => Some(Condition::Or { of: any }),
    }
}

/// What a sentence about the battlefield says, for everything else: nothing when it can't be.
fn elsewhere(says: &LayerMod) -> Option<StaticBody> {
    let mut every = false;
    let mut chosen_type = false;
    let mut chosen_color = false;
    let mut types = CardTypeMask::empty();
    let mut subtypes = SmallVec::new();
    match says {
        LayerMod::AllCreatureTypes => every = true,
        LayerMod::AddChosenSubtype => chosen_type = true,
        LayerMod::AddChosenColor => chosen_color = true,
        LayerMod::AddTypes {
            types: t,
            subtypes: s,
        } => {
            types = *t;
            subtypes = s.iter().copied().collect();
        }
        _ => return None,
    }
    Some(StaticBody::OffBattlefieldCharacteristics {
        zones: ZoneMask::ALL & !ZoneMask::BATTLEFIELD,
        filter: None,
        all_players: false,
        add_all_creature_types: every,
        add_chosen_subtype: chosen_type,
        add_types: types,
        add_subtypes: subtypes,
        add_chosen_color: chosen_color,
        add_colors: ColorMask::empty(),
    })
}

/// "The same is true for creature spells you control and creature cards you own that aren't on the
/// battlefield."
pub(super) fn off_the_battlefield(
    sentence: &str,
    last: &StaticBody,
    ctx: &mut ParseCtx<'_>,
) -> Option<StaticBody> {
    let of = strip_prefix_ci(sentence, SAME)?;
    let (spells, cards) = split_once_ci(of, " spells you control and ")?;
    let cards = cards.trim_end_matches('.');
    let (cards, rest) = split_once_ci(cards, " cards you own that aren't on the battlefield")?;
    rest.is_empty().then_some(())?;
    let StaticBody::Continuous { modifier, .. } = last else {
        return None;
    };
    let mut body = elsewhere(modifier)?;
    // No land is a spell, so "permanent spells" and "nonland permanent cards" are the same things.
    (cards == spells || cards == format!("nonland {spells}")).then_some(())?;
    let mut which = parse_object_phrase(&format!("{cards} card"), ctx, FilterOpts::default())?;
    which.zones = ZoneMask::empty();
    if let StaticBody::OffBattlefieldCharacteristics { filter, .. } = &mut body {
        *filter = Some(Box::new(which));
    }
    Some(body)
}

/// "All cards that aren't on the battlefield, spells, and permanents are the chosen color in addition to
/// their other colors."
pub(super) fn everything(sentence: &str) -> Option<[StaticBody; 2]> {
    const IT: &str = "all cards that aren't on the battlefield, spells, and permanents are the \
                      chosen color in addition to their other colors";
    let said = sentence.trim().trim_end_matches('.');
    said.eq_ignore_ascii_case(IT).then_some(())?;
    let mut there = elsewhere(&LayerMod::AddChosenColor)?;
    if let StaticBody::OffBattlefieldCharacteristics { all_players, .. } = &mut there {
        *all_players = true;
    }
    let permanents = ObjectFilter {
        zones: ZoneMask::BATTLEFIELD,
        ..ObjectFilter::default()
    };
    let here = StaticBody::Continuous {
        layer: Layer::Layer5,
        affected: Affected::Filter {
            filter: Box::new(permanents),
        },
        modifier: LayerMod::AddChosenColor,
        active_in_zone: None,
    };
    Some([here, there])
}
