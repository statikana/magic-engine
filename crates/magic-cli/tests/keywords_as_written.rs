//! Keywords, played. The compiler once called a card with Cycling or Prowess automatic while the
//! engine had never heard of either.

#[path = "table/mod.rs"]
mod table;

use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use magic_ir::GamePhase;
use table::*;

/// My 2/2 with this text, on the table and able to attack on turn 3, theirs next to it.
fn with(text: &str, more: &[magic_compiler::RawCardInput], hand: &[&str]) -> (Table, ObjectId) {
    let mut cards = vec![
        bear(),
        kill(),
        mana(),
        creature("t_it", "Test It", "2", text),
    ];
    cards.extend_from_slice(more);
    let mut mine = vec!["t_it", "t_mana"];
    mine.extend(hand);
    let mut t = Table::new(&cards, &[&mine, &["t_bear", "t_bear", "t_kill"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.main(3);
    let it = t.on_table(ME, "t_it").expect("it stays on the table");
    (t, it)
}

fn spell() -> magic_compiler::RawCardInput {
    card(
        "t_spell",
        "Test Spell",
        "{0}",
        "Sorcery",
        "You gain 1 life.",
    )
}

#[test]
fn prowess() {
    let (mut t, it) = with("Prowess", &[spell()], &["t_spell"]);
    t.play(ME, "t_spell", vec![]);
    assert_eq!(t.size(it), (3, 3));
    t.main(4);
    assert_eq!(t.size(it), (2, 2));
}

#[test]
fn exalted_battle_cry_and_bushido() {
    let (mut t, it) = with("Exalted", &[], &[]);
    t.attack(&[it]);
    t.settle();
    assert_eq!(t.size(it), (3, 3));

    let (mut t, it) = with("Battle cry", &[], &["t_bear"]);
    t.play(ME, "t_bear", vec![]);
    t.main(5);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.attack(&[it, bear]);
    t.settle();
    assert_eq!((t.size(it), t.size(bear)), ((2, 2), (3, 2)));

    let (mut t, it) = with("Bushido 2", &[], &[]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.attack(&[it]);
    t.block(&[(theirs, it)]);
    t.settle();
    assert_eq!(t.size(it), (4, 4));
}

#[test]
fn annihilator_and_afflict() {
    let (mut t, it) = with("Annihilator 1", &[], &[]);
    t.attack(&[it]);
    t.settle();
    assert_eq!(t.count(THEM, "t_bear"), 0);

    let (mut t, it) = with("Afflict 3", &[], &[]);
    let theirs = t.on_table(THEM, "t_bear").unwrap();
    t.attack(&[it]);
    t.block(&[(theirs, it)]);
    let before = t.life(THEM);
    t.settle();
    assert_eq!(t.life(THEM), before - 3);
}

#[test]
fn persist_and_undying_come_back_once() {
    for (keyword, back) in [("Persist", (1, 1)), ("Undying", (3, 3))] {
        let (mut t, it) = with(keyword, &[], &["t_kill", "t_kill"]);
        t.play(ME, "t_kill", vec![object(it)]);
        let again = t.on_table(ME, "t_it").expect(keyword);
        assert_eq!(t.size(again), back, "{keyword}");
        t.play(ME, "t_kill", vec![object(again)]);
        assert!(t.on_table(ME, "t_it").is_none(), "{keyword} only once");
    }
}

#[test]
fn modular_and_graft_have_their_counters() {
    let golem = || {
        let mut c = creature("t_golem", "Test Golem", "0", "Modular 2");
        c.type_line = "Artifact Creature — Golem".into();
        c
    };
    let (mut t, _) = with("", &[golem()], &["t_golem", "t_golem", "t_kill"]);
    t.play(ME, "t_golem", vec![]);
    let first = t
        .on_table(ME, "t_golem")
        .expect("a 0/0 with counters lives");
    assert_eq!(t.size(first), (2, 2));
    t.play(ME, "t_golem", vec![]);
    let second = t
        .all(ME, "t_golem")
        .into_iter()
        .find(|&g| g != first)
        .unwrap();
    t.cast(ME, "t_kill", vec![object(first)]);
    t.finish();
    assert_eq!(t.size(second), (4, 4), "the counters move on");

    let graft = creature("t_graft", "Test Graft", "0", "Graft 2");
    let (mut t, _) = with("", &[graft], &["t_graft", "t_bear"]);
    t.play(ME, "t_graft", vec![]);
    let graft = t
        .on_table(ME, "t_graft")
        .expect("a 0/0 with counters lives");
    t.cast(ME, "t_bear", vec![]);
    t.finish();
    let bear = t.on_table(ME, "t_bear").unwrap();
    assert_eq!((t.size(graft), t.size(bear)), ((1, 1), (3, 3)));
}

#[test]
fn evolve_only_for_something_bigger() {
    let big = creature("t_big", "Test Big", "5", "");
    let (mut t, it) = with("Evolve", &[big], &["t_bear", "t_big"]);
    t.play(ME, "t_bear", vec![]);
    assert_eq!(t.size(it), (2, 2));
    t.play(ME, "t_big", vec![]);
    assert_eq!(t.size(it), (3, 3));
}

#[test]
fn toxic_and_ingest() {
    let (mut t, it) = with("Toxic 2", &[], &[]);
    t.attack(&[it]);
    t.main(4);
    assert_eq!(t.drv.session.state().player(THEM).unwrap().poison, 2);

    let (mut t, it) = with("Ingest", &[], &[]);
    t.attack(&[it]);
    t.main(4);
    assert_eq!(t.drv.session.state().player(THEM).unwrap().exile.len(), 1);
}

#[test]
fn training_and_mentor() {
    let big = creature("t_big", "Test Big", "5", "");
    let (mut t, it) = with("Training", &[big], &["t_big"]);
    t.attack(&[it]);
    t.settle();
    assert_eq!(t.size(it), (2, 2), "nobody stronger with it");
    t.main(5);
    t.play(ME, "t_big", vec![]);
    t.main(7);
    let big = t.on_table(ME, "t_big").unwrap();
    t.attack(&[it, big]);
    t.settle();
    assert_eq!(t.size(it), (3, 3));

    let small = creature("t_small", "Test Small", "1", "");
    let (mut t, it) = with("Mentor", &[small], &["t_small"]);
    t.play(ME, "t_small", vec![]);
    t.main(5);
    let small = t.on_table(ME, "t_small").unwrap();
    t.attack(&[it, small]);
    t.finish();
    assert_eq!(t.size(small), (2, 2));
}

#[test]
fn cycling_draws_and_counts_as_cycled() {
    let cycler = creature("t_cycler", "Test Cycler", "2", "Cycling {2}");
    let watcher = card(
        "t_watch",
        "Test Watch",
        "{0}",
        "Enchantment",
        "Whenever you cycle a card, you gain 1 life.",
    );
    let (mut t, _) = with("", &[cycler, watcher], &["t_cycler", "t_watch"]);
    t.play(ME, "t_watch", vec![]);
    t.mana(ME);
    let it = t.in_hand(ME, "t_cycler");
    let (hand, life) = (t.hand(ME), t.life(ME));
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(t.hand(ME), hand, "one away, one drawn");
    assert!(t.in_graveyard(ME, "t_cycler").is_some());
    assert_eq!(t.life(ME), life + 1);
}

#[test]
fn typecycling_finds_its_kind() {
    let cycler = creature("t_cycler", "Test Cycler", "2", "Bearcycling {1}");
    let (mut t, _) = with("", &[cycler], &["t_cycler"]);
    t.mana(ME);
    let it = t.in_hand(ME, "t_cycler");
    let hand = t.hand(ME);
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!(t.hand(ME), hand);
    assert!(t.in_graveyard(ME, "t_cycler").is_some());
}

#[test]
fn crewed_vehicles_attack() {
    let mut car = card("t_car", "Test Car", "{0}", "Artifact — Vehicle", "Crew 2");
    car.power = Some("4".into());
    car.toughness = Some("4".into());
    let (mut t, it) = with("", &[car], &["t_car"]);
    t.play(ME, "t_car", vec![]);
    t.main(5);
    let car = t.on_table(ME, "t_car").unwrap();
    t.activate(ME, car, &[]);
    t.finish();
    assert!(t.tapped(it));
    assert_eq!(t.size(car), (4, 4));
    let before = t.life(THEM);
    t.attack(&[car]);
    t.main(6);
    assert_eq!(t.life(THEM), before - 4);
}

#[test]
fn unearthed_creatures_are_exiled() {
    let (mut t, it) = with("Unearth {1}", &[], &["t_kill"]);
    t.play(ME, "t_kill", vec![object(it)]);
    t.mana(ME);
    let dead = t.in_graveyard(ME, "t_it").unwrap();
    t.activate(ME, dead, &[]);
    t.finish();
    let back = t.on_table(ME, "t_it").expect("back on the table");
    t.attack(&[back]);
    t.main(4);
    assert!(t.on_table(ME, "t_it").is_none());
    assert!(t.in_graveyard(ME, "t_it").is_none(), "exiled, not dead");
}

#[test]
fn embalm_scavenge_outlast_and_level_up() {
    let (mut t, it) = with("Embalm {1}", &[], &["t_kill"]);
    t.play(ME, "t_kill", vec![object(it)]);
    t.mana(ME);
    let dead = t.in_graveyard(ME, "t_it").unwrap();
    t.activate(ME, dead, &[]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_it").is_none());
    assert_eq!(t.tokens(ME), 1);

    let (mut t, it) = with("Scavenge {1}", &[], &["t_kill", "t_bear"]);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_kill", vec![object(it)]);
    t.mana(ME);
    let dead = t.in_graveyard(ME, "t_it").unwrap();
    t.activate(ME, dead, &[]);
    t.finish();
    let sizes = [ME, THEM].map(|p| t.on_table(p, "t_bear").map(|b| t.size(b)));
    assert!(sizes.contains(&Some((4, 4))), "{sizes:?}");

    let (mut t, it) = with("Outlast {1}", &[], &[]);
    t.mana(ME);
    t.activate(ME, it, &[]);
    t.finish();
    assert_eq!((t.size(it), t.tapped(it)), ((3, 3), true));
}

#[test]
fn echo_asks_once() {
    for paid in [false, true] {
        let hound = creature("t_hound", "Test Hound", "2", "Echo {0}");
        let (mut t, _) = with("", &[hound], &["t_hound"]);
        t.play(ME, "t_hound", vec![]);
        while !matches!(t.drv.decision(), DecisionState::Prompt { .. }) {
            pass(&mut t);
        }
        assert_eq!(t.drv.session.state().turn_number(), 5);
        let legal = t.drv.session.legal_actions(ME);
        let yes = |a: &&Action| matches!(a, Action::Answer { answer: ChoiceAnswer::YesNo { value }, .. } if *value == paid);
        let a = legal.iter().find(yes).unwrap().clone();
        t.drv.step(ME, a).unwrap();
        t.main(7);
        assert_eq!(t.on_table(ME, "t_hound").is_some(), paid);
    }
}

fn pass(t: &mut Table) {
    let who = t.drv.session.current_actor().unwrap();
    let a = match t.drv.decision() {
        DecisionState::DeclareAttackers => Action::ConfirmAttackers,
        DecisionState::DeclareBlockers => Action::ConfirmBlockers,
        _ => Action::PassPriority,
    };
    t.drv.step(who, a).unwrap();
}

#[test]
fn living_weapon_carries_itself() {
    let blade = card(
        "t_blade",
        "Test Blade",
        "{0}",
        "Artifact — Equipment",
        "Living weapon\nEquipped creature gets +2/+2.\nEquip {2}",
    );
    let (mut t, _) = with("", &[blade], &["t_blade"]);
    t.play(ME, "t_blade", vec![]);
    let blade = t.on_table(ME, "t_blade").unwrap();
    let germ = t.attached_to(blade).expect("on its Germ");
    assert_eq!(t.size(germ), (2, 2));
}

#[test]
fn afterlife_and_fabricate() {
    let (mut t, it) = with("Afterlife 2", &[], &["t_kill"]);
    t.play(ME, "t_kill", vec![object(it)]);
    assert_eq!(t.tokens(ME), 2);

    let maker = creature("t_maker", "Test Maker", "1", "Fabricate 1");
    let (mut t, _) = with("", &[maker], &["t_maker"]);
    t.cast(ME, "t_maker", vec![]);
    t.finish();
    let maker = t.on_table(ME, "t_maker").unwrap();
    assert_eq!(
        (t.size(maker), t.tokens(ME)),
        ((2, 2), 0),
        "said yes to the counter"
    );
}

#[test]
fn bloodthirst_wants_blood() {
    let thirsty = creature("t_thirsty", "Test Thirsty", "1", "Bloodthirst 2");
    let (mut t, it) = with("", std::slice::from_ref(&thirsty), &["t_thirsty"]);
    t.play(ME, "t_thirsty", vec![]);
    let calm = t.on_table(ME, "t_thirsty").unwrap();
    assert_eq!(t.size(calm), (1, 1));

    let _ = it;
    let (mut t, it) = with("", &[thirsty], &["t_thirsty"]);
    t.attack(&[it]);
    while t.drv.session.state().phase() != GamePhase::Main2 {
        match t.drv.decision() {
            DecisionState::DeclareBlockers => {
                t.drv.step(THEM, Action::ConfirmBlockers).unwrap();
            }
            _ => {
                t.drv.pass_priority();
            }
        }
    }
    t.play(ME, "t_thirsty", vec![]);
    let fed = t.on_table(ME, "t_thirsty").unwrap();
    assert_eq!(t.size(fed), (3, 3));
}

#[test]
fn stationing_taps_a_creature_for_counters() {
    let ship = card(
        "t_ship",
        "Test Ship",
        "{0}",
        "Artifact — Spacecraft",
        "Station",
    );
    let (mut t, it) = with("", &[ship], &["t_ship"]);
    t.play(ME, "t_ship", vec![]);
    let ship = t.on_table(ME, "t_ship").unwrap();
    t.activate(ME, ship, &[]);
    t.finish();
    assert!(t.tapped(it));
    let counters = t.drv.session.state().counters(ship).to_vec();
    assert_eq!(counters.iter().map(|c| c.1).collect::<Vec<_>>(), [2]);
}

#[test]
fn riot_and_unleash_ask() {
    for keyword in ["Riot", "Unleash"] {
        let one = creature("t_one", "Test One", "1", keyword);
        let (mut t, _) = with("", &[one], &["t_one"]);
        t.cast(ME, "t_one", vec![]);
        t.finish();
        let one = t.on_table(ME, "t_one").unwrap();
        assert_eq!(t.size(one), (2, 2), "{keyword}");
    }
}

#[test]
fn transmute_finds_the_same_mana_value() {
    let mut key = card(
        "t_key",
        "Test Key",
        "{2}",
        "Sorcery",
        "Draw a card.\nTransmute {1}",
    );
    key.colors = vec![];
    let two = card("t_two", "Test Two", "{2}", "Sorcery", "You gain 2 life.");
    let (mut t, _) = with("", &[key, two], &["t_key", "t_two"]);
    t.mana(ME);
    let (key, hand) = (t.in_hand(ME, "t_key"), t.hand(ME));
    t.activate(ME, key, &[]);
    t.finish();
    assert_eq!(t.hand(ME), hand);
    assert!(t.in_graveyard(ME, "t_key").is_some());
}

#[test]
fn evoked_creatures_go() {
    let elemental = creature(
        "t_elemental",
        "Test Elemental",
        "3",
        "When this creature enters, draw a card.\nEvoke {1}",
    );
    let (mut t, _) = with("", &[elemental], &["t_elemental"]);
    t.mana(ME);
    let (it, hand) = (t.in_hand(ME, "t_elemental"), t.hand(ME));
    let legal = t.drv.session.legal_actions(ME);
    let evoke = |a: &&Action| matches!(a, Action::BeginCast { object, option_id: 1.., .. } if *object == it);
    let evoke = legal.iter().find(evoke).expect("can be evoked").clone();
    t.drv.step(ME, evoke).unwrap();
    t.finish();
    assert_eq!(t.hand(ME), hand, "it drew");
    assert!(t.in_graveyard(ME, "t_elemental").is_some(), "and left");
}

#[test]
fn a_keyword_nobody_plays_is_not_called_automatic() {
    let storm = card(
        "t_storm",
        "Test Storm",
        "{0}",
        "Sorcery",
        "Draw a card.\nStorm",
    );
    let bundle = magic_compiler::compile_bundle(&[storm], vec![]).unwrap();
    assert!(!bundle.cards[0].fully_supported);
}

/// Creatures with these texts in hand, and this much black mana.
fn to_kick(text: &str, mana: usize) -> Table {
    let kicked = creature("t_kicked", "Test Kicker", "1", text);
    let one = card("t_one", "Test Ritual", "{0}", "Sorcery", "Add {B}.");
    let ones = vec!["t_one"; mana];
    let hand: Vec<&str> = std::iter::once("t_kicked").chain(ones).collect();
    let mut t = Table::new(&[bear(), kicked, one], &[&hand, &["t_bear"]]);
    t.main(1);
    for _ in 0..mana {
        t.play(ME, "t_one", vec![]);
    }
    t
}

fn ways_to_cast(t: &Table) -> usize {
    let of = t.in_hand(ME, "t_kicked");
    let ways = t.drv.session.legal_actions(ME);
    let cast = |a: &&Action| matches!(a, Action::BeginCast { object, .. } if *object == of);
    ways.iter().filter(cast).count()
}

#[test]
fn kicking_costs_mana() {
    let text = "Kicker {B}{B}\nWhen this creature enters, if it was kicked, you gain 5 life.";
    assert_eq!(ways_to_cast(&to_kick(text, 1)), 1, "that isn't enough");
    assert_eq!(ways_to_cast(&to_kick(text, 2)), 2);
}

/// Casts it the way that comes last, and pays.
fn kick(t: &mut Table, times: Option<i32>) {
    let object = t.in_hand(ME, "t_kicked");
    let mut ways = t.drv.session.legal_actions(ME).into_iter();
    let cast = |a: &Action| matches!(a, Action::BeginCast { object: o, .. } if *o == object);
    let way = ways.rfind(cast).unwrap();
    t.drv.step(ME, way).unwrap();
    if let Some(value) = times {
        t.say(ChoiceAnswer::PickNumber { value });
    }
    t.finish();
}

fn black_mana(t: &Table) -> usize {
    let pool = &t.drv.session.state().player(ME).unwrap().mana_pool;
    pool.iter().sum::<u32>() as usize
}

#[test]
fn a_multikicker_asks_how_often() {
    let text =
        "Multikicker {B}\nWhen this creature enters, you gain 5 life for each time it was kicked.";
    let mut t = to_kick(text, 3);
    let life = t.life(ME);
    kick(&mut t, Some(2));
    assert_eq!((t.life(ME), black_mana(&t)), (life + 10, 1));
}

#[test]
fn two_kickers_together() {
    let text = "Kicker {B} and/or {1}{B}\n\
        When this creature enters, if it was kicked with its {B} kicker, you gain 5 life.\n\
        When this creature enters, if it was kicked with its {1}{B} kicker, you gain 7 life.";
    assert_eq!(ways_to_cast(&to_kick(text, 1)), 2);
    assert_eq!(ways_to_cast(&to_kick(text, 2)), 3);
    let mut t = to_kick(text, 3);
    let life = t.life(ME);
    assert_eq!(ways_to_cast(&t), 4);
    kick(&mut t, None);
    assert_eq!((t.life(ME), black_mana(&t)), (life + 12, 0));
}

/// CR 702.177a: once, also in later turns. A mana ability too (CR 605.1a).
#[test]
fn exhaust_works_once() {
    let text = "Exhaust — {0}: You gain 5 life.\nExhaust — {T}: Add {B}{B}{B}.";
    let (mut t, it) = with(text, &[], &[]);
    let life = t.life(ME);
    assert_eq!(t.offered(ME, it).len(), 2);
    t.activate(ME, it, &[]);
    t.settle();
    assert_eq!(t.life(ME), life + 5);
    let left = t.offered(ME, it);
    assert!(matches!(left[..], [Action::TapMana { .. }]), "{left:?}");
    t.drv.step(ME, left[0].clone()).unwrap();
    assert!(t.drv.session.state().stack().is_empty());
    assert_eq!(black_mana(&t), 3);
    t.main(5);
    assert!(t.offered(ME, it).is_empty());
}

/// CR 702.142a: once it attacked, and once a turn.
#[test]
fn boast_after_attacking() {
    let (mut t, it) = with("Boast — {0}: You gain 5 life.", &[], &[]);
    let life = t.life(ME);
    assert!(t.offered(ME, it).is_empty());
    t.attack(&[it]);
    for _ in 0..2 {
        if let [_, ..] = t.offered(ME, it)[..] {
            t.activate(ME, it, &[]);
            t.settle();
        }
    }
    assert_eq!(t.life(ME), life + 5);
}

/// CR 701.47a: "If it isn't an Orc, it becomes an Orc in addition to its other types."
#[test]
fn an_army_becomes_what_is_amassed() {
    let make = |id: &str, text: &str| card(id, &format!("Test {id}"), "{0}", "Sorcery", text);
    let mut t = Table::new(
        &[
            bear(),
            // So there are such things.
            make("t_army", "Put a +1/+1 counter on each Army."),
            make("t_dead", "Amass Zombies 1."),
            make("t_orcs", "Amass Orcs 2."),
            make(
                "t_count",
                "You gain 1 life for each Orc you control. You gain 10 life for each Zombie you control.",
            ),
        ],
        &[&["t_dead", "t_orcs", "t_count"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_dead", vec![]);
    t.play(ME, "t_orcs", vec![]);
    let life = t.life(ME);
    t.play(ME, "t_count", vec![]);
    assert_eq!((t.tokens(ME), t.life(ME)), (1, life + 11));
}
