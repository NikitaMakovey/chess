//! Monte Carlo tree search: [`Mcts`].
//!
//! The conventional UCT algorithm for chess without a neural network:
//!
//! * **Selection:** from the root, repeatedly pick the child maximising
//!   UCB1, `Q + C * sqrt(ln N / n)`, where `Q` is the child's mean value for
//!   the side that plays into it, `n` its visit count and `N` the parent's.
//!   `C` is [`EXPLORATION`]. Children proven lost for the side that plays
//!   into them are skipped.
//! * **Expansion:** one child per iteration: while a node has untried
//!   moves, the next one in move-ordering order (captures by MVV-LVA, then
//!   quiet moves) becomes a new child and is evaluated; UCT selection
//!   starts once every legal move has a child. The tree is an arena of
//!   nodes in a `Vec` with a fixed cap ([`Mcts::with_tree_size`]); once it
//!   is full, the tree stops growing and the search goes on inside it.
//! * **Evaluation:** random playouts are known to be useless in chess (a
//!   random game says almost nothing about the position), so a leaf is
//!   scored by a short quiescence search over the static evaluation (the
//!   same as [`AlphaBeta`](crate::AlphaBeta)'s, with the engine's
//!   [`Weights`]), limited to [`LEAF_QUIESCENCE_PLIES`] plies, mapped to a
//!   win probability for the side to move by the logistic curve
//!   `1 / (1 + 10^(-cp / 400))`. Terminal positions are exact: checkmate 0
//!   for the mated side, stalemate and draws (50-move rule, insufficient
//!   material, repetition as in the alpha-beta search) 0.5.
//! * **Backpropagation:** the value is added along the path, flipped
//!   (`1 - v`) at every ply.
//! * **MCTS-Solver** (Winands, Björnsson and Saito, 2008): checkmates are
//!   proven values, not estimates. A node with a child where the opponent
//!   is (proven) mated is a proven win; a node whose every move leads to a
//!   proven win for the opponent is a proven loss. Proofs propagate up the
//!   path after each iteration, and the search ends as soon as the root is
//!   proven. Without this, the logistic curve saturates in won positions
//!   (every move of a +10 position is worth about 0.997) and the search
//!   cannot tell a mate from a waiting move. Draws are not proven; the
//!   solver only finds mates inside the tree, so long technical wins (e.g.
//!   KR vs K from far away) can still be beyond its reach.
//!
//! The search is deterministic: no randomness, ties go to the earlier move.
//!
//! **Limits:** `max_nodes` is the number of iterations; `max_depth` `d`
//! maps to an iteration budget of `2^(d + 6)` (depth 1 = 128, depth 6 =
//! 4096, depth 10 = 65 536; see [`iterations_for_depth`]), so the skill
//! levels of [`Limits::for_level`] scale MCTS too; `max_time_ms` is honoured
//! as for alpha-beta. The stop flag and the clock are polled every
//! [`CHECK_INTERVAL`] iterations (and inside the quiescence search).
//!
//! **Report:** the chosen move is a proven mate if there is one (the
//! shortest found), else the most visited root child that is not a proven
//! loss. Its score is the inverse of the logistic curve applied to its win
//! rate (clamped to 0.1 %..99.9 %, i.e. about ±12 pawns), or a mate score
//! when proven; `mate_in` is reported for proven mates only (the distance
//! found, not necessarily the shortest one). `depth` is the deepest node reached by
//! selection, `nodes` the number of iterations, the principal variation
//! follows the most visited child from the root. A [`Thought`] is streamed
//! every 10 % of the iteration budget, and at least every 100 ms.

use chess_core::{MAX_MOVES, Move, Position};
use web_time::Instant;

use crate::Engine;
use crate::eval::{self, Weights};
use crate::explain::{self, move_label};
use crate::limits::{Limits, StopFlag};
use crate::ordering::{Killers, score_moves};
use crate::search::{self, MATE, Search};
use crate::thought::{Candidate, EvalTerm, Thought};
use crate::tt::TranspositionTable;

