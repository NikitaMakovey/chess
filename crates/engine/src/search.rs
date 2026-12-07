//! Negamax alpha-beta search (fail-soft) with quiescence search.
//!
//! * Draws: the 50-move rule, insufficient material and repetition. A
//!   position repeating one that occurred after the root (inside the search
//!   tree) scores 0 at once; a position repeating only game-history
//!   positions (before or at the root) needs a real threefold repetition.
//!   Only positions within the half-move-clock window are compared.
//!   Transposition-table scores are not used at a node whose position
//!   already occurred (they may hide a repetition: graph history
//!   interaction); its table move still orders the moves.
//! * Check extension: a node in check is searched one ply deeper, so the
//!   horizon never falls on a position in check.
//! * Quiescence: stand pat, then captures and queen promotions by MVV-LVA;
//!   in check, all evasions (no stand pat). Its moves are part of the
//!   principal variation, so a PV ends in a quiet position.
//! * Cancellation: every 1024 nodes the stop flag, the time limit and the
//!   node limit are checked; once stopped every node returns at once and its
//!   result is discarded.

use chess_core::{GenType, MAX_MOVES, Move, MoveList, Position};
use web_time::Instant;

use crate::eval::{Weights, evaluate};
use crate::limits::{Limits, StopFlag};
use crate::ordering::{Killers, pick_next, score_moves};
use crate::tt::{TranspositionTable, score_from_tt, score_to_tt};

/// Score of delivering mate now. Being mated at ply `p` from the root
/// scores `-MATE + p`; mating at ply `p` scores `MATE - p`.
pub const MATE: i32 = 32_000;
/// Maximum search ply (including extensions and quiescence).
pub(crate) const MAX_PLY: usize = 128;
/// Scores at or beyond this magnitude are mate scores.
pub(crate) const MATE_BOUND: i32 = MATE - MAX_PLY as i32;
/// Larger than any score.
pub(crate) const INF: i32 = MATE + 1;
/// Nodes between two checks of the stop flag and the limits.
const CHECK_INTERVAL: u64 = 1024;

/// What kind of bound a score is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Bound {
    /// No information (empty transposition-table slot).
    #[default]
    None,
    /// The exact score.
    Exact,
    /// A lower bound (the move failed high: score >= beta).
    Lower,
    /// An upper bound (the move failed low: score <= alpha).
    Upper,
}

/// A root move and its score from the last completed iteration, from the
/// side to move's point of view.
///
/// With MultiPV `k`, the `k` best moves get [`Bound::Exact`] scores and
/// principal variations; the others are upper bounds (they were refuted, so
/// their true score is at most `score`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RootMove {
    /// The move.
    pub mv: Move,
    /// Its score (see [`bound`](Self::bound)).
    pub score: i32,
    /// Whether `score` is exact or an upper bound.
    pub bound: Bound,
    /// Principal variation starting with `mv` (exact scores only).
    pub pv: Vec<Move>,
}

/// Result of one root iteration.
#[derive(Clone, Debug, Default)]
pub(crate) struct RootResult {
    /// True if every root move was searched (not stopped).
    pub completed: bool,
    /// Best fully searched move, its score and principal variation.
    pub best: Option<(Move, i32, Vec<Move>)>,
}

/// One search run: borrows the engine's persistent state and owns the
/// per-search bookkeeping.
pub(crate) struct Search<'a> {
    tt: &'a mut TranspositionTable,
    killers: &'a mut Killers,
    weights: &'a Weights,
    stop: &'a StopFlag,
    start: Instant,
    max_time_ms: Option<u64>,
    max_nodes: Option<u64>,
    /// Nodes visited so far.
    pub nodes: u64,
    /// Set once the search was stopped; results after that are invalid.
    pub stopped: bool,
    /// Zobrist keys of the game history followed by the current search
    /// path; the last entry is the current node.
    keys: Vec<u64>,
    /// Index of the root position in `keys`.
    root_index: usize,
    /// Triangular principal-variation table.
    pv: Box<[[Move; MAX_PLY]; MAX_PLY]>,
    pv_len: [usize; MAX_PLY],
    /// Ply at which the quiescence search returns the static evaluation.
    qsearch_limit: usize,
}

