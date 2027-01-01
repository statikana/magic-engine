//! "Prevent all combat damage that would be dealt to you by red sources", "if a source would deal damage
//! to ~, prevent 1 of that damage", "the next time a source of your choice would deal damage to you this
//! turn, prevent that damage": which damage, how much of it, and for how long (CR 615). The same words
//! for a static ability and for what a spell does.

use magic_ir::{
    Affected, Amount, ColorMask, DamageBy, DamageFilter, DamageInstead, Duration, MuchPrevented,
    ObjectFilter, PlayerRef, PlayerRelation, RelativeControl, Selector, ZoneMask,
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
    /// It isn't prevented, but something else becomes of it.
    pub instead: Option<DamageInstead>,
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
        // "A creature that entered this turn" says which one, and not for how long.
        if let Some((a, b)) = split_once_ci(t, words)
            && ends(b)
            && strip_suffix_ci(a, " entered").is_none()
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
            ("one of your opponents", PlayerRelation::Opponent),
            ("the chosen player", PlayerRelation::Chosen),
            ("enchanted player", PlayerRelation::Chosen),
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
            let theirs = [" they control", " that player controls"];
            let theirs = theirs.iter().find_map(|w| strip_suffix_ci(too, w));
            let theirs = theirs.filter(|_| relation == PlayerRelation::Chosen);
            let theirs = theirs.map(|what| format!("{what} the chosen player controls"));
            let Which::These(too) = names.which(theirs.as_deref().unwrap_or(too), ctx)? else {
                return None;
            };
            self.damage.to_player = Some(relation);
            self.damage.to = Some(too);
            return Some(());
        }
        // "~ and/or you".
        let and_you = [" and/or you", " and you"];
        if let Some(too) = and_you.iter().find_map(|w| strip_suffix_ci(t, w)) {
            let Which::These(too) = names.which(too, ctx)? else {
                return None;
            };
            self.damage.to_player = Some(PlayerRelation::You);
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
        // "Damage to one or more players" says nothing of how much.
        let much = |(n, rest)| (!str::contains(n, ' ')).then_some((n, rest));
        let at_most = split_once_ci(what, " or less ").and_then(much);
        let at_least = split_once_ci(what, " or more ").and_then(much);
        let number = |n: &str| u16::try_from(parse_small_number(n)?).ok();
        let what = if let Some((n, rest)) = at_most {
            self.damage.at_most = Some(number(n)?);
            rest
        } else if let Some((n, rest)) = at_least {
            self.damage.at_least = Some(number(n)?).filter(|n| *n > 1);
            rest
        } else if let Some((n, rest)) =
            strip_prefix_ci(what, "exactly ").and_then(|w| w.split_once(' '))
        {
            self.damage.at_least = Some(number(n)?);
            self.damage.at_most = Some(number(n)?);
            rest
        } else {
            what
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
    let double = strip_prefix_ci(t, "double all ").is_some();
    if double
        || strip_suffix_ci(t, " instead").is_some()
        || split_once_ci(t, ", instead ").is_some()
    {
        return instead(t, names, ctx);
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

/// "All damage that would be dealt to you is dealt to ~ instead", "if a source would deal damage to you,
/// it deals double that damage to you instead", "the next time damage would be dealt to ~, put that many
/// counters on it instead".
fn instead(t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<Said> {
    let mut said = Said::default();
    if let Some(t) = strip_prefix_ci(t, "double all ") {
        let (combat, rest) = kind(t)?;
        said.damage.combat = combat;
        let rest = strip_prefix_ci(rest, " that").unwrap_or(rest);
        let (by, to) = split_once_ci(rest, " would deal")?;
        said.by(by, names, ctx)?;
        said.whom(to, names, ctx)?;
        said.instead = Some(DamageInstead::Times { n: 2 });
        return Some(said);
    }
    let all = strip_prefix_ci(t, "all ");
    let next = strip_prefix_ci(t, "the next ").filter(|t| strip_prefix_ci(t, "time ").is_none());
    if let Some(rest) = all.or(next) {
        let rest = strip_suffix_ci(rest, " instead")?;
        let (what, to) = split_once_ci(rest, " is dealt to ")?;
        let what = match next {
            Some(_) => {
                let (n, what) = what.split_once(' ')?;
                said.next = Some(names.amount(n, ctx)?);
                what
            }
            None => what,
        };
        let (combat, rest) = kind(what)?;
        said.damage.combat = combat;
        let hurts = strip_prefix_ci(rest, " that would be dealt");
        match hurts {
            Some(rest) => said.passive(rest, names, ctx)?,
            None => {
                let rest = strip_prefix_ci(rest, " that ")?;
                let (by, to) = split_once_ci(rest, " would deal")?;
                said.by(by, names, ctx)?;
                said.whom(to, names, ctx)?;
            }
        }
        said.goes_to(to, false, names, ctx)?;
        return Some(said);
    }
    let rest = strip_prefix_ci(t, "the next time ");
    said.once = rest.is_some();
    let rest = rest.or_else(|| strip_prefix_ci(t, "if "));
    let rest = rest.or_else(|| strip_prefix_ci(t, "each time "))?;
    let would = split_once_ci(rest, " would ")?.0.len();
    let comma = rest[would..].find(", ")? + would;
    let (when, what) = (&rest[..comma], &rest[comma + 2..]);
    let what = match strip_prefix_ci(what, "instead ") {
        Some(what) => what,
        None => strip_suffix_ci(what, " instead")?,
    };
    let (when, while_) = match split_once_ci(when, " while ") {
        Some((when, while_)) => (when, Some(while_)),
        None => (when, None),
    };
    said.while_ = while_.map(str::to_string);
    said.when(when, names, ctx)?;
    if let Some(to) = strip_prefix_ci(what, "that damage is dealt to ") {
        said.goes_to(to, true, names, ctx)?;
        return Some(said);
    }
    let deals = ["it", "that source", "that spell", "that creature", "~"];
    let deals = deals.iter().find_map(|who| {
        let rest = strip_prefix_ci(what, who)?;
        strip_prefix_ci(rest, " deals ")
    });
    let Some(deals) = deals else {
        // "Put that many counters on it", "you may have …".
        said.instead = Some(DamageInstead::Nothing);
        said.and = Some(what.to_string());
        return Some(said);
    };
    if let Some(to) = strip_prefix_ci(deals, "that damage to ") {
        said.goes_to(to, true, names, ctx)?;
        return Some(said);
    }
    let times = [
        ("double that damage", 2),
        ("twice that damage", 2),
        ("twice that much damage", 2),
        ("triple that damage", 3),
        ("three times that damage", 3),
    ];
    let times = times.iter().find_map(|(words, n)| {
        let rest = strip_prefix_ci(deals, words)?;
        Some((DamageInstead::Times { n: *n }, rest))
    });
    let (how, rest) = if let Some(times) = times {
        times
    } else if let Some(rest) = strip_prefix_ci(deals, "half that damage") {
        let half = |rounded_up| DamageInstead::Half { rounded_up };
        match strip_prefix_ci(rest, ", rounded up") {
            Some(rest) => (half(true), rest.trim_start_matches(',')),
            None => {
                let rest = strip_prefix_ci(rest, ", rounded down")?;
                (half(false), rest.trim_start_matches(','))
            }
        }
    } else if let Some(more) = strip_prefix_ci(deals, "that much damage ") {
        let (sign, more) = match strip_prefix_ci(more, "minus ") {
            Some(less) => (-1, less),
            None => (1, strip_prefix_ci(more, "plus ")?),
        };
        let (more, x) = match split_once_ci(more, ", where x is ") {
            Some((more, x)) => (more, Some(x)),
            None => (more, None),
        };
        let more = strip_prefix_ci(more, "an amount of damage equal to ")
            .map_or((more, x), |equal_to| ("X", Some(equal_to)));
        let (more, x) = more;
        let (n, rest) = match more.split_once(' ') {
            Some((n, _)) => (n, &more[n.len()..]),
            None => (more, ""),
        };
        let amount = match (n.eq_ignore_ascii_case("x"), x, sign) {
            (true, Some(x), 1) => names.amount(x, ctx)?,
            (true, None, 1) => names.amount("X", ctx)?,
            (false, None, _) => Amount::Const {
                n: parse_small_number(n)? * sign,
            },
            _ => return None,
        };
        let amount = Box::new(amount);
        (DamageInstead::Plus { amount }, rest)
    } else {
        let (n, rest) = split_once_ci(deals, " damage")?;
        let n = u16::try_from(parse_small_number(n)?).ok()?;
        (DamageInstead::Exactly { n }, rest)
    };
    let rest = rest.trim();
    let same = strip_prefix_ci(rest, "to ").is_some_and(|to| {
        let as_before = split_once_ci(when, " to ").is_some_and(|(_, was)| {
            let was = was.trim();
            was.eq_ignore_ascii_case(to)
        });
        let words = [
            "creature",
            "player",
            "permanent",
            "planeswalker",
            "or",
            "battle",
        ];
        let that = strip_prefix_ci(to, "that ");
        let that = that.is_some_and(|t| t.split(' ').all(|w| words.contains(&w)));
        as_before || that
    });
    if !rest.is_empty() && !same {
        return None;
    }
    said.instead = Some(how);
    Some(said)
}

impl Said {
    /// "Target creature you control", "its controller". `active`: "if a spell would deal …, it deals
    /// that damage to its controller".
    fn goes_to(
        &mut self,
        to: &str,
        active: bool,
        names: &mut dyn Names,
        ctx: &mut ParseCtx<'_>,
    ) -> Option<()> {
        let whose = [
            ("its controller", active, false),
            ("that source's controller", true, false),
            ("that spell's controller", true, false),
            ("its owner", active, true),
        ];
        let whose = whose
            .iter()
            .find(|(words, ..)| to.eq_ignore_ascii_case(words));
        self.instead = Some(if let Some((_, source, owner)) = whose {
            // "Dealt to you by target creature … to its controller": that's the creature.
            let source = *source || (self.by_one.is_some() && self.damage.to.is_none());
            DamageInstead::ToWhose {
                source,
                owner: *owner,
            }
        } else if to.eq_ignore_ascii_case("you") {
            let who = Selector::PlayerRef {
                player: PlayerRef::You,
            };
            DamageInstead::To { who }
        } else {
            let who = match names.which(to, ctx)? {
                Which::One(one) => one,
                Which::These(Affected::SelfObj) => Selector::SelfObj,
                Which::These(Affected::AttachedTo) => Selector::AttachedTo,
                Which::These(_) => return None,
            };
            DamageInstead::To { who }
        });
        Some(())
    }
}

/// Something in there may have been read before the rest turned out not to fit: that's for the caller
/// to take back.
pub(super) fn read(t: &str, names: &mut dyn Names, ctx: &mut ParseCtx<'_>) -> Option<Said> {
    let t = t.trim().trim_end_matches('.');
    let t = strip_suffix_ci(t, " (if it's still on the battlefield)").unwrap_or(t);
    let (t, duration) = how_long(t);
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
