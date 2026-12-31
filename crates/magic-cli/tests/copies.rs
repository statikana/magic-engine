//! What a copy of something face down, turned over or flipped is (CR 707.2, 707.8, 708.2).

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{
    Action, ChoiceAnswer, ObjectFlags, ObjectId, SpecialActionKind, StackEntryKind,
};
use table::*;

fn free(id: &str, type_line: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", type_line, text)
}

fn clone() -> RawCardInput {
    let text = "You may have this creature enter as a copy of any creature on the battlefield.";
    creature("t_clone", "Test Clone", "1", text)
}

fn token() -> RawCardInput {
    let text = "Create a token that's a copy of target creature.";
    free("t_token", "Sorcery", text)
}

/// It's back in its owner's hand by the time it's copied.
fn supplant() -> RawCardInput {
    let text = "Return target creature to its owner's hand. You create a token that's a copy of that \
                creature.";
    free("t_supplant", "Sorcery", text)
}

fn two_sided(layout: &str, front: &str, back: &str) -> RawCardInput {
    let face = |name: &str, size: &str, text: &str| RawFaceInput {
        name: name.into(),
        mana_cost: if name == "Test Front" { "{0}" } else { "" }.into(),
        type_line: "Creature — Bear".into(),
        oracle_text: text.into(),
        power: Some(size.into()),
        toughness: Some(size.into()),
        ..Default::default()
    };
    RawCardInput {
        oracle_id: "t_it".into(),
        name: "Test Front // Test Back".into(),
        layout: Some(layout.into()),
        mana_cost: "{0}".into(),
        type_line: "Creature — Bear".into(),
        faces: vec![face("Test Front", "3", front), face("Test Back", "5", back)],
        ..Default::default()
    }
}

fn turns() -> RawCardInput {
    let text = "{0}: Transform this creature.";
    two_sided("transform", text, text)
}

fn the_token(t: &Table) -> ObjectId {
    let state = t.drv.session.state();
    let all = &state.player(ME).unwrap().battlefield;
    let token = |id: &&ObjectId| state.object(**id).unwrap().is_token();
    *all.iter().find(token).expect("a token")
}

fn name(t: &Table, id: ObjectId) -> String {
    magic_engine::world::name(t.drv.session.state(), id)
}

fn use_it(t: &mut Table, id: ObjectId) {
    t.activate(ME, id, &[]);
    t.finish();
}

fn turn_up(id: ObjectId) -> Action {
    let kind = SpecialActionKind::TurnFaceUp { object: id };
    Action::SpecialAction { kind }
}

/// A creature on the table face down, in a table with these cards in hand.
fn face_down(text: &str, hand: &[&str], other: &[&str]) -> (Table, ObjectId) {
    let mut it = creature("t_it", "Test It", "5", text);
    it.mana_cost = "{9}{9}".into();
    let cards = [it, mana(), clone(), token(), supplant(), kill(), bear()];
    let mine = [&["t_it", "t_mana"], hand].concat();
    let mut t = Table::new(&cards, &[&mine, other]);
    t.main(1);
    t.mana(ME);
    let card = t.in_hand(ME, "t_it");
    let way = t.offered(ME, card).pop().unwrap();
    t.drv.step(ME, way).unwrap();
    t.finish();
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (2, 2));
    (t, it)
}

/// CR 707.2: the 2/2 without a name is what's copied. The copy isn't face down, so it can't be turned up.
#[test]
fn a_copy_of_a_face_down_creature() {
    let (mut t, it) = face_down("Flying\nMorph {0}", &["t_clone", "t_token"], &["t_bear"]);
    t.play(ME, "t_clone", vec![]);
    t.finish();
    t.play(ME, "t_token", vec![object(it)]);
    t.finish();
    let copies = [t.on_table(ME, "t_clone").unwrap(), the_token(&t)];
    t.drv.step(ME, turn_up(it)).unwrap();
    assert_eq!((t.size(it), &*name(&t, it)), ((5, 5), "Test It"));
    let legal = t.drv.session.legal_actions(ME);
    for copy in copies {
        assert_eq!((t.size(copy), &*name(&t, copy)), ((2, 2), "nameless"));
        assert!(!legal.contains(&turn_up(copy)));
        let state = t.drv.session.state();
        assert!(!state.object(copy).unwrap().is_face_down());
        let seen = state.evaluate_board().get(copy).unwrap();
        assert!(seen.keywords.is_empty() && seen.colors.is_empty());
    }
}

