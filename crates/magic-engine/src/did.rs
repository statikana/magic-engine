//! What an ability has done so far, one entry for each thing it did. "That many", "this way" and "if you
//! do" are questions about this list.

use std::sync::Arc;

use magic_ir::{
    Alike, CardTypeMask, ColorMask, CostDef, CostObjectTarget, CountedThisWayKind, EffectOp,
    RollOutcome, Zone,
};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::id::{ObjectId, PlayerId};
use crate::state::{GameState, LkiSnapshot, PendingCostPaymentPlan, opt_arc_serde};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    Destroyed,
    Sacrificed,
    Exiled,
    Discarded,
    Milled,
    /// Put somewhere else, without one of the words above.
    Moved,
    Tapped,
    Revealed,
    /// One card. No card is an entry too, with 0.
    Drew,
    Damage,
    /// What a creature got beyond what it took to kill it. That's in `Damage` as well.
    Excess,
    GainedLife,
    LostLife,
    RemovedCounters,
    /// A number somebody chose or paid.
    Number,
    /// "You may": whoever was asked did it, or didn't.
    Agreed,
    Declined,
    /// All of it, and there was something to discard.
    DiscardedHand,
    /// Had to discard and had nothing, or chose nothing.
    DiscardedNothing,
    /// "If you don't put it onto the battlefield".
    LeftWhereItWas,
    /// One of two permanents that changed hands, or a number that did.
    Exchanged,
    /// Their library.
    Shuffled,
    /// One die, and its result.
    Rolled,
    /// One coin: 1 for a flip that's won, or heads.
    Flipped,
    /// One vote: which option by its place, which player by their seat, or `which` card. Without
    /// anybody it's only the beginning of the vote.
    Voted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Did {
    /// A step that comes later has a higher number, also in a loop. 0 is paying for it.
    pub step: u16,
    /// The step that said "each player": this was one of them, in their turn.
    pub round: Option<u16>,
    pub what: What,
    pub who: Option<PlayerId>,
    pub which: Option<ObjectId>,
    #[serde(with = "opt_arc_serde")]
    pub was: Option<Arc<LkiSnapshot>>,
    pub to: Option<Zone>,
    pub amount: i32,
}

impl Did {
    pub(crate) fn number(what: What, who: Option<PlayerId>, amount: i32) -> Self {
        Self {
            step: 0,
            round: None,
            what,
            who,
            which: None,
            was: None,
            to: None,
            amount,
        }
    }

    pub(crate) fn card(what: What, was: Arc<LkiSnapshot>, to: Option<Zone>) -> Self {
        Self {
            which: Some(was.object_id),
            who: Some(was.controller),
            was: Some(was),
            to,
            ..Self::number(what, None, 1)
        }
    }

    fn is(&self, types: CardTypeMask) -> bool {
        self.was.as_ref().is_some_and(|w| w.types.intersects(types))
    }

    /// Something that can be counted, and not only a word about how it went.
    fn counts(&self) -> bool {
        !matches!(
            self.what,
            What::Excess
                | What::Agreed
                | What::Declined
                | What::DiscardedHand
                | What::DiscardedNothing
                | What::LeftWhereItWas
                | What::Shuffled
                | What::Flipped
                | What::Voted
        )
    }
}

/// What was paid for the ability that's about to resolve.
pub(crate) fn from_the_start(state: &GameState, item: crate::id::StackItemId) -> Vec<Did> {
    let entry = state.stack_entries().iter().find(|e| e.id == item);
    entry.map_or_else(Vec::new, |e| e.choices.did.clone())
}

/// The ability that's resolving did this.
pub(crate) fn note(state: &mut GameState, did: Did) {
    if let Some(vm) = state.resolution_vms_mut().last_mut() {
        let step = vm.step;
        let round = vm
            .subframes
            .iter()
            .rev()
            .find_map(crate::effects::vm::began);
        vm.did.push(Did { step, round, ..did });
    }
}

pub(crate) fn note_number(
    state: &mut GameState,
    what: What,
    who: impl Into<Option<PlayerId>>,
    n: i32,
) {
    note(state, Did::number(what, who.into(), n));
}

