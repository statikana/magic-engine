# XMage's tests as scenarios

[XMage](https://github.com/magefree/mage) has about 9,500 tests of real cards, written by other people over many years, mostly for bugs somebody ran into. They say plainly what's on the table, who does what in which step, and what has to be true afterwards. We take those facts and play them on our engine. XMage is under the MIT license; none of its code is here, and the scenarios stay out of this repository.

```bash
git clone --depth 1 https://github.com/magefree/mage.git
python3 -I tools/xmage/read_tests.py mage/Mage.Tests/src/test/java > scenarios.jsonl
cargo run --release -p magic-cli --example scenarios -- cards.bin scenarios.jsonl > result.txt
cargo run --release -p magic-cli --example scenarios -- cards.bin scenarios.jsonl PartOfAnId
```

The last one tells what happened in one of them. About two thirds of the tests can be read, and stderr says why the others can't.

Players do their moves in order, one each time they have priority in the right step. What the script leaves open, like targets, modes and payment, is tried each way, what it hints at first. If one way leads to what's expected, it's `same`. The other answers:

- `DIFFERENT`, with what isn't as expected in the way that came closest.
- `not automatic`, with the card. Then it isn't played. Sorted by card it's a list of what to teach next.
- `enters with something`, `not played`, `too many ways`: what this can't set up or finish.

**XMage is a second opinion, like [Forge](forge.md).** For each difference read the card and the Comprehensive Rules, and fix ours only where they say it's wrong, with the rule in the test. Write the test with made-up cards, and never copy how XMage does something.

Known noise: mana is paid automatically, so a land may be tapped that was meant for something else.
