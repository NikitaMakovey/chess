# Explainable Chess

A chess web app written in Rust that runs entirely in the browser (WASM). You can play against
an AI or watch two AIs play each other while the UI shows *how each one thinks*: the eval
broken down by term, the candidate moves it rejected and why, the line it expects, and how
it reads its opponent. The point is explainability, not playing strength.

> **Status:** milestones 1–4 of 6 are done: the `chess-core` rules library, the `engine` crate,
> the `arena` match runner, and the web app's Play mode (board, play against the AI through a
> Web Worker, move list, PGN export). Watch mode, the thinking panel, the eval graph and deployment
> come in later milestones.

## Workspace

```
chess/
├─ crates/
│  ├─ chess-core/   # rules only: no UI, no engine. Pure, deterministic, wasm-compatible
│  ├─ engine/       # Engine trait, Thought, eval with breakdown, alpha-beta, random
│  ├─ arena/        # native engine-vs-engine match runner (CLI)
│  ├─ worker/       # Web Worker that runs the engine, and its message protocol
│  └─ web/          # Leptos (client-side rendered) app, built with Trunk
├─ assets/pieces/   # the project's own piece SVGs (see the license file there)
├─ .github/workflows/ci.yml
└─ README.md
```

## chess-core

| Module | What it does |
|---|---|
| `types`, `bitboard` | `Square`, `Color`, `PieceKind`, `Piece`, `CastlingRights`, `Bitboard(u64)` |
| `attacks`, `magics` | Knight/king/pawn tables and magic-bitboard sliders. Built lazily once (`OnceLock`) to keep the wasm binary small |
| `zobrist` | Compile-time keys from a fixed seed. The en-passant file is hashed only when an ep capture is actually legal (FIDE-correct repetition) |
| `position` | Bitboards plus a mailbox, `make_move`/`unmake_move`, null move, incremental Zobrist |
| `movegen` | Legal-only generation using check and pin masks. `GenType::{All, Captures, Quiets, Tactical}`, `legal_moves_from(sq)` |
| `fen` | Strict parser with specific `FenError` variants. Never panics |
| `uci`, `san` | UCI and SAN output and parsing. The SAN parser is lenient: `0-0`, `e8Q`, `Ngf3`, `!?`, … |
| `game`, `status` | Game record: moves, per-move comments, tags, undo, outcome (mate, stalemate, threefold, 50-move, insufficient material, 5-fold, 75-move) |
| `pgn` | Export with comments and 80-column wrapping. Import handles NAGs, `;` comments, nested variations (skipped), `%` lines, BOM/CRLF and multi-game files |
| `perft` | `perft`, `perft_divide`, plus the `perft` debug binary |

Library code denies `unwrap`/`expect`/`panic` (`clippy`), and fuzz tests check that FEN, SAN,
UCI and PGN parsers return errors instead of panicking on hostile input.

## engine

| Module | What it does |
|---|---|
| `lib` | `Engine` trait: `think(pos, limits, on_update) -> Thought`, `set_history`, `new_game`, `stop_flag` |
| `limits` | `Limits { max_depth, max_time_ms, max_nodes }`, `Limits::for_level(1..=10)`, `StopFlag` |
| `thought` | `Thought`, `EvalTerm`, `Candidate` (serde) |
| `eval`, `pst` | Tapered evaluation with a per-term breakdown (material, piece placement, mobility, king safety, pawn structure, bishop pair, rook on open file) and percentage `Weights` |
| `search`, `tt`, `ordering` | Fail-soft negamax alpha-beta, quiescence, check extension, repetition (in-tree 2-fold, game-history 3-fold) / 50-move / insufficient-material draws; transposition table (16 MB default; no score cutoffs at already-repeated positions); TT move, MVV-LVA, killers |
| `alphabeta`, `random` | `AlphaBeta` (iterative deepening, streams a `Thought` per iteration) and `RandomEngine` (seeded) |
| `spec` | `EngineSpec`: engine factory from a string (`random`, `alphabeta`, `alphabeta:<personality>`; no personalities exist yet), `build()` / `build_with_seed(seed)` |
| `explain` | Template explanations built from search data: candidate reasons (term deltas along each line, material lost, mates, checks, threats), one-line summary, opponent read; shared term-to-phrase mapping |

