//! Search limits and cooperative cancellation.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

/// Limits for one [`Engine::think`](crate::Engine::think) call. The search
/// stops at whichever limit is hit first.
///
/// If every field is `None` the engine uses a default depth (6 for
/// [`AlphaBeta`](crate::AlphaBeta)) so a search always terminates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Maximum iterative-deepening depth in plies ([`Mcts`](crate::Mcts):
    /// an iteration budget of `2^(depth + 6)`). `Some(0)` is treated as 1:
    /// the engine always returns a legal move.
    pub max_depth: Option<u8>,
    /// Maximum wall-clock time in milliseconds.
    pub max_time_ms: Option<u64>,
    /// Maximum number of searched nodes (checked every 1024 nodes, so the
    /// count may overshoot slightly); for [`Mcts`](crate::Mcts) the exact
    /// number of iterations.
    pub max_nodes: Option<u64>,
}

impl Limits {
    /// Highest skill level accepted by [`Limits::for_level`].
    pub const MAX_LEVEL: u8 = 10;

    /// Search to a fixed depth (plies).
    pub const fn depth(depth: u8) -> Limits {
        Limits {
            max_depth: Some(depth),
            max_time_ms: None,
            max_nodes: None,
        }
    }

    /// Search for at most `ms` milliseconds.
    pub const fn time(ms: u64) -> Limits {
        Limits {
            max_depth: None,
            max_time_ms: Some(ms),
            max_nodes: None,
        }
    }

    /// Search at most `nodes` nodes.
    pub const fn nodes(nodes: u64) -> Limits {
        Limits {
            max_depth: None,
            max_time_ms: None,
            max_nodes: Some(nodes),
        }
    }

    /// Limits for a skill level. Levels are clamped to `1..=10`.
    ///
    /// | level | max depth | max time |
    /// |-------|-----------|----------|
    /// | 1     | 1         | 200 ms   |
    /// | 2     | 2         | 400 ms   |
    /// | 3     | 3         | 600 ms   |
    /// | 4     | 4         | 800 ms   |
    /// | 5     | 5         | 1000 ms  |
    /// | 6     | 6         | 1200 ms  |
    /// | 7     | 7         | 1400 ms  |
    /// | 8     | 8         | 1600 ms  |
    /// | 9     | 9         | 1800 ms  |
    /// | 10    | 10        | 2000 ms  |
    ///
    /// Level `n` searches to depth `n` or for `200 * n` ms, whichever comes
    /// first. [`Mcts`](crate::Mcts) maps the depth to an iteration budget
    /// of `2^(n + 6)` (level 1: 128, level 5: 2048, level 10: 65 536
    /// iterations; see [`mcts::iterations_for_depth`](crate::mcts::iterations_for_depth)),
    /// so its levels scale the same way.
    pub const fn for_level(level: u8) -> Limits {
        let level = if level < 1 {
            1
        } else if level > Self::MAX_LEVEL {
            Self::MAX_LEVEL
        } else {
            level
        };
        Limits {
            max_depth: Some(level),
            max_time_ms: Some(200 * level as u64),
            max_nodes: None,
        }
    }

    /// True if no limit is set.
    pub const fn is_unlimited(&self) -> bool {
        self.max_depth.is_none() && self.max_time_ms.is_none() && self.max_nodes.is_none()
    }
}

/// A shared flag to stop a running search from elsewhere (another thread,
/// or a UI callback). Clones share the same flag.
///
/// The search polls it every 1024 nodes and then returns the best move found
/// so far. [`AlphaBeta`](crate::AlphaBeta) clears the flag when a new search
/// starts.
#[derive(Clone, Debug, Default)]
pub struct StopFlag(Arc<AtomicBool>);

impl StopFlag {
    /// A new, cleared flag.
    pub fn new() -> StopFlag {
        StopFlag::default()
    }

    /// Requests the search to stop.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// True once [`stop`](Self::stop) has been called (and not reset since).
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Clears the flag.
    pub fn reset(&self) {
        self.0.store(false, Ordering::Relaxed);
    }
}
