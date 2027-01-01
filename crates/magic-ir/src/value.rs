use serde::{Deserialize, Serialize};

use crate::filter::{ObjectFilter, RelativeControl};
use crate::types::{
    ColorMask, CompareOp, CounterId, CounterTarget, ManaColor, PlayerCounterKind, RoundMode,
    StatKind, SubtypeId, Zone,
};

/// Object reference resolved at runtime (CR 608.2h LKI-aware).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Ref {
    SelfObj,
    /// What gives this ability to whatever has it (CR 201.5a), like the Equipment of "equipped
    /// creature has "Sacrifice Blazing Torch: ..."". The compiler writes 0, and the engine which
    /// object it is when it gives the ability.
    Giver {
        #[serde(default)]
        id: u64,
    },
    Target {
        index: u16,
    },
    Binding {
        name: String,
    },
    EventObject,
    Affected,
    AttachedTo,
    LinkedExile,
    /// What was sacrificed, by a cost or by a step before this one. All of it, if it's more than one.
    Sacrificed,
    /// What was revealed to pay for it.
    Revealed,
}

/// Player reference resolved at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum PlayerRef {
    You,
    /// Of a target that is a player, that player: "that player or that planeswalker's controller".
    ControllerOf {
        of: Box<Ref>,
    },
    OwnerOf {
        of: Box<Ref>,
    },
    Target {
        index: u16,
    },
    ActivePlayer,
    EventPlayer,
    DefendingPlayer,
    ChosenOpponent,
    EachLoopPlayer,
    PlayerToYourRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZoneScopeWhose {
    You,
    Opponents,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayerCounterScope {
    You,
    Opponents,
    All,
    DefendingPlayer,
}

/// What's asked of dice that were rolled, or of coins that were flipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RollOutcome {
    Total,
    /// From here on: how many of them.
    Between {
        min: i32,
        max: i32,
    },
    Even,
    Odd,
    Different,
    /// Or heads.
    Won,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CountedThisWayKind {
    ExiledFromHand,
    DamagePrevented,
    GreatestDiscarded,
    ManaPaidJoinForces,
    TappedThisWay,
    DestroyedThisWay,
    SacrificedThisWay,
    DiscardedThisWay,
    ExiledThisWay,
    MilledThisWay,
    MilledTotalManaValue,
    OpponentsDrewThisWay,
    PunisherDeclinedThisWay,
    PunisherPaidThisWay,
    DiscardedHandPlayersThisWay,
    DamageDealtThisWay,
    OpponentsDidThisWay,
    OpponentsDidntThisWay,
    NonlandRevealedThisWay,
    LandCardsPutIntoGraveyardThisWay,
    CreaturesDealtDamageThisWay,
    DrawnThisWay,
    ReturnedToHandThisWay,
    ExiledCardsThisWay,
    LandCardsMilledThisWay,
    ConvokedCreaturesCount,
    RevealedThisWay,
    PutOntoBattlefieldThisWay,
    PutIntoGraveyardThisWay,
    /// Creatures, and whatever else can be dealt damage and isn't a player.
    DealtDamageThisWay,
    PlayersDealtDamageThisWay,
    ExcessDamageThisWay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Alike {
    Color,
    CardType,
    AllCardTypes,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpellsCastWho {
    You,
    ActivePlayer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CostPaidCountKind {
    Exiled,
    Sacrificed,
    RemovedCounters,
}

/// Symbolic integer expression evaluated against live or LKI game state.
///
/// All TS Wave wrappers (`p17bMetric`, `p20bCostPaidCount`, etc.) are flattened into first-class
/// domain variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Amount {
    Const {
        n: i32,
    },
    X,
    AnyNumber,
    Count {
        of: Box<ObjectFilter>,
    },
    Stat {
        of: Ref,
        stat: StatKind,
        #[serde(default)]
        lki: bool,
    },
    Devotion {
        colors: ColorMask,
        #[serde(default)]
        player: Option<PlayerRef>,
    },
    ResultCount {
        #[serde(default)]
        of: Option<String>,
    },
    EventAmount,
    CardsIn {
        zone: Zone,
        of: PlayerRef,
    },
    Life {
        of: PlayerRef,
    },
    /// Of all of your commanders, or of this one.
    CommanderCastCount {
        #[serde(default)]
        of: Option<Ref>,
    },
    KickedCount {
        #[serde(default)]
        tag: Option<String>,
        #[serde(default)]
        multiplier: Option<i32>,
    },
    StormCount,
    GravestormCount,
    Negate {
        of: Box<Amount>,
    },
    Sum {
        args: Vec<Amount>,
    },
    Min {
        args: Vec<Amount>,
    },
    Max {
        args: Vec<Amount>,
    },
    Mul {
        factor: i32,
        of: Box<Amount>,
    },
    Half {
        of: Box<Amount>,
        round: RoundMode,
    },
    Difference {
        left: Box<Amount>,
        right: Box<Amount>,
    },
    Conditional {
        condition: Box<Condition>,
        then_amt: Box<Amount>,
        else_amt: Box<Amount>,
    },

    EnergyCount {
        player: PlayerRef,
    },
    PlayerCounters {
        counter: PlayerCounterKind,
        player: PlayerRef,
        #[serde(default)]
        players: Option<PlayerCounterScope>,
    },
    PlayerCounterDifference {
        player: PlayerRef,
        counter: PlayerCounterKind,
        target: i32,
    },
    CountersOn {
        counter: CounterTarget,
        of: Ref,
    },
    CountersRemovedThisWay,
    DistinctCounterKindsOn {
        of: Ref,
    },
    TotalCountersAmong {
        filter: Box<ObjectFilter>,
    },
    CountersAmong {
        filter: Box<ObjectFilter>,
        counter: CounterId,
    },
    CountersAmongControlled {
        filter: Box<ObjectFilter>,
        player: PlayerRef,
    },
    CountersAmongPlayersAndPermanents {
        #[serde(default)]
        counter: Option<CounterTarget>,
    },

    TappedCostPower,
    ColorsOfManaSpentToCast {
        #[serde(default)]
        of: Option<Ref>,
    },
    ManaSpentToCast {
        #[serde(default)]
        of: Option<Ref>,
        /// Only what such a source made.
        #[serde(default)]
        from: Option<ManaSourceKind>,
    },
    DistinctCardTypesInZone {
        zone: Zone,
        whose: ZoneScopeWhose,
    },
    /// How many votes there were for the option at this place (CR 701.38).
    Votes {
        n: u8,
    },
    VotesFor {
        player: PlayerRef,
    },
    /// "The number of opponents who voted for a choice you didn't vote for".
    OpponentsVoted {
        alike: bool,
    },
    /// Of the dice or the coins of the last step that rolled or flipped any.
    Rolled {
        outcome: RollOutcome,
    },
    /// How many of these it devoured.
    DevouredCount {
        #[serde(default)]
        of: Option<Box<ObjectFilter>>,
    },
    OpponentCount,
    Domain {
        player: PlayerRef,
    },
    PartyCount {
        player: PlayerRef,
    },
    AttachmentsOn {
        target: Ref,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    UnlockedDoorsCount {
        player: PlayerRef,
    },
    ExcessDamage,
    LastEffectAmount,
    ColorsAmongPermanents {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
        player: PlayerRef,
    },
    DungeonsCompleted {
        player: PlayerRef,
    },
    GreatestStatAmong {
        filter: Box<ObjectFilter>,
        stat: StatKind,
    },
    LeastStatAmong {
        filter: Box<ObjectFilter>,
        stat: StatKind,
    },
    TotalStatAmong {
        filter: Box<ObjectFilter>,
        stat: StatKind,
    },
    /// What it was as this was cast or activated: "the greatest power among creatures you controlled
    /// as you cast this spell". The face says all there are of it in `as_cast`.
    AsCast {
        of: Box<Amount>,
    },
    GreatestBaseToughnessControlled {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    GreatestControlledCount {
        filter: Box<ObjectFilter>,
    },
    /// "The greatest number of creatures you control that have a creature type in common".
    MostSharing {
        what: crate::Shared,
        filter: Box<ObjectFilter>,
    },
    TargetsBeyondFirst,
    /// How often the `ExtraPrice` with this number on the card was paid for it. For another spell or
    /// what it became, it's what this card let its caster pay.
    ExtraPaid {
        nth: u16,
        of: Ref,
    },
    CreaturesBlocking {
        of: Ref,
    },
    /// By you, as attackers were declared. Who leaves combat afterwards doesn't matter.
    PlayersAttackedThisCombat,
    ColorsOfObject {
        of: Ref,
    },
    PlayerSpeed {
        player: PlayerRef,
    },

    // Flattened metrics (replacing TS `p17bMetric` / `p20bCostPaidCount`)
    DistinctManaValuesInGraveyard {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    CreatureTypesAmong {
        filter: Box<ObjectFilter>,
    },
    CardsDrawnThisTurn {
        player: PlayerRef,
    },
    LifeLostThisTurn {
        player: PlayerRef,
    },
    OpponentsAttackedThisTurn,
    /// How many opponents this holds for. In there, each of them is `PlayerRef::EachLoopPlayer`.
    OpponentsLike {
        like: Box<Condition>,
    },
    /// Under your control. It counts what it was when it left, too.
    EnteredThisTurn {
        filter: Box<ObjectFilter>,
    },
    /// Put into a graveyard from the battlefield.
    DiedThisTurn {
        filter: Box<ObjectFilter>,
    },
    DistinctLandNamesControlled,
    DistinctNamesControlled {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    DistinctNamesCount {
        of: Box<ObjectFilter>,
    },
    DistinctColorsAmongControlled,
    DistinctPowersControlled,
    LifeGainedThisTurn,
    StartingLifeDifference,
    StartingLife,
    /// "The highest life total among all players", or the lowest.
    MostLife {
        #[serde(default)]
        least: bool,
        #[serde(default)]
        opponents: bool,
    },
    CreaturesAttackedWithThisTurn,
    CreaturesAttackedTotalThisTurn,
    OpponentsDealtDamageThisTurn,
    CommanderColorIdentityCount,
    LandsOpponentControlsProducingColorless,
    SameNameInGraveyardAsSpell,
    TargetsCount,
    TargetsMatchingCount {
        filter: Box<ObjectFilter>,
    },
    TargetColorsCount,
    TargetCounterCount {
        #[serde(default)]
        counter: Option<CounterTarget>,
    },
    TargetPower,
    TargetsTotalManaValue,
    TotalManaValueOfTargetSpec {
        index: u16,
    },
    CostPaidCount {
        kind: CostPaidCountKind,
    },

    ChosenPlayerZoneCount {
        zone: Zone,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    OpponentsWithLifeLessThanHalfStarting,
    CountedThisWay {
        kind: CountedThisWayKind,
        /// Only those that were this player's: "for each creature destroyed this way, its controller ...".
        #[serde(default)]
        whose: Option<Box<PlayerRef>>,
        /// Only those that were like this: "for each creature card exiled this way".
        #[serde(default)]
        of: Option<Box<ObjectFilter>>,
        /// The most of them that have this in common: "two cards that share a color".
        #[serde(default)]
        sharing: Option<Alike>,
    },
    /// "The greatest mana value among cards discarded this way", "the total power of the creatures
    /// sacrificed this way".
    StatThisWay {
        kind: CountedThisWayKind,
        stat: StatKind,
        greatest: bool,
        #[serde(default)]
        whose: Option<Box<PlayerRef>>,
        #[serde(default)]
        of: Option<Box<ObjectFilter>>,
    },
    CreaturesDiedThisTurn {
        #[serde(default)]
        controller: Option<RelativeControl>,
    },
    NontokenCreaturesDiedThisTurn {
        #[serde(default)]
        controller: Option<RelativeControl>,
    },
    SpellsCastThisTurnCount {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
        #[serde(default)]
        who: Option<SpellsCastWho>,
        /// Only those cast before the spell the event is about.
        #[serde(default)]
        before_it: bool,
    },
    OpponentsLifeLostThisTurn,
    CardsDiscardedThisTurn,
    OpponentsControllingMoreCount {
        filter: Box<ObjectFilter>,
    },
    OpponentsControllingFilterCount {
        filter: Box<ObjectFilter>,
    },
    OpponentsWithHandMaxCount {
        max: u16,
    },
    OpponentsDealtCombatDamageBySelfOrSubtypeThisTurn {
        subtype: SubtypeId,
    },
    AttackingCountToPlayer {
        player: PlayerRef,
    },
    FractionalLifeLoss {
        player: PlayerRef,
        denominator: u16,
        round: RoundMode,
    },
    HandSizeDifference {
        #[serde(default)]
        target_player: Option<PlayerRef>,
        #[serde(default)]
        cap: Option<i32>,
    },
    TokensCreatedThisTurn {
        #[serde(default)]
        player: Option<PlayerRef>,
    },
    CardsPutIntoGraveyardFromHandOrLibraryThisTurn {
        #[serde(default)]
        player: Option<PlayerRef>,
    },
    DamageDealtToOpponentsThisTurn,
    DamageDealtToSelfByPlayerThisTurn {
        player: PlayerRef,
    },
    PlayersLostLifeThisTurnCount,
    /// How many times the Ring has tempted them this game.
    RingTempted {
        player: PlayerRef,
    },
    SacrificedPermsThisTurn,
    GreatestOpponentCardsDrawnThisTurn,
    ExiledCardsSharingTypeCount {
        #[serde(default)]
        owner: Option<RelativeControl>,
    },
    TimesAttackedThisTurn {
        #[serde(default)]
        of: Option<Ref>,
    },
    UnspentManaTotal {
        #[serde(default)]
        player: Option<PlayerRef>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpponentComparisonMetric {
    Lands,
    Creatures,
    Life,
    Hand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpponentMetricKind {
    Life,
    Hand,
    Graveyard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpellsLastTurnMode {
    None,
    SinglePlayerAtLeast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NamedAltCostKind {
    Surge,
    Prowl,
    Spectacle,
    Freerunning,
    WebSlinging,
    Mayhem,
    Madness,
    Miracle,
    Suspend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LifeCompareWho {
    You,
    AnyOpponent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManaSourceKind {
    Treasure,
    Artifact,
    Creature,
    Cave,
    Desert,
    /// {S}, CR 107.4h.
    Snow,
}

fn default_one_u16() -> u16 {
    1
}

/// Boolean condition evaluated for intervening-if triggers, static conditions, and step gates.
///
/// All TS Wave wrappers (`p17bCondition`, `p20bCondition`) are flattened into first-class variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Condition {
    /// "If grace gets more votes", "or the vote is tied".
    VoteWon {
        n: u8,
        or_tied: bool,
    },
    Compare {
        left: Box<Amount>,
        op: CompareOp,
        right: Box<Amount>,
    },
    And {
        of: Vec<Condition>,
    },
    Or {
        of: Vec<Condition>,
    },
    Not {
        of: Box<Condition>,
    },
    /// "If you controlled a Dragon as you cast this spell".
    AsCast {
        of: Box<Condition>,
    },

    /// Cards like this in your graveyard above the one that asks.
    GraveyardAbove {
        filter: Box<ObjectFilter>,
        count: u16,
    },
    IsTurnOf {
        player: PlayerRef,
    },
    IsYourTurn,
    NotYourTurn,
    NotStartingPlayer,
    NotSpellControllerTurn,
    NotEventPlayerTurn,
    IsYourMainPhase,
    ControlCommander,
    Kicked {
        #[serde(default)]
        tag: Option<String>,
        #[serde(default)]
        min_count: Option<u16>,
    },
    Evoked,
    Escaped,
    Foretold,
    Blitzed,
    Saddled,
    ExertedThisTurn,
    Monstrous,
    GiftPromised,
    TributePaid,
    IsPaired,
    HasEnduringStory,
    IsHarnessed,
    IsSuspended,
    IsRenowned,
    SelfPrepared,
    IsImpending,
    IsDay,
    IsNight,
    /// Any dungeon, or the one with this name.
    HasCompletedDungeon {
        #[serde(default)]
        named: Option<String>,
    },
    HasInitiative,
    HasCitysBlessing,
    HasMaxSpeed,
    IsMonarch {
        #[serde(default)]
        player: Option<PlayerRef>,
        #[serde(default)]
        relation: Option<RelativeControl>,
    },

    EvolveCompare,
    /// Of something that's gone, how it last was (CR 608.2h).
    MatchesFilter {
        #[serde(default)]
        target: Option<Ref>,
        filter: Box<ObjectFilter>,
        #[serde(default)]
        any: bool,
    },
    ControlsFilter {
        filter: Box<ObjectFilter>,
    },
    PlayerControlsFilter {
        player: PlayerRef,
        filter: Box<ObjectFilter>,
    },
    ObjectState {
        of: Ref,
        #[serde(default)]
        tapped: Option<bool>,
        #[serde(default)]
        attacking: Option<bool>,
        #[serde(default)]
        blocking: Option<bool>,
        #[serde(default)]
        monstrous: Option<bool>,
        #[serde(default)]
        saddled: Option<bool>,
        #[serde(default)]
        equipped: Option<bool>,
        #[serde(default)]
        enchanted: Option<bool>,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },

    CreatureDiedThisTurn,
    CreatureDiedUnderYourControlThisTurn,
    AttackedThisTurn,
    AttackedWithCommanderThisTurn,
    /// One of yours.
    PermanentLeftBattlefieldThisTurn,
    GainedLifeThisTurn {
        #[serde(default)]
        min: Option<Box<Amount>>,
    },
    OpponentGainedLifeThisTurn,
    YourTeamGainedLifeThisTurn,
    WasCast {
        #[serde(default)]
        from_hand: bool,
    },
    OpponentCount {
        op: CompareOp,
        count: u16,
    },
    AnyPlayerLife {
        op: CompareOp,
        count: i32,
    },
    AnyOpponentMetric {
        metric: OpponentMetricKind,
        op: CompareOp,
        count: i32,
    },
    DistinctControlledCreaturePowers {
        count: u16,
    },
    CameUnderControlSinceLastUpkeep,
    NinjutsuWindow,
    LkiToughnessLessThan {
        max: i32,
    },
    OpponentLostLifeThisTurn,
    YouLostLifeThisTurn,
    PlayerLostLifeThisTurn {
        player: PlayerRef,
    },
    PlayerLostLifeAtLeastThisTurn {
        min: i32,
        #[serde(default)]
        opponent_only: bool,
        /// Only what damage did, and all of that.
        #[serde(default)]
        by_damage: bool,
    },
    PlayerLostLifeLastTurn,
    DescendedThisTurn,
    ManaColorSpentToCast {
        #[serde(default)]
        color: Option<ManaColor>,
        #[serde(default)]
        min_total: Option<u16>,
    },
    SameColorManaSpentAtLeast {
        min: u16,
        #[serde(default)]
        color: Option<ManaColor>,
    },
    OpponentComparison {
        metric: OpponentComparisonMetric,
    },
    OpponentControlsAtLeastNMore {
        filter: Box<ObjectFilter>,
        n: u16,
    },
    MoreCardsInHandThanEachOpponent,
    YouHaveMostLife,
    YourLifeLessThanStarting,
    LifeAtLeastAboveStarting {
        delta: i32,
    },
    LifeCompareHalfStarting {
        who: LifeCompareWho,
        op: CompareOp,
    },

    ClassLevelIs {
        level: u8,
    },
    ClassLevelAtLeast {
        level: u8,
    },
    CaseSolved,
    CaseUnsolved,
    SelfAttackedThisTurn,
    ExhaustUnused {
        ability_id: String,
    },
    TrainingGreaterAttacker,
    DethroneMostLife,
    CreaturesAttackedCountThisTurn {
        min: u16,
    },
    TotalPowerControlled {
        min: i32,
    },
    ColorsAmongControlledPermanents {
        min: u8,
    },
    SourcesDealtDamageThisTurn {
        min: u16,
    },
    CardsPutIntoGraveyardFromAnywhereThisTurn {
        min: u16,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
        #[serde(default)]
        whose: Option<RelativeControl>,
    },
    /// By you.
    SpellsCastThisTurnAtLeast {
        min: u16,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
        /// Not counting the spell that asks.
        #[serde(default)]
        another: bool,
    },
    SelfInZone {
        zone: Zone,
    },
    SpellsCastLastTurn {
        mode: SpellsLastTurnMode,
        count: u16,
    },
    OpponentPoisonAtLeast {
        min: u16,
    },
    NonlandEnteredThisTurn {
        min: u16,
    },
    VoidThisTurn,
    CardsDrawnThisTurnAtLeast {
        min: u16,
    },
    NthMatchingSpellThisTurn {
        ordinal: u8,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    EnteredWithXAtLeast {
        n: i32,
    },
    AttackingTotalPowerAtLeast {
        min: i32,
    },
    AttackingCount {
        op: CompareOp,
        n: u16,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    AttackingYouCount {
        op: CompareOp,
        n: u16,
    },
    FirstCombatPhaseOfTurn,
    EventPlayerHandCount {
        op: CompareOp,
        count: u16,
    },
    CardLeftYourGraveyardThisTurn,
    CommittedCrimeThisTurn,
    ControlledByOtherThanOwner,
    AnchorWordChosen {
        word: String,
    },
    YouWereAttackedThisCombat,
    DiedThisWay {
        #[serde(default)]
        of: Option<Ref>,
    },
    MostCommonColorAmongPermanents {
        color: ManaColor,
        allow_tie: bool,
    },
    /// By you, from your hand.
    NoSpellCastFromHandThisTurn,
    NoSpellCastThisTurn,
    EnteredUnderYourControlThisTurn {
        filter: Box<ObjectFilter>,
        #[serde(default)]
        min: Option<u16>,
    },
    PaidNamedAltCost {
        kind: NamedAltCostKind,
    },
    AltCostPaid {
        #[serde(default)]
        mana_cost: Option<String>,
    },
    AdditionalCostPaid {
        #[serde(default)]
        mana_cost: Option<String>,
    },
    /// Of the creature the event is about: "whenever a creature becomes tapped, if it isn't ...".
    NotBeingDeclaredAsAttacker,
    SelfDealtDamageToOpponentThisTurn,
    DamageDealtToSelfThisTurnAtLeast {
        min: i32,
    },
    EventObjectEnteredThisTurn,
    SelfEnteredThisTurn,
    DistinctManaValuesInGraveyardAtLeast {
        min: u16,
    },
    AnyGraveyardAtLeast {
        min: u16,
    },
    ControlledTargetAtResolution {
        target_index: u16,
    },
    /// "If this is the second time this ability has resolved this turn."
    AbilityResolvedThisTurn {
        times: u16,
    },
    IsAttackingAlone {
        of: Ref,
    },
    HasntDealtDamageYet {
        of: Ref,
    },
    YourTurnsTakenAtLeast {
        min: u16,
        #[serde(default)]
        only_during_your_turn: bool,
    },
    YouDiscardedThisTurn,
    DiscardedCardThisTurn {
        who: RelativeControl,
    },
    NoMatchingCardsInHand {
        filter: Box<ObjectFilter>,
    },
    OnlyNamedOrNoMatchingInHand {
        filter: Box<ObjectFilter>,
    },
    SpellWasBargained,
    AbilityTargetsFilter {
        filter: Box<ObjectFilter>,
    },
    TargetsStackSpell {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    OpponentCastSpellsAtLeast {
        n: u16,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    OpponentHadPermEnteredThisTurn {
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
        #[serde(default = "default_one_u16")]
        min: u16,
    },
    OpponentDrewCardsAtLeastThisTurn {
        min: u16,
    },
    OpponentCardsPutIntoGraveyardAtLeastThisTurn {
        min: u16,
        #[serde(default)]
        filter: Option<Box<ObjectFilter>>,
    },
    OpponentSearchedLibraryThisTurn,
    YourCreatureSpellCounteredByOpponentThisTurn,
    YourNoncreatureDestroyedByOpponentThisTurn,
    DealtDamageByCreaturesAtLeastThisTurn {
        min: i32,
    },

    EventAbilityIsNotMana,
    EventAbilityLifePaid,
    EventSpellWasKicked,
    EventSpellHasKeyword {
        keyword: String,
    },
    EventSpellNoColoredManaSpent,
    EventSpellManaSpentLessThanMv,
    EventEnteredOrCastFromZone {
        zone: Zone,
    },
    EventEnteredOrCastFromGraveyardAny,
    EventWasAttachedEnchantedOrEquipped,
    EventCrewCountEquals {
        count: u16,
    },
    EventDamageDealtBySubtype {
        subtype: SubtypeId,
    },
    EventDamagedTargetDealtExcessDamageThisTurn,
    EventAttackingPlayerWithMostLife,
    EventAttackerHasAnotherUnattackedOpponent,
    EventMinAttackersToYouOrPlaneswalkers {
        min: u16,
    },
    EventPlayerControlsMoreThanYou {
        filter: Box<ObjectFilter>,
    },
    EventPlayerControlsMoreThanEachOther {
        filter: Box<ObjectFilter>,
    },
    EventObjectGreatestPowerAmongAll,

    PutCounterOnCreatureThisTurn {
        who: RelativeControl,
    },
    SacrificedFilterThisTurn {
        filter: Box<ObjectFilter>,
        min: u16,
        who: RelativeControl,
    },
    NoCreaturesAttackedThisTurn,
    CastCreatureAndNoncreatureThisTurn,
    EnchantedCreaturePowerAtLeast {
        min: i32,
    },
    AllLandsAreSubtype {
        subtype: SubtypeId,
    },
    YouControlGreatestManaValueFilter {
        filter: Box<ObjectFilter>,
    },
    YourTeamControlsOtherFilter {
        filter: Box<ObjectFilter>,
    },
    PlayersLostGameAtLeast {
        min: u16,
    },
    SelfAttackedThisCombat,
    SelfDidntAttackThisTurn,
    SelfHaventAddedManaThisTurn,
    ZoneChangeFromToThisTurn {
        #[serde(default)]
        from: Option<Zone>,
        to: Zone,
        filter: Box<ObjectFilter>,
        min: u16,
    },
    CounterPutOnSelfThisTurn,
    PlayerHadAnotherLandEnterThisTurn,
    HasCardsExiledWithSelf,
    NoSameNameControlledOrInGraveyard,
    CountersAmongFilterAtLeast {
        filter: Box<ObjectFilter>,
        min: u16,
    },
    DidntActivateLoyaltyThisTurn,
    NotPutOntoBattlefieldByThisAbility,
    AnyAttackedPlayerWithMostLife,
    WasDealtCombatDamageBySelfNameThisGame {
        player: PlayerRef,
    },
    PlayerDidntDiscardNonlandThisWay,
    PlayerDiscardedHandThisWay,
    CreatedTokenThisTurn,
    SameNameLandsControlledAtLeast {
        min: u16,
    },
    PlayedLandThisTurn,
    DistinctCardTypesAmongSacrificedAtLeast {
        min: u16,
    },
    PlayerHasFewerHandThan {
        #[serde(default)]
        target_player: Option<PlayerRef>,
        #[serde(default)]
        max: Option<u16>,
    },
    PlayerHasFewerCountersThan {
        counter: PlayerCounterKind,
        max: u16,
    },
    TargetHasFewerCountersThan {
        counter: PlayerCounterKind,
        max: u16,
    },
    SpellCastFromZone {
        zone: Zone,
    },
    DidRevealThisWay,
    WonClashThisWay,
    DidntPutOntoBattlefieldThisWay,
    CastTriggerCreatureSpell,
    ControlAttackingLegendary,
    AllPlayersCantCastCheck,
    SelfRemovedFromCombatOrAttached,
    DidLastOptionalStep,
    SourceExiledThisWay,
    FirstSpellThisTurnWithManaFrom {
        mana_source: ManaSourceKind,
    },
}
