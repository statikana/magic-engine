//! Tier 1 Opaque-Box E2E Tests: Features F1–F4 (IR v2 Schema, Codec, TS Bridge, `magic-cli`, ``).
//!
//! Covers 20 tests: `T1-F01-01..05`, `T1-F02-01..05`, `T1-F03-01..05`, `T1-F04-01..05`.

use std::process::Command;

use magic_e2e::cli::{TempDir, repo_root, run_build_db, run_inspect_db};
use magic_e2e::synth::SynthBundleBuilder;
use magic_ir::{
    Amount, CardDatabase, CardTypeMask, ColorMask, CounterId, FilterFlags, IR_V2_VERSION,
    ManaColor, ManaCost, ManaPip, ReplacementWith, SupertypeMask, Zone, ZoneChangeMod, ZoneMask,
};

fn parse_decode_ms(stdout: &str) -> Option<f64> {
    for line in stdout.lines() {
        if let Some(rest) = line.trim().strip_prefix("Decode time:") {
            let num = rest.split_whitespace().next()?;
            return num.parse::<f64>().ok();
        }
    }
    None
}

// ============================================================================
// F1: `magic-ir` Schema & Codec Fixes (5 cases)
// ============================================================================

#[test]
fn t1_f01_01_integer_bitmask_json_serialization() {
    let cm = ColorMask::W | ColorMask::U;
    let ctm = CardTypeMask::CREATURE | CardTypeMask::ARTIFACT;
    let stm = SupertypeMask::LEGENDARY;
    let zm = ZoneMask::BATTLEFIELD;
    let ff = FilterFlags::UNBLOCKED_ATTACKER | FilterFlags::ARTIFACT_ENCHANTMENT_OR_TOKEN;

    let v_cm = serde_json::to_value(cm).unwrap();
    let v_ctm = serde_json::to_value(ctm).unwrap();
    let v_stm = serde_json::to_value(stm).unwrap();
    let v_zm = serde_json::to_value(zm).unwrap();
    let v_ff = serde_json::to_value(ff).unwrap();

    assert_eq!(
        v_cm,
        serde_json::json!(3u8),
        "ColorMask must serialize as integer"
    );
    assert_eq!(
        v_ctm,
        serde_json::json!(6u16),
        "CardTypeMask must serialize as integer"
    );
    assert_eq!(
        v_stm,
        serde_json::json!(2u8),
        "SupertypeMask must serialize as integer"
    );
    assert_eq!(
        v_zm,
        serde_json::json!(4u8),
        "ZoneMask must serialize as integer"
    );
    let expected_ff = (1u64 << 31) | (1u64 << 52);
    assert_eq!(
        v_ff,
        serde_json::json!(expected_ff),
        "FilterFlags must serialize as u64 integer"
    );

    assert_eq!(serde_json::from_value::<ColorMask>(v_cm).unwrap(), cm);
    assert_eq!(serde_json::from_value::<CardTypeMask>(v_ctm).unwrap(), ctm);
    assert_eq!(serde_json::from_value::<SupertypeMask>(v_stm).unwrap(), stm);
    assert_eq!(serde_json::from_value::<ZoneMask>(v_zm).unwrap(), zm);
    assert_eq!(serde_json::from_value::<FilterFlags>(v_ff).unwrap(), ff);
}

#[test]
fn t1_f01_02_mana_cost_parses_standard_hybrid_2brid_x_and_cp() {
    let mc = ManaCost::parse("{2}{X}{U/R}{G/P}{2/W}");
    assert_eq!(mc.generic, 2);
    assert_eq!(mc.x_count, 1);
    assert_eq!(
        mc.pips.as_slice(),
        &[
            ManaPip::Hybrid {
                a: ManaColor::U,
                b: ManaColor::R,
            },
            ManaPip::Phyrexian {
                color: ManaColor::G,
            },
            ManaPip::TwoBrid {
                color: ManaColor::W,
            },
        ]
    );
    assert_eq!(mc.mana_value(), 6);

    let cp = ManaCost::parse("{C/P}");
    assert_eq!(
        cp.pips.as_slice(),
        &[ManaPip::Phyrexian {
            color: ManaColor::C,
        }],
        "{{C/P}} must parse as ManaPip::Phyrexian {{ color: C }}"
    );
    assert_eq!(cp.mana_value(), 1);
}

