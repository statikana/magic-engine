//! Sentences that say what another way of putting it says too, and that one is read already.

use super::*;

/// What a sentence says, and the same as it's usually said.
const SAME: [(&str, &str); 16] = [
    ("all the cards from your hand", "all cards from your hand"),
    ("with a cycling ability", "with cycling"),
    (
        "the mana value of the sacrificed artifact",
        "the sacrificed artifact's mana value",
    ),
    (
        "if a spell cast this way would be put into",
        "if that spell would be put into",
    ),
    // What isn't there any more is another card by then (CR 400.7).
    ("if any of those cards remain exiled, ", ""),
    (
        "put any of those cards that remain exiled",
        "put those cards",
    ),
    ("then the player shuffles", "then that player shuffles"),
    (
        "shuffle ~ and your graveyard into their owner's library",
        "shuffle ~ into its owner's library, then shuffle all cards from your graveyard into your library",
    ),
    (
        "shuffle your graveyard into your library",
        "shuffle all cards from your graveyard into your library",
    ),
    (
        "each opponent and each creature they control",
        "each creature your opponents control and each opponent",
    ),
    (
        "each opponent and each creature and planeswalker they control",
        "each creature and planeswalker your opponents control and each opponent",
    ),
    ("sacrifice the creature at", "sacrifice that creature at"),
    (
        "all cards revealed this way that weren't put onto the battlefield",
        "the rest",
    ),
    (
        "look at that many cards from the top of",
        "look at the top that many cards of",
    ),
    (
        "reveal that many cards from the top of",
        "reveal the top that many cards of",
    ),
    (
        "exile that many cards from the top of",
        "exile the top that many cards of",
    ),
];

/// "You gain half X life and draw half X cards. Round down each time", "draw half X cards, rounded
/// down", "~ deals five times X damage to": the same with "equal to".
fn equal_to(text: &str, rounded: Option<&str>) -> Option<Vec<String>> {
    let low = text.to_ascii_lowercase();
    if let Some(at) = low.find(" times x damage to") {
        let n = low[..at].rfind(' ')?;
        let to = &text[at + " times x damage".len()..];
        let n = &text[n + 1..at];
        let who = &text[..at - n.len()];
        return Some(vec![format!("{who}damage equal to {n} times X{to}.")]);
    }
    let mut out = Vec::new();
    for part in low.contains("half x ").then_some(text)?.split(" and ") {
        let (what, how) = match (rounded, part.rsplit_once(", rounded ")) {
            (Some(how), None) => (part, how),
            (None, Some((what, how))) => (what, how),
            _ => return None,
        };
        let (does, of) = what.split_once("half X ")?;
        matches!(of, "life" | "cards").then_some(())?;
        out.push(format!("{does}{of} equal to half X, rounded {how}."));
    }
    Some(out)
}

/// "If you're the monarch, ..." and then "If you're not the monarch, ...": what's done in the one
/// hasn't happened in the other.
pub(super) fn the_opposite(before: &str, now: &str) -> bool {
    let asks = |text: &str| {
        let (asks, _) = strip_prefix_word_ci(text.trim(), "if")?.split_once(',')?;
        Some(asks.to_ascii_lowercase())
    };
    let (Some(before), Some(now)) = (asks(before), asks(now)) else {
        return false;
    };
    [
        ("it isn't ", "it's "),
        ("'re not ", "'re "),
        ("n't ", " "),
        (" don't ", " "),
        (" is not ", " is "),
        ("'s not ", "'s "),
    ]
    .into_iter()
    .any(|(not, is)| now.contains(not) && now.replacen(not, is, 1) == before)
}

const NO_ABILITIES: &str = "activated abilities can't be activated";

