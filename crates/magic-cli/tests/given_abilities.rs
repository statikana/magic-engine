//! Abilities that aren't on the card itself: what tokens come with, what an effect hands out in
//! quotes, emblems. All of them were once only words, and a Treasure couldn't be used.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{
    Action, AttackTarget, ChoiceAnswer, DecisionState, ObjectId, PlayerId, TargetRef,
};
use table::*;

fn spell(text: &str) -> RawCardInput {
    card("t_spell", "Test Spell", "{0}", "Sorcery", text)
}

/// I play the spell on turn 1. `more` is in my hand too.
fn after(text: &str, more: &[&str]) -> Table {
    let mut mine = vec!["t_spell"];
    mine.extend(more);
    let mut t = Table::new(
        &[bear(), kill(), mana(), spell(text)],
        &[&mine, &["t_bear", "t_kill"]],
    );
    t.main(1);
    t
}

fn last(t: &Table, who: PlayerId) -> ObjectId {
    *t.drv.session.state().players()[usize::from(who.0)]
        .battlefield
        .last()
        .unwrap()
}

/// What this permanent can do now.
fn uses(t: &Table, id: ObjectId) -> Vec<Action> {
    let mut all = t.drv.session.legal_actions(ME);
    all.retain(|a| {
        matches!(a, Action::TapMana { object, .. } | Action::BeginActivate { object, .. } if *object == id)
    });
    all
}

fn use_it(t: &mut Table, id: ObjectId) {
    let action = uses(t, id).first().cloned().expect("it can be used");
    t.drv.step(ME, action).unwrap();
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let legal = t.drv.session.legal_actions(ME);
        let skip = |a: &&Action| !matches!(a, Action::CancelCast | Action::Concede);
        t.drv
            .step(ME, legal.iter().find(skip).unwrap().clone())
            .unwrap();
    }
    t.settle();
}

fn life(t: &Table, who: PlayerId) -> i32 {
    t.drv.session.state().players()[usize::from(who.0)].life
}

fn hand(t: &Table) -> usize {
    t.drv.session.state().players()[0].hand.len()
}

#[test]
fn a_treasure_is_worth_a_mana_and_then_gone() {
    let mut t = after("Create two Treasure tokens.", &[]);
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.tokens(ME), 2);
    let treasure = last(&t, ME);
    use_it(&mut t, treasure);
    assert_eq!(t.tokens(ME), 1);
    let pool: u32 = t.drv.session.state().players()[0].mana_pool.iter().sum();
    assert_eq!(pool, 1);
}

#[test]
fn clues_draw_and_food_feeds() {
    for (text, draws, gains) in [("Investigate.", 1, 0), ("Create a Food token.", 0, 3)] {
        let mut t = after(text, &["t_mana"]);
        t.play(ME, "t_spell", vec![]);
        let token = last(&t, ME);
        t.mana(ME);
        let (cards, before) = (hand(&t), life(&t, ME));
        use_it(&mut t, token);
        assert_eq!(
            (hand(&t) - cards, life(&t, ME) - before),
            (draws, gains),
            "{text}"
        );
        assert_eq!(t.tokens(ME), 0);
    }
}

#[test]
fn a_token_does_what_its_quotes_say() {
    let mut t = after(
        "Create a 0/1 colorless Eldrazi Spawn creature token with \"Sacrifice this token: Add {C}.\"",
        &[],
    );
    t.play(ME, "t_spell", vec![]);
    let spawn = last(&t, ME);
    use_it(&mut t, spawn);
    assert_eq!(t.tokens(ME), 0);

    let mut t = after(
        "Create a 1/1 white Spirit creature token with \"When this token dies, you gain 2 life.\"",
        &["t_kill"],
    );
    t.play(ME, "t_spell", vec![]);
    let (spirit, before) = (last(&t, ME), life(&t, ME));
    t.play(ME, "t_kill", vec![object(spirit)]);
    t.settle();
    assert_eq!((t.tokens(ME), life(&t, ME) - before), (0, 2));
}

#[test]
fn what_a_spell_hands_out_in_quotes_works_and_ends() {
    let text =
        "Target creature gains \"When this creature dies, you gain 4 life\" until end of turn.";
    let mut t = after(text, &["t_bear", "t_kill"]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(bear)]);
    let before = life(&t, ME);
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    assert_eq!(life(&t, ME) - before, 4);

    let mut t = after(text, &["t_bear", "t_kill"]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_spell", vec![object(bear)]);
    t.main(3);
    let before = life(&t, ME);
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    assert_eq!(life(&t, ME) - before, 0, "it was only until end of turn");
}

