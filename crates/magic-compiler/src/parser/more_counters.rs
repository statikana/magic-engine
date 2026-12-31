//! "If one or more counters would be put on a creature you control, that many plus one of each of those
//! kinds of counters are put on it instead", and the other ways to say that.

use magic_ir::*;

use super::ParseCtx;
use super::filter::FilterOpts;
use super::static_def::{
    lookup_static_counter, parse_object_with_qualifiers, strip_prefix_ci, strip_suffix_ci,
};

/// "Twice that many", and how it's rounded.
struct HowMany {
    factor: f32,
    delta: i16,
    halves: bool,
}

fn how_many(text: &str) -> Option<(HowMany, &str)> {
    let how = |factor, delta| HowMany {
        factor,
        delta,
        halves: factor < 1.0,
    };
    let said = [
        ("twice that many ", how(2.0, 0)),
        ("three times that many ", how(3.0, 0)),
        ("half that many ", how(0.5, 0)),
        ("that many plus one ", how(1.0, 1)),
        ("that many plus two ", how(1.0, 2)),
        ("that many minus one ", how(1.0, -1)),
    ];
    said.into_iter()
        .find_map(|(said, how)| Some((how, strip_prefix_ci(text, said)?)))
}

/// Who puts them there, what of them they are, and what they're put on.
struct Put<'a> {
    by: Option<RelativeControl>,
    by_effects_only: bool,
    kind: &'a str,
    on: &'a str,
    /// How the second half begins and goes on: "put", "are put".
    then: (&'static str, &'static str),
}

fn put(when: &str) -> Option<Put<'_>> {
    use RelativeControl::{Opponent, You};
    let active = [
        ("if an effect would put one or more ", None, "it puts "),
        ("if you would put one or more ", Some(You), "put "),
        (
            "if an opponent would put one or more ",
            Some(Opponent),
            "they put ",
        ),
    ];
    for (said, by, then) in active {
        if let Some(rest) = strip_prefix_ci(when, said) {
            let (kind, on) = counters_on(rest, "counters on ")?;
            return Some(Put {
                by,
                by_effects_only: by.is_none(),
                kind,
                on,
                then: (then, " on "),
            });
        }
    }
    if let Some(got) = strip_prefix_ci(when, "if you would get one or more ") {
        let kind = match got {
            "{E}" => "{E}",
            _ => strip_suffix_ci(got, "counters")?.trim_end(),
        };
        return Some(Put {
            by: None,
            by_effects_only: false,
            kind,
            on: "yourself",
            then: ("you get ", ""),
        });
    }
    let rest = strip_prefix_ci(when, "if one or more ")?;
    let (kind, on) = counters_on(rest, "counters would be put on ")?;
    Some(Put {
        by: None,
        by_effects_only: false,
        kind,
        on,
        then: ("", " are put on "),
    })
}

/// "+1/+1 counters on a creature": which, and on what.
fn counters_on<'a>(text: &'a str, between: &str) -> Option<(&'a str, &'a str)> {
    let (kind, on) = text.split_once(between)?;
    Some((kind.trim_end(), on))
}

pub(super) fn counters_instead(text: &str, ctx: &mut ParseCtx<'_>) -> Option<StaticBody> {
    let mut commas = text.match_indices(", ").map(|(at, _)| at);
    commas.find_map(|at| {
        let before = ctx.interner.checkpoint();
        let found = in_halves(&text[..at], &text[at + 2..], ctx);
        if found.is_none() {
            ctx.interner.rollback(before);
        }
        found
    })
}

fn in_halves(when: &str, then: &str, ctx: &mut ParseCtx<'_>) -> Option<StaticBody> {
    let put = put(when)?;
    let (begins, goes_on) = put.then;
    // "That many -1/-1 counters minus one."
    let less = format!("that many {} counters minus one", put.kind);
    let then = then.replacen(
        &less,
        &format!("that many minus one {} counters", put.kind),
        1,
    );
    let (how, rest) = how_many(strip_prefix_ci(&then, begins)?)?;
    let rest = match how.halves {
        true => strip_suffix_ci(rest, " instead, rounded down")?,
        false => strip_suffix_ci(rest, " instead")?,
    };
    let of_them = ["of each of those kinds of counters", "of those counters"];
    let rest = of_them
        .iter()
        .find_map(|said| strip_prefix_ci(rest, said))
        .or_else(|| {
            let kind = strip_prefix_ci(rest, put.kind).filter(|_| !put.kind.is_empty())?;
            match put.kind {
                "{E}" => Some(kind),
                _ => strip_prefix_ci(kind, " counters"),
            }
        })?;
    match strip_prefix_ci(rest, goes_on)? {
        "" if goes_on.is_empty() => {}
        "it" | "that permanent" | "that creature" | "that artifact" => {}
        "that permanent or player" if put.on.contains("player") || put.on.contains("yourself") => {}
        _ => return None,
    }

    let counter = match put.kind {
        "" => None,
        "{E}" => Some(lookup_static_counter("energy", ctx)?),
        kind => Some(lookup_static_counter(kind, ctx)?),
    };
    let (on, on_players) = match strip_suffix_ci(put.on, " or on yourself") {
        Some(on) => (Some(on), Some(RelativeControl::You)),
        None if put.on == "yourself" => (None, Some(RelativeControl::You)),
        None => match strip_suffix_ci(put.on, " or player") {
            Some(on) => (Some(on), Some(RelativeControl::All)),
            None => (Some(put.on), None),
        },
    };
    let filter = match on {
        None => None,
        // Itself: none of the others.
        Some("~") => {
            let another = ObjectFilter {
                extra: vec![ObjectPredicate::NotSelf],
                ..Default::default()
            };
            Some(ObjectFilter {
                extra: vec![ObjectPredicate::NoneOf {
                    filters: vec![another],
                }],
                ..Default::default()
            })
        }
        Some("a permanent") => Some(ObjectFilter::default()),
        Some("a permanent you control" | "a permanent your team controls") => Some(ObjectFilter {
            controller: Some(RelativeControl::You),
            ..Default::default()
        }),
        Some(on) => {
            let options = FilterOpts {
                allow_plural_and_disjunction: true,
                ..Default::default()
            };
            let mut of = parse_object_with_qualifiers(on, ctx, options)?;
            of.zones = ZoneMask::empty();
            Some(of)
        }
    };
    Some(StaticBody::Multiplier {
        what: MultiplierTarget::Counters,
        factor: how.factor,
        delta: how.delta,
        cause: None,
        cause_or: Vec::new(),
        filter: filter.map(Box::new),
        counter,
        round: how.halves.then_some(RoundMode::Down),
        on_players,
        who_places: put.by,
        who_creates: None,
        extra_token: None,
        extra_token_matching_count: false,
        trigger_source_attached_to: false,
        by_effects_only: put.by_effects_only,
    })
}
