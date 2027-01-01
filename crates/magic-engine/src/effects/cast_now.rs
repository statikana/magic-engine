//! "You may cast it without paying its mana cost": right then, while the effect resolves (CR 608.2g).
//!
//! The step asks which card and remembers it ([`CastNow`]). The effect waits while the player casts
//! it like any other spell, with modes, targets and prices, but at any time. Then the same step runs
//! again: it may offer another card, or it's done. Taking the cast back asks again.

use magic_ir::{CastFreeSpec, CompareOp, EffectStep, ManaCost, Zone};

use crate::ask::{self, About, Stop};
use crate::casting::begin_cast_spell;
use crate::effects::vm::{self, StepExecOutcome, with_vm_eval};
use crate::eval::{compare_u32, evaluate_amount};
use crate::events::{AtomicEventKind, emit_event};
use crate::filter::{find_objects, matches_object_filter};
use crate::id::{ObjectId, PlayerId};
use crate::state::{AltCastKind, CastHow, CastNow, CastOption, DirtyMask, EngineError, GameState};
use crate::zones::MoveRawOptions;

/// What this player may cast now because of the effect that's resolving, when it's this card.
pub(crate) fn allowed(state: &GameState, who: PlayerId, card: ObjectId) -> Option<&CastNow> {
    let now = state.resolution_vms().last()?.cast_now.as_deref()?;
    (now.who == who && now.card == card).then_some(now)
}

fn is_casting(state: &GameState) -> bool {
    let now = state.resolution_vms().last();
    let now = now.and_then(|vm| vm.cast_now.as_deref());
    now.is_some_and(|now| now.how == CastHow::Casting)
}

/// The spell is on the stack, or was taken back. Whether that was for an effect, which goes on then.
pub(crate) fn over(state: &mut GameState, spell: ObjectId, how: CastHow) -> bool {
    if !is_casting(state) {
        return false;
    }
    let Some(vm) = state.resolution_vms_mut().last_mut() else {
        return false;
    };
    let Some(now) = vm.cast_now.as_deref_mut() else {
        return false;
    };
    // It's the same card for the effect, wherever it is now.
    vm.became.push((now.card, spell));
    (now.how, now.card) = (how, spell);
    let exile = now.exile_afterwards;
    if how == CastHow::Done
        && let Some(at) = state.stack().iter().position(|id| *id == spell)
        && let Some(entry) = state.stack_entries_mut().get_mut(at)
    {
        entry.choices.exile_on_leave_stack |= exile;
    }
    true
}

/// The effect that waited for a cast goes on.
pub(crate) fn go_on(state: &mut GameState) -> Result<(), EngineError> {
    let now = state.resolution_vms().last();
    let waits = now.is_some_and(|vm| vm.cast_now.is_some());
    if !waits || is_casting(state) || state.casting().is_some() || state.asking().is_some() {
        return Ok(());
    }
    let outcome = super::run_vm_loop(state)?;
    crate::choices::after_resolution(state, outcome)
}

/// Before the step runs again: what was cast counts.
pub(crate) fn note(state: &mut GameState) {
    let Some(now) = state.resolution_vms_mut().last_mut() else {
        return;
    };
    let Some(now) = now.cast_now.take() else {
        return;
    };
    if now.how == CastHow::Done {
        let spell = state.evaluate_board().get(now.card);
        let mana_value = spell.map_or(0, |e| e.mana_value);
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.cast_so_far.push(mana_value);
        }
    }
}

/// Puts the chosen card on the stack. Whether that's all there was to do.
pub(crate) fn begin(state: &mut GameState) -> Result<bool, EngineError> {
    let now = state.resolution_vms().last();
    let now = now.and_then(|vm| vm.cast_now.as_deref()).cloned();
    let now = now.ok_or_else(|| EngineError::IllegalAction("nothing to cast".into()))?;
    let from = state.object(now.card).map(|o| o.zone);
    let from = from.ok_or_else(|| EngineError::IllegalAction("it's gone".into()))?;
    begin_cast_spell(state, now.who, now.card, now.option, from)?;
    Ok(!is_casting(state))
}

fn set(state: &mut GameState, now: Option<CastNow>) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.cast_now = now.map(Box::new);
    }
}