/// "It can't be blocked this turn except by Walls", "its activated abilities can't be activated this
/// turn", "detain that creature" (CR 701.35a): it has an ability that says so for as long.
fn has_for_now(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let gains = |who: &str, what: &str, until: &str| {
        let low = who.to_ascii_lowercase();
        let many = [
            "they",
            "those",
            "all ",
            "up to",
            "any number",
            "creatures ",
            "two ",
        ];
        let many = many.iter().any(|w| low.starts_with(w))
            || low.contains(" and ")
            || low.contains("creatures you");
        let gain = if many && !low.starts_with("each ") {
            "gain"
        } else {
            "gains"
        };
        format!("{who} {gain} \"{what}.\" until {until}.")
    };
    if let Some(at) = lower.find(" can't be blocked this turn except by ") {
        let by = &text[at + " can't be blocked this turn except by ".len()..];
        // "When you do", "until end of turn": those aren't its name.
        let who = &text[..at];
        let (before, who) = match who.rfind(", ") {
            Some(comma) => who.split_at(comma + 2),
            None => ("", who),
        };
        let what = format!("This creature can't be blocked except by {by}");
        return Some(format!("{before}{}", gains(who, &what, "end of turn")));
    }
    let both =
        "This permanent can't attack or block, and its activated abilities can't be activated";
    if let Some(what) = strip_prefix_word_ci(text, "detain") {
        return Some(gains(what, both, "your next turn"));
    }
    if let Some(at) = lower.find("detain ")
        && (at == 0 || lower[..at].ends_with(", "))
    {
        let what = &text[at + "detain ".len()..];
        return Some(format!(
            "{}{}",
            &text[..at],
            gains(what, both, "your next turn")
        ));
    }
    if let Some(rest) = strip_prefix_word_ci(text, "until your next turn,")
        && let Some(at) = find_ascii_ci_from(rest.as_bytes(), b" can't attack or block", 0)
        && let after = rest[at + " can't attack or block".len()..].trim_start_matches(',')
        && [" and its ", " and their "]
            .iter()
            .any(|w| after.strip_prefix(w) == Some(NO_ABILITIES))
    {
        return Some(gains(rest[..at].trim(), both, "your next turn"));
    }
    let (whose, until) = lower.split_once(NO_ABILITIES)?;
    let until = match until.trim() {
        "this turn" => "end of turn",
        "until your next turn" => "your next turn",
        _ => return None,
    };
    let who = match whose.trim() {
        "its" => "It",
        "their" => "They",
        whose => &text[..whose.strip_suffix("'s")?.len()],
    };
    Some(gains(
        who,
        "This permanent's activated abilities can't be activated",
        until,
    ))
}

/// "If you control artifacts named Crown of Empires and Throne of Empires" is one of each.
fn one_of_each(text: &str) -> Option<String> {
    const MANY: &str = "you control artifacts named ";
    let (before, names) = text.split_once(MANY)?;
    let (names, after) = names.split_at(names.find([',', '.']).unwrap_or(names.len()));
    let (one, other) = names.split_once(" and ")?;
    Some(format!(
        "{before}you control an artifact named {one} and an artifact named {other}{after}."
    ))
}

/// "If you don't put the card into your hand, you may put it into your graveyard": if you don't.
fn if_you_dont(text: &str) -> Option<String> {
    let (did, then) = strip_prefix_word_ci(text, "if you don't")?.split_once(", ")?;
    let did = did.trim();
    let did = strip_suffix_word_ci(did, "this way").unwrap_or(did);
    let (does, what) = did.split_once(' ')?;
    let whats = match does {
        "cast" | "play" | "reveal" => ["", "", ""],
        "put" => [
            "into your hand",
            "onto the battlefield",
            "into your graveyard",
        ],
        _ => return None,
    };
    let it = ["it", "that card", "the card", "the exiled card"];
    let said = it.iter().any(|it| {
        let to = strip_prefix_word_ci(what, it).map(str::trim);
        to.is_some_and(|to| whats.contains(&to))
    });
    said.then(|| format!("If you don't, {then}."))
}

/// "You may cast it without paying its mana cost if its mana value is odd": the other way round.
fn if_it_is(text: &str) -> Option<String> {
    const FREE: &str = " without paying its mana cost if ";
    let at = text.find(FREE)?;
    let (does, when) = (&text[..at], &text[at + FREE.len()..]);
    let does = strip_prefix_word_ci(does, "then").unwrap_or(does);
    [
        "you may cast it",
        "you may cast that card",
        "you may cast the exiled card",
    ]
    .iter()
    .any(|d| eq_ci(does, d))
    .then_some(())?;
    let when = when.replace("that spell's mana value", "its mana value");
    (when.starts_with("its mana value ") || when.starts_with("it's a")).then_some(())?;
    Some(format!(
        "If {when}, {} without paying its mana cost.",
        does.to_lowercase()
    ))
}

