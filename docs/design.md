# Design

How the engine is put together and the rules it keeps. What the crates are and how to run them: the [README](../README.md). Hard rules cases worth testing: [rules-tests.md](rules-tests.md).

## From card text to a game

```
Scryfall oracle-cards.jsonl  --magic-compiler-->  card IR  --magic-ir-->  cards.bin  -->  MatchSession (magic-engine)
```

**Only the compiler reads English.** The engine, the bindings and the AI work from the IR (`magic-ir`).

- The engine never looks at a card's text or decides anything by its name. Names count only where the rules compare names (the legend rule, "a card named ..."). Renaming a card changes nothing, which is why tests can use made-up cards.
- A card's IR depends on the card alone (and on joke cards' own types, below). What depends on the game stays symbolic (`Amount`, `PlayerRef`).
- **Nothing is dropped silently.** Text the compiler can't read, or a keyword the engine doesn't play, becomes `AbilityDef::Unsupported`, and the card isn't `fully_supported`. With `allow_guided_fallback`, a table can still play such a card and carry out the text by hand; without it, the deck is refused.

### The compiler

1. **Normalize** (`normalize.rs`): strip reminder text, turn the card's own name into `~`, split into abilities, modes, chapters and levels.
2. **Override** (`overrides.rs`): a few cards have hand-written IR in `data/overrides`. Each is tied to a hash of the card's text, so it stops applying when the text changes. Prefer teaching the parser.
3. **Tokenize** (`lexer.rs`) and **parse** (`parser/`): recursive descent, one file per kind of thing (costs, filters, effects, triggers, statics).
4. **Keywords** (`parser/keyword.rs`, `parser/shorthand.rs`): many are compiled from the sentence they stand for. `NOT_PLAYED` in `shorthand.rs` lists those nobody plays yet.
5. **Report** (`support.rs`): what wasn't understood, for the coverage numbers and for players.

