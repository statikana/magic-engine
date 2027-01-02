//! What a [`Ref`] means at this moment: "it", "the sacrificed creature", "the exiled cards". Everything
//! that compares with something, or asks how it is, asks here.

use magic_ir::{
    CardTypeMask, ColorMask, ObjectFilter, ObjectPredicate, Ref, Shared, StatKind, SubtypeId, Zone,
};
use smallvec::SmallVec;

use crate::action::TargetRef;
use crate::did::What;
use crate::eval::{
    EvalContext, object_colors_in_ctx, object_name_in_ctx, object_types_subtypes, read_object_stat,
    resolve_ref,
};
use crate::id::ObjectId;
use crate::state::{GameObject, GameState, LkiSnapshot};

/// One of those things: it's there, or it's gone and this is how it last was (CR 608.2h).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Thing<'a> {
    Now(ObjectId),
    Was(&'a LkiSnapshot),
}

pub(crate) type Things<'a> = SmallVec<[Thing<'a>; 2]>;

/// All it means: more than one for "the sacrificed creatures" or the cards exiled with this.
pub(crate) fn things<'a>(state: &'a GameState, of: &Ref, ctx: &'a EvalContext<'_>) -> Things<'a> {
    let known = |id: ObjectId| match state.object(id) {
        Some(_) => Some(Thing::Now(id)),
        None => ctx.gone(state, id).map(Thing::Was),
    };
    let all: Things<'a> = match of {
        Ref::Sacrificed => ctx.cost_lki().iter().map(|l| Thing::Was(l)).collect(),
        Ref::Revealed => {
            let shown = ctx.done.of(What::Revealed);
            shown
                .filter_map(|d| d.was.as_deref())
                .map(Thing::Was)
                .collect()
        }
        // "You may exile a card. When you do, ... with the exiled card": that one. Else the ones that
        // are exiled with this (CR 607.2a).
        Ref::LinkedExile if ctx.done.any(What::Exiled) => {
            let exiled = ctx.done.of(What::Exiled);
            exiled
                .filter_map(|d| d.was.as_deref())
                .map(Thing::Was)
                .collect()
        }
        Ref::LinkedExile => {
            ctx.board.record_read(crate::state::DirtyMask::EXILE);
            let exiled = state.players().iter().flat_map(|p| &p.exile).copied();
            let with_this = |&id: &ObjectId| {
                ctx.source.is_some()
                    && state.rare(id).is_some_and(|r| r.exiled_by == ctx.source)
                    && !state.object(id).is_some_and(GameObject::is_face_down)
            };
            exiled.filter(with_this).map(Thing::Now).collect()
        }
        Ref::Binding { name } => {
            let named = ctx.bindings.iter().rev().find(|b| b.name == *name);
            let Some(b) = named else {
                return Things::new();
            };
            let there = |id: &&ObjectId| state.object(**id).is_some();
            let now: Things<'a> = b
                .objects
                .iter()
                .filter(there)
                .map(|&id| Thing::Now(id))
                .collect();
            if now.is_empty() {
                b.lki.iter().map(|l| Thing::Was(l)).collect()
            } else {
                now
            }
        }
        // It has left the battlefield: how it was there is what counts, not the card it is now.
        Ref::EventObject
            if let Some(was) = ctx.event_lki
                && was.last_zone == Zone::Battlefield
                && ctx.event_object != Some(was.object_id) =>
        {
            std::iter::once(Thing::Was(was)).collect()
        }
        _ => {
            let id = resolve_ref(state, of, ctx);
            id.and_then(known).into_iter().collect()
        }
    };
    // A target needn't be chosen, and an Aura can be on nothing. These always mean something.
    let always = matches!(
        of,
        Ref::EventObject | Ref::Affected | Ref::Sacrificed | Ref::Revealed
    );
    if always && all.is_empty() {
        crate::pointing::at_nothing("what it's compared with");
    }
    all
}

