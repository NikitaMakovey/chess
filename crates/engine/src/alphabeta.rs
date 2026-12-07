//! The alpha-beta engine: iterative deepening over [`crate::search`].

use chess_core::{MAX_MOVES, Move, Position};

use crate::Engine;
use crate::eval::{self, Weights};
use crate::explain;
use crate::limits::{Limits, StopFlag};
use crate::ordering::{Killers, score_moves};
use crate::search::{Bound, MATE, RootMove, Search, mate_in};
use crate::thought::{EvalTerm, Thought};
use crate::tt::{DEFAULT_TT_MB, TranspositionTable};

/// Depth used when [`Limits`] sets no limit at all.
pub const DEFAULT_DEPTH: u8 = 6;
/// Default number of candidate moves in the final [`Thought`].
const DEFAULT_CANDIDATES: usize = 4;
/// Deepest iteration ever started (time- or node-limited searches).
const MAX_DEPTH: u8 = 64;

/// Classical alpha-beta engine.
///
/// Negamax alpha-beta (fail-soft) with iterative deepening from depth 1,
/// quiescence search, a transposition table, MVV-LVA and killer move
/// ordering, check extension, and draw detection (repetition, 50-move rule,
/// insufficient material). The root is searched with MultiPV (one line per
/// candidate move, see [`AlphaBeta::with_candidate_count`]). A [`Thought`]
/// is reported after every completed iteration.
#[derive(Debug)]
pub struct AlphaBeta {
    weights: Weights,
    tt: TranspositionTable,
    killers: Killers,
    history: Vec<u64>,
    stop: StopFlag,
    candidate_count: usize,
    /// The position after our last chosen move, for the opponent read.
    memory: Option<explain::Memory>,
}

impl Default for AlphaBeta {
    fn default() -> AlphaBeta {
        AlphaBeta::new()
    }
}

impl AlphaBeta {
    /// An engine with default [`Weights`] and a 16 MB transposition table.
    pub fn new() -> AlphaBeta {
        AlphaBeta::with_weights(Weights::default())
    }

    /// An engine with the given evaluation weights and a 16 MB table.
    pub fn with_weights(weights: Weights) -> AlphaBeta {
        AlphaBeta::with_tt_size(weights, DEFAULT_TT_MB)
    }

    /// An engine with the given weights and a transposition table of at most
    /// `tt_mb` megabytes (rounded down to a power-of-two entry count).
    pub fn with_tt_size(weights: Weights, tt_mb: usize) -> AlphaBeta {
        AlphaBeta {
            weights,
            tt: TranspositionTable::new(tt_mb),
            killers: Killers::default(),
            history: Vec::new(),
            stop: StopFlag::new(),
            candidate_count: DEFAULT_CANDIDATES,
            memory: None,
        }
    }

    /// Sets how many candidate moves (the chosen one included) the final
    /// [`Thought`] lists (default 4); 0 disables them. The search runs with
    /// MultiPV of this size, so every listed move has an exact score; each
    /// extra candidate makes the iterations more expensive.
    #[must_use]
    pub fn with_candidate_count(mut self, n: usize) -> AlphaBeta {
        self.candidate_count = n;
        self
    }

    /// The evaluation weights.
    pub fn weights(&self) -> &Weights {
        &self.weights
    }

    /// Depth limit for `limits`.
    fn max_depth(limits: &Limits) -> u8 {
        match limits.max_depth {
            Some(d) => d.clamp(1, MAX_DEPTH),
            None if limits.is_unlimited() => DEFAULT_DEPTH,
            None => MAX_DEPTH,
        }
    }

    /// Initial root move order: TT move, captures by MVV-LVA, quiets.
    fn initial_root_moves(&self, pos: &Position) -> Vec<RootMove> {
        let moves = pos.legal_moves();
        let tt_move = self.tt.probe(pos.hash()).map_or(Move::NULL, |e| e.mv);
        let mut scores = [0; MAX_MOVES];
        score_moves(pos, &moves, tt_move, [Move::NULL; 2], &mut scores);
        let mut order: Vec<(Move, i32)> = moves.iter().copied().zip(scores).collect();
        order.sort_by_key(|&(_, s)| std::cmp::Reverse(s));
        order
            .into_iter()
            .map(|(mv, _)| RootMove {
                mv,
                score: -MATE,
                bound: Bound::None,
                pv: Vec::new(),
            })
            .collect()
    }
}

/// Builds a [`Thought`] for a search result (without candidates).
#[allow(clippy::too_many_arguments)]
fn make_thought(
    pos: &Position,
    best_move: Move,
    score: i32,
    depth: u8,
    nodes: u64,
    time_ms: u64,
    eval_breakdown: &[EvalTerm],
    principal_variation: Vec<Move>,
    opponent_read: Option<String>,
) -> Thought {
    let principal_variation = explain::legal_prefix(pos, &principal_variation);
    Thought {
        best_move,
        score_cp: score,
        mate_in: mate_in(score),
        depth,
        nodes,
        time_ms,
        summary: explain::summary(pos, score, &principal_variation, eval_breakdown),
        eval_breakdown: eval_breakdown.to_vec(),
        principal_variation,
        candidates: Vec::new(),
        opponent_read,
    }
}

impl Engine for AlphaBeta {
    fn name(&self) -> &str {
        "AlphaBeta"
    }

