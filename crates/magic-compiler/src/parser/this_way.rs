//! "If a land card was milled this way", "if you didn't put a card into your hand this way": whether what
//! the ability did so far was done to something like this, and to how many.

use magic_ir::{
    Alike, Amount, CompareOp, Condition, CountedThisWayKind as Kind, PlayerRef, StatKind, ZoneMask,
};

use super::ParseCtx;
use super::filter::FilterOpts;
use super::static_def::{parse_object_with_qualifiers, strip_prefix_ci, strip_suffix_ci};
use super::value::parse_small_number;
use crate::lexer::Token;

/// What's done, as somebody does it and as it's done to something.
const DOING: [(&[&str], &[&str], Kind); 9] = [
    (
        &["sacrificed", "sacrifice"],
        &["sacrificed"],
        Kind::SacrificedThisWay,
    ),
    (
        &["discarded", "discard", "discards"],
        &["discarded"],
        Kind::DiscardedThisWay,
    ),
    (
        &["exiled", "exile"],
        &["exiled", "put into exile"],
        Kind::ExiledThisWay,
    ),
    (
        &["milled", "mill", "mills"],
        &["milled"],
        Kind::MilledThisWay,
    ),
    (
        &["revealed", "reveal"],
        &["revealed"],
        Kind::RevealedThisWay,
    ),
    (&["tapped", "tap"], &["tapped"], Kind::TappedThisWay),
    (
        &["destroyed", "destroy"],
        &["destroyed"],
        Kind::DestroyedThisWay,
    ),
    (&["drew", "draw", "draws"], &["drawn"], Kind::DrawnThisWay),
    (&[], &["dealt damage"], Kind::DealtDamageThisWay),
];

/// "Put a card into your hand", "is put onto the battlefield", "enters".
const PLACES: [(&str, Kind); 12] = [
    (" into your hand", Kind::ReturnedToHandThisWay),
    (" into their hand", Kind::ReturnedToHandThisWay),
    (" to your hand", Kind::ReturnedToHandThisWay),
    (" to their hand", Kind::ReturnedToHandThisWay),
    (" to its owner's hand", Kind::ReturnedToHandThisWay),
    (" to their owners' hands", Kind::ReturnedToHandThisWay),
    (" onto the battlefield", Kind::PutOntoBattlefieldThisWay),
    (" to the battlefield", Kind::PutOntoBattlefieldThisWay),
    (" into a graveyard", Kind::PutIntoGraveyardThisWay),
    (" into that graveyard", Kind::PutIntoGraveyardThisWay),
    (" into your graveyard", Kind::PutIntoGraveyardThisWay),
    (" into their graveyard", Kind::PutIntoGraveyardThisWay),
];

pub(super) fn condition(text: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
    let text = text.trim();
    let what = strip_suffix_ci(text, " this way")?;
    by_somebody(what, ctx).or_else(|| to_something(what, ctx))
}

/// "You sacrificed an Angel", "you don't put a card onto the battlefield".
fn by_somebody(text: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
    let (you, rest) = match strip_prefix_ci(text, "you ") {
        Some(rest) => (true, rest),
        None => {
            let they = ["that player ", "the player ", "they "];
            (false, they.iter().find_map(|w| strip_prefix_ci(text, w))?)
        }
    };
    let not = ["don't ", "didn't ", "doesn't "];
    let not = not.iter().find_map(|w| strip_prefix_ci(rest, w));
    let rest = not.unwrap_or(rest);
    let (verb, thing) = rest.split_once(' ')?;
    let is = |w: &&str| w.eq_ignore_ascii_case(verb);
    let (kind, thing) = if ["put", "puts", "return", "returned"].iter().any(&is) {
        PLACES
            .iter()
            .find_map(|(place, kind)| Some((*kind, strip_suffix_ci(thing, place)?)))?
    } else {
        let (.., kind) = DOING.iter().find(|(does, ..)| does.iter().any(&is))?;
        (*kind, thing)
    };
    // Who had it tells who sacrificed or discarded it.
    let theirs = matches!(
        kind,
        Kind::SacrificedThisWay | Kind::DiscardedThisWay | Kind::DrawnThisWay
    );
    let whose = (you && theirs).then_some(PlayerRef::You);
    how_many(thing, kind, whose, not.is_some(), ctx)
}