impl<'a> Search<'a> {
    /// Prepares a search of `root`, starting the clock now. `history` holds
    /// the keys of the game positions before `root`, oldest first. Only the
    /// time and node limits of `limits` are used here (the caller drives the
    /// iterations).
    pub fn new(
        tt: &'a mut TranspositionTable,
        killers: &'a mut Killers,
        weights: &'a Weights,
        stop: &'a StopFlag,
        limits: &Limits,
        history: &[u64],
        root: &Position,
    ) -> Search<'a> {
        let mut keys = Vec::with_capacity(history.len() + MAX_PLY + 1);
        keys.extend_from_slice(history);
        keys.push(root.hash());
        Search {
            tt,
            killers,
            weights,
            stop,
            start: Instant::now(),
            max_time_ms: limits.max_time_ms,
            max_nodes: limits.max_nodes,
            nodes: 0,
            stopped: false,
            root_index: keys.len() - 1,
            keys,
            pv: Box::new([[Move::NULL; MAX_PLY]; MAX_PLY]),
            pv_len: [0; MAX_PLY],
            qsearch_limit: MAX_PLY - 1,
        }
    }

    /// Milliseconds since the search started.
    pub fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Polls the stop flag and the limits every [`CHECK_INTERVAL`] nodes.
    #[inline]
    fn check_stop(&mut self) -> bool {
        if !self.stopped && self.nodes % CHECK_INTERVAL == 0 {
            self.stopped = self.stop.is_stopped()
                || self.max_nodes.is_some_and(|n| self.nodes >= n)
                || self.max_time_ms.is_some_and(|t| self.elapsed_ms() >= t);
        }
        self.stopped
    }

    /// Draw by the 50-move rule, insufficient material or repetition.
    fn is_draw(&self, pos: &Position) -> bool {
        is_draw(&self.keys, self.root_index, pos)
    }

    /// Indices in `keys` of earlier occurrences of the current position
    /// within the last `clock` half-moves (same side to move), newest first.
    fn earlier_occurrences(&self, clock: usize) -> impl Iterator<Item = usize> + '_ {
        earlier_occurrences(&self.keys, clock)
    }

    /// Plays `mv` on `pos` and tracks the key for repetition detection.
    #[inline]
    fn make(&mut self, pos: &mut Position, mv: Move) -> chess_core::Undo {
        let undo = pos.make_move(mv);
        self.keys.push(pos.hash());
        undo
    }

    #[inline]
    fn unmake(&mut self, pos: &mut Position, mv: Move, undo: chess_core::Undo) {
        self.keys.pop();
        pos.unmake_move(mv, undo);
    }

    /// Copies the child's PV behind `mv` into this ply's PV.
    #[inline]
    fn update_pv(&mut self, ply: usize, mv: Move) {
        let child_len = self.pv_len[ply + 1].max(ply + 1);
        self.pv[ply][ply] = mv;
        for i in ply + 1..child_len {
            self.pv[ply][i] = self.pv[ply + 1][i];
        }
        self.pv_len[ply] = child_len;
    }

    /// Searches every root move to `depth`, in the order of `root_moves`
    /// (best of the previous iteration first), with MultiPV `multi_pv`:
    /// each move is searched with alpha at the `multi_pv`-th best exact
    /// score so far, so the `multi_pv` best moves get exact scores and
    /// principal variations. When the iteration completes, `root_moves`
    /// receives the new scores, sorted best first; if it is stopped,
    /// `root_moves` is left unchanged.
    pub fn root(
        &mut self,
        pos: &mut Position,
        depth: i32,
        root_moves: &mut Vec<RootMove>,
        multi_pv: usize,
    ) -> RootResult {
        let multi_pv = multi_pv.clamp(1, root_moves.len().max(1));
        let beta = INF;
        let mut best: Option<(Move, i32, Vec<Move>)> = None;
        let mut scored = root_moves.clone();
        // Exact scores so far, best first.
        let mut exact: Vec<i32> = Vec::with_capacity(multi_pv + 1);
        for rm in scored.iter_mut() {
            let alpha = if exact.len() < multi_pv {
                -INF
            } else {
                exact[multi_pv - 1]
            };
            let mv = rm.mv;
            self.pv_len[0] = 0;
            let undo = self.make(pos, mv);
            let score = -self.negamax(pos, depth - 1, -beta, -alpha, 1);
            self.unmake(pos, mv, undo);
            if self.stopped {
                return RootResult {
                    completed: false,
                    best,
                };
            }
            rm.score = score;
            if score > alpha {
                rm.bound = Bound::Exact;
                self.update_pv(0, mv);
                rm.pv = self.pv[0][..self.pv_len[0]].to_vec();
                let at = exact.partition_point(|&s| s >= score);
                exact.insert(at, score);
                exact.truncate(multi_pv);
                if best.as_ref().is_none_or(|b| score > b.1) {
                    best = Some((mv, score, rm.pv.clone()));
                }
            } else {
                rm.bound = Bound::Upper;
                rm.pv.clear();
            }
        }
        if let Some((mv, score, _)) = &best {
            self.tt
                .store(pos.hash(), *mv, score_to_tt(*score, 0), depth, Bound::Exact);
        }
        // Stable: ties keep the previous order.
        scored.sort_by_key(|rm| std::cmp::Reverse(rm.score));
        *root_moves = scored;
        RootResult {
            completed: true,
            best,
        }
    }

    /// Extends a PV cut short by transposition-table cutoffs with the
    /// table's best moves (each checked for legality), up to `len` moves.
    pub fn extend_pv(&self, root: &Position, pv: &mut Vec<Move>, len: usize) {
        let mut pos = *root;
        for &mv in pv.iter() {
            pos.make_move(mv);
        }
        let mut seen = vec![pos.hash()];
        while pv.len() < len.min(MAX_PLY) {
            let Some(entry) = self.tt.probe(pos.hash()) else {
                break;
            };
            if entry.mv.is_null() || !pos.is_legal(entry.mv) {
                break;
            }
            pos.make_move(entry.mv);
            if seen.contains(&pos.hash()) {
                break;
            }
            seen.push(pos.hash());
            pv.push(entry.mv);
        }
    }

    /// Fail-soft negamax alpha-beta.
    fn negamax(
        &mut self,
        pos: &mut Position,
        mut depth: i32,
        mut alpha: i32,
        beta: i32,
        ply: usize,
    ) -> i32 {
        self.pv_len[ply] = ply;
        if self.check_stop() {
            return 0;
        }
        if self.is_draw(pos) {
            return 0;
        }
        let in_check = pos.is_check();
        if in_check {
            depth += 1;
        }
        if depth <= 0 {
            return self.qsearch(pos, alpha, beta, ply);
        }
        self.nodes += 1;
        if ply >= MAX_PLY - 1 {
            return evaluate(pos, self.weights);
        }

        let key = pos.hash();
        let mut tt_move = Move::NULL;
        if let Some(entry) = self.tt.probe(key) {
            tt_move = entry.mv;
            // A stored score ignores how the position was reached. Once the
            // position has occurred before, a further repetition may be
            // available that the stored score does not know about (graph
            // history interaction), so only the move is used then.
            let repeated = || {
                self.earlier_occurrences(usize::from(pos.halfmove_clock()))
                    .next()
                    .is_some()
            };
            if i32::from(entry.depth) >= depth && !repeated() {
                let s = score_from_tt(i32::from(entry.score), ply);
                let cutoff = match entry.bound {
                    Bound::Exact => true,
                    Bound::Lower => s >= beta,
                    Bound::Upper => s <= alpha,
                    Bound::None => false,
                };
                if cutoff {
                    return s;
                }
            }
        }

        let mut moves = MoveList::new();
        pos.generate_moves(GenType::All, &mut moves);
        if moves.is_empty() {
            return if in_check { -MATE + ply as i32 } else { 0 };
        }
        let mut scores = [0; MAX_MOVES];
        score_moves(pos, &moves, tt_move, self.killers.get(ply), &mut scores);
        let n = moves.len();

        let orig_alpha = alpha;
        let mut best = -INF;
        let mut best_move = Move::NULL;
        for i in 0..n {
            let mv = pick_next(&mut moves, &mut scores[..n], i);
            let undo = self.make(pos, mv);
            let score = -self.negamax(pos, depth - 1, -beta, -alpha, ply + 1);
            self.unmake(pos, mv, undo);
            if self.stopped {
                return 0;
            }
            if score > best {
                best = score;
                if score > alpha {
                    alpha = score;
                    best_move = mv;
                    self.update_pv(ply, mv);
                    if score >= beta {
                        if !mv.is_capture() && mv.promotion().is_none() {
                            self.killers.store(ply, mv);
                        }
                        break;
                    }
                }
            }
        }

        let bound = if best >= beta {
            Bound::Lower
        } else if best > orig_alpha {
            Bound::Exact
        } else {
            Bound::Upper
        };
        self.tt
            .store(key, best_move, score_to_tt(best, ply), depth, bound);
        best
    }

    /// Quiescence search of `pos` with a full window, from the side to
    /// move's point of view, at most `max_plies` deep (the static
    /// evaluation is used beyond): the leaf evaluation of
    /// [`Mcts`](crate::Mcts). The result is meaningless if
    /// [`stopped`](Self::stopped) is set.
    pub fn quiesce(&mut self, pos: &mut Position, max_plies: usize) -> i32 {
        self.qsearch_limit = max_plies.min(MAX_PLY - 1);
        let score = self.qsearch(pos, -INF, INF, 0);
        self.qsearch_limit = MAX_PLY - 1;
        score
    }

    /// Quiescence search: resolves captures (and queen promotions) so the
    /// static evaluation is only trusted in quiet positions.
    fn qsearch(&mut self, pos: &mut Position, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.pv_len[ply] = ply;
        if self.check_stop() {
            return 0;
        }
        self.nodes += 1;
        if ply >= self.qsearch_limit {
            return evaluate(pos, self.weights);
        }

        let in_check = pos.is_check();
        let mut moves = MoveList::new();
        let mut best;
        if in_check {
            pos.generate_moves(GenType::All, &mut moves);
            if moves.is_empty() {
                return -MATE + ply as i32;
            }
            best = -INF;
        } else {
            let stand_pat = evaluate(pos, self.weights);
            if stand_pat >= beta {
                return stand_pat;
            }
            alpha = alpha.max(stand_pat);
            best = stand_pat;
            let mut tactical = MoveList::new();
            pos.generate_moves(GenType::Tactical, &mut tactical);
            for &mv in tactical.iter() {
                if mv
                    .promotion()
                    .is_none_or(|k| k == chess_core::PieceKind::Queen)
                {
                    moves.push(mv);
                }
            }
        }

        let mut scores = [0; MAX_MOVES];
        score_moves(pos, &moves, Move::NULL, [Move::NULL; 2], &mut scores);
        let n = moves.len();
        for i in 0..n {
            let mv = pick_next(&mut moves, &mut scores[..n], i);
            let undo = pos.make_move(mv);
            let score = -self.qsearch(pos, -beta, -alpha, ply + 1);
            pos.unmake_move(mv, undo);
            if self.stopped {
                return 0;
            }
            if score > best {
                best = score;
                if score > alpha {
                    alpha = score;
                    self.update_pv(ply, mv);
                    if score >= beta {
                        break;
                    }
                }
            }
        }
        best
    }
}