/// How this card can be cast now. "Without paying its mana cost" is an alternative cost, and there
/// can only be one of those (CR 118.9a).
fn ways(state: &mut GameState, now: &CastNow) -> Vec<CastOption> {
    set(state, Some(now.clone()));
    let all = crate::legality::enumerate_cast_options(state, now.who, now.card);
    let own_cost = |o: &CastOption| {
        use AltCastKind as K;
        let plain = [
            K::Normal,
            K::AdventureHalf,
            K::OmenHalf,
            K::SplitSecondHalf,
            K::ModalBackFace,
            K::Fuse,
            K::Spree,
        ];
        now.cost.is_none() || plain.contains(&o.alt_kind) || now.cast_for == Some(o.alt_kind)
    };
    let can = |o: CastOption| {
        crate::legality::can_cast_spell_option(state, now.who, now.card, o.option_id)
    };
    let ways = all.into_iter().filter(own_cost).filter_map(can).collect();
    set(state, None);
    ways
}

/// What's paid for on top, when that isn't a kicker.
fn paid_like_a_kicker(face: &magic_ir::FaceDef, way: &CastOption) -> Option<&'static str> {
    let tags = face.abilities.iter().flat_map(|a| match a {
        magic_ir::AbilityDef::Keyword(k) => &k.keyword.kicker_costs[..],
        _ => &[],
    });
    let mut tags = tags.filter(|_| way.is_kicked).flat_map(|k| &k.tags);
    tags.find_map(|tag| match &**tag {
        crate::state::BUYBACK => Some("with buyback"),
        crate::state::ENTWINE => Some("entwined"),
        "bargain" => Some("bargained"),
        _ => None,
    })
}

fn in_words(state: &GameState, card: ObjectId, way: &CastOption) -> String {
    let def = state.object(card).and_then(|o| state.db().get(o.card_def));
    let face = def.and_then(|d| d.faces.get(usize::from(way.face_idx)));
    let name = face.map_or("It", |f| f.name.as_str());
    match way.alt_kind {
        _ if way.is_kicked => {
            let paid = face.and_then(|f| paid_like_a_kicker(f, way));
            format!("{name}, {}", paid.unwrap_or("kicked"))
        }
        AltCastKind::Fuse => "Both halves".to_string(),
        AltCastKind::Normal
        | AltCastKind::AdventureHalf
        | AltCastKind::OmenHalf
        | AltCastKind::SplitSecondHalf
        | AltCastKind::ModalBackFace
        | AltCastKind::Spree => name.to_string(),
        other => format!("{name}, {other:?}").to_lowercase(),
    }
}

pub(crate) fn exec_cast_free(
    state: &mut GameState,
    step: &EffectStep,
    spec: Option<&CastFreeSpec>,
    any_number: bool,
) -> Result<StepExecOutcome, Stop> {
    let who = vm::resolve_step_actor(state, step);
    let none = CastFreeSpec::default();
    let spec = spec.unwrap_or(&none);
    let mut each = None;
    let mut cards = vm::resolve_selector_objects(state, &step.subject);
    if let Some(filter) = spec.filter.as_deref() {
        // "A spell with mana value 3 or less" can be the smaller half of a card.
        let mut filter = filter.clone();
        if let Some(limit) = filter.mana_value.take() {
            let n = with_vm_eval(state, |ctx, _| evaluate_amount(state, &limit.value, ctx));
            each = Some((limit.op, n));
        }
        if filter.zones.is_empty() {
            cards.retain(|id| {
                with_vm_eval(state, |ctx, _| {
                    matches_object_filter(state, *id, &filter, ctx)
                })
            });
        } else {
            cards = with_vm_eval(state, |ctx, _| find_objects(state, &filter, ctx));
        }
    }
    offer(state, who, &cards, spec, each, any_number)
}