/// "Two or more cards are exiled", "excess damage was dealt to a creature", "a land enters".
fn to_something(text: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
    if let Some(to) = strip_prefix_ci(text, "excess damage was dealt") {
        let thing = match to.trim() {
            "" => "a permanent",
            to => strip_prefix_ci(to, "to ")?,
        };
        let that = strip_prefix_ci(thing, "that ").is_some();
        let thing = if that { "a permanent" } else { thing };
        return how_many(thing, Kind::ExcessDamageThisWay, None, false, ctx);
    }
    if let Some(thing) = strip_suffix_ci(text, " enters").or(strip_suffix_ci(text, " enter")) {
        return how_many(thing, Kind::PutOntoBattlefieldThisWay, None, false, ctx);
    }
    let be = [" is ", " was ", " are ", " were "];
    let at = |w: &&str| super::static_def::split_once_ci(text, w);
    let (thing, done) = be.iter().find_map(at)?;
    let done = done.trim();
    let moved = ["put", "returned"];
    let moved = moved.iter().find_map(|w| strip_prefix_ci(done, w));
    let place = moved.and_then(|to| {
        let there = |(place, _): &&(&str, Kind)| place.eq_ignore_ascii_case(to);
        PLACES.iter().find(there).map(|p| p.1)
    });
    let kind = match (place, done) {
        (Some(kind), _) => kind,
        (None, "returned") => Kind::ReturnedToHandThisWay,
        _ => {
            let is = |w: &&str| w.eq_ignore_ascii_case(done);
            DOING.iter().find(|(_, done, _)| done.iter().any(&is))?.2
        }
    };
    if kind == Kind::DealtDamageThisWay && thing.eq_ignore_ascii_case("a player") {
        return Some(compare(
            Kind::PlayersDealtDamageThisWay,
            None,
            None,
            None,
            CompareOp::Ge,
            1,
        ));
    }
    for (whose, player) in [
        (" you controlled", PlayerRef::You),
        (" they controlled", PlayerRef::EachLoopPlayer),
    ] {
        if let Some(thing) = strip_suffix_ci(thing, whose) {
            return how_many(thing, kind, Some(player), false, ctx);
        }
    }
    how_many(thing, kind, None, false, ctx)
}

fn how_many(
    thing: &str,
    kind: Kind,
    whose: Option<PlayerRef>,
    not: bool,
    ctx: &mut ParseCtx<'_>,
) -> Option<Condition> {
    let thing = thing.trim();
    let one = ["a ", "an ", "one or more ", "at least one "];
    let one = one.iter().find_map(|w| strip_prefix_ci(thing, w));
    let (op, n, thing) = if let Some(rest) = one {
        (CompareOp::Ge, 1, rest)
    } else if let Some(rest) = strip_prefix_ci(thing, "no ") {
        (CompareOp::Eq, 0, rest)
    } else if thing.eq_ignore_ascii_case("cards") || thing.eq_ignore_ascii_case("any cards") {
        (CompareOp::Ge, 1, "cards")
    } else {
        let fewer = strip_prefix_ci(thing, "fewer than ");
        let thing = fewer
            .or(strip_prefix_ci(thing, "at least "))
            .unwrap_or(thing);
        let (n, rest) = thing.split_once(' ')?;
        let rest = strip_prefix_ci(rest, "or more ").unwrap_or(rest);
        let op = if fewer.is_some() {
            CompareOp::Lt
        } else {
            CompareOp::Ge
        };
        (op, parse_small_number(n)?, rest)
    };
    let (op, n) = match (not, op, n) {
        (false, op, n) => (op, n),
        (true, CompareOp::Ge, n) => (CompareOp::Lt, n),
        _ => return None,
    };
    let sharing = [
        (" that share a color", Alike::Color),
        (" that share a card type", Alike::CardType),
        (" that share all their card types", Alike::AllCardTypes),
        (" with the same name", Alike::Name),
    ];
    let shared = sharing
        .iter()
        .find_map(|(words, shared)| Some((strip_suffix_ci(thing, words)?, *shared)));
    let (thing, shared) = shared.map_or((thing, None), |(thing, s)| (thing, Some(s)));
    let of = like(thing, ctx)?;
    Some(compare(kind, whose, of, shared, op, n))
}

