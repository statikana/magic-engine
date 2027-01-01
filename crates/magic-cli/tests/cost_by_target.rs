//! What a spell costs can go by what it targets (CR 601.2f): whose rule it is, whether it's offered, and
//! which targets are.

#[path = "table/mod.rs"]
mod table;

use magic_compiler::RawCardInput;
use magic_engine::{Action, TargetRef};
use table::*;

fn spell(cost: &str, text: &str) -> RawCardInput {
    card("t_it", "Test It", cost, "Instant", text)
}

/// A creature for each, a relic of mine, and so much mana.
fn table(it: RawCardInput, more: &[RawCardInput], mana: usize) -> Table {
    let relic = card("t_relic", "Test Relic", "{0}", "Artifact", "");
    let rock = card("t_rock", "Test Rock", "{0}", "Artifact", "{T}: Add {C}.");
    let mut cards = vec![it, bear(), relic, rock];
    cards.extend(more.iter().cloned());
    let mut mine = vec![
        "t_it", "t_it", "t_bear", "t_relic", "t_rock", "t_rock", "t_rock",
    ];
    let theirs: Vec<&str> = std::iter::once("t_bear")
        .chain(more.iter().map(|c| c.oracle_id.as_str()))
        .collect();
    mine.extend(more.iter().map(|c| c.oracle_id.as_str()));
    let mut t = Table::new(&cards, &[&mine, &theirs]);
    t.main(1);
    t.play(ME, "t_bear", vec![]);
    t.play(ME, "t_relic", vec![]);
    for _ in 0..mana {
        t.play(ME, "t_rock", vec![]);
    }
    t
}

/// The targets offered once it's being cast, or `None` when it can't be.
fn targets(t: &mut Table, id: &str) -> Option<Vec<TargetRef>> {
    let it = t.in_hand(ME, id);
    let cast = t
        .offered(ME, it)
        .into_iter()
        .find(|a| matches!(a, Action::BeginCast { .. }))?;
    t.drv.step(ME, cast).unwrap();
    let all = t
        .drv
        .session
        .legal_actions(ME)
        .into_iter()
        .filter_map(|a| match a {
            Action::SelectTarget { target } => Some(target),
            _ => None,
        });
    Some(all.collect())
}

fn pay(t: &mut Table, target: TargetRef) {
    t.drv.step(ME, Action::SelectTarget { target }).unwrap();
    if t.drv
        .session
        .legal_actions(ME)
        .contains(&Action::AutoPayMana)
    {
        t.drv.step(ME, Action::AutoPayMana).unwrap();
    }
}

fn tapped(t: &Table) -> usize {
    let mine = &t.drv.session.state().player(ME).unwrap().battlefield;
    let rock = t.def("t_rock");
    let is = |id: &&magic_engine::ObjectId| {
        t.drv.session.state().object(**id).unwrap().card_def == rock && t.tapped(**id)
    };
    mine.iter().filter(is).count()
}

fn here(t: &Table, who: magic_engine::PlayerId, id: &str) -> TargetRef {
    TargetRef::Object {
        id: t.on_table(who, id).unwrap(),
    }
}

#[test]
fn it_costs_less() {
    let text = "This spell costs {2} less to cast if it targets a creature.\nDestroy target artifact or creature.";
    let mut t = table(spell("{3}", text), &[], 0);
    assert_eq!(targets(&mut t, "t_it"), None);

    let mut t = table(spell("{3}", text), &[], 1);
    let bear = here(&t, ME, "t_bear");
    assert_eq!(
        targets(&mut t, "t_it"),
        Some(vec![bear]),
        "the relic is too dear"
    );
    pay(&mut t, bear);
    assert_eq!(tapped(&t), 1);

    let mut t = table(spell("{3}", text), &[], 3);
    let relic = here(&t, ME, "t_relic");
    assert_eq!(targets(&mut t, "t_it").unwrap().len(), 5);
    pay(&mut t, relic);
    assert_eq!(tapped(&t), 3);
}

#[test]
fn it_costs_more() {
    let text = "This spell costs {2} more to cast if it targets a creature.\nDestroy target artifact or creature.";
    let mut t = table(spell("{0}", text), &[], 1);
    let relic = here(&t, ME, "t_relic");
    let offered = targets(&mut t, "t_it").unwrap();
    assert!(offered.contains(&relic) && !offered.contains(&here(&t, ME, "t_bear")));
    pay(&mut t, relic);
    assert_eq!(tapped(&t), 0);

    let text = text.replace("artifact or creature.", "creature.");
    let mut t = table(spell("{0}", &text), &[], 1);
    assert_eq!(targets(&mut t, "t_it"), None);
    let mut t = table(spell("{0}", &text), &[], 2);
    let bear = here(&t, ME, "t_bear");
    assert_eq!(targets(&mut t, "t_it"), Some(vec![bear]));
    pay(&mut t, bear);
    assert_eq!(tapped(&t), 2);
}

