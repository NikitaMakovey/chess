//! Piece-square tables (midgame and endgame), in centipawns.
//!
//! Hand-written in the spirit of the well-known "Simplified Evaluation
//! Function": centralise knights and bishops, push pawns, put rooks on the
//! 7th rank, keep the king sheltered in the middlegame and active in the
//! endgame. Tables are laid out as seen from White's side of the board, rank 8
//! first (`table[0]` is a8, `table[63]` is h1); [`index`] maps a square to an
//! entry for either color, so Black reads them mirrored.

use chess_core::{Color, PieceKind, Square};

#[rustfmt::skip]
const PAWN_MG: [i32; 64] = [
      0,   0,   0,   0,   0,   0,   0,   0,
     45,  45,  45,  45,  45,  45,  45,  45,
     12,  12,  20,  28,  28,  20,  12,  12,
      6,   6,  10,  22,  22,  10,   6,   6,
      0,   0,   5,  18,  18,   5,   0,   0,
      4,  -4,  -8,   2,   2,  -8,  -4,   4,
      4,   8,   8, -18, -18,   8,   8,   4,
      0,   0,   0,   0,   0,   0,   0,   0,
];

#[rustfmt::skip]
const PAWN_EG: [i32; 64] = [
      0,   0,   0,   0,   0,   0,   0,   0,
     70,  70,  65,  60,  60,  65,  70,  70,
     40,  40,  35,  30,  30,  35,  40,  40,
     20,  20,  15,  12,  12,  15,  20,  20,
     10,  10,   6,   4,   4,   6,  10,  10,
      4,   4,   2,   0,   0,   2,   4,   4,
      0,   0,   0,   0,   0,   0,   0,   0,
      0,   0,   0,   0,   0,   0,   0,   0,
];

#[rustfmt::skip]
const KNIGHT_MG: [i32; 64] = [
    -50, -38, -28, -28, -28, -28, -38, -50,
    -38, -18,   0,   2,   2,   0, -18, -38,
    -28,   2,  12,  16,  16,  12,   2, -28,
    -28,   4,  16,  22,  22,  16,   4, -28,
    -28,   0,  14,  20,  20,  14,   0, -28,
    -28,   4,  10,  14,  14,  10,   4, -28,
    -38, -18,   0,   4,   4,   0, -18, -38,
    -50, -36, -28, -28, -28, -28, -36, -50,
];

#[rustfmt::skip]
const KNIGHT_EG: [i32; 64] = [
    -45, -32, -24, -20, -20, -24, -32, -45,
    -32, -16,  -4,   0,   0,  -4, -16, -32,
    -24,  -4,   8,  12,  12,   8,  -4, -24,
    -20,   0,  12,  18,  18,  12,   0, -20,
    -20,   0,  12,  18,  18,  12,   0, -20,
    -24,  -4,   8,  12,  12,   8,  -4, -24,
    -32, -16,  -4,   0,   0,  -4, -16, -32,
    -45, -32, -24, -20, -20, -24, -32, -45,
];

#[rustfmt::skip]
const BISHOP_MG: [i32; 64] = [
    -18, -10, -10, -10, -10, -10, -10, -18,
    -10,   0,   0,   0,   0,   0,   0, -10,
    -10,   0,   6,  10,  10,   6,   0, -10,
    -10,   6,   6,  10,  10,   6,   6, -10,
    -10,   0,  10,  12,  12,  10,   0, -10,
    -10,  10,  10,   8,   8,  10,  10, -10,
    -10,   6,   0,   2,   2,   0,   6, -10,
    -18, -10, -12, -10, -10, -12, -10, -18,
];

#[rustfmt::skip]
const BISHOP_EG: [i32; 64] = [
    -14,  -8,  -6,  -4,  -4,  -6,  -8, -14,
     -8,  -2,   0,   2,   2,   0,  -2,  -8,
     -6,   0,   4,   6,   6,   4,   0,  -6,
     -4,   2,   6,   8,   8,   6,   2,  -4,
     -4,   2,   6,   8,   8,   6,   2,  -4,
     -6,   0,   4,   6,   6,   4,   0,  -6,
     -8,  -2,   0,   2,   2,   0,  -2,  -8,
    -14,  -8,  -6,  -4,  -4,  -6,  -8, -14,
];

