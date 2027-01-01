//! Things and players: "another nontoken creature you control", "it", "that creature's controller".

use magic_ir::{
    AttachedHostRef, CardTypeMask, ColorMask, Compare, CompareOp, CounterTarget, FilterFlags,
    KeywordId, ObjectFilter, ObjectPredicate, ParityFilter, PlayerFilter, PlayerRef,
    PlayerRelation, Ref, RelativeControl, SelectionMod, Selector, Shared, StackTargetKind,
    StatKind, SubtypeId, SupertypeMask, TargetKind, TargetSpec, ThisTurn, Zone, ZoneMask,
};

use super::{GIVER, Words, name_of, raw, rest};

const TYPES: [(CardTypeMask, &str); 12] = [
    (CardTypeMask::ARTIFACT, "artifact"),
    (CardTypeMask::ENCHANTMENT, "enchantment"),
    (CardTypeMask::INSTANT, "instant"),
    (CardTypeMask::SORCERY, "sorcery"),
    (CardTypeMask::PLANESWALKER, "planeswalker"),
    (CardTypeMask::BATTLE, "battle"),
    (CardTypeMask::LAND, "land"),
    (CardTypeMask::CREATURE, "creature"),
    (CardTypeMask::KINDRED, "kindred"),
    (CardTypeMask::DUNGEON, "dungeon"),
    (CardTypeMask::EMBLEM, "emblem"),
    (CardTypeMask::CONSPIRACY, "conspiracy"),
];

const COLORS: [(ColorMask, &str); 6] = [
    (ColorMask::W, "white"),
    (ColorMask::U, "blue"),
    (ColorMask::B, "black"),
    (ColorMask::R, "red"),
    (ColorMask::G, "green"),
    (ColorMask::C, "colorless"),
];

const SUPERTYPES: [(SupertypeMask, &str); 5] = [
    (SupertypeMask::BASIC, "basic"),
    (SupertypeMask::LEGENDARY, "legendary"),
    (SupertypeMask::SNOW, "snow"),
    (SupertypeMask::WORLD, "world"),
    (SupertypeMask::ONGOING, "ongoing"),
];

const ZONES: [(ZoneMask, &str); 7] = [
    (ZoneMask::LIBRARY, "library"),
    (ZoneMask::HAND, "hand"),
    (ZoneMask::BATTLEFIELD, "battlefield"),
    (ZoneMask::GRAVEYARD, "graveyard"),
    (ZoneMask::EXILE, "exile"),
    (ZoneMask::COMMAND, "command zone"),
    (ZoneMask::STACK, "stack"),
];

/// Before the noun, or after it.
const FLAGS: [(FilterFlags, &str, &str); 50] = [
    (FilterFlags::TAPPED, "tapped", ""),
    (FilterFlags::UNTAPPED, "untapped", ""),
    (FilterFlags::ATTACKING, "attacking", ""),
    (FilterFlags::NOT_ATTACKING, "nonattacking", ""),
    (FilterFlags::BLOCKING, "blocking", ""),
    (FilterFlags::NOT_BLOCKING, "nonblocking", ""),
    (
        FilterFlags::ATTACKING_OR_BLOCKING,
        "attacking or blocking",
        "",
    ),
    (FilterFlags::UNBLOCKED_ATTACKER, "unblocked attacking", ""),
    (FilterFlags::NONTOKEN, "nontoken", ""),
    (FilterFlags::FACE_DOWN, "face-down", ""),
    (FilterFlags::FACE_UP, "face-up", ""),
    (FilterFlags::MULTICOLORED, "multicolored", ""),
    (FilterFlags::MONOCOLORED, "monocolored", ""),
    (FilterFlags::NOT_MULTICOLORED, "", "that isn't multicolored"),
    (FilterFlags::NOT_MONOCOLORED, "", "that isn't monocolored"),
    (FilterFlags::IS_COLORED, "colored", ""),
    (FilterFlags::IS_COLORLESS, "colorless", ""),
    (FilterFlags::HISTORIC, "historic", ""),
    (FilterFlags::MODIFIED, "modified", ""),
    (FilterFlags::NOT_MODIFIED, "unmodified", ""),
    (FilterFlags::OUTLAW, "outlaw", ""),
    (FilterFlags::EQUIPPED, "equipped", ""),
    (FilterFlags::NOT_EQUIPPED, "unequipped", ""),
    (FilterFlags::ENCHANTED, "enchanted", ""),
    (FilterFlags::NOT_ENCHANTED, "unenchanted", ""),
    (
        FilterFlags::ENCHANTED_OR_EQUIPPED,
        "enchanted or equipped",
        "",
    ),
    (FilterFlags::SADDLED, "saddled", ""),
    (FilterFlags::MONSTROUS, "monstrous", ""),
    (FilterFlags::NOT_MONSTROUS, "", "that isn't monstrous"),
    (FilterFlags::SUSPECTED, "suspected", ""),
    (FilterFlags::NOT_SUSPECTED, "", "that isn't suspected"),
    (FilterFlags::PREPARED, "prepared", ""),
    (FilterFlags::NOT_PREPARED, "unprepared", ""),
    (FilterFlags::RENOWNED, "renowned", ""),
    (FilterFlags::NOT_RENOWNED, "", "that isn't renowned"),
    (FilterFlags::GOADED, "goaded", ""),
    (FilterFlags::KICKED_SPELL, "kicked", ""),
    (FilterFlags::BARGAINED_SPELL, "bargained", ""),
    (FilterFlags::IS_COMMANDER, "", "that's a commander"),
    (FilterFlags::NOT_COMMANDER, "noncommander", ""),
    (FilterFlags::RING_BEARER, "", "that's a Ring-bearer"),
    (FilterFlags::HAS_ANY_COUNTER, "", "with a counter on it"),
    (FilterFlags::HAS_NO_COUNTER, "", "with no counters on it"),
    (FilterFlags::ENTERED_THIS_TURN, "", "that entered this turn"),
    (
        FilterFlags::NOT_ENTERED_THIS_TURN,
        "",
        "that didn't enter this turn",
    ),
    (
        FilterFlags::DEALT_DAMAGE_THIS_TURN,
        "",
        "that was dealt damage this turn",
    ),
    (FilterFlags::HAS_ADVENTURE, "", "that has an Adventure"),
    (
        FilterFlags::HAS_X_IN_MANA_COST,
        "",
        "with {X} in its mana cost",
    ),
    (FilterFlags::WAS_NOT_CAST, "", "that wasn't cast"),
    (
        FilterFlags::WITH_CYCLING_ABILITY,
        "",
        "with a cycling ability",
    ),
];

