//! Perft: exhaustive legal-move-tree node counting for move generator testing.

use crate::moves::Move;
use crate::position::Position;

/// Counts the leaf nodes of the legal move tree of depth `depth`.
///
/// Uses make/unmake on a private copy and bulk-counts at depth 1.
/// `perft(pos, 0) == 1`.
pub fn perft(pos: &Position, depth: u32) -> u64 {
    let mut pos = *pos;
    perft_inner(&mut pos, depth)
}

fn perft_inner(pos: &mut Position, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let moves = pos.legal_moves();
    if depth == 1 {
        return moves.len() as u64;
    }
    let mut nodes = 0;
    for &m in &moves {
        let undo = pos.make_move(m);
        nodes += perft_inner(pos, depth - 1);
        pos.unmake_move(m, undo);
    }
    nodes
}

/// Perft split by root move: `(move, leaf count of its subtree)` for each
/// legal move, in generation order. Sums to `perft(pos, depth)` for
/// `depth >= 1`; empty for `depth == 0`.
pub fn perft_divide(pos: &Position, depth: u32) -> Vec<(Move, u64)> {
    if depth == 0 {
        return Vec::new();
    }
    let mut pos = *pos;
    pos.legal_moves()
        .iter()
        .map(|&m| {
            let undo = pos.make_move(m);
            let n = perft_inner(&mut pos, depth - 1);
            pos.unmake_move(m, undo);
            (m, n)
        })
        .collect()
}
