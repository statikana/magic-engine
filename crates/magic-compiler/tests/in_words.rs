//! Compiled cards written back in English (`in_words`), and what gets lost on the way.

use magic_compiler::{RawCardInput, compile_bundle, in_words};
use magic_ir::{AbilityDef, CardDatabase, EffectOp, IrV2Bundle};

fn card(type_line: &str, text: &str) -> RawCardInput {
    let creature = type_line.contains("Creature");
    RawCardInput {
        oracle_id: "t_it".into(),
        name: "Test It".into(),
        mana_cost: "{1}{G}".into(),
        type_line: type_line.into(),
        oracle_text: text.into(),
        power: creature.then(|| "2".into()),
        toughness: creature.then(|| "2".into()),
        colors: vec!["G".into()],
        ..Default::default()
    }
}

fn compiled(type_line: &str, text: &str) -> IrV2Bundle {
    compile_bundle(&[card(type_line, text)], Vec::new()).unwrap()
}

fn said(bundle: IrV2Bundle) -> String {
    let db = CardDatabase::from_bundle(bundle).unwrap();
    let all = in_words::card(&db, &db.cards[0]);
    let all: Vec<_> = all.into_iter().map(|s| s.words).collect();
    all.join(" ")
}

#[test]
fn says_what_a_card_does() {
    let cases = [
        (
            "Instant",
            "Destroy target nonland permanent an opponent controls.",
            "destroy target nonland permanent an opponent controls.",
        ),
        (
            "Creature — Elf",
            "Whenever another nontoken creature you control enters, you may draw a card.",
            "whenever another nontoken creature you control enters, you may draw a card.",
        ),
        (
            "Sorcery",
            "Each opponent discards a card, then you gain 3 life.",
            "each opponent discards a card. gain 3 life.",
        ),
        (
            "Enchantment",
            "Creatures you control get +1/+1 and have trample.",
            "all creatures you control get +1/+1. all creatures you control have trample.",
        ),
    ];
    for (type_line, text, words) in cases {
        assert_eq!(said(compiled(type_line, text)), words, "{text}");
    }
}

/// "It" is explained, so a wrong one can be seen.
#[test]
fn says_what_it_is() {
    let text = "Tap target creature. It doesn't untap during its controller's next untap step.";
    let words = said(compiled("Instant", text));
    assert!(
        words.contains("it⟨target creature⟩ doesn't untap"),
        "{words}"
    );
}

/// What the sentence for an effect doesn't mention is printed behind it.
#[test]
fn leaves_nothing_out() {
    let mut bundle = compiled("Instant", "Destroy target creature.");
    assert_eq!(said(bundle.clone()), "destroy target creature.");
    let AbilityDef::Spell(spell) = &mut bundle.cards[0].faces[0].abilities[0] else {
        panic!("not a spell");
    };
    // An amount that "destroy" has no place for, and a field nobody wrote words for.
    spell.effect[0].amount = Some(Box::new(magic_ir::Amount::Const { n: 7 }));
    assert_eq!(said(bundle.clone()), "destroy target creature ⟦amount: 7⟧.");
    let AbilityDef::Spell(spell) = &mut bundle.cards[0].faces[0].abilities[0] else {
        panic!("not a spell");
    };
    spell.effect[0].amount = None;
    spell.effect[0].op = EffectOp::CounterSpell {
        replacement_zone: None,
        unless_pays_generic: None,
        on_countered_steal_filter: Some(Box::default()),
    };
    let words = said(bundle);
    assert!(
        !words.contains('⟦'),
        "an empty filter says nothing: {words}"
    );
}

#[test]
fn finds_a_word_that_got_lost() {
    let text = "Exile another target nontoken creature an opponent controls until end of turn.";
    let d = in_words::differs(text, "exile target creature until end of turn.");
    assert_eq!(d.lost, ["nontoken", "opponent", "other"]);
    assert!(d.added.is_empty(), "{:?}", d.added);
}

/// Other ways to say the same, and notes, aren't differences.
#[test]
fn the_same_in_other_words() {
    let same = [
        ("Draw two cards.", "draw 2 cards."),
        (
            "Destroy target creature you don't control.",
            "destroy target creature an opponent controls.",
        ),
        (
            "You may put a land card from your hand onto the battlefield.",
            "put up to 1 land card in your hand onto the battlefield.",
        ),
        (
            "Draw a card. (Any player may target you.)",
            "draw a card ⟨one opponent⟩.",
        ),
    ];
    for (text, words) in same {
        let d = in_words::differs(text, words);
        assert!(d.is_empty(), "{text}: {d:?}");
    }
}