#[test]
fn an_emblem_counts() {
    let mut t = after(
        "You get an emblem with \"Creatures you control get +2/+2.\"",
        &["t_bear"],
    );
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert_eq!(t.size(bear), (2, 2));
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.size(bear), (4, 4));
    let seen = t.drv.session.view_model(Some(ME));
    let emblem = &seen.players[0].command[0];
    assert!(emblem.is_emblem);
    assert_eq!(
        emblem.token_text.as_deref(),
        Some("Creatures you control get +2/+2.")
    );

    let mut t = after(
        "You get an emblem with \"Whenever you cast a creature spell, you gain 1 life.\"",
        &["t_bear"],
    );
    t.play(ME, "t_spell", vec![]);
    let before = life(&t, ME);
    t.play(ME, "t_bear", vec![]);
    t.settle();
    assert_eq!(life(&t, ME) - before, 1);
}

#[test]
fn a_card_nobody_can_carry_out_says_so() {
    let automatic = |text: &str| {
        magic_compiler::compile_bundle(&[spell(text)], vec![])
            .unwrap()
            .cards[0]
            .fully_supported
    };
    assert!(automatic("Create a Treasure token."));
    assert!(!automatic(
        "Create a 1/1 white Spirit creature token with \"Flibber the wobbly things twice.\""
    ));
    assert!(!automatic(
        "Target land becomes the basic land type of your choice until end of turn."
    ));
}

/// A two player game on turn 3, with a creature on each side that has been there since turn 1 or 2.
fn at_attackers(more: &[RawCardInput], mine: &[&str], prepare: impl Fn(&mut Table)) -> Table {
    let mut cards = vec![bear()];
    cards.extend(more.iter().cloned());
    let mut t = Table::new(&cards, &[mine, &["t_bear"]]);
    t.main(1);
    for id in mine.iter().filter(|id| **id != "t_spell") {
        t.play(ME, id, vec![]);
    }
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    prepare(&mut t);
    while !matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
        t.drv.pass_priority();
    }
    t
}

fn attack(t: &mut Table, attacker: ObjectId) {
    let target = AttackTarget::Player { id: THEM };
    t.drv
        .step(ME, Action::AssignAttacker { attacker, target })
        .unwrap();
    t.drv.step(ME, Action::ConfirmAttackers).unwrap();
    while !matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
        t.drv.pass_priority();
    }
}

#[test]
fn a_spell_can_make_creatures_attack_and_be_blocked() {
    let may_stay_home = |t: &Table| {
        t.drv
            .session
            .legal_actions(ME)
            .contains(&Action::ConfirmAttackers)
    };
    let aim = |t: &mut Table| {
        let bear = t.on_table(ME, "t_bear").unwrap();
        t.play(ME, "t_spell", vec![object(bear)]);
    };
    let wall = creature(
        "t_wall",
        "Test Wall",
        "2",
        "Defender\n{0}: This creature can attack this turn as though it didn't have defender.",
    );

    // Without anything, both choices are free.
    let harmless = spell("Target creature gains vigilance until end of turn.");
    let mut t = at_attackers(&[harmless], &["t_bear", "t_spell"], aim);
    assert!(may_stay_home(&t));
    let bear = t.on_table(ME, "t_bear").unwrap();
    attack(&mut t, bear);
    assert!(
        t.drv
            .session
            .legal_actions(THEM)
            .contains(&Action::ConfirmBlockers)
    );

    let forced = spell("Target creature attacks this turn if able.");
    let t = at_attackers(&[forced], &["t_bear", "t_spell"], aim);
    assert!(!may_stay_home(&t));

    let lure = spell(
        "Target creature gets +7/+7 and gains trample until end of turn. It must be blocked this turn if able.",
    );
    let mut t = at_attackers(&[lure], &["t_bear", "t_spell"], aim);
    let bear = t.on_table(ME, "t_bear").unwrap();
    attack(&mut t, bear);
    assert!(
        !t.drv
            .session
            .legal_actions(THEM)
            .contains(&Action::ConfirmBlockers)
    );

    for used in [false, true] {
        let t = at_attackers(std::slice::from_ref(&wall), &["t_wall"], |t| {
            if used {
                let wall = t.on_table(ME, "t_wall").unwrap();
                use_it(t, wall);
            }
        });
        let wall = t.on_table(ME, "t_wall").unwrap();
        let target = AttackTarget::Player { id: THEM };
        assert_eq!(
            magic_engine::combat::can_creature_attack(t.drv.session.state(), wall, target),
            used
        );
    }
}

#[test]
fn an_emblem_can_have_two_abilities() {
    let mut t = after(
        "You get an emblem with \"Creatures you control get +1/+1\" and \"Whenever you cast a creature spell, you gain 1 life.\"",
        &["t_bear"],
    );
    t.play(ME, "t_spell", vec![]);
    let before = life(&t, ME);
    t.play(ME, "t_bear", vec![]);
    t.settle();
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert_eq!((life(&t, ME) - before, t.size(bear)), (1, (3, 3)));
}