#[test]
fn t1_f01_03_zone_change_mod_json_and_postcard_round_trip() {
    let mod_spec = ZoneChangeMod {
        to: Some(Zone::Battlefield),
        tapped: Some(true),
        counters: Some((CounterId(0), Box::new(Amount::Const { n: 2 }))),
        enter_under_opponent_control: true,
        ..Default::default()
    };
    let rw = ReplacementWith::ZoneChange {
        mod_spec: Box::new(mod_spec),
    };

    let json_val = serde_json::to_value(&rw).unwrap();
    let from_json: ReplacementWith = serde_json::from_value(json_val).unwrap();
    assert_eq!(from_json, rw);

    let pc_bytes = postcard::to_allocvec(&rw).unwrap();
    let from_pc: ReplacementWith = postcard::from_bytes(&pc_bytes).unwrap();
    assert_eq!(from_pc, rw);

    // Verify default ZoneChangeMod round-trips cleanly and does not encode nested Option ambiguity.
    let def_mod = ZoneChangeMod::default();
    let def_val = serde_json::to_value(&def_mod).unwrap();
    let def_obj = def_val
        .as_object()
        .expect("ZoneChangeMod must serialize as JSON object");
    assert!(def_obj.contains_key("opponent_discard_to_battlefield"));
    let def_pc = postcard::to_allocvec(&def_mod).unwrap();
    let def_back: ZoneChangeMod = postcard::from_bytes(&def_pc).unwrap();
    assert_eq!(def_back, def_mod);
}

#[test]
fn t1_f01_04_card_database_raw_and_zstd_round_trip() {
    let mut b = SynthBundleBuilder::new();
    let c0 = b.add_synth_basic_land("synth_land_w", "Synth Plains", "Plains", ManaColor::W);
    let c1 = b.add_synth_vanilla_creature("synth_bear", "Synth Bear", "{1}{G}", 2, 2);
    let c2 = b.add_synth_keyword_creature("synth_hawk", "Synth Hawk", "{1}{W}", 1, 2, &["flying"]);
    let c3 = b.add_synth_burn_instant("synth_bolt", "Synth Bolt", "{R}", 3);
    let c4 = b.add_synth_anthem_enchantment("synth_anthem", "Synth Anthem", "{1}{W}", 1, 1);
    let _ = (c0, c1, c2, c3, c4);
    b.intern_counter("+1/+1");
    b.add_deck(
        "synth_d1",
        "Synth Deck 1",
        &[],
        &[("synth_land_w", 20), ("synth_hawk", 4)],
    );
    b.add_deck(
        "synth_d2",
        "Synth Deck 2",
        &[],
        &[("synth_bear", 4), ("synth_bolt", 4)],
    );

    let db = CardDatabase::from_bundle(b.build_bundle()).unwrap();

    let raw = db.encode_raw().unwrap();
    assert_eq!(&raw[0..4], b"MTGC");
    assert_eq!(
        u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]),
        IR_V2_VERSION
    );
    assert_eq!(raw[8], 0);
    let dec_raw = CardDatabase::decode_bytes(&raw).unwrap();
    assert_eq!(dec_raw.cards, db.cards);
    assert_eq!(dec_raw.decks, db.decks);
    assert_eq!(dec_raw.id_by_oracle("synth_bolt"), Some(c3));
    assert_eq!(dec_raw.id_by_name("Synth Bear"), Some(c1));
    assert_eq!(
        dec_raw.keyword_name(dec_raw.keyword_id("flying").unwrap()),
        Some("flying")
    );

    let zst = db.encode_zstd(3).unwrap();
    assert_eq!(&zst[0..4], b"MTGC");
    assert_eq!(
        u32::from_le_bytes([zst[4], zst[5], zst[6], zst[7]]),
        IR_V2_VERSION
    );
    assert_eq!(zst[8], 1);
    let dec_zst = CardDatabase::decode_bytes(&zst).unwrap();
    assert_eq!(dec_zst.cards, db.cards);
    assert_eq!(dec_zst.decks, db.decks);
}

