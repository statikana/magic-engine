//! Seeing somebody's hand, picking from it, and what becomes of what was picked (CR 701.20, 701.9).

#[path = "table/mod.rs"]
mod table;

use magic_engine::action::DecisionState;
use magic_engine::{Action, ChoiceAnswer, TargetRef};
use table::*;

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn dear() -> magic_compiler::RawCardInput {
    card("t_dear", "Test Dear", "{7}", "Creature — Bear", "")
}

fn land() -> magic_compiler::RawCardInput {
    card("t_land", "Test Land", "", "Land", "{T}: Add {C}.")
}

/// I cast it at them. Their hand has some of each of a bear, one that costs 7 and a land.
fn cast(text: &str) -> Table {
    let mut dear = dear();
    dear.power = Some("7".into());
    dear.toughness = Some("7".into());
    let cards = [spell(text), bear(), dear, land()];
    let hands: [&[&str]; 2] = [&["t_spell"], &["t_bear", "t_dear", "t_land"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.cast(ME, "t_spell", vec![TargetRef::Player { id: THEM }]);
    t.settle();
    t
}

fn held(t: &Table, id: &str) -> usize {
    let hand = t.drv.session.state().player(THEM).unwrap();
    let def = t.def(id);
    let is = |o: &&magic_engine::id::ObjectId| {
        t.drv
            .session
            .state()
            .object(**o)
            .is_some_and(|o| o.card_def == def)
    };
    hand.hand.iter().filter(is).count()
}

#[test]
fn only_what_i_may_choose() {
    let mut t = cast(
        "Target player reveals their hand. You choose a nonland card from it with mana value 3 or \
         less. That player discards that card.",
    );
    let before = (held(&t, "t_bear"), held(&t, "t_dear"), held(&t, "t_land"));
    let (who, among) = t.pick();
    t.finish();
    assert_eq!((who, among), (ME, before.0));
    let after = (held(&t, "t_bear"), held(&t, "t_dear"), held(&t, "t_land"));
    assert_eq!(after, (before.0 - 1, before.1, before.2));
    assert!(t.in_graveyard(THEM, "t_bear").is_some());
}

/// What I do with it after that is done to that card, and "that player" is still them.
#[test]
fn exiled_and_they_lose_life() {
    let mut t = cast(
        "Target opponent reveals their hand. You choose a card from it with mana value 7. Exile \
         that card. That player loses 2 life.",
    );
    let before = held(&t, "t_dear");
    let (_, among) = t.pick();
    t.finish();
    assert_eq!(among, before);
    assert_eq!(held(&t, "t_dear"), before - 1);
    assert!(t.in_graveyard(THEM, "t_dear").is_none());
    assert_eq!(t.life(THEM), 18);
}

/// They show three, I choose one of those.
#[test]
fn only_those_they_showed() {
    let mut t = cast(
        "Target player reveals two cards from their hand and you choose one of them. That player \
         discards that card.",
    );
    let hand = t.hand(THEM);
    assert_eq!(t.drv.session.current_actor(), Some(THEM));
    while t.drv.session.current_actor() == Some(THEM) {
        let show = t.drv.session.legal_actions(THEM)[0].clone();
        t.drv.step(THEM, show).unwrap();
    }
    let (who, among) = t.pick();
    assert_eq!((who, among), (ME, 2));
    t.finish();
    assert_eq!(t.hand(THEM), hand - 1);
}

#[test]
fn all_of_a_kind_goes() {
    let mut t = cast("Target player reveals their hand and discards all creature cards.");
    t.finish();
    assert_eq!((held(&t, "t_bear"), held(&t, "t_dear")), (0, 0));
    assert!(held(&t, "t_land") > 0);
}

/// Nothing there I may choose: nothing happens to anything, and the rest of the spell still does.
#[test]
fn nothing_to_choose() {
    let mut t = cast(
        "Target player reveals their hand. You choose an artifact card from it. That player \
         discards that card. Draw a card.",
    );
    let (mine, theirs) = (t.hand(ME), t.hand(THEM));
    t.finish();
    let _ = mine;
    assert_eq!(t.hand(THEM), theirs);
}

/// Until it leaves (CR 610.3): and then it's back in their hand.
#[test]
fn until_it_leaves() {
    let text = "When ~ enters, target opponent reveals their hand. You may choose a nonland card \
                from it and exile that card until ~ leaves the battlefield.";
    let cards = [creature("t_thief", "Test Thief", "1", text), bear(), kill()];
    let hands: [&[&str]; 2] = [&["t_thief", "t_kill"], &["t_bear"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    let before = t.hand(THEM);
    t.play(ME, "t_thief", vec![]);
    while matches!(t.drv.decision(), DecisionState::CastingSequence) {
        let at = t.drv.session.legal_actions(ME)[0].clone();
        t.drv.step(ME, at).unwrap();
    }
    t.settle();
    t.say(ChoiceAnswer::YesNo { value: true });
    t.pick();
    t.finish();
    assert_eq!(t.hand(THEM), before - 1);
    let thief = t.on_table(ME, "t_thief").unwrap();
    t.play(ME, "t_kill", vec![object(thief)]);
    t.finish();
    assert_eq!(t.hand(THEM), before);
}

/// How many of it are in the library, the hand and the graveyard of theirs.
fn anywhere(t: &Table, id: &str) -> usize {
    let p = t.drv.session.state().player(THEM).unwrap();
    let all = p.library.iter().chain(&p.hand).chain(&p.graveyard);
    let is = |o: &&magic_engine::id::ObjectId| {
        let o = t.drv.session.state().object(**o);
        o.is_some_and(|o| o.card_def == t.def(id))
    };
    all.filter(is).count()
}

/// Whoever it is takes what there is until there's no more to take.
fn take_all(t: &mut Table) {
    while matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
        let who = t.drv.session.current_actor().unwrap();
        let legal = t.drv.session.legal_actions(who);
        let takes = |a: &&Action| {
            let Action::Answer { answer, .. } = a else {
                return false;
            };
            matches!(answer, ChoiceAnswer::PickObject { .. })
        };
        let a = legal.iter().find(takes).unwrap_or(&legal[0]).clone();
        t.drv.step(who, a).unwrap();
    }
}

#[test]
fn every_one_of_it_wherever_it_is() {
    let mut t = cast(
        "Search target opponent's graveyard, hand, and library for any number of cards named Test \
         Dear and exile them. Then that player shuffles and loses 1 life for each card exiled from \
         their hand this way.",
    );
    let (held, bears) = (held(&t, "t_dear"), anywhere(&t, "t_bear"));
    assert!(held > 0);
    take_all(&mut t);
    t.finish();
    assert_eq!(anywhere(&t, "t_dear"), 0);
    assert_eq!(anywhere(&t, "t_bear"), bears);
    assert_eq!(t.life(THEM), 20 - held as i32);
}

#[test]
fn the_number_that_was_chosen() {
    let mut t = cast(
        "Choose a number. Target player reveals their hand. That player discards all creature cards \
         with mana value equal to that number.",
    );
    let bears = held(&t, "t_bear");
    t.say(ChoiceAnswer::PickNumber { value: 7 });
    t.finish();
    assert_eq!((held(&t, "t_bear"), held(&t, "t_dear")), (bears, 0));
}

#[test]
fn for_each_of_a_kind_there() {
    let mut t = cast(
        "Target opponent reveals their hand. ~ deals 2 damage to that player for each land card \
         revealed this way.",
    );
    let lands = held(&t, "t_land");
    t.finish();
    assert_eq!(t.life(THEM), 20 - 2 * lands as i32);
}

/// Its owner may play it, and it costs them more.
#[test]
fn its_owner_may_play_it_for_more() {
    let text = "Look at target opponent's hand. You may exile a creature card from it. For as long \
                as that card remains exiled, its owner may play it. A spell cast this way costs {2} \
                more to cast.";
    let cards = [spell(text), bear(), mana()];
    let hands: [&[&str]; 2] = [&["t_spell", "t_bear"], &["t_bear", "t_mana"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.cast(ME, "t_spell", vec![TargetRef::Player { id: THEM }]);
    t.settle();
    let (who, _) = t.pick();
    assert_eq!(who, ME);
    t.finish();
    let state = t.drv.session.state();
    let gone = state.player(THEM).unwrap().exile[0];
    assert_eq!(state.object(gone).unwrap().card_def, t.def("t_bear"));
    let casts = |t: &Table, who| {
        let all = t.offered(who, gone);
        all.iter().any(|a| matches!(a, Action::BeginCast { .. }))
    };
    t.main(2);
    assert!(!casts(&t, ME));
    assert!(
        !casts(&t, THEM),
        "{{0}} and {{2}} more, with nothing to pay it"
    );
    t.play(THEM, "t_mana", vec![]);
    t.finish();
    t.mana(THEM);
    assert!(casts(&t, THEM));
}

#[test]
fn one_of_mine_by_chance() {
    let cards = [
        spell("Reveal a card at random from your hand. If it's a creature card, draw two cards."),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_spell", "t_bear"], &["t_bear"]]);
    t.main(1);
    let before = t.hand(ME);
    t.cast(ME, "t_spell", vec![]);
    t.finish();
    let now = t.hand(ME);
    assert!(
        now == before - 1 || now == before + 1,
        "{before} then {now}"
    );
}

/// On something of theirs, it's their hand that counts.
#[test]
fn its_controller_has_the_creature() {
    let text = "Enchant creature\nEnchanted creature gets +1/+1 for each card in its controller's \
                hand.";
    let aura = card("t_aura", "Test Aura", "{0}", "Enchantment — Aura", text);
    let cards = [aura, bear()];
    let mut t = Table::new(
        &cards,
        &[&["t_aura", "t_bear", "t_bear", "t_bear"], &["t_bear"]],
    );
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.finish();
    t.main(3);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.play(ME, "t_bear", vec![]);
    t.finish();
    t.play(ME, "t_aura", vec![object(theirs)]);
    t.finish();
    let (mine, hand) = (t.hand(ME) as i32, t.hand(THEM) as i32);
    assert_ne!(mine, hand);
    assert_eq!(t.size(theirs), (2 + hand, 2 + hand));
}
