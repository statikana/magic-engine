//! Keywords that stand for a sentence. "Prowess" is compiled as "Whenever you cast a noncreature
//! spell, this creature gets +1/+1 until end of turn", so the engine needs to know nothing about it.
//!
//! The keyword itself stays on the card: other cards ask for it, and players read it. What neither
//! the engine nor a sentence here covers is in [`NOT_PLAYED`], and then the card says so.

use magic_ir::{
    AbilityDef, Amount, CardTypeMask, CastFreeSpec, Compare, CompareOp, Condition, CostDef,
    CostObjectTarget, CountersFor, CrewSaddleScope, EffectOp, EffectStep, EtbChoiceSpec,
    EventDetail, EventKind, ExileUntilHitAction, ExileUntilRest, ExileUntilSpec, FilterFlags,
    GiftKind, KeywordDef, KeywordId, NamedAltCostKind, ObjectFilter, OptionalMode, OptionalSpec,
    PerOpponentAttackMode, PlayerRef, Ref, ReplacementWith, Selector, Span, SpellAbility, StatKind,
    StaticBody, StepGate, TriggerSubject, TriggeredAbility, ZoneMask,
};

use super::ParseCtx;
use super::card::compile_permanent_group;
use super::cost::parse_cost_list;
use super::effect::make_step;
use crate::normalize::{NormalizedLine, normalize_face};

/// Keywords nobody carries out yet, by how many cards have them. A card with one isn't automatic.
/// When you add one to the engine or below, play it in `magic-cli/tests/cards_as_written.rs`.
const NOT_PLAYED: &[&str] = &[
    "daybound",
    "nightbound",
    "splice",
    "sneak",
    "assist",
    "awaken",
    "cipher",
    "teamwork",
    "champion",
    "craft",
    "soulbond",
    "beam me up",
    "enlist",
    "haunt",
    "ripple",
    "paradigm",
    "epic",
    "more than meets the eye",
    "aura swap",
    "compleated",
    "transfigure",
    "storied",
    "encore",
    "reconfigure",
    "mutate",
    "impending",
];

pub(super) fn is_played(keyword: &str) -> bool {
    !NOT_PLAYED.contains(&keyword)
}

fn number(n: i32) -> String {
    const WORDS: [&str; 11] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    usize::try_from(n)
        .ok()
        .and_then(|i| WORDS.get(i))
        .map_or_else(|| n.to_string(), |w| (*w).to_string())
}

/// CR 702.21a. The engine knows a ward ability by these words.
const WARD: &str = "Whenever ~ becomes the target of a spell or ability an opponent controls, counter that spell or ability unless that player";

/// "{2}", "Pay 3 life", "Discard a card": "pays {2}", "pays 3 life", "discards a card".
fn as_somebody_does(price: &str) -> String {
    let price = price.trim().trim_end_matches('.');
    if price.starts_with('{') {
        return format!("pays {price}");
    }
    let (verb, rest) = price.split_once(' ').unwrap_or((price, ""));
    format!("{}s {rest}", verb.to_ascii_lowercase())
}

/// CR 702.40a, 702.69a, 702.144a: what these do is said of "this spell", or of any that has them from
/// something else ([`given_when_cast`]).
fn when_cast(name: &str) -> Option<&'static str> {
    Some(match name {
        "storm" => {
            "copy it for each other spell cast before it this turn. You may choose new targets for the copies."
        }
        "gravestorm" => {
            "copy it for each permanent put into a graveyard from the battlefield this turn. You may choose new targets for the copies."
        }
        // [`finish_cast`] says the rest.
        "cascade" => "draw a card.",
        "demonstrate" => {
            "copy it. You may choose new targets for the copy. Choose an opponent. That player draws a card."
        }
        _ => return None,
    })
}

/// "The next spell you cast this turn has cascade": what happens when it's cast, and the rest of it.
#[allow(clippy::type_complexity)]
pub(super) fn once_cast(name: &str) -> Option<(&'static str, Box<dyn Fn(&mut Vec<EffectStep>)>)> {
    let says = when_cast(name).filter(|_| name != "demonstrate")?;
    let cascades = name == "cascade";
    let finish = move |steps: &mut Vec<EffectStep>| {
        if cascades {
            *steps = vec![cascade(Ref::EventObject)];
        }
    };
    Some((says, Box::new(finish)))
}

/// The rest of [`when_cast`], where a sentence can't say it.
fn finish_cast(name: &str, spell: Ref, t: &mut TriggeredAbility) {
    match name {
        "cascade" => t.effect = vec![cascade(spell)],
        // CR 702.144a: "You may copy it. If you do, choose an opponent. That player copies it too."
        "demonstrate" => {
            let [yours, whose, theirs] = &mut t.effect[..] else {
                return;
            };
            *theirs = yours.clone();
            theirs.actor = Some(PlayerRef::ChosenOpponent);
            yours.optional = Some(OptionalSpec {
                chooser: PlayerRef::You,
                cost: Vec::new(),
                mode: OptionalMode::DoIfPaid,
            });
            for step in [whose, theirs] {
                step.gate = Some(StepGate::IfPrecedingAccepted { step_index: 0 });
            }
        }
        _ => {}
    }
}

/// What a keyword lets you pay on top, as a sentence, and what comes of it ([`priced`]). For squad,
/// offspring and replicate the price stands after the keyword.
fn on_top(name: &str, n: i32) -> Option<(String, &'static str)> {
    let copy = "When you cast this spell, copy it. You may choose new targets for the copy.";
    let (price, then) = match name {
        // CR 702.157a
        "squad" => (
            "pay {1}".into(),
            "When ~ enters, create a token that's a copy of it.",
        ),
        // CR 702.175a
        "offspring" => (
            "pay {1}".into(),
            "When ~ enters, create a token that's a copy of it, except it's 1/1.",
        ),
        // CR 702.56a
        "replicate" => ("pay {1}".into(), copy),
        // CR 702.153a
        "casualty" => (
            format!("sacrifice a creature with power {n} or greater"),
            copy,
        ),
        // CR 702.78a
        "conspire" => (
            "tap two untapped creatures you control that share a color with this spell".into(),
            copy,
        ),
        _ => return None,
    };
    let price = format!("As an additional cost to cast this spell, you may {price}.");
    Some((price, then))
}

