mod aimed;
pub mod error;
pub mod in_words;
pub mod input;
pub mod intern;
pub mod lexer;
mod names;
pub mod normalize;
pub mod not_planned;
mod others;
pub mod overrides;
pub mod parser;
pub mod parts;
mod points_at_nothing;
mod quoted;
pub mod support;
pub mod unread_words;
mod works_in;

use magic_ir::{CardDef, DeckDef, IR_V2_VERSION, IrV2Bundle};

pub use error::CompileError;
pub use input::{
    NON_GAME_LAYOUTS, RawCardInput, RawFaceInput, ScryfallJsonCard, ScryfallJsonFace,
    build_characteristics, derive_colors_from_mana_cost, effective_layout, get_card_faces,
    is_non_game_layout, normalize_scryfall_card, parse_card_layout,
};
pub use intern::{IdRemapper, InternRemap, Interner, normalize_counter_name, remap_card_ids};
pub use lexer::{ManaSymbolKind, Punct, SignedPart, Token, TokenCursor, TokenKind, tokenize};
pub use normalize::{
    NormalizedFace, NormalizedLine, NormalizedSentence, hash_text, is_ability_or_flavor_word,
    normalize_face, replace_self_references, self_names, source_text,
    split_quoted_sentence_endings, split_sentences, strip_reminder_text,
};
pub use overrides::{OverrideCardEntry, resolve_override};
pub use support::{
    CardSupportReport, Templater, UnsupportedAbilityKind, UnsupportedAbilityReport,
    build_templater, definition_support_report, extract_unparsed_fragments, unsupported_kind_label,
};

/// Compiler version matching TS `export-ir-v2.ts` IR v2 ground truth.
pub const COMPILER_VERSION: u32 = 46;

/// Compiles a single card into a [`CardDef`], checking hash-gated overrides before lexing/parsing.
pub fn compile_card(card: &RawCardInput, interner: &mut Interner) -> Result<CardDef, CompileError> {
    interner.note_made_up_subtypes(card);
    let src = source_text(card);
    let text_hash = hash_text(&src);
    if let Some(overridden) =
        overrides::resolve_override(&card.oracle_id, &text_hash, &card.name, interner)?
    {
        return Ok(overridden);
    }
    parser::compile_faces(card, &text_hash, interner)
}

/// What nobody read on these cards, those with harmless words too. For looking through.
pub fn unread_words(
    cards: &[RawCardInput],
) -> Result<Vec<Vec<unread_words::Unread>>, CompileError> {
    let mut interner = Interner::for_cards(cards);
    let all = cards.iter().map(|c| compile_card(c, &mut interner));
    let mut compiled = all.collect::<Result<Vec<_>, _>>()?;
    quoted::compile_all(&mut compiled, &mut interner);
    Ok(unread_words::find(cards, &compiled, &interner))
}

/// Every ability of these cards that points at something that can't be there: which card, why, and
/// what the ability says. For looking through.
pub fn points_at_nothing(
    cards: &[RawCardInput],
) -> Result<Vec<(&str, &'static str, String)>, CompileError> {
    let mut interner = Interner::for_cards(cards);
    let mut out = Vec::new();
    for card in cards {
        let mut said = Vec::new();
        let def = parser::card::compile_faces_and_say(card, "", &mut interner, &mut said)?;
        for text in def
            .faces
            .iter()
            .flat_map(|f| &f.abilities)
            .flat_map(quoted::given)
        {
            parser::card::compile_quoted_and_say(&text, &mut interner, &mut said);
        }
        out.extend(
            said.into_iter()
                .map(|(why, text)| (card.name.as_str(), why, text)),
        );
    }
    Ok(out)
}