/// "4 damage to any target and 3 damage to each of up to two other targets": the second time.
fn damage_twice(text: &str) -> Option<(usize, String)> {
    let at = text.find(" and ")?;
    let (first, then) = (&text[..at], &text[at + " and ".len()..]);
    let (who, _) = first.split_once(" deals ")?;
    let (n, to) = then.split_once(" damage to each of ")?;
    parse_small_number(n)?;
    first.find(" damage to ")?;
    let who = who.rsplit_once(", ").map_or(who, |(_, who)| who);
    Some((at, format!("{who} deals {n} damage to each of {to}.")))
}

/// "If eight or more mana was spent to cast that spell, ~ deals that much damage": as much as was spent.
fn as_was_spent(text: &str) -> Option<String> {
    const SPENT: &str = " mana was spent to cast that spell, ";
    const MUCH: &str = " deals that much damage to ";
    let at = text.find(SPENT)? + SPENT.len();
    let (asks, does) = text.split_at(at);
    strip_prefix_word_ci(asks, "if")?;
    let (who, to) = does.split_once(MUCH)?;
    Some(format!(
        "{asks}{who} deals damage equal to the amount of mana spent to cast that spell to {to}."
    ))
}

/// "Create a green Saproling creature token", and nothing said of what it has yet.
fn makes_one(t: &str) -> bool {
    let creates = find_word_ci(t, "create").or_else(|| find_word_ci(t, "creates"));
    let Some(token) = creates.and_then(|at| t[at..].split_once(' ')) else {
        return false;
    };
    let token = token.1;
    let one = strip_prefix_word_ci(token, "a").or_else(|| strip_prefix_word_ci(token, "an"));
    let Some((_, after)) = one.and_then(|one| one.split_once(" token")) else {
        return false;
    };
    let named = strip_prefix_word_ci(after.trim(), "named");
    after.is_empty() || named.is_some_and(|name| !name.contains(" with "))
}

const EXILE_AND_COLLECT: &str = "you may exile it and collect evidence ";

