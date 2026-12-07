//! A baseline engine that plays uniformly random legal moves.

use chess_core::{Move, Position};
use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};

use crate::Engine;
use crate::limits::Limits;
use crate::thought::Thought;

/// Plays a uniformly random legal move, from a seeded (deterministic) PRNG.
#[derive(Clone, Debug)]
pub struct RandomEngine {
    rng: SmallRng,
}

impl RandomEngine {
    /// Seed used by [`RandomEngine::default`].
    pub const DEFAULT_SEED: u64 = 0x5EED;

    /// An engine whose move sequence is determined by `seed`.
    pub fn new(seed: u64) -> RandomEngine {
        RandomEngine {
            rng: SmallRng::seed_from_u64(seed),
        }
    }
}

impl Default for RandomEngine {
    fn default() -> RandomEngine {
        RandomEngine::new(Self::DEFAULT_SEED)
    }
}

impl Engine for RandomEngine {
    fn name(&self) -> &str {
        "Random"
    }

    fn think(
        &mut self,
        pos: &Position,
        _limits: Limits,
        on_update: &mut dyn FnMut(&Thought),
    ) -> Thought {
        let moves = pos.legal_moves();
        let best_move = if moves.is_empty() {
            Move::NULL
        } else {
            moves[self.rng.random_range(0..moves.len())]
        };
        let summary = if !moves.is_empty() {
            "Random move"
        } else if pos.is_check() {
            "Checkmate: no legal moves"
        } else {
            "Stalemate: no legal moves"
        };
        let thought = Thought {
            best_move,
            score_cp: 0,
            mate_in: None,
            depth: 0,
            nodes: 0,
            time_ms: 0,
            eval_breakdown: Vec::new(),
            principal_variation: if best_move.is_null() {
                Vec::new()
            } else {
                vec![best_move]
            },
            candidates: Vec::new(),
            opponent_read: None,
            summary: summary.to_string(),
        };
        on_update(&thought);
        thought
    }
}