#[test]
fn a_copy_of_a_treasure_is_a_treasure() {
    let copy = card(
        "t_copy",
        "Test Copy",
        "{0}",
        "Sorcery",
        "Create a token that's a copy of target artifact you control.",
    );
    let mut t = Table::new(
        &[bear(), copy, spell("Create a Treasure token.")],
        &[&["t_spell", "t_copy"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_spell", vec![]);
    let treasure = last(&t, ME);
    t.play(ME, "t_copy", vec![object(treasure)]);
    let copy = last(&t, ME);
    assert_ne!(copy, treasure);
    use_it(&mut t, copy);
    assert_eq!(t.tokens(ME), 1);
}

#[test]
fn a_keyword_given_to_something_does_what_it_does_on_a_card() {
    // Prowess on a token, from a spell, and from a permanent.
    let growing = [
        "Create a 1/1 red Monk creature token with prowess.",
        "Target creature gains prowess until end of turn.",
    ];
    for text in growing {
        let mut t = after(text, &["t_bear", "t_mana"]);
        t.play(ME, "t_bear", vec![]);
        let bear = t.on_table(ME, "t_bear").unwrap();
        let aim = if text.starts_with("Target") {
            vec![object(bear)]
        } else {
            vec![]
        };
        t.play(ME, "t_spell", aim);
        let it = last(&t, ME);
        let (power, _) = t.size(it);
        t.play(ME, "t_mana", vec![]);
        assert_eq!(t.size(it).0, power + 1, "{text}");
    }

    let lord = card(
        "t_lord",
        "Test Lord",
        "{0}",
        "Enchantment",
        "Creatures you control have undying.",
    );
    let mut t = Table::new(
        &[bear(), kill(), lord],
        &[&["t_lord", "t_bear", "t_kill"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_lord", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_kill", vec![object(bear)]);
    t.settle();
    let back = t.on_table(ME, "t_bear").expect("it came back");
    assert_eq!(t.size(back), (3, 3));
}

fn copies(what: &str) -> RawCardInput {
    creature("t_copy", "Test Copy", "1", what)
}

/// A giant with an ability of its own, a bear, and these in my hand and on my side.
fn among_giants(copy: RawCardInput, more: &[RawCardInput], times: usize) -> Table {
    let giant = creature("t_giant", "Test Giant", "7", "{0}: You gain 1 life.");
    let mut cards = vec![bear(), kill(), giant, copy];
    cards.extend_from_slice(more);
    let mut hand = vec!["t_giant", "t_bear", "t_kill"];
    hand.extend(vec!["t_copy"; times]);
    hand.extend(more.iter().map(|c| &*c.oracle_id));
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_giant", vec![]);
    t.play(ME, "t_bear", vec![]);
    t
}

/// The last thing it can do, aimed at this.
fn use_last(t: &mut Table, id: ObjectId, at: ObjectId) {
    let action = uses(t, id).pop().unwrap();
    t.drv.step(ME, action).unwrap();
    let target = object(at);
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.settle();
}

/// CR 707.9a: "except it has this ability". What copies the copy has it too, and when it becomes
/// something else, only what's said then counts.
#[test]
fn a_copy_keeps_this_ability() {
    let text =
        "{0}: This creature becomes a copy of another target creature, except it has this ability.";
    let mut t = among_giants(copies(text), &[], 2);
    t.play(ME, "t_copy", vec![]);
    t.play(ME, "t_copy", vec![]);
    let [one, two] = t.all(ME, "t_copy")[..] else {
        panic!("two of them")
    };
    let giant = t.on_table(ME, "t_giant").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();

    use_last(&mut t, one, giant);
    assert_eq!((t.size(one), uses(&t, one).len()), ((7, 7), 2));
    // The giant's, the one the copy has, and its own.
    use_last(&mut t, two, one);
    assert_eq!((t.size(two), uses(&t, two).len()), ((7, 7), 3));
    use_last(&mut t, one, bear);
    assert_eq!((t.size(one), uses(&t, one).len()), ((2, 2), 1));
    use_last(&mut t, one, giant);
    assert_eq!((t.size(one), uses(&t, one).len()), ((7, 7), 2));
}

/// "Except it has "..."", as it enters.
#[test]
fn a_clone_has_what_was_quoted() {
    let text = "You may have this creature enter as a copy of any creature on the battlefield, except it has \"When this creature becomes the target of a spell or ability, you gain 5 life.\"";
    let mut t = among_giants(copies(text), &[], 1);
    let giant = t.on_table(ME, "t_giant").unwrap();
    t.play(ME, "t_copy", vec![]);
    t.say(ChoiceAnswer::PickObject { id: giant });
    t.finish();
    let copy = t.on_table(ME, "t_copy").unwrap();
    assert_eq!((t.size(copy), uses(&t, copy).len()), ((7, 7), 1));
    let before = life(&t, ME);
    t.play(ME, "t_kill", vec![object(copy)]);
    assert_eq!(life(&t, ME), before + 5);
}

/// The same for a token, and what copies the token.
#[test]
fn a_token_copy_has_what_was_quoted() {
    let make = |id: &str, text: &str| card(id, &format!("Test {id}"), "{0}", "Sorcery", text);
    let more = [
        make(
            "t_make",
            "Create a token that's a copy of target creature, except it has \"{0}: You gain 9 life.\"",
        ),
        make(
            "t_again",
            "Create a token that's a copy of target creature.",
        ),
    ];
    let mut t = among_giants(copies(""), &more, 0);
    let giant = t.on_table(ME, "t_giant").unwrap();
    t.play(ME, "t_make", vec![object(giant)]);
    let token = last(&t, ME);
    assert_eq!((t.size(token), uses(&t, token).len()), ((7, 7), 2));
    t.play(ME, "t_again", vec![object(token)]);
    let again = last(&t, ME);
    assert!(again != token);
    assert_eq!((t.size(again), uses(&t, again).len()), ((7, 7), 2));
}

/// It's gone when it stops being a copy.
#[test]
fn what_a_copy_has_ends_with_it() {
    let text = "{0}: This creature becomes a copy of another target creature until end of turn, except it has \"{0}: You gain 9 life.\"";
    let mut t = among_giants(copies(text), &[], 1);
    t.play(ME, "t_copy", vec![]);
    let copy = t.on_table(ME, "t_copy").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();
    use_last(&mut t, copy, bear);
    assert_eq!((t.size(copy), uses(&t, copy).len()), ((2, 2), 1));
    let before = life(&t, ME);
    use_it(&mut t, copy);
    assert_eq!(life(&t, ME), before + 9);
    t.main(3);
    assert_eq!((t.size(copy), uses(&t, copy).len()), ((1, 1), 1));
    let life_now = life(&t, ME);
    use_last(&mut t, copy, bear);
    assert_eq!(life(&t, ME), life_now, "that's becoming a copy again");
}

/// "And equip {0}", given to something that isn't an Equipment by itself. It could be used, and
/// nothing happened.
#[test]
fn equip_attaches_it() {
    let text = "Noncreature artifacts you control are Equipment in addition to their other types and \
                have \"Equipped creature gets +2/+0\" and equip {0}.";
    let it = card("t_it", "Test It", "{0}", "Enchantment", text);
    let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "");
    let mut t = Table::new(
        &[it, rock, bear()],
        &[&["t_it", "t_rock", "t_bear"], &["t_bear"]],
    );
    t.main(1);
    for id in ["t_it", "t_rock", "t_bear"] {
        t.play(ME, id, vec![]);
    }
    let (rock, bear) = (
        t.on_table(ME, "t_rock").unwrap(),
        t.on_table(ME, "t_bear").unwrap(),
    );
    t.activate(ME, rock, &[object(bear)]);
    t.finish();
    assert_eq!(t.attached_to(rock), Some(bear));
    assert_eq!(t.size(bear), (4, 2));
}

// A card's own name in an ability it gives away is that card, and "this creature" is what has the
// ability (CR 201.5a). Both were the creature: with a torch, the creature was sacrificed.

fn equipment(id: &str, name: &str, text: &str) -> RawCardInput {
    let text = format!("{text}\nEquip {{0}}");
    card(id, name, "{0}", "Artifact — Equipment", &text)
}

fn torch() -> RawCardInput {
    equipment(
        "t_torch",
        "Test Torch",
        "Equipped creature has \"{T}, Sacrifice Test Torch: Test Torch deals 2 damage to any target.\"",
    )
}

/// Turn 3, with my bear out since turn 1 and this on it.
fn on_a_bear(it: &RawCardInput, more: &[RawCardInput]) -> (Table, ObjectId, ObjectId) {
    on(bear(), it, more)
}

fn on(who: RawCardInput, it: &RawCardInput, more: &[RawCardInput]) -> (Table, ObjectId, ObjectId) {
    let (it_id, who_id) = (it.oracle_id.clone(), who.oracle_id.clone());
    let mut cards = vec![who, it.clone()];
    if who_id != "t_bear" {
        cards.push(bear());
    }
    cards.extend_from_slice(more);
    let mut mine = vec![&*who_id, &*it_id];
    mine.extend(more.iter().map(|c| &*c.oracle_id));
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(1);
    t.play(ME, &who_id, vec![]);
    let holder = t.on_table(ME, &who_id).unwrap();
    if it.type_line.contains("Aura") {
        t.play(ME, &it_id, vec![object(holder)]);
    } else {
        t.play(ME, &it_id, vec![]);
        let it = t.on_table(ME, &it_id).unwrap();
        equip(&mut t, it, holder);
    }
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let it = t.on_table(ME, &it_id).unwrap();
    assert_eq!(t.attached_to(it), Some(holder));
    (t, holder, it)
}

fn equip(t: &mut Table, it: ObjectId, holder: ObjectId) {
    t.activate(ME, it, &[object(holder)]);
    t.finish();
    assert_eq!(t.attached_to(it), Some(holder));
}

fn at_them() -> TargetRef {
    TargetRef::Player { id: THEM }
}

fn counters(t: &Table, id: ObjectId, kind: &str) -> u32 {
    let state = t.drv.session.state();
    state.counter_count(id, state.db().counter_id(kind).unwrap())
}

fn automatic(it: &RawCardInput) -> bool {
    let all = magic_compiler::compile_bundle(std::slice::from_ref(it), vec![]).unwrap();
    all.cards[0].fully_supported
}

#[test]
fn a_torch_is_sacrificed_and_not_who_holds_it() {
    let (mut t, bear, torch) = on_a_bear(&torch(), &[]);
    t.activate(ME, bear, &[at_them()]);
    assert_eq!(t.on_table(ME, "t_torch"), None, "it's the cost");
    t.finish();
    assert_eq!(t.life(THEM), 18);
    assert_eq!(t.on_table(ME, "t_bear"), Some(bear));
    assert!(t.tapped(bear));
    assert!(t.in_graveyard(ME, "t_torch").is_some());
    assert!(t.drv.session.state().object(torch).is_none());
}

#[test]
fn a_torch_deals_its_damage_itself() {
    let holder = creature("t_linked", "Test Linked", "2", "Lifelink");
    let (mut t, holder, _) = on(holder, &torch(), &[]);
    t.activate(ME, holder, &[at_them()]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (20, 18));

    // "This creature deals": then it does gain it.
    let rock = equipment(
        "t_rock",
        "Rock",
        "Equipped creature has \"{T}, Sacrifice Rock: This creature deals 2 damage to any target.\"",
    );
    let holder = creature("t_linked", "Test Linked", "2", "Lifelink");
    let (mut t, holder, _) = on(holder, &rock, &[]);
    t.activate(ME, holder, &[at_them()]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (22, 18));
    assert_eq!(t.on_table(ME, "t_rock"), None);
}

/// Two abilities in one sentence, and the second one's cost and effect speak of different things.
#[test]
fn counters_go_on_the_equipment_and_come_off_it() {
    let bow = equipment(
        "t_bow",
        "Test Bow",
        "Equipped creature has \"{T}: Put an aim counter on Test Bow\" and \"{T}, Remove all aim counters \
         from Test Bow: This creature deals damage to any target equal to the number of aim counters \
         removed this way.\"",
    );
    let (mut t, bear, bow) = on_a_bear(&bow, &[]);
    t.activate(ME, bear, &[]);
    t.finish();
    assert_eq!(
        (counters(&t, bow, "aim"), counters(&t, bear, "aim")),
        (1, 0)
    );
    t.main(5);
    t.activate(ME, bear, &[]);
    t.finish();
    assert_eq!(counters(&t, bow, "aim"), 2);
    t.main(7);
    let second = t.offered(ME, bear).pop().unwrap();
    t.drv.step(ME, second).unwrap();
    t.drv
        .step(ME, Action::SelectTarget { target: at_them() })
        .unwrap();
    t.finish();
    assert_eq!((counters(&t, bow, "aim"), t.life(THEM)), (0, 18));
}

/// Both in one sentence: who deals it, and where the counters are.
#[test]
fn x_is_the_number_of_counters_on_the_aura() {
    let aura = card(
        "t_training",
        "Test Training",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nThis Aura enters with three arrow counters on it.\nEnchanted creature has \
         \"{T}: This creature deals X damage to target creature, where X is the number of arrow counters \
         on Test Training.\"",
    );
    let holder = creature("t_linked", "Test Linked", "2", "Lifelink");
    let (mut t, holder, aura) = on(holder, &aura, &[]);
    assert_eq!(counters(&t, aura, "arrow"), 3);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.activate(ME, holder, &[object(theirs)]);
    t.finish();
    assert_eq!(t.on_table(THEM, "t_bear"), None);
    assert_eq!(t.life(ME), 23);
}

#[test]
fn unattaching_it_is_a_cost() {
    let bola = equipment(
        "t_bola",
        "Test Bola",
        "Equipped creature has \"{T}, Unattach Test Bola: Tap target creature.\"",
    );
    let (mut t, bear, bola) = on_a_bear(&bola, &[]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.activate(ME, bear, &[object(theirs)]);
    t.finish();
    assert_eq!(t.on_table(ME, "t_bola"), Some(bola));
    assert_eq!(t.attached_to(bola), None);
    assert!(t.tapped(bear) && t.tapped(theirs));
}

/// "It" right after the name is the Equipment too.
#[test]
fn an_equipment_that_was_thrown_deals_the_damage() {
    let boomerang = equipment(
        "t_razor",
        "Test Razor",
        "Equipped creature has \"{T}, Unattach Test Razor: It deals 1 damage to any target. Return Test \
         Razor to its owner's hand.\"",
    );
    let holder = creature("t_linked", "Test Linked", "2", "Lifelink");
    let (mut t, holder, _) = on(holder, &boomerang, &[]);
    t.activate(ME, holder, &[at_them()]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (20, 19));
    t.in_hand(ME, "t_razor");
    assert_eq!(t.on_table(ME, "t_linked"), Some(holder));
}

#[test]
fn a_boomerang_comes_back() {
    let boomerang = equipment(
        "t_boom",
        "Test Boomerang",
        "Equipped creature has \"{T}: Tap target creature. Return Test Boomerang to its owner's hand.\"",
    );
    let (mut t, bear, _) = on_a_bear(&boomerang, &[]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.activate(ME, bear, &[object(theirs)]);
    t.finish();
    assert!(t.tapped(theirs));
    t.in_hand(ME, "t_boom");
    assert_eq!(t.on_table(ME, "t_bear"), Some(bear));
}

/// The trigger is still about the creature, and goes on without the Equipment.
#[test]
fn a_trigger_can_speak_of_both() {
    let sunfire = equipment(
        "t_sun",
        "Test Sun",
        "Equipped creature gets +1/+0 and has \"Whenever this creature attacks, you may sacrifice Test \
         Sun. When you do, this creature deals 2 damage to any target.\"",
    );
    let holder = creature("t_linked", "Test Linked", "2", "Lifelink");
    let (mut t, holder, _) = on(holder, &sunfire, &[]);
    t.attack(&[holder]);
    for _ in 0..20 {
        let who = t.drv.session.current_actor().unwrap();
        if matches!(t.drv.decision(), DecisionState::DeclareBlockers) {
            break;
        }
        let legal = t.drv.session.legal_actions(who);
        let aim = Action::SelectTarget { target: at_them() };
        let yes = |a: &Action| {
            let yes = ChoiceAnswer::YesNo { value: true };
            matches!(a, Action::Answer { answer, .. } if *answer == yes)
        };
        let a = if legal.contains(&aim) {
            aim
        } else if let Some(a) = legal.iter().find(|a| yes(a)) {
            a.clone()
        } else {
            Action::PassPriority
        };
        t.drv.step(who, a).unwrap();
    }
    assert_eq!(t.on_table(ME, "t_sun"), None);
    assert_eq!(t.on_table(ME, "t_linked"), Some(holder));
    assert_eq!((t.life(ME), t.life(THEM)), (22, 18));
}

/// CR 113.7a: what's on the stack stays the ability of the one that was used, though the creature has
/// the other one's in its place.
#[test]
fn of_two_torches_one_is_used() {
    for first in [true, false] {
        let mut t = Table::new(
            &[bear(), torch()],
            &[&["t_bear", "t_torch", "t_torch"], &["t_bear"]],
        );
        t.main(1);
        for id in ["t_bear", "t_torch", "t_torch"] {
            t.play(ME, id, vec![]);
        }
        let bear = t.on_table(ME, "t_bear").unwrap();
        let torches = t.all(ME, "t_torch");
        for &torch in &torches {
            equip(&mut t, torch, bear);
        }
        t.main(3);
        let all = t.offered(ME, bear);
        assert_eq!(all.len(), 2);
        t.drv.step(ME, all[usize::from(!first)].clone()).unwrap();
        t.drv
            .step(ME, Action::SelectTarget { target: at_them() })
            .unwrap();
        t.finish();
        assert_eq!(t.life(THEM), 18);
        let left = t.all(ME, "t_torch");
        assert_eq!(left, [torches[usize::from(first)]]);
        assert_eq!(t.attached_to(left[0]), Some(bear));
    }
}

/// CR 701.21a: nobody sacrifices what they don't control.
#[test]
fn a_torch_of_somebody_else_cannot_be_sacrificed() {
    let steal = card(
        "t_steal",
        "Test Steal",
        "{0}",
        "Sorcery",
        "Gain control of target creature.",
    );
    let mut t = Table::new(
        &[bear(), torch(), steal],
        &[&["t_bear", "t_torch"], &["t_steal"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_torch", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let torch = t.on_table(ME, "t_torch").unwrap();
    equip(&mut t, torch, bear);
    t.main(2);
    t.play(THEM, "t_steal", vec![object(bear)]);
    assert_eq!(t.on_table(THEM, "t_bear"), Some(bear));
    t.main(4);
    assert_eq!(t.attached_to(torch), Some(bear));
    let uses = |t: &Table| {
        let mut all = t.offered(THEM, bear);
        all.retain(|a| matches!(a, Action::BeginActivate { .. }));
        all.len()
    };
    assert_eq!(uses(&t), 0);
}

/// Without the card's name, nothing is about the card.
#[test]
fn this_creature_is_still_the_creature() {
    let altar = equipment(
        "t_altar",
        "Test Altar",
        "Equipped creature has \"{0}, Sacrifice this creature: You gain 4 life.\"",
    );
    let (mut t, bear, altar) = on_a_bear(&altar, &[]);
    t.activate(ME, bear, &[]);
    t.finish();
    assert_eq!(t.life(ME), 24);
    assert_eq!(t.on_table(ME, "t_bear"), None);
    assert_eq!(t.on_table(ME, "t_altar"), Some(altar));
}

/// The mana is made after the Equipment has gone for it.
#[test]
fn an_equipment_can_be_sacrificed_for_mana() {
    let lens = equipment(
        "t_lens",
        "Test Lens",
        "Equipped creature has \"{T}, Sacrifice Test Lens: Add {B}{B}.\"",
    );
    let (mut t, bear, _) = on_a_bear(&lens, &[]);
    let action = Action::TapMana {
        object: bear,
        ability_index: 0,
        preferred_color: None,
    };
    let offered = t.offered(ME, bear);
    let a = offered.iter().find(|a| matches!(a, Action::TapMana { .. }));
    t.drv.step(ME, a.cloned().unwrap_or(action)).unwrap();
    let pool: u32 = t
        .drv
        .session
        .state()
        .player(ME)
        .unwrap()
        .mana_pool
        .iter()
        .sum();
    assert_eq!(pool, 2);
    assert_eq!(t.on_table(ME, "t_lens"), None);
    assert_eq!(t.on_table(ME, "t_bear"), Some(bear));
}

/// One after the other in the same sentence.
#[test]
fn an_aura_moves_on() {
    let blight = card(
        "t_blight",
        "Test Blight",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nEnchanted creature has \"At the beginning of your end step, sacrifice this \
         creature and attach Test Blight to a creature you control.\"",
    );
    let other = creature("t_other", "Test Other", "3", "");
    let mut t = Table::new(
        &[bear(), blight, other],
        &[&["t_bear", "t_blight", "t_other"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_other", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let other = t.on_table(ME, "t_other").unwrap();
    t.play(ME, "t_blight", vec![object(bear)]);
    let blight = t.on_table(ME, "t_blight").unwrap();
    while t.on_table(ME, "t_bear").is_some() {
        if matches!(t.drv.decision(), DecisionState::DeclareAttackers) {
            t.drv.step(ME, Action::ConfirmAttackers).unwrap();
        } else {
            t.drv.pass_priority();
        }
    }
    t.finish();
    assert_eq!(t.attached_to(blight), Some(other));
}

/// A name that nothing came of, or that can't point back, is said.
#[test]
fn a_name_that_got_lost_is_not_automatic() {
    let says = |text: &str| automatic(&equipment("t_it", "Test It", text));
    assert!(!says(
        "Equipped creature has \"Whenever this creature attacks, you may sacrifice an artifact other than \
         Test It. When you do, this creature deals 1 damage to any target.\""
    ));
    assert!(!says(
        "Whenever a creature you control dies, create a 1/1 green Ooze creature token with \"This token's \
         power and toughness are each equal to the number of slime counters on Test It.\""
    ));
    // Given to itself, it's the same thing.
    let hero = creature(
        "t_hero",
        "Test Hero",
        "2",
        "{0}: Test Hero gains \"Whenever Test Hero attacks, you gain 2 life\" until end of turn.",
    );
    assert!(automatic(&hero));
    let named = creature(
        "t_rat",
        "Test Rat",
        "2",
        "Other creatures you control have \"{T}: Search your library for a card named Test Rat, reveal it, \
         put it into your hand, then shuffle.\"",
    );
    assert!(automatic(&named), "that's only a name");
}

/// CR 608.2h: "it" is the Aura all along, and it goes when its last counter does.
#[test]
fn a_punishment_ends_by_itself() {
    let aura = card(
        "t_punish",
        "Test Punishment",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nThis Aura enters with two task counters on it.\nEnchanted creature can't block. It loses \
         all abilities and has \"{T}: \
         Remove a task counter from Test Punishment. Then if it has no task counters on it, destroy Test \
         Punishment.\"",
    );
    let (mut t, bear, aura) = on_a_bear(&aura, &[]);
    t.activate(ME, bear, &[]);
    t.finish();
    assert_eq!(counters(&t, aura, "task"), 1);
    t.main(5);
    t.activate(ME, bear, &[]);
    t.finish();
    assert_eq!(t.on_table(ME, "t_punish"), None);
    assert_eq!(t.on_table(ME, "t_bear"), Some(bear));
}

/// Whoever attacks fights the one that gives it.
#[test]
fn it_can_fight_what_gives_it() {
    let giant = creature(
        "t_giant",
        "Test Giant",
        "8",
        "Other creatures have \"Whenever this creature attacks, you may have it fight Test Giant.\"",
    );
    let mut t = Table::new(&[bear(), giant], &[&["t_bear", "t_giant"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_giant", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let giant = t.on_table(ME, "t_giant").unwrap();
    t.main(3);
    t.attack(&[bear]);
    while t.on_table(ME, "t_bear").is_some() {
        let who = t.drv.session.current_actor().unwrap();
        if matches!(t.drv.decision(), DecisionState::Priority) {
            assert!(!t.drv.session.state().stack().is_empty(), "nobody fought");
            t.drv.pass_priority();
        } else {
            let legal = t.drv.session.legal_actions(who);
            let yes = ChoiceAnswer::YesNo { value: true };
            let yes = |a: &&Action| matches!(a, Action::Answer { answer, .. } if *answer == yes);
            let a = legal.iter().find(yes).expect("a yes").clone();
            t.drv.step(who, a).unwrap();
        }
    }
    let state = t.drv.session.state();
    assert_eq!(state.object(giant).unwrap().damage_marked, 2);
}

/// CR 608.2h: what was on it counts as it last was, when it's gone to pay for the ability.
#[test]
fn counters_on_what_is_gone_still_count() {
    let jar = equipment(
        "t_jar",
        "Test Jar",
        "This Equipment enters with three charge counters on it.\nEquipped creature has \"{T}, Sacrifice Test \
         Jar: This creature deals X damage to any target, where X is the number of charge counters on Test \
         Jar.\"",
    );
    let (mut t, bear, jar) = on_a_bear(&jar, &[]);
    assert_eq!(counters(&t, jar, "charge"), 3);
    t.activate(ME, bear, &[at_them()]);
    t.finish();
    assert_eq!((t.on_table(ME, "t_jar"), t.life(THEM)), (None, 17));
}

/// CR 113.7a: neither the torch nor the creature has to be there anymore.
#[test]
fn a_torch_that_was_thrown_hits_without_the_creature() {
    let (mut t, bear, _) = on_a_bear(&torch(), &[kill()]);
    t.activate(ME, bear, &[at_them()]);
    t.cast(ME, "t_kill", vec![object(bear)]);
    t.finish();
    assert_eq!(t.on_table(ME, "t_bear"), None);
    assert_eq!(t.life(THEM), 18);
}

/// The same for a trigger, when somebody destroys the Aura in response.
#[test]
fn a_trigger_counts_what_was_on_a_destroyed_aura() {
    let aura = card(
        "t_scroll",
        "Test Scroll",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nThis Aura enters with three study counters on it.\nEnchanted creature has \
         \"Whenever this creature attacks, you gain X life, where X is the number of study counters on Test \
         Scroll.\"",
    );
    let (mut t, bear, aura) = on_a_bear(&aura, &[shatter()]);
    t.attack(&[bear]);
    assert!(!t.drv.session.state().stack().is_empty());
    t.cast(ME, "t_shatter", vec![object(aura)]);
    while !t.drv.session.state().stack().is_empty() {
        t.drv.pass_priority();
    }
    assert_eq!(t.on_table(ME, "t_scroll"), None);
    assert_eq!(t.life(ME), 23);
}

/// CR 701.21a: what you took is yours to sacrifice, and what somebody else has isn't, also when your
/// Aura is on it.
#[test]
fn only_what_you_control_pays() {
    let cards = [
        bear(),
        card(
            "t_steal",
            "Test Steal",
            "{0}",
            "Sorcery",
            "Gain control of target creature until end of turn.",
        ),
        card(
            "t_altar",
            "Test Altar",
            "{0}",
            "Artifact",
            "Sacrifice a creature: You gain 1 life.",
        ),
        card(
            "t_vow",
            "Test Vow",
            "{0}",
            "Enchantment — Aura",
            "Enchant creature\nSacrifice enchanted creature: Creatures you control get +2/+0 until end of turn.",
        ),
    ];
    let mine = ["t_steal", "t_altar", "t_vow"];
    let mut t = Table::new(&cards, &[&mine, &["t_bear"]]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    let bear = t.on_table(THEM, "t_bear").unwrap();
    t.main(3);
    t.play(ME, "t_altar", vec![]);
    t.play(ME, "t_vow", vec![object(bear)]);
    let altar = t.on_table(ME, "t_altar").unwrap();
    let vow = t.on_table(ME, "t_vow").unwrap();
    assert!(t.offered(ME, altar).is_empty());
    assert!(t.offered(ME, vow).is_empty());
    t.play(ME, "t_steal", vec![object(bear)]);
    assert_eq!(t.offered(ME, vow).len(), 1);
    t.activate(ME, altar, &[]);
    t.finish();
    assert_eq!(t.life(ME), 21);
    assert!(t.in_graveyard(THEM, "t_bear").is_some());
}

/// The table of quoted abilities took "counters on Zorbow" for a creature type, and it was offered.
#[test]
fn a_name_is_no_creature_type() {
    let bow = equipment(
        "t_bow",
        "Zorbow",
        "Equipped creature has \"{T}: Put an aim counter on Zorbow.\" and \"{T}, Remove all aim \
         counters from Zorbow: This creature deals damage to any target equal to the number of aim \
         counters removed this way.\"",
    );
    assert!(automatic(&bow));
    let t = Table::new(&[bow, bear()], &[&["t_bow"], &["t_bear"]]);
    assert_eq!(t.db.subtype_id("Zorbow"), None);
}
