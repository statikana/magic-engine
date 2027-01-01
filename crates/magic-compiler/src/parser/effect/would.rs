//! "If you would draw a card, … instead", "if a creature would die this turn, instead exile it and …",
//! "the next time you would lose the game this turn, instead …" (CR 614.1a): what would happen, and what
//! does. The same words for a static ability and for what a spell or ability sets up.

use magic_ir::{
    Condition, CountScaleSpec, Duration, EventDetail, EventFilter, EventKind, EventPattern,
    LifeGainScaleSpec, ReplacementDef, ReplacementWith, TriggerSubject, ZoneChangeMod,
};

use super::*;
use crate::parser::prevent::how_long;
use crate::parser::static_def::{parse_object_with_qualifiers, parse_static_condition};

/// What's said, and for how long. Without `long` it's what an ability says all the time.
pub(in crate::parser) struct Said {
    pub replacement: ReplacementDef,
    pub long: Option<Duration>,
    /// "The next time".
    pub once: bool,
    pub targets: Vec<TargetSpec>,
}

/// What would happen.
struct Would {
    of: TriggerDef,
    who: Option<PlayerFilter>,
    /// "The card": what the event is about, in words.
    about: &'static [&'static str],
}

fn player(who: &str) -> Option<Option<PlayerFilter>> {
    let of = |relation| Some(PlayerFilter { relation });
    Some(match who {
        w if eq_ci(w, "you") => of(PlayerRelation::You),
        w if eq_ci(w, "an opponent") => of(PlayerRelation::Opponent),
        w if eq_ci(w, "a player") => None,
        _ => return None,
    })
}

fn does(what: &str) -> Option<Would> {
    let not_the_first = [
        " except the first one you draw in each of your draw steps",
        " except the first one they draw in each of their draw steps",
        " except the first card you draw during each of your draw steps",
    ];
    let skipped = not_the_first
        .iter()
        .find_map(|w| strip_suffix_word_ci(what, w.trim_start()));
    let event = skipped.unwrap_or(what).trim();
    let draws = [
        ("draw a card", None),
        ("draw one or more cards", Some(1)),
        ("draw two or more cards", Some(2)),
    ];
    let player = |of| Would {
        of: TriggerDef::of(of),
        who: None,
        about: &[],
    };
    if let Some((_, at_least)) = draws.iter().find(|(w, _)| eq_ci(event, w)) {
        let mut would = player(EventKind::DrawReplacement);
        if skipped.is_some() || at_least.is_some() {
            would.of.filter.detail = Some(EventDetail::Draw {
                except_first_in_draw_step: skipped.is_some(),
                at_least: *at_least,
            });
        }
        return Some(would);
    }
    if skipped.is_some() {
        return None;
    }
    let others = [
        ("gain life", EventKind::LifeGainReplacement),
        ("scry a number of cards", EventKind::Scry),
        ("mill one or more cards", EventKind::MillReplacement),
        ("lose the game", EventKind::PlayerLostGame),
    ];
    let (_, kind) = others.iter().find(|(w, _)| eq_ci(event, w))?;
    Some(player(*kind))
}

