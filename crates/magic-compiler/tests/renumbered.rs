//! Names of counters, keywords and subtypes are numbers in the card language, and get new ones when
//! the cards are put together (`intern.rs`). A field forgotten there means some other counter.

use std::path::Path;

#[test]
fn every_number_of_a_name_is_renumbered() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let renumbers = std::fs::read_to_string(here.join("src/intern.rs")).unwrap();
    let names = |field: &str| {
        let mut words = renumbers.split(|c: char| !c.is_alphanumeric() && c != '_');
        words.any(|w| w == field)
    };
    let mut forgotten = Vec::new();
    for file in std::fs::read_dir(here.join("../magic-ir/src")).unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        for line in text.lines().map(str::trim) {
            let field = line.strip_prefix("pub ").unwrap_or(line);
            let Some((field, kind)) = field.split_once(": ") else {
                continue;
            };
            let is_a_field = field.chars().all(|c| c.is_alphanumeric() || c == '_');
            let is_a_name = ["CounterId", "KeywordId", "SubtypeId"]
                .iter()
                .any(|id| kind.contains(id) && line.ends_with(','));
            if is_a_field && is_a_name && !names(field) {
                forgotten.push(format!("{field} in {}", path.display()));
            }
        }
    }
    assert!(forgotten.is_empty(), "not in intern.rs: {forgotten:#?}");
}
