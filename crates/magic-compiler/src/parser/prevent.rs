//! "Prevent all combat damage that would be dealt to you by red sources", "if a source would deal damage
//! to ~, prevent 1 of that damage", "the next time a source of your choice would deal damage to you this
//! turn, prevent that damage": which damage, how much of it, and for how long (CR 615). The same words
//! for a static ability and for what a spell does.

use magic_ir::{
    Affected, Amount, ColorMask, DamageBy, DamageFilter, Duration, MuchPrevented, ObjectFilter,
    PlayerRelation, RelativeControl, Selector, ZoneMask,
};

use super::ParseCtx;
use super::filter::FilterOpts;
use super::static_def::{
    parse_object_with_qualifiers, split_once_ci, strip_prefix_ci, strip_suffix_ci,
};
use super::value::parse_small_number;

/// "Creatures you control", or "target creature".
pub(super) enum Which {
    These(Affected),
    One(Selector),
}

/// How things and amounts are read where the sentence stands.
pub(super) trait Names {
    fn which(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Which>;
    fn amount(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Amount>;
}

#[derive(Default)]
pub(super) struct Said {
    pub damage: DamageFilter,
    pub much: MuchPrevented,
    /// "The next 3 damage".
    pub next: Option<Amount>,
    /// "The next time".
    pub once: bool,
    pub to_one: Option<Selector>,
    pub by_one: Option<Selector>,
    pub chosen: bool,
    pub chosen_color: bool,
    pub duration: Option<Duration>,
    /// "While you're the monarch".
    pub while_: Option<String>,
    /// "Prevent that damage and put that many +1/+1 counters on it".
    pub and: Option<String>,
}

/// The sentence without how long it lasts.
pub(super) fn how_long(t: &str) -> (String, Option<Duration>) {
    let first = [
        ("until end of turn, ", Duration::EndOfTurn),
        ("this turn, ", Duration::EndOfTurn),
        ("until your next turn, ", Duration::UntilYourNextTurn),
    ];
    for (words, long) in first {
        if let Some(rest) = strip_prefix_ci(t, words) {
            return (rest.to_string(), Some(long));
        }
    }
    let inside = [
        (" until your next turn", Duration::UntilYourNextTurn),
        (" until end of turn", Duration::EndOfTurn),
        (" this turn", Duration::EndOfTurn),
        (" this combat", Duration::UntilEndOfCombat),
    ];
    for (words, long) in inside {
        let ends = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric());
        if let Some((a, b)) = split_once_ci(t, words)
            && ends(b)
        {
            return (format!("{a}{b}"), Some(long));
        }
    }
    (t.to_string(), None)
}

/// "Combat damage", and what comes after.
fn kind(t: &str) -> Option<(Option<bool>, &str)> {
    let kinds = [
        ("combat damage", Some(true)),
        ("noncombat damage", Some(false)),
        ("damage", None),
    ];
    let here = |(words, combat): &(&str, Option<bool>)| Some((*combat, strip_prefix_ci(t, words)?));
    kinds.iter().find_map(here)
}

fn no_article(t: &str) -> &str {
    let t = t.trim();
    let articles = ["one or more ", "a ", "an ", "any "];
    let first = articles.iter().find_map(|a| strip_prefix_ci(t, a));
    first.unwrap_or(t)
}

/// "Red sources", "an artifact source you control": anything like that, a spell too.
fn like_a_source(t: &str, ctx: &mut ParseCtx<'_>) -> Option<ObjectFilter> {
    let t = no_article(t);
    let (before, after) = split_once_ci(t, "source")?;
    let after = after.strip_prefix('s').unwrap_or(after);
    let (after, yours) = match strip_suffix_ci(after, "you don't control") {
        Some(rest) => (rest, Some(RelativeControl::Opponent)),
        None => (after, None),
    };
    let mut of = if before.trim().is_empty() && after.trim().is_empty() {
        ObjectFilter::default()
    } else {
        let options = FilterOpts {
            default_zone: ZoneMask::empty(),
            allow_plural_and_disjunction: true,
            ..Default::default()
        };
        let as_cards = format!("{before}card{after}");
        parse_object_with_qualifiers(as_cards.trim(), ctx, options)?
    };
    of.zones = ZoneMask::empty();
    of.controller = of.controller.or(yours);
    Some(of)
}

impl Said {
    fn by(&mut self, t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<()> {
        let t = t.trim();
        if t.eq_ignore_ascii_case("sources of the color of your choice") {
            self.chosen_color = true;
            self.damage.by = Some(these(ObjectFilter::default()));
            return Some(());
        }
        let blocking = ["creatures blocking it", "creatures blocking ~"];
        let blocked = ["creatures it's blocking", "creatures ~ is blocking"];
        let said = |all: [&str; 2]| all.iter().any(|w| t.eq_ignore_ascii_case(w));
        if said(blocking) || said(blocked) {
            self.damage.by = Some(match said(blocking) {
                true => DamageBy::BlockingThis,
                false => DamageBy::BlockedByThis,
            });
            return Some(());
        }
        let mut words = t.to_string();
        if let Some((a, b)) = split_once_ci(t, " of your choice") {
            self.chosen = true;
            words = format!("{a}{b}");
        }
        let one = no_article(&words);
        if strip_prefix_ci(one, "spell").is_some() {
            let options = FilterOpts {
                default_zone: ZoneMask::STACK,
                allow_plural_and_disjunction: true,
                ..Default::default()
            };
            self.damage.by = Some(these(parse_object_with_qualifiers(one, ctx, options)?));
            return Some(());
        }
        let is_source = split_once_ci(&words, "source").is_some();
        if is_source {
            // "Black sources and red sources".
            let both = split_once_ci(&words, " and ");
            let both = both.filter(|(a, _)| split_once_ci(a, "source").is_some());
            let of = match both {
                None => like_a_source(&words, ctx)?,
                Some((a, b)) => {
                    let (a, b) = (like_a_source(a, ctx)?, like_a_source(b, ctx)?);
                    let of = ObjectFilter {
                        colors_any: a.colors_any | b.colors_any,
                        ..a.clone()
                    };
                    let but_color = |f: &ObjectFilter| ObjectFilter {
                        colors_any: ColorMask::empty(),
                        ..f.clone()
                    };
                    if but_color(&a) != but_color(&b) {
                        return None;
                    }
                    of
                }
            };
            if of != ObjectFilter::default() {
                self.damage.by = Some(these(of));
            }
            return Some(());
        }
        let one = if self.chosen {
            no_article(&words)
        } else {
            &words
        };
        match names.which(one, ctx)? {
            Which::One(_) if self.chosen => return None,
            Which::One(one) => self.by_one = Some(one),
            Which::These(affected) => {
                let any = |f: &ObjectFilter| *f == ObjectFilter::default();
                let any = matches!(&affected, Affected::Filter { filter } if any(filter));
                if any {
                    return None;
                }
                self.damage.by = Some(DamageBy::These { affected });
            }
        }
        Some(())
    }

    fn to(&mut self, t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<()> {
        let t = t.trim();
        if ["a permanent or player", "a player or permanent"]
            .iter()
            .any(|w| t.eq_ignore_ascii_case(w))
        {
            return Some(());
        }
        let players = [
            ("you", PlayerRelation::You),
            ("one or more players", PlayerRelation::EachPlayer),
            ("each player", PlayerRelation::EachPlayer),
            ("players", PlayerRelation::EachPlayer),
            ("a player", PlayerRelation::EachPlayer),
            ("an opponent", PlayerRelation::Opponent),
            ("your opponents", PlayerRelation::Opponent),
            ("opponents", PlayerRelation::Opponent),
        ];
        for (who, relation) in players {
            let Some(rest) = strip_prefix_ci(t, who) else {
                continue;
            };
            if rest.is_empty() {
                self.damage.to_player = Some(relation);
                return Some(());
            }
            let too = [" and/or ", " and ", " or "];
            let Some(too) = too.iter().find_map(|w| strip_prefix_ci(rest, w)) else {
                continue;
            };
            let too = no_article(too);
            let Which::These(too) = names.which(too, ctx)? else {
                return None;
            };
            self.damage.to_player = Some(relation);
            self.damage.to = Some(too);
            return Some(());
        }
        match names.which(t, ctx)? {
            Which::These(affected) => self.damage.to = Some(affected),
            Which::One(one) => self.to_one = Some(one),
        }
        Some(())
    }

    /// "That would be dealt": " to you by creatures", or nothing.
    fn passive(&mut self, t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<()> {
        let t = t.trim();
        if t.is_empty() {
            return Some(());
        }
        if let Some(one) = strip_prefix_ci(t, "to and dealt by ") {
            self.damage.both_ways = true;
            return self.to(one, names, ctx);
        }
        if let Some(by) = strip_prefix_ci(t, "by ") {
            return match split_once_ci(by, " to ") {
                Some((by, to)) => {
                    self.by(by, names, ctx)?;
                    self.to(to, names, ctx)
                }
                None => self.by(by, names, ctx),
            };
        }
        let to = strip_prefix_ci(t, "to ")?;
        match split_once_ci(to, " by ") {
            Some((to, by)) => {
                self.to(to, names, ctx)?;
                self.by(by, names, ctx)
            }
            None => self.to(to, names, ctx),
        }
    }

    /// " to you", or nothing.
    fn whom(&mut self, t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<()> {
        match strip_prefix_ci(t.trim(), "to ") {
            Some(to) => self.to(to, names, ctx),
            None => t.trim().is_empty().then_some(()),
        }
    }

    /// "If a source would deal damage to you".
    fn when(&mut self, t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<()> {
        if let Some((combat, rest)) = kind(t)
            && let Some(rest) = strip_prefix_ci(rest, " would be dealt")
        {
            self.damage.combat = combat;
            return self.passive(rest, names, ctx);
        }
        if let Some((to, what)) = split_once_ci(t, " would be dealt ") {
            let (combat, rest) = kind(what)?;
            self.damage.combat = combat;
            self.to(to, names, ctx)?;
            return rest.is_empty().then_some(());
        }
        let (by, what) = split_once_ci(t, " would deal ")?;
        let at_most = split_once_ci(what, " or less ");
        let what = match at_most {
            Some((n, rest)) => {
                self.damage.at_most = Some(u16::try_from(parse_small_number(n)?).ok()?);
                rest
            }
            None => what,
        };
        let (combat, to) = kind(what)?;
        self.damage.combat = combat;
        self.by(by, names, ctx)?;
        self.whom(to, names, ctx)
    }

    /// "That damage", "all but 1 of that damage", and what else is done then.
    fn how_much(&mut self, t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<()> {
        let (t, x) = match split_once_ci(t, ", where x is ") {
            Some((t, x)) => (t, Some(x)),
            None => (t, None),
        };
        let (much, rest) = split_once_ci(t, "that damage")?;
        let much = much.trim();
        let mut rest = rest.trim();
        if much.eq_ignore_ascii_case("half") {
            let up = strip_prefix_ci(rest, ", rounded up");
            let down = strip_prefix_ci(rest, ", rounded down");
            self.much = MuchPrevented::Half {
                rounded_up: up.is_some(),
            };
            rest = up.or(down)?.trim();
        } else if let Some(of) = strip_suffix_ci(much, " of") {
            self.much = if let Some(but) = strip_prefix_ci(of, "all but ") {
                let n = u16::try_from(parse_small_number(but)?).ok()?;
                MuchPrevented::AllBut { n }
            } else {
                let n = match (of.eq_ignore_ascii_case("x"), x) {
                    (true, Some(x)) => names.amount(x, ctx)?,
                    (false, None) => Amount::Const {
                        n: parse_small_number(of)?,
                    },
                    _ => return None,
                };
                MuchPrevented::UpTo {
                    amount: Box::new(n),
                }
            };
        } else if !much.is_empty() {
            return None;
        }
        if !rest.is_empty() {
            let then = [", then ", ", ", "and "];
            let then = then.iter().find_map(|w| strip_prefix_ci(rest, w))?;
            self.and = Some(then.to_string());
        }
        Some(())
    }
}

fn these(filter: ObjectFilter) -> DamageBy {
    DamageBy::These {
        affected: Affected::Filter {
            filter: Box::new(filter),
        },
    }
}

/// The sentence, without its period. `t` is what `how_long` left of it.
fn sentence(t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<Said> {
    let mut said = Said::default();
    if let Some(t) = strip_prefix_ci(t, "prevent ") {
        let rest = if let Some(rest) = strip_prefix_ci(t, "all ") {
            match split_once_ci(rest, " of the ") {
                Some((but, rest)) if strip_prefix_ci(but, "but ").is_some() => {
                    let n = parse_small_number(strip_prefix_ci(but, "but ")?)?;
                    said.much = MuchPrevented::AllBut {
                        n: u16::try_from(n).ok()?,
                    };
                    rest
                }
                _ => rest,
            }
        } else if let Some(rest) = strip_prefix_ci(t, "the next ") {
            let (n, rest) = rest.split_once(' ')?;
            said.next = Some(names.amount(n, ctx)?);
            rest
        } else {
            let (n, rest) = split_once_ci(t, " of the ")?;
            said.much = MuchPrevented::UpTo {
                amount: Box::new(Amount::Const {
                    n: parse_small_number(n)?,
                }),
            };
            rest
        };
        let (combat, rest) = kind(rest)?;
        said.damage.combat = combat;
        if let Some(rest) = strip_prefix_ci(rest, " that would be dealt") {
            said.passive(rest, names, ctx)?;
            return Some(said);
        }
        let rest = strip_prefix_ci(rest, " that").unwrap_or(rest);
        let (by, to) = split_once_ci(rest, " would deal")?;
        said.by(by, names, ctx)?;
        said.whom(to, names, ctx)?;
        return Some(said);
    }
    let rest = strip_prefix_ci(t, "the next time ");
    said.once = rest.is_some();
    let rest = rest.or_else(|| strip_prefix_ci(t, "if "))?;
    let (when, much) = split_once_ci(rest, ", prevent ")?;
    let (when, while_) = match split_once_ci(when, " while ") {
        Some((when, while_)) => (when, Some(while_)),
        None => (when, None),
    };
    said.while_ = while_.map(str::to_string);
    said.when(when, names, ctx)?;
    said.how_much(much, names, ctx)?;
    Some(said)
}

/// Something in there may have been read before the rest turned out not to fit: that's for the caller
/// to take back.
pub(super) fn read(t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<Said> {
    let (t, duration) = how_long(t.trim().trim_end_matches('.'));
    let said = sentence(&t, names, ctx)?;
    Some(Said { duration, ..said })
}

/// "A creature".
fn a_permanent(t: &str, ctx: &mut ParseCtx<'_>) -> Option<ObjectFilter> {
    let options = FilterOpts {
        default_zone: ZoneMask::BATTLEFIELD,
        ..Default::default()
    };
    parse_object_with_qualifiers(no_article(t), ctx, options)
}

/// A later sentence about it.
pub(super) struct Later<'a> {
    /// "When damage is prevented this way": an ability of its own.
    pub triggers: bool,
    /// Only for damage by this: "a black or red source".
    pub by: Option<ObjectFilter>,
    pub does: &'a str,
}

/// "If damage from a red source is prevented this way, ...", "for each 1 damage prevented this way, ...".
pub(super) fn later<'a>(t: &'a str, ctx: &mut ParseCtx<'_>) -> Option<Later<'a>> {
    let t = t.trim().trim_end_matches('.');
    let words = [("if ", false), ("when ", true), ("whenever ", true)];
    for (word, triggers) in words {
        let Some(rest) = strip_prefix_ci(t, word) else {
            continue;
        };
        let Some((what, does)) = split_once_ci(rest, ", ") else {
            continue;
        };
        let what = strip_suffix_ci(what, " this turn").unwrap_or(what);
        let Some(what) = strip_suffix_ci(what, " is prevented this way") else {
            continue;
        };
        let by = match strip_prefix_ci(what, "damage from ") {
            Some(from) => Some(like_a_source(from, ctx).or_else(|| a_permanent(from, ctx))?),
            None => what.eq_ignore_ascii_case("damage").then_some(None)?,
        };
        return Some(Later { triggers, by, does });
    }
    split_once_ci(t, "damage prevented this way")?;
    // That's how much it was by then, and not each time.
    if split_once_ci(t, "at the beginning of").is_some() {
        return None;
    }
    Some(Later {
        triggers: false,
        by: None,
        does: t,
    })
}
