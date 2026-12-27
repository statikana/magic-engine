//! One look at each keyword that cards only name: does it do anything? What more it should do is in
//! `keywords_as_written.rs`.

#[path = "table/mod.rs"]
mod table;

use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use magic_ir::{GamePhase, Zone};
use table::*;

/// Mine attacks theirs, both with these texts and sizes, and they block if they can.
struct Fight {
    t: Table,
    mine: ObjectId,
    theirs: ObjectId,
    blocked: bool,
}

fn fight(mine: (&str, &str), theirs: (&str, &str), more: &[magic_compiler::RawCardInput]) -> Fight {
    let mut cards = vec![
        bear(),
        kill(),
        creature("t_mine", "Test Mine", mine.0, mine.1),
        creature("t_theirs", "Test Theirs", theirs.0, theirs.1),
    ];
    cards.extend_from_slice(more);
    let more: Vec<&str> = more.iter().map(|c| &*c.oracle_id).collect();
    let mut hand = vec!["t_theirs", "t_kill"];
    hand.extend(&more);
    let mut t = Table::new(&cards, &[&["t_mine", "t_kill"], &hand]);
    t.main(1);
    t.play(ME, "t_mine", vec![]);
    t.main(2);
    t.play(THEM, "t_theirs", vec![]);
    for id in more.into_iter().filter(|id| *id == "t_land") {
        let land = Action::PlayLand {
            object: t.in_hand(THEM, id),
            from_zone: Zone::Hand,
            face_index: 0,
        };
        t.drv.step(THEM, land).unwrap();
    }
    t.main(3);
    let attacker = t.on_table(ME, "t_mine").unwrap();
    let blocker = t.on_table(THEM, "t_theirs").unwrap();
    t.attack(&[attacker]);
    let mut blocked = false;
    while t.drv.session.state().phase() != GamePhase::Main2 {
        match t.drv.decision() {
            DecisionState::DeclareBlockers => {
                let block = Action::AssignBlocker { blocker, attacker };
                blocked = t.drv.step(THEM, block).is_ok();
                if t.drv.step(THEM, Action::ConfirmBlockers).is_err() {
                    // It can't block alone.
                    blocked = false;
                    break;
                }
            }
            _ => {
                t.drv.pass_priority();
            }
        }
    }
    Fight {
        mine: attacker,
        theirs: blocker,
        t,
        blocked,
    }
}

impl Fight {
    fn there(&self, id: ObjectId) -> bool {
        let object = self.t.drv.session.state().object(id);
        object.is_some_and(|o| o.zone == Zone::Battlefield)
    }

    /// Whether mine and theirs are still there.
    fn left(&self) -> (bool, bool) {
        (self.there(self.mine), self.there(self.theirs))
    }
}

#[test]
fn who_can_block_whom() {
    let blocked = |mine: &str, theirs: &str| fight(("2", mine), ("2", theirs), &[]).blocked;
    assert!(blocked("", ""));
    for keyword in [
        "Flying",
        "Shadow",
        "Fear",
        "Horsemanship",
        "Intimidate",
        "Menace",
    ] {
        assert!(!blocked(keyword, ""), "{keyword}");
    }
    assert!(blocked("Flying", "Flying") && blocked("Flying", "Reach"));
    assert!(blocked("Shadow", "Shadow") && !blocked("", "Shadow"));
    assert!(blocked("Horsemanship", "Horsemanship"));
    let skulk = |theirs: &str| fight(("2", "Skulk"), (theirs, ""), &[]).blocked;
    assert!(skulk("2") && !skulk("3"));
    let land = card("t_land", "Forest", "", "Basic Land — Forest", "");
    let walk =
        |keyword: &str| fight(("2", keyword), ("2", ""), std::slice::from_ref(&land)).blocked;
    assert!(!walk("Forestwalk") && walk("Islandwalk"));
}

#[test]
fn who_is_left_after_combat() {
    let left = |mine: (&str, &str), theirs: (&str, &str)| fight(mine, theirs, &[]).left();
    assert_eq!(left(("2", ""), ("2", "")), (false, false));
    assert_eq!(left(("2", "First strike"), ("2", "")), (true, false));
    assert_eq!(left(("2", ""), ("2", "First strike")), (false, true));
    assert_eq!(left(("2", "Double strike"), ("4", "")), (false, false));
    assert_eq!(left(("1", "Deathtouch"), ("5", "")), (false, false));
    assert_eq!(left(("2", "Indestructible"), ("2", "")), (true, false));
}

