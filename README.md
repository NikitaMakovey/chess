# Explainable Chess

A chess web app written in Rust that runs entirely in the browser (WASM). You can play against
an AI or watch two AIs play each other while the UI shows *how each one thinks*: the eval
broken down by term, the candidate moves it rejected and why, the line it expects, and how
it reads its opponent. The point is explainability, not playing strength.

> **Status:** milestone 1 of 6 is done: the workspace and the `chess-core` rules library.
> The engine, arena, web UI and worker come in later milestones.

## Workspace

```
chess/
├─ crates/
│  └─ chess-core/   # rules only: no UI, no engine. Pure, deterministic, wasm-compatible
├─ .github/workflows/ci.yml
└─ README.md
```

Planned: `engine` (Engine trait, eval with breakdown, alpha-beta, MCTS, `Thought`),
`arena` (native engine-vs-engine CLI), `web` (Leptos CSR app), `worker` (Web Worker entry).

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

## Running locally

Requires stable Rust (edition 2024, MSRV 1.85).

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

The web app (`trunk serve`), build and deploy instructions will be added with milestones 4–6.

## License

MIT (see `LICENSE`).
