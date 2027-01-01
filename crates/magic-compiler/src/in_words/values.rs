//! Numbers and conditions.

use magic_ir::{
    Amount, CompareOp, Condition, CostPaidCountKind, CountedThisWayKind, LifeCompareWho,
    ManaSourceKind, OpponentComparisonMetric, OpponentMetricKind, PlayerCounterScope,
    RelativeControl, RollOutcome, RoundMode, SpellsCastWho, SpellsLastTurnMode, ZoneScopeWhose,
};

use super::things::{a, of, relative, stat_name, zone};
use super::{Words, name_of, raw, rest_of};

pub(super) fn round(r: RoundMode) -> &'static str {
    match r {
        RoundMode::Up => "rounded up",
        RoundMode::Down => "rounded down",
    }
}

fn op(c: CompareOp, n: &str) -> String {
    match c {
        CompareOp::Ge => format!("{n} or more"),
        CompareOp::Le => format!("{n} or less"),
        CompareOp::Eq => format!("exactly {n}"),
        CompareOp::Gt => format!("more than {n}"),
        CompareOp::Lt => format!("less than {n}"),
    }
}

impl Words<'_> {
    /// "3", "X", "the number of creatures you control".
    pub(super) fn amount(&self, n: &Amount) -> String {
        let among = |f: &magic_ir::ObjectFilter| self.kind(f, true);
        match n {
            // How the compiler writes "any number".
            Amount::Const { n: 99 | 999 } => "any number of".into(),
            Amount::Const { n } => n.to_string(),
            Amount::X => "X".into(),
            Amount::AnyNumber => "any number".into(),
            Amount::Count { of } => format!("the number of {}", among(of)),
            // Of something that's gone, how it last was.
            Amount::Stat { of: x, stat, .. } => {
                format!("{} {}", of(&self.thing(x)), stat_name(*stat))
            }
            Amount::Devotion { colors, player } => {
                let whose = player.as_ref().map_or("your".into(), |p| self.whose(p));
                let to = super::things::colors(*colors);
                format!("{whose} devotion to {}", super::things::list(&to, "and"))
            }
            Amount::ResultCount { of: Some(b) } => format!("the number of {}", self.it(b)),
            Amount::ResultCount { of: None } | Amount::LastEffectAmount => {
                "that many⟨what was done before⟩".into()
            }
            Amount::EventAmount => format!("that many⟨{}⟩", self.event.borrow()),
            Amount::CardsIn { zone: z, of } => {
                format!("the number of cards in {} {}", self.whose(of), zone(*z))
            }
            Amount::Life { of } => format!("{} life total", self.whose(of)),
            Amount::CommanderCastCount { of: Some(of) } => {
                let it = self.thing(of);
                format!("the number of times {it} has been cast from the command zone this game")
            }
            Amount::CommanderCastCount { of: None } => {
                "the number of times you've cast your commander from the command zone this game"
                    .into()
            }
            Amount::KickedCount {
                tag: None,
                multiplier: None,
            } => "the number of times ~ was kicked".into(),
            Amount::Negate { of } => format!("-{}", self.amount(of)),
            Amount::Sum { args } => self.joined(args, " plus "),
            Amount::Min { args } => format!("the lesser of {}", self.joined(args, " and ")),
            Amount::Max { args } => format!("the greater of {}", self.joined(args, " and ")),
            Amount::Mul { factor: 2, of } => format!("twice {}", self.amount(of)),
            Amount::Mul { factor, of } => format!("{factor} times {}", self.amount(of)),
            Amount::Half { of, round: r } => format!("half {}, {}", self.amount(of), round(*r)),
            Amount::Difference { left, right } => {
                let (left, right) = (self.amount(left), self.amount(right));
                format!("the difference between {left} and {right}")
            }
            Amount::Conditional {
                condition,
                then_amt,
                else_amt,
            } => {
                let c = self.condition(condition);
                format!(
                    "{} if {c}, otherwise {}",
                    self.amount(then_amt),
                    self.amount(else_amt)
                )
            }
            Amount::EnergyCount { player } => format!("the energy {} has", self.player(player)),
            Amount::PlayerCounters {
                counter,
                player,
                players,
            } => {
                let who = match players {
                    None => self.player(player),
                    Some(PlayerCounterScope::You) => "you".into(),
                    Some(PlayerCounterScope::Opponents) => "your opponents".into(),
                    Some(PlayerCounterScope::All) => "all players".into(),
                    Some(PlayerCounterScope::DefendingPlayer) => "defending player".into(),
                };
                format!("the number of {} counters {who} have", counter.name())
            }
            Amount::CountersOn { counter, of } => {
                let kind = self.counter(*counter);
                format!("the number of {kind} counters on {}", self.thing(of))
            }
            Amount::CountersRemovedThisWay => "the number of counters removed this way".into(),
            Amount::DistinctCounterKindsOn { of } => {
                format!("the number of kinds of counters on {}", self.thing(of))
            }
            Amount::TotalCountersAmong { filter } => {
                format!("the number of counters among {}", among(filter))
            }
            Amount::CountersAmong { filter, counter } => {
                let kind = self.counter_name(*counter);
                format!("the number of {kind} counters among {}", among(filter))
            }
            Amount::TappedCostPower => "the total power of what was tapped to pay for it".into(),
            Amount::ColorsOfManaSpentToCast { of } => {
                let what = of.as_ref().map_or("it".into(), |of| self.thing(of));
                format!("the number of colors of mana spent to cast {what}")
            }
            Amount::ManaSpentToCast { of, from } => {
                let what = of.as_ref().map_or("~".into(), |of| self.thing(of));
                let from = from.map_or(String::new(), |k| format!(" from {}", source_kind(k)));
                format!("the amount of mana{from} spent to cast {what}")
            }
            Amount::DistinctCardTypesInZone { zone: z, whose } => {
                let whose = match whose {
                    ZoneScopeWhose::You => "your",
                    ZoneScopeWhose::Opponents => "your opponents'",
                    ZoneScopeWhose::All => "all",
                };
                format!(
                    "the number of card types among cards in {whose} {}",
                    zone(*z)
                )
            }
            Amount::Rolled { outcome } => match outcome {
                RollOutcome::Total => "the result".into(),
                RollOutcome::Between { min, max } => {
                    format!("the number of results {}", in_a_table(*min, *max))
                }
                RollOutcome::Even => "the number of even results".into(),
                RollOutcome::Odd => "the number of odd results".into(),
                RollOutcome::Different => "the number of different results".into(),
                RollOutcome::Won => "the number of flips won".into(),
                RollOutcome::Lost => "the number of flips lost".into(),
            },
            Amount::Votes { n } => format!("the number of votes for option {}", n + 1),
            Amount::VotesFor { player } => {
                format!("the number of votes for {}", self.player(player))
            }
            Amount::OpponentsVoted { alike: true } => {
                "the number of opponents who voted as you did".into()
            }
            Amount::OpponentsVoted { alike: false } => {
                "the number of opponents who voted for something else".into()
            }
            Amount::OpponentCount => "the number of opponents you have".into(),
            Amount::Domain { player } => {
                let who = self.player(player);
                format!("the number of basic land types among lands {who} control")
            }
            Amount::PartyCount { player } => {
                format!("the number of creatures in {} party", self.whose(player))
            }
            Amount::AttachmentsOn { target, filter } => {
                let what = filter.as_ref().map_or("attachments".into(), |f| among(f));
                format!("the number of {what} attached to {}", self.thing(target))
            }
            Amount::ExcessDamage => "the excess damage dealt this way".into(),
            Amount::ColorsAmongPermanents { filter, player } => {
                let what = filter.as_ref().map_or("permanents".into(), |f| among(f));
                if what.contains(" control") {
                    return format!("the number of colors among {what}");
                }
                format!(
                    "the number of colors among {what} {} control",
                    self.player(player)
                )
            }
            Amount::GreatestStatAmong { filter, stat } => {
                format!("the greatest {} among {}", stat_name(*stat), among(filter))
            }
            Amount::LeastStatAmong { filter, stat } => {
                format!("the least {} among {}", stat_name(*stat), among(filter))
            }
            Amount::TotalStatAmong { filter, stat } => {
                format!("the total {} of {}", stat_name(*stat), among(filter))
            }
            Amount::AsCast { of } => format!("{} ⟨as it was cast⟩", self.amount(of)),
            Amount::GreatestControlledCount { filter } => {
                format!("the greatest number of {} a player controls", among(filter))
            }
            Amount::MostSharing { what, filter } => {
                let what = super::things::shared(*what);
                format!(
                    "the greatest number of {} with a {what} in common",
                    among(filter)
                )
            }
            Amount::TargetsBeyondFirst => "the number of targets beyond the first".into(),
            Amount::CreaturesBlocking { of } => {
                format!("the number of creatures blocking {}", self.thing(of))
            }
            Amount::DevouredCount { of } => {
                let what = of.as_ref().map_or("creatures".into(), |f| among(f));
                format!("the number of {what} it devoured")
            }
            Amount::ExtraPaid { of, .. } => {
                format!("the number of times that was paid for {}", self.thing(of))
            }
            Amount::PlayersAttackedThisCombat => {
                "the number of players you attacked this combat".into()
            }
            Amount::DistinctManaValuesInGraveyard { filter } => {
                let what = filter.as_ref().map_or("cards".into(), |f| among(f));
                format!("the number of different mana values among {what} in your graveyard")
            }
            Amount::CreatureTypesAmong { filter } => {
                format!("the number of creature types among {}", among(filter))
            }
            Amount::EnteredThisTurn { filter } => format!(
                "the number of {} that entered under your control this turn",
                among(filter)
            ),
            Amount::DiedThisTurn { filter } => format!(
                "the number of {} put into a graveyard from the battlefield this turn",
                among(filter)
            ),
            Amount::OpponentsLike { like } => format!(
                "the number of opponents for whom this holds: {}",
                self.condition(like)
            ),
            Amount::OpponentsAttackedThisTurn => {
                "the number of opponents you attacked this turn".into()
            }
            Amount::CardsDrawnThisTurn { player } => {
                format!(
                    "the number of cards drawn this turn by {}",
                    self.player(player)
                )
            }
            Amount::DistinctLandNamesControlled => {
                "the number of differently named lands you control".into()
            }
            Amount::ColorsOfObject { of } => {
                format!("the number of colors of {}", self.thing(of))
            }
            Amount::LifeLostThisTurn { player } => {
                format!("the life lost this turn by {}", self.player(player))
            }
            Amount::DistinctNamesControlled { filter } => {
                let what = filter
                    .as_ref()
                    .map_or("permanents you control".into(), |f| among(f));
                format!("the number of differently named {what}")
            }
            Amount::DistinctNamesCount { of } => {
                format!("the number of differently named {}", among(of))
            }
            Amount::DistinctPowersControlled => {
                "the number of different powers among creatures you control".into()
            }
            Amount::LifeGainedThisTurn => "the amount of life you gained this turn".into(),
            Amount::StartingLife => "the starting life total".into(),
            Amount::MostLife { least, opponents } => format!(
                "the {} life total among {}",
                if *least { "lowest" } else { "highest" },
                if *opponents {
                    "your opponents"
                } else {
                    "all players"
                }
            ),
            Amount::StartingLifeDifference => {
                "how much less your life total is than your starting life total".into()
            }
            Amount::CreaturesAttackedWithThisTurn => {
                "the number of creatures you attacked with this turn".into()
            }
            Amount::CreaturesAttackedTotalThisTurn => {
                "the number of creatures that attacked this turn".into()
            }
            Amount::OpponentsDealtDamageThisTurn => {
                "the number of opponents dealt damage this turn".into()
            }
            Amount::CommanderColorIdentityCount => {
                "the number of colors in your commander's color identity".into()
            }
            Amount::SameNameInGraveyardAsSpell => {
                "the number of cards with the same name as that spell in graveyards".into()
            }
            Amount::TargetsCount => "the number of targets".into(),
            Amount::TargetsMatchingCount { filter } => {
                format!("the number of targets that are {}", among(filter))
            }
            Amount::TotalManaValueOfTargetSpec { index } => {
                format!("the total mana value of {}", self.target(*index))
            }
            Amount::CostPaidCount { kind } => match kind {
                CostPaidCountKind::Exiled => "the number exiled to pay for it",
                CostPaidCountKind::Sacrificed => "the number sacrificed to pay for it",
                CostPaidCountKind::RemovedCounters => "the number of counters removed",
            }
            .into(),
            Amount::StatThisWay {
                kind,
                stat,
                greatest,
                whose,
                of,
            } => {
                let most = if *greatest { "greatest" } else { "total" };
                let of = of.as_ref().map_or("those".into(), |f| among(f));
                let whose = whose
                    .as_ref()
                    .map_or(String::new(), |p| format!(" ⟨of {}⟩", self.player(p)));
                format!(
                    "the {most} {} among {of} {}{whose}",
                    super::things::stat_name(*stat),
                    this_way(*kind)
                )
            }
            Amount::CountedThisWay {
                kind,
                whose,
                of,
                sharing,
            } => {
                let of = of
                    .as_ref()
                    .map_or(String::new(), |f| format!(" {}", among(f)));
                let whose = whose
                    .as_ref()
                    .map_or(String::new(), |p| format!(" ⟨of {}⟩", self.player(p)));
                let shared = match sharing {
                    None => "",
                    Some(magic_ir::Alike::Color) => " that share a color",
                    Some(magic_ir::Alike::CardType) => " that share a card type",
                    Some(magic_ir::Alike::AllCardTypes) => " that share all their card types",
                    Some(magic_ir::Alike::Name) => " with the same name",
                };
                format!("the number{of}{shared} {}{whose}", this_way(*kind))
            }
            Amount::CreaturesDiedThisTurn { controller } => died("creatures", *controller),
            Amount::NontokenCreaturesDiedThisTurn { controller } => {
                died("nontoken creatures", *controller)
            }
            Amount::SpellsCastThisTurnCount {
                filter,
                who,
                before_it,
            } => {
                let what = filter.as_ref().map_or("spells".into(), |f| among(f));
                let before = if *before_it { " before it" } else { "" };
                let count = match who {
                    None => format!("the number of {what} cast this turn"),
                    Some(SpellsCastWho::You) => {
                        format!("the number of {what} you've cast this turn")
                    }
                    Some(SpellsCastWho::ActivePlayer) => {
                        format!("the number of {what} the player whose turn it is has cast")
                    }
                };
                count + before
            }
            Amount::OpponentsLifeLostThisTurn => {
                "the amount of life your opponents have lost this turn".into()
            }
            Amount::CardsDiscardedThisTurn => {
                "the number of cards you've discarded this turn".into()
            }
            Amount::OpponentsControllingMoreCount { filter } => {
                format!(
                    "the number of opponents who control more {} than you",
                    among(filter)
                )
            }
            Amount::OpponentsControllingFilterCount { filter } => {
                format!(
                    "the number of opponents who control {}",
                    a(&self.kind(filter, false))
                )
            }
            Amount::OpponentsWithHandMaxCount { max } => {
                format!("the number of opponents with {max} or fewer cards in hand")
            }
            Amount::OpponentsDealtCombatDamageBySelfOrSubtypeThisTurn { subtype } => {
                let t = self.subtype(*subtype);
                format!("the number of opponents dealt combat damage this turn by ~ or a {t}")
            }
            Amount::AttackingCountToPlayer { player } => {
                format!("the number of creatures attacking {}", self.player(player))
            }
            Amount::FractionalLifeLoss {
                player,
                denominator,
                round: r,
            } => {
                let part = match denominator {
                    2 => "half".into(),
                    3 => "a third of".into(),
                    n => format!("1/{n} of"),
                };
                format!("{part} {} life, {}", self.whose(player), round(*r))
            }
            Amount::HandSizeDifference {
                target_player: Some(p),
                cap: None,
            } => {
                format!(
                    "how many more cards in hand {} has than you",
                    self.player(p)
                )
            }
            Amount::TokensCreatedThisTurn { player } => {
                let who = player.as_ref().map_or("you".into(), |p| self.player(p));
                format!("the number of tokens {who} created this turn")
            }
            Amount::DamageDealtToSelfByPlayerThisTurn { player } => {
                format!(
                    "the damage dealt to you this turn by {}",
                    self.player(player)
                )
            }
            Amount::PlayerSpeed { player } => format!("{} speed", self.whose(player)),
            Amount::RingTempted { player } => {
                format!(
                    "the number of times the Ring has tempted {}",
                    self.player(player)
                )
            }
            Amount::PlayersLostLifeThisTurnCount => {
                "the number of players who lost life this turn".into()
            }
            Amount::SacrificedPermsThisTurn => {
                "the number of permanents you've sacrificed this turn".into()
            }
            Amount::GreatestOpponentCardsDrawnThisTurn => {
                "the greatest number of cards an opponent has drawn this turn".into()
            }
            Amount::TimesAttackedThisTurn { of } => {
                let who = of.as_ref().map_or("~".into(), |r| self.thing(r));
                format!("the number of times {who} has attacked this turn")
            }
            other => raw(other),
        }
    }

    fn joined(&self, args: &[Amount], how: &str) -> String {
        args.iter()
            .map(|n| self.amount(n))
            .collect::<Vec<_>>()
            .join(how)
    }

    /// What there's one for each of, if it's a number like that: "creature you control".
    pub(super) fn each(&self, n: &Amount) -> Option<String> {
        Some(match n {
            Amount::Count { of } => self.kind(of, false),
            Amount::CardsIn { zone: z, of } => format!("card in {} {}", self.whose(of), zone(*z)),
            Amount::CountersOn { counter, of } => {
                format!("{} counter on {}", self.counter(*counter), self.thing(of))
            }
            Amount::AttachmentsOn {
                target,
                filter: Some(f),
            } => {
                format!("{} attached to {}", self.kind(f, false), self.thing(target))
            }
            Amount::OpponentCount => "opponent you have".into(),
            Amount::Domain { player } => {
                format!(
                    "basic land type among lands {} control",
                    self.player(player)
                )
            }
            Amount::CreaturesAttackedTotalThisTurn => "creature that attacked this turn".into(),
            Amount::CreaturesAttackedWithThisTurn => "creature you attacked with this turn".into(),
            Amount::TargetsCount => "target".into(),
            Amount::TimesAttackedThisTurn { .. } => "time it attacked this turn".into(),
            Amount::KickedCount {
                tag: None,
                multiplier: None,
            } => "time ~ was kicked".into(),
            Amount::TargetsBeyondFirst => "target beyond the first".into(),
            Amount::CreaturesBlocking { of } => format!("creature blocking {}", self.thing(of)),
            Amount::PlayersAttackedThisCombat => "opponent you attacked this combat".into(),
            Amount::ColorsOfManaSpentToCast { of } => {
                let what = of.as_ref().map_or("it".into(), |of| self.thing(of));
                format!("color of mana spent to cast {what}")
            }
            Amount::CountersRemovedThisWay => "counter removed this way".into(),
            Amount::CountedThisWay {
                whose: None,
                of: None,
                sharing: None,
                kind,
            } => {
                format!("one {}", this_way(*kind))
            }
            _ => return None,
        })
    }

    /// "+1/+0 for each artifact you control", "+2/+2", "-X/-X".
    pub(super) fn size(&self, p: Option<&Amount>, t: Option<&Amount>) -> String {
        let zero = Amount::Const { n: 0 };
        let (p, t) = (p.unwrap_or(&zero), t.unwrap_or(&zero));
        // A number, times how many, if it's that many of something.
        let split = |n: &Amount| match n {
            Amount::Mul { factor, of } => self.each(of).map(|e| (*factor, e)),
            Amount::Negate { of } => match &**of {
                Amount::Mul { factor, of } => self.each(of).map(|e| (-factor, e)),
                of => self.each(of).map(|e| (-1, e)),
            },
            n => self.each(n).map(|e| (1, e)),
        };
        let none = |n: &Amount| *n == zero;
        let of = match (split(p), split(t)) {
            (Some((a, x)), Some((b, y))) if x == y => Some((a, b, x)),
            (Some((a, x)), None) if none(t) => Some((a, 0, x)),
            (None, Some((b, y))) if none(p) => Some((0, b, y)),
            _ => None,
        };
        let sign = |n: &Amount, _: &Amount| match n {
            Amount::Const { n } => format!("{n:+}"),
            n => format!("+{}", self.amount(n)),
        };
        match of {
            Some((0, b, each)) if b < 0 => format!("-0/{b} for each {each}"),
            Some((a, 0, each)) if a < 0 => format!("{a}/-0 for each {each}"),
            Some((a, b, each)) => format!("{a:+}/{b:+} for each {each}"),
            None => {
                let plain = |n: &Amount| matches!(n, Amount::Const { .. } | Amount::X);
                let named = |n: &Amount, x: &str| match n {
                    n if plain(n) => (sign(n, n), None),
                    Amount::Negate { of } if plain(of) => (self.amount(n), None),
                    Amount::Negate { of } => {
                        (format!("-{x}"), Some(format!("{x} is {}", self.amount(of))))
                    }
                    n => (format!("+{x}"), Some(format!("{x} is {}", self.amount(n)))),
                };
                let (a, x) = named(p, "X");
                let (b, y) = named(t, if p == t { "X" } else { "Y" });
                let zero = |s: String, other: &str| match s.as_str() {
                    "+0" if other.starts_with('-') => "-0".to_string(),
                    _ => s,
                };
                let (a, b) = (zero(a.clone(), &b), zero(b.clone(), &a));
                let mut is: Vec<_> = x.into_iter().chain(y).collect();
                is.dedup();
                match is.is_empty() {
                    true => format!("{a}/{b}"),
                    false => format!("{a}/{b}, where {}", is.join(" and ")),
                }
            }
        }
    }

    /// "A card", "3 cards", "a card for each creature you control".
    pub(super) fn some(&self, n: Option<&Amount>, one: &str, many: &str) -> String {
        match n {
            None | Some(Amount::Const { n: 1 }) => a(one),
            Some(n @ (Amount::Const { .. } | Amount::X | Amount::AnyNumber)) => {
                format!("{} {many}", self.amount(n))
            }
            Some(n) => match (self.each(n), n) {
                (Some(each), _) => format!("{} for each {each}", a(one)),
                (None, Amount::Mul { factor, of }) if self.each(of).is_some() => {
                    format!(
                        "{factor} {many} for each {}",
                        self.each(of).unwrap_or_default()
                    )
                }
                _ => format!("{many} equal to {}", self.amount(n)),
            },
        }
    }

    pub(super) fn condition(&self, c: &Condition) -> String {
        use Condition as C;
        let one = |f: &magic_ir::ObjectFilter| a(&self.kind(f, false));
        let some = |min: u16, f: Option<&magic_ir::ObjectFilter>, or: &str| match (min, f) {
            (0 | 1, None) => a(or),
            (0 | 1, Some(f)) => one(f),
            (n, None) => format!("{n} or more {or}s"),
            (n, Some(f)) => format!("{n} or more {}", self.kind(f, true)),
        };
        match c {
            C::AsCast { of } => format!("{} ⟨as it was cast⟩", self.condition(of)),
            C::VoteWon { n, or_tied } => {
                let or_tied = if *or_tied { " or the vote is tied" } else { "" };
                format!("option {} gets the most votes{or_tied}", n + 1)
            }
            C::Compare { left, op: o, right } => {
                let n = self.amount(right);
                match (&**left, o, &**right) {
                    // "You control three or more artifacts".
                    (Amount::Count { of }, CompareOp::Ge, Amount::Const { n: 1 }) => {
                        format!("there is {}", one(of))
                    }
                    (Amount::Count { of }, CompareOp::Eq, Amount::Const { n: 0 }) => {
                        format!("there are no {}", self.kind(of, true))
                    }
                    (Amount::Count { of }, o, _) => {
                        format!("there are {} {}", op(*o, &n), self.kind(of, true))
                    }
                    (Amount::CardsIn { zone: z, of }, o, Amount::Const { .. }) => {
                        format!(
                            "{} {} has {} cards in it",
                            self.whose(of),
                            zone(*z),
                            op(*o, &n)
                        )
                    }
                    (Amount::OpponentsLike { like }, CompareOp::Ge, Amount::Const { n: 1 }) => {
                        format!("for one of your opponents, {}", self.condition(like))
                    }
                    (left, o, _) => format!("{} is {}", self.amount(left), op(*o, &n)),
                }
            }
            C::And { of } => self.all_of(of, " and "),
            C::Or { of } => self.all_of(of, " or "),
            C::Not { of } => match &**of {
                C::ControlsFilter { filter } => format!("you don't control {}", one(filter)),
                C::ObjectState { .. } | C::MatchesFilter { .. } => {
                    self.condition(of).replacen(" is ", " isn't ", 1)
                }
                of => negated(&self.condition(of)),
            },
            C::GraveyardAbove { filter, count } => {
                let what = self.kind_of(filter, true, "card");
                format!("~ is in your graveyard with {count} or more {what} above it")
            }
            C::IsTurnOf { player } => format!("it's {} turn", self.whose(player)),
            C::IsYourTurn => "it's your turn".into(),
            C::NotYourTurn => "it's not your turn".into(),
            C::NotEventPlayerTurn => "it's not that player's turn".into(),
            C::NotSpellControllerTurn => "it's not its controller's turn".into(),
            C::NotStartingPlayer => "you weren't the starting player".into(),
            C::IsYourMainPhase => "it's your main phase".into(),
            C::ControlCommander => "you control a commander".into(),
            C::Kicked { tag, min_count } => {
                let with = tag
                    .as_ref()
                    .map_or(String::new(), |t| format!(" with its {t} kicker"));
                let times = min_count.map_or(String::new(), |n| format!(" {n} or more times"));
                format!("~ was kicked{with}{times}")
            }
            C::AbilityResolvedThisTurn { times } => {
                let n = match times {
                    1 => "first".into(),
                    2 => "second".into(),
                    3 => "third".into(),
                    n => format!("{n}th"),
                };
                format!("this is the {n} time this has resolved this turn")
            }
            C::GiftPromised => "the gift was promised".into(),
            C::Evoked => "~'s evoke cost was paid".into(),
            C::Escaped => "~ escaped".into(),
            C::Foretold => "~ was foretold".into(),
            C::Blitzed => "~'s blitz cost was paid".into(),
            C::Saddled => "~ is saddled".into(),
            C::Monstrous => "~ is monstrous".into(),
            C::IsRenowned => "~ is renowned".into(),
            C::ExertedThisTurn => "~ was exerted this turn".into(),
            C::IsDay => "it's day".into(),
            C::IsNight => "it's night".into(),
            C::HasInitiative => "you have the initiative".into(),
            C::HasCitysBlessing => "you have the city's blessing".into(),
            C::HasMaxSpeed => "you have max speed".into(),
            C::HasCompletedDungeon { named } => {
                let which = named.as_deref().unwrap_or("a dungeon");
                format!("you've completed {which}")
            }
            C::IsMonarch {
                player: Some(p), ..
            } => format!("{} is the monarch", self.player(p)),
            C::IsMonarch {
                relation: Some(r), ..
            } => format!("{} is the monarch", relative(*r)),
            C::IsMonarch { .. } => "you're the monarch".into(),
            C::EvolveCompare => "that creature has greater power or toughness than ~".into(),
            C::MatchesFilter {
                filter, any: true, ..
            } => format!("there is {}", one(filter)),
            C::MatchesFilter {
                target,
                filter,
                any: false,
            } => {
                let who = target.as_ref().map_or("~".into(), |t| self.thing(t));
                format!("{who} is {}", one(filter))
            }
            C::ControlsFilter { filter } => {
                format!("you control {}", one(filter)).replace(" you control you", " you")
            }
            C::PlayerControlsFilter { player, filter } => {
                let who = self.player(player);
                format!("{} {}", super::things::does(&who, "control"), one(filter))
            }
            C::ObjectState {
                of,
                tapped,
                attacking,
                blocking,
                monstrous,
                saddled,
                equipped,
                enchanted,
                filter,
            } => {
                let mut is = Vec::new();
                let states = [
                    (tapped, "tapped"),
                    (attacking, "attacking"),
                    (blocking, "blocking"),
                    (monstrous, "monstrous"),
                    (saddled, "saddled"),
                    (equipped, "equipped"),
                    (enchanted, "enchanted"),
                ];
                for (want, word) in states {
                    match (want, word) {
                        (Some(true), w) => is.push(w.to_string()),
                        (Some(false), "tapped") => is.push("untapped".into()),
                        (Some(false), w) => is.push(format!("not {w}")),
                        (None, _) => {}
                    }
                }
                is.extend(filter.as_ref().map(|f| one(f)));
                format!("{} is {}", self.thing(of), is.join(" and "))
            }
            C::CreatureDiedThisTurn => "a creature died this turn".into(),
            C::CreatureDiedUnderYourControlThisTurn => {
                "a creature died under your control this turn".into()
            }
            C::AttackedThisTurn => "you attacked this turn".into(),
            C::AttackedWithCommanderThisTurn => "you attacked with a commander this turn".into(),
            C::PermanentLeftBattlefieldThisTurn => {
                "a permanent left the battlefield under your control this turn".into()
            }
            C::GainedLifeThisTurn { min: None } => "you gained life this turn".into(),
            C::GainedLifeThisTurn { min: Some(n) } => {
                format!("you gained {} or more life this turn", self.amount(n))
            }
            C::OpponentGainedLifeThisTurn => "an opponent gained life this turn".into(),
            C::YourTeamGainedLifeThisTurn => "you gained life this turn".into(),
            C::WasCast { from_hand: true } => "it was cast from its owner's hand".into(),
            C::WasCast { from_hand: false } => "it was cast".into(),
            C::OpponentCount { op: o, count } => {
                format!("you have {} opponents", op(*o, &count.to_string()))
            }
            C::AnyPlayerLife { op: o, count } => {
                format!("a player has {} life", op(*o, &count.to_string()))
            }
            C::AnyOpponentMetric {
                metric,
                op: o,
                count,
            } => {
                let what = match metric {
                    OpponentMetricKind::Life => "life",
                    OpponentMetricKind::Hand => "cards in hand",
                    OpponentMetricKind::Graveyard => "cards in their graveyard",
                };
                format!("an opponent has {} {what}", op(*o, &count.to_string()))
            }
            C::DistinctControlledCreaturePowers { count } => {
                format!("you control {count} or more creatures with different powers")
            }
            C::LkiToughnessLessThan { max } => format!("its toughness was less than {max}"),
            C::OpponentLostLifeThisTurn => "an opponent lost life this turn".into(),
            C::YouLostLifeThisTurn => "you lost life this turn".into(),
            C::PlayerLostLifeThisTurn { player } => {
                format!("{} lost life this turn", self.player(player))
            }
            C::PlayerLostLifeAtLeastThisTurn {
                min,
                opponent_only,
                by_damage,
            } => {
                let who = if *opponent_only {
                    "an opponent"
                } else {
                    "a player"
                };
                match by_damage {
                    true => format!("{who} was dealt {min} or more damage this turn"),
                    false => format!("{who} lost {min} or more life this turn"),
                }
            }
            C::DescendedThisTurn => "you descended this turn".into(),
            C::ManaColorSpentToCast { color, min_total } => {
                let color = color.map(|c| format!("{{{c:?}}} was spent to cast it"));
                let min = min_total.map(|n| format!("{n} or more mana was spent to cast it"));
                color
                    .into_iter()
                    .chain(min)
                    .collect::<Vec<_>>()
                    .join(" and ")
            }
            C::SameColorManaSpentAtLeast { min, color } => match color {
                Some(c) => format!("{min} or more {{{c:?}}} mana was spent to cast it"),
                None => format!("{min} or more mana of the same color was spent to cast it"),
            },
            C::OpponentComparison { metric } => match metric {
                OpponentComparisonMetric::Lands => "an opponent controls more lands than you",
                OpponentComparisonMetric::Creatures => {
                    "an opponent controls more creatures than you"
                }
                OpponentComparisonMetric::Life => "an opponent has more life than you",
                OpponentComparisonMetric::Hand => "an opponent has more cards in hand than you",
            }
            .into(),
            C::OpponentControlsAtLeastNMore { filter, n } => {
                let what = self.kind(filter, true);
                format!("an opponent controls at least {n} more {what} than you")
            }
            C::MoreCardsInHandThanEachOpponent => {
                "you have more cards in hand than each opponent".into()
            }
            C::LifeCompareHalfStarting { who, op: o } => {
                let who = match who {
                    LifeCompareWho::You => "your",
                    LifeCompareWho::AnyOpponent => "an opponent's",
                };
                let whose = match who {
                    "your" => "your",
                    _ => "their",
                };
                let half = format!("half {whose} starting life total");
                format!("{who} life total is {}", op(*o, &half))
            }
            C::LifeAtLeastAboveStarting { delta } => {
                format!("you have at least {delta} life more than your starting life total")
            }
            C::ClassLevelIs { level } => format!("this Class is level {level}"),
            C::ClassLevelAtLeast { level } => format!("this Class is level {level} or greater"),
            C::CaseSolved => "this Case is solved".into(),
            C::CaseUnsolved => "this Case isn't solved".into(),
            C::SelfAttackedThisTurn => "~ attacked this turn".into(),
            C::SelfDidntAttackThisTurn => "~ didn't attack this turn".into(),
            C::TrainingGreaterAttacker => {
                "another creature with greater power is attacking too".into()
            }
            C::CreaturesAttackedCountThisTurn { min } => {
                format!("you attacked with {min} or more creatures this turn")
            }
            C::TotalPowerControlled { min } => {
                format!("creatures you control have total power {min} or greater")
            }
            C::ColorsAmongControlledPermanents { min } => {
                format!("there are {min} or more colors among permanents you control")
            }
            C::SpellsCastThisTurnAtLeast {
                min,
                filter,
                another,
            } => {
                let what = some(*min, filter.as_deref(), "spell");
                let what = match another {
                    true => format!("another {}", what.trim_start_matches("a ")),
                    false => what,
                };
                format!("you've cast {what} this turn")
            }
            C::NthMatchingSpellThisTurn { ordinal, filter } => {
                let what = filter
                    .as_ref()
                    .map_or("spell".into(), |f| self.kind(f, false));
                format!("it's {what} number {ordinal} you cast each turn")
            }
            C::SelfInZone { zone: z } => format!("~ is in your {}", zone(*z)),
            C::SpellsCastLastTurn { mode, count } => match mode {
                SpellsLastTurnMode::None => "no spells were cast last turn".into(),
                SpellsLastTurnMode::SinglePlayerAtLeast => {
                    format!("a player cast {count} or more spells last turn")
                }
            },
            C::OpponentPoisonAtLeast { min } => {
                format!("an opponent has {min} or more poison counters")
            }
            C::NonlandEnteredThisTurn { min } => {
                let what = "nonland permanents entered under your control this turn";
                format!("{min} or more {what}")
            }
            C::VoidThisTurn => {
                "a nonland permanent left the battlefield this turn or a spell was warped this turn"
                    .into()
            }
            C::CardsDrawnThisTurnAtLeast { min } => {
                format!("you've drawn {min} or more cards this turn")
            }
            C::AttackingTotalPowerAtLeast { min } => {
                format!("the attacking creatures have total power {min} or greater this combat")
            }
            C::AttackingYouCount { op: o, n } => {
                let n = op(*o, &n.to_string());
                format!("{n} creatures are attacking you or permanents you control")
            }
            C::EventMinAttackersToYouOrPlaneswalkers { min } => {
                format!("{min} or more creatures are attacking you or planeswalkers you control")
            }
            C::FirstCombatPhaseOfTurn => "it's the first combat phase of the turn".into(),
            C::EventPlayerHandCount { op: o, count } => {
                format!(
                    "that player has {} cards in hand",
                    op(*o, &count.to_string())
                )
            }
            C::CardLeftYourGraveyardThisTurn => "a card left your graveyard this turn".into(),
            C::CommittedCrimeThisTurn => "you've committed a crime this turn".into(),
            C::AnchorWordChosen { word } => format!("{word} was chosen"),
            C::YouWereAttackedThisCombat => "you're being attacked".into(),
            C::NoSpellCastFromHandThisTurn => {
                "you haven't cast a spell from your hand this turn".into()
            }
            C::NoSpellCastThisTurn => "nobody has cast a spell this turn".into(),
            C::EnteredUnderYourControlThisTurn { filter, min } => {
                let what = some(min.unwrap_or(1), Some(filter), "permanent");
                format!("{what} entered under your control this turn")
            }
            C::AdditionalCostPaid { .. } => "its additional cost was paid".into(),
            C::NotBeingDeclaredAsAttacker => "it isn't being declared as an attacker".into(),
            C::SelfDealtDamageToOpponentThisTurn => {
                "~ dealt damage to an opponent this turn".into()
            }
            C::DamageDealtToSelfThisTurnAtLeast { min } => {
                format!("you were dealt {min} or more damage this turn")
            }
            C::EventObjectEnteredThisTurn => "it entered this turn".into(),
            C::SelfEnteredThisTurn => "~ entered this turn".into(),
            C::DistinctManaValuesInGraveyardAtLeast { min } => {
                format!("there are {min} or more mana values among cards in your graveyard")
            }
            C::DiscardedCardThisTurn { who } => {
                format!("{} discarded a card this turn", relative(*who))
            }
            C::NoMatchingCardsInHand { filter } => {
                format!("you have no {} in hand", self.kind(filter, true))
            }
            C::SpellWasBargained => "~ was bargained".into(),
            C::TargetsStackSpell { filter } => {
                let what = filter.as_ref().map_or("a spell".into(), |f| one(f));
                format!("it targets {what}")
            }
            C::OpponentCastSpellsAtLeast { n, filter } => {
                format!(
                    "your opponents have cast {} this turn",
                    some(*n, filter.as_deref(), "spell")
                )
            }
            C::EventSpellWasKicked => "that spell was kicked".into(),
            C::EventEnteredOrCastFromGraveyardAny => "it was cast from a graveyard".into(),
            C::EventObjectGreatestPowerAmongAll => "it has the greatest power of all".into(),
            C::EventPlayerControlsMoreThanYou { filter } => {
                format!(
                    "that player controls more {} than you",
                    self.kind(filter, true)
                )
            }
            C::EventPlayerControlsMoreThanEachOther { filter } => {
                let what = self.kind(filter, true);
                format!("that player controls more {what} than each other player")
            }
            C::NoCreaturesAttackedThisTurn => "no creatures attacked this turn".into(),
            C::CastCreatureAndNoncreatureThisTurn => {
                "you've cast both a creature spell and a noncreature spell this turn".into()
            }
            C::YouControlGreatestManaValueFilter { filter } => {
                let what = one(filter);
                format!("you control {what} with the greatest mana value or tied for it")
            }
            C::YourTeamControlsOtherFilter { filter } => {
                format!("you control another {}", self.kind(filter, false))
            }
            C::HasCardsExiledWithSelf => "there are cards exiled with ~".into(),
            C::NoSameNameControlledOrInGraveyard => {
                "you have no other card named ~ on the battlefield or in your graveyard".into()
            }
            C::NotPutOntoBattlefieldByThisAbility | C::DidntPutOntoBattlefieldThisWay => {
                "it wasn't put onto the battlefield this way".into()
            }
            C::AnyAttackedPlayerWithMostLife => {
                "a player being attacked has the most life or is tied for it".into()
            }
            C::PlayerDidntDiscardNonlandThisWay => "no nonland card was discarded this way".into(),
            C::PlayerDiscardedHandThisWay => "a hand was discarded this way".into(),
            C::CreatedTokenThisTurn => "you created a token this turn".into(),
            C::SameNameLandsControlledAtLeast { min } => {
                format!("you control {min} or more lands with the same name")
            }
            C::PlayedLandThisTurn => "you've played a land this turn".into(),
            C::DistinctCardTypesAmongSacrificedAtLeast { min } => {
                format!("there are {min} or more card types among what was sacrificed")
            }
            C::SpellCastFromZone { zone: z } => format!("~ was cast from a {}", zone(*z)),
            C::DidRevealThisWay => "a card was revealed this way".into(),
            C::DidLastOptionalStep => "they did".into(),
            C::SourceExiledThisWay => "~ was exiled this way".into(),
            other => format!("⟦{}⟧{}", name_of(other), rest_of(other, "")),
        }
    }

    fn all_of(&self, of: &[Condition], how: &str) -> String {
        of.iter()
            .map(|c| self.condition(c))
            .collect::<Vec<_>>()
            .join(how)
    }
}

