//! When a trigger triggers.

use magic_ir::{
    AttackedTargetFilter, DamageRecipient, DamageTargetKind, DuringTurnKind, EventDetail,
    EventFilter, EventKind, EventPattern, GamePhase, PhaseTurnFilter, SpellDelayedDuration,
    TriggerDef, TriggerScope, TriggerSubject, Zone, ZoneMask,
};

use super::things::{a, does, relative, zone, zones};
use super::{Words, name_of, rest, rest_of};

const ALL_BUT_BATTLEFIELD: ZoneMask = ZoneMask::ALL.difference(ZoneMask::BATTLEFIELD);

fn phase(p: GamePhase) -> &'static str {
    match p {
        GamePhase::Untap => "untap step",
        GamePhase::Upkeep => "upkeep",
        GamePhase::Draw => "draw step",
        GamePhase::Main1 => "first main phase",
        GamePhase::BeginCombat => "combat",
        GamePhase::DeclareAttackers => "declare attackers step",
        GamePhase::DeclareBlockers => "declare blockers step",
        GamePhase::FirstStrikeDamage => "first strike damage step",
        GamePhase::CombatDamage => "combat damage step",
        GamePhase::EndCombat => "end of combat",
        GamePhase::Main2 => "second main phase",
        GamePhase::EndStep => "end step",
        GamePhase::Cleanup => "cleanup step",
    }
}

fn attacked(t: AttackedTargetFilter) -> &'static str {
    use AttackedTargetFilter as T;
    match t {
        T::You => "you",
        T::YouOrPlaneswalkerYouControl => "you or a planeswalker you control",
        T::Opponent => "an opponent",
        T::OpponentOrPlaneswalkerOpponentControls => {
            "an opponent or a planeswalker an opponent controls"
        }
        T::EnchantedPlayer => "enchanted player",
        T::Planeswalker => "a planeswalker",
        T::Battle => "a battle",
        T::PlayerWithMostLife => "the player with the most life",
        T::AnyPlayer => "a player",
    }
}

/// Here "you" is said.
fn they(who: &str, verb: &str) -> String {
    match who {
        "you" => format!("you {verb}"),
        who => does(who, verb),
    }
}