/// "Pay {2}{B}. If you don't, you lose the game" is losing it unless that's paid. "An opponent gains
/// control of ~" is choosing one, and that player gaining control of it.
pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut out: Vec<NormalizedSentence> = Vec::new();
    let mut any = false;
    for (at, sentence) in sentences.iter().enumerate() {
        let text = trim_trailing_period(sentence.text.trim());
        if eq_ci(text, "if you don't, you lose the game")
            && let Some(before) = out.last_mut()
            && let Some((when, cost)) = trim_trailing_period(before.text.trim())
                .rsplit_once(", ")
                .map_or_else(
                    || Some(("", before.text.trim())),
                    |(when, does)| Some((when, does)),
                )
            && let Some(cost) = strip_prefix_word_ci(cost, "pay")
        {
            let comma = if when.is_empty() { "" } else { ", " };
            let cost = trim_trailing_period(cost);
            before.text = format!("{when}{comma}you lose the game unless you pay {cost}.");
            before.span.end = sentence.span.end;
            any = true;
            continue;
        }
        // "Create a 5/1 red Elemental creature token named Lightning Rager. It has trample and haste".
        if let Some(has) = strip_prefix_word_ci(text, "it has")
            && let Some(before) = out.last_mut()
            && let token = trim_trailing_period(before.text.trim())
            && makes_one(token)
        {
            before.text = format!("{token} with {has}.");
            before.span.end = sentence.span.end;
            any = true;
            continue;
        }
        let mut sentence = sentence.clone();
        // "You may exile it and collect evidence 4. If you do, return it": it isn't evidence, and without
        // enough of that it stays where it is.
        if let Some(at) = find_ascii_ci_from(text.as_bytes(), EXILE_AND_COLLECT.as_bytes(), 0) {
            let (when, n) = (&text[..at], &text[at + EXILE_AND_COLLECT.len()..]);
            sentence.text = format!("{when}you may collect evidence {n} with other cards.");
            any = true;
        }
        let before = at.checked_sub(1).map(|at| sentences[at].text.as_bytes());
        let collected = before
            .is_some_and(|b| find_ascii_ci_from(b, EXILE_AND_COLLECT.as_bytes(), 0).is_some());
        if collected && let Some(does) = strip_prefix_word_ci(text, "if you do,") {
            let does = does.trim().replacen("return ~ ", "return it ", 1);
            sentence.text = format!("If you do, exile it, then {does}.");
            any = true;
        }
        for (one, usual) in SAME {
            if let Some(at) = find_ascii_ci_from(text.as_bytes(), one.as_bytes(), 0) {
                sentence.text = format!("{}{usual}{}.", &text[..at], &text[at + one.len()..]);
                any = true;
                break;
            }
        }
        if let Some(each) = one_of_each(text) {
            sentence.text = each;
            any = true;
        }
        let next = sentences
            .get(at + 1)
            .map(|s| trim_trailing_period(s.text.trim()));
        let rounded = next.and_then(|next| {
            let how = strip_suffix_word_ci(strip_prefix_word_ci(next, "round")?, "each time")?;
            matches!(how, "down" | "up").then_some(how)
        });
        if let Some(mut parts) = equal_to(text, rounded)
            && let Some(last) = parts.pop()
        {
            for part in parts {
                let mut one = sentence.clone();
                one.text = part;
                out.push(one);
            }
            sentence.text = last;
            any = true;
        } else if at > 0
            && strip_prefix_word_ci(text, "round")
                .is_some_and(|r| strip_suffix_word_ci(r, "each time").is_some())
            && equal_to(
                trim_trailing_period(sentences[at - 1].text.trim()),
                Some("down"),
            )
            .is_some()
        {
            continue;
        }
        // "Look at the top three cards of your library, then put one into your hand and the rest …".
        let of_them = [
            ", then put one into your hand and ",
            ", then put one of them into your hand and ",
            ", then put one of those cards into your hand and ",
        ];
        let of_them = of_them.iter().find_map(|then| {
            let at = find_ascii_ci_from(text.as_bytes(), then.as_bytes(), 0)?;
            let (look, rest) = (&text[..at], &text[at + then.len()..]);
            strip_suffix_word_ci(look, "cards of your library")?;
            let put = format!("Put one of them into your hand and {rest}.");
            Some((format!("{look}."), put))
        });
        if let Some((look, put)) = of_them {
            let mut first = sentence.clone();
            first.text = look;
            out.push(first);
            sentence.text = put;
            any = true;
        }
        // "Target opponent mills three cards. Put a land card from their graveyard onto ...": whoever was
        // spoken of, not whoever does this.
        let you_do = ["put", "you may put", "exile", "you may exile"];
        if you_do.iter().any(|w| starts_with_word_ci(text, w))
            && let Some(at) = find_word_ci(text, "from their graveyard")
        {
            let (before, after) = (&text[..at], &text[at + "from their graveyard".len()..]);
            sentence.text = format!("{before}from that player's graveyard{after}.");
            any = true;
        }
        // "If a creature would die this turn, exile it instead. Return it to the battlefield ...".
        let and_then = next.filter(|n| starts_with_word_ci(n, "return it"));
        if let Some(and_then) = and_then
            && starts_with_word_ci(text, "if")
            && find_word_ci(text, "would").is_some()
            && let Some(before) = strip_suffix_word_ci(text, "exile it instead")
        {
            let and_then = &and_then["return".len()..];
            sentence.text = format!("{before} instead exile it and return{and_then}.");
            any = true;
        } else if at > 0
            && starts_with_word_ci(text, "return it")
            && let before = trim_trailing_period(sentences[at - 1].text.trim())
            && starts_with_word_ci(before, "if")
            && find_word_ci(before, "would").is_some()
            && strip_suffix_word_ci(before, "exile it instead").is_some()
        {
            continue;
        }
        // One after the other, without the "then".
        if let Some(found) = strip_prefix_word_ci(text, "sacrifice ~, search") {
            let mut first = sentence.clone();
            first.text = "Sacrifice ~.".into();
            out.push(first);
            sentence.text = format!("Search {found}.");
            any = true;
        }
        if let Some(other) = if_you_dont(text).or_else(|| if_it_is(text)) {
            sentence.text = other;
            any = true;
        }
        if let Some(much) = as_was_spent(text) {
            sentence.text = much;
            any = true;
        }
        if let Some(has) = has_for_now(text) {
            sentence.text = has;
            any = true;
        }
        if let Some((at, second)) = damage_twice(text) {
            let mut first = sentence.clone();
            first.text = format!("{}.", &text[..at]);
            out.push(first);
            sentence.text = second;
            any = true;
        }
        if let Some(does) = strip_prefix_word_ci(text, "an opponent gains control of") {
            let what = does.to_string();
            let mut chosen = sentence.clone();
            chosen.text = "Choose an opponent.".into();
            out.push(chosen);
            sentence.text = format!("That player gains control of {what}.");
            any = true;
        }
        out.push(sentence);
    }
    any.then_some(out)
}
