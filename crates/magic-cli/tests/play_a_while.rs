//! "You may play one of those cards this turn", "you may cast a creature spell from your graveyard this
//! turn": what may be played for a while, how many of them, and until when (CR 601.3, 611.2a).

#[path = "table/mod.rs"]
mod table;

use magic_engine::{Action, AttackTarget, DecisionState, ObjectId, PlayerId, TargetRef};
use magic_ir::CardDefId;
use table::*;

fn spell(text: &str) -> magic_compiler::RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

fn big() -> magic_compiler::RawCardInput {
    let mut c = creature("t_big", "Test Big Bear", "4", "");
    c.mana_cost = "{3}".into();
    c
}

fn exiled(t: &Table, who: PlayerId) -> Vec<ObjectId> {
    let state = t.drv.session.state();
    state.player(who).unwrap().exile.iter().copied().collect()
}

fn def_of(t: &Table, id: ObjectId) -> CardDefId {
    t.drv.session.state().object(id).unwrap().card_def
}

/// How many of these I could play now.
fn playable(t: &Table, ids: &[ObjectId]) -> usize {
    ids.iter()
        .filter(|id| !t.offered(ME, **id).is_empty())
        .count()
}

fn play_it(t: &mut Table, id: ObjectId) {
    let action = t.offered(ME, id).remove(0);
    t.drv.step(ME, action).unwrap();
    t.finish();
}

fn dead_bears(t: &Table) -> Vec<ObjectId> {
    let bear = t.def("t_bear");
    let all = t.drv.session.state().player(ME).unwrap().graveyard.clone();
    all.into_iter()
        .filter(|id| def_of(t, *id) == bear)
        .collect()
}