/// UCB1 exploration constant `C`: the textbook `sqrt(2)` scaled down by
/// 14 (about 0.1). `sqrt(2)` suits rewards that are win/loss outcomes;
/// here a leaf value is an evaluation squashed into `0..1`, where a pawn
/// is only about 0.14, so the textbook constant spreads the visits almost
/// evenly over the moves. The factor was picked with the arena (MCTS
/// level 8 vs alpha-beta level 2, 32 games each: `C` = 1.0 scored 5 %,
/// 0.71 13 %, 0.5 20 %, 0.25 25 %, 0.1 38 %; 48 games: 0.05 35 %, 0.1 38 %,
/// 0.15 33 %).
pub const EXPLORATION: f64 = std::f64::consts::SQRT_2 / 14.0;
/// Iterations between two checks of the stop flag and the clock.
pub const CHECK_INTERVAL: u64 = 64;
/// Default size of the node arena in megabytes.
pub const DEFAULT_TREE_MB: usize = 16;
/// Default number of candidate moves in the final [`Thought`].
const DEFAULT_CANDIDATES: usize = 4;
/// Depth used when [`Limits`] sets no limit at all.
const DEFAULT_DEPTH: u8 = crate::DEFAULT_DEPTH;
/// Plies of the quiescence search that scores a leaf; beyond them the
/// static evaluation is used. A full quiescence search can take thousands
/// of nodes in tactical positions, which would make every iteration slow.
pub const LEAF_QUIESCENCE_PLIES: usize = 4;
/// Most milliseconds between two streamed thoughts.
const UPDATE_MS: u64 = 100;
/// Win rates are clamped to this distance from 0 and 1 before conversion
/// to centipawns.
const MIN_WIN_RATE: f64 = 0.001;

/// Iteration budget for a depth limit: `2^(depth + 6)`, depth clamped to
/// `1..=24` (128 to about 10^9 iterations).
///
/// ```
/// assert_eq!(engine::mcts::iterations_for_depth(1), 128);
/// assert_eq!(engine::mcts::iterations_for_depth(6), 4096);
/// ```
pub const fn iterations_for_depth(depth: u8) -> u64 {
    let d = if depth < 1 {
        1
    } else if depth > 24 {
        24
    } else {
        depth
    };
    1 << (d as u32 + 6)
}

/// Win probability for the side to move of a score in centipawns.
fn win_probability(cp: i32) -> f64 {
    1.0 / (1.0 + 10f64.powf(-f64::from(cp) / 400.0))
}

/// Centipawns for a win probability (the inverse of [`win_probability`]),
/// clamped to [`MIN_WIN_RATE`].
fn centipawns(p: f64) -> i32 {
    let p = p.clamp(MIN_WIN_RATE, 1.0 - MIN_WIN_RATE);
    // Bounded by about ±1200: the cast cannot overflow.
    (-400.0 * (1.0 / p - 1.0).log10()).round() as i32
}

/// What is known about a node's position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Created, not evaluated yet.
    New,
    /// Evaluated; has `move_count` legal moves.
    Open,
    /// Draw: stalemate, 50-move rule, insufficient material, repetition.
    Draw,
    /// Proven: the side to move mates in this many plies.
    Won(u16),
    /// Proven: the side to move is mated in this many plies (0: it is
    /// checkmated now).
    Lost(u16),
}

impl State {
    fn is_proven(self) -> bool {
        matches!(self, State::Won(_) | State::Lost(_))
    }
}

/// Index of "no node" in the child and sibling links (the root, index 0,
/// is never a child).
const NONE: u32 = 0;

/// One tree node: the move leading to it and its statistics. Children form
/// a singly linked list, newest first.
#[derive(Clone, Copy, Debug)]
struct Node {
    /// The move from the parent (`Move::NULL` at the root).
    mv: Move,
    state: State,
    /// Legal moves in the node's position (once [`State::Open`]).
    move_count: u16,
    /// Children created so far: they are the first `child_count` moves in
    /// move-ordering order.
    child_count: u16,
    first_child: u32,
    next_sibling: u32,
    /// Number of iterations through this node.
    visits: u32,
    /// Sum of the values, for the side that played `mv`.
    value: f64,
}

impl Node {
    fn new(mv: Move) -> Node {
        Node {
            mv,
            state: State::New,
            move_count: 0,
            child_count: 0,
            first_child: NONE,
            next_sibling: NONE,
            visits: 0,
            value: 0.0,
        }
    }

    /// Mean value for the side that played `mv`; 0.5 if unvisited.
    fn win_rate(&self) -> f64 {
        if self.visits == 0 {
            0.5
        } else {
            self.value / f64::from(self.visits)
        }
    }
}