Time is read through `web-time`, since `std::time::Instant` panics on `wasm32-unknown-unknown`.

## arena

A native match runner in the style of cutechess-cli: it plays engine-vs-engine games on several
threads, writes them to PGN with per-move engine comments and prints the score with an Elo
difference estimate. It is used to check that engine changes help and that levels are ordered
by strength.

```sh
cargo run --release -p arena -- --white alphabeta --black random --games 20 --level 3
cargo run --release -p arena -- --white alphabeta --black alphabeta --games 20 \
    --white-level 3 --black-level 5 --pgn levels.pgn
```

* **Engines:** `--white` is engine A and `--black` engine B, given as engine specs (`random`,
  `alphabeta`). Games are played in pairs from the same opening with colors swapped, so A plays
  White in odd-numbered games. Results are reported from A's point of view.
* **Limits per move:** `--time 200ms|1s|1.5s|250`, `--depth N`, `--nodes N` (combinable), or
  `--level 1..10` (`Limits::for_level`). Default: level 5. `--white-level` / `--black-level`
  override the shared limit for one engine.
* **Openings:** 16 built-in main lines (Italian, Ruy Lopez, Najdorf, French, Caro-Kann, QGD,
  King's Indian, English, ...), assigned round-robin to game pairs, or `--openings FILE` with one
  FEN or SAN move sequence per line (`#` comments; move numbers and a trailing result token are
  ignored, PGN `{}` comments are not supported). Without them deterministic engines would
  replay the same game.
* **Other options:** `--games N` (default 2), `--concurrency N` (default: CPU count), `--pgn PATH`
  (default `arena.pgn`), `--seed N` (seeds the random engine per game), `--max-plies N` (default
  400, opening moves included, then the game is adjudicated a draw), `--quiet`.
* **PGN:** one entry per game in game-number order, with `Round`, `White`/`Black` (engine specs),
  `TimeControl "-"` (no clock: limits are per move), `WhiteLimits`/`BlackLimits` (e.g.
  `"depth=3 movetime=600ms"`), `Opening`, `PlyCount` and `Termination` (`normal`,
  `adjudication`, `rules infraction`) tags. Engine moves carry cutechess-style comments, score from
  the mover's point of view in pawns (or `+M3`), depth and time, followed by the engine's
  summary: `{+0.80/3 0.00s; White is better (+0.8); White plans O-O and d3; ...}`. Opening moves
  have no comment. An adjudication note is appended to the last move's comment
  (`..., Draw by adjudication after 400 plies}`).
* **Statistics** (cutechess-cli formulas): score `(W + D/2)/N`, Elo `-400·log10(1/s − 1)`, a 95 %
  margin from the trinomial variance of the per-game score, LOS `½(1 + erf((W − L)/√(2(W + L))))`
  and the draw ratio. A margin is `inf` when the interval reaches a 0 % or 100 % score.

Sample output (`--white alphabeta --black alphabeta --games 20 --white-level 1 --black-level 2`):

```
Match: alphabeta (depth=1 movetime=200ms) vs alphabeta (depth=2 movetime=400ms), 20 games, concurrency 8, 16 openings
Game 5/20: alphabeta vs alphabeta 0-1 (checkmate, 102 plies) [opening: Scotch Game]
Score of alphabeta vs alphabeta: 0 - 1 - 0  [0.000] 1
...
Score of alphabeta vs alphabeta: 1 - 16 - 3  [0.125] 20
Results by color: White wins 7, Black wins 10, Draws 3
Elo difference: -338.0 +/- 325.3
LOS: 0.0 %
Draw ratio: 15.0 %
PGN written to arena.pgn
```

## Web app

The app runs entirely in the browser; there is no backend. It is a [Leptos](https://leptos.dev)
app with client-side rendering, built with [Trunk](https://trunkrs.dev). The engine runs in a
dedicated Web Worker (a second wasm module), so the UI never freezes while the AI thinks.

**Play mode:** choose your color (White, Black or random), the AI engine (`alphabeta` or
`random`) and its level (1–10); changes apply to the next game. Move by drag-and-drop or by
clicking a piece and then a target square. The board shows legal-move dots, the last move, the
selected piece and check, and offers a promotion picker. Undo takes back the AI's reply and your
move. Click a move in the list (or use ←/→) to view an earlier position. Export PGN downloads the
game with the AI's thought for each of its moves as a comment, in the same style as the arena:
`{+0.35/8 0.21s; summary}`.

### How it fits together

| Crate | Role |
|---|---|
| `chess-core` | Rules: move legality and highlights, SAN for the move list, game outcome, PGN export |
| `engine` | `AlphaBeta` / `RandomEngine`, `Limits::for_level`, `Thought` (serde) |
| `worker` | The worker's entry point and its `Session` (engine state between requests); the `ToWorker` / `FromWorker` messages; `EngineWorker`, the UI's handle to a worker |
| `web` | The Leptos components (board, top bar, status, move list, controls), the game model and the engine client |

Message flow between the UI and the worker (serde types, postcard-encoded, sent with
`postMessage`):

```
 UI thread (web)                                  Web Worker (worker)
 ───────────────                                  ───────────────────
 EngineWorker::spawn ──── loads engine-worker_loader.js ───▶ run()
                     ◀────────────── Ready ───────────────── (requests are queued until then)
 your move → ToWorker::Think { id, fen, history,
                               engine, limits, seed } ─────▶ Session::handle → engine.think
                     ◀── FromWorker::Update { id, thought }   (one per completed depth)
                     ◀── FromWorker::Done   { id, thought }   (or Error { id, message })
 play thought.best_move,
 keep the thought for the PGN comment
```

* Every request carries an `id`; the UI ignores replies to a request it no longer waits for.
* A search runs synchronously inside the worker, so undo or a new game during a search cancels
  it by terminating the worker (`Worker.terminate()`); a fresh one is started for the next request.
* If the worker fails to load, crashes, or does not answer within the search's time limit plus
  15 s, the UI shows an error banner; Undo or New game then starts a fresh worker.

### Run it locally

Requires [Trunk](https://trunkrs.dev) and the `wasm32-unknown-unknown` target (the target is
already listed in `rust-toolchain.toml`, so rustup installs it automatically):

```sh
cargo install trunk --locked
rustup target add wasm32-unknown-unknown   # only if you do not use rust-toolchain.toml

cd crates/web
trunk serve --open                         # dev server with live reload, http://127.0.0.1:8080
```

### Build

```sh
cd crates/web
trunk build --release                      # static site in crates/web/dist/
```

`dist/` contains `index.html`, the app (`web-*.js`, `web-*_bg.wasm`), the worker
(`engine-worker.js`, `engine-worker_bg.wasm`, `engine-worker_loader.js`) and the CSS. Asset
URLs are relative, so the folder can be served from any path of any static host. The app's wasm
is built with the size-optimised `wasm-release` profile (the Leptos book's settings); the worker
uses the normal release profile for search speed. Trunk runs `wasm-opt` on both.

## Running locally

Requires stable Rust (edition 2024). MSRV is 1.85 for the libraries and the arena, 1.88 for the
`web` crate (Leptos 0.8).

```sh
cargo test --workspace                  # includes all mandatory perft suites (~10 s)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check

# perft / divide debug tool
cargo run --release -p chess-core --bin perft -- --pos startpos --depth 6
cargo run --release -p chess-core --bin perft -- --pos kiwipete --depth 3 --divide
cargo run --release -p chess-core --bin perft -- --fen "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1" --depth 5
```

Named positions: `startpos`, `kiwipete`, `pos3`, `pos4`, `pos5`, `pos6`. `--divide` prints
`e2e4: 20` lines that can be diffed against Stockfish's `go perft`.

The web app has its own instructions [above](#web-app). Deploy instructions come with milestone 6.

## License

MIT (see `LICENSE`).
