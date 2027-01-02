use std::borrow::Cow;

use magic_ir::{
    AbilityDef, ActivationRestriction, Affected, CardDefId, CardLayout, CardTypeMask, ColorMask,
    CostDef, FaceDef, GamePhase, KeywordDef, LoyaltySign, ManaColor, ManaCost, ManaPip, RuleMod,
    SpellCastRestrictionKind, StaticBody, TargetSpec, Timing, Zone, ZoneMask,
};
use smallvec::SmallVec;

use crate::action::{Action, SpecialActionKind, TargetRef};
use crate::auto_tap::{AutoTapPolicy, plan_auto_tap_cached};
#[cfg(test)]
use crate::costs::auto_tap_constraints_for_costs_cached;
use crate::costs::{
    CostAidCaps, CostListSelfContext, EffectiveCostBreakdown, can_pay_costs_and_mana_cached,
    can_pay_costs_and_mana_with_self_ctx_cached, can_pay_non_mana_costs_cached,
    compute_effective_ability_cost_cached, compute_effective_spell_cost_with_modes_cached,
    cost_uses_x, max_x_for_cost_list_cached, max_x_for_cost_list_with_ctx_cached,
};
use crate::eval::{BoardView, EvalContext, evaluate_condition};
use crate::faces::{
    ActiveAbilityWithCardRef, NO_TEXT, active_abilities_with_card_for_object, castable_faces,
    face_opts_for_object, is_room_card, playable_land_faces, resolve_object_faces,
};
use crate::filter::matches_object_filter;
use crate::id::{ObjectId, PlayerId};
use crate::keywords::{keyword_activated_zones, synthesize_keyword_activated_ability};
use crate::layers::predicates::GrantedAbilityEntry;
use crate::mana::{
    ManaAbilityCandidate, ManaSpendContext, ManaSpendContextKind,
    can_activate_mana_candidate_now_cached, can_pay_mana_from_pool_cached,
    enumerate_mana_abilities_cached, index_to_color,
};
use crate::state::{
    AltCastKind, CastOption, GameState, LayerCache, NONE_OBJECT_ID, ObjectFlags,
    PlayableFromExileState, Slot, StaticPresenceFlags,
};
use crate::targets::{
    build_ability_target_source_info_cached, build_spell_target_source_info_cached,
    has_legal_modal_target_assignment_cached, has_legal_target_assignment_cached,
};

#[derive(Debug, Clone)]
pub struct ResolvedActivatedAbility<'a> {
    /// What gives it, when something else does.
    pub given_by: Option<ObjectId>,
    pub ability_index: u16,
    pub ability: Cow<'a, magic_ir::ActivatedAbility>,
    pub source_card_def: CardDefId,
    pub face_index: u8,
    pub mana_as_any_color: bool,
    pub grant_once_each_turn: bool,
}

fn is_main_phase(phase: GamePhase) -> bool {
    matches!(phase, GamePhase::Main1 | GamePhase::Main2)
}

pub(crate) fn is_combat_phase(phase: GamePhase) -> bool {
    matches!(
        phase,
        GamePhase::BeginCombat
            | GamePhase::DeclareAttackers
            | GamePhase::DeclareBlockers
            | GamePhase::FirstStrikeDamage
            | GamePhase::CombatDamage
            | GamePhase::EndCombat
    )
}

fn phase_ordinal(phase: GamePhase) -> u8 {
    match phase {
        GamePhase::Untap => 0,
        GamePhase::Upkeep => 1,
        GamePhase::Draw => 2,
        GamePhase::Main1 => 3,
        GamePhase::BeginCombat => 4,
        GamePhase::DeclareAttackers => 5,
        GamePhase::DeclareBlockers => 6,
        GamePhase::FirstStrikeDamage => 7,
        GamePhase::CombatDamage => 8,
        GamePhase::EndCombat => 9,
        GamePhase::Main2 => 10,
        GamePhase::EndStep => 11,
        GamePhase::Cleanup => 12,
    }
}

fn spell_cast_restriction_holds(
    state: &GameState,
    player: PlayerId,
    r: SpellCastRestrictionKind,
) -> bool {
    let phase = state.phase();
    let ord = phase_ordinal(phase);
    match r {
        SpellCastRestrictionKind::DuringCombat => is_combat_phase(phase),
        SpellCastRestrictionKind::DuringYourTurn => state.active_player() == player,
        SpellCastRestrictionKind::DuringOpponentsTurn => state.active_player() != player,
        SpellCastRestrictionKind::DuringYourUpkeep => {
            state.active_player() == player && phase == GamePhase::Upkeep
        }
        SpellCastRestrictionKind::BeforeAttackers => {
            ord < phase_ordinal(GamePhase::DeclareAttackers)
        }
        SpellCastRestrictionKind::AfterAttackers => {
            ord >= phase_ordinal(GamePhase::DeclareAttackers)
        }
        SpellCastRestrictionKind::BeforeBlockers => ord < phase_ordinal(GamePhase::DeclareBlockers),
        SpellCastRestrictionKind::DuringBlockers => phase == GamePhase::DeclareBlockers,
        SpellCastRestrictionKind::AfterBlockers => ord >= phase_ordinal(GamePhase::DeclareBlockers),
        SpellCastRestrictionKind::AfterCombat => ord > phase_ordinal(GamePhase::EndCombat),
    }
}

fn activation_restriction_holds(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    ability_index: u16,
    r: ActivationRestriction,
) -> bool {
    let phase = state.phase();
    let ord = phase_ordinal(phase);
    match r {
        // For the permanent, whoever used it (CR 602.5b).
        ActivationRestriction::OnceEachTurn => state.players().iter().all(|p| {
            !p.once_per_turn_abilities_used()
                .contains(&(object, ability_index))
        }),
        ActivationRestriction::OncePerGame => state.players().iter().all(|p| {
            !p.once_per_game_abilities_used()
                .contains(&(object, ability_index))
        }),
        ActivationRestriction::DuringYourTurn => state.active_player() == player,
        ActivationRestriction::DuringOpponentsTurn => state.active_player() != player,
        ActivationRestriction::DuringYourUpkeep => {
            state.active_player() == player && phase == GamePhase::Upkeep
        }
        ActivationRestriction::DuringCombat => is_combat_phase(phase),
        ActivationRestriction::BeforeAttackers => ord < phase_ordinal(GamePhase::DeclareAttackers),
        ActivationRestriction::AfterAttackers => ord >= phase_ordinal(GamePhase::DeclareAttackers),
        ActivationRestriction::BeforeBlockers => ord < phase_ordinal(GamePhase::DeclareBlockers),
        ActivationRestriction::DuringBlockers => phase == GamePhase::DeclareBlockers,
        ActivationRestriction::AfterBlockers => ord >= phase_ordinal(GamePhase::DeclareBlockers),
        ActivationRestriction::AfterCombat => ord > phase_ordinal(GamePhase::EndCombat),
        ActivationRestriction::OnlyAsInstant => true,
    }
}

pub(crate) fn find_keyword<'a>(
    face: &'a FaceDef,
    db: &magic_ir::CardDatabase,
    name: &str,
) -> Option<&'a KeywordDef> {
    face.abilities.iter().find_map(|ab| match ab {
        AbilityDef::Keyword(k)
            if db
                .keyword_name(k.keyword.keyword)
                .is_some_and(|n| n.eq_ignore_ascii_case(name)) =>
        {
            Some(&k.keyword)
        }
        _ => None,
    })
}

fn has_keyword(face: &FaceDef, db: &magic_ir::CardDatabase, name: &str) -> bool {
    find_keyword(face, db, name).is_some()
}

/// CR 303.4a: an Aura spell targets what it will enchant. None for anything else.
pub(crate) fn aura_target_spec(
    db: &magic_ir::CardDatabase,
    card_def: magic_ir::CardDefId,
    face_index: u8,
) -> Option<TargetSpec> {
    let face = db.get(card_def)?.faces.get(usize::from(face_index))?;
    let aura = db.subtype_id("Aura")?;
    if !face.characteristics.subtypes.contains(&aura) {
        return None;
    }
    let enchant = find_keyword(face, db, "enchant")?;
    let mut spec = bestow_target_spec();
    if let Some(player) = &enchant.enchant_player {
        spec.kind = magic_ir::TargetKind::Player;
        spec.filter = magic_ir::ObjectFilter::default();
        spec.zones = ZoneMask::empty();
        spec.player = Some(*player);
    } else {
        spec.filter = enchant.enchant_filter.as_deref()?.clone();
        if spec.filter.zones.is_empty() {
            spec.filter.zones = ZoneMask::BATTLEFIELD;
        }
        spec.zones = spec.filter.zones;
    }
    Some(spec)
}

pub(crate) fn bestow_target_spec() -> TargetSpec {
    TargetSpec {
        kind: magic_ir::TargetKind::Object,
        filter: magic_ir::ObjectFilter {
            zones: ZoneMask::BATTLEFIELD,
            types_any: CardTypeMask::CREATURE,
            ..Default::default()
        },
        player: None,
        min: 1,
        max: 1,
        same_owner: false,
        condition: None,
        other_target: false,
        divide_total: None,
        with_single_target: false,
        dynamic_count: None,
        dynamic_up_to: false,
        max_total_mana_value: None,
        also_spells: false,
        per_opponent: false,
        per_player: false,
        different_controllers: false,
        chosen_by_event_player: false,
        shares_card_type_with_target: None,
        sharing: None,
        zones: ZoneMask::BATTLEFIELD,
    }
}

pub(crate) fn hand_foretell_cost(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
) -> Option<ManaCost> {
    hand_foretell_cost_cached(state, player, object, state.evaluate_board())
}

pub(crate) fn hand_foretell_cost_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    cache: &LayerCache,
) -> Option<ManaCost> {
    let obj = state.object(object)?;
    if obj.zone != Zone::Hand || obj.owner != player {
        return None;
    }
    let db = state.db();
    let eff_def = state
        .rare(object)
        .and_then(|r| r.copiable.as_deref())
        .map_or(obj.card_def, |c| c.card_def);
    let card = db.get(eff_def)?;
    let f0 = card.faces.first()?;
    let all = crate::given::keywords(state, cache, object, f0, "foretell");
    let price = |k: &Cow<'_, KeywordDef>| k.cost.clone().unwrap_or_default();
    // One that has it keeps its own. Otherwise whoever pays wants the least.
    if find_keyword(f0, db, "foretell").is_some() {
        return all.first().map(price);
    }
    all.iter().map(price).min_by_key(ManaCost::mana_value)
}

fn face_spell_ability(
    face: &FaceDef,
    cleaved: bool,
    gift_promised: bool,
) -> Option<&magic_ir::SpellAbility> {
    if cleaved && let Some(c) = face.cleaved_spell_spec.as_deref() {
        return Some(c);
    }
    if gift_promised && let Some(g) = face.gift_promised_spell_spec.as_deref() {
        return Some(g);
    }
    face.abilities.iter().find_map(|ab| match ab {
        AbilityDef::Spell(s) => Some(s),
        _ => None,
    })
}

/// What lets this player play this card from this zone: permanents and emblems of theirs, and the card
/// itself ("you may cast this card from your graveyard", which works wherever it is: CR 113.6f).
/// What lets a player play a card from somewhere else than their hand.
#[derive(Clone)]
struct Permission {
    source: ObjectId,
    any_color: bool,
    flash: bool,
    costs: Vec<CostDef>,
    slot: Option<Slot>,
    exile_after: bool,
    enters_with: Vec<magic_ir::EntersWith>,
}

/// What spells and abilities let somebody play for the rest of this turn.
fn may_play_this_turn(state: &GameState) -> &[crate::state::MayPlay] {
    state.rare_turn_state().map_or(&[], |r| &r.may_play)
}

/// Whether anything lets somebody play cards from where they usually can't.
fn somebody_may_play(state: &GameState, cache: &LayerCache) -> bool {
    let flag = StaticPresenceFlags::ZONE_PLAY_PERMISSION;
    cache.static_presence.contains(flag) || !may_play_this_turn(state).is_empty()
}

/// Whether this can still be used this turn.
fn free_slot(state: &GameState, slot: &Slot) -> bool {
    let used = state.rare_turn_state().map(|r| r.slots_used.as_slice());
    !used.unwrap_or_default().contains(slot)
}

fn matching_zone_play_permissions_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    from_zone: Zone,
    for_land: bool,
    cache: &LayerCache,
) -> Vec<Permission> {
    zone_permissions(state, state, player, object, from_zone, for_land, cache)
}

/// Who wants to play what, from where.
struct Asked<'a> {
    state: &'a GameState,
    half: &'a GameState,
    player: PlayerId,
    object: ObjectId,
    owner: PlayerId,
    from_zone: Zone,
    for_land: bool,
}

struct PermittedBy<'a> {
    source: ObjectId,
    ability: u16,
    body: &'a StaticBody,
    condition: Option<&'a magic_ir::Condition>,
}

impl Asked<'_> {
    /// Adds what this permission lets them do, if it's about this card.
    fn add(&self, by: &PermittedBy<'_>, ctx: &EvalContext<'_>, out: &mut Vec<Permission>) {
        let Asked {
            state,
            half,
            player,
            object,
            owner,
            from_zone,
            for_land,
        } = *self;
        let source = by.source;
        let StaticBody::ZonePlayPermission {
            zone,
            allow_lands,
            allow_spells,
            spell_filter,
            self_only,
            during_your_turn_only,
            exiled_with_self,
            require_counter,
            card_owner,
            spend_mana_as_any_color,
            alt_cost_defs,
            grant_flash,
            put_into_graveyard_from_non_battlefield_this_turn,
            slot_mode,
            exile_if_put_into_graveyard,
            enters_with,
            ..
        } = by.body
        else {
            return;
        };
        if *zone != from_zone {
            return;
        }
        if for_land && !*allow_lands {
            return;
        }
        if !for_land && !*allow_spells {
            return;
        }
        if *self_only && source != object {
            return;
        }
        if *during_your_turn_only && state.active_player() != player {
            return;
        }
        if *exiled_with_self && state.rare(object).and_then(|r| r.exiled_by) != Some(source) {
            return;
        }
        if let Some(cid) = require_counter
            && state.counter_count(object, *cid) == 0
        {
            return;
        }
        // "From your graveyard", "from the top of your library". Exile isn't anybody's.
        let whose =
            card_owner.or((from_zone != Zone::Exile).then_some(magic_ir::RelativeControl::You));
        if let Some(rel) = whose
            && !crate::filter::matches_relative_control(owner, rel, ctx)
        {
            return;
        }
        if *put_into_graveyard_from_non_battlefield_this_turn
            && from_zone == Zone::Graveyard
            && !state
                .turn_history()
                .put_into_graveyard_from_non_battlefield_this_turn
                .contains(&object)
        {
            return;
        }
        if let Some(cond) = by.condition
            && !evaluate_condition(state, cond, ctx)
        {
            return;
        }
        if let Some(sf) = spell_filter.as_deref().filter(|_| !for_land)
            && !matches_object_filter(half, object, sf, ctx)
        {
            return;
        }
        let may = Permission {
            source,
            any_color: *spend_mana_as_any_color,
            flash: *grant_flash,
            costs: alt_cost_defs.clone(),
            slot: None,
            exile_after: *exile_if_put_into_graveyard,
            enters_with: enters_with.clone(),
        };
        let of = |of| Slot {
            source,
            ability: by.ability,
            of,
        };
        let slots: Vec<Slot> = match slot_mode {
            None | Some(magic_ir::SlotMode::Unlimited) => {
                out.push(may);
                return;
            }
            Some(magic_ir::SlotMode::OncePerTurn) => vec![of(CardTypeMask::empty())],
            // "Play a land and cast a permanent spell of each permanent type."
            Some(magic_ir::SlotMode::PerPermanentType) if for_land => {
                vec![of(CardTypeMask::LAND)]
            }
            Some(magic_ir::SlotMode::PerPermanentType) => {
                let types = crate::eval::object_types_subtypes(half, object, ctx).0;
                let types = types & CardTypeMask::PERMANENT & !CardTypeMask::LAND;
                types.iter().map(of).collect()
            }
        };
        let left = slots.into_iter().filter(|s| free_slot(state, s));
        out.extend(left.map(|slot| Permission {
            slot: Some(slot),
            ..may.clone()
        }));
    }
}

/// The same for one half of the card, which `half` has it as: "you may cast instant and sorcery
/// spells from the top of your library" is about the spell (CR 601.3e).
fn zone_permissions(
    state: &GameState,
    half: &GameState,
    player: PlayerId,
    object: ObjectId,
    from_zone: Zone,
    for_land: bool,
    cache: &LayerCache,
) -> Vec<Permission> {
    let mut out = Vec::new();
    let Some(obj) = state.object(object) else {
        return out;
    };
    let by_others = cache
        .static_presence
        .contains(StaticPresenceFlags::ZONE_PLAY_PERMISSION);
    let by_itself = obj.owner == player
        && state.db().get(obj.card_def).is_some_and(|c| {
            c.faces.iter().flat_map(|f| &f.abilities).any(|a| {
                matches!(a, AbilityDef::Static(st) if matches!(
                    st.static_def.body,
                    StaticBody::ZonePlayPermission { self_only: true, .. }
                ))
            })
        });
    let asked = Asked {
        state,
        half,
        player,
        object,
        owner: obj.owner,
        from_zone,
        for_land,
    };
    let others = state.players().iter().filter(|_| by_others);
    let others = others.flat_map(|p| p.battlefield.iter().chain(p.command.iter()));
    let itself = std::iter::once(&object).filter(|_| by_itself);
    for &perm_id in others.chain(itself) {
        let Some(perm_obj) = state.object(perm_id) else {
            continue;
        };
        if perm_obj.is_phased_out() {
            continue;
        }
        let perm_ctrl = cache
            .get(perm_id)
            .map_or(perm_obj.controller, |e| e.controller);
        if perm_ctrl != player {
            continue;
        }
        let perm_ctx =
            EvalContext::for_source(perm_ctrl, perm_id).with_board(BoardView::Cached(cache));
        let abilities = active_abilities_with_card_for_object(state, perm_id, &perm_ctx);
        for ab in abilities {
            if let AbilityDef::Static(st) = ab.ability {
                let by = PermittedBy {
                    source: perm_id,
                    ability: ab.ability_index as u16,
                    body: &st.static_def.body,
                    condition: st.static_def.condition.as_deref(),
                };
                asked.add(&by, &perm_ctx, &mut out);
            }
        }
    }
    for (nth, may) in may_play_this_turn(state).iter().enumerate() {
        if may.player == player {
            let by = PermittedBy {
                source: may.source,
                // Each is used up by itself: twice "a creature spell" is two.
                ability: u16::MAX - nth as u16,
                body: &may.permission,
                condition: None,
            };
            let ctx = EvalContext::for_source(player, may.source);
            asked.add(&by, &ctx.with_board(BoardView::Cached(cache)), &mut out);
        }
    }
    // What can be used as often as they like comes first, and what costs nothing more.
    out.sort_by_key(|p| (p.slot.is_some(), p.costs.len()));
    out
}

/// What playing this land from there uses up for the turn.
pub(crate) fn slot_for_land(
    state: &GameState,
    player: PlayerId,
    land: ObjectId,
    from: Zone,
) -> Option<Slot> {
    let turn = state.turn_number();
    let lets = |p: &PlayableFromExileState| !p.spells_only && p.lets(player, turn);
    if state
        .rare(land)
        .is_some_and(|r| r.playable.iter().any(lets))
    {
        return None;
    }
    let board = state.evaluate_board();
    let by = matching_zone_play_permissions_cached(state, player, land, from, true, board);
    by.into_iter().next()?.slot
}

/// Enumerates all structurally valid [`CastOption`]s for `object` in its current zone,
/// assigning deterministic `option_id`s (`0` = primary/normal/adventure-from-exile, `1+` = secondary/alt).
pub fn enumerate_cast_options(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
) -> Vec<CastOption> {
    enumerate_cast_options_cached(state, player, object, state.evaluate_board())
}

pub(crate) fn enumerate_cast_options_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    cache: &LayerCache,
) -> Vec<CastOption> {
    enumerate_cast_options_with_perms_cached(state, player, object, cache).0
}

/// The ways to pay for its kicker, or for what's paid like one: one of the prices, or all (CR 702.33b).
fn kicks(face: &magic_ir::FaceDef, db: &magic_ir::CardDatabase) -> Vec<SmallVec<[u16; 2]>> {
    let names = ["kicker", "multikicker", "bargain", "buyback", "entwine"];
    let mut names = names.iter();
    let Some(keyword) = names.find_map(|name| find_keyword(face, db, name)) else {
        return Vec::new();
    };
    let all: SmallVec<[u16; 2]> = (0..keyword.kicker_costs.len() as u16).collect();
    let each = all.iter().map(|&one| SmallVec::from_slice(&[one]));
    let together = (all.len() > 1).then(|| all.clone());
    each.chain(together).collect()
}

fn enumerate_cast_options_with_perms_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    cache: &LayerCache,
) -> (Vec<CastOption>, Option<(bool, bool)>) {
    let turn = state.turn_number();
    let may = state.rare(object).map(|r| r.playable.as_slice());
    let may = may.unwrap_or_default().iter();
    // One it needn't share first, so that it's taken where both are the same.
    let (alone, shared): (Vec<_>, Vec<_>) = may
        .filter(|p| p.lets(player, turn))
        .partition(|p| p.one_of.is_none());
    let mut may = alone.into_iter().chain(shared);
    let (mut out, perms) = options_with(state, player, object, may.next(), cache);
    if crate::effects::cast_now::allowed(state, player, object).is_none() {
        for one in may {
            for mut option in options_with(state, player, object, Some(one), cache).0 {
                let there = out.iter().any(|o| {
                    option.option_id = o.option_id;
                    let one_of = o.one_of;
                    *o == CastOption {
                        one_of,
                        ..option.clone()
                    }
                });
                if !there {
                    option.option_id = out.len() as u16;
                    out.push(option);
                }
            }
        }
    }
    (out, perms)
}

