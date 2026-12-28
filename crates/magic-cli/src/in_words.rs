//! `in-words`: cards written back in English, under their own text.

use std::collections::BTreeMap;
use std::path::Path;

use magic_compiler::RawCardInput;
use magic_ir::{CardDatabase, CardDef};

use crate::load_scryfall_cards;

/// One line of a card, with everything it was compiled to.
struct Line {
    text: String,
    /// What to compare it with.
    compared: String,
    words: Vec<String>,
}

fn lines_in_words(db: &CardDatabase, card: &CardDef, raw: &RawCardInput) -> Vec<Line> {
    let said = magic_compiler::in_words::card(db, card);
    let mut out: Vec<Line> = Vec::new();
    for (i, face) in magic_compiler::get_card_faces(raw).iter().enumerate() {
        let legend = card
            .faces
            .get(i)
            .is_some_and(|f| magic_compiler::input::is_character_legend(&f.characteristics));
        let read = magic_compiler::normalize_face(&face.name, &face.oracle_text, legend);
        let starts: Vec<u32> = read.lines.iter().map(|l| l.span.start).collect();
        let line_of = |at: u32| starts.iter().rposition(|s| *s <= at).unwrap_or(0);
        for (n, line) in read.lines.iter().enumerate() {
            let mine: Vec<_> = said
                .iter()
                .filter(|s| s.face == i && line_of(s.span.start) == n)
                .collect();
            // A keyword brings the ability it stands for along. The card only has the keyword.
            let low = line.text.to_lowercase();
            let mut keywords = mine.iter().filter(|s| s.is_keyword);
            let only_keywords = !low.contains(": ")
                && keywords.any(|s| {
                    let name = s.words.split(' ').next().unwrap_or("?");
                    low.starts_with(name)
                        || (s.words.contains("cycling") && low.contains("cycling"))
                });
            let quotes = line.text.contains('"');
            let here = mine.iter().filter(|s| match only_keywords {
                true => s.is_keyword,
                false => quotes || !s.goes_without_saying,
            });
            let compared = here.map(|s| match quotes {
                true => s.words.clone(),
                // What a keyword stands for, when the card only gives the keyword.
                false => s.words.split('"').step_by(2).collect(),
            });
            let compared = compared.collect::<Vec<_>>().join(" ");
            let words: Vec<_> = mine.iter().map(|s| s.words.clone()).collect();
            let text = line.text.clone();
            match out.last_mut() {
                // The next line of the same spell, or another choice.
                Some(before) if words.is_empty() && n > 0 => before.text += &format!("\n  {text}"),
                _ => out.push(Line {
                    text,
                    compared,
                    words,
                }),
            }
        }
    }
    out
}

pub fn print(
    input: &Path,
    names: &[String],
    differs: bool,
    count: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut cards = load_scryfall_cards(input, None)?;
    if !names.is_empty() {
        let named = |c: &RawCardInput| names.iter().any(|n| n.eq_ignore_ascii_case(&c.name));
        cards.retain(named);
    }
    let db = CardDatabase::from_bundle(magic_compiler::compile_bundle(&cards, Vec::new())?)?;
    let mut times: BTreeMap<String, usize> = BTreeMap::new();
    for raw in &cards {
        let Some(card) = db.id_by_oracle(&raw.oracle_id).and_then(|id| db.get(id)) else {
            continue;
        };
        if (differs || count) && !card.fully_supported {
            continue;
        }
        let mut lines = lines_in_words(&db, card, raw);
        let mut why = vec![String::new(); lines.len()];
        if differs || count {
            for (line, why) in lines.iter().zip(&mut why) {
                let d = magic_compiler::in_words::differs(&line.text, &line.compared);
                let lost = d.lost.iter().map(|w| format!("-{w}"));
                // "Flying" under "LEVEL 3+", or "4/4".
                let first = line.text.lines().next().unwrap_or_default();
                let bare = !first.contains(['.', ':', '"', '—']) || first.contains("+ |");
                let added = d.added.iter().filter(|_| !bare).map(|w| format!("+{w}"));
                let all: Vec<_> = lost.chain(added).collect();
                for w in &all {
                    *times.entry(w.clone()).or_default() += 1;
                }
                *why = all.join(" ");
            }
            let mut keep = why.iter().map(|w| !w.is_empty());
            lines.retain(|_| keep.next().unwrap());
            why.retain(|w| !w.is_empty());
        }
        if count || lines.is_empty() {
            continue;
        }
        let auto = if card.fully_supported {
            ""
        } else {
            "  (not automatic)"
        };
        println!("\n{}{auto}", card.name);
        for (line, why) in lines.iter().zip(&why) {
            println!("  {}", line.text);
            for w in &line.words {
                println!("    = {w}");
            }
            if !why.is_empty() {
                println!("    ! {why}");
            }
        }
    }
    let mut times: Vec<_> = times.into_iter().filter(|_| count).collect();
    times.sort_by_key(|(w, n)| (std::cmp::Reverse(*n), w.clone()));
    for (word, n) in times {
        println!("{n}\t{word}");
    }
    Ok(())
}