/// The children of `parent` in creation (move-ordering) order.
fn children(nodes: &[Node], parent: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(usize::from(nodes[parent].child_count));
    let mut i = nodes[parent].first_child;
    while i != NONE {
        out.push(i as usize);
        i = nodes[i as usize].next_sibling;
    }
    out.reverse();
    out
}

/// Legal moves of `pos` in move-ordering order (captures by MVV-LVA, then
/// quiet moves; stable).
fn ordered_moves(pos: &Position) -> Vec<Move> {
    let moves = pos.legal_moves();
    let mut scores = [0; MAX_MOVES];
    score_moves(pos, &moves, Move::NULL, [Move::NULL; 2], &mut scores);
    let mut order: Vec<(Move, i32)> = moves.iter().copied().zip(scores).collect();
    order.sort_by_key(|&(_, s)| std::cmp::Reverse(s));
    order.into_iter().map(|(mv, _)| mv).collect()
}

/// Monte Carlo tree search engine (UCT with a quiescence-search leaf
/// evaluation; see the [module docs](self)).
#[derive(Debug)]
pub struct Mcts {
    weights: Weights,
    history: Vec<u64>,
    stop: StopFlag,
    candidate_count: usize,
    max_tree_nodes: usize,
    /// The node arena, kept between searches to reuse its allocation.
    nodes: Vec<Node>,
    /// The quiescence search needs a table and killers; it uses neither.
    tt: TranspositionTable,
    killers: Killers,
    /// The position after our last chosen move, for the opponent read.
    memory: Option<explain::Memory>,
}

impl Default for Mcts {
    fn default() -> Mcts {
        Mcts::new()
    }
}

impl Mcts {
    /// An engine with default [`Weights`] and a 16 MB node arena.
    pub fn new() -> Mcts {
        Mcts::with_weights(Weights::default())
    }

    /// An engine with the given evaluation weights and a 16 MB arena.
    pub fn with_weights(weights: Weights) -> Mcts {
        Mcts::with_tree_size(weights, DEFAULT_TREE_MB)
    }

    /// An engine with the given weights and a node arena of at most `mb`
    /// megabytes (one node per iteration; at least the root and its
    /// children). The arena grows as needed up to that size; once it is
    /// full the tree stops growing and the search goes on in it.
    pub fn with_tree_size(weights: Weights, mb: usize) -> Mcts {
        let max_tree_nodes =
            (mb.saturating_mul(1024 * 1024) / size_of::<Node>()).clamp(MAX_MOVES + 1, 1 << 31);
        Mcts {
            weights,
            history: Vec::new(),
            stop: StopFlag::new(),
            candidate_count: DEFAULT_CANDIDATES,
            max_tree_nodes,
            nodes: Vec::new(),
            tt: TranspositionTable::new(0),
            killers: Killers::default(),
            memory: None,
        }
    }

    /// Sets how many candidate moves (the chosen one included) the final
    /// [`Thought`] lists (default 4); 0 disables them.
    #[must_use]
    pub fn with_candidate_count(mut self, n: usize) -> Mcts {
        self.candidate_count = n;
        self
    }

    /// The evaluation weights.
    pub fn weights(&self) -> &Weights {
        &self.weights
    }

    /// Iteration budget for `limits` (`u64::MAX` if only time-limited).
    fn budget(limits: &Limits) -> u64 {
        let from_depth = limits.max_depth.map(iterations_for_depth);
        let budget = match (limits.max_nodes, from_depth) {
            (Some(n), Some(d)) => n.min(d),
            (Some(n), None) => n,
            (None, Some(d)) => d,
            (None, None) if limits.max_time_ms.is_none() => iterations_for_depth(DEFAULT_DEPTH),
            (None, None) => u64::MAX,
        };
        budget.max(1)
    }
}

/// The child of `parent` maximising UCB1 (ties: the earlier move), or
/// `None` if it has no children.
fn select(nodes: &[Node], parent: usize) -> Option<usize> {
    let ln_n = f64::from(nodes[parent].visits.max(1)).ln();
    let mut best = None;
    let mut best_score = f64::NEG_INFINITY;
    // Newest first: `>=` lets the earliest of equal children win.
    let mut i = nodes[parent].first_child;
    while i != NONE {
        let c = &nodes[i as usize];
        if matches!(c.state, State::Won(_)) {
            // A proven win for the opponent: never worth a visit.
            i = c.next_sibling;
            continue;
        }
        let n = f64::from(c.visits.max(1));
        let score = c.value / n + EXPLORATION * (ln_n / n).sqrt();
        if score >= best_score {
            best_score = score;
            best = Some(i as usize);
        }
        i = c.next_sibling;
    }
    best
}