#[rustfmt::skip]
const ROOK_MG: [i32; 64] = [
      2,   4,   4,   6,   6,   4,   4,   2,
     12,  16,  16,  16,  16,  16,  16,  12,
     -4,   0,   0,   2,   2,   0,   0,  -4,
     -6,   0,   0,   2,   2,   0,   0,  -6,
     -6,   0,   0,   2,   2,   0,   0,  -6,
     -6,   0,   0,   2,   2,   0,   0,  -6,
     -8,  -2,   0,   2,   2,   0,  -2,  -8,
     -4,  -2,   2,   8,   8,   6,  -2,  -4,
];

#[rustfmt::skip]
const ROOK_EG: [i32; 64] = [
      6,   6,   6,   6,   6,   6,   6,   6,
     10,  10,  10,  10,  10,  10,  10,  10,
      2,   2,   2,   2,   2,   2,   2,   2,
      0,   0,   0,   0,   0,   0,   0,   0,
      0,   0,   0,   0,   0,   0,   0,   0,
     -2,  -2,  -2,  -2,  -2,  -2,  -2,  -2,
     -4,  -4,  -4,  -4,  -4,  -4,  -4,  -4,
     -6,  -4,  -2,   0,   0,  -2,  -4,  -6,
];

#[rustfmt::skip]
const QUEEN_MG: [i32; 64] = [
    -18, -10, -10,  -4,  -4, -10, -10, -18,
    -10,   0,   0,   0,   0,   0,   0, -10,
    -10,   0,   4,   4,   4,   4,   0, -10,
     -4,   0,   4,   6,   6,   4,   0,  -4,
     -4,   0,   4,   6,   6,   4,   0,  -4,
    -10,   2,   4,   4,   4,   4,   2, -10,
    -10,   0,   2,   0,   0,   0,   0, -10,
    -18, -10, -10,  -2,  -6, -10, -10, -18,
];

#[rustfmt::skip]
const QUEEN_EG: [i32; 64] = [
    -16,  -8,  -6,  -4,  -4,  -6,  -8, -16,
     -8,   0,   2,   4,   4,   2,   0,  -8,
     -6,   2,   8,  10,  10,   8,   2,  -6,
     -4,   4,  10,  14,  14,  10,   4,  -4,
     -4,   4,  10,  14,  14,  10,   4,  -4,
     -6,   2,   8,  10,  10,   8,   2,  -6,
     -8,   0,   2,   4,   4,   2,   0,  -8,
    -16,  -8,  -6,  -4,  -4,  -6,  -8, -16,
];

#[rustfmt::skip]
const KING_MG: [i32; 64] = [
    -32, -40, -40, -50, -50, -40, -40, -32,
    -32, -40, -40, -50, -50, -40, -40, -32,
    -32, -40, -40, -50, -50, -40, -40, -32,
    -32, -40, -40, -50, -50, -40, -40, -32,
    -22, -30, -30, -40, -40, -30, -30, -22,
    -12, -20, -20, -24, -24, -20, -20, -12,
     16,  16,  -4, -10, -10,  -4,  16,  16,
     18,  28,  12,  -4,   0,   8,  30,  20,
];

#[rustfmt::skip]
const KING_EG: [i32; 64] = [
    -48, -36, -28, -20, -20, -28, -36, -48,
    -30, -18,  -8,   0,   0,  -8, -18, -30,
    -28,  -8,  18,  28,  28,  18,  -8, -28,
    -28,  -8,  28,  38,  38,  28,  -8, -28,
    -28,  -8,  28,  38,  38,  28,  -8, -28,
    -28,  -8,  18,  28,  28,  18,  -8, -28,
    -30, -28,   0,   0,   0,   0, -28, -30,
    -48, -30, -30, -30, -30, -30, -30, -48,
];

/// Table entry index for a piece of `color` on `sq`.
#[inline]
const fn index(color: Color, sq: Square) -> usize {
    match color {
        // Tables are written rank 8 first, so White flips the rank.
        Color::White => sq.index() ^ 56,
        Color::Black => sq.index(),
    }
}

/// Midgame and endgame piece-square bonus for a piece of `color` and `kind`
/// standing on `sq`.
#[inline]
pub(crate) fn value(color: Color, kind: PieceKind, sq: Square) -> (i32, i32) {
    let i = index(color, sq);
    match kind {
        PieceKind::Pawn => (PAWN_MG[i], PAWN_EG[i]),
        PieceKind::Knight => (KNIGHT_MG[i], KNIGHT_EG[i]),
        PieceKind::Bishop => (BISHOP_MG[i], BISHOP_EG[i]),
        PieceKind::Rook => (ROOK_MG[i], ROOK_EG[i]),
        PieceKind::Queen => (QUEEN_MG[i], QUEEN_EG[i]),
        PieceKind::King => (KING_MG[i], KING_EG[i]),
    }
}
