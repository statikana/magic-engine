//! "Each player chooses a creature they control. Destroy the rest", and every other way to say that some
//! are kept and all others go.

use magic_ir::{ALL_PLAYERS, KeepSome, Kept, OTHER_PILE, WhoKeeps};

use super::*;
use crate::parser::static_def::split_once_ci;

/// What `made_plain` puts before the two halves of it.
const KEEP: &str = "keep:";
const REST: &str = "the rest:";

/// What comes of those that nobody chose.
struct Rest<'t> {
    /// Said of "it": nothing for what each player sacrifices.
    does: Option<String>,
    /// "All other nonland permanents", if that's said again.
    what: Option<&'t str>,
}

fn the_rest(t: &str) -> Option<Rest<'_>> {
    let t = trim_trailing_period(t.trim());
    let t = strip_prefix_word_ci(t, "then").unwrap_or(t);
    let (t, may) = match strip_prefix_word_ci(t, "you may") {
        Some(t) => (t, "you may "),
        None => (t, ""),
    };
    let whose = strip_prefix_word_ci(t, "each player");
    for verb in ["sacrifices", "sacrifice"] {
        if let Some(what) = strip_prefix_word_ci(whose.unwrap_or(t), verb) {
            let what = others(what)?;
            return may.is_empty().then_some(Rest { does: None, what });
        }
    }
    let said = [
        ("destroy", "", "destroy it"),
        ("exile", "", "exile it"),
        ("exiles", "", "exile it"),
        (
            "return",
            "to their owners' hands",
            "return it to its owner's hand",
        ),
        ("", "phase out", "it phases out"),
    ];
    said.iter().find_map(|(verb, end, does)| {
        let what = match *verb {
            "" => Some(t),
            verb => strip_prefix_word_ci(t, verb),
        }?;
        let what = match *end {
            "" => Some(what),
            end => strip_suffix_word_ci(what, end),
        }?;
        Some(Rest {
            does: Some(format!("{may}{does}")),
            what: others(what)?,
        })
    })
}

/// "The rest", "all other creatures", "each creature not chosen this way".
fn others(t: &str) -> Option<Option<&str>> {
    let t = t.trim();
    if eq_ci(t, "the rest") {
        return Some(None);
    }
    if let Some(what) = strip_prefix_word_ci(t, "all other") {
        return Some(Some(what));
    }
    let all = strip_prefix_word_ci(t, "all").or_else(|| strip_prefix_word_ci(t, "each"))?;
    let unchosen = ["not chosen this way", "that weren't chosen this way"];
    let what = unchosen.iter().find_map(|w| strip_suffix_word_ci(all, w))?;
    Some(Some(what))
}

/// Who chooses, for whom, and what.
fn who(t: &str) -> Option<(&str, bool, bool, &str)> {
    let (t, first) = match strip_prefix_word_ci(t, "starting with you,") {
        Some(t) => (t, true),
        None => (t, false),
    };
    for who in ["each player", "each opponent", "that player"] {
        if let Some(what) =
            strip_prefix_word_ci(t, who).and_then(|t| strip_prefix_word_ci(t, "chooses"))
        {
            return Some((who, false, first, what));
        }
    }
    let for_each = ["for each player, you choose", "for each player, choose"];
    if let Some(what) = for_each.iter().find_map(|w| strip_prefix_word_ci(t, w)) {
        return Some(("each player", true, first, what));
    }
    let what = strip_prefix_word_ci(t, "choose")?;
    (!contains_word_ci(what, "target")).then_some(("you", false, first, what))
}

pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(one) = sentences.get(at) {
        let t = trim_trailing_period(one.text.trim());
        at += 1;
        let mut say = |text: String| {
            out.push(NormalizedSentence {
                text,
                span: one.span,
            })
        };
        // "Each player puts a vow counter on a creature they control and sacrifices the rest."
        if let Some((puts, rest)) = split_once_ci(t, " and sacrifices ")
            && let Some((counter, on)) = puts.split_once(" counter on ")
            && let Some(counter) = strip_prefix_word_ci(counter, "each player puts")
            && the_rest(&format!("sacrifices {rest}")).is_some()
        {
            say(format!("{KEEP} each player chooses {on}"));
            say(format!("Put {counter} counter on it."));
            say(format!("{REST} sacrifices {rest}"));
            continue;
        }
        if who(t).is_none() {
            out.push(one.clone());
            continue;
        }
        let both = [", then ", " and "].iter().find_map(|sep| {
            let (a, b) = t.rfind(sep).map(|n| (&t[..n], &t[n + sep.len()..]))?;
            the_rest(b).is_some().then_some((a, b))
        });
        if let Some((choose, rest)) = both {
            say(format!("{KEEP} {choose}"));
            say(format!("{REST} {rest}"));
            continue;
        }
        match sentences.get(at) {
            Some(next) if the_rest(&next.text).is_some() => {
                say(format!("{KEEP} {t}"));
                let text = format!("{REST} {}", trim_trailing_period(next.text.trim()));
                let span = next.span;
                out.push(NormalizedSentence { text, span });
                at += 1;
            }
            _ => out.push(one.clone()),
        }
    }
    (out.len() != sentences.len() || out.iter().any(|s| s.text.starts_with(KEEP))).then_some(out)
}