/// "A creature an opponent controls would die", "a card would be put into your graveyard from anywhere",
/// "a nontoken creature would enter and it wasn't cast".
fn goes(what: &str, happens: &str, ctx: &mut ParseCtx<'_>) -> Option<Would> {
    let anywhere = ZoneMask::empty();
    let there = ZoneMask::BATTLEFIELD;
    let to_graveyard = || {
        let t = strip_prefix_word_ci(happens, "be put into")?;
        let (t, from) = match strip_suffix_word_ci(t, "from anywhere") {
            Some(t) => (t, anywhere),
            None => match strip_suffix_word_ci(t, "from the battlefield") {
                Some(t) => (t, there),
                None => (t, anywhere),
            },
        };
        let whose = [
            ("a graveyard", None),
            ("your graveyard", Some(RelativeControl::You)),
            ("an opponent's graveyard", Some(RelativeControl::Opponent)),
        ];
        let (_, whose) = whose.into_iter().find(|(w, _)| eq_ci(t, w))?;
        Some((from, Some(Zone::Graveyard), whose))
    };
    let not_cast = eq_ci(happens, "enter and it wasn't cast");
    let (from, to, whose) = match happens {
        h if eq_ci(h, "die") => (there, Some(Zone::Graveyard), None),
        h if eq_ci(h, "leave the battlefield") => (there, None, None),
        _ if not_cast => (anywhere, Some(Zone::Battlefield), None),
        _ => to_graveyard()?,
    };
    let what = strip_prefix_word_ci(what, "a")
        .or_else(|| strip_prefix_word_ci(what, "an"))
        .unwrap_or(what);
    let itself = ["~", "this creature", "this permanent", "this land"];
    let object = if itself.iter().any(|w| eq_ci(what, w)) {
        TriggerSubject::SelfObj
    } else {
        // A token isn't a card.
        let mut all = if eq_ci(what, "card") {
            ObjectFilter {
                flags: FilterFlags::NONTOKEN,
                ..Default::default()
            }
        } else if eq_ci(what, "card or token") {
            ObjectFilter::default()
        } else {
            parse_object_with_qualifiers(what, ctx, FilterOpts::default())?
        };
        // Tokens that are created don't come from anywhere, and that isn't asked here.
        if not_cast && !all.flags.contains(FilterFlags::NONTOKEN) {
            return None;
        }
        all.zones = ZoneMask::empty();
        if whose.is_some() {
            all.owner = whose;
        }
        TriggerSubject::Filter {
            filter: Box::new(all),
        }
    };
    let mut of = TriggerDef::of(EventKind::ZoneChange);
    of.filter = EventFilter {
        object: Some(object),
        detail: Some(EventDetail::ZoneChange {
            from,
            to,
            from_anywhere: false,
            not_from_zone: not_cast.then_some(Zone::Stack),
            not_to_zone: None,
            enters_untapped: false,
            dealt_damage_by_self_this_turn: false,
        }),
        ..Default::default()
    };
    Some(Would {
        of,
        who: None,
        about: &["it", "that card", "that creature", "that permanent", "~"],
    })
}

fn split_word<'a>(t: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let at = find_word_ci(t, word)?;
    Some((&t[..at], &t[at + word.len()..]))
}

/// "Twice that many cards", "that many cards plus one".
fn count(t: &str, verb: &str, one: bool) -> Option<CountScaleSpec> {
    let who = ["you ", "they ", "that player ", ""];
    let t = who.iter().find_map(|w| {
        let rest = match w.is_empty() {
            true => t,
            false => strip_prefix_word_ci(t, w.trim_end())?,
        };
        strip_prefix_word_ci(rest, verb).or_else(|| strip_prefix_word_ci(rest, &format!("{verb}s")))
    })?;
    if eq_ci(t, "twice that many cards") || (one && eq_ci(t, "two cards")) {
        return Some(CountScaleSpec {
            factor: Some(2),
            delta: None,
        });
    }
    let more = strip_prefix_word_ci(t, "that many cards plus")?;
    let n = crate::parser::value::parse_small_number(more)?;
    Some(CountScaleSpec {
        factor: None,
        delta: Some(i16::try_from(n).ok()?),
    })
}

/// "Exile it", "return it to its owner's hand", and what else is done.
fn elsewhere<'a>(t: &'a str, about: &[&str]) -> Option<(ZoneChangeMod, Option<&'a str>)> {
    let places = [
        ("return", "to its owner's hand", Zone::Hand, None),
        ("put", "into its owner's hand", Zone::Hand, None),
        (
            "put",
            "on top of its owner's library",
            Zone::Library,
            Some(LibraryPosition::Top),
        ),
        (
            "put",
            "on the bottom of its owner's library",
            Zone::Library,
            Some(LibraryPosition::Bottom),
        ),
        ("exile", "", Zone::Exile, None),
    ];
    let (to, library, rest) = about.iter().find_map(|it| {
        places.iter().find_map(|(does, place, to, library)| {
            let words = format!("{does} {it} {place}");
            let rest = strip_prefix_word_ci(t, words.trim_end())?;
            Some((*to, *library, rest))
        })
    })?;
    let to = ZoneChangeMod {
        to: Some(to),
        library,
        ..Default::default()
    };
    if rest.is_empty() {
        return Some((to, None));
    }
    // "Exile it with an egg counter on it" is the same as "exile it and put an egg counter on it".
    Some((to, Some(strip_prefix_word_ci(rest, "and").unwrap_or(rest))))
}

