//! What shows only once a whole effect has been read.

use magic_ir::{
    Amount, CountedThisWayKind, EffectOp, EffectStep, LoopPlayersKind, OptionalMode, PlayerFilter,
    PlayerRef, PlayerRelation, Selector, StepGate, Zone,
};

pub(super) fn put_right(steps: &mut Vec<EffectStep>) {
    whether_they_paid(steps);
    each_by_themselves(steps);
}

/// "Counter it unless its controller pays {2}. If they do, ...": they paid, so it isn't countered.
/// What counts for a step is whether it happened.
fn whether_they_paid(steps: &mut [EffectStep]) {
    let unless: Vec<bool> = steps
        .iter()
        .map(|s| {
            s.optional
                .as_ref()
                .is_some_and(|o| o.mode == OptionalMode::DoUnlessPaid)
        })
        .collect();
    let of_unless = |i: u16| unless.get(usize::from(i)) == Some(&true);
    for step in steps {
        match &mut step.gate {
            Some(StepGate::IfPrecedingAccepted { step_index: i }) if of_unless(*i) => {
                step.gate = Some(StepGate::IfPrecedingDeclined { step_index: *i });
            }
            Some(StepGate::IfPrecedingDeclined { step_index: i }) if of_unless(*i) => {
                step.gate = Some(StepGate::IfPrecedingAccepted { step_index: *i });
            }
            _ => {}
        }
    }
}

fn everyone(subject: &Selector) -> Option<LoopPlayersKind> {
    let Selector::Player {
        filter: PlayerFilter { relation },
    } = subject
    else {
        return None;
    };
    match relation {
        PlayerRelation::EachPlayer => Some(LoopPlayersKind::EachPlayer),
        PlayerRelation::EachOpponent => Some(LoopPlayersKind::EachOpponent),
        _ => None,
    }
}

/// "Each player discards any number of cards, then draws that many cards": as many as they discarded,
/// not everybody. "Each player searches their library ... and puts it onto the battlefield."
fn each_by_themselves(steps: &mut Vec<EffectStep>) {
    let mut i = 0;
    while i < steps.len() {
        let Some(players) = everyone(&steps[i].subject) else {
            i += 1;
            continue;
        };
        let discarded = i > 0
            && matches!(steps[i - 1].op, EffectOp::Discard { .. })
            && steps[i - 1].subject == steps[i].subject;
        if let Some(Amount::CountedThisWay {
            kind: CountedThisWayKind::DiscardedThisWay,
            whose: whose @ None,
            ..
        }) = steps[i].amount.as_deref_mut()
            && discarded
        {
            *whose = Some(Box::new(PlayerRef::EachLoopPlayer));
            for_each(&mut steps[i], players);
        } else if matches!(steps[i].op, EffectOp::Search { .. }) {
            let named = steps[i].bind_as.clone();
            // "Puts it onto the battlefield" was read as another step, and so was the shuffling.
            let from = i + 1;
            if let Some(EffectStep {
                op:
                    EffectOp::Move {
                        to: Some(Zone::Battlefield),
                        tapped,
                        ..
                    },
                subject: Selector::Binding { name },
                ..
            }) = steps.get(from)
                && named.as_ref() == Some(name)
            {
                let tapped = *tapped;
                let EffectOp::Search { spec, .. } = &mut steps[i].op else {
                    unreachable!()
                };
                for to in &mut spec.destinations {
                    to.zone = Zone::Battlefield;
                    to.tapped |= tapped;
                }
                steps.remove(from);
            }
            let shuffles = |s: &EffectStep| {
                matches!(
                    s.op,
                    EffectOp::Move {
                        from: Some(Zone::Library),
                        to: Some(Zone::Library),
                        may_shuffle: true,
                        ..
                    }
                )
            };
            if steps.get(from).is_some_and(shuffles) {
                steps.remove(from);
            }
            steps[i].bind_as = None;
            for_each(&mut steps[i], players);
        }
        i += 1;
    }
}

fn for_each(step: &mut EffectStep, players: LoopPlayersKind) {
    let mut theirs = step.clone();
    theirs.gate = None;
    let one = PlayerRef::EachLoopPlayer;
    if matches!(theirs.op, EffectOp::Search { .. }) {
        theirs.subject = Selector::None;
        theirs.actor = Some(one);
    } else {
        theirs.subject = Selector::PlayerRef { player: one };
    }
    step.op = EffectOp::ForEachPlayerLoop {
        players,
        steps: vec![theirs],
        choose_random_opponent: false,
        exclude_attacked_last_combat: false,
        exclude_event_player: false,
        each_chooses: None,
        own_targets: Vec::new(),
        until_one_does: false,
    };
    step.subject = Selector::None;
    step.amount = None;
    step.actor = None;
    step.optional = None;
}