pub(super) fn said(
    text: &str,
    offset: u32,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = trim_trailing_period(text.trim());
    let span = Span {
        start: offset,
        end: offset + text.len() as u32,
    };
    let mark = state.mark(ctx);
    let done = if let Some(t) = strip_prefix_ci(t, KEEP) {
        chooses(t.trim(), span, ctx, state)
    } else if let Some(t) = strip_prefix_ci(t, REST) {
        goes(t.trim(), offset, span, ctx, state)
    } else {
        return you_instead(t, ctx, state).is_some();
    };
    if done.is_none() {
        state.rollback(mark, ctx);
    }
    done.is_some()
}

fn last_kept<'s>(state: &'s mut ParserState<'_>) -> Option<(usize, &'s mut EffectStep)> {
    let all = state.steps.iter_mut().enumerate();
    all.rev()
        .find(|(_, s)| matches!(s.op, EffectOp::ChooseToKeep { .. }))
}

/// "If {B}{R} was spent to cast this spell, you choose the permanents for each player instead."
fn you_instead(t: &str, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    let when = strip_suffix_word_ci(t, "you choose the permanents for each player instead")?;
    let when = strip_prefix_word_ci(when.trim().trim_end_matches(','), "if")?;
    last_kept(state)?;
    let condition = Box::new(parse_condition_str(when, ctx, state)?);
    let EffectOp::ChooseToKeep { keep } = &mut last_kept(state)?.1.op else {
        return None;
    };
    keep.chosen_by = WhoKeeps::YouIf { condition };
    Some(())
}

/// The next sentences can be about what's kept.
fn goes(
    t: &str,
    offset: u32,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let Rest { does, what } = the_rest(t)?;
    let filter = match what {
        Some(what) => Some(theirs(what, ctx, state)?),
        None => None,
    };
    let (at, step) = last_kept(state)?;
    let name = step.bind_as.clone()?;
    if let EffectOp::ChooseToKeep { keep } = &mut step.op {
        keep.rest = filter.map(Box::new);
    }
    let other = format!("{name}{OTHER_PILE}");
    match does {
        None => {
            let op = EffectOp::Sacrifice {
                select: SelectionMod::default(),
            };
            let name = format!("{other}{ALL_PLAYERS}");
            state.push_step(make_step(op, Selector::Binding { name }, span), false);
        }
        Some(does) => {
            state.set_last(Some((Ref::Binding { name: other }, at)));
            let from = state.steps.len();
            if !parse_clauses_into_depth(&does, offset, 1, ctx, state) || state.steps.len() == from
            {
                return None;
            }
        }
    }
    let now = state.steps.len() - 1;
    state.set_last(Some((Ref::Binding { name }, now)));
    Some(())
}

/// "Creatures they control": `they` are whoever chooses.
fn theirs(t: &str, ctx: &mut ParseCtx<'_>, state: &ParserState<'_>) -> Option<ObjectFilter> {
    let inner = each::inside(state);
    let t = strip_prefix_word_ci(t.trim(), "the").unwrap_or(t.trim());
    let (t, others) = match strip_suffix_word_ci(t, "other than ~") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let toks = tokenize(t, 0);
    let opts = FilterOpts {
        default_zone: ZoneMask::BATTLEFIELD,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let (mut filter, used) = parse_object_filter(&toks, ctx, opts, &inner)?;
    if used != toks.len() || toks.is_empty() {
        return None;
    }
    if filter.zones.is_empty() {
        filter.zones = ZoneMask::BATTLEFIELD;
    }
    if others {
        filter.flags |= magic_ir::FilterFlags::OTHER;
    }
    Some(filter)
}

/// "An artifact, a creature, and a land": each one, without where it is.
fn each_of(list: &str, ctx: &mut ParseCtx<'_>) -> Option<Vec<Kept>> {
    let one = |t: &str, ctx: &mut ParseCtx<'_>| {
        let t = t.trim();
        let t = strip_prefix_word_ci(t, "and").unwrap_or(t);
        let noun = strip_prefix_word_ci(t, "an").or_else(|| strip_prefix_word_ci(t, "a"))?;
        kept_one(noun.trim(), ctx)
    };
    let list = list.trim().trim_end_matches(',');
    list.split(", ").map(|t| one(t, ctx)).collect()
}

