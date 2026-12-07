//! Move ordering: transposition-table move first, then captures and queen
//! promotions by MVV-LVA (most valuable victim, least valuable attacker),
//! then the two killer moves of the ply, then the remaining quiet moves.
//! Under-promotions go last.

use chess_core::{MAX_MOVES, Move, PieceKind, Position};

use crate::search::MAX_PLY;

const TT_MOVE: i32 = 1_000_000;
const CAPTURE: i32 = 100_000;
const KILLER_1: i32 = 90_000;
const KILLER_2: i32 = 80_000;
const UNDER_PROMOTION: i32 = -100_000;

/// Two killer moves (quiet moves that caused a beta cutoff) per ply.
#[derive(Clone, Debug)]
pub(crate) struct Killers([[Move; 2]; MAX_PLY]);

impl Default for Killers {
    fn default() -> Killers {
        Killers([[Move::NULL; 2]; MAX_PLY])
    }
}

impl Killers {
    /// Killers recorded at `ply`.
    #[inline]
    pub fn get(&self, ply: usize) -> [Move; 2] {
        self.0.get(ply).copied().unwrap_or([Move::NULL; 2])
    }

    /// Records a quiet move that caused a cutoff at `ply`.
    #[inline]
    pub fn store(&mut self, ply: usize, mv: Move) {
        if let Some(slot) = self.0.get_mut(ply)
            && slot[0] != mv
        {
            slot[1] = slot[0];
            slot[0] = mv;
        }
    }

    /// Forgets all killers.
    pub fn clear(&mut self) {
        self.0.fill([Move::NULL; 2]);
    }
}

/// MVV-LVA score of a capture or promotion, `None` for a quiet move.
#[inline]
fn tactical_score(pos: &Position, mv: Move) -> Option<i32> {
    let promo = mv.promotion();
    if matches!(promo, Some(k) if k != PieceKind::Queen) {
        return Some(UNDER_PROMOTION);
    }
    if !mv.is_capture() && promo.is_none() {
        return None;
    }
    let victim = if mv.is_en_passant() {
        PieceKind::Pawn.index() as i32
    } else {
        pos.piece_at(mv.to()).map_or(0, |p| p.kind.index() as i32)
    };
    let attacker = pos.piece_at(mv.from()).map_or(0, |p| p.kind.index() as i32);
    let promo_bonus = if promo.is_some() { 64 } else { 0 };
    Some(CAPTURE + promo_bonus + 8 * victim - attacker)
}

/// Ordering scores for `moves` (higher first).
pub(crate) fn score_moves(
    pos: &Position,
    moves: &[Move],
    tt_move: Move,
    killers: [Move; 2],
    scores: &mut [i32; MAX_MOVES],
) {
    for (mv, score) in moves.iter().zip(scores.iter_mut()) {
        *score = if *mv == tt_move {
            TT_MOVE
        } else if let Some(s) = tactical_score(pos, *mv) {
            s
        } else if *mv == killers[0] {
            KILLER_1
        } else if *mv == killers[1] {
            KILLER_2
        } else {
            0
        };
    }
}

/// Selection step: moves the best-scored move of `moves[start..]` to
/// `start` and returns it.
#[inline]
pub(crate) fn pick_next(moves: &mut [Move], scores: &mut [i32], start: usize) -> Move {
    let mut best = start;
    for i in start + 1..moves.len() {
        if scores[i] > scores[best] {
            best = i;
        }
    }
    moves.swap(start, best);
    scores.swap(start, best);
    moves[start]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_tt_captures_killers_quiets() {
        // White queen can take a rook (d5) or a pawn (b7); Nc3 can take d5.
        let pos = Position::from_fen("4k3/1p6/8/3r4/8/2N5/8/1Q2K3 w - - 0 1").unwrap();
        let mut moves: Vec<Move> = pos.legal_moves().to_vec();
        let tt = pos.parse_uci("e1f2").unwrap();
        let killer = pos.parse_uci("b1a2").unwrap();
        let mut scores = [0; MAX_MOVES];
        score_moves(&pos, &moves, tt, [killer, Move::NULL], &mut scores);
        let n = moves.len();
        let mut order = Vec::new();
        for i in 0..n {
            order.push(pick_next(&mut moves, &mut scores[..n], i).to_uci());
        }
        assert_eq!(&order[..4], ["e1f2", "c3d5", "b1b7", "b1a2"]);
    }

    #[test]
    fn killers_shift() {
        let pos = Position::startpos();
        let a = pos.parse_uci("e2e4").unwrap();
        let b = pos.parse_uci("d2d4").unwrap();
        let mut k = Killers::default();
        k.store(3, a);
        k.store(3, a);
        assert_eq!(k.get(3), [a, Move::NULL]);
        k.store(3, b);
        assert_eq!(k.get(3), [b, a]);
        assert_eq!(k.get(MAX_PLY + 5), [Move::NULL; 2]);
    }
}
