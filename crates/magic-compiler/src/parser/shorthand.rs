//! Keywords that stand for a sentence. "Prowess" is compiled as "Whenever you cast a noncreature
//! spell, this creature gets +1/+1 until end of turn", so the engine needs to know nothing about it.
//!
//! The keyword itself stays on the card: other cards ask for it, and players read it. What neither
//! the engine nor a sentence here covers is in [`NOT_PLAYED`], and then the card says so.

use magic_ir::{
    AbilityDef, Amount, CardTypeMask, Compare, CompareOp, Condition, EffectOp, EffectStep,
    ExileUntilHitAction, ExileUntilRest, ExileUntilSpec, KeywordDef, KeywordId, ObjectFilter, Ref,
    Selector, Span, StatKind, StaticBody, TriggerSubject,
};

use super::ParseCtx;
use super::card::compile_permanent_group;
use super::effect::make_step;
use crate::normalize::normalize_face;

/// Keywords nobody carries out yet, by how many cards have them. A card with one isn't automatic.
/// When you add one to the engine or below, play it in `magic-cli/tests/cards_as_written.rs`.
const NOT_PLAYED: &[&str] = &[
    "suspend",
    "cumulative upkeep",
    "buyback",
    "start your engines!",
    "storm",
    "rebound",
    "entwine",
    "daybound",
    "nightbound",
    "ninjutsu",
    "commander ninjutsu",
    "splice",
    "backup",
    "myriad",
    "exploit",
    "renown",
    "sneak",
    "saddle",
    "devour",
    "offspring",
    "split second",
    "replicate",
    "squad",
    "assist",
    "awaken",
    "mayhem",
    "retrace",
    "cipher",
    "dredge",
    "hideaway",
    "teamwork",
    "melee",
    "champion",
    "conspire",
    "rampage",
    "surge",
    "tribute",
    "casualty",
    "craft",
    "soulbond",
    "spectacle",
    "amplify",
    "beam me up",
    "enlist",
    "freerunning",
    "haunt",
    "increment",
    "prowl",
    "web-slinging",
    "demonstrate",
    "ripple",
    "paradigm",
    "epic",
    "more than meets the eye",
    "gravestorm",
    "living metal",
    "aura swap",
    "compleated",
    "transfigure",
    "storied",
    "encore",
    "reconfigure",
    "madness",
    "miracle",
    "mutate",
    "impending",
    "dash",
    "warp",
    "flanking",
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
            "Tap any number of untapped creatures you control with total power {n} or greater: ~ becomes an artifact creature until end of turn."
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
        // [`adjust`] says the rest.
        "cascade" => one("When you cast this spell, draw a card.".into()),
        "living weapon" => attacks_with("0/0 black Phyrexian Germ", ""),
        "for mirrodin!" => attacks_with("2/2 red Rebel", ""),
        "job select" => attacks_with("1/1 colorless Hero", ""),
        _ => None,
    }
}

/// What a sentence can't say yet but the abilities can.
fn adjust(name: &str, ab: &mut AbilityDef) {
    match (name, ab) {
        ("training", AbilityDef::Triggered(t)) => {
            t.condition = Some(Box::new(Condition::TrainingGreaterAttacker));
        }
        ("station", AbilityDef::Activated(a)) => {
            for step in &mut a.effect {
                step.amount = Some(Box::new(Amount::TappedCostPower));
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
        ("cascade", AbilityDef::Triggered(t)) => t.effect = vec![cascade(Ref::SelfObj)],
        ("bloodthirst", AbilityDef::Replacement(r)) => {
            r.replacement.condition = Some(Box::new(Condition::Compare {
                left: Box::new(Amount::OpponentsDealtDamageThisTurn),
                op: CompareOp::Ge,
                right: Box::new(Amount::Const { n: 1 }),
            }));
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

/// "Sliver spells you cast have cascade": whenever you cast one, as the reminder text says.
pub(super) fn give_cascade(ctx: &mut ParseCtx<'_>, abilities: &mut Vec<AbilityDef>) {
    let whenever = says(ctx, "Whenever you cast a spell, draw a card.").pop();
    let interner = &*ctx.interner;
    let is_cascade = |k: &KeywordId| interner.keyword_name(*k) == Some("cascade");
    let given = |a: &AbilityDef| match a {
        AbilityDef::Static(s) => match &s.static_def.body {
            StaticBody::SpellGrantKeyword {
                filter,
                keywords,
                cascade_count,
                ..
            } if keywords.iter().all(is_cascade) && s.static_def.condition.is_none() => {
                Some((filter.clone(), cascade_count.unwrap_or(1), s.span))
            }
            _ => None,
        },
        _ => None,
    };
    let mut out = Vec::new();
    for ability in abilities.drain(..) {
        let Some((filter, times, span)) = given(&ability) else {
            out.push(ability);
            continue;
        };
        let Some(AbilityDef::Triggered(mut one)) = whenever.clone() else {
            continue;
        };
        one.trigger.filter.object = Some(TriggerSubject::Filter { filter });
        one.effect = vec![cascade(Ref::EventObject)];
        one.span = span;
        let one = AbilityDef::Triggered(one);
        out.extend(std::iter::repeat_n(one, times.into()));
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
    let (name, n) = match name.rsplit_once(' ') {
        Some((base, n)) if n.parse::<i32>().is_ok() => (base, n.parse().ok()),
        _ => (name, None),
    };
    // "ward {2}"
    let (name, cost) = match name.split_once(' ') {
        Some(("ward", cost)) => ("ward", cost),
        _ => (name, ""),
    };
    if !is_played(name) {
        return Handed::NotPlayed;
    }
    let Ok(mut keyword) = serde_json::from_str::<KeywordDef>(r#"{"keyword": 0}"#) else {
        return Handed::NotPlayed;
    };
    keyword.n = n;
    match sentences(name, &keyword, cost, CardTypeMask::CREATURE, 0) {
        None => Handed::Known,
        // [`adjust`] says the rest of these.
        Some(_)
            if matches!(
                name,
                "training" | "station" | "evolve" | "scavenge" | "bloodthirst" | "unearth"
            ) =>
        {
            Handed::NotPlayed
        }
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
    let mut out = Vec::new();
    for (i, text) in lines.iter().enumerate() {
        let face = normalize_face(ctx.face_name, text, false);
        let mut sub = ctx.with_normalized_text(&face.text);
        sub.is_spell = false;
        for mut ab in compile_permanent_group(&mut sub, &face.lines) {
            adjust(name, &mut ab);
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
