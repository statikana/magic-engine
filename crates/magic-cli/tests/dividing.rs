//! How combat damage is divided (CR 510.1c and d, 702.19b), and what banding does to it and to attacks
//! (CR 702.22).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::dividing::division;
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, ChoiceRequest, DecisionState, ObjectId, PlayerId,
};
use magic_ir::GamePhase;
use table::*;

fn sized(id: &str, size: &str, text: &str) -> RawCardInput {
    creature(id, &format!("Test {id}"), size, text)
}

/// My creatures against theirs, on my turn 3 with my attackers declared.
struct Fight {
    t: Table,
    mine: Vec<ObjectId>,
    theirs: Vec<ObjectId>,
}

/// Text and size of each of them.
fn fight(mine: &[(&str, &str)], theirs: &[(&str, &str)], bands: &[(usize, usize)]) -> Fight {
    let make = |side: &str, all: &[(&str, &str)]| -> Vec<RawCardInput> {
        let one = |(at, (text, size)): (usize, &(&str, &str))| {
            sized(&format!("t_{side}{at}"), size, text)
        };
        all.iter().enumerate().map(one).collect()
    };
    let (my, their) = (make("my", mine), make("their", theirs));
    let ids = |c: &[RawCardInput]| c.iter().map(|c| c.oracle_id.clone()).collect::<Vec<_>>();
    let (my_ids, their_ids) = (ids(&my), ids(&their));
    let hands: [Vec<&str>; 2] = [&my_ids, &their_ids].map(|h| h.iter().map(|s| &**s).collect());
    let mut t = Table::new(&[my, their].concat(), &[&hands[0], &hands[1]]);
    t.main(1);
    for id in &my_ids {
        t.play(ME, id, vec![]);
    }
    t.main(2);
    for id in &their_ids {
        t.play(THEM, id, vec![]);
    }
    let mine: Vec<_> = my_ids.iter().map(|i| t.on_table(ME, i).unwrap()).collect();
    let theirs = their_ids.iter().map(|i| t.on_table(THEM, i).unwrap());
    let theirs = theirs.collect();
    t.main(3);
    t.drv.advance_to(3, GamePhase::DeclareAttackers, 64);
    for &attacker in &mine {
        let target = AttackTarget::Player { id: THEM };
        let attack = Action::AssignAttacker { attacker, target };
        t.drv.step(ME, attack).unwrap();
    }
    for &(attacker, with) in bands {
        let (attacker, with) = (mine[attacker], mine[with]);
        let join = Action::JoinBand { attacker, with };
        t.drv.step(ME, join).unwrap();
    }
    Fight { t, mine, theirs }
}

impl Fight {
    /// They block, and it goes on to the damage. (blocker, attacker)
    fn blocked(mut self, blocks: &[(usize, usize)]) -> Self {
        self.t.drv.step(ME, Action::ConfirmAttackers).unwrap();
        let blocks: Vec<_> = blocks
            .iter()
            .map(|&(b, a)| (self.theirs[b], self.mine[a]))
            .collect();
        self.t.block(&blocks);
        while matches!(self.t.drv.decision(), DecisionState::Priority)
            && self.t.drv.session.state().phase() == GamePhase::DeclareBlockers
        {
            self.t.drv.pass_priority();
        }
        self
    }

    /// Who's asked how much, from how little to how much, and who gets it.
    fn asked(&self) -> Option<(PlayerId, i32, i32, ObjectId)> {
        let DecisionState::Prompt {
            request: ChoiceRequest::ChooseNumber { min, max, .. },
        } = self.t.drv.decision()
        else {
            return None;
        };
        let to = division(self.t.drv.session.state()).expect("damage").to;
        Some((self.t.drv.session.current_actor().unwrap(), min, max, to))
    }

    fn say(&mut self, value: i32) {
        self.t.say(ChoiceAnswer::PickNumber { value });
    }

    fn alive(&self, id: ObjectId) -> bool {
        let object = self.t.drv.session.state().object(id);
        object.is_some_and(|o| o.zone == magic_ir::Zone::Battlefield)
    }

    fn damage(&self, id: ObjectId) -> i32 {
        self.t.drv.session.state().object(id).unwrap().damage_marked
    }
}

#[test]
fn damage_is_divided_freely() {
    // Nobody puts the blockers in an order, and none has to die before the next gets some.
    let mut f = fight(&[("", "5")], &[("", "3"), ("", "3")], &[]).blocked(&[(0, 0), (1, 0)]);
    let (first, second) = (f.theirs[0], f.theirs[1]);
    assert_eq!(f.asked(), Some((ME, 0, 5, first)));
    let usual = division(f.t.drv.session.state()).unwrap();
    assert_eq!((usual.usual, usual.left), (3, 5));
    f.say(1);
    assert_eq!(f.asked(), None, "the rest goes to the other");
    assert_eq!(f.damage(first), 1);
    assert!(!f.alive(second));
}

#[test]
fn it_can_leave_one_out() {
    let mut f = fight(&[("", "3")], &[("", "3"), ("", "3")], &[]).blocked(&[(0, 0), (1, 0)]);
    f.say(0);
    assert_eq!(f.damage(f.theirs[0]), 0);
    assert!(!f.alive(f.theirs[1]));
}

#[test]
fn trample_goes_past_blockers_that_have_enough() {
    let blockers = [("", "2"), ("", "2")];
    let start = || fight(&[("Trample", "7")], &blockers, &[]).blocked(&[(0, 0), (1, 0)]);

    let mut f = start();
    let second = f.theirs[1];
    f.say(2);
    assert_eq!(f.asked(), Some((ME, 2, 5, second)));
    f.say(2);
    assert_eq!(f.t.life(THEM), 20 - 3);

    // One of them doesn't have enough, so nothing goes past.
    let mut f = start();
    f.say(1);
    assert_eq!(f.asked(), None);
    assert_eq!(f.t.life(THEM), 20);
    assert!(f.alive(f.theirs[0]) && !f.alive(f.theirs[1]));
}