/// What kind of thing. Cards and permanents are all the same.
fn like(thing: &str, ctx: &mut ParseCtx<'_>) -> Option<Option<Box<magic_ir::ObjectFilter>>> {
    let anything = ["card", "cards", "permanent", "permanents"];
    if anything.iter().any(|w| thing.eq_ignore_ascii_case(w)) {
        return Some(None);
    }
    let options = FilterOpts {
        default_zone: ZoneMask::empty(),
        allow_plural_and_disjunction: true,
        strip_trailing_card: true,
        ..Default::default()
    };
    let mut of = parse_object_with_qualifiers(thing, ctx, options)?;
    of.zones = ZoneMask::empty();
    Some(Some(Box::new(of)))
}

/// "The greatest mana value among cards discarded this way", "the total power of creatures they
/// controlled that were exiled this way".
pub(super) fn measured(tokens: &[Token<'_>], ctx: &mut ParseCtx<'_>) -> Option<(Amount, usize)> {
    let end = tokens
        .windows(2)
        .position(|two| two[0].eq_ci("this") && two[1].eq_ci("way"))?;
    let text = super::filter::reconstruct_tokens_text(&tokens[..end]);
    let text = strip_prefix_ci(&text, "the ").unwrap_or(&text);
    let how = [
        ("greatest ", true),
        ("highest ", true),
        ("total ", false),
        ("combined ", false),
    ];
    let (greatest, rest) = how
        .iter()
        .find_map(|(w, greatest)| Some((*greatest, strip_prefix_ci(text, w)?)))?;
    let (stat, rest) = [
        ("power ", StatKind::Power),
        ("toughness ", StatKind::Toughness),
        ("mana value ", StatKind::ManaValue),
    ]
    .into_iter()
    .find_map(|(w, stat)| Some((stat, strip_prefix_ci(rest, w)?)))?;
    let rest = strip_prefix_ci(rest, "among ").or(strip_prefix_ci(rest, "of "))?;
    let rest = ["all ", "the "]
        .iter()
        .find_map(|w| strip_prefix_ci(rest, w))
        .unwrap_or(rest);
    let done = DOING
        .iter()
        .flat_map(|(_, done, kind)| done.iter().map(|d| (d.to_string(), *kind)));
    let put = PLACES.iter().map(|(at, kind)| (format!("put{at}"), *kind));
    let many = (
        "put into graveyards".to_string(),
        Kind::PutIntoGraveyardThisWay,
    );
    let (thing, kind) = done
        .chain(put)
        .chain([many])
        .find_map(|(w, kind)| Some((strip_suffix_ci(rest, &w)?, kind)))?;
    let thing = thing.trim();
    let thing = strip_suffix_ci(thing, " that were").unwrap_or(thing);
    let whose = [
        (" you controlled", PlayerRef::You),
        (" they controlled", PlayerRef::EachLoopPlayer),
    ];
    let whose = whose
        .into_iter()
        .find_map(|(w, who)| Some((strip_suffix_ci(thing, w)?, who)));
    let (thing, whose) = whose.map_or((thing, None), |(t, who)| (t, Some(Box::new(who))));
    let of = like(thing, ctx)?;
    let amount = Amount::StatThisWay {
        kind,
        stat,
        greatest,
        whose,
        of,
    };
    Some((amount, end + 2))
}

fn compare(
    kind: Kind,
    whose: Option<PlayerRef>,
    of: Option<Box<magic_ir::ObjectFilter>>,
    sharing: Option<Alike>,
    op: CompareOp,
    n: i32,
) -> Condition {
    let whose = whose.map(Box::new);
    Condition::Compare {
        left: Box::new(Amount::CountedThisWay {
            kind,
            whose,
            of,
            sharing,
        }),
        op,
        right: Box::new(Amount::Const { n }),
    }
}
