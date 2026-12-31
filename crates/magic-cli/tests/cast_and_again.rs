//! Buyback, entwine, storm and rebound, and new targets for a copy.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, ChoiceRequest, DecisionState, ObjectId, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", type_line, text)
}

fn player(id: magic_engine::PlayerId) -> TargetRef {
    TargetRef::Player { id }
}

fn ways(t: &Table, of: ObjectId) -> Vec<Action> {
    let mut all = t.offered(ME, of);
    all.retain(|a| matches!(a, Action::BeginCast { .. }));
    all
}

/// Casts it the way that comes last, with these targets.
fn cast_the_other_way(t: &mut Table, id: &str, targets: &[TargetRef]) {
    let way = ways(t, t.in_hand(ME, id)).pop().unwrap();
    t.drv.step(ME, way).unwrap();
    for &target in targets {
        t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    }
}

/// What the question on the table can be answered with, one by one.
fn answers(t: &Table) -> Vec<Action> {
    let who = t.drv.session.current_actor().unwrap();
    let mut all = t.drv.session.legal_actions(who);
    all.retain(|a| matches!(a, Action::Answer { .. }));
    all
}

fn is_asked(t: &Table) -> bool {
    matches!(t.drv.decision(), DecisionState::Prompt { .. })
}

#[test]
fn buyback_puts_it_back_in_hand() {
    let it = free("t_it", "Instant", "Buyback {3}\nYou gain 3 life.");
    let mut t = Table::new(&[it, mana(), bear()], &[&["t_it", "t_mana"], &["t_bear"]]);
    t.main(1);
    let (life, hand) = (t.life(ME), t.hand(ME));
    let card = t.in_hand(ME, "t_it");
    assert_eq!(ways(&t, card).len(), 1, "nothing to pay it with");
    t.mana(ME);
    cast_the_other_way(&mut t, "t_it", &[]);
    t.finish();
    assert_eq!(t.life(ME), life + 3);
    assert_eq!(t.hand(ME), hand - 1, "only the mana");
    assert!(t.in_graveyard(ME, "t_it").is_none());
    // Without it, and it's not remembered from the last time.
    t.play(ME, "t_it", vec![]);
    assert_eq!(t.life(ME), life + 6);
    assert_eq!(t.hand(ME), hand - 2);
    assert!(t.in_graveyard(ME, "t_it").is_some());
}

