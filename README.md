# Explainable Chess

A chess web app written in Rust that runs entirely in the browser (WASM). You can play against
an AI or watch two AIs play each other while the UI shows *how each one thinks*: the eval
broken down by term, the candidate moves it rejected and why, the line it expects, and how
it reads its opponent. The point is explainability, not playing strength.

> **Status:** all six milestones are done: the `chess-core` rules library, the `engine` crate
> (alpha-beta, MCTS, a random mover and four personalities), the `arena` match runner, and the
> web app (Play mode against the AI, Watch mode with the thinking panel, board arrows, eval
> graph and post-game review, share links and saved games), all running in the browser through
> Web Workers, deployable to any static host.

## Workspace

```
chess/
├─ crates/
│  ├─ chess-core/   # rules only: no UI, no engine. Pure, deterministic, wasm-compatible
│  ├─ engine/       # Engine trait, Thought, eval with breakdown, alpha-beta, MCTS, random, personalities
│  ├─ arena/        # native engine-vs-engine match runner (CLI)
│  ├─ worker/       # Web Worker that runs the engine, and its message protocol
│  └─ web/          # Leptos (client-side rendered) app, built with Trunk
├─ assets/pieces/   # the project's own piece SVGs (see the license file there)
├─ .github/workflows/
│  ├─ ci.yml        # fmt, clippy, tests, wasm builds, trunk build
│  └─ deploy.yml    # trunk build --release → GitHub Pages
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
| `mcts` | `Mcts`: Monte Carlo tree search (UCT) whose candidates show visit counts and win rates (see below) |
| `personality` | `Personality { name, description, weights }` presets: `balanced`, `aggressive`, `positional`, `materialist`; `personality::find(name)`, `personality::ALL` |
| `spec` | `EngineSpec`: engine factory from a string (`random`, `alphabeta[:<personality>]`, `mcts[:<personality>]`), `build()` / `build_with_seed(seed)`; serde as the same string |
| `explain` | Template explanations built from search data: candidate reasons (term deltas along each line, material lost, mates, checks, threats), one-line summary, opponent read; shared term-to-phrase mapping |

Time is read through `web-time`, since `std::time::Instant` panics on `wasm32-unknown-unknown`.

### MCTS

`Mcts` is the conventional UCT search for chess without a neural network, a different style of
thinking from alpha-beta:

* **Selection** by UCB1, `Q + C·sqrt(ln N / n)`, with `C = sqrt(2)/14 ≈ 0.1`. Values are
  evaluations squashed into 0..1, where a pawn is worth only about 0.14, so the textbook
  `sqrt(2)` spreads the visits almost evenly; the factor was picked with the arena (MCTS level 8
  vs alpha-beta level 2: `C` = 1.0 scored 5 %, 0.5 20 %, 0.1 38 %).
* **Expansion:** one new child per iteration (the next untried move in move-ordering order:
  captures by MVV-LVA first), as in classical UCT. Nodes live in a `Vec` arena capped at 16 MB
  (`Mcts::with_tree_size`); when it is full the tree stops growing and the search continues in it.
* **Evaluation:** random playouts are known to be useless in chess, so a new leaf is scored by a
  short quiescence search (at most 4 plies, then the static evaluation) over the same static
  evaluation as alpha-beta (with the personality's weights), converted to a win probability `1 / (1 + 10^(-cp/400))`. Checkmate and draws
  (stalemate, 50-move rule, insufficient material, repetition, game history via `set_history`)
  are exact: 0, 0.5 or 1.
* **Backpropagation** with the value flipped at every ply. No randomness: same input, same move.
* **MCTS-Solver** (Winands et al., 2008): mates are proven, not estimated. A node with a child
  where the opponent is mated is a proven win; a node whose every move loses by force is a proven
  loss. Proofs propagate up after each iteration and the search stops once the root is proven.
  Without it the win-probability curve saturates in won positions (every move of a +10 position
  is worth about 0.997) and the search cannot tell a mate from a waiting move. Draws are not
  proven, and the solver only finds mates inside the tree: long technical wins (KR vs K from far
  away) can still be shuffled into a 50-move or repetition draw.
* **Limits:** `max_nodes` = iterations; a depth `d` means `2^(d+6)` iterations (so
  `Limits::for_level(n)` gives 128 iterations at level 1, 2048 at level 5, 65 536 at level 10);
  `max_time_ms` as usual. The stop flag and the clock are polled every 64 iterations and inside
  the quiescence search.
* **Thought:** the move is a proven mate if there is one (the shortest found), else the most
  visited root child that is not a proven loss; the score is its win rate converted back to
  centipawns (clamped to about ±12 pawns) or a mate score when proven; `mate_in` for proven
  mates (the distance found, not necessarily the shortest);
  `depth` is the deepest node reached; `nodes` the number of iterations; the line follows the
  most visited child. Candidates are the most visited root moves, e.g. `Nc3: 651 visits (16%),
  win rate 58%; most explored, develops the knight` and `d4: 329 visits (8%), win rate 54%;
  rejected: win rate 4 points lower after ...e5 (most visited reply)`; equal visit counts say
  `tied for most explored` / `tied on visits`, proven mates `forces mate in 2`. The summary names the
  preference: `White is slightly better (+0.6); MCTS prefers Nc3 (16% of visits); White plans
  Nc3 and d4`. Breakdown and opponent read are shared with alpha-beta. A thought is streamed
  every 10 % of the iteration budget and at least every 100 ms.

### Personalities

A personality is data: a preset of evaluation `Weights` (percent per term), used by both
`alphabeta` and `mcts`. Terms not listed stay at 100 %.

| Personality | Weights |
|---|---|
| `balanced` (default) | every term 100 |
| `aggressive` | King safety 180, Mobility 160, Material 90 |
| `positional` | Pawn structure 170, Piece placement 160, Mobility 110 |
| `materialist` | Material 130, every other term 70 |

A side's King safety term includes the penalty for enemy pieces attacking its king zone, and the
evaluation is the difference between both sides, so weighting King safety up rewards attacking
the enemy king as much as it punishes exposing one's own.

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
  `alphabeta`, `mcts`, optionally with a personality: `alphabeta:aggressive`, `mcts:positional`). Games are played in pairs from the same opening with colors swapped, so A plays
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

### Sample results (milestone 6)

40 games each, default concurrency, built-in openings; scores from engine A's point of view.

| Engine A | Engine B | Limits | A: W - L - D | Score | Elo |
|---|---|---|---|---|---|
| `alphabeta:aggressive` | `alphabeta:positional` | level 3 | 15 - 22 - 3 | 0.412 | -61 ± 109 |
| `alphabeta:materialist` | `alphabeta` | level 3 | 15 - 19 - 6 | 0.450 | -35 ± 103 |
| `alphabeta:aggressive` | `alphabeta` | level 3 | 13 - 21 - 6 | 0.400 | -70 ± 104 |
| `alphabeta:positional` | `alphabeta` | level 3 | 16 - 18 - 6 | 0.475 | -17 ± 102 |
| `alphabeta` level 2 | `alphabeta` level 4 | per side | 0 - 38 - 2 | 0.025 | -636 |
| `mcts` level 3 | `mcts` level 6 | per side | 3 - 27 - 10 | 0.200 | -241 ± 113 |
| `mcts` | `alphabeta` | level 3 | 0 - 39 - 1 | 0.013 | -759 |
| `mcts` | `random` | level 3 | 40 - 0 - 0 | 1.000 | +inf |
| `mcts` level 10 | `alphabeta` level 2 | per side, 20 games | 9 - 4 - 7 | 0.625 | +89 ± 132 |

* Personalities play differently but none is clearly stronger: no personality result is
  significant at 40 games. On the engine test set of 12 middlegame positions (alpha-beta depth 4)
  `aggressive` picks a different move from `balanced` in 4, `positional` in 3, `materialist` in 1,
  and `aggressive` vs `positional` differ in 4.
* Levels are ordered for both engines.
* MCTS is much weaker than alpha-beta at the same level, as expected for UCT without a learned
  policy (level 3 is only 512 iterations), and beats the random mover every time. Its top level
  is a little stronger than alpha-beta level 2, but in 4 of its 7 draws there it stood 3 pawns
  or more ahead and drew by the 50-move rule, repetition or the ply limit: the mate was deeper
  than its tree (see MCTS-Solver above).

## Web app

The app runs entirely in the browser; there is no backend. It is a [Leptos](https://leptos.dev)
app with client-side rendering, built with [Trunk](https://trunkrs.dev). The engine runs in a
dedicated Web Worker (a second wasm module), so the UI never freezes while the AI thinks.

**Play mode:** choose your color (White, Black or random), the AI engine (`alphabeta`, `mcts`
or `random`), its personality (`balanced`, `aggressive`, `positional` or `materialist`; not for
`random`) and its level (1–10; not for `random`); changes apply to the next game. Move by drag-and-drop or by
clicking a piece and then a target square. The board shows legal-move dots, the last move, the
selected piece and check, and offers a promotion picker. Undo takes back the AI's reply and your
move. Click a move in the list (or use ←/→) to view an earlier position. Export PGN downloads the
game with the AI's thought for each of its moves as a comment, in the same style as the arena:
`{+0.35/8 0.21s; summary}`. Copy link copies a link to the game (see [Share links](#share-links)).
During a game the engine's thinking is hidden (no hints).

**Watch mode:** pick White's and Black's engine, personality and level (as in Play mode); the
engines play each other. Play/Pause, Step (while paused: the side to move thinks and plays one move) and
the speed (slow 2 s, normal 0.8 s or fast: the minimum time between two moves) are in the top
bar. Pause takes effect after the move being searched: the running search is not interrupted
and its move is still played. Each side has its own worker, so each engine keeps its
transposition table and its memory of the opponent for the whole game. A game ends by the rules
or is adjudicated a draw after 400 plies (as in the arena).

**Thinking panel, arrows and eval graph** (Watch mode, and Play mode after Review):

* *Viewing ply N* means the board shows the position after N plies (use ←/→, click the graph,
  or pick a move in the list). The panel then shows the thinking **for the next move from that
  position**, i.e. the thought that chose move N + 1; its heading names it ("Black ·
  alphabeta (level 3): thought before 20... b5") and that move is highlighted in the move list.
  So clicking a move in the list shows the position it was played from, the thinking that chose
  it and its arrows (in Play mode during a game, clicking a move shows the position after it).
  At the live end of a game in progress the panel streams the searching engine's thought, one
  update per completed depth ("… is thinking about move 12", marked LIVE); once the search is
  done and the move waits for the speed's delay it says "… chose 12. Nf3 (playing shortly)".
* The panel shows the score from White's point of view (`+0.35`, `M3` / `-M3`) with who is
  better and an eval bar (candidate scores are from White's view too; the engine's own words,
  i.e. the summary, the reasons and "About the opponent", speak for the side to move); the evaluation breakdown as one diverging bar per term (White's
  advantage to the right); the candidate moves (✔ chosen, ✗ rejected) with scores and reasons;
  the expected line in SAN with move numbers; "About the opponent"; and depth, nodes, time and
  speed. MCTS fills the same panel: its candidates are the most visited root moves, with visit
  counts and win rates in their reasons; since MCTS ranks moves by visits, their number column
  shows the share of the visits (`44%`, or `M2` for a proven mate) instead of a score; its "depth" is the deepest node reached and its
  "nodes" the number of iterations.
* Arrows: the side to move's best move (solid, amber for White, blue for Black) and the
  opponent's expected reply from the line (dashed red, its threat). They follow Flip board.
* The eval graph plots each ply's score from White's point of view (±10 pawns, mates on the
  edge, on the usual winning-chances scale so small advantages stay visible). Plies without data
  are gaps; big swings (≥ 1.5 pawns, or into or out of a mate) are marked; click anywhere to jump.
  The random mover gives no score, so in Watch mode a separate worker analyses the positions it
  played from (alphabeta level 5) as the game goes on.

**Review:** when a Play game is over, Review opens the panel, arrows and graph and runs an
analysis pass: a separate worker (alphabeta level 5) thinks about every position of the game,
yours and the engine's, with a progress bar (and Retry if the worker fails). The graph and the
marks use this analysis, so both sides are judged by the same engine and depth; the panel still
shows what the engine thought when it played (with the review's score next to it) and the
analysis for your moves. Every move of both sides is marked from the mover's point of view by
the eval it lost (eval before minus eval after, mates counted as ±10): `?!` inaccuracy ≥ 0.5,
`?` mistake ≥ 1.0, `??` blunder ≥ 3.0 pawns, in the move list and on the graph, with a count per
side. Watch games are marked as they are played, from the engines' own evals. PGN comments are
only written for moves the engines actually played.

### Share links

Everything lives in the URL; there is no backend. **Copy link** copies a link to the current
game (with a "Link copied" toast; if the Clipboard API is not available, the link is shown for
copying by hand). Opening a link starts that game; the app then removes the query and fragment
from the address bar, so a reload resumes the game as played since (from `localStorage`).
Pasting a new link into the address bar of the open app (a `hashchange`) works too. Anything
that does not parse (a bad FEN, PGN, engine name, level, ...) is reported in a banner naming the
parameter; the app stays usable and the parts that did parse still apply. Unknown parameters
(`?fbclid=`, `?utm_source=`, ...) are ignored: a link with nothing else restores the saved game
as usual. Linked and saved games are limited to 2 000 plies.

```
https://<host>/<path>/?white=human&black=alphabeta:aggressive&level=5#pgn=<data>
```

| Part | Values | Meaning |
|---|---|---|
| `white`, `black` | `human`, `random`, `alphabeta[:<personality>]`, `mcts[:<personality>]` | Who plays each side |
| `personality` | `balanced`, `aggressive`, `positional`, `materialist` | For engine sides that name none |
| `level` | `1`–`10` | For engine sides (not `random`) |
| `white_level`, `black_level` | `1`–`10` | Per side, overriding `level` |
| `#fen=<FEN>` | percent-encoded FEN; spaces as `_` (written by the app), `+`, `%20` or raw | Start from this position |
| `#pgn=<data>` | the PGN, raw DEFLATE (RFC 1951) then base64url without padding (RFC 4648 §5) | Open this game at its last position |