pub(super) fn list(names: &[&str], how: &str) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [first @ .., last] => format!("{} {how} {last}", first.join(", ")),
    }
}

pub(super) fn types(mask: CardTypeMask) -> Vec<&'static str> {
    if mask.contains(CardTypeMask::PERMANENT) {
        let more = TYPES.iter().filter(|(t, _)| mask.contains(*t));
        let more = more.filter(|(t, _)| !CardTypeMask::PERMANENT.contains(*t));
        return std::iter::once("permanent")
            .chain(more.map(|(_, n)| *n))
            .collect();
    }
    let has = TYPES.iter().filter(|(t, _)| mask.contains(*t));
    has.map(|(_, n)| *n).collect()
}

pub(super) fn colors(mask: ColorMask) -> Vec<&'static str> {
    let has = COLORS.iter().filter(|(c, _)| mask.contains(*c));
    has.map(|(_, n)| *n).collect()
}

pub(super) fn supertypes(mask: SupertypeMask) -> Vec<&'static str> {
    let has = SUPERTYPES.iter().filter(|(s, _)| mask.contains(*s));
    has.map(|(_, n)| *n).collect()
}

pub(super) fn zones(mask: ZoneMask) -> String {
    if mask == ZoneMask::ALL {
        return "any zone".into();
    }
    let has = ZONES.iter().filter(|(z, _)| mask.contains(*z));
    list(&has.map(|(_, n)| *n).collect::<Vec<_>>(), "or")
}

pub(super) fn zone(z: Zone) -> String {
    zones(ZoneMask::from_zone(z))
}

/// Whether the word says how many by itself, as "creatures" and "each creature" do.
fn many(word: &str) -> String {
    let (word, tail) = word.split_once(' ').map_or((word, ""), |(a, b)| (a, b));
    let tail = if tail.is_empty() {
        String::new()
    } else {
        format!(" {tail}")
    };
    let plural = match word {
        "Elf" => "Elves".into(),
        "Dwarf" => "Dwarves".into(),
        "Wolf" => "Wolves".into(),
        "Werewolf" => "Werewolves".into(),
        "Ally" | "Fairy" | "Harpy" | "Mercenary" | "Army" => {
            format!("{}ies", &word[..word.len() - 1])
        }
        w if w.ends_with('s') || w.ends_with("ch") || w.ends_with('x') => format!("{w}es"),
        w if w.ends_with('y') && !w.ends_with("ey") => format!("{}ies", &w[..w.len() - 1]),
        w => format!("{w}s"),
    };
    plural + &tail
}

/// "Its", "that player's".
pub(super) fn of(who: &str) -> String {
    match who.strip_prefix("it⟨") {
        Some(note) => format!("its⟨{note}"),
        None if who == "you" => "your".into(),
        None => format!("{who}'s"),
    }
}