/// The best child of `parent` (see [`ranked`]), or `None` if it has no
/// visited child.
fn best_child(nodes: &[Node], parent: usize) -> Option<usize> {
    ranked(nodes, parent)
        .first()
        .copied()
        .filter(|&i| nodes[i].visits > 0)
}

/// Sort class of a child for the side that plays into it: proven mates
/// first (shortest first), then unproven moves, then proven losses
/// (longest first).
fn rank_class(state: State) -> (u8, i32) {
    match state {
        State::Lost(k) => (0, i32::from(k)),
        State::Won(k) => (2, -i32::from(k)),
        _ => (1, 0),
    }
}

/// The children of `parent`, best first: by [`rank_class`], then visits,
/// then win rate; ties keep the move order.
fn ranked(nodes: &[Node], parent: usize) -> Vec<usize> {
    let mut children = children(nodes, parent);
    children.sort_by(|&a, &b| {
        let (a, b) = (&nodes[a], &nodes[b]);
        rank_class(a.state)
            .cmp(&rank_class(b.state))
            .then(b.visits.cmp(&a.visits))
            .then(b.win_rate().total_cmp(&a.win_rate()))
    });
    children
}

/// Updates the proof of the open node `parent` from its children (the
/// MCTS-Solver rule); returns whether it became proven.
fn prove(nodes: &mut [Node], parent: usize) -> bool {
    let p = nodes[parent];
    if p.state != State::Open {
        return false;
    }
    let mut fastest_win: Option<u16> = None;
    let mut all_lost = p.child_count == p.move_count;
    let mut slowest_loss = 0u16;
    let mut i = p.first_child;
    while i != NONE {
        let c = &nodes[i as usize];
        match c.state {
            State::Lost(k) => {
                let k = k.saturating_add(1);
                fastest_win = Some(fastest_win.map_or(k, |w| w.min(k)));
            }
            State::Won(k) => slowest_loss = slowest_loss.max(k.saturating_add(1)),
            _ => all_lost = false,
        }
        i = c.next_sibling;
    }
    let state = match fastest_win {
        Some(k) => State::Won(k),
        None if all_lost => State::Lost(slowest_loss),
        None => return false,
    };
    nodes[parent].state = state;
    true
}

/// One search run.
struct Run<'a> {
    nodes: &'a mut Vec<Node>,
    max_tree_nodes: usize,
    search: Search<'a>,
    root: Position,
    /// Game history keys, the root, then the current path.
    keys: Vec<u64>,
    root_index: usize,
    path: Vec<usize>,
    /// Deepest node reached by selection (plies from the root).
    max_depth: usize,
}

