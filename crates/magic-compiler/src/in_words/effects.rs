//! What a step does.

use magic_ir::{
    Amount, ColorMask, CompareOp, Condition, CopyModificationSpec, DamageInstead,
    DamagePreventionSpec, DelayedInlineDuration, DelayedTriggerPayload, DesignationKind, DiceKept,
    DigKeepTo, DigRestTo, DigSpec, DoubleOrTripleSpec, DoubleTarget, Duration, EffectOp,
    EffectStep, ExileUntilHitAction, ExileUntilRest, ExileUntilSpec, LibraryPosition,
    LoopPlayersKind, ManaChoiceKind, ManaColor, ManaProduction, ManaSpendingRestriction,
    OptionalMode, PileSide, PlainManaFilter, PlayFromExileDuration, PlayFromExileSpec, PlayerRef,
    PlayerRuleKind, ProtectionColor, PunisherPlayersKind, PunisherSpec, SearchSpec, SelectionMod,
    Selector, StepGate, TimedCombatRestrictionKind, TokenSpec, Zone, ZoneMask,
};

use super::costs::mana;
use super::prevent::About;
use super::things::{a, colors, does, list, name_to_choose, supertypes, types, zone, zones};
use super::values::{in_a_table, round};
use super::{Words, name_of, raw, rest, rest_of};

pub(super) fn until(d: Option<Duration>) -> &'static str {
    match d {
        None => "",
        Some(Duration::EndOfTurn) => " until end of turn",
        Some(Duration::Permanent) => " for good",
        Some(Duration::UntilYourNextTurn) => " until your next turn",
        Some(Duration::UntilEndOfYourNextTurn) => " until the end of your next turn",
        Some(Duration::UntilSourceLeaves) => " for as long as ~ remains on the battlefield",
        Some(Duration::UntilEndOfCombat) => " until end of combat",
        Some(Duration::ForAsLongAsYouControlSelf) => " for as long as you control ~",
        Some(Duration::ForAsLongAsSelfRemainsTapped) => " for as long as ~ remains tapped",
    }
}

fn symbols(m: &[ManaColor]) -> String {
    m.iter().map(|c| format!("{{{c:?}}}")).collect()
}

fn list_of_mana(c: ColorMask) -> String {
    let all = [
        ManaColor::W,
        ManaColor::U,
        ManaColor::B,
        ManaColor::R,
        ManaColor::G,
        ManaColor::C,
    ];
    let has = all
        .into_iter()
        .filter(|m| c.contains(ColorMask::from_mana_color(*m)));
    has.map(|m| format!("{{{m:?}}}"))
        .collect::<Vec<_>>()
        .join(" or ")
}

fn select_of(op: &EffectOp) -> Option<&SelectionMod> {
    match op {
        EffectOp::Destroy { select, .. }
        | EffectOp::Exile { select, .. }
        | EffectOp::Bounce { select }
        | EffectOp::Move { select, .. }
        | EffectOp::CopyPermanent { select, .. }
        | EffectOp::PutCounters { select, .. }
        | EffectOp::Attach { select, .. }
        | EffectOp::PhaseOut { select, .. }
        | EffectOp::Sacrifice { select }
        | EffectOp::Discard { select }
        | EffectOp::Tap { select }
        | EffectOp::Untap { select }
        | EffectOp::TurnFace { select, .. }
        | EffectOp::Reveal { select, .. }
        | EffectOp::GrantPlayFromExile { select, .. } => Some(select),
        _ => None,
    }
}

fn is_player(s: &Selector) -> bool {
    matches!(s, Selector::Player { .. } | Selector::PlayerRef { .. })
}

