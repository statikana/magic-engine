//! Cards that were read right and played wrong, found with other people's tests of the real ones:
//! mana of any color, tokens that are copies, split cards, Rooms, and who sacrifices what.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::{RawCardInput, RawFaceInput};
use magic_engine::{Action, ChoiceAnswer, ObjectId, PlayerId, TargetRef};
use magic_ir::GamePhase;
use table::*;

fn sorcery(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Sorcery", text)
}

fn enchantment(id: &str, text: &str) -> RawCardInput {
    card(id, &format!("Test {id}"), "{0}", "Enchantment", text)
}

fn pool(t: &Table, who: PlayerId) -> [u32; 6] {
    t.drv.session.state().player(who).unwrap().mana_pool
}

fn counters(t: &Table, id: ObjectId, kind: &str) -> u32 {
    let state = t.drv.session.state();
    state.counter_count(id, state.db().counter_id(kind).unwrap())
}

/// Two halves on one card.
fn split(id: &str, type_line: &str, left: (&str, &str), right: (&str, &str)) -> RawCardInput {
    let half = |(name, text): (&str, &str)| RawFaceInput {
        name: name.into(),
        mana_cost: "{0}".into(),
        type_line: type_line.into(),
        oracle_text: text.into(),
        ..Default::default()
    };
    let mut c = card(
        id,
        &format!("{} // {}", left.0, right.0),
        "{0}",
        type_line,
        "",
    );
    c.layout = Some("split".into());
    c.faces = vec![half(left), half(right)];
    c
}

/// CR 106.1b, 605.3b: whoever gets mana of any color says which, also when a spell makes it or an
/// Aura adds it. It was always white, and "in any combination" was all of one color.
#[test]
fn mana_of_any_color_is_asked_for() {
    let cards = [
        sorcery("t_morph", "Add two mana in any combination of colors."),
        card(
            "t_mixer",
            "Test Mixer",
            "{0}",
            "Artifact",
            "{T}: Add three mana in any combination of {R} and/or {G}.",
        ),
        card("t_land", "Test Land", "", "Land", "{T}: Add {C}."),
        card(
            "t_fertile",
            "Test Fertile",
            "{0}",
            "Enchantment — Aura",
            "Enchant land\nWhenever enchanted land is tapped for mana, its controller adds an \
             additional one mana of any color.",
        ),
    ];
    let hand = ["t_morph", "t_mixer", "t_land", "t_fertile"];
    let mut t = Table::new(&cards, &[&hand, &["t_morph"]]);
    t.main(1);
    t.play(ME, "t_morph", vec![]);
    t.say(ChoiceAnswer::PickMode { index: 1 });
    t.say(ChoiceAnswer::PickMode { index: 3 });
    assert_eq!(pool(&t, ME), [0, 1, 0, 1, 0, 0]);

    t.play(ME, "t_mixer", vec![]);
    let tap = |t: &mut Table, object| {
        let action = Action::TapMana {
            object,
            ability_index: 0,
            preferred_color: None,
        };
        t.drv.step(ME, action).unwrap();
    };
    let mixer = t.on_table(ME, "t_mixer").unwrap();
    tap(&mut t, mixer);
    for index in [0, 1, 1] {
        t.say(ChoiceAnswer::PickMode { index });
    }
    assert_eq!(pool(&t, ME), [0, 1, 0, 2, 2, 0]);

    let land = t.in_hand(ME, "t_land");
    let action = Action::PlayLand {
        object: land,
        from_zone: magic_ir::Zone::Hand,
        face_index: 0,
    };
    t.drv.step(ME, action).unwrap();
    let land = t.on_table(ME, "t_land").unwrap();
    t.play(ME, "t_fertile", vec![object(land)]);
    tap(&mut t, land);
    t.say(ChoiceAnswer::PickMode { index: 2 });
    assert_eq!(pool(&t, ME), [0, 1, 1, 2, 2, 1]);
}