/// Lets this player cast one of these cards, or several one after the other.
pub(crate) fn offer(
    state: &mut GameState,
    who: PlayerId,
    cards: &[ObjectId],
    spec: &CastFreeSpec,
    each: Option<(CompareOp, i32)>,
    any_number: bool,
) -> Result<StepExecOutcome, Stop> {
    let so_far = state
        .resolution_vms()
        .last()
        .map(|vm| vm.cast_so_far.clone());
    let so_far = so_far.unwrap_or_default();
    let most = match spec.up_to_count {
        _ if any_number => usize::MAX,
        Some(n) => usize::from(n),
        None => 1,
    };
    let left = spec.total_max_mv.as_deref().map(|total| {
        let total = with_vm_eval(state, |ctx, _| evaluate_amount(state, total, ctx));
        i64::from(total) - so_far.iter().map(|n| i64::from(*n)).sum::<i64>()
    });
    let now = |card: ObjectId| CastNow {
        who,
        card,
        cost: match &spec.alternative_mana_cost {
            None if spec.without_paying_mana_cost || spec.pay_life_equal_mana_value => {
                Some(ManaCost::default())
            }
            other => other.clone(),
        },
        plus: spec.plus.clone(),
        for_life: spec.pay_life_equal_mana_value,
        transformed: spec.transformed,
        cast_for: spec.cast_for.map(crate::prices::named),
        exile_afterwards: spec.exile_if_put_into_graveyard,
        any_mana: spec.spend_mana_as_any_color,
        option: 0,
        how: CastHow::Asking,
    };
    let mut all: Vec<(ObjectId, Vec<CastOption>)> = Vec::new();
    let there = |id: &&ObjectId| state.object(**id).is_some();
    let cards_left: Vec<ObjectId> = cards.iter().filter(there).copied().collect();
    for card in cards_left.into_iter().filter(|_| so_far.len() < most) {
        let mut ways = ways(state, &now(card));
        ways.retain(|way| {
            let value = value_of(state, card, way);
            let fits = |(op, n)| compare_u32(value, op, n);
            left.is_none_or(|left| i64::from(value) <= left) && each.is_none_or(fits)
        });
        if !ways.is_empty() || (spec.play && land_face(state, who, card).is_some()) {
            all.push((card, ways));
        }
    }
    let of = all.iter().map(|(card, _)| *card).collect();
    let picked = ask::which(state, who, About::CastNow, of, 0..=1)?;
    let picked = picked.first();
    let picked = picked.and_then(|id| all.iter().find(|(card, _)| card == id));
    let Some((card, ways)) = picked else {
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.cast_so_far.clear();
        }
        return Ok(if so_far.is_empty() {
            StepExecOutcome::Declined
        } else {
            StepExecOutcome::Done
        });
    };
    if ways.is_empty() {
        play_it(state, who, *card)?;
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.cast_so_far.push(0);
        }
        return offer(state, who, cards, spec, each, any_number);
    }
    let way = if ways.len() > 1 {
        let words = ways.iter().map(|w| in_words(state, *card, w)).collect();
        ask::word(state, who, About::CastHow, words)?
    } else {
        0
    };
    let now = CastNow {
        option: ways[way].option_id,
        how: CastHow::Casting,
        ..now(*card)
    };
    set(state, Some(now));
    Ok(StepExecOutcome::Casting)
}

/// As which land this player can play it now: only in their own turn, and not one too many (CR 305.2,
/// 305.3).
fn land_face(state: &GameState, who: PlayerId, card: ObjectId) -> Option<u8> {
    let player = state.player(who)?;
    let rules = state.evaluate_board().player(who);
    let more = rules.map_or(0, |e| e.extra_land_plays);
    let most = u16::from(player.max_lands_per_turn).saturating_add(more);
    if state.active_player() != who
        || rules.is_some_and(|e| e.cant_play_lands)
        || u16::from(player.lands_played_this_turn) >= most
    {
        return None;
    }
    let def = state.object(card)?.card_def;
    let faces = crate::faces::playable_land_faces(state.db(), def);
    faces.first().copied()
}

fn play_it(state: &mut GameState, who: PlayerId, card: ObjectId) -> Result<StepExecOutcome, Stop> {
    let (Some(face), Some(from_zone)) = (
        land_face(state, who, card),
        state.object(card).map(|o| o.zone),
    ) else {
        return Ok(StepExecOutcome::Declined);
    };
    if let Some(p) = state.player_mut(who) {
        p.lands_played_this_turn = p.lands_played_this_turn.saturating_add(1);
    }
    if let Some(o) = state.object_mut(card) {
        o.active_face_index = face;
    }
    state.mark_dirty(DirtyMask::PLAYER_STATE | DirtyMask::TOPOLOGY);
    let opts = MoveRawOptions {
        controller: Some(who),
        ..Default::default()
    };
    if let Some(raw) = super::library_hand::place(state, card, Zone::Battlefield, opts)? {
        let object = raw.new_id.unwrap_or(raw.old_id);
        if let Some(o) = state.object_mut(object) {
            o.active_face_index = face;
        }
        state.mark_dirty(DirtyMask::TOPOLOGY);
        let played = AtomicEventKind::LandPlayed {
            player: who,
            object,
            from_zone,
        };
        emit_event(state, played);
    }
    Ok(StepExecOutcome::Done)
}

/// The mana value of the spell it would be, which can be one half of the card.
fn value_of(state: &GameState, card: ObjectId, way: &CastOption) -> u32 {
    let def = state.object(card).and_then(|o| state.db().get(o.card_def));
    let faces = def.map_or(&[][..], |d| d.faces.as_slice());
    let of = |i: usize| {
        faces
            .get(i)
            .map_or(0, |f| f.characteristics.mana_cost.mana_value())
    };
    match way.alt_kind {
        AltCastKind::Fuse => of(0) + of(1),
        _ => of(usize::from(way.face_idx)),
    }
}