/// What was paid for a spell or an ability: part of what it did (CR 608.2k).
pub(crate) fn by_paying(state: &GameState, plan: &PendingCostPaymentPlan) -> Vec<Did> {
    let still_there = |l: &LkiSnapshot| state.object(l.object_id).is_some();
    let mut out: Vec<Did> = Vec::new();
    for lki in &plan.sacrificed_lki {
        let what = if still_there(lki) {
            What::Tapped
        } else {
            What::Sacrificed
        };
        out.push(Did::card(what, Arc::clone(lki), None));
    }
    let gone = |ids: &[ObjectId], what: What, out: &mut Vec<Did>| {
        for &id in ids {
            if let Some(lki) = crate::picture::remembered(state, id) {
                out.push(Did::card(what, lki, None));
            }
        }
    };
    gone(&plan.discarded_cards, What::Discarded, &mut out);
    gone(&plan.exiled_cards, What::Exiled, &mut out);
    gone(&plan.revealed_cards, What::Revealed, &mut out);
    if plan.counters_removed > 0 {
        let n = plan.counters_removed as i32;
        out.push(Did::number(What::RemovedCounters, None, n));
    }
    out
}

/// The same where it was paid for at once: what became of what was chosen.
pub(crate) fn by_paying_now(state: &GameState, gone: &[Arc<LkiSnapshot>]) -> Vec<Did> {
    let what = |lki: &LkiSnapshot| {
        let id = lki.object_id;
        let next = ObjectId {
            generation: id.generation + 1,
            ..id
        };
        match state.object(next).map(|o| o.zone) {
            _ if state.object(id).is_some() => What::Tapped,
            Some(Zone::Exile) => What::Exiled,
            Some(Zone::Graveyard) if lki.last_zone == Zone::Hand => What::Discarded,
            _ => What::Sacrificed,
        }
    };
    let all = gone.iter().map(|l| Did::card(what(l), Arc::clone(l), None));
    all.collect()
}

/// What this kind of price does to the things that are chosen for it.
pub(crate) fn price(cost: &CostDef) -> Option<What> {
    match cost {
        CostDef::Sacrifice { .. } => Some(What::Sacrificed),
        CostDef::Discard { .. } => Some(What::Discarded),
        CostDef::ExileFrom { .. } => Some(What::Exiled),
        CostDef::TapOthers { .. } | CostDef::TapSubsetSum { .. } => Some(What::Tapped),
        CostDef::RevealFromHand {
            target: Some(CostObjectTarget::SelfObj),
            ..
        } => None,
        CostDef::RevealFromHand { .. } => Some(What::Revealed),
        _ => None,
    }
}

/// What a step like this does to the things it's about.
fn word(op: &EffectOp) -> Option<What> {
    match op {
        EffectOp::Destroy { .. } => Some(What::Destroyed),
        EffectOp::Sacrifice { .. } => Some(What::Sacrificed),
        EffectOp::Exile { .. }
        | EffectOp::Move {
            to: Some(Zone::Exile),
            ..
        } => Some(What::Exiled),
        EffectOp::Discard { .. } | EffectOp::DiscardThese | EffectOp::DiscardHand { .. } => {
            Some(What::Discarded)
        }
        EffectOp::Mill => Some(What::Milled),
        EffectOp::Bounce { .. } | EffectOp::Move { .. } => Some(What::Moved),
        EffectOp::Tap { .. } => Some(What::Tapped),
        EffectOp::Reveal {
            look_only: false, ..
        } => Some(What::Revealed),
        EffectOp::Draw { .. } => Some(What::Drew),
        EffectOp::Damage { .. } => Some(What::Damage),
        EffectOp::GainLife { .. } => Some(What::GainedLife),
        EffectOp::LoseLife => Some(What::LostLife),
        EffectOp::RemoveCounters { .. } => Some(What::RemovedCounters),
        _ => None,
    }
}

/// This step is done. If it did nothing at all, that's what "that many" is: none. Says so when there
/// was nothing to do it to, because then nobody did it: "sacrifice a creature. If you do, ...".
pub(crate) fn note_nothing(state: &mut GameState, op: &EffectOp) -> bool {
    let (Some(vm), Some(what)) = (state.resolution_vms().last(), word(op)) else {
        return false;
    };
    if vm.did.iter().any(|d| d.step == vm.step && d.counts()) {
        return false;
    }
    note_number(state, what, None, 0);
    let to_something = matches!(
        what,
        What::Destroyed
            | What::Sacrificed
            | What::Exiled
            | What::Discarded
            | What::Moved
            | What::Tapped
            | What::RemovedCounters
    );
    to_something && !matches!(op, EffectOp::DiscardHand { .. })
}

