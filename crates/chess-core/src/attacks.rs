//! Attack tables for every piece type.
//!
//! * Knight, king and pawn attacks are `const` lookup tables.
//! * Bishop and rook attacks use "fancy" magic bitboards with hardcoded magic
//!   numbers (see the private `magics` module). The lookup tables (~840 KiB) together
//!   with the [`between`] / [`line()`] tables are built lazily on first use via
//!   [`std::sync::OnceLock`], so they do not bloat the (wasm) binary and no
//!   magic search ever happens at runtime. Call [`init`] to build them eagerly.
//!
//! All functions are pure and never panic.

use std::sync::OnceLock;

use crate::bitboard::Bitboard;
use crate::magics::{BISHOP_MAGICS, ROOK_MAGICS};
use crate::types::{Color, Square};

const fn leaper_table(deltas: &[(i8, i8)]) -> [u64; 64] {
    let mut table = [0u64; 64];
    let mut sq = 0;
    while sq < 64 {
        let f = (sq % 8) as i8;
        let r = (sq / 8) as i8;
        let mut i = 0;
        while i < deltas.len() {
            let (df, dr) = deltas[i];
            let (nf, nr) = (f + df, r + dr);
            if nf >= 0 && nf < 8 && nr >= 0 && nr < 8 {
                table[sq] |= 1u64 << (nr * 8 + nf);
            }
            i += 1;
        }
        sq += 1;
    }
    table
}

const KNIGHT: [u64; 64] = leaper_table(&[
    (1, 2),
    (2, 1),
    (2, -1),
    (1, -2),
    (-1, -2),
    (-2, -1),
    (-2, 1),
    (-1, 2),
]);
const KING: [u64; 64] = leaper_table(&[
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
]);
const PAWN: [[u64; 64]; 2] = [
    leaper_table(&[(-1, 1), (1, 1)]),
    leaper_table(&[(-1, -1), (1, -1)]),
];

const ROOK_DIRS: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const BISHOP_DIRS: [(i8, i8); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];

/// Squares attacked by a knight on `sq`.
#[inline]
pub fn knight_attacks(sq: Square) -> Bitboard {
    Bitboard(KNIGHT[sq.index()])
}

/// Squares attacked by a king on `sq`.
#[inline]
pub fn king_attacks(sq: Square) -> Bitboard {
    Bitboard(KING[sq.index()])
}

/// Squares attacked (diagonally) by a pawn of `color` standing on `sq`.
#[inline]
pub fn pawn_attacks(color: Color, sq: Square) -> Bitboard {
    Bitboard(PAWN[color.index()][sq.index()])
}

/// Squares attacked by a bishop on `sq` given the occupancy `occupied`.
///
/// The first blocker in each direction is included (it may be a capture).
#[inline]
pub fn bishop_attacks(sq: Square, occupied: Bitboard) -> Bitboard {
    let t = tables();
    Bitboard(t.bishop_table[t.bishop[sq.index()].index(occupied.0)])
}

/// Squares attacked by a rook on `sq` given the occupancy `occupied`.
#[inline]
pub fn rook_attacks(sq: Square, occupied: Bitboard) -> Bitboard {
    let t = tables();
    Bitboard(t.rook_table[t.rook[sq.index()].index(occupied.0)])
}

/// Squares attacked by a queen on `sq` given the occupancy `occupied`.
#[inline]
pub fn queen_attacks(sq: Square, occupied: Bitboard) -> Bitboard {
    bishop_attacks(sq, occupied) | rook_attacks(sq, occupied)
}

/// Squares strictly between `a` and `b` if they share a rank, file or
/// diagonal; otherwise empty.
#[inline]
pub fn between(a: Square, b: Square) -> Bitboard {
    Bitboard(tables().between[a.index()][b.index()])
}

/// The full board-edge-to-edge line through `a` and `b` (including both) if
/// they share a rank, file or diagonal; otherwise empty. `line(a, a)` is empty.
#[inline]
pub fn line(a: Square, b: Square) -> Bitboard {
    Bitboard(tables().line[a.index()][b.index()])
}

/// Builds the lazily-initialised tables now (otherwise done on first use).
pub fn init() {
    let _ = tables();
}

/// Magic lookup parameters for one square.
#[derive(Clone, Copy, Default)]
struct Magic {
    mask: u64,
    magic: u64,
    shift: u32,
    offset: usize,
}

impl Magic {
    #[inline]
    fn index(&self, occupied: u64) -> usize {
        self.offset + ((occupied & self.mask).wrapping_mul(self.magic) >> self.shift) as usize
    }
}

struct Tables {
    rook: [Magic; 64],
    bishop: [Magic; 64],
    rook_table: Box<[u64]>,
    bishop_table: Box<[u64]>,
    between: Box<[[u64; 64]; 64]>,
    line: Box<[[u64; 64]; 64]>,
}

static TABLES: OnceLock<Tables> = OnceLock::new();

#[inline]
fn tables() -> &'static Tables {
    TABLES.get_or_init(build_tables)
}

