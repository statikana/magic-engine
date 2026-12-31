//! Voting (CR 701.38): what is voted for, and what the votes are called afterwards. Which words can be
//! voted for is in the parser's context, because later sentences only name them.

use magic_ir::{
    Amount, Condition, LoopPlayersKind, PlayerFilter, PlayerRef, PlayerRelation, RuleMod,
    StaticBody, StaticDef,
};

use super::static_def::{eq_ci, make_static, strip_prefix_ci, strip_suffix_ci, trim_sentence};

/// What comes after "votes for", and whether it's secret.
pub(super) fn votes_for(t: &str) -> Option<(&str, bool)> {
    let t = trim_sentence(t);
    let t = strip_prefix_ci(t, "starting with you, ").unwrap_or(t);
    let t = strip_prefix_ci(t, "each player ")?;
    if let Some(t) = strip_prefix_ci(t, "votes for ") {
        return Some((t, false));
    }
    let t = strip_prefix_ci(t, "secretly votes for ")?;
    let shown = [
        ", then those votes are revealed",
        " and those votes are revealed",
    ];
    shown
        .iter()
        .find_map(|s| strip_suffix_ci(t, s))
        .map(|t| (t, true))
}

/// "Grace or condemnation", "blue, black, red, or green".
pub(super) fn words(t: &str) -> Option<Vec<String>> {
    let t = t.replace(", or ", ", ").replace(" or ", ", ");
    let all: Vec<String> = t.split(", ").map(|w| w.trim().to_string()).collect();
    let word = |w: &String| !w.is_empty() && w.split(' ').count() <= 4;
    let object = |w: &String| {
        ["a ", "an ", "another ", "up to "]
            .iter()
            .any(|a| w.starts_with(a))
    };
    (all.len() > 1 && all.iter().all(word) && !all.iter().any(object)).then_some(all)
}

fn place(word: &str, words: &[String]) -> Option<u8> {
    let at = words.iter().position(|w| eq_ci(w, word))?;
    u8::try_from(at).ok()
}

/// "Grace gets more votes", "torture gets more votes or the vote is tied".
pub(super) fn condition(t: &str, words: &[String]) -> Option<Condition> {
    let t = trim_sentence(t);
    let ends = [
        (" gets more votes or the vote is tied", true),
        (" gets the most votes or is tied for the most votes", true),
        (" gets more votes", false),
        (" gets the most votes", false),
    ];
    let won = |&(end, or_tied): &(&str, bool)| {
        let n = place(strip_suffix_ci(t, end)?, words)?;
        Some(Condition::VoteWon { n, or_tied })
    };
    ends.iter().find_map(won)
}

/// What "for each" and "the number of" can say: "grace vote", "vote they received".
pub(super) fn counted(t: &str, words: &[String]) -> Option<Amount> {
    let received = [
        ("they received", PlayerRef::EachLoopPlayer),
        ("that player received", PlayerRef::EachLoopPlayer),
        ("you received", PlayerRef::You),
    ];
    for (who, player) in received {
        if eq_ci(t, &format!("vote {who}")) || eq_ci(t, &format!("votes {who}")) {
            return Some(Amount::VotesFor { player });
        }
    }
    for (whose, alike) in [("you voted for", true), ("you didn't vote for", false)] {
        if eq_ci(t, &format!("opponents who voted for a choice {whose}")) {
            return Some(Amount::OpponentsVoted { alike });
        }
    }
    let word = strip_suffix_ci(t, " vote").or_else(|| strip_suffix_ci(t, " votes"))?;
    place(word, words).map(|n| Amount::Votes { n })
}

/// "For each money vote, …": which votes, and what happens. With "the voter" in it, it's about whoever
/// cast that vote.
pub(super) fn for_each<'t>(t: &'t str, words: &[String]) -> Option<(u8, &'t str)> {
    let (vote, rest) = strip_prefix_ci(t, "for each ")?.split_once(", ")?;
    let n = place(strip_suffix_ci(vote, " vote")?, words)?;
    Some((n, rest))
}

/// "A creature card for each wild vote": which votes, and what comes before.
pub(super) fn for_each_after<'t>(t: &'t str, words: &[String]) -> Option<(u8, &'t str)> {
    let (before, vote) = trim_sentence(t).rsplit_once(" for each ")?;
    let n = place(strip_suffix_ci(vote, " vote")?, words)?;
    Some((n, before))
}

/// "Each opponent who voted for a choice you voted for", and what they do.
pub(super) fn voted_alike(t: &str) -> Option<(LoopPlayersKind, &str)> {
    if let Some(rest) = strip_prefix_ci(t, "each player who received no votes ") {
        return Some((LoopPlayersKind::WithoutVotes, rest));
    }
    let rest = strip_prefix_ci(t, "each opponent who voted for a choice ")?;
    let alike = strip_prefix_ci(rest, "you voted for ").map(|r| (true, r));
    let (alike, rest) =
        alike.or_else(|| strip_prefix_ci(rest, "you didn't vote for ").map(|r| (false, r)))?;
    Some((LoopPlayersKind::OpponentsVoted { alike }, rest))
}

/// "While voting, you may vote an additional time", and the same for villainous choices.
pub(super) fn one_more(t: &str, condition: Option<Condition>) -> Option<StaticDef> {
    let t = trim_sentence(t);
    let vote = [
        "while voting, you may vote an additional time",
        "while voting, you get an additional vote",
    ];
    let villainous =
        "if an opponent would face a villainous choice, they face that choice an additional time";
    let (rule, relation) = if vote.iter().any(|v| eq_ci(t, v)) {
        (RuleMod::OneMoreVote, PlayerRelation::You)
    } else if eq_ci(t, villainous) {
        let rule = RuleMod::OneMoreVillainousChoice;
        (rule, PlayerRelation::EachOpponent)
    } else {
        return None;
    };
    let who = PlayerFilter { relation };
    Some(make_static(
        StaticBody::RuleModifier { rule, who },
        condition,
    ))
}