/// "A" or "an".
pub(super) fn a(what: &str) -> String {
    let vowel =
        what.starts_with(['a', 'e', 'i', 'o', 'A', 'E', 'I', 'O']) || what.starts_with("un");
    match what.starts_with("another") || what == "one" || what.starts_with("one ") {
        true => what.to_string(),
        false => format!("{} {what}", if vowel { "an" } else { "a" }),
    }
}

/// The verb after who does it: "draw", or "each opponent draws".
pub(super) fn does(who: &str, verb: &str) -> String {
    if who == "you" || who.is_empty() {
        return verb.to_string();
    }
    if who.starts_with("they") || who.starts_with("up to") {
        return format!("{who} {verb}");
    }
    let (first, tail) = verb.split_once(' ').unwrap_or((verb, ""));
    let first = match first {
        "have" => "has".to_string(),
        "do" | "go" => format!("{first}es"),
        "may" | "can" | "can't" => first.to_string(),
        v if v.ends_with("ch") || v.ends_with("sh") || v.ends_with('s') => format!("{v}es"),
        v if v.ends_with('y') && !v.ends_with("ay") => format!("{}ies", &v[..v.len() - 1]),
        v => format!("{v}s"),
    };
    format!("{who} {first} {tail}").trim_end().to_string()
}

pub(super) fn shared(what: Shared) -> &'static str {
    match what {
        Shared::Color => "color",
        Shared::CreatureType => "creature type",
        Shared::CardType => "card type",
    }
}