* One human and one engine start a Play game, the human playing that color; two engines start a
  Watch game; two humans are refused ("human vs human is not supported yet") and the current
  settings are used. A side left out is the human when the other is an engine. With neither
  side given, `personality` and `level` change the engines of the current settings.
* `#fen=` without `white`/`black`: in Play mode you play the side to move against the current
  engine (the "You play" picker follows); in Watch mode the current engines play from there. A
  game that starts with Black to move is numbered from the FEN's move number (`30... Kd7`).
* `#pgn=` opens the game at its final position: step back through it with ←/→ or the move list.
  The players come from the query, else from the PGN's `White`/`Black` tags when the app wrote
  them (`Human`, `mcts:aggressive (level 4)`), else from the current settings (in Play mode you
  then play the side to move). A finished Play game can be reviewed; an unfinished one goes on
  (the engine moves if it is its turn). A Watch game with moves opens paused: press Play to go
  on. The engines' thinking is not in the link, so the review analyses every position again.
* Games not from the standard position carry it in the PGN `SetUp`/`FEN` tags. Links leave out
  the PGN comments to stay short; Export PGN keeps them.
* Examples: `?white=human&black=alphabeta&personality=aggressive&level=5`,
  `?white=mcts&black=alphabeta:aggressive` (Watch),
  `#fen=r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R_w_KQkq_-_2_3`.