/// The ways to cast it if it may be played because of `playable_exile`.
fn options_with(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    playable_exile: Option<&PlayableFromExileState>,
    cache: &LayerCache,
) -> (Vec<CastOption>, Option<(bool, bool)>) {
    let mut out = Vec::new();
    let Some(obj) = state.object(object) else {
        return (out, None);
    };
    let zone = obj.zone;
    if matches!(zone, Zone::Battlefield | Zone::Stack) {
        return (out, None);
    }

    let db = state.db();
    let rare = state.rare(object);
    let eff_def = rare
        .and_then(|r| r.copiable.as_deref())
        .map_or(obj.card_def, |c| c.card_def);
    let Some(card) = db.get(eff_def) else {
        return (out, None);
    };

    let (zone_perms, reused_zone_perms) = if matches!(zone, Zone::Hand | Zone::Command) {
        (Vec::new(), None)
    } else {
        let zp = matching_zone_play_permissions_cached(state, player, object, zone, false, cache);
        let any_color = zp.iter().any(|p| p.any_color);
        let grant_flash = zp.iter().any(|p| p.flash);
        (zp, Some((any_color, grant_flash)))
    };

    let mut base_zone_allowed = false;
    let mut base_cost_override: Option<ManaCost> = None;
    let mut base_extra_costs: Vec<CostDef> = Vec::new();
    let mut base_perm_source: Option<ObjectId> = None;
    let mut base_slot: Option<Slot> = None;

    match zone {
        Zone::Hand => {
            base_zone_allowed = obj.owner == player;
        }
        Zone::Command => {
            base_zone_allowed = obj.is_commander() && obj.owner == player;
        }
        Zone::Exile => {
            if rare.is_some_and(|r| r.on_an_adventure) && obj.owner == player
                || may_cast_prepared(state, player, object, cache)
            {
                base_zone_allowed = true;
            } else if let Some(pe) = playable_exile {
                base_zone_allowed = true;
                base_cost_override = pe.cast_with_mana_cost.clone();
            } else if let Some(by) = zone_perms.first() {
                base_zone_allowed = true;
                base_perm_source = Some(by.source);
                base_slot = by.slot;
                base_extra_costs = by.costs.clone();
            }
        }
        Zone::Graveyard => {
            if let Some(pe) = playable_exile {
                base_zone_allowed = true;
                base_cost_override = pe.cast_with_mana_cost.clone();
            } else if let Some(by) = zone_perms.first() {
                base_zone_allowed = true;
                base_perm_source = Some(by.source);
                base_slot = by.slot;
                base_extra_costs = by.costs.clone();
            }
        }
        Zone::Library => {
            let is_top = state
                .player(obj.owner)
                .and_then(|p| p.library.last().copied())
                == Some(object);
            if is_top && let Some(by) = zone_perms.first() {
                base_zone_allowed = true;
                base_perm_source = Some(by.source);
                base_slot = by.slot;
                base_extra_costs = by.costs.clone();
            }
        }
        Zone::Battlefield | Zone::Stack => {}
    }

    let push_opt = |out: &mut Vec<CastOption>, mut opt: CastOption| {
        opt.option_id = out.len() as u16;
        out.push(opt);
    };

    let now = crate::effects::cast_now::allowed(state, player, object);
    if let Some(now) = now {
        base_zone_allowed = true;
        base_cost_override = now.cost.clone();
        base_extra_costs.clear();
        base_perm_source = None;
        base_slot = None;
    }

    let mut face_opts = castable_faces(db, eff_def, zone);
    if now.is_some_and(|now| now.transformed) {
        face_opts.truncate(1);
        for face in &mut face_opts {
            face.face_index = 1;
        }
    }
    if card.layout == CardLayout::Prepare
        && let Some(only) = rare.and_then(|r| r.copiable.as_ref()?.face_index)
    {
        // The copy of a prepare spell isn't the creature (CR 723.3c).
        for face in &mut face_opts {
            face.face_index = only;
        }
    }

    // 1. Primary / secondary / aftermath / fuse options from castable_faces
    let from_others = somebody_may_play(state, cache);
    for fopt in &face_opts {
        let is_aftermath_gy = fopt.is_aftermath && zone == Zone::Graveyard && obj.owner == player;
        let half = matches!(card.layout, CardLayout::Adventure | CardLayout::Omen);
        let half = half && !matches!(zone, Zone::Hand | Zone::Command) && from_others;
        if !base_zone_allowed && !is_aftermath_gy && !half {
            continue;
        }
        let alt_kind = if zone == Zone::Command && fopt.face_index == 0 {
            AltCastKind::CommandZoneCast
        } else if fopt.is_fuse {
            AltCastKind::Fuse
        } else if fopt.is_aftermath {
            AltCastKind::Aftermath
        } else if fopt.is_adventure {
            AltCastKind::AdventureHalf
        } else if fopt.is_omen {
            AltCastKind::OmenHalf
        } else if fopt.face_index > 0 {
            match card.layout {
                CardLayout::Split => AltCastKind::SplitSecondHalf,
                CardLayout::ModalDfc => AltCastKind::ModalBackFace,
                _ => AltCastKind::Normal,
            }
        } else {
            AltCastKind::Normal
        };

        let other_zone = !matches!(zone, Zone::Hand | Zone::Command);
        let by_permission = other_zone && now.is_none() && playable_exile.is_none();
        // CR 715.3d: what's on an adventure is cast as the creature.
        let back = rare.is_some_and(|r| r.on_an_adventure) && obj.owner == player;
        if by_permission && back && fopt.is_adventure && zone_perms.is_empty() {
            continue;
        }
        push_opt(
            &mut out,
            CastOption {
                option_id: 0,
                face_idx: fopt.face_index,
                from_zone: zone,
                alt_kind,
                kicker_indices: SmallVec::new(),
                is_kicked: false,
                gift_to: None,
                fused: fopt.is_fuse,
                cleaved: false,
                spree_required: card
                    .faces
                    .get(usize::from(fopt.face_index))
                    .is_some_and(|f| has_keyword(f, db, "spree")),
                optional_cost_indices: SmallVec::new(),
                mana_cost_override: base_cost_override.clone(),
                extra_costs: base_extra_costs.clone(),
                permission_source: base_perm_source,
                slot: base_slot,
                flash: false,
                any_mana: false,
                exile_after: false,
                enters_with: Vec::new(),
                one_of: None,
            },
        );
        // Each half has to be what may be cast from there.
        let halves = matches!(card.layout, CardLayout::Adventure | CardLayout::Omen);
        let allowed = back && !fopt.is_adventure || fopt.is_aftermath;
        if by_permission && halves && !allowed && !may_cast_prepared(state, player, object, cache) {
            let Some(option) = out.pop() else {
                continue;
            };
            let half = crate::casting::as_the_spell(state, player, object, &option);
            let half = half.as_ref().unwrap_or(state);
            let may = zone_permissions(state, half, player, object, zone, false, cache);
            if let Some(by) = may.into_iter().next() {
                out.push(CastOption {
                    extra_costs: by.costs,
                    permission_source: Some(by.source),
                    slot: by.slot,
                    ..option
                });
            }
        }
    }

    // 2. Prototype (face 0)
    if base_zone_allowed
        && let Some(f0) = card.faces.first()
        && let Some(proto) = f0
            .prototype_spec
            .as_ref()
            .or_else(|| find_keyword(f0, db, "prototype").and_then(|k| k.prototype_spec.as_ref()))
    {
        push_opt(
            &mut out,
            CastOption {
                option_id: 0,
                face_idx: 0,
                from_zone: zone,
                alt_kind: AltCastKind::Prototype,
                kicker_indices: SmallVec::new(),
                is_kicked: false,
                gift_to: None,
                fused: false,
                cleaved: false,
                spree_required: false,
                optional_cost_indices: SmallVec::new(),
                mana_cost_override: Some(proto.mana_cost.clone()),
                extra_costs: base_extra_costs.clone(),
                permission_source: base_perm_source,
                slot: base_slot,
                flash: false,
                any_mana: false,
                exile_after: false,
                enters_with: Vec::new(),
                one_of: None,
            },
        );
    }

    // 3. Face down (CR 702.37c, 702.168b). A land can be cast like that, too.
    let face_down = card.faces.first().and_then(|front| {
        if has_keyword(front, db, "morph") || has_keyword(front, db, "megamorph") {
            Some(AltCastKind::MorphFaceDown)
        } else {
            let disguise = has_keyword(front, db, "disguise");
            disguise.then_some(AltCastKind::DisguiseFaceDown)
        }
    });
    if let Some(alt_kind) = face_down {
        let mut option = CastOption {
            option_id: 0,
            face_idx: 0,
            from_zone: zone,
            alt_kind,
            kicker_indices: SmallVec::new(),
            is_kicked: false,
            gift_to: None,
            fused: false,
            cleaved: false,
            spree_required: false,
            optional_cost_indices: SmallVec::new(),
            mana_cost_override: Some(ManaCost::parse("{3}")),
            extra_costs: base_extra_costs.clone(),
            permission_source: base_perm_source,
            slot: base_slot,
            flash: false,
            any_mana: false,
            exile_after: false,
            enters_with: Vec::new(),
            one_of: None,
        };
        let by_permission = match zone {
            Zone::Hand | Zone::Command => false,
            _ => !base_zone_allowed || base_perm_source.is_some(),
        };
        // Whoever may cast creature spells from there may cast this, whatever card it is.
        let allowed = if by_permission {
            let as_spell = crate::casting::as_the_spell(state, player, object, &option);
            let by = as_spell.map(|then| {
                matching_zone_play_permissions_cached(&then, player, object, zone, false, cache)
            });
            let by = by.and_then(|all| all.into_iter().next());
            let there = state.player(obj.owner).and_then(|p| p.library.last());
            by.filter(|_| zone != Zone::Library || there == Some(&object))
                .map(|by| {
                    option.permission_source = Some(by.source);
                    option.slot = by.slot;
                    option.extra_costs = by.costs;
                })
                .is_some()
        } else {
            base_zone_allowed
        };
        if allowed {
            push_opt(&mut out, option);
        }
    }

    // 4. Kicker / Cleave / Gift / Overload / Bestow / Dash / Blitz / Evoke / Emerge / Warp on castable faces
    if base_zone_allowed {
        for fopt in &face_opts {
            let Some(face) = card.faces.get(usize::from(fopt.face_index)) else {
                continue;
            };
            {
                for kick_idx in kicks(face, db) {
                    push_opt(
                        &mut out,
                        CastOption {
                            option_id: 0,
                            face_idx: fopt.face_index,
                            from_zone: zone,
                            alt_kind: AltCastKind::Normal,
                            kicker_indices: kick_idx,
                            is_kicked: true,
                            gift_to: None,
                            fused: false,
                            cleaved: false,
                            spree_required: false,
                            optional_cost_indices: SmallVec::new(),
                            mana_cost_override: base_cost_override.clone(),
                            extra_costs: base_extra_costs.clone(),
                            permission_source: base_perm_source,
                            slot: base_slot,
                            flash: false,
                            any_mana: false,
                            exile_after: false,
                            enters_with: Vec::new(),
                            one_of: None,
                        },
                    );
                }
            }
            if face.cleaved_spell_spec.is_some()
                && let Some(ck) = find_keyword(face, db, "cleave")
            {
                push_opt(
                    &mut out,
                    CastOption {
                        option_id: 0,
                        face_idx: fopt.face_index,
                        from_zone: zone,
                        alt_kind: AltCastKind::Cleave,
                        kicker_indices: SmallVec::new(),
                        is_kicked: false,
                        gift_to: None,
                        fused: false,
                        cleaved: true,
                        spree_required: false,
                        optional_cost_indices: SmallVec::new(),
                        mana_cost_override: ck.mana_price(),
                        extra_costs: ck.cost_defs.clone(),
                        permission_source: base_perm_source,
                        slot: base_slot,
                        flash: false,
                        any_mana: false,
                        exile_after: false,
                        enters_with: Vec::new(),
                        one_of: None,
                    },
                );
            }
            // CR 702.174a: "You may promise an opponent a gift as you cast this spell."
            if find_keyword(face, db, "gift").is_some() {
                let opponents = state.players().iter();
                for to in opponents.filter(|p| p.id != player && !p.lost) {
                    push_opt(
                        &mut out,
                        CastOption {
                            option_id: 0,
                            face_idx: fopt.face_index,
                            from_zone: zone,
                            alt_kind: AltCastKind::Normal,
                            kicker_indices: SmallVec::new(),
                            is_kicked: false,
                            gift_to: Some(to.id),
                            fused: false,
                            cleaved: false,
                            spree_required: false,
                            optional_cost_indices: SmallVec::new(),
                            mana_cost_override: base_cost_override.clone(),
                            extra_costs: base_extra_costs.clone(),
                            permission_source: base_perm_source,
                            slot: base_slot,
                            flash: false,
                            any_mana: false,
                            exile_after: false,
                            enters_with: Vec::new(),
                            one_of: None,
                        },
                    );
                }
            }
            for (kw_name, kind) in [
                ("overload", AltCastKind::Overload),
                ("bestow", AltCastKind::Bestow),
                ("dash", AltCastKind::Dash),
                ("blitz", AltCastKind::Blitz),
                ("evoke", AltCastKind::Evoke),
                ("emerge", AltCastKind::Emerge),
                ("warp", AltCastKind::Warp),
                ("surge", AltCastKind::Surge),
                ("spectacle", AltCastKind::Spectacle),
                ("prowl", AltCastKind::Prowl),
                ("freerunning", AltCastKind::Freerunning),
                ("web-slinging", AltCastKind::WebSlinging),
            ] {
                let may = crate::prices::may_pay(state, player, zone, face, kind);
                if !may {
                    continue;
                }
                for kw in crate::given::keywords(state, cache, object, face, kw_name) {
                    push_opt(
                        &mut out,
                        CastOption {
                            option_id: 0,
                            face_idx: fopt.face_index,
                            from_zone: zone,
                            alt_kind: kind,
                            kicker_indices: SmallVec::new(),
                            is_kicked: false,
                            gift_to: None,
                            fused: false,
                            cleaved: kind == AltCastKind::Overload,
                            spree_required: false,
                            optional_cost_indices: SmallVec::new(),
                            mana_cost_override: kw.mana_price(),
                            extra_costs: kw.cost_defs.clone(),
                            permission_source: base_perm_source,
                            slot: base_slot,
                            flash: false,
                            any_mana: false,
                            exile_after: false,
                            enters_with: Vec::new(),
                            one_of: None,
                        },
                    );
                }
            }
        }
    }

    // 5. Foretell cast from Exile
    if zone == Zone::Exile
        && obj.owner == player
        && obj.flags.contains(ObjectFlags::FORETOLD)
        && !obj.flags.contains(ObjectFlags::ENTERED_THIS_TURN)
        && let Some(f0) = card.faces.first()
    {
        let innate_fk = find_keyword(f0, db, "foretell");
        let granted_fd_cost = rare
            .and_then(|r| r.face_down.as_deref())
            .filter(|fd| fd.kind == crate::state::FaceDownKind::Foretell)
            .and_then(|fd| fd.turn_up_mana_cost.as_ref());
        if innate_fk.is_some() || granted_fd_cost.is_some() {
            push_opt(
                &mut out,
                CastOption {
                    option_id: 0,
                    face_idx: 0,
                    from_zone: Zone::Exile,
                    alt_kind: AltCastKind::ForetellCast,
                    kicker_indices: SmallVec::new(),
                    is_kicked: false,
                    gift_to: None,
                    fused: false,
                    cleaved: false,
                    spree_required: false,
                    optional_cost_indices: SmallVec::new(),
                    mana_cost_override: innate_fk
                        .map_or_else(|| granted_fd_cost.cloned(), |fk| fk.mana_price()),
                    extra_costs: innate_fk.map(|fk| fk.cost_defs.clone()).unwrap_or_default(),
                    permission_source: None,
                    slot: None,
                    flash: false,
                    any_mana: false,
                    exile_after: false,
                    enters_with: Vec::new(),
                    one_of: None,
                },
            );
        }
    }

    // 5b. Plot cast from Exile (CR 702.170d)
    if zone == Zone::Exile
        && obj.owner == player
        && let Some(r) = rare
        && r.plotted_by == Some(player)
        && (r.plotted_turn.is_some_and(|t| state.turn_number() > t)
            || !obj.flags.contains(ObjectFlags::ENTERED_THIS_TURN))
        && let Some(f0) = card.faces.first()
        && !f0.characteristics.types.contains(CardTypeMask::LAND)
    {
        push_opt(
            &mut out,
            CastOption {
                option_id: 0,
                face_idx: 0,
                from_zone: Zone::Exile,
                alt_kind: AltCastKind::PlotCast,
                kicker_indices: SmallVec::new(),
                is_kicked: false,
                gift_to: None,
                fused: false,
                cleaved: false,
                spree_required: has_keyword(f0, db, "spree"),
                optional_cost_indices: SmallVec::new(),
                mana_cost_override: Some(ManaCost::default()),
                extra_costs: Vec::new(),
                permission_source: None,
                slot: None,
                flash: false,
                any_mana: false,
                exile_after: false,
                enters_with: Vec::new(),
                one_of: None,
            },
        );
    }

    // 6. Graveyard self-cast keywords (Flashback, Escape, Disturb, Encore, JumpStart, Harmonize)
    if zone == Zone::Graveyard
        && obj.owner == player
        && let Some(f0) = card.faces.first()
        && !f0.characteristics.types.contains(CardTypeMask::LAND)
    {
        for (kw_name, kind, target_face) in [
            ("flashback", AltCastKind::Flashback, 0u8),
            ("escape", AltCastKind::Escape, 0u8),
            ("encore", AltCastKind::Encore, 0u8),
            ("jump-start", AltCastKind::JumpStart, 0u8),
            ("harmonize", AltCastKind::Harmonize, 0u8),
            ("mayhem", AltCastKind::Mayhem, 0u8),
            ("retrace", AltCastKind::Retrace, 0u8),
        ] {
            if kind == AltCastKind::Mayhem && !crate::prices::discarded_now(state, object) {
                continue;
            }
            for kw in crate::given::keywords(state, cache, object, f0, kw_name) {
                // What these cost is on top of the mana cost (CR 702.81a, 702.133a).
                let on_top = matches!(kind, AltCastKind::JumpStart | AltCastKind::Retrace);
                let cost_override = if on_top {
                    Some(f0.characteristics.mana_cost.clone())
                } else {
                    kw.mana_price()
                };
                let mut extra_costs = kw.cost_defs.clone();
                if on_top {
                    let land = || magic_ir::CostObjectTarget::Filter {
                        filter: Box::new(magic_ir::ObjectFilter {
                            types_any: CardTypeMask::LAND,
                            ..Default::default()
                        }),
                    };
                    extra_costs.push(CostDef::Discard {
                        count: Box::new(magic_ir::Amount::Const { n: 1 }),
                        target: (kind == AltCastKind::Retrace).then(land),
                        random: false,
                        same_name_pair: false,
                        same_name_as_controlled: None,
                        different_names: false,
                    });
                }
                push_opt(
                    &mut out,
                    CastOption {
                        option_id: 0,
                        face_idx: target_face,
                        from_zone: Zone::Graveyard,
                        alt_kind: kind,
                        kicker_indices: SmallVec::new(),
                        is_kicked: false,
                        gift_to: None,
                        fused: false,
                        cleaved: false,
                        spree_required: false,
                        optional_cost_indices: SmallVec::new(),
                        mana_cost_override: cost_override,
                        extra_costs,
                        permission_source: None,
                        slot: None,
                        flash: false,
                        any_mana: false,
                        exile_after: false,
                        enters_with: Vec::new(),
                        one_of: None,
                    },
                );
            }
        }
        if let Some(dk) = find_keyword(f0, db, "disturb") {
            let target_face = if card.faces.len() > 1 { 1 } else { 0 };
            push_opt(
                &mut out,
                CastOption {
                    option_id: 0,
                    face_idx: target_face,
                    from_zone: Zone::Graveyard,
                    alt_kind: AltCastKind::Disturb,
                    kicker_indices: SmallVec::new(),
                    is_kicked: false,
                    gift_to: None,
                    fused: false,
                    cleaved: false,
                    spree_required: false,
                    optional_cost_indices: SmallVec::new(),
                    mana_cost_override: dk.mana_price(),
                    extra_costs: dk.cost_defs.clone(),
                    permission_source: None,
                    slot: None,
                    flash: false,
                    any_mana: false,
                    exile_after: false,
                    enters_with: Vec::new(),
                    one_of: None,
                },
            );
        }
    }

    // "You may cast it for its madness cost": that's one of the names a price goes by.
    if let Some(kind) = now.and_then(|now| now.cast_for) {
        for option in &mut out {
            if option.alt_kind == AltCastKind::Normal {
                option.alt_kind = kind;
            }
        }
    }

    // 7. "You may ... rather than pay this spell's mana cost": on the card itself, and what a
    // permanent allows for others.
    let from_others = cache
        .static_presence
        .contains(StaticPresenceFlags::ALT_CAST_PERMISSION);
    let on_itself = zone != Zone::Battlefield
        && card.faces.first().is_some_and(|f| {
            f.abilities.iter().any(|ab| {
                matches!(ab, AbilityDef::Static(st)
                if matches!(st.static_def.body, StaticBody::AltCastPermission {
                    affected: Affected::SelfObj,
                    ..
                }))
            })
        });
    if from_others || on_itself {
        let others = state
            .players()
            .iter()
            .flat_map(|p| p.battlefield.iter().chain(p.command.iter()).copied())
            .filter(|&id| from_others && id != object);
        {
            for perm_id in others.chain(on_itself.then_some(object)) {
                let Some(perm_obj) = state.object(perm_id) else {
                    continue;
                };
                if perm_obj.is_phased_out() {
                    continue;
                }
                let perm_ctrl = if perm_id == object {
                    player
                } else {
                    cache
                        .get(perm_id)
                        .map_or(perm_obj.controller, |e| e.controller)
                };
                let perm_ctx = EvalContext::for_source(perm_ctrl, perm_id)
                    .with_board(BoardView::Cached(cache));
                let abilities = active_abilities_with_card_for_object(state, perm_id, &perm_ctx);
                for ab in abilities {
                    if let AbilityDef::Static(st) = ab.ability
                        && let StaticBody::AltCastPermission {
                            mana_cost,
                            use_printed_mana_cost,
                            cost_defs,
                            affected,
                            allowed_zones,
                            during_your_turn_only,
                            any_player,
                            require_zone_permission,
                            once_each_turn,
                            grant_flash,
                            additional_only,
                            pay_life_equal_to_mv,
                            ..
                        } = &st.static_def.body
                    {
                        if !*any_player && perm_ctrl != player {
                            continue;
                        }
                        if *during_your_turn_only && state.active_player() != player {
                            continue;
                        }
                        let zm = if allowed_zones.is_empty() {
                            ZoneMask::HAND
                        } else {
                            *allowed_zones
                        };
                        if !zm.contains(ZoneMask::from_zone(zone)) {
                            continue;
                        }
                        if *require_zone_permission && zone != Zone::Hand && !base_zone_allowed {
                            continue;
                        }
                        if zone == Zone::Hand && obj.owner != player && !*any_player {
                            continue;
                        }
                        let slot = once_each_turn.then_some(Slot {
                            source: perm_id,
                            ability: ab.ability_index as u16,
                            of: CardTypeMask::empty(),
                        });
                        if slot.is_some_and(|slot| !free_slot(state, &slot)) {
                            continue;
                        }
                        // Nobody pays more for flash when it can be cast without.
                        if *grant_flash && *additional_only && sorcery_time(state, player) {
                            continue;
                        }
                        if let Some(cond) = st.static_def.condition.as_deref()
                            && !evaluate_condition(state, cond, &perm_ctx)
                        {
                            continue;
                        }
                        // Each half has a price of its own, and is or isn't what this is about.
                        for half in face_opts.iter().filter(|h| !h.is_aftermath) {
                            let Some(face) = card.faces.get(usize::from(half.face_index)) else {
                                continue;
                            };
                            if half.is_fuse && *additional_only {
                                continue;
                            }
                            let printed = &face.characteristics.mana_cost;
                            let ov = if *use_printed_mana_cost {
                                None
                            } else if *additional_only {
                                let mut both = printed.clone();
                                both.generic += mana_cost.generic;
                                both.pips.extend(mana_cost.pips.iter().copied());
                                (both != *printed).then_some(both)
                            } else {
                                Some(mana_cost.clone())
                            };
                            let mut extra_costs = cost_defs.clone();
                            if *pay_life_equal_to_mv {
                                let n = printed.mana_value() as i32;
                                extra_costs.push(CostDef::PayLife {
                                    amount: Box::new(magic_ir::Amount::Const { n }),
                                    half_life_rounded_up: false,
                                });
                            }
                            let option = CastOption {
                                option_id: 0,
                                face_idx: half.face_index,
                                from_zone: zone,
                                alt_kind: AltCastKind::ExternalPermission(out.len() as u16),
                                kicker_indices: SmallVec::new(),
                                is_kicked: false,
                                gift_to: None,
                                fused: half.is_fuse,
                                cleaved: false,
                                spree_required: false,
                                optional_cost_indices: SmallVec::new(),
                                mana_cost_override: ov,
                                extra_costs,
                                permission_source: Some(perm_id),
                                slot,
                                flash: *grant_flash,
                                any_mana: false,
                                exile_after: false,
                                enters_with: Vec::new(),
                                one_of: None,
                            };
                            let about_it = match affected {
                                Affected::SelfObj => perm_id == object,
                                Affected::AttachedTo => false,
                                Affected::Filter { filter } if face_opts.len() > 1 => {
                                    let then = crate::casting::as_the_spell(
                                        state, player, object, &option,
                                    );
                                    let then = then.as_ref().unwrap_or(state);
                                    matches_object_filter(then, object, filter, &perm_ctx)
                                }
                                Affected::Filter { filter } => {
                                    matches_object_filter(state, object, filter, &perm_ctx)
                                }
                            };
                            if about_it {
                                push_opt(&mut out, option);
                            }
                        }
                    }
                }
            }
        }
    }

    // What's paid on top is paid with any other price too (CR 118.9d).
    let another_price = |o: &&CastOption| {
        !o.is_kicked
            && matches!(
                o.alt_kind,
                AltCastKind::ExternalPermission(_)
                    | AltCastKind::Flashback
                    | AltCastKind::Escape
                    | AltCastKind::Harmonize
                    | AltCastKind::JumpStart
                    | AltCastKind::ForetellCast
                    | AltCastKind::PlotCast
                    | AltCastKind::Overload
                    | AltCastKind::Cleave
                    | AltCastKind::Bestow
                    | AltCastKind::Evoke
                    | AltCastKind::Emerge
                    | AltCastKind::Dash
                    | AltCastKind::Blitz
                    | AltCastKind::Warp
                    | AltCastKind::Surge
                    | AltCastKind::Spectacle
                    | AltCastKind::Prowl
                    | AltCastKind::Freerunning
                    | AltCastKind::WebSlinging
                    | AltCastKind::Mayhem
                    | AltCastKind::Retrace
            )
    };
    let with_a_price: Vec<CastOption> = out.iter().filter(another_price).cloned().collect();
    for option in with_a_price {
        let Some(face) = card.faces.get(usize::from(option.face_idx)) else {
            continue;
        };
        for kicker_indices in kicks(face, db) {
            let kicked = CastOption {
                kicker_indices,
                is_kicked: true,
                ..option.clone()
            };
            push_opt(&mut out, kicked);
        }
    }

    // "Madness—{2}{B}, Pay 8 life".
    for option in now.map_or(&mut [][..], |_| &mut out[..]) {
        let plus = now.map_or(&[][..], |now| &now.plus);
        option.extra_costs.extend(plus.iter().cloned());
    }
    // "By paying life equal to its mana value rather than paying its mana cost."
    let given = playable_exile.filter(|_| now.is_none());
    if now.is_some_and(|now| now.for_life) || given.is_some_and(|given| given.for_life) {
        for option in &mut out {
            let face = card.faces.get(usize::from(option.face_idx));
            let value = face.map_or(0, |f| f.characteristics.mana_cost.mana_value());
            option.extra_costs.push(CostDef::PayLife {
                amount: Box::new(magic_ir::Amount::Const { n: value as i32 }),
                half_life_rounded_up: false,
            });
        }
    }
    if let Some(more) = given.map(|given| given.costs_more).filter(|n| *n > 0) {
        let cost = ManaCost {
            generic: more.into(),
            ..ManaCost::default()
        };
        for option in &mut out {
            option.extra_costs.push(CostDef::Mana {
                cost: cost.clone(),
                x_spend_colors: magic_ir::ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
            });
        }
    }
    // "A permanent spell of each permanent type": as which one is up to the player.
    if let Some(slot) = base_slot.filter(|s| !s.of.is_empty()) {
        let same = |p: &&Permission| p.source == slot.source;
        let others = zone_perms.iter().filter(same).filter_map(|p| p.slot);
        let others: Vec<Slot> = others.filter(|s| *s != slot).collect();
        let by_it = |o: &&CastOption| o.slot == Some(slot);
        let by_it: Vec<CastOption> = out.iter().filter(by_it).cloned().collect();
        for option in others.iter().flat_map(|_| &by_it) {
            push_opt(&mut out, option.clone());
        }
        let from = out.len() - others.len() * by_it.len();
        for (k, option) in out[from..].iter_mut().enumerate() {
            option.slot = Some(others[k / by_it.len()]);
        }
    }
    let any_color = reused_zone_perms.is_some_and(|(any_color, _)| any_color);
    for option in &mut out {
        option.any_mana = now.is_some_and(|now| now.any_mana)
            || given.is_some_and(|g| g.any_mana)
            || option.permission_source.is_some() && any_color;
        let by = option.permission_source.and_then(|source| {
            let same = |p: &&Permission| p.source == source && p.slot == option.slot;
            zone_perms.iter().find(same)
        });
        option.exile_after =
            given.is_some_and(|g| g.exile_after) || by.is_some_and(|by| by.exile_after);
        option.enters_with = by.map_or(Vec::new(), |by| by.enters_with.clone());
        option.one_of = given.and_then(|g| g.one_of);
    }
    (out, reused_zone_perms)
}

fn sorcery_time(state: &GameState, player: PlayerId) -> bool {
    state.active_player() == player && is_main_phase(state.phase()) && state.stack().is_empty()
}

/// Builds a [`ManaSpendContext`] for casting `object` with `option`.
pub fn build_mana_spend_context(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    option: &CastOption,
) -> ManaSpendContext {
    build_mana_spend_context_cached(state, player, object, option, state.evaluate_board())
}

pub(crate) fn build_mana_spend_context_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    option: &CastOption,
    cache: &LayerCache,
) -> ManaSpendContext {
    let spend_any_color = matching_zone_play_permissions_cached(
        state,
        player,
        object,
        option.from_zone,
        false,
        cache,
    )
    .into_iter()
    .any(|p| p.any_color);
    build_mana_spend_context_with_any_color(state, player, object, option, spend_any_color)
}

