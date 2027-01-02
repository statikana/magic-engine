# Checking against Forge

Our tests and our code share an author, so a rule read wrong is wrong in both. [Forge](https://github.com/Card-Forge/forge) is a rules engine somebody else wrote. Both put a card on the same board (`tools/forge/board.txt`) and play it. Forge picks its own targets and choices; ours tries all of them. What Forge ends up with has to be among our results.

```bash
tools/forge/run.sh cards.txt 6 cast > forge.out    # one name a line; or die, use, round
cargo run --release -p magic-cli --example against-forge -- cards.bin tools/forge/board.txt forge.out cast
```

It lists the cards that differ, with what sets the nearest result apart. Left out are those that differ only by chance (the random numbers moved), by how the cost was paid (delve, improvise) or in what is left on the table of a game that is over. The 2,157 cards in the starter decks, December 2026 (cards that call themselves automatic; the others say what's missing):

| | Same | Different |
|---|---|---|
| cast | 1,993 | 29, at first 111 |
| die | 887 | 2 |
| use | 332 | 4 |
| round | 2,036 | 12 |

About half of the differences left are noise. Each kind of mistake found has a test in `crates/magic-cli/tests/causes.rs`.

**Forge is a second opinion, not the answer.** It has bugs and makes its own design choices. For each difference, read the card's text and the Comprehensive Rules, and fix ours only where they say it's wrong, citing the rule in the test. Never copy how Forge does something: not its shortcuts, its automatic choices, what it asks or in what order, nor its names and wording. If the rules leave it open, it's Ryan's to decide.

Known noise:

- X, and what colors were spent. Snow mana, which isn't there.
- What a permanent notes as it enters (echo) or this turn (descended), because it was put there.
- Cards Forge plays although their text says they can't be cast now.
- A creature with a new name still has its old one in our list.

There are four situations: the card is **cast**; it's on the table and **dies**; its abilities are **used**; or it goes **round** once (it attacks unblocked, both turns pass, until my next combat). Not compared: blocking, other cards' triggers, and what needs a second card.