impl Words<'_> {
    pub(super) fn trigger(&self, t: &TriggerDef) -> String {
        if t.is_chapter_ability {
            const ROMAN: [&str; 10] = ["0", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"];
            let numbers = t.chapter_numbers.iter();
            let n: Vec<_> = numbers
                .map(|n| *ROMAN.get(usize::from(*n)).unwrap_or(&"?"))
                .collect();
            return format!("chapter {}", n.join(", "));
        }
        let mut all = vec![self.happens(t.event, &t.filter, t.scope)];
        for other in &t.or {
            let other = self.happens(other.event, &other.filter, other.scope);
            all.push(other.replacen("whenever ", "", 1));
        }
        let mut out = all.join(" or ");
        if let Some(z) = t.from_zones
            && z != ZoneMask::BATTLEFIELD
        {
            out += &format!(" ⟨works in {}⟩", zones(z));
        }
        if let Some(d) = t.spell_delayed {
            out += match d {
                SpellDelayedDuration::NextThisTurn => " ⟨the next time this turn⟩",
                SpellDelayedDuration::Next => " ⟨the next time⟩",
                SpellDelayedDuration::ThisTurn if t.event == EventKind::PhaseBegin => "",
                SpellDelayedDuration::ThisTurn => " this turn",
                SpellDelayedDuration::NextUpkeep => " ⟨the next upkeep⟩",
                SpellDelayedDuration::UntilYourNextTurn => " ⟨until your next turn⟩",
            };
        }
        const SAID: &str = "event filter scope from_zones only_once_per_turn \
            do_this_once_per_turn or chapter_numbers is_chapter_ability \
            spell_delayed is_state_trigger";
        out + &rest(t, SAID)
    }

    pub(super) fn trigger_limits(&self, t: &TriggerDef) -> String {
        let mut out = String::new();
        if t.only_once_per_turn {
            out += " this ability triggers only once each turn.";
        }
        if t.do_this_once_per_turn {
            out += " do this only once each turn.";
        }
        out
    }

    pub(super) fn pattern(&self, p: &EventPattern) -> String {
        self.happens(p.event, &p.filter, None)
    }

    fn who(&self, f: &EventFilter) -> String {
        f.player
            .as_ref()
            .map_or("a player".into(), |p| self.players(p))
    }

    /// "Another creature you control", and what "it" is afterwards.
    fn what(&self, f: &EventFilter, or: &str) -> String {
        let noun = if matches!(or, "spell" | "card") {
            or
        } else {
            ""
        };
        let what = match &f.object {
            None if or.is_empty() => "something".into(),
            None if or.starts_with("a ") || or.starts_with("one or ") || or == "something" => {
                or.into()
            }
            None => a(or),
            Some(TriggerSubject::SelfObj) => "~".into(),
            Some(TriggerSubject::AttachedTo) => self.host.clone(),
            Some(TriggerSubject::Filter { filter }) if f.one_or_more => {
                format!("one or more {}", self.kind_of(filter, true, noun))
            }
            Some(TriggerSubject::Filter { filter }) => a(&self.kind_of(filter, false, noun)),
        };
        let mut all = Vec::new();
        if f.or_self {
            all.push("~".to_string());
        }
        all.push(what);
        if f.or_attached_to_self {
            all.push(self.host.clone());
        }
        if f.or_commander {
            all.push("your commander".into());
        }
        let what = all.join(" or ");
        self.event.replace(what.clone());
        what
    }

    fn happens(&self, event: EventKind, f: &EventFilter, scope: Option<TriggerScope>) -> String {
        use EventKind as K;
        let watched = if f.watched_bound_object {
            "⟨that very one⟩"
        } else {
            ""
        };
        let mut out = match event {
            K::PhaseBegin => return self.begins(f, scope),
            K::ZoneChange => self.goes(f),
            K::Cast => {
                let what = self.what(f, "spell");
                they(&self.who(f), &format!("cast {what}"))
            }
            K::LandPlayed => they(&self.who(f), &format!("play {}", self.what(f, "land"))),
            K::Attacks | K::AttackTriggered => match &f.object {
                Some(_) => format!("{} attacks", self.what(f, "")),
                None => they(&self.who(f), "attack"),
            },
            K::DealsDamage => format!("{} deals damage", self.what(f, "a source")),
            K::DealtDamage => match &f.object {
                Some(_) => format!("{} is dealt damage", self.what(f, "")),
                None => format!("{} is dealt damage", self.who(f)),
            },
            K::DrawCard => they(&self.who(f), "draw a card"),
            K::GainLife => they(&self.who(f), "gain life"),
            K::LoseLife => they(&self.who(f), "lose life"),
            K::Discard => they(&self.who(f), &format!("discard {}", self.what(f, "card"))),
            K::Cycle => they(&self.who(f), &format!("cycle {}", self.what(f, "card"))),
            K::Sacrificed => does(
                &self.who(f),
                &format!("sacrifice {}", self.what(f, "permanent")),
            ),
            K::Scry | K::Surveil | K::Investigate | K::Forage | K::Foretell | K::Plot => {
                let what = if matches!(event, K::Foretell | K::Plot) {
                    " a card"
                } else {
                    ""
                };
                they(&self.who(f), &format!("{}{what}", name_of(&event)))
            }
            K::TappedForMana => {
                let what = self.what(f, "a land");
                match &f.player {
                    Some(p) => format!("{} taps {what} for mana", self.players(p)),
                    None => format!("{what} is tapped for mana"),
                }
            }
            K::BecomesTarget => format!("{} becomes the target", self.what(f, "something")),
            K::CounterPlaced => {
                let what = self.what(f, "something");
                format!("a counter is put on {what}")
            }
            K::CounterRemoved => {
                let what = self.what(f, "something");
                format!("a counter is removed from {what}")
            }
            K::BecomesCrewed => format!("{} becomes crewed", self.what(f, "")),
            K::BecomesSaddled => format!("{} becomes saddled", self.what(f, "")),
            K::CrewedVehicle => {
                let what = self.what(f, "");
                self.event.replace("a Vehicle".into());
                format!("{what} crews a Vehicle")
            }
            K::SaddledMount => {
                let what = self.what(f, "");
                self.event.replace("a Mount".into());
                format!("{what} saddles a Mount")
            }
            K::AttackedAndUnblocked => format!("{} attacks and isn't blocked", self.what(f, "")),
            K::BlocksOrBecomesBlocked => {
                format!("{} blocks or becomes blocked", self.what(f, ""))
            }
            K::BecomesBlockedBy => format!("{} becomes blocked", self.what(f, "")),
            K::CommittedCrime => they(&self.who(f), "commit a crime"),
            K::StateTriggered => String::new(),
            K::AbilityActivated => they(&self.who(f), "activate an ability"),
            K::CombatDamageBatchPlayer => {
                let what = self.what(f, "one or more creatures");
                format!("{what} deals combat damage to a player")
            }
            K::DayNightChanged => "day becomes night or night becomes day".into(),
            K::TurnFaceUp => format!("{} is turned face up", self.what(f, "a permanent")),
            K::LibrarySearched => they(&self.who(f), "search a library"),
            K::LibraryShuffled => they(&self.who(f), "shuffle a library"),
            K::DrawReplacement => format!("{} would draw a card", self.who(f)),
            K::DamageReplacement => format!("{} would deal damage", self.what(f, "a source")),
            K::LifeGainReplacement => format!("{} would gain life", self.who(f)),
            K::ProliferateReplacement => format!("{} would proliferate", self.who(f)),
            K::MillReplacement => format!("{} would mill", self.who(f)),
            other => {
                let who = match (&f.object, &f.player) {
                    (Some(_), Some(p)) => {
                        format!("{} ⟨{}⟩", self.what(f, ""), self.players(p))
                    }
                    (Some(_), None) => self.what(f, ""),
                    (None, _) => self.who(f),
                };
                format!("{who} {}", name_of(&other))
            }
        };
        if let Some(p) = &f.player {
            let who = self.players(p);
            // Whose spell it is, whose damage: said by nobody so far.
            if !out.contains(&who) {
                out += &format!(" ⟪{who}⟫");
            }
        }
        out += watched;
        if let Some(d) = &f.detail {
            out = self.detail(out, d);
        }
        out += &self.event_limits(f, scope);
        out = match out.split_once(" ⟪") {
            None => out,
            Some((before, after)) => {
                let (who, after) = after.split_once('⟫').unwrap_or((after, ""));
                match event {
                    K::BecomesTarget => {
                        format!("{before}{after} {}", they(who, "control"))
                    }
                    K::DealsDamage if after.contains(" to a player") => {
                        format!("{before}{}", after.replacen("a player", who, 1))
                    }
                    K::DealsDamage | K::CombatDamageBatchPlayer
                        if before.contains(" to a player") =>
                    {
                        format!("{}{after}", before.replacen("a player", who, 1))
                    }
                    _ => format!("{before}{after} ⟨{who}⟩"),
                }
            }
        };
        format!("whenever {out}")
    }

    fn event_limits(&self, f: &EventFilter, scope: Option<TriggerScope>) -> String {
        let mut out = String::new();
        out += match scope {
            None | Some(TriggerScope::EachTurn) => "",
            Some(TriggerScope::ControllerTurn) => " during your turn",
            Some(TriggerScope::OpponentTurn) => " during an opponent's turn",
        };
        out += match f.during_turn {
            None => "",
            Some(DuringTurnKind::Your) => " during your turn",
            Some(DuringTurnKind::Opponent) => " during an opponent's turn",
            Some(DuringTurnKind::EventPlayer) => " during their turn",
        };
        if let Some(p) = f.during_step {
            out += &format!(" during the {}", phase(p));
        }
        if f.during_combat {
            out += " during combat";
        }
        if f.during_main_phase {
            out += " during a main phase";
        }
        if f.first_time_each_turn {
            out += " for the first time each turn";
        }
        if let Some(n) = f.nth_this_turn.or(f.nth_event_this_turn) {
            out += &format!(" ⟨number {n}⟩ each turn");
        }
        if let Some(g) = &f.attached_filter {
            out += &format!(" ⟨attached to {}⟩", a(&self.kind(g, false)));
        }
        if f.players_together {
            out += " ⟨once for all players⟩";
        }
        const SAID: &str = "object or_self or_attached_to_self or_commander player one_or_more \
            players_together \
            during_turn during_step during_combat during_main_phase \
            first_time_each_turn nth_this_turn nth_event_this_turn \
            attached_filter watched_bound_object detail";
        out + &rest(f, SAID)
    }

    /// "Dies", "enters", "leaves the battlefield".
    fn goes(&self, f: &EventFilter) -> String {
        let cards = |z: &Option<Zone>| !matches!(z, None | Some(Zone::Battlefield));
        let card = matches!(&f.detail, Some(EventDetail::ZoneChange { from, to, .. })
            if cards(to) && *from != ZoneMask::BATTLEFIELD);
        let what = self.what(f, if card { "card" } else { "permanent" });
        let what = if card {
            what.replace("nontoken card", "card")
        } else {
            what
        };
        let Some(EventDetail::ZoneChange { from, to, .. }) = &f.detail else {
            return format!("{what} ⟦goes somewhere⟧");
        };
        let from_table = *from == ZoneMask::BATTLEFIELD;
        let went = match (to, from_table) {
            (Some(Zone::Graveyard), true) => "dies".into(),
            (Some(Zone::Battlefield), _) if from.is_empty() => "enters".into(),
            (Some(Zone::Battlefield), _) => format!("enters from {}", zones(*from)),
            (None, true) => "leaves the battlefield".into(),
            (Some(z), _) if from.is_empty() => {
                format!("is put into {} from anywhere", zone(*z))
            }
            (Some(z), _) if *from == ALL_BUT_BATTLEFIELD => {
                format!(
                    "is put into {} from anywhere other than the battlefield",
                    zone(*z)
                )
            }
            (Some(z), _) => format!("is put into {} from {}", zone(*z), zones(*from)),
            (None, _) => format!("leaves {}", zones(*from)),
        };
        format!("{what} {went}")
    }

    fn begins(&self, f: &EventFilter, scope: Option<TriggerScope>) -> String {
        self.event.replace(String::new());
        let detail = match &f.detail {
            Some(EventDetail::Phase {
                phase,
                any_main_phase,
                second_main,
                turn_filter,
                ..
            }) => Some((*phase, *any_main_phase, *second_main, *turn_filter)),
            _ => None,
        };
        let (at, any_main, second, special) = detail.unwrap_or_default();
        let name = match (at, any_main) {
            (_, true) => "main phase",
            (Some(GamePhase::Main2), _) if !second => "postcombat main phase",
            (Some(p), _) => phase(p),
            (None, _) => "⟦phase?⟧",
        };
        let whose = match (scope, &f.player) {
            (_, Some(p)) => match self.players(p).as_str() {
                "you" => "your".into(),
                p => format!("{p}'s"),
            },
            (Some(TriggerScope::ControllerTurn), _) => "your".into(),
            (Some(TriggerScope::OpponentTurn), _) => "each opponent's".into(),
            (Some(TriggerScope::EachTurn), _) => "each".into(),
            (None, _) => "the next".into(),
        };
        let special = special.map_or("", |s| match s {
            PhaseTurnFilter::FirstOfGame => " ⟨the first of the game⟩",
            PhaseTurnFilter::YourFirstUpkeep => " ⟨your first upkeep⟩",
            PhaseTurnFilter::Monarch => " ⟨the monarch's⟩",
        });
        let left = f
            .detail
            .as_ref()
            .map(|d| rest_of(d, "phase any_main_phase second_main turn_filter"));
        let at = match (at, whose.as_str()) {
            (Some(GamePhase::EndCombat), "the next" | "each") => "at end of combat".into(),
            _ => format!("at the beginning of {whose} {name}{special}"),
        };
        at + &left.unwrap_or_default() + &rest(f, "player detail")
    }

    fn detail(&self, said: String, d: &EventDetail) -> String {
        let mut out = said;
        match d {
            EventDetail::ZoneChange {
                not_from_zone,
                not_to_zone,
                enters_untapped,
                dealt_damage_by_self_this_turn,
                ..
            } => {
                if let Some(z) = not_from_zone {
                    out += &format!(" from anywhere other than {}", zone(*z));
                }
                if let Some(z) = not_to_zone {
                    out += &format!(" and isn't put into {}", zone(*z));
                }
                if *enters_untapped {
                    out += " untapped";
                }
                if *dealt_damage_by_self_this_turn {
                    out += " that was dealt damage by ~ this turn";
                }
            }
            EventDetail::Cast {
                or_copy,
                targets_self,
                targets_only_self,
                during_opponent_turn,
                cast_from_not_hand,
                cast_from_zone,
                was_kicked,
                spell_ordinal,
                spell_has_keyword,
                enchanted_player_casts,
            } => {
                if *or_copy {
                    out = out.replacen(" casts ", " casts or copies ", 1);
                }
                let marks = [
                    (*targets_self, " that targets ~"),
                    (*targets_only_self, " that targets only ~"),
                    (*during_opponent_turn, " during an opponent's turn"),
                    (*cast_from_not_hand, " from anywhere other than their hand"),
                    (*was_kicked, " ⟨kicked⟩"),
                    (*enchanted_player_casts, " ⟨enchanted player casts it⟩"),
                ];
                for (on, words) in marks {
                    if on {
                        out += words;
                    }
                }
                if let Some(z) = cast_from_zone {
                    out += &format!(" from {}", zone(*z));
                }
                if let Some(n) = spell_ordinal {
                    out += &match n {
                        // Any but the first.
                        -1 => " other than the first each turn".to_string(),
                        n => format!(" ⟨number {n}⟩ each turn"),
                    };
                }
                if let Some(k) = spell_has_keyword {
                    out += &format!(" with {}", self.keyword_name(*k));
                }
            }
            EventDetail::Combat {
                alone,
                saddled,
                min_attackers,
                blocked_attacker_filter,
                attacked_target,
                co_attacker_filter,
                attacking_with_filter,
                min_attacking_with_count,
                per_attacked_player,
                ..
            } => {
                if *alone {
                    out += " alone";
                }
                if *saddled {
                    out += " while saddled";
                }
                if let Some(t) = attacked_target {
                    out += &format!(" {}", attacked(*t));
                }
                match min_attackers {
                    Some(n) if out.starts_with("you ") => {
                        out += &format!(" with {n} or more creatures");
                    }
                    Some(n) => {
                        out += &format!(" together with at least {} other creatures", n - 1);
                    }
                    None => {}
                }
                if let Some(g) = blocked_attacker_filter {
                    let by = if out.ends_with("blocked") { " by" } else { "" };
                    out += &format!("{by} {}", a(&self.kind(g, false)));
                }
                if let Some(g) = co_attacker_filter {
                    out += &format!(" together with {}", a(&self.kind(g, false)));
                }
                if let Some(g) = attacking_with_filter {
                    let n = min_attacking_with_count.unwrap_or(1);
                    out += &format!(" with {n} or more {}", self.kind(g, true));
                } else if let Some(n) = min_attacking_with_count {
                    out += &format!(" with {n} or more creatures");
                }
                if *per_attacked_player {
                    out += " ⟨for each player attacked⟩";
                }
                out += &rest_of(
                    d,
                    "alone saddled min_attackers blocked_attacker_filter attacked_target \
            co_attacker_filter attacking_with_filter min_attacking_with_count \
            per_attacked_player",
                );
            }
            EventDetail::Damage {
                combat,
                noncombat_only,
                damage_to,
                damage_target_kind,
                damage_player_relation,
                damaged_player,
                damage_target_filter,
                ..
            } => {
                let kind = match (combat, noncombat_only) {
                    (Some(true), _) => "combat damage",
                    (Some(false), _) | (_, true) => "noncombat damage",
                    _ => "damage",
                };
                out = out.replacen("damage", kind, 1);
                let player = damage_player_relation.or(*damaged_player);
                let player = player.map(relative);
                let to = match damage_to {
                    None => player.map(String::from),
                    Some(DamageRecipient::Any) => None,
                    Some(DamageRecipient::Player) => Some(player.unwrap_or("a player").into()),
                    Some(DamageRecipient::PlayerOrPlaneswalker) => Some(format!(
                        "{} or a planeswalker",
                        player.unwrap_or("a player")
                    )),
                    Some(DamageRecipient::Creature) => Some("a creature".into()),
                };
                if *damage_to == Some(DamageRecipient::Creature) {
                    self.event.replace("the creature it was dealt to".into());
                }
                if let Some(to) = to {
                    out += &format!(" to {to}");
                }
                if let Some(k) = damage_target_kind {
                    out += match k {
                        DamageTargetKind::Any => "",
                        DamageTargetKind::Battle => " to a battle",
                        DamageTargetKind::PlayerOrBattle => " to a player or battle",
                        DamageTargetKind::Planeswalker => " to a planeswalker",
                        DamageTargetKind::Permanent => " to a permanent",
                    };
                }
                if let Some(g) = damage_target_filter {
                    out += &format!(" ⟨to⟩ {}", a(&self.kind(g, false)));
                }
                out += &rest_of(
                    d,
                    "combat noncombat_only damage_to damage_target_kind \
            damage_player_relation damaged_player damage_target_filter",
                );
            }
            EventDetail::Counter {
                counter,
                last_counter,
                put_by_player,
                nth_counter_on_self,
            } => {
                if let Some(c) = counter {
                    let kind = format!("{} counter", self.counter_name(*c));
                    out = out.replacen("a counter", &a(&kind), 1);
                }
                if *last_counter {
                    out = out.replacen("a ", "the last ", 1);
                }
                if let Some(p) = put_by_player {
                    out += &format!(" by {}", relative(*p));
                }
                if let Some(n) = nth_counter_on_self {
                    out += &format!(" ⟨number {n}⟩");
                }
            }
            EventDetail::BecomesTarget {
                targeted_by,
                targeting_source_filter,
                target_player,
                first_time_targeted_by_you_this_turn,
                ..
            } => {
                let by = targeted_by.map_or("something".into(), |b| name_of(&b));
                out += &format!(" of a {by}").replace("spell or ability", "spell or ability");
                if let Some(p) = target_player {
                    let who = relative(*p);
                    out += &format!(" {who} control{}", if who == "you" { "" } else { "s" });
                }
                if let Some(g) = targeting_source_filter {
                    out += &format!(" ⟨{}⟩", self.kind(g, false));
                }
                if *first_time_targeted_by_you_this_turn {
                    out += " for the first time each turn";
                }
                out += &rest_of(
                    d,
                    "targeted_by targeting_source_filter target_player \
            first_time_targeted_by_you_this_turn",
                );
            }
            EventDetail::State { condition } => out += &self.condition(condition),
            EventDetail::Draw {
                except_first_in_draw_step,
                at_least,
            } => {
                if let Some(n) = at_least {
                    out = out.replace("draw a card", &format!("draw {n} or more cards"));
                }
                if *except_first_in_draw_step {
                    out += " except the first one in each of their draw steps";
                }
            }
            EventDetail::Discard {
                madness_exiled: false,
                caused_by_opponent: true,
            } => {
                out = format!("a spell or ability an opponent controls causes that {out}");
            }
            other => out += &rest_of(other, ""),
        }
        out
    }
}