fn build_mana_spend_context_with_any_color(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    option: &CastOption,
    spend_any_color: bool,
) -> ManaSpendContext {
    let is_commander = crate::commander::is_commander_object(state, object);
    let eff_def = state
        .rare(object)
        .and_then(|r| r.copiable.as_deref())
        .map_or_else(
            || state.object(object).map(|o| o.card_def),
            |c| Some(c.card_def),
        );
    let face = eff_def
        .and_then(|id| state.db().get(id))
        .and_then(|c| c.faces.get(usize::from(option.face_idx)));
    let base_cost = option
        .mana_cost_override
        .as_ref()
        .or_else(|| face.map(|f| &f.characteristics.mana_cost));
    let has_x_in_cost = base_cost.is_some_and(|mc| mc.x_count > 0);
    let (x_spend_colors, x_colored_only, x_max_one_per_color) = face
        .and_then(|f| {
            f.abilities.iter().find_map(|ab| match ab {
                AbilityDef::Static(st) => match st.static_def.body {
                    StaticBody::ManaSpendRestriction {
                        x_colors,
                        x_colored_only,
                        x_max_one_per_color,
                        ..
                    } => Some((x_colors, x_colored_only, x_max_one_per_color)),
                    _ => None,
                },
                _ => None,
            })
        })
        .unwrap_or((ColorMask::empty(), false, false));

    let source_restriction = face.and_then(|f| {
        f.abilities.iter().find_map(|ab| match ab {
            AbilityDef::Static(st) => match st.static_def.body {
                StaticBody::ManaSpendRestriction { source_kind, .. } => source_kind,
                _ => None,
            },
            _ => None,
        })
    });

    ManaSpendContext {
        player,
        kind: if option.alt_kind == AltCastKind::ForetellCast {
            ManaSpendContextKind::ForetellAction
        } else {
            ManaSpendContextKind::Spell
        },
        source_object: Some(object),
        face_idx: option.face_idx,
        from_zone: option.from_zone,
        is_commander,
        has_x_in_cost,
        is_fused: option.fused,
        is_prototyped: option.alt_kind == AltCastKind::Prototype,
        is_bestowed: option.alt_kind == AltCastKind::Bestow,
        is_face_down: matches!(
            option.alt_kind,
            AltCastKind::MorphFaceDown | AltCastKind::DisguiseFaceDown
        ),
        alt_cast_spend_any_color: spend_any_color || option.any_mana,
        mana_as_any_color_ability: false,
        x_spend_colors,
        x_colored_only,
        x_max_one_per_color,
        source_restriction,
    }
}

fn spell_has_flash_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    face: &FaceDef,
    types: CardTypeMask,
    zone_perm_grant_flash: bool,
    cache: &LayerCache,
) -> bool {
    if types.contains(CardTypeMask::INSTANT) {
        return true;
    }
    if has_keyword(face, state.db(), "flash") {
        return true;
    }
    if zone_perm_grant_flash {
        return true;
    }
    // "You may cast this spell as though it had flash if you control a Faerie".
    let own = EvalContext::for_source(player, object).with_board(BoardView::Cached(cache));
    let said = face.abilities.iter().any(|ab| {
        let AbilityDef::Static(st) = ab else {
            return false;
        };
        let itself = matches!(
            &st.static_def.body,
            StaticBody::RuleModifier {
                rule: RuleMod::CastAsThoughFlash {
                    self_only: true,
                    ..
                },
                ..
            }
        );
        let when = st.static_def.condition.as_deref();
        itself && when.is_none_or(|c| evaluate_condition(state, c, &own))
    });
    if said {
        return true;
    }
    if let Some(ep) = cache.player(player) {
        let p_ctx = EvalContext::new(player).with_board(BoardView::Cached(cache));
        let flash = |gets: &magic_ir::StaticBody| {
            matches!(gets, magic_ir::StaticBody::RuleModifier { rule, .. }
                if matches!(rule, RuleMod::CastAsThoughFlash { .. }))
        };
        let mut gets = ep.next_spell_gets(state, cache, object, player);
        if gets.any(|(gets, _)| flash(gets)) {
            return true;
        }
        for rm in &ep.active_rule_mods {
            if let RuleMod::CastAsThoughFlash {
                spells,
                self_only,
                first_matching_this_turn,
                ..
            } = &rm.rule
            {
                if *self_only && rm.source != Some(object) {
                    continue;
                }
                if *first_matching_this_turn
                    && state
                        .player(player)
                        .is_some_and(|p| p.spells_cast_this_turn > 0)
                {
                    continue;
                }
                if let Some(sf) = spells.as_deref()
                    && !matches_object_filter(state, object, sf, &p_ctx)
                {
                    continue;
                }
                return true;
            }
        }
    }
    false
}

#[allow(dead_code)]
fn spell_can_be_paid_cached(
    state: &GameState,
    player: PlayerId,
    breakdown: &EffectiveCostBreakdown,
    ctx: &ManaSpendContext,
    cache: &LayerCache,
) -> bool {
    spell_can_be_paid_with_x_cached(state, player, breakdown, ctx, None, cache)
}

pub(crate) fn spell_can_be_paid_with_x_cached(
    state: &GameState,
    player: PlayerId,
    breakdown: &EffectiveCostBreakdown,
    spend_ctx: &ManaSpendContext,
    x_value: Option<u32>,
    cache: &LayerCache,
) -> bool {
    let source = spend_ctx.source_object.unwrap_or(NONE_OBJECT_ID);
    let mut effective_spend_ctx = spend_ctx.clone();
    effective_spend_ctx.x_spend_colors |= breakdown.x_spend_colors;
    effective_spend_ctx.x_colored_only |= breakdown.x_colored_only;
    effective_spend_ctx.x_max_one_per_color |= breakdown.x_max_one_per_color;
    if breakdown.source_restriction.is_some() {
        effective_spend_ctx.source_restriction = breakdown.source_restriction;
    }
    effective_spend_ctx.has_x_in_cost = spend_ctx.has_x_in_cost
        || breakdown.base_mana.x_count > 0
        || breakdown.locked_mana.x_count > 0
        || breakdown.non_mana_costs.iter().any(cost_uses_x);
    let aids = CostAidCaps::from_breakdown(breakdown);
    let self_ctx = if source != NONE_OBJECT_ID {
        CostListSelfContext::for_spell_cast(effective_spend_ctx.from_zone)
    } else {
        CostListSelfContext::default()
    };
    can_pay_costs_and_mana_with_self_ctx_cached(
        state,
        player,
        source,
        &breakdown.locked_mana,
        &breakdown.non_mana_costs,
        &effective_spend_ctx,
        aids,
        x_value,
        self_ctx,
        cache,
    )
}

#[allow(clippy::too_many_arguments)]
fn spell_can_be_paid_for_modes_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    opt: &CastOption,
    spend_ctx: &ManaSpendContext,
    x_value: Option<u32>,
    chosen_modes: &[u16],
    cache: &LayerCache,
) -> bool {
    let Ok(breakdown) = compute_effective_spell_cost_with_modes_cached(
        state,
        player,
        object,
        opt,
        chosen_modes,
        x_value,
        &opt.optional_cost_indices,
        &[],
        cache,
    ) else {
        return false;
    };
    spell_can_be_paid_with_x_cached(state, player, &breakdown, spend_ctx, x_value, cache)
}

/// What it targets, for each mode it can have.
fn sets_of_targets(
    base: &[magic_ir::TargetSpec],
    modal: Option<&magic_ir::ModalDef>,
) -> Vec<Vec<magic_ir::TargetSpec>> {
    let Some(modal) = modal else {
        return vec![base.to_vec()];
    };
    let with = |mode: &magic_ir::ModalMode| base.iter().chain(&mode.targets).cloned().collect();
    modal.modes.iter().map(with).collect()
}

#[allow(clippy::too_many_arguments)]
fn spell_has_legal_targets_cached<F>(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    spell_ab: &magic_ir::SpellAbility,
    x_val: Option<u32>,
    eval_ctx: &EvalContext<'_>,
    cost_ok: F,
    cache: &LayerCache,
) -> bool
where
    F: FnMut(&[u16]) -> bool,
{
    let info = build_spell_target_source_info_cached(state, player, object, x_val, &[], cache);
    has_legal_modal_target_assignment_cached(
        state,
        &spell_ab.targets,
        spell_ab.modal.as_ref(),
        &info,
        eval_ctx,
        0,
        cost_ok,
        cache,
    )
}

/// Stack-only upper bound on a player's currently achievable mana + life-for-Phyrexian capacity,
/// used to fast-reject obviously unaffordable spells in [`collect_priority_actions`] without running `plan_auto_tap`.
struct PlayerManaUpperBound {
    pool_total: u32,
    pool_snow: u32,
    avail_colors: ColorMask,
    max_additional_mana: u32,
    max_additional_snow: u32,
    unbounded_mana: bool,
    any_color_rule_mod: bool,
    cant_pay_life: bool,
    life_available: u32,
}

impl PlayerManaUpperBound {
    fn from_state(
        state: &GameState,
        player: PlayerId,
        mana_cands: &[ManaAbilityCandidate],
        cache: &LayerCache,
    ) -> Self {
        let mut pool_total = 0u32;
        let mut pool_snow = 0u32;
        let mut avail_colors = ColorMask::empty();
        let mut life_available = 0u32;

        if let Some(p) = state.player(player) {
            for (i, &amt) in p.mana_pool.iter().enumerate() {
                if amt > 0 {
                    pool_total = pool_total.saturating_add(amt);
                    avail_colors |= ColorMask::from_mana_color(index_to_color(i));
                }
            }
            pool_snow = p.snow_mana_pool().iter().sum();
            for b in p.restricted_mana() {
                let mut bsum = 0u32;
                for (i, &amt) in b.colors.iter().enumerate() {
                    if amt > 0 {
                        bsum = bsum.saturating_add(amt);
                        avail_colors |= ColorMask::from_mana_color(index_to_color(i));
                    }
                }
                pool_total = pool_total.saturating_add(bsum);
                if b.is_snow {
                    pool_snow = pool_snow.saturating_add(bsum);
                }
            }
            life_available = p.life.max(0) as u32;
        }

        let mut max_additional_mana = 0u32;
        let mut max_additional_snow = 0u32;
        let mut unbounded_mana = false;
        let mut single_use_caps: SmallVec<[(ObjectId, u32, u32); 32]> = SmallVec::new();

        for cand in mana_cands {
            let fixed_sum: u32 = cand.produces_amounts.iter().sum();
            let bundle_max: u32 = cand
                .bundle_options
                .iter()
                .map(|b| u32::try_from(b.len()).unwrap_or(u32::MAX))
                .max()
                .unwrap_or(0);
            let cand_gain = fixed_sum
                .saturating_add(cand.max_any_color_amount)
                .saturating_add(bundle_max);
            let cand_snow_gain = if cand.is_snow_source { cand_gain } else { 0 };
            avail_colors |= cand.produces_colors;
            if cand.max_any_color_amount > 0 && cand.produces_colors.is_empty() {
                avail_colors |= ColorMask::C;
            }
            if cand.requires_tap || cand.requires_untap || cand.has_sacrifice_self {
                if let Some((_, max_tot, max_sn)) = single_use_caps
                    .iter_mut()
                    .find(|(oid, _, _)| *oid == cand.object)
                {
                    *max_tot = (*max_tot).max(cand_gain);
                    *max_sn = (*max_sn).max(cand_snow_gain);
                } else {
                    single_use_caps.push((cand.object, cand_gain, cand_snow_gain));
                }
            } else if cand_gain > 0 {
                unbounded_mana = true;
            }
        }
        for (_, max_tot, max_sn) in single_use_caps {
            max_additional_mana = max_additional_mana.saturating_add(max_tot);
            max_additional_snow = max_additional_snow.saturating_add(max_sn);
        }

        let mut any_color_rule_mod = false;
        let mut cant_pay_life = false;
        if let Some(ep) = cache.player(player) {
            if ep.life_cant_change {
                cant_pay_life = true;
            }
            for rm in &ep.active_rule_mods {
                match &rm.rule {
                    RuleMod::SpendManaAsAnyColor { abilities_only, .. } if !*abilities_only => {
                        any_color_rule_mod = true;
                    }
                    RuleMod::CantPayLifeOrSacrificeForCosts {
                        cant_pay_life: true,
                        ..
                    } => {
                        cant_pay_life = true;
                    }
                    _ => {}
                }
            }
        }

        Self {
            pool_total,
            pool_snow,
            avail_colors,
            max_additional_mana,
            max_additional_snow,
            unbounded_mana,
            any_color_rule_mod,
            cant_pay_life,
            life_available,
        }
    }

    fn can_possibly_pay(
        &self,
        breakdown: &EffectiveCostBreakdown,
        spend_ctx: &ManaSpendContext,
    ) -> bool {
        if self.unbounded_mana
            || breakdown.allows_convoke
            || breakdown.allows_improvise
            || breakdown.waterbend > 0
            || breakdown.allows_delve
            || breakdown.allows_emerge
            || breakdown.allows_harmonize
            || breakdown.defiler_phyrexian_available.is_some()
            || breakdown.commander_tax_as_life_available.is_some()
            || breakdown.locked_mana.x_count > 0
            || breakdown
                .non_mana_costs
                .iter()
                .any(|c| matches!(c, CostDef::Choice { .. } | CostDef::Mana { .. }))
        {
            return true;
        }

        let any_color = self.any_color_rule_mod || spend_ctx.alt_cast_spend_any_color;
        let mut snow_pips_count = 0u32;
        let mut phy_pips_count = 0u32;
        let mut non_phy_min_mana = 0u32;
        let mut phy_missing_color_count = 0u32;

        for &pip in &breakdown.locked_mana.pips {
            match pip {
                ManaPip::Unpayable => return false,
                ManaPip::Snow => {
                    snow_pips_count = snow_pips_count.saturating_add(1);
                    non_phy_min_mana = non_phy_min_mana.saturating_add(1);
                }
                ManaPip::Colored { color } => {
                    non_phy_min_mana = non_phy_min_mana.saturating_add(1);
                    if (!any_color || color == ManaColor::C)
                        && !self
                            .avail_colors
                            .contains(ColorMask::from_mana_color(color))
                    {
                        return false;
                    }
                }
                ManaPip::Hybrid { a, b } => {
                    non_phy_min_mana = non_phy_min_mana.saturating_add(1);
                    if !any_color
                        && !self.avail_colors.intersects(
                            ColorMask::from_mana_color(a) | ColorMask::from_mana_color(b),
                        )
                    {
                        return false;
                    }
                }
                ManaPip::ColorlessHybrid { color } => {
                    non_phy_min_mana = non_phy_min_mana.saturating_add(1);
                    if !any_color
                        && !self
                            .avail_colors
                            .intersects(ColorMask::C | ColorMask::from_mana_color(color))
                    {
                        return false;
                    }
                }
                ManaPip::TwoBrid { color } => {
                    if any_color
                        || self
                            .avail_colors
                            .contains(ColorMask::from_mana_color(color))
                    {
                        non_phy_min_mana = non_phy_min_mana.saturating_add(1);
                    } else {
                        non_phy_min_mana = non_phy_min_mana.saturating_add(2);
                    }
                }
                ManaPip::Phyrexian { color } => {
                    phy_pips_count = phy_pips_count.saturating_add(1);
                    if (!any_color || color == ManaColor::C)
                        && !self
                            .avail_colors
                            .contains(ColorMask::from_mana_color(color))
                    {
                        phy_missing_color_count = phy_missing_color_count.saturating_add(1);
                    }
                }
                ManaPip::HybridPhyrexian { a, b } => {
                    phy_pips_count = phy_pips_count.saturating_add(1);
                    if !any_color
                        && !self.avail_colors.intersects(
                            ColorMask::from_mana_color(a) | ColorMask::from_mana_color(b),
                        )
                    {
                        phy_missing_color_count = phy_missing_color_count.saturating_add(1);
                    }
                }
            }
        }

        let max_snow = self.pool_snow.saturating_add(self.max_additional_snow);
        if max_snow < snow_pips_count {
            return false;
        }

        let max_life_payments = if self.cant_pay_life {
            0
        } else {
            self.life_available / 2
        };
        if phy_missing_color_count > max_life_payments {
            return false;
        }

        let min_mana_needed = breakdown
            .locked_mana
            .generic
            .saturating_add(non_phy_min_mana)
            .saturating_add(phy_pips_count.saturating_sub(max_life_payments));
        let max_possible_mana = self.pool_total.saturating_add(self.max_additional_mana);
        max_possible_mana >= min_mana_needed
    }
}

/// Validates whether `player` can begin casting `object` using `option_id` right now.
pub fn can_cast_spell_option(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    option_id: u16,
) -> Option<CastOption> {
    can_cast_spell_option_cached(state, player, object, option_id, state.evaluate_board())
}

pub(crate) fn can_cast_spell_option_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    option_id: u16,
    cache: &LayerCache,
) -> Option<CastOption> {
    let p_state = state.player(player)?;
    if p_state.lost {
        return None;
    }
    let (options, reused_zone_perms) =
        enumerate_cast_options_with_perms_cached(state, player, object, cache);
    let opt = options.into_iter().find(|o| o.option_id == option_id)?;
    can_cast_spell_option_with_bound(state, player, object, opt, reused_zone_perms, None, cache)
}

#[cfg_attr(not(test), allow(dead_code))]
fn can_cast_spell_option_with(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    opt: CastOption,
    cache: &LayerCache,
) -> Option<CastOption> {
    can_cast_spell_option_with_bound(state, player, object, opt, None, None, cache)
}

fn can_cast_spell_option_with_bound(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    opt: CastOption,
    reused_zone_perms: Option<(bool, bool)>,
    mana_bound: Option<&PlayerManaUpperBound>,
    cache: &LayerCache,
) -> Option<CastOption> {
    let can = |opt: &CastOption| {
        let opt = opt.clone();
        can_cast_as_it_is(
            state,
            player,
            object,
            opt,
            reused_zone_perms,
            mana_bound,
            cache,
        )
    };
    if let Some(ok) = can(&opt) {
        return Some(ok);
    }
    // "You may sacrifice any number of creatures. Costs {2} less for each": with some it may do.
    let index = crate::costs::pays_any_number(state, object, &opt)?;
    let most = crate::casting::at_most_of_anything(state, player);
    let with = |n: u16| CastOption {
        optional_cost_indices: (0..n).map(|_| index).collect(),
        ..opt.clone()
    };
    (1..=most).any(|n| can(&with(n)).is_some()).then_some(opt)
}

fn can_cast_as_it_is(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    opt: CastOption,
    reused_zone_perms: Option<(bool, bool)>,
    mana_bound: Option<&PlayerManaUpperBound>,
    cache: &LayerCache,
) -> Option<CastOption> {
    let p_state = state.player(player)?;
    if p_state.lost {
        return None;
    }

    let as_spell = crate::casting::as_the_spell(state, player, object, &opt);
    let state = as_spell.as_ref().unwrap_or(state);
    let obj = state.object(object)?;
    let eff_def = state
        .rare(object)
        .and_then(|r| r.copiable.as_deref())
        .map_or(obj.card_def, |c| c.card_def);
    let card = state.db().get(eff_def)?;
    let face = card.faces.get(usize::from(opt.face_idx))?;
    let face: &FaceDef = if obj.is_face_down() { &NO_TEXT } else { face };

    if crate::suspend::split_second(state, cache) {
        return None;
    }
    let ep = cache.player(player);

    // Player rule-mod cast restrictions
    if let Some(ep) = ep {
        if ep.one_spell_per_turn && p_state.spells_cast_this_turn >= 1 {
            return None;
        }
        if ep.cast_only_from_hand && opt.from_zone != Zone::Hand {
            return None;
        }
        if ep.cast_only_during_own_turn && state.active_player() != player {
            return None;
        }
        if ep.cant_cast_during_combat && is_combat_phase(state.phase()) {
            return None;
        }
        let p_ctx = EvalContext::new(player).with_board(BoardView::Cached(cache));
        for rm in &ep.active_rule_mods {
            match &rm.rule {
                RuleMod::FilteredSpellCapPerTurn { filter, max } => {
                    if filter.is_none() && p_state.spells_cast_this_turn >= u32::from(*max) {
                        return None;
                    }
                }
                RuleMod::CantCastChosenName => {
                    if rm
                        .chosen_card_name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&face.name))
                    {
                        return None;
                    }
                }
                RuleMod::CantCastSameNameAsLinkedExile => {
                    if rm
                        .linked_exile_names
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(&face.name))
                    {
                        return None;
                    }
                }
                RuleMod::CantCastMatchingSpells { filter, from_zones } => {
                    let from = ZoneMask::from_zone(opt.from_zone);
                    // "Spells of the chosen type": what that is, its source knows.
                    let ctx = EvalContext {
                        source: rm.source,
                        ..p_ctx
                    };
                    let is =
                        |f: &magic_ir::ObjectFilter| matches_object_filter(state, object, f, &ctx);
                    if (from_zones.is_empty() || from_zones.contains(from))
                        && filter.as_deref().is_none_or(is)
                    {
                        return None;
                    }
                }
                _ => {}
            }
        }
    }

    let (zone_perm_spend_any_color, zone_perm_grant_flash) =
        if let Some((any_color, grant_flash)) = reused_zone_perms {
            (any_color, grant_flash)
        } else {
            let zone_perms = matching_zone_play_permissions_cached(
                state,
                player,
                object,
                opt.from_zone,
                false,
                cache,
            );
            let mut any_color_acc = false;
            let mut grant_flash_acc = false;
            for by in &zone_perms {
                any_color_acc |= by.any_color;
                grant_flash_acc |= by.flash;
            }
            (any_color_acc, grant_flash_acc)
        };

    // Timing check
    let mut face_opts = face_opts_for_object(state, object).unwrap_or_default();
    face_opts.zone = Zone::Stack;
    face_opts.face_index = opt.face_idx;
    face_opts.fused = opt.fused;
    face_opts.cleaved = opt.cleaved;
    face_opts.gift_promised = opt.gift_to.is_some();
    face_opts.prototyped = opt.alt_kind == AltCastKind::Prototype;
    face_opts.bestowed = opt.alt_kind == AltCastKind::Bestow;
    let resolved = resolve_object_faces(state.db(), eff_def, &face_opts)?;
    let has_flash = spell_has_flash_cached(
        state,
        player,
        object,
        face,
        resolved.types,
        zone_perm_grant_flash || opt.flash,
        cache,
    );
    let sorcery_only =
        opt.alt_kind == AltCastKind::PlotCast || ep.is_some_and(|e| e.cast_only_sorcery_speed);
    let now = crate::effects::cast_now::allowed(state, player, object).is_some();
    if (sorcery_only || !has_flash)
        && !now
        && (!is_main_phase(state.phase())
            || state.active_player() != player
            || !state.stack().is_empty())
    {
        return None;
    }

    // SpellAbility restrictions & conditions
    let spell_ab = match opt.fused {
        true => face.fused_spell_spec.as_deref(),
        false => face_spell_ability(face, opt.cleaved, opt.gift_to.is_some()),
    };
    let eval_ctx = EvalContext::for_source(player, object).with_board(BoardView::Cached(cache));
    if let Some(sa) = spell_ab {
        for r in &sa.cast_restrictions {
            if !spell_cast_restriction_holds(state, player, *r) {
                return None;
            }
        }
        if let Some(cond) = sa.cast_condition.as_deref()
            && !evaluate_condition(state, cond, &eval_ctx)
        {
            return None;
        }
    }
    for ab in &face.abilities {
        if let AbilityDef::Static(st) = ab
            && let StaticBody::SelfCastRestriction {
                restrictions,
                cast_condition,
                ..
            } = &st.static_def.body
        {
            for r in restrictions {
                if !spell_cast_restriction_holds(state, player, *r) {
                    return None;
                }
            }
            if let Some(cond) = cast_condition.as_deref()
                && !evaluate_condition(state, cond, &eval_ctx)
            {
                return None;
            }
        }
    }

    let x_cant_be_zero = spell_ab.is_some_and(|s| s.x_cant_be_zero)
        || face.abilities.iter().any(|ab| {
            matches!(
                ab,
                AbilityDef::Static(st)
                    if matches!(
                        st.static_def.body,
                        StaticBody::SelfCastRestriction { x_cant_be_zero: true, .. }
                    )
            )
        });
    let base_breakdown = compute_effective_spell_cost_with_modes_cached(
        state,
        player,
        object,
        &opt,
        &[],
        None,
        &opt.optional_cost_indices,
        &[],
        cache,
    )
    .ok()?;
    if base_breakdown.base_mana.x_count > 0
        && base_breakdown.locked_mana.x_count == 0
        && x_cant_be_zero
    {
        return None;
    }
    let has_x = base_breakdown.locked_mana.x_count > 0
        || base_breakdown.non_mana_costs.iter().any(cost_uses_x);
    let min_x = if has_x {
        Some(if x_cant_be_zero { 1 } else { 0 })
    } else {
        None
    };

    let mut spend_ctx = build_mana_spend_context_with_any_color(
        state,
        player,
        object,
        &opt,
        zone_perm_spend_any_color,
    );
    spend_ctx.has_x_in_cost = has_x;

    let by_targets = crate::aimed::asked_about(state, object, cache);
    if let Some(bound) = mana_bound
        && !by_targets
        && !bound.can_possibly_pay(&base_breakdown, &spend_ctx)
    {
        return None;
    }

    let enchants = match opt.alt_kind {
        AltCastKind::Bestow => Some(bestow_target_spec()),
        AltCastKind::MorphFaceDown | AltCastKind::DisguiseFaceDown => None,
        _ => aura_target_spec(state.db(), eff_def, opt.face_idx),
    };
    let spell_ok_at_x = |x_val: Option<u32>| -> bool {
        if let Some(spec) = &enchants {
            let info =
                build_spell_target_source_info_cached(state, player, object, x_val, &[], cache);
            if !has_legal_target_assignment_cached(state, std::slice::from_ref(spec), &info, cache)
            {
                return false;
            }
        }
        let can_pay = if by_targets {
            let ways = match (&enchants, spell_ab) {
                (Some(spec), _) => vec![vec![spec.clone()]],
                (None, Some(sa)) => sets_of_targets(&sa.targets, sa.modal.as_ref()),
                (None, None) => vec![Vec::new()],
            };
            let info =
                build_spell_target_source_info_cached(state, player, object, x_val, &[], cache);
            let cost = |targets: &[TargetRef]| {
                compute_effective_spell_cost_with_modes_cached(
                    state,
                    player,
                    object,
                    &opt,
                    &[],
                    x_val,
                    &opt.optional_cost_indices,
                    targets,
                    cache,
                )
                .ok()
            };
            let price = |targets: &[TargetRef]| Some(crate::aimed::price(&cost(targets)?));
            ways.iter().any(|specs| {
                let targets = crate::aimed::cheapest(state, specs, &info, &[], 0, cache, &price);
                cost(&targets).is_some_and(|cost| {
                    spell_can_be_paid_with_x_cached(state, player, &cost, &spend_ctx, x_val, cache)
                })
            })
        } else if x_val.is_none() {
            spell_can_be_paid_with_x_cached(state, player, &base_breakdown, &spend_ctx, None, cache)
        } else {
            spell_can_be_paid_for_modes_cached(
                state,
                player,
                object,
                &opt,
                &spend_ctx,
                x_val,
                &[],
                cache,
            )
        };
        if !can_pay {
            return false;
        }
        if let Some(sa) = spell_ab {
            let mut tgt_eval_ctx = eval_ctx;
            tgt_eval_ctx.x_value = x_val;
            let mode_dependent_cost = sa.modal.as_ref().is_some_and(|m| {
                !m.per_mode_costs.is_empty() || has_keyword(face, state.db(), "escalate")
            });
            let targets_ok = if mode_dependent_cost {
                spell_has_legal_targets_cached(
                    state,
                    player,
                    object,
                    sa,
                    x_val,
                    &tgt_eval_ctx,
                    |modes| {
                        if modes.is_empty() && x_val.is_none() {
                            true
                        } else {
                            spell_can_be_paid_for_modes_cached(
                                state, player, object, &opt, &spend_ctx, x_val, modes, cache,
                            )
                        }
                    },
                    cache,
                )
            } else {
                spell_has_legal_targets_cached(
                    state,
                    player,
                    object,
                    sa,
                    x_val,
                    &tgt_eval_ctx,
                    |_| true,
                    cache,
                )
            };
            if !targets_ok {
                return false;
            }
        }
        true
    };

    if spell_ok_at_x(min_x) {
        return Some(opt);
    }
    if min_x == Some(0) {
        let max_scan = max_x_for_cost_list_with_ctx_cached(
            state,
            player,
            object,
            &base_breakdown.non_mana_costs,
            CostListSelfContext::for_spell_cast(opt.from_zone),
            cache,
        )
        .clamp(0, 16) as u32;
        for x in 1..=max_scan {
            if spell_ok_at_x(Some(x)) {
                return Some(opt);
            }
        }
    }

    None
}