/// CR 608.2h: also when it has left by then. Ward {2} is part of a disguised creature.
#[test]
fn a_copy_of_what_was_face_down() {
    for (text, warded) in [("Morph {0}", false), ("Disguise {0}", true)] {
        let (mut t, it) = face_down(text, &["t_supplant"], &["t_kill"]);
        t.play(ME, "t_supplant", vec![object(it)]);
        t.finish();
        assert!(t.on_table(ME, "t_it").is_none());
        let copy = the_token(&t);
        assert_eq!((t.size(copy), &*name(&t, copy)), ((2, 2), "nameless"));
        t.main(2);
        t.play(THEM, "t_kill", vec![object(copy)]);
        t.finish();
        assert_eq!(t.tokens(ME), usize::from(warded), "{text}");
    }
}

/// CR 707.8, 701.27a: a card that copies one has the face that was up, and no other to turn to.
#[test]
fn a_clone_has_one_face() {
    for (turned, shows) in [(false, (3, 3, "Test Front")), (true, (5, 5, "Test Back"))] {
        let cards = [turns(), clone(), bear()];
        let mut t = Table::new(&cards, &[&["t_it", "t_clone"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        if turned {
            use_it(&mut t, it);
        }
        t.play(ME, "t_clone", vec![]);
        t.finish();
        let copy = t.on_table(ME, "t_clone").unwrap();
        for _ in 0..2 {
            let (size, name) = (t.size(copy), name(&t, copy));
            assert_eq!((size.0, size.1, &*name), shows);
            use_it(&mut t, copy);
        }
    }
}

/// CR 707.8a: a token that copies one has both, and the same one up.
#[test]
fn a_token_has_both_faces() {
    for with in ["t_token", "t_supplant"] {
        let cards = [turns(), token(), supplant(), bear()];
        let mut t = Table::new(&cards, &[&["t_it", with], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        use_it(&mut t, it);
        t.play(ME, with, vec![object(it)]);
        t.finish();
        let copy = the_token(&t);
        for (size, called) in [(5, "Test Back"), (3, "Test Front"), (5, "Test Back")] {
            assert_eq!((t.size(copy).0, &*name(&t, copy)), (size, called), "{with}");
            let back = t.drv.session.state().object(copy).unwrap().flags;
            assert_eq!(back.contains(ObjectFlags::TRANSFORMED), size == 5);
            use_it(&mut t, copy);
        }
    }
}

/// A token that copies a card that only copied it has one face, too.
#[test]
fn a_token_of_a_clone_has_one_face() {
    let cards = [turns(), clone(), token(), bear()];
    let mut t = Table::new(&cards, &[&["t_it", "t_clone", "t_token"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.play(ME, "t_clone", vec![]);
    t.finish();
    let copy = t.on_table(ME, "t_clone").unwrap();
    t.play(ME, "t_token", vec![object(copy)]);
    t.finish();
    let copy = the_token(&t);
    use_it(&mut t, copy);
    assert_eq!((t.size(copy).0, &*name(&t, copy)), (3, "Test Front"));
}

/// CR 712.3: one that can be cast as either side can transform as well.
#[test]
fn a_modal_card_can_transform() {
    let text = "{0}: Transform this creature.";
    let mut t = Table::new(
        &[two_sided("modal_dfc", text, text), bear()],
        &[&["t_it"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    use_it(&mut t, it);
    assert_eq!((t.size(it).0, &*name(&t, it)), (5, "Test Back"));
    use_it(&mut t, it);
    assert_eq!((t.size(it).0, &*name(&t, it)), (3, "Test Front"));
}

/// CR 707.2: being flipped isn't copied. The copy can flip by itself.
#[test]
fn a_copy_of_a_flipped_creature() {
    let flips = two_sided("flip", "{0}: Flip this creature.", "");
    let mut t = Table::new(
        &[flips, clone(), bear()],
        &[&["t_it", "t_clone"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    use_it(&mut t, it);
    assert_eq!(t.size(it), (5, 5));
    t.play(ME, "t_clone", vec![]);
    t.finish();
    let copy = t.on_table(ME, "t_clone").unwrap();
    assert_eq!((t.size(copy).0, &*name(&t, copy)), (3, "Test Front"));
    use_it(&mut t, copy);
    assert_eq!((t.size(copy).0, &*name(&t, copy)), (5, "Test Back"));
}

/// CR 702.103c: a copy of a bestowed spell is bestowed.
#[test]
fn a_copy_of_a_bestowed_spell() {
    let text = "Bestow {5}\nEnchanted creature gets +3/+3.";
    let mut it = creature("t_it", "Test It", "1", text);
    it.mana_cost = "{9}{9}".into();
    it.type_line = "Enchantment Creature — Bear".into();
    let aura = free("t_aura", "Enchantment — Aura", "Enchant creature");
    let twin = free("t_twin", "Instant", "Copy target spell you control.");
    let cards = [it, aura, twin, mana(), bear()];
    let hand = ["t_it", "t_mana", "t_twin", "t_bear"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.mana(ME);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let card = t.in_hand(ME, "t_it");
    let way = t.offered(ME, card).pop().unwrap();
    t.drv.step(ME, way).unwrap();
    while t.drv.session.state().casting().is_some() {
        let mut legal = t.drv.session.legal_actions(ME);
        legal.retain(|a| !matches!(a, Action::CancelCast | Action::Concede));
        t.drv.step(ME, legal.swap_remove(0)).unwrap();
    }
    let top = t.drv.session.state().stack_entries().last().unwrap();
    let StackEntryKind::Spell { object: spell } = top.kind else {
        panic!("no spell");
    };
    t.play(ME, "t_twin", vec![object(spell)]);
    t.finish();
    assert_eq!(t.size(bear), (8, 8));
    assert_eq!(t.attached_to(the_token(&t)), Some(bear));
}

/// CR 707.10: a copy of a spell wasn't cast, so not from anywhere either.
#[test]
fn a_copied_spell_wasnt_cast_from_your_hand() {
    let hand = "If this spell was cast from your hand, you gain 3 life.";
    let copy = "Copy target instant or sorcery spell.";
    let cards = [
        free("t_hand", "Sorcery", hand),
        free("t_copy", "Instant", copy),
    ];
    let mut t = Table::new(&cards, &[&["t_hand", "t_copy"], &["t_hand"]]);
    t.main(1);
    let before = t.life(ME);
    t.cast(ME, "t_hand", vec![]);
    let spell = *t.drv.session.state().stack().last().unwrap();
    t.play(ME, "t_copy", vec![table::object(spell)]);
    assert_eq!(t.life(ME), before + 3);
}

/// A copy that's cast out of exile is no card that's played (CR 707.12).
#[test]
fn a_copy_isnt_a_card_thats_played() {
    let text = "Exile target instant card from your graveyard. Copy it. You may cast the copy without paying its mana cost.";
    let copier = free("t_copier", "Sorcery", text);
    let heal = free("t_heal", "Instant", "You gain 5 life.");
    let sees = "Whenever you play a card from exile, create a Treasure token.";
    let seer = creature("t_seer", "Test Seer", "3", sees);
    let mut t = Table::new(
        &[copier, heal, seer],
        &[&["t_copier", "t_heal", "t_seer"], &["t_heal"]],
    );
    t.main(1);
    t.play(ME, "t_seer", vec![]);
    t.play(ME, "t_heal", vec![]);
    let life = t.life(ME);
    let card = table::object(t.in_graveyard(ME, "t_heal").unwrap());
    t.cast(ME, "t_copier", vec![card]);
    t.settle();
    let offered = t.drv.session.legal_actions(ME);
    let take = offered.into_iter().find(|a| {
        matches!(
            a,
            Action::Answer {
                answer: ChoiceAnswer::PickObject { .. } | ChoiceAnswer::YesNo { value: true },
                ..
            }
        )
    });
    t.drv.step(ME, take.unwrap()).unwrap();
    t.finish();
    assert_eq!(t.life(ME), life + 5);
    assert_eq!(t.tokens(ME), 0);
}
