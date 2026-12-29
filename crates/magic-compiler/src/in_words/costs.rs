//! What is paid, and what costs more or less.

use magic_ir::{Amount, CostDef, CostDelta, CostDeltaMode, CostObjectTarget, ManaCost, ManaPip};

use super::things::{a, list, zone};
use super::{GIVER, Words, raw, rest_of};

fn symbol(p: &ManaPip) -> String {
    match p {
        ManaPip::Colored { color } => format!("{{{color:?}}}"),
        ManaPip::Snow => "{S}".into(),
        ManaPip::Hybrid { a, b } => format!("{{{a:?}/{b:?}}}"),
        ManaPip::TwoBrid { color } => format!("{{2/{color:?}}}"),
        ManaPip::Phyrexian { color } => format!("{{{color:?}/P}}"),
        ManaPip::HybridPhyrexian { a, b } => format!("{{{a:?}/{b:?}/P}}"),
        ManaPip::ColorlessHybrid { color } => format!("{{C/{color:?}}}"),
    }
}

/// From what's paid, not from the text it was read from.
pub(super) fn mana(c: &ManaCost) -> String {
    let mut out = "{X}".repeat(usize::from(c.x_count));
    if c.generic > 0 {
        out += &format!("{{{}}}", c.generic);
    }
    out.extend(c.pips.iter().map(symbol));
    if out.is_empty() { "{0}".into() } else { out }
}