/// What keeps these cards from being automatic: which card, and one thing about it. All of them if no
/// names are given.
pub fn why_not(
    cards: &[RawCardInput],
    names: &[String],
) -> Result<Vec<(String, String)>, CompileError> {
    let mut interner = Interner::for_cards(cards);
    let asked = |c: &&RawCardInput| names.is_empty() || names.contains(&c.name);
    let cards: Vec<RawCardInput> = cards.iter().filter(asked).cloned().collect();
    let mut out = Vec::new();
    let mut compiled = Vec::new();
    for card in &cards {
        let mut said = Vec::new();
        parser::card::compile_faces_and_say(card, "", &mut interner, &mut said)?;
        let def = compile_card(card, &mut interner)?;
        let mut why: Vec<String> = Vec::new();
        for ability in def.faces.iter().flat_map(|f| &f.abilities) {
            why.extend(quoted::stops(ability));
            for text in quoted::given(ability) {
                let given = parser::card::compile_quoted_and_say(&text, &mut interner, &mut said);
                why.extend(given.iter().flat_map(quoted::stops));
            }
        }
        for face in &def.faces {
            let other_ways = [
                &face.cleaved_spell_spec,
                &face.gift_promised_spell_spec,
                &face.fused_spell_spec,
            ];
            why.extend(other_ways.into_iter().flatten().flat_map(quoted::unread));
        }
        why.extend(said.into_iter().map(|(why, _)| format!("points at: {why}")));
        why.sort();
        why.dedup();
        out.push(why);
        compiled.push(def);
    }
    quoted::compile_all(&mut compiled, &mut interner);
    let words = unread_words::find(&cards, &compiled, &interner);
    for (why, def) in out.iter_mut().zip(&compiled) {
        // It's put in its place only now.
        why.retain(|w| !(def.fully_supported && w.ends_with(".keep_this_ability")));
    }
    for (why, words) in out.iter_mut().zip(words) {
        let words = words.iter().filter(|w| !w.is_harmless());
        why.extend(words.map(|w| format!("nobody reads: {} [{}] {}", w.before, w.words, w.after)));
    }
    for (why, def) in out.iter_mut().zip(&compiled) {
        if why.is_empty() && !def.fully_supported && def.not_planned.is_none() {
            why.push("something it gives isn't read".into());
        }
    }
    let all = cards.into_iter().zip(out);
    Ok(all
        .flat_map(|(c, why)| why.into_iter().map(move |w| (c.name.clone(), w)))
        .collect())
}

/// Compiles a slice of cards into a deterministic [`IrV2Bundle`] with lexicographically sorted
/// `InternTables` and `(oracle_id, name)`-sorted `CardDef`s.
pub fn compile_bundle(
    cards: &[RawCardInput],
    decks: Vec<DeckDef>,
) -> Result<IrV2Bundle, CompileError> {
    let mut interner = Interner::for_cards(cards);
    let mut compiled = Vec::with_capacity(cards.len());
    for card in cards {
        compiled.push(compile_card(card, &mut interner)?);
    }

    let mut quoted = quoted::compile_all(&mut compiled, &mut interner);
    unread_words::mark(cards, &mut compiled, &interner);
    for (raw, card) in cards.iter().zip(&mut compiled) {
        if !card.fully_supported {
            card.not_planned = not_planned::reason(raw).map(str::to_string);
        }
    }

    compiled.sort_by(|a, b| {
        a.oracle_id
            .cmp(&b.oracle_id)
            .then_with(|| a.name.cmp(&b.name))
    });

    let (tables, remap) = interner.into_sorted_tables_and_remap()?;
    for c in &mut compiled {
        remap_card_ids(c, &mut remap.clone())?;
    }
    for e in &mut quoted.emblems {
        remap_card_ids(e, &mut remap.clone())?;
    }
    for ab in quoted.abilities.values_mut().flatten() {
        intern::remap_ability_ids(ab, &mut remap.clone())?;
    }

    Ok(IrV2Bundle {
        quoted,
        ir_version: IR_V2_VERSION,
        source_compiler_version: COMPILER_VERSION,
        tables,
        cards: compiled,
        decks,
    })
}