impl Run<'_> {
    /// Adds the next untried move of `node` (in position `pos`) as a child
    /// and returns it, if the node has one and the arena is not full.
    fn expand(&mut self, node: usize, pos: &Position) -> Option<usize> {
        let n = self.nodes[node];
        if n.child_count >= n.move_count || self.nodes.len() >= self.max_tree_nodes {
            return None;
        }
        let mv = *ordered_moves(pos).get(usize::from(n.child_count))?;
        // Fits: the arena is capped at 2^31 nodes.
        let index = self.nodes.len() as u32;
        let mut child = Node::new(mv);
        child.next_sibling = n.first_child;
        self.nodes.push(child);
        let parent = &mut self.nodes[node];
        parent.first_child = index;
        parent.child_count += 1;
        Some(index as usize)
    }

    /// One iteration: selection, expansion of one child, its evaluation,
    /// backpropagation. Returns false (and changes nothing) if the
    /// quiescence search was stopped.
    fn iterate(&mut self) -> bool {
        let mut pos = self.root;
        self.keys.truncate(self.root_index + 1);
        self.path.clear();
        self.path.push(0);
        let mut node = 0;
        // Value of the final node for its side to move.
        let value = loop {
            match self.nodes[node].state {
                State::Lost(_) => break 0.0,
                State::Won(_) => break 1.0,
                State::Draw => break 0.5,
                State::New => {
                    if search::is_draw(&self.keys, self.root_index, &pos) {
                        self.nodes[node].state = State::Draw;
                        break 0.5;
                    }
                    let moves = pos.legal_moves().len();
                    if moves == 0 {
                        let (state, v) = if pos.is_check() {
                            (State::Lost(0), 0.0)
                        } else {
                            (State::Draw, 0.5)
                        };
                        self.nodes[node].state = state;
                        break v;
                    }
                    let Some(v) = self.evaluate(&pos) else {
                        return false;
                    };
                    let n = &mut self.nodes[node];
                    n.state = State::Open;
                    // At most MAX_MOVES (256): fits.
                    n.move_count = moves as u16;
                    break v;
                }
                State::Open => {
                    let next = match self.expand(node, &pos) {
                        Some(child) => Some(child),
                        None => select(self.nodes, node),
                    };
                    let Some(next) = next else {
                        // Tree full before any child: evaluate again.
                        let Some(v) = self.evaluate(&pos) else {
                            return false;
                        };
                        break v;
                    };
                    node = next;
                    pos.make_move(self.nodes[node].mv);
                    self.keys.push(pos.hash());
                    self.path.push(node);
                }
            }
        };
        self.max_depth = self.max_depth.max(self.path.len() - 1);
        // The final node's value for the side that moved into it.
        let mut reward = 1.0 - value;
        for &i in self.path.iter().rev() {
            let n = &mut self.nodes[i];
            n.visits = n.visits.saturating_add(1);
            n.value += reward;
            reward = 1.0 - reward;
        }
        if self.nodes[node].state.is_proven() {
            for &i in self.path.iter().rev().skip(1) {
                if !prove(self.nodes, i) {
                    break;
                }
            }
        }
        true
    }

    /// Quiescence-search value of `pos` for its side to move, `None` if the
    /// search was stopped.
    fn evaluate(&mut self, pos: &Position) -> Option<f64> {
        let mut leaf = *pos;
        let cp = self.search.quiesce(&mut leaf, LEAF_QUIESCENCE_PLIES);
        (!self.search.stopped).then(|| win_probability(cp))
    }
}

/// Score of a root child for the root side to move: a mate score if
/// proven, else its win rate in centipawns.
fn child_score(node: &Node) -> i32 {
    match node.state {
        State::Lost(k) => MATE - i32::from(k) - 1,
        State::Won(k) => -MATE + i32::from(k) + 1,
        _ => centipawns(node.win_rate()),
    }
}

/// Rounded percentage of `part` in `total`.
fn percent(part: u32, total: u32) -> u32 {
    if total == 0 {
        0
    } else {
        // Exact in u64.
        ((u64::from(part) * 100 + u64::from(total) / 2) / u64::from(total)) as u32
    }
}

/// "1 point", "4 points".
fn points(n: i64) -> String {
    if n == 1 {
        "1 point".to_string()
    } else {
        format!("{n} points")
    }
}

/// A win rate in whole percent.
fn win_percent(node: &Node) -> i64 {
    (node.win_rate() * 100.0).round() as i64
}

impl Mcts {
    /// The thought for the current tree (without candidates).
    #[allow(clippy::too_many_arguments)]
    fn thought(
        nodes: &[Node],
        pos: &Position,
        breakdown: &[EvalTerm],
        depth: usize,
        iterations: u64,
        time_ms: u64,
        static_eval: i32,
        read: Option<&(String, i32)>,
    ) -> Thought {
        let root = &nodes[0];
        let best = best_child(nodes, 0).or_else(|| children(nodes, 0).first().copied());
        let (best_move, score, mate_in, visits) = match best {
            Some(i) => {
                let n = &nodes[i];
                let score = child_score(n);
                let mate = if n.state.is_proven() {
                    search::mate_in(score)
                } else {
                    None
                };
                (n.mv, score, mate, n.visits)
            }
            // Not one iteration ran: the first move in move order.
            None => (
                ordered_moves(pos).first().copied().unwrap_or(Move::NULL),
                static_eval,
                None,
                0,
            ),
        };
        let mut pv = vec![best_move];
        let mut at = best;
        while let Some(next) = at.and_then(|i| best_child(nodes, i)) {
            pv.push(nodes[next].mv);
            at = Some(next);
        }
        let pv = explain::legal_prefix(pos, &pv);
        let note = format!(
            "MCTS prefers {} ({}% of visits)",
            move_label(pos, best_move),
            percent(visits, root.visits)
        );
        Thought {
            best_move,
            score_cp: score,
            mate_in,
            depth: u8::try_from(depth).unwrap_or(u8::MAX),
            nodes: iterations,
            time_ms,
            summary: explain::summary_with(pos, score, &pv, breakdown, Some(note)),
            eval_breakdown: breakdown.to_vec(),
            principal_variation: pv,
            candidates: Vec::new(),
            opponent_read: read.map(|(text, previous)| explain::with_score(text, *previous, score)),
        }
    }

