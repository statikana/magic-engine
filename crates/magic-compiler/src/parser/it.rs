//! What "it", "that creature" and "they" mean: the last thing the text has spoken of that the word
//! fits, and that this can be done to. Everything an effect speaks of is noted here, in order, with
//! what's known of it by then.

use magic_ir::{
    Amount, CardTypeMask, Condition, CostDef, CostObjectTarget, DelayedTriggerPayload, EffectOp,
    EffectStep, EventDetail, EventKind, Ref, Selector, TargetSpec, TriggerDef, TriggerSubject,
    Zone, ZoneMask,
};

use crate::parser::filter::ParserScope;

/// What a word can mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    It,
    They,
    That(Noun),
    Those(Noun),
    /// "The token".
    The(Noun),
    /// "The exiled card".
    Exiled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noun {
    Type(CardTypeMask),
    Permanent,
    Spell,
    Card,
    Token,
    /// What deals damage.
    Source,
    Other,
}

impl Noun {
    pub(super) fn of(word: &str) -> Self {
        let one = word.to_ascii_lowercase();
        match one.trim_end_matches('s') {
            "creature" | "mount" | "wall" => Noun::Type(CardTypeMask::CREATURE),
            "land" => Noun::Type(CardTypeMask::LAND),
            "artifact" | "equipment" | "vehicle" => Noun::Type(CardTypeMask::ARTIFACT),
            "enchantment" | "aura" | "saga" => Noun::Type(CardTypeMask::ENCHANTMENT),
            "planeswalker" => Noun::Type(CardTypeMask::PLANESWALKER),
            "permanent" => Noun::Permanent,
            "spell" => Noun::Spell,
            "card" => Noun::Card,
            "token" => Noun::Token,
            "source" => Noun::Source,
            _ => Noun::Other,
        }
    }
}

/// What it has to be for this to be done to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Nothing,
    Permanent,
    /// A permanent, or a card in exile (CR 122.1).
    HoldsCounters,
    Spell,
    /// "Its power".
    Power,
}

impl Need {
    pub(super) fn of(op: &EffectOp) -> Self {
        use EffectOp as O;
        match op {
            O::PutCounters { .. } | O::RemoveCounters { .. } => Need::HoldsCounters,
            O::Pump { .. }
            | O::Animate { .. }
            | O::Tap { .. }
            | O::Untap { .. }
            | O::TapOrUntap
            | O::Attach { .. }
            | O::Fight { .. }
            | O::Transform
            | O::Goad { .. }
            | O::SwitchPt { .. }
            | O::Monstrosity
            | O::Adapt
            | O::Explore
            | O::Regenerate
            | O::GainControl { .. }
            | O::FreezeUntap { .. }
            | O::CombatRestriction { .. }
            | O::RemoveFromCombat
            | O::Sacrifice { .. }
            | O::Destroy { .. }
            | O::Damage { .. } => Need::Permanent,
            O::CounterSpell { .. } | O::CopySpell { .. } => Need::Spell,
            _ => Need::Nothing,
        }
    }
}