impl Thing<'_> {
    pub(crate) fn name(self, state: &GameState, ctx: &EvalContext<'_>) -> String {
        match self {
            Thing::Now(id) => object_name_in_ctx(state, id, ctx),
            Thing::Was(l) if l.face_down => String::new(),
            Thing::Was(l) => l.name.clone(),
        }
    }

    fn colors(self, state: &GameState, ctx: &EvalContext<'_>) -> ColorMask {
        let colors = match self {
            Thing::Now(id) => object_colors_in_ctx(state, id, ctx),
            Thing::Was(l) => l.colors,
        };
        colors & ColorMask::ALL_COLORS
    }

    fn types(self, state: &GameState, ctx: &EvalContext<'_>) -> CardTypeMask {
        match self {
            Thing::Now(id) => object_types_subtypes(state, id, ctx).0,
            Thing::Was(l) => l.types,
        }
    }

    /// Its creature types, and whether it has them all (CR 702.73a).
    fn creature_types(
        self,
        state: &GameState,
        ctx: &EvalContext<'_>,
    ) -> (SmallVec<[SubtypeId; 4]>, bool) {
        let (types, subtypes, all) = match self {
            Thing::Now(id) => object_types_subtypes(state, id, ctx),
            Thing::Was(l) => (l.types, l.subtypes.clone(), l.has_all_creature_types),
        };
        if !types.intersects(CardTypeMask::CREATURE | CardTypeMask::KINDRED) {
            return Default::default();
        }
        let of_a_creature = |s: &SubtypeId| state.db().subtype_kind(*s).goes_with_creatures();
        (subtypes.into_iter().filter(of_a_creature).collect(), all)
    }

    pub(crate) fn stat(
        self,
        stat: StatKind,
        state: &GameState,
        ctx: &EvalContext<'_>,
    ) -> Option<i32> {
        match self {
            Thing::Now(id) => read_object_stat(state, id, stat, ctx),
            Thing::Was(l) => match stat {
                StatKind::Power => l.pt.map(|p| p.power),
                StatKind::Toughness => l.pt.map(|p| p.toughness),
                StatKind::ManaValue => Some(l.mana_value as i32),
            },
        }
    }

    pub(crate) fn shares(
        self,
        what: Shared,
        with: Self,
        state: &GameState,
        ctx: &EvalContext<'_>,
    ) -> bool {
        match what {
            Shared::Color => self.colors(state, ctx).intersects(with.colors(state, ctx)),
            Shared::CardType => self.types(state, ctx).intersects(with.types(state, ctx)),
            Shared::CreatureType => {
                let (mine, all_mine) = self.creature_types(state, ctx);
                let (theirs, all_theirs) = with.creature_types(state, ctx);
                (all_mine && (all_theirs || !theirs.is_empty()))
                    || (all_theirs && !mine.is_empty())
                    || mine.iter().any(|t| theirs.contains(t))
            }
        }
    }
}

/// "The greatest number of creatures you control that have a creature type in common".
pub(crate) fn most_sharing(
    state: &GameState,
    all: &[ObjectId],
    what: Shared,
    ctx: &EvalContext<'_>,
) -> usize {
    let all = || all.iter().map(|&id| Thing::Now(id));
    match what {
        Shared::Color => {
            let of: Vec<_> = all().map(|t| t.colors(state, ctx)).collect();
            let with = |c: ColorMask| of.iter().filter(|x| x.contains(c)).count();
            ColorMask::ALL_COLORS.iter().map(with).max().unwrap_or(0)
        }
        Shared::CardType => {
            let of: Vec<_> = all().map(|t| t.types(state, ctx)).collect();
            let with = |c: CardTypeMask| of.iter().filter(|x| x.contains(c)).count();
            CardTypeMask::all().iter().map(with).max().unwrap_or(0)
        }
        Shared::CreatureType => {
            let of: Vec<_> = all().map(|t| t.creature_types(state, ctx)).collect();
            let all_of_them = of.iter().filter(|(_, every)| *every).count();
            let with = |s: &SubtypeId| {
                let has = |(types, every): &&(SmallVec<[SubtypeId; 4]>, bool)| {
                    *every || types.contains(s)
                };
                of.iter().filter(has).count()
            };
            let said = of.iter().flat_map(|(types, _)| types);
            said.map(with).max().unwrap_or(0).max(all_of_them)
        }
    }
}

