//! What something costs, who may pay it, and with what.

#[path = "table/mod.rs"]
mod table;

use magic_engine::Action;
use table::*;

/// CR 601.2f: "this spell costs {1} less to cast" does nothing for what the card can do later.
#[test]
fn a_cheaper_spell_isnt_a_cheaper_ability() {
    let less = "This spell costs {1} less to cast for each creature card in your graveyard.";
    let ability = "{2}: You gain 1 life.";
    let itself = "{3}: You gain 1 life. This ability costs {1} less to activate for each creature card in \
         your graveyard.";
    // How much the ability takes with one creature in the graveyard.
    for (ability, takes) in [(ability, 2), (itself, 2)] {
        let it = card(
            "t_it",
            "Test It",
            "{1}",
            "Artifact",
            &format!("{less}\n{ability}"),
        );
        let hand = ["t_it", "t_bear", "t_kill", "t_mana"];
        let mut t = Table::new(&[it, bear(), kill(), mana()], &[&hand, &["t_bear"]]);
        t.main(1);
        t.play(ME, "t_bear", vec![]);
        let at = object(t.on_table(ME, "t_bear").unwrap());
        t.play(ME, "t_kill", vec![at]);
        // The spell itself is free now.
        t.play(ME, "t_it", vec![]);
        let it = t.on_table(ME, "t_it").unwrap();
        t.mana(ME);
        t.activate(ME, it, &[]);
        t.drv.step(ME, Action::PayFromPool).unwrap();
        let pool = |t: &Table| -> u32 {
            let me = &t.drv.session.state().players()[0];
            me.mana_pool.iter().sum()
        };
        assert_eq!(pool(&t), 5 - takes, "{ability}");
        t.settle();
        assert_eq!(t.life(ME), 21);
    }
}