/// The list, to ask it something.
#[derive(Debug, Clone, Copy, Default)]
pub struct Done<'a> {
    pub all: &'a [Did],
    /// The step that's asking.
    pub step: u16,
    /// Where it's one player after the other: the step that said so.
    pub in_round: Option<u16>,
}

impl<'a> Done<'a> {
    pub(crate) fn of(self, what: What) -> impl Iterator<Item = &'a Did> {
        self.all.iter().filter(move |d| d.what == what)
    }

    /// At least one. "None" is written down too.
    pub(crate) fn any(self, what: What) -> bool {
        self.of(what).any(|d| d.amount != 0 || !d.counts())
    }

    pub(crate) fn sum(self, what: What) -> i32 {
        self.of(what).map(|d| d.amount).sum()
    }

    /// Of all of these there's one of this type.
    pub(crate) fn one_is(self, what: What, types: CardTypeMask) -> bool {
        self.of(what).any(|d| d.is(types))
    }

    pub(crate) fn one_isnt(self, what: What, types: CardTypeMask) -> bool {
        self.of(what).any(|d| d.was.is_some() && !d.is(types))
    }

    /// "That many", "that much": what the last step before this one did, all of it together.
    pub(crate) fn last_number(self) -> Option<i32> {
        let counts = || self.all.iter().filter(|d| d.counts());
        let before = counts().map(|d| d.step).filter(|&s| s < self.step).max();
        let step = before.or_else(|| counts().map(|d| d.step).max())?;
        let last = counts().rfind(|d| d.step == step)?;
        // "Each opponent loses half their life. You gain life equal to the life lost this way": once
        // everybody had their turn it's about all of them.
        let everybody = last.round.is_some() && last.round != self.in_round;
        let those = counts().filter(|d| match everybody {
            true => (d.round, d.what) == (last.round, last.what),
            false => d.step == step,
        });
        Some(those.map(|d| d.amount).sum())
    }

    pub(crate) fn that_many(self) -> i32 {
        self.last_number().unwrap_or_else(|| {
            crate::pointing::at_nothing("that many");
            0
        })
    }

    pub(crate) fn rolled(self, outcome: RollOutcome) -> i32 {
        let coins = matches!(outcome, RollOutcome::Won | RollOutcome::Lost);
        let what = if coins { What::Flipped } else { What::Rolled };
        // "You may flip a coin" and didn't.
        let Some(last) = self.of(what).map(|d| d.step).max() else {
            return 0;
        };
        let results = self.of(what).filter(|d| d.step == last && d.who.is_some());
        let results: SmallVec<[i32; 8]> = results.map(|d| d.amount).collect();
        let how_many = |is: &dyn Fn(i32) -> bool| results.iter().filter(|&&n| is(n)).count() as i32;
        match outcome {
            RollOutcome::Total => results.iter().sum(),
            RollOutcome::Between { min, max } => how_many(&|n| (min..=max).contains(&n)),
            RollOutcome::Even => how_many(&|n| n % 2 == 0),
            RollOutcome::Odd => how_many(&|n| n % 2 != 0),
            RollOutcome::Different => {
                let mut all = results.clone();
                all.sort_unstable();
                all.dedup();
                all.len() as i32
            }
            RollOutcome::Won => how_many(&|n| n == 1),
            RollOutcome::Lost => how_many(&|n| n == 0),
        }
    }

    /// Whose cards the last step with any moved, tapped or so.
    pub(crate) fn did_the_last(self) -> SmallVec<[PlayerId; 4]> {
        let last = self.all.iter().filter(|d| d.counts()).map(|d| d.step).max();
        let of_it = |d: &&Did| Some(d.step) == last && d.counts() && d.amount > 0;
        self.all
            .iter()
            .filter(of_it)
            .filter_map(|d| d.who)
            .collect()
    }

    fn last_vote(self) -> impl Iterator<Item = &'a Did> {
        let last = self.of(What::Voted).map(|d| d.step).max();
        let of_it = move |d: &&Did| Some(d.step) == last && d.who.is_some();
        self.of(What::Voted).filter(of_it)
    }

    pub(crate) fn votes(self, n: i32) -> i32 {
        self.last_vote().filter(|d| d.amount == n).count() as i32
    }

    pub(crate) fn vote_won(self, n: i32, or_tied: bool) -> bool {
        let others = self.last_vote().filter(|d| d.amount != n);
        let most = others.map(|d| self.votes(d.amount)).max().unwrap_or(0);
        self.votes(n) > most || or_tied && self.votes(n) == most
    }

    pub(crate) fn has_most_votes(self, id: ObjectId) -> bool {
        let votes = |id| self.last_vote().filter(|d| d.which == Some(id)).count();
        let most = self.last_vote().filter_map(|d| d.which).map(votes).max();
        votes(id) > 0 && Some(votes(id)) == most
    }

    /// Who voted for this one, once for each vote.
    pub(crate) fn voters(self, n: i32) -> impl Iterator<Item = PlayerId> {
        let for_it = move |d: &&Did| d.amount == n;
        self.last_vote().filter(for_it).filter_map(|d| d.who)
    }

    /// "Excess damage dealt this way", by the last step that dealt any.
    pub(crate) fn excess(self) -> i32 {
        let last = self.of(What::Damage).map(|d| d.step).max();
        let excess = self.of(What::Excess).filter(|d| Some(d.step) == last);
        excess.map(|d| d.amount).sum()
    }

    /// Whether the last one who was asked did it.
    pub(crate) fn agreed(self) -> bool {
        let answer = |d: &&&Did| matches!(d.what, What::Agreed | What::Declined);
        let last = self.all.iter().rev().find(|d| answer(&d));
        last.is_some_and(|d| d.what == What::Agreed)
    }

    /// What those were that are counted this way.
    pub(crate) fn what_this_way(
        self,
        kind: CountedThisWayKind,
        you: PlayerId,
    ) -> Vec<&'a LkiSnapshot> {
        let itself = Done {
            all: self.not_only_paid(kind),
            ..self
        };
        let counts = |d: &&'a Did| {
            let one = Done {
                all: std::slice::from_ref(*d),
                ..self
            };
            one.count_this_way(kind, you).is_some_and(|n| n > 0)
        };
        let those = itself.all.iter().filter(counts);
        those.filter_map(|d| d.was.as_deref()).collect()
    }

    /// What was paid only counts if it did nothing of the kind itself.
    fn not_only_paid(self, kind: CountedThisWayKind) -> &'a [Did] {
        let doing = |d: &&Did| d.step > 0 && Self::is_about(kind, d.what);
        let since = self.all.partition_point(|d| d.step == 0);
        if self.all.iter().any(|d| doing(&d)) {
            &self.all[since..]
        } else {
            self.all
        }
    }

    /// "For each card discarded this way". `None` for what isn't kept here.
    pub(crate) fn this_way(self, kind: CountedThisWayKind, you: PlayerId) -> Option<i32> {
        let all = self.not_only_paid(kind);
        Done { all, ..self }.count_this_way(kind, you)
    }

    /// Whether that's a word for it.
    fn is_about(kind: CountedThisWayKind, what: What) -> bool {
        use CountedThisWayKind as K;
        match what {
            What::Sacrificed => kind == K::SacrificedThisWay,
            What::Tapped => kind == K::TappedThisWay,
            What::Exiled => matches!(
                kind,
                K::ExiledThisWay | K::ExiledCardsThisWay | K::ExiledFromHand
            ),
            What::Discarded => matches!(kind, K::DiscardedThisWay | K::GreatestDiscarded),
            What::Revealed => matches!(kind, K::RevealedThisWay | K::NonlandRevealedThisWay),
            _ => false,
        }
    }

    fn count_this_way(self, kind: CountedThisWayKind, you: PlayerId) -> Option<i32> {
        use CountedThisWayKind as K;
        let opponents = |what: What| self.of(what).filter(move |d| d.who != Some(you));
        let how_many = |what: What| Some(self.sum(what));
        match kind {
            K::DestroyedThisWay => how_many(What::Destroyed),
            K::SacrificedThisWay => how_many(What::Sacrificed),
            K::DiscardedThisWay => how_many(What::Discarded),
            K::ExiledThisWay | K::ExiledCardsThisWay => how_many(What::Exiled),
            K::MilledThisWay => how_many(What::Milled),
            K::TappedThisWay => how_many(What::Tapped),
            K::RevealedThisWay => how_many(What::Revealed),
            K::DrawnThisWay => how_many(What::Drew),
            K::DamageDealtThisWay => how_many(What::Damage),
            K::OpponentsDrewThisWay => Some(opponents(What::Drew).map(|d| d.amount).sum()),
            K::OpponentsDidThisWay => Some(opponents(What::Agreed).count() as i32),
            K::OpponentsDidntThisWay => Some(opponents(What::Declined).count() as i32),
            K::PunisherPaidThisWay => Some(self.of(What::Agreed).count() as i32),
            K::PunisherDeclinedThisWay => Some(self.of(What::Declined).count() as i32),
            K::DiscardedHandPlayersThisWay => Some(self.of(What::DiscardedHand).count() as i32),
            K::MilledTotalManaValue => {
                let was = self.of(What::Milled).filter_map(|d| d.was.as_ref());
                Some(was.map(|w| w.mana_value as i32).sum())
            }
            K::LandCardsMilledThisWay => {
                let land = |d: &&Did| d.is(CardTypeMask::LAND);
                Some(self.of(What::Milled).filter(land).count() as i32)
            }
            K::LandCardsPutIntoGraveyardThisWay => {
                let there = |d: &&Did| d.to == Some(Zone::Graveyard) && d.is(CardTypeMask::LAND);
                Some(self.all.iter().filter(there).count() as i32)
            }
            K::NonlandRevealedThisWay => {
                let nonland = |d: &&Did| d.was.is_some() && !d.is(CardTypeMask::LAND);
                Some(self.of(What::Revealed).filter(nonland).count() as i32)
            }
            K::ReturnedToHandThisWay => {
                let to_hand = |d: &&Did| d.to == Some(Zone::Hand);
                Some(self.all.iter().filter(to_hand).count() as i32)
            }
            K::CreaturesDealtDamageThisWay => {
                let creature = |d: &&Did| d.is(CardTypeMask::CREATURE);
                Some(self.of(What::Damage).filter(creature).count() as i32)
            }
            K::GreatestDiscarded => {
                let of = |p| {
                    let theirs = self.of(What::Discarded).filter(move |d| d.who == p);
                    theirs.count() as i32
                };
                self.of(What::Discarded)
                    .map(|d| of(d.who))
                    .max()
                    .or(Some(0))
            }
            K::ExiledFromHand => {
                let from_hand = |d: &&Did| {
                    let was = d.was.as_ref();
                    was.is_some_and(|w| w.last_zone == Zone::Hand)
                };
                Some(self.of(What::Exiled).filter(from_hand).count() as i32)
            }
            K::PutOntoBattlefieldThisWay | K::PutIntoGraveyardThisWay => {
                let zone = match kind {
                    K::PutIntoGraveyardThisWay => Zone::Graveyard,
                    _ => Zone::Battlefield,
                };
                let there = self.all.iter().filter(|d| d.to == Some(zone));
                Some(there.count() as i32)
            }
            K::DealtDamageThisWay | K::PlayersDealtDamageThisWay => {
                let players = kind == K::PlayersDealtDamageThisWay;
                let hit = self.of(What::Damage).filter(|d| d.amount > 0);
                Some(hit.filter(|d| d.was.is_none() == players).count() as i32)
            }
            K::ExcessDamageThisWay => {
                let excess = self.of(What::Excess).filter(|d| d.amount > 0);
                Some(excess.count() as i32)
            }
            _ => None,
        }
    }

    /// "If two cards that share a color were milled this way": the most that do.
    pub(crate) fn sharing(
        self,
        shared: Alike,
        kind: CountedThisWayKind,
        you: PlayerId,
    ) -> Option<i32> {
        let was = || self.all.iter().filter_map(|d| d.was.as_deref());
        let count = |same: &dyn Fn(&LkiSnapshot) -> bool| {
            let those = self
                .all
                .iter()
                .filter(|d| d.was.as_deref().is_some_and(same));
            let those: Vec<Did> = those.cloned().collect();
            Done {
                all: &those,
                ..self
            }
            .this_way(kind, you)
        };
        let most = |n: &mut dyn Iterator<Item = Option<i32>>| n.map(|n| n.unwrap_or(0)).max();
        let most = match shared {
            Alike::Color => most(
                &mut ColorMask::ALL_COLORS
                    .iter()
                    .map(|c| count(&|w| w.colors.contains(c))),
            ),
            Alike::CardType => most(
                &mut CardTypeMask::all()
                    .iter()
                    .map(|t| count(&|w| w.types.contains(t))),
            ),
            Alike::AllCardTypes => most(&mut was().map(|x| count(&|w| w.types == x.types))),
            Alike::Name => {
                most(&mut was().map(|x| count(&|w| crate::filter::lki_matches_name(w, &x.name))))
            }
        };
        Some(most.unwrap_or(0))
    }
}