/// My graveyard has two bears, and it's my main phase in turn 1.
fn two_dead_bears(text: &str) -> Table {
    let cards = [bear(), kill(), spell(text)];
    let mine = ["t_bear", "t_bear", "t_kill", "t_kill", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for _ in 0..2 {
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_kill", vec![object(bear)]);
    }
    t
}

#[test]
fn a_creature_spell_from_the_graveyard_is_only_one() {
    let mut t = two_dead_bears("You may cast a creature spell from your graveyard this turn.");
    let dead = dead_bears(&t);
    assert_eq!(playable(&t, &dead), 0, "not without the spell");
    t.play(ME, "t_spell", vec![]);
    assert_eq!(playable(&t, &dead), 2);
    play_it(&mut t, dead[0]);
    assert!(t.on_table(ME, "t_bear").is_some());
    let left = t.in_graveyard(ME, "t_bear").unwrap();
    assert_eq!(playable(&t, &[left]), 0, "that was the one");
}

#[test]
fn creature_spells_from_the_graveyard_are_all_of_them() {
    let mut t =
        two_dead_bears("Until end of turn, you may cast creature spells from your graveyard.");
    let dead = dead_bears(&t);
    t.play(ME, "t_spell", vec![]);
    play_it(&mut t, dead[0]);
    let left = t.in_graveyard(ME, "t_bear").unwrap();
    assert_eq!(playable(&t, &[left]), 1);
}

#[test]
fn the_one_from_the_graveyard_is_for_this_turn() {
    let mut t = two_dead_bears("You may cast a creature spell from your graveyard this turn.");
    t.play(ME, "t_spell", vec![]);
    let dead = dead_bears(&t);
    t.main(3);
    assert_eq!(playable(&t, &dead), 0);
}

/// Nobody has anything in the library but what the table fills it with, so the cards come from the hand.
fn with_exiled(text: &str) -> Table {
    let all = format!("Exile all cards from your hand. {text}");
    let cards = [bear(), big(), mana(), spell(&all)];
    let mine = ["t_bear", "t_bear", "t_mana", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    t
}

fn bears(t: &Table) -> Vec<ObjectId> {
    let bear = t.def("t_bear");
    let all = exiled(t, ME);
    all.into_iter()
        .filter(|id| def_of(t, *id) == bear)
        .collect()
}

#[test]
fn one_of_those_cards_is_only_one() {
    for (text, only_one) in [
        ("You may play those cards this turn.", false),
        ("Until end of turn, you may play one of those cards.", true),
        (
            "You may cast a creature spell from among them this turn.",
            true,
        ),
        (
            "You may cast creature spells from among those cards this turn.",
            false,
        ),
    ] {
        let mut t = with_exiled(text);
        let there = bears(&t);
        // Each is in the deck more than once.
        let all = there.len();
        assert!(all > 2);
        assert_eq!(playable(&t, &there), all, "{text}");
        play_it(&mut t, there[0]);
        let left = if only_one { 0 } else { all - 1 };
        assert_eq!(playable(&t, &there[1..]), left, "{text}");
    }
}

#[test]
fn only_what_it_names_and_only_so_long() {
    let mut t = with_exiled("You may cast an artifact spell from among them this turn.");
    assert_eq!(playable(&t, &bears(&t)), 0, "a bear is no artifact");
    let all = exiled(&t, ME);
    assert!(playable(&t, &all) >= 1, "Test Mana is one");
    t.main(3);
    assert_eq!(playable(&t, &all), 0);

    let mut long =
        with_exiled("Until the end of your next turn, you may play cards exiled this way.");
    let there = bears(&long);
    long.main(3);
    assert_eq!(playable(&long, &there), there.len(), "my next turn");
    long.main(5);
    assert_eq!(playable(&long, &there), 0);
}

#[test]
fn for_life_instead_of_mana() {
    let all = "Exile all cards from your hand. You may play those cards this turn. If you cast a spell \
               this way, pay life equal to its mana value rather than pay its mana cost.";
    let cards = [big(), spell(all)];
    let mut t = Table::new(&cards, &[&["t_big", "t_spell"], &["t_big"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let big = t.def("t_big");
    let there = exiled(&t, ME).into_iter().find(|id| def_of(&t, *id) == big);
    let life = t.life(ME);
    play_it(&mut t, there.expect("exiled"));
    assert!(t.on_table(ME, "t_big").is_some(), "without any mana");
    assert_eq!(t.life(ME), life - 3);
}

/// Of everybody's, only one.
#[test]
fn one_of_each_players_cards() {
    let text = "Exile the top card of each player's library. Until end of turn, you may play one of \
                those cards.";
    let cards = [bear(), spell(text)];
    let mut t = Table::new(&cards, &[&["t_bear", "t_spell"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let there = [exiled(&t, ME), exiled(&t, THEM)].concat();
    assert_eq!(there.len(), 2);
    let before = playable(&t, &there);
    assert_eq!(before, 2, "theirs too");
    play_it(&mut t, there[1]);
    assert_eq!(playable(&t, &there[..1]), 0);
}

/// Cards in hand that cost {3}, and it's my main phase in turn 1.
fn with_big(text: &str) -> Table {
    let cards = [big(), spell(text), mana()];
    let mine = ["t_big", "t_spell", "t_mana"];
    let mut t = Table::new(&cards, &[&mine, &["t_big", "t_mana"]]);
    t.main(1);
    t
}

/// What it costs me now, in mana of any kind.
fn price(t: &Table, who: PlayerId, id: &str) -> u32 {
    let card = t.in_hand(who, id);
    let state = t.drv.session.state();
    let option = magic_engine::enumerate_cast_options(state, who, card).remove(0);
    let price =
        magic_engine::compute_effective_spell_cost(state, who, card, &option, None, &[], &[]);
    price.unwrap().locked_mana.mana_value()
}

#[test]
fn spells_cost_less_this_turn_all_of_them() {
    for (text, now) in [
        ("Spells you cast this turn cost {1} less to cast.", 2),
        (
            "Creature spells you cast this turn cost {2} less to cast.",
            1,
        ),
        (
            "Artifact spells you cast this turn cost {2} less to cast.",
            3,
        ),
        (
            "Until your next turn, creature spells you cast cost {2} less to cast.",
            1,
        ),
    ] {
        let mut t = with_big(text);
        assert_eq!(price(&t, ME, "t_big"), 3);
        t.play(ME, "t_spell", vec![]);
        assert_eq!(price(&t, ME, "t_big"), now, "{text}");
        t.mana(ME);
        t.cast_and_pay(ME, "t_big", TargetRef::Player { id: ME });
        t.finish();
        assert_eq!(price(&t, ME, "t_big"), now, "{text}: the second one too");
        t.main(3);
        assert_eq!(price(&t, ME, "t_big"), 3, "{text}: the turn is over");
    }
}

#[test]
fn theirs_cost_more_until_my_next_turn() {
    let mut t = with_big("Until your next turn, spells your opponents cast cost {1} more to cast.");
    t.play(ME, "t_spell", vec![]);
    assert_eq!(price(&t, ME, "t_big"), 3);
    t.main(2);
    assert_eq!(price(&t, THEM, "t_big"), 4);
    t.main(4);
    assert_eq!(price(&t, THEM, "t_big"), 3);
}

#[test]
fn spells_from_the_hand_are_free_this_turn() {
    let free =
        "Until end of turn, you may cast spells from your hand without paying their mana costs.";
    let mut t = with_big(free);
    let card = t.in_hand(ME, "t_big");
    assert!(t.offered(ME, card).is_empty());
    t.play(ME, "t_spell", vec![]);
    play_it(&mut t, card);
    assert!(t.on_table(ME, "t_big").is_some());
    let next = t.in_hand(ME, "t_big");
    assert!(!t.offered(ME, next).is_empty(), "all of them");
    t.main(3);
    assert!(t.offered(ME, next).is_empty(), "the turn is over");
}

fn top(t: &Table, who: PlayerId) -> ObjectId {
    *t.drv
        .session
        .state()
        .player(who)
        .unwrap()
        .library
        .last()
        .unwrap()
}

/// Lands, too, are cards. And whoever may play the top card can look at it.
#[test]
fn the_top_of_the_library_for_a_turn() {
    let text = "Until end of turn, you may look at the top card of your library any time and you may play \
                cards from the top of your library. If you cast a spell this way, pay life equal to its \
                mana value rather than pay its mana cost.";
    for id in ["t_big", "t_land"] {
        let cards = [
            big(),
            spell(text),
            card("t_land", "Test Land", "", "Land", ""),
        ];
        // Everybody draws what there's most of.
        let mine = [id, id, id, id, id, "t_spell"];
        let mut t = Table::new(&cards, &[&mine, &["t_big"]]);
        t.main(1);
        while def_of(&t, top(&t, ME)) != t.def(id) {
            let turn = t.drv.session.state().turn_number();
            t.main(turn + 2);
        }
        let it = top(&t, ME);
        let sees = |t: &Table, who| {
            let state = t.drv.session.state();
            magic_engine::is_top_of_library_visible_to(state, ME, Some(who))
        };
        assert!(t.offered(ME, it).is_empty() && !sees(&t, ME));
        t.play(ME, "t_spell", vec![]);
        assert!(sees(&t, ME) && !sees(&t, THEM));
        let life = t.life(ME);
        play_it(&mut t, it);
        assert!(t.on_table(ME, id).is_some(), "{id}");
        assert_eq!(t.life(ME), if id == "t_big" { life - 3 } else { life });
        let turn = t.drv.session.state().turn_number();
        t.main(turn + 2);
        assert!(!sees(&t, ME) && t.offered(ME, top(&t, ME)).is_empty());
    }
}

/// Two players take combat damage at once.
#[test]
fn one_or_more_players_is_once() {
    for (whom, times) in [("a player", 2), ("one or more players", 1)] {
        let text = format!(
            "Whenever one or more creatures you control deal combat damage to {whom}, you gain 5 life."
        );
        let cards = [
            bear(),
            card("t_watch", "Test Watch", "{0}", "Enchantment", &text),
        ];
        let mine = ["t_bear", "t_bear", "t_watch"];
        let mut t = Table::new(&cards, &[&mine, &["t_bear"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_bear", vec![]);
        t.play(ME, "t_watch", vec![]);
        t.main(4);
        let life = t.life(ME);
        let bears = t.all(ME, "t_bear");
        while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            t.drv.pass_priority();
        }
        for (attacker, id) in [(bears[0], THEM), (bears[1], THIRD)] {
            let target = AttackTarget::Player { id };
            let attack = Action::AssignAttacker { attacker, target };
            t.drv.step(ME, attack).unwrap();
        }
        t.drv.step(ME, Action::ConfirmAttackers).unwrap();
        t.main(5);
        assert_eq!((t.life(THEM), t.life(THIRD)), (life - 2, life - 2));
        assert_eq!(t.life(ME), life + 5 * times, "{whom}");
    }
}

/// Three cards are exiled, one is played, and two are left by the end step.
#[test]
fn what_isnt_played_goes_to_the_graveyard() {
    let text = "Exile the top three cards of your library. You may play those cards this turn. At the \
                beginning of the next end step, if any of those cards remain exiled, put them into your \
                graveyard, then create a 1/1 green Saproling creature token for each card put into your \
                graveyard this way.";
    let cards = [bear(), spell(text)];
    let mut t = Table::new(&cards, &[&["t_bear", "t_bear", "t_spell"], &["t_bear"]]);
    t.main(1);
    let before = t.drv.session.state().player(ME).unwrap().graveyard.len();
    t.play(ME, "t_spell", vec![]);
    let there = exiled(&t, ME);
    assert_eq!(there.len(), 3);
    let one = there
        .iter()
        .copied()
        .find(|id| def_of(&t, *id) == t.def("t_bear"));
    play_it(&mut t, one.expect("a bear among them"));
    t.main(2);
    assert!(
        t.on_table(ME, "t_bear").is_some(),
        "the one that was played stays"
    );
    assert_eq!(t.tokens(ME), 2);
    let after = t.drv.session.state().player(ME).unwrap().graveyard.len();
    // And the spell itself.
    assert_eq!(after, before + 3);
}

/// Without a time it's now, and only the one that was exiled just then.
#[test]
fn what_was_just_exiled_is_cast_now() {
    let text = "Look at the top four cards of your library. You may exile a creature card from among \
                them. Put the rest on the bottom of your library in a random order. You may cast the \
                exiled card without paying its mana cost.";
    let cards = [bear(), spell(text)];
    let mut t = Table::new(&cards, &[&["t_bear", "t_spell"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    t.finish();
    assert_eq!(t.count(ME, "t_bear"), 1);
    assert!(exiled(&t, ME).is_empty());
}

#[test]
fn a_card_chosen_in_the_graveyard_is_cast_this_turn() {
    let mut t = two_dead_bears(
        "Choose a creature card in your graveyard. You may cast it this turn. If that spell would be put \
         into your graveyard, exile it instead.",
    );
    t.play(ME, "t_spell", vec![]);
    t.finish();
    let dead = dead_bears(&t);
    assert_eq!(dead.len(), 2);
    assert_eq!(playable(&t, &dead), 1, "the chosen one and not the other");
    let one = dead.iter().copied().find(|id| playable(&t, &[*id]) == 1);
    play_it(&mut t, one.unwrap());
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    assert_eq!(
        dead_bears(&t).len(),
        2,
        "the spell would have been exiled, the creature isn't"
    );
}

/// "If that spell would be put into your graveyard".
#[test]
fn a_spell_chosen_in_the_graveyard_is_exiled_after() {
    let text = "Choose an instant card in your graveyard. You may cast it this turn. If that spell would \
                be put into your graveyard, exile it instead.";
    let cards = [bear(), kill(), spell(text)];
    let mine = ["t_bear", "t_bear", "t_kill", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    for _ in 0..2 {
        t.play(ME, "t_bear", vec![]);
    }
    let bears = t.all(ME, "t_bear");
    t.play(ME, "t_kill", vec![object(bears[0])]);
    t.play(ME, "t_spell", vec![]);
    t.finish();
    let kill = t.in_graveyard(ME, "t_kill").unwrap();
    play_it(&mut t, kill);
    assert_eq!(t.count(ME, "t_bear"), 0);
    assert_eq!(exiled(&t, ME).len(), 1);
    assert!(t.in_graveyard(ME, "t_kill").is_none());
}

#[test]
fn their_next_turn_is_theirs() {
    let text = "Target player exiles the top card of their library. They may play that card until the end \
                of their next turn.";
    let cards = [bear(), spell(text)];
    let mut t = Table::new(&cards, &[&["t_bear", "t_spell"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![TargetRef::Player { id: THEM }]);
    let it = exiled(&t, THEM);
    assert_eq!(it.len(), 1);
    t.main(2);
    assert_eq!(t.offered(THEM, it[0]).len(), 1);
    t.main(4);
    assert!(t.offered(THEM, it[0]).is_empty(), "that turn is over");
}

/// A second way to play the same cards, and only if it's asked and true.
#[test]
fn some_of_them_for_free() {
    let text = "Exile all cards from your hand. You may play those cards this turn. You may cast creature \
                spells this way without paying their mana costs.";
    let cards = [bear(), big(), mana(), spell(text)];
    let mine = ["t_big", "t_mana", "t_spell"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let big = t.def("t_big");
    let there = exiled(&t, ME);
    let one = there.iter().copied().find(|id| def_of(&t, *id) == big);
    play_it(&mut t, one.expect("a big one"));
    assert_eq!(t.count(ME, "t_big"), 1, "there was no mana for it");
}

#[test]
fn a_target_in_the_graveyard_for_a_turn() {
    let text = "Until end of turn, you may cast target creature card from your graveyard without paying \
                its mana cost.";
    let mut t = two_dead_bears(text);
    let dead = dead_bears(&t);
    t.play(ME, "t_spell", vec![object(dead[0])]);
    assert_eq!(playable(&t, &dead), 1);
    play_it(&mut t, dead[0]);
    assert_eq!(t.count(ME, "t_bear"), 1);
}