fn is_often(name: &str) -> bool {
    matches!(name, "squad" | "replicate")
}

/// If it was paid, and for each time it was. `of` is this spell, or one that has the keyword from here.
fn priced(name: &str, of: Ref, t: &mut TriggeredAbility) {
    let times = || {
        Box::new(Amount::ExtraPaid {
            nth: 0,
            of: of.clone(),
        })
    };
    t.condition = Some(Box::new(Condition::Compare {
        left: times(),
        op: CompareOp::Ge,
        right: Box::new(Amount::Const { n: 1 }),
    }));
    if is_often(name) {
        for step in &mut t.effect {
            match &mut step.op {
                EffectOp::CopySpell { count, .. } => *count = Some(times()),
                _ => step.amount = Some(times()),
            }
        }
    }
}

/// "Each noncreature spell you cast has conspire", "creature spells you cast have offspring {2}".
pub(super) fn on_top_of_spells(
    ctx: &mut ParseCtx<'_>,
    text: &str,
    spells: &ObjectFilter,
) -> Option<StaticBody> {
    let lower = text.to_ascii_lowercase();
    let names = ["squad", "offspring", "replicate", "casualty", "conspire"];
    let name = names.into_iter().find(|n| lower.starts_with(n))?;
    let rest = text[name.len()..].trim();
    let n = rest.parse::<i32>().ok();
    if name == "casualty" && n.is_none() {
        return None;
    }
    let (sentence, _) = on_top(name, n.unwrap_or(0))?;
    // "Each Sliver spell you cast has replicate. The replicate cost is equal to its mana cost."
    let its_mana_cost = name == "replicate" && rest.is_empty();
    let priced = matches!(name, "squad" | "offspring" | "replicate");
    let price = if its_mana_cost {
        Vec::new()
    } else if priced {
        let mut sub = ctx.with_normalized_text(rest);
        let price = parse_cost_list(rest, 0, &mut sub);
        if price.defs.is_empty() || !price.unparsed.is_empty() {
            return None;
        }
        price.defs
    } else if n.is_some() || rest.is_empty() {
        let said = says(ctx, &sentence);
        said.iter().find_map(optional_price)?
    } else {
        return None;
    };
    Some(StaticBody::ExtraPrice {
        keyword: ctx.interner.intern_keyword(name),
        price,
        often: is_often(name),
        of_spells: Some(Box::new(spells.clone())),
        its_mana_cost,
    })
}