/// "Spells you cast that target a creature", "spells your opponents cast that target this creature", and
/// one that has it from something else.
#[test]
fn it_is_another_ones_rule() {
    let kill = spell("{2}", "Destroy target artifact or creature.");
    let less = creature(
        "t_less",
        "Test Less",
        "3",
        "Spells you cast that target a creature cost {2} less to cast.",
    );
    let mut t = table(kill, &[less], 0);
    assert_eq!(targets(&mut t, "t_it"), None);
    t.play(ME, "t_less", vec![]);
    let offered = targets(&mut t, "t_it").unwrap();
    assert!(
        offered.contains(&here(&t, ME, "t_bear")) && !offered.contains(&here(&t, ME, "t_relic"))
    );

    let own = "Spells your opponents cast that target this creature cost {2} more to cast.";
    let given = "Creatures you control have \"Spells your opponents cast that target this creature cost {2} more to cast.\"";
    for text in [own, given] {
        let kill = spell("{0}", "Destroy target creature.");
        let mut t = table(kill, &[creature("t_ward", "Test Ward", "3", text)], 0);
        t.main(2);
        t.play(THEM, "t_ward", vec![]);
        t.play(THEM, "t_bear", vec![]);
        t.main(3);
        let offered = targets(&mut t, "t_it").unwrap();
        assert!(!offered.contains(&here(&t, THEM, "t_ward")), "{text}");
        assert!(offered.contains(&here(&t, ME, "t_bear")), "{text}");
        assert_eq!(
            offered.contains(&here(&t, THEM, "t_bear")),
            text == own,
            "{text}"
        );
    }
}

/// Life instead of mana, and it's paid once whatever else is targeted.
#[test]
fn it_costs_life() {
    let text =
        "Spells your opponents cast that target this creature cost an additional 3 life to cast.";
    let kill = spell("{0}", "Destroy target creature.");
    let mut t = table(kill, &[creature("t_ward", "Test Ward", "3", text)], 0);
    t.main(2);
    t.play(THEM, "t_ward", vec![]);
    t.main(3);
    let life = t.life(ME);
    let ward = here(&t, THEM, "t_ward");
    t.cast(ME, "t_it", vec![ward]);
    assert_eq!(t.life(ME), life - 3);
    let bear = here(&t, ME, "t_bear");
    t.cast(ME, "t_it", vec![bear]);
    assert_eq!(t.life(ME), life - 3);
}

/// Each target after the first costs more (CR 207.2c: strive is only a name for it).
#[test]
fn strive() {
    let text = "Strive — This spell costs {1} more to cast for each target beyond the first.\nAny number of target creatures each get +1/+1 until end of turn.";
    let second = creature("t_second", "Test Second", "3", "");
    let mut t = table(spell("{0}", text), &[second], 1);
    t.play(ME, "t_second", vec![]);
    let bear = here(&t, ME, "t_bear");
    assert_eq!(targets(&mut t, "t_it").unwrap().len(), 2);
    t.drv
        .step(ME, Action::SelectTarget { target: bear })
        .unwrap();
    let second = here(&t, ME, "t_second");
    t.drv
        .step(ME, Action::SelectTarget { target: second })
        .unwrap();
    if t.drv
        .session
        .legal_actions(ME)
        .contains(&Action::DoneTargets)
    {
        t.drv.step(ME, Action::DoneTargets).unwrap();
    }
    if t.drv
        .session
        .legal_actions(ME)
        .contains(&Action::AutoPayMana)
    {
        t.drv.step(ME, Action::AutoPayMana).unwrap();
    }
    assert_eq!(tapped(&t), 1);
}

/// "Equip abilities you activate that target this creature".
#[test]
fn an_ability_that_targets_it() {
    let text = "Equip abilities you activate that target this creature cost {2} less to activate.";
    let sword = card(
        "t_sword",
        "Test Sword",
        "{0}",
        "Artifact — Equipment",
        "Equipped creature gets +1/+1.\nEquip {2}",
    );
    let knight = creature("t_knight", "Test Knight", "3", text);
    let mut t = table(spell("{0}", "Draw a card."), &[sword, knight], 0);
    t.play(ME, "t_sword", vec![]);
    let sword = t.on_table(ME, "t_sword").unwrap();
    let equip = |t: &Table| {
        t.offered(ME, sword)
            .into_iter()
            .find(|a| matches!(a, Action::BeginActivate { .. }))
    };
    assert_eq!(equip(&t), None);
    t.play(ME, "t_knight", vec![]);
    let begin = equip(&t).unwrap();
    t.drv.step(ME, begin).unwrap();
    let knight = here(&t, ME, "t_knight");
    let select = |a: &Action| matches!(a, Action::SelectTarget { .. });
    let offered: Vec<_> = t
        .drv
        .session
        .legal_actions(ME)
        .into_iter()
        .filter(select)
        .collect();
    assert_eq!(offered, [Action::SelectTarget { target: knight }]);
    pay(&mut t, knight);
    t.finish();
    assert_eq!(t.size(t.on_table(ME, "t_knight").unwrap()), (4, 4));
}