/// Slow reference: walk rays from `sq`, stopping at (and including) blockers.
pub(crate) fn slide_attacks(sq: Square, occupied: u64, dirs: &[(i8, i8); 4]) -> u64 {
    let mut attacks = 0;
    for &(df, dr) in dirs {
        let mut cur = sq;
        while let Some(next) = cur.offset(df, dr) {
            attacks |= 1u64 << next.index();
            if occupied & (1u64 << next.index()) != 0 {
                break;
            }
            cur = next;
        }
    }
    attacks
}

/// Relevant-occupancy mask: ray squares excluding the board edge at each ray end.
fn relevant_mask(sq: Square, dirs: &[(i8, i8); 4]) -> u64 {
    let mut mask = 0;
    for &(df, dr) in dirs {
        let mut cur = sq;
        while let Some(next) = cur.offset(df, dr) {
            if next.offset(df, dr).is_none() {
                break;
            }
            mask |= 1u64 << next.index();
            cur = next;
        }
    }
    mask
}

fn build_slider(magics: &[u64; 64], dirs: &[(i8, i8); 4]) -> ([Magic; 64], Box<[u64]>) {
    let mut entries = [Magic::default(); 64];
    let mut offset = 0usize;
    for (i, sq) in Square::all().enumerate() {
        let mask = relevant_mask(sq, dirs);
        let bits = mask.count_ones();
        entries[i] = Magic {
            mask,
            magic: magics[i],
            shift: 64 - bits,
            offset,
        };
        offset += 1usize << bits;
    }
    let mut table = vec![0u64; offset].into_boxed_slice();
    for (i, sq) in Square::all().enumerate() {
        let m = entries[i];
        // Carry-rippler enumeration of all subsets of the mask.
        let mut subset = 0u64;
        loop {
            if let Some(slot) = table.get_mut(m.index(subset)) {
                *slot = slide_attacks(sq, subset, dirs);
            }
            subset = subset.wrapping_sub(m.mask) & m.mask;
            if subset == 0 {
                break;
            }
        }
    }
    (entries, table)
}

fn build_tables() -> Tables {
    let (rook, rook_table) = build_slider(&ROOK_MAGICS, &ROOK_DIRS);
    let (bishop, bishop_table) = build_slider(&BISHOP_MAGICS, &BISHOP_DIRS);
    let mut between = Box::new([[0u64; 64]; 64]);
    let mut line = Box::new([[0u64; 64]; 64]);
    for a in Square::all() {
        for b in Square::all() {
            if a == b {
                continue;
            }
            let bb = 1u64 << b.index();
            let ba = 1u64 << a.index();
            for dirs in [&ROOK_DIRS, &BISHOP_DIRS] {
                if slide_attacks(a, 0, dirs) & bb != 0 {
                    between[a.index()][b.index()] =
                        slide_attacks(a, bb, dirs) & slide_attacks(b, ba, dirs);
                    line[a.index()][b.index()] =
                        (slide_attacks(a, 0, dirs) & slide_attacks(b, 0, dirs)) | ba | bb;
                }
            }
        }
    }
    Tables {
        rook,
        bishop,
        rook_table,
        bishop_table,
        between,
        line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift for test occupancies.
    fn rng(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn magics_match_reference() {
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        for sq in Square::all() {
            for _ in 0..2000 {
                let occ = rng(&mut s) & rng(&mut s);
                assert_eq!(
                    rook_attacks(sq, Bitboard(occ)).0,
                    slide_attacks(sq, occ, &ROOK_DIRS),
                    "rook {sq}"
                );
                assert_eq!(
                    bishop_attacks(sq, Bitboard(occ)).0,
                    slide_attacks(sq, occ, &BISHOP_DIRS),
                    "bishop {sq}"
                );
            }
        }
    }

    #[test]
    fn exhaustive_subsets_match_reference() {
        for sq in Square::all() {
            for dirs in [&ROOK_DIRS, &BISHOP_DIRS] {
                let mask = relevant_mask(sq, dirs);
                let mut subset = 0u64;
                loop {
                    let got = if dirs == &ROOK_DIRS {
                        rook_attacks(sq, Bitboard(subset))
                    } else {
                        bishop_attacks(sq, Bitboard(subset))
                    };
                    assert_eq!(got.0, slide_attacks(sq, subset, dirs));
                    subset = subset.wrapping_sub(mask) & mask;
                    if subset == 0 {
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn leapers() {
        assert_eq!(knight_attacks(Square::A1).count(), 2);
        assert_eq!(knight_attacks(Square::E4).count(), 8);
        assert_eq!(king_attacks(Square::H8).count(), 3);
        assert_eq!(
            pawn_attacks(Color::White, Square::E4),
            Bitboard::from_square(Square::D5) | Bitboard::from_square(Square::F5)
        );
        assert_eq!(pawn_attacks(Color::Black, Square::A1), Bitboard::EMPTY);
    }

    #[test]
    fn between_and_line() {
        assert_eq!(between(Square::A1, Square::D4).count(), 2);
        assert_eq!(between(Square::A1, Square::B3), Bitboard::EMPTY);
        assert_eq!(line(Square::A1, Square::B2).count(), 8);
        assert_eq!(line(Square::E1, Square::E5), Bitboard::FILES[4]);
        assert_eq!(line(Square::A1, Square::B3), Bitboard::EMPTY);
    }
}
