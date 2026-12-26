//! Automatic, planned or not planned: a card is one of the three.

use magic_compiler::input::{ScryfallJsonCard, normalize_scryfall_card};
use magic_compiler::{compile_bundle, not_planned};

fn support(card: serde_json::Value) -> (bool, Option<String>) {
    let raw: ScryfallJsonCard = serde_json::from_value(card).unwrap();
    let bundle = compile_bundle(&[normalize_scryfall_card(&raw)], vec![]).unwrap();
    let c = &bundle.cards[0];
    (c.fully_supported, c.not_planned.clone())
}

fn card(name: &str, text: &str, legal: &str) -> serde_json::Value {
    serde_json::json!({
        "name": name, "oracle_text": text, "type_line": "Artifact", "layout": "normal",
        "mana_cost": "{1}", "set_type": "expansion", "legalities": { "commander": legal },
    })
}

#[test]
fn a_card_is_one_of_three() {
    let odd = "Frobnicate the gizmo.";
    assert_eq!(
        support(card("Test A", "{T}: Draw a card.", "legal")),
        (true, None)
    );
    assert_eq!(support(card("Test B", odd, "legal")), (false, None));
    assert_eq!(support(card("Test C", odd, "banned")), (false, None));
    let (done, why) = support(card("Mindslaver", odd, "legal"));
    assert!(!done && why.unwrap().contains("another player's turn"));
    let (_, why) = support(card("Test D", odd, "not_legal"));
    assert_eq!(why.unwrap(), "It isn't allowed in Commander");
    let (_, why) = support(card("Test E", "Put a name sticker on it.", "not_legal"));
    assert_eq!(why.unwrap(), "It needs stickers", "the first that fits");
    let (_, why) = support(card(
        "Test F",
        "Reveal a card you own from outside the game.",
        "legal",
    ));
    assert!(why.unwrap().contains("outside the game"));
    let learn = "Frobnicate. (You may reveal a Lesson card from outside the game.)";
    assert_eq!(support(card("Test G", learn, "legal")), (false, None));
    // What works, works, whatever the list says.
    assert_eq!(
        support(card("Shahrazad", "{T}: Draw a card.", "banned")),
        (true, None)
    );
}

#[test]
fn nobody_is_on_the_list_twice() {
    let mut all: Vec<&str> = not_planned::names().collect();
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n);
}
