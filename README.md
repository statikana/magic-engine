# magic-engine

A Magic: The Gathering rules engine in Rust. It reads card text into a small language of its own, plays by the Comprehensive Rules, and plays the same game twice when given the same seed and moves. It runs [peckhamr.com/magic](https://peckhamr.com/magic). The lobbies, the table and the server around it are another repo, `magic-web`.

- **Cards:** 35,132 (December 2026), each one of three things. 22,696 play by themselves. 10,084 should one day, and say what they can't do yet. 2,352 aren't planned: taking someone else's turn, jokes, digital-only cards and the like, each with its reason in [not_planned.txt](crates/magic-compiler/src/not_planned.txt).
- **Formats:** two to eight players, with or without Commander.

How it works: [docs/design.md](docs/design.md). Hard rules cases to test: [docs/rules-tests.md](docs/rules-tests.md). Checking cards against another engine: [docs/forge.md](docs/forge.md).

| Crate | What |
|---|---|
| `crates/magic-ir` (intermediate representation) | The language cards are compiled to, and the `cards.bin` file |
| `crates/magic-compiler` | From card text to that language |
| `crates/magic-engine` | The rules. Everything outside uses its `MatchSession` |
| `crates/magic-cli` | Builds and inspects `cards.bin` |
| `crates/magic-wasm` | The engine for browsers, without the compiler |
| `crates/magic-ai` | What a computer player needs: a simple evaluator and a random player. No search yet |
| `crates/magic-py` | The start of Python bindings, for training |
| `e2e/` | Tests that use the engine from outside, the way an app does |

## Use it

```bash
cargo test --workspace
cargo bench -p magic-engine --bench engine_perf

# Card data isn't included: get Scryfall's "oracle-cards" bulk file
cargo run --release -p magic-cli -- build-db oracle-cards.jsonl.gz --out cards.bin
cargo run --release -p magic-cli -- inspect-db cards.bin

# Play every card once and list what looks wrong (two minutes)
cargo run --release -p magic-cli --example every-card -- cards.bin oracle-cards.jsonl
# Play every card eight times and list what resolves without ever doing anything (an hour)
cargo run --release -p magic-cli --example every-card -- cards.bin oracle-cards.jsonl --nothing
# Before a change that isn't meant to change any card, write down what each one does. After it, see
# which do something else (five minutes each)
cargo run --release -p magic-cli --example every-card -- cards.bin oracle-cards.jsonl --record before.zst
cargo run --release -p magic-cli --example every-card -- cards.bin oracle-cards.jsonl --against before.zst
```

## Card data and license

This repo holds no card text, art or data from Wizards of the Coast or Scryfall, and its tests use made-up cards. The code is under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), whichever you prefer.