#[test]
fn trample_counts_what_others_deal() {
    // The one without trample deals the blocker 3 of its 4 (CR 702.19b).
    let mine = [("Trample", "5"), ("", "3")];
    let blocker = [(
        "This creature can block an additional creature each combat.",
        "4",
    )];
    let mut f = fight(&mine, &blocker, &[]).blocked(&[(0, 0), (0, 1)]);
    while f.asked().is_some() {
        f.say(4);
    }
    assert_eq!(f.t.life(THEM), 20 - 4);
}

#[test]
fn a_touch_of_deathtouch_is_enough() {
    let mine = [("Trample, deathtouch", "5")];
    let mut f = fight(&mine, &[("", "4"), ("", "4")], &[]).blocked(&[(0, 0), (1, 0)]);
    assert_eq!(division(f.t.drv.session.state()).unwrap().usual, 1);
    f.say(1);
    f.say(1);
    assert_eq!(f.t.life(THEM), 20 - 3);
    assert!(!f.alive(f.theirs[0]) && !f.alive(f.theirs[1]));
}

#[test]
fn a_blocker_divides_too() {
    let more = "This creature can block an additional creature each combat.";
    let mut f = fight(&[("", "3"), ("", "3")], &[(more, "4")], &[]).blocked(&[(0, 0), (0, 1)]);
    assert_eq!(f.asked(), Some((THEM, 0, 4, f.mine[0])));
    f.say(1);
    assert_eq!(f.damage(f.mine[0]), 1);
    assert!(!f.alive(f.mine[1]));
}

/// Those this one could join.
fn joins(t: &Table) -> Vec<(ObjectId, ObjectId)> {
    let legal = t.drv.session.legal_actions(ME).into_iter();
    let join = legal.filter_map(|a| match a {
        Action::JoinBand { attacker, with } => Some((attacker, with)),
        _ => None,
    });
    join.collect()
}

#[test]
fn one_without_banding_at_most() {
    let f = fight(&[("Banding", "1"), ("", "2"), ("", "3")], &[("", "2")], &[]);
    let (band, a, b) = (f.mine[0], f.mine[1], f.mine[2]);
    assert_eq!(joins(&f.t), [(a, band), (b, band)]);
    let mut f = fight(
        &[("Banding", "1"), ("", "2"), ("", "3")],
        &[("", "2")],
        &[(1, 0)],
    );
    assert_eq!(joins(&f.t), [], "there's one without already");
    let (attacker, with) = (f.mine[2], f.mine[0]);
    let join = Action::JoinBand { attacker, with };
    assert!(f.t.drv.step(ME, join).is_err());

    // With banding there can be any number.
    let f = fight(
        &[("Banding", "1"), ("Banding", "2"), ("", "3")],
        &[("", "2")],
        &[(1, 0), (2, 0)],
    );
    let view = f.t.drv.session.view_model(Some(ME));
    let attackers = view.combat.unwrap().attackers;
    assert!(attackers.iter().all(|a| a.band.len() == 2));
}

#[test]
fn nobody_without_banding_attacks_in_a_band() {
    let f = fight(&[("", "2"), ("", "3")], &[("", "2")], &[]);
    assert_eq!(joins(&f.t), []);
}

#[test]
fn who_blocks_one_blocks_the_band() {
    // The second one flies, so the blocker couldn't have blocked it.
    let mine = [("Banding", "2"), ("Flying", "2")];
    let mut f = fight(&mine, &[("", "4")], &[(1, 0)]).blocked(&[(0, 0)]);
    let (first, second) = (f.mine[0], f.mine[1]);
    // The attacker says how the blocker's damage is divided (CR 702.22k).
    assert_eq!(f.asked(), Some((ME, 0, 4, first)));
    f.say(1);
    assert_eq!(f.t.life(THEM), 20, "both are blocked (CR 702.22h)");
    assert_eq!(f.damage(first), 1);
    assert!(!f.alive(second));
    assert!(!f.alive(f.theirs[0]), "both dealt it damage");
}

#[test]
fn the_defender_divides_with_banding() {
    let mut f = fight(&[("", "4")], &[("Banding", "2"), ("", "3")], &[]).blocked(&[(0, 0), (1, 0)]);
    assert_eq!(f.asked(), Some((THEM, 0, 4, f.theirs[0])), "CR 702.22j");
    f.say(1);
    // The other one gets three.
    assert_eq!(f.damage(f.theirs[0]), 1);
    assert!(!f.alive(f.theirs[1]));
}

#[test]
fn trample_doesnt_get_past_banding() {
    let f = fight(&[("Trample", "6")], &[("Banding", "2")], &[]).blocked(&[(0, 0)]);
    assert_eq!(f.asked(), None);
    assert_eq!(f.t.life(THEM), 20);
}

#[test]
fn a_band_that_loses_one_is_smaller() {
    let mine = [("Banding", "1"), ("", "2")];
    let mut f = fight(&mine, &[("", "4")], &[(1, 0)]);
    let attacker = f.mine[1];
    f.t.drv
        .step(ME, Action::RemoveAttacker { attacker })
        .unwrap();
    let f = f.blocked(&[(0, 0)]);
    assert_eq!(f.asked(), None);
    assert!(f.alive(f.mine[1]));
}
