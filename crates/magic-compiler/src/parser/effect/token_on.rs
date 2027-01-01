//! "Create a Wicked Role token attached to up to one target creature you control".

use super::*;
use crate::parser::static_def::split_once_ci;

pub(super) fn one(
    token: &str,
    host: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let mark = state.mark(ctx);
    // "A creature you control" is one they'd have to pick.
    let on = parse_object_selector(host, ZoneMask::BATTLEFIELD, ctx, state)
        .filter(|on| !matches!(on, ParsedObj::All(_)));
    let done = on.is_some_and(|on| put(token, on.into_selector(), span, ctx, state).is_some());
    if !done {
        state.rollback(mark, ctx);
    }
    done
}

fn put(
    token: &str,
    on: Selector,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let from = state.steps.len();
    match an_aura(token, ctx) {
        Some(aura) => {
            let op = EffectOp::CreateToken {
                token: Some(Box::new(aura)),
                dynamic_pt: None,
                tapped_and_attacking: false,
                per_opponent_tapped_attacking: None,
                multiply_by_opponents_did_this_way: false,
                benthic_anomaly_clone: false,
                attached_to: None,
            };
            let mut step = make_step(op, Selector::None, span);
            step.bind_as = Some(state.alloc_bind_name("created"));
            state.push_step(step, true);
        }
        None if parse_token_creation_clause(token, span, ctx, state) => {}
        None => return None,
    }
    let [step] = &mut state.steps[from..] else {
        return None;
    };
    let EffectOp::CreateToken { attached_to, .. } = &mut step.op else {
        return None;
    };
    // "That creature fights ..." is about what it's on.
    let host = match &on {
        Selector::Target { index } => Some(Ref::Target { index: *index }),
        _ => None,
    };
    *attached_to = Some(Box::new(on));
    if let Some(host) = host {
        state.set_last(Some((host, from)));
    }
    Some(())
}

/// What `made_plain` puts between an Aura token's name and what it says.
const SAYS: &str = " that says ";

/// "Create a white Aura enchantment token named Mask attached to another target permanent. The token has
/// enchant permanent and umbra armor": in one sentence, and with what it has first.
pub(super) fn made_plain(sentences: &[NormalizedSentence]) -> Option<Vec<NormalizedSentence>> {
    let mut out: Vec<NormalizedSentence> = Vec::new();
    for s in sentences {
        let has = [
            "The token has ",
            "That token has ",
            "It has ",
            "Those tokens have ",
        ];
        let has = has.iter().find_map(|h| strip_prefix_ci(s.text.trim(), h));
        if let Some(has) = has.filter(|h| starts_with_word_ci(h, "enchant"))
            && let Some(last) = out.last_mut()
            && contains_word_ci(&last.text, "Aura enchantment token named")
            && let Some((token, host)) = split_once_ci(&last.text, " attached to ")
        {
            let host = trim_trailing_period(host);
            last.text = format!("{token}{SAYS}{} attached to {host}", has.trim());
            continue;
        }
        out.push(s.clone());
    }
    (out.len() != sentences.len()).then_some(out)
}

fn an_aura(token: &str, ctx: &mut ParseCtx<'_>) -> Option<TokenSpec> {
    let (token, says) = token.split_once(SAYS)?;
    let (looks, name) = token.split_once(" token named ")?;
    let looks = strip_prefix_word_ci(looks, "create a")?;
    let mut spec = TokenSpec {
        name: name.trim().to_string(),
        power: 0,
        toughness: 0,
        colors: ColorMask::empty(),
        types: CardTypeMask::ENCHANTMENT,
        supertypes: SupertypeMask::empty(),
        subtypes: SmallVec::new(),
        type_line: "Enchantment — Aura".to_string(),
        keywords: SmallVec::new(),
        tapped: false,
        quoted_abilities: Vec::new(),
        legendary: false,
        other_side: None,
    };
    for word in looks.split_whitespace() {
        match word {
            "legendary" => {
                spec.legendary = true;
                spec.supertypes = SupertypeMask::LEGENDARY;
            }
            "enchantment" => {}
            "Aura" => spec.subtypes.push(ctx.interner.intern_subtype("Aura")),
            "Curse" => spec.subtypes.push(ctx.interner.intern_subtype("Curse")),
            color => spec.colors |= parse_color_word(color)?,
        }
    }
    // "Enchant creature and "When enchanted creature dies, ..."".
    let (enchant, more) = says.split_once(" and ")?;
    spec.quoted_abilities.push(capitalized(enchant));
    let more = more.trim();
    match more.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(quote) => spec.quoted_abilities.push(quote.to_string()),
        None => spec.keywords = parse_keyword_list_ids(more, ctx)?.into_iter().collect(),
    }
    Some(spec)
}

fn capitalized(t: &str) -> String {
    let mut all = t.trim().chars();
    let first = all.next().into_iter().flat_map(char::to_uppercase);
    first.chain(all).collect()
}

/// "For each creature your opponents control, create a Cursed Role token attached to that creature."
pub(super) fn said(
    text: &str,
    offset: u32,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let t = trim_trailing_period(text.trim());
    let t = strip_prefix_word_ci(t, "then").unwrap_or(t);
    let Some((kind, token)) =
        strip_prefix_word_ci(t, "for each").and_then(|t| split_once_ci(t, ", create "))
    else {
        return false;
    };
    let Some((token, host)) = split_once_ci(token, " attached to ") else {
        return false;
    };
    let span = Span {
        start: offset,
        end: offset + text.len() as u32,
    };
    let that = host.strip_prefix("that ").map(str::trim);
    if host != "it" && !that.is_some_and(|noun| contains_word_ci(kind, noun)) {
        return false;
    }
    let mark = state.mark(ctx);
    let all = match kind.strip_prefix("of ") {
        Some(those) => parse_object_selector(those, ZoneMask::BATTLEFIELD, ctx, state),
        None => {
            let all = format!("each {kind}");
            parse_object_selector(&all, ZoneMask::BATTLEFIELD, ctx, state)
        }
    };
    let token = format!("create {token}");
    let done = all.is_some_and(|all| put(&token, all.into_selector(), span, ctx, state).is_some());
    if !done {
        state.rollback(mark, ctx);
    }
    done
}