/// Enumerates all active non-mana activated abilities on `object` using the shared
/// `ability_index` numbering (`0..primary_len`, Mutate `primary_len..innate_total_len`, Layer 6 `innate_total_len..`).
pub fn resolve_activated_abilities<'a>(
    state: &'a GameState,
    object: ObjectId,
) -> Vec<ResolvedActivatedAbility<'a>> {
    resolve_activated_abilities_cached(state, object, state.evaluate_board())
}

pub(crate) fn resolve_activated_abilities_cached<'a>(
    state: &'a GameState,
    object: ObjectId,
    cache: &'a LayerCache,
) -> Vec<ResolvedActivatedAbility<'a>> {
    let mut out = Vec::new();
    let Some(obj) = state.object(object) else {
        return out;
    };
    let Some(opts) = face_opts_for_object(state, object) else {
        return out;
    };
    let eval = cache.get(object);
    let extras = cache.extra(object);
    let ctrl = eval.map_or(obj.controller, |e| e.controller);
    let ctx = EvalContext::for_source(ctrl, object).with_board(BoardView::Cached(cache));

    let innate_removed = extras.is_some_and(|e| e.innate_abilities_removed)
        || eval.is_some_and(|e| e.lost_all_abilities);

    let mut innate_total_len: usize = 0;
    let mut primary_face_offsets: SmallVec<[(u8, usize); 2]> = SmallVec::new();
    let mut component_offsets: SmallVec<[(u8, usize); 4]> = SmallVec::new();

    if !opts.is_face_down
        && let Some(view) = resolve_object_faces(state.db(), obj.card_def, &opts)
    {
        let base_id = opts.copiable_state.map_or(obj.card_def, |c| c.card_def);
        if let Some(card) = state.db().get(base_id) {
            for &fi in &view.active_face_indices {
                primary_face_offsets.push((fi, innate_total_len));
                if let Some(face) = card.faces.get(fi as usize) {
                    innate_total_len = innate_total_len.saturating_add(face.abilities.len());
                }
            }
        }
        if !opts.merged_components.is_empty() {
            for (idx_offset, comp) in opts.merged_components.iter().skip(1).enumerate() {
                if comp.is_token {
                    continue;
                }
                let comp_idx = u8::try_from(idx_offset + 1).unwrap_or(u8::MAX);
                component_offsets.push((comp_idx, innate_total_len));
                if let Some(mc_card) = state.db().get(comp.card_def)
                    && let Some(mc_face) = mc_card.faces.first()
                {
                    innate_total_len = innate_total_len.saturating_add(mc_face.abilities.len());
                }
            }
        } else if let Some(copiable) = opts.copiable_state
            && copiable.merged_components.len() > 1
        {
            for (idx_offset, &cid) in copiable.merged_components.iter().skip(1).enumerate() {
                let comp_idx = u8::try_from(idx_offset + 1).unwrap_or(u8::MAX);
                component_offsets.push((comp_idx, innate_total_len));
                if let Some(mc_card) = state.db().get(cid)
                    && let Some(mc_face) = mc_card.faces.first()
                {
                    innate_total_len = innate_total_len.saturating_add(mc_face.abilities.len());
                }
            }
        }

        if !innate_removed {
            let innate_abilities: Vec<ActiveAbilityWithCardRef<'a>> =
                active_abilities_with_card_for_object(state, object, &ctx);
            for ab_ref in innate_abilities {
                let base_offset = if ab_ref.component_index == 0 {
                    primary_face_offsets
                        .iter()
                        .find(|(fi, _)| *fi == ab_ref.face_index)
                        .map_or(0, |(_, off)| *off)
                } else {
                    component_offsets
                        .iter()
                        .find(|(ci, _)| *ci == ab_ref.component_index)
                        .map_or(0, |(_, off)| *off)
                };
                let shared_idx = base_offset.saturating_add(ab_ref.ability_index);
                let Ok(ability_index) = u16::try_from(shared_idx) else {
                    continue;
                };
                let ability = match ab_ref.ability {
                    AbilityDef::Activated(act) => {
                        if act.is_mana || act.timing == Timing::Mana {
                            continue;
                        }
                        Cow::Borrowed(act)
                    }
                    AbilityDef::Keyword(kw_ab) => {
                        let Some(synth) =
                            synthesize_keyword_activated_ability(state.db(), kw_ab, shared_idx)
                        else {
                            continue;
                        };
                        Cow::Owned(synth)
                    }
                    _ => continue,
                };
                out.push(ResolvedActivatedAbility {
                    given_by: None,
                    ability_index,
                    ability,
                    source_card_def: ab_ref.card_def,
                    face_index: ab_ref.face_index,
                    mana_as_any_color: false,
                    grant_once_each_turn: false,
                });
            }
        }
    }

    if crate::given::could_be(state, cache, object) {
        out.extend(crate::given::abilities(state, cache, object));
    }

    if let Some(extras) = extras {
        for (gi, granted) in extras.granted_abilities.iter().enumerate() {
            let shared_idx = innate_total_len.saturating_add(gi);
            let Ok(ability_index) = u16::try_from(shared_idx) else {
                continue;
            };
            match granted {
                GrantedAbilityEntry::CardAbility {
                    card_def,
                    face_index,
                    ability_index: src_idx,
                    is_mana,
                    mana_as_any_color,
                    once_each_turn,
                    ..
                } => {
                    if *is_mana {
                        continue;
                    }
                    if let Some(card) = state.db().get(*card_def)
                        && let Some(face) = card.faces.get(usize::from(*face_index))
                        && let Some(ab) = face.abilities.get(*src_idx)
                    {
                        let ability = match ab {
                            AbilityDef::Activated(act) => {
                                if act.is_mana || act.timing == Timing::Mana {
                                    continue;
                                }
                                Cow::Borrowed(act)
                            }
                            AbilityDef::Keyword(kw_ab) => {
                                let Some(synth) = synthesize_keyword_activated_ability(
                                    state.db(),
                                    kw_ab,
                                    *src_idx,
                                ) else {
                                    continue;
                                };
                                Cow::Owned(synth)
                            }
                            _ => continue,
                        };
                        out.push(ResolvedActivatedAbility {
                            given_by: None,
                            ability_index,
                            ability,
                            source_card_def: *card_def,
                            face_index: *face_index,
                            mana_as_any_color: *mana_as_any_color,
                            grant_once_each_turn: *once_each_turn,
                        });
                    }
                }
                GrantedAbilityEntry::Inline {
                    ability,
                    is_mana,
                    grant_source,
                    grant_card_def,
                    source_face_index,
                    ..
                } => {
                    if *is_mana {
                        continue;
                    }
                    let resolved = match ability.as_ref() {
                        AbilityDef::Activated(act) => {
                            if act.is_mana || act.timing == Timing::Mana {
                                continue;
                            }
                            Cow::Borrowed(act)
                        }
                        AbilityDef::Keyword(kw_ab) => {
                            let Some(synth) =
                                synthesize_keyword_activated_ability(state.db(), kw_ab, gi)
                            else {
                                continue;
                            };
                            Cow::Owned(synth)
                        }
                        _ => continue,
                    };
                    out.push(ResolvedActivatedAbility {
                        given_by: *grant_source,
                        ability_index,
                        ability: resolved,
                        source_card_def: grant_card_def.unwrap_or(obj.card_def),
                        face_index: *source_face_index,
                        mana_as_any_color: false,
                        grant_once_each_turn: false,
                    });
                }
                GrantedAbilityEntry::IntrinsicBasicMana { .. }
                | GrantedAbilityEntry::DynamicWard { .. } => {}
            }
        }
    }

    out
}