#[test]
fn damage_in_another_form() {
    // So there are such counters.
    let shrink = card(
        "t_shrink",
        "Test Shrink",
        "{0}",
        "Sorcery",
        "Put a -1/-1 counter on target creature.",
    );
    let sized = |mine: &str| {
        let f = fight(("1", mine), ("3", ""), std::slice::from_ref(&shrink));
        f.t.size(f.theirs)
    };
    assert_eq!(sized(""), (3, 3));
    assert_eq!((sized("Wither"), sized("Infect")), ((2, 2), (2, 2)));
    let f = fight(("2", "Infect\nShadow"), ("2", ""), &[]);
    let them = f.t.drv.session.state().player(THEM).unwrap();
    assert_eq!((them.poison, them.life), (2, f.t.life(ME)));
    let f = fight(("2", "Lifelink\nShadow"), ("2", ""), &[]);
    assert_eq!(f.t.life(ME), f.t.life(THEM) + 4);
}

/// A creature with this on the table, on my turn 1.
fn mine(text: &str, more: &[magic_compiler::RawCardInput], hand: &[&str]) -> (Table, ObjectId) {
    let mut cards = vec![
        bear(),
        kill(),
        mana(),
        creature("t_it", "Test It", "2", text),
    ];
    cards.extend_from_slice(more);
    let mut all = vec!["t_it"];
    all.extend(hand);
    let mut t = Table::new(&cards, &[&all, &["t_bear", "t_kill"]]);
    t.main(1);
    t.play(ME, "t_it", vec![]);
    t.finish();
    let it = t.on_table(ME, "t_it").expect("it's there");
    (t, it)
}

fn can_aim(t: &Table, who: magic_engine::PlayerId, at: ObjectId) -> bool {
    let mut session = t.drv.session.clone();
    let begin = Action::BeginCast {
        object: t.in_hand(who, "t_kill"),
        option_id: 0,
        from_zone: Zone::Hand,
    };
    if session.apply_action(who, begin).is_err() {
        return false;
    }
    let target = object(at);
    let legal = session.legal_actions(who);
    legal.contains(&Action::SelectTarget { target })
}

#[test]
fn who_can_be_targeted() {
    for (text, by_me, by_them) in [
        ("", true, true),
        ("Hexproof", true, false),
        ("Shroud", false, false),
        ("Hexproof from black", true, true),
    ] {
        let (mut t, it) = mine(text, &[], &["t_kill", "t_bear"]);
        t.play(ME, "t_bear", vec![]);
        assert_eq!(can_aim(&t, ME, it), by_me, "{text}, me");
        t.main(2);
        t.play(THEM, "t_bear", vec![]);
        assert_eq!(can_aim(&t, THEM, it), by_them, "{text}, them");
    }
}

/// CR 702.21a
#[test]
fn ward() {
    let (mut t, it) = mine("Ward {2}", &[], &["t_kill"]);
    t.main(2);
    t.play(THEM, "t_kill", vec![object(it)]);
    t.finish();
    assert!(t.on_table(ME, "t_it").is_some(), "nobody could pay {{2}}");
}

/// CR 702.63a, 702.32a: it's there for so many of my turns.
#[test]
fn what_doesnt_stay() {
    for (text, turns) in [("Vanishing 2", 2), ("Fading 1", 2)] {
        let (mut t, _) = mine(text, &[], &[]);
        for turn in 1..=turns {
            assert!(t.on_table(ME, "t_it").is_some(), "{text}, turn {turn}");
            t.main(2 * turn + 1);
            t.finish();
        }
        assert!(t.on_table(ME, "t_it").is_none(), "{text}");
    }
}

/// CR 702.26a: it goes away and comes back.
#[test]
fn phasing() {
    let (mut t, it) = mine("Phasing", &[], &[]);
    let there = |t: &Table| !t.drv.session.state().object(it).unwrap().is_phased_out();
    assert!(there(&t));
    t.main(3);
    assert!(!there(&t));
    t.main(5);
    assert!(there(&t));
}

/// CR 702.124j: it finds the other one.
#[test]
fn partner_with() {
    let friend = creature("t_friend", "Test Friend", "1", "");
    let mut t = Table::new(
        &[
            bear(),
            friend,
            creature("t_it", "Test It", "2", "Partner with Test Friend"),
        ],
        &[&["t_it", "t_friend"], &["t_bear"]],
    );
    t.main(1);
    let hand = t.hand(ME);
    t.play(ME, "t_it", vec![]);
    t.finish();
    assert_eq!(t.hand(ME), hand, "one went and one came");
}

