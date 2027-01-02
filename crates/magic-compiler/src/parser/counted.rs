//! What "for each" and "the number of" can count: "creature(s) that died this turn", "color(s) among
//! permanents you control". One place for both, for costs and for effects.

use magic_ir::{
    Amount, CardTypeMask, CompareOp, Condition, CountedThisWayKind, CounterTarget, ManaSourceKind,
    ObjectFilter, ObjectPredicate, PlayerCounterKind, PlayerCounterScope, PlayerRef,
    RelativeControl, SpellsCastWho, Zone, ZoneMask,
};

use super::ParseCtx;
use super::filter::{FilterOpts, ParserScope, parse_object_filter};
use super::it::{Need, Word};
use super::value::{parse_ref, parse_small_number};
use crate::intern::normalize_counter_name;
use crate::lexer::{Token, TokenKind};

/// How many tokens this is, if they begin with it. "card(s)" is one or many, "you|you've" either.
fn says(tokens: &[Token<'_>], what: &str) -> Option<usize> {
    let mut n = 0;
    for word in what.split(' ') {
        let token = tokens.get(n)?;
        let is = |w: &str| match w.strip_suffix("(s)") {
            Some(one) => {
                token.eq_ci(one)
                    || token
                        .raw
                        .strip_suffix('s')
                        .is_some_and(|t| t.eq_ignore_ascii_case(one))
            }
            None if w == "~" => matches!(token.kind, TokenKind::SelfRef),
            None => token.eq_ci(w),
        };
        if !word.split('|').any(is) {
            return None;
        }
        n += 1;
    }
    Some(n)
}

/// Where this begins.
fn find(tokens: &[Token<'_>], what: &str) -> Option<usize> {
    (0..tokens.len()).find(|&at| says(&tokens[at..], what).is_some())
}

/// These things, and how many tokens that takes.
fn things(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Box<ObjectFilter>, usize)> {
    let before = ctx.interner.checkpoint();
    let options = FilterOpts {
        default_zone: ZoneMask::BATTLEFIELD,
        allow_plural_and_disjunction: true,
        ..Default::default()
    };
    let read = parse_object_filter(tokens, ctx, options, scope);
    if read.is_none() {
        ctx.interner.rollback(before);
    }
    read.map(|(f, n)| (Box::new(f), n))
}

/// These things and nothing else, wherever they are.
fn all_of(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<Box<ObjectFilter>> {
    let before = ctx.interner.checkpoint();
    match things(tokens, ctx, scope) {
        Some((mut f, n)) if n == tokens.len() => {
            f.zones = ZoneMask::empty();
            Some(f)
        }
        _ => {
            ctx.interner.rollback(before);
            None
        }
    }
}

fn said_as_it_is(tokens: &[Token<'_>]) -> Option<(Amount, usize)> {
    const YOU: Option<RelativeControl> = Some(RelativeControl::You);
    let you = || PlayerRef::You;
    let spells = |who| Amount::SpellsCastThisTurnCount {
        filter: None,
        who,
        before_it: false,
    };
    let died = |controller| Amount::CreaturesDiedThisTurn { controller };
    let nontokens = |controller| Amount::NontokenCreaturesDiedThisTurn { controller };
    let poison = |players| Amount::PlayerCounters {
        counter: PlayerCounterKind::Poison,
        player: PlayerRef::You,
        players: Some(players),
    };
    let kicked = Amount::KickedCount {
        tag: None,
        multiplier: None,
    };
    let all: [(&str, Amount); 24] = [
        (
            "creature(s) in your party",
            Amount::PartyCount { player: you() },
        ),
        (
            "basic land type(s) among lands you control",
            Amount::Domain { player: you() },
        ),
        (
            "differently named land(s) you control",
            Amount::DistinctLandNamesControlled,
        ),
        ("creature(s) that died this turn", died(None)),
        (
            "creature(s) that died under your control this turn",
            died(YOU),
        ),
        ("nontoken creature(s) that died this turn", nontokens(None)),
        (
            "nontoken creature(s) that died under your control this turn",
            nontokens(YOU),
        ),
        ("opponent(s) you have", Amount::OpponentCount),
        (
            "opponent(s) who was|were dealt damage this turn",
            Amount::OpponentsDealtDamageThisTurn,
        ),
        (
            "opponent(s) you attacked this turn",
            Amount::OpponentsAttackedThisTurn,
        ),
        (
            "card(s) you've drawn this turn",
            Amount::CardsDrawnThisTurn { player: you() },
        ),
        (
            "card(s) you've discarded this turn",
            Amount::CardsDiscardedThisTurn,
        ),
        (
            "permanent(s) you've sacrificed this turn",
            Amount::SacrificedPermsThisTurn,
        ),
        (
            "1 life your opponents have lost this turn",
            Amount::OpponentsLifeLostThisTurn,
        ),
        (
            "1 life you|you've lost this turn",
            Amount::LifeLostThisTurn { player: you() },
        ),
        (
            "1 life you|you've gained this turn",
            Amount::LifeGainedThisTurn,
        ),
        (
            "different power(s) among creatures you control",
            Amount::DistinctPowersControlled,
        ),
        (
            "time(s) you've cast your|a commander from the command zone this game",
            Amount::CommanderCastCount { of: None },
        ),
        ("time(s) ~|it was kicked", kicked),
        ("spell(s) cast this turn", spells(None)),
        (
            "spell(s) you've cast this turn",
            spells(Some(SpellsCastWho::You)),
        ),
        (
            "poison counter(s) your opponents have",
            poison(PlayerCounterScope::Opponents),
        ),
        (
            "color(s) among permanents you control",
            Amount::ColorsAmongPermanents {
                filter: None,
                player: you(),
            },
        ),
        (
            "token(s) you created this turn",
            Amount::TokensCreatedThisTurn { player: None },
        ),
    ];
    all.into_iter()
        .find_map(|(said, amount)| Some((amount, says(tokens, said)?)))
}

/// "Opponent(s) who lost life this turn", "opponent(s) who controls fewer creatures than you".
fn opponents_who(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    let n = says(tokens, "opponent(s) who")?;
    let (like, used) = who(&tokens[n..], ctx, scope)?;
    let like = Box::new(like);
    Some((Amount::OpponentsLike { like }, n + used))
}

/// "An opponent controls three or more creatures": one of them does, not all of them together.
pub(super) fn an_opponent_controls(
    mut what: ObjectFilter,
    op: CompareOp,
    right: Box<Amount>,
) -> Condition {
    what.extra.push(ObjectPredicate::ControllerRef {
        player: PlayerRef::EachLoopPlayer,
    });
    let like = Box::new(Condition::Compare {
        left: Box::new(Amount::Count { of: Box::new(what) }),
        op,
        right,
    });
    Condition::Compare {
        left: Box::new(Amount::OpponentsLike { like }),
        op: CompareOp::Ge,
        right: Box::new(Amount::Const { n: 1 }),
    }
}

/// "[Who] controls more lands than you", of `EachLoopPlayer`.
pub(super) fn who(
    rest: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Condition, usize)> {
    let they = PlayerRef::EachLoopPlayer;
    let (like, n) = if let Some(n) = says(rest, "lost life this turn") {
        (Condition::PlayerLostLifeThisTurn { player: they }, n)
    } else if let Some(n) = says(rest, "control|controls fewer|more") {
        let than = n + find(&rest[n..], "than you")?;
        let mut yours = all_of(&rest[n..than], ctx, scope)?;
        yours.zones = ZoneMask::BATTLEFIELD;
        let mut theirs = yours.clone();
        yours.controller = Some(RelativeControl::You);
        theirs
            .extra
            .push(ObjectPredicate::ControllerRef { player: they });
        let op = match rest[n - 1].eq_ci("fewer") {
            true => CompareOp::Lt,
            false => CompareOp::Gt,
        };
        let count = |of| Box::new(Amount::Count { of });
        let (left, right) = (count(theirs), count(yours));
        (Condition::Compare { left, op, right }, than + 2)
    } else {
        let (left, op, right, n) = compared(rest, ctx, scope)?;
        let (left, right) = (Box::new(left), Box::new(right));
        (Condition::Compare { left, op, right }, n)
    };
    Some((like, n))
}

/// "Has less life than you", "drew two or more cards this turn", "controls a creature".
fn compared(
    rest: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, CompareOp, Amount, usize)> {
    use CompareOp::{Ge, Gt, Le, Lt};
    let of = || PlayerRef::EachLoopPlayer;
    let hand = |of| Amount::CardsIn {
        zone: Zone::Hand,
        of,
    };
    let more_in_hand = "has|have more cards in hand than you";
    let more_in_their = "has|have more cards in their hand than you";
    if let Some(n) = says(rest, more_in_hand).or_else(|| says(rest, more_in_their)) {
        return Some((hand(of()), Gt, hand(PlayerRef::You), n));
    }
    if let Some(n) = says(rest, "has|have less life than you") {
        let life = |of| Amount::Life { of };
        return Some((life(of()), Lt, life(PlayerRef::You), n));
    }
    if let Some(n) = says(rest, "controls|control a|an") {
        let end = (n..=rest.len()).rev().find_map(|end| {
            let mut f = all_of(&rest[n..end], ctx, scope)?;
            f.zones = ZoneMask::BATTLEFIELD;
            f.extra
                .push(ObjectPredicate::ControllerRef { player: of() });
            Some((f, end))
        });
        let (theirs, end) = end?;
        let one = Amount::Const { n: 1 };
        return Some((Amount::Count { of: theirs }, Ge, one, end));
    }
    let n = says(rest, "has|have|drew|with")?;
    let many = Amount::Const {
        n: parse_small_number(rest.get(n)?.raw)?,
    };
    let after = rest.get(n + 1..)?;
    let poison = Amount::PlayerCounters {
        counter: PlayerCounterKind::Poison,
        player: of(),
        players: None,
    };
    let any = [
        ("has|have|with", "or more poison counters", poison, Ge),
        ("has|have", "or fewer cards in hand", hand(of()), Le),
        (
            "drew",
            "or more cards this turn",
            Amount::CardsDrawnThisTurn { player: of() },
            Ge,
        ),
    ];
    any.into_iter().find_map(|(verb, said, what, op)| {
        says(rest, verb)?;
        Some((what, op, many.clone(), n + 1 + says(after, said)?))
    })
}

/// "A Treasure", "an artifact source", "Caves".
fn source_kind(words: &str) -> Option<ManaSourceKind> {
    Some(match words {
        "a treasure" | "treasures" => ManaSourceKind::Treasure,
        "an artifact" | "an artifact source" | "artifacts" => ManaSourceKind::Artifact,
        "a creature" | "creatures" => ManaSourceKind::Creature,
        "a cave" | "caves" => ManaSourceKind::Cave,
        "a desert" | "deserts" => ManaSourceKind::Desert,
        "a snow source" | "snow sources" => ManaSourceKind::Snow,
        _ => return None,
    })
}

/// "Times it's been cast from the command zone this game".
fn times_cast(tokens: &[Token<'_>], scope: &dyn ParserScope) -> Option<(Amount, usize)> {
    let n = says(
        tokens,
        "times it's been cast from the command zone this game",
    )?;
    let of = Some(scope.meant(Word::It, Need::Nothing)?);
    Some((Amount::CommanderCastCount { of }, n))
}

/// "Mana from a Treasure (that was) spent to cast it", "{S} spent to cast this spell".
fn mana_spent_from(tokens: &[Token<'_>], scope: &dyn ParserScope) -> Option<(Amount, usize)> {
    let (from, n) = match says(tokens, "{S}") {
        Some(n) => (ManaSourceKind::Snow, n),
        None => {
            let n = says(tokens, "mana from")?;
            (1..=3).rev().find_map(|len| {
                let words = tokens.get(n..n + len)?.iter();
                let words: Vec<_> = words.map(|t| t.raw.to_lowercase()).collect();
                Some((source_kind(&words.join(" "))?, n + len))
            })?
        }
    };
    let n = n + says(&tokens[n..], "that was").unwrap_or(0);
    spent_to_cast(tokens, n, Some(from), scope)
}

fn spent_to_cast(
    tokens: &[Token<'_>],
    at: usize,
    from: Option<ManaSourceKind>,
    scope: &dyn ParserScope,
) -> Option<(Amount, usize)> {
    if let Some(n) = says(&tokens[at..], "spent to cast that spell") {
        let that = Word::That(super::it::Noun::Spell);
        let of = Some(scope.meant(that, Need::Nothing)?);
        return Some((Amount::ManaSpentToCast { of, from }, at + n));
    }
    let n = at + says(&tokens[at..], "spent to cast ~|it|them")?;
    let it = !matches!(tokens[n - 1].kind, TokenKind::SelfRef);
    let it = it.then(|| scope.meant(Word::It, Need::Nothing)).flatten();
    let of = it.filter(|of| *of != magic_ir::Ref::SelfObj);
    Some((Amount::ManaSpentToCast { of, from }, n))
}

/// "The amount of mana spent to cast it", "the amount of {S} spent to cast this spell".
pub(super) fn amount_spent(
    tokens: &[Token<'_>],
    scope: &dyn ParserScope,
) -> Option<(Amount, usize)> {
    let the = says(tokens, "the amount of")?;
    let rest = &tokens[the..];
    let (amount, n) = match says(rest, "mana") {
        Some(n) => spent_to_cast(rest, n, None, scope),
        None => None,
    }
    .or_else(|| mana_spent_from(rest, scope))?;
    Some((amount, the + n))
}

/// "If mana from a Treasure was spent to cast it", "if {S} was spent to cast this spell", "if three or
/// more mana from creatures was spent to cast it", and of another spell also "if no mana was spent to
/// cast it". In small letters, without the "if". What "it" and "that spell" are, if that's known.
pub(super) fn spent_from(
    low: &str,
    said_it: Option<magic_ir::Ref>,
    that_spell: Option<magic_ir::Ref>,
) -> Option<Condition> {
    let (what, it) = low.split_once(" spent to cast ")?;
    let of = match it {
        "it" => Some(said_it?),
        "that spell" => Some(that_spell?),
        "~" | "this spell" => None,
        _ => return None,
    };
    let another = of.as_ref().is_some_and(|of| *of != magic_ir::Ref::SelfObj);
    let (what, not) = match what.strip_suffix(" was") {
        Some(what) => (what, false),
        None => {
            let not = [" wasn't", " was not"];
            (not.iter().find_map(|n| what.strip_suffix(n))?, true)
        }
    };
    let (what, not) = match what.strip_prefix("no ") {
        Some(what) => (what, !not),
        None => (what, not),
    };
    let at_least = what
        .strip_prefix("at least ")
        .and_then(|w| w.split_once(' '));
    let (at_least, what) = match at_least.or_else(|| what.split_once(" or more ")) {
        Some((n, what)) => (parse_small_number(n)?, what),
        None => (1, what),
    };
    let from = match what {
        "{s}" => Some(ManaSourceKind::Snow),
        "mana" if another => None,
        _ => Some(source_kind(what.strip_prefix("mana from ")?)?),
    };
    let spent = Amount::ManaSpentToCast { of, from };
    let compare = Condition::Compare {
        left: Box::new(spent),
        op: CompareOp::Ge,
        right: Box::new(Amount::Const { n: at_least }),
    };
    Some(match not {
        true => Condition::Not {
            of: Box::new(compare),
        },
        false => compare,
    })
}

/// "Color(s) of mana spent to cast it".
fn colors_spent(tokens: &[Token<'_>], scope: &dyn ParserScope) -> Option<(Amount, usize)> {
    if let Some(n) = says(tokens, "color(s) of mana spent to cast that spell") {
        let of = scope.meant(Word::That(super::it::Noun::Spell), Need::Nothing)?;
        return Some((Amount::ColorsOfManaSpentToCast { of: Some(of) }, n));
    }
    let n = says(tokens, "color(s) of mana spent to cast ~|it")?;
    let it = tokens[n - 1]
        .eq_ci("it")
        .then(|| scope.meant(Word::It, Need::Nothing));
    let of = it.flatten().filter(|of| *of != magic_ir::Ref::SelfObj);
    Some((Amount::ColorsOfManaSpentToCast { of }, n))
}

/// "Of its colors", "of that spell's colors", "colors that spell is".
fn colors_of(tokens: &[Token<'_>], scope: &dyn ParserScope) -> Option<(Amount, usize)> {
    let it = |of, n| Some((Amount::ColorsOfObject { of }, n));
    if let Some(n) = says(tokens, "of its colors") {
        return it(scope.meant(Word::It, Need::Nothing)?, n);
    }
    let of = says(tokens, "of")?;
    let end = find(tokens, "colors").filter(|end| *end <= 5)?;
    let mut whose = tokens[of..end].to_vec();
    if whose.last()?.eq_ci("'s") {
        whose.pop();
    } else {
        let last = whose.last_mut()?;
        last.raw = last.raw.strip_suffix("'s")?;
        last.kind = TokenKind::Word(last.raw);
    }
    let (whose_ref, n) = parse_ref(&whose, scope)?;
    (n == whose.len()).then_some(())?;
    it(whose_ref, end + 1)
}

/// "+1/+1 counter(s) on creatures you control", "kind(s) of counters on it", "counter(s) on ~".
fn counters(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    if let Some(n) = says(tokens, "kind(s) of counter(s) on") {
        let (of, used) = parse_ref(&tokens[n..], scope)?;
        return Some((Amount::DistinctCounterKindsOn { of }, n + used));
    }
    let at = (0..3).find(|&at| {
        tokens
            .get(at..)
            .and_then(|t| says(t, "counter(s) on|among"))
            .is_some()
    })?;
    let on = &tokens[at + 2..];
    let one = parse_ref(on, scope);
    let before = ctx.interner.checkpoint();
    let counter = match at {
        0 => CounterTarget::Any,
        _ => {
            let name: Vec<&str> = tokens[..at].iter().map(|t| t.raw).collect();
            let name = normalize_counter_name(&name.join(" "))?;
            CounterTarget::Specific(ctx.interner.intern_counter(&name))
        }
    };
    if let Some((of, n)) = one {
        return Some((Amount::CountersOn { counter, of }, at + 2 + n));
    }
    let Some((filter, n)) = things(on, ctx, scope) else {
        ctx.interner.rollback(before);
        return None;
    };
    let amount = match counter {
        CounterTarget::Specific(counter) => Amount::CountersAmong { filter, counter },
        _ => Amount::TotalCountersAmong { filter },
    };
    Some((amount, at + 2 + n))
}

/// "Artifact(s) that entered the battlefield under your control this turn", "Zubera(s) that died this
/// turn", "instant and sorcery spell(s) you've cast this turn".
fn of_the_turn(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    let entered = [
        "that entered the battlefield under your control this turn",
        "that entered under your control this turn",
        "you had enter the battlefield under your control this turn",
    ];
    let went = [
        "put into a graveyard from the battlefield this turn",
        "that was|were put into a|your graveyard|graveyards from the battlefield this turn",
        "that died this turn",
    ];
    let first = |all: &[&str]| {
        all.iter().find_map(|said| {
            let at = find(tokens, said).filter(|at| (1..=8).contains(at))?;
            Some((at, at + said.split(' ').count()))
        })
    };
    if let Some((at, end)) = first(&entered) {
        let filter = all_of(&tokens[..at], ctx, scope)?;
        return Some((Amount::EnteredThisTurn { filter }, end));
    }
    if let Some((at, end)) = first(&went) {
        let mut filter = all_of(&tokens[..at], ctx, scope)?;
        if tokens[at..end].iter().any(|t| t.eq_ci("your")) {
            filter.owner = Some(RelativeControl::You);
        }
        return Some((Amount::DiedThisTurn { filter }, end));
    }
    let (at, end) = first(&["you've cast this turn"])?;
    let (mut from, other) = (0, tokens[0].eq_ci("other"));
    if other {
        from = 1;
    }
    let kind = tokens[from..at].iter().map(|t| match t.eq_ci("and") {
        // "Instant and sorcery spells" are the ones that are either.
        true => Token {
            raw: "or",
            kind: TokenKind::Word("or"),
            ..t.clone()
        },
        false => t.clone(),
    });
    let kind = kind.collect::<Vec<_>>();
    let filter = match says(&kind, "spell(s)") {
        Some(n) if n == kind.len() => None,
        _ => Some(all_of(&kind, ctx, scope)?),
    };
    let cast = Amount::SpellsCastThisTurnCount {
        filter,
        who: Some(SpellsCastWho::You),
        before_it: false,
    };
    // This one, or the one it was triggered by, is among them.
    let but_this = |all| Amount::Max {
        args: vec![
            Amount::Sum {
                args: vec![all, Amount::Const { n: -1 }],
            },
            Amount::Const { n: 0 },
        ],
    };
    Some((if other { but_this(cast) } else { cast }, end))
}

/// "Color(s) among other legendary permanents you control", "creature type(s) among creatures you
/// control", "differently named artifact token(s) you control".
fn different_among(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    if let Some(n) = says(tokens, "color(s) among") {
        let (filter, used) = things(&tokens[n..], ctx, scope)?;
        let filter = Some(filter);
        let player = PlayerRef::You;
        return Some((Amount::ColorsAmongPermanents { filter, player }, n + used));
    }
    if let Some(n) = says(tokens, "creature type(s) among") {
        let (filter, used) = things(&tokens[n..], ctx, scope)?;
        filter
            .types_any
            .contains(CardTypeMask::CREATURE)
            .then_some(())?;
        return Some((Amount::CreatureTypesAmong { filter }, n + used));
    }
    let n = says(tokens, "differently named")?;
    let (of, used) = things(&tokens[n..], ctx, scope)?;
    Some((Amount::DistinctNamesCount { of }, n + used))
}

/// "The damage prevented this way".
pub(super) fn prevented() -> Amount {
    Amount::CountedThisWay {
        kind: CountedThisWayKind::DamagePrevented,
        whose: None,
        of: None,
        sharing: None,
    }
}

/// "The life they lost this turn".
pub(super) fn life_lost(tokens: &[Token<'_>], scope: &dyn ParserScope) -> Option<(Amount, usize)> {
    let the = says(tokens, "the life").or_else(|| says(tokens, "the amount of life"))?;
    let rest = &tokens[the..];
    let (player, n) = match says(rest, "you|you've lost this turn") {
        Some(n) => (PlayerRef::You, n),
        None => {
            let they = says(rest, "they|they've lost this turn");
            let n = they.or_else(|| says(rest, "that player lost this turn"))?;
            (scope.last_player_ref()?, n)
        }
    };
    Some((Amount::LifeLostThisTurn { player }, the + n))
}

/// "Basic land type(s) among lands they control", "card(s) they've drawn this turn".
fn theirs(tokens: &[Token<'_>], scope: &dyn ParserScope) -> Option<(Amount, usize)> {
    let one = scope.last_player_ref()?;
    let domain = "basic land type(s) among lands they control";
    let drawn = "card(s) they've drawn this turn";
    let lost = "1 life they|they've lost this turn";
    let any = [
        (
            domain,
            Amount::Domain {
                player: one.clone(),
            },
        ),
        (
            drawn,
            Amount::CardsDrawnThisTurn {
                player: one.clone(),
            },
        ),
        (lost, Amount::LifeLostThisTurn { player: one }),
    ];
    any.into_iter()
        .find_map(|(said, amount)| Some((amount, says(tokens, said)?)))
}

pub(super) fn counted(
    tokens: &[Token<'_>],
    ctx: &mut ParseCtx<'_>,
    scope: &mut dyn ParserScope,
) -> Option<(Amount, usize)> {
    let just_prevented = says(tokens, "1 damage prevented this way");
    just_prevented
        .map(|n| (prevented(), n))
        .or_else(|| said_as_it_is(tokens))
        .or_else(|| theirs(tokens, scope))
        .or_else(|| colors_spent(tokens, scope))
        .or_else(|| mana_spent_from(tokens, scope))
        .or_else(|| times_cast(tokens, scope))
        .or_else(|| colors_of(tokens, scope))
        .or_else(|| opponents_who(tokens, ctx, scope))
        .or_else(|| counters(tokens, ctx, scope))
        .or_else(|| of_the_turn(tokens, ctx, scope))
        .or_else(|| different_among(tokens, ctx, scope))
}

/// Exactly that, where nothing it could point at was named before.
pub(super) fn just(tokens: &[Token<'_>], ctx: &mut ParseCtx<'_>) -> Option<Amount> {
    let before = ctx.interner.checkpoint();
    match counted(tokens, ctx, &mut super::filter::NullScope) {
        Some((amount, n)) if n == tokens.len() => Some(amount),
        _ => {
            ctx.interner.rollback(before);
            None
        }
    }
}
