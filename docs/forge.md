# Checking against Forge

Our tests and our code share an author, so a rule read wrong is wrong in both. [Forge](https://github.com/Card-Forge/forge) is a rules engine somebody else wrote. Both put a card on the same board (`tools/forge/board.txt`) and play it. Forge picks its own targets and choices; ours tries all of them. What Forge ends up with has to be among our results.

```bash
tools/forge/run.sh cards.txt 6 > forge.out    # one card's name a line; about 1,000 a minute
cargo run --release -p mtg-cli --example against-forge -- cards.bin tools/forge/board.txt forge.out
```

It lists the cards that differ, with what sets the nearest result apart. First try, December 2026, on the 2,157 cards in the starter decks: 1,870 the same, 168 different, 119 not compared.

**Forge is a second opinion, not the answer.** It has bugs and makes its own design choices. For each difference, read the card's text and the Comprehensive Rules, and fix ours only where they say it's wrong, citing the rule in the test. Never copy how Forge does something: not its shortcuts, its automatic choices, what it asks or in what order, nor its names and wording. If the rules leave it open, it's Ryan's to decide.

Known noise:

- Modal cards: `Duel.java` doesn't pick modes, so Forge does nothing.
- "Choose a creature type": Forge's player picks one, we may pick another.
- Shuffling, and anything at random.
- X, multikicker, delve and what colors were spent.

It only looks at casting the card and what happens right then. Attacking, dying, the next upkeep and activated abilities aren't compared yet.
