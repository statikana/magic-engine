//! "Mana from a Treasure was spent to cast it": what made the mana, and not just how much there was.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, StackEntryKind};
use table::*;

fn rock() -> RawCardInput {
    card("t_rock", "Test Rock", "{0}", "Artifact", "{T}: Add {C}.")
}

fn treasure() -> RawCardInput {
    let text = "{T}, Sacrifice this artifact: Add one mana of any color.";
    card("t_gold", "Test Gold", "{0}", "Artifact — Treasure", text)
}

fn land() -> RawCardInput {
    let snow = "Basic Snow Land — Forest";
    card("t_snow", "Snow-Covered Forest", "", snow, "")
}

/// It costs two, and is paid for with these.
fn paid_with(it: RawCardInput, with: [&str; 2]) -> Table {
    let mut it = it;
    it.mana_cost = "{2}".into();
    let id = it.oracle_id.clone();
    let cards = [it, rock(), treasure(), land()];
    let mine = [&*id, with[0], with[1], "t_snow"];
    let mut t = Table::new(&cards, &[&mine, &["t_rock"]]);
    t.main(3);
    for with in with {
        let object = t.in_hand(ME, with);
        match with {
            "t_snow" => {
                let land = t.offered(ME, object).remove(0);
                t.drv.step(ME, land).unwrap();
            }
            _ => t.play(ME, with, vec![]),
        }
        let all = t.all(ME, with);
        let object = *all.iter().find(|id| !t.tapped(**id)).unwrap();
        let tap = Action::TapMana {
            object,
            ability_index: 0,
            preferred_color: (with == "t_gold").then_some(magic_ir::ManaColor::R),
        };
        t.drv.step(ME, tap).unwrap();
    }
    let begin = Action::BeginCast {
        object: t.in_hand(ME, &id),
        option_id: 0,
        from_zone: magic_ir::Zone::Hand,
    };
    t.drv.step(ME, begin).unwrap();
    t.drv.step(ME, Action::PayFromPool).unwrap();
    t.finish();
    t
}

/// "Each creature you control enters with … for each mana from an artifact source": Coin of Mastery
/// counted all of it once.
#[test]
fn only_from_such_a_source() {
    for (kind, of, with, n) in [
        ("an artifact source", "it", ["t_rock", "t_gold"], 2),
        ("an artifact source", "it", ["t_snow", "t_rock"], 1),
        ("a Treasure", "it", ["t_rock", "t_gold"], 1),
        ("a Treasure", "it", ["t_rock", "t_rock"], 0),
    ] {
        let text = format!(
            "This creature enters with a +1/+1 counter on it for each mana from {kind} spent to cast {of}."
        );
        let t = paid_with(creature("t_it", "Test It", "1", &text), with);
        let it = t.on_table(ME, "t_it").unwrap();
        assert_eq!(t.size(it), (1 + n, 1 + n), "{kind} {with:?}");
    }
}

#[test]
fn snow_and_whether_at_all() {
    let text = "You gain 1 life for each {S} spent to cast this spell. If mana from a Treasure was spent to cast this spell, you gain 5 life.";
    for (with, n) in [
        (["t_snow", "t_rock"], 1),
        (["t_snow", "t_gold"], 6),
        (["t_rock", "t_rock"], 0),
    ] {
        let t = paid_with(card("t_it", "Test It", "{2}", "Sorcery", text), with);
        assert_eq!(t.life(ME), 20 + n, "{with:?}");
    }
}

/// "If that mana is spent on an instant or sorcery spell, that spell can't be countered": that one,
/// and nothing else it's spent on.
#[test]
fn what_it_was_spent_on_cant_be_countered() {
    let text =
        "{T}: Add {C}. If that mana is spent on a sorcery spell, that spell can't be countered.";
    let safe = card("t_safe", "Test Safe", "{0}", "Artifact", text);
    let gain = card("t_gain", "Test Gain", "{1}", "Sorcery", "You gain 3 life.");
    let quick = card(
        "t_quick",
        "Test Quick",
        "{1}",
        "Instant",
        "You gain 3 life.",
    );
    let no = card("t_no", "Test No", "{0}", "Instant", "Counter target spell.");
    for (spell, life) in [("t_gain", 23), ("t_quick", 20)] {
        let cards = [safe.clone(), gain.clone(), quick.clone(), no.clone()];
        let mut t = Table::new(&cards, &[&["t_safe", spell, "t_no"], &["t_no"]]);
        t.main(1);
        t.play(ME, "t_safe", vec![]);
        let object = t.on_table(ME, "t_safe").unwrap();
        let tap = Action::TapMana {
            object,
            ability_index: 0,
            preferred_color: None,
        };
        t.drv.step(ME, tap).unwrap();
        let it = t.in_hand(ME, spell);
        let begin = Action::BeginCast {
            object: it,
            option_id: 0,
            from_zone: magic_ir::Zone::Hand,
        };
        t.drv.step(ME, begin).unwrap();
        t.drv.step(ME, Action::PayFromPool).unwrap();
        let all = t.drv.session.state().stack_entries();
        let [StackEntryKind::Spell { object: it }] =
            all.iter().map(|e| e.kind.clone()).collect::<Vec<_>>()[..]
        else {
            panic!("only the spell is there to be answered: {all:?}");
        };
        t.play(ME, "t_no", vec![table::object(it)]);
        t.finish();
        assert_eq!(t.life(ME), life, "{spell}");
    }
}

/// CR 608.2h: what it was cast with is still known when it's gone.
#[test]
fn what_was_spent_on_something_thats_gone() {
    let text = "When this creature enters, sacrifice it. You gain life equal to the amount of mana spent to cast it.";
    let it = creature("t_it", "Test It", "2", text);
    let t = paid_with(it, ["t_rock", "t_rock"]);
    assert_eq!((t.on_table(ME, "t_it"), t.life(ME)), (None, 22));
}