/// CR 702.27a: "as it resolves". One that's countered or has lost its target doesn't.
#[test]
fn buyback_of_a_spell_that_does_not_resolve() {
    let it = free(
        "t_it",
        "Instant",
        "Buyback—Pay 2 life.\nDestroy target creature.",
    );
    let no = free("t_no", "Instant", "Counter target spell.");
    for counter in [true, false] {
        let cards = [it.clone(), no.clone(), bear(), kill()];
        let mut t = Table::new(&cards, &[&["t_it", "t_bear"], &["t_no", "t_kill"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        let life = t.life(ME);
        cast_the_other_way(&mut t, "t_it", &[object(bear)]);
        assert_eq!(t.life(ME), life - 2);
        let spell = t.drv.session.state().stack()[0];
        t.drv.step(ME, Action::PassPriority).unwrap();
        if counter {
            t.cast(THEM, "t_no", vec![object(spell)]);
        } else {
            t.cast(THEM, "t_kill", vec![object(bear)]);
        }
        t.finish();
        assert!(t.in_graveyard(ME, "t_it").is_some(), "{counter}");
    }
}

/// CR 702.27a and 702.33d: only a kicker kicks.
#[test]
fn buyback_is_not_a_kicker() {
    let it = free("t_it", "Instant", "Buyback {1}\nYou gain 1 life.");
    let sees = free(
        "t_sees",
        "Enchantment",
        "Whenever you cast a kicked spell, you gain 10 life.",
    );
    let mut t = Table::new(
        &[it, sees, mana(), bear()],
        &[&["t_it", "t_sees", "t_mana"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_sees", vec![]);
    t.mana(ME);
    let life = t.life(ME);
    cast_the_other_way(&mut t, "t_it", &[]);
    t.finish();
    assert_eq!(t.life(ME), life + 1);
}

fn charm() -> RawCardInput {
    let text = "Choose one —\n• You gain 3 life.\n• Destroy target creature.\nEntwine {2}";
    free("t_charm", "Instant", text)
}

#[test]
fn entwined_it_does_both() {
    let cards = [charm(), mana(), bear()];
    let mut t = Table::new(&cards, &[&["t_charm", "t_mana", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let life = t.life(ME);
    t.mana(ME);
    cast_the_other_way(&mut t, "t_charm", &[object(bear)]);
    t.finish();
    assert_eq!(t.life(ME), life + 3);
    assert!(t.on_table(ME, "t_bear").is_none());
}

/// Without paying for it, it's one of them. And a mode without a target can't be part of it.
#[test]
fn not_entwined_it_does_one() {
    let cards = [charm(), mana(), bear()];
    let mut t = Table::new(&cards, &[&["t_charm", "t_mana", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.mana(ME);
    let card = t.in_hand(ME, "t_charm");
    assert_eq!(ways(&t, card).len(), 1, "there's no creature");
    t.play(ME, "t_bear", vec![]);
    assert_eq!(ways(&t, card).len(), 2);
    let life = t.life(ME);
    let way = ways(&t, card).remove(0);
    t.drv.step(ME, way).unwrap();
    t.say(ChoiceAnswer::PickMode { index: 0 });
    t.finish();
    assert_eq!(t.life(ME), life + 3);
    assert!(t.on_table(ME, "t_bear").is_some());
}

#[test]
fn storm_counts_what_was_cast_before_it() {
    let storm = free("t_storm", "Sorcery", "You gain 1 life.\nStorm");
    let other = free("t_other", "Instant", "You gain 100 life.");
    let cards = [storm, other, bear()];
    let mine = ["t_storm", "t_storm", "t_bear", "t_other"];
    let mut t = Table::new(&cards, &[&mine, &["t_other"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let life = t.life(ME);
    t.cast(ME, "t_storm", vec![]);
    // What's cast in answer to it doesn't count.
    t.cast(ME, "t_other", vec![]);
    t.finish();
    assert_eq!(t.life(ME), life + 102, "itself and one copy");
    // The copies weren't cast.
    t.play(ME, "t_storm", vec![]);
    t.finish();
    assert_eq!(t.life(ME), life + 102 + 4);
    assert_eq!(t.drv.session.state().stack().len(), 0);
}

/// CR 702.40a: countering the spell doesn't stop its copies.
#[test]
fn storm_after_the_spell_is_countered() {
    let storm = free("t_storm", "Sorcery", "You gain 1 life.\nStorm");
    let no = free("t_no", "Instant", "Counter target spell.");
    let cards = [storm, no, bear()];
    let mut t = Table::new(&cards, &[&["t_storm", "t_bear", "t_bear"], &["t_no"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let life = t.life(ME);
    t.cast(ME, "t_storm", vec![]);
    let spell = t.drv.session.state().stack()[0];
    t.drv.step(ME, Action::PassPriority).unwrap();
    t.cast(THEM, "t_no", vec![object(spell)]);
    t.finish();
    assert_eq!(t.life(ME), life + 2);
    assert!(t.in_graveyard(ME, "t_storm").is_some());
}

/// CR 707.10c: for each copy, and it can stay what it is.
#[test]
fn new_targets_for_the_copies() {
    let text = "Test storm deals 1 damage to any target.\nStorm";
    let storm = card("t_storm", "Test storm", "{0}", "Sorcery", text);
    let cards = [storm, bear()];
    let mut t = Table::new(&cards, &[&["t_storm", "t_bear", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_bear", vec![]);
    let (mine, theirs) = (t.life(ME), t.life(THEM));
    t.cast(ME, "t_storm", vec![player(THEM)]);
    t.settle();
    // What it has comes first: two players and two bears.
    assert_eq!(answers(&t).len(), 4);
    let stay = answers(&t).remove(0);
    t.drv.step(ME, stay).unwrap();
    assert!(is_asked(&t), "and the other copy");
    let other = answers(&t).pop().unwrap();
    t.drv.step(ME, other).unwrap();
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (mine - 1, theirs - 2));
}

/// A copy with new targets, by the spell that says so. No question when there's nothing else.
#[test]
fn a_copy_of_a_spell_with_a_new_target() {
    let copy = free(
        "t_copy",
        "Instant",
        "Copy target instant or sorcery spell. You may choose new targets for the copy.",
    );
    for bears in [1, 2] {
        let cards = [copy.clone(), kill(), bear()];
        let mut mine = vec!["t_copy", "t_kill"];
        mine.extend(vec!["t_bear"; bears]);
        let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
        t.main(1);
        for _ in 0..bears {
            t.play(ME, "t_bear", vec![]);
        }
        let all = t.all(ME, "t_bear");
        t.cast(ME, "t_kill", vec![object(all[0])]);
        let spell = t.drv.session.state().stack()[0];
        t.cast(ME, "t_copy", vec![object(spell)]);
        t.settle();
        assert_eq!(is_asked(&t), bears == 2);
        if bears == 2 {
            let DecisionState::Prompt {
                request: ChoiceRequest::ChooseObjects { candidates, .. },
            } = t.drv.decision()
            else {
                panic!("{:?}", t.drv.decision());
            };
            assert_eq!(candidates, all);
            t.say(ChoiceAnswer::PickObject { id: all[1] });
        }
        t.finish();
        assert_eq!(t.count(ME, "t_bear"), 0);
    }
}

/// Damage that was divided stays divided the same way (CR 707.10c).
#[test]
fn a_copy_of_divided_damage() {
    let bolt = free(
        "t_bolt",
        "Instant",
        "Test t_bolt deals 3 damage divided as you choose among one or two targets.",
    );
    let copy = free(
        "t_copy",
        "Instant",
        "Copy target instant or sorcery spell. You may choose new targets for the copy.",
    );
    let cards = [bolt, copy, bear()];
    let mut t = Table::new(&cards, &[&["t_bolt", "t_copy"], &["t_bear"]]);
    t.main(1);
    let (mine, theirs) = (t.life(ME), t.life(THEM));
    let way = ways(&t, t.in_hand(ME, "t_bolt")).remove(0);
    t.drv.step(ME, way).unwrap();
    let target = player(THEM);
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let legal = t.drv.session.legal_actions(ME);
        let on = |a: &&Action| {
            !matches!(
                a,
                Action::CancelCast | Action::Concede | Action::SelectTarget { .. }
            )
        };
        let a = legal.iter().rfind(on).unwrap().clone();
        t.drv.step(ME, a).unwrap();
    }
    let spell = t.drv.session.state().stack()[0];
    t.cast(ME, "t_copy", vec![object(spell)]);
    t.settle();
    let other = answers(&t).pop().unwrap();
    t.drv.step(ME, other).unwrap();
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (mine - 3, theirs - 3));
}

fn exiled(t: &Table) -> usize {
    let state = t.drv.session.state();
    state.player(ME).unwrap().exile.len()
}

/// Until its trigger asks.
fn my_next_upkeep(t: &mut Table) {
    t.drv.advance_to(3, GamePhase::Upkeep, 64);
    t.settle();
    assert!(is_asked(t));
}

#[test]
fn rebound_once_more() {
    let it = free("t_it", "Sorcery", "You gain 3 life.\nRebound");
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    assert_eq!((t.life(ME), exiled(&t)), (life + 3, 1));
    t.main(2);
    assert_eq!(t.life(ME), life + 3, "not in their upkeep");
    my_next_upkeep(&mut t);
    assert_eq!(t.drv.session.state().turn_number(), 3);
    t.finish();
    assert_eq!((t.life(ME), exiled(&t)), (life + 6, 0));
    assert!(
        t.in_graveyard(ME, "t_it").is_some(),
        "it wasn't cast from hand"
    );
    t.main(5);
    assert_eq!(t.life(ME), life + 6);
}

/// CR 702.88b: it stays in exile when it isn't cast.
#[test]
fn rebound_declined() {
    let it = free("t_it", "Sorcery", "You gain 3 life.\nRebound");
    let mut t = Table::new(&[it, bear()], &[&["t_it"], &["t_bear"]]);
    t.main(1);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    my_next_upkeep(&mut t);
    t.say(ChoiceAnswer::DonePicking);
    t.main(5);
    assert_eq!((t.life(ME), exiled(&t)), (life + 3, 1));
}

#[test]
fn rebound_that_is_given() {
    let gives = free(
        "t_gives",
        "Enchantment",
        "Instant and sorcery spells you control have rebound.",
    );
    let it = free("t_it", "Sorcery", "You gain 3 life.");
    let mut t = Table::new(&[it, gives, bear()], &[&["t_it", "t_gives"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_gives", vec![]);
    let life = t.life(ME);
    t.play(ME, "t_it", vec![]);
    assert_eq!(exiled(&t), 1);
    my_next_upkeep(&mut t);
    t.finish();
    assert_eq!(t.life(ME), life + 6);
}

/// CR 118.9d: what's paid on top is also paid for a spell that costs nothing otherwise.
#[test]
fn entwined_for_free() {
    let mut it = charm();
    it.mana_cost = "{9}".into();
    let text = "You may cast spells from your hand without paying their mana costs.";
    let all = free("t_all", "Enchantment", text);
    let cards = [it, all, mana(), bear()];
    let mut t = Table::new(
        &cards,
        &[&["t_charm", "t_all", "t_mana", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_all", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let card = t.in_hand(ME, "t_charm");
    assert_eq!(ways(&t, card).len(), 1, "nothing to entwine it with");
    let life = t.life(ME);
    t.mana(ME);
    cast_the_other_way(&mut t, "t_charm", &[object(bear)]);
    t.finish();
    assert_eq!(t.life(ME), life + 3);
    assert!(t.on_table(ME, "t_bear").is_none());
}

/// What the original targets can be gone by then (Chain of Vapor). That's an option in words, not an
/// object nobody can find.
#[test]
fn a_copy_of_a_spell_whose_target_is_gone() {
    let chain = free(
        "t_chain",
        "Instant",
        "Return target nonland permanent to its owner's hand. Then that permanent's controller may \
         sacrifice a land of their choice. If the player does, they may copy this spell and may \
         choose a new target for that copy.",
    );
    for leave_it in [true, false] {
        let land = card("t_land", "Test Land", "", "Land", "{T}: Add {C}.");
        let cards = [chain.clone(), land, bear()];
        let mine = ["t_chain", "t_land", "t_bear", "t_bear"];
        let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
        t.main(1);
        let land = t.in_hand(ME, "t_land");
        let mut all = t.drv.session.legal_actions(ME);
        all.retain(|a| matches!(a, Action::PlayLand { object, .. } if *object == land));
        let play = all.remove(0);
        t.drv.step(ME, play).unwrap();
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_bear", vec![]);
        let first = t.all(ME, "t_bear")[0];
        t.cast(ME, "t_chain", vec![object(first)]);
        t.settle();
        let mut asked = None;
        while is_asked(&t) && asked.is_none() {
            if let DecisionState::Prompt {
                request: ChoiceRequest::ChooseMode { option_count, .. },
            } = t.drv.decision()
            {
                asked = Some(option_count);
                let index = u16::from(!leave_it);
                t.say(ChoiceAnswer::PickMode { index });
            } else {
                let yes = answers(&t).into_iter().next().unwrap();
                let who = t.drv.session.current_actor().unwrap();
                t.drv.step(who, yes).unwrap();
                t.settle();
            }
        }
        assert!(asked.is_some_and(|n| n >= 2), "{asked:?}");
        if leave_it {
            t.finish();
            assert_eq!(t.count(ME, "t_bear"), 1);
        }
    }
}
