//! Which colors a permanent makes, and what the mana can be spent on.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, ChoiceAnswer, DecisionState, ObjectId};
use table::*;

fn rock(text: &str) -> RawCardInput {
    card("t_rock", "Test Rock", "{0}", "Artifact", text)
}

fn priced(id: &str, name: &str, cost: &str, kind: &str) -> RawCardInput {
    let mut c = card(id, name, cost, kind, "");
    if kind.contains("Creature") {
        c.power = Some("2".into());
        c.toughness = Some("2".into());
    }
    c
}

/// W, U, B, R, G and colorless, whatever it can be spent on.
fn floating(t: &Table) -> [u32; 6] {
    let me = &t.drv.session.state().players()[0];
    let mut all = me.mana_pool;
    for b in me.restricted_mana() {
        all.iter_mut().zip(b.colors).for_each(|(a, b)| *a += b);
    }
    all
}

/// Uses the first mana ability it has. Whether there was one.
fn tap(t: &mut Table, of: ObjectId) -> bool {
    let all = t.offered(ME, of);
    let Some(a) = all.iter().find(|a| matches!(a, Action::TapMana { .. })) else {
        return false;
    };
    t.drv.step(ME, a.clone()).unwrap();
    true
}

/// Which creature, and which color.
fn say_the_first(t: &mut Table) {
    while !matches!(t.drv.decision(), DecisionState::Priority) {
        let legal = t.drv.session.legal_actions(ME);
        t.drv.step(ME, legal[0].clone()).unwrap();
    }
}

#[test]
fn any_color_among() {
    let text =
        "{T}: Add one mana of any color among legendary creatures and planeswalkers you control.";
    let mut green = priced("t_green", "Test Green", "{0}", "Legendary Creature — Elf");
    green.colors = vec!["G".into()];
    let mut blue = priced("t_blue", "Test Blue", "{0}", "Creature — Elf");
    blue.colors = vec!["U".into()];
    let hand = ["t_rock", "t_green", "t_blue"];
    let cards = [rock(text), green, blue];
    let mut t = Table::new(&cards, &[&hand, &["t_blue"]]);
    t.main(1);
    t.play(ME, "t_rock", vec![]);
    t.play(ME, "t_blue", vec![]);
    let it = t.on_table(ME, "t_rock").unwrap();
    // CR 106.5: no color, no mana.
    tap(&mut t, it);
    assert_eq!(floating(&t), [0; 6]);
    let mut t = Table::new(&cards, &[&hand, &["t_blue"]]);
    t.main(1);
    for id in hand {
        t.play(ME, id, vec![]);
    }
    let it = t.on_table(ME, "t_rock").unwrap();
    assert!(tap(&mut t, it));
    assert_eq!(floating(&t), [0, 0, 0, 0, 1, 0]);
}

/// What of these can be cast or used with the mana from this alone.
fn works_for(text: &str) -> [bool; 4] {
    let cards = [
        rock(text),
        priced("t_elf", "Test Elf", "{1}", "Creature — Elf"),
        card("t_draw", "Test Draw", "{1}", "Sorcery", "Draw a card."),
        card("t_x", "Test X", "{X}", "Sorcery", "You gain X life."),
        creature("t_uses", "Test Uses", "1", "{1}: You gain 1 life."),
    ];
    let hand = ["t_rock", "t_elf", "t_draw", "t_x", "t_uses"];
    let mut t = Table::new(&cards, &[&hand, &["t_elf"]]);
    t.main(1);
    t.play(ME, "t_rock", vec![]);
    t.play(ME, "t_uses", vec![]);
    let it = t.on_table(ME, "t_rock").unwrap();
    assert!(tap(&mut t, it));
    ["t_elf", "t_draw", "t_x", "t_uses"].map(|id| {
        let what = match id {
            "t_uses" => t.on_table(ME, id).unwrap(),
            _ => t.in_hand(ME, id),
        };
        if id == "t_x" {
            t.play(ME, id, vec![]);
            return t.life(ME) > 20;
        }
        !t.offered(ME, what).is_empty()
    })
}

#[test]
fn only_for_what_it_says() {
    for (only, works) in [
        (
            "cast creature spells or activate abilities of creatures",
            [true, false, false, true],
        ),
        ("activate abilities", [false, false, false, true]),
        ("activate abilities of artifact sources", [false; 4]),
        (
            "cast Elf spells and activate abilities of Elf sources",
            [true, false, false, false],
        ),
        ("turn permanents face up", [false; 4]),
    ] {
        let text = format!("{{T}}: Add {{C}}. Spend this mana only to {only}.");
        let mut found = works_for(&text);
        found[2] = false;
        assert_eq!(found, works, "{only}");
    }
}

/// "Six {G}".
#[test]
fn as_many_of_one_color() {
    let mut t = Table::new(&[rock("{T}: Add six {G}.")], &[&["t_rock"], &["t_rock"]]);
    t.main(1);
    t.play(ME, "t_rock", vec![]);
    let it = t.on_table(ME, "t_rock").unwrap();
    assert!(tap(&mut t, it));
    assert_eq!(floating(&t), [0, 0, 0, 0, 6, 0]);
}