/// The price in "as an additional cost to cast this spell, you may ...".
fn optional_price(ab: &AbilityDef) -> Option<Vec<CostDef>> {
    let AbilityDef::Static(s) = ab else {
        return None;
    };
    match &s.static_def.body {
        StaticBody::AdditionalCastCost { costs } => match &costs[..] {
            [CostDef::Optional { cost }] => Some(cost.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// CR 702.165a: "If that's another creature, it also gains the non-backup abilities of this creature
/// printed below this one until end of turn." Says whether all of them can be given.
pub(super) fn gives_what_is_below(
    ctx: &mut ParseCtx<'_>,
    lines: &[NormalizedLine],
    abilities: &mut [AbilityDef],
) -> bool {
    let backup = |ctx: &ParseCtx<'_>, ab: &AbilityDef| match ab {
        AbilityDef::Keyword(k) => {
            (ctx.interner.keyword_name(k.keyword.keyword) == Some("backup")).then_some(k.span)
        }
        _ => None,
    };
    let within = |line: &NormalizedLine, span: Span| {
        line.span.start <= span.start && span.end <= line.span.end
    };
    for at in 0..abilities.len() {
        let Some(span) = backup(ctx, &abilities[at]) else {
            continue;
        };
        let mut keywords = Vec::new();
        let mut quotes = Vec::new();
        for line in lines.iter().skip_while(|l| !within(l, span)).skip(1) {
            let mut all = abilities.iter();
            let text = line.body.trim();
            if all.any(|a| matches!(a, AbilityDef::Keyword(k) if within(line, k.span))) {
                let text = text.trim_end_matches('.').to_ascii_lowercase();
                if !text.starts_with("backup ") {
                    keywords.push(text);
                }
            } else {
                quotes.push(format!("\"{text}\""));
            }
        }
        let all: Vec<String> = keywords.into_iter().chain(quotes).collect();
        let list = match &all[..] {
            [] => continue,
            [one] => one.clone(),
            [first @ .., last] => format!("{}, and {last}", first.join(", ")),
        };
        let text = format!(
            "When ~ enters, put a +1/+1 counter on target creature. That creature gains {list} until end of turn."
        );
        let mut said = says(ctx, &text);
        let (Some(AbilityDef::Triggered(given)), None) = (said.pop(), said.pop()) else {
            return false;
        };
        let another = Condition::MatchesFilter {
            target: Some(Ref::Target { index: 0 }),
            filter: Box::new(ObjectFilter {
                flags: FilterFlags::OTHER,
                ..Default::default()
            }),
            any: false,
        };
        let Some(AbilityDef::Triggered(t)) = abilities.get_mut(at + 1) else {
            return false;
        };
        let many = t.effect.first().and_then(|put| put.amount.clone());
        t.effect = given.effect;
        for (i, step) in t.effect.iter_mut().enumerate() {
            step.span = span;
            if i == 0 {
                step.amount.clone_from(&many);
                continue;
            }
            step.gate = Some(StepGate::Condition {
                condition: Box::new(another.clone()),
            });
        }
    }
    true
}

/// Each price on a card has its own number, and what comes of it stands after it (CR 702.157b).
pub(super) fn number_prices(abilities: &mut [AbilityDef]) {
    let mut next = 0;
    let mut this = None;
    for ab in abilities {
        match (ab, this) {
            (AbilityDef::Static(s), _) => {
                if matches!(s.static_def.body, StaticBody::ExtraPrice { .. }) {
                    this = Some(next);
                    next += 1;
                }
            }
            (AbilityDef::Triggered(t), Some(of)) => {
                let number = |a: &mut Amount| {
                    if let Amount::ExtraPaid { nth, .. } = a {
                        *nth = of;
                    }
                };
                if let Some(Condition::Compare { left, .. }) = t.condition.as_deref_mut() {
                    number(left);
                }
                for step in &mut t.effect {
                    step.amount.as_deref_mut().into_iter().for_each(number);
                    if let EffectOp::CopySpell { count, .. } = &mut step.op {
                        count.as_deref_mut().into_iter().for_each(number);
                    }
                }
            }
            _ => {}
        }
    }
}

/// "a +1/+1 counter", "two +1/+1 counters"
fn counters(n: i32, kind: &str) -> String {
    match n {
        1 => format!("a {kind} counter"),
        _ => format!("{} {kind} counters", number(n)),
    }
}

/// "a 1/1 Servo token", "two 1/1 Servo tokens"
fn tokens(n: i32, what: &str, with: &str) -> String {
    match n {
        1 => format!("a {what} creature token{with}"),
        _ => format!("{} {what} creature tokens{with}", number(n)),
    }
}

fn sentences(
    name: &str,
    k: &KeywordDef,
    cost: &str,
    types: CardTypeMask,
    mana_value: u32,
) -> Option<Vec<String>> {
    let n = k.n.unwrap_or(1);
    let sorcery = "Activate only as a sorcery.";
    let one = |s: String| Some(vec![s]);
    let needs_cost = |s: String| (!cost.is_empty()).then(|| vec![s]);
    let attacks_with = |what: &str, on: &str| {
        one(format!(
            "When ~ enters, create a {what} creature token, then attach ~ to it.{on}"
        ))
    };
    match name {
        "cycling" => needs_cost(format!("{cost}, Discard this card: Draw a card.")),
        "basic landcycling" | "landcycling" | "typecycling" => {
            let what = k.cycling_desc.as_deref()?;
            let a = if what.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" };
            needs_cost(format!(
                "{cost}, Discard this card: Search your library for {a} {what} card, reveal it, put it into your hand, then shuffle."
            ))
        }
        "crew" => one(format!(
            "Tap any number of other untapped creatures you control with total power {n} or greater: ~ becomes an artifact creature until end of turn."
        )),
        "saddle" => one(format!(
            "Tap any number of other untapped creatures you control with total power {n} or greater: Saddle ~. {sorcery}"
        )),
        "unearth" => needs_cost(format!(
            "{cost}: Return this card from your graveyard to the battlefield. It gains haste. Exile it at the beginning of the next end step. {sorcery}"
        )),
        "level up" => needs_cost(format!("{cost}: Put a level counter on ~. {sorcery}")),
        "outlast" => needs_cost(format!("{cost}, {{T}}: Put a +1/+1 counter on ~. {sorcery}")),
        "embalm" => needs_cost(format!(
            "{cost}, Exile this card from your graveyard: Create a token that's a copy of it, except it's white, has no mana cost, and it's a Zombie in addition to its other types. {sorcery}"
        )),
        "eternalize" => needs_cost(format!(
            "{cost}, Exile this card from your graveyard: Create a token that's a copy of it, except it's black, it's 4/4, has no mana cost, and it's a Zombie in addition to its other types. {sorcery}"
        )),
        "scavenge" => needs_cost(format!(
            "{cost}, Exile this card from your graveyard: Put a number of +1/+1 counters equal to this card's power on target creature. {sorcery}"
        )),
        "reinforce" => needs_cost(format!(
            "{cost}, Discard this card: Put {} on target creature.",
            counters(n, "+1/+1")
        )),
        "station" => one(format!(
            "Tap another untapped creature you control: Put a number of charge counters on ~ equal to that creature's power. {sorcery}"
        )),
        "transmute" => needs_cost(format!(
            "{cost}, Discard this card: Search your library for a card with mana value {mana_value}, reveal it, put it into your hand, then shuffle. {sorcery}"
        )),
        "evoke" => one("When ~ enters, if its evoke cost was paid, its controller sacrifices it.".into()),
        "blitz" => one("When ~ enters, if its blitz cost was paid, it gains haste and \"When this creature dies, draw a card.\" Sacrifice it at the beginning of the next end step.".into()),
        // [`adjust`] makes the second one the price.
        "cumulative upkeep" => one("At the beginning of your upkeep, put an age counter on ~. You gain 1 life for each age counter on ~.".into()),
        "echo" => needs_cost(format!(
            "When ~ enters, at the beginning of your next upkeep, sacrifice it unless you pay {cost}."
        )),
        "recover" => needs_cost(format!(
            "When a creature is put into your graveyard from the battlefield, you may pay {cost}. If you do, return this card from your graveyard to your hand. Otherwise, exile this card."
        )),
        "ward" => {
            let price = if cost.is_empty() { k.param.as_deref()? } else { cost };
            one(format!("{WARD} {}.", as_somebody_does(price)))
        }
        // CR 702.49a, d. [`adjust`]: from the command zone too.
        "ninjutsu" | "commander ninjutsu" => needs_cost(format!(
            "{cost}, Return an unblocked attacking creature you control to its owner's hand: Put this card from your hand onto the battlefield tapped and attacking."
        )),
        // CR 702.35a. [`adjust`] says the rest.
        "madness" => Some(vec![
            "If ~ would die, exile it instead.".into(),
            "When you discard ~, put it into your graveyard.".into(),
        ]),
        "undaunted" => one("This spell costs {1} less to cast for each opponent you have.".into()),
        "extort" => one("Whenever you cast a spell, you may pay {W/B}. If you do, each opponent loses 1 life and you gain that much life.".into()),

        "prowess" => one("Whenever you cast a noncreature spell, ~ gets +1/+1 until end of turn.".into()),
        "exalted" => one("Whenever a creature you control attacks alone, that creature gets +1/+1 until end of turn.".into()),
        "bushido" => one(format!("Whenever ~ blocks or becomes blocked, it gets +{n}/+{n} until end of turn.")),
        "battle cry" => one("Whenever ~ attacks, each other attacking creature gets +1/+0 until end of turn.".into()),
        "annihilator" => one(match n {
            1 => "Whenever ~ attacks, defending player sacrifices a permanent of their choice.".into(),
            _ => format!("Whenever ~ attacks, defending player sacrifices {} permanents of their choice.", number(n)),
        }),
        "afflict" => one(format!("Whenever ~ becomes blocked, defending player loses {n} life.")),
        "dethrone" => one("Whenever ~ attacks the player with the most life or tied for most life, put a +1/+1 counter on ~.".into()),
        "training" => one("Whenever ~ attacks, put a +1/+1 counter on ~.".into()),
        "mentor" => one("Whenever ~ attacks, put a +1/+1 counter on target attacking creature with power less than ~'s power.".into()),
        "mobilize" => one(format!(
            "Whenever ~ attacks, create {}. Sacrifice {} at the beginning of the next end step.",
            tokens(n, "tapped and attacking 1/1 red Warrior", ""),
            if n == 1 { "it" } else { "them" }
        )),
        "firebending" => one(format!(
            "Whenever ~ attacks, add {}. Until end of combat, you don't lose this mana as steps and phases end.",
            "{R}".repeat(usize::try_from(k.n?).ok()?)
        )),
        "frenzy" => one(format!("Whenever ~ attacks and isn't blocked, it gets +{n}/+0 until end of turn.")),
        "ingest" => one("Whenever ~ deals combat damage to a player, that player exiles the top card of their library.".into()),
        "toxic" | "poisonous" => one(format!(
            "Whenever ~ deals combat damage to a player, that player gets {}.",
            counters(n, "poison")
        )),
        "evolve" => one("Whenever another creature you control enters, put a +1/+1 counter on ~.".into()),

        "provoke" => one("Whenever ~ attacks, untap target creature defending player controls. It blocks ~ this turn if able.".into()),
        // Both are choices as it enters. Asking just after comes to the same thing.
        "riot" => one("When ~ enters, you may put a +1/+1 counter on it. If you don't, it gains haste.".into()),
        "unleash" => Some(vec![
            "When ~ enters, you may put a +1/+1 counter on it.".into(),
            "~ can't block if it has a +1/+1 counter on it.".into(),
        ]),

        // [`adjust`]: by a creature without flanking.
        "flanking" => one("Whenever ~ becomes blocked by a creature, that creature gets -1/-1 until end of turn.".into()),
        "myriad" => one("Whenever ~ attacks, for each other opponent, create a token that's a copy of ~ tapped and attacking that player or a planeswalker they control. Exile those tokens at end of combat.".into()),
        "rampage" => one(format!(
            "Whenever ~ becomes blocked, it gets +{n}/+{n} until end of turn for each creature blocking it beyond the first."
        )),
        "melee" => one("Whenever ~ attacks, it gets +1/+1 until end of turn for each opponent you attacked with a creature this combat.".into()),
        // [`adjust`]: only while it's a creature.
        "increment" => one("Whenever you cast a spell, if the amount of mana spent to cast that spell is greater than ~'s power or ~'s toughness, put a +1/+1 counter on ~.".into()),
        "exploit" => one("When ~ enters, you may sacrifice a creature.".into()),
        "renown" => one(format!(
            "Whenever ~ deals combat damage to a player, if it's renowned, put {} on it. You gain 1 life.",
            counters(k.n?, "+1/+1")
        )),

        "hideaway" => one(format!(
            "When ~ enters, look at the top {} cards of your library. Exile one of them face down. Put the rest on the bottom of your library in a random order.",
            number(k.n.unwrap_or(4))
        )),
        "persist" => one("When ~ dies, if it had no -1/-1 counters on it, return it to the battlefield under its owner's control with a -1/-1 counter on it.".into()),
        "undying" => one("When ~ dies, if it had no +1/+1 counters on it, return it to the battlefield under its owner's control with a +1/+1 counter on it.".into()),
        "afterlife" => one(format!(
            "When ~ dies, create {}.",
            tokens(n, "1/1 white and black Spirit", " with flying")
        )),
        "soulshift" => one(format!(
            "When ~ dies, you may return target Spirit card with mana value {} or less from your graveyard to your hand.",
            k.n?
        )),
        "decayed" => Some(vec![
            "~ can't block.".into(),
            "When ~ attacks, sacrifice it at end of combat.".into(),
        ]),

        "modular" => Some(vec![
            format!("~ enters with {} on it.", counters(k.n?, "+1/+1")),
            "When ~ dies, you may put a +1/+1 counter on target artifact creature for each +1/+1 counter on ~.".into(),
        ]),
        "graft" => Some(vec![
            format!("~ enters with {} on it.", counters(k.n?, "+1/+1")),
            "Whenever another creature enters, you may move a +1/+1 counter from ~ onto that creature.".into(),
        ]),
        "fabricate" => one(format!(
            "When ~ enters, you may put {} on it. If you don't, create {}.",
            counters(n, "+1/+1"),
            tokens(n, "1/1 colorless Servo artifact", "")
        )),
        "sunburst" => {
            let kind = if types.contains(CardTypeMask::CREATURE) { "+1/+1" } else { "charge" };
            one(format!("~ enters with a {kind} counter on it for each color of mana spent to cast it."))
        }
        "bloodthirst" => one(format!(
            "~ enters with {} on it if an opponent lost life this turn.",
            counters(k.n?, "+1/+1")
        )),
        "ravenous" => Some(vec![
            "~ enters with X +1/+1 counters on it.".into(),
            "When ~ enters, if X is 5 or more, draw a card.".into(),
        ]),
        "living weapon" => attacks_with("0/0 black Phyrexian Germ", ""),
        "for mirrodin!" => attacks_with("2/2 red Rebel", ""),
        "job select" => attacks_with("1/1 colorless Hero", ""),
        // [`gives_what_is_below`] says the rest.
        "backup" => one(format!(
            "When ~ enters, put {} on target creature.",
            counters(n, "+1/+1")
        )),
        // [`adjust`] says who, and only if it was promised. An instant or sorcery gives it first.
        "gift" => one(format!("When ~ enters, target opponent {}", gives(k.gift_kind?))),
        // [`adjust`]: what it enters with depends on what's done as it enters.
        "devour" | "amplify" | "tribute" => one("~ enters with a +1/+1 counter on it.".into()),
        "living metal" => one("During your turn, ~ is an artifact creature in addition to its other types.".into()),
        _ => match on_top(name, n) {
            Some((price, then)) => Some(vec![price, then.into()]),
            None => one(format!("When you cast this spell, {}", when_cast(name)?)),
        },
    }
}

/// These need [`adjust`]. Given to something, they go by their name.
const ADJUSTED: &[&str] = &[
    "training",
    "evolve",
    "exploit",
    "renown",
    "flanking",
    "increment",
    "myriad",
];

/// Nobody can give these: they're about how it's cast or enters, about what's printed on it, or nobody
/// carries that out yet. For "spells you cast have storm" see [`given_when_cast`].
const NOT_GIVEN: &[&str] = &[
    "station",
    "scavenge",
    "bloodthirst",
    "unearth",
    "devour",
    "amplify",
    "tribute",
    "backup",
    "dredge",
    "hideaway",
    "storm",
    "gravestorm",
    "demonstrate",
    "squad",
    "offspring",
    "replicate",
    "casualty",
    "conspire",
    "buyback",
    "entwine",
    "dash",
    "warp",
    "surge",
    "spectacle",
    "prowl",
    "freerunning",
    "web-slinging",
    "mayhem",
    "suspend",
    "madness",
    "gift",
    "miracle",
    "ninjutsu",
    "commander ninjutsu",
];

/// Whether [`handed`] wrote this instead of a sentence.
pub(crate) fn is_a_name(text: &str) -> bool {
    ADJUSTED.contains(&apart(text).0)
}

/// "toxic 1", "ward {2}": the keyword, its number and its price.
fn apart(name: &str) -> (&str, Option<i32>, &str) {
    let (name, n) = match name.rsplit_once(' ') {
        Some((base, n)) if n.parse::<i32>().is_ok() => (base, n.parse().ok()),
        _ => (name, None),
    };
    match name.split_once(' ') {
        Some(("ward", cost)) => ("ward", n, cost),
        _ => (name, n, ""),
    }
}

/// What the promised opponent gets (CR 702.174d and on).
fn gives(kind: GiftKind) -> &'static str {
    match kind {
        GiftKind::Card => "draws a card.",
        GiftKind::Food => "creates a Food token.",
        GiftKind::Treasure => "creates a Treasure token.",
        GiftKind::TappedFish => "creates a tapped 1/1 blue Fish creature token.",
        GiftKind::Octopus => "creates an 8/8 blue Octopus creature token.",
        GiftKind::ExtraTurn => "takes an extra turn after this one.",
    }
}

/// What a sentence can't say yet but the abilities can.
fn adjust(name: &str, keyword: &KeywordDef, doing: &[EffectStep], ab: &mut AbilityDef) {
    match (name, ab) {
        ("gift", AbilityDef::Triggered(t)) => {
            t.condition = Some(Box::new(Condition::GiftPromised));
            t.targets.clear();
            for step in &mut t.effect {
                step.actor = Some(PlayerRef::ChosenOpponent);
                step.subject = Selector::PlayerRef {
                    player: PlayerRef::ChosenOpponent,
                };
            }
        }
        ("training", AbilityDef::Triggered(t)) => {
            t.condition = Some(Box::new(Condition::TrainingGreaterAttacker));
        }
        ("commander ninjutsu", AbilityDef::Activated(a)) => {
            a.activation_zones |= ZoneMask::COMMAND;
            for step in &mut a.effect {
                if let EffectOp::Move { from, .. } = &mut step.op {
                    *from = None;
                }
            }
        }
        ("madness", AbilityDef::Replacement(r)) => {
            r.replacement.replaces.event = EventKind::Discard;
            r.replacement.replaces.filter.detail = None;
        }
        ("madness", AbilityDef::Triggered(t)) => {
            t.trigger.filter.detail = Some(EventDetail::Discard {
                madness_exiled: true,
                caused_by_opponent: false,
            });
            let mut plus = keyword.whole_price();
            let mana = plus.iter().position(|c| matches!(c, CostDef::Mana { .. }));
            let mana = mana.map(|at| plus.remove(at));
            // It can be in both parts of what was read.
            plus.retain(|c| !matches!(c, CostDef::Mana { .. }));
            let spec = CastFreeSpec {
                up_to_count: Some(1),
                alternative_mana_cost: match mana {
                    Some(CostDef::Mana { cost, .. }) => Some(cost),
                    _ => keyword.mana_price(),
                },
                plus,
                cast_for: Some(NamedAltCostKind::Madness),
                ..Default::default()
            };
            let cast = EffectOp::CastFree {
                spec: Some(Box::new(spec)),
                cast_any_number_from_exiled: false,
            };
            for step in &mut t.effect {
                step.gate = Some(StepGate::IfPrecedingDeclined { step_index: 0 });
            }
            let it = Selector::EventObject;
            t.effect.insert(0, make_step(cast, it, Span::default()));
        }
        ("station", AbilityDef::Activated(a)) => {
            for step in &mut a.effect {
                step.amount = Some(Box::new(Amount::TappedCostPower));
            }
        }
        // CR 702.116a: you may, for each of them.
        ("myriad", AbilityDef::Triggered(t)) => {
            for step in &mut t.effect {
                if let EffectOp::CopyPermanent {
                    per_opponent_tapped_attacking,
                    ..
                } = &mut step.op
                {
                    *per_opponent_tapped_attacking = Some(PerOpponentAttackMode::OthersYouLike);
                } else {
                    step.gate = Some(StepGate::IfPrecedingAccepted { step_index: 0 });
                }
            }
        }
        ("devour" | "amplify" | "tribute", AbilityDef::Replacement(r)) => {
            let ReplacementWith::ZoneChange { mod_spec } = &mut r.replacement.with else {
                return;
            };
            let Some((counter, _)) = mod_spec.counters.take() else {
                return;
            };
            let n = keyword.n.and_then(|n| u16::try_from(n).ok());
            let what = match name {
                "devour" => CountersFor::Devour {
                    filter: keyword.devour_filter.clone().unwrap_or_else(|| {
                        Box::new(ObjectFilter {
                            types_any: CardTypeMask::CREATURE,
                            ..Default::default()
                        })
                    }),
                    each: n.filter(|_| !keyword.devour_x),
                },
                "amplify" => CountersFor::Amplify {
                    each: n.unwrap_or(1),
                },
                _ => {
                    let opponent_only = true;
                    mod_spec.etb_choices = vec![EtbChoiceSpec::Player { opponent_only }];
                    CountersFor::Tribute { n: n.unwrap_or(1) }
                }
            };
            mod_spec.counters_for = Some((counter, what));
        }
        // CR 702.25a
        ("flanking", AbilityDef::Triggered(t)) => {
            if let Some(EventDetail::Combat {
                without_flanking, ..
            }) = &mut t.trigger.filter.detail
            {
                *without_flanking = true;
            }
        }
        // CR 702.191a
        ("increment", AbilityDef::Triggered(t)) => {
            let creature = Condition::MatchesFilter {
                target: Some(Ref::SelfObj),
                filter: Box::new(ObjectFilter {
                    types_any: CardTypeMask::CREATURE,
                    ..Default::default()
                }),
                any: false,
            };
            let more = t.condition.take();
            let of = std::iter::once(creature).chain(more.map(|c| *c)).collect();
            t.condition = Some(Box::new(Condition::And { of }));
        }
        // CR 702.110b
        ("exploit", AbilityDef::Triggered(t)) => {
            for step in &mut t.effect {
                step.op = EffectOp::Exploit;
            }
        }
        // CR 702.112a
        ("renown", AbilityDef::Triggered(t)) => {
            t.condition = Some(Box::new(Condition::Not {
                of: Box::new(Condition::IsRenowned),
            }));
            if let Some(last) = t.effect.last_mut() {
                *last = make_step(EffectOp::BecomeRenowned, Selector::SelfObj, last.span);
            }
        }
        ("evolve", AbilityDef::Triggered(t)) => {
            t.condition = Some(Box::new(Condition::EvolveCompare));
        }
        // The card is in exile by then.
        ("scavenge", AbilityDef::Activated(a)) => {
            for step in &mut a.effect {
                if let Some(Amount::Stat { lki, .. }) = step.amount.as_deref_mut() {
                    *lki = true;
                }
            }
        }
        ("cumulative upkeep", AbilityDef::Triggered(t)) => {
            if let Some(last) = t.effect.last_mut() {
                last.subject = Selector::SelfObj;
                last.op = EffectOp::CumulativeUpkeep {
                    cost: keyword.cost_defs.clone(),
                    doing: doing.to_vec(),
                };
            }
        }
        (_, AbilityDef::Triggered(t)) if when_cast(name).is_some() => {
            finish_cast(name, Ref::SelfObj, t);
        }
        (_, AbilityDef::Triggered(t)) if on_top(name, 1).is_some() => {
            priced(name, Ref::SelfObj, t);
        }
        (_, ab @ AbilityDef::Static(_)) if on_top(name, 1).is_some() => {
            let said = optional_price(ab).unwrap_or_default();
            if let AbilityDef::Static(s) = ab {
                let price = match keyword.cost_defs.is_empty() {
                    true => said,
                    false => keyword.cost_defs.clone(),
                };
                s.static_def.body = StaticBody::ExtraPrice {
                    keyword: keyword.keyword,
                    price,
                    often: is_often(name),
                    of_spells: None,
                    its_mana_cost: false,
                };
            }
        }
        ("bloodthirst", AbilityDef::Replacement(r)) => {
            r.replacement.condition = Some(Box::new(Condition::Compare {
                left: Box::new(Amount::OpponentsDealtDamageThisTurn),
                op: CompareOp::Ge,
                right: Box::new(Amount::Const { n: 1 }),
            }));
        }
        ("crew", AbilityDef::Activated(a)) => {
            for cost in &mut a.cost {
                if let CostDef::TapSubsetSum { crews, .. } = cost {
                    *crews = Some(CrewSaddleScope::Crew);
                }
            }
            let crewed = make_step(EffectOp::BecomeCrewed, Selector::SelfObj, a.span);
            a.effect.push(crewed);
        }
        ("saddle", AbilityDef::Activated(a)) => {
            for cost in &mut a.cost {
                if let CostDef::TapSubsetSum { crews, .. } = cost {
                    *crews = Some(CrewSaddleScope::Saddle);
                }
            }
        }
        ("unearth", AbilityDef::Activated(a)) => {
            for step in &mut a.effect {
                if let EffectOp::Move { unearth, .. } = &mut step.op {
                    *unearth = true;
                }
            }
        }
        _ => {}
    }
}

/// Whether it's for the first of these spells each turn, or for all of them. Nothing else is known.
fn first_only(when: Option<&Condition>) -> Option<bool> {
    match when {
        None => Some(false),
        Some(Condition::NthMatchingSpellThisTurn { ordinal: 1, .. }) => Some(true),
        Some(_) => None,
    }
}

fn it_is_the_first(t: &mut TriggeredAbility) {
    let cast = EventDetail::Cast {
        or_copy: false,
        targets_self: false,
        targets_only_self: false,
        during_opponent_turn: false,
        cast_from_not_hand: false,
        cast_from_zone: None,
        was_kicked: false,
        spell_ordinal: Some(1),
        spell_has_keyword: None,
        enchanted_player_casts: false,
    };
    t.trigger.filter.detail = Some(cast);
}

/// "Sliver spells you cast have cascade": whenever you cast one, as the reminder text says.
pub(super) fn given_when_cast(ctx: &mut ParseCtx<'_>, abilities: &mut Vec<AbilityDef>) {
    let mut out = Vec::new();
    for ability in abilities.drain(..) {
        let AbilityDef::Static(s) = &ability else {
            out.push(ability);
            continue;
        };
        let span = s.span;
        let name = |k: KeywordId| ctx.interner.keyword_name(k).unwrap_or("").to_string();
        let whenever = |t: &mut TriggeredAbility, filter: &ObjectFilter| {
            t.trigger.filter.object = Some(TriggerSubject::Filter {
                filter: Box::new(filter.clone()),
            });
            t.span = span;
        };
        match &s.static_def.body {
            StaticBody::SpellGrantKeyword {
                filter,
                keywords,
                cascade_count,
                ..
            } if first_only(s.static_def.condition.as_deref()).is_some() => {
                let first = first_only(s.static_def.condition.as_deref()) == Some(true);
                let names: Vec<String> = keywords.iter().map(|k| name(*k)).collect();
                if !names.iter().all(|name| when_cast(name).is_some()) {
                    out.push(ability);
                    continue;
                }
                for name in &names {
                    let what = when_cast(name).unwrap_or_default();
                    let times = match name.as_str() {
                        "cascade" => cascade_count.unwrap_or(1),
                        _ => 1,
                    };
                    for mut ab in says(ctx, &format!("Whenever you cast a spell, {what}")) {
                        if let AbilityDef::Triggered(one) = &mut ab {
                            finish_cast(name, Ref::EventObject, one);
                            whenever(one, filter);
                            if first {
                                it_is_the_first(one);
                            }
                        }
                        out.extend(std::iter::repeat_n(ab, times.into()));
                    }
                }
            }
            StaticBody::ExtraPrice {
                keyword,
                of_spells: Some(filter),
                ..
            } => {
                let name = name(*keyword);
                let then = on_top(&name, 1).map_or("", |(_, then)| then);
                let copies = then.starts_with("When you cast");
                let then = then
                    .replace("When you cast this spell", "Whenever you cast a spell")
                    .replace("When ~ enters", "Whenever a creature you control enters");
                let filter = filter.clone();
                out.push(ability);
                for mut ab in says(ctx, &then) {
                    if let AbilityDef::Triggered(one) = &mut ab {
                        priced(&name, Ref::EventObject, one);
                        if copies {
                            whenever(one, &filter);
                        }
                        one.span = span;
                    }
                    out.push(ab);
                }
            }
            _ => out.push(ability),
        }
    }
    *abilities = out;
}

/// CR 702.85a
fn cascade(spell: Ref) -> EffectStep {
    let less = || {
        Box::new(Amount::Stat {
            of: spell.clone(),
            stat: StatKind::ManaValue,
            lki: true,
        })
    };
    let filter = ObjectFilter {
        types_none: CardTypeMask::LAND,
        mana_value: Some(Compare {
            op: CompareOp::Lt,
            value: less(),
        }),
        ..Default::default()
    };
    let spec = ExileUntilSpec {
        filter: Box::new(filter),
        library_owner: None,
        actor: None,
        hit_action: ExileUntilHitAction::CastFree,
        cast_free_condition: Some(Box::new(Condition::Compare {
            left: less(),
            op: CompareOp::Lt,
            right: less(),
        })),
        fallback_to_hand: false,
        spend_mana_as_any_color: false,
        without_paying_mana_cost: true,
        spells_only: true,
        pay_life_equal_mana_value: false,
        rest_destination: ExileUntilRest::LibraryBottomRandom,
    };
    let op = EffectOp::ExileUntil {
        spec: Box::new(spec),
    };
    make_step(op, Selector::None, Span::default())
}

/// CR 702.42a: "You may choose all modes of this spell instead of just the number specified."
pub(super) fn entwine(abilities: &mut [AbilityDef], ctx: &ParseCtx<'_>) {
    let is_entwine = |a: &AbilityDef| match a {
        AbilityDef::Keyword(k) => ctx.interner.keyword_name(k.keyword.keyword) == Some("entwine"),
        _ => false,
    };
    if !abilities.iter().any(is_entwine) {
        return;
    }
    for ability in abilities {
        if let AbilityDef::Spell(spell) = ability
            && let Some(modal) = &mut spell.modal
        {
            modal.conditional_choose_all = Some(Box::new(Condition::Kicked {
                tag: Some("entwine".into()),
                min_count: None,
            }));
        }
    }
}

/// An instant or sorcery gives its gift before it does anything else (CR 702.174j).
pub(super) fn gift_first(
    abilities: &mut Vec<AbilityDef>,
    promised: Option<&mut SpellAbility>,
) -> bool {
    let gives = |a: &AbilityDef| match a {
        AbilityDef::Triggered(t) => t.condition.as_deref() == Some(&Condition::GiftPromised),
        _ => false,
    };
    let Some(at) = abilities.iter().position(gives) else {
        return true;
    };
    let AbilityDef::Triggered(gift) = abilities.remove(at) else {
        return true;
    };
    let mut first = gift.effect;
    for step in &mut first {
        step.gate = Some(StepGate::Condition {
            condition: Box::new(Condition::GiftPromised),
        });
    }
    let spells = abilities.iter_mut().filter_map(|a| match a {
        AbilityDef::Spell(s) => Some(s),
        _ => None,
    });
    for spell in spells.chain(promised) {
        if spell.modal.is_some() {
            return false;
        }
        super::fuse::moved_down(&mut spell.effect, first.len() as u16);
        spell.effect.splice(0..0, first.iter().cloned());
    }
    true
}

/// Points every span at the keyword: the sentence isn't in the card's text.
fn at(ab: &AbilityDef, span: Span) -> Option<AbilityDef> {
    fn walk(v: &mut serde_json::Value, span: &serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                if m.len() == 2 && m.contains_key("start") && m.contains_key("end") {
                    *v = span.clone();
                } else {
                    m.values_mut().for_each(|x| walk(x, span));
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(|x| walk(x, span)),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(ab).ok()?;
    walk(&mut v, &serde_json::to_value(span).ok()?);
    serde_json::from_value(v).ok()
}

/// The abilities a keyword stands for: none for one the engine knows itself, `None` if it can't be
/// played (or this one can't be read).
/// What it takes to give a keyword to something else.
pub(crate) enum Handed {
    /// Nothing more: the engine knows the keyword.
    Known,
    /// These sentences with it.
    Says(Vec<String>),
    /// Nobody carries it out.
    NotPlayed,
}

/// `name` is as interned: "prowess", "toxic 1".
pub(crate) fn handed(name: &str) -> Handed {
    let whole = name;
    let (name, n, cost) = apart(name);
    if !is_played(name) || NOT_GIVEN.contains(&name) {
        return Handed::NotPlayed;
    }
    let Ok(mut keyword) = serde_json::from_str::<KeywordDef>(r#"{"keyword": 0}"#) else {
        return Handed::NotPlayed;
    };
    keyword.n = n;
    match sentences(name, &keyword, cost, CardTypeMask::CREATURE, 0) {
        None => Handed::Known,
        Some(_) if ADJUSTED.contains(&name) => Handed::Says(vec![whole.to_string()]),
        Some(lines) => Handed::Says(lines),
    }
}

/// What every Siege can do and none of them says (CR 310.12).
pub(super) fn siege(ctx: &mut ParseCtx<'_>) -> Vec<AbilityDef> {
    let both = [
        "As ~ enters, choose an opponent.",
        "When the last defense counter is removed from ~, exile it, then you may cast it transformed without paying its mana cost.",
    ];
    both.iter().flat_map(|text| says(ctx, text)).collect()
}

/// A keyword with a price in quotes, and what it stands for.
pub(super) fn said_by(ctx: &mut ParseCtx<'_>, text: &str) -> Option<Vec<AbilityDef>> {
    let all = says(ctx, text);
    let unread = |a: &AbilityDef| matches!(a, AbilityDef::Unsupported(_));
    (!all.is_empty() && !all.iter().any(unread)).then_some(all)
}

/// The abilities of a sentence that isn't in the card's text.
fn says(ctx: &mut ParseCtx<'_>, text: &str) -> Vec<AbilityDef> {
    let face = normalize_face(ctx.face_name, text, false);
    let mut sub = ctx.with_normalized_text(&face.text);
    sub.is_spell = false;
    let all = compile_permanent_group(&mut sub, &face.lines);
    all.iter()
        .filter_map(|ab| at(ab, Span::default()))
        .collect()
}

/// "Put a +1/+1 counter on a creature an opponent controls": a price, as it can't be paid when there's
/// no such creature.
fn as_a_price(steps: &[EffectStep]) -> Option<CostDef> {
    let [
        EffectStep {
            op: EffectOp::PutCounters {
                counter, select, ..
            },
            subject: Selector::All { filter },
            amount: Some(count),
            ..
        },
    ] = steps
    else {
        return None;
    };
    select.choice_count.as_ref()?;
    Some(CostDef::PutCounters {
        count: count.clone(),
        counter: (*counter)?,
        on: CostObjectTarget::Filter {
            filter: filter.clone(),
        },
    })
}

/// The steps of a sentence that tells you to do something.
fn what_to_do(ctx: &mut ParseCtx<'_>, text: &str) -> Option<Vec<EffectStep>> {
    let text = text.trim().trim_end_matches('.');
    // "An opponent gains 1 life", "have an opponent create a token".
    let lower = text.to_ascii_lowercase();
    let text = if let Some(does) = lower.strip_prefix("an opponent ") {
        let does = &text[text.len() - does.len()..];
        format!("choose an opponent. That player {does}")
    } else if let Some(does) = lower.strip_prefix("have an opponent ") {
        let does = &text[text.len() - does.len()..];
        format!("choose an opponent. That player {}", as_somebody_does(does))
    } else {
        text.to_string()
    };
    let mut said = says(ctx, &format!("At the beginning of your upkeep, {text}."));
    match (said.pop(), said.pop()) {
        (Some(AbilityDef::Triggered(t)), None) if t.targets.is_empty() && !t.effect.is_empty() => {
            Some(t.effect)
        }
        _ => None,
    }
}

pub(super) fn abilities_for(
    ctx: &mut ParseCtx<'_>,
    name: &str,
    keyword: &KeywordDef,
    cost: &str,
    id: &str,
    span: Span,
) -> Option<Vec<AbilityDef>> {
    if !is_played(name) {
        return None;
    }
    let types = ctx.characteristics.types;
    let mana_value = ctx.card_mana_value;
    let Some(lines) = sentences(name, keyword, cost, types, mana_value) else {
        let known = sentences(
            name,
            &KeywordDef {
                n: Some(1),
                cycling_desc: Some("x".into()),
                ..keyword.clone()
            },
            "{1}",
            types,
            0,
        );
        return known.is_none().then(Vec::new);
    };
    // "Cumulative upkeep—Add {R}": no price, but something to do.
    let mut doing = if name == "cumulative upkeep" && keyword.cost_defs.is_empty() {
        what_to_do(ctx, cost)?
    } else {
        Vec::new()
    };
    let mut keyword = keyword.clone();
    if let Some(price) = as_a_price(&doing) {
        keyword.cost_defs = vec![price];
        doing.clear();
    }
    let keyword = &keyword;
    let mut out = Vec::new();
    for (i, text) in lines.iter().enumerate() {
        let face = normalize_face(ctx.face_name, text, false);
        let mut sub = ctx.with_normalized_text(&face.text);
        sub.is_spell = false;
        for mut ab in compile_permanent_group(&mut sub, &face.lines) {
            adjust(name, keyword, &doing, &mut ab);
            let mut ab = at(&ab, span)?;
            match &mut ab {
                AbilityDef::Unsupported(_) => return None,
                AbilityDef::Activated(a) => {
                    a.id = format!("{id}_{i}");
                    a.cost_keyword = Some(keyword.keyword);
                }
                _ => {}
            }
            out.push(ab);
        }
    }
    Some(out)
}