**Saved in the browser** (`localStorage`, serde JSON under versioned keys; data that does not
parse is ignored):

| Key | Content | Saved |
|---|---|---|
| `explainable-chess:v1:settings` | mode, Play color and engine, Watch engines (engine spec and level each), Watch speed, board flip | on every change |
| `explainable-chess:v1:game` | the unfinished game: PGN with the engines' comments, White's and Black's player, the engine seed (no thinking) | after every move, undo and new game; removed once the game is over |

On load the URL wins; otherwise the saved settings and the saved unfinished game are restored
(a Watch game restored this way is paused). Finished games are not restored.

### How it fits together

| Crate | Role |
|---|---|
| `chess-core` | Rules: move legality and highlights, SAN for the move list, game outcome, PGN export |
| `engine` | `AlphaBeta` / `Mcts` / `RandomEngine` built from an `EngineSpec`, `Limits::for_level`, `Thought` (serde) |
| `worker` | The worker's entry point and its `Session` (engine state between requests); the `ToWorker` / `FromWorker` messages; `EngineWorker`, the UI's handle to a worker |
| `web` | The Leptos components (board with arrows, top bar, status, thinking panel, eval graph, move list, controls) and pure, natively tested modules: the game model with per-ply thoughts (`model`), evals, swings and mistake marks (`review`), panel content (`thinking`), Watch mode's play/pause/step state machine (`watch`), share links (`share`) and saved data (`storage`); the engine client |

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

