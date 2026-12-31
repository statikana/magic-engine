//! Conditions about this turn and whose it is: "if an opponent has cast a blue or black spell this turn",
//! "if you cast this spell during your main phase".

use magic_ir::{Amount, CompareOp, Condition, ObjectFilter, PlayerRef, Zone};

use super::ParseCtx;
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
