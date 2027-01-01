//! `magic-engine`: Deterministic, format-agnostic, AI-ready Magic: The Gathering rules engine.
//!
//! Pure Rust core (zero filesystem/network IO, zero clocks, zero async). All external bindings
//! (`magic-wasm`, `magic-py`, `magic-cli`, `magic-web`) interact through [`MatchSession`].

pub mod action;
mod aimed;
mod as_cast;
pub mod ask;
pub mod auto_tap;
mod banding;
mod became;
pub mod casting;
pub mod choices;
pub mod combat;
pub mod commander;
pub mod config;
mod copying;
pub mod costs;
pub mod determinize;
pub mod did;
pub mod dividing;
mod dungeons;
pub mod effects;
pub mod eval;
pub mod events;
pub mod faces;
mod fight_price;
pub mod filter;
mod given;
mod giver;
pub mod happened;
pub mod id;
mod inherent;
pub mod instead;
pub mod keywords;
pub mod layers;
pub mod legality;
mod life;
pub mod mana;
pub mod mana_from;
pub mod miracle;
pub mod observe;
pub mod payment;
mod picture;
pub mod pointing;
mod prepared;
pub mod prevention;
mod prices;
pub mod remembers;
pub mod replace;
pub mod replay;
pub mod rng;
pub mod sba;
pub mod session;
pub mod stack;
pub mod state;
mod suspend;
pub mod targets;
mod things;
pub mod triggers;
pub mod turn;
pub mod view;
pub mod world;
pub mod zones;

pub use action::*;
pub use auto_tap::*;
pub use casting::*;
pub use choices::*;
pub use combat::*;
pub use commander::*;
pub use config::*;
pub use costs::*;
pub use determinize::*;
pub use effects::*;
pub use eval::*;
pub use events::*;
pub use faces::*;
pub use filter::*;
pub use happened::{Happened, Named, OnStack, Resolution};
pub use id::*;
pub use keywords::*;
pub use layers::*;
pub use legality::*;
pub use mana::*;
pub use observe::*;
pub use replace::*;
pub use replay::*;
pub use rng::*;
pub use sba::*;
pub use session::*;
pub use stack::*;
pub use state::*;
pub use targets::*;
pub use triggers::*;
pub use turn::*;
pub use view::*;
pub use zones::*;

#[cfg(test)]
mod tests {
    use super::*;
    use magic_ir::{
        CardDef, CardDefId, CardLayout, CardTypeMask, Characteristics, ColorMask, FaceDef,
        IR_V2_VERSION, InternTables, IrV2Bundle, ManaCost, SupertypeMask,
    };
    use std::sync::Arc;

    #[test]
    fn generational_arena_invalidates_stale_handles() {
        let mut arena = ObjectArena::with_capacity(4);
        let id1 = arena.insert(10u32);
        assert_eq!(arena.get(id1), Some(&10));
        let id2 = arena.bump_generation(id1).unwrap();
        assert_eq!(arena.get(id1), None);
        assert_eq!(arena.get(id2), Some(&10));
        assert_eq!(arena.remove(id2), Some(10));
        assert!(arena.is_empty());
    }

    #[test]
    fn mulberry32_matches_ts_golden_vectors() {
        // Golden values recorded directly from peckhamr.com/src/lib/magic/runtime/random.ts (seed = 42).
        let mut rng = RngState::mulberry32(42);
        let got: Vec<u32> = (0..5).map(|_| rng.next_u32()).collect();
        assert_eq!(
            got,
            vec![2581720956, 1925393290, 3661312704, 2876485805, 750819978]
        );

        let mut shuf_rng = RngState::mulberry32(42);
        let mut deck: Vec<u32> = (0..12).collect();
        shuf_rng.shuffle(&mut deck);
        assert_eq!(deck, vec![2, 0, 5, 10, 9, 11, 3, 1, 6, 8, 4, 7]);
    }

    #[test]
    fn match_session_skeleton_boots_and_concedes() {
        let bundle = IrV2Bundle {
            quoted: Default::default(),
            ir_version: IR_V2_VERSION,
            source_compiler_version: 46,
            tables: InternTables::default(),
            cards: vec![CardDef {
                oracle_id: "synth_wastes".into(),
                compiler_version: 46,
                text_hash: "00000000".into(),
                name: "Synth Wastes".into(),
                layout: CardLayout::Normal,
                faces: vec![FaceDef {
                    name: "Synth Wastes".into(),
                    characteristics: Characteristics {
                        mana_cost: ManaCost::default(),
                        types: CardTypeMask::LAND,
                        subtypes: smallvec::SmallVec::new(),
                        supertypes: SupertypeMask::BASIC,
                        colors: ColorMask::empty(),
                        color_indicator: None,
                        pt: None,
                        loyalty: None,
                        defense: None,
                    },
                    abilities: vec![],
                    has_read_ahead: false,
                    prototype_spec: None,
                    cleaved_spell_spec: None,
                    fused_spell_spec: None,
                    gift_promised_spell_spec: None,
                    counts_which_mana: false,
                    as_cast: Vec::new(),
                }],
                fully_supported: true,
                not_planned: None,
            }],
            decks: vec![],
        };
        let db = Arc::new(magic_ir::CardDatabase::from_bundle(bundle).unwrap());
        let deck = DeckSpec {
            commanders: vec![],
            mainboard: vec![CardDefId(0); 60],
            sideboard: vec![],
        };
        let mut session = MatchSession::new(
            db,
            GameConfig::standard_1v1(),
            vec![deck.clone(), deck],
            1234,
        )
        .unwrap();
        assert_eq!(session.current_actor(), Some(PlayerId(0)));
        let vm = session.view_model(Some(PlayerId(0)));
        assert_eq!(vm.players.len(), 2);
        let out = session.apply_action(PlayerId(0), Action::Concede).unwrap();
        assert_eq!(
            out.decision,
            DecisionState::GameOver {
                winner: Some(PlayerId(1))
            }
        );
    }
}
