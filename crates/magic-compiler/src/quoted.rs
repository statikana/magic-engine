//! What cards give to others in quotes: "gains "When this creature dies, draw a card"", a token with
//! "Sacrifice this creature: Add {C}", an emblem. The cards keep only the text, so all of them are
//! compiled here, once each, into a table the engine looks them up in.
//!
//! Also the last look at a finished card: whether it asks for something the engine doesn't do yet.
//! Then the card says so, instead of leaving that part out without a word.

use magic_ir::{
    AbilityDef, CardDef, HANDED_RULES, KeywordId, LayerMod, NAMED_TOKENS, Quoted, StaticBody,
    UnsupportedReason,
};
use serde_json::Value;

use crate::compile_card;
use crate::input::RawCardInput;
use crate::intern::Interner;
use crate::parser::card::{compile_quoted, unsupported_ability};
use crate::parser::shorthand::{Handed, handed};

/// Parts of an effect the engine has no code for: the effect, and the fields that ask for them.
/// Take one out when it's done, with a test that plays it.
const LEFT_OUT: &[(&str, &[&str])] = &[
    (
        "grant",
        &[
            "assigns_no_combat_damage_this_turn",
            "cant_be_blocked_by_opponents_creatures",
            "cant_block_self_this_turn",
            "exile_resolving_spell_to_linked",
            "gambit_combat_directive",
            "grant_suspend_if_missing",
            "grant_trigger_spell_sunburst",
            "must_block_self_this_turn",
            "pay_any_mana_for_damage",
            "pay_up_to_life_gained_mana_to_draw",
        ],
    ),
    (
        "animate",
        &[
            "choose_basic_land_type",
            "choose_color",
            "choose_creature_type",
        ],
    ),
    ("damage", &["soulfire_exile_damage_per_target"]),
    (
        "move",
        &[
            "choose_at_random_from_exiled_with_self",
            "leave_chosen_in_graveyard_rest_to_hand",
            "split_exiled_cost_cards_to_bottom_and_battlefield",
        ],
    ),
    ("phaseOut", &["cant_phase_in_while_source_controlled"]),
    (
        "putCounters",
        &[
            "allow_exile_counters",
            "cast_bolas_bonus_loyalty",
            "choose_counter_on_subject_and_add_one",
            "conditional_counter_on_type",
        ],
    ),
    ("attach", &["attach_equipment_from_self_lki"]),
    ("connive", &["for_each_convoking_creature_steps"]),
    (
        "copySpell",
        &[
            "copy_all_controlled_spells_and_other_abilities",
            "copy_event_ability",
            "copy_per_sacrificed_cost",
            "except_colors",
            "non_legendary",
        ],
    ),
    ("counterSpell", &["on_countered_steal_filter"]),
    (
        "forEachPlayerLoop",
        &["choose_object_to_bind", "exclude_attacked_last_combat"],
    ),
    (
        "partitionKeepByTypes",
        &[
            "all_types",
            "chooser_you",
            "nonland_only",
            "put_vow_counter",
        ],
    ),
    (
        "delayedTrigger",
        &["return_target_and_sacrificed_at_upkeep"],
    ),
    (
        "grantPlayer",
        &[
            "attack_tax_until_your_next_turn",
            "double_tokens_this_turn",
            "extra_loyalty_activations_this_turn",
            "flash_cast_condition",
            "next_creature_enters_with_plus_counters",
            "next_spell_cascade",
            "next_spell_cost_reduction_generic",
            "next_spell_types",
            "opponents_spells_cost_more_until_next_turn",
            "planar_action",
            "spend_mana_as_any_color_top_of_library",
            "steal_opponent_entering_creatures_until_eot",
        ],
    ),
    ("grantPlayFromExile", &["cast_spell_cost_tax_for_opponents"]),
    (
        "grantGraveyardCast",
        &["grant_adventure_until_end_of_next_turn"],
    ),
    ("castFree", &["at_random", "cast_any_number_from_exiled"]),
];