fn permanent_cant_activate_non_mana_cached(
    state: &GameState,
    target: ObjectId,
    cache: &LayerCache,
) -> bool {
    if !cache
        .static_presence
        .contains(StaticPresenceFlags::CANT_ACTIVATE_ABILITIES)
        && !state
            .players()
            .iter()
            .any(|p| p.lost && !p.battlefield.is_empty())
    {
        return false;
    }
    for p in state.players() {
        for &perm_id in &p.battlefield {
            let Some(perm_obj) = state.object(perm_id) else {
                continue;
            };
            if perm_obj.is_phased_out() {
                continue;
            }
            let perm_ctrl = cache
                .get(perm_id)
                .map_or(perm_obj.controller, |e| e.controller);
            let ctx =
                EvalContext::for_source(perm_ctrl, perm_id).with_board(BoardView::Cached(cache));
            let own = active_abilities_with_card_for_object(state, perm_id, &ctx).into_iter();
            let own = own.filter_map(|ab| match ab.ability {
                AbilityDef::Static(st) => Some(&st.static_def),
                _ => None,
            });
            for st in own.chain(crate::observe::given_statics(state, perm_id, cache)) {
                if let StaticBody::CantActivateAbilities { affected, .. } = &st.body {
                    if let Some(cond) = st.condition.as_deref()
                        && !evaluate_condition(state, cond, &ctx)
                    {
                        continue;
                    }
                    let matches = match affected {
                        Affected::SelfObj => perm_id == target,
                        Affected::AttachedTo => perm_obj.attached_to == Some(target),
                        Affected::Filter { filter } => {
                            matches_object_filter(state, target, filter, &ctx)
                        }
                    };
                    if matches {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn has_haste_or_activate_as_haste_cached(
    state: &GameState,
    object: ObjectId,
    cache: &LayerCache,
) -> bool {
    if let Some(eval) = cache.get(object)
        && eval.keywords.iter().any(|&kw| {
            state
                .db()
                .keyword_name(kw)
                .is_some_and(|n| n.eq_ignore_ascii_case("haste"))
        })
    {
        return true;
    }
    if !cache
        .static_presence
        .contains(StaticPresenceFlags::ACTIVATE_AS_THOUGH_HASTE)
        && !state
            .players()
            .iter()
            .any(|p| p.lost && !p.battlefield.is_empty())
    {
        return false;
    }
    for p in state.players() {
        for &perm_id in &p.battlefield {
            let Some(perm_obj) = state.object(perm_id) else {
                continue;
            };
            if perm_obj.is_phased_out() {
                continue;
            }
            let ctrl = cache
                .get(perm_id)
                .map_or(perm_obj.controller, |e| e.controller);
            let ctx = EvalContext::for_source(ctrl, perm_id).with_board(BoardView::Cached(cache));
            for ab in active_abilities_with_card_for_object(state, perm_id, &ctx) {
                if let AbilityDef::Static(st) = ab.ability
                    && let StaticBody::ActivateAsThoughHaste { filter } = &st.static_def.body
                    && matches_object_filter(state, object, filter, &ctx)
                {
                    return true;
                }
            }
        }
    }
    false
}

pub fn can_activate_ability<'a>(
    state: &'a GameState,
    player: PlayerId,
    object: ObjectId,
    ability_index: u16,
) -> Option<ResolvedActivatedAbility<'a>> {
    can_activate_ability_cached(state, player, object, ability_index, state.evaluate_board())
}

pub(crate) fn can_activate_ability_cached<'a>(
    state: &'a GameState,
    player: PlayerId,
    object: ObjectId,
    ability_index: u16,
    cache: &'a LayerCache,
) -> Option<ResolvedActivatedAbility<'a>> {
    let p_state = state.player(player)?;
    if p_state.lost {
        return None;
    }
    let obj = state.object(object)?;
    if obj.zone == Zone::Battlefield && obj.is_phased_out() {
        return None;
    }
    let resolved_list = resolve_activated_abilities_cached(state, object, cache);
    let res = resolved_list
        .into_iter()
        .find(|r| r.ability_index == ability_index)?;
    let act = res.ability.as_ref();

    let zones = if act.activation_zones.is_empty() {
        ZoneMask::BATTLEFIELD
    } else {
        act.activation_zones
    };
    if !zones.contains(ZoneMask::from_zone(obj.zone)) {
        return None;
    }

    let eff_ctrl = cache.get(object).map_or(obj.controller, |e| e.controller);
    let who = act.activator_who.unwrap_or(magic_ir::ActivatorWho::You);
    match who {
        magic_ir::ActivatorWho::You => {
            if eff_ctrl != player {
                return None;
            }
        }
        magic_ir::ActivatorWho::Opponent => {
            if eff_ctrl == player {
                return None;
            }
        }
        magic_ir::ActivatorWho::Any => {}
    }

    if !act.is_mana && act.timing != Timing::Mana && crate::suspend::split_second(state, cache) {
        return None;
    }

    let only_mana = |ep: &crate::layers::predicates::EvaluatedPlayerState| {
        let mut rules = ep.active_rule_mods.iter();
        rules.any(|rm| rm.rule == RuleMod::OnlyManaAbilities)
    };
    if !act.is_mana && act.timing != Timing::Mana && cache.player(player).is_some_and(only_mana) {
        return None;
    }

    if cache
        .player(player)
        .is_some_and(|ep| ep.activate_only_during_own_turn)
        && state.active_player() != player
    {
        return None;
    }

    if obj.zone == Zone::Battlefield
        && permanent_cant_activate_non_mana_cached(state, object, cache)
    {
        return None;
    }

    let is_loyalty = act
        .cost
        .iter()
        .any(|c| matches!(c, CostDef::Loyalty { .. }));
    if (is_loyalty || act.timing == Timing::Sorcery)
        && (!is_main_phase(state.phase())
            || state.active_player() != player
            || !state.stack().is_empty())
    {
        return None;
    }
    if is_loyalty && state.rare(object).is_some_and(|r| r.used_loyalty_this_turn) {
        return None;
    }

    if res.grant_once_each_turn
        && !activation_restriction_holds(
            state,
            player,
            object,
            ability_index,
            ActivationRestriction::OnceEachTurn,
        )
    {
        return None;
    }
    for r in &act.activation_restrictions {
        if !activation_restriction_holds(state, player, object, ability_index, *r) {
            return None;
        }
    }

    let ctx = EvalContext::for_source(player, object).with_board(BoardView::Cached(cache));
    if let Some(cond) = act.activation_condition.as_deref()
        && !evaluate_condition(state, cond, &ctx)
    {
        return None;
    }

    // Tap/Untap self + summoning sickness
    let is_creature = cache
        .get(object)
        .is_some_and(|e| e.types.contains(CardTypeMask::CREATURE));
    let sick = is_creature
        && obj.flags.contains(ObjectFlags::SUMMONING_SICK)
        && !has_haste_or_activate_as_haste_cached(state, object, cache);
    for c in &act.cost {
        match c {
            CostDef::TapSelf => {
                if obj.zone != Zone::Battlefield || obj.flags.contains(ObjectFlags::TAPPED) || sick
                {
                    return None;
                }
            }
            CostDef::UntapSelf { via_symbol } => {
                if obj.zone != Zone::Battlefield
                    || !obj.flags.contains(ObjectFlags::TAPPED)
                    || (*via_symbol && sick)
                {
                    return None;
                }
            }
            CostDef::Loyalty { delta, is_x, sign } => {
                // CR 306.5b: what's on it now. What's printed is only what it comes with.
                let loyalty = state.db().counter_id("loyalty");
                let current_loyalty =
                    loyalty.map_or(0, |kind| state.counter_count(object, kind) as i32);
                if matches!(sign, Some(LoyaltySign::Minus)) && !*is_x && *delta > current_loyalty {
                    return None;
                }
                if *delta < 0 && (-*delta) > current_loyalty {
                    return None;
                }
            }
            _ => {}
        }
    }

    let base_breakdown = compute_effective_ability_cost_cached(
        state,
        player,
        object,
        ability_index,
        None,
        &[],
        cache,
    )
    .ok()?;
    let has_x = base_breakdown.locked_mana.x_count > 0
        || base_breakdown.non_mana_costs.iter().any(cost_uses_x)
        || act.cost.iter().any(cost_uses_x);
    if base_breakdown.base_mana.x_count > 0
        && base_breakdown.locked_mana.x_count == 0
        && act.x_cant_be_zero
    {
        return None;
    }
    let min_x = if has_x {
        Some(if act.x_cant_be_zero { 1 } else { 0 })
    } else {
        None
    };

    let res_face_idx = res.face_index;
    let res_mana_as_any_color = res.mana_as_any_color;
    let is_commander = crate::commander::is_commander_object(state, object);

    let taken = act.modal.as_ref().map_or(0, |modal| {
        let which = crate::remembers::Which::Activated(usize::from(ability_index));
        crate::remembers::taken(state, modal, object, &which)
    });
    let by_targets = crate::aimed::asked_about(state, object, cache);
    let ability_ok_at_x = |x_val: Option<u32>| -> bool {
        let tgt_info = build_ability_target_source_info_cached(
            state,
            player,
            object,
            None,
            x_val,
            &[],
            &[],
            cache,
        );
        let mut tgt_eval_ctx =
            EvalContext::for_source(player, object).with_board(BoardView::Cached(cache));
        tgt_eval_ctx.x_value = x_val;
        if !has_legal_modal_target_assignment_cached(
            state,
            &act.targets,
            act.modal.as_ref(),
            &tgt_info,
            &tgt_eval_ctx,
            taken,
            |_| true,
            cache,
        ) {
            return false;
        }
        let cost = |targets: &[TargetRef]| {
            compute_effective_ability_cost_cached(
                state,
                player,
                object,
                ability_index,
                x_val,
                targets,
                cache,
            )
            .ok()
        };
        let price = |targets: &[TargetRef]| Some(crate::aimed::price(&cost(targets)?));
        let ways = by_targets.then(|| sets_of_targets(&act.targets, act.modal.as_ref()));
        let cheapest = ways
            .into_iter()
            .flatten()
            .map(|specs| crate::aimed::cheapest(state, &specs, &tgt_info, &[], 0, cache, &price));
        let targets = cheapest.min_by_key(|t| price(t).unwrap_or((u32::MAX, 0)));
        let Some(breakdown) = cost(&targets.unwrap_or_default()) else {
            return false;
        };
        let spend_ctx = ManaSpendContext {
            player,
            kind: ManaSpendContextKind::ActivatedAbility,
            source_object: Some(object),
            face_idx: res_face_idx,
            from_zone: obj.zone,
            is_commander,
            has_x_in_cost: has_x,
            is_fused: false,
            is_prototyped: false,
            is_bestowed: false,
            is_face_down: false,
            alt_cast_spend_any_color: false,
            mana_as_any_color_ability: res_mana_as_any_color,
            x_spend_colors: breakdown.x_spend_colors,
            x_colored_only: breakdown.x_colored_only,
            x_max_one_per_color: breakdown.x_max_one_per_color,
            source_restriction: breakdown.source_restriction,
        };
        can_pay_costs_and_mana_cached(
            state,
            player,
            object,
            &breakdown.locked_mana,
            &breakdown.non_mana_costs,
            &spend_ctx,
            CostAidCaps::from_breakdown(&breakdown),
            x_val,
            cache,
        )
    };

    if ability_ok_at_x(min_x) {
        return Some(res);
    }
    if min_x == Some(0) {
        let max_scan = max_x_for_cost_list_cached(
            state,
            player,
            object,
            &base_breakdown.non_mana_costs,
            cache,
        )
        .clamp(0, 16) as u32;
        for x in 1..=max_scan {
            if ability_ok_at_x(Some(x)) {
                return Some(res);
            }
        }
    }

    None
}

/// Checks whether `player` can play `object` (face `face_index`) as a land from `from_zone`.
pub fn can_play_land(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    from_zone: Zone,
    face_index: u8,
) -> bool {
    can_play_land_cached(
        state,
        player,
        object,
        from_zone,
        face_index,
        state.evaluate_board(),
    )
}

pub(crate) fn can_play_land_cached(
    state: &GameState,
    player: PlayerId,
    object: ObjectId,
    from_zone: Zone,
    face_index: u8,
    cache: &LayerCache,
) -> bool {
    let Some(p) = state.player(player) else {
        return false;
    };
    if p.lost {
        return false;
    }
    if state.active_player() != player || !is_main_phase(state.phase()) || !state.stack().is_empty()
    {
        return false;
    }
    let ep = cache.player(player);
    if ep.is_some_and(|e| e.cant_play_lands) {
        return false;
    }
    let extra_lands = ep.map_or(0, |e| e.extra_land_plays);
    let max_lands = u16::from(p.max_lands_per_turn).saturating_add(extra_lands);
    if u16::from(p.lands_played_this_turn) >= max_lands {
        return false;
    }

    let Some(obj) = state.object(object) else {
        return false;
    };
    if obj.zone != from_zone {
        return false;
    }

    let zone_ok = match from_zone {
        Zone::Hand => obj.owner == player,
        Zone::Exile => {
            let lets =
                |p: &PlayableFromExileState| !p.spells_only && p.lets(player, state.turn_number());
            let pe_ok = state
                .rare(object)
                .is_some_and(|r| r.playable.iter().any(lets));
            pe_ok
                || !matching_zone_play_permissions_cached(
                    state,
                    player,
                    object,
                    Zone::Exile,
                    true,
                    cache,
                )
                .is_empty()
        }
        Zone::Graveyard => {
            // CR 702.187c
            let mayhem = || {
                let card = state.db().get(obj.card_def);
                let face = card.and_then(|c| c.faces.get(usize::from(face_index)));
                obj.owner == player
                    && crate::prices::discarded_now(state, object)
                    && face.is_some_and(|f| has_keyword(f, state.db(), "mayhem"))
            };
            mayhem()
                || !matching_zone_play_permissions_cached(
                    state,
                    player,
                    object,
                    Zone::Graveyard,
                    true,
                    cache,
                )
                .is_empty()
        }
        Zone::Library => {
            state
                .player(obj.owner)
                .and_then(|op| op.library.last().copied())
                == Some(object)
                && !matching_zone_play_permissions_cached(
                    state,
                    player,
                    object,
                    Zone::Library,
                    true,
                    cache,
                )
                .is_empty()
        }
        _ => false,
    };
    if !zone_ok {
        return false;
    }

    let eff_def = state
        .rare(object)
        .and_then(|r| r.copiable.as_deref())
        .map_or(obj.card_def, |c| c.card_def);
    playable_land_faces(state.db(), eff_def).contains(&face_index)
}

pub fn legal_special_actions(state: &GameState, player: PlayerId) -> Vec<SpecialActionKind> {
    legal_special_actions_cached(state, player, state.evaluate_board())
}

pub(crate) fn legal_special_actions_cached(
    state: &GameState,
    player: PlayerId,
    cache: &LayerCache,
) -> Vec<SpecialActionKind> {
    let mut out = Vec::new();
    let Some(p) = state.player(player) else {
        return out;
    };
    if p.lost {
        return out;
    }

    // 1. TurnFaceUp (Morph/Disguise/Manifest/Cloak, any time player has priority)
    for &perm_id in &p.battlefield {
        let Some(obj) = state.object(perm_id) else {
            continue;
        };
        if obj.is_phased_out() {
            continue;
        }
        if crate::faces::can_turn_face_up(state, perm_id)
            && let Some(fd) = state.rare(perm_id).and_then(|r| r.face_down.as_deref())
        {
            let mana_ok = if let Some(cost) = &fd.turn_up_mana_cost {
                let ctx = ManaSpendContext {
                    player,
                    kind: ManaSpendContextKind::SpecialAction,
                    source_object: Some(perm_id),
                    face_idx: obj.active_face_index(),
                    from_zone: Zone::Battlefield,
                    is_commander: obj.is_commander(),
                    has_x_in_cost: cost.x_count > 0,
                    is_fused: false,
                    is_prototyped: false,
                    is_bestowed: false,
                    is_face_down: true,
                    alt_cast_spend_any_color: false,
                    mana_as_any_color_ability: false,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    source_restriction: None,
                };
                can_pay_mana_from_pool_cached(state, player, cost, &ctx, cache)
                    || plan_auto_tap_cached(
                        state,
                        player,
                        cost,
                        &ctx,
                        AutoTapPolicy::default(),
                        cache,
                    )
                    .can_pay
            } else {
                true
            };
            let non_mana_ok = can_pay_non_mana_costs_cached(
                state,
                player,
                perm_id,
                &fd.turn_up_cost_defs,
                None,
                cache,
            );
            if mana_ok && non_mana_ok {
                out.push(SpecialActionKind::TurnFaceUp { object: perm_id });
            }
        }
    }

    // 2. UnlockRoomDoor (CR 709.5: sorcery speed)
    if state.active_player() == player && is_main_phase(state.phase()) && state.stack().is_empty() {
        for &perm_id in &p.battlefield {
            let Some(obj) = state.object(perm_id) else {
                continue;
            };
            if obj.is_phased_out() || obj.is_face_down() {
                continue;
            }
            let rare = state.rare(perm_id);
            let eff_def = rare
                .and_then(|r| r.copiable.as_deref())
                .map_or(obj.card_def, |c| c.card_def);
            if !is_room_card(state.db(), eff_def) {
                continue;
            }
            let Some(card) = state.db().get(eff_def) else {
                continue;
            };
            for (fi, face) in card.faces.iter().enumerate() {
                let fi_u8 = fi as u8;
                if rare.is_some_and(|r| r.unlocked_faces.contains(&fi_u8)) {
                    continue;
                }
                let cost = &face.characteristics.mana_cost;
                let ctx = ManaSpendContext {
                    player,
                    kind: ManaSpendContextKind::SpecialAction,
                    source_object: Some(perm_id),
                    face_idx: fi_u8,
                    from_zone: Zone::Battlefield,
                    is_commander: false,
                    has_x_in_cost: cost.x_count > 0,
                    is_fused: false,
                    is_prototyped: false,
                    is_bestowed: false,
                    is_face_down: false,
                    alt_cast_spend_any_color: false,
                    mana_as_any_color_ability: false,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    source_restriction: None,
                };
                if cost.is_empty()
                    || can_pay_mana_from_pool_cached(state, player, cost, &ctx, cache)
                    || plan_auto_tap_cached(
                        state,
                        player,
                        cost,
                        &ctx,
                        AutoTapPolicy::default(),
                        cache,
                    )
                    .can_pay
                {
                    out.push(SpecialActionKind::UnlockRoomDoor {
                        object: perm_id,
                        face_index: fi_u8,
                    });
                }
            }
        }
    }

    for &card in &p.hand {
        if let Some(price) = crate::suspend::price(state, cache, player, card) {
            let x = crate::suspend::least_x(state, card);
            let price = crate::suspend::with_least_x(price, x);
            let mut payment = crate::payment::Payment::new(player, card, price, Some(x));
            payment.special_action = true;
            if payment.can_be_paid(state) {
                let (object, x_value) = (card, 0);
                out.push(SpecialActionKind::Suspend { object, x_value });
            }
        }
    }

    // 3. Foretell (during your turn, CR 702.143a) & Plot (sorcery speed, CR 702.170a)
    if state.active_player() == player {
        let foretell_cost = ManaCost::parse("{2}");
        let is_sorcery = is_main_phase(state.phase()) && state.stack().is_empty();
        for &hand_id in &p.hand {
            let Some(obj) = state.object(hand_id) else {
                continue;
            };
            let Some(card) = state.db().get(obj.card_def) else {
                continue;
            };
            let Some(f0) = card.faces.first() else {
                continue;
            };
            if hand_foretell_cost_cached(state, player, hand_id, cache).is_some() {
                let ctx = ManaSpendContext {
                    player,
                    kind: ManaSpendContextKind::ForetellAction,
                    source_object: Some(hand_id),
                    face_idx: 0,
                    from_zone: Zone::Hand,
                    is_commander: obj.is_commander(),
                    has_x_in_cost: false,
                    is_fused: false,
                    is_prototyped: false,
                    is_bestowed: false,
                    is_face_down: false,
                    alt_cast_spend_any_color: false,
                    mana_as_any_color_ability: false,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    source_restriction: None,
                };
                if can_pay_mana_from_pool_cached(state, player, &foretell_cost, &ctx, cache)
                    || plan_auto_tap_cached(
                        state,
                        player,
                        &foretell_cost,
                        &ctx,
                        AutoTapPolicy::default(),
                        cache,
                    )
                    .can_pay
                {
                    out.push(SpecialActionKind::Foretell { object: hand_id });
                }
            }
            if is_sorcery && let Some(pk) = find_keyword(f0, state.db(), "plot") {
                let plot_cost = pk.cost.clone().unwrap_or_default();
                let ctx = ManaSpendContext {
                    player,
                    kind: ManaSpendContextKind::SpecialAction,
                    source_object: Some(hand_id),
                    face_idx: 0,
                    from_zone: Zone::Hand,
                    is_commander: obj.is_commander(),
                    has_x_in_cost: false,
                    is_fused: false,
                    is_prototyped: false,
                    is_bestowed: false,
                    is_face_down: false,
                    alt_cast_spend_any_color: false,
                    mana_as_any_color_ability: false,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    source_restriction: None,
                };
                if (plot_cost.is_empty()
                    || can_pay_mana_from_pool_cached(state, player, &plot_cost, &ctx, cache)
                    || plan_auto_tap_cached(
                        state,
                        player,
                        &plot_cost,
                        &ctx,
                        AutoTapPolicy::default(),
                        cache,
                    )
                    .can_pay)
                    && can_pay_non_mana_costs_cached(
                        state,
                        player,
                        hand_id,
                        &pk.cost_defs,
                        None,
                        cache,
                    )
                {
                    out.push(SpecialActionKind::Plot { object: hand_id });
                }
            }
        }
    }

    out
}

fn might_have_non_mana_activated_ability(
    state: &GameState,
    oid: ObjectId,
    cache: &LayerCache,
) -> bool {
    let Some(obj) = state.object(oid) else {
        return false;
    };
    if obj.zone == Zone::Battlefield && obj.is_phased_out() {
        return false;
    }
    let zm = ZoneMask::from_zone(obj.zone);
    if crate::given::could_be(state, cache, oid)
        && !crate::given::abilities(state, cache, oid).is_empty()
    {
        return true;
    }
    let extras = cache.extra(oid);
    if extras.is_some_and(|e| {
        e.granted_abilities.iter().any(|g| match g {
            GrantedAbilityEntry::CardAbility { is_mana, .. } => !*is_mana,
            GrantedAbilityEntry::Inline {
                is_mana, ability, ..
            } => {
                !*is_mana
                    && match ability.as_ref() {
                        AbilityDef::Activated(act) => !act.is_mana && act.timing != Timing::Mana,
                        AbilityDef::Keyword(kw_ab) => keyword_activated_zones(state.db(), kw_ab)
                            .is_some_and(|az| az.intersects(zm)),
                        _ => false,
                    }
            }
            GrantedAbilityEntry::IntrinsicBasicMana { .. }
            | GrantedAbilityEntry::DynamicWard { .. } => false,
        })
    }) {
        return true;
    }
    let innate_removed = extras.is_some_and(|e| e.innate_abilities_removed)
        || cache.get(oid).is_some_and(|e| e.lost_all_abilities);
    if innate_removed || obj.is_face_down() {
        return false;
    }
    if state
        .rare(oid)
        .is_some_and(|r| r.copiable.is_some() || !r.merged_components.is_empty())
    {
        return true;
    }
    state.db().get(obj.card_def).is_some_and(|card| {
        card.faces.iter().any(|f| {
            f.abilities.iter().any(|ab| match ab {
                AbilityDef::Activated(act) if !act.is_mana && act.timing != Timing::Mana => {
                    let act_zones = if act.activation_zones.is_empty() {
                        ZoneMask::BATTLEFIELD
                    } else {
                        act.activation_zones
                    };
                    act_zones.intersects(zm)
                }
                AbilityDef::Keyword(kw_ab) => {
                    keyword_activated_zones(state.db(), kw_ab).is_some_and(|az| az.intersects(zm))
                }
                _ => false,
            })
        })
    })
}

/// Whether it has an ability, itself or given to it, that somebody other than its controller may
/// activate (CR 602.2). It's asked about everything on the other side of the table, all the time, so
/// it only looks at what's written. `can_activate_ability_cached` decides.
fn others_may_activate(state: &GameState, oid: ObjectId, cache: &LayerCache) -> bool {
    let others = |ab: &AbilityDef| {
        matches!(ab, AbilityDef::Activated(act)
            if !act.is_mana
                && act.timing != Timing::Mana
                && !matches!(act.activator_who, None | Some(magic_ir::ActivatorWho::You)))
    };
    let on_card = |def: magic_ir::CardDefId| {
        let card = state.db().get(def);
        card.is_some_and(|c| c.faces.iter().flat_map(|f| &f.abilities).any(others))
    };
    let Some(obj) = state.object(oid) else {
        return false;
    };
    let given = cache.extra(oid).map_or(&[][..], |e| &e.granted_abilities);
    given.iter().any(|g| match g {
        GrantedAbilityEntry::Inline { ability, .. } => others(ability),
        GrantedAbilityEntry::CardAbility { card_def, .. } => on_card(*card_def),
        GrantedAbilityEntry::IntrinsicBasicMana { .. }
        | GrantedAbilityEntry::DynamicWard { .. } => false,
    }) || on_card(obj.card_def)
        || state.rare(oid).is_some_and(|r| {
            let copied = r.copiable.as_deref();
            let merged = r.merged_components.iter().map(|m| m.card_def);
            let of_copied = copied.map_or(&[][..], |c| &c.merged_components);
            copied.is_some_and(|c| on_card(c.card_def))
                || merged.chain(of_copied.iter().copied()).any(on_card)
        })
}

/// It's the prepare spell of something this player controls (CR 723.3c).
fn may_cast_prepared(
    state: &GameState,
    player: PlayerId,
    copy: ObjectId,
    cache: &LayerCache,
) -> bool {
    let permanent = crate::prepared::belongs_to(state, copy);
    permanent.is_some_and(|id| {
        let seen = cache.get(id).map(|e| e.controller);
        seen.or(state.object(id).map(|o| o.controller)) == Some(player)
    })
}

/// Cards of other players that this one may play: "you may cast that card for as long as it remains
/// exiled".
fn cards_of_others(
    state: &GameState,
    player: PlayerId,
    cache: &LayerCache,
) -> Vec<(ObjectId, Zone)> {
    let any = somebody_may_play(state, cache);
    let mine = |id: &ObjectId| {
        let given = |p: &PlayableFromExileState| p.player == player;
        any || state
            .rare(*id)
            .is_some_and(|r| r.playable.iter().any(given))
            || may_cast_prepared(state, player, *id, cache)
    };
    let others = state.players().iter().filter(|p| p.id != player && !p.lost);
    let both = others.flat_map(|p| [(&p.exile, Zone::Exile), (&p.graveyard, Zone::Graveyard)]);
    let all = both.flat_map(|(ids, zone)| ids.iter().map(move |id| (*id, zone)));
    all.filter(|(id, _)| mine(id)).collect()
}

/// Enumerates all legal [`Action`]s for `player` when `DecisionState::Priority` is active.
pub fn collect_priority_actions(state: &GameState, player: PlayerId) -> Vec<Action> {
    let mut actions = Vec::new();
    let Some(p) = state.player(player) else {
        return actions;
    };
    if p.lost || state.priority_player() != player {
        return actions;
    }

    let cache = state.evaluate_board();
    actions.push(Action::PassPriority);

    // 1. PlayLand from Hand, Graveyard, Exile, Library top
    let mut land_candidates: Vec<(ObjectId, Zone)> =
        p.hand.iter().map(|&id| (id, Zone::Hand)).collect();
    for &id in &p.graveyard {
        land_candidates.push((id, Zone::Graveyard));
    }
    for &id in &p.exile {
        land_candidates.push((id, Zone::Exile));
    }
    if let Some(&top) = p.library.last() {
        land_candidates.push((top, Zone::Library));
    }
    let of_others = cards_of_others(state, player, cache);
    land_candidates.extend(&of_others);
    for (oid, zone) in land_candidates {
        if let Some(obj) = state.object(oid) {
            let eff_def = state
                .rare(oid)
                .and_then(|r| r.copiable.as_deref())
                .map_or(obj.card_def, |c| c.card_def);
            for fi in playable_land_faces(state.db(), eff_def) {
                if can_play_land_cached(state, player, oid, zone, fi, cache) {
                    actions.push(Action::PlayLand {
                        object: oid,
                        from_zone: zone,
                        face_index: fi,
                    });
                }
            }
        }
    }

    // 2. Mana abilities (preferred_color: None for SessionDriver::step compatibility)
    let mana_cands = enumerate_mana_abilities_cached(state, player, cache);
    for cand in &mana_cands {
        if !can_activate_mana_candidate_now_cached(state, player, cand, cache) {
            continue;
        }
        let act = Action::TapMana {
            object: cand.object,
            ability_index: cand.ability_index,
            preferred_color: None,
        };
        if !actions.contains(&act) {
            actions.push(act);
        }
    }

    // 3. Castable spells across Hand, Command, Exile, Graveyard, Library top
    let mana_bound = PlayerManaUpperBound::from_state(state, player, &mana_cands, cache);
    let mut cast_candidates: Vec<(ObjectId, Zone)> =
        p.hand.iter().map(|&id| (id, Zone::Hand)).collect();
    for &id in &p.command {
        cast_candidates.push((id, Zone::Command));
    }
    for &id in &p.exile {
        cast_candidates.push((id, Zone::Exile));
    }
    for &id in &p.graveyard {
        cast_candidates.push((id, Zone::Graveyard));
    }
    if let Some(&top) = p.library.last() {
        cast_candidates.push((top, Zone::Library));
    }
    cast_candidates.extend(of_others);
    for (oid, from_zone) in cast_candidates {
        let (opts, reused_perms) =
            enumerate_cast_options_with_perms_cached(state, player, oid, cache);
        for opt in opts {
            if let Some(valid_opt) = can_cast_spell_option_with_bound(
                state,
                player,
                oid,
                opt,
                reused_perms,
                Some(&mana_bound),
                cache,
            ) {
                actions.push(Action::BeginCast {
                    object: oid,
                    option_id: valid_opt.option_id,
                    from_zone,
                });
            }
        }
    }

    // 4. Activated non-mana abilities on Battlefield, Graveyard, Hand, and what others may activate
    let own = p.battlefield.iter().chain(&p.graveyard).chain(&p.hand);
    let others = state.players().iter().filter(|o| o.id != player);
    let others = others
        .flat_map(|o| &o.battlefield)
        .filter(|&&id| others_may_activate(state, id, cache));
    for &oid in own.chain(others) {
        if !might_have_non_mana_activated_ability(state, oid, cache) {
            continue;
        }
        for res in resolve_activated_abilities_cached(state, oid, cache) {
            if can_activate_ability_cached(state, player, oid, res.ability_index, cache).is_some() {
                actions.push(Action::BeginActivate {
                    object: oid,
                    ability_index: res.ability_index,
                });
            }
        }
    }

    // 5. Special actions
    for kind in legal_special_actions_cached(state, player, cache) {
        actions.push(Action::SpecialAction { kind });
    }

    actions.push(Action::Concede);
    actions
}

pub fn _unused_target_ref_marker(_t: TargetRef, _s: &TargetSpec, _m: ManaColor) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::DeckSpec;
    use crate::config::GameConfig;
    use magic_ir::{
        CardDatabase, CardDef, CardDefId, CardLayout, Characteristics, ColorMask, FaceDef,
        IR_V2_VERSION, InternTables, IrV2Bundle, KeywordAbility, KeywordDef, KeywordId, ManaCost,
        PrototypeSpec, SpellAbility, SupertypeMask,
    };
    use std::sync::Arc;

    #[test]
    fn enumerate_cast_options_adventure_exile_split_prototype_kicker() {
        let mut tables = InternTables::default();
        tables.keywords.push("kicker".into());
        let kw_kicker = KeywordId(0);
        tables.keywords.push("prototype".into());
        let kw_proto = KeywordId(1);

        let adventure_card = CardDef {
            oracle_id: "l_adv".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Knight // Synth Quest".into(),
            layout: CardLayout::Adventure,
            faces: vec![
                FaceDef {
                    name: "Synth Knight".into(),
                    characteristics: Characteristics {
                        mana_cost: ManaCost::parse("{1}{W}"),
                        types: CardTypeMask::CREATURE,
                        subtypes: SmallVec::new(),
                        supertypes: SupertypeMask::empty(),
                        colors: ColorMask::W,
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
                },
                FaceDef {
                    name: "Synth Quest".into(),
                    characteristics: Characteristics {
                        mana_cost: ManaCost::parse("{W}"),
                        types: CardTypeMask::INSTANT,
                        subtypes: SmallVec::new(),
                        supertypes: SupertypeMask::empty(),
                        colors: ColorMask::W,
                        color_indicator: None,
                        pt: None,
                        loyalty: None,
                        defense: None,
                    },
                    abilities: vec![AbilityDef::Spell(SpellAbility {
                        id: None,
                        additional_costs: vec![],
                        targets: vec![],
                        effect: vec![],
                        modal: None,
                        cast_restrictions: vec![],
                        cast_condition: None,
                        x_cant_be_zero: false,
                        span: Default::default(),
                    })],
                    has_read_ahead: false,
                    prototype_spec: None,
                    cleaved_spell_spec: None,
                    fused_spell_spec: None,
                    gift_promised_spell_spec: None,
                    counts_which_mana: false,
                    as_cast: Vec::new(),
                },
            ],
            fully_supported: true,
            not_planned: None,
        };

        let proto_card = CardDef {
            oracle_id: "l_proto".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Goliath".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Goliath".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{6}"),
                    types: CardTypeMask::ARTIFACT | CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Keyword(KeywordAbility {
                    keyword: KeywordDef {
                        keyword: kw_proto,
                        cost: None,
                        param: None,
                        n: None,
                        cost_defs: vec![],
                        kicker_costs: vec![],
                        equip_filter: None,
                        enchant_filter: None,
                        enchant_player: None,
                        affinity_filter: None,
                        cycling_filter: None,
                        cycling_desc: None,
                        prototype_spec: Some(PrototypeSpec {
                            mana_cost: ManaCost::parse("{1}{G}"),
                            power: 2,
                            toughness: 2,
                            colors: ColorMask::G,
                        }),
                        awaken_n: None,
                        emerge_filter: None,
                        champion_filter: None,
                        devour_filter: None,
                        devour_x: false,
                        equip_allow_planeswalker: false,
                        backup_ability_start_index: None,
                        gift_kind: None,
                        craft_materials: vec![],
                        craft_any_number: false,
                        craft_share_card_type: false,
                        splice_filter: None,
                        impending_n: None,
                        landwalk_filter: None,
                        suspend_x: false,
                        equip_cost_reduction: None,
                        dynamic_amount: None,
                    },
                    id: None,
                    span: Default::default(),
                })],
                has_read_ahead: false,
                prototype_spec: Some(PrototypeSpec {
                    mana_cost: ManaCost::parse("{1}{G}"),
                    power: 2,
                    toughness: 2,
                    colors: ColorMask::G,
                }),
                cleaved_spell_spec: None,
                fused_spell_spec: None,
                gift_promised_spell_spec: None,
                counts_which_mana: false,
                as_cast: Vec::new(),
            }],
            fully_supported: true,
            not_planned: None,
        };

        let kicker_card = CardDef {
            oracle_id: "l_kick".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Bolt".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Bolt".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{R}"),
                    types: CardTypeMask::INSTANT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Keyword(KeywordAbility {
                    keyword: KeywordDef {
                        keyword: kw_kicker,
                        cost: None,
                        param: None,
                        n: None,
                        cost_defs: vec![],
                        kicker_costs: vec![magic_ir::KickerCostOption {
                            cost_defs: vec![magic_ir::CostDef::Mana {
                                cost: ManaCost::parse("{1}"),
                                x_spend_colors: magic_ir::ColorMask::empty(),
                                x_colored_only: false,
                                x_max_one_per_color: false,
                            }],
                            tags: vec!["kicked".into()],
                        }],
                        equip_filter: None,
                        enchant_filter: None,
                        enchant_player: None,
                        affinity_filter: None,
                        cycling_filter: None,
                        cycling_desc: None,
                        prototype_spec: None,
                        awaken_n: None,
                        emerge_filter: None,
                        champion_filter: None,
                        devour_filter: None,
                        devour_x: false,
                        equip_allow_planeswalker: false,
                        backup_ability_start_index: None,
                        gift_kind: None,
                        craft_materials: vec![],
                        craft_any_number: false,
                        craft_share_card_type: false,
                        splice_filter: None,
                        impending_n: None,
                        landwalk_filter: None,
                        suspend_x: false,
                        equip_cost_reduction: None,
                        dynamic_amount: None,
                    },
                    id: None,
                    span: Default::default(),
                })],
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
                tables,
                cards: vec![adventure_card, proto_card, kicker_card],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![
                CardDefId(0),
                CardDefId(1),
                CardDefId(2),
                CardDefId(0),
                CardDefId(0),
                CardDefId(0),
                CardDefId(0),
                CardDefId(0),
                CardDefId(0),
                CardDefId(0),
            ],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 5).unwrap();

        let p0_hand = state.players()[0].hand.clone();
        let adv_id = p0_hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(0))
            .unwrap();
        let adv_opts = enumerate_cast_options(&state, PlayerId(0), adv_id);
        assert_eq!(adv_opts.len(), 2);
        assert_eq!(adv_opts[0].option_id, 0);
        assert_eq!(adv_opts[0].alt_kind, AltCastKind::Normal);
        assert_eq!(adv_opts[1].option_id, 1);
        assert_eq!(adv_opts[1].alt_kind, AltCastKind::AdventureHalf);

        if let Some(proto_id) = p0_hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(1))
        {
            let proto_opts = enumerate_cast_options(&state, PlayerId(0), proto_id);
            assert_eq!(proto_opts[0].option_id, 0);
            assert_eq!(proto_opts[1].option_id, 1);
            assert_eq!(proto_opts[1].alt_kind, AltCastKind::Prototype);
        }

        if let Some(kick_id) = p0_hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(2))
        {
            let kick_opts = enumerate_cast_options(&state, PlayerId(0), kick_id);
            assert_eq!(kick_opts[0].option_id, 0);
            assert!(!kick_opts[0].is_kicked);
            assert_eq!(kick_opts[1].option_id, 1);
            assert!(kick_opts[1].is_kicked);
        }

        // t2_f06_05: Exiled adventure WITHOUT on_an_adventure must NOT be castable
        let exiled = match crate::zones::move_object(
            &mut state,
            adv_id,
            Zone::Exile,
            crate::zones::MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            crate::zones::MoveObjectOutcome::Moved(raw) => raw.new_id.unwrap_or(raw.old_id),
            _ => unreachable!(),
        };
        assert!(enumerate_cast_options(&state, PlayerId(0), exiled).is_empty());

        // With on_an_adventure = true, option_id 0 is the creature half!
        state.rare_or_default(exiled).unwrap().on_an_adventure = true;
        let on_adv_opts = enumerate_cast_options(&state, PlayerId(0), exiled);
        assert_eq!(on_adv_opts.len(), 1);
        assert_eq!(on_adv_opts[0].option_id, 0);
        assert_eq!(on_adv_opts[0].face_idx, 0);
    }

    #[test]
    fn resolve_activated_abilities_matches_mana_raw_offsets_with_grant_condition_and_layer6() {
        use magic_ir::{ActivatedAbility, Condition, Layer, LayerMod, StaticAbility};

        let mut tables = InternTables::default();
        tables.keywords.push("vigilance".into());

        // Card 0: creature with [0] inactive grant_condition non-mana ability, [1] active non-mana ability
        let gated_card = CardDef {
            oracle_id: "l_gated".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Striated".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Striated".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{2}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![
                    AbilityDef::Activated(ActivatedAbility {
                        id: "gated_off".into(),
                        cost: vec![],
                        targets: vec![],
                        effect: vec![],
                        modal: None,
                        timing: Timing::Instant,
                        is_mana: false,
                        activation_restrictions: vec![],
                        activation_condition: None,
                        activator_who: None,
                        power_up_reduction: false,
                        x_cant_be_zero: false,
                        activation_cost_reduction: None,
                        activation_zones: ZoneMask::BATTLEFIELD,
                        cost_keyword: None,
                        intrinsic: false,
                        text: None,
                        grant_condition: Some(Box::new(Condition::NotYourTurn)),
                        x_spend_colors: ColorMask::empty(),
                        x_colored_only: false,
                        x_max_one_per_color: false,
                        span: Default::default(),
                    }),
                    AbilityDef::Activated(ActivatedAbility {
                        id: "active_one".into(),
                        cost: vec![],
                        targets: vec![],
                        effect: vec![],
                        modal: None,
                        timing: Timing::Instant,
                        is_mana: false,
                        activation_restrictions: vec![],
                        activation_condition: None,
                        activator_who: None,
                        power_up_reduction: false,
                        x_cant_be_zero: false,
                        activation_cost_reduction: None,
                        activation_zones: ZoneMask::BATTLEFIELD,
                        cost_keyword: None,
                        intrinsic: false,
                        text: None,
                        grant_condition: None,
                        x_spend_colors: ColorMask::empty(),
                        x_colored_only: false,
                        x_max_one_per_color: false,
                        span: Default::default(),
                    }),
                ],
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

        // Card 1: enchantment granting a non-mana activated ability to creatures
        let granter_card = CardDef {
            oracle_id: "l_granter".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Granter".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Granter".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{1}{W}"),
                    types: CardTypeMask::ENCHANTMENT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Static(StaticAbility {
                    static_def: magic_ir::StaticDef {
                        body: StaticBody::Continuous {
                            layer: Layer::Layer6,
                            affected: Affected::Filter {
                                filter: Box::new(magic_ir::ObjectFilter {
                                    zones: ZoneMask::BATTLEFIELD,
                                    types_any: CardTypeMask::CREATURE,
                                    ..Default::default()
                                }),
                            },
                            modifier: LayerMod::GrantAbility {
                                names_giver: false,
                                ability: Box::new(AbilityDef::Activated(ActivatedAbility {
                                    id: "granted_two".into(),
                                    cost: vec![],
                                    targets: vec![],
                                    effect: vec![],
                                    modal: None,
                                    timing: Timing::Instant,
                                    is_mana: false,
                                    activation_restrictions: vec![],
                                    activation_condition: None,
                                    activator_who: None,
                                    power_up_reduction: false,
                                    x_cant_be_zero: false,
                                    activation_cost_reduction: None,
                                    activation_zones: ZoneMask::BATTLEFIELD,
                                    cost_keyword: None,
                                    intrinsic: false,
                                    text: None,
                                    grant_condition: None,
                                    x_spend_colors: ColorMask::empty(),
                                    x_colored_only: false,
                                    x_max_one_per_color: false,
                                    span: Default::default(),
                                })),
                            },
                            active_in_zone: None,
                        },
                        condition: None,
                    },
                    span: Default::default(),
                })],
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
                tables,
                cards: vec![gated_card, granter_card],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: [CardDefId(0), CardDefId(1)].repeat(5),
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 11).unwrap();

        let creature_hand = state.players()[0]
            .hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(0))
            .unwrap();
        let creature_bf = match crate::zones::move_object(
            &mut state,
            creature_hand,
            Zone::Battlefield,
            crate::zones::MoveRawOptions::default(),
            None,
        )
        .unwrap()
        {
            crate::zones::MoveObjectOutcome::Moved(raw) => raw.new_id.unwrap_or(raw.old_id),
            _ => unreachable!(),
        };

        let granter_hand = state.players()[0]
            .hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(1))
            .unwrap();
        let _granter_bf = crate::zones::move_object(
            &mut state,
            granter_hand,
            Zone::Battlefield,
            crate::zones::MoveRawOptions::default(),
            None,
        )
        .unwrap();

        let leg = resolve_activated_abilities(&state, creature_bf);
        let leg_indices: Vec<u16> = leg.iter().map(|r| r.ability_index).collect();
        assert_eq!(leg_indices, vec![1, 2]);

        let mana_ctx = EvalContext::for_source(PlayerId(0), creature_bf);
        let mana_ab =
            crate::mana::resolve_object_activated_abilities(&state, creature_bf, &mana_ctx);
        let mana_indices: Vec<u16> = mana_ab.iter().map(|r| r.ability_index).collect();
        assert_eq!(mana_indices, leg_indices);

        assert!(can_activate_ability(&state, PlayerId(0), creature_bf, 1).is_some());
        assert!(can_activate_ability(&state, PlayerId(0), creature_bf, 2).is_some());
        assert!(can_activate_ability(&state, PlayerId(0), creature_bf, 0).is_none());
    }

    #[test]
    fn grant_hand_foretell_and_bestow_target_spec_legality() {
        use magic_ir::StaticAbility;

        let mut tables = InternTables::default();
        tables.keywords.push("bestow".into());
        tables.keywords.push("foretell".into());
        let kw_bestow = KeywordId(0);

        // Card 0: bestow creature {2}{W} with bestow {3}{W}
        let bestow_card = CardDef {
            oracle_id: "l_bestow".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Nymph".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Nymph".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{2}{W}"),
                    types: CardTypeMask::ENCHANTMENT | CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Keyword(KeywordAbility {
                    keyword: KeywordDef {
                        keyword: kw_bestow,
                        cost: Some(ManaCost::parse("{3}{W}")),
                        param: None,
                        n: None,
                        cost_defs: vec![],
                        kicker_costs: vec![],
                        equip_filter: None,
                        enchant_filter: None,
                        enchant_player: None,
                        affinity_filter: None,
                        cycling_filter: None,
                        cycling_desc: None,
                        prototype_spec: None,
                        awaken_n: None,
                        emerge_filter: None,
                        champion_filter: None,
                        devour_filter: None,
                        devour_x: false,
                        equip_allow_planeswalker: false,
                        backup_ability_start_index: None,
                        gift_kind: None,
                        craft_materials: vec![],
                        craft_any_number: false,
                        craft_share_card_type: false,
                        splice_filter: None,
                        impending_n: None,
                        landwalk_filter: None,
                        suspend_x: false,
                        equip_cost_reduction: None,
                        dynamic_amount: None,
                    },
                    id: None,
                    span: Default::default(),
                })],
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

        // Card 1: permanent granting CardsHave { reduce_generic: 2 }
        let foretell_granter = CardDef {
            oracle_id: "l_foretell_grant".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Devourer".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Devourer".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{3}{B}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::B,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 2,
                        toughness: 6,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Static(StaticAbility {
                    static_def: magic_ir::StaticDef {
                        body: StaticBody::CardsHave {
                            filter: Box::new(magic_ir::ObjectFilter::default()),
                            given: crate::given::for_less(KeywordId(1), 2),
                        },
                        condition: None,
                    },
                    span: Default::default(),
                })],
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
                tables,
                cards: vec![bestow_card, foretell_granter],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: [CardDefId(0), CardDefId(1)].repeat(5),
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 13).unwrap();

        let bestow_hand = state.players()[0]
            .hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(0))
            .unwrap();
        let bestow_opt = enumerate_cast_options(&state, PlayerId(0), bestow_hand)
            .into_iter()
            .find(|o| o.alt_kind == AltCastKind::Bestow)
            .unwrap();
        state.player_mut(PlayerId(0)).unwrap().mana_pool = [2, 0, 0, 0, 0, 5];

        // No creature on battlefield -> Bestow option cannot be cast
        assert!(
            can_cast_spell_option(&state, PlayerId(0), bestow_hand, bestow_opt.option_id).is_none()
        );
        // No CardsHave on battlefield -> hand_foretell_cost is None
        assert!(hand_foretell_cost(&state, PlayerId(0), bestow_hand).is_none());

        // Move foretell_granter (a creature) onto battlefield
        let granter_hand = state.players()[0]
            .hand
            .iter()
            .copied()
            .find(|&id| state.object(id).unwrap().card_def == CardDefId(1))
            .unwrap();
        let _granter_bf = crate::zones::move_object(
            &mut state,
            granter_hand,
            Zone::Battlefield,
            crate::zones::MoveRawOptions::default(),
            None,
        )
        .unwrap();

        // Now Bestow has a legal creature target -> castable
        assert!(
            can_cast_spell_option(&state, PlayerId(0), bestow_hand, bestow_opt.option_id).is_some()
        );
        // And CardsHave grants Foretell with cost {2}{W} reduced by {2} = {W}
        let ft_cost = hand_foretell_cost(&state, PlayerId(0), bestow_hand).unwrap();
        assert_eq!(ft_cost.generic, 0);
        assert_eq!(ft_cost.pips, ManaCost::parse("{W}").pips);
        assert!(legal_special_actions(&state, PlayerId(0)).contains(
            &SpecialActionKind::Foretell {
                object: bestow_hand,
            }
        ));
    }

    #[test]
    fn synth_filter_land_tap_mana_omitted_without_extra_mana() {
        let make_mana_land =
            |name: &str,
             extra_costs: Vec<CostDef>,
             prod: magic_ir::ManaProduction,
             restriction_spec: Option<Box<magic_ir::ManaSpendingRestriction>>| {
                let mut cost = vec![CostDef::TapSelf];
                cost.extend(extra_costs);
                CardDef {
                    oracle_id: format!("o_{name}"),
                    compiler_version: 46,
                    text_hash: "0".into(),
                    name: name.into(),
                    layout: CardLayout::Normal,
                    faces: vec![FaceDef {
                        name: name.into(),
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
                        abilities: vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                            id: "mana".into(),
                            cost,
                            targets: vec![],
                            effect: vec![magic_ir::EffectStep {
                                subject: magic_ir::Selector::SelfObj,
                                op: magic_ir::EffectOp::AddMana {
                                    production: prod,
                                    restriction: None,
                                    restriction_spec,
                                    retain_until_eot: false,
                                    delayed_rider: None,
                                },
                                actor: None,
                                amount: None,
                                optional: None,
                                gate: None,
                                bind_as: None,
                                do_this_once_per_turn: false,
                                reflexive_trigger: None,
                                span: Default::default(),
                            }],
                            modal: None,
                            timing: Timing::Mana,
                            is_mana: true,
                            activation_restrictions: vec![],
                            activation_condition: None,
                            activator_who: None,
                            power_up_reduction: false,
                            x_cant_be_zero: false,
                            activation_cost_reduction: None,
                            activation_zones: ZoneMask::BATTLEFIELD,
                            cost_keyword: None,
                            intrinsic: false,
                            text: None,
                            grant_condition: None,
                            x_spend_colors: ColorMask::empty(),
                            x_colored_only: false,
                            x_max_one_per_color: false,
                            span: Default::default(),
                        })],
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
                }
            };

        // Card 0: Synth FilterLand ({1}, {T}: Add {W}{U})
        let filter_land = make_mana_land(
            "Synth FilterLand",
            vec![CostDef::Mana {
                cost: ManaCost::parse("{1}"),
                x_spend_colors: ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
            }],
            magic_ir::ManaProduction::Fixed {
                symbols: SmallVec::from_slice(&[ManaColor::W, ManaColor::U]),
            },
            None,
        );
        // Card 1: Synth Island ({T}: Add {U})
        let island = make_mana_land(
            "Synth Island",
            vec![],
            magic_ir::ManaProduction::Fixed {
                symbols: SmallVec::from_slice(&[ManaColor::U]),
            },
            None,
        );
        // Card 2: Synth CreatureOnlyLand ({T}: Add {G} restricted to Creature spells)
        let creature_land = make_mana_land(
            "Synth CreatureOnlyLand",
            vec![],
            magic_ir::ManaProduction::Fixed {
                symbols: SmallVec::from_slice(&[ManaColor::G]),
            },
            Some(Box::new(magic_ir::ManaSpendingRestriction {
                allow_spells: Some(magic_ir::AllowSpellsRestriction {
                    filter: Some(magic_ir::PlainManaFilter {
                        types_any: CardTypeMask::CREATURE,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            })),
        );
        // Card 3: Synth Spell ({W}{U} Instant)
        let spell = CardDef {
            oracle_id: "o_synth_wu".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Spell".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Spell".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{W}{U}"),
                    types: CardTypeMask::INSTANT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W | ColorMask::U,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![],
                    effect: vec![],
                    modal: None,
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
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
                cards: vec![filter_land, island, creature_land, spell],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(1); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 801).unwrap();
        state.set_active_player(PlayerId(0));
        state.set_phase(GamePhase::Main1);
        state.set_priority_player(PlayerId(0));
        state.set_decision(crate::action::DecisionState::Priority);

        let put_bf = |s: &mut GameState, def: CardDefId| {
            let ts = s.allocate_timestamp();
            let id = s.insert_object(
                crate::state::GameObject::new(
                    def,
                    PlayerId(0),
                    Zone::Battlefield,
                    ts,
                    ObjectFlags::empty(),
                ),
                None,
            );
            s.player_mut(PlayerId(0)).unwrap().battlefield.push(id);
            s.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
            id
        };

        let filter_id = put_bf(&mut state, CardDefId(0));
        let ts_spell = state.allocate_timestamp();
        let spell_id = state.insert_object(
            crate::state::GameObject::new(
                CardDefId(3),
                PlayerId(0),
                Zone::Hand,
                ts_spell,
                ObjectFlags::empty(),
            ),
            None,
        );
        state.player_mut(PlayerId(0)).unwrap().hand.push(spell_id);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);

        // Only Synth FilterLand + empty pool -> TapMana omitted & spell uncastable
        let acts0 = collect_priority_actions(&state, PlayerId(0));
        assert!(!acts0.iter().any(|a| matches!(
            a,
            Action::TapMana { object, .. } if *object == filter_id
        )));
        assert!(can_cast_spell_option(&state, PlayerId(0), spell_id, 0).is_none());

        // Add Synth CreatureOnlyLand and tap it -> pool has Creature-only {G}, still cannot pay filter land {1}
        let creature_land_id = put_bf(&mut state, CardDefId(2));
        crate::mana::activate_mana_ability(&mut state, PlayerId(0), creature_land_id, 0, None)
            .unwrap();
        let acts_restricted = collect_priority_actions(&state, PlayerId(0));
        assert!(!acts_restricted.iter().any(|a| matches!(
            a,
            Action::TapMana { object, .. } if *object == filter_id
        )));

        // Add Synth Island -> spell is castable via auto_tap; TapMana(FilterLand) omitted until Island is tapped
        let island_id = put_bf(&mut state, CardDefId(1));
        assert!(can_cast_spell_option(&state, PlayerId(0), spell_id, 0).is_some());
        let acts_before_island = collect_priority_actions(&state, PlayerId(0));
        assert!(acts_before_island.iter().any(|a| matches!(
            a,
            Action::TapMana { object, .. } if *object == island_id
        )));
        assert!(!acts_before_island.iter().any(|a| matches!(
            a,
            Action::TapMana { object, .. } if *object == filter_id
        )));

        // Tap Synth Island -> pool has unrestricted {U} -> TapMana(FilterLand) IS now emitted
        crate::mana::activate_mana_ability(&mut state, PlayerId(0), island_id, 0, None).unwrap();
        let acts_after_island = collect_priority_actions(&state, PlayerId(0));
        assert!(acts_after_island.iter().any(|a| matches!(
            a,
            Action::TapMana { object, .. } if *object == filter_id
        )));

        // Activating Synth FilterLand succeeds and removes it from TapMana once tapped
        crate::mana::activate_mana_ability(&mut state, PlayerId(0), filter_id, 0, None).unwrap();
        let acts_after_filter = collect_priority_actions(&state, PlayerId(0));
        assert!(!acts_after_filter.iter().any(|a| matches!(
            a,
            Action::TapMana { object, .. } if *object == filter_id
        )));
    }

    #[test]
    fn synth_modal_spell_and_ability_joint_legality_cr_700_2a() {
        let mut tables = InternTables::default();
        tables.keywords.push("spree".into());
        let kw_spree = KeywordId(0);

        let creature_target = |other_target: bool| TargetSpec {
            kind: magic_ir::TargetKind::Object,
            filter: magic_ir::ObjectFilter {
                zones: ZoneMask::BATTLEFIELD,
                types_any: CardTypeMask::CREATURE,
                ..Default::default()
            },
            player: None,
            min: 1,
            max: 1,
            same_owner: false,
            condition: None,
            other_target,
            divide_total: None,
            with_single_target: false,
            dynamic_count: None,
            dynamic_up_to: false,
            max_total_mana_value: None,
            also_spells: false,
            per_opponent: false,
            per_player: false,
            different_controllers: false,
            chosen_by_event_player: false,
            shares_card_type_with_target: None,
            sharing: None,
            zones: ZoneMask::BATTLEFIELD,
        };
        let opp_target = TargetSpec {
            kind: magic_ir::TargetKind::Player,
            filter: magic_ir::ObjectFilter::default(),
            player: Some(magic_ir::PlayerFilter {
                relation: magic_ir::PlayerRelation::Opponent,
            }),
            min: 1,
            max: 1,
            same_owner: false,
            condition: None,
            other_target: false,
            divide_total: None,
            with_single_target: false,
            dynamic_count: None,
            dynamic_up_to: false,
            max_total_mana_value: None,
            also_spells: false,
            per_opponent: false,
            per_player: false,
            different_controllers: false,
            chosen_by_event_player: false,
            shares_card_type_with_target: None,
            sharing: None,
            zones: ZoneMask::empty(),
        };

        // Card 0: Synth Bear (2/2 Creature)
        let bear = CardDef {
            oracle_id: "o_synth_bear".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Bear".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Bear".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{1}{G}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::G,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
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

        // Card 1: Synth JointModalSpell (min 2, max 2: Mode 0 creature, Mode 1 other_target creature)
        let joint_modal_spell = CardDef {
            oracle_id: "o_synth_joint_modal".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth JointModalSpell".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth JointModalSpell".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{R}"),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![],
                    effect: vec![],
                    modal: Some(magic_ir::ModalDef {
                        min: 2,
                        max: 2,
                        allow_repeat: false,
                        not_again: None,
                        up_to: false,
                        conditional_choose_all: None,
                        modes: vec![
                            magic_ir::ModalMode {
                                targets: vec![creature_target(false)],
                                effect: vec![],
                                span: Default::default(),
                            },
                            magic_ir::ModalMode {
                                targets: vec![creature_target(true)],
                                effect: vec![],
                                span: Default::default(),
                            },
                        ],
                        per_mode_costs: vec![],
                        opponent_chooses: None,
                        pawprint_budget: None,
                        pawprint_costs: vec![],
                        dynamic_max: None,
                        random_mode: false,
                        prefix_effect: vec![],
                        suffix_effect: vec![],
                        conditional_choose_range: None,
                        conditional_not_random: None,
                        different_player_targets_per_mode: false,
                    }),
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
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

        // Card 2: Synth DiffPlayerModal (min 2, max 2, different_player_targets_per_mode: true)
        let diff_player_spell = CardDef {
            oracle_id: "o_synth_diff_player".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth DiffPlayerModal".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth DiffPlayerModal".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{U}"),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::U,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![],
                    effect: vec![],
                    modal: Some(magic_ir::ModalDef {
                        min: 2,
                        max: 2,
                        allow_repeat: false,
                        not_again: None,
                        up_to: false,
                        conditional_choose_all: None,
                        modes: vec![
                            magic_ir::ModalMode {
                                targets: vec![opp_target.clone()],
                                effect: vec![],
                                span: Default::default(),
                            },
                            magic_ir::ModalMode {
                                targets: vec![opp_target],
                                effect: vec![],
                                span: Default::default(),
                            },
                        ],
                        per_mode_costs: vec![],
                        opponent_chooses: None,
                        pawprint_budget: None,
                        pawprint_costs: vec![],
                        dynamic_max: None,
                        random_mode: false,
                        prefix_effect: vec![],
                        suffix_effect: vec![],
                        conditional_choose_range: None,
                        conditional_not_random: None,
                        different_player_targets_per_mode: true,
                    }),
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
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

        // Card 3: Synth SpreeSpell ({1}{R}, min 1, per_mode_costs: [[{R}], [{2}{R}]])
        let spree_spell = CardDef {
            oracle_id: "o_synth_spree".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth SpreeSpell".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth SpreeSpell".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{1}{R}"),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![
                    AbilityDef::Keyword(KeywordAbility {
                        keyword: KeywordDef {
                            keyword: kw_spree,
                            cost: None,
                            param: None,
                            n: None,
                            cost_defs: vec![],
                            kicker_costs: vec![],
                            equip_filter: None,
                            enchant_filter: None,
                            enchant_player: None,
                            affinity_filter: None,
                            cycling_filter: None,
                            cycling_desc: None,
                            prototype_spec: None,
                            awaken_n: None,
                            emerge_filter: None,
                            champion_filter: None,
                            devour_filter: None,
                            devour_x: false,
                            equip_allow_planeswalker: false,
                            backup_ability_start_index: None,
                            gift_kind: None,
                            craft_materials: vec![],
                            craft_any_number: false,
                            craft_share_card_type: false,
                            splice_filter: None,
                            impending_n: None,
                            landwalk_filter: None,
                            suspend_x: false,
                            equip_cost_reduction: None,
                            dynamic_amount: None,
                        },
                        id: None,
                        span: Default::default(),
                    }),
                    AbilityDef::Spell(SpellAbility {
                        id: None,
                        additional_costs: vec![],
                        targets: vec![],
                        effect: vec![],
                        modal: Some(magic_ir::ModalDef {
                            min: 1,
                            max: 2,
                            allow_repeat: false,
                            not_again: None,
                            up_to: false,
                            conditional_choose_all: None,
                            modes: vec![
                                magic_ir::ModalMode {
                                    targets: vec![],
                                    effect: vec![],
                                    span: Default::default(),
                                },
                                magic_ir::ModalMode {
                                    targets: vec![],
                                    effect: vec![],
                                    span: Default::default(),
                                },
                            ],
                            per_mode_costs: vec![
                                vec![CostDef::Mana {
                                    cost: ManaCost::parse("{R}"),
                                    x_spend_colors: ColorMask::empty(),
                                    x_colored_only: false,
                                    x_max_one_per_color: false,
                                }],
                                vec![CostDef::Mana {
                                    cost: ManaCost::parse("{2}{R}"),
                                    x_spend_colors: ColorMask::empty(),
                                    x_colored_only: false,
                                    x_max_one_per_color: false,
                                }],
                            ],
                            opponent_chooses: None,
                            pawprint_budget: None,
                            pawprint_costs: vec![],
                            dynamic_max: None,
                            random_mode: false,
                            prefix_effect: vec![],
                            suffix_effect: vec![],
                            conditional_choose_range: None,
                            conditional_not_random: None,
                            different_player_targets_per_mode: false,
                        }),
                        cast_restrictions: vec![],
                        cast_condition: None,
                        x_cant_be_zero: false,
                        span: Default::default(),
                    }),
                ],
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

        // Card 4: Synth ModalAbilityArtifact ({1}: modal min 2 max 2 creature + other_target creature)
        let modal_ability_art = CardDef {
            oracle_id: "o_synth_modal_art".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth ModalAbilityArtifact".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth ModalAbilityArtifact".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{1}"),
                    types: CardTypeMask::ARTIFACT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                    id: "act".into(),
                    cost: vec![CostDef::Mana {
                        cost: ManaCost::parse("{1}"),
                        x_spend_colors: ColorMask::empty(),
                        x_colored_only: false,
                        x_max_one_per_color: false,
                    }],
                    targets: vec![],
                    effect: vec![],
                    modal: Some(magic_ir::ModalDef {
                        min: 2,
                        max: 2,
                        allow_repeat: false,
                        not_again: None,
                        up_to: false,
                        conditional_choose_all: None,
                        modes: vec![
                            magic_ir::ModalMode {
                                targets: vec![creature_target(false)],
                                effect: vec![],
                                span: Default::default(),
                            },
                            magic_ir::ModalMode {
                                targets: vec![creature_target(true)],
                                effect: vec![],
                                span: Default::default(),
                            },
                        ],
                        per_mode_costs: vec![],
                        opponent_chooses: None,
                        pawprint_budget: None,
                        pawprint_costs: vec![],
                        dynamic_max: None,
                        random_mode: false,
                        prefix_effect: vec![],
                        suffix_effect: vec![],
                        conditional_choose_range: None,
                        conditional_not_random: None,
                        different_player_targets_per_mode: false,
                    }),
                    timing: Timing::Instant,
                    is_mana: false,
                    activation_restrictions: vec![],
                    activation_condition: None,
                    activator_who: None,
                    power_up_reduction: false,
                    x_cant_be_zero: false,
                    activation_cost_reduction: None,
                    activation_zones: ZoneMask::BATTLEFIELD,
                    cost_keyword: None,
                    intrinsic: false,
                    text: None,
                    grant_condition: None,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    span: Default::default(),
                })],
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
                tables,
                cards: vec![
                    bear,
                    joint_modal_spell,
                    diff_player_spell,
                    spree_spell,
                    modal_ability_art,
                ],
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
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 802).unwrap();
        state.set_active_player(PlayerId(0));
        state.set_phase(GamePhase::Main1);
        state.set_priority_player(PlayerId(0));
        state.set_decision(crate::action::DecisionState::Priority);

        let put_zone = |s: &mut GameState, def: CardDefId, zone: Zone| {
            let ts = s.allocate_timestamp();
            let id = s.insert_object(
                crate::state::GameObject::new(def, PlayerId(0), zone, ts, ObjectFlags::empty()),
                None,
            );
            match zone {
                Zone::Hand => s.player_mut(PlayerId(0)).unwrap().hand.push(id),
                Zone::Battlefield => s.player_mut(PlayerId(0)).unwrap().battlefield.push(id),
                _ => {}
            }
            s.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
            id
        };

        let joint_id = put_zone(&mut state, CardDefId(1), Zone::Hand);
        let diff_p_id = put_zone(&mut state, CardDefId(2), Zone::Hand);
        let spree_id = put_zone(&mut state, CardDefId(3), Zone::Hand);
        let art_id = put_zone(&mut state, CardDefId(4), Zone::Battlefield);

        // Give plenty of {U}, {R}, {C} for target checks on joint_modal & diff_player & ability
        state.player_mut(PlayerId(0)).unwrap().mana_pool = [0, 2, 0, 1, 0, 2];

        // different_player_targets_per_mode in 1v1 (only 1 opponent) -> uncastable
        assert!(can_cast_spell_option(&state, PlayerId(0), diff_p_id, 0).is_none());

        // Spree {1}{R} with only {1}{R} available (1 R + 1 C, cannot afford {R} mode) -> uncastable
        state.player_mut(PlayerId(0)).unwrap().mana_pool = [0, 2, 0, 1, 0, 1];
        assert!(can_cast_spell_option(&state, PlayerId(0), spree_id, 0).is_none());

        // Add one more {R} -> {1}{R}{R} pays base {1}{R} + Mode 0 {R} -> castable
        state.player_mut(PlayerId(0)).unwrap().mana_pool = [0, 2, 0, 2, 0, 1];
        assert!(can_cast_spell_option(&state, PlayerId(0), spree_id, 0).is_some());

        // 1 creature on battlefield -> joint other_target modal spell & modal ability both uncastable/unactivatable
        let _bear1 = put_zone(&mut state, CardDefId(0), Zone::Battlefield);
        assert!(can_cast_spell_option(&state, PlayerId(0), joint_id, 0).is_none());
        assert!(can_activate_ability(&state, PlayerId(0), art_id, 0).is_none());

        // 2 creatures on battlefield -> both joint other_target modal spell & modal ability become legal
        let _bear2 = put_zone(&mut state, CardDefId(0), Zone::Battlefield);
        assert!(can_cast_spell_option(&state, PlayerId(0), joint_id, 0).is_some());
        assert!(can_activate_ability(&state, PlayerId(0), art_id, 0).is_some());
    }

    #[test]
    fn synth_unsatisfiable_forage_ability_and_spell_rejected() {
        let mut tables = InternTables::default();
        tables.subtypes.push("Food".into());
        let food_sub = magic_ir::SubtypeId(0);

        // Card 0: Synth Food (CantBeSacrificed Food Artifact)
        let locked_food = CardDef {
            oracle_id: "o_synth_locked_food".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth LockedFood".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth LockedFood".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::ARTIFACT,
                    subtypes: SmallVec::from_slice(&[food_sub]),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Static(magic_ir::StaticAbility {
                    static_def: magic_ir::StaticDef {
                        body: magic_ir::StaticBody::Restriction {
                            affected: magic_ir::Affected::SelfObj,
                            restriction: magic_ir::RestrictionKind::CantBeSacrificed,
                        },
                        condition: None,
                    },
                    span: Default::default(),
                })],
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

        // Card 1: Synth ForageRelic ({0}: Forage (no mana cost))
        let forage_relic = CardDef {
            oracle_id: "o_synth_forage_relic".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth ForageRelic".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth ForageRelic".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::ARTIFACT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                    id: "forage".into(),
                    cost: vec![CostDef::Choice {
                        options: vec![],
                        forage: true,
                    }],
                    targets: vec![],
                    effect: vec![],
                    modal: None,
                    timing: Timing::Instant,
                    is_mana: false,
                    activation_restrictions: vec![],
                    activation_condition: None,
                    activator_who: None,
                    power_up_reduction: false,
                    x_cant_be_zero: false,
                    activation_cost_reduction: None,
                    activation_zones: ZoneMask::BATTLEFIELD,
                    cost_keyword: None,
                    intrinsic: false,
                    text: None,
                    grant_condition: None,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    span: Default::default(),
                })],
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

        // Card 2: Synth ForageSpell ({0} Sorcery with additional Forage cost)
        let forage_spell = CardDef {
            oracle_id: "o_synth_forage_spell".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth ForageSpell".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth ForageSpell".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![CostDef::Choice {
                        options: vec![],
                        forage: true,
                    }],
                    targets: vec![],
                    effect: vec![],
                    modal: None,
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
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
                tables,
                cards: vec![locked_food, forage_relic, forage_spell],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(1); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 803).unwrap();
        state.set_active_player(PlayerId(0));
        state.set_phase(GamePhase::Main1);
        state.set_priority_player(PlayerId(0));
        state.set_decision(crate::action::DecisionState::Priority);

        let ts1 = state.allocate_timestamp();
        let relic_id = state.insert_object(
            crate::state::GameObject::new(
                CardDefId(1),
                PlayerId(0),
                Zone::Battlefield,
                ts1,
                ObjectFlags::empty(),
            ),
            None,
        );
        state
            .player_mut(PlayerId(0))
            .unwrap()
            .battlefield
            .push(relic_id);

        let ts2 = state.allocate_timestamp();
        let food_id = state.insert_object(
            crate::state::GameObject::new(
                CardDefId(0),
                PlayerId(0),
                Zone::Battlefield,
                ts2,
                ObjectFlags::empty(),
            ),
            None,
        );
        state
            .player_mut(PlayerId(0))
            .unwrap()
            .battlefield
            .push(food_id);

        let ts3 = state.allocate_timestamp();
        let spell_id = state.insert_object(
            crate::state::GameObject::new(
                CardDefId(2),
                PlayerId(0),
                Zone::Hand,
                ts3,
                ObjectFlags::empty(),
            ),
            None,
        );
        state.player_mut(PlayerId(0)).unwrap().hand.push(spell_id);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);

        // With GY < 3 and only a CantBeSacrificed Food, both {0}-mana forage ability & spell are unpayable
        assert!(can_activate_ability(&state, PlayerId(0), relic_id, 0).is_none());
        assert!(can_cast_spell_option(&state, PlayerId(0), spell_id, 0).is_none());

        // Check AutoTapConstraints also holds empty candidates for the locked Food
        let cache = state.evaluate_board();
        let constraints = auto_tap_constraints_for_costs_cached(
            &state,
            PlayerId(0),
            spell_id,
            &[CostDef::Choice {
                options: vec![],
                forage: true,
            }],
            None,
            cache,
        );
        assert!(!constraints.is_satisfiable_cached(&state, PlayerId(0), cache));
    }

    #[test]
    fn synth_convoke_x_choice_and_setzero_legality() {
        use crate::action::DeckSpec;
        use crate::config::GameConfig;
        use magic_ir::{
            ActivatedAbility, Amount, CardDatabase, CardDef, CardLayout, Characteristics,
            CostDelta, CostDeltaMode, IR_V2_VERSION, InternTables, IrV2Bundle, KeywordAbility,
            KeywordId, PlayerFilter, PrintedPt, SpellAbility, SpellOrAbilityFilter, StaticAbility,
            StaticDef, SupertypeMask,
        };
        use std::sync::Arc;

        let mut tables = InternTables::default();
        tables.keywords.push("convoke".into());
        let kw_convoke = KeywordId(0);

        let kw_def_empty = |kw: KeywordId| KeywordDef {
            keyword: kw,
            cost: None,
            param: None,
            n: None,
            cost_defs: vec![],
            kicker_costs: vec![],
            equip_filter: None,
            enchant_filter: None,
            enchant_player: None,
            affinity_filter: None,
            cycling_filter: None,
            cycling_desc: None,
            prototype_spec: None,
            awaken_n: None,
            emerge_filter: None,
            champion_filter: None,
            devour_filter: None,
            devour_x: false,
            equip_allow_planeswalker: false,
            backup_ability_start_index: None,
            gift_kind: None,
            craft_materials: vec![],
            craft_any_number: false,
            craft_share_card_type: false,
            splice_filter: None,
            impending_n: None,
            landwalk_filter: None,
            suspend_x: false,
            equip_cost_reduction: None,
            dynamic_amount: None,
        };

        // 0: Synth Convoke Colossus ({X}{G}{W}, Convoke)
        let colossus = CardDef {
            oracle_id: "o_synth_colossus".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Convoke Colossus".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Convoke Colossus".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{X}{G}{W}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::G | ColorMask::W,
                    color_indicator: None,
                    pt: Some(PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Keyword(KeywordAbility {
                    keyword: kw_def_empty(kw_convoke),
                    id: None,
                    span: Default::default(),
                })],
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

        // 1: Synth Red Creature
        let red_cre = CardDef {
            oracle_id: "o_synth_red_cre".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Red Goblin".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Red Goblin".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{R}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: Some(PrintedPt::Fixed {
                        power: 1,
                        toughness: 1,
                    }),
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

        // 2: Synth Choice Aspirant ({W} + Choice([[Behold], [Mana({2})]]))
        let choice_aspirant = CardDef {
            oracle_id: "o_synth_choice_aspirant".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Choice Aspirant".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Choice Aspirant".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{W}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::W,
                    color_indicator: None,
                    pt: Some(PrintedPt::Fixed {
                        power: 2,
                        toughness: 2,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Static(StaticAbility {
                    static_def: StaticDef {
                        body: StaticBody::AdditionalCastCost {
                            costs: vec![CostDef::Choice {
                                options: vec![
                                    vec![CostDef::Behold {
                                        count: Box::new(Amount::Const { n: 1 }),
                                        filter: Box::new(magic_ir::ObjectFilter::default()),
                                        exile: false,
                                    }],
                                    vec![CostDef::Mana {
                                        cost: ManaCost::parse("{2}"),
                                        x_spend_colors: ColorMask::empty(),
                                        x_colored_only: false,
                                        x_max_one_per_color: false,
                                    }],
                                ],
                                forage: false,
                            }],
                        },
                        condition: None,
                    },
                    span: Default::default(),
                })],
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

        // 3: Synth Plains
        let plains = CardDef {
            oracle_id: "o_synth_plains".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Plains".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Plains".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Activated(ActivatedAbility {
                    id: "tap_w".into(),
                    cost: vec![CostDef::TapSelf],
                    targets: vec![],
                    effect: vec![magic_ir::EffectStep {
                        op: magic_ir::EffectOp::AddMana {
                            production: magic_ir::ManaProduction::Fixed {
                                symbols: smallvec::smallvec![ManaColor::W],
                            },
                            restriction: None,
                            restriction_spec: None,
                            retain_until_eot: false,
                            delayed_rider: None,
                        },
                        subject: magic_ir::Selector::SelfObj,
                        actor: None,
                        amount: None,
                        optional: None,
                        gate: None,
                        bind_as: None,
                        do_this_once_per_turn: false,
                        reflexive_trigger: None,
                        span: Default::default(),
                    }],
                    modal: None,
                    timing: Timing::Mana,
                    is_mana: true,
                    activation_restrictions: vec![],
                    activation_condition: None,
                    activator_who: None,
                    power_up_reduction: false,
                    x_cant_be_zero: false,
                    activation_cost_reduction: None,
                    activation_zones: ZoneMask::BATTLEFIELD,
                    cost_keyword: None,
                    intrinsic: true,
                    text: None,
                    grant_condition: None,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    span: Default::default(),
                })],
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

        // 4: Synth SetZero X CantBeZero ({X}{R}, x_cant_be_zero: true)
        let x_nonzero_spell = CardDef {
            oracle_id: "o_synth_x_nonzero".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth X NonZero".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth X NonZero".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{X}{R}"),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::R,
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![],
                    targets: vec![],
                    effect: vec![],
                    modal: None,
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: true,
                    span: Default::default(),
                })],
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

        // 5: Synth SetZero Emblem (SetZero for all your spells)
        let set_zero_perm = CardDef {
            oracle_id: "o_synth_setzero".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth SetZero Relay".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth SetZero Relay".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::ARTIFACT,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Static(StaticAbility {
                    static_def: StaticDef {
                        body: StaticBody::CostModifier {
                            affects: SpellOrAbilityFilter::Spell {
                                filter: Box::new(magic_ir::ObjectFilter::default()),
                                alt_cost_keyword: None,
                            },
                            delta: CostDelta {
                                mode: CostDeltaMode::SetZero,
                                generic: 0,
                                colored: SmallVec::new(),
                                hybrid_colored: SmallVec::new(),
                                per: None,
                                max_reduction: None,
                                min_total_mana: None,
                                colored_only: false,
                                per_target_life: None,
                                additional_costs: vec![],
                            },
                            who: PlayerFilter {
                                relation: magic_ir::PlayerRelation::You,
                            },
                            who_enchanted_player: false,
                            active_zones: ZoneMask::empty(),
                        },
                        condition: None,
                    },
                    span: Default::default(),
                })],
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

        // 6: Synth NonMana X Scanner ({0} Sorcery, additional cost ExileFrom(GY, total_mana_value_equals_x: true) + target creature with divide_total: X, min: 1)
        let x_scan_spell = CardDef {
            oracle_id: "o_synth_x_scan".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth X Scan".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth X Scan".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::SORCERY,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Spell(SpellAbility {
                    id: None,
                    additional_costs: vec![CostDef::ExileFrom {
                        zone: Zone::Graveyard,
                        count: Box::new(Amount::Const { n: 0 }),
                        target: None,
                        from_top: false,
                        any_graveyard: false,
                        single_graveyard: false,
                        min_total_mana_value: None,
                        min_total_mana_value_amount: None,
                        min_colored_mana_symbols: None,
                        collect_evidence: false,
                        one_or_more: false,
                        total_mana_value_equals_x: true,
                        and_other_same_name_count: None,
                    }],
                    targets: vec![TargetSpec {
                        kind: magic_ir::TargetKind::Object,
                        filter: magic_ir::ObjectFilter {
                            types_any: CardTypeMask::CREATURE,
                            ..Default::default()
                        },
                        player: None,
                        min: 1,
                        max: 1,
                        same_owner: false,
                        condition: None,
                        other_target: false,
                        divide_total: Some(Box::new(Amount::X)),
                        with_single_target: false,
                        dynamic_count: None,
                        dynamic_up_to: false,
                        max_total_mana_value: None,
                        also_spells: false,
                        per_opponent: false,
                        per_player: false,
                        different_controllers: false,
                        chosen_by_event_player: false,
                        shares_card_type_with_target: None,
                        sharing: None,
                        zones: ZoneMask::BATTLEFIELD,
                    }],
                    effect: vec![],
                    modal: None,
                    cast_restrictions: vec![],
                    cast_condition: None,
                    x_cant_be_zero: false,
                    span: Default::default(),
                })],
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
                tables,
                cards: vec![
                    colossus,
                    red_cre,
                    choice_aspirant,
                    plains,
                    x_nonzero_spell,
                    set_zero_perm,
                    x_scan_spell,
                ],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(1); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 804).unwrap();
        state.set_active_player(PlayerId(0));
        state.set_phase(GamePhase::Main1);
        state.set_priority_player(PlayerId(0));
        state.set_decision(crate::action::DecisionState::Priority);

        fn spawn(state: &mut GameState, def: CardDefId, zone: Zone) -> ObjectId {
            let ts = state.allocate_timestamp();
            let id = state.insert_object(
                crate::state::GameObject::new(def, PlayerId(0), zone, ts, ObjectFlags::empty()),
                None,
            );
            let p = state.player_mut(PlayerId(0)).unwrap();
            match zone {
                Zone::Battlefield => p.battlefield.push(id),
                Zone::Hand => p.hand.push(id),
                Zone::Graveyard => p.graveyard.push(id),
                _ => {}
            }
            id
        }

        let colossus_id = spawn(&mut state, CardDefId(0), Zone::Hand);
        let aspirant_id = spawn(&mut state, CardDefId(2), Zone::Hand);
        let x_nz_id = spawn(&mut state, CardDefId(4), Zone::Hand);
        let x_scan_id = spawn(&mut state, CardDefId(6), Zone::Hand);
        for _ in 0..4 {
            spawn(&mut state, CardDefId(1), Zone::Battlefield);
        }
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);

        // 1. Bug N: Convoke {X}{G}{W} with 0 lands and 4 Red creatures ONLY -> None!
        assert!(can_cast_spell_option(&state, PlayerId(0), colossus_id, 0).is_none());

        // 2. Bug O: Choice Aspirant ({W} + Choice([[Behold], [Mana({2})]]))
        // With 1 Plains -> None; with 3 Plains -> Some
        let _p1 = spawn(&mut state, CardDefId(3), Zone::Battlefield);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
        assert!(can_cast_spell_option(&state, PlayerId(0), aspirant_id, 0).is_none());
        let _p2 = spawn(&mut state, CardDefId(3), Zone::Battlefield);
        let _p3 = spawn(&mut state, CardDefId(3), Zone::Battlefield);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
        assert!(can_cast_spell_option(&state, PlayerId(0), aspirant_id, 0).is_some());

        // 3. Bug K: X=0 fails (divide_total: X, min: 1), X=1 passes via 1..=max_scan when GY has MV=1 Red creature
        assert!(can_cast_spell_option(&state, PlayerId(0), x_scan_id, 0).is_none());
        spawn(&mut state, CardDefId(1), Zone::Graveyard);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
        assert!(can_cast_spell_option(&state, PlayerId(0), x_scan_id, 0).is_some());

        // 4. Bug K: SetZero + x_cant_be_zero -> rejected per CR 107.3b!
        spawn(&mut state, CardDefId(5), Zone::Battlefield);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
        assert!(can_cast_spell_option(&state, PlayerId(0), x_nz_id, 0).is_none());
    }

    #[test]
    fn synth_non_mana_tap_self_plus_tap_others_and_auto_tap_reservation() {
        let draw_step = magic_ir::EffectStep {
            subject: magic_ir::Selector::Player {
                filter: magic_ir::PlayerFilter {
                    relation: magic_ir::PlayerRelation::You,
                },
            },
            op: magic_ir::EffectOp::Draw {
                up_to: false,
                reveal_drawn: false,
            },
            actor: None,
            amount: Some(Box::new(magic_ir::Amount::Const { n: 1 })),
            optional: None,
            gate: None,
            bind_as: None,
            do_this_once_per_turn: false,
            reflexive_trigger: None,
            span: Default::default(),
        };
        let make_cre_with_ability = |name: &str, abilities: Vec<AbilityDef>| CardDef {
            oracle_id: format!("o_{name}"),
            compiler_version: 46,
            text_hash: "0".into(),
            name: name.into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: name.into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::parse("{G}"),
                    types: CardTypeMask::CREATURE,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors: ColorMask::G,
                    color_indicator: None,
                    pt: Some(magic_ir::PrintedPt::Fixed {
                        power: 1,
                        toughness: 1,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities,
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
        let mk_non_mana_ab = |cost: Vec<CostDef>, effect: Vec<magic_ir::EffectStep>| {
            AbilityDef::Activated(magic_ir::ActivatedAbility {
                id: "ab".into(),
                cost,
                targets: vec![],
                effect,
                modal: None,
                timing: magic_ir::Timing::Instant,
                is_mana: false,
                activation_restrictions: vec![],
                activation_condition: None,
                activator_who: None,
                power_up_reduction: false,
                x_cant_be_zero: false,
                activation_cost_reduction: None,
                activation_zones: Default::default(),
                cost_keyword: None,
                intrinsic: false,
                text: None,
                grant_condition: None,
                x_spend_colors: ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
                span: Default::default(),
            })
        };

        let untapped_cre = Box::new(magic_ir::ObjectFilter {
            types_any: CardTypeMask::CREATURE,
            controller: Some(magic_ir::RelativeControl::You),
            flags: magic_ir::FilterFlags::UNTAPPED,
            ..Default::default()
        });
        let tapped_cre = Box::new(magic_ir::ObjectFilter {
            types_any: CardTypeMask::CREATURE,
            controller: Some(magic_ir::RelativeControl::You),
            flags: magic_ir::FilterFlags::TAPPED,
            ..Default::default()
        });

        let draw_mage = make_cre_with_ability(
            "Synth Draw Mage",
            vec![mk_non_mana_ab(
                vec![
                    CostDef::TapSelf,
                    CostDef::TapOthers {
                        count: Box::new(magic_ir::Amount::Const { n: 1 }),
                        filter: untapped_cre.clone(),
                        share_creature_type: false,
                    },
                ],
                vec![draw_step.clone()],
            )],
        );
        let taxed_mage = make_cre_with_ability(
            "Synth Taxed Mage",
            vec![mk_non_mana_ab(
                vec![
                    CostDef::Mana {
                        cost: ManaCost::parse("{1}"),
                        x_spend_colors: ColorMask::empty(),
                        x_colored_only: false,
                        x_max_one_per_color: false,
                    },
                    CostDef::TapSelf,
                    CostDef::TapOthers {
                        count: Box::new(magic_ir::Amount::Const { n: 1 }),
                        filter: untapped_cre,
                        share_creature_type: false,
                    },
                ],
                vec![draw_step.clone()],
            )],
        );
        let untap_twin = make_cre_with_ability(
            "Synth Untap Twin",
            vec![mk_non_mana_ab(
                vec![
                    CostDef::UntapSelf { via_symbol: true },
                    CostDef::UntapOthers {
                        count: Box::new(magic_ir::Amount::Const { n: 1 }),
                        filter: tapped_cre,
                    },
                ],
                vec![draw_step],
            )],
        );
        let mana_elf = make_cre_with_ability(
            "Synth Mana Elf",
            vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                id: "elf_mana".into(),
                cost: vec![CostDef::TapSelf],
                targets: vec![],
                effect: vec![magic_ir::EffectStep {
                    subject: magic_ir::Selector::SelfObj,
                    op: magic_ir::EffectOp::AddMana {
                        production: magic_ir::ManaProduction::Fixed {
                            symbols: SmallVec::from_slice(&[magic_ir::ManaColor::G]),
                        },
                        restriction: None,
                        restriction_spec: None,
                        retain_until_eot: false,
                        delayed_rider: None,
                    },
                    actor: None,
                    amount: None,
                    optional: None,
                    gate: None,
                    bind_as: None,
                    do_this_once_per_turn: false,
                    reflexive_trigger: None,
                    span: Default::default(),
                }],
                modal: None,
                timing: magic_ir::Timing::Mana,
                is_mana: true,
                activation_restrictions: vec![],
                activation_condition: None,
                activator_who: None,
                power_up_reduction: false,
                x_cant_be_zero: false,
                activation_cost_reduction: None,
                activation_zones: Default::default(),
                cost_keyword: None,
                intrinsic: false,
                text: None,
                grant_condition: None,
                x_spend_colors: ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
                span: Default::default(),
            })],
        );
        let vanilla_bear = make_cre_with_ability("Synth Vanilla Bear", vec![]);
        let plains = CardDef {
            oracle_id: "o_synth_plains_p".into(),
            compiler_version: 46,
            text_hash: "0".into(),
            name: "Synth Plains".into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: "Synth Plains".into(),
                characteristics: Characteristics {
                    mana_cost: ManaCost::default(),
                    types: CardTypeMask::LAND,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::BASIC,
                    colors: ColorMask::empty(),
                    color_indicator: None,
                    pt: None,
                    loyalty: None,
                    defense: None,
                },
                abilities: vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                    id: "w_mana".into(),
                    cost: vec![CostDef::TapSelf],
                    targets: vec![],
                    effect: vec![magic_ir::EffectStep {
                        subject: magic_ir::Selector::SelfObj,
                        op: magic_ir::EffectOp::AddMana {
                            production: magic_ir::ManaProduction::Fixed {
                                symbols: SmallVec::from_slice(&[magic_ir::ManaColor::W]),
                            },
                            restriction: None,
                            restriction_spec: None,
                            retain_until_eot: false,
                            delayed_rider: None,
                        },
                        actor: None,
                        amount: None,
                        optional: None,
                        gate: None,
                        bind_as: None,
                        do_this_once_per_turn: false,
                        reflexive_trigger: None,
                        span: Default::default(),
                    }],
                    modal: None,
                    timing: magic_ir::Timing::Mana,
                    is_mana: true,
                    activation_restrictions: vec![],
                    activation_condition: None,
                    activator_who: None,
                    power_up_reduction: false,
                    x_cant_be_zero: false,
                    activation_cost_reduction: None,
                    activation_zones: Default::default(),
                    cost_keyword: None,
                    intrinsic: false,
                    text: None,
                    grant_condition: None,
                    x_spend_colors: ColorMask::empty(),
                    x_colored_only: false,
                    x_max_one_per_color: false,
                    span: Default::default(),
                })],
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
                cards: vec![
                    draw_mage,
                    taxed_mage,
                    untap_twin,
                    mana_elf,
                    vanilla_bear,
                    plains,
                ],
                decks: vec![],
            })
            .unwrap(),
        );
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(4); 20],
            sideboard: vec![],
        };
        let spawn = |state: &mut GameState, def: CardDefId| -> ObjectId {
            let ts = state.allocate_timestamp();
            let id = state.insert_object(
                crate::state::GameObject::new(
                    def,
                    PlayerId(0),
                    Zone::Battlefield,
                    ts,
                    ObjectFlags::empty(),
                ),
                None,
            );
            state.player_mut(PlayerId(0)).unwrap().battlefield.push(id);
            state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
            id
        };

        // Case A: Synth Draw Mage alone vs with Synth Vanilla Bear
        {
            let mut state = GameState::new(
                Arc::clone(&db),
                GameConfig::standard_1v1(),
                &[deck.clone(), deck.clone()],
                805,
            )
            .unwrap();
            state.set_active_player(PlayerId(0));
            state.set_phase(GamePhase::Main1);
            state.set_priority_player(PlayerId(0));
            state.set_decision(crate::action::DecisionState::Priority);

            let mage_id = spawn(&mut state, CardDefId(0));
            assert!(can_activate_ability(&state, PlayerId(0), mage_id, 0).is_none());

            let bear_id = spawn(&mut state, CardDefId(4));
            assert!(can_activate_ability(&state, PlayerId(0), mage_id, 0).is_some());
            crate::casting::begin_activate_ability(&mut state, PlayerId(0), mage_id, 0).unwrap();
            if matches!(
                state.decision(),
                crate::action::DecisionState::Prompt { .. }
            ) {
                let prompt_id = state.pending_prompt().unwrap().prompt_id;
                crate::choices::apply_choice_answer(
                    &mut state,
                    PlayerId(0),
                    prompt_id,
                    crate::action::ChoiceAnswer::PickObject { id: bear_id },
                )
                .unwrap();
            }
            assert!(
                state
                    .object(mage_id)
                    .unwrap()
                    .flags
                    .contains(ObjectFlags::TAPPED)
            );
            assert!(
                state
                    .object(bear_id)
                    .unwrap()
                    .flags
                    .contains(ObjectFlags::TAPPED)
            );
            assert_eq!(state.stack().len(), 1);
        }

        // Case B: Synth Taxed Mage ({1}, {T}, Tap creature) + 1 Synth Mana Elf -> false; + Synth Plains -> true & taps Plains (not Elf)
        {
            let mut state = GameState::new(
                Arc::clone(&db),
                GameConfig::standard_1v1(),
                &[deck.clone(), deck.clone()],
                806,
            )
            .unwrap();
            state.set_active_player(PlayerId(0));
            state.set_phase(GamePhase::Main1);
            state.set_priority_player(PlayerId(0));
            state.set_decision(crate::action::DecisionState::Priority);

            let taxed_id = spawn(&mut state, CardDefId(1));
            let elf_id = spawn(&mut state, CardDefId(3));
            assert!(can_activate_ability(&state, PlayerId(0), taxed_id, 0).is_none());

            let plains_id = spawn(&mut state, CardDefId(5));
            assert!(can_activate_ability(&state, PlayerId(0), taxed_id, 0).is_some());

            crate::casting::begin_activate_ability(&mut state, PlayerId(0), taxed_id, 0).unwrap();
            let cast_acts = crate::casting::legal_casting_actions(&state, PlayerId(0));
            assert!(!cast_acts.iter().any(|a| matches!(
                a,
                crate::action::Action::TapMana { object, .. } if *object == elf_id
            )));
            crate::casting::apply_casting_action(
                &mut state,
                PlayerId(0),
                &crate::action::Action::AutoPayMana,
            )
            .unwrap();
            if matches!(
                state.decision(),
                crate::action::DecisionState::Prompt { .. }
            ) {
                let prompt_id = state.pending_prompt().unwrap().prompt_id;
                crate::choices::apply_choice_answer(
                    &mut state,
                    PlayerId(0),
                    prompt_id,
                    crate::action::ChoiceAnswer::PickObject { id: elf_id },
                )
                .unwrap();
            }
            assert!(
                state
                    .object(plains_id)
                    .unwrap()
                    .flags
                    .contains(ObjectFlags::TAPPED)
            );
            assert!(
                state
                    .object(taxed_id)
                    .unwrap()
                    .flags
                    .contains(ObjectFlags::TAPPED)
            );
            assert!(
                state
                    .object(elf_id)
                    .unwrap()
                    .flags
                    .contains(ObjectFlags::TAPPED)
            );
            assert_eq!(state.stack().len(), 1);
        }

        // Case C: Synth Untap Twin ({Q}, Untap tapped creature) tapped alone -> false; with 2nd tapped creature -> true
        {
            let mut state =
                GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 807).unwrap();
            state.set_active_player(PlayerId(0));
            state.set_phase(GamePhase::Main1);
            state.set_priority_player(PlayerId(0));
            state.set_decision(crate::action::DecisionState::Priority);

            let twin_id = spawn(&mut state, CardDefId(2));
            state
                .object_mut(twin_id)
                .unwrap()
                .flags
                .insert(ObjectFlags::TAPPED);
            state.mark_dirty(crate::state::DirtyMask::TAPPED);
            assert!(can_activate_ability(&state, PlayerId(0), twin_id, 0).is_none());

            let bear_id = spawn(&mut state, CardDefId(4));
            state
                .object_mut(bear_id)
                .unwrap()
                .flags
                .insert(ObjectFlags::TAPPED);
            state.mark_dirty(crate::state::DirtyMask::TAPPED);
            assert!(can_activate_ability(&state, PlayerId(0), twin_id, 0).is_some());
        }
    }

    fn perf_make_kw(kw: KeywordId, cost: Option<ManaCost>, cost_defs: Vec<CostDef>) -> KeywordDef {
        KeywordDef {
            keyword: kw,
            cost,
            param: None,
            n: None,
            cost_defs,
            kicker_costs: vec![],
            equip_filter: None,
            enchant_filter: None,
            enchant_player: None,
            affinity_filter: None,
            cycling_filter: None,
            cycling_desc: None,
            prototype_spec: None,
            awaken_n: None,
            emerge_filter: None,
            champion_filter: None,
            devour_filter: None,
            devour_x: false,
            equip_allow_planeswalker: false,
            backup_ability_start_index: None,
            gift_kind: None,
            craft_materials: vec![],
            craft_any_number: false,
            craft_share_card_type: false,
            splice_filter: None,
            impending_n: None,
            landwalk_filter: None,
            suspend_x: false,
            equip_cost_reduction: None,
            dynamic_amount: None,
        }
    }

    fn perf_make_card(
        name: &str,
        mana_cost: ManaCost,
        types: CardTypeMask,
        colors: ColorMask,
        pt: Option<(i32, i32)>,
        abilities: Vec<AbilityDef>,
    ) -> CardDef {
        CardDef {
            oracle_id: format!("o_perf_{name}"),
            compiler_version: 46,
            text_hash: "0".into(),
            name: name.into(),
            layout: CardLayout::Normal,
            faces: vec![FaceDef {
                name: name.into(),
                characteristics: Characteristics {
                    mana_cost,
                    types,
                    subtypes: SmallVec::new(),
                    supertypes: SupertypeMask::empty(),
                    colors,
                    color_indicator: None,
                    pt: pt.map(|(p, t)| magic_ir::PrintedPt::Fixed {
                        power: p,
                        toughness: t,
                    }),
                    loyalty: None,
                    defense: None,
                },
                abilities,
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
        }
    }

    fn perf_make_spell(
        name: &str,
        cost_str: &str,
        types: CardTypeMask,
        colors: ColorMask,
        additional_costs: Vec<CostDef>,
        x_cant_be_zero: bool,
        extra_abilities: Vec<AbilityDef>,
    ) -> CardDef {
        let mut abilities = vec![AbilityDef::Spell(SpellAbility {
            id: None,
            additional_costs,
            targets: vec![],
            effect: vec![],
            modal: None,
            cast_restrictions: vec![],
            cast_condition: None,
            x_cant_be_zero,
            span: Default::default(),
        })];
        abilities.extend(extra_abilities);
        perf_make_card(
            name,
            ManaCost::parse(cost_str),
            types,
            colors,
            if types.contains(CardTypeMask::CREATURE) {
                Some((2, 2))
            } else {
                None
            },
            abilities,
        )
    }

    fn perf_make_land(name: &str, color: magic_ir::ManaColor) -> CardDef {
        perf_make_card(
            name,
            ManaCost::default(),
            CardTypeMask::LAND,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                id: "mana".into(),
                cost: vec![CostDef::TapSelf],
                targets: vec![],
                effect: vec![magic_ir::EffectStep {
                    subject: magic_ir::Selector::SelfObj,
                    op: magic_ir::EffectOp::AddMana {
                        production: magic_ir::ManaProduction::Fixed {
                            symbols: SmallVec::from_slice(&[color]),
                        },
                        restriction: None,
                        restriction_spec: None,
                        retain_until_eot: false,
                        delayed_rider: None,
                    },
                    actor: None,
                    amount: None,
                    optional: None,
                    gate: None,
                    bind_as: None,
                    do_this_once_per_turn: false,
                    reflexive_trigger: None,
                    span: Default::default(),
                }],
                modal: None,
                timing: magic_ir::Timing::Mana,
                is_mana: true,
                activation_restrictions: vec![],
                activation_condition: None,
                activator_who: None,
                power_up_reduction: false,
                x_cant_be_zero: false,
                activation_cost_reduction: None,
                activation_zones: Default::default(),
                cost_keyword: None,
                intrinsic: false,
                text: None,
                grant_condition: None,
                x_spend_colors: ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
                span: Default::default(),
            })],
        )
    }

    fn perf_spawn(state: &mut GameState, player: PlayerId, def: CardDefId, zone: Zone) -> ObjectId {
        let ts = state.allocate_timestamp();
        let oid = state.insert_object(
            crate::state::GameObject::new(def, player, zone, ts, ObjectFlags::empty()),
            None,
        );
        let p = state.player_mut(player).unwrap();
        match zone {
            Zone::Hand => p.hand.push(oid),
            Zone::Battlefield => p.battlefield.push(oid),
            Zone::Graveyard => p.graveyard.push(oid),
            Zone::Exile => p.exile.push(oid),
            Zone::Library => p.library.push(oid),
            Zone::Command => p.command.push(oid),
            Zone::Stack => {}
        }
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
        oid
    }

    fn perf_clear_hand(state: &mut GameState, player: PlayerId) {
        let hand_ids: Vec<ObjectId> = state.player(player).unwrap().hand.clone();
        for id in hand_ids {
            let _ = crate::zones::move_object(
                state,
                id,
                Zone::Library,
                crate::zones::MoveRawOptions::default(),
                None,
            )
            .unwrap();
        }
    }

    fn assert_collect_priority_parity(state: &GameState, player: PlayerId, label: &str) {
        let cache = state.evaluate_board();
        let actual = collect_priority_actions(state, player);

        let mut actual_casts: Vec<(ObjectId, u16, Zone)> = actual
            .iter()
            .filter_map(|a| match a {
                Action::BeginCast {
                    object,
                    option_id,
                    from_zone,
                } => Some((*object, *option_id, *from_zone)),
                _ => None,
            })
            .collect();
        actual_casts.sort_by_key(|(o, opt, z)| (*o, *opt, *z as u8));

        let mut expected_casts: Vec<(ObjectId, u16, Zone)> = Vec::new();
        let p = state.player(player).unwrap();
        let mut spell_zones: Vec<(ObjectId, Zone)> = Vec::new();
        for &id in &p.hand {
            spell_zones.push((id, Zone::Hand));
        }
        for &id in &p.command {
            spell_zones.push((id, Zone::Command));
        }
        for &id in &p.exile {
            spell_zones.push((id, Zone::Exile));
        }
        for &id in &p.graveyard {
            spell_zones.push((id, Zone::Graveyard));
        }
        if let Some(&top) = p.library.last() {
            spell_zones.push((top, Zone::Library));
        }
        for (oid, _zone) in spell_zones {
            for opt in enumerate_cast_options_cached(state, player, oid, cache) {
                if let Some(valid) = can_cast_spell_option_with(state, player, oid, opt, cache) {
                    expected_casts.push((oid, valid.option_id, valid.from_zone));
                }
            }
        }
        expected_casts.sort_by_key(|(o, opt, z)| (*o, *opt, *z as u8));
        assert_eq!(
            actual_casts, expected_casts,
            "BeginCast parity mismatch ({label})"
        );

        let mut actual_acts: Vec<(ObjectId, u16)> = actual
            .iter()
            .filter_map(|a| match a {
                Action::BeginActivate {
                    object,
                    ability_index,
                } => Some((*object, *ability_index)),
                _ => None,
            })
            .collect();
        actual_acts.sort_by_key(|(o, idx)| (*o, *idx));

        let mut expected_acts: Vec<(ObjectId, u16)> = Vec::new();
        for &oid in p
            .battlefield
            .iter()
            .chain(p.hand.iter())
            .chain(p.graveyard.iter())
            .chain(
                state
                    .players()
                    .iter()
                    .filter(|o| o.id != player)
                    .flat_map(|o| &o.battlefield),
            )
        {
            for res in resolve_activated_abilities_cached(state, oid, cache) {
                if can_activate_ability_cached(state, player, oid, res.ability_index, cache)
                    .is_some()
                {
                    expected_acts.push((oid, res.ability_index));
                }
            }
        }
        expected_acts.sort_by_key(|(o, idx)| (*o, *idx));
        assert_eq!(
            actual_acts, expected_acts,
            "BeginActivate parity mismatch ({label})"
        );
    }

    #[test]
    fn synth_perf_collect_priority_actions_parity_aids_and_discounts() {
        let mut tables = InternTables::default();
        tables.keywords.push("convoke".into());
        let kw_convoke = KeywordId(0);
        tables.keywords.push("improvise".into());
        let kw_improvise = KeywordId(1);
        tables.keywords.push("delve".into());
        let kw_delve = KeywordId(2);
        tables.keywords.push("emerge".into());
        let kw_emerge = KeywordId(3);

        // Card 0: Plains, Card 1: Island, Card 2: Swamp
        let plains = perf_make_land("Synth Plains", magic_ir::ManaColor::W);
        let island = perf_make_land("Synth Island", magic_ir::ManaColor::U);
        let swamp = perf_make_land("Synth Swamp", magic_ir::ManaColor::B);
        // Card 3: Green creature token/body for Convoke + Emerge sacrifice
        let green_cre = perf_make_card(
            "Synth Elk",
            ManaCost::parse("{3}{G}"),
            CardTypeMask::CREATURE,
            ColorMask::G,
            Some((3, 3)),
            vec![],
        );
        // Card 4: Vanilla non-mana Artifact for Improvise
        let relic = perf_make_card(
            "Synth Relic",
            ManaCost::parse("{0}"),
            CardTypeMask::ARTIFACT,
            ColorMask::empty(),
            None,
            vec![],
        );
        // Card 5: Convoke {3}{G}
        let convoke_spell = perf_make_spell(
            "Synth Convoke Call",
            "{3}{G}",
            CardTypeMask::SORCERY,
            ColorMask::G,
            vec![],
            false,
            vec![AbilityDef::Keyword(KeywordAbility {
                keyword: perf_make_kw(kw_convoke, None, vec![]),
                id: None,
                span: Default::default(),
            })],
        );
        // Card 6: Improvise {4}{U}
        let improvise_spell = perf_make_spell(
            "Synth Improvise Draw",
            "{4}{U}",
            CardTypeMask::SORCERY,
            ColorMask::U,
            vec![],
            false,
            vec![AbilityDef::Keyword(KeywordAbility {
                keyword: perf_make_kw(kw_improvise, None, vec![]),
                id: None,
                span: Default::default(),
            })],
        );
        // Card 7: Delve {4}{B}
        let delve_spell = perf_make_spell(
            "Synth Delve Cut",
            "{4}{B}",
            CardTypeMask::SORCERY,
            ColorMask::B,
            vec![],
            false,
            vec![AbilityDef::Keyword(KeywordAbility {
                keyword: perf_make_kw(kw_delve, None, vec![]),
                id: None,
                span: Default::default(),
            })],
        );
        // Card 8: Emerge {5} / emerge {2}{G}
        let emerge_cre = perf_make_spell(
            "Synth Emerge Fiend",
            "{5}",
            CardTypeMask::CREATURE,
            ColorMask::empty(),
            vec![],
            false,
            vec![AbilityDef::Keyword(KeywordAbility {
                keyword: perf_make_kw(kw_emerge, Some(ManaCost::parse("{2}{G}")), vec![]),
                id: None,
                span: Default::default(),
            })],
        );
        // Card 9: Defiler enchantment ({R} -> 2 life for Red creature spells)
        let defiler_perm = perf_make_card(
            "Synth Red Defiler",
            ManaCost::parse("{3}{R}"),
            CardTypeMask::ENCHANTMENT,
            ColorMask::R,
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::DefilerCostReduction {
                        color: magic_ir::ManaColor::R,
                        life_amount: 2,
                        filter: Box::new(magic_ir::ObjectFilter {
                            types_any: CardTypeMask::CREATURE,
                            ..Default::default()
                        }),
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        // Card 10: Red creature {1}{R} (tests Defiler reduction)
        let red_cre = perf_make_spell(
            "Synth Red Hound",
            "{1}{R}",
            CardTypeMask::CREATURE,
            ColorMask::R,
            vec![],
            false,
            vec![],
        );
        // Card 11: Commander {W}
        let cmd_cre = perf_make_spell(
            "Synth White Commander",
            "{W}",
            CardTypeMask::CREATURE,
            ColorMask::W,
            vec![],
            false,
            vec![],
        );
        // Card 12: CommanderTaxAsLife static perm
        let tax_life_perm = perf_make_card(
            "Synth Tax Idol",
            ManaCost::parse("{2}"),
            CardTypeMask::ARTIFACT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::CommanderTaxAsLife { life_per_cast: 2 },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        // Card 13: SetZero static perm for Sorceries
        let set_zero_perm = perf_make_card(
            "Synth Omniscience Lens",
            ManaCost::parse("{6}"),
            CardTypeMask::ENCHANTMENT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::CostModifier {
                        affects: magic_ir::SpellOrAbilityFilter::Spell {
                            filter: Box::new(magic_ir::ObjectFilter {
                                types_any: CardTypeMask::SORCERY,
                                ..Default::default()
                            }),
                            alt_cost_keyword: None,
                        },
                        delta: magic_ir::CostDelta {
                            mode: magic_ir::CostDeltaMode::SetZero,
                            generic: 0,
                            per: None,
                            additional_costs: vec![],
                            colored: SmallVec::new(),
                            hybrid_colored: SmallVec::new(),
                            colored_only: false,
                            min_total_mana: None,
                            max_reduction: None,
                            per_target_life: None,
                        },
                        who: magic_ir::PlayerFilter {
                            relation: magic_ir::PlayerRelation::You,
                        },
                        who_enchanted_player: false,
                        active_zones: ZoneMask::empty(),
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        // Card 14: Big unaffordable / SetZero Sorcery {8}{W}{W}
        let big_sorc = perf_make_spell(
            "Synth Titanic Decree",
            "{8}{W}{W}",
            CardTypeMask::SORCERY,
            ColorMask::W,
            vec![],
            false,
            vec![],
        );
        // Card 15: Phyrexian {W/P}
        let phyr_sorc = perf_make_spell(
            "Synth Phyr Probe",
            "{W/P}",
            CardTypeMask::SORCERY,
            ColorMask::W,
            vec![],
            false,
            vec![],
        );
        // Card 16: Hybrid {W/U}
        let hyb_sorc = perf_make_spell(
            "Synth Hybrid Bolt",
            "{W/U}",
            CardTypeMask::SORCERY,
            ColorMask::W | ColorMask::U,
            vec![],
            false,
            vec![],
        );
        // Card 17: CostDef::Choice { [Mana({5}), Discard(1)] } base {0}
        let choice_sorc = perf_make_spell(
            "Synth Choice Rite",
            "{0}",
            CardTypeMask::SORCERY,
            ColorMask::empty(),
            vec![CostDef::Choice {
                options: vec![
                    vec![CostDef::Mana {
                        cost: ManaCost::parse("{5}"),
                        x_spend_colors: ColorMask::empty(),
                        x_colored_only: false,
                        x_max_one_per_color: false,
                    }],
                    vec![CostDef::Discard {
                        count: Box::new(magic_ir::Amount::Const { n: 1 }),
                        target: None,
                        random: false,
                        same_name_pair: false,
                        same_name_as_controlled: None,
                        different_names: false,
                    }],
                ],
                forage: false,
            }],
            false,
            vec![],
        );
        // Card 18: {X}{W} (x_cant_be_zero = false) & Card 19: {X}{W} (x_cant_be_zero = true)
        let x0_sorc = perf_make_spell(
            "Synth X Zero OK",
            "{X}{W}",
            CardTypeMask::SORCERY,
            ColorMask::W,
            vec![],
            false,
            vec![],
        );
        let x1_sorc = perf_make_spell(
            "Synth X Cant Be Zero",
            "{X}{W}",
            CardTypeMask::SORCERY,
            ColorMask::W,
            vec![],
            true,
            vec![],
        );

        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables,
                cards: vec![
                    plains,
                    island,
                    swamp,
                    green_cre,
                    relic,
                    convoke_spell,
                    improvise_spell,
                    delve_spell,
                    emerge_cre,
                    defiler_perm,
                    red_cre,
                    cmd_cre,
                    tax_life_perm,
                    set_zero_perm,
                    big_sorc,
                    phyr_sorc,
                    hyb_sorc,
                    choice_sorc,
                    x0_sorc,
                    x1_sorc,
                ],
                decks: vec![],
            })
            .unwrap(),
        );
        let d0 = DeckSpec {
            commanders: vec![CardDefId(11)],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let d1 = DeckSpec {
            commanders: vec![CardDefId(11)],
            mainboard: vec![CardDefId(0); 20],
            sideboard: vec![],
        };
        let mut state =
            GameState::new(Arc::clone(&db), GameConfig::commander(2), &[d0, d1], 777).unwrap();
        state.set_active_player(PlayerId(0));
        state.set_phase(GamePhase::Main1);
        state.set_priority_player(PlayerId(0));
        state.set_decision(crate::action::DecisionState::Priority);
        perf_clear_hand(&mut state, PlayerId(0));

        // Put one of each test spell into Hand
        for def_idx in [5u32, 6, 7, 8, 10, 14, 15, 16, 17, 18, 19] {
            perf_spawn(&mut state, PlayerId(0), CardDefId(def_idx), Zone::Hand);
        }

        // Baseline: empty BF, 0 mana -> Choice (discard branch) & Phyrexian ({W/P}) castable; rest pruned!
        assert_collect_priority_parity(&state, PlayerId(0), "baseline empty bf");

        // Convoke (4 green creatures) + Improvise (4 artifacts) + Delve (4 GY) + 1 Island + 1 Swamp + 1 Plains
        for _ in 0..4 {
            perf_spawn(&mut state, PlayerId(0), CardDefId(3), Zone::Battlefield);
            perf_spawn(&mut state, PlayerId(0), CardDefId(4), Zone::Battlefield);
            perf_spawn(&mut state, PlayerId(0), CardDefId(0), Zone::Graveyard);
        }
        perf_spawn(&mut state, PlayerId(0), CardDefId(1), Zone::Battlefield);
        perf_spawn(&mut state, PlayerId(0), CardDefId(2), Zone::Battlefield);
        perf_spawn(&mut state, PlayerId(0), CardDefId(0), Zone::Battlefield);
        assert_collect_priority_parity(&state, PlayerId(0), "aids enabled");

        // Verify Convoke, Improvise, Delve, Emerge, Hybrid, X=0, X>=1 are all present cleanly
        let acts = collect_priority_actions(&state, PlayerId(0));
        for check_def in [5u32, 6, 7, 8, 15, 16, 17, 18, 19] {
            assert!(
                acts.iter().any(|a| matches!(
                    a,
                    Action::BeginCast { object, .. } if state.object(*object).unwrap().card_def == CardDefId(check_def)
                )),
                "expected CardDefId({check_def}) to be castable"
            );
        }
        // Titanic Decree {8}{W}{W} should still be pruned/unaffordable
        assert!(!acts.iter().any(|a| matches!(
            a,
            Action::BeginCast { object, .. } if state.object(*object).unwrap().card_def == CardDefId(14)
        )));

        // Commander cast once (+2 tax): with CommanderTaxAsLife + 1 Plains -> still castable!
        let cmd_id = state.players()[0].command[0];
        crate::commander::record_command_zone_cast(&mut state, cmd_id, Zone::Command);
        perf_spawn(&mut state, PlayerId(0), CardDefId(12), Zone::Battlefield);
        // Defiler + {1} colorless (remove colored lands except 1 Plains) -> Red Hound {1}{R} castable via 2 life + {W} as generic!
        perf_spawn(&mut state, PlayerId(0), CardDefId(9), Zone::Battlefield);
        assert_collect_priority_parity(&state, PlayerId(0), "defiler + commander tax as life");

        // SetZero makes Titanic Decree {8}{W}{W} castable!
        let sz_id = perf_spawn(&mut state, PlayerId(0), CardDefId(13), Zone::Battlefield);
        assert_collect_priority_parity(&state, PlayerId(0), "set_zero enabled");
        assert!(
            collect_priority_actions(&state, PlayerId(0))
                .iter()
                .any(|a| matches!(
                    a,
                    Action::BeginCast { object, .. } if state.object(*object).unwrap().card_def == CardDefId(14)
                ))
        );

        // Remove SetZero & drop life to 2 (disables Phyrexian / Defiler / CommanderTaxAsLife if <=2) -> parity holds!
        let _ = crate::zones::move_object(
            &mut state,
            sz_id,
            Zone::Graveyard,
            crate::zones::MoveRawOptions::default(),
            None,
        )
        .unwrap();
        state.player_mut(PlayerId(0)).unwrap().life = 2;
        assert_collect_priority_parity(&state, PlayerId(0), "low life & set_zero removed");
    }

    #[test]
    fn synth_perf_static_presence_flags_and_step4_fast_skips() {
        let plains = perf_make_land("Synth Plains", magic_ir::ManaColor::W);
        let vanilla = perf_make_card(
            "Synth Vanilla Bear",
            ManaCost::parse("{1}{W}"),
            CardTypeMask::CREATURE,
            ColorMask::W,
            Some((2, 2)),
            vec![],
        );
        // Innate tapping non-mana ability creature (summoning sickness tests ActivateAsThoughHaste & CantActivateAbilities)
        let tap_mage = perf_make_card(
            "Synth Tapper",
            ManaCost::parse("{W}"),
            CardTypeMask::CREATURE,
            ColorMask::W,
            Some((1, 1)),
            vec![AbilityDef::Activated(magic_ir::ActivatedAbility {
                id: "tap_ping".into(),
                cost: vec![CostDef::TapSelf],
                targets: vec![],
                effect: vec![],
                modal: None,
                timing: magic_ir::Timing::Instant,
                is_mana: false,
                activation_restrictions: vec![],
                activation_condition: None,
                activator_who: None,
                power_up_reduction: false,
                x_cant_be_zero: false,
                activation_cost_reduction: None,
                activation_zones: Default::default(),
                cost_keyword: None,
                intrinsic: false,
                text: None,
                grant_condition: None,
                x_spend_colors: ColorMask::empty(),
                x_colored_only: false,
                x_max_one_per_color: false,
                span: Default::default(),
            })],
        );
        let gy_sorc = perf_make_spell(
            "Synth GY Sorcery",
            "{W}",
            CardTypeMask::SORCERY,
            ColorMask::W,
            vec![],
            false,
            vec![],
        );
        let gy_perm = perf_make_card(
            "Synth GY Perm",
            ManaCost::parse("{2}"),
            CardTypeMask::ENCHANTMENT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::ZonePlayPermission {
                        zone: Zone::Graveyard,
                        allow_lands: false,
                        allow_spells: true,
                        spell_filter: None,
                        self_only: false,
                        during_your_turn_only: false,
                        slot_mode: None,
                        exile_if_put_into_graveyard: false,
                        exiled_with_self: false,
                        require_counter: None,
                        card_owner: None,
                        spend_mana_as_any_color: false,
                        enters_tapped: false,
                        enters_with: Vec::new(),
                        put_into_graveyard_from_non_battlefield_this_turn: false,
                        alt_cost_defs: vec![],
                        grant_flash: false,
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        let foretell_grant = perf_make_card(
            "Synth Foretell Grant",
            ManaCost::parse("{2}"),
            CardTypeMask::ENCHANTMENT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::CardsHave {
                        filter: Box::new(magic_ir::ObjectFilter::default()),
                        given: crate::given::for_less(magic_ir::KeywordId(0), 1),
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        let haste_act_grant = perf_make_card(
            "Synth Haste Act Grant",
            ManaCost::parse("{1}"),
            CardTypeMask::ENCHANTMENT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::ActivateAsThoughHaste {
                        filter: Box::new(magic_ir::ObjectFilter {
                            types_any: CardTypeMask::CREATURE,
                            ..Default::default()
                        }),
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        let cant_act_perm = perf_make_card(
            "Synth Null Rod",
            ManaCost::parse("{2}"),
            CardTypeMask::ARTIFACT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::CantActivateAbilities {
                        affected: magic_ir::Affected::Filter {
                            filter: Box::new(magic_ir::ObjectFilter {
                                types_any: CardTypeMask::CREATURE,
                                ..Default::default()
                            }),
                        },
                        allow_mana_abilities: true,
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );
        let grant_ab_perm = perf_make_card(
            "Synth Ability Aura",
            ManaCost::parse("{1}"),
            CardTypeMask::ENCHANTMENT,
            ColorMask::empty(),
            None,
            vec![AbilityDef::Static(magic_ir::StaticAbility {
                static_def: magic_ir::StaticDef {
                    body: magic_ir::StaticBody::Continuous {
                        layer: magic_ir::Layer::Layer6,
                        affected: magic_ir::Affected::Filter {
                            filter: Box::new(magic_ir::ObjectFilter {
                                types_any: CardTypeMask::CREATURE,
                                ..Default::default()
                            }),
                        },
                        modifier: magic_ir::LayerMod::GrantAbility {
                            names_giver: false,
                            ability: Box::new(AbilityDef::Activated(magic_ir::ActivatedAbility {
                                id: "granted_ping".into(),
                                cost: vec![],
                                targets: vec![],
                                effect: vec![],
                                modal: None,
                                timing: magic_ir::Timing::Instant,
                                is_mana: false,
                                activation_restrictions: vec![],
                                activation_condition: None,
                                activator_who: None,
                                power_up_reduction: false,
                                x_cant_be_zero: false,
                                activation_cost_reduction: None,
                                activation_zones: Default::default(),
                                cost_keyword: None,
                                intrinsic: false,
                                text: None,
                                grant_condition: None,
                                x_spend_colors: ColorMask::empty(),
                                x_colored_only: false,
                                x_max_one_per_color: false,
                                span: Default::default(),
                            })),
                        },
                        active_in_zone: None,
                    },
                    condition: None,
                },
                span: Default::default(),
            })],
        );

        let db = Arc::new(
            CardDatabase::from_bundle(IrV2Bundle {
                quoted: Default::default(),
                ir_version: IR_V2_VERSION,
                source_compiler_version: 46,
                tables: InternTables {
                    keywords: vec!["foretell".into()],
                    ..Default::default()
                },
                cards: vec![
                    plains,
                    vanilla,
                    tap_mage,
                    gy_sorc,
                    gy_perm,
                    foretell_grant,
                    haste_act_grant,
                    cant_act_perm,
                    grant_ab_perm,
                ],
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
            GameState::new(db, GameConfig::standard_1v1(), &[deck.clone(), deck], 888).unwrap();
        state.set_active_player(PlayerId(0));
        state.set_phase(GamePhase::Main1);
        state.set_priority_player(PlayerId(0));
        state.set_decision(crate::action::DecisionState::Priority);
        perf_clear_hand(&mut state, PlayerId(0));

        perf_spawn(&mut state, PlayerId(0), CardDefId(0), Zone::Battlefield);
        let bear_id = perf_spawn(&mut state, PlayerId(0), CardDefId(1), Zone::Battlefield);
        let tapper_id = perf_spawn(&mut state, PlayerId(0), CardDefId(2), Zone::Battlefield);
        state
            .object_mut(tapper_id)
            .unwrap()
            .flags
            .insert(ObjectFlags::SUMMONING_SICK);
        state.mark_dirty(crate::state::DirtyMask::TOPOLOGY);
        let gy_id = perf_spawn(&mut state, PlayerId(0), CardDefId(3), Zone::Graveyard);
        let hand_sorc_id = perf_spawn(&mut state, PlayerId(0), CardDefId(3), Zone::Hand);

        // No statics on BF: all StaticPresenceFlags must be empty; summoning sick tapper cannot activate.
        assert_eq!(
            state.evaluate_board().static_presence,
            StaticPresenceFlags::empty()
        );
        assert!(can_cast_spell_option(&state, PlayerId(0), gy_id, 0).is_none());
        assert!(hand_foretell_cost(&state, PlayerId(0), hand_sorc_id).is_none());
        assert!(can_activate_ability(&state, PlayerId(0), tapper_id, 0).is_none());
        assert_collect_priority_parity(&state, PlayerId(0), "no statics");

        // ZonePlayPermission on BF flips ZONE_PLAY_PERMISSION and lets gy_id be cast.
        let gyp_id = perf_spawn(&mut state, PlayerId(0), CardDefId(4), Zone::Battlefield);
        assert!(
            state
                .evaluate_board()
                .static_presence
                .contains(StaticPresenceFlags::ZONE_PLAY_PERMISSION)
        );
        assert!(can_cast_spell_option(&state, PlayerId(0), gy_id, 0).is_some());
        assert_collect_priority_parity(&state, PlayerId(0), "zone play permission");

        // CardsHave flips CARDS_HAVE and enables hand_foretell_cost.
        let fg_id = perf_spawn(&mut state, PlayerId(0), CardDefId(5), Zone::Battlefield);
        assert!(
            state
                .evaluate_board()
                .static_presence
                .contains(StaticPresenceFlags::CARDS_HAVE)
        );
        assert!(hand_foretell_cost(&state, PlayerId(0), hand_sorc_id).is_some());

        // ActivateAsThoughHaste flips ACTIVATE_AS_THOUGH_HASTE and lets summoning-sick tapper activate!
        let hg_id = perf_spawn(&mut state, PlayerId(0), CardDefId(6), Zone::Battlefield);
        assert!(
            state
                .evaluate_board()
                .static_presence
                .contains(StaticPresenceFlags::ACTIVATE_AS_THOUGH_HASTE)
        );
        assert!(can_activate_ability(&state, PlayerId(0), tapper_id, 0).is_some());
        assert_collect_priority_parity(&state, PlayerId(0), "activate as though haste");

        // CantActivateAbilities flips CANT_ACTIVATE_ABILITIES and suppresses tapper activation!
        let ca_id = perf_spawn(&mut state, PlayerId(0), CardDefId(7), Zone::Battlefield);
        assert!(
            state
                .evaluate_board()
                .static_presence
                .contains(StaticPresenceFlags::CANT_ACTIVATE_ABILITIES)
        );
        assert!(can_activate_ability(&state, PlayerId(0), tapper_id, 0).is_none());
        assert_collect_priority_parity(&state, PlayerId(0), "cant activate abilities");

        // Remove CantActivateAbilities, keep bear_id + grant a non-mana activated ability via Layer6 GrantAbility:
        // Step 4 might_have_non_mana_activated_ability must NOT skip bear_id!
        for rm_id in [gyp_id, fg_id, hg_id, ca_id] {
            let _ = crate::zones::move_object(
                &mut state,
                rm_id,
                Zone::Graveyard,
                crate::zones::MoveRawOptions::default(),
                None,
            )
            .unwrap();
        }
        assert_eq!(
            state.evaluate_board().static_presence,
            StaticPresenceFlags::empty()
        );
        perf_spawn(&mut state, PlayerId(0), CardDefId(8), Zone::Battlefield);
        assert_collect_priority_parity(&state, PlayerId(0), "granted non-mana ability on vanilla");
        assert!(
            collect_priority_actions(&state, PlayerId(0))
                .iter()
                .any(|a| matches!(a, Action::BeginActivate { object, .. } if *object == bear_id))
        );
    }
}
