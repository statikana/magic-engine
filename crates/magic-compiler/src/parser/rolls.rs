//! Dice and coins (CR 705 and 706): "roll a d20 and add the number of cards in your hand", "flip two
//! coins", what a result is called afterwards, and the rows of a results table.

use magic_ir::{
    Amount, CompareOp, Condition, DiceKept, EffectOp, EffectStep, PlayerFilter, PlayerRelation,
    RollOutcome, RuleMod, StaticBody, StaticDef,
};

use super::static_def::{eq_ci, make_static, strip_prefix_ci, strip_suffix_ci, trim_sentence};
use super::value::parse_small_number;

fn of(outcome: RollOutcome) -> Amount {
    Amount::Rolled { outcome }
}

fn between(min: i32, max: i32) -> Amount {
    of(RollOutcome::Between { min, max })
}

fn how_many(left: Amount, op: CompareOp, right: Amount) -> Condition {
    Condition::Compare {
        left: Box::new(left),
        op,
        right: Box::new(right),
    }
}

/// "A d20", "two six-sided dice", "a six-sided die twice": how many, and with how many sides.
fn dice(t: &str) -> Option<(&str, u16)> {
    let (t, twice) = match strip_suffix_ci(t, " twice") {
        Some(t) => (t, true),
        None => (t, false),
    };
    let (n, sides) =
        match strip_suffix_ci(t, "-sided die").or_else(|| strip_suffix_ci(t, "-sided dice")) {
            Some(t) => {
                let (n, sides) = t.rsplit_once(' ')?;
                (n, u16::try_from(parse_small_number(sides)?).ok()?)
            }
            None => {
                let (n, die) = t.rsplit_once(' ')?;
                (n, strip_prefix_ci(die, "d")?.parse().ok()?)
            }
        };
    let one = eq_ci(n, "a") || eq_ci(n, "an");
    (sides >= 2 && (one || !twice)).then_some((
        if twice {
            "two"
        } else if one {
            "one"
        } else {
            n
        },
        sides,
    ))
}

/// What comes after "roll": the step, and how many of them as it's written.
pub(super) fn roll(
    t: &str,
    amount: &mut dyn FnMut(&str) -> Option<Amount>,
) -> Option<(EffectOp, Amount)> {
    let t = trim_sentence(t);
    let mut keep = DiceKept::All;
    let ignored = [
        " and ignore the lower roll",
        " and ignore the lowest roll",
        " and ignore all but the highest roll",
    ];
    let mut t = match ignored.iter().find_map(|i| strip_suffix_ci(t, i)) {
        Some(rest) => {
            keep = DiceKept::Highest;
            rest
        }
        None => t,
    };
    let mut bonus = None;
    for (word, sign) in [(" and add ", 1), (" and subtract ", -1)] {
        if let Some((before, more)) = split_ci(t, word) {
            let more = amount(more)?;
            bonus = Some(Box::new(match sign {
                1 => more,
                _ => Amount::Mul {
                    factor: -1,
                    of: Box::new(more),
                },
            }));
            t = before;
        }
    }
    let (t, each) = match split_ci(t, " for each ") {
        Some((t, each)) => (
            t,
            Some(amount(&format!("the number of {each}")).or_else(|| amount(each))?),
        ),
        None => (t, None),
    };
    let (n, sides) = dice(t)?;
    let n = match each {
        Some(each) if n == "one" => each,
        Some(_) => return None,
        None => amount(n)?,
    };
    let table = Vec::new();
    let op = EffectOp::RollDie {
        sides,
        keep,
        bonus,
        table,
    };
    Some((op, n))
}

/// What comes after "flip".
pub(super) fn flip(
    t: &str,
    amount: &mut dyn FnMut(&str) -> Option<Amount>,
) -> Option<(EffectOp, Amount)> {
    let t = trim_sentence(t);
    let flip = |until_lose| EffectOp::FlipCoin { until_lose };
    if eq_ci(t, "a coin until you lose a flip") {
        return Some((flip(true), Amount::Const { n: 1 }));
    }
    let n = match strip_suffix_ci(t, " coins").or_else(|| strip_suffix_ci(t, " coin"))? {
        a if eq_ci(a, "a") => Amount::Const { n: 1 },
        n => amount(n)?,
    };
    Some((flip(false), n))
}

fn split_ci<'t>(t: &'t str, at: &str) -> Option<(&'t str, &'t str)> {
    let i = t.to_ascii_lowercase().find(at)?;
    Some((&t[..i], &t[i + at.len()..]))
}

/// What "for each" and "the number of" can say of them: "even result", "flip you won".
pub(super) fn counted(t: &str) -> Option<Amount> {
    let t = strip_suffix_ci(t, " this way").unwrap_or(t);
    let t = strip_suffix_ci(t, "s").unwrap_or(t);
    if let Some(n) = strip_prefix_ci(t, "result of ") {
        let n = parse_small_number(n)?;
        return Some(between(n, n));
    }
    let outcome = match t.to_ascii_lowercase().as_str() {
        "even result" => RollOutcome::Even,
        "odd result" => RollOutcome::Odd,
        "different result" => RollOutcome::Different,
        "flip you win" | "flip you won" | "coin that came up head" | "coin that comes up head" => {
            RollOutcome::Won
        }
        "flip you lose"
        | "flip you lost"
        | "coin that came up tail"
        | "coin that comes up tail" => RollOutcome::Lost,
        _ => return None,
    };
    Some(of(outcome))
}

