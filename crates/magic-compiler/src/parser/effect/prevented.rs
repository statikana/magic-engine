//! What a spell or ability prevents, and what follows that: "if damage is prevented this way, you gain
//! that much life" (CR 615.5).

use magic_ir::{Affected, AfterPrevented};

use super::*;
use crate::parser::fight_price;
use crate::parser::prevent::{self, Later, Names, Said, Which};
use crate::parser::static_def::parse_affected;

struct InEffect<'s, 'a> {
    state: &'s mut ParserState<'a>,
}

impl Names for InEffect<'_, '_> {
    fn which(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Which> {
        let mark = self.state.mark(ctx);
        let one = parse_any_recipient_selector(t, ctx, self.state);
        let Some(one) = one else {
            self.state.rollback(mark, ctx);
            return parse_affected(t, ctx).map(Which::These);
        };
        Some(match one {
            Selector::SelfObj => Which::These(Affected::SelfObj),
            Selector::AttachedTo => Which::These(Affected::AttachedTo),
            Selector::All { mut filter } => {
                filter.zones = ZoneMask::empty();
                Which::These(Affected::Filter { filter })
            }
            one => Which::One(one),
        })
    }

    fn amount(&mut self, t: &str, ctx: &mut ParseCtx<'_>) -> Option<Amount> {
        parse_amount_str(t, ctx, self.state)
    }
}

/// "Prevent all damage that would be dealt to target creature this turn", and every other way to say so.
pub(super) fn prevents(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let goes = find_word_ci(t, "instead").is_some() && find_word_ci(t, "damage").is_some();
    if find_word_ci(t, "prevent").is_none() && !goes {
        return false;
    }
    let mark = state.mark(ctx);
    let said = prevent::read(t, &mut InEffect { state }, ctx);
    if said.is_some_and(|said| does(said, span, ctx, state).is_some()) {
        return true;
    }
    state.rollback(mark, ctx);
    false
}

fn does(said: Said, span: Span, ctx: &mut ParseCtx<'_>, state: &mut ParserState<'_>) -> Option<()> {
    // Without an end to it, it's a static ability.
    let duration = said.duration?;
    if said.while_.is_some() {
        return None;
    }
    let by = said.by_one.as_ref().and_then(selector_ref);
    let spec = DamagePreventionSpec {
        damage: said.damage,
        much: said.much,
        next: said.next.is_some(),
        once: said.once,
        by_one: said.by_one.map(Box::new),
        chosen: said.chosen,
        chosen_color: said.chosen_color,
        duration: (duration != Duration::EndOfTurn).then_some(duration),
        instead: said.instead,
        ..Default::default()
    };
    let op = EffectOp::PreventDamage {
        spec: Box::new(spec),
    };
    let mut step = make_step(op, said.to_one.unwrap_or(Selector::None), span);
    step.amount = said.next.map(Box::new);
    state.push_step(step, false);
    if let Some(by) = by {
        state.set_last(Some((by, state.steps.len() - 1)));
    }
    if let Some(and) = said.and {
        let later = Later {
            triggers: false,
            by: None,
            does: &and,
        };
        follow(later, span, ctx, state)?;
    }
    Some(())
}

/// "Until your next turn, creatures can't attack you unless their controller pays {2} for each of them".
pub(super) fn price_to_fight(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    if just_cant(t, span, ctx, state).is_some() {
        return true;
    }
    let (t, Some(duration)) = prevent::how_long(t) else {
        return false;
    };
    let mark = state.mark(ctx);
    let Some(price) = fight_price::read(&t, &mut InEffect { state }, ctx) else {
        state.rollback(mark, ctx);
        return false;
    };
    let price = Box::new(price);
    let rule = magic_ir::RuleMod::PriceToFight { price };
    push_rule(rule, you_sel(), duration, span, state);
    true
}

/// "Those creatures can't attack you until your next turn", "that player can't attack you or permanents
/// you control during their next turn".
fn just_cant(
    t: &str,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let theirs = strip_suffix_word_ci(trim_trailing_period(t), "during their next turn");
    let (t, duration) = match theirs {
        Some(t) => (t.to_string(), Duration::UntilEndOfYourNextTurn),
        None => match prevent::how_long(t) {
            (t, Some(duration)) => (t, duration),
            _ => return None,
        },
    };
    let (who, mut price) = fight_price::just_cant(&t)?;
    let mark = state.mark(ctx);
    // "Creatures that player controls": what they'll have by then, too.
    let whose =
        strip_suffix_word_ci(who, "controls").or_else(|| strip_suffix_word_ci(who, "control"));
    let whose = whose.and_then(|who| strip_prefix_word_ci(who, "creatures"));
    let mut about = parse_player_selector(whose.unwrap_or(who).trim(), ctx, state);
    if about.is_none() && theirs.is_none() {
        state.rollback(mark.clone(), ctx);
        match (InEffect { state }).which(who, ctx) {
            Some(Which::These(who)) => price.who = who,
            Some(Which::One(one)) => about = Some(one),
            None => {
                state.rollback(mark, ctx);
                return None;
            }
        }
    }
    if theirs.is_some() && about.is_none() {
        state.rollback(mark, ctx);
        return None;
    }
    let price = Box::new(price);
    let op = EffectOp::GiveRule {
        rule: Box::new(magic_ir::RuleMod::PriceToFight { price }),
        duration,
        about: about.map(Box::new),
        until_theirs: theirs.is_some(),
    };
    state.push_step(make_step(op, you_sel(), span), false);
    Some(())
}

/// "The damage can't be prevented": what the last step deals.
pub(super) fn cant_be(t: &str, state: &mut ParserState<'_>) -> bool {
    if !eq_ci(t, "the damage can't be prevented") && !eq_ci(t, "this damage can't be prevented") {
        return false;
    }
    let last = state.steps.last_mut().map(|s| &mut s.op);
    let Some(EffectOp::Damage {
        cant_be_prevented, ..
    }) = last
    else {
        return false;
    };
    *cant_be_prevented = true;
    true
}

/// A later sentence about the damage that the last step prevents.
pub(super) fn says_what_follows(
    t: &str,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> bool {
    let Some(EffectStep {
        op: EffectOp::PreventDamage { .. },
        span,
        ..
    }) = state.steps.last()
    else {
        return false;
    };
    let span = *span;
    let before = ctx.interner.checkpoint();
    let later = prevent::later(t, ctx);
    let done = later.and_then(|later| follow(later, span, ctx, state));
    if done.is_none() {
        ctx.interner.rollback(before);
    }
    done.is_some()
}

fn follow(
    later: Later<'_>,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<()> {
    let at = state.steps.len().checked_sub(1)?;
    let step = &state.steps[at];
    let EffectOp::PreventDamage { spec } = &step.op else {
        return None;
    };
    let hit = match (&step.subject, &spec.damage.to) {
        (Selector::None, to) => hit(to.as_ref()),
        (one, _) => selector_ref(one).map(|of| (of, CardTypeMask::empty())),
    };
    let more = then(later, hit, span, ctx, state)?;
    let EffectOp::PreventDamage { spec } = &mut state.steps[at].op else {
        return None;
    };
    // "If damage from a creature source is prevented this way, ... If damage from a noncreature ...".
    match &mut spec.then {
        Some(then) if then.triggers == more.triggers && !more.triggers => {
            then.effect.extend(more.effect);
        }
        Some(_) => return None,
        none => *none = Some(Box::new(more)),
    }
    Some(())
}

/// What "that creature" is then, if the damage was for one of these.
fn hit(to: Option<&Affected>) -> Option<(Ref, CardTypeMask)> {
    match to? {
        Affected::SelfObj => Some((Ref::SelfObj, CardTypeMask::empty())),
        Affected::AttachedTo => Some((Ref::AttachedTo, CardTypeMask::CREATURE)),
        Affected::Filter { filter } => {
            let name = AfterPrevented::HIT.to_string();
            Some((Ref::Binding { name }, filter.types_any))
        }
    }
}

fn then(
    later: Later<'_>,
    hit: Option<(Ref, CardTypeMask)>,
    span: Span,
    ctx: &mut ParseCtx<'_>,
    state: &mut ParserState<'_>,
) -> Option<AfterPrevented> {
    let mark = state.mark(ctx);
    let before = state.unparsed.len();
    let about = state.mentions.about_prevented(hit, later.triggers);
    let mentions = std::mem::replace(&mut state.mentions, about);
    let steps = std::mem::take(&mut state.steps);
    let targets = later.triggers.then(|| std::mem::take(&mut state.targets));
    let read = parse_clauses_into(later.does, span.start, ctx, state);
    let mut effect = std::mem::replace(&mut state.steps, steps);
    let targets = targets.map(|t| std::mem::replace(&mut state.targets, t));
    state.mentions = mentions;
    if !read || effect.is_empty() || state.unparsed.len() > before {
        state.rollback(mark, ctx);
        return None;
    }
    if let Some(filter) = later.by {
        for step in &mut effect {
            let by = Condition::MatchesFilter {
                target: Some(Ref::EventObject),
                filter: Box::new(filter.clone()),
                any: false,
            };
            attach_gate_condition(&mut step.gate, by);
        }
    }
    Some(AfterPrevented {
        effect: that_much(effect)?,
        triggers: later.triggers,
        targets: targets.unwrap_or_default(),
    })
}

/// "That much", "the damage prevented this way": it's what the event was about.
pub(super) fn that_much(effect: Vec<EffectStep>) -> Option<Vec<EffectStep>> {
    fn walk(v: &mut serde_json::Value, from: &[serde_json::Value], to: &serde_json::Value) {
        if from.contains(v) {
            *v = to.clone();
            return;
        }
        match v {
            serde_json::Value::Array(all) => all.iter_mut().for_each(|v| walk(v, from, to)),
            serde_json::Value::Object(all) => all.values_mut().for_each(|v| walk(v, from, to)),
            _ => {}
        }
    }
    let prevented = crate::parser::counted::prevented();
    let value = |a: &Amount| serde_json::to_value(a).ok();
    // "It deals that much damage to that player and you draw that many cards": as many as were prevented.
    let dealt = Amount::CountedThisWay {
        kind: CountedThisWayKind::DamageDealtThisWay,
        whose: None,
        of: None,
        sharing: None,
    };
    let from = [Amount::LastEffectAmount, prevented, dealt];
    let from: Vec<_> = from.iter().map(value).collect::<Option<_>>()?;
    let mut all = serde_json::to_value(effect).ok()?;
    walk(&mut all, &from, &value(&Amount::EventAmount)?);
    serde_json::from_value(all).ok()
}

/// What follows what a static ability prevents.
pub(in crate::parser) fn for_static(
    later: Later<'_>,
    to: Option<&Affected>,
    ctx: &mut ParseCtx<'_>,
) -> Option<AfterPrevented> {
    let types = ctx.characteristics.types;
    let quoted = NoopQuotedAbilityCompiler;
    let mut state = ParserState::new(AbilityContext::Triggered, None, types, &quoted);
    let span = Span { start: 0, end: 0 };
    let then = then(later, hit(to), span, ctx, &mut state)?;
    state.targets.is_empty().then_some(then)
}