/// Compiles every ability that is given to something else, and marks the cards that give one
/// nobody can carry out.
pub(crate) fn compile_all(cards: &mut [CardDef], interner: &mut Interner) -> Quoted {
    let mut table = std::collections::BTreeMap::new();
    let mut emblems: Vec<CardDef> = Vec::new();
    let named = NAMED_TOKENS.iter().map(|(_, text)| text);
    for text in named.chain(&HANDED_RULES) {
        table.insert((*text).to_string(), compile_quoted(text, interner));
    }
    for card in cards {
        for face in &mut card.faces {
            let more: Vec<AbilityDef> = face
                .abilities
                .iter()
                .flat_map(|ab| said_by_static(ab, interner))
                .collect();
            face.abilities.extend(more);
        }
        for ab in card.faces.iter_mut().flat_map(|f| f.abilities.iter_mut()) {
            if matches!(ab, AbilityDef::Unsupported(_)) {
                card.fully_supported = false;
                continue;
            }
            let Ok(mut all) = serde_json::to_value(&*ab) else {
                continue;
            };
            let mut found = Found::default();
            if spell_out(&mut all, interner, &mut found.left_out) {
                match serde_json::from_value(all.clone()) {
                    Ok(more) => *ab = more,
                    Err(_) => found.left_out = true,
                }
            }
            walk(&all, &mut found);
            let mut missing = found.left_out;
            for text in found.texts_of_statics {
                table
                    .entry(text)
                    .or_insert_with_key(|t| compile_quoted(t, interner));
            }
            for emblem in found.emblems {
                let text = emblem.join("\n");
                if !emblems.iter().any(|e| e.oracle_id == text) {
                    emblems.push(emblem_card(&text, interner));
                }
                missing |= emblems
                    .iter()
                    .any(|e| e.oracle_id == text && !e.fully_supported);
            }
            for text in found.texts {
                let compiled = table
                    .entry(text)
                    .or_insert_with_key(|t| compile_quoted(t, interner));
                missing |= compiled.is_empty()
                    || compiled
                        .iter()
                        .any(|a| matches!(a, AbilityDef::Unsupported(_)));
            }
            if missing {
                let (text, span) = match &*ab {
                    AbilityDef::Activated(a) => (a.text.clone(), a.span),
                    AbilityDef::Triggered(t) => (t.text.clone(), t.span),
                    AbilityDef::Spell(s) => (None, s.span),
                    _ => (None, magic_ir::Span::default()),
                };
                *ab = unsupported_ability(
                    UnsupportedReason::Unparsed,
                    text.unwrap_or_default(),
                    span,
                    vec![span],
                );
                card.fully_supported = false;
            }
        }
    }
    table.retain(|_, abilities| {
        !abilities.is_empty()
            && !abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Unsupported(_)))
    });
    emblems.retain(|e| e.fully_supported);
    Quoted {
        abilities: table,
        emblems,
    }
}

fn emblem_card(text: &str, interner: &mut Interner) -> CardDef {
    let raw = RawCardInput {
        oracle_id: text.to_string(),
        name: "Emblem".to_string(),
        type_line: "Enchantment".to_string(),
        oracle_text: text.to_string(),
        ..Default::default()
    };
    let mut card = compile_card(&raw, interner).unwrap_or_else(|_| CardDef {
        oracle_id: text.to_string(),
        compiler_version: crate::COMPILER_VERSION,
        text_hash: String::new(),
        name: "Emblem".to_string(),
        layout: magic_ir::CardLayout::Normal,
        faces: Vec::new(),
        fully_supported: false,
    });
    card.fully_supported &= card.faces.iter().any(|f| !f.abilities.is_empty());
    // It has no types, colors or cost (CR 114.3).
    for f in &mut card.faces {
        f.characteristics.types = magic_ir::CardTypeMask::EMBLEM;
    }
    card
}