#[test]
fn t1_f01_05_magic_ir_no_default_features_wasm_safe_check() {
    let tmp = TempDir::new("f01_05");
    let root = repo_root();
    let out = Command::new("cargo")
        .args([
            "check",
            "--manifest-path",
            root.join("Cargo.toml").to_str().unwrap(),
            "-p",
            "magic-ir",
            "--no-default-features",
            "--target-dir",
            tmp.path().to_str().unwrap(),
        ])
        .output()
        .expect("failed to run cargo check -p magic-ir --no-default-features");
    assert!(
        out.status.success(),
        "cargo check -p magic-ir --no-default-features failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Also verify raw encode/decode path works cleanly without using zstd.
    let mut b = SynthBundleBuilder::new();
    b.add_synth_vanilla_creature("synth_raw_only", "Synth Raw", "{1}", 1, 1);
    let db = b.build_db();
    let raw = db.encode_raw().unwrap();
    let dec = CardDatabase::decode_bytes(&raw).unwrap();
    assert_eq!(dec.cards.len(), 1);
}

// ============================================================================
// F2: TS IR v2 Export Bridge (`export-ir-v2.ts`) (5 cases)
// ============================================================================

// ============================================================================
// F3: Binary Card DB Build & Verification (`magic-cli`) (5 cases)
// ============================================================================

#[test]
fn t1_f03_01_cli_build_db_zstd_mode() {
    let tmp = TempDir::new("f03_01");
    let mut b = SynthBundleBuilder::new();
    b.add_synth_basic_land("synth_plains", "Synth Plains", "Plains", ManaColor::W);
    b.add_synth_vanilla_creature("synth_bear", "Synth Bear", "{1}{G}", 2, 2);
    b.add_deck(
        "synth_d",
        "Synth Deck",
        &[],
        &[("synth_plains", 20), ("synth_bear", 4)],
    );

    let json_path = tmp.child("bundle.json");
    let bin_path = tmp.child("cards.bin");
    std::fs::write(
        &json_path,
        serde_json::to_string(&b.build_bundle()).unwrap(),
    )
    .unwrap();

    let res = run_build_db(&json_path, &bin_path, false, Some(3));
    assert!(res.success, "build-db failed: {}", res.stderr);
    assert!(
        res.stdout
            .contains("2 cards (2 fully supported, 0 not planned, 1 decks)"),
        "stdout={}",
        res.stdout
    );

    let bytes = std::fs::read(&bin_path).unwrap();
    assert_eq!(
        &bytes[0..9],
        &[
            b'M',
            b'T',
            b'G',
            b'C',
            magic_ir::IR_V2_VERSION as u8,
            0,
            0,
            0,
            1
        ]
    );
}

#[test]
fn t1_f03_02_cli_build_db_raw_mode() {
    let tmp = TempDir::new("f03_02");
    let mut b = SynthBundleBuilder::new();
    b.add_synth_vanilla_creature("synth_golem", "Synth Golem", "{3}", 3, 3);

    let json_path = tmp.child("bundle.json");
    let bin_path = tmp.child("raw.bin");
    std::fs::write(
        &json_path,
        serde_json::to_string(&b.build_bundle()).unwrap(),
    )
    .unwrap();

    let res = run_build_db(&json_path, &bin_path, true, None);
    assert!(res.success, "build-db --raw failed: {}", res.stderr);

    let bytes = std::fs::read(&bin_path).unwrap();
    assert_eq!(
        &bytes[0..9],
        &[
            b'M',
            b'T',
            b'G',
            b'C',
            magic_ir::IR_V2_VERSION as u8,
            0,
            0,
            0,
            0
        ]
    );
    let db = CardDatabase::decode_bytes(&bytes).unwrap();
    assert_eq!(db.cards.len(), 1);
    assert_eq!(db.cards[0].name, "Synth Golem");
}

#[test]
fn t1_f03_03_cli_inspect_db_summary_accuracy() {
    let tmp = TempDir::new("f03_03");
    let mut b = SynthBundleBuilder::new();
    b.add_synth_basic_land("synth_island", "Synth Island", "Island", ManaColor::U);
    b.add_synth_keyword_creature("synth_drake", "Synth Drake", "{2}{U}", 2, 2, &["flying"]);
    b.intern_counter("lore");
    b.add_deck(
        "synth_u",
        "Synth Blue",
        &[],
        &[("synth_island", 24), ("synth_drake", 4)],
    );

    let json_path = tmp.child("bundle.json");
    let bin_path = tmp.child("cards.bin");
    std::fs::write(
        &json_path,
        serde_json::to_string(&b.build_bundle()).unwrap(),
    )
    .unwrap();
    assert!(run_build_db(&json_path, &bin_path, false, None).success);

    let res = run_inspect_db(&bin_path, false);
    assert!(res.success, "inspect-db failed: {}", res.stderr);
    assert!(
        res.stdout.contains(&format!(
            "IR version:      v{} (source",
            magic_ir::IR_V2_VERSION
        )),
        "{}",
        res.stdout
    );
    assert!(
        res.stdout
            .contains("Cards:           2 (2 fully supported = 100.0%)"),
        "{}",
        res.stdout
    );
    assert!(
        res.stdout.contains("2 subtypes, 1 counters, 1 keywords"),
        "{}",
        res.stdout
    );
    assert!(res.stdout.contains("Bundled decks:   1"), "{}", res.stdout);
    assert!(
        parse_decode_ms(&res.stdout).is_some(),
        "expected Decode time in stdout"
    );
}

#[test]
fn t1_f03_04_cli_inspect_db_verify_precons_success() {
    let tmp = TempDir::new("f03_04");
    let mut b = SynthBundleBuilder::new();
    b.add_synth_basic_land("synth_swamp", "Synth Swamp", "Swamp", ManaColor::B);
    b.add_synth_vanilla_creature("synth_cmd_b", "Synth Baron", "{2}{B}{B}", 4, 4);
    b.add_synth_vanilla_creature("synth_imp", "Synth Imp", "{B}", 1, 1);
    b.add_deck(
        "synth_p1",
        "Synth Pod 1",
        &["synth_cmd_b"],
        &[("synth_swamp", 35), ("synth_imp", 64)],
    );
    b.add_deck(
        "synth_p2",
        "Synth Pod 2",
        &["synth_cmd_b"],
        &[("synth_swamp", 40), ("synth_imp", 59)],
    );

    let json_path = tmp.child("bundle.json");
    let bin_path = tmp.child("cards.bin");
    std::fs::write(
        &json_path,
        serde_json::to_string(&b.build_bundle()).unwrap(),
    )
    .unwrap();
    assert!(run_build_db(&json_path, &bin_path, false, None).success);

    let res = run_inspect_db(&bin_path, true);
    assert!(
        res.success,
        "inspect-db --verify-precons failed: {}",
        res.stderr
    );
    assert!(
        res.stdout.contains("0 missing, 0 unsupported"),
        "{}",
        res.stdout
    );
}

// ============================================================================
// F4: `TsReplayTrace` Schema & Deterministic TS Recorder (5 cases)
// ============================================================================
