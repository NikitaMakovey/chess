//! The engine's report about a search: [`Thought`].

use core::time::Duration;

use chess_core::Move;
use serde::{Deserialize, Serialize};

/// What an engine thinks about a position: its chosen move, score, the line
/// it expects and supporting detail for the UI.
///
/// Moves serialize as their raw `u16` encoding (see [`chess_core::Move`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thought {
    /// The move the engine plays; [`Move::NULL`] if there is no legal move.
    pub best_move: Move,
    /// Score in centipawns from the side to move's point of view. For mate
    /// scores this is the raw search score (`±(MATE - plies)`, see
    /// [`MATE`](crate::MATE)); prefer [`mate_in`](Self::mate_in) for display.
    pub score_cp: i32,
    /// Mate distance in moves (not plies): positive if the side to move
    /// mates, negative if it gets mated. `Some(0)` if the side to move is
    /// already checkmated.
    pub mate_in: Option<i32>,
    /// Depth (plies) of the last completed iteration; for
    /// [`Mcts`](crate::Mcts) the deepest tree node reached by selection.
    pub depth: u8,
    /// Nodes searched (main search plus quiescence); for
    /// [`Mcts`](crate::Mcts) the number of iterations (playouts).
    pub nodes: u64,
    /// Elapsed time in milliseconds.
    pub time_ms: u64,
    /// Evaluation of the root position broken down by term.
    pub eval_breakdown: Vec<EvalTerm>,
    /// Expected line, starting with `best_move`.
    pub principal_variation: Vec<Move>,
    /// Candidate moves with exact scores and template reasons (see
    /// [`explain`](crate::explain)): the chosen move first, then the
    /// runner-up root moves best first ([`Mcts`](crate::Mcts): the most
    /// visited root moves, by visits, with visit counts and win rates). Only in the final thought of a
    /// search with at least one completed iteration; empty in streamed
    /// updates. Runner-ups whose re-search hit a limit are left out.
    pub candidates: Vec<Candidate>,
    /// How the opponent's last move changed the position, if the position
    /// follows from the engine's previous move by one legal move.
    pub opponent_read: Option<String>,
    /// One-line summary: score bucket, the side to move's first moves of the
    /// principal variation and the largest breakdown term.
    pub summary: String,
}

impl Thought {
    /// The PGN comment for the move this thought chose, cutechess-cli
    /// style: score from the mover's point of view in pawns (or
    /// `+M3`/`-M2`), depth and `elapsed` time, then the summary, e.g.
    /// `+0.35/8 0.21s; White is slightly better`. Shared by the arena and
    /// the web app's PGN export.
    ///
    /// ```
    /// use core::time::Duration;
    /// use chess_core::Position;
    /// use engine::{AlphaBeta, Engine, Limits};
    ///
    /// let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
    /// let thought = AlphaBeta::new().think(&pos, Limits::depth(3), &mut |_| {});
    /// let comment = thought.pgn_comment(Duration::from_millis(210));
    /// assert!(comment.starts_with("+M1/3 0.21s"));
    /// ```
    pub fn pgn_comment(&self, elapsed: Duration) -> String {
        let score = match self.mate_in {
            Some(n) if n > 0 => format!("+M{n}"),
            Some(n) => format!("-M{}", -n),
            None => format!("{:+.2}", f64::from(self.score_cp) / 100.0),
        };
        let head = format!("{score}/{} {:.2}s", self.depth, elapsed.as_secs_f64());
        if self.summary.is_empty() {
            head
        } else {
            format!("{head}; {}", self.summary)
        }
    }
}

/// One term of the evaluation, with each side's contribution in centipawns
/// (after tapering and weighting). The term's net value from White's point
/// of view is `white - black`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalTerm {
    /// Term name, e.g. `"Material"`.
    pub name: String,
    /// White's contribution.
    pub white: i32,
    /// Black's contribution.
    pub black: i32,
}

/// A candidate move and why it was (not) chosen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// The move.
    pub mv: Move,
    /// Its score in centipawns from the side to move's point of view.
    pub score_cp: i32,
    /// Short explanation.
    pub reason: String,
}