/// "When you do, create a 2/2 green Wolf creature token": it triggers once that's done (CR 603.12).
fn when_you_do(would: &TriggerDef, more: &str, ctx: &mut ParseCtx<'_>) -> Option<Vec<EffectStep>> {
    strip_prefix_word_ci(more, "when you do,")?;
    let read = parse_effects(
        &format!("exile it. {more}"),
        0,
        AbilityContext::Triggered,
        Some(would),
        ctx,
    );
    let [exiled] = &read.steps[..] else {
        return None;
    };
    if !read.unparsed.is_empty() || read.modal.is_some() || !read.targets.is_empty() {
        return None;
    }
    let mut then = exiled.reflexive_trigger.clone()?;
    then.event_filter = None;
    let mut step = make_step(EffectOp::PayCost, Selector::None, exiled.span);
    step.reflexive_trigger = Some(then);
    Some(vec![step])
}

/// "With a hit counter on it", "with three egg counters on it".
fn with_counters(t: &str) -> Option<(&str, &str)> {
    let t = strip_prefix_word_ci(t, "with").or_else(|| strip_prefix_word_ci(t, "put"))?;
    let t = strip_suffix_word_ci(t, "on it")?;
    let (n, kind) = t.split_once(' ')?;
    let kind =
        strip_suffix_word_ci(kind, "counter").or_else(|| strip_suffix_word_ci(kind, "counters"))?;
    (!kind.contains(' ')).then_some((n, kind))
}

/// One sentence about what would happen, and `more`: the sentences after it.
pub(in crate::parser) fn read(
    sentence: &str,
    more: &str,
    condition: Option<Condition>,
    ctx: &mut ParseCtx<'_>,
) -> Option<Said> {
    let before = ctx.interner.checkpoint();
    let said = reads(sentence, more, condition, ctx);
    if said.is_none() {
        ctx.interner.rollback(before);
    }
    said
}