impl Words<'_> {
    /// "A creature", "two lands", "~".
    fn paid_with(&self, n: &Amount, what: &CostObjectTarget) -> String {
        match what {
            CostObjectTarget::SelfObj => "~".into(),
            CostObjectTarget::Giver { .. } => GIVER.into(),
            CostObjectTarget::Filter { filter } => {
                self.some(Some(n), &self.kind(filter, false), &self.kind(filter, true))
            }
        }
    }

    fn cards(&self, n: &Amount, what: Option<&CostObjectTarget>) -> String {
        match what {
            None => self.some(Some(n), "card", "cards"),
            Some(what) => self.paid_with(n, what),
        }
    }

    pub(super) fn costs(&self, all: &[CostDef]) -> String {
        let all: Vec<_> = all.iter().map(|c| self.cost(c)).collect();
        list(&all.iter().map(String::as_str).collect::<Vec<_>>(), "and")
    }

    pub(super) fn cost(&self, c: &CostDef) -> String {
        let extra = |said: &str| rest_of(c, said);
        match c {
            CostDef::Mana { cost, .. } => format!("pay {}", mana(cost)) + &extra("cost"),
            CostDef::ThatMuchMana { amount } => {
                format!("pay {{X}}, where X is {}", self.amount(amount))
            }
            CostDef::TapSelf => "{T}".into(),
            CostDef::UntapSelf { via_symbol: true } => "{Q}".into(),
            CostDef::UntapSelf { via_symbol: false } => "untap ~".into(),
            CostDef::TapOthers {
                count,
                filter,
                share_creature_type,
            } => {
                let what = self.some(
                    Some(count),
                    &self.kind(filter, false),
                    &self.kind(filter, true),
                );
                let share = if *share_creature_type {
                    " that share a creature type"
                } else {
                    ""
                };
                format!("tap {what}{share}")
            }
            CostDef::UntapOthers { count, filter } => {
                let what = self.some(
                    Some(count),
                    &self.kind(filter, false),
                    &self.kind(filter, true),
                );
                format!("untap {what}")
            }
            CostDef::TapAttached => format!("tap {}", self.host),
            CostDef::ExertSelf => "exert ~".into(),
            CostDef::Sacrifice {
                count,
                target,
                up_to,
                one_or_more,
                sacrifice_all,
                ..
            } => {
                let what = match (target, one_or_more, sacrifice_all) {
                    (CostObjectTarget::Filter { filter }, true, _) => {
                        format!("one or more {}", self.kind(filter, true))
                    }
                    (CostObjectTarget::Filter { filter }, _, true) => {
                        format!("all {}", self.kind(filter, true))
                    }
                    _ => self.paid_with(count, target),
                };
                let up_to = up_to.map_or(String::new(), |n| format!(" ⟨up to {n}⟩"));
                format!("sacrifice {what}{up_to}")
                    + &extra("count target up_to one_or_more sacrifice_all")
            }
            CostDef::Discard {
                count,
                target,
                random,
                ..
            } => {
                let random = if *random { " at random" } else { "" };
                format!("discard {}{random}", self.cards(count, target.as_ref()))
                    + &extra("count target random")
            }
            CostDef::DiscardHand => "discard your hand".into(),
            CostDef::DiscardLastDrawnThisTurn => "discard the last card you drew this turn".into(),
            CostDef::PayLife {
                half_life_rounded_up: true,
                ..
            } => "pay half your life, rounded up".into(),
            CostDef::PayLife { amount, .. } => match &**amount {
                n @ (Amount::Const { .. } | Amount::X) => format!("pay {} life", self.amount(n)),
                n => format!("pay life equal to {}", self.amount(n)),
            },
            CostDef::OpponentGainsLife {
                amount,
                each_other_player,
            } => {
                let who = if *each_other_player {
                    "each other player"
                } else {
                    "an opponent"
                };
                format!("have {who} gain {} life", self.amount(amount))
            }
            CostDef::Loyalty {
                is_x: true, sign, ..
            } => match sign {
                Some(magic_ir::LoyaltySign::Plus) => "[+X]".into(),
                _ => "[−X]".into(),
            },
            CostDef::Loyalty { delta, .. } if *delta > 0 => format!("[+{delta}]"),
            CostDef::Loyalty { delta, .. } => format!("[{delta}]").replace('-', "−"),
            CostDef::RemoveCounters {
                counter,
                count,
                remove_all,
                from,
                among,
                one_or_more,
                ..
            } => {
                let kind = self.counter(*counter);
                let n = match (remove_all, one_or_more) {
                    (true, _) => format!("all {kind} counters"),
                    (_, true) => format!("one or more {kind} counters"),
                    _ => {
                        let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
                        self.some(Some(count), one.trim(), many.trim())
                    }
                };
                let from = match (from, among) {
                    (CostObjectTarget::SelfObj, _) => "~".into(),
                    (CostObjectTarget::Giver { .. }, _) => GIVER.into(),
                    (CostObjectTarget::Filter { filter }, true) => {
                        format!("among {}", self.kind(filter, true))
                    }
                    (CostObjectTarget::Filter { filter }, false) => a(&self.kind(filter, false)),
                };
                format!("remove {n} from {from}")
                    + &extra("counter count remove_all from among one_or_more")
            }
            CostDef::PutCounters { count, counter, on } => {
                let kind = self.counter_name(*counter);
                let n = self.some(
                    Some(count),
                    &format!("{kind} counter"),
                    &format!("{kind} counters"),
                );
                format!("put {n} on {}", self.paid_with(&Amount::Const { n: 1 }, on))
            }
            CostDef::ExileFrom {
                zone: z,
                count,
                target,
                from_top,
                collect_evidence,
                min_total_mana_value,
                one_or_more,
                ..
            } => {
                const SAID: &str = "zone count target from_top collect_evidence min_total_mana_value \
            one_or_more";
                if *collect_evidence {
                    let n = min_total_mana_value.unwrap_or(0);
                    return format!("collect evidence {n}") + &extra(SAID);
                }
                let what = match (one_or_more, target) {
                    (true, Some(CostObjectTarget::Filter { filter })) => {
                        format!("one or more {}", self.kind(filter, true))
                    }
                    (true, _) => "one or more cards".into(),
                    (false, t) => self.cards(count, t.as_ref()),
                };
                let top = if *from_top { "the top " } else { "" };
                let total = min_total_mana_value;
                let total = total.map_or(String::new(), |n| format!(" with total mana value {n}"));
                format!("exile {top}{what} from your {}{total}", zone(*z)) + &extra(SAID)
            }
            CostDef::RevealFromHand {
                count,
                target,
                share_color,
            } => {
                let share = if *share_color {
                    " that share a color"
                } else {
                    ""
                };
                format!(
                    "reveal {} from your hand{share}",
                    self.cards(count, target.as_ref())
                )
            }
            CostDef::RevealHand => "reveal your hand".into(),
            CostDef::RevealSelfFromHand => "reveal ~ from your hand".into(),
            CostDef::Choice { forage: true, .. } => "forage".into(),
            CostDef::Choice { options, .. } => {
                let each: Vec<_> = options.iter().map(|o| self.costs(o)).collect();
                each.join(" or ")
            }
            CostDef::Optional { cost } => format!("you may {}", self.costs(cost)),
            CostDef::TapSubsetSum {
                min_total,
                filter,
                exclude_self,
                ..
            } => {
                let other = if *exclude_self { "other " } else { "" };
                let what = self.kind(filter, true);
                let n = self.amount(min_total);
                format!("tap any number of {other}{what} with total power {n} or greater")
                    + &extra("min_total filter exclude_self")
            }
            CostDef::PayEnergy { count } => match &**count {
                Amount::Const { n } => format!("pay {}", "{E}".repeat(*n as usize)),
                n => format!("pay {} {{E}}", self.amount(n)),
            },
            CostDef::ReturnToHand { count, target } => {
                format!(
                    "return {} to its owner's hand",
                    self.paid_with(count, target)
                )
            }
            CostDef::Mill { count } => format!("mill {}", self.some(Some(count), "card", "cards")),
            CostDef::Waterbend { cost } => format!("waterbend {}", mana(cost)),
            CostDef::PutFromHandOnTopOfLibrary { count, filter } => {
                let what = match filter {
                    None => self.some(Some(count), "card", "cards"),
                    Some(f) => self.some(Some(count), &self.kind(f, false), &self.kind(f, true)),
                };
                format!("put {what} from your hand on top of your library")
            }
            CostDef::PutOnBottomOfLibrary {
                from,
                count,
                target,
            } => {
                let what = self.cards(count, target.as_ref());
                format!(
                    "put {what} from your {} on the bottom of your library",
                    zone(*from)
                )
            }
            CostDef::UnattachSelf => "unattach ~".into(),
            CostDef::UnattachGiver { .. } => format!("unattach {GIVER}"),
            CostDef::ChooseCreatureType => "choose a creature type".into(),
            other => raw(other),
        }
    }

    /// "{2} less", "{1} more for each creature you control".
    pub(super) fn delta(&self, d: &CostDelta) -> String {
        const SAID: &str = "mode generic per colored additional_costs";
        let mut what = String::new();
        if d.generic > 0 {
            what += &format!("{{{}}}", d.generic);
        }
        for c in &d.colored {
            what += &format!("{{{:?}}}", c.color).repeat(usize::from(c.count));
        }
        // "{X} less, where X is".
        if d.generic == 1
            && d.colored.is_empty()
            && d.mode == CostDeltaMode::Reduce
            && let Some(n) = d.per.as_deref().filter(|n| self.each(n).is_none())
        {
            let rest = super::rest(d, "mode generic per");
            return format!("{{X}} less, where X is {}{rest}", self.amount(n));
        }
        let mut out = match d.mode {
            CostDeltaMode::SetZero => "{0}".into(),
            CostDeltaMode::Reduce => format!("{what} less"),
            CostDeltaMode::Increase if what.is_empty() => String::new(),
            CostDeltaMode::Increase => format!("{what} more"),
        };
        if let Some(n) = &d.per {
            out += &match self.each(n) {
                Some(each) => format!(" for each {each}"),
                None => format!(" times {}", self.amount(n)),
            };
        }
        if !d.additional_costs.is_empty() {
            out += &format!(" an additional \"{}\"", self.costs(&d.additional_costs));
        }
        out + &super::rest(d, SAID)
    }
}