    /// The top root children (see [`ranked`]), with reasons.
    fn candidates(&self, pos: &Position) -> Vec<Candidate> {
        let nodes = &self.nodes;
        let total = nodes[0].visits;
        let children = ranked(nodes, 0);
        let Some(&best) = children.first() else {
            return Vec::new();
        };
        let best = &nodes[best];
        // Most visits of any other move, for "most explored".
        let runner_up = children[1..].iter().map(|&i| nodes[i].visits).max();
        children
            .iter()
            .copied()
            .filter(|&i| nodes[i].visits > 0)
            .take(self.candidate_count)
            .enumerate()
            .map(|(rank, i)| {
                let n = &nodes[i];
                let san = chess_core::to_san(pos, n.mv);
                let score = child_score(n);
                let stats = format!(
                    "{san}: {} visits ({}%), win rate {}%",
                    n.visits,
                    percent(n.visits, total),
                    win_percent(n)
                );
                let mate = search::mate_in(score).filter(|_| n.state.is_proven());
                let clause = if rank == 0 {
                    let mut parts = Vec::new();
                    match mate {
                        Some(m) if m > 0 => parts.push(format!("forces mate in {m}")),
                        Some(m) => parts.push(format!("every move gets mated; lasts {}", -m)),
                        None if runner_up.is_none_or(|r| n.visits > r) => {
                            parts.push("most explored".to_string());
                        }
                        None => parts.push("tied for most explored".to_string()),
                    }
                    parts.extend(explain::move_facts(pos, n.mv));
                    parts.join(", ")
                } else {
                    let after = pos.with_move(n.mv);
                    let reply = best_child(nodes, i)
                        .map(|r| {
                            format!(
                                " after {} (most visited reply)",
                                move_label(&after, nodes[r].mv)
                            )
                        })
                        .unwrap_or_default();
                    let diff = win_percent(best) - win_percent(n);
                    match mate {
                        Some(m) if m > 0 => format!("also forces mate, in {m}"),
                        Some(m) => format!("rejected: gets mated in {}{reply}", -m),
                        None if matches!(best.state, State::Lost(_)) => {
                            format!("rejected: no forced mate found{reply}")
                        }
                        None if n.visits == best.visits && diff > 0 => {
                            format!("tied on visits, win rate {} lower{reply}", points(diff))
                        }
                        None if n.visits == best.visits => {
                            format!("tied on visits and win rate{reply}")
                        }
                        None if diff > 0 => {
                            format!("rejected: win rate {} lower{reply}", points(diff))
                        }
                        None if diff == 0 => {
                            format!("rejected: same win rate, fewer visits{reply}")
                        }
                        None => format!(
                            "rejected: win rate {} higher but on fewer visits{reply}",
                            points(-diff)
                        ),
                    }
                };
                Candidate {
                    mv: n.mv,
                    score_cp: score,
                    reason: format!("{stats}; {clause}"),
                }
            })
            .collect()
    }
}

impl Engine for Mcts {
    fn name(&self) -> &str {
        "MCTS"
    }

    /// Runs the search (see the [module docs](self)). Streamed thoughts
    /// have no candidates; the returned one lists the most visited root
    /// moves (see [`Mcts::with_candidate_count`]).
    fn think(
        &mut self,
        pos: &Position,
        limits: Limits,
        on_update: &mut dyn FnMut(&Thought),
    ) -> Thought {
        self.stop.reset();
        let start = Instant::now();
        let elapsed_ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let breakdown = eval::breakdown(pos, &self.weights);
        let memory = self.memory.take();
        let read = memory
            .as_ref()
            .and_then(|m| explain::read_opponent(m, pos, &self.weights).map(|r| (r, m.score)));

        let moves = pos.legal_moves();
        if moves.is_empty() {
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
                opponent_read: read
                    .map(|(text, previous)| explain::with_score(&text, previous, score)),
                summary: summary.to_string(),
            };
        }

