# mtg-engine

A Magic: The Gathering rules engine in Rust. It reads card text into a small language of its own, plays by the Comprehensive Rules, and plays the same game twice when given the same seed and moves. It runs [peckhamr.com/magic](https://peckhamr.com/magic).

- **Cards:** 23,275 of 35,132 play by themselves (December 2026). The others say what they can't do.
- **Formats:** two to eight players, with or without Commander.

How it works: [docs/design.md](docs/design.md). Hard rules cases to test: [docs/rules-tests.md](docs/rules-tests.md). Checking cards against another engine: [docs/forge.md](docs/forge.md).

| Crate | What |
|---|---|
| `crates/mtg-ir` | The language cards are compiled to, and the `cards.bin` file |
| `crates/mtg-compiler` | From card text to that language |
| `crates/mtg-engine` | The rules. Everything outside uses its `MatchSession` |
| `crates/mtg-cli` | Builds and inspects `cards.bin` |
| `crates/mtg-wasm` | The engine for browsers, without the compiler |
| `crates/mtg-ai` | What a computer player needs: a simple evaluator and a random player. No search yet |
| `crates/mtg-py` | The start of Python bindings, for training |
| `e2e/` | Tests that use the engine from outside, the way an app does |

## Use it

```bash
cargo test --workspace
cargo bench -p mtg-engine --bench engine_perf

# Card data isn't included: get Scryfall's "oracle-cards" bulk file
cargo run --release -p mtg-cli -- build-db oracle-cards.jsonl.gz --out cards.bin
cargo run --release -p mtg-cli -- inspect-db cards.bin

# Play every card once and list what looks wrong (two minutes)
cargo run --release -p mtg-cli --example every-card -- cards.bin oracle-cards.jsonl
```

## Card data and license

This repo holds no card text, art or data from Wizards of the Coast or Scryfall, and its tests use made-up cards. The code is under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), whichever you prefer.
