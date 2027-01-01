//! Conditions about this turn and whose it is: "if an opponent has cast a blue or black spell this turn",
//! "if you cast this spell during your main phase".

use magic_ir::{
    Amount, CardTypeMask, Compare, CompareOp, Condition, ObjectFilter, ObjectPredicate,
    ParityFilter, PlayerRef, StatKind, Zone,
};

use super::ParseCtx;
use super::filter::ParserScope;
use super::it::{Need, Noun, Word};
use super::static_def::{strip_prefix_ci, strip_suffix_ci};
use super::value::parse_small_number;

/// "Two or more spells", "a blue or black spell": how many, and which.
fn spells(text: &str, ctx: &mut ParseCtx<'_>) -> Option<(u16, Option<Box<ObjectFilter>>)> {
    let (n, kind) = match text.split_once(" or more ") {
        Some((n, kind)) => (parse_small_number(n)?, kind.to_string()),
        None => {
            let kind = strip_prefix_ci(text, "a ").or_else(|| strip_prefix_ci(text, "an "))?;
            (1, format!("{kind}s"))
        }
    };
    if kind.eq_ignore_ascii_case("spells") {
        return Some((n as u16, None));
    }
    let of = super::locks::spells(&kind, ctx)?;
    Some((n as u16, Some(Box::new(of))))
}

/// "Its mana value is odd", "it's a spell with lesser mana value": than the spell that was cast.
pub(super) fn about_its_value(text: &str, scope: &dyn ParserScope) -> Option<Condition> {
    let it = scope.meant(Word::It, Need::Nothing)?;
    let low = text.trim().trim_end_matches('.').to_ascii_lowercase();
    let mut like = ObjectFilter::default();
    let parity = |parity| like_this(ObjectPredicate::ManaValueParity { parity });
    match low.as_str() {
        "its mana value is odd" => like = parity(ParityFilter::Odd),
        "its mana value is even" => like = parity(ParityFilter::Even),
        "it's a spell with lesser mana value" => {
            let of = scope.meant(Word::That(Noun::Spell), Need::Nothing)?;
            (of != it).then_some(())?;
            like.types_none = CardTypeMask::LAND;
            like.mana_value = Some(Compare {
                op: CompareOp::Lt,
                value: Box::new(Amount::Stat {
                    of,
                    stat: StatKind::ManaValue,
                    lki: false,
                }),
            });
        }
        _ => return None,
    }
    Some(Condition::MatchesFilter {
        target: Some(it),
        filter: Box::new(like),
        any: false,
    })
}

fn like_this(extra: ObjectPredicate) -> ObjectFilter {
    ObjectFilter {
        extra: vec![extra],
        ..ObjectFilter::default()
    }
}

/// Cards in that zone of somebody's: how many, if it's so of anybody at all.
fn anybody(zone: Zone, op: CompareOp, n: i32) -> Condition {
    let is = |left, op, n| Condition::Compare {
        left: Box::new(left),
        op,
        right: Box::new(Amount::Const { n }),
    };
    let of = |of| Amount::CardsIn { zone, of };
    let like = Box::new(is(of(PlayerRef::EachLoopPlayer), op, n));
    let theirs = is(Amount::OpponentsLike { like }, CompareOp::Ge, 1);
    Condition::Or {
        of: vec![is(of(PlayerRef::You), op, n), theirs],
    }
}

pub(super) fn condition(text: &str, ctx: &mut ParseCtx<'_>) -> Option<Condition> {
    let text = text.trim().trim_end_matches('.');
    let with_it = |c: Condition| Condition::And {
        of: vec![Condition::WasCast { from_hand: false }, c],
    };
    match text.to_ascii_lowercase().as_str() {
        // It's done before the phase can end.
        "you cast ~ during your main phase" => return Some(with_it(Condition::IsYourMainPhase)),
        "your library has no cards in it"
        | "there are no cards in your library"
        | "you have no cards in your library" => {
            let cards = Amount::CardsIn {
                zone: Zone::Library,
                of: PlayerRef::You,
            };
            return Some(Condition::Compare {
                left: Box::new(cards),
                op: CompareOp::Le,
                right: Box::new(Amount::Const { n: 0 }),
            });
        }
        "you have exactly zero or seven cards in hand" => {
            let hand = |n| Condition::Compare {
                left: Box::new(Amount::CardsIn {
                    zone: Zone::Hand,
                    of: PlayerRef::You,
                }),
                op: CompareOp::Eq,
                right: Box::new(Amount::Const { n }),
            };
            return Some(Condition::Or {
                of: vec![hand(0), hand(7)],
            });
        }
        "each player has no cards in hand" => {
            return Some(Condition::Not {
                of: Box::new(anybody(Zone::Hand, CompareOp::Ge, 1)),
            });
        }
        "a library has twenty or fewer cards in it" => {
            return Some(anybody(Zone::Library, CompareOp::Le, 20));
        }
        "it's your first, second, or third turn of the game" => {
            let more = Condition::YourTurnsTakenAtLeast {
                min: 4,
                only_during_your_turn: false,
            };
            let not_yet = Condition::Not { of: Box::new(more) };
            return Some(Condition::And {
                of: vec![Condition::IsYourTurn, not_yet],
            });
        }
        _ => {}
    }
    let today = strip_suffix_ci(text, " this turn")?;
    if today.eq_ignore_ascii_case("one or more cards left your graveyard") {
        return Some(Condition::CardLeftYourGraveyardThisTurn);
    }
    if let Some(what) = strip_prefix_ci(today, "an opponent has cast ")
        .or_else(|| strip_prefix_ci(today, "an opponent cast "))
    {
        let (n, filter) = spells(what, ctx)?;
        return Some(Condition::OpponentCastSpellsAtLeast { n, filter });
    }
    let with = strip_prefix_ci(today, "you attacked with ")?;
    let n = parse_small_number(strip_suffix_ci(with, " or more creatures")?)?;
    Some(Condition::CreaturesAttackedCountThisTurn { min: n as u16 })
}
