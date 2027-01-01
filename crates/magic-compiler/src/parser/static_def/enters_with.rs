//! "… enters with two +1/+1 counters and a trample counter on it if it's a creature": which counters,
//! how many, and when. The same words for what has the ability, for others that enter, and for what an
//! effect is about.

use super::*;
use crate::parser::effect::{parse_amount_str, parse_condition_str};
use crate::parser::filter::ParserScope;
use magic_ir::{EntersWith, EtbChoiceSpec, Ref};

/// "It" is what enters.
pub(in crate::parser) struct Entering(pub Ref);

impl ParserScope for Entering {
    fn meant(&self, word: Word, _need: Need) -> Option<Ref> {
        (word != Word::Exiled).then(|| self.0.clone())
    }
}

/// How amounts and conditions are read where the sentence stands.
pub(in crate::parser) trait Reads {
    fn amount(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Amount>;
    fn condition(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition>;
}

/// In a static ability: of itself, or of others.
pub(super) enum OfWhat {
    Itself,
    Others,
}

impl Reads for OfWhat {
    fn amount(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Amount> {
        let spent = [
            "the amount of mana spent to cast ",
            "the number of mana spent to cast ",
        ];
        if let Some(it) = spent.iter().find_map(|s| strip_prefix_ci(t, s))
            && ["it", "them", "~"].iter().any(|i| eq_ci(it, i))
        {
            let of = Some(self.scope().0);
            return Some(Amount::ManaSpentToCast { of, from: None });
        }
        let cp = ctx.interner.checkpoint();
        if matches!(self, Self::Itself) {
            if let Some(amount) = parse_count_amount(t, ctx) {
                return Some(amount);
            }
            ctx.interner.rollback(cp);
        }
        let already = t.replace("you already control", "you control");
        parse_amount_str(&already, ctx, &mut self.scope())
    }

    fn condition(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
        if let (Self::Itself, Some(cast)) = (&self, was_cast(t)) {
            return Some(cast);
        }
        let cp = ctx.interner.checkpoint();
        if matches!(self, Self::Itself) {
            if let Some(condition) = parse_static_condition(t, ctx) {
                return Some(condition);
            }
            ctx.interner.rollback(cp);
        }
        parse_condition_str(t, ctx, &mut self.scope())
    }
}

/// "You cast it", "you didn't cast it from your hand".
fn was_cast(t: &str) -> Option<Condition> {
    let (not, rest) = match strip_prefix_ci(t, "you didn't cast ") {
        Some(rest) => (true, rest),
        None => (false, strip_prefix_ci(t, "you cast ")?),
    };
    let rest = strip_prefix_ci(rest, "it").or_else(|| strip_prefix_ci(rest, "~"))?;
    let from_hand = match rest {
        "" => false,
        " from your hand" => true,
        _ => return None,
    };
    let cast = Condition::WasCast { from_hand };
    Some(if not { negate_condition(&cast) } else { cast })
}

impl OfWhat {
    fn scope(&self) -> Entering {
        Entering(match self {
            Self::Itself => Ref::SelfObj,
            Self::Others => Ref::Affected,
        })
    }
}

/// "If you cast a spell this way, that creature enters with a finality counter on it."
pub(super) fn if_cast_this_way(t: &str, ctx: &mut ParseCtx<'_>) -> Option<Vec<EntersWith>> {
    let t = trim_clause_punct(t);
    let rest =
        strip_prefix_ci(t, "if you cast a ").or_else(|| strip_prefix_ci(t, "if you cast an "))?;
    let (spell, rest) = split_once_ci(rest, " this way, that ")?;
    let (that, with) = split_once_ci(rest, " enters with ")?;
    let spell = spell.trim();
    let kind = strip_suffix_ci(spell, " spell").unwrap_or("").trim();
    let kinds = ["creature", "artifact", "artifact creature", "permanent"];
    if !spell.ends_with("spell") || !kinds.iter().any(|k| eq_ci(that, k)) {
        return None;
    }
    let mut how = OfWhat::Others;
    let Read {
        mut with,
        choice: None,
    } = read(with, &mut how, ctx)?
    else {
        return None;
    };
    if !kind.is_empty() {
        let a = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
            "an"
        } else {
            "a"
        };
        let when = how.condition(&format!("it's {a} {kind}"), ctx)?;
        for w in &mut with {
            w.when.get_or_insert_with(|| Box::new(when.clone()));
        }
    }
    Some(with)
}

/// Everything after "enters with".
#[derive(Default)]
pub(in crate::parser) struct Read {
    pub with: Vec<EntersWith>,
    pub choice: Option<EtbChoiceSpec>,
}

pub(in crate::parser) fn read(
    raw: &str,
    how: &mut dyn Reads,
    ctx: &mut ParseCtx<'_>,
) -> Option<Read> {
    let t = trim_clause_punct(raw);
    if let Some(options) = strip_prefix_ci(t, "your choice of ") {
        let options = one_of(options, ctx)?;
        return Some(Read {
            choice: Some(EtbChoiceSpec::Counter { options }),
            ..Default::default()
        });
    }
    let (t, x) = match rsplit_once_ci(t, ", where x is ") {
        Some((t, x)) => (t, Some(how.amount(x, ctx)?)),
        None => (t, None),
    };
    let mut with: Vec<_> = list(t, how, ctx)?.into_iter().map(|one| one.0).collect();
    if let Some(x) = x {
        let mut said = false;
        for one in &mut with {
            said |= put_x(&mut one.amount, &x);
        }
        if !said {
            return None;
        }
    }
    Some(Read { with, choice: None })
}

fn rsplit_once_ci<'a>(t: &'a str, at: &str) -> Option<(&'a str, &'a str)> {
    let lower = t.to_ascii_lowercase();
    let i = lower.rfind(at)?;
    Some((&t[..i], &t[i + at.len()..]))
}

/// "A deathtouch counter or a lifelink counter on it", "a +1/+1, first strike, or vigilance counter".
fn one_of(t: &str, ctx: &mut ParseCtx<'_>) -> Option<SmallVec<[CounterId; 3]>> {
    let t = strip_suffix_ci(t, " on it")?;
    let t = t.replace(", or ", ", ").replace(" or ", ", ");
    let all: Option<SmallVec<[CounterId; 3]>> = t
        .split(", ")
        .map(|one| lookup_static_counter(one, ctx))
        .collect();
    all.filter(|all| all.len() > 1)
}

/// Whether X was in it.
fn put_x(amount: &mut Amount, x: &Amount) -> bool {
    match amount {
        Amount::X => {
            *amount = x.clone();
            true
        }
        Amount::Mul { of, .. } => put_x(of, x),
        _ => false,
    }
}

/// Each with whether "on it" was said of it.
fn list(t: &str, how: &mut dyn Reads, ctx: &mut ParseCtx<'_>) -> Option<Vec<(EntersWith, bool)>> {
    let cp = ctx.interner.checkpoint();
    if let Some(one) = one(t, how, ctx) {
        return Some(vec![one]);
    }
    ctx.interner.rollback(cp);
    for sep in [" plus ", ", and ", " and ", ", "] {
        for (at, _) in t.match_indices(sep) {
            let (left, right) = (&t[..at], &t[at + sep.len()..]);
            let Some(mut first) = one(left, how, ctx) else {
                ctx.interner.rollback(cp);
                continue;
            };
            let Some(mut rest) = list(right, how, ctx) else {
                ctx.interner.rollback(cp);
                continue;
            };
            // "Two +1/+1 counters and a lifelink counter on it if …": both of them.
            if !first.1 && first.0.when.is_none() {
                first.0.when.clone_from(&rest[0].0.when);
                first.1 = rest[0].1;
            }
            rest.insert(0, first);
            return Some(rest);
        }
    }
    None
}

/// "An additional +1/+1 counter on it for each Angel you already control".
fn one(t: &str, how: &mut dyn Reads, ctx: &mut ParseCtx<'_>) -> Option<(EntersWith, bool)> {
    let t = trim_clause_punct(t);
    let word = t
        .find(" counters")
        .map(|i| (i, " counters".len()))
        .or_else(|| t.find(" counter").map(|i| (i, " counter".len())))?;
    let (what, mut rest) = (&t[..word.0], t[word.0 + word.1..].trim());
    let mut on_it = false;
    for on in ["on it", "on them", "on ~"] {
        if let Some(after) = strip_prefix_ci(rest, on)
            && (after.is_empty() || after.starts_with([' ', ',']))
        {
            (rest, on_it) = (after.trim_start_matches(',').trim(), true);
            break;
        }
    }
    let what = what.replace(" additional ", " ");
    let what = strip_prefix_ci(&what, "additional ").unwrap_or(&what);
    let (number, kind) = match strip_prefix_ci(what, "a number of ") {
        Some(kind) => (None, kind),
        None => {
            let (n, kind) = what.split_once(' ')?;
            let twice = eq_ci(n, "twice").then(|| strip_prefix_ci(kind, "x "));
            match twice {
                Some(kind) => (Some(scale_amount(Amount::X, 2)), kind?),
                None if eq_ci(n, "x") => (Some(Amount::X), kind),
                // "An additional X +1/+1 counters".
                None if eq_ci(n, "an") && starts_with_ci(kind, "x ") => {
                    (Some(Amount::X), &kind["x ".len()..])
                }
                None => (Some(fixed_amt(parse_num_word_or_int(n)?)), kind),
            }
        }
    };
    let counter = lookup_static_counter(kind, ctx)?;
    let (rest, when) = when(rest, how, ctx)?;
    let amount = if let Some(amount) = strip_prefix_ci(rest, "equal to ") {
        if number.is_some() {
            return None;
        }
        how.amount(amount, ctx)?
    } else if let Some(each) = strip_prefix_ci(rest, "for each ") {
        let each = how.amount(&format!("the number of {each}"), ctx)?;
        match number? {
            Amount::Const { n } => scale_amount(each, n),
            _ => return None,
        }
    } else if rest.is_empty() {
        number?
    } else {
        return None;
    };
    let one = EntersWith {
        counter,
        amount: Box::new(amount),
        when: when.map(Box::new),
    };
    Some((one, on_it))
}

/// What's said before "if …" or "unless …", and when that is.
fn when<'a>(
    t: &'a str,
    how: &mut dyn Reads,
    ctx: &mut ParseCtx<'_>,
) -> Option<(&'a str, Option<Condition>)> {
    for (word, not) in [("if ", false), ("unless ", true)] {
        let split = strip_prefix_ci(t, word).map(|when| ("", when));
        let split = split.or_else(|| rsplit_once_ci(t, &format!(" {word}")));
        if let Some((before, when)) = split {
            let when = how.condition(when, ctx)?;
            let when = if not { negate_condition(&when) } else { when };
            return Some((before.trim(), Some(when)));
        }
    }
    Some((t, None))
}