fn kept_one(noun: &str, ctx: &mut ParseCtx<'_>) -> Option<Kept> {
    let toks = tokenize(noun, 0);
    let nobody = crate::parser::filter::NullScope;
    let (mut of, used) = parse_object_filter(&toks, ctx, FilterOpts::default(), &nobody)?;
    if used != toks.len() || toks.is_empty() {
        return None;
    }
    of.zones = ZoneMask::empty();
    Some(Kept {
        of: Some(Box::new(of)),
        word: noun.to_string(),
        count: Some(Box::new(Amount::Const { n: 1 })),
        up_to: false,
    })
}

fn all_of(nouns: &[&str], ctx: &mut ParseCtx<'_>) -> Option<Vec<Kept>> {
    nouns.iter().map(|noun| kept_one(noun, ctx)).collect()
}

fn chooses(t: &str, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    let (players, for_them, you_first, what) = who(t)?;
    let (what, chance) = match strip_suffix_word_ci(what, "at random") {
        Some(what) => (what, true),
        None => (what, false),
    };
    let mut keep = KeepSome {
        from: Box::default(),
        which: Vec::new(),
        total_power: None,
        apart: false,
        chosen_by: match (for_them, chance) {
            (true, _) => WhoKeeps::You,
            (_, true) => WhoKeeps::Chance,
            _ => WhoKeeps::Themselves,
        },
        you_first,
        rest: None,
    };
    let from = if let Some((list, from)) = split_once_ci(what, " from among ") {
        if eq_ci(list.trim(), "a party") {
            keep.which = all_of(&["Cleric", "Rogue", "Warrior", "Wizard"], ctx)?;
            keep.which.iter_mut().for_each(|one| one.up_to = true);
            keep.apart = true;
        } else {
            keep.which = each_of(list, ctx)?;
        }
        from
    } else if let Some(from) =
        strip_prefix_word_ci(what, "from among").or_else(|| strip_prefix_word_ci(what, "from"))
    {
        let whose = ["they control ", "that player controls "];
        let end = whose
            .iter()
            .find_map(|w| find_word_ci(from, w.trim()).map(|at| at + w.len()))?;
        let (from, list) = from.split_at_checked(end)?;
        keep.which = if eq_ci(list.trim(), "a land of each basic land type") {
            all_of(&["Plains", "Island", "Swamp", "Mountain", "Forest"], ctx)?
        } else {
            each_of(list, ctx)?
        };
        from
    } else if eq_ci(what, "a permanent they control of each permanent type") {
        let types = [
            "artifact",
            "battle",
            "creature",
            "enchantment",
            "land",
            "planeswalker",
        ];
        keep.which = all_of(&types, ctx)?;
        "permanents they control"
    } else {
        let (count, up_to, rest) = how_many(what)?;
        let rest = match split_once_ci(rest, " with total power ") {
            Some((rest, n)) if count.is_none() => {
                let n = parse_small_number(strip_suffix_word_ci(n, "or less")?)?;
                keep.total_power = Some(Box::new(Amount::Const { n }));
                rest
            }
            Some(_) => return None,
            None => rest,
        };
        keep.which.push(Kept {
            of: None,
            word: String::new(),
            count: count.map(|n| Box::new(Amount::Const { n })),
            up_to,
        });
        rest
    };
    keep.from = Box::new(theirs(from, ctx, state)?);
    let who = match players {
        "each player" => each_player(),
        "each opponent" => Selector::Player {
            filter: PlayerFilter {
                relation: PlayerRelation::EachOpponent,
            },
        },
        "that player" => Selector::PlayerRef {
            player: state.single_player_ref().unwrap_or(PlayerRef::EventPlayer),
        },
        _ => you_sel(),
    };
    let keep = Box::new(keep);
    let mut step = make_step(EffectOp::ChooseToKeep { keep }, who, span);
    let name = state.alloc_bind_name("kept");
    step.bind_as = Some(name.clone());
    let at = state.steps.len();
    state.push_step(step, false);
    state.set_last(Some((Ref::Binding { name }, at)));
    Some(())
}

/// "A", "six", "up to two", "any number of", and of what.
fn how_many(t: &str) -> Option<(Option<i32>, bool, &str)> {
    if let Some(what) = strip_prefix_word_ci(t, "any number of") {
        return Some((None, true, what));
    }
    let (t, up_to) = match strip_prefix_word_ci(t, "up to") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let (n, what) = t.trim().split_once(' ')?;
    let n = match n.to_ascii_lowercase().as_str() {
        "a" | "an" => 1,
        n => parse_small_number(n)?,
    };
    Some((Some(n), up_to, what))
}