impl Words<'_> {
    pub(super) fn steps(&self, steps: &[EffectStep]) -> String {
        let mut said = String::new();
        for (i, s) in steps.iter().enumerate() {
            let words = self.step(s);
            // The same question for both is asked once.
            let asks = s.gate.as_ref().map_or(String::new(), |g| self.gate(g));
            let same = i > 0 && s.gate.is_some() && steps[i - 1].gate == s.gate;
            match words.strip_prefix(&*asks).filter(|_| same) {
                Some(words) => said = format!("{}, and {words}", said.trim_end_matches('.')),
                None if i > 0 => said += &format!(" {words}"),
                None => said = words,
            }
        }
        said
    }

    /// Whether it's a player this points at, also as a target.
    fn is_who(&self, s: &Selector) -> bool {
        let Selector::Target { index } = s else {
            return is_player(s);
        };
        let targets = self.targets.borrow();
        let kind = targets.get(usize::from(*index)).map(|t| t.kind);
        kind == Some(magic_ir::TargetKind::Player)
    }

    fn step(&self, s: &EffectStep) -> String {
        let gate = s.gate.as_ref().map_or(String::new(), |g| self.gate(g));
        let actor = s.actor.as_ref().map(|p| self.player(p));
        let with_count = |select: &SelectionMod| {
            let mut select = select.clone();
            let counted = matches!(s.op, EffectOp::Move { .. } | EffectOp::Exile { .. })
                && matches!(s.subject, Selector::All { .. });
            if counted && select.choice_count.is_none() {
                select.choice_count.clone_from(&s.amount);
            }
            select
        };
        let mut it = match select_of(&s.op) {
            // Who it is decides, and they're named by the verb.
            Some(select) if self.is_who(&s.subject) => self.picked(&Selector::None, select),
            Some(select) => self.picked(&s.subject, &with_count(select)),
            None => self.selector(&s.subject),
        };
        let who = match (&actor, self.is_who(&s.subject)) {
            (_, true) if select_of(&s.op).is_some() => self.selector(&s.subject),
            (_, true) => it.clone(),
            (Some(p), false) => p.clone(),
            (None, false) => "you".into(),
        };
        let mut words = self.verb(s, &who, &mut it);
        // Somebody else than "you" does it, and the sentence doesn't say so.
        if let Some(p) = actor.filter(|p| p != "you" && !words.contains(p.as_str())) {
            words = format!("{words} ⟨done by {p}⟩");
        }
        if let Some(name) = &s.bind_as {
            self.bound.borrow_mut().push((name.clone(), it));
        }
        if let Some(o) = &s.optional {
            let chooser = self.player(&o.chooser);
            let price = self.costs(&o.cost);
            let payment = matches!(s.op, EffectOp::PayCost);
            words = match (o.mode, o.cost.is_empty()) {
                (OptionalMode::DoIfPaid, true) => format!("{chooser} may {words}"),
                (OptionalMode::DoIfPaid, false) if payment => format!("{chooser} may {price}"),
                (OptionalMode::DoIfPaid, false) => {
                    format!("{chooser} may {price}. if they do, {words}")
                }
                (OptionalMode::DoUnlessPaid, _) => {
                    format!("{words} unless {}", does(&chooser, &price))
                }
            };
        }
        if s.do_this_once_per_turn {
            words += ". do this only once each turn";
        }
        if let Some(r) = &s.reflexive_trigger {
            let before = self.targets.replace(r.targets.clone());
            let aimed = self.aimed.replace(0);
            let what = self.does_it(&r.effect, r.modal.as_deref()) + &self.left_over_targets();
            self.targets.replace(before);
            self.aimed.set(aimed);
            let kind = r
                .event_filter
                .map_or("when you do".into(), |f| format!("when ⟨{}⟩", name_of(&f)));
            let of = r.object_filter.as_ref();
            let of = of.map_or(String::new(), |f| format!(" ⟨{}⟩", self.kind(f, false)));
            words += &format!(". {kind}{of}, {what}");
            words += &rest(&**r, "targets effect modal text event_filter object_filter");
        }
        words += &self.unsaid_amount(s, &words);
        let words = words.trim().trim_end_matches('.');
        format!("{gate}{words}.")
    }

    /// The amount of a step, when its sentence doesn't have it.
    fn unsaid_amount(&self, s: &EffectStep, words: &str) -> String {
        let Some(n) = s.amount.as_deref() else {
            return String::new();
        };
        let energy = matches!(s.op, EffectOp::GainEnergy) && words.contains("{E}");
        let known = energy || matches!(n, Amount::Const { n: 0 | 1 });
        // "4 life for each creature": the number and what it's times.
        let (much, each) = match n {
            Amount::Mul { factor, of } => (factor.to_string(), self.each(of)),
            n => (String::new(), self.each(n)),
        };
        let aimed = self.aimed.get();
        let whole = self.amount(n);
        self.aimed.set(aimed);
        // A target is written differently the second time.
        let bare = |s: &str| super::lost::without_notes(s).replace("that one", "");
        let in_parts =
            each.is_some_and(|e| words.contains(&*much) && bare(words).contains(&bare(&e)));
        match known || in_parts || bare(words).contains(&bare(&whole)) {
            true => String::new(),
            false => format!(" ⟦amount: {whole}⟧"),
        }
    }

    fn gate(&self, g: &StepGate) -> String {
        let did = |yes: &Option<u16>, no: &Option<u16>, c: Option<String>| {
            let mut all = Vec::new();
            all.extend(yes.map(|i| format!("they did⟨step {}⟩", i + 1)));
            all.extend(no.map(|i| format!("they didn't⟨step {}⟩", i + 1)));
            all.extend(c);
            format!("if {}, ", all.join(" and "))
        };
        match g {
            StepGate::IfPrecedingAccepted { step_index: i } => did(&Some(*i), &None, None),
            StepGate::IfPrecedingDeclined { step_index: i } => did(&None, &Some(*i), None),
            StepGate::Condition { condition } => did(&None, &None, Some(self.condition(condition))),
            StepGate::Combined {
                if_preceding_accepted,
                if_preceding_declined,
                condition,
            } => {
                let c = condition.as_ref().map(|c| self.condition(c));
                did(if_preceding_accepted, if_preceding_declined, c)
            }
        }
    }

    /// The sentence. `it` is what the step is about, for whoever says "it" later.
    fn verb(&self, s: &EffectStep, who: &str, it: &mut String) -> String {
        let n = s.amount.as_deref();
        let extra = |said: &str| rest_of(&s.op, said);
        let cards = || self.some(n, "card", "cards");
        let mark = |on: bool, words: &str| if on { words.to_string() } else { String::new() };
        match &s.op {
            EffectOp::Destroy {
                cant_be_regenerated,
                ..
            } => {
                let mut out = format!("destroy {it}");
                if *cant_be_regenerated {
                    out += ". it can't be regenerated";
                }
                out
            }
            EffectOp::Exile {
                duration,
                until_source_leaves,
                face_down,
                exile_with_counters,
                look_only,
                ..
            } => {
                let mut out = does(who, &format!("exile {it}"));
                if matches!(s.subject, Selector::LibraryTop { .. }) && n.is_some() {
                    out = does(who, &format!("exile {}", self.top(&s.subject, n)));
                }
                out += &mark(*face_down, " face down");
                out += &mark(*look_only, " ⟨you may look at it⟩");
                out += &mark(*until_source_leaves, " until ~ leaves the battlefield");
                out += until(*duration);
                if let Some((c, k)) = exile_with_counters {
                    out += &format!(" with {k} {} counters on it", self.counter_name(*c));
                }
                out + &extra(
                    "select duration until_source_leaves face_down exile_with_counters \
            look_only",
                )
            }
            EffectOp::Bounce { .. } => does(who, &format!("return {it} to its owner's hand")),
            EffectOp::Move { .. } => self.moves(s, who, it),
            EffectOp::Draw {
                up_to,
                reveal_drawn,
            } => {
                let up_to = mark(*up_to, "up to ");
                let reveal = mark(*reveal_drawn, " and reveal it");
                if *reveal_drawn {
                    *it = "the drawn card".into();
                }
                does(who, &format!("draw {up_to}{}{reveal}", cards()))
            }
            EffectOp::Scry => does(who, &format!("scry {}", self.n(n))),
            EffectOp::Surveil => does(who, &format!("surveil {}", self.n(n))),
            EffectOp::Fateseal => does(who, &format!("fateseal {}", self.n(n))),
            EffectOp::LookAndReorder { may_shuffle } => {
                let shuffle = mark(*may_shuffle, ". you may shuffle");
                let whose = if who == "you" {
                    "your".into()
                } else {
                    format!("{who}'s")
                };
                format!(
                    "look at the top {} of {whose} library, then put them back in any order{shuffle}",
                    cards()
                )
            }
            EffectOp::Investigate => does(who, "investigate") + &self.times(n),
            EffectOp::Mill => {
                *it = "the milled cards".into();
                does(who, &format!("mill {}", cards()))
            }
            EffectOp::Damage { .. } => self.damage(s, it),
            EffectOp::GainLife {
                set_life_total: true,
            } => {
                format!("{who}'s life total becomes {}", self.n(n))
            }
            EffectOp::GainLife { .. } => does(who, &self.life("gain", n)),
            EffectOp::LoseLife => does(who, &self.life("lose", n)),
            EffectOp::CreateToken { .. } => self.creates(s, who, it),
            EffectOp::CopyPermanent {
                tapped,
                tapped_and_attacking,
                not_legendary,
                copy_mod,
                except_pt,
                ..
            } => {
                let one = "token that's a copy of";
                let count = self.some(n, one, "tokens that are copies of");
                let mut out = does(who, &format!("create {count} {it}"));
                out += &mark(*tapped, " tapped");
                out += &mark(*tapped_and_attacking, " tapped and attacking");
                out += &mark(*not_legendary, ", except it isn't legendary");
                if let Some((p, t)) = except_pt {
                    out += &format!(", except it's {p}/{t}");
                }
                if let Some(m) = copy_mod {
                    out += &self.except(m);
                }
                *it = format!("the token copy of {it}");
                out + &extra("select tapped tapped_and_attacking not_legendary copy_mod except_pt")
            }
            EffectOp::CopySpell {
                count,
                may_choose_new_targets,
                ..
            } => {
                let times = count
                    .as_ref()
                    .map_or(String::new(), |c| format!(" {} times", self.amount(c)));
                let times = if times.is_empty() {
                    self.times(n)
                } else {
                    times
                };
                let new = mark(
                    *may_choose_new_targets,
                    ". you may choose new targets for the copy",
                );
                format!("copy {it}{times}{new}") + &extra("count may_choose_new_targets")
            }
            EffectOp::PutCounters {
                counter,
                multi_counters,
                divided,
                copy_counters_from,
                ..
            } => {
                let mut what = Vec::new();
                if let Some(c) = counter {
                    let kind = self.counter_name(*c);
                    let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
                    what.push(self.some(n, &one, &many));
                }
                for (c, k) in multi_counters {
                    let kind = self.counter_name(*c);
                    let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
                    what.push(self.some(Some(k), &one, &many));
                }
                if let Some(from) = copy_counters_from {
                    what.push(format!("the same counters as {} has", self.selector(from)));
                }
                let what = match (what.is_empty(), divided) {
                    (true, _) => format!("{} ⟦which?⟧ counters", self.n(n)),
                    (false, false) => format!("put {} on {it}", what.join(" and ")),
                    (false, true) => format!("distribute {} among {it}", what.join(" and ")),
                };
                does(who, &what)
                    + &extra("counter multi_counters select divided copy_counters_from")
            }
            EffectOp::RemoveCounters {
                counter,
                up_to,
                among,
                ..
            } => {
                let kind = counter.map_or(String::new(), |c| self.counter_name(c));
                let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
                let n = match n {
                    Some(Amount::AnyNumber) => format!("any number of {many}"),
                    Some(Amount::Const { n: 99.. }) => format!("all {many}"),
                    n => self.some(n, one.trim(), many.trim()),
                };
                let up_to = mark(*up_to, "up to ");
                let among = mark(*among, "among ");
                format!("remove {up_to}{n} from {among}{it}") + &extra("counter up_to among")
            }
            EffectOp::MoveCounters {
                counter,
                to_filter,
                spec,
            } => {
                let kind = counter.map_or(String::new(), |c| self.counter_name(c) + " ");
                let from = spec.as_ref().map_or(String::new(), |s| {
                    let kind = self.counter(s.counter);
                    let all = mark(s.all, "all ");
                    format!(" {all}{kind} from {}", self.selector(&s.from))
                        + &rest(s, "from counter all")
                });
                let to = to_filter.as_ref().map(|f| a(&self.kind(f, false)));
                let to = to.unwrap_or_else(|| it.clone());
                format!("move {} {kind}counters{from} onto {to}", self.n(n))
            }
            EffectOp::PutPlayerCounters { counter, lose } => {
                let verb = if *lose { "lose" } else { "get" };
                let kind = counter.name();
                let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
                does(who, &format!("{verb} {}", self.some(n, &one, &many)))
            }
            EffectOp::GainEnergy => match n {
                Some(Amount::Const { n }) => {
                    does(who, &format!("get {}", "{E}".repeat((*n).max(0) as usize)))
                }
                n => does(who, &format!("get {} {{E}}", self.n(n))),
            },
            EffectOp::Search { spec, tapped } => {
                *it = "what was found".into();
                self.searches(spec, n, *tapped, who)
            }
            EffectOp::Pump {
                toughness,
                duration,
                pump_choices,
            } => {
                let size = self.size(n, toughness.as_deref());
                let choices = pump_choices.iter().map(|(p, t)| format!("{p:+}/{t:+}"));
                let choices: Vec<_> = choices.collect();
                let size = if choices.is_empty() {
                    size
                } else {
                    choices.join(" or ")
                };
                format!("{} {size}{}", gets(it, "get"), until(*duration))
            }
            EffectOp::Grant { .. } => self.grants(s, it),
            EffectOp::Animate { .. } => self.becomes(&s.op, it),
            EffectOp::Attach { attach_object, .. } => {
                let what = attach_object
                    .as_ref()
                    .map_or("~".into(), |o| self.selector(o));
                format!("attach {what} to {it}") + &extra("attach_object select")
            }
            EffectOp::SwitchPt { duration } => {
                format!("switch {it}'s power and toughness{}", until(*duration))
            }
            EffectOp::CounterSpell {
                unless_pays_generic,
                replacement_zone,
                ..
            } => {
                let mut out = format!("counter {it}");
                if let Some(n) = unless_pays_generic {
                    out += &format!(" unless its controller pays {{{}}}", self.amount(n));
                }
                if let Some(z) = replacement_zone {
                    out += &format!(
                        ". if countered this way, put it into {} instead",
                        name_of(z)
                    );
                }
                out + &extra("unless_pays_generic replacement_zone")
            }
            EffectOp::AddMana {
                production,
                restriction_spec,
                retain_until_eot,
                delayed_rider,
                ..
            } => {
                let mut out = does(who, &format!("add {}", self.mana_made(production, n)));
                if let Some(r) = restriction_spec {
                    out += &format!(". {}", self.only_for(r));
                }
                out += &mark(
                    *retain_until_eot,
                    ". until end of turn, you don't lose this mana",
                );
                if let Some(d) = delayed_rider {
                    out += &format!(". {}", self.later(d));
                }
                out + &extra("production restriction_spec retain_until_eot delayed_rider")
            }
            EffectOp::RetainMana { colors: c } => {
                let c = colors(*c);
                format!(
                    "until end of turn, you don't lose unspent {} mana",
                    list(&c, "or")
                )
            }
            EffectOp::PhaseOut { .. } => format!("{it} phases out") + &extra("select"),
            EffectOp::ExtraTurn => {
                let who = does(who, "take an extra turn after this one");
                format!("{who}{}", self.times(n))
            }
            EffectOp::SkipTurn => does(who, "skip your next turn") + &self.times(n),
            EffectOp::EndTurn {
                active_player_may: true,
            } => "the player whose turn it is may end the turn".into(),
            EffectOp::EndTurn { .. } => "end the turn".into(),
            EffectOp::ExtraCombatPhase { after, then_main } => {
                let after = match after {
                    magic_ir::ExtraPhaseAfter::ThisPhase => "phase",
                    magic_ir::ExtraPhaseAfter::ThisMainPhase => "main phase",
                    magic_ir::ExtraPhaseAfter::ThisCombatPhase => "combat phase",
                };
                let what = match n {
                    None => "is an additional combat phase".into(),
                    Some(n) => format!("are {} additional combat phases", self.amount(n)),
                };
                let main = if *then_main {
                    " followed by an additional main phase"
                } else {
                    ""
                };
                format!("after this {after}, there {what}{main}")
            }
            EffectOp::Sacrifice { .. } if self.is_who(&s.subject) => {
                let what = match n {
                    None | Some(Amount::Const { n: 1 }) => a(it),
                    Some(n) => format!("{} {it}", self.amount(n)),
                };
                does(who, &format!("sacrifice {what}"))
            }
            EffectOp::Sacrifice { select } => match (n, &s.subject) {
                (Some(n), Selector::All { filter }) if select.is_empty() => {
                    let (one, many) = (self.kind(filter, false), self.kind(filter, true));
                    *it = self.some(Some(n), &one, &many);
                    does(who, &format!("sacrifice {it}"))
                }
                (Some(n), _) => {
                    does(who, &format!("sacrifice {it}")) + &format!(" ⟨{}⟩", self.amount(n))
                }
                _ => does(who, &format!("sacrifice {it}")),
            },
            EffectOp::Win { condition } => {
                let c = condition
                    .as_ref()
                    .map(|c| format!(" if {}", self.condition(c)));
                does(who, "win the game") + &c.unwrap_or_default()
            }
            EffectOp::Lose { condition } => {
                let c = condition
                    .as_ref()
                    .map(|c| format!(" if {}", self.condition(c)));
                does(who, "lose the game") + &c.unwrap_or_default()
            }
            EffectOp::DelayedTrigger {
                delayed,
                inline_delayed,
                ..
            } => {
                let mut out = delayed.as_ref().map_or(String::new(), |d| self.later(d));
                if let Some(d) = inline_delayed {
                    out += match d.duration {
                        DelayedInlineDuration::ThisTurn => " ⟨this turn⟩",
                        DelayedInlineDuration::UntilYourNextTurn => " ⟨until your next turn⟩",
                        DelayedInlineDuration::NextCombat => " ⟨in the next combat⟩",
                    };
                    let one = !matches!(s.subject, Selector::None);
                    out += &mark(one, &format!(" ⟨about {it}⟩"));
                }
                out + &extra("delayed inline_delayed")
            }
            EffectOp::CantRegenerate => format!("{it} can't be regenerated this turn"),
            EffectOp::SkipCombatPhase => does(who, "skip your next combat phase"),
            EffectOp::GrantPlayer {
                rules,
                duration,
                extra_land_plays,
                ..
            } => {
                let plays = extra_land_plays.is_some();
                let lands = |r: &&PlayerRuleKind| plays && **r == PlayerRuleKind::ExtraLandPlay;
                let rules = rules.iter().filter(|r| !lands(r));
                let mut what: Vec<String> = rules.map(name_of).collect();
                if let Some(n) = extra_land_plays {
                    what.push(format!("may play {n} additional lands"));
                }
                let when = if duration.is_none() {
                    " this turn"
                } else {
                    until(*duration)
                };
                format!("{who}: {}{when}", what.join(" and "))
                    + &extra("rules duration extra_land_plays")
            }
            EffectOp::GiveRule {
                rule,
                duration,
                about,
                until_theirs,
            } => {
                let about = about.as_ref().map(|about| self.selector(about));
                let about = about.map_or(String::new(), |about| format!(" (about {about})"));
                let until = match until_theirs {
                    true => " until the end of their next turn",
                    false => until(Some(*duration)),
                };
                format!("{who}: {}{about}{until}", self.rule(rule))
            }
            EffectOp::Fight { with, .. } => {
                format!("{it} fights {}", self.selector(with)) + &extra("with")
            }
            EffectOp::Discard { select } => {
                let what = match &select.filter {
                    None => cards(),
                    Some(f) => self.some(
                        n,
                        &self.kind_of(f, false, "card"),
                        &self.kind_of(f, true, "card"),
                    ),
                };
                let up_to = mark(select.up_to, "up to ");
                let random = mark(select.at_random, " at random");
                *it = "the discarded card".into();
                does(who, &format!("discard {up_to}{what}{random}"))
                    + &rest(select, "filter up_to at_random")
            }
            EffectOp::DiscardThese => format!("discard {it}"),
            EffectOp::DiscardHand {
                draw_that_many,
                draw_after,
            } => {
                let whose = if who == "you" { "your" } else { "their" };
                let mut out = does(who, &format!("discard {whose} hand"));
                out += &mark(*draw_that_many, ", then draw that many cards");
                if let Some(n) = draw_after {
                    out += &format!(", then draw {}", self.some(Some(n), "card", "cards"));
                }
                out
            }
            EffectOp::Pick { which } => {
                let which = which.iter().map(|one| {
                    let of = one.of.as_ref();
                    let Some(n) = &one.count else {
                        return format!(
                            "all {}",
                            of.map_or("cards".into(), |of| self.kind(of, true))
                        );
                    };
                    let one_of = **n == Amount::Const { n: 1 };
                    let what = of.map_or("card".into(), |of| self.kind_of(of, false, "card"));
                    let up_to = mark(one.up_to, "up to ");
                    match one_of && !one.up_to {
                        true => a(&what),
                        false => format!("{up_to}{} {what}", self.amount(n)),
                    }
                });
                let which = which.collect::<Vec<_>>().join(" and ");
                let out = does(who, &format!("choose {which} from {it}"));
                *it = "the chosen card".into();
                out
            }
            EffectOp::Tap { .. } => does(who, &format!("tap {it}")),
            EffectOp::Untap { .. } => does(who, &format!("untap {it}")),
            EffectOp::TapOrUntap => format!("tap or untap {it}"),
            EffectOp::FreezeUntap { duration } => {
                format!(
                    "{it} doesn't untap during its controller's next untap step{}",
                    until(*duration)
                )
            }
            EffectOp::TurnFace { face_up, .. } => {
                format!("turn {it} face {}", if *face_up { "up" } else { "down" })
            }
            EffectOp::Dig { spec, look_only } => self.digs(spec, *look_only, s, who, it),
            EffectOp::ExileUntil { spec } => self.exiles_until(spec, it),
            EffectOp::ChooseToKeep { keep } => {
                let which = keep.which.iter().map(|one| {
                    let what = one.of.as_ref().map(|of| self.kind(of, false));
                    let what = what.unwrap_or_else(|| "one".into());
                    let n = one.count.as_ref().map(|n| self.amount(n));
                    match (n, one.up_to) {
                        (None, _) => format!("any number ({what})"),
                        (Some(n), true) => format!("up to {n} ({what})"),
                        (Some(n), false) => format!("{n} ({what})"),
                    }
                });
                let which: Vec<_> = which.collect();
                let by = match &keep.chosen_by {
                    magic_ir::WhoKeeps::Themselves => "chosen by them".to_string(),
                    magic_ir::WhoKeeps::You => "chosen by you".to_string(),
                    magic_ir::WhoKeeps::YouIf { condition } => {
                        format!("chosen by you if {}", self.condition(condition))
                    }
                    magic_ir::WhoKeeps::Chance => "at random".to_string(),
                };
                let mut out = format!(
                    "{who}: of all {}, keep {}, {by}",
                    self.kind(&keep.from, true),
                    which.join(" and ")
                );
                if let Some(n) = &keep.total_power {
                    out += &format!(", with total power {} or less", self.amount(n));
                }
                if keep.apart {
                    out += ", each another one";
                }
                if keep.you_first {
                    out += ", starting with you";
                }
                let rest = match &keep.rest {
                    Some(rest) => format!("all other {}", self.kind(rest, true)),
                    None => "the rest".into(),
                };
                *it = "what's kept".into();
                if let Some(name) = &s.bind_as {
                    let other = format!("{name}{}", magic_ir::OTHER_PILE);
                    self.bound.borrow_mut().push((other, rest));
                }
                out
            }
            EffectOp::PileSplit { spec } => {
                let who = |side: &PileSide| match side {
                    PileSide::You => "you".to_string(),
                    PileSide::Opponent => "an opponent of your choice".to_string(),
                    PileSide::Player { player } => self.player(player),
                };
                let how = if spec.face_down {
                    "a face-down pile and a face-up pile"
                } else {
                    "two piles"
                };
                let [maker, chooser] = [&spec.maker, &spec.chooser].map(who);
                let split = match spec.of {
                    Some(n) => does(&maker, &format!("choose {n} of {it}")),
                    None => does(&maker, &format!("separate {it} into {how}")),
                };
                let picks = match chooser.as_str() {
                    _ if spec.of.is_some() => String::new(),
                    "you" => "you choose one of them".to_string(),
                    who => does(who, "choose one of them"),
                };
                *it = "the chosen pile".into();
                if let Some(name) = &s.bind_as {
                    let other = format!("{name}{}", magic_ir::OTHER_PILE);
                    self.bound
                        .borrow_mut()
                        .push((other, "the other pile".into()));
                }
                match picks.as_str() {
                    "" => split,
                    _ => format!("{split}, and {picks}"),
                }
            }
            EffectOp::GrantPlayFromExile { spec, .. } => {
                self.may_play(spec, who, it) + &extra("spec select")
            }
            EffectOp::CopyCards { select } => {
                let one = match (&select.choice_count, select.at_random) {
                    (_, true) => " ⟨one at random⟩",
                    (Some(_), _) => " ⟨one of your choice⟩",
                    (None, _) => "",
                };
                let kind = select.filter.as_deref();
                let kind = kind.map_or(String::new(), |f| format!(" ⟨{}⟩", self.kind(f, true)));
                format!("make copies of {it}{kind}{one}, to cast") + &extra("select")
            }
            EffectOp::EmpowerJace => {
                format!(
                    "{who} empower Jace {}",
                    n.map_or("1".into(), |n| self.amount(n))
                ) + &extra("amount")
            }
            EffectOp::Harness => format!("harness {it}") + &extra(""),
            EffectOp::CastFree {
                spec,
                cast_any_number_from_exiled,
            } => {
                let Some(c) = spec else {
                    return format!("cast {it} without paying its mana cost") + &extra("");
                };
                let mut out = "cast ".to_string();
                if *cast_any_number_from_exiled {
                    out += "any number of ";
                }
                let most = c.up_to_count.filter(|k| *k > 1);
                if most == Some(u16::MAX) {
                    out += "any number of ";
                } else if let Some(k) = most {
                    out += &format!("up to {k} ");
                }
                out += &match &c.filter {
                    None => it.clone(),
                    Some(f) => {
                        // A spell is never a land.
                        let mut f = (**f).clone();
                        f.types_none -= magic_ir::CardTypeMask::LAND;
                        let what = self.kind_of(&f, most.is_some(), "spell");
                        let what = what.replace(" card ", " spell ");
                        let what = if most.is_some() { what } else { a(&what) };
                        format!("{what} ⟨from {it}⟩")
                    }
                };
                out += &mark(c.exiled_with_self, " from among cards exiled with ~");
                out += &mark(c.play, " ⟨or play it, as a land⟩");
                out += &mark(c.without_paying_mana_cost, " without paying its mana cost");
                out += &mark(
                    c.pay_life_equal_mana_value,
                    " by paying life equal to its mana value",
                );
                out += &mark(c.transformed, " transformed");
                if let Some(m) = &c.alternative_mana_cost {
                    out += &format!(" by paying {}", mana(m));
                }
                if !c.plus.is_empty() {
                    out += &format!(" and {}", self.costs(&c.plus));
                }
                if let Some(n) = &c.total_max_mv {
                    out += &format!(" with total mana value {} or less", self.amount(n));
                }
                let gone = ". if it would be put into a graveyard, exile it instead";
                out += &mark(c.exile_if_put_into_graveyard, gone);
                let any = ", and mana of any type can be spent to cast it";
                out += &mark(c.spend_mana_as_any_color, any);
                // Whoever it is can say no (`effects/cast_now.rs`).
                format!("{who} may {out}")
            }
            EffectOp::Goad {
                duration: None | Some(Duration::UntilYourNextTurn),
            } => {
                format!("goad {it}")
            }
            EffectOp::Goad { duration } => format!("goad {it}{}", until(*duration)),
            EffectOp::CantBeCountered => format!("{it} can't be countered"),
            EffectOp::EntersWith { with } => {
                let with: Vec<_> = with.iter().map(|w| self.with_counters(w)).collect();
                format!("{it} enters {}", with.join(" and "))
            }
            EffectOp::GainControl { duration, untap } => {
                let mut out = format!("{} control of {it}{}", gets(who, "gain"), until(*duration));
                out += &mark(*untap, ". untap it");
                out
            }
            EffectOp::Reveal {
                look_only, select, ..
            } => {
                let verb = if *look_only { "look at" } else { "reveal" };
                let top = matches!(s.subject, Selector::LibraryTop { .. });
                let what = if top {
                    self.top(&s.subject, n)
                } else {
                    it.clone()
                };
                let n = match n {
                    Some(n) if !top && select.choice_count.is_none() => {
                        format!("{} of ", self.amount(n))
                    }
                    _ => String::new(),
                };
                let said = does(who, &format!("{verb} {n}{what}"));
                *it = what;
                said + &extra("select look_only")
            }
            EffectOp::PreventDamage { spec } => self.prevents(spec, n, it),
            EffectOp::ReplaceForNow {
                replacement,
                duration,
                once,
            } => {
                let long = match (once, until(duration.as_ref().copied())) {
                    (true, _) => " the next time this turn",
                    (false, "") => " this turn",
                    (false, long) => long,
                };
                format!("⟨{}⟩ {}", long.trim(), self.replacement(replacement))
            }
            EffectOp::MayPlayThisTurn { permission } => {
                format!("until end of turn, {}", self.body(permission))
            }
            EffectOp::ExileInsteadOfDying { duration } => {
                let when = duration.filter(|d| *d != Duration::EndOfTurn);
                let when = if when.is_none() {
                    " this turn"
                } else {
                    until(when)
                };
                format!("if {it} would die{when}, exile it instead")
            }
            EffectOp::CombatRestriction { spec, duration, .. } => {
                let mut out = it.clone();
                if let Some(r) = spec {
                    out += match r.kind {
                        TimedCombatRestrictionKind::CantBlock => " can't block",
                        TimedCombatRestrictionKind::CantBeBlocked => " can't be blocked",
                        TimedCombatRestrictionKind::CantAttack => " can't attack",
                        TimedCombatRestrictionKind::CantAttackOrBlock => " can't attack or block",
                    };
                    if let Some(e) = &r.except_by {
                        out += &format!(" except by{}", rest(e, ""));
                    }
                }
                let when = match duration {
                    None => " this turn",
                    d => until(*d),
                };
                out + when + &extra("spec duration")
            }
            EffectOp::BecomeCopy {
                copy_source,
                duration,
                copy_mod,
            } => {
                let mut out = format!("{it} becomes a copy of {}", self.selector(copy_source));
                out += until(*duration);
                if let Some(m) = copy_mod {
                    out += &self.except(m);
                }
                out
            }
            EffectOp::Amass { subtype } => {
                let kind = subtype.map_or(String::new(), |t| format!("{} ", self.subtype(t)));
                does(who, &format!("amass {kind}{}", self.n(n)))
            }
            EffectOp::Incubate { count } => {
                let times = count.as_ref().map(|c| format!(" {} times", self.amount(c)));
                does(who, &format!("incubate {}", self.n(n))) + &times.unwrap_or_default()
            }
            EffectOp::Suspect { unsuspect } => {
                let verb = if *unsuspect {
                    "is no longer suspected"
                } else {
                    "becomes suspected"
                };
                format!("{it} {verb}")
            }
            EffectOp::Vote { spec } => {
                let secretly = if spec.secret { "secretly " } else { "" };
                let what = match &spec.between {
                    magic_ir::VoteBetween::Words { words } => words.join(" or "),
                    magic_ir::VoteBetween::Objects { filter, up_to } => {
                        let up_to = if *up_to { "up to " } else { "" };
                        format!("{up_to}one {}", self.kind(filter, false))
                    }
                    magic_ir::VoteBetween::Players { another: true } => "another player".into(),
                    magic_ir::VoteBetween::Players { another: false } => "a player".into(),
                };
                format!("each player {secretly}votes for {what}")
            }
            EffectOp::FlipCoin { until_lose } => {
                let coins = match &s.amount {
                    Some(n) => format!("flip {} coins", self.amount(n)),
                    None => "flip a coin".into(),
                };
                does(who, &coins) + &mark(*until_lose, " until you lose a flip")
            }
            EffectOp::RollDie {
                sides,
                keep,
                bonus,
                table,
            } => {
                let dice = match &s.amount {
                    Some(n) => format!("roll {} d{sides}", self.amount(n)),
                    None => format!("roll a d{sides}"),
                };
                let mut out = does(who, &dice);
                let highest = *keep == DiceKept::Highest;
                out += &mark(highest, " and ignore all but the highest roll");
                if let Some(b) = bonus {
                    out += &format!(" and add {}", self.amount(b));
                }
                for row in table {
                    let what = self.steps(&row.effect);
                    out += &format!(" | {}: {what}", in_a_table(row.min, row.max));
                }
                out
            }
            EffectOp::CreateEmblem { abilities } => self.emblem(abilities, who),
            EffectOp::DoubleOrTriple { spec } => self.doubles(spec, it),
            EffectOp::ChooseDesignation { kind } => {
                let what = match kind {
                    DesignationKind::CardName { of } => name_to_choose(*of),
                    DesignationKind::Number { min: 1.. } => "a number greater than 0".into(),
                    _ => a(&name_of(kind)),
                };
                does(who, &format!("choose {what}"))
            }
            EffectOp::SetClassLevel { level } => format!("this Class becomes level {level}"),
            EffectOp::ForEachPlayerLoop {
                players,
                steps,
                each_chooses,
                own_targets,
                until_one_does,
                ..
            } => {
                let each = match players {
                    LoopPlayersKind::EachOpponent => "each opponent",
                    LoopPlayersKind::EachPlayer => "each player",
                    LoopPlayersKind::EachOtherPlayer => "each other player",
                    LoopPlayersKind::TurnOrderStartingWithYou => "each player, starting with you",
                    LoopPlayersKind::TurnOrderStartingWithNextOpponent => {
                        "each player, starting with the next opponent"
                    }
                    LoopPlayersKind::ChooseOpponent => "an opponent of your choice",
                    LoopPlayersKind::ChooseRandomOpponent => "an opponent chosen at random",
                    LoopPlayersKind::Voters { n: 0 } => "for each vote for the first, its voter",
                    LoopPlayersKind::Voters { .. } => "for each vote for the other, its voter",
                    LoopPlayersKind::WhoDid { did, opponents } => match (did, opponents) {
                        (true, false) => "each player who did",
                        (false, false) => "each player who didn't",
                        (true, true) => "each opponent who did",
                        (false, true) => "each opponent who didn't",
                    },
                    LoopPlayersKind::WithoutVotes => "each player without votes",
                    LoopPlayersKind::Subject => "each of those players",
                    LoopPlayersKind::OpponentsVoted { alike: true } => {
                        "each opponent who voted as you did"
                    }
                    LoopPlayersKind::OpponentsVoted { alike: false } => {
                        "each opponent who voted for something else"
                    }
                };
                let each = match &s.op {
                    EffectOp::ForEachPlayerLoop {
                        exclude_event_player: true,
                        ..
                    } => each.replace("each ", "each other "),
                    _ => each.to_string(),
                };
                if let Some(c) = each_chooses {
                    let up_to = mark(c.may, "up to one ");
                    let what = a(&self.kind(&c.filter, false));
                    let who = if c.you_choose {
                        "you choose"
                    } else {
                        "that player chooses"
                    };
                    return format!("for {each}: {who} {up_to}{what}")
                        + &extra("players each_chooses");
                }
                if steps.is_empty() {
                    return each
                        .replace(" of your choice", "")
                        .replacen("an ", "choose an ", 1);
                }
                let out = match own_targets[..] {
                    [] => format!("for {each}: "),
                    _ => format!("for {each}, with those that are theirs: "),
                };
                out + &mark(*until_one_does, "⟨until one does⟩ ")
                    + &self.steps(steps)
                    + &extra(
                        "players steps each_chooses exclude_event_player own_targets until_one_does",
                    )
            }
            EffectOp::PunisherChoice { spec } => self.unless(spec, who),
            EffectOp::TurnOver { until, exile, .. } => {
                let verb = if *exile { "exile" } else { "reveal" };
                let whose = match &s.subject {
                    Selector::PlayerRef { player } => self.whose(player),
                    other => self.selector(other),
                };
                let many = n.map_or("1".into(), |n| self.amount(n));
                let what = match many.as_str() {
                    "1" => a(&self.kind_of(until, false, "card")),
                    _ => format!("{many} {}", self.kind_of(until, true, "card")),
                };
                *it = "what it stopped at".into();
                format!("{verb} cards from the top of {whose} library until {what} is there")
            }
            EffectOp::AsLongAsItHas { counter } => match counter {
                Some(c) => format!(
                    "what follows lasts for as long as it has a {} counter on it",
                    self.counter_name(*c)
                ),
                None => "(up to here)".into(),
            },
            EffectOp::PutLeft { to } => {
                let to = match to {
                    magic_ir::LeftTo::LibraryBottom { random: true } => {
                        "put on the bottom of the library in a random order"
                    }
                    magic_ir::LeftTo::LibraryBottom { random: false } => {
                        "put on the bottom of the library in any order"
                    }
                    magic_ir::LeftTo::Shuffled => "shuffled into the library",
                    magic_ir::LeftTo::Graveyard => "put into the graveyard",
                    magic_ir::LeftTo::Hand => "put into the hand",
                    magic_ir::LeftTo::Exile => "exiled",
                };
                format!("the cards still there are {to}")
            }
            EffectOp::ResolvesAnyway => "even without a legal target".into(),
            EffectOp::Exchange { spec } => {
                let one = self.selector(&s.subject);
                let other = spec.second.as_ref().map(|o| self.selector(o));
                let both = other.map_or(one.clone(), |other| format!("{one} and {other}"));
                let what = match spec.kind {
                    magic_ir::ExchangeKind::Control => "control",
                    magic_ir::ExchangeKind::LifeTotals => "life totals",
                    magic_ir::ExchangeKind::LifeAndPower => "life total and power",
                    magic_ir::ExchangeKind::LifeAndToughness => "life total and toughness",
                    magic_ir::ExchangeKind::SwapAllControlledCreatures => "all their creatures",
                };
                format!("exchange {what} of {both}")
            }
            EffectOp::VillainousChoice {
                options, faced: 0, ..
            } => {
                let [one, other] = options.each_ref().map(|o| self.steps(o));
                does(who, &format!("choose: {one}, or {other}"))
            }
            EffectOp::RepeatSequence { steps, times } => {
                let steps = self.steps(steps);
                match times {
                    Some(n) => format!("do this {} times: {steps}", self.amount(n)),
                    None => format!("this process: {steps}"),
                }
            }
            EffectOp::GiveCards { given } => {
                format!(
                    "{} gains {} until end of turn",
                    self.selector(&s.subject),
                    self.given(given)
                )
            }
            EffectOp::GrantGraveyardCast {
                spec: Some(spec), ..
            } => {
                let when = match spec.until_end_of_next_turn {
                    true => "until the end of your next turn",
                    false => "this turn",
                };
                let mut out = format!("you may cast {it} {when}");
                out += &mark(
                    spec.without_paying_mana_cost,
                    " without paying its mana cost",
                );
                if let Some(c) = &spec.alternative_mana_cost {
                    out += &format!(" by paying {}", mana(c));
                }
                let any = ", and mana of any type can be spent to cast it";
                out += &mark(spec.spend_mana_as_any_color, any);
                let exile = ". if it would be put into a graveyard, exile it instead";
                out += &mark(spec.exile_if_would_enter_graveyard, exile);
                out + &extra("spec")
            }
            EffectOp::RepeatThis { times } => {
                let most = times.as_ref();
                let most = most.map_or(String::new(), |n| {
                    format!(" ({} more times)", self.amount(n))
                });
                format!("repeat this process{most}")
            }
            EffectOp::ConditionalSequence {
                condition,
                then_steps,
                else_steps,
            } => {
                let c = self.condition(condition);
                let mut out = format!("if {c}, {}", self.steps(then_steps));
                if !else_steps.is_empty() {
                    out += &format!(" otherwise, {}", self.steps(else_steps));
                }
                out
            }
            EffectOp::PayCost => String::new(),
            // One word that says it all: "proliferate", "transform it".
            other => {
                let what = name_of(other);
                let made = matches!(
                    other,
                    EffectOp::Manifest | EffectOp::ManifestDread | EffectOp::Cloak
                );
                let n = n.map_or(String::new(), |n| format!(" {}", self.amount(n)));
                let about = if self.is_who(&s.subject) || it.is_empty() {
                    String::new()
                } else {
                    format!(" {it}")
                };
                if made {
                    *it = "the creature it made".into();
                }
                does(who, &format!("{what}{about}{n}")) + &extra("select")
            }
        }
    }

    pub(super) fn n(&self, n: Option<&Amount>) -> String {
        n.map_or("1".into(), |n| self.amount(n))
    }

    fn times(&self, n: Option<&Amount>) -> String {
        match n {
            None | Some(Amount::Const { n: 1 }) => String::new(),
            Some(n) => format!(" {} times", self.amount(n)),
        }
    }

    fn life(&self, verb: &str, n: Option<&Amount>) -> String {
        match n {
            None => format!("{verb} 1 life"),
            Some(n @ (Amount::Const { .. } | Amount::X)) => {
                format!("{verb} {} life", self.amount(n))
            }
            Some(n) => match (self.each(n), n) {
                (Some(each), _) => format!("{verb} 1 life for each {each}"),
                (None, Amount::Mul { factor, of }) if self.each(of).is_some() => {
                    let each = self.each(of).unwrap_or_default();
                    format!("{verb} {factor} life for each {each}")
                }
                _ => format!("{verb} life equal to {}", self.amount(n)),
            },
        }
    }

    /// "The top 3 cards of your library".
    fn top(&self, s: &Selector, n: Option<&Amount>) -> String {
        let whose = match s {
            Selector::LibraryTop { player: Some(p) } => self.whose(p),
            _ => "your".into(),
        };
        match n {
            None | Some(Amount::Const { n: 1 }) => format!("the top card of {whose} library"),
            Some(n) => format!("the top {} cards of {whose} library", self.amount(n)),
        }
    }

    fn moves(&self, s: &EffectStep, who: &str, it: &str) -> String {
        let EffectOp::Move {
            from,
            to,
            tapped,
            under_your_control,
            position,
            from_top,
            random_order,
            may_shuffle,
            entered_transformed,
            enters_tapped_and_attacking,
            with_counters,
            attached_to,
            condition,
            ..
        } = &s.op
        else {
            return raw(&s.op);
        };
        let mark = |on: bool, words: &str| if on { words.to_string() } else { String::new() };
        let n = s.amount.as_deref();
        let it = match (&s.subject, n) {
            (Selector::LibraryTop { .. }, n) => self.top(&s.subject, n),
            (Selector::All { .. }, _) => it.to_string(),
            (_, Some(n)) => format!("{} of {it}", self.amount(n)),
            _ if self.is_who(&s.subject) && it.is_empty() => "cards".into(),
            _ => it.to_string(),
        };
        let from = from.map_or(String::new(), |z| match z {
            Zone::Exile => " from exile".into(),
            Zone::Battlefield => " from the battlefield".into(),
            // The thing says where it is by itself, when it's not one that is known already.
            z if it.contains(&format!(" {}", zone(z))) => String::new(),
            z => format!(" from its owner's {}", zone(z)),
        });
        let to = match (to, position) {
            (None, _) => " ⟦where?⟧".into(),
            (Some(Zone::Battlefield), _) => " onto the battlefield".into(),
            (Some(Zone::Hand), _) => " into its owner's hand".into(),
            (Some(Zone::Graveyard), _) => " into its owner's graveyard".into(),
            (Some(Zone::Exile), _) => " into exile".into(),
            (Some(Zone::Library), None) if *may_shuffle => " into its owner's library".into(),
            (Some(Zone::Library), p) => match (p, from_top) {
                (_, Some(n)) => format!(" into its owner's library number {n} from the top"),
                (Some(LibraryPosition::Top) | None, _) => " on top of its owner's library".into(),
                (Some(LibraryPosition::Bottom), _) => {
                    " on the bottom of its owner's library".into()
                }
                (Some(LibraryPosition::TopOrBottom), _) => {
                    " on the top or bottom of its owner's library".into()
                }
                (Some(LibraryPosition::SecondOrBottom), _) => {
                    " into its owner's library second from the top or on the bottom".into()
                }
            },
            (Some(z), _) => format!(" into {}", zone(*z)),
        };
        let mut out = does(who, &format!("put {it}{from}{to}"));
        out += &mark(*tapped, " tapped");
        out += &mark(*enters_tapped_and_attacking, " tapped and attacking");
        out += &mark(*entered_transformed, " transformed");
        out += &mark(*under_your_control, " under your control");
        out += &mark(*random_order, " in a random order");
        out += &mark(*may_shuffle, ", then shuffle");
        if let Some((c, k)) = with_counters {
            out += &format!(" with {k} {} counters on it", self.counter_name(*c));
        }
        if let Some(to) = attached_to {
            out += &format!(" attached to {}", self.selector(to));
        }
        if let Some(c) = condition {
            out += &format!(" if {}", self.condition(c));
        }
        out + &rest_of(
            &s.op,
            "from to select tapped under_your_control position from_top \
            random_order may_shuffle entered_transformed \
            enters_tapped_and_attacking with_counters attached_to condition",
        )
    }

    fn damage(&self, s: &EffectStep, it: &str) -> String {
        let EffectOp::Damage {
            source,
            also_players,
            divided,
            each_creature_deals,
            cant_be_prevented,
            ..
        } = &s.op
        else {
            return raw(&s.op);
        };
        let from = source.as_ref().map_or("~".into(), |s| self.selector(s));
        let n = match s.amount.as_deref() {
            None => "⟦how much?⟧ damage".into(),
            Some(n @ (Amount::Const { .. } | Amount::X)) => format!("{} damage", self.amount(n)),
            Some(n) => match (self.each(n), n) {
                (Some(each), _) => format!("1 damage for each {each}"),
                (None, Amount::Mul { factor, of }) if self.each(of).is_some() => {
                    format!(
                        "{factor} damage for each {}",
                        self.each(of).unwrap_or_default()
                    )
                }
                _ => format!("damage equal to {}", self.amount(n)),
            },
        };
        let to = it
            .strip_prefix("all ")
            .map_or(it.to_string(), |k| format!("each ⟨of all⟩ {k}"));
        let mut out = match each_creature_deals {
            None => format!("{from} deals {n}"),
            Some(e) => {
                let each = self.kind(&e.filter, false);
                let n = match &e.amount {
                    None => "damage equal to its power".into(),
                    Some(n) => format!("{} damage", self.amount(n)),
                };
                let to = if e.to_controller {
                    " to its controller"
                } else {
                    ""
                };
                format!("each {each} deals {n}{to}")
            }
        };
        if *divided {
            out += " divided as you choose among";
        } else if !to.is_empty() {
            out += " to";
        }
        out += &format!(" {to}");
        if let Some(p) = also_players {
            out += &format!(" and {}", self.players(p));
        }
        if *cant_be_prevented {
            out += " that can't be prevented";
        }
        let said = "source also_players divided each_creature_deals cant_be_prevented";
        out + &rest_of(&s.op, said)
    }

    pub(super) fn token(&self, t: &TokenSpec, sized: bool) -> String {
        let mut out = Vec::new();
        if t.tapped {
            out.push("tapped".to_string());
        }
        if t.legendary && !t.supertypes.contains(magic_ir::SupertypeMask::LEGENDARY) {
            out.push("legendary".into());
        }
        out.extend(supertypes(t.supertypes).into_iter().map(String::from));
        let creature = t.types.contains(magic_ir::CardTypeMask::CREATURE);
        if creature && !sized {
            out.push(format!("{}/{}", t.power, t.toughness));
        }
        let c = colors(t.colors);
        let c = if c.is_empty() && creature {
            vec!["colorless"]
        } else {
            c
        };
        out.push(list(&c, "and"));
        out.extend(t.subtypes.iter().map(|s| self.subtype(*s).to_string()));
        // "A Treasure token" says it all.
        let mut known = magic_ir::NAMED_TOKENS.iter();
        let known =
            !creature && known.any(|(n, _)| t.subtypes.iter().any(|s| self.subtype(*s) == *n));
        if !known {
            out.extend(types(t.types).into_iter().map(String::from));
        }
        out.retain(|w| !w.is_empty());
        out.join(" ")
    }

    fn creates(&self, s: &EffectStep, who: &str, it: &mut String) -> String {
        let EffectOp::CreateToken {
            token,
            dynamic_pt,
            tapped_and_attacking,
            attached_to,
            ..
        } = &s.op
        else {
            return raw(&s.op);
        };
        let Some(t) = token else {
            return raw(&s.op);
        };
        let what = self.token(t, dynamic_pt.is_some());
        let count = self.some(
            s.amount.as_deref(),
            &format!("{what} token"),
            &format!("{what} tokens"),
        );
        let mut out = does(who, &format!("create {count}"));
        if !t.keywords.is_empty() {
            out += &format!(" with {}", self.keyword_names(&t.keywords));
        }
        if !t.quoted_abilities.is_empty() {
            out += &format!(" with {}", self.quoted(&t.quoted_abilities));
        }
        let own_name = t
            .subtypes
            .iter()
            .map(|s| self.subtype(*s))
            .collect::<Vec<_>>()
            .join(" ");
        let name = t.name.trim_end_matches(" Token");
        if !name.is_empty() && !own_name.eq_ignore_ascii_case(name) {
            out += &format!(" named {}", t.name);
        }
        if *tapped_and_attacking {
            out += " that's tapped and attacking";
        }
        if let Some((p, t)) = dynamic_pt {
            out += &format!(", its size is {}/{}", self.amount(p), self.amount(t));
        }
        if let Some(on) = attached_to {
            out += &format!(" attached to {}", self.selector(on));
        }
        *it = format!("the {what} token");
        let said = "token dynamic_pt tapped_and_attacking attached_to";
        out + &rest_of(&s.op, said)
    }

    pub(super) fn except(&self, m: &CopyModificationSpec) -> String {
        let mut is = Vec::new();
        if let Some(n) = m.name.as_ref().or(m.override_name.as_ref()) {
            is.push(format!("its name is {n}"));
        }
        if m.keep_self_name {
            is.push("its name is ~".into());
        }
        if let (Some(p), Some(t)) = (m.power, m.toughness) {
            is.push(format!("it's {p}/{t}"));
        }
        let made = [
            supertypes(m.add_supertypes),
            colors(m.set_colors.unwrap_or_default()),
            types(m.set_types.unwrap_or_default()),
        ];
        let made: Vec<_> = made.into_iter().flatten().collect();
        if !made.is_empty() {
            is.push(format!("it's {}", made.join(" ")));
        }
        let sub = m.set_subtypes.iter().flatten();
        let sub: Vec<_> = sub.map(|s| self.subtype(*s)).collect();
        if !sub.is_empty() {
            is.push(format!("it's {}", sub.join(" ")));
        }
        let mut more: Vec<_> = colors(m.add_colors);
        more.extend(m.add_subtypes.iter().map(|s| self.subtype(*s)));
        more.extend(types(m.add_types));
        if !more.is_empty() {
            is.push(format!(
                "it's {} in addition to its other types",
                more.join(" ")
            ));
        }
        if !m.remove_supertypes.is_empty() {
            is.push(format!(
                "it isn't {}",
                list(&supertypes(m.remove_supertypes), "or")
            ));
        }
        if !m.add_keywords.is_empty() {
            is.push(format!("it has {}", self.keyword_names(&m.add_keywords)));
        }
        if m.no_mana_cost {
            is.push("it has no mana cost".into());
        }
        if !m.added_ability_texts.is_empty() {
            is.push(format!("it has {}", self.quoted(&m.added_ability_texts)));
        }
        if let Some(r) = m.halve_pt {
            is.push(format!("its power and toughness are half, {}", round(r)));
        }
        if m.keep_this_ability {
            is.push("it has this ability".into());
        }
        if let Some((c, n)) = &m.additional_counters {
            let kind = self.counter_name(*c);
            is.push(format!(
                "it enters with {} {kind} counters on it",
                self.amount(n)
            ));
        }
        let left = rest(
            m,
            "name override_name keep_self_name power toughness add_supertypes \
            set_colors set_types set_subtypes add_colors add_subtypes add_types \
            remove_supertypes add_keywords no_mana_cost added_ability_texts \
            halve_pt keep_this_ability additional_counters",
        );
        format!(", except {}{left}", is.join(" and "))
    }

    fn searches(&self, s: &SearchSpec, n: Option<&Amount>, tapped: bool, who: &str) -> String {
        let whose = match &s.searched_player {
            Some(p) => self.whose(p),
            None => "your".into(),
        };
        let place = if s.zones.is_empty() {
            ZoneMask::LIBRARY
        } else {
            s.zones
        };
        let one = s.count == 1;
        let what = self.kind_of(&s.filter, !one, "card");
        let what = match (s.count, s.up_to) {
            (1, false) => a(&what),
            (1, true) => format!("up to one {what}"),
            (99.., _) if n.is_none() => format!("any number of {what}"),
            (99.., _) => format!("up to {} {what}", self.n(n)),
            (n, true) => format!("up to {n} {what}"),
            (n, false) => format!("{n} {what}"),
        };
        let mut out = does(who, &format!("search {whose} {} for {what}", zones(place)));
        for f in &s.and_one {
            out += &format!(" and {}", a(&self.kind_of(f, false, "card")));
        }
        if s.different_names {
            out += " with different names";
        }
        if s.share_land_type {
            out += " that share a land type";
        }
        if s.reveal {
            out += ", reveal it";
        }
        if s.destinations.is_empty() {
            return out;
        }
        let mut to = Vec::new();
        for d in &s.destinations {
            let mut there = match d.zone {
                Zone::Battlefield => "put it onto the battlefield".into(),
                Zone::Hand => "put it into your hand".into(),
                Zone::Library if d.on_top => "put it on top of the library".into(),
                Zone::Library => "put it into the library".into(),
                Zone::Exile => "exile it".into(),
                z => format!("put it into your {}", zone(z)),
            };
            if d.tapped || (tapped && d.zone == Zone::Battlefield) {
                there += " tapped";
            }
            if let Some(h) = &d.attached_to {
                there += &format!(" attached to {}", self.selector(h));
            }
            to.push(there);
        }
        to.dedup();
        if s.cast_free {
            to.push("cast it without paying its mana cost".into());
        }
        // One of them here and one there.
        if to.len() == 2 {
            to[0] = to[0].replacen("put it", "put one", 1);
            to[1] = to[1].replacen("put it", "the other", 1);
        }
        out += &format!(", {}", to.join(" and "));
        out += match s.shuffle_only_if_library {
            true => ". if you searched your library this way, shuffle",
            false => ", then shuffle",
        };
        out + &rest(
            s,
            "filter and_one share_land_type count up_to stated_quality \
            destinations reveal description zones different_names \
            shuffle_only_if_library searched_player cast_free",
        )
    }

    fn grants(&self, s: &EffectStep, it: &str) -> String {
        let EffectOp::Grant {
            keywords,
            remove_keywords,
            cant_have_or_gain,
            duration,
            granted_ability_texts,
            choose_keyword_options,
            protection_color,
            remove_all_abilities,
            can_attack_no_defender,
            must_attack_this_turn,
            must_be_blocked_this_turn,
            must_block_this_turn,
            must_block_self_this_turn,
            cant_block_self_this_turn,
            assigns_no_combat_damage_this_turn,
            ..
        } = &s.op
        else {
            return raw(&s.op);
        };
        let mut out = Vec::new();
        if !keywords.is_empty() {
            out.push(format!(
                "{} {}",
                gets(it, "gain"),
                self.keyword_names(keywords)
            ));
        }
        if !remove_keywords.is_empty() {
            let names = self.keyword_names(remove_keywords);
            let ever = if *cant_have_or_gain {
                " and can't have or gain it"
            } else {
                ""
            };
            out.push(format!("{} {names}{ever}", gets(it, "lose")));
        }
        if !granted_ability_texts.is_empty() {
            out.push(format!(
                "{} {}",
                gets(it, "gain"),
                self.quoted(granted_ability_texts)
            ));
        }
        if !choose_keyword_options.is_empty() {
            let names: Vec<_> = choose_keyword_options
                .iter()
                .map(|k| self.keyword_name(*k))
                .collect();
            out.push(format!(
                "{} your choice of {}",
                gets(it, "gain"),
                names.join(" or ")
            ));
        }
        let marks = [
            (
                *protection_color == Some(ProtectionColor::Asked),
                "gains protection from the color of your choice",
            ),
            (
                *protection_color == Some(ProtectionColor::Chosen),
                "gains protection from the chosen color",
            ),
            (*remove_all_abilities, "loses all abilities"),
            (
                *can_attack_no_defender,
                "can attack as though it didn't have defender",
            ),
            (*must_attack_this_turn, "attacks this turn if able"),
            (
                *must_be_blocked_this_turn,
                "must be blocked this turn if able",
            ),
            (*must_block_this_turn, "blocks this turn if able"),
            (*must_block_self_this_turn, "blocks ~ this turn if able"),
            (*cant_block_self_this_turn, "can't block ~ this turn"),
            (
                *assigns_no_combat_damage_this_turn,
                "assigns no combat damage this turn",
            ),
        ];
        let marks = marks.iter().filter(|(on, _)| *on);
        out.extend(marks.map(|(_, words)| format!("{it} {words}")));
        // "This turn" is said already.
        let only_marks = keywords.is_empty() && granted_ability_texts.is_empty();
        let said = *duration == Some(Duration::EndOfTurn)
            && only_marks
            && out.join("").contains("this turn");
        out.join(" and ")
            + if said { "" } else { until(*duration) }
            + &rest_of(
                &s.op,
                "keywords remove_keywords cant_have_or_gain duration \
            granted_ability_texts choose_keyword_options \
            protection_color remove_all_abilities can_attack_no_defender \
            must_attack_this_turn must_be_blocked_this_turn \
            must_block_this_turn must_block_self_this_turn \
            cant_block_self_this_turn assigns_no_combat_damage_this_turn",
            )
    }

    /// "4/4", or "a creature with power and toughness each equal to its mana value".
    fn becomes(&self, op: &EffectOp, it: &str) -> String {
        let EffectOp::Animate {
            duration,
            add_types,
            set_types,
            remove_types,
            add_subtypes,
            set_subtypes,
            set_colors,
            add_colors,
            add_keywords,
            set_power,
            set_toughness,
            keep_existing_types,
            still_a_land,
            remove_all_abilities,
            granted_ability_texts,
            choose_creature_type,
            choose_basic_land_type,
            choose_color,
            as_it_enters,
            all_creature_types,
        } = op
        else {
            return raw(op);
        };
        let mut is = Vec::new();
        match (set_power, set_toughness) {
            (Some(p), Some(t)) if p == t && !matches!(**p, Amount::Const { .. } | Amount::X) => {
                is.push(format!(
                    "⟨power and toughness each⟩ power and toughness {}",
                    self.amount(p)
                ));
            }
            (Some(p), Some(t)) => is.push(format!("{}/{}", self.amount(p), self.amount(t))),
            (Some(p), None) => is.push(format!("base power {}", self.amount(p))),
            (None, Some(t)) => is.push(format!("base toughness {}", self.amount(t))),
            (None, None) => {}
        }
        if let Some(c) = set_colors {
            let c = colors(*c);
            is.push(if c.is_empty() {
                "colorless".into()
            } else {
                list(&c, "and")
            });
        }
        is.push(list(&colors(*add_colors), "and"));
        for s in set_subtypes.iter().flatten().chain(add_subtypes) {
            is.push(self.subtype(*s).into());
        }
        is.extend(
            types(set_types.unwrap_or_default())
                .into_iter()
                .map(String::from),
        );
        is.extend(types(*add_types).into_iter().map(String::from));
        if *choose_creature_type {
            is.push("the creature type of your choice".into());
        }
        if *all_creature_types {
            is.push("every creature type".into());
        }
        if set_types.is_none() && set_subtypes.as_ref().is_some_and(|s| s.is_empty()) {
            is.push("no creature type".into());
        }
        if *choose_basic_land_type {
            is.push("the basic land type of your choice".into());
        }
        if let Some(c) = choose_color {
            is.push(format!("the color of your choice ⟨{}⟩", name_of(c)));
        }
        is.retain(|w| !w.is_empty());
        let mut out = Vec::new();
        if !is.is_empty() {
            let adds = (!add_types.is_empty() || !add_subtypes.is_empty() || *keep_existing_types)
                && set_types.is_none()
                && set_subtypes.is_none();
            let more = match (adds, still_a_land) {
                (_, true) => ". it's still a land",
                (true, _) => " in addition to its other types",
                _ => "",
            };
            let verb = if *as_it_enters { "is" } else { "becomes" };
            out.push(format!("{it} {verb} {}{more}", is.join(" ")));
        }
        if *remove_all_abilities {
            out.push(format!("{} all abilities", gets(it, "lose")));
        }
        if !remove_types.is_empty() {
            out.push(format!(
                "{it} isn't {}",
                a(&list(&types(*remove_types), "or"))
            ));
        }
        if !add_keywords.is_empty() {
            out.push(format!(
                "{} {}",
                gets(it, "gain"),
                self.keyword_names(add_keywords)
            ));
        }
        if !granted_ability_texts.is_empty() {
            out.push(format!(
                "{} {}",
                gets(it, "gain"),
                self.quoted(granted_ability_texts)
            ));
        }
        out.join(" and ") + until(*duration)
    }

    fn mana_made(&self, p: &ManaProduction, n: Option<&Amount>) -> String {
        // Of what's given in full, the number counts the symbols.
        let given = match p {
            ManaProduction::Fixed { symbols } => symbols.len(),
            ManaProduction::Bundles { options } => options.first().map_or(1, |o| o.len()),
            _ => 1,
        };
        let one = match n {
            None => true,
            Some(Amount::Const { n }) => usize::try_from(*n) == Ok(given),
            _ => false,
        };
        let much = match n {
            Some(n) if self.each(n).is_some() => {
                format!(" for each {}", self.each(n).unwrap_or_default())
            }
            Some(n) if !one => format!(", {} of it", self.amount(n)),
            _ => String::new(),
        };
        let what = match p {
            ManaProduction::Fixed { symbols: s } => symbols(s),
            ManaProduction::Choice { kind, colors: c } => {
                let of: String = match kind {
                    ManaChoiceKind::Any => "any color".into(),
                    ManaChoiceKind::Colors => return list_of_mana(*c) + &much,
                    ManaChoiceKind::CommanderIdentity => {
                        "any color in your commander's color identity".into()
                    }
                    ManaChoiceKind::OpponentLandColors => {
                        "any color that a land an opponent controls could produce".into()
                    }
                    ManaChoiceKind::ChosenColor => "the chosen color".into(),
                    ManaChoiceKind::EventProducedTypes => "any type that land produced".into(),
                    ManaChoiceKind::EventProducedColors => "any color that land produced".into(),
                    ManaChoiceKind::ControlledLandProducedTypes => {
                        "any type that a land you control could produce".into()
                    }
                    ManaChoiceKind::ControlledLandProducedColors => {
                        "any color that a land you control could produce".into()
                    }
                };
                format!("one mana of {of}")
            }
            ManaProduction::Bundles { options } => options
                .iter()
                .map(|o| symbols(o))
                .collect::<Vec<_>>()
                .join(" or "),
            ManaProduction::Combination {
                any_color: true, ..
            } => "mana in any combination of colors".into(),
            ManaProduction::Combination { colors: c, .. } => {
                format!("mana in any combination of {}", list_of_mana(*c))
            }
            ManaProduction::OrChosenColor { colors: c } => {
                format!("{} or one mana of the chosen color", list_of_mana(*c))
            }
            ManaProduction::AnyColorAmong {
                among,
                could_produce,
            } => match could_produce {
                false => format!("one mana of any color among {}", self.kind(among, true)),
                true => format!(
                    "one mana of any color {} could produce",
                    a(&self.kind(among, false))
                ),
            },
            ManaProduction::PerColorControlled => {
                "one mana of each color among permanents you control".into()
            }
            other => raw(other),
        };
        what + &much
    }

    fn plain(&self, f: &PlainManaFilter, noun: &str) -> String {
        let mut out: Vec<String> = Vec::new();
        let flags = [
            (f.multicolored, "multicolored"),
            (f.monocolored, "monocolored"),
            (f.colorless, "colorless"),
        ];
        for (on, word) in flags {
            out.extend(on.map(|on| {
                if on {
                    word.into()
                } else {
                    format!("non{word}")
                }
            }));
        }
        out.extend(
            supertypes(f.supertypes_none)
                .iter()
                .map(|s| format!("non{s}")),
        );
        out.extend(types(f.types_none).iter().map(|t| format!("non{t}")));
        out.push(list(&supertypes(f.supertypes_any), "or"));
        out.push(list(&colors(f.colors_any), "or"));
        let sub: Vec<_> = f.subtypes_any.iter().map(|s| self.subtype(*s)).collect();
        out.push(list(&sub, "or"));
        out.push(list(&types(f.types_all), "and"));
        out.push(list(&types(f.types_any), "or"));
        let any: Vec<_> = f.any_of.iter().map(|f| self.plain(f, "")).collect();
        out.push(any.join(" or "));
        if f.kicked {
            out.insert(0, "kicked".into());
        }
        out.push(noun.into());
        if f.not_from_hand {
            out.push("from anywhere other than your hand".into());
        }
        if let Some(n) = f.min_mana_value {
            out.push(format!("with mana value {n} or greater"));
        }
        if let Some(n) = f.max_mana_value {
            out.push(format!("with mana value {n} or less"));
        }
        if !f.has_keywords.is_empty() {
            out.push(format!("with {}", self.keyword_names(&f.has_keywords)));
        }
        if let Some(z) = f.cast_from_zone {
            out.push(format!("from {}", zone(z)));
        }
        if f.of_chosen_type {
            out.push("of the chosen type".into());
        }
        if f.of_chosen_color {
            out.push("of the chosen color".into());
        }
        if f.not_owned {
            out.push("you don't own".into());
        }
        out.retain(|w| !w.is_empty());
        out.join(" ")
            + &rest(
                f,
                "types_any types_all types_none supertypes_any supertypes_none \
            subtypes_any colors_any multicolored monocolored colorless min_mana_value \
            max_mana_value has_keywords cast_from_zone of_chosen_type kicked not_from_hand any_of \
            not_owned of_chosen_color",
            )
    }

    fn only_for(&self, r: &ManaSpendingRestriction) -> String {
        let mut on = Vec::new();
        if let Some(s) = &r.allow_spells {
            let one = |f: &Option<PlainManaFilter>, x: bool| {
                let what = f
                    .as_ref()
                    .map_or("spell".into(), |f| self.plain(f, "spell"));
                let x = if x { " with {X} in its mana cost" } else { "" };
                format!("cast {}{x}", a(&what))
            };
            if s.is_commander {
                on.push("cast your commander".to_string());
            } else {
                on.push(one(&s.filter, s.has_x_in_cost));
            }
            if s.alt_filter.is_some() || s.alt_has_x_in_cost {
                on.push(one(&s.alt_filter, s.alt_has_x_in_cost));
            }
        }
        if let Some(x) = &r.allow_abilities {
            on.push(match &x.source_filter {
                Some(f) => format!("activate abilities of {}", a(&self.plain(f, "source"))),
                None if x.foretell => "foretell cards".into(),
                None if x.turn_face_up => "turn permanents face up".into(),
                None if x.has_x_in_cost => "activate abilities with {X} in their cost".into(),
                None => "activate abilities".into(),
            });
        }
        if let Some(t) = &r.source_chosen_subtype {
            on.push(format!("⟨{t}⟩"));
        }
        let mut out = match on.is_empty() {
            true => "this mana".to_string(),
            false => format!("spend this mana only to {}", on.join(" or ")),
        };
        if r.disallow_generic {
            out += ". it can't be spent on generic costs";
        }
        if r.on_spend_cant_be_countered {
            out += ". that spell can't be countered";
        }
        out + &rest(
            r,
            "allow_spells allow_abilities source_chosen_subtype disallow_generic \
            on_spend_cant_be_countered",
        )
    }

    /// Something that happens later: "at the beginning of the next end step, sacrifice it".
    fn later(&self, d: &DelayedTriggerPayload) -> String {
        let before = self.targets.borrow().clone();
        let aimed = self.aimed.get();
        let event = self.event.borrow().clone();
        let when = self.trigger(&d.trigger);
        if !d.targets.is_empty() {
            self.aim(&d.targets);
        }
        let what = self.steps(&d.effect);
        let what = if d.targets.is_empty() {
            what
        } else {
            what + &self.left_over_targets()
        };
        self.targets.replace(before);
        self.aimed.set(aimed);
        self.event.replace(event);
        let when = when.replace("beginning of your ", "beginning of your next ");
        let next = if d.next_turn { " ⟨next turn⟩" } else { "" };
        format!("⟨later⟩ {when}{next}, {what}")
            .trim_end_matches('.')
            .to_string()
    }

    fn digs(&self, d: &DigSpec, look: bool, s: &EffectStep, who: &str, it: &mut String) -> String {
        let whose = match &s.subject {
            Selector::LibraryTop { player: Some(p) } => self.whose(p),
            _ if self.is_who(&s.subject) && who != "you" => format!("{who}'s"),
            _ => "your".into(),
        };
        let verb = if d.reveal_all { "reveal" } else { "look at" };
        let mut out = match &d.until_filter {
            Some(f) => {
                let f = a(&self.kind_of(f, false, "card"));
                format!("reveal cards from the top of {whose} library until you reveal {f}")
            }
            None => {
                let n = s.amount.as_deref();
                let n = n.map_or("card".into(), |n| match self.amount(n).as_str() {
                    "1" => "card".to_string(),
                    n => format!("{n} cards"),
                });
                format!("{verb} the top {n} of {whose} library")
            }
        };
        if look {
            // Only looks, whatever else it says.
            return out;
        }
        let keeps = d.keep > 0 || d.keep_all_matching || d.until_filter.is_some();
        if keeps {
            let what = d.keep_filter.as_ref();
            let mut what = what.map_or("card".into(), |f| self.kind_of(f, false, "card"));
            if !d.one_of_each.is_empty() {
                let each = d.one_of_each.iter();
                let each: Vec<_> = each.map(|f| self.kind_of(f, false, "card")).collect();
                what = format!("⟨one of each⟩ {}", each.join(" and/or "));
            }
            let what = match (d.keep_all_matching, d.up_to) {
                (true, _) => format!("all {what} from among them"),
                (_, true) if d.keep == u16::MAX => format!("any number of {what} from among them"),
                (_, true) => format!("up to {} {what} from among them", d.keep),
                (_, false) if d.until_filter.is_some() => "that card".into(),
                (_, false) => format!("{} {what} from among them", d.keep),
            };
            let reveal = if d.reveal_kept { ", reveal it," } else { "" };
            out += &format!(". put {what}{reveal} ");
            out += match d.keep_to {
                DigKeepTo::LibraryTop => "on top of the library",
                DigKeepTo::Hand => "into your hand",
                DigKeepTo::Battlefield => "onto the battlefield",
                DigKeepTo::Graveyard => "into the graveyard",
                DigKeepTo::Exile => "into exile",
                DigKeepTo::CastFree => "⟨cast it without paying its mana cost⟩",
            };
            if let Some((counter, n)) = d.keep_with_counters {
                out += &format!(" with {n} {} counters", self.counter_name(counter));
            }
            if d.keep_tapped {
                out += " tapped";
            }
            if d.keep_face_down {
                out += " face down";
            }
            if d.keep_attacking {
                out += " attacking";
            }
            if let Some(n) = &d.keep_max_mana_value {
                let less = if d.keep_max_mv_strict_lt {
                    "less than"
                } else {
                    "at most"
                };
                out += &format!(" ⟨mana value {less} {}⟩", self.amount(n));
            }
        }
        for b in &d.destination_buckets {
            let tapped = if b.tapped { " tapped" } else { "" };
            let what = self.kind(&b.filter, false);
            out += &format!(". put {what} into {}{tapped}", zone(b.destination));
        }
        for p in &d.partitions {
            out += &format!(". {} of them{}", p.count, rest(p, "count"));
        }
        let order = match (d.rest_random, d.rest_order) {
            (true, _) | (_, Some(magic_ir::DigRestOrder::Random)) => " in a random order",
            _ => " in any order",
        };
        let left = match (d.rest_to_hand, d.shuffle_rest, d.rest) {
            (true, ..) => "into your hand".into(),
            (_, true, _) => "back and shuffle".into(),
            (.., DigRestTo::LibraryBottom) => format!("on the bottom of the library{order}"),
            (.., DigRestTo::LibraryTop) => format!("on top of the library{order}"),
            (.., DigRestTo::Graveyard) => "into the graveyard".into(),
            (.., DigRestTo::Exile) => "into exile".into(),
        };
        out += &format!(". the rest {left}");
        if let Some(p) = &d.play_from_exile {
            out += &format!(". {}", self.may_play(p, "you", "it"));
        }
        *it = "the card chosen from among them".into();
        out + &rest(
            d,
            "keep keep_with_counters up_to keep_filter keep_all_matching keep_label keep_to \
            keep_tapped keep_face_down keep_attacking reveal_all reveal_kept rest rest_random \
            rest_order until_filter rest_to_hand shuffle_rest \
            keep_max_mana_value keep_max_mv_strict_lt play_from_exile \
            partitions destination_buckets one_of_each",
        )
    }

    fn exiles_until(&self, e: &ExileUntilSpec, it: &mut String) -> String {
        let whose = e.library_owner.as_ref().map(|s| self.selector(s));
        let who = whose.unwrap_or("you".into());
        let whose = if who == "you" {
            "your".into()
        } else {
            format!("{who}'s")
        };
        let f = a(&self.kind_of(&e.filter, false, "card"));
        let mut out = format!("exile cards from the top of {whose} library until you exile {f}");
        *it = "the card exiled last".into();
        let free = if e.without_paying_mana_cost || e.hit_action == ExileUntilHitAction::CastFree {
            " without paying its mana cost"
        } else {
            ""
        };
        let play = if e.spells_only { "cast" } else { "play" };
        out += &match e.hit_action {
            ExileUntilHitAction::PlayThisTurn => format!(". you may {play} it this turn{free}"),
            ExileUntilHitAction::PlayUntilEndOfNextTurn => {
                format!(". until the end of your next turn, you may {play} it{free}")
            }
            ExileUntilHitAction::CastFree => format!(". you may cast it{free}"),
            ExileUntilHitAction::Hand => ". put it into your hand".into(),
            ExileUntilHitAction::Battlefield => ". put it onto the battlefield".into(),
            ExileUntilHitAction::BattlefieldOrHand => {
                ". put it onto the battlefield or into your hand".into()
            }
            ExileUntilHitAction::StayExiled | ExileUntilHitAction::None => String::new(),
        };
        match e.cast_free_condition.as_deref() {
            // Always about the spell, whatever is on the left (`cast_what_was_hit`).
            Some(Condition::Compare { op, right, .. }) => {
                let than = match op {
                    CompareOp::Lt => "less than ",
                    _ => "at most ",
                };
                out += &format!(" if its mana value is {than}{}", self.amount(right));
            }
            Some(c) => out += &format!(" if {}", self.condition(c)),
            None => {}
        }
        if e.fallback_to_hand {
            out += ". if you don't cast it, put it into your hand";
        }
        out += match e.rest_destination {
            ExileUntilRest::LibraryBottomRandom => {
                ". put the rest on the bottom of the library in a random order"
            }
            ExileUntilRest::Graveyard => ". put the rest into the graveyard",
            ExileUntilRest::StayExiled => "",
        };
        out + &rest(
            e,
            "filter library_owner hit_action cast_free_condition \
            fallback_to_hand without_paying_mana_cost spells_only \
            rest_destination",
        )
    }

    fn may_play(&self, p: &PlayFromExileSpec, who: &str, it: &str) -> String {
        let play = if p.spells_only { "cast" } else { "play" };
        let when = match p.duration {
            PlayFromExileDuration::ThisTurn => " this turn",
            PlayFromExileDuration::UntilEndOfYourNextTurn => " until the end of your next turn",
            PlayFromExileDuration::UntilYourNextEndStep => " until your next end step",
            PlayFromExileDuration::UntilYourNextTurn => " until your next turn",
            PlayFromExileDuration::AsLongAsExiled => " for as long as it remains exiled",
            PlayFromExileDuration::AfterThisTurn => {
                " after this turn for as long as it remains exiled"
            }
        };
        let one = if p.one_of_them { "one of " } else { "" };
        let mut out = format!("{who} may {play} {one}{it}{when}");
        if p.without_paying_mana_cost {
            out += " without paying its mana cost";
        }
        if p.spend_mana_as_any_color {
            out += ", and mana of any type can be spent to cast it";
        }
        if let Some(c) = &p.alternative_mana_cost {
            out += &format!(" by paying {}", mana(c));
        }
        if let Some(n) = p.cost_reduction_generic {
            out += &format!(". it costs {{{n}}} less to cast");
        }
        if p.costs_more > 0 {
            out += &format!(". it costs {{{}}} more to cast", p.costs_more);
        }
        if let Some(n) = &p.total_max_mv {
            out += &format!(" with total mana value {} or less", self.amount(n));
        }
        if p.exile_after {
            out += ". if it would be put into a graveyard, exile it instead";
        }
        out + &rest(
            p,
            "exile_after duration one_of_them spend_mana_as_any_color spells_only \
            without_paying_mana_cost alternative_mana_cost \
            cost_reduction_generic costs_more total_max_mv",
        )
    }

    fn prevents(&self, p: &DamagePreventionSpec, n: Option<&Amount>, it: &str) -> String {
        let about = About {
            next: p.next.then(|| n.map_or(String::new(), |n| self.amount(n))),
            to: (!it.is_empty()).then(|| it.to_string()),
            by: match &p.by_one {
                Some(by) => Some(self.selector(by)),
                None if p.chosen => Some("one of your choice".into()),
                None if p.chosen_color => Some("sources of the color of your choice".into()),
                None => None,
            },
        };
        let mut out = self.prevented(&p.damage, &p.much, about);
        out += match p.duration {
            None => " this turn",
            long => until(long),
        };
        if p.once {
            out += ", the next time only";
        }
        out = self.done_with(out, p.instead.as_ref());
        let said = "damage much next once by_one chosen chosen_color duration then instead";
        out + &rest(p, said) + &self.after_prevented(p.then.as_deref())
    }

    /// "Prevent …" if it's prevented, and otherwise what becomes of it.
    pub(super) fn done_with(&self, out: String, instead: Option<&DamageInstead>) -> String {
        let Some(instead) = instead else {
            return out;
        };
        let which = out.strip_prefix("prevent ").unwrap_or(&out);
        let how = match instead {
            DamageInstead::To { who } => format!("is dealt to {}", self.selector(who)),
            DamageInstead::ToWhose { source, owner } => format!(
                "is dealt to the {} of {}",
                if *owner { "owner" } else { "controller" },
                if *source {
                    "its source"
                } else {
                    "what it's for"
                },
            ),
            DamageInstead::Times { n } => format!("is {n} times as much"),
            DamageInstead::Plus { amount } => format!("is that much plus {}", self.amount(amount)),
            DamageInstead::Half { rounded_up: true } => "is half as much, rounded up".into(),
            DamageInstead::Half { rounded_up: false } => "is half as much, rounded down".into(),
            DamageInstead::Exactly { n } => format!("is {n} damage"),
            DamageInstead::Nothing => "is replaced".into(),
        };
        format!("{which} {how} instead")
    }

    fn doubles(&self, d: &DoubleOrTripleSpec, it: &str) -> String {
        let verb = if d.factor == 3 { "triple" } else { "double" };
        let what = match d.target {
            DoubleTarget::Power => format!("the power of {it}"),
            DoubleTarget::Toughness => format!("the toughness of {it}"),
            DoubleTarget::Pt => format!("the power and toughness of {it}"),
            DoubleTarget::Life => format!("{it}'s life total"),
            DoubleTarget::Counters => {
                let kind = d.counter.map_or(String::new(), |c| self.counter(c));
                format!("the number of {kind} counters on {it}")
            }
        };
        let left = rest(d, "factor target counter duration");
        format!("{verb} {what}{}{left}", until(d.duration))
    }

    fn emblem(&self, abilities: &[String], who: &str) -> String {
        let made = self.db.emblem(abilities).and_then(|id| self.db.get(id));
        let Some(made) = made else {
            return format!("{who} get an emblem with ⟦{}⟧", abilities.join(" / "));
        };
        let all = made.faces.iter().flat_map(|f| &f.abilities);
        let all: Vec<_> = all
            .map(|x| format!("\"{}\"", Words::new(self.db).ability(x)))
            .collect();
        does(who, &format!("get an emblem with {}", all.join(" and ")))
    }

    fn unless(&self, p: &PunisherSpec, who: &str) -> String {
        let each = match p.players {
            None => String::new(),
            Some(PunisherPlayersKind::EachOpponent) => "for each opponent: ".into(),
            Some(PunisherPlayersKind::EachPlayer) => "for each player: ".into(),
            Some(PunisherPlayersKind::SubjectPlayer) => format!("for {who}: "),
        };
        let does_it = self.steps(&p.default_steps);
        let chooser = match (&p.unless_who, p.players) {
            (PlayerRef::EachLoopPlayer, Some(_)) => "they".to_string(),
            (p, _) => self.player(p),
        };
        let mut price = Vec::new();
        if !p.unless_cost.is_empty() {
            price.push(self.costs(&p.unless_cost));
        }
        if !p.unless_effect.is_empty() {
            let instead = self.steps(&p.unless_effect);
            price.push(format!(
                "have this happen: {}",
                instead.trim_end_matches('.')
            ));
        }
        let does_it = does_it.trim_end_matches('.');
        let able = if p.mandatory_if_able {
            ", and they do if they can"
        } else {
            ""
        };
        format!(
            "{each}{does_it} unless {chooser} {}{able}",
            price.join(" and ")
        ) + &rest(
            p,
            "players default_steps unless_cost unless_effect unless_who mandatory_if_able",
        )
    }
}

/// "It gains flying", "all creatures you control gain flying".
pub(super) fn gets(it: &str, verb: &str) -> String {
    let several = [
        "all ",
        "up to ",
        "any number",
        "one or two",
        "each of",
        "you",
    ];
    if several.iter().any(|w| it.starts_with(w)) || it.starts_with(|c: char| c.is_ascii_digit()) {
        return format!("{it} {verb}");
    }
    if verb == "have" {
        return format!("{it} has");
    }
    format!("{it} {verb}s")
}
