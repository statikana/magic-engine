use magic_ir::{
    Amount, CardTypeMask, ColorMask, CompareOp, Condition, DelayedTriggerPayload, DigKeepTo,
    DigPartition, DigRestOrder, DigRestTo, DigSpec, EffectStep, ExileUntilHitAction,
    ExileUntilRest, ManaProduction, ManaRestrictionTag, ManaSpendingRestriction, ObjectFilter,
    PileSide, PileSplitSpec, PlayFromExileDuration, RuleMod, SearchDestination, SearchSpec,
    SelectionMod, SubtypeId, TokenSpec, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::ask::{self, About, Stop};
use crate::did::{self, What};
use crate::eval::{BoardView, EvalContext, evaluate_amount, object_mana_value, resolve_player_ref};
use crate::events::{AtomicEventKind, emit_event};
use crate::filter::matches_object_filter;
use crate::id::{ObjectId, PlayerId};
use crate::instead;
use crate::mana;
use crate::replace::{self, ReplacementOutcome};
use crate::state::ReplaceableEventKind;
use crate::state::{
    DirtyMask, DugUp, FaceDownKind, FaceDownSpec, GameState, PlayableFromExileState,
};
use crate::triggers::apnap_player_order;
use crate::zones::{
    self, CreateTokenOptions, MoveObjectOutcome, MoveRawOptions, MoveRawOutcome, ZonePosition,
};

use super::counters_mods::add_counters;
use super::vm::{
    StepExecOutcome, append_step_binding, choose, note_moved, note_revealed, record_step_bindings,
    resolve_selector_objects, resolve_selector_targets, resolve_step_actor, resolve_step_amount,
    resolve_target_players, vm_controller, vm_source, with_vm_eval,
};
use super::zones_tokens::{create_tokens, discard, sacrifice_these};

pub(crate) fn exec_add_mana(
    state: &mut GameState,
    step: &EffectStep,
    production: &ManaProduction,
    restriction: Option<ManaRestrictionTag>,
    restriction_spec: Option<&ManaSpendingRestriction>,
    retain_until_eot: bool,
    delayed_rider: Option<&DelayedTriggerPayload>,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let src = vm_source(state);
    let mult = if mana::add_mana_ignores_step_amount(production) {
        1
    } else if step.amount.is_some() {
        resolve_step_amount(state, step, 1).max(0) as u32
    } else {
        1
    };
    // "In any combination": each of them is said by itself.
    let mixed = matches!(production, ManaProduction::Combination { .. });
    let colors = mana::colors_to_say(state, actor, src, production);
    let (times, each) = if mixed { (mult, 1) } else { (1, mult) };
    let mut said = Vec::new();
    for _ in 0..if mult == 0 { 0 } else { times } {
        said.push(match colors.is_empty() {
            true => None,
            false => {
                let names = colors.iter().map(|c| color_name(*c).to_string()).collect();
                Some(colors[ask::word(state, actor, About::Color, names)?])
            }
        });
    }
    for color in said {
        mana::add_mana_from_production(
            state,
            actor,
            src,
            production,
            restriction,
            restriction_spec,
            retain_until_eot,
            delayed_rider,
            color,
            each,
        )?;
    }
    Ok(StepExecOutcome::Done)
}

fn color_name(c: magic_ir::ManaColor) -> &'static str {
    use magic_ir::ManaColor;
    match c {
        ManaColor::W => "white",
        ManaColor::U => "blue",
        ManaColor::B => "black",
        ManaColor::R => "red",
        ManaColor::G => "green",
        ManaColor::C => "colorless",
    }
}

pub(crate) fn exec_retain_mana(
    state: &mut GameState,
    step: &EffectStep,
    colors: ColorMask,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    if let Some(p) = state.player_mut(actor) {
        let masks = [
            (0usize, ColorMask::W),
            (1, ColorMask::U),
            (2, ColorMask::B),
            (3, ColorMask::R),
            (4, ColorMask::G),
            (5, ColorMask::C),
        ];
        let pool = p.mana_pool;
        let ext = p.mana_ext_mut();
        ext.unemptied_mana_colors_this_turn |= colors;
        for (i, m) in masks {
            if colors.contains(m) {
                ext.retained_mana_counts[i] = ext.retained_mana_counts[i].max(pool[i]);
            }
        }
    }
    state.mark_dirty(DirtyMask::PLAYER_STATE);
    Ok(StepExecOutcome::Done)
}

fn apply_resolved_draw(
    state: &mut GameState,
    outcome: &ReplacementOutcome,
    reveal_drawn: bool,
    bind_as: Option<&str>,
) -> Result<(), Stop> {
    if outcome.mods.skipped && outcome.mods.draw_stealer.is_none() {
        did::note_number(state, What::Drew, None, 0);
        return Ok(());
    }
    let crate::state::ReplaceableEventKind::Draw {
        player,
        count,
        source,
        ..
    } = outcome.event
    else {
        return Ok(());
    };
    let effective_player = outcome.mods.draw_stealer.unwrap_or(player);
    let (cant_draw, cant_draw_extra) = {
        let cache = state.evaluate_board();
        cache.player(effective_player).map_or((false, false), |ep| {
            (ep.cant_draw_cards, ep.cant_draw_extra_cards)
        })
    };
    let cards_drawn_so_far = state
        .player(effective_player)
        .map_or(0, |p| p.cards_drawn_this_turn);
    let max_allowed = if cant_draw {
        0
    } else if cant_draw_extra {
        count.min(1u32.saturating_sub(cards_drawn_so_far))
    } else {
        count
    };

    let mut drawn = 0u32;
    let _ = source;

    // Handle Abundance replacement (land vs nonland)
    if let Some(want_land) = outcome.mods.abundance_land {
        for _ in 0..max_allowed {
            let found_idx = {
                let cache = state.evaluate_board();
                let lib = state
                    .player(effective_player)
                    .map(|p| p.library.clone())
                    .unwrap_or_default();
                lib.iter().rposition(|&id| {
                    state.object(id).is_some_and(|o| {
                        let ctx =
                            EvalContext::new(o.controller).with_board(BoardView::Cached(cache));
                        let off = crate::eval::off_battlefield_characteristics(
                            state,
                            id,
                            o,
                            Zone::Library,
                            &ctx,
                        );
                        off.types.contains(CardTypeMask::LAND) == want_land
                    })
                })
            };
            if let Some(idx) = found_idx
                && let Some(cid) = state
                    .player(effective_player)
                    .and_then(|p| p.library.get(idx).copied())
            {
                let mv = zones::move_object(state, cid, Zone::Hand, Default::default(), None)?;
                if let MoveObjectOutcome::Moved(raw) = ask::settled(state, mv)? {
                    let final_id = raw.new_id.unwrap_or(raw.old_id);
                    if reveal_drawn {
                        zones::reveal_to_all(state, final_id);
                    }
                    append_step_binding(state, bind_as, final_id, raw.lki);
                    drawn += 1;
                }
            }
        }
    } else {
        for _ in 0..max_allowed {
            match zones::draw_one_raw(state, effective_player)? {
                Some(new_id) => {
                    if reveal_drawn {
                        zones::reveal_to_all(state, new_id);
                    }
                    let in_own = crate::turn::own_draw_step(state, effective_player);
                    emit_event(
                        state,
                        AtomicEventKind::DrawCard {
                            player: effective_player,
                            object: new_id,
                            in_own_draw_step_ordinal: in_own,
                        },
                    );
                    append_step_binding(state, bind_as, new_id, None);
                    drawn += 1;
                }
                None => break,
            }
        }
    }

    did::note_number(state, What::Drew, effective_player, drawn as i32);
    Ok(())
}

/// This many cards each. Somebody else may get them, or something else happens instead.
pub(crate) fn draw(
    state: &mut GameState,
    player: PlayerId,
    count: u32,
    reveal_drawn: bool,
    bind_as: Option<&str>,
) -> Result<(), Stop> {
    if count == 0 {
        did::note_number(state, What::Drew, None, 0);
        return Ok(());
    }
    let source = vm_source(state);
    let (whole, each) = replace::how_draws_go(state);
    let mut left = count;
    if whole {
        let out = replace::resolve_draws(state, player, count, source, true)?;
        let out = ask::decided(state, out)?;
        left = match out.event {
            ReplaceableEventKind::Draw { count, .. } if !out.mods.skipped => count,
            _ => 0,
        };
    }
    // Several cards are drawn one after another (CR 121.2), and each draw can be something else.
    while left > 0 {
        let one = each || !replace::can_dredge(state, player).is_empty();
        let n = if one { 1 } else { left };
        let out = replace::resolve_draw(state, player, n, source)?;
        let out = ask::decided(state, out)?;
        apply_resolved_draw(state, &out, reveal_drawn, bind_as)?;
        left -= n;
        if left > 0 && instead::waits(state) {
            instead::draw_the_rest(state, player, left);
            break;
        }
    }
    Ok(())
}