/// "You win the flip", "the result is 3 or less", "you rolled 6 exactly seven times".
pub(super) fn condition(
    t: &str,
    amount: &mut dyn FnMut(&str) -> Option<Amount>,
) -> Option<Condition> {
    let t = trim_sentence(t);
    let n = |n: i32| Amount::Const { n };
    let won = |least| how_many(of(RollOutcome::Won), CompareOp::Ge, n(least));
    let lost = |least| how_many(of(RollOutcome::Lost), CompareOp::Ge, n(least));
    let low = t.to_ascii_lowercase();
    match low.as_str() {
        "you win the flip"
        | "you won the flip"
        | "the coin comes up heads"
        | "it comes up heads"
        | "they win the flip" => return Some(won(1)),
        "you lose the flip"
        | "you lost the flip"
        | "the coin comes up tails"
        | "it comes up tails"
        | "they lose the flip"
        | "you lose a flip" => return Some(lost(1)),
        "both coins come up heads" => return Some(won(2)),
        "both coins come up tails" => return Some(lost(2)),
        "you rolled doubles" => {
            return Some(how_many(of(RollOutcome::Different), CompareOp::Eq, n(1)));
        }
        _ => {}
    }
    if let Some(rest) =
        strip_prefix_ci(&low, "you win ").or_else(|| strip_prefix_ci(&low, "you won "))
    {
        let rest = strip_suffix_ci(rest, " this way").unwrap_or(rest);
        let least = strip_suffix_ci(rest, " or more flips");
        let count = least.or_else(|| strip_suffix_ci(rest, " flips"))?;
        return Some(won(parse_small_number(count)?));
    }
    if let Some(rest) = strip_prefix_ci(&low, "you rolled ") {
        let (value, times) = rest.split_once(" exactly ")?;
        let value = parse_small_number(value)?;
        let times = parse_small_number(strip_suffix_ci(times, " times")?)?;
        return Some(how_many(between(value, value), CompareOp::Eq, n(times)));
    }
    let rest = strip_prefix_ci(t, "the result is ")?;
    let total = || of(RollOutcome::Total);
    let ends = [
        (" or less", CompareOp::Le),
        (" or higher", CompareOp::Ge),
        (" or greater", CompareOp::Ge),
    ];
    for (end, op) in ends {
        if let Some(value) = strip_suffix_ci(rest, end) {
            return Some(how_many(total(), op, n(parse_small_number(value)?)));
        }
    }
    let starts = [
        ("equal to or less than ", CompareOp::Le),
        ("less than or equal to ", CompareOp::Le),
        ("greater than or equal to ", CompareOp::Ge),
        ("greater than ", CompareOp::Gt),
        ("less than ", CompareOp::Lt),
        ("equal to ", CompareOp::Eq),
    ];
    for (start, op) in starts {
        if let Some(than) = strip_prefix_ci(rest, start) {
            return Some(how_many(total(), op, amount(than)?));
        }
    }
    let value = parse_small_number(rest)?;
    Some(how_many(total(), CompareOp::Eq, n(value)))
}

/// "10—19", "20", "15+", "9 or less".
pub(super) fn row(t: &str) -> Option<(i32, i32)> {
    let t = t.trim();
    if let Some(least) = t.strip_suffix('+') {
        return Some((least.trim().parse().ok()?, i32::MAX));
    }
    if let Some(most) = strip_suffix_ci(t, " or less") {
        return Some((i32::MIN, most.trim().parse().ok()?));
    }
    if let Some((min, max)) = t.split_once(['—', '–', '-']) {
        let (min, max) = (min.trim().parse().ok()?, max.trim().parse().ok()?);
        return (min <= max).then_some((min, max));
    }
    let one = t.parse().ok()?;
    Some((one, one))
}

/// Whether this line is a row of the table that the line before it rolls for (CR 706.3b).
pub(crate) fn belongs_to(line: &str, before: &str) -> bool {
    let row = line.split_once('|').and_then(|(range, _)| row(range));
    let before = before.to_ascii_lowercase();
    row.is_some() && before.contains("roll") && (before.contains(" d") || before.contains("-sided"))
}

/// "9—12 | Trapped! — You lose 3 life.": what stands before the dash is only a name.
pub(super) fn without_its_name(row: &str) -> &str {
    let row = row.trim();
    match row.split_once("! — ") {
        Some((name, rest)) if name.len() < 30 && !name.contains(['.', '"']) => rest,
        _ => row,
    }
}

/// "If you would roll one or more dice, instead roll that many dice plus one and ignore the lowest
/// roll", the same for a coin, and what dungeons have like it.
pub(super) fn luck(t: &str, condition: Option<Condition>) -> Option<StaticDef> {
    let t = trim_sentence(t);
    let dice = "if you would roll one or more dice, instead roll that many dice plus one and ignore the lowest roll";
    let coin = "if you would flip a coin, instead flip two coins and ignore one";
    let once = "each opponent can't venture into the dungeon more than once each turn";
    let mut relation = PlayerRelation::You;
    let rule = if eq_ci(t, dice) {
        RuleMod::OneMoreDie
    } else if eq_ci(t, once) {
        relation = PlayerRelation::EachOpponent;
        RuleMod::VentureOnce
    } else if eq_ci(t, coin) {
        RuleMod::TwoCoins
    } else {
        return None;
    };
    let who = PlayerFilter { relation };
    Some(make_static(
        StaticBody::RuleModifier { rule, who },
        condition,
    ))
}

/// The table goes with the last roll there was.
pub(super) fn last_roll(steps: &[EffectStep]) -> Option<usize> {
    let rolls = |s: &EffectStep| matches!(s.op, EffectOp::RollDie { .. });
    steps.iter().rposition(rolls)
}
