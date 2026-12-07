//! # engine
//!
//! Chess engines for the Explainable Chess project, built on [`chess_core`].
//!
//! * [`Engine`]: the common interface. An engine searches a position within
//!   [`Limits`], streams progress as [`Thought`]s and returns its final one.
//! * [`AlphaBeta`]: classical negamax alpha-beta with iterative deepening,
//!   quiescence search, a transposition table and killer moves.
//! * [`Mcts`]: Monte Carlo tree search (UCT) with a quiescence-search leaf
//!   evaluation; its candidates show visit counts and win rates.
//! * [`RandomEngine`]: a seeded uniformly random mover (a baseline).
//! * [`personality`]: named evaluation weight presets (`aggressive`,
//!   `positional`, ...).
//! * [`EngineSpec`]: builds an engine from a string such as `"alphabeta"`
//!   or `"mcts:aggressive"`.
//! * [`eval`]: a tapered, hand-written evaluation whose score can be broken
//!   down into named terms ([`eval::breakdown`]).
//! * [`explain`]: templates that turn search data into the [`Thought`]'s
//!   candidates, summary and opponent read.
//!
//! The crate never reads the system clock through `std::time` (it panics on
//! `wasm32-unknown-unknown`); it uses [`web_time`] instead, so it runs both
//! natively and in the browser.
//!
//! ```
//! use chess_core::Position;
//! use engine::{AlphaBeta, Engine, Limits};
//!
//! let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
//! let mut engine = AlphaBeta::new();
//! let thought = engine.think(&pos, Limits::depth(3), &mut |_| {});
//! assert_eq!(thought.best_move.to_uci(), "d1d8");
//! assert_eq!(thought.mate_in, Some(1));
//! ```

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod alphabeta;
pub mod eval;
pub mod explain;
mod limits;
pub mod mcts;
mod ordering;
pub mod personality;
mod pst;
mod random;
mod search;
mod spec;
mod thought;
mod tt;

pub use alphabeta::{AlphaBeta, DEFAULT_DEPTH};
pub use eval::{Weights, breakdown, evaluate};
pub use limits::{Limits, StopFlag};
pub use mcts::Mcts;
pub use personality::Personality;
pub use random::RandomEngine;
pub use search::MATE;
pub use spec::{EngineSpec, SpecError};
pub use thought::{Candidate, EvalTerm, Thought};

use chess_core::Position;

/// A chess engine: something that picks a move for a position.
pub trait Engine {
    /// Display name of the engine.
    fn name(&self) -> &str;

    /// Search the position within the limits and report progress through
    /// `on_update`. Returns the final [`Thought`]; its `best_move` is legal
    /// in `pos`, or [`Move::NULL`](chess_core::Move::NULL) if `pos` has no
    /// legal moves (checkmate or stalemate).
    fn think(
        &mut self,
        pos: &Position,
        limits: Limits,
        on_update: &mut dyn FnMut(&Thought),
    ) -> Thought;

    /// Positions (Zobrist keys) of the game so far, oldest first, NOT
    /// including `pos` itself, used for repetition detection. Default no-op.
    ///
    /// The product spec's `think` signature carries no move history; like a
    /// UCI engine receiving `position ... moves ...`, the engine needs it to
    /// see repetitions, hence this minimal addition.
    fn set_history(&mut self, _keys: &[u64]) {}

    /// Clear the transposition table, killers and any remembered state for a
    /// new game. Default no-op.
    fn new_game(&mut self) {}

    /// A handle that stops the running search of this engine when
    /// triggered, from any thread. The default is a fresh flag that nothing
    /// watches, for engines whose search is instant.
    fn stop_flag(&self) -> StopFlag {
        StopFlag::new()
    }
}