pub(crate) fn exec_draw(
    state: &mut GameState,
    step: &EffectStep,
    up_to: bool,
    reveal_drawn: bool,
) -> Result<StepExecOutcome, Stop> {
    let count = resolve_step_amount(state, step, 1).max(0);
    if count == 0 {
        did::note_number(state, What::Drew, None, 0);
    }
    for player in resolve_target_players(state, step) {
        let count = if up_to {
            ask::number(state, player, About::Draw, 0..=count)?
        } else {
            count
        };
        draw(
            state,
            player,
            count as u32,
            reveal_drawn,
            step.bind_as.as_deref(),
        )?;
    }
    Ok(StepExecOutcome::Done)
}

/// The top `n` cards of a library, the top one first.
pub(crate) fn top_cards(state: &GameState, player: PlayerId, n: usize) -> Vec<ObjectId> {
    let library = state.player(player).map_or(&[][..], |p| &p.library);
    library.iter().rev().take(n).copied().collect()
}

fn not_in(cards: &[ObjectId], gone: &[ObjectId]) -> Vec<ObjectId> {
    let rest = cards.iter().filter(|id| !gone.contains(id));
    rest.copied().collect()
}

/// CR 701.22a
pub(crate) fn scry(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let n = instead::how_many(state, magic_ir::EventKind::Scry, player, n)? as usize;
    // CR 701.22b: nothing happens, and nobody has scried.
    if n == 0 {
        return Ok(StepExecOutcome::Done);
    }
    let cards = top_cards(state, player, n);
    let below = ask::which(state, player, About::Scry, cards.clone(), 0..=n)?;
    let top = ask::order(state, player, About::OnTop, not_in(&cards, &below))?;
    zones::rearrange_library(state, player, &cards, &top, &below)?;
    let amount = cards.len() as u16;
    emit_event(state, AtomicEventKind::Scry { player, amount });
    Ok(StepExecOutcome::Done)
}

/// CR 701.25a
pub(crate) fn surveil(state: &mut GameState, step: &EffectStep) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let n = instead::how_many(state, magic_ir::EventKind::Surveil, player, n)? as usize;
    // CR 701.25c
    if n == 0 {
        return Ok(StepExecOutcome::Done);
    }
    let cards = top_cards(state, player, n);
    let gone = ask::which(state, player, About::Surveil, cards.clone(), 0..=n)?;
    let top = ask::order(state, player, About::OnTop, not_in(&cards, &gone))?;
    at_once(state, |state| {
        for &id in &gone {
            let moved = zones::move_object(state, id, Zone::Graveyard, Default::default(), None)?;
            ask::settled(state, moved)?;
        }
        Ok(())
    })?;
    zones::rearrange_library(state, player, &top, &top, &[])?;
    emit_event(
        state,
        AtomicEventKind::Surveil {
            player,
            count: cards.len() as u16,
            graveyard_count: gone.len() as u16,
        },
    );
    Ok(StepExecOutcome::Done)
}

