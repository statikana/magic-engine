use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::card::ModalDef;
use crate::cost::{CostDef, ManaSpendingRestriction};
use crate::filter::{ObjectFilter, PlayerFilter, TargetSpec};
use crate::prevent::{AfterPrevented, DamageFilter, DamageInstead, MuchPrevented};
use crate::trigger::TriggerDef;
use crate::types::{
    CardTypeMask, ColorMask, CounterId, CounterTarget, Duration, KeywordId, ManaColor, ManaCost,
    PlayerCounterKind, RoundMode, Span, SubtypeId, SupertypeMask, Zone, ZoneMask,
};
use crate::value::{Amount, Condition, PlayerRef, Ref};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Selector {
    SelfObj,
    /// See [`Ref::Giver`].
    Giver {
        #[serde(default)]
        id: u64,
    },
    Binding {
        name: String,
    },
    Target {
        index: u16,
    },
    All {
        filter: Box<ObjectFilter>,
    },
    Player {
        filter: PlayerFilter,
    },
    PlayerRef {
        player: PlayerRef,
    },
    EventObject,
    AttachedTo,
    LibraryTop {
        #[serde(default)]
        player: Option<PlayerRef>,
    },
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OptionalMode {
    DoIfPaid,
    DoUnlessPaid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionalSpec {
    pub chooser: PlayerRef,
    #[serde(default)]
    pub cost: Vec<CostDef>,
    #[serde(default = "default_optional_mode")]
    pub mode: OptionalMode,
}

fn default_optional_mode() -> OptionalMode {
    OptionalMode::DoIfPaid
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum StepGate {
    IfPrecedingAccepted {
        step_index: u16,
    },
    IfPrecedingDeclined {
        step_index: u16,
    },
    Condition {
        condition: Box<Condition>,
    },
    Combined {
        #[serde(default)]
        if_preceding_accepted: Option<u16>,
        #[serde(default)]
        if_preceding_declined: Option<u16>,
        #[serde(default)]
        condition: Option<Box<Condition>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChooserOverride {
    Opponent,
    You,
    EventPlayer,
}

/// Shared selection modifier for verbs that let a player pick a subset of matching objects.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionMod {
    #[serde(default)]
    pub choice_count: Option<Box<Amount>>,
    #[serde(default)]
    pub up_to: bool,
    #[serde(default)]
    pub at_random: bool,
    #[serde(default)]
    pub filter: Option<Box<ObjectFilter>>,
    #[serde(default)]
    pub chooser: Option<ChooserOverride>,
}

impl SelectionMod {
    pub fn is_empty(&self) -> bool {
        self.choice_count.is_none()
            && !self.up_to
            && !self.at_random
            && self.filter.is_none()
            && self.chooser.is_none()
    }
}

/// "For each player, choose a creature that player controls", or "each player chooses a creature".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EachChooses {
    pub filter: Box<ObjectFilter>,
    #[serde(default)]
    pub may: bool,
    #[serde(default)]
    pub you_choose: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectStep {
    pub op: EffectOp,
    pub subject: Selector,
    #[serde(default)]
    pub actor: Option<PlayerRef>,
    #[serde(default)]
    pub amount: Option<Box<Amount>>,
    #[serde(default)]
    pub optional: Option<OptionalSpec>,
    #[serde(default)]
    pub gate: Option<StepGate>,
    #[serde(default)]
    pub bind_as: Option<String>,
    #[serde(default)]
    pub do_this_once_per_turn: bool,
    #[serde(default)]
    pub reflexive_trigger: Option<Box<ReflexiveTriggerSpec>>,
    #[serde(default)]
    pub span: Span,
}

// ---- Structured payload types for EffectOp --------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenSpec {
    pub name: String,
    pub power: i32,
    pub toughness: i32,
    #[serde(default)]
    pub colors: ColorMask,
    #[serde(default)]
    pub types: CardTypeMask,
    #[serde(default)]
    pub supertypes: SupertypeMask,
    #[serde(default)]
    pub subtypes: SmallVec<[SubtypeId; 3]>,
    #[serde(default)]
    pub type_line: String,
    #[serde(default)]
    pub keywords: SmallVec<[KeywordId; 3]>,
    #[serde(default)]
    pub tapped: bool,
    #[serde(default)]
    pub quoted_abilities: Vec<String>,
    #[serde(default)]
    pub legendary: bool,
    /// What it is with its other side up, for a double-faced token (CR 111.10i). It's turned over by
    /// swapping the two. The engine fills this in: no card says it.
    #[serde(default)]
    pub other_side: Option<Box<TokenSpec>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionalCopyCounter {
    pub condition: Box<Condition>,
    pub counter: CounterId,
    pub count: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionalTypeCounter {
    pub card_type: CardTypeMask,
    pub counter: CounterId,
    pub count: u16,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyModificationSpec {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub keep_self_name: bool,
    #[serde(default)]
    pub override_name: Option<String>,
    #[serde(default)]
    pub power: Option<i32>,
    #[serde(default)]
    pub toughness: Option<i32>,
    #[serde(default)]
    pub set_colors: Option<ColorMask>,
    #[serde(default)]
    pub add_colors: ColorMask,
    #[serde(default)]
    pub add_types: CardTypeMask,
    #[serde(default)]
    pub set_types: Option<CardTypeMask>,
    #[serde(default)]
    pub add_subtypes: SmallVec<[SubtypeId; 2]>,
    #[serde(default)]
    pub set_subtypes: Option<SmallVec<[SubtypeId; 2]>>,
    #[serde(default)]
    pub add_supertypes: SupertypeMask,
    #[serde(default)]
    pub remove_supertypes: SupertypeMask,
    #[serde(default)]
    pub add_keywords: SmallVec<[KeywordId; 2]>,
    #[serde(default)]
    pub no_mana_cost: bool,
    #[serde(default)]
    pub added_ability_texts: Vec<String>,
    #[serde(default)]
    pub halve_pt: Option<RoundMode>,
    #[serde(default)]
    pub keep_this_ability: bool,
    #[serde(default)]
    pub additional_counters: Option<(CounterId, Box<Amount>)>,
    #[serde(default)]
    pub conditional_counters: Option<ConditionalCopyCounter>,
    #[serde(default)]
    pub conditional_type_counters: Vec<ConditionalTypeCounter>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamagePreventionSpec {
    pub damage: DamageFilter,
    #[serde(default)]
    pub much: MuchPrevented,
    /// "The next 3 damage", and the 3 is the amount of the step.
    #[serde(default)]
    pub next: bool,
    /// "The next time", and no more.
    #[serde(default)]
    pub once: bool,
    /// Only what this deals: "target creature".
    #[serde(default)]
    pub by_one: Option<Box<Selector>>,
    /// "A red source of your choice" (CR 609.7): `damage.by` says what can be chosen.
    #[serde(default)]
    pub chosen: bool,
    /// "Sources of the color of your choice".
    #[serde(default)]
    pub chosen_color: bool,
    /// Until the end of the turn, if it doesn't say.
    #[serde(default)]
    pub duration: Option<Duration>,
    #[serde(default)]
    pub instead: Option<DamageInstead>,
    #[serde(default)]
    pub then: Option<Box<AfterPrevented>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimedCombatRestrictionKind {
    CantBlock,
    CantBeBlocked,
    CantAttack,
    CantAttackOrBlock,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockerExceptionSpec {
    #[serde(default)]
    pub types: CardTypeMask,
    #[serde(default)]
    pub subtypes: SmallVec<[SubtypeId; 2]>,
    #[serde(default)]
    pub colors: ColorMask,
    #[serde(default)]
    pub not_colors: ColorMask,
    #[serde(default)]
    pub artifact_or_colors: ColorMask,
    #[serde(default)]
    pub keywords: SmallVec<[KeywordId; 2]>,
    #[serde(default)]
    pub min_blockers: Option<u16>,
    #[serde(default)]
    pub max_power: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedCombatRestrictionSpec {
    pub kind: TimedCombatRestrictionKind,
    #[serde(default)]
    pub except_by: Option<BlockerExceptionSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManaChoiceKind {
    Any,
    CommanderIdentity,
    OpponentLandColors,
    ChosenColor,
    EventProducedTypes,
    EventProducedColors,
    ControlledLandProducedTypes,
    ControlledLandProducedColors,
    Colors,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum ManaProduction {
    Fixed {
        symbols: SmallVec<[ManaColor; 4]>,
    },
    Choice {
        kind: ManaChoiceKind,
        #[serde(default)]
        colors: ColorMask,
    },
    Bundles {
        options: Vec<SmallVec<[ManaColor; 3]>>,
    },
    Combination {
        #[serde(default)]
        any_color: bool,
        #[serde(default)]
        colors: ColorMask,
    },
    OrChosenColor {
        colors: ColorMask,
    },
    WithChosenColor {
        colors: ColorMask,
    },
    FromExiledColors,
    /// "One mana of any color among legendary permanents you control", or of any color those could
    /// produce.
    AnyColorAmong {
        among: Box<ObjectFilter>,
        #[serde(default)]
        could_produce: bool,
    },
    PerColorControlled,
    LandProducedTypes,
    ChosenColorAmount {
        amount: Box<Amount>,
    },
    FromProducedEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManaRestrictionTag {
    ArtifactSpellOrNonSpell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryPosition {
    Top,
    Bottom,
    TopOrBottom,
    SecondOrBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayFromExileDuration {
    ThisTurn,
    UntilEndOfYourNextTurn,
    UntilYourNextEndStep,
    UntilYourNextTurn,
    AsLongAsExiled,
    /// "After the current turn has ended for as long as it remains exiled."
    AfterThisTurn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayFromExileSpec {
    pub duration: PlayFromExileDuration,
    #[serde(default)]
    pub spend_mana_as_any_color: bool,
    #[serde(default)]
    pub spells_only: bool,
    #[serde(default)]
    pub without_paying_mana_cost: bool,
    #[serde(default)]
    pub alternative_mana_cost: Option<ManaCost>,
    #[serde(default)]
    pub pay_life_equal_mana_value: bool,
    #[serde(default)]
    pub cost_reduction_generic: Option<u16>,
    /// "A spell cast this way costs {2} more to cast".
    #[serde(default)]
    pub costs_more: u16,
    #[serde(default)]
    pub plotted: bool,
    /// "If that spell would be put into a graveyard, exile it instead".
    #[serde(default)]
    pub exile_after: bool,
    /// "A spell from among them": once it's cast, the others stay.
    #[serde(default)]
    pub one_of_them: bool,
    /// It was to be exiled first: a card that wasn't, and stayed in the graveyard, can't be played.
    #[serde(default)]
    pub exiled_first: bool,
    #[serde(default)]
    pub total_max_mv: Option<Box<Amount>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DigKeepTo {
    LibraryTop,
    Hand,
    Battlefield,
    Graveyard,
    Exile,
    CastFree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DigRestTo {
    LibraryBottom,
    Graveyard,
    LibraryTop,
    Exile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DigPartition {
    pub count: u16,
    pub to: DigRestTo,
    #[serde(default)]
    pub to_hand: bool,
    #[serde(default)]
    pub playable_this_turn: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DigDestinationBucket {
    pub filter: Box<ObjectFilter>,
    pub destination: Zone,
    #[serde(default)]
    pub tapped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DigRestOrder {
    Any,
    Random,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DigSpec {
    pub keep: u16,
    #[serde(default)]
    pub keep_with_counters: Option<(CounterId, u16)>,
    #[serde(default)]
    pub up_to: bool,
    #[serde(default)]
    pub keep_filter: Option<Box<ObjectFilter>>,
    #[serde(default)]
    pub keep_all_matching: bool,
    #[serde(default)]
    pub keep_label: Option<String>,
    pub keep_to: DigKeepTo,
    #[serde(default)]
    pub keep_tapped: bool,
    #[serde(default)]
    pub keep_face_down: bool,
    #[serde(default)]
    pub keep_attacking: bool,
    #[serde(default)]
    pub keep_attacking_player: Option<PlayerRef>,
    #[serde(default)]
    pub reveal_all: bool,
    #[serde(default)]
    pub reveal_kept: bool,
    pub rest: DigRestTo,
    #[serde(default)]
    pub rest_random: bool,
    #[serde(default)]
    pub rest_order: Option<DigRestOrder>,
    #[serde(default)]
    pub until_filter: Option<Box<ObjectFilter>>,
    #[serde(default)]
    pub rest_to_hand: bool,
    #[serde(default)]
    pub shuffle_rest: bool,
    #[serde(default)]
    pub keep_max_mana_value: Option<Box<Amount>>,
    #[serde(default)]
    pub keep_max_mv_strict_lt: bool,
    #[serde(default)]
    pub play_from_exile: Option<PlayFromExileSpec>,
    #[serde(default)]
    pub partitions: Vec<DigPartition>,
    #[serde(default)]
    pub destination_buckets: Vec<DigDestinationBucket>,
    /// "A creature card and/or a land card": up to one of each is kept.
    #[serde(default)]
    pub one_of_each: Vec<ObjectFilter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchDestination {
    pub zone: Zone,
    #[serde(default)]
    pub tapped: bool,
    #[serde(default)]
    pub on_top: bool,
    #[serde(default)]
    pub attached_to: Option<Box<Selector>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchSpec {
    pub filter: Box<ObjectFilter>,
    /// "A Forest card and a Plains card": one of each of these as well.
    #[serde(default)]
    pub and_one: Vec<ObjectFilter>,
    /// "That share a land type".
    #[serde(default)]
    pub share_land_type: bool,
    pub count: u16,
    #[serde(default)]
    pub up_to: bool,
    #[serde(default)]
    pub stated_quality: bool,
    /// None: they stay where they were found until another step says what becomes of them, and when
    /// it's shuffled.
    pub destinations: Vec<SearchDestination>,
    #[serde(default)]
    pub reveal: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub zones: ZoneMask,
    #[serde(default)]
    pub different_names: bool,
    #[serde(default)]
    pub shuffle_only_if_library: bool,
    #[serde(default)]
    pub searched_player: Option<PlayerRef>,
    #[serde(default)]
    pub cast_free: bool,
    #[serde(default)]
    pub target_controller_as_actor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CounterReplacementZone {
    Exile,
    LibraryTop,
    LibraryBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RedirectMode {
    ChangeSingleTarget,
    /// "Change a target of": only one, whichever they like.
    ChangeOneTarget,
    ChooseNewTargets,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedirectTargetsSpec {
    pub mode: RedirectMode,
    #[serde(default)]
    pub force_target_self: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExileUntilHitAction {
    PlayThisTurn,
    PlayUntilEndOfNextTurn,
    CastFree,
    Hand,
    Battlefield,
    BattlefieldOrHand,
    StayExiled,
    None,
}

/// After the name of a `TurnOver`: every card that was turned over, not only what it went on for.
pub const ALL_TURNED: char = '*';

/// After the name in a step of a `ForEachPlayerLoop`: what it was for each of the players, all of it
/// together. The bare name is what it was for the last of them.
pub const ALL_PLAYERS: char = '+';

/// After the name of a `PileSplit`: what's in the pile that wasn't picked.
pub const OTHER_PILE: char = '/';

/// The name a step gave, without one of those.
pub fn given_name(name: &str) -> &str {
    name.trim_end_matches([ALL_TURNED, ALL_PLAYERS, OTHER_PILE])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LeftTo {
    LibraryBottom { random: bool },
    Shuffled,
    Graveyard,
    Hand,
    Exile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExileUntilRest {
    LibraryBottomRandom,
    Graveyard,
    StayExiled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExileUntilSpec {
    pub filter: Box<ObjectFilter>,
    #[serde(default)]
    pub library_owner: Option<Box<Selector>>,
    #[serde(default)]
    pub actor: Option<PlayerRef>,
    pub hit_action: ExileUntilHitAction,
    #[serde(default)]
    pub cast_free_condition: Option<Box<Condition>>,
    #[serde(default)]
    pub fallback_to_hand: bool,
    #[serde(default)]
    pub spend_mana_as_any_color: bool,
    #[serde(default)]
    pub without_paying_mana_cost: bool,
    #[serde(default)]
    pub spells_only: bool,
    #[serde(default)]
    pub pay_life_equal_mana_value: bool,
    pub rest_destination: ExileUntilRest,
}

/// Who puts them into two piles, or picks one. An opponent is one that you choose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum PileSide {
    You,
    Opponent,
    Player { player: PlayerRef },
}

/// Who picks what each of them keeps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum WhoKeeps {
    #[default]
    Themselves,
    You,
    YouIf {
        condition: Box<Condition>,
    },
    Chance,
}

/// "They" in here is the one who chooses, `PlayerRef::EachLoopPlayer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeepSome {
    pub from: Box<ObjectFilter>,
    /// One after the other, and the same permanent can be the artifact and the creature.
    pub which: Vec<Kept>,
    /// "With total power 4 or less".
    #[serde(default)]
    pub total_power: Option<Box<Amount>>,
    /// Each has to be another one: a Rogue Wizard is only one of them in a party.
    #[serde(default)]
    pub apart: bool,
    #[serde(default)]
    pub chosen_by: WhoKeeps,
    /// "Starting with you", and not with whose turn it is.
    #[serde(default)]
    pub you_first: bool,
    /// "All other nonland permanents": what goes, if that's more than what they chose from.
    #[serde(default)]
    pub rest: Option<Box<ObjectFilter>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    /// What it has to be, if that's only some of what there is.
    #[serde(default)]
    pub of: Option<Box<ObjectFilter>>,
    /// "An artifact", said again with the question.
    #[serde(default)]
    pub word: String,
    /// Any number, if nothing is said.
    #[serde(default)]
    pub count: Option<Box<Amount>>,
    #[serde(default)]
    pub up_to: bool,
}

/// CR 700.3. The step's name is for what's in the pile that was picked, and that name with
/// `OTHER_PILE` for the other one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PileSplitSpec {
    pub maker: PileSide,
    pub chooser: PileSide,
    /// One of them: who picks sees only what's in the other.
    #[serde(default)]
    pub face_down: bool,
    /// "An opponent chooses two of those cards": the chosen pile is that many of them, and whoever
    /// makes it has chosen it.
    #[serde(default)]
    pub of: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastFreeSpec {
    #[serde(default)]
    pub without_paying_mana_cost: bool,
    #[serde(default)]
    pub filter: Option<Box<ObjectFilter>>,
    #[serde(default)]
    pub up_to_count: Option<u16>,
    #[serde(default)]
    pub exile_if_put_into_graveyard: bool,
    #[serde(default)]
    pub alternative_mana_cost: Option<ManaCost>,
    /// What it costs besides that: "Madness—{2}{B}, Pay 8 life".
    #[serde(default)]
    pub plus: Vec<CostDef>,
    #[serde(default)]
    pub pay_life_equal_mana_value: bool,
    #[serde(default)]
    pub total_max_mv: Option<Box<Amount>>,
    #[serde(default)]
    pub exiled_with_self: bool,
    /// "You may play it": also when it's a land.
    #[serde(default)]
    pub play: bool,
    /// Cast with its back face up (CR 712.8d).
    #[serde(default)]
    pub transformed: bool,
    /// "For its madness cost": which keyword lets it be cast.
    #[serde(default)]
    pub cast_for: Option<crate::NamedAltCostKind>,
    #[serde(default)]
    pub spend_mana_as_any_color: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DoubleTarget {
    Power,
    Toughness,
    Pt,
    Counters,
    Life,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoubleOrTripleSpec {
    pub factor: u8,
    pub target: DoubleTarget,
    #[serde(default)]
    pub counter: Option<CounterTarget>,
    #[serde(default)]
    pub duration: Option<Duration>,
    #[serde(default)]
    pub repeat_factor_count: Option<Box<Amount>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExchangeKind {
    Control,
    LifeTotals,
    LifeAndPower,
    LifeAndToughness,
    SwapAllControlledCreatures,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExchangeSpec {
    pub kind: ExchangeKind,
    #[serde(default)]
    pub second: Option<Box<Selector>>,
    #[serde(default)]
    pub duration: Option<Duration>,
}

/// "Protection from" a color that isn't on the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProtectionColor {
    /// "The color of your choice": whoever does it is asked now.
    Asked,
    /// "The chosen color": what this ability or its source chose before.
    Chosen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraveyardCastGrantSpec {
    #[serde(default)]
    pub spend_mana_as_any_color: bool,
    pub until_end_of_next_turn: bool,
    #[serde(default)]
    pub alternative_mana_cost: Option<ManaCost>,
    #[serde(default)]
    pub without_paying_mana_cost: bool,
    #[serde(default)]
    pub exile_if_would_enter_graveyard: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoteSpec {
    pub between: VoteBetween,
    /// Nobody sees what the others vote for until all have voted.
    #[serde(default)]
    pub secret: bool,
}

/// What can be voted for (CR 701.38b).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoteBetween {
    Words {
        words: Vec<String>,
    },
    Objects {
        filter: Box<ObjectFilter>,
        /// "Up to one": also for none of them.
        up_to: bool,
    },
    Players {
        another: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReflexiveEventFilter {
    WhenYouDo,
    SacrificedThisWay,
    DiedThisWay,
    DiscardedThisWay,
    ExiledThisWay,
    RemovedCounterThisWay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReflexiveTriggerSpec {
    #[serde(default)]
    pub targets: Vec<TargetSpec>,
    pub effect: Vec<EffectStep>,
    #[serde(default)]
    pub modal: Option<Box<ModalDef>>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub event_filter: Option<ReflexiveEventFilter>,
    #[serde(default)]
    pub object_filter: Option<Box<ObjectFilter>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiceKept {
    #[default]
    All,
    Highest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DieRollBranch {
    pub min: i32,
    pub max: i32,
    pub effect: Vec<EffectStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesignationKind {
    Color,
    CreatureType,
    CardName {
        #[serde(default)]
        of: NameOf,
    },
    CardType,
    Number {
        #[serde(default)]
        min: i32,
    },
}

/// Which cards' names may be chosen: "a nonland card name".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameOf {
    /// One of these types. Any at all if there are none.
    #[serde(default)]
    pub types: CardTypeMask,
    #[serde(default)]
    pub not: CardTypeMask,
    /// A basic land's name is none of them.
    #[serde(default)]
    pub not_basic_land: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PerOpponentAttackMode {
    All,
    Other,
    /// "For each opponent other than defending player, you may".
    OthersYouLike,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayerRuleKind {
    LifeTotalCantChange,
    ProtectionFromEverything,
    DamageCantBePrevented,
    CombatDamageCantBePrevented,
    ExtraLandPlay,
    CannotLoseGame,
    Hexproof,
    CastAsThoughFlashThisTurn,
    NoMaxHandSizeRestOfGame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoopPlayersKind {
    EachOpponent,
    EachPlayer,
    EachOtherPlayer,
    TurnOrderStartingWithYou,
    TurnOrderStartingWithNextOpponent,
    ChooseOpponent,
    ChooseRandomOpponent,
    /// "For each money vote": whoever voted for this one, once for each vote.
    Voters {
        n: u8,
    },
    /// "Each opponent who voted for a choice you voted for", or for one you didn't.
    OpponentsVoted {
        alike: bool,
    },
    /// "Each player who received no votes".
    WithoutVotes,
    /// "Any number of target players each mill half their library": the subject of the step.
    Subject,
    /// "Each opponent who didn't": did, or didn't, what everybody was just told to do.
    WhoDid {
        did: bool,
        opponents: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PunisherPlayersKind {
    EachOpponent,
    EachPlayer,
    SubjectPlayer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunisherSpec {
    #[serde(default)]
    pub players: Option<PunisherPlayersKind>,
    pub default_steps: Vec<EffectStep>,
    #[serde(default)]
    pub unless_cost: Vec<CostDef>,
    #[serde(default)]
    pub unless_effect: Vec<EffectStep>,
    pub unless_who: PlayerRef,
    #[serde(default)]
    pub mandatory_if_able: bool,
    #[serde(default)]
    pub track_not_done_kind: Option<String>,
    #[serde(default)]
    pub track_done_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveCounterSpec {
    pub from: Box<Selector>,
    pub counter: CounterTarget,
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub up_to: bool,
    #[serde(default)]
    pub each_kind_not_on_dest: bool,
    #[serde(default)]
    pub one_or_more: bool,
    #[serde(default)]
    pub from_any_permanents: bool,
    #[serde(default)]
    pub choose_kind_on_permanent: bool,
    #[serde(default)]
    pub put_or_remove_kind: bool,
    #[serde(default)]
    pub any_number: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EachCreatureDealsDamage {
    pub filter: Box<ObjectFilter>,
    pub to_controller: bool,
    /// `None` means equal to each creature's power.
    #[serde(default)]
    pub amount: Option<Box<Amount>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnimateColorChoice {
    Single,
    OneOrMore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlanarActionKind {
    Planeswalk,
    Chaos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpecialRevealTag {
    SpellweaverVolute,
    SpaceSectorLock,
    SpaceSectorCounters,
    SpaceSectorDestroy,
    NecromancyFlashCleanup,
    SacrificeSelfCleanup,
    Timetwister,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DelayedInlineDuration {
    ThisTurn,
    UntilYourNextTurn,
    NextCombat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelayedTriggerPayload {
    pub trigger: Box<TriggerDef>,
    pub effect: Vec<EffectStep>,
    #[serde(default)]
    pub targets: Vec<TargetSpec>,
    #[serde(default)]
    pub next_turn: bool,
    /// Not an ability, so nobody can answer it: "if that mana is spent on a creature spell, it gains
    /// haste". Only for what mana was spent on.
    #[serde(default)]
    pub at_once: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelayedInlineTriggerSpec {
    pub duration: DelayedInlineDuration,
    #[serde(default)]
    pub sub_trigger_index: Option<u16>,
}

/// Which phase an added one comes right after. In any other phase nothing is added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtraPhaseAfter {
    ThisPhase,
    ThisMainPhase,
    ThisCombatPhase,
}

/// Strongly-typed effect operation enum replacing TS's `Verb` + 150-field `EffectParams` bag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum EffectOp {
    Destroy {
        #[serde(default)]
        cant_be_regenerated: bool,
        #[serde(default)]
        select: SelectionMod,
    },
    Exile {
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        until_source_leaves: bool,
        #[serde(default)]
        until_opponent_becomes_monarch: bool,
        #[serde(default)]
        exile_all_except_bottom: bool,
        #[serde(default)]
        face_down: bool,
        #[serde(default)]
        look_only: bool,
        #[serde(default)]
        exile_with_counters: Option<(CounterId, u16)>,
    },
    Bounce {
        #[serde(default)]
        select: SelectionMod,
    },
    Move {
        #[serde(default)]
        from: Option<Zone>,
        #[serde(default)]
        to: Option<Zone>,
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        tapped: bool,
        #[serde(default)]
        under_your_control: bool,
        #[serde(default)]
        topmost_only: bool,
        #[serde(default)]
        may_shuffle: bool,
        #[serde(default)]
        position: Option<LibraryPosition>,
        #[serde(default)]
        from_top: Option<u16>,
        #[serde(default)]
        random_order: bool,
        #[serde(default)]
        entered_transformed: bool,
        #[serde(default)]
        entered_flipped: bool,
        #[serde(default)]
        enters_tapped_and_attacking: bool,
        #[serde(default)]
        unearth: bool,
        #[serde(default)]
        with_counters: Option<(CounterId, u16)>,
        #[serde(default)]
        attached_to: Option<Box<Selector>>,
        #[serde(default)]
        condition: Option<Box<Condition>>,
        #[serde(default)]
        choose_at_random_from_exiled_with_self: bool,
        #[serde(default)]
        leave_chosen_in_graveyard_rest_to_hand: bool,
        #[serde(default)]
        split_exiled_cost_cards_to_bottom_and_battlefield: bool,
    },
    Draw {
        #[serde(default)]
        up_to: bool,
        #[serde(default)]
        reveal_drawn: bool,
    },
    Scry,
    Surveil,
    LookAndReorder {
        #[serde(default)]
        may_shuffle: bool,
    },
    Investigate,
    Mill,
    Damage {
        #[serde(default)]
        source: Option<Box<Selector>>,
        #[serde(default)]
        also_players: Option<PlayerFilter>,
        #[serde(default)]
        divided: bool,
        #[serde(default)]
        excess_to_controller: bool,
        #[serde(default)]
        excess_to_controller_if_trample: bool,
        #[serde(default)]
        or_planeswalker_controlled_by: Option<PlayerRef>,
        #[serde(default)]
        damage_attacked_target_by_self: bool,
        #[serde(default)]
        soulfire_exile_damage_per_target: bool,
        #[serde(default)]
        each_creature_deals: Option<EachCreatureDealsDamage>,
        #[serde(default)]
        cant_be_prevented: bool,
    },
    GainLife {
        #[serde(default)]
        set_life_total: bool,
    },
    LoseLife,
    CreateToken {
        #[serde(default)]
        token: Option<Box<TokenSpec>>,
        #[serde(default)]
        dynamic_pt: Option<(Box<Amount>, Box<Amount>)>,
        #[serde(default)]
        tapped_and_attacking: bool,
        #[serde(default)]
        per_opponent_tapped_attacking: Option<PerOpponentAttackMode>,
        #[serde(default)]
        multiply_by_opponents_did_this_way: bool,
        #[serde(default)]
        benthic_anomaly_clone: bool,
        /// Each of these gets its own.
        #[serde(default)]
        attached_to: Option<Box<Selector>>,
    },
    CopyPermanent {
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        not_legendary: bool,
        #[serde(default)]
        tapped: bool,
        #[serde(default)]
        tapped_and_attacking: bool,
        #[serde(default)]
        per_opponent_tapped_attacking: Option<PerOpponentAttackMode>,
        #[serde(default)]
        copy_mod: Option<Box<CopyModificationSpec>>,
        #[serde(default)]
        except_pt: Option<(i32, i32)>,
    },
    CopySpell {
        #[serde(default)]
        count: Option<Box<Amount>>,
        #[serde(default)]
        may_choose_new_targets: bool,
        #[serde(default)]
        non_legendary: bool,
        #[serde(default)]
        except_colors: ColorMask,
        #[serde(default)]
        copy_event_ability: bool,
        #[serde(default)]
        copy_per_sacrificed_cost: bool,
        #[serde(default)]
        copy_all_controlled_spells_and_other_abilities: bool,
    },
    PutCounters {
        #[serde(default)]
        counter: Option<CounterId>,
        #[serde(default)]
        multi_counters: Vec<(CounterId, Box<Amount>)>,
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        divided: bool,
        #[serde(default)]
        allow_exile_counters: bool,
        #[serde(default)]
        remove_instead_of_add: bool,
        #[serde(default)]
        copy_counters_from: Option<Box<Selector>>,
        #[serde(default)]
        choose_counter_on_subject_and_add_one: bool,
        #[serde(default)]
        conditional_counter_on_type: Option<(CounterId, CounterId, bool)>,
        #[serde(default)]
        cast_bolas_bonus_loyalty: bool,
    },
    RemoveCounters {
        #[serde(default)]
        counter: Option<CounterId>,
        #[serde(default)]
        up_to: bool,
        #[serde(default)]
        if_unable_sacrifice_self: bool,
        #[serde(default)]
        remove_all_from_target_or_player: bool,
        /// That many of all of them together: "from among creatures you control", "from a creature".
        #[serde(default)]
        among: bool,
    },
    MoveCounters {
        #[serde(default)]
        counter: Option<CounterId>,
        #[serde(default)]
        to_filter: Option<Box<ObjectFilter>>,
        #[serde(default)]
        spec: Option<MoveCounterSpec>,
    },
    PutPlayerCounters {
        counter: PlayerCounterKind,
        /// "Loses" them instead.
        #[serde(default)]
        lose: bool,
    },
    Proliferate,
    Search {
        spec: Box<SearchSpec>,
        #[serde(default)]
        tapped: bool,
    },
    Pump {
        #[serde(default)]
        toughness: Option<Box<Amount>>,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        pump_choices: Vec<(i32, i32)>,
    },
    Grant {
        #[serde(default)]
        keywords: SmallVec<[KeywordId; 2]>,
        #[serde(default)]
        remove_keywords: SmallVec<[KeywordId; 2]>,
        #[serde(default)]
        cant_have_or_gain: bool,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        granted_ability_texts: Vec<String>,
        #[serde(default)]
        choose_keyword_options: SmallVec<[KeywordId; 3]>,
        #[serde(default)]
        choose_lose_keyword_options: SmallVec<[KeywordId; 3]>,
        #[serde(default)]
        protection_color: Option<ProtectionColor>,
        #[serde(default)]
        remove_all_abilities: bool,
        #[serde(default)]
        can_attack_no_defender: bool,
        #[serde(default)]
        must_attack_this_turn: bool,
        #[serde(default)]
        must_be_blocked_this_turn: bool,
        #[serde(default)]
        must_block_this_turn: bool,
        #[serde(default)]
        must_block_self_this_turn: bool,
        #[serde(default)]
        cant_block_self_this_turn: bool,
        #[serde(default)]
        cant_be_blocked_by_opponents_creatures: bool,
        #[serde(default)]
        assigns_no_combat_damage_this_turn: bool,
        #[serde(default)]
        grant_suspend_if_missing: bool,
        #[serde(default)]
        exile_resolving_spell_to_linked: bool,
        #[serde(default)]
        grant_trigger_spell_sunburst: bool,
        #[serde(default)]
        pay_any_mana_for_damage: Option<ManaColor>,
        #[serde(default)]
        pay_up_to_life_gained_mana_to_draw: bool,
        #[serde(default)]
        gambit_combat_directive: bool,
    },
    Animate {
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        add_types: CardTypeMask,
        #[serde(default)]
        set_types: Option<CardTypeMask>,
        #[serde(default)]
        remove_types: CardTypeMask,
        #[serde(default)]
        add_subtypes: SmallVec<[SubtypeId; 2]>,
        #[serde(default)]
        set_subtypes: Option<SmallVec<[SubtypeId; 2]>>,
        #[serde(default)]
        set_colors: Option<ColorMask>,
        #[serde(default)]
        add_colors: ColorMask,
        #[serde(default)]
        add_keywords: SmallVec<[KeywordId; 2]>,
        #[serde(default)]
        set_power: Option<Box<Amount>>,
        #[serde(default)]
        set_toughness: Option<Box<Amount>>,
        #[serde(default)]
        keep_existing_types: bool,
        #[serde(default)]
        still_a_land: bool,
        #[serde(default)]
        remove_all_abilities: bool,
        #[serde(default)]
        granted_ability_texts: Vec<String>,
        #[serde(default)]
        choose_creature_type: bool,
        #[serde(default)]
        choose_basic_land_type: bool,
        #[serde(default)]
        choose_color: Option<AnimateColorChoice>,
        /// "Return it to the battlefield. It's a Zombie in addition to its other types": what it is
        /// counts as it enters, what it becomes or gains only after that (CR 611.2e).
        #[serde(default)]
        as_it_enters: bool,
        /// "Gains all creature types".
        #[serde(default)]
        all_creature_types: bool,
    },
    Attach {
        #[serde(default)]
        attach_object: Option<Box<Selector>>,
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        attach_equipment_from_self_lki: bool,
    },
    SwitchPt {
        #[serde(default)]
        duration: Option<Duration>,
    },
    CounterSpell {
        #[serde(default)]
        replacement_zone: Option<CounterReplacementZone>,
        #[serde(default)]
        unless_pays_generic: Option<Box<Amount>>,
        #[serde(default)]
        on_countered_steal_filter: Option<Box<ObjectFilter>>,
    },
    AddMana {
        production: ManaProduction,
        #[serde(default)]
        restriction: Option<ManaRestrictionTag>,
        #[serde(default)]
        restriction_spec: Option<Box<ManaSpendingRestriction>>,
        #[serde(default)]
        retain_until_eot: bool,
        #[serde(default)]
        delayed_rider: Option<Box<DelayedTriggerPayload>>,
    },
    RetainMana {
        /// `ColorMask::ALL_COLORS | ColorMask::C` for all.
        colors: ColorMask,
    },
    PhaseOut {
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        cant_phase_in_while_source_controlled: bool,
    },
    ExtraTurn,
    SkipTurn,
    EndTurn {
        #[serde(default)]
        active_player_may: bool,
    },
    /// `amount` of them, or one (CR 500.8).
    ExtraCombatPhase {
        after: ExtraPhaseAfter,
        then_main: bool,
    },
    SkipCombatPhase,
    EndCombatPhase,
    Sacrifice {
        #[serde(default)]
        select: SelectionMod,
    },
    Win {
        #[serde(default)]
        condition: Option<Box<Condition>>,
    },
    Lose {
        #[serde(default)]
        condition: Option<Box<Condition>>,
    },
    SuspendTick,
    SuspendCast,
    DelayedTrigger {
        #[serde(default)]
        delayed: Option<DelayedTriggerPayload>,
        #[serde(default)]
        inline_delayed: Option<DelayedInlineTriggerSpec>,
        #[serde(default)]
        return_target_and_sacrificed_at_upkeep: bool,
    },
    DelayedTapManaTrigger {
        all_players: bool,
        #[serde(default)]
        land_subtype: Option<SubtypeId>,
        mana: SmallVec<[ManaColor; 2]>,
        to_tapping_player: bool,
    },
    /// These players have this rule for a while.
    GiveRule {
        rule: Box<crate::RuleMod>,
        duration: Duration,
        /// A rule about fighting is only about these creatures, or about those that these players control.
        #[serde(default)]
        about: Option<Box<Selector>>,
        /// "During their next turn": it's their turn that it ends with, and not yours.
        #[serde(default)]
        until_theirs: bool,
    },
    GrantPlayer {
        #[serde(default)]
        rules: Vec<PlayerRuleKind>,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        extra_land_plays: Option<u16>,
        #[serde(default)]
        spend_mana_as_any_color_top_of_library: bool,
        #[serde(default)]
        steal_opponent_entering_creatures_until_eot: bool,
        #[serde(default)]
        opponents_spells_cost_more_until_next_turn: Option<(bool, u16)>,
        #[serde(default)]
        double_tokens_this_turn: bool,
        #[serde(default)]
        flash_cast_condition: Option<Box<Condition>>,
        #[serde(default)]
        extra_loyalty_activations_this_turn: Option<u8>,
        #[serde(default)]
        planar_action: Option<PlanarActionKind>,
    },
    Fight {
        with: Box<Selector>,
        #[serde(default)]
        excess_damage_to_mana: Option<ManaColor>,
    },
    Discard {
        #[serde(default)]
        select: SelectionMod,
    },
    /// These very ones, if they're still in hand: "draw a card and reveal it. If it isn't a land card,
    /// discard it".
    DiscardThese,
    DiscardHand {
        #[serde(default)]
        draw_that_many: bool,
        #[serde(default)]
        draw_after: Option<Box<Amount>>,
    },
    /// "You choose a nonland card from it": some of these, for what's done with them next. The step's
    /// name is for them. Of a kind without a number it's all there are.
    Pick {
        which: Vec<Kept>,
    },
    Tap {
        #[serde(default)]
        select: SelectionMod,
    },
    Untap {
        #[serde(default)]
        select: SelectionMod,
    },
    TapOrUntap,
    FreezeUntap {
        #[serde(default)]
        duration: Option<Duration>,
    },
    Transform,
    Flip,
    Convert,
    TurnFace {
        face_up: bool,
        #[serde(default)]
        select: SelectionMod,
    },
    Dig {
        spec: Box<DigSpec>,
        #[serde(default)]
        look_only: bool,
    },
    ExileUntil {
        spec: Box<ExileUntilSpec>,
    },
    PileSplit {
        spec: PileSplitSpec,
    },
    GrantPlayFromExile {
        spec: PlayFromExileSpec,
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        cast_spell_cost_tax_for_opponents: Option<u16>,
    },
    /// "Target instant or sorcery card in your graveyard gains flashback until end of turn."
    GiveCards {
        given: Box<crate::GivenKeyword>,
    },
    GrantGraveyardCast {
        #[serde(default)]
        spec: Option<GraveyardCastGrantSpec>,
        #[serde(default)]
        grant_adventure_until_end_of_next_turn: bool,
    },
    CastFree {
        #[serde(default)]
        spec: Option<Box<CastFreeSpec>>,
        #[serde(default)]
        cast_any_number_from_exiled: bool,
    },
    Goad {
        #[serde(default)]
        duration: Option<Duration>,
    },
    /// Of a spell.
    CantBeCountered,
    /// Of a spell: when it enters. Of what has just been put onto the battlefield: now.
    EntersWith {
        with: Vec<crate::replace::EntersWith>,
    },
    Explore,
    Connive {
        #[serde(default)]
        for_each_convoking_creature_steps: Vec<EffectStep>,
    },
    Regenerate,
    CantRegenerate,
    PayCost,
    GainControl {
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        untap: bool,
    },
    Reveal {
        #[serde(default)]
        select: SelectionMod,
        #[serde(default)]
        look_only: bool,
        #[serde(default)]
        special_tag: Option<SpecialRevealTag>,
    },
    PreventDamage {
        spec: Box<DamagePreventionSpec>,
    },
    /// "If a creature would die this turn, exile it instead": that's so from now on, for a while, or
    /// only the next time it happens.
    ReplaceForNow {
        replacement: Box<crate::replace::ReplacementDef>,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        once: bool,
    },
    /// "Until end of turn, you may play lands from your graveyard": also what gets there later. A
    /// `ZonePlayPermission`, an `AltCastPermission` or a `TopOfLibraryVisibility`, for this turn.
    MayPlayThisTurn {
        permission: Box<crate::static_def::StaticBody>,
    },
    ExileInsteadOfDying {
        #[serde(default)]
        duration: Option<Duration>,
    },
    CombatRestriction {
        #[serde(default)]
        spec: Option<TimedCombatRestrictionSpec>,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        choose_odd_or_even_cant_block: bool,
        #[serde(default)]
        must_attack_next_combat: bool,
        #[serde(default)]
        must_attack_player: Option<PlayerRef>,
        #[serde(default)]
        until_your_next_turn_directive: Option<(bool, bool)>,
    },
    BecomeCopy {
        copy_source: Box<Selector>,
        #[serde(default)]
        duration: Option<Duration>,
        #[serde(default)]
        copy_mod: Option<Box<CopyModificationSpec>>,
    },
    RedirectTargets {
        spec: RedirectTargetsSpec,
    },
    CastNameLock {
        name_ref: Ref,
        #[serde(default)]
        duration: Option<Duration>,
    },
    // Keyword actions & special mechanics
    GainEnergy,
    BecomeMonarch,
    Saddle,
    /// The crew ability of this Vehicle has resolved (CR 702.122e).
    BecomeCrewed,
    CumulativeUpkeep {
        cost: Vec<CostDef>,
        /// What there is to do instead of a price: "Cumulative upkeep—Add {R}".
        #[serde(default)]
        doing: Vec<EffectStep>,
    },
    /// Sacrifices a creature, which is exploited (CR 702.110b).
    Exploit,
    BecomeRenowned,
    Exert,
    Amass {
        #[serde(default)]
        subtype: Option<SubtypeId>,
    },
    Incubate {
        #[serde(default)]
        count: Option<Box<Amount>>,
    },
    Populate,
    Manifest,
    Cloak,
    ManifestDread,
    Monstrosity,
    Bolster,
    Adapt,
    Discover,
    Clash,
    Detain,
    Suspect {
        #[serde(default)]
        unsuspect: bool,
    },
    CollectEvidence {
        /// This card is no evidence itself.
        #[serde(default)]
        with_others: bool,
    },
    Forage,
    Endure,
    TimeTravel,
    Fateseal,
    /// As many as the step's amount.
    FlipCoin {
        #[serde(default)]
        until_lose: bool,
    },
    /// As many as the step's amount.
    RollDie {
        sides: u16,
        #[serde(default)]
        keep: DiceKept,
        #[serde(default)]
        bonus: Option<Box<Amount>>,
        #[serde(default)]
        table: Vec<DieRollBranch>,
    },
    CreateEmblem {
        abilities: Vec<String>,
    },
    DoubleOrTriple {
        spec: DoubleOrTripleSpec,
    },
    Exchange {
        spec: ExchangeSpec,
    },
    ChooseDesignation {
        kind: DesignationKind,
    },
    VentureIntoDungeon {
        undercity: bool,
    },
    TakeInitiative,
    /// Copies of cards that can be cast (CR 707.12), `amount` of each.
    CopyCards {
        #[serde(default)]
        select: SelectionMod,
    },
    TemptWithRing,
    Airbend,
    /// "Reveal cards from the top of your library until you reveal a land card", `amount` of them. The
    /// step's name is for what it went on for.
    TurnOver {
        until: Box<ObjectFilter>,
        /// They're exiled, one after the other, instead of only revealed.
        exile: bool,
        /// Each player does it, and the name is for what all of them stopped at.
        #[serde(default)]
        together: bool,
    },
    /// "Put the rest on the bottom of your library": as many of them as are still where they were when
    /// they were turned over.
    PutLeft {
        to: LeftTo,
    },
    /// "For as long as it has a flood counter on it": that's how long whatever the steps after this one
    /// begin will last, whatever they say, up to the next of these with no counter.
    AsLongAsItHas {
        #[serde(default)]
        counter: Option<CounterId>,
    },
    /// "This ability still resolves if its target becomes illegal."
    ResolvesAnyway,
    /// CR 701.55. The step's actor chooses.
    VillainousChoice {
        options: [Vec<EffectStep>; 2],
        labels: [String; 2],
        /// How often they have faced it already, when they face it more than once.
        #[serde(default)]
        faced: u8,
    },
    Vote {
        spec: VoteSpec,
    },
    Prepare,
    Unprepare,
    IncreaseSpeed,
    Meld {
        partner_name: String,
        result_name: String,
        #[serde(default)]
        tapped_and_attacking: bool,
        #[serde(default)]
        partner_must_attack: bool,
    },
    Harness,
    RemoveFromCombat,
    ReselectAttackTarget,
    EmpowerJace,
    Assimilate,
    Heal,
    SolveCase,
    /// "This Class's level becomes N" (CR 717.2a).
    SetClassLevel {
        level: u8,
    },
    // Structured control flow
    ForEachPlayerLoop {
        players: LoopPlayersKind,
        #[serde(default)]
        steps: Vec<EffectStep>,
        #[serde(default)]
        choose_random_opponent: bool,
        #[serde(default)]
        exclude_attacked_last_combat: bool,
        #[serde(default)]
        exclude_event_player: bool,
        #[serde(default)]
        each_chooses: Option<EachChooses>,
        /// "For each opponent, exile up to one target creature that player controls": of these targets,
        /// each round is only about the ones that are that player's.
        #[serde(default)]
        own_targets: Vec<u16>,
        /// "Any opponent may have you put that card into your graveyard": it can only be put there once,
        /// so nobody is asked after the one who does.
        #[serde(default)]
        until_one_does: bool,
    },
    PunisherChoice {
        spec: PunisherSpec,
    },
    /// "Each player chooses a creature they control", and the next step is about the rest: the step's
    /// players, one after the other. What's kept has the name of the step, and with `OTHER_PILE` that's
    /// what isn't.
    ChooseToKeep {
        keep: Box<KeepSome>,
    },
    /// These steps, as many times as it says, or once. `RepeatThis` among them has them done again.
    RepeatSequence {
        steps: Vec<EffectStep>,
        #[serde(default)]
        times: Option<Box<Amount>>,
    },
    /// "Repeat this process": what it's in starts over when it has come to its end. "Once", "twice more":
    /// at most that many times.
    RepeatThis {
        #[serde(default)]
        times: Option<Box<Amount>>,
    },
    ConditionalSequence {
        condition: Box<Condition>,
        then_steps: Vec<EffectStep>,
        #[serde(default)]
        else_steps: Vec<EffectStep>,
    },
}