* The UI keeps up to three workers, each spawned on first use: White's engine, Black's engine
  (in Play mode only the AI's side is used) and the analysis (review, or the random mover's
  positions in Watch mode).
* Streamed updates go to their own signal, so they re-render only the thinking panel and the
  arrows, not the board or the move list.
* Every request carries an `id`; the UI ignores replies to a request it no longer waits for.
* A search runs synchronously inside the worker, so undo or a new game during a search cancels
  it by terminating the worker (`Worker.terminate()`); a fresh one is started for the next request.
* If the worker fails to load, crashes, or does not answer within the search's time limit plus
  15 s, the UI shows an error banner; Undo or New game then starts a fresh worker.

Data flow of a `Thought` (the engine's explanation of one move):

```
engine.think(position, limits)          updates while searching (AlphaBeta: per depth; MCTS: every 10%)
  └─ Thought { best_move, score_cp, mate_in, depth, nodes, eval_breakdown,
               principal_variation, candidates, opponent_read, summary }
       │  serde + postcard, postMessage
       ▼
UI: FromWorker::Update ──▶ live_thought signal ──▶ thinking panel + arrows (LIVE)
    FromWorker::Done   ──▶ GameState::apply_ai_move: plays best_move, keeps the
                           Thought for that ply ──▶ panel/arrows when viewing that ply,
                           eval graph and mistake marks (review), PGN comment
```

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
URLs are relative by default (`public_url = "./"` in `Trunk.toml`), so the folder can be served
from any path of any static host; `--public-url /<path>/` makes them absolute for a known
sub-path. The worker is loaded relative to the page and loads its own files relative to
itself, and the piece images are compiled into the app, so nothing assumes the site root. The app's wasm
is built with the size-optimised `wasm-release` profile (the Leptos book's settings); the worker
uses the normal release profile for search speed. Trunk runs `wasm-opt` on both.

### Deploy

The site is static: upload `crates/web/dist/` anywhere.

**GitHub Pages** (`.github/workflows/deploy.yml`): on every push to `main` (or by hand,
"Run workflow"), the workflow builds with `trunk build --release --public-url
"<base_path>/"`, where `base_path` comes from `actions/configure-pages` (`/<repository name>`
for a project site at `https://<owner>.github.io/<repository name>/`, empty for a
`<owner>.github.io` repository or a custom domain), and publishes `dist/` with the official
`actions/configure-pages`, `actions/upload-pages-artifact` and `actions/deploy-pages`. One-time setup: in the repository's
**Settings → Pages → Build and deployment**, set **Source** to **GitHub Actions**.

**Cloudflare Pages** (Git integration), served from the domain root, so no base path:

| Setting | Value |
|---|---|
| Build command | `rustup target add wasm32-unknown-unknown && cargo install trunk --locked && cd crates/web && trunk build --release` |
| Build output directory | `crates/web/dist` |
| Root directory | (repository root) |

The build image may not have Rust; if not, prefix the command with the rustup installer
(`curl https://sh.rustup.rs -sSf | sh -s -- -y && . "$HOME/.cargo/env" && ...`).
Alternatively build locally (or in CI) and upload `dist/` with `npx wrangler pages deploy
crates/web/dist`.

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

The web app has its own instructions [above](#web-app): [run](#run-it-locally),
[build](#build) and [deploy](#deploy).

## License

MIT (see `LICENSE`).