        self.nodes.clear();
        let mut root = Node::new(Move::NULL);
        root.state = State::Open;
        // At most MAX_MOVES (256): fits.
        root.move_count = moves.len() as u16;
        self.nodes.push(root);

        let static_eval = eval::evaluate(pos, &self.weights);
        let budget = Mcts::budget(&limits);
        let update_every = (budget / 10).max(1);
        // The quiescence search only needs the clock and the stop flag.
        let search_limits = Limits {
            max_time_ms: limits.max_time_ms,
            ..Limits::default()
        };
        let mut keys = Vec::with_capacity(self.history.len() + 64);
        keys.extend_from_slice(&self.history);
        keys.push(pos.hash());
        let root_index = keys.len() - 1;
        let mut iterations = 0u64;
        let mut last_update_ms = 0;
        let depth = {
            let mut run = Run {
                nodes: &mut self.nodes,
                max_tree_nodes: self.max_tree_nodes,
                search: Search::new(
                    &mut self.tt,
                    &mut self.killers,
                    &self.weights,
                    &self.stop,
                    &search_limits,
                    &[],
                    pos,
                ),
                root: *pos,
                keys,
                root_index,
                path: Vec::new(),
                max_depth: 0,
            };
            while iterations < budget {
                if iterations % CHECK_INTERVAL == 0
                    && (self.stop.is_stopped()
                        || limits.max_time_ms.is_some_and(|t| elapsed_ms() >= t))
                {
                    break;
                }
                if !run.iterate() {
                    break;
                }
                iterations += 1;
                let proven = run.nodes[0].state.is_proven();
                let now = elapsed_ms();
                if proven {
                    // The root is solved: more iterations change nothing.
                    break;
                }
                if iterations % update_every == 0 || now >= last_update_ms + UPDATE_MS {
                    last_update_ms = now;
                    on_update(&Mcts::thought(
                        run.nodes,
                        pos,
                        &breakdown,
                        run.max_depth,
                        iterations,
                        now,
                        static_eval,
                        read.as_ref(),
                    ));
                }
            }
            run.max_depth
        };

        let mut best = Mcts::thought(
            &self.nodes,
            pos,
            &breakdown,
            depth,
            iterations,
            elapsed_ms(),
            static_eval,
            read.as_ref(),
        );
        if self.candidate_count > 0 {
            best.candidates = self.candidates(pos);
        }
        let after = pos.with_move(best.best_move);
        self.memory = Some(explain::Memory {
            after,
            breakdown: eval::breakdown(&after, &self.weights),
            score: best.score_cp,
            expected: best.principal_variation.get(1).copied(),
        });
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
        self.history.clear();
        self.memory = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logistic_round_trip() {
        assert!((win_probability(0) - 0.5).abs() < 1e-12);
        assert!((win_probability(400) - 10.0 / 11.0).abs() < 1e-12);
        for cp in [-1000, -250, -1, 0, 1, 37, 400, 1100] {
            assert_eq!(centipawns(win_probability(cp)), cp);
        }
        assert_eq!(centipawns(1.0), centipawns(0.999));
        assert!(centipawns(0.0) < -1000);
    }

    #[test]
    fn budget_from_limits() {
        assert_eq!(Mcts::budget(&Limits::depth(1)), 128);
        assert_eq!(Mcts::budget(&Limits::depth(0)), 128);
        assert_eq!(Mcts::budget(&Limits::nodes(0)), 1);
        assert_eq!(Mcts::budget(&Limits::default()), 4096);
        assert_eq!(Mcts::budget(&Limits::time(10)), u64::MAX);
        let both = Limits {
            max_nodes: Some(100),
            ..Limits::depth(3)
        };
        assert_eq!(Mcts::budget(&both), 100);
    }

    #[test]
    fn percentages() {
        assert_eq!(percent(1, 3), 33);
        assert_eq!(percent(2, 3), 67);
        assert_eq!(percent(0, 0), 0);
    }
}