/// Keywords that stand for a sentence (see `parser::shorthand`), when they're given to something:
/// puts the sentences next to them, where the quoted abilities go. Says whether it added any.
fn spell_out(v: &mut Value, interner: &Interner, left_out: &mut bool) -> bool {
    let mut added = false;
    match v {
        Value::Object(m) => {
            for (key, x) in m {
                let into = match key.as_str() {
                    "grant" => Some("granted_ability_texts"),
                    "token" => Some("quoted_abilities"),
                    "spellGrantKeyword" => None,
                    _ => {
                        added |= spell_out(x, interner, left_out);
                        continue;
                    }
                };
                let mut lines = Vec::new();
                for id in x
                    .get("keywords")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    match handed_id(id, interner) {
                        Handed::Known => {}
                        Handed::Says(more) => lines.extend(more),
                        Handed::NotPlayed => *left_out = true,
                    }
                }
                if !lines.is_empty() {
                    match into
                        .and_then(|f| x.get_mut(f))
                        .and_then(Value::as_array_mut)
                    {
                        Some(texts) => {
                            texts.extend(lines.into_iter().map(Value::String));
                            added = true;
                        }
                        None => *left_out = true,
                    }
                }
                added |= spell_out(x, interner, left_out);
            }
        }
        Value::Array(a) => {
            for x in a {
                added |= spell_out(x, interner, left_out);
            }
        }
        _ => {}
    }
    added
}

fn handed_id(id: &Value, interner: &Interner) -> Handed {
    id.as_u64()
        .and_then(|id| u16::try_from(id).ok())
        .and_then(|id| interner.keyword_name(KeywordId(id)))
        .map_or(Handed::Known, handed)
}

/// "Creatures you control have prowess": the same static again, for each ability the keyword
/// stands for.
fn said_by_static(ab: &AbilityDef, interner: &mut Interner) -> Vec<AbilityDef> {
    let AbilityDef::Static(st) = ab else {
        return Vec::new();
    };
    let StaticBody::Continuous {
        modifier: LayerMod::AddKeywords { keywords, .. },
        ..
    } = &st.static_def.body
    else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for id in keywords {
        match interner.keyword_name(*id).map(handed) {
            Some(Handed::Says(more)) => lines.extend(more),
            Some(Handed::NotPlayed) => {
                let text = interner.keyword_name(*id).unwrap_or_default().to_string();
                return vec![unsupported_ability(
                    UnsupportedReason::Unparsed,
                    text,
                    st.span,
                    vec![st.span],
                )];
            }
            _ => {}
        }
    }
    let given: Vec<AbilityDef> = lines
        .iter()
        .flat_map(|text| compile_quoted(text, interner))
        .collect();
    given
        .into_iter()
        .map(|ability| {
            let mut st = st.clone();
            if let StaticBody::Continuous { modifier, .. } = &mut st.static_def.body {
                *modifier = LayerMod::GrantAbility {
                    ability: Box::new(ability),
                };
            }
            AbilityDef::Static(st)
        })
        .collect()
}

#[derive(Default)]
struct Found {
    texts: Vec<String>,
    /// Fine if they can't be compiled on their own: the card has them compiled.
    texts_of_statics: Vec<String>,
    emblems: Vec<Vec<String>>,
    left_out: bool,
}

fn walk(v: &Value, found: &mut Found) {
    match v {
        Value::Object(m) => {
            for (key, x) in m {
                let texts = |v: &Value| -> Vec<String> {
                    let all = v.as_array().into_iter().flatten();
                    all.filter_map(|t| t.as_str().map(str::to_string)).collect()
                };
                if matches!(key.as_str(), "granted_ability_texts" | "quoted_abilities") {
                    found.texts.extend(texts(x));
                }
                if key == "createEmblem" {
                    found
                        .emblems
                        .push(x.get("abilities").map(texts).unwrap_or_default());
                }
                // "Creatures you control have "..."" holds its ability itself, but it's also looked
                // for by its text, once its source is gone.
                if key == "grantAbility"
                    && let Some(a) = x.get("ability").and_then(|a| a.get("activated"))
                    && let Some(t) = a.get("text").and_then(Value::as_str)
                {
                    found.texts_of_statics.push(t.to_string());
                }
                if let Some((_, fields)) = LEFT_OUT.iter().find(|(op, _)| op == key) {
                    found.left_out |= fields.iter().any(|f| x.get(f).is_some_and(asks));
                }
                walk(x, found);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, found)),
        _ => {}
    }
}

/// Whether a field says anything but its default.
fn asks(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(_) => true,
    }
}