/// Draw by the 50-move rule, insufficient material or repetition, for the
/// position `pos` whose key is the last entry of `keys` (the game history,
/// then the search path). A position repeating one after the root
/// (`index > root_index`) is a draw at once; one repeating only positions
/// up to the root needs a real threefold repetition.
pub(crate) fn is_draw(keys: &[u64], root_index: usize, pos: &Position) -> bool {
    let clock = usize::from(pos.halfmove_clock());
    if clock >= 100 {
        // Checkmate on the 100th half-move still counts.
        return !(pos.is_check() && !pos.has_legal_moves());
    }
    if pos.is_insufficient_material() {
        return true;
    }
    let mut earlier = 0;
    for index in earlier_occurrences(keys, clock) {
        // Inside the tree a single repetition is enough: the side that
        // can repeat once can repeat again.
        if index > root_index {
            return true;
        }
        earlier += 1;
        if earlier >= 2 {
            return true;
        }
    }
    false
}

/// Indices in `keys` of earlier occurrences of its last entry within the
/// last `clock` half-moves (same side to move), newest first.
fn earlier_occurrences(keys: &[u64], clock: usize) -> impl Iterator<Item = usize> + '_ {
    let n = keys.len().saturating_sub(1);
    let current = keys.get(n).copied();
    (4..=clock.min(n))
        .step_by(2)
        .map(move |back| n - back)
        .filter(move |&index| keys.get(index).copied() == current)
}

/// Mate distance in moves for a search score, if it is a mate score:
/// positive if the side to move mates, negative if it gets mated.
pub(crate) fn mate_in(score: i32) -> Option<i32> {
    if score >= MATE_BOUND {
        Some((MATE - score + 1) / 2)
    } else if score <= -MATE_BOUND {
        Some(-(MATE + score + 1) / 2)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mate_distance_in_moves() {
        assert_eq!(mate_in(MATE - 1), Some(1));
        assert_eq!(mate_in(MATE - 3), Some(2));
        assert_eq!(mate_in(-MATE + 2), Some(-1));
        assert_eq!(mate_in(-MATE + 4), Some(-2));
        assert_eq!(mate_in(-MATE), Some(0));
        assert_eq!(mate_in(250), None);
    }
}
