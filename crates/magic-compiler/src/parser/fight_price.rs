//! "Creatures can't attack you unless their controller pays {2} for each of those creatures", "enchanted
//! creature can't attack or block unless its controller pays {3}": what attacking and blocking cost
//! (CR 508.1g, 509.1d). The same words for a static ability and for what a spell does for a while.

use magic_ir::{Affected, Amount, CostDef, ManaCost, PriceToFight, Ref, WhoIsAttacked};

use super::ParseCtx;
use super::cost::parse_cost_list;
use super::prevent::{Names, Which};
use super::static_def::{split_once_ci, strip_prefix_ci, strip_suffix_ci};
use super::value::parse_small_number;

/// What's been read by the time the rest doesn't fit is for the caller to take back.
pub(super) fn read(t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<PriceToFight> {
    let t = t.trim().trim_end_matches('.');
    let (t, x) = match split_once_ci(t, ", where x is ") {
        Some((t, x)) => (t, Some(x)),
        None => (t, None),
    };
    let (who, t) = split_once_ci(t, " can't ")?;
    let (what, pays) = split_once_ci(t, " unless ")?;
    let (to_attack, to_block, whom) = what_for(what)?;
    let who = strip_prefix_ci(who, "each ").unwrap_or(who);
    let Which::These(who) = names.which(who, ctx)? else {
        return None;
    };
    let many = matches!(who, Affected::Filter { .. });
    let payers = ["their controller pays ", "its controller pays ", "you pay "];
    let pays = payers.iter().find_map(|p| strip_prefix_ci(pays, p))?;
    let (price, each) = match split_once_ci(pays, " for each ") {
        Some((price, each)) => (price, Some(each)),
        None => (pays, None),
    };
    let mut out = PriceToFight {
        to_attack,
        to_block,
        who,
        whom,
        mana: None,
        generic: None,
        life: 0,
        never: false,
    };
    let counted = each.filter(|each| !(many && is_one_of_them(each)));
    if let Some(life) = strip_suffix_ci(price, " life") {
        out.life = u16::try_from(parse_small_number(life)?).ok()?;
        return (counted.is_none() && x.is_none()).then_some(out);
    }
    let [CostDef::Mana { cost, .. }] = &parse_cost_list(price, 0, ctx).defs[..] else {
        return None;
    };
    let only_x = ManaCost::parse("{X}");
    let n = match (counted, x) {
        (None, None) if cost.x_count == 0 => {
            out.mana = Some(cost.clone());
            return Some(out);
        }
        // "This turn, creatures can't attack unless their controller pays {X}": the X of the spell.
        (None, None) if *cost == only_x => Amount::X,
        (None, Some(x)) if *cost == only_x => match on_that_one(x) {
            Some(n) => n,
            None => names.amount(x, ctx)?,
        },
        (Some(each), None) if *cost == ManaCost::parse("{1}") => {
            names.amount(&format!("the number of {}", plural(each)), ctx)?
        }
        _ => return None,
    };
    out.generic = Some(Box::new(n));
    Some(out)
}

/// "Those creatures can't attack you or planeswalkers you control": no price for it. Who they are is for
/// the caller to read, and all others that can't just attack or block have their own words.
pub(super) fn just_cant(t: &str) -> Option<(&str, PriceToFight)> {
    let (who, what) = split_once_ci(t.trim().trim_end_matches('.'), " can't ")?;
    let (to_attack, to_block, whom) = what_for(what)?;
    whom?;
    let price = PriceToFight {
        to_attack,
        to_block,
        who: Affected::Filter {
            filter: Box::default(),
        },
        whom,
        mana: None,
        generic: None,
        life: 0,
        never: true,
    };
    Some((who, price))
}

fn on_that_one(t: &str) -> Option<Amount> {
    t.eq_ignore_ascii_case("the number of counters on that creature")
        .then_some(Amount::CountersOn {
            of: Ref::Affected,
            counter: magic_ir::CounterTarget::Any,
        })
}

fn what_for(t: &str) -> Option<(bool, bool, Option<WhoIsAttacked>)> {
    let whom = [
        ("", None),
        (" you", Some(WhoIsAttacked::You)),
        (
            " you or planeswalkers you control",
            Some(WhoIsAttacked::YouOrYourPlaneswalkers),
        ),
        (
            " you or permanents you control",
            Some(WhoIsAttacked::YouOrYourPermanents),
        ),
        (
            " you or a permanent you control",
            Some(WhoIsAttacked::YouOrYourPermanents),
        ),
        (
            " planeswalkers you control",
            Some(WhoIsAttacked::YourPlaneswalkers),
        ),
    ];
    if t.eq_ignore_ascii_case("block") {
        return Some((false, true, None));
    }
    if t.eq_ignore_ascii_case("attack or block") {
        return Some((true, true, None));
    }
    let t = strip_prefix_ci(t, "attack")?;
    let found = whom.iter().find(|(words, _)| t.eq_ignore_ascii_case(words));
    found.map(|(_, whom)| (true, false, *whom))
}

/// "For each of those creatures", however it's said.
fn is_one_of_them(t: &str) -> bool {
    let all = [
        "of those creatures",
        "attacking creature they control",
        "blocking creature they control",
        "creature they control that's attacking",
        "creature they control that's blocking",
        "creature they control that's attacking you",
        "creature they control that's attacking a planeswalker you control",
        "creature they control that's attacking you or a planeswalker you control",
    ];
    all.iter().any(|w| t.eq_ignore_ascii_case(w))
}

/// "Card in your hand", "+1/+1 counter on it".
fn plural(t: &str) -> String {
    match t.split_once(' ') {
        Some((first, rest)) if first.contains('/') => match rest.split_once(' ') {
            Some((noun, rest)) => format!("{first} {noun}s {rest}"),
            None => format!("{first} {rest}s"),
        },
        Some((noun, rest)) => format!("{noun}s {rest}"),
        None => format!("{t}s"),
    }
}