fn reads(
    sentence: &str,
    more: &str,
    condition: Option<Condition>,
    ctx: &mut ParseCtx<'_>,
) -> Option<Said> {
    let t = trim_trailing_period(sentence.trim());
    let (t, long) = how_long(t);
    let next = strip_prefix_word_ci(&t, "the next time");
    let t = next.or_else(|| strip_prefix_word_ci(&t, "if"))?;
    let (who, rest) = split_word(t, "would")?;
    let comma = rest.find(", ")?;
    let (happens, what) = (rest[..comma].trim(), rest[comma + 2..].trim());
    let (happens, while_) = match split_word(happens, "while") {
        Some((happens, while_)) => (happens.trim(), Some(while_)),
        None => (happens, None),
    };
    // "Exile it instead of putting it anywhere else".
    let anywhere = [
        "of putting it anywhere else",
        "of putting that card anywhere else",
    ];
    let what = anywhere
        .iter()
        .find_map(|w| strip_suffix_word_ci(what, w))
        .unwrap_or(what);
    let what = match strip_prefix_word_ci(what, "instead") {
        Some(what) => what.to_string(),
        None => match strip_suffix_word_ci(what, "instead") {
            Some(what) => what.to_string(),
            None => {
                let what = strip_prefix_word_ci(what, "you may instead")?;
                format!("you may {what}")
            }
        },
    };
    let (what, optional) = match strip_prefix_word_ci(&what, "you may") {
        Some(what) => (what, true),
        None => (what.as_str(), false),
    };
    let would = match player(who.trim()) {
        Some(who) => Would {
            who,
            ..does(happens)?
        },
        None => goes(who.trim(), happens, ctx)?,
    };
    let condition = match (while_, condition) {
        (None, condition) => condition,
        (Some(w), None) => Some(parse_static_condition(w, ctx)?),
        (Some(w), Some(also)) => Some(Condition::And {
            of: vec![also, parse_static_condition(w, ctx)?],
        }),
    };
    let mut targets = Vec::new();
    let mut steps = |words: &str, of: &TriggerDef, ctx: &mut ParseCtx<'_>| {
        let all = match more.is_empty() {
            true => format!("{words}."),
            false => format!("{words}. {more}"),
        };
        let mut read = parse_effects(&all, 0, AbilityContext::Triggered, Some(of), ctx);
        if !read.unparsed.is_empty() || read.modal.is_some() || read.steps.is_empty() {
            return None;
        }
        targets.append(&mut read.targets);
        prevented::that_much(read.steps)
    };
    let skips = [
        "that player gains no life",
        "that player skips that draw",
        "they skip that draw",
        "skip that draw",
    ];
    let one = !matches!(
        would.of.filter.detail,
        Some(EventDetail::Draw {
            at_least: Some(_),
            ..
        })
    );
    let scale = match would.of.event {
        EventKind::DrawReplacement => count(what, "draw", one),
        EventKind::MillReplacement => count(what, "mill", false),
        EventKind::Scry => count(what, "scry", false),
        _ => None,
    };
    let twice = ["you gain twice that much life", "gain twice that much life"];
    let with = if more.is_empty() && skips.iter().any(|w| eq_ci(what, w)) {
        ReplacementWith::Skip
    } else if let Some(spec) = scale.filter(|_| more.is_empty()) {
        ReplacementWith::CountScale { spec }
    } else if would.of.event == EventKind::LifeGainReplacement
        && more.is_empty()
        && twice.iter().any(|w| eq_ci(what, w))
    {
        ReplacementWith::LifeGainScale {
            spec: LifeGainScaleSpec {
                double: true,
                add: None,
            },
        }
    } else if would.of.event == EventKind::ZoneChange {
        let (mut mod_spec, and) = elsewhere(what, would.about)?;
        // What's done after that is done to what it is there.
        let mut there = would.of.clone();
        if let Some(EventDetail::ZoneChange { to, .. }) = &mut there.filter.detail {
            *to = mod_spec.to;
        }
        match and {
            Some(and) => match with_counters(and) {
                Some((n, kind)) if more.is_empty() && mod_spec.to == Some(Zone::Exile) => {
                    if eq_ci(n, "a") || eq_ci(n, "an") {
                        mod_spec.exile_with_counter = Some(ctx.interner.intern_counter(kind));
                    } else {
                        let put = format!("put {n} {kind} counters on it");
                        mod_spec.then = steps(&put, &there, ctx)?;
                    }
                }
                _ => mod_spec.then = steps(and, &there, ctx)?,
            },
            None if !more.is_empty() => {
                mod_spec.then = when_you_do(&would.of, more, ctx)?;
            }
            None => {}
        }
        ReplacementWith::ZoneChange {
            mod_spec: Box::new(mod_spec),
        }
    } else {
        ReplacementWith::Execute {
            steps: steps(what, &would.of, ctx)?,
        }
    };
    let replacement = ReplacementDef {
        replaces: EventPattern {
            event: would.of.event,
            filter: would.of.filter,
        },
        with,
        self_replacement: false,
        who: would.who,
        condition: condition.map(Box::new),
        optional,
    };
    Some(Said {
        replacement,
        long,
        once: next.is_some(),
        targets,
    })
}

/// "Until end of turn, if you would draw a card, draw two cards instead": from now on.
pub(super) fn from_now_on(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    if find_word_ci(t, "would").is_none() || find_word_ci(t, "instead").is_none() {
        return false;
    }
    let before = ctx.interner.checkpoint();
    let Some(said) = read(t, "", None, ctx) else {
        return false;
    };
    // What's targeted is numbered from the first one.
    let aimed = said.targets.is_empty() || state.targets.is_empty();
    if said.long.is_none() || !aimed {
        ctx.interner.rollback(before);
        return false;
    }
    state.targets.extend(said.targets);
    let op = EffectOp::ReplaceForNow {
        replacement: Box::new(said.replacement),
        duration: said.long.filter(|long| *long != Duration::EndOfTurn),
        once: said.once,
    };
    state.push_step(make_step(op, you_sel(), span), false);
    true
}

/// "If a permanent would be put into a graveyard this turn, instead exile it and return it at the beginning
/// of the next end step": not all of that waits for the end step.
pub(super) fn and_later(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    starts_with_word_ci(t, "if")
        && find_word_ci(t, "instead exile it and return it").is_some()
        && from_now_on(trim_trailing_period(t), span, ctx, state)
}
