//! Damage that's prevented, in words: for what a spell does and for what's always so.

use magic_ir::{AfterPrevented, Amount, DamageBy, DamageFilter, MuchPrevented, PlayerRelation};

use super::Words;

/// Who or what it's about when the damage doesn't say so itself.
#[derive(Default)]
pub(super) struct About {
    pub next: Option<String>,
    pub to: Option<String>,
    pub by: Option<String>,
}

impl Words<'_> {
    pub(super) fn prevented(&self, d: &DamageFilter, much: &MuchPrevented, about: About) -> String {
        let kind = match d.combat {
            Some(true) => "combat damage",
            Some(false) => "noncombat damage",
            None => "damage",
        };
        let much = match (about.next, much) {
            (Some(n), _) => format!("the next {n} {kind}"),
            (None, MuchPrevented::All) => format!("all {kind}"),
            (None, MuchPrevented::AllBut { n }) => format!("all but {n} of the {kind}"),
            (None, MuchPrevented::UpTo { amount }) => match **amount {
                Amount::Const { n } => format!("{n} of the {kind}"),
                _ => format!("⟨{}⟩ of the {kind}", self.amount(amount)),
            },
            (None, MuchPrevented::Half { rounded_up }) => {
                let round = if *rounded_up { "up" } else { "down" };
                format!("half the {kind}, rounded {round},")
            }
        };
        let whom = d.to_player.map(|p| match p {
            PlayerRelation::You => "you",
            PlayerRelation::Opponent | PlayerRelation::EachOpponent => "opponents",
            PlayerRelation::EachPlayer | PlayerRelation::Any => "players",
            PlayerRelation::Target => "target player",
            PlayerRelation::Chosen => "the chosen player",
        });
        let to = [
            whom.map(str::to_string),
            d.to.as_ref().map(|a| self.affected(a)),
            about.to,
        ];
        let to: Vec<String> = to.into_iter().flatten().collect();
        let mut out = format!("prevent {much} that would be dealt");
        if !to.is_empty() {
            out += &format!(" to {}", to.join(" and "));
        }
        if d.both_ways {
            out += " and dealt by it";
        }
        let by = d.by.as_ref().map(|by| match by {
            DamageBy::These { affected } => self.affected(affected),
            DamageBy::BlockingThis => "creatures blocking ~".into(),
            DamageBy::BlockedByThis => "creatures ~ is blocking".into(),
        });
        for by in by.into_iter().chain(about.by) {
            out += &format!(" by {by}");
        }
        if let Some(n) = d.at_most {
            out += &format!(" if it's {n} or less");
        }
        if let Some(n) = d.at_least {
            out += &format!(" if it's {n} or more");
        }
        out
    }

    pub(super) fn after_prevented(&self, then: Option<&AfterPrevented>) -> String {
        let Some(then) = then else {
            return String::new();
        };
        let when = if then.triggers {
            self.aim(&then.targets);
            "when"
        } else {
            "if"
        };
        let event = self.event.replace("what would have dealt it".into());
        let hit = (AfterPrevented::HIT.into(), "what it was for".into());
        self.bound.borrow_mut().push(hit);
        let does = self.steps(&then.effect);
        self.bound.borrow_mut().pop();
        self.event.replace(event);
        let does = does.trim_end_matches('.');
        format!(". {when} damage is prevented this way, {does}")
    }
}