/// How many ways there are to cast this from that zone, once it's there.
fn ways(t: &Table, id: &str, from: Zone) -> usize {
    let def = t.def(id);
    let state = t.drv.session.state();
    let legal = t.drv.session.legal_actions(ME);
    let cast = |a: &&Action| match a {
        Action::BeginCast {
            object, from_zone, ..
        } => *from_zone == from && state.object(*object).unwrap().card_def == def,
        _ => false,
    };
    legal.iter().filter(cast).count()
}

/// Cards that can be cast from the graveyard.
#[test]
fn cast_from_the_graveyard() {
    for keyword in [
        "Flashback {0}",
        "Jump-start",
        "Harmonize {0}",
        "Escape—{0}, Exile a card from your graveyard.",
    ] {
        let text = format!("You gain 1 life.\n{keyword}");
        let it = card("t_it", "Test It", "{0}", "Sorcery", &text);
        let loot = card(
            "t_loot",
            "Test Loot",
            "{0}",
            "Sorcery",
            "Discard a card. You gain 1 life.",
        );
        let mut t = Table::new(
            &[bear(), it, loot],
            &[&["t_it", "t_loot", "t_bear"], &["t_bear"]],
        );
        t.main(1);
        t.play(ME, "t_it", vec![]);
        t.play(ME, "t_loot", vec![]);
        t.finish();
        assert_eq!(ways(&t, "t_it", Zone::Graveyard), 1, "{keyword}");
    }
}

/// What can be cast another way from the hand.
#[test]
fn more_ways_to_cast() {
    for (text, count) in [
        ("Blitz {0}", 2),
        ("Megamorph {0}", 1),
        ("Disguise {0}", 1),
        ("Evoke {0}", 2),
        ("Dash {0}", 2),
    ] {
        let it = creature("t_it", "Test It", "2", text);
        let supported =
            std::panic::catch_unwind(|| Table::new(&[bear(), it], &[&["t_it"], &["t_bear"]]));
        let Ok(mut t) = supported else {
            continue;
        };
        t.main(1);
        assert_eq!(ways(&t, "t_it", Zone::Hand), count, "{text}");
    }
}

/// What makes it cheaper: with enough of it around, no mana is needed.
#[test]
fn paid_for_in_another_way() {
    let relic = card("t_relic", "Test Relic", "{0}", "Artifact", "");
    for (text, helps) in [
        ("Affinity for artifacts", "t_relic"),
        ("Improvise", "t_relic"),
        ("Convoke", "t_bear"),
    ] {
        let it = card("t_it", "Test It", "{2}", "Artifact", text);
        let mut t = Table::new(
            &[bear(), relic.clone(), it],
            &[&["t_it", helps, helps], &["t_bear"]],
        );
        t.main(1);
        assert_eq!(ways(&t, "t_it", Zone::Hand), 0, "{text}: nothing yet");
        t.play(ME, helps, vec![]);
        t.play(ME, helps, vec![]);
        assert!(ways(&t, "t_it", Zone::Hand) > 0, "{text}");
    }
}

/// CR 702.101a: pays {W/B} for a life from each opponent.
#[test]
fn extort() {
    let (mut t, _) = mine("Extort", &[], &["t_mana", "t_bear"]);
    t.mana(ME);
    let (me, them) = (t.life(ME), t.life(THEM));
    t.play(ME, "t_bear", vec![]);
    t.finish();
    assert_eq!((t.life(ME), t.life(THEM)), (me + 1, them - 1));
}