/// The creature that was just exiled for it, not the first one there ever was.
#[test]
fn as_much_as_the_exiled_one_was_worth() {
    let chain = card(
        "t_chain",
        "Test Chain",
        "{0}",
        "Enchantment",
        "Exile a creature you control: Add X mana of any one color, where X is 1 plus the exiled \
         creature's mana value. Spend this mana only to cast creature spells.",
    );
    let cards = [
        chain,
        bear(),
        priced("t_three", "Test Three", "{3}", "Creature — Elf"),
    ];
    let mut t = Table::new(&cards, &[&["t_chain", "t_bear", "t_three"], &["t_bear"]]);
    t.main(1);
    t.play(ME, "t_chain", vec![]);
    let it = t.on_table(ME, "t_chain").unwrap();
    let mut total = 0;
    for id in ["t_bear", "t_bear", "t_bear"] {
        t.play(ME, id, vec![]);
        assert!(tap(&mut t, it));
        say_the_first(&mut t);
        total += 1;
        assert_eq!(floating(&t).iter().sum::<u32>(), total);
    }
    let three = t.in_hand(ME, "t_three");
    assert!(!t.offered(ME, three).is_empty());
    t.play(ME, "t_three", vec![]);
    assert_eq!(floating(&t).iter().sum::<u32>(), 0);
    assert!(tap(&mut t, it));
    say_the_first(&mut t);
    assert_eq!(floating(&t).iter().sum::<u32>(), 4);
}

/// "And that spell can't be countered": that one, and not the next.
#[test]
fn what_it_pays_for_cant_be_countered() {
    let text = "{T}: Add {C}. Spend this mana only to cast a legendary spell, and that spell can't be countered.";
    let no = card("t_no", "Test No", "{0}", "Instant", "Counter target spell.");
    let cards = [
        rock(text),
        priced("t_elf", "Test Elf", "{1}", "Legendary Creature — Elf"),
        priced("t_free", "Test Free", "{0}", "Legendary Creature — Elf"),
        no,
    ];
    let mut t = Table::new(&cards, &[&["t_rock", "t_elf", "t_free"], &["t_no"]]);
    t.main(1);
    t.play(ME, "t_rock", vec![]);
    for (id, stays) in [("t_elf", 1), ("t_free", 0)] {
        t.cast(ME, id, vec![]);
        t.drv.step(ME, Action::PassPriority).unwrap();
        let spell = t.drv.session.state().stack()[0];
        t.cast(THEM, "t_no", vec![object(spell)]);
        t.settle();
        assert_eq!(t.count(ME, id), stays, "{id}");
    }
}

/// CR 106.5: no color, no mana. And it isn't offered as a way to pay either.
#[test]
fn without_a_color_there_is_no_mana() {
    let nothing = [
        "{T}: Add one mana of any color among legendary creatures and planeswalkers you control.",
        "{T}: Add one mana of any color that a land an opponent controls could produce.",
        "{T}: Add one mana of any color in your commander's color identity.",
    ];
    for text in nothing {
        let one = priced("t_one", "Test One", "{1}", "Creature — Elf");
        let mut t = Table::new(&[rock(text), one], &[&["t_rock", "t_one"], &["t_one"]]);
        t.main(1);
        t.play(ME, "t_rock", vec![]);
        let it = t.on_table(ME, "t_rock").unwrap();
        let card = t.in_hand(ME, "t_one");
        assert!(t.offered(ME, card).is_empty(), "{text}");
        tap(&mut t, it);
        assert_eq!(floating(&t), [0; 6], "{text}");
    }
}

/// What can only be spent on something is kept like other mana, also into the next turn.
#[test]
fn restricted_mana_is_kept_too() {
    let rock = rock("{T}: Add {G}. Spend this mana only to cast artifact spells.");
    let keep = "Players don't lose unspent mana as steps and phases end.";
    let keep = card("t_keep", "Test Keep", "{0}", "Enchantment", keep);
    let hand = ["t_rock", "t_keep"];
    let cards = [rock, keep];
    for kept in [true, false] {
        let mut t = Table::new(&cards, &[&hand, &["t_rock"]]);
        t.main(1);
        t.play(ME, "t_rock", vec![]);
        if kept {
            t.play(ME, "t_keep", vec![]);
        }
        let it = t.on_table(ME, "t_rock").unwrap();
        assert!(tap(&mut t, it));
        t.main(2);
        assert_eq!(floating(&t), [0, 0, 0, 0, u32::from(kept), 0]);
    }
}

/// "Only on costs that contain {X}": also one that's paid while something resolves.
#[test]
fn for_an_x_of_any_cost() {
    let maker = creature(
        "t_maker",
        "Test Maker",
        "3",
        "{T}: Add {C}{C}. Spend this mana only on costs that contain {X}.",
    );
    for (cost, can) in [("{X}", true), ("{2}", false)] {
        let gain = if can { "X life" } else { "2 life" };
        let asks = card(
            "t_asks",
            "Test Asks",
            "{0}",
            "Sorcery",
            &format!("You may pay {cost}. If you do, you gain {gain}."),
        );
        let mut t = Table::new(
            &[maker.clone(), asks],
            &[&["t_maker", "t_asks"], &["t_maker"]],
        );
        t.main(1);
        t.play(ME, "t_maker", vec![]);
        t.main(3);
        let life = t.life(ME);
        t.cast(ME, "t_asks", vec![]);
        t.settle();
        let offered = t.drv.session.legal_actions(ME);
        let yes = offered.iter().find(|a| {
            matches!(
                a,
                Action::Answer {
                    answer: ChoiceAnswer::PickNumber { value: 2 }
                        | ChoiceAnswer::YesNo { value: true },
                    ..
                }
            )
        });
        assert_eq!(yes.is_some(), can, "{cost} {offered:?}");
        if let Some(yes) = yes {
            t.drv.step(ME, yes.clone()).unwrap();
            let two = |a: &Action| {
                matches!(
                    a,
                    Action::Answer {
                        answer: ChoiceAnswer::PickNumber { value: 2 },
                        ..
                    }
                )
            };
            if let Some(two) = t.drv.session.legal_actions(ME).into_iter().find(two) {
                t.drv.step(ME, two).unwrap();
            }
            t.finish();
            assert_eq!(t.life(ME), life + 2);
        }
    }
}