/// "You haven't cast a spell this turn".
fn negated(c: &str) -> String {
    const TURNS: [(&str, &str); 9] = [
        ("there is ", "there isn't "),
        ("you've ", "you haven't "),
        ("you have ", "you don't have "),
        ("you control ", "you don't control "),
        ("it's ", "it's not "),
        ("you're ", "you're not "),
        (" was ", " wasn't "),
        (" is ", " isn't "),
        (" are ", " aren't "),
    ];
    let turn = TURNS.iter().find(|(yes, _)| c.contains(yes));
    match turn {
        Some((yes, no)) if !c.contains(" or ") && !c.contains(" and ") => c.replacen(yes, no, 1),
        _ => format!("it's not true that {c}"),
    }
}

fn died(what: &str, whose: Option<RelativeControl>) -> String {
    let under = match whose {
        None | Some(RelativeControl::All | RelativeControl::Any) => "",
        Some(RelativeControl::You) => " under your control",
        Some(_) => " under your opponents' control",
    };
    format!("the number of {what} that died{under} this turn")
}

fn this_way(kind: CountedThisWayKind) -> String {
    use CountedThisWayKind as K;
    match kind {
        K::DamagePrevented => "of damage prevented this way",
        K::DamageDealtThisWay => "of damage dealt this way",
        K::ExiledFromHand => "exiled from hand this way",
        K::GreatestDiscarded => "of cards discarded by the player who discarded the most",
        K::MilledTotalManaValue => "of mana value milled this way in total",
        K::OpponentsDrewThisWay => "of cards opponents drew this way",
        K::OpponentsDidThisWay => "of opponents who did",
        K::OpponentsDidntThisWay => "of opponents who didn't",
        K::PunisherPaidThisWay => "of players who paid",
        K::PunisherDeclinedThisWay => "of players who didn't pay",
        K::DiscardedHandPlayersThisWay => "of players who discarded their hand this way",
        K::NonlandRevealedThisWay => "of nonland cards revealed this way",
        K::LandCardsPutIntoGraveyardThisWay => "of land cards put into a graveyard this way",
        K::LandCardsMilledThisWay => "of land cards milled this way",
        K::CreaturesDealtDamageThisWay => "of creatures dealt damage this way",
        K::DrawnThisWay => "of cards drawn this way",
        K::ReturnedToHandThisWay => "returned to hand this way",
        K::ConvokedCreaturesCount => "of creatures that convoked it",
        K::ManaPaidJoinForces => "of mana paid this way",
        K::TappedThisWay => "tapped this way",
        K::DestroyedThisWay => "destroyed this way",
        K::SacrificedThisWay => "sacrificed this way",
        K::DiscardedThisWay => "of cards discarded this way",
        K::ExiledThisWay | K::ExiledCardsThisWay => "exiled this way",
        K::MilledThisWay => "of cards milled this way",
        K::RevealedThisWay => "of cards revealed this way",
        K::PutOntoBattlefieldThisWay => "put onto the battlefield this way",
        K::PutIntoGraveyardThisWay => "put into a graveyard this way",
        K::DealtDamageThisWay => "dealt damage this way",
        K::PlayersDealtDamageThisWay => "of players dealt damage this way",
        K::ExcessDamageThisWay => "dealt excess damage this way",
    }
    .into()
}

/// A row of a results table: "10—19", "20", "15+".
pub(super) fn in_a_table(min: i32, max: i32) -> String {
    match (min, max) {
        (i32::MIN, max) => format!("{max} or less"),
        (min, i32::MAX) => format!("{min}+"),
        (min, max) if min == max => min.to_string(),
        (min, max) => format!("{min}—{max}"),
    }
}

/// "A Treasure", as in "mana from a Treasure".
fn source_kind(of: ManaSourceKind) -> &'static str {
    match of {
        ManaSourceKind::Treasure => "a Treasure",
        ManaSourceKind::Artifact => "an artifact",
        ManaSourceKind::Creature => "a creature",
        ManaSourceKind::Cave => "a Cave",
        ManaSourceKind::Desert => "a Desert",
        ManaSourceKind::Snow => "something snow",
    }
}