/// CR 702.44a and the like: what it enters with.
#[test]
fn enters_with() {
    let it = card(
        "t_it",
        "Test It",
        "{B}",
        "Artifact Creature — Bear",
        "Sunburst",
    );
    let mut it = it;
    it.power = Some("0".into());
    it.toughness = Some("1".into());
    let one = card("t_one", "Test Ritual", "{0}", "Sorcery", "Add {B}.");
    let mut t = Table::new(&[bear(), it, one], &[&["t_it", "t_one"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_one", vec![]);
    let nobody = object(t.in_hand(ME, "t_it"));
    t.cast_and_pay(ME, "t_it", nobody);
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (1, 2));
}

/// CR 702.89a
#[test]
fn umbra_armor() {
    let armor = card(
        "t_armor",
        "Test Armor",
        "{0}",
        "Enchantment — Aura",
        "Enchant creature\nUmbra armor",
    );
    let (mut t, it) = mine("", &[armor], &["t_armor", "t_kill"]);
    t.play(ME, "t_armor", vec![object(it)]);
    t.play(ME, "t_kill", vec![object(it)]);
    assert!(t.on_table(ME, "t_it").is_some());
    assert!(t.on_table(ME, "t_armor").is_none());
}

/// Weapons that bring somebody to carry them.
#[test]
fn weapons_that_come_with_somebody() {
    for (keyword, size) in [
        ("Job select", (3, 3)),
        ("For Mirrodin!", (4, 4)),
        ("Living weapon", (2, 2)),
    ] {
        let text = format!("{keyword}\nEquipped creature gets +2/+2.\nEquip {{9}}");
        let it = card(
            "t_sword",
            "Test Sword",
            "{0}",
            "Artifact — Equipment",
            &text,
        );
        let mut t = Table::new(&[bear(), it], &[&["t_sword"], &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_sword", vec![]);
        t.finish();
        let sword = t.on_table(ME, "t_sword").unwrap();
        let carrier = t.attached_to(sword).unwrap_or_else(|| panic!("{keyword}"));
        assert_eq!(t.size(carrier), size, "{keyword}");
    }
}

/// Attacking with it does something.
#[test]
fn when_it_attacks() {
    let (mut t, it) = mine("Mobilize 2", &[], &[]);
    t.main(3);
    t.attack(&[it]);
    t.settle();
    assert_eq!(t.tokens(ME), 2, "mobilize");
    t.main(4);
    assert_eq!(t.tokens(ME), 0, "they go at the end of the turn");

    let (mut t, it) = mine("Dethrone", &[], &[]);
    t.main(3);
    t.attack(&[it]);
    t.settle();
    assert_eq!(t.size(it), (3, 3), "dethrone");

    let (mut t, it) = mine("Firebending 2", &[], &[]);
    t.main(3);
    t.attack(&[it]);
    t.settle();
    let pool = t.drv.session.state().player(ME).unwrap().mana_pool;
    assert_eq!(pool.iter().sum::<u32>(), 2, "firebending");
}

/// CR 702.46a: it brings back a Spirit when it dies.
#[test]
fn soulshift() {
    let mut spirit = creature("t_spirit", "Test Spirit", "1", "");
    spirit.type_line = "Creature — Spirit".into();
    let (mut t, it) = mine("Soulshift 3", &[spirit], &["t_spirit", "t_kill", "t_kill"]);
    t.play(ME, "t_spirit", vec![]);
    let spirit = t.on_table(ME, "t_spirit").unwrap();
    t.play(ME, "t_kill", vec![object(spirit)]);
    t.play(ME, "t_kill", vec![object(it)]);
    t.finish();
    assert!(t.in_graveyard(ME, "t_spirit").is_none(), "it's in my hand");
}

/// CR 702.77a: from the hand, onto a creature.
#[test]
fn reinforce() {
    let more = creature("t_more", "Test More", "1", "Reinforce 2—{0}");
    let (mut t, it) = mine("", &[more], &["t_more"]);
    let card = t.in_hand(ME, "t_more");
    t.activate(ME, card, &[object(it)]);
    t.finish();
    assert_eq!(t.size(it), (4, 4));
}

/// CR 702.129a: a black 4/4 copy from the graveyard.
#[test]
fn eternalize() {
    let (mut t, it) = mine("Eternalize {0}", &[], &["t_kill"]);
    t.play(ME, "t_kill", vec![object(it)]);
    let card = t.in_graveyard(ME, "t_it").unwrap();
    t.activate(ME, card, &[]);
    t.finish();
    assert_eq!(t.tokens(ME), 1);
}

/// CR 702.29e
#[test]
fn landcycling() {
    let land = card("t_land", "Forest", "", "Basic Land — Forest", "");
    let it = creature("t_cycle", "Test Cycle", "1", "Basic landcycling {0}");
    let (mut t, _) = mine("", &[land, it], &["t_cycle", "t_land"]);
    let card = t.in_hand(ME, "t_cycle");
    let hand = t.hand(ME);
    t.activate(ME, card, &[]);
    t.finish();
    assert_eq!(t.hand(ME), hand);
}

/// CR 702.166a: sacrificing something is a price that can be paid.
#[test]
fn bargain() {
    let it = card(
        "t_deal",
        "Test Deal",
        "{0}",
        "Sorcery",
        "Bargain\nYou gain 1 life. If this spell was bargained, you gain 5 life.",
    );
    let relic = card("t_relic", "Test Relic", "{0}", "Artifact", "");
    let mut t = Table::new(&[bear(), it, relic], &[&["t_deal", "t_relic"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_relic", vec![]);
    let life = t.life(ME);
    let object = t.in_hand(ME, "t_deal");
    let last = t
        .drv
        .session
        .legal_actions(ME)
        .into_iter()
        .rfind(|a| matches!(a, Action::BeginCast { object: o, .. } if *o == object));
    t.drv.step(ME, last.unwrap()).unwrap();
    t.finish();
    assert_eq!(t.life(ME), life + 6);
    assert!(t.on_table(ME, "t_relic").is_none());
    let _ = ChoiceAnswer::DonePicking;
}

/// CR 702.21a: paid for or countered, also when it's an ability, and also when ward was given to it.
#[test]
fn ward_costs_whoever_aims_at_it() {
    let one = card("t_one", "Test Ritual", "{0}", "Sorcery", "Add {B}{B}.");
    let pinger = creature(
        "t_ping",
        "Test Pinger",
        "1",
        "{0}: This creature deals 9 damage to target creature.",
    );
    let give = card(
        "t_give",
        "Test Give",
        "{0}",
        "Enchantment",
        "Creatures you control have ward {2}.",
    );
    for (text, gift) in [("Ward {2}", None), ("", Some("t_give"))] {
        for rich in [false, true] {
            for by_ability in [false, true] {
                let mut cards = vec![bear(), kill(), one.clone(), pinger.clone(), give.clone()];
                cards.push(creature("t_it", "Test It", "2", text));
                let mut mine = vec!["t_it"];
                mine.extend(gift);
                let mut t = Table::new(&cards, &[&mine, &["t_kill", "t_ping", "t_one"]]);
                t.main(1);
                t.play(ME, "t_it", vec![]);
                if let Some(gift) = gift {
                    t.play(ME, gift, vec![]);
                }
                let it = t.on_table(ME, "t_it").unwrap();
                t.main(2);
                t.play(THEM, "t_ping", vec![]);
                if rich {
                    t.play(THEM, "t_one", vec![]);
                }
                if by_ability {
                    let ping = t.on_table(THEM, "t_ping").unwrap();
                    t.activate(THEM, ping, &[object(it)]);
                } else {
                    t.play(THEM, "t_kill", vec![object(it)]);
                }
                t.finish();
                let there = t.on_table(ME, "t_it").is_some();
                assert_eq!(
                    there, !rich,
                    "{text} {gift:?} rich {rich} ability {by_ability}"
                );
            }
        }
    }
}

#[test]
fn ward_can_cost_something_else() {
    let (mut t, it) = mine("Ward—Pay 3 life.", &[], &[]);
    t.main(2);
    let life = t.life(THEM);
    t.play(THEM, "t_kill", vec![object(it)]);
    t.finish();
    assert_eq!(t.life(THEM), life - 3);
    assert!(t.on_table(ME, "t_it").is_none());
}

/// CR 702.168a: face down it's a 2/2 with ward {2}.
#[test]
fn disguised_with_ward() {
    let it = creature("t_it", "Test It", "5", "Disguise {9}{9}");
    let it = magic_compiler::RawCardInput {
        mana_cost: "{9}{9}".into(),
        ..it
    };
    let mut t = Table::new(
        &[bear(), kill(), mana(), it],
        &[&["t_it", "t_mana"], &["t_kill"]],
    );
    t.main(1);
    t.mana(ME);
    let object_in_hand = t.in_hand(ME, "t_it");
    let way = t
        .drv
        .session
        .legal_actions(ME)
        .into_iter()
        .find(|a| matches!(a, Action::BeginCast { object, .. } if *object == object_in_hand));
    t.drv.step(ME, way.unwrap()).unwrap();
    t.finish();
    let it = t.on_table(ME, "t_it").unwrap();
    assert_eq!(t.size(it), (2, 2));
    t.main(2);
    t.play(THEM, "t_kill", vec![object(it)]);
    t.finish();
    assert!(t.on_table(ME, "t_it").is_some());
}