/// Whether a predicate that compares with something else holds for `one`. `None` for the others.
pub(crate) fn compares(
    state: &GameState,
    pred: &ObjectPredicate,
    one: Thing<'_>,
    is_called: impl Fn(&str) -> bool,
    ctx: &EvalContext<'_>,
) -> Option<bool> {
    let named_like = |of: &Ref| {
        things(state, of, ctx).into_iter().any(|t| {
            let name = t.name(state, ctx);
            !name.is_empty() && is_called(&name)
        })
    };
    match pred {
        ObjectPredicate::SameNameAs { of } => Some(named_like(of)),
        ObjectPredicate::NotSameNameAs { of } => Some(!named_like(of)),
        // [`is_the_same`] is asked for that, by the "other" it goes with.
        ObjectPredicate::OtherThan { .. } => Some(true),
        ObjectPredicate::SharesWith { what, of } => {
            let with = things(state, of, ctx);
            Some(with.into_iter().any(|t| one.shares(*what, t, state, ctx)))
        }
        ObjectPredicate::SharesWithAny { what, with } => {
            let with = crate::filter::find_objects(state, with, ctx);
            let mut with = with.into_iter().map(Thing::Now);
            Some(with.any(|t| one.shares(*what, t, state, ctx)))
        }
        _ => None,
    }
}

/// "Each other creature that shares a creature type with it": other than *it*. Without a comparison
/// it's other than this.
pub(crate) fn is_the_same(
    state: &GameState,
    filter: &ObjectFilter,
    id: ObjectId,
    ctx: &EvalContext<'_>,
) -> bool {
    let compared = filter.extra.iter().find_map(|p| match p {
        ObjectPredicate::SameNameAs { of }
        | ObjectPredicate::OtherThan { of }
        | ObjectPredicate::SharesWith { of, .. } => Some(of),
        _ => None,
    });
    // Those aren't among the others anyway.
    let is_elsewhere = |of: &Ref| matches!(of, Ref::LinkedExile | Ref::Revealed);
    match compared {
        Some(of) if !is_elsewhere(of) => {
            let mut with = things(state, of, ctx).into_iter();
            with.any(|t| match t {
                Thing::Now(it) => it == id,
                Thing::Was(was) => crate::became::now(state, was.object_id) == id,
            })
        }
        _ => ctx.source == Some(id) || is_what_died(id, ctx),
    }
}

/// "When this dies, return another target card from your graveyard": not the card that died, which is a new
/// object by now (CR 400.7e). In "whenever another card is put into a graveyard" that one is another.
fn is_what_died(id: ObjectId, ctx: &EvalContext<'_>) -> bool {
    let died = |was: &LkiSnapshot| was.last_zone == Zone::Battlefield && was.object_id != id;
    !ctx.is_it_the_event && ctx.event_object == Some(id) && ctx.event_lki.is_some_and(died)
}

/// "A spell that targets it".
pub(crate) fn is_a_target(
    state: &GameState,
    targets: &[TargetRef],
    of: &Ref,
    ctx: &EvalContext<'_>,
) -> bool {
    things(state, of, ctx).into_iter().any(|t| {
        let Thing::Now(it) = t else {
            return false;
        };
        targets.iter().any(|t| match t {
            TargetRef::Object { id } => *id == it,
            TargetRef::Stack { id } => {
                crate::eval::stack_entry_for_object(state, it).is_some_and(|e| e.id == *id)
            }
            TargetRef::Player { .. } => false,
        })
    })
}
