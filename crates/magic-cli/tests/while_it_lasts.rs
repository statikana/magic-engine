//! "Until end of turn, whenever ..., ... You may play it": the second sentence happens each time, too.

#[path = "table/mod.rs"]
mod table;

use table::*;

fn at_the_table(text: &str) -> Table {
    let sized = |id: &str, name: &str, size: &str| {
        let mut c = card(id, name, "{0}", "Creature — Elf", "");
        c.power = Some(size.into());
        c.toughness = Some(size.into());
        c
    };
    let cards = [
        card("t_spell", "Test Spell", "{0}", "Sorcery", text),
        sized("t_two", "Test Two", "2"),
        sized("t_big", "Test Big", "5"),
    ];
    let mine = ["t_spell", "t_two", "t_two", "t_big"];
    let mut t = Table::new(&cards, &[&mine, &["t_two"]]);
    t.main(1);
    for id in ["t_two", "t_two", "t_big"] {
        t.play(ME, id, vec![]);
    }
    t.main(5);
    t
}

#[test]
fn what_was_exiled_then_may_be_played() {
    let mut t = at_the_table(
        "Target creature you control deals damage equal to its power to each other creature. Until end of turn, whenever a creature you control dies, exile the top card of your library. You may play it until the end of your next turn.",
    );
    let big = t.on_table(ME, "t_big").unwrap();
    t.play(ME, "t_spell", vec![object(big)]);
    assert_eq!((t.count(ME, "t_two"), t.count(ME, "t_big")), (0, 1));
    let state = t.drv.session.state();
    let exiled = state.player(ME).unwrap().exile.clone();
    assert_eq!(exiled.len(), 2, "one for each that died");
    for id in exiled {
        assert!(!t.offered(ME, id).is_empty(), "{id:?}");
    }
}

#[test]
fn what_attacked_gains_it() {
    let mut t = at_the_table(
        "You gain 1 life. Whenever a creature you control attacks alone this turn, put a +1/+1 counter on it. It gains lifelink until end of turn.",
    );
    t.play(ME, "t_spell", vec![]);
    let two = t.on_table(ME, "t_two").unwrap();
    let life = t.life(ME);
    t.attack(&[two]);
    t.settle();
    assert_eq!(t.size(two), (3, 3));
    t.block(&[]);
    t.main(6);
    assert_eq!(t.life(ME), life + 3);
}

#[test]
fn the_tokens_made_then_go_again() {
    let mut t = at_the_table(
        "You gain 1 life. Whenever you attack this turn, create two 1/1 red Warrior creature tokens that are tapped and attacking. Sacrifice them at the beginning of the next end step.",
    );
    t.play(ME, "t_spell", vec![]);
    let two = t.on_table(ME, "t_two").unwrap();
    t.attack(&[two]);
    t.settle();
    assert_eq!(t.tokens(ME), 2);
    t.block(&[]);
    t.main(6);
    assert_eq!(t.tokens(ME), 0);
}