What a card gives to something else (a token's "Sacrifice this token: Add {C}", a quote handed out until end of turn, an emblem) stays text on the card. `quoted.rs` compiles each such text once into `CardDatabase::quoted`, and the engine looks it up when it's given. Treasure, Food and the other tokens known by name are in `NAMED_TOKENS`. A keyword that stands for a sentence, like prowess, is given together with its sentence. 

**Where an ability works** (CR 113.6) is decided once the ability is read, in `works_in.rs`: from what it says, from what can only be paid or happen somewhere else, and from where it moves its own card. The parser doesn't have to think of it.

**What is a subtype** is a list, `subtypes.rs` in `magic-ir` (CR 205.3), and not whatever is capitalized. The compiler takes a word for a subtype only when it's on it, or on the type line of a card compiled with it: joke cards have types the rules don't. The engine offers "choose a creature type" from the same list, and a changeling is everything on it. A new set can bring types the rules get later. They have to be added there, and a card that names one isn't automatic until then.

**What "it" means** is decided in one place too, `parser/it.rs`. Everything the text speaks of goes on a list, with what it is and where it is by then: what the event is about, what the condition names, what the cost was paid with, targets, tokens, cards that were moved. "It", "that creature" and "them" are the last thing on it that the word fits and that this can be done to. If nothing fits, the card isn't automatic. `names.rs` keeps the names steps give to what they did something to.

**A card says when it isn't understood.** Whatever is missing counts as nothing or as 0 in a game, without a word, so three checks look for it. A card one of them finds something on isn't automatic: a spell or a rule that was only half read is left to the players, and what's triggered or activated does what it can.

- **Every word is read** (`unread_words.rs`). Each word is swapped for a nonsense one and the card is compiled again. If it still comes out the same, nobody read that word. Words that only say again what the rest says are in `harmless.txt`, each group with its reason. `magic-cli unread-words` lists the others.
- **Nothing points at nothing** (`points_at_nothing.rs`). A look at the finished card: is there an "it" in this event, an amount, an X? Can this be done to a spell? Is the card where the ability moves it from? `magic-cli points-at-nothing` lists what it finds.
- **Written back in English** (`in_words/`). `magic-cli in-words cards.jsonl "Card Name"` prints each line of a card with what the engine will do for it. Words that matter and are on one side only show what was read but simplified: `--differs` lists those lines, `--count` the words. It's a tool for reading, not a gate. A part without words is printed as it is in ⟦⟧, so nothing is left out quietly, and ⟨⟩ says what "it" is.
- **The engine reads every part.** `tests/engine_reads_all.rs` reads the source of the card language and of the engine, and lists every variant and field no engine code looks at in `src/unread.txt`. When you teach the engine something, the test fails until the list is written again.

`magic-cli why` says for each card that isn't automatic which of these stopped it.

None of them sees a word that's recognized and then simplified, or a part that's read and done wrong. That's what [forge.md](forge.md) is for.

### `cards.bin`

`MTGC`, the IR version (u32, little-endian), a compression flag (0 raw, 1 zstd), then the cards, decks and name tables in `postcard`. Raw mode needs no C code, so it works in WebAssembly. Subtypes, counters and keywords are numbers into sorted tables, and types, colors and zones are bitmasks, so checking a filter hardly ever compares strings. The enums keep serde's default tagging because `postcard` can't read the others.

## The state

- **Objects live in an arena.** An `ObjectId` is an index and a generation. Changing zones raises the generation (CR 400.7), so a spell aimed at a creature that left and came back finds nothing. The one exception is a permanent spell resolving (CR 400.7d). Phasing isn't a zone change.
- **Who can still find a card that moved** is decided in `became.rs`: only the ability whose event, cost or own effect moved it, or that set up the one that's asking (CR 400.7e, f and j). What it was like before is a picture taken in `picture.rs` (CR 608.2h).
- **What an ability has done so far** is one list, `did.rs`, with an entry for each card, each player and each amount, and what was paid for it first. "That many", "this way" and "if you do" are questions about that list.
- **What a card means by "it"** is a `Ref`: this card, a target, what the event was about, what was sacrificed or revealed for it, the cards exiled with it. `things.rs` gives what a `Ref` means at the moment, each there or as it last was (CR 608.2h). Everything that compares asks there: "with the same name as that creature", "that shares a color with it".
- **One way between zones:** `zones.rs` moves every object, the stack included. That's where last-known information is kept and counters, damage and attachments are reset. A resolving spell stays on the stack until it's done (CR 608.2n).
- **Every change goes through a mutator** that marks what kind of thing changed (`DirtyMask`).
- **Power and toughness are signed and unclamped** until damage is dealt, and `None` for what isn't a creature (CR 107.1b, 208.3).

## Rules machinery

| Part | Where | How |
|---|---|---|
| Continuous effects (CR 613) | `layers/` | Layer by layer, by timestamp unless one effect depends on another (613.8, `deps.rs`). The result is cached until something it read is marked as changed. With `--features verify-layer-cache`, every cached answer is compared with a fresh one |
| Replacement and prevention (CR 614 to 616) | `replace.rs` | One pipeline for every event. Each effect applies once (614.5), in the order of 616.1: self-replacement, who controls it, copies, the rest. When several fit, the affected player chooses |
| Triggers (CR 603) | `events.rs`, `triggers.rs` | From events, with a look back before a batch of changes, so creatures that die together see each other. What enters together is told once all of it is there, so it sees each other too. Active player's first. What a trigger can ask about its event ("it", "that much", X) is one list, `EventKind::brings` in `magic-ir`, and the compiler reads it too. One event can be several times what a trigger waits for, or for "one or more" once, with how many (`occurrences`) |
| State-based actions (CR 704) | `sba.rs` | Repeated until nothing changes, before triggers go on the stack |
| What's legal | `legality.rs`, `targets.rs`, `costs.rs` | The same checks list the legal moves and refuse the illegal ones. "Can't" beats "can" (CR 101.2). For casting they look at the spell a card would be, not at the card: `as_the_spell` in `casting.rs` gives the game with it face down, bestowed, bargained or as its other half already (CR 601.3e, 708.4) |
| Turns, combat, stack | `turn.rs`, `combat.rs`, `dividing.rs`, `banding.rs`, `stack.rs` | What a resolving effect does is in `effects/`, step by step. Who divides a creature's combat damage and how much each can get is in `dividing.rs`, banding included (510.1c, 702.19b, 702.22j) |
| "You may cast it" | `effects/cast_now.rs` | Right then, while the effect resolves (CR 608.2g). The step picks the card, the effect waits for a normal cast without timing rules, and then the same step runs again |
| Copies | `copying.rs` | What a copy is, and the abilities it has on top (CR 707). They belong to what it is, so what copies the copy has them too. A copy has one face, a token that copies something double-faced has both (707.8a), and what copies something face down is a creature without a name (708.2). An Incubator token is made of both its sides (111.10i) |
| Prepared permanents | `prepared.rs` | The copy of the spell is an object in exile, like a token, for as long as its permanent is there and prepared (CR 723.3c) |
| The game's own abilities | `inherent.rs` | What the monarch and rad counters do. They have no source, and no card says it |
| Commander | `commander.rs` | Switched on by `GameConfig` |

**An effect asks, and starts again with the answer** (`ask.rs`). In the middle of an effect, `ask::which(...)?` gives the answer if there is one. If not, the effect stops there and the player is asked. Once it's answered, the game goes back to how it was before that step of the effect, and the step runs again with the answers so far. So it reads from top to bottom and never keeps track of how far it got. This works because a step does the same thing every time it runs. Everything a resolving effect needs to know is asked this way: what to choose, "you may", how to pay, which replacement effect goes first (CR 616.1), and what the players do by hand. A question (`ask::Question`) says what it's for, so whoever shows it never has to look inside the engine. Casting, combat and the turn itself still have prompts of their own. When every player chooses, nothing happens before the last one has (CR 101.4).

Text-changing effects (layer 3, CR 612), taking another player's turn, ante and subgames aren't there.

## Moves

A big decision is a series of small ones. Declaring attackers is one `AssignAttacker` per creature, a `JoinBand` where one joins a band, and then `ConfirmAttackers`, since "every way to attack with ten creatures" is too many moves to list, for a search or anyone else. `legal_actions()` lists what's possible now, and if one of those is then refused, that's a bug.

`DecisionState` says what the game waits for: mulligan, priority, casting, attackers, blockers, combat damage, a prompt, or nothing because it's over. Prompts come in a few shapes (`ChoiceRequest`): yes or no, choose objects, a mode, a number, an order, a replacement effect, or carry out this text by hand.

People click once, so a `MacroAction` bundles a whole attack, block or spell. It becomes the same small moves, and either all of them happen or none.

## `MatchSession`

Everything outside goes through this one type (`session.rs`): the CLI, WebAssembly, Python and [magic-web](https://peckhamr.com/magic). A new keyword or rule never needs a change in a binding.

- `legal_actions`, `apply_action`, `apply_macro_action`, `decision_info`: play
- `view_model`: what one player may see. Hidden cards are left out here, not by the caller
- `hover_breakdown`, `preview_auto_tap`: why a creature is a 5/5, and which lands would pay
- `watch`, `take_happened`: what a move did, for a game log
- `replay_log`, `from_replay`, `snapshot_bytes`, `from_snapshot`: keep a game and pick it up again
- `observe`, `determinize`: for an AI, below

## Determinism

The same decks, seed and moves give the same game, byte for byte, on every machine. Kept games are only their moves, so this can't break:

- No clock, no unseeded randomness and no `HashMap` order in anything that affects a game.
- The random numbers are part of the state (`rng.rs`): `SplitMix64` for games. `Mulberry32` is there for tests that need fixed numbers.
- A rules fix can change how an old game replays. Whoever keeps games should note the engine's commit with each one.

## Toward an AI

What's there:

- `observe(player)`: the game as numbers from that player's side, next to their legal moves.
- `determinize(player, rng)`: a copy of the game where everything that player can't know is dealt again at random. Nothing hidden may leak into it.
- In `magic-ai`: the `Agent` and `StateEvaluator` traits, a simple evaluator (life, cards and permanents) and a random player.
- In `magic-py`: `VecEnvCore`, many games stepped together. Python itself can only load a card database so far.

Not built yet, in the order planned: tree search over determinized games (ISMCTS) with one win chance per player, so it also works at a table of four; Python bindings for `VecEnvCore`; then a network trained on kept games and self-play, plugged in as a `StateEvaluator`.