impl Words<'_> {
    pub(super) fn keyword_name(&self, id: KeywordId) -> String {
        self.db.keyword_name(id).unwrap_or("⟦keyword?⟧").into()
    }

    /// "Escape for its mana cost and exile three other cards from your graveyard".
    pub(super) fn given(&self, given: &magic_ir::GivenKeyword) -> String {
        use magic_ir::GivenPrice;
        let name = self.keyword_name(given.keyword);
        let price = match &given.price {
            None => return name,
            Some(GivenPrice::Mana { cost }) => super::costs::mana(cost),
            Some(GivenPrice::ItsManaCost { less: 0 }) => "its mana cost".into(),
            Some(GivenPrice::ItsManaCost { less }) => format!("its mana cost less {{{less}}}"),
            Some(GivenPrice::ItsManaValue) => "its mana value".into(),
        };
        let plus = match given.plus.as_slice() {
            [] => String::new(),
            more => format!(" and {}", self.costs(more)),
        };
        format!("{name} for {price}{plus}")
    }

    pub(super) fn keyword_names(&self, ids: &[KeywordId]) -> String {
        let names: Vec<_> = ids.iter().map(|k| self.keyword_name(*k)).collect();
        list(&names.iter().map(String::as_str).collect::<Vec<_>>(), "and")
    }

    pub(super) fn subtype(&self, id: SubtypeId) -> &str {
        self.db.subtype_name(id).unwrap_or("⟦subtype?⟧")
    }

    pub(super) fn counter(&self, which: CounterTarget) -> String {
        match which {
            CounterTarget::Any => String::new(),
            CounterTarget::Each => "each".into(),
            CounterTarget::Specific(id) => self.counter_name(id),
        }
    }

    pub(super) fn counter_name(&self, id: magic_ir::CounterId) -> String {
        let name = self.db.counter_name(id).unwrap_or("⟦counter?⟧");
        match name.starts_with(['+', '-']) {
            true => name.into(),
            false => name.to_lowercase(),
        }
    }

    fn compared(&self, what: &str, c: &Compare) -> String {
        let n = self.amount(&c.value);
        match c.op {
            CompareOp::Ge => format!("with {what} {n} or greater"),
            CompareOp::Le => format!("with {what} {n} or less"),
            CompareOp::Eq => format!("with {what} {n}"),
            CompareOp::Gt => format!("with {what} greater than {n}"),
            CompareOp::Lt => format!("with {what} less than {n}"),
        }
    }

    /// "Nontoken creature you control", or "nontoken creatures you control".
    pub(super) fn kind(&self, f: &ObjectFilter, plural: bool) -> String {
        self.kind_of(f, plural, "")
    }

    /// The same where it's known what it can be at all: a "spell", a "card".
    pub(super) fn kind_of(&self, f: &ObjectFilter, plural: bool, noun: &str) -> String {
        let mut before: Vec<String> = Vec::new();
        let mut after: Vec<String> = Vec::new();
        if f.flags.contains(FilterFlags::OTHER) {
            before.push(if plural { "other" } else { "another" }.into());
        }
        let mut unsaid = f.flags - FilterFlags::OTHER - FilterFlags::TOKEN;
        for (flag, front, back) in FLAGS {
            if f.flags.contains(flag) {
                unsaid -= flag;
                match front.is_empty() {
                    true => after.push(back.into()),
                    false => before.push(front.into()),
                }
            }
        }
        if unsaid.contains(FilterFlags::CAST_OUTSIDE_HAND) {
            unsaid -= FilterFlags::CAST_OUTSIDE_HAND;
            after.push("cast from anywhere other than hand".into());
        }
        if unsaid.contains(FilterFlags::ARTIFACT_ENCHANTMENT_OR_TOKEN) {
            unsaid -= FilterFlags::ARTIFACT_ENCHANTMENT_OR_TOKEN;
            after.push("that's an artifact, enchantment, or token".into());
        }
        if !unsaid.is_empty() {
            after.push(format!("⟦flags {unsaid:?}⟧"));
        }
        for s in supertypes(f.supertypes_none) {
            before.push(format!("non{s}"));
        }
        // "Permanent card", "permanent spell".
        let spells = CardTypeMask::INSTANT | CardTypeMask::SORCERY;
        let lasting = f.types_none.contains(spells) && f.types_any.is_empty();
        let none = if lasting {
            f.types_none - spells
        } else {
            f.types_none
        };
        for t in types(none) {
            before.push(format!("non{t}"));
        }
        for c in colors(f.colors_none) {
            before.push(format!("non{c}"));
        }
        for s in &f.subtypes_none {
            before.push(format!("non-{}", self.subtype(*s)));
        }
        if !f.supertypes_any.is_empty() {
            before.push(list(&supertypes(f.supertypes_any), "or"));
        }
        if !f.colors_any.is_empty() {
            before.push(list(&colors(f.colors_any), "or"));
        }
        if !f.colors_all.is_empty() {
            before.push(list(&colors(f.colors_all), "and"));
        }

        // The noun.
        let sub: Vec<&str> = f.subtypes_any.iter().map(|s| self.subtype(*s)).collect();
        let all: Vec<&str> = f.subtypes_all.iter().map(|s| self.subtype(*s)).collect();
        let on_table = f.zones.is_empty() || f.zones.contains(ZoneMask::BATTLEFIELD);
        let on_stack = f.zones == ZoneMask::STACK;
        let mut any = types(f.types_any);
        let mut nouns: Vec<String> = all.iter().map(|s| (*s).to_string()).collect();
        if !sub.is_empty() {
            // "Goblin creature" says no more than "Goblin".
            let bare =
                plural && noun.is_empty() && f.types_any.is_empty() && f.types_all.is_empty();
            let each = sub.iter().map(|s| {
                match bare && on_table && !on_stack && s != sub.last().unwrap() {
                    true => many(s),
                    false => (*s).to_string(),
                }
            });
            let each: Vec<String> = each.collect();
            let how = if bare { "and" } else { "or" };
            nouns.push(list(
                &each.iter().map(String::as_str).collect::<Vec<_>>(),
                how,
            ));
        }
        nouns.extend(types(f.types_all).into_iter().map(String::from));
        if lasting {
            nouns.push("permanent".into());
        }
        let last = match (f.flags.contains(FilterFlags::TOKEN), f.stack_kind) {
            (true, _) => "token",
            (_, Some(StackTargetKind::Spell)) => "spell",
            (_, Some(StackTargetKind::Ability)) => "ability",
            (_, Some(StackTargetKind::ActivatedAbility)) => "activated ability",
            (_, Some(StackTargetKind::TriggeredAbility)) => "triggered ability",
            (_, Some(StackTargetKind::SpellOrAbility)) => "spell or ability",
            _ if on_stack => "spell",
            _ if !on_table => "card",
            _ => noun,
        };
        if last.is_empty() && any.is_empty() && nouns.is_empty() {
            let named_kinds = f
                .extra
                .iter()
                .any(|e| matches!(e, ObjectPredicate::AnyOf { .. }));
            any.push(if f.zones.is_empty() {
                "one"
            } else {
                "permanent"
            });
            if named_kinds {
                any.clear();
            }
        }
        let how = if plural && last.is_empty() {
            "and"
        } else {
            "or"
        };
        let any: Vec<String> = match last.is_empty() && plural {
            true => any.into_iter().map(many).collect(),
            false => any.into_iter().map(String::from).collect(),
        };
        let any = list(&any.iter().map(String::as_str).collect::<Vec<_>>(), how);
        let mut noun = nouns.join(" ");
        if !any.is_empty() {
            noun = format!("{noun} {any}");
        } else if plural && last.is_empty() && !noun.is_empty() {
            let (head, tail) = noun.rsplit_once(' ').unwrap_or(("", &noun));
            noun = format!("{head} {}", many(tail));
        }
        if !last.is_empty() {
            noun += &format!(" {}", if plural { many(last) } else { last.into() });
        }

        for e in &f.extra {
            if let ObjectPredicate::AnyOf { filters } = e {
                let each: Vec<_> = filters.iter().map(|f| self.kind(f, plural)).collect();
                let one_of = list(&each.iter().map(String::as_str).collect::<Vec<_>>(), "or");
                noun = match noun.trim().is_empty() {
                    true => one_of,
                    false => format!("{noun} that's {one_of}"),
                };
            }
        }

        match f.controller {
            None | Some(RelativeControl::All | RelativeControl::Any) => {}
            Some(RelativeControl::You) => after.insert(0, "you control".into()),
            Some(RelativeControl::Opponent) if !plural => {
                after.insert(0, "an opponent controls".into());
            }
            Some(_) => after.insert(0, "your opponents control".into()),
        }
        let elsewhere = f.zones - ZoneMask::BATTLEFIELD - ZoneMask::STACK;
        let whose = match f.owner {
            Some(RelativeControl::You) => "your",
            Some(RelativeControl::Opponent) => "an opponent's",
            Some(RelativeControl::Opponents) => "your opponents'",
            _ => "a",
        };
        if elsewhere.is_empty() {
            match f.owner {
                None | Some(RelativeControl::All | RelativeControl::Any) => {}
                Some(RelativeControl::You) => after.insert(0, "you own".into()),
                Some(_) => after.insert(0, "an opponent owns".into()),
            }
        } else {
            let also = if f.zones == elsewhere {
                ""
            } else {
                "on the battlefield or "
            };
            let there = match elsewhere == ZoneMask::EXILE {
                true if whose == "a" => "in exile".into(),
                true if whose == "your" => "in exile you own".into(),
                true => "in exile an opponent owns".into(),
                false => format!("in {whose} {}", zones(elsewhere)),
            };
            after.insert(0, format!("{also}{there}"));
        }
        if let Some(c) = &f.mana_value {
            after.push(self.compared("mana value", c));
        }
        if let Some(c) = &f.power {
            after.push(self.compared("power", c));
        }
        if let Some(c) = &f.toughness {
            after.push(self.compared("toughness", c));
        }
        after.extend(f.extra.iter().map(|e| {
            let which = self.which(e);
            match plural {
                true => which.replace("that shares ", "that share "),
                false => which,
            }
        }));
        const SAID: &str = "zones stack_kind types_any types_all types_none supertypes_any \
            supertypes_none colors_any colors_all colors_none subtypes_any \
            subtypes_all subtypes_none controller owner flags mana_value power \
            toughness extra";
        let words = before.into_iter().chain([noun]).chain(after);
        let words: Vec<String> = words.map(|w| w.trim().to_string()).collect();
        let words = words.join(" ").replace("  ", " ");
        words.trim().to_string() + &rest(f, SAID)
    }

    /// The rarer things a filter can ask, after the noun.
    fn which(&self, p: &ObjectPredicate) -> String {
        use ObjectPredicate as P;
        match p {
            P::NotSelf => "other than ~".into(),
            P::AnyOf { .. } => String::new(),
            P::NoneOf { filters } => {
                let each: Vec<_> = filters.iter().map(|f| self.kind(f, false)).collect();
                let each = list(&each.iter().map(String::as_str).collect::<Vec<_>>(), "or");
                format!("that isn't {each}")
            }
            P::Named { name } => format!("named {name}"),
            P::ControllerRef { player } => format!("{} controls", self.player(player)),
            P::OwnerRef { player } => format!("{} owns", self.player(player)),
            P::ControlledByEnchantedPlayer => "enchanted player controls".into(),
            P::ControlledByChosenPlayer => "the chosen player controls".into(),
            P::DifferentControllers => "controlled by different players".into(),
            P::HasKeywords { keywords } => format!("with {}", self.keyword_names(keywords)),
            P::LacksKeywords { keywords } => format!("without {}", self.keyword_names(keywords)),
            P::HasCounter { counter, n } if *n > 1 => {
                format!("with {n} or more {} counters on it", self.counter(*counter))
            }
            P::HasCounter { counter, .. } => {
                format!(
                    "with {} on it",
                    a(&format!("{} counter", self.counter(*counter)))
                )
            }
            P::LacksCounter { counter } => {
                format!(
                    "without {} on it",
                    a(&format!("{} counter", self.counter(*counter)))
                )
            }
            P::ExiledWithSelf => "exiled with ~".into(),
            P::CreatedWithSelf => "created with ~".into(),
            P::CrewedSourceThisTurn => "that crewed or saddled ~ this turn".into(),
            P::ThisTurn { did, not } => {
                let did: Vec<&str> = did
                    .iter()
                    .map(|did| match did {
                        ThisTurn::Attacked => "attacked",
                        ThisTurn::Blocked => "blocked",
                        ThisTurn::WasBlocked => "was blocked",
                        ThisTurn::DealtDamage => "dealt damage",
                        ThisTurn::DealtDamageToYou => "dealt damage to you",
                    })
                    .collect();
                let not = if *not { "it's not true that it " } else { "" };
                format!("that {not}{} this turn", list(&did, "or"))
            }
            P::MostVotes => "with the most votes or tied for it".into(),
            P::ExiledByAnyPlayer => "exiled by anyone".into(),
            P::ChosenObject => "that was chosen".into(),
            P::AttachedToRef { host } => match host {
                AttachedHostRef::SelfObj => "attached to ~".into(),
                AttachedHostRef::AttachedTo => format!("attached to {}", self.host),
                AttachedHostRef::HostOfSelf => "~ is attached to".into(),
                AttachedHostRef::ReanimatedBySelf => "put onto the battlefield with ~".into(),
            },
            P::AttackingYou => "attacking you".into(),
            P::AttackingAnOpponent => "attacking an opponent".into(),
            P::HasAttached { filter } => {
                format!("with {} attached to it", self.kind(filter, false))
            }
            P::OfChosenType => "of the chosen type".into(),
            P::NotOfChosenType => "that isn't of the chosen type".into(),
            P::OfChosenColor => "of the chosen color".into(),
            P::OfChosenName => "with the chosen name".into(),
            P::SameNameAs { of } => format!("with the same name as {}", self.thing(of)),
            P::OtherThan { of } => format!("⟨other than {}⟩", self.thing(of)),
            P::NotSameNameAs { of } => format!("with a different name than {}", self.thing(of)),
            P::SharesTypeWithCommander => "that shares a creature type with your commander".into(),
            P::SharesWith { what, of } => {
                format!("that shares a {} with {}", shared(*what), self.thing(of))
            }
            P::SharesWithAny { what, with } => {
                let with = a(&self.kind(with, false));
                format!("that shares a {} with {with}", shared(*what))
            }
            P::Targets { of } => format!("that targets {}", self.thing(of)),
            P::TargetsFilter { filter } => format!("that targets {}", a(&self.kind(filter, false))),
            P::TargetsYouOrFilter { filter } => {
                format!("that targets you or {}", a(&self.kind(filter, false)))
            }
            P::TargetsPlayer { player } => format!("that targets {}", self.players(player)),
            P::ManaValueParity {
                parity: ParityFilter::Odd,
            } => "with an odd mana value".into(),
            P::ManaValueParity {
                parity: ParityFilter::Even,
            } => "with an even mana value".into(),
            P::WithSingleTarget => "with a single target".into(),
            P::SingleTargetFilter { filter } => {
                format!("that targets only {}", a(&self.kind(filter, false)))
            }
            P::AbilitySourceFilter { filter } => format!("from {}", a(&self.kind(filter, false))),
            P::CastFromZones { zones: z } => format!("cast from {}", zones(*z)),
            P::ManaCostIs { costs } => {
                let all: Vec<_> = costs.iter().map(ToString::to_string).collect();
                format!("with mana cost {}", all.join(" or "))
            }
            P::ManaValueLteEventAmount => "with mana value that much or less".into(),
            P::PowerGreaterThanBase => "with power greater than its base power".into(),
            P::PowerEqualsToughness => "with power equal to its toughness".into(),
            P::ToughnessGreaterThanPower => "with toughness greater than its power".into(),
            P::PowerOrToughness { cmp } => self.compared("power or toughness", cmp),
            P::BasePowerOrToughness { cmp } => self.compared("base power or toughness", cmp),
            P::DealtDamageByAttachedThisTurn => {
                "dealt damage by equipped creature this turn".into()
            }
            P::Most {
                stat,
                least,
                among,
                theirs,
            } => {
                let most = if *least { "least" } else { "greatest" };
                let whose = if *theirs { " they have" } else { "" };
                let among = self.kind(among, true);
                format!("with the {most} {} among {among}{whose}", stat_name(*stat))
            }
            P::EnteredGraveyardFromBattlefieldThisTurn => {
                "put there from the battlefield this turn".into()
            }
            P::PutIntoGraveyardFromNonBattlefieldThisTurn => {
                "put there from anywhere other than the battlefield this turn".into()
            }
            other => raw(other),
        }
    }

    pub(super) fn target(&self, index: u16) -> String {
        let specs = self.targets.borrow();
        let Some(spec) = specs.get(usize::from(index)) else {
            return format!("⟦target {index}?⟧");
        };
        let bit = 1u32 << index.min(31);
        let what = self.target_spec(spec);
        if self.aimed.get() & bit != 0 {
            return format!("that one⟨{what}⟩");
        }
        self.aimed.set(self.aimed.get() | bit);
        what
    }

    pub(super) fn target_spec(&self, t: &TargetSpec) -> String {
        let plural = t.max > 1;
        let mut out = String::new();
        if let Some(n) = &t.dynamic_count {
            let up_to = if t.dynamic_up_to { "up to " } else { "" };
            out += &format!("{up_to}{} ", self.amount(n));
        } else {
            match (t.min, t.max) {
                (1, 1) => {}
                (0, 99..) => out += "any number of ",
                (1, 99..) => out += "one or more ",
                (0, n) => out += &format!("up to {n} "),
                (a, b) if a == b => out += &format!("{b} "),
                (1, 2) => out += "1 or 2 ",
                (1, 3) => out += "1, 2, or 3 ",
                (a, b) => out += &format!("{a} to {b} "),
            }
        }
        if t.other_target {
            out += "another ";
        }
        let who = t.player.as_ref().map(|p| match p.relation {
            PlayerRelation::Opponent | PlayerRelation::EachOpponent => "opponent",
            PlayerRelation::You => "you",
            _ => "player",
        });
        let damageable = CardTypeMask::CREATURE | CardTypeMask::PLANESWALKER;
        let f = &t.filter;
        let bare = f.controller.is_none() && f.flags.is_empty() && f.extra.is_empty();
        out += &match t.kind {
            TargetKind::Player => format!("target {}", who.unwrap_or("player")),
            TargetKind::ObjectOrPlayer if f.types_any.contains(damageable) && bare => {
                format!("any target⟨{}⟩", who.unwrap_or("player"))
            }
            TargetKind::ObjectOrPlayer => {
                format!(
                    "target {} or {}",
                    self.kind(f, plural),
                    who.unwrap_or("player")
                )
            }
            TargetKind::Object => {
                let what = self.kind(f, plural);
                match what.strip_prefix("another ") {
                    Some(what) => format!("another target {what}"),
                    None => format!("target {what}"),
                }
            }
        };
        let mark = |on: bool, words: &str| {
            if on {
                format!(" {words}")
            } else {
                String::new()
            }
        };
        out += &mark(t.same_owner, "from a single player's graveyard");
        out += &mark(t.with_single_target, "with a single target");
        let each = [(t.per_opponent, "opponent"), (t.per_player, "player")];
        for (_, who) in each.iter().filter(|(one, _)| *one) {
            let many = if t.min == 0 { "up to 1" } else { "1" };
            out += &format!(" ⟨{many} for each {who}⟩");
        }
        out += &mark(t.different_controllers, "controlled by different players");
        if let Some(what) = t.sharing {
            out += &format!(" that share a {}", shared(what));
        }
        out += &mark(t.chosen_by_event_player, "of that player's choice");
        out += &mark(t.also_spells, "or spell");
        if let Some(n) = &t.max_total_mana_value {
            let n = self.amount(n);
            out += &format!(" with total mana value {n} or less");
        }
        if let Some(c) = &t.condition {
            out += &format!(" ⟨only if {}⟩", self.condition(c));
        }
        if let Some(n) = &t.divide_total {
            out += &format!(" ⟨{} divided⟩", self.amount(n));
        }
        const SAID: &str = "kind filter player min max same_owner condition other_target \
            divide_total with_single_target dynamic_count dynamic_up_to \
            max_total_mana_value also_spells per_opponent per_player different_controllers \
            chosen_by_event_player sharing zones";
        out + &rest(t, SAID)
    }

    pub(super) fn it(&self, name: &str) -> String {
        if let Some(one) = name.strip_suffix(magic_ir::ALL_PLAYERS) {
            return format!("all of {}", self.it(one));
        }
        let bound = self.bound.borrow();
        match bound.iter().rev().find(|(n, _)| n == name) {
            Some((_, what)) => format!("it⟨{what}⟩"),
            None if name == magic_ir::DAMAGED => "what was dealt damage this way".into(),
            None => format!("it⟨{name}?⟩"),
        }
    }

    pub(super) fn thing(&self, r: &Ref) -> String {
        match r {
            Ref::SelfObj => "~".into(),
            Ref::Giver { .. } => GIVER.into(),
            Ref::Target { index } => self.target(*index),
            Ref::Binding { name } => self.it(name),
            Ref::EventObject => format!("it⟨{}⟩", self.event.borrow()),
            Ref::Affected => "it⟨each one of those⟩".into(),
            Ref::AttachedTo => self.host.clone(),
            Ref::LinkedExile => "the exiled card".into(),
            Ref::Sacrificed => "the sacrificed one".into(),
            Ref::Revealed => "the revealed card".into(),
        }
    }

    pub(super) fn player(&self, p: &PlayerRef) -> String {
        match p {
            PlayerRef::You => "you".into(),
            PlayerRef::ControllerOf { of: x } => format!("{} controller", of(&self.thing(x))),
            PlayerRef::OwnerOf { of: x } => format!("{} owner", of(&self.thing(x))),
            PlayerRef::Target { index } => self.target(*index),
            PlayerRef::ActivePlayer => "the player whose turn it is".into(),
            PlayerRef::EventPlayer => "that player".into(),
            PlayerRef::DefendingPlayer => "defending player".into(),
            PlayerRef::ChosenOpponent => "the chosen opponent".into(),
            PlayerRef::EachLoopPlayer => "that player⟨of each⟩".into(),
            PlayerRef::PlayerToYourRight => "the player to your right".into(),
        }
    }

    pub(super) fn players(&self, p: &PlayerFilter) -> String {
        match p.relation {
            PlayerRelation::You => "you",
            PlayerRelation::Opponent => "an opponent",
            PlayerRelation::EachOpponent => "each opponent",
            PlayerRelation::EachPlayer => "each player",
            PlayerRelation::Any => "a player",
            PlayerRelation::Target => "target player",
            PlayerRelation::Chosen => "the chosen player",
        }
        .into()
    }

    /// What a step does something to, or who does it.
    pub(super) fn selector(&self, s: &Selector) -> String {
        match s {
            Selector::SelfObj => "~".into(),
            Selector::Giver { .. } => GIVER.into(),
            Selector::Binding { name } => self.it(name),
            Selector::Target { index } => self.target(*index),
            Selector::All { filter } => format!("all {}", self.kind(filter, true)),
            Selector::Player { filter } => self.players(filter),
            Selector::PlayerRef { player } => self.player(player),
            Selector::EventObject => format!("it⟨{}⟩", self.event.borrow()),
            Selector::AttachedTo => self.host.clone(),
            Selector::LibraryTop { player } => {
                let whose = player.as_ref().map_or("your".into(), |p| self.whose(p));
                format!("the top card of {whose} library")
            }
            Selector::None => String::new(),
        }
    }

    pub(super) fn whose(&self, p: &PlayerRef) -> String {
        match p {
            PlayerRef::You => "your".into(),
            p => of(&self.player(p)),
        }
    }

    /// The same, when only some of them are picked: "up to two creatures you control".
    pub(super) fn picked(&self, s: &Selector, select: &SelectionMod) -> String {
        if select.is_empty() {
            return self.selector(s);
        }
        let from = match s {
            Selector::All { filter } => Some(&**filter),
            _ => None,
        };
        let n = select.choice_count.as_ref().map(|n| self.amount(n));
        let one = n.as_deref() == Some("1");
        let what = match (from, &select.filter) {
            (Some(f), None) => self.kind(f, !one),
            (Some(f), Some(g)) => format!("{} ⟨{}⟩", self.kind(f, !one), self.kind(g, false)),
            (None, Some(g)) => self.kind(g, !one),
            (None, None) => String::new(),
        };
        let what = match n {
            Some(_) if one && !select.up_to => a(&what),
            Some(n) if select.up_to && n != "any number of" => format!("up to {n} {what}"),
            Some(n) => format!("{n} {what}"),
            None if select.up_to => format!("any number of {what}"),
            None if from.is_some() => format!("all {what}"),
            None => what,
        };
        let who = match select.chooser {
            None => "",
            Some(magic_ir::ChooserOverride::You) => " of your choice",
            Some(magic_ir::ChooserOverride::Opponent) => " of an opponent's choice",
            Some(magic_ir::ChooserOverride::EventPlayer) => " of that player's choice",
        };
        let random = if select.at_random { " at random" } else { "" };
        let of = match from {
            Some(_) => String::new(),
            None => match s {
                Selector::None | Selector::Player { .. } | Selector::PlayerRef { .. } => {
                    String::new()
                }
                s => format!(" from {}", self.selector(s)),
            },
        };
        format!("{what}{of}{who}{random}")
    }
}

pub(super) fn stat_name(s: StatKind) -> String {
    name_of(&s)
}

/// Not used by a filter, but by whoever asks for one of several kinds.
pub(super) fn relative(r: RelativeControl) -> &'static str {
    match r {
        RelativeControl::You => "you",
        RelativeControl::Opponent | RelativeControl::Opponents => "an opponent",
        RelativeControl::All | RelativeControl::Any => "a player",
    }
}

/// "A nonland card name".
pub(super) fn name_to_choose(of: magic_ir::NameOf) -> String {
    let words = |mask: CardTypeMask| {
        let has = TYPES.iter().filter(move |(t, _)| mask.contains(*t));
        has.map(|(_, word)| *word)
    };
    let not = words(of.not).map(|t| format!("non{t}"));
    let mut kinds: Vec<_> = not.chain(words(of.types).map(String::from)).collect();
    kinds.push("card name".into());
    let what = a(&kinds.join(" "));
    match of.not_basic_land {
        true => format!("{what} other than a basic land card name"),
        false => what,
    }
}