/// CR 707.2, 614: a token that's a copy is created like any other.
#[test]
fn copies_are_doubled_too() {
    let cards = [
        bear(),
        enchantment(
            "t_double",
            "If one or more tokens would be created under your control, twice that many of those \
             tokens are created instead.",
        ),
        sorcery(
            "t_twin",
            "Create a token that's a copy of target creature you control.",
        ),
    ];
    let mut t = Table::new(&cards, &[&["t_bear", "t_double", "t_twin"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_double", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_twin", vec![object(bear)]);
    assert_eq!(t.tokens(ME), 2);
}

/// CR 702.102: both halves happen, each to its own target. Nothing did.
#[test]
fn a_fused_spell_does_both() {
    let hurt = |n| {
        let text = format!("This spell deals {n} damage to target player.\nFuse");
        text.leak() as &str
    };
    let cards = [split(
        "t_split",
        "Sorcery",
        ("Hurt", hurt(1)),
        ("Harm", hurt(2)),
    )];
    let mut t = Table::new(&cards, &[&["t_split"], &["t_split"]]);
    t.main(1);
    let it = t.in_hand(ME, "t_split");
    let ways = t.offered(ME, it);
    assert_eq!(ways.len(), 3);
    t.drv.step(ME, ways[2].clone()).unwrap();
    for id in [THEM, ME] {
        let target = TargetRef::Player { id };
        t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    }
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (18, 19));
}

/// CR 709.5: casting a half unlocks that door.
#[test]
fn a_door_opens_as_the_room_enters() {
    let room = split(
        "t_room",
        "Enchantment — Room",
        ("Front", "When you unlock this door, you gain 1 life."),
        ("Back", "When you unlock this door, you gain 2 life."),
    );
    let mut t = Table::new(&[room], &[&["t_room"], &["t_room"]]);
    t.main(1);
    let it = t.in_hand(ME, "t_room");
    let ways = t.offered(ME, it);
    t.drv.step(ME, ways[1].clone()).unwrap();
    t.finish();
    assert_eq!(t.life(ME), 22);
}

/// CR 122.1d: whatever untaps it, the counter goes instead. CR 701.21a: only what's yours can be
/// sacrificed.
#[test]
fn stunned_and_given_away() {
    let cards = [
        bear(),
        sorcery(
            "t_stun",
            "Tap target creature and put a stun counter on it.",
        ),
        sorcery("t_wake", "Untap target creature."),
        sorcery(
            "t_give",
            "Target opponent gains control of target creature you control.",
        ),
        creature(
            "t_brief",
            "Test Brief",
            "2",
            "When Test Brief enters, sacrifice it at the beginning of the next end step.",
        ),
    ];
    let hand = ["t_bear", "t_stun", "t_wake", "t_give", "t_brief", "t_brief"];
    let mut t = Table::new(&cards, &[&hand, &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    let it = t.on_table(ME, "t_bear").unwrap();
    t.play(ME, "t_stun", vec![object(it)]);
    t.play(ME, "t_wake", vec![object(it)]);
    assert!(t.tapped(it));
    assert_eq!(counters(&t, it, "stun"), 0);

    t.play(ME, "t_brief", vec![]);
    t.play(ME, "t_brief", vec![]);
    let away = t.on_table(ME, "t_brief").unwrap();
    let them = TargetRef::Player { id: THEM };
    t.play(ME, "t_give", vec![them, object(away)]);
    t.main(2);
    assert_eq!(t.count(ME, "t_brief"), 0, "mine is gone");
    assert_eq!(
        t.count(THEM, "t_brief"),
        1,
        "theirs isn't mine to sacrifice"
    );
}

/// CR 704.5s: its controller sacrifices a Saga that's told to the end.
#[test]
fn a_saga_is_sacrificed() {
    let cards = [
        card(
            "t_saga",
            "Test Saga",
            "{0}",
            "Enchantment — Saga",
            "I — You gain 1 life.",
        ),
        enchantment(
            "t_moved",
            "Whenever you sacrifice an enchantment, you gain 5 life.",
        ),
    ];
    let mut t = Table::new(&cards, &[&["t_moved", "t_saga"], &["t_saga"]]);
    t.main(1);
    t.play(ME, "t_moved", vec![]);
    t.play(ME, "t_saga", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 26);
}

/// Each player's own: what they search, and as many as they discarded.
#[test]
fn each_player_does_their_own() {
    let cards = [
        card("t_forest", "Forest", "", "Basic Land — Forest", ""),
        sorcery(
            "t_harvest",
            "Each player searches their library for a basic land card, puts it onto the \
             battlefield, then shuffles.",
        ),
        sorcery(
            "t_flux",
            "Each player discards any number of cards, then draws that many cards.",
        ),
    ];
    let hands: [&[&str]; 2] = [&["t_harvest", "t_flux"], &["t_forest"]];
    let mut t = Table::new(&cards, &hands);
    t.main(1);
    t.play(ME, "t_flux", vec![]);
    let (mine, theirs) = (t.hand(ME), t.hand(THEM));
    t.pick();
    t.say(ChoiceAnswer::DonePicking);
    t.say(ChoiceAnswer::DonePicking);
    assert_eq!((t.hand(ME), t.hand(THEM)), (mine, theirs));
}

/// CR 701.67: with mana, or by tapping artifacts and creatures. It couldn't be paid at all.
#[test]
fn waterbending_can_be_paid() {
    let cards = [
        creature(
            "t_bender",
            "Test Bender",
            "2",
            "Waterbend {2}: You gain 1 life.",
        ),
        bear(),
        mana(),
    ];
    // With mana.
    let mut t = Table::new(&cards, &[&["t_bender", "t_mana"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bender", vec![]);
    let bender = t.on_table(ME, "t_bender").unwrap();
    assert!(
        t.offered(ME, bender).is_empty(),
        "there's only itself to tap"
    );
    t.mana(ME);
    t.activate(ME, bender, &[]);
    t.drv.step(ME, Action::AutoPayMana).unwrap();
    t.settle();
    assert_eq!(t.life(ME), 21);

    // With itself and a bear, both of them new.
    let mut t = Table::new(&cards, &[&["t_bender", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bender", vec![]);
    t.play(ME, "t_bear", vec![]);
    let bender = t.on_table(ME, "t_bender").unwrap();
    let bear = t.on_table(ME, "t_bear").unwrap();
    t.activate(ME, bender, &[]);
    for object in [bender, bear] {
        let aid_kind = magic_engine::CostAidKind::Waterbend;
        let help = Action::SelectCostAid { aid_kind, object };
        t.drv.step(ME, help).unwrap();
    }
    t.finish();
    assert_eq!(t.life(ME), 21);
    assert!(t.tapped(bender) && t.tapped(bear));
}

/// "Until your next turn" is over when that turn begins.
#[test]
fn it_ends_as_my_turn_begins() {
    let cards = [
        enchantment("t_idle", ""),
        sorcery(
            "t_watch",
            "Until your next turn, whenever a creature enters, you gain 1 life.",
        ),
        bear(),
    ];
    let mut t = Table::new(&cards, &[&["t_watch", "t_bear"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_watch", vec![]);
    t.main(2);
    t.play(THEM, "t_bear", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 21);
    t.drv.advance_to(3, GamePhase::Main1, 64);
    t.play(ME, "t_bear", vec![]);
    t.finish();
    assert_eq!(t.life(ME), 21);
}

/// CR 608.2h: what's dealt damage may be dead when the ability resolves, and the Equipment on nothing.
/// It's still that creature that deals as much.
#[test]
fn it_hits_back_after_it_died() {
    let cards = [
        bear(),
        card(
            "t_steel",
            "Test Steel",
            "{0}",
            "Artifact — Equipment",
            "Whenever equipped creature is dealt damage, it deals that much damage to any target.\n\
             Equip {0}",
        ),
        sorcery("t_zap", "This spell deals 3 damage to target creature."),
    ];
    let mut t = Table::new(&cards, &[&["t_bear", "t_steel", "t_zap"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_steel", vec![]);
    let bear = t.on_table(ME, "t_bear").unwrap();
    let steel = t.on_table(ME, "t_steel").unwrap();
    t.activate(ME, steel, &[object(bear)]);
    t.settle();
    assert_eq!(t.attached_to(steel), Some(bear));
    t.play(ME, "t_zap", vec![object(bear)]);
    assert_eq!(t.on_table(ME, "t_bear"), None);
    let target = TargetRef::Player { id: THEM };
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    t.finish();
    assert_eq!(t.life(THEM), 17);
}

/// "Counter that spell unless its controller discards a card" is about the spell's controller.
#[test]
fn whoever_aims_at_it_pays() {
    let cards = [
        creature(
            "t_smasher",
            "Test Smasher",
            "2",
            "Whenever Test Smasher becomes the target of a spell an opponent controls, counter \
             that spell unless its controller discards a card.",
        ),
        card(
            "t_shot",
            "Test Shot",
            "{0}",
            "Instant",
            "Destroy target creature.",
        ),
    ];
    for pays in [true, false] {
        let mut t = Table::new(&cards, &[&["t_smasher"], &["t_shot"]]);
        t.main(1);
        t.play(ME, "t_smasher", vec![]);
        let it = t.on_table(ME, "t_smasher").unwrap();
        t.main(2);
        let before = t.hand(THEM);
        t.play(THEM, "t_shot", vec![object(it)]);
        assert_eq!(t.drv.session.current_actor(), Some(THEM));
        t.say(ChoiceAnswer::YesNo { value: pays });
        t.finish();
        assert_eq!(t.count(ME, "t_smasher"), usize::from(!pays));
        assert_eq!(t.hand(THEM), before - 1 - usize::from(pays));
    }
}

/// "Its toughness" is the sacrificed creature's, not the spell's.
#[test]
fn as_tough_as_what_was_sacrificed() {
    let cards = [
        creature("t_wall", "Test Wall", "5", ""),
        sorcery(
            "t_fall",
            "As an additional cost to cast this spell, sacrifice a creature.\nYou draw cards \
             equal to the sacrificed creature's power, then you gain life equal to its toughness.",
        ),
    ];
    let mut t = Table::new(&cards, &[&["t_wall", "t_fall"], &["t_wall"]]);
    t.main(1);
    t.play(ME, "t_wall", vec![]);
    let wall = t.on_table(ME, "t_wall").unwrap();
    t.cast_and_pay(ME, "t_fall", object(wall));
    t.finish();
    assert_eq!(t.count(ME, "t_wall"), 0);
    assert_eq!(t.life(ME), 25);
}

/// CR 702.51: convoke that something else gives to a spell pays for it just the same.
#[test]
fn convoke_that_another_card_gives() {
    let cards = [
        creature(
            "t_chief",
            "Test Chief",
            "1",
            "Artifact spells you cast have convoke.",
        ),
        card("t_thing", "Test Thing", "{1}", "Artifact", ""),
    ];
    let mut t = Table::new(&cards, &[&["t_chief", "t_thing"], &["t_thing"]]);
    t.main(1);
    let thing = t.in_hand(ME, "t_thing");
    assert!(t.offered(ME, thing).is_empty(), "there's no mana");
    t.play(ME, "t_chief", vec![]);
    let chief = t.on_table(ME, "t_chief").unwrap();
    let ways = t.offered(ME, thing);
    t.drv.step(ME, ways[0].clone()).unwrap();
    let aid_kind = magic_engine::CostAidKind::Convoke;
    let object = chief;
    let help = Action::SelectCostAid { aid_kind, object };
    t.drv.step(ME, help).unwrap();
    t.finish();
    assert_eq!(t.count(ME, "t_thing"), 1);
    assert!(t.tapped(chief));
}

/// "A counter" is about each of them, "one or more counters" about all that are put on it at once.
#[test]
fn a_trigger_for_each_counter() {
    for (text, gained) in [
        (
            "Whenever a +1/+1 counter is put on this creature, you gain 1 life.",
            3,
        ),
        (
            "Whenever one or more +1/+1 counters are put on this creature, you gain 1 life.",
            1,
        ),
    ] {
        let it = creature("t_it", "Test It", "1", text);
        let more = card(
            "t_more",
            "Test More",
            "{0}",
            "Sorcery",
            "Put three +1/+1 counters on target creature.",
        );
        let mut t = Table::new(&[bear(), it, more], &[&["t_it", "t_more"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        t.play(ME, "t_more", vec![object(it)]);
        t.finish();
        assert_eq!(t.life(ME), 20 + gained);
    }
}

/// "Instead that player skips that draw and you draw a card."
#[test]
fn stolen_draws_are_drawn() {
    let thief = creature(
        "t_thief",
        "Test Thief",
        "3",
        "If an opponent would draw a card except the first one they draw in each of their draw steps, instead that player skips that draw and you draw a card.",
    );
    let all = card(
        "t_all",
        "Test All",
        "{0}",
        "Sorcery",
        "Each player draws two cards.",
    );
    let mut t = Table::new(&[bear(), thief, all], &[&["t_thief", "t_all"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_thief", vec![]);
    let (mine, theirs) = (t.hand(ME), t.hand(THEM));
    t.play(ME, "t_all", vec![]);
    t.finish();
    assert_eq!(t.hand(ME), mine - 1 + 4);
    assert_eq!(t.hand(THEM), theirs);
}

/// CR 107.4e: {2/W} is paid with one white or with two of anything, and an artifact is one of those.
#[test]
fn half_generic_mana_is_paid_by_tapping() {
    for (keyword, helper) in [("Improvise", "t_rock"), ("Convoke", "t_bear")] {
        let it = card("t_it", "Test It", "{2/W}", "Artifact", keyword);
        let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "");
        let mut t = Table::new(
            &[it, rock, bear()],
            &[&["t_it", "t_rock", "t_bear", helper], &["t_bear"]],
        );
        t.main(1);
        let it = t.in_hand(ME, "t_it");
        t.play(ME, helper, vec![]);
        assert!(t.offered(ME, it).is_empty(), "{keyword}: one isn't enough");
        t.play(ME, helper, vec![]);
        let begin = t.offered(ME, it).pop().expect(keyword);
        t.drv.step(ME, begin).unwrap();
        t.finish();
        assert_eq!(t.count(ME, "t_it"), 1, "{keyword}");
        assert!(t.all(ME, helper).iter().all(|&id| t.tapped(id)));
    }
}

#[test]
fn a_staff_counts_when_who_held_it_dies() {
    let staff = card(
        "t_staff",
        "Test Staff",
        "{0}",
        "Artifact — Equipment",
        "If a triggered ability of equipped creature triggers, that ability triggers an additional time.\nEquip {0}",
    );
    let it = creature(
        "t_it",
        "Test It",
        "2",
        "When Test It dies, you gain 1 life.",
    );
    let mut t = Table::new(
        &[staff, it, kill(), bear()],
        &[&["t_staff", "t_it", "t_kill"], &["t_bear"]],
    );
    t.main(1);
    t.play(ME, "t_staff", vec![]);
    t.play(ME, "t_it", vec![]);
    let it = t.on_table(ME, "t_it").unwrap();
    let staff = t.on_table(ME, "t_staff").unwrap();
    t.activate(ME, staff, &[object(it)]);
    t.finish();
    t.play(ME, "t_kill", vec![object(it)]);
    t.finish();
    assert_eq!(t.life(ME), 22);
}