    /// Runs the search. Every completed iteration is reported through
    /// `on_update` with the principal variation, breakdown, summary and
    /// opponent read; the [`candidates`](Thought::candidates) are filled in
    /// only for the returned (final) thought, from the MultiPV lines of the
    /// last completed iteration (see [`AlphaBeta::with_candidate_count`]).
    fn think(
        &mut self,
        pos: &Position,
        limits: Limits,
        on_update: &mut dyn FnMut(&Thought),
    ) -> Thought {
        self.stop.reset();
        self.tt.new_search();
        self.killers.clear();
        let breakdown = eval::breakdown(pos, &self.weights);
        let memory = self.memory.take();
        let read = memory
            .as_ref()
            .and_then(|m| explain::read_opponent(m, pos, &self.weights).map(|r| (r, m.score)));
        let read_with = |score: i32| {
            read.as_ref()
                .map(|(text, previous)| explain::with_score(text, *previous, score))
        };

        let mut root_moves = self.initial_root_moves(pos);
        let Some(first) = root_moves.first().map(|rm| rm.mv) else {
            let (score, mate, summary) = if pos.is_check() {
                (-MATE, Some(0), "Checkmate: no legal moves")
            } else {
                (0, None, "Stalemate: no legal moves")
            };
            return Thought {
                best_move: Move::NULL,
                score_cp: score,
                mate_in: mate,
                depth: 0,
                nodes: 0,
                time_ms: 0,
                eval_breakdown: breakdown,
                principal_variation: Vec::new(),
                candidates: Vec::new(),
                opponent_read: read_with(score),
                summary: summary.to_string(),
            };
        };

        // Fallback if not even one root move gets searched.
        let static_eval = eval::evaluate(pos, &self.weights);
        let mut best = make_thought(
            pos,
            first,
            static_eval,
            0,
            0,
            0,
            &breakdown,
            vec![first],
            read_with(static_eval),
        );
        let mut completed_moves = Vec::new();

        let max_depth = AlphaBeta::max_depth(&limits);
        let multi_pv = self.candidate_count.max(1);
        let mut root = *pos;
        let (nodes, time_ms, alternatives) = {
            let mut search = Search::new(
                &mut self.tt,
                &mut self.killers,
                &self.weights,
                &self.stop,
                &limits,
                &self.history,
                pos,
            );
            for depth in 1..=max_depth {
                let result = search.root(&mut root, i32::from(depth), &mut root_moves, multi_pv);
                if let Some((mv, score, mut pv)) = result.best {
                    let reported = if result.completed { depth } else { best.depth };
                    search.extend_pv(pos, &mut pv, usize::from(depth));
                    best = make_thought(
                        pos,
                        mv,
                        score,
                        reported,
                        search.nodes,
                        search.elapsed_ms(),
                        &breakdown,
                        pv,
                        read_with(score),
                    );
                }
                if !result.completed {
                    break;
                }
                completed_moves.clone_from(&root_moves);
                on_update(&best);
                // Do not start an iteration that is unlikely to finish.
                if limits
                    .max_time_ms
                    .is_some_and(|t| search.elapsed_ms().saturating_mul(2) >= t)
                {
                    break;
                }
            }

            // The runner-ups: the other exact (MultiPV) root moves of the
            // last completed iteration. Like UCI MultiPV lines, they are one
            // ply shallower than the chosen move when an aborted iteration
            // improved on it.
            let alternatives: Vec<explain::Line> = completed_moves
                .iter()
                .filter(|rm| rm.bound == Bound::Exact && rm.mv != best.best_move)
                .take(self.candidate_count.saturating_sub(1))
                .map(|rm| {
                    let mut line = rm.pv.clone();
                    search.extend_pv(pos, &mut line, usize::from(best.depth));
                    explain::Line {
                        mv: rm.mv,
                        score: rm.score,
                        moves: explain::legal_prefix(pos, &line),
                    }
                })
                .collect();
            (search.nodes, search.elapsed_ms(), alternatives)
        };

        if best.depth > 0 && self.candidate_count > 0 {
            let mut alternatives = alternatives;
            // Stable: equal scores keep the search order.
            alternatives.sort_by_key(|l| std::cmp::Reverse(l.score));
            let chosen = explain::Line {
                mv: best.best_move,
                score: best.score_cp,
                moves: best.principal_variation.clone(),
            };
            best.candidates =
                explain::candidates(pos, &breakdown, &self.weights, &chosen, &alternatives);
        }
        self.memory = Some(explain::Memory {
            after: pos.with_move(best.best_move),
            breakdown: eval::breakdown(&pos.with_move(best.best_move), &self.weights),
            score: best.score_cp,
            expected: best.principal_variation.get(1).copied(),
        });

        best.nodes = nodes;
        best.time_ms = time_ms;
        best
    }

    fn set_history(&mut self, keys: &[u64]) {
        self.history = keys.to_vec();
    }

    /// The engine's own flag: stopping it ends the running search.
    /// [`think`](Engine::think) clears it when it starts.
    fn stop_flag(&self) -> StopFlag {
        self.stop.clone()
    }

    fn new_game(&mut self) {
        self.tt.clear();
        self.killers.clear();
        self.history.clear();
        self.memory = None;
    }
}