/// What's known of something the text spoke of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Is {
    /// Any of these. Empty when it can be anything.
    types: CardTypeMask,
    /// Where it is by then, if that's known.
    zone: Option<Zone>,
    many: bool,
    token: bool,
    /// It would have dealt damage.
    source: bool,
    /// It was looked at there, and not put there.
    in_library: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mention {
    pub of: Ref,
    is: Is,
    /// The step that spoke of it.
    step: usize,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Mentions {
    /// From before the effect: this card, and what the event is about.
    before: Vec<Mention>,
    /// "When this enters, if enchanted creature is a Wolf, untap that creature".
    asked_about_host: bool,
    all: Vec<Mention>,
    /// The words read since the last step, and what they were taken for.
    pub read: Vec<(Word, Ref)>,
    /// Who does what's being read now: "~ deals 2 damage to it".
    pub doer: Option<Ref>,
}

impl Is {
    fn fits(&self, word: Word, need: Need) -> bool {
        let there = |z: Zone| self.zone.is_none_or(|is| is == z);
        let can = match need {
            Need::Nothing => true,
            Need::Permanent => there(Zone::Battlefield),
            Need::HoldsCounters => there(Zone::Battlefield) || self.zone == Some(Zone::Exile),
            Need::Spell => there(Zone::Stack),
            Need::Power => self.types.is_empty() || self.types.intersects(CardTypeMask::CREATURE),
        };
        let called = match word {
            Word::It | Word::They => true,
            Word::Exiled => self.zone == Some(Zone::Exile),
            Word::That(noun) | Word::Those(noun) | Word::The(noun) => match noun {
                Noun::Type(t) => {
                    (self.types.is_empty() || self.types.intersects(t))
                        && self.zone != Some(Zone::Stack)
                }
                Noun::Permanent => {
                    let only_a_card = self.in_library && self.zone == Some(Zone::Library);
                    self.zone != Some(Zone::Stack) && !only_a_card
                }
                Noun::Spell => there(Zone::Stack),
                Noun::Card => !self.token && self.zone != Some(Zone::Battlefield),
                Noun::Token => self.token || self.types.is_empty(),
                Noun::Source => self.source,
                Noun::Other => true,
            },
        };
        can && called
    }
}

fn of_filter(types: CardTypeMask, zones: ZoneMask, token: bool) -> Is {
    let zone = [
        (ZoneMask::BATTLEFIELD, Zone::Battlefield),
        (ZoneMask::STACK, Zone::Stack),
        (ZoneMask::GRAVEYARD, Zone::Graveyard),
        (ZoneMask::EXILE, Zone::Exile),
        (ZoneMask::HAND, Zone::Hand),
        (ZoneMask::LIBRARY, Zone::Library),
    ];
    Is {
        types,
        zone: zone.iter().find(|(m, _)| *m == zones).map(|(_, z)| *z),
        many: false,
        token,
        source: false,
        in_library: false,
    }
}

/// What this is paid with, if it's something one can speak of.
pub(crate) fn paid_with(cost: &[CostDef]) -> Option<Mention> {
    cost.iter().find_map(|c| {
        let (types, zone) = match c {
            CostDef::Sacrifice {
                target: CostObjectTarget::Filter { filter },
                ..
            } => (filter.types_any, Zone::Graveyard),
            CostDef::TapOthers { filter, .. } => (filter.types_any, Zone::Battlefield),
            _ => return None,
        };
        let is = Is {
            types,
            zone: Some(zone),
            ..Is::default()
        };
        Some(Mention {
            step: 0,
            of: Ref::Sacrificed,
            is,
        })
    })
}

impl Mentions {
    pub(super) fn was_paid_with(&mut self, paid: Mention) {
        self.before.push(paid);
    }

    /// What's there to speak of before the effect says anything.
    pub(super) fn before(trigger: Option<&TriggerDef>, this: CardTypeMask) -> Self {
        let is_a_spell = this.intersects(CardTypeMask::INSTANT | CardTypeMask::SORCERY);
        let here = Is {
            types: this,
            zone: Some(if is_a_spell {
                Zone::Stack
            } else {
                Zone::Battlefield
            }),
            ..Is::default()
        };
        let itself = Mention {
            step: 0,
            of: Ref::SelfObj,
            is: here,
        };
        let Some(t) = trigger else {
            return Self {
                before: vec![itself],
                ..Self::default()
            };
        };
        let to = match &t.filter.detail {
            Some(EventDetail::ZoneChange { to, from, .. }) => match to {
                Some(z) => Some(*z),
                // "Leaves the battlefield": to anywhere.
                None if from.contains(ZoneMask::BATTLEFIELD) => None,
                None => Some(Zone::Battlefield),
            },
            _ => match t.event {
                EventKind::Cast | EventKind::SpellCopied | EventKind::SpellCountered => {
                    Some(Zone::Stack)
                }
                EventKind::Discard | EventKind::Cycle | EventKind::Sacrificed => {
                    Some(Zone::Graveyard)
                }
                EventKind::DrawCard => Some(Zone::Hand),
                EventKind::HauntedCreatureDies => Some(Zone::Graveyard),
                // The permanent, or the spell: "counter that spell".
                EventKind::BecomesTarget => None,
                _ => Some(Zone::Battlefield),
            },
        };
        let gone = !matches!(to, Some(Zone::Battlefield | Zone::Stack))
            && t.event != EventKind::BecomesTarget;
        let event = |types| Mention {
            step: 0,
            of: Ref::EventObject,
            is: Is {
                types,
                zone: to,
                many: t.filter.one_or_more,
                token: false,
                source: matches!(t.event, EventKind::DealsDamage | EventKind::DealtDamage),
                in_library: false,
            },
        };
        let mut before = Vec::new();
        match &t.filter.object {
            _ if !t.event.brings().object => {
                before.push(itself);
                // "At the beginning of the upkeep of enchanted creature's controller".
                if matches!(
                    t.filter.detail,
                    Some(EventDetail::Phase {
                        enchanted_controller_upkeep: true,
                        ..
                    })
                ) {
                    before.push(Mention {
                        step: 0,
                        of: Ref::AttachedTo,
                        is: Is {
                            zone: Some(Zone::Battlefield),
                            ..Is::default()
                        },
                    });
                }
            }
            // "Whenever this deals damage to a creature, destroy that creature": the other one.
            Some(TriggerSubject::SelfObj) if gone => before.extend([itself, event(this)]),
            // "Whenever ~ becomes attached to a creature, tap that creature".
            Some(TriggerSubject::SelfObj) if t.event == EventKind::Attached => {
                let host = Is {
                    zone: Some(Zone::Battlefield),
                    ..Is::default()
                };
                before.push(Mention {
                    step: 0,
                    of: Ref::AttachedTo,
                    is: host,
                });
                before.push(itself);
            }
            Some(TriggerSubject::SelfObj) => {
                before.extend([event(CardTypeMask::empty()), itself]);
            }
            Some(TriggerSubject::AttachedTo) => {
                before.extend([itself, event(CardTypeMask::empty())]);
                // What's dealt damage may be dead by then, and the Equipment on nothing.
                if !gone && t.event != EventKind::DealtDamage {
                    let host = Is {
                        zone: Some(Zone::Battlefield),
                        ..Is::default()
                    };
                    before.push(Mention {
                        step: 0,
                        of: Ref::AttachedTo,
                        is: host,
                    });
                }
            }
            Some(TriggerSubject::Filter { filter }) => {
                before.extend([itself, event(filter.types_any)]);
            }
            None => before.extend([itself, event(CardTypeMask::empty())]),
        }
        // "Whenever you cast a spell that targets this creature, ... it": the last one spoken of.
        let at_this = matches!(
            t.filter.detail,
            Some(EventDetail::Cast {
                targets_self: true,
                ..
            })
        );
        if at_this {
            before.rotate_left(1);
        }
        Self {
            before,
            ..Self::default()
        }
    }

    pub(super) fn note(&mut self, of: Ref, is: Is, step: usize) {
        self.all.push(Mention { of, is, step });
    }

    pub(super) fn zone_of(&self, of: &Ref) -> Option<Zone> {
        self.what_is(of).zone
    }

    /// What was done to them since didn't happen.
    pub(super) fn are_where_they_were(&mut self, before: &Self) {
        for m in &mut self.all {
            let known = before.all.iter().rev().chain(before.before.iter().rev());
            if let Some(was) = known.into_iter().find(|b| b.of == m.of) {
                m.is = was.is;
            }
        }
    }

    /// Nobody can speak of that any more.
    pub(super) fn forget(&mut self, of: &Ref) {
        self.all.retain(|m| m.of != *of);
    }

    /// What the effect spoke of last, and in which step.
    pub(super) fn last(&self) -> Option<(Ref, usize)> {
        self.all.last().map(|m| (m.of.clone(), m.step))
    }

    /// "If enchanted creature is untapped, tap it".
    pub(super) fn spoken_of_in(&mut self, cond: &Condition) {
        // "If ~ is in your graveyard, you may return it".
        fn whereabouts(cond: &Condition) -> Option<Zone> {
            match cond {
                Condition::SelfInZone { zone } => Some(*zone),
                Condition::And { of } => of.iter().find_map(whereabouts),
                _ => None,
            }
        }
        fn find(v: &serde_json::Value, last: &mut Option<Ref>) {
            use serde_json::Value;
            match v {
                Value::String(s) => match s.as_str() {
                    "selfObj" => *last = Some(Ref::SelfObj),
                    "attachedTo" => *last = Some(Ref::AttachedTo),
                    _ => {}
                },
                Value::Array(a) => a.iter().for_each(|x| find(x, last)),
                Value::Object(m) => m.values().for_each(|x| find(x, last)),
                _ => {}
            }
        }
        let mut last = None;
        if let Ok(v) = serde_json::to_value(cond) {
            find(&v, &mut last);
        }
        let elsewhere = whereabouts(cond);
        let last = last.or(elsewhere.map(|_| Ref::SelfObj));
        if let Some(of) = last {
            self.asked_about_host |= of == Ref::AttachedTo;
            let here = Is {
                zone: Some(elsewhere.unwrap_or(Zone::Battlefield)),
                ..self.what_is(&of)
            };
            self.before.push(Mention {
                step: 0,
                of,
                is: here,
            });
        }
    }

    /// An ability that waits for something else goes on speaking of the same things.
    /// After damage was prevented: this, what would have dealt it, and what it was for.
    pub(super) fn about_prevented(&self, hit: Option<(Ref, CardTypeMask)>, anew: bool) -> Self {
        let there = Is {
            zone: Some(Zone::Battlefield),
            ..Is::default()
        };
        let source = Mention {
            of: Ref::EventObject,
            is: Is {
                source: true,
                zone: None,
                ..there
            },
            step: 0,
        };
        let hit = hit.map(|(of, types)| Mention {
            of,
            is: Is { types, ..there },
            step: 0,
        });
        let this = self.before.iter().find(|m| m.of == Ref::SelfObj).cloned();
        // "If damage would be dealt to ~, prevent that damage and put that many counters on it".
        let itself = hit.as_ref().is_some_and(|m| m.of == Ref::SelfObj);
        let (first, last) = match this {
            this if itself => (None, this.or(hit)),
            this => (this, hit),
        };
        Self {
            before: first.into_iter().chain([source]).chain(last).collect(),
            all: if anew { Vec::new() } else { self.all.clone() },
            ..Self::default()
        }
    }

    pub(super) fn go_on_from(&mut self, outer: &Self) {
        self.all.clone_from(&outer.all);
        let known = |m: &Mention, all: &[Mention]| all.iter().any(|k| k.of == m.of);
        for m in outer.before.iter().rev() {
            if !known(m, &self.before) {
                self.before.insert(1, m.clone());
            }
        }
    }

    /// What it means. `doer`: "this deals 2 damage to it" isn't to itself.
    pub(super) fn meant(&self, word: Word, need: Need, doer: Option<&Ref>) -> Option<Ref> {
        // "Tap target creature. ~ deals damage equal to its power to that creature": ~'s own, when it
        // has any.
        if need == Need::Power
            && word == Word::It
            && let Some(this) = &self.doer
            && self.what_is(this).types.intersects(CardTypeMask::CREATURE)
        {
            return Some(this.clone());
        }
        let fits = |m: &&Mention| Some(&m.of) != doer && m.is.fits(word, need);
        let named = !matches!(word, Word::It | Word::They);
        // A card calls itself by its name, so "that creature" is another one if there is one. And
        // when an event of the enchanted creature is about another one, it's that.
        let host_of_event = self.before.iter().any(|m| m.of == Ref::EventObject);
        let spoken_of_host =
            self.asked_about_host || self.all.iter().any(|m| m.of == Ref::AttachedTo);
        let other = |m: &&Mention| match m.of {
            _ if !named => true,
            // "Each creature you control deals damage equal to its power to that creature".
            Ref::SelfObj | Ref::Affected => false,
            Ref::AttachedTo => spoken_of_host || !host_of_event,
            _ => true,
        };
        let all = self.all.iter().rev().chain(self.before.iter().rev());
        let mut fitting = all.filter(fits);
        let found = fitting.find(other);
        // "Return target creature card to the battlefield. ... that card's mana value".
        let was_a_card = |m: &&Mention| {
            matches!(word, Word::That(Noun::Card) | Word::Those(Noun::Card)) && !m.is.token
        };
        let found = match found {
            Some(m) if m.of != Ref::SelfObj => Some(m),
            _ => self.all.iter().rev().find(was_a_card).or(found),
        };
        found.map(|m| m.of.clone())
    }

    /// The same with what's known of each by now.
    pub(super) fn now(&self, is: impl Fn(&Ref) -> Is) -> Self {
        let all = self.all.iter().map(|m| Mention {
            step: m.step,
            of: m.of.clone(),
            is: is(&m.of),
        });
        Self {
            all: all.collect(),
            ..self.clone()
        }
    }

    /// What's known of that by now.
    pub(super) fn what_is(&self, of: &Ref) -> Is {
        let mut all = self.all.iter().rev().chain(self.before.iter().rev());
        all.find(|m| m.of == *of).map_or(Is::default(), |m| m.is)
    }
}

/// What a step leaves behind to speak of: a creature that's in the graveyard now, a new token.
pub(super) fn after(step: &EffectStep, known: impl Fn(&Ref) -> Is, targets: &[TargetSpec]) -> Is {
    let mut is = match &step.subject {
        Selector::Target { index } => of_target(targets.get(usize::from(*index))),
        Selector::All { filter } => Is {
            many: !is_one(step),
            ..of_filter(filter.types_any, filter.zones, false)
        },
        Selector::Binding { name } => known(&Ref::Binding { name: name.clone() }),
        Selector::SelfObj => known(&Ref::SelfObj),
        Selector::EventObject => known(&Ref::EventObject),
        Selector::AttachedTo => known(&Ref::AttachedTo),
        Selector::LibraryTop { .. } => Is {
            zone: Some(Zone::Library),
            in_library: true,
            ..Is::default()
        },
        _ => Is::default(),
    };
    let more_than_one = step
        .amount
        .as_deref()
        .is_some_and(|a| *a != Amount::Const { n: 1 });
    match &step.op {
        EffectOp::Discard { .. } | EffectOp::Mill | EffectOp::Draw { .. } => {
            is.many |= more_than_one;
        }
        EffectOp::CreateToken { token, .. } => {
            is = Is {
                types: token.as_ref().map_or(CardTypeMask::empty(), |t| t.types),
                many: more_than_one,
                token: true,
                ..Is::default()
            };
        }
        EffectOp::TurnOver { until, exile, .. } => {
            is = Is {
                types: until.types_any,
                zone: Some(if *exile { Zone::Exile } else { Zone::Library }),
                many: more_than_one,
                in_library: true,
                ..Is::default()
            };
        }
        EffectOp::CopyPermanent { .. } => {
            is.token = true;
            is.many = more_than_one;
        }
        _ => {}
    }
    if let Some(to) = puts_somewhere(&step.op) {
        // "If it's a creature card, put it onto the battlefield": or it's still where it was.
        // What somebody may do is only spoken of when they did.
        let surely = step.gate.is_none();
        is.zone = to.filter(|_| surely);
    }
    is
}

/// "Exile a card from your graveyard".
fn is_one(step: &EffectStep) -> bool {
    let select = match &step.op {
        EffectOp::Exile { select, .. }
        | EffectOp::Move { select, .. }
        | EffectOp::Bounce { select, .. }
        | EffectOp::Sacrifice { select }
        | EffectOp::Discard { select, .. }
        | EffectOp::Destroy { select, .. }
        | EffectOp::Tap { select }
        | EffectOp::Untap { select }
        | EffectOp::PutCounters { select, .. } => select.choice_count.as_deref(),
        _ => None,
    };
    let one = Some(&Amount::Const { n: 1 });
    select == one || step.amount.as_deref() == one
}

/// Where this puts what it's about, `Some(None)` if that isn't known.
pub(super) fn puts_somewhere(op: &EffectOp) -> Option<Option<Zone>> {
    Some(match op {
        EffectOp::Destroy { .. }
        | EffectOp::Sacrifice { .. }
        | EffectOp::Discard { .. }
        | EffectOp::Mill => Some(Zone::Graveyard),
        EffectOp::Exile { .. } => Some(Zone::Exile),
        EffectOp::Bounce { .. } | EffectOp::Draw { .. } => Some(Zone::Hand),
        EffectOp::Move { to, .. } => *to,
        EffectOp::CreateToken { .. }
        | EffectOp::CopyPermanent { .. }
        | EffectOp::Manifest
        | EffectOp::ManifestDread
        | EffectOp::Cloak => Some(Zone::Battlefield),
        _ => return None,
    })
}

pub(super) fn of_target(target: Option<&TargetSpec>) -> Is {
    let Some(t) = target else {
        return Is::default();
    };
    let on_the_stack = t.filter.stack_kind.is_some();
    let mut is = of_filter(t.filter.types_any, t.filter.zones, false);
    if on_the_stack {
        is.zone = Some(Zone::Stack);
    }
    is.many = t.max > 1 || t.dynamic_count.is_some();
    is
}

/// "Whenever you attack this turn, create two tokens".
pub(super) fn makes_something_each_time(waits: &DelayedTriggerPayload) -> bool {
    let makes = |s: &EffectStep| {
        matches!(
            s.op,
            EffectOp::CreateToken { .. } | EffectOp::CopyPermanent { .. }
        )
    };
    waits.trigger.event != EventKind::PhaseBegin && waits.effect.iter().any(makes)
}

/// Whether a sentence speaks of something from before it.
pub(super) fn speaks_back(sentence: &str) -> bool {
    let words = sentence.split(|c: char| !c.is_ascii_alphabetic());
    let words: Vec<String> = words.map(str::to_ascii_lowercase).collect();
    let alone = ["it", "its", "them", "they"];
    let that =
        |w: &[String]| matches!(w[0].as_str(), "that" | "those") && Noun::of(&w[1]) != Noun::Other;
    words.iter().any(|w| alone.contains(&w.as_str())) || words.windows(2).any(that)
}

pub(super) fn meant(scope: &dyn ParserScope, word: Word) -> Ref {
    scope.meant(word, Need::Nothing).unwrap_or(Ref::SelfObj)
}

/// "The exiled card": by this ability, or else the one exiled with this card (CR 607.2a).
pub(super) fn exiled_card(scope: &dyn ParserScope) -> Ref {
    let by_this = scope.meant(Word::Exiled, Need::Nothing);
    by_this.unwrap_or(Ref::LinkedExile)
}

/// Where the condition of a trigger is read: only the event has been spoken of.
pub(super) struct OfTheEvent(pub Mentions);

impl ParserScope for OfTheEvent {
    fn meant(&self, word: Word, need: Need) -> Option<Ref> {
        self.0.meant(word, need, None)
    }
}