/// "Look at the top three cards of target player's library, then put them back in any order."
pub(crate) fn look_and_reorder(
    state: &mut GameState,
    step: &EffectStep,
    may_shuffle: bool,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as usize;
    for whose in resolve_target_players(state, step) {
        let cards = top_cards(state, whose, n);
        for &id in &cards {
            zones::reveal_to_player(state, id, player);
        }
        let top = ask::order(state, player, About::OnTop, cards.clone())?;
        zones::rearrange_library(state, whose, &cards, &top, &[])?;
        if may_shuffle && ask::yes(state, player, About::Shuffle)? {
            shuffle(state, whose)?;
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_search(
    state: &mut GameState,
    step: &EffectStep,
    spec: &SearchSpec,
    tapped: bool,
) -> Result<StepExecOutcome, Stop> {
    let chooser = resolve_step_actor(state, step);
    let searched_player = match spec.searched_player.as_ref() {
        Some(pr) => with_vm_eval(state, |ctx, _| {
            resolve_player_ref(state, pr, ctx).unwrap_or(chooser)
        }),
        None => chooser,
    };

    // Check RuleMod::CantSearchLibraries
    let (cant_search, top_n_limit) = {
        let cache = state.evaluate_board();
        let mut blocked = false;
        let mut top_n: Option<u16> = None;
        if let Some(ep) = cache.player(chooser) {
            for rm in &ep.active_rule_mods {
                if let RuleMod::CantSearchLibraries { top_n: cap } = rm.rule {
                    if let Some(n) = cap {
                        top_n = Some(top_n.map_or(n, |cur| cur.min(n)));
                    } else {
                        blocked = true;
                    }
                }
            }
        }
        (blocked, top_n)
    };
    if cant_search {
        return Ok(StepExecOutcome::Done);
    }

    let zones_mask = if spec.zones.is_empty() {
        ZoneMask::LIBRARY
    } else {
        spec.zones
    };
    let stay_there = spec.destinations.is_empty();
    let shuffle_library =
        !stay_there && (!spec.shuffle_only_if_library || zones_mask.contains(ZoneMask::LIBRARY));

    let found = |state: &GameState, kind: &magic_ir::ObjectFilter| -> Vec<ObjectId> {
        let Some(p) = state.player(searched_player) else {
            return Vec::new();
        };
        let seen = top_n_limit.map_or(usize::MAX, usize::from);
        let mut all: Vec<ObjectId> = Vec::new();
        for (zone, cards) in [
            (ZoneMask::LIBRARY, &p.library),
            (ZoneMask::HAND, &p.hand),
            (ZoneMask::GRAVEYARD, &p.graveyard),
            (ZoneMask::EXILE, &p.exile),
        ] {
            if zones_mask.contains(zone) && zone == ZoneMask::LIBRARY {
                all.extend(cards.iter().rev().take(seen));
            } else if zones_mask.contains(zone) {
                all.extend(cards);
            }
        }
        with_vm_eval(state, |ctx, _| {
            all.retain(|&id| matches_object_filter(state, id, kind, ctx));
        });
        if spec.different_names {
            let mut names = Vec::new();
            all.retain(|&id| {
                let name = printed_name(state, id);
                let new = !names.contains(&name);
                names.push(name);
                new
            });
        }
        all
    };
    let all = found(state, &spec.filter);
    // "For each creature exiled this way, search for a card": as many as that is.
    let wanted = match step.amount.as_deref() {
        None | Some(magic_ir::Amount::Const { .. }) => i32::from(spec.count),
        Some(_) => resolve_step_amount(state, step, 1).max(0),
    } as usize;
    // CR 701.23b: whoever looks for a certain kind of card may find none.
    let may_fail = spec.up_to || spec.stated_quality;
    let mut found_for: Vec<(&SearchDestination, Vec<ObjectId>)> = Vec::new();
    let places = &spec.destinations;
    if places.windows(2).any(|two| two[0] != two[1]) {
        // One goes here and one goes there.
        let mut left = all;
        for to in places {
            let least = usize::from(!may_fail);
            let one = ask::which(state, chooser, About::Search, left.clone(), least..=1)?;
            let Some(&id) = one.first() else {
                break;
            };
            let name = printed_name(state, id);
            left.retain(|&o| o != id && !(spec.different_names && printed_name(state, o) == name));
            found_for.push((to, one));
        }
    } else if let Some(to) = places.first().filter(|_| !spec.and_one.is_empty()) {
        let mut picked = Vec::new();
        for kind in std::iter::once(&*spec.filter).chain(&spec.and_one) {
            let left = not_in(&found(state, kind), &picked);
            picked.extend(ask::which(state, chooser, About::Search, left, 0..=1)?);
        }
        found_for.push((to, picked));
    } else if let Some(to) = places.first().filter(|_| spec.share_land_type) {
        let mut left = all;
        let mut picked = Vec::new();
        while picked.len() < wanted {
            let one = ask::which(state, chooser, About::Search, left.clone(), 0..=1)?;
            let Some(&id) = one.first() else {
                break;
            };
            left.retain(|&o| o != id && share_a_subtype(state, o, id));
            picked.push(id);
        }
        found_for.push((to, picked));
    } else if let Some(to) = places.first() {
        let least = if may_fail { 0 } else { wanted };
        let picked = ask::which(state, chooser, About::Search, all, least..=wanted)?;
        found_for.push((to, picked));
    } else {
        let least = if may_fail { 0 } else { wanted };
        let picked = ask::which(state, chooser, About::Search, all, least..=wanted)?;
        for &id in picked.iter().filter(|_| spec.reveal) {
            zones::reveal_to_all(state, id);
        }
        let picked: Vec<_> = picked.into_iter().map(|id| (id, None)).collect();
        record_step_bindings(state, step.bind_as.as_deref(), &picked);
        let player = searched_player;
        emit_event(state, AtomicEventKind::LibrarySearched { player });
        return Ok(StepExecOutcome::Done);
    }
    // "Then shuffle and put that card on top": what stays in the library waits for that.
    let (stays, goes): (Vec<_>, Vec<_>) = found_for
        .into_iter()
        .partition(|(to, _)| to.zone == Zone::Library);
    let mut moved = at_once(state, |state| {
        let mut moved = Vec::new();
        for (to, ids) in goes {
            moved.extend(put_found(state, step, chooser, &ids, to, spec, tapped)?);
        }
        Ok(moved)
    })?;
    if shuffle_library {
        shuffle(state, searched_player)?;
    }
    for (to, ids) in stays.into_iter().filter(|(to, _)| to.on_top) {
        let mut ids = ask::order(state, chooser, About::OnTop, ids)?;
        ids.reverse();
        moved.extend(put_found(state, step, chooser, &ids, to, spec, false)?);
    }
    let player = searched_player;
    emit_event(state, AtomicEventKind::LibrarySearched { player });
    if moved.is_empty() {
        record_step_bindings(state, step.bind_as.as_deref(), &[]);
    }
    Ok(StepExecOutcome::Done)
}

fn share_a_subtype(state: &GameState, a: ObjectId, b: ObjectId) -> bool {
    let printed = |id| {
        let card = state.db().get(state.object(id)?.card_def)?;
        Some(&card.faces.first()?.characteristics.subtypes)
    };
    let both = printed(a).zip(printed(b));
    both.is_some_and(|(a, b)| a.iter().any(|s| b.contains(s)))
}

fn printed_name(state: &GameState, id: ObjectId) -> Option<String> {
    let card = state.db().get(state.object(id)?.card_def)?;
    Some(card.name.clone())
}

pub(crate) fn shuffle(state: &mut GameState, player: PlayerId) -> Result<(), Stop> {
    zones::shuffle_library(state, player, 0)?;
    did::note_number(state, What::Shuffled, player, 0);
    emit_event(state, AtomicEventKind::LibraryShuffled { player });
    Ok(())
}

/// Puts what was found where it goes, all at once.
fn put_found(
    state: &mut GameState,
    step: &EffectStep,
    chooser: PlayerId,
    found: &[ObjectId],
    to: &SearchDestination,
    spec: &SearchSpec,
    tapped: bool,
) -> Result<Vec<ObjectId>, Stop> {
    let onto = to.attached_to.as_deref();
    let opts = MoveRawOptions {
        controller: Some(chooser),
        to_player: Some(chooser),
        enter_tapped: tapped || to.tapped,
        position: if to.on_top {
            ZonePosition::Top
        } else {
            ZonePosition::Default
        },
        onto: onto.map(|sel| resolve_selector_targets(state, sel)),
        together: found.to_vec(),
        ..Default::default()
    };
    let mut moved = Vec::new();
    for &id in found {
        if spec.reveal {
            zones::reveal_to_all(state, id);
        }
        // From the library to its top: it stays the same card, and whoever put it there knows it.
        let there = state.object(id).map(|o| (o.zone, o.owner));
        if let (Zone::Library, Some((Zone::Library, owner))) = (to.zone, there) {
            zones::rearrange_library(state, owner, &[id], &[id], &[])?;
            zones::reveal_to_player(state, id, chooser);
            append_step_binding(state, step.bind_as.as_deref(), id, None);
            moved.push(id);
            continue;
        }
        if let Some(raw) = place(state, id, to.zone, opts.clone())? {
            let now = raw.new_id.unwrap_or(raw.old_id);
            note_moved(state, What::Moved, &raw);
            exiled_by_this(state, now);
            append_step_binding(state, step.bind_as.as_deref(), now, raw.lki);
            moved.push(now);
        }
    }
    Ok(moved)
}

/// These cards move at the same time (CR 603.2c, 603.6a).
fn at_once<R>(
    state: &mut GameState,
    moves: impl FnOnce(&mut GameState) -> Result<R, Stop>,
) -> Result<R, Stop> {
    crate::events::begin_simultaneous_batch(state, &[]);
    let done = moves(state)?;
    crate::events::end_batch_of_a_step(state);
    Ok(done)
}

/// Puts one card somewhere, and "it" is that card from now on.
fn put(
    state: &mut GameState,
    step: &EffectStep,
    id: ObjectId,
    to: Zone,
    opts: MoveRawOptions,
) -> Result<Option<ObjectId>, Stop> {
    let Some(raw) = place(state, id, to, opts)? else {
        return Ok(None);
    };
    note_moved(state, What::Moved, &raw);
    let now = raw.new_id.unwrap_or(raw.old_id);
    exiled_by_this(state, now);
    append_step_binding(state, step.bind_as.as_deref(), now, raw.lki);
    Ok(Some(now))
}

/// Another ability of its source may ask for it, if it's in exile now (CR 607.2a).
fn exiled_by_this(state: &mut GameState, card: ObjectId) {
    let source = vm_source(state);
    let there = state.object(card).is_some_and(|o| o.zone == Zone::Exile);
    if there && let Some(rare) = state.rare_or_default(card) {
        rare.exiled_by = source;
        state.mark_dirty(DirtyMask::EXILE);
    }
}

/// The same for a card the text doesn't speak of any more.
pub(crate) fn place(
    state: &mut GameState,
    id: ObjectId,
    to: Zone,
    opts: MoveRawOptions,
) -> Result<Option<MoveRawOutcome>, Stop> {
    let moved = zones::move_object(state, id, to, opts, None)?;
    match ask::settled(state, moved)? {
        MoveObjectOutcome::Moved(raw) => Ok(Some(raw)),
        _ => Ok(None),
    }
}

fn for_player(player: PlayerId) -> MoveRawOptions {
    MoveRawOptions {
        controller: Some(player),
        to_player: Some(player),
        ..Default::default()
    }
}

/// CR 400.3: it goes to its owner, except onto the battlefield.
fn wherever(state: &GameState, id: ObjectId, to: Zone, player: PlayerId) -> MoveRawOptions {
    match state.object(id) {
        Some(o) if to != Zone::Battlefield => for_player(o.owner),
        _ => for_player(player),
    }
}

/// The cards from the top until `n` of them are like this, and those (CR 701.20b): the whole library if
/// there are fewer.
fn top_until(
    state: &GameState,
    player: PlayerId,
    like: &magic_ir::ObjectFilter,
    n: usize,
    found: &mut Vec<ObjectId>,
) -> Vec<ObjectId> {
    let all = top_cards(state, player, usize::MAX);
    let mut left = n;
    let mut seen = Vec::new();
    with_vm_eval(state, |ctx, _| {
        for id in all {
            if left == 0 {
                break;
            }
            seen.push(id);
            if matches_object_filter(state, id, like, ctx) {
                found.push(id);
                left -= 1;
            }
        }
    });
    seen
}

/// What all of the cards are called that were turned over for this one.
fn all_of(name: &str) -> String {
    format!("{name}{}", magic_ir::ALL_TURNED)
}

/// "Reveal cards from the top of your library until you reveal a land card."
pub(crate) fn exec_turn_over(
    state: &mut GameState,
    step: &EffectStep,
    until: &ObjectFilter,
    exile: bool,
    together: bool,
) -> Result<StepExecOutcome, Stop> {
    let n = resolve_step_amount(state, step, 1).max(0) as usize;
    let whose = resolve_target_players(state, step).first().copied();
    let whose = whose.filter(|_| n > 0);
    let (mut all, mut found) = (Vec::new(), Vec::new());
    if exile {
        while let Some(player) = whose.filter(|_| found.len() < n)
            && let Some(&top) = top_cards(state, player, 1).first()
        {
            let Some(raw) = place(state, top, Zone::Exile, Default::default())? else {
                break;
            };
            let id = raw.new_id.unwrap_or(raw.old_id);
            let source = vm_source(state);
            if let Some(r) = state.rare_or_default(id) {
                r.exiled_by = source;
            }
            state.mark_dirty(DirtyMask::EXILE);
            all.push(id);
            let fits = with_vm_eval(state, |ctx, _| matches_object_filter(state, id, until, ctx));
            found.extend(fits.then_some(id));
        }
    } else if let Some(player) = whose {
        all = top_until(state, player, until, n, &mut found);
        for &id in &all {
            zones::reveal_to_all(state, id);
        }
        super::vm::note_revealed(state, &all);
    }
    let done = if all.is_empty() {
        StepExecOutcome::Declined
    } else {
        StepExecOutcome::Done
    };
    let named = |all: Vec<ObjectId>| all.into_iter().map(|id| (id, None)).collect::<Vec<_>>();
    if let Some(name) = &step.bind_as {
        if together {
            for (cards, name) in [(all, &all_of(name)), (found, name)] {
                for id in cards {
                    append_step_binding(state, Some(name), id, None);
                }
            }
            return Ok(done);
        }
        record_step_bindings(state, Some(&all_of(name)), &named(all));
    }
    record_step_bindings(state, step.bind_as.as_deref(), &named(found));
    Ok(done)
}

/// "Put the rest on the bottom of your library in a random order."
pub(crate) fn exec_put_left(
    state: &mut GameState,
    step: &EffectStep,
    to: magic_ir::LeftTo,
) -> Result<StepExecOutcome, Stop> {
    use magic_ir::LeftTo;
    let magic_ir::Selector::Binding { name } = &step.subject else {
        return Ok(StepExecOutcome::Done);
    };
    let frame = state.resolution_frames().last();
    let all = frame.and_then(|f| f.bindings.iter().find(|b| b.name == *name));
    let mut left = all.map(|b| b.objects.clone()).unwrap_or_default();
    // What went somewhere else is another object by now (CR 400.7).
    left.retain(|&id| {
        let zone = state.object(id).map(|o| o.zone);
        // "You may cast that card this turn. Put the rest ...": that one stays where it is.
        let kept = state.rare(id).is_some_and(|r| !r.playable.is_empty());
        matches!(zone, Some(Zone::Library | Zone::Exile)) && !kept
    });
    let whose = left.first().and_then(|&id| state.object(id));
    let whose = whose.map_or(vm_controller(state), |o| o.owner);
    if let LeftTo::LibraryBottom { random: true } = to {
        state.rng_mut().shuffle(&mut left);
    }
    let (there, elsewhere): (Vec<_>, Vec<_>) = left
        .into_iter()
        .partition(|&id| state.object(id).is_some_and(|o| o.zone == Zone::Library));
    let (zone, moved) = match to {
        LeftTo::LibraryBottom { .. } => {
            zones::rearrange_library(state, whose, &there, &[], &there)?;
            (Zone::Library, elsewhere)
        }
        LeftTo::Shuffled => (Zone::Library, elsewhere),
        LeftTo::Graveyard => (Zone::Graveyard, [there, elsewhere].concat()),
        LeftTo::Hand => (Zone::Hand, [there, elsewhere].concat()),
        LeftTo::Exile => (Zone::Exile, there),
    };
    at_once(state, |state| {
        for id in moved {
            let opts = MoveRawOptions {
                position: match zone {
                    Zone::Library => ZonePosition::Bottom,
                    _ => ZonePosition::Default,
                },
                ..Default::default()
            };
            place(state, id, zone, opts)?;
        }
        Ok(())
    })?;
    if to == LeftTo::Shuffled {
        shuffle(state, whose)?;
    }
    Ok(StepExecOutcome::Done)
}

/// `player` may play it from exile for this long.
fn may_play(
    state: &mut GameState,
    id: ObjectId,
    player: PlayerId,
    how_long: PlayFromExileDuration,
    cost: Option<magic_ir::ManaCost>,
    any_mana: bool,
) {
    if state.object(id).is_none_or(|o| o.zone != Zone::Exile) {
        return;
    }
    let (expires_turn, until) = crate::state::PlayableUntil::of(how_long, state.turn_number());
    let turn_now = state.turn_number();
    if let Some(r) = state.rare_or_default(id) {
        r.let_play(
            PlayableFromExileState {
                player,
                expires_turn,
                until,
                one_of: None,
                cast_with_mana_cost: cost,
                spells_only: false,
                for_life: false,
                costs_more: 0,
                after_turn: None,
                any_mana,
                exile_after: false,
            },
            turn_now,
        );
    }
    state.mark_dirty(DirtyMask::EXILE | DirtyMask::PLAYER_STATE);
}

/// "Look at the top five cards of your library. Put one into your hand and the rest on the bottom."
pub(crate) fn exec_dig(
    state: &mut GameState,
    step: &EffectStep,
    spec: &DigSpec,
    look_only: bool,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as usize;
    let whose = resolve_target_players(state, step).into_iter();
    let mut found = Vec::new();
    let cards: Vec<ObjectId> = match spec.until_filter.as_deref() {
        // "Until you reveal a land card": the compiler has no number for that, and says 999.
        Some(f) => {
            let n = if n == 999 { 1 } else { n };
            whose
                .flat_map(|p| top_until(state, p, f, n, &mut found))
                .collect()
        }
        None => whose.flat_map(|p| top_cards(state, p, n)).collect(),
    };
    if cards.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    for &id in &cards {
        if spec.reveal_all {
            zones::reveal_to_all(state, id);
        } else {
            zones::reveal_to_player(state, id, player);
        }
    }
    if look_only {
        // "Until you reveal a Shrine card. You may put that card ...": that one, not all of them.
        let about = if spec.until_filter.is_some() {
            found
        } else {
            cards
        };
        let seen: Vec<_> = about.into_iter().map(|id| (id, None)).collect();
        record_step_bindings(state, step.bind_as.as_deref(), &seen);
        return Ok(StepExecOutcome::Done);
    }
    record_step_bindings(state, step.bind_as.as_deref(), &[]);
    if !spec.partitions.is_empty() {
        deal_out(state, step, player, spec, cards)?;
        return Ok(StepExecOutcome::Done);
    }
    let whose = state.object(cards[0]).map_or(player, |o| o.owner);
    let mut fit = if spec.until_filter.is_some() {
        found
    } else {
        cards.clone()
    };
    if let Some(f) = spec.keep_filter.as_deref() {
        with_vm_eval(state, |ctx, _| {
            fit.retain(|&id| matches_object_filter(state, id, f, ctx));
        });
    }
    let to = match spec.keep_to {
        DigKeepTo::LibraryTop => Zone::Library,
        DigKeepTo::Hand => Zone::Hand,
        DigKeepTo::Battlefield => Zone::Battlefield,
        DigKeepTo::Graveyard => Zone::Graveyard,
        DigKeepTo::Exile | DigKeepTo::CastFree => Zone::Exile,
    };
    let kept = if !spec.one_of_each.is_empty() {
        let mut kept = Vec::new();
        for kind in &spec.one_of_each {
            let mut fit = not_in(&cards, &kept);
            with_vm_eval(state, |ctx, _| {
                fit.retain(|&id| matches_object_filter(state, id, kind, ctx));
            });
            kept.extend(ask::which(state, player, About::Take(to), fit, 0..=1)?);
        }
        kept
    } else if spec.keep_all_matching {
        fit
    } else {
        let most = usize::from(spec.keep);
        let least = if spec.up_to { 0 } else { most };
        ask::which(state, player, About::Take(to), fit, least..=most)?
    };
    let rest = not_in(&cards, &kept);
    if spec.reveal_kept {
        for &id in &kept {
            zones::reveal_to_all(state, id);
        }
    }
    if to == Zone::Library {
        let top = ask::order(state, player, About::OnTop, kept)?;
        zones::rearrange_library(state, whose, &top, &top, &[])?;
        for id in top {
            append_step_binding(state, step.bind_as.as_deref(), id, None);
        }
    } else if spec.keep_face_down && to == Zone::Exile {
        let source = vm_source(state);
        for id in kept {
            let raw = zones::exile_face_down(state, id, Default::default(), source)?;
            super::vm::note_moved(state, crate::did::What::Exiled, &raw);
            let now = raw.new_id.unwrap_or(raw.old_id);
            zones::reveal_to_player(state, now, player);
            append_step_binding(state, step.bind_as.as_deref(), now, raw.lki);
        }
    } else {
        let mut attack = Vec::new();
        at_once(state, |state| {
            for id in kept {
                let opts = MoveRawOptions {
                    enter_tapped: spec.keep_tapped,
                    ..wherever(state, id, to, player)
                };
                let now = put(state, step, id, to, opts)?;
                if let (Some(now), Some((counter, n))) = (now, spec.keep_with_counters) {
                    crate::events::put_counters(state, now, counter, u32::from(n), Some(player));
                }
                attack.extend(now.filter(|_| spec.keep_attacking));
                if let (Some(now), Some(play)) = (now, &spec.play_from_exile) {
                    let cost = play.alternative_mana_cost.clone();
                    may_play(
                        state,
                        now,
                        player,
                        play.duration,
                        cost,
                        play.spend_mana_as_any_color,
                    );
                }
            }
            Ok(())
        })?;
        super::zones_tokens::attack_too(state, player, &attack)?;
    }
    let random = spec.rest_random || spec.rest_order == Some(DigRestOrder::Random);
    if spec.rest_to_hand {
        at_once(state, |state| {
            for id in rest {
                place(state, id, Zone::Hand, for_player(whose))?;
            }
            Ok(())
        })?;
    } else {
        put_rest(state, player, whose, spec.rest, rest, random)?;
    }
    if spec.shuffle_rest {
        shuffle(state, whose)?;
    }
    Ok(StepExecOutcome::Done)
}

/// What's left of the cards looked at. On the bottom they lie as they came, unless it says at random.
fn put_rest(
    state: &mut GameState,
    player: PlayerId,
    whose: PlayerId,
    to: DigRestTo,
    mut rest: Vec<ObjectId>,
    random: bool,
) -> Result<(), Stop> {
    if random {
        state.rng_mut().shuffle(&mut rest);
    }
    let to = match to {
        DigRestTo::LibraryBottom => {
            zones::rearrange_library(state, whose, &rest, &[], &rest)?;
            return Ok(());
        }
        DigRestTo::LibraryTop => {
            let top = if random {
                rest
            } else {
                ask::order(state, player, About::OnTop, rest)?
            };
            zones::rearrange_library(state, whose, &top, &top, &[])?;
            return Ok(());
        }
        DigRestTo::Graveyard => Zone::Graveyard,
        DigRestTo::Exile => Zone::Exile,
    };
    at_once(state, |state| {
        for id in rest {
            if let Some(raw) = place(state, id, to, for_player(whose))? {
                note_moved(state, What::Moved, &raw);
            }
        }
        Ok(())
    })
}

/// "Put one of them into your hand, one into your graveyard and one on the bottom."
fn deal_out(
    state: &mut GameState,
    step: &EffectStep,
    player: PlayerId,
    spec: &DigSpec,
    mut cards: Vec<ObjectId>,
) -> Result<(), Stop> {
    let whose = cards.first().and_then(|&id| state.object(id));
    let whose = whose.map_or(player, |o| o.owner);
    let bottom = |p: &DigPartition| !p.to_hand && p.to == DigRestTo::LibraryBottom;
    let mut parts: Vec<&DigPartition> = spec.partitions.iter().collect();
    parts.sort_by_key(|p| (bottom(p), !p.to_hand));
    let mut chosen = Vec::new();
    for part in parts {
        let to = match part.to {
            _ if part.to_hand => Zone::Hand,
            DigRestTo::LibraryBottom | DigRestTo::LibraryTop => Zone::Library,
            DigRestTo::Graveyard => Zone::Graveyard,
            DigRestTo::Exile => Zone::Exile,
        };
        let n = usize::from(part.count);
        let ids = if bottom(part) {
            std::mem::take(&mut cards)
        } else {
            ask::which(state, player, About::Take(to), cards.clone(), n..=n)?
        };
        cards.retain(|id| !ids.contains(id));
        chosen.push((part, to, ids));
    }
    put_rest(state, player, whose, DigRestTo::LibraryBottom, cards, false)?;
    for (part, to, ids) in chosen {
        if to == Zone::Library {
            put_rest(state, player, whose, part.to, ids.clone(), false)?;
            for id in ids.into_iter().filter(|_| !bottom(part)) {
                append_step_binding(state, step.bind_as.as_deref(), id, None);
            }
            continue;
        }
        for id in ids {
            if part.to_hand && spec.reveal_kept {
                zones::reveal_to_all(state, id);
            }
            let opts = wherever(state, id, to, player);
            let now = put(state, step, id, to, opts)?;
            if let (Some(now), true) = (now, part.playable_this_turn) {
                may_play(
                    state,
                    now,
                    player,
                    PlayFromExileDuration::ThisTurn,
                    None,
                    false,
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn exec_exile_until(
    state: &mut GameState,
    step: &EffectStep,
    spec: &magic_ir::ExileUntilSpec,
    discovers: Option<u16>,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    // The card has been cast, or it was taken back.
    let dug_up = state
        .resolution_vms()
        .last()
        .and_then(|vm| vm.dug_up.clone());
    if let Some(dug_up) = dug_up {
        return cast_what_was_hit(state, actor, spec, *dug_up, discovers);
    }
    let lib_owner = match spec.library_owner.as_deref() {
        Some(sel) => {
            let mut tmp = step.clone();
            tmp.subject = sel.clone();
            resolve_target_players(state, &tmp)
                .first()
                .copied()
                .or_else(|| {
                    resolve_selector_objects(state, sel)
                        .first()
                        .and_then(|&id| state.object(id).map(|o| o.controller))
                })
                .unwrap_or(actor)
        }
        None => actor,
    };

    let mut misses = Vec::new();
    let mut hit = None;
    while let Some(&top) = top_cards(state, lib_owner, 1).first() {
        let Some(raw) = place(state, top, Zone::Exile, Default::default())? else {
            break;
        };
        let id = raw.new_id.unwrap_or(raw.old_id);
        let source = vm_source(state);
        if let Some(r) = state.rare_or_default(id) {
            r.exiled_by = source;
        }
        state.mark_dirty(DirtyMask::EXILE);
        if with_vm_eval(state, |ctx, _| {
            matches_object_filter(state, id, &spec.filter, ctx)
        }) {
            hit = Some(id);
            break;
        }
        misses.push(id);
    }

    if spec.hit_action == ExileUntilHitAction::CastFree {
        let dug_up = DugUp {
            hit,
            others: misses,
        };
        if let Some(vm) = state.resolution_vms_mut().last_mut() {
            vm.dug_up = Some(Box::new(dug_up.clone()));
        }
        return cast_what_was_hit(state, actor, spec, dug_up, discovers);
    }

    if let Some(id) = hit {
        let to = match spec.hit_action {
            ExileUntilHitAction::Hand => Some(Zone::Hand),
            ExileUntilHitAction::Battlefield => Some(Zone::Battlefield),
            ExileUntilHitAction::BattlefieldOrHand => {
                let places = ["onto the battlefield", "into your hand"];
                let places = places.map(str::to_string).to_vec();
                let to = ask::word(state, actor, About::Mode, places)?;
                Some([Zone::Battlefield, Zone::Hand][to])
            }
            _ => None,
        };
        let play = match spec.hit_action {
            ExileUntilHitAction::PlayThisTurn => Some(PlayFromExileDuration::ThisTurn),
            ExileUntilHitAction::PlayUntilEndOfNextTurn => {
                Some(PlayFromExileDuration::UntilEndOfYourNextTurn)
            }
            _ => None,
        };
        if let Some(to) = to {
            let opts = match to {
                Zone::Battlefield => for_player(actor),
                _ => Default::default(),
            };
            put(state, step, id, to, opts)?;
        } else {
            append_step_binding(state, step.bind_as.as_deref(), id, None);
        }
        if let Some(how_long) = play {
            may_play(
                state,
                id,
                actor,
                how_long,
                None,
                spec.spend_mana_as_any_color,
            );
        }
    }

    put_the_rest(state, spec, misses)?;
    Ok(StepExecOutcome::Done)
}

fn put_the_rest(
    state: &mut GameState,
    spec: &magic_ir::ExileUntilSpec,
    mut misses: Vec<ObjectId>,
) -> Result<(), Stop> {
    if spec.rest_destination == ExileUntilRest::StayExiled {
        return Ok(());
    }
    let (to, position) = match spec.rest_destination {
        ExileUntilRest::Graveyard => (Zone::Graveyard, ZonePosition::Default),
        ExileUntilRest::LibraryBottomRandom | ExileUntilRest::StayExiled => {
            (Zone::Library, ZonePosition::Bottom)
        }
    };
    if to == Zone::Library {
        state.rng_mut().shuffle(&mut misses);
    }
    at_once(state, |state| {
        for id in misses {
            let opts = MoveRawOptions {
                position,
                ..Default::default()
            };
            place(state, id, to, opts)?;
        }
        Ok(())
    })
}

/// "You may cast that card without paying its mana cost. If you don't, put it into your hand. Put the
/// rest on the bottom of your library in a random order."
fn cast_what_was_hit(
    state: &mut GameState,
    who: PlayerId,
    spec: &magic_ir::ExileUntilSpec,
    dug_up: DugUp,
    discovers: Option<u16>,
) -> Result<StepExecOutcome, Stop> {
    let hit = dug_up.hit.map(|id| crate::became::now(state, id));
    // "If the resulting spell's mana value is less than ...".
    let most = match spec.cast_free_condition.as_deref() {
        Some(Condition::Compare { op, right, .. }) => {
            let n = with_vm_eval(state, |ctx, _| evaluate_amount(state, right, ctx));
            let n = if *op == CompareOp::Lt { n - 1 } else { n };
            Some(Box::new(Amount::Const { n }))
        }
        _ => None,
    };
    let how = magic_ir::CastFreeSpec {
        without_paying_mana_cost: true,
        pay_life_equal_mana_value: spec.pay_life_equal_mana_value,
        total_max_mv: most,
        ..Default::default()
    };
    let cards: Vec<ObjectId> = hit.into_iter().collect();
    let outcome = super::cast_now::offer(state, who, &cards, &how, None, false)?;
    if matches!(outcome, StepExecOutcome::Casting) {
        return Ok(outcome);
    }
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        vm.dug_up = None;
    }
    let was_cast = matches!(outcome, StepExecOutcome::Done);
    let mut rest = dug_up.others;
    let not_cast = |id: &ObjectId| state.object(*id).is_some_and(|o| o.zone == Zone::Exile);
    if let Some(id) = hit.filter(not_cast) {
        if spec.fallback_to_hand {
            place(state, id, Zone::Hand, Default::default())?;
        } else {
            rest.push(id);
        }
    }
    put_the_rest(state, spec, rest)?;
    if let Some(n) = discovers {
        let hit_object = hit.map(|id| crate::became::now(state, id));
        emit_event(
            state,
            AtomicEventKind::Discover {
                player: who,
                n,
                hit_object,
                was_cast,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.57a
pub(crate) fn exec_discover(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let n = u16::try_from(resolve_step_amount(state, step, 0)).unwrap_or(0);
    let value = || Box::new(Amount::Const { n: n.into() });
    let mana_value = magic_ir::Compare {
        op: CompareOp::Le,
        value: value(),
    };
    let spec = magic_ir::ExileUntilSpec {
        filter: Box::new(ObjectFilter {
            types_none: CardTypeMask::LAND,
            mana_value: Some(mana_value),
            ..Default::default()
        }),
        library_owner: None,
        actor: None,
        hit_action: ExileUntilHitAction::CastFree,
        cast_free_condition: Some(Box::new(Condition::Compare {
            left: value(),
            op: CompareOp::Le,
            right: value(),
        })),
        fallback_to_hand: true,
        spend_mana_as_any_color: false,
        without_paying_mana_cost: true,
        spells_only: true,
        pay_life_equal_mana_value: false,
        rest_destination: ExileUntilRest::LibraryBottomRandom,
    };
    exec_exile_until(state, step, &spec, Some(n))
}

/// "An opponent separates those cards into two piles", and one of them is picked (CR 700.3).
pub(crate) fn exec_pile_split(
    state: &mut GameState,
    step: &EffectStep,
    spec: &PileSplitSpec,
) -> Result<StepExecOutcome, Stop> {
    let all = super::vm::resolve_step_objects(state, step);
    let you = resolve_step_actor(state, step);
    let mut who = [you; 2];
    for (who, side) in who.iter_mut().zip([&spec.maker, &spec.chooser]) {
        *who = match side {
            PileSide::You => you,
            PileSide::Opponent => {
                let mut others = apnap_player_order(state).to_vec();
                others.retain(|&p| p != you);
                let one = ask::players(state, you, About::Opponent, others, 1..=1)?;
                one.first().copied().unwrap_or(you)
            }
            PileSide::Player { player } => {
                let one = with_vm_eval(state, |ctx, _| resolve_player_ref(state, player, ctx));
                one.unwrap_or(you)
            }
        };
    }
    let [maker, chooser] = who;
    let name = step.bind_as.as_deref();
    let other_name = name.map(|n| format!("{n}{}", magic_ir::OTHER_PILE));
    let with_nobody = |ids: Vec<ObjectId>| ids.into_iter().map(|id| (id, None)).collect::<Vec<_>>();
    if let Some(n) = spec.of {
        let n = all.len().min(usize::from(n));
        let picked = ask::which(state, maker, About::Chosen, all.clone(), n..=n)?;
        let rest = not_in(&all, &picked);
        record_step_bindings(state, name, &with_nobody(picked));
        record_step_bindings(state, other_name.as_deref(), &with_nobody(rest));
        return Ok(StepExecOutcome::Done);
    }
    // CR 700.3c: a pile can be empty.
    let face_down = spec.face_down;
    let about = About::FirstPile { face_down };
    let first = ask::which(state, maker, about, all.clone(), 0..=all.len())?;
    let second = not_in(&all, &first);
    let seen = if face_down { &second } else { &all };
    for &id in seen {
        zones::reveal_to_all(state, id);
    }
    let named = |ids: &[ObjectId]| match ids {
        [] => "nothing".to_string(),
        ids => {
            let names: Vec<_> = ids
                .iter()
                .map(|&id| crate::world::name(state, id))
                .collect();
            names.join(", ")
        }
    };
    let down = match first.len() {
        1 => "1 card, face down".to_string(),
        n => format!("{n} cards, face down"),
    };
    let down = if face_down { down } else { named(&first) };
    let piles = vec![down, named(&second)];
    let about = About::Piles(seen.clone());
    let (picked, other) = match ask::word(state, chooser, about, piles)? {
        0 => (first, second),
        _ => (second, first),
    };
    record_step_bindings(state, name, &with_nobody(picked));
    record_step_bindings(state, other_name.as_deref(), &with_nobody(other));
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_reveal(
    state: &mut GameState,
    step: &EffectStep,
    select: &SelectionMod,
    look_only: bool,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let all = super::vm::resolve_step_objects(state, step);
    let ids = choose(state, all, select, (actor, About::Reveal), ZoneMask::HAND)?;
    for &id in &ids {
        if look_only {
            zones::reveal_to_player(state, id, actor);
        } else {
            zones::reveal_to_all(state, id);
        }
    }
    if !look_only {
        note_revealed(state, &ids);
    }
    let acted: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
    record_step_bindings(state, step.bind_as.as_deref(), &acted);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_pay_cost(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let amt = resolve_step_amount(state, step, 0).max(0) as u32;
    let cost = magic_ir::ManaCost {
        generic: amt,
        ..Default::default()
    };
    let spend_ctx = mana::ManaSpendContext::for_generic_cost(actor);
    if crate::auto_tap::could_pay(state, actor, &cost, &spend_ctx) {
        crate::auto_tap::pay_or_tap(state, actor, &cost, &spend_ctx)?;
        return Ok(StepExecOutcome::Done);
    }
    Ok(StepExecOutcome::Declined)
}

pub(crate) fn exec_investigate(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let count = resolve_step_amount(state, step, 1).max(0) as u32;
    if count == 0 {
        return Ok(StepExecOutcome::Done);
    }
    let mut subtypes = SmallVec::new();
    if let Some(sid) = state.db().subtype_id("Clue") {
        subtypes.push(sid);
    }
    let spec = TokenSpec {
        name: "Clue".into(),
        power: 0,
        toughness: 0,
        colors: ColorMask::empty(),
        types: CardTypeMask::ARTIFACT,
        supertypes: Default::default(),
        subtypes,
        type_line: "Artifact — Clue".into(),
        keywords: SmallVec::new(),
        tapped: false,
        quoted_abilities: vec!["{2}, Sacrifice this artifact: Draw a card.".into()],
        legendary: false,
        other_side: None,
    };
    make_tokens(state, step, ctrl, spec, count)?;
    emit_event(
        state,
        AtomicEventKind::Investigate {
            player: ctrl,
            count: count as u16,
        },
    );
    Ok(StepExecOutcome::Done)
}

pub(crate) fn make_tokens(
    state: &mut GameState,
    step: &EffectStep,
    player: PlayerId,
    token: TokenSpec,
    count: u32,
) -> Result<Vec<ObjectId>, Stop> {
    let opts = CreateTokenOptions {
        owner: Some(player),
        created_by_source: vm_source(state),
        ..Default::default()
    };
    let bind_as = step.bind_as.as_deref();
    create_tokens(state, player, Some(token), count, opts, bind_as)
}

fn is_land_card(state: &GameState, id: ObjectId) -> bool {
    let cache = state.evaluate_board();
    state.object(id).is_some_and(|o| {
        let ctx = EvalContext::new(o.controller).with_board(BoardView::Cached(cache));
        crate::eval::off_battlefield_characteristics(state, id, o, o.zone, &ctx)
            .types
            .contains(CardTypeMask::LAND)
    })
}

/// Whose permanent it is, or was.
fn controller_of(state: &GameState, id: ObjectId) -> Option<PlayerId> {
    let now = state.object(id).map(|o| o.controller);
    now.or_else(|| crate::picture::remembered(state, id).map(|was| was.controller))
}

fn plus_one_counters(
    state: &mut GameState,
    id: ObjectId,
    n: u32,
    player: PlayerId,
) -> Result<(), Stop> {
    let Some(counter) = state.db().counter_id("+1/+1") else {
        return Ok(());
    };
    let there = state.object(id);
    if n > 0 && there.is_some_and(|o| o.zone == Zone::Battlefield) {
        add_counters(state, id, counter, n, player)?;
    }
    Ok(())
}

/// CR 701.44a
pub(crate) fn exec_explore(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    for object in resolve_selector_objects(state, &step.subject) {
        let player = controller_of(state, object).unwrap_or(actor);
        let top = top_cards(state, player, 1).first().copied();
        if let Some(top) = top {
            zones::reveal_to_all(state, top);
        }
        let land = top.filter(|&top| is_land_card(state, top));
        if let Some(land) = land {
            place(state, land, Zone::Hand, Default::default())?;
        } else {
            plus_one_counters(state, object, 1, player)?;
            if let Some(top) = top
                && ask::yes(state, player, About::Explored(top))?
            {
                place(state, top, Zone::Graveyard, Default::default())?;
            }
        }
        emit_event(
            state,
            AtomicEventKind::Explore {
                player,
                object,
                revealed_land: land.is_some(),
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.63a
pub(crate) fn exec_endure(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0);
    if n == 0 {
        return Ok(StepExecOutcome::Done);
    }
    for object in resolve_selector_objects(state, &step.subject) {
        let player = controller_of(state, object).unwrap_or(actor);
        let there = state.object(object);
        let there = there.is_some_and(|o| o.zone == Zone::Battlefield);
        if there && ask::yes(state, player, About::Endure(object, n))? {
            plus_one_counters(state, object, n as u32, player)?;
            continue;
        }
        let spirit = TokenSpec {
            type_line: "Creature — Spirit".into(),
            name: "Spirit".into(),
            power: n,
            toughness: n,
            colors: ColorMask::W,
            types: CardTypeMask::CREATURE,
            supertypes: Default::default(),
            subtypes: state.db().subtype_id("Spirit").into_iter().collect(),
            keywords: SmallVec::new(),
            tapped: false,
            quoted_abilities: Vec::new(),
            legendary: false,
            other_side: None,
        };
        make_tokens(state, step, player, spirit, 1)?;
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.50a
pub(crate) fn exec_connive(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let actor = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as usize;
    // "It" is still the creature, not one of these cards.
    let cards = EffectStep {
        bind_as: None,
        ..step.clone()
    };
    for object in resolve_selector_objects(state, &step.subject) {
        let player = controller_of(state, object).unwrap_or(actor);
        draw(state, player, n as u32, false, None)?;
        let hand = state.player(player).map(|p| p.hand.clone());
        let hand = hand.unwrap_or_default();
        let gone = ask::which(state, player, About::Discard, hand, n..=n)?;
        let nonland = gone.iter().filter(|&&id| !is_land_card(state, id)).count();
        discard(state, &cards, &gone)?;
        plus_one_counters(state, object, nonland as u32, player)?;
        emit_event(
            state,
            AtomicEventKind::Connive {
                player,
                object,
                nonland_discarded: nonland as u16,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_amass(
    state: &mut GameState,
    step: &EffectStep,
    subtype: Option<SubtypeId>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as u32;
    let army_sid = state.db().subtype_id("Army");
    let armies = |state: &GameState| -> Vec<ObjectId> {
        let board = state.evaluate_board();
        let army = |&id: &ObjectId| {
            let e = board.get(id);
            e.is_some_and(|e| army_sid.is_some_and(|army| e.subtypes.contains(&army)))
        };
        let mine = state.player(ctrl).map_or(&[][..], |p| &p.battlefield);
        mine.iter().copied().filter(army).collect()
    };
    if armies(state).is_empty() {
        let mut subtypes = SmallVec::new();
        // CR 701.47a: "a 0/0 black Zombie Army creature token". Without a name of its own it's
        // called what it is (CR 111.4).
        let kind = subtype
            .and_then(|st| state.db().subtype_name(st))
            .unwrap_or("Zombie");
        let name = format!("{kind} Army");
        if let Some(st) = subtype.or_else(|| state.db().subtype_id("Zombie")) {
            subtypes.push(st);
        }
        if let Some(asid) = army_sid {
            subtypes.push(asid);
        }
        let spec = TokenSpec {
            type_line: format!("Creature — {name}"),
            name,
            power: 0,
            toughness: 0,
            colors: ColorMask::B,
            types: CardTypeMask::CREATURE,
            supertypes: Default::default(),
            subtypes,
            keywords: SmallVec::new(),
            tapped: false,
            quoted_abilities: Vec::new(),
            legendary: false,
            other_side: None,
        };
        make_tokens(state, step, ctrl, spec, 1)?;
    }
    let all = armies(state);
    let army = ask::which(state, ctrl, About::CountersOn, all, 1..=1)?;
    let Some(&target_army) = army.first() else {
        return Ok(StepExecOutcome::Done);
    };
    plus_one_counters(state, target_army, n, ctrl)?;
    let event_subtype = subtype
        .or_else(|| state.db().subtype_id("Zombie"))
        .unwrap_or(SubtypeId(0));
    // CR 701.47a: an Army that isn't one becomes one.
    let army = state.evaluate_board().get(target_army);
    if army.is_some_and(|a| !a.subtypes.contains(&event_subtype)) {
        super::counters_mods::also_becomes(state, ctrl, target_army, event_subtype);
    }
    emit_event(
        state,
        AtomicEventKind::Amass {
            player: ctrl,
            object: Some(target_army),
            subtype: event_subtype,
            amount: n as u16,
        },
    );
    record_step_bindings(state, step.bind_as.as_deref(), &[(target_army, None)]);
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_incubate(
    state: &mut GameState,
    step: &EffectStep,
    count: Option<&magic_ir::Amount>,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let n = count
        .map(|a| with_vm_eval(state, |ctx, _| evaluate_amount(state, a, ctx).max(0) as u32))
        .unwrap_or_else(|| resolve_step_amount(state, step, 1).max(0) as u32);
    let mut subtypes = SmallVec::new();
    if let Some(sid) = state.db().subtype_id("Incubator") {
        subtypes.push(sid);
    }
    let spec = TokenSpec {
        name: "Incubator".into(),
        power: 0,
        toughness: 0,
        colors: ColorMask::empty(),
        types: CardTypeMask::ARTIFACT,
        supertypes: Default::default(),
        subtypes,
        type_line: "Artifact — Incubator".into(),
        keywords: SmallVec::new(),
        tapped: false,
        quoted_abilities: Vec::new(),
        legendary: false,
        other_side: None,
    };
    for id in make_tokens(state, step, ctrl, spec, 1)? {
        plus_one_counters(state, id, n, ctrl)?;
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_populate(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let token_cands: Vec<ObjectId> = {
        let cache = state.evaluate_board();
        state
            .player(ctrl)
            .map(|p| {
                p.battlefield
                    .iter()
                    .copied()
                    .filter(|&id| {
                        state.object(id).is_some_and(|o| o.is_token())
                            && cache
                                .get(id)
                                .is_some_and(|e| e.types.contains(CardTypeMask::CREATURE))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    if token_cands.is_empty() {
        return Ok(StepExecOutcome::Done);
    }
    let one = ask::which(state, ctrl, About::Copy, token_cands, 1..=1)?;
    for id in one {
        let token = zones::create_token_copy_raw(state, ctrl, id, None, false)?;
        for token in super::zones_tokens::tokens_enter(state, ctrl, vec![token])? {
            append_step_binding(state, step.bind_as.as_deref(), token, None);
        }
    }
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_manifest_or_cloak(
    state: &mut GameState,
    step: &EffectStep,
    kind: FaceDownKind,
) -> Result<StepExecOutcome, Stop> {
    let ctrl = resolve_step_actor(state, step);
    let n = resolve_step_amount(state, step, 1).max(0) as usize;
    let cards: Vec<ObjectId> = if matches!(step.subject, magic_ir::Selector::None) {
        top_cards(state, ctrl, n)
    } else {
        super::vm::resolve_step_objects(state, step)
    };
    let ward_cost = if kind == FaceDownKind::Cloak {
        Some(magic_ir::ManaCost {
            generic: 2,
            ..Default::default()
        })
    } else {
        None
    };
    // One after the other (CR 701.40e, 701.58e).
    for id in cards {
        let fd = FaceDownSpec {
            kind,
            ward_cost: ward_cost.clone(),
            known_to: smallvec::smallvec![ctrl],
            ..Default::default()
        };
        let opts = MoveRawOptions {
            controller: Some(ctrl),
            enter_face_down: Some(fd),
            ..Default::default()
        };
        put(state, step, id, Zone::Battlefield, opts)?;
    }
    Ok(StepExecOutcome::Done)
}

/// CR 701.62a
pub(crate) fn exec_manifest_dread(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let cards = top_cards(state, player, 2);
    for &id in &cards {
        zones::reveal_to_player(state, id, player);
    }
    let about = About::Take(Zone::Battlefield);
    let one = ask::which(state, player, about, cards.clone(), 1..=1)?;
    let mut manifested = None;
    for &id in &one {
        let face_down = FaceDownSpec {
            kind: FaceDownKind::Manifest,
            known_to: smallvec::smallvec![player],
            ..Default::default()
        };
        let opts = MoveRawOptions {
            controller: Some(player),
            enter_face_down: Some(face_down),
            ..Default::default()
        };
        manifested = put(state, step, id, Zone::Battlefield, opts)?;
    }
    let mut graveyard_ids = Vec::new();
    for id in not_in(&cards, &one) {
        let raw = place(state, id, Zone::Graveyard, Default::default())?;
        graveyard_ids.extend(raw.map(|raw| raw.new_id.unwrap_or(raw.old_id)));
    }
    if manifested.is_some() || !graveyard_ids.is_empty() {
        emit_event(
            state,
            AtomicEventKind::ManifestDread {
                player,
                manifested,
                graveyard_ids,
            },
        );
    }
    Ok(StepExecOutcome::Done)
}

/// "Exile three cards from your graveyard or sacrifice a Food" (CR 701.61a).
pub(crate) fn exec_forage(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let food = state.db().subtype_id("Food");
    let board = state.evaluate_board();
    let is_food = |id: &ObjectId| {
        let e = board.get(*id);
        e.is_some_and(|e| food.is_some_and(|food| e.subtypes.contains(&food)))
    };
    let (foods, cards): (Vec<ObjectId>, Vec<ObjectId>) = match state.player(player) {
        Some(p) => {
            let foods = p.battlefield.iter().filter(|id| is_food(id));
            (foods.copied().collect(), p.graveyard.clone())
        }
        None => Default::default(),
    };
    let sacrifices = match (foods.is_empty(), cards.len() < 3) {
        (true, true) => return Ok(StepExecOutcome::Declined),
        (false, false) => {
            let ways = ["sacrifice a Food", "exile three cards from your graveyard"];
            let ways = ways.map(str::to_string).to_vec();
            ask::word(state, player, About::Mode, ways)? == 0
        }
        (no_food, _) => !no_food,
    };
    if sacrifices {
        let one = ask::which(state, player, About::Sacrifice, foods, 1..=1)?;
        sacrifice_these(state, step, one)?;
    } else {
        let about = About::Put(Zone::Exile);
        let three = ask::which(state, player, about, cards, 3..=3)?;
        at_once(state, |state| {
            for id in three {
                place(state, id, Zone::Exile, Default::default())?;
            }
            Ok(())
        })?;
    }
    emit_event(state, AtomicEventKind::Forage { player });
    Ok(StepExecOutcome::Done)
}

/// Exile cards worth this much mana together, one after the other (CR 701.59a).
pub(crate) fn exec_collect_evidence(
    state: &mut GameState,
    step: &EffectStep,
    with_others: bool,
) -> Result<StepExecOutcome, Stop> {
    let player = resolve_step_actor(state, step);
    let need = resolve_step_amount(state, step, 0).max(0) as u32;
    let worth = |state: &GameState, ids: &[ObjectId]| -> u32 {
        let ctx = EvalContext::new(player);
        let all = ids.iter();
        all.map(|&id| object_mana_value(state, id, &ctx)).sum()
    };
    let cards = state.player(player).map(|p| p.graveyard.clone());
    let mut left = cards.unwrap_or_default();
    if with_others {
        let this = vm_source(state).map(|id| crate::became::now(state, id));
        left.retain(|id| Some(*id) != this);
    }
    if worth(state, &left) < need {
        return Ok(StepExecOutcome::Declined);
    }
    let mut picked = Vec::new();
    while worth(state, &picked) < need {
        let about = About::Put(Zone::Exile);
        picked.extend(ask::which(state, player, about, left.clone(), 1..=1)?);
        left.retain(|id| !picked.contains(id));
    }
    let total_mv = worth(state, &picked);
    at_once(state, |state| {
        for id in picked {
            place(state, id, Zone::Exile, Default::default())?;
        }
        Ok(())
    })?;
    emit_event(state, AtomicEventKind::CollectEvidence { player, total_mv });
    Ok(StepExecOutcome::Done)
}

pub(crate) fn exec_become_monarch(
    state: &mut GameState,
    step: &EffectStep,
) -> Result<StepExecOutcome, Stop> {
    let players = resolve_target_players(state, step);
    let pid = players
        .first()
        .copied()
        .unwrap_or_else(|| vm_controller(state));
    let previous = state.monarch();
    state.set_monarch(Some(pid));
    emit_event(
        state,
        AtomicEventKind::BecameMonarch {
            player: pid,
            previous,
        },
    );
    Ok(StepExecOutcome::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::DeckSpec;
    use crate::config::GameConfig;
    use magic_ir::{
        Amount, CardDatabase, CardDef, CardDefId, CardLayout, Characteristics, EffectOp, FaceDef,
        IR_V2_VERSION, InternTables, IrV2Bundle, ManaColor, ManaCost, SupertypeMask,
    };
    use smallvec::smallvec;
    use std::sync::Arc;

    #[test]
    fn synth_exec_add_mana_ignores_redundant_step_amount() {
        let dummy = CardDef {
            oracle_id: "synth_dummy".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Dummy".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Dummy".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![],
                has_read_ahead: false,
                prototype_spec: None,
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };
        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables: InternTables::default(),
                cards: vec![dummy],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 1).unwrap();
        state.set_priority_player(PlayerId(0));

        // 1. Multi-symbol Fixed {B}{B}{B} with redundant amount=3 adds 3 {B}, NOT 9!
        let ritual_prod = ManaProduction::Fixed {
            symbols: smallvec![ManaColor::B, ManaColor::B, ManaColor::B],
        };
        let ritual_step = EffectStep {
            op: EffectOp::AddMana {
                production: ritual_prod.clone(),
                restriction: None,
                restriction_spec: None,
                retain_until_eot: false,
                delayed_rider: None,
            },
            subject: magic_ir::Selector::None,
            actor: None,
            amount: Some(Box::new(Amount::Const { n: 3 })),
            optional: None,
            gate: None,
            bind_as: None,
            do_this_once_per_turn: false,
            reflexive_trigger: None,
            span: Default::default(),
        };
        exec_add_mana(
            &mut state,
            &ritual_step,
            &ritual_prod,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(
            state.player(PlayerId(0)).unwrap().mana_pool,
            [0, 0, 3, 0, 0, 0]
        );

        // 2. Single-symbol Fixed {G} with amount=2 STILL adds 2 {G}.
        let two_g_prod = ManaProduction::Fixed {
            symbols: smallvec![ManaColor::G],
        };
        let two_g_step = EffectStep {
            op: EffectOp::AddMana {
                production: two_g_prod.clone(),
                restriction: None,
                restriction_spec: None,
                retain_until_eot: false,
                delayed_rider: None,
            },
            subject: magic_ir::Selector::None,
            actor: None,
            amount: Some(Box::new(Amount::Const { n: 2 })),
            optional: None,
            gate: None,
            bind_as: None,
            do_this_once_per_turn: false,
            reflexive_trigger: None,
            span: Default::default(),
        };
        exec_add_mana(
            &mut state,
            &two_g_step,
            &two_g_prod,
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(
            state.player(PlayerId(0)).unwrap().mana_pool,
            [0, 0, 3, 0, 2, 0]
        );
    }
}
