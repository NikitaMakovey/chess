//! Static evaluation: classical, tapered, integer centipawns.
//!
//! Every term is computed separately for White and Black as a midgame and an
//! endgame value, blended by the game phase (24 = all minor and major pieces
//! on the board, 0 = only kings and pawns), then scaled by its [`Weights`]
//! percentage. The total is the sum over terms of `white - black`, so
//! [`breakdown`] adds up exactly to the evaluation.
//!
//! Terms:
//!
//! * **Material**: piece values (midgame / endgame).
//! * **Piece placement**: hand-written midgame / endgame piece-square tables.
//! * **Mobility**: for knights, bishops, rooks and queens, the attacked
//!   squares not occupied by own pieces and not attacked by enemy pawns.
//! * **King safety**: pawn shield in front of a castled king, and a penalty
//!   when two or more enemy pieces attack the zone around the king.
//! * **Pawn structure**: doubled, isolated and passed pawns (rank-scaled).
//! * **Bishop pair** and **Rook on open file** (open / half-open).
//!
//! The evaluation always stays below the mate range: each weighted term is
//! saturated to [`MAX_EVAL`], and so is [`evaluate`]'s total, so no
//! [`Weights`] can produce a fake mate score or an overflow.

use chess_core::attacks::{bishop_attacks, king_attacks, knight_attacks, rook_attacks};
use chess_core::{Bitboard, Color, PieceKind, Position, Square};
use serde::{Deserialize, Serialize};

use crate::pst;
use crate::search::MATE_BOUND;
use crate::thought::EvalTerm;

/// Multiplier, in percent, for each evaluation term (100 = unchanged,
/// 0 = ignore the term). Missing fields deserialize to 100. Any value is
/// accepted; the weighted terms saturate at [`MAX_EVAL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Weights {
    /// "Material".
    pub material: i32,
    /// "Piece placement".
    pub piece_placement: i32,
    /// "Mobility".
    pub mobility: i32,
    /// "King safety".
    pub king_safety: i32,
    /// "Pawn structure".
    pub pawn_structure: i32,
    /// "Bishop pair".
    pub bishop_pair: i32,
    /// "Rook on open file".
    pub rook_open_file: i32,
}

impl Default for Weights {
    fn default() -> Weights {
        Weights {
            material: 100,
            piece_placement: 100,
            mobility: 100,
            king_safety: 100,
            pawn_structure: 100,
            bishop_pair: 100,
            rook_open_file: 100,
        }
    }
}

impl Weights {
    /// Percentages in [`TERM_NAMES`] order.
    const fn as_array(&self) -> [i32; TERM_COUNT] {
        [
            self.material,
            self.piece_placement,
            self.mobility,
            self.king_safety,
            self.pawn_structure,
            self.bishop_pair,
            self.rook_open_file,
        ]
    }
}

const TERM_COUNT: usize = 7;

/// Largest magnitude of the evaluation and of each weighted term, in
/// centipawns: just below the range of mate scores.
pub const MAX_EVAL: i32 = MATE_BOUND - 1;

/// Names of the evaluation terms, in the order [`breakdown`] reports them.
pub const TERM_NAMES: [&str; TERM_COUNT] = [
    "Material",
    "Piece placement",
    "Mobility",
    "King safety",
    "Pawn structure",
    "Bishop pair",
    "Rook on open file",
];

const MATERIAL: usize = 0;
const PLACEMENT: usize = 1;
const MOBILITY: usize = 2;
const KING_SAFETY: usize = 3;
const PAWNS: usize = 4;
const BISHOP_PAIR: usize = 5;
const ROOK_FILE: usize = 6;

/// Midgame / endgame piece values (pawn, knight, bishop, rook, queen, king).
const PIECE_MG: [i32; 6] = [100, 320, 330, 500, 950, 0];
const PIECE_EG: [i32; 6] = [120, 300, 320, 530, 940, 0];

/// Phase contribution per piece kind; the full phase is 24.
const PHASE_WEIGHT: [i32; 6] = [0, 1, 1, 2, 4, 0];
const MAX_PHASE: i32 = 24;

/// Mobility: (midgame, endgame) cp per reachable square, and the typical
/// square count around which it is centred, for N, B, R, Q.
const MOBILITY_WEIGHT: [(i32, i32); 4] = [(4, 4), (5, 5), (2, 4), (1, 2)];
const MOBILITY_BASE: [i32; 4] = [4, 6, 6, 12];

/// King attack units per attacked king-zone square, for N, B, R, Q.
const KING_ATTACK_UNITS: [i32; 4] = [2, 2, 3, 5];
const KING_ATTACK_MAX: i32 = 400;
/// Pawn shield penalty (midgame) for a shield pawn advanced one square,
/// and for a missing one.
const SHIELD_ADVANCED: i32 = 10;
const SHIELD_MISSING: i32 = 25;

const DOUBLED: (i32, i32) = (10, 20);
const ISOLATED: (i32, i32) = (12, 16);
/// Passed pawn bonus by relative rank (0 = first rank).
const PASSED_MG: [i32; 8] = [0, 5, 10, 18, 30, 50, 80, 0];
const PASSED_EG: [i32; 8] = [0, 10, 18, 32, 55, 90, 140, 0];

const BISHOP_PAIR_BONUS: (i32, i32) = (30, 50);
const ROOK_OPEN: (i32, i32) = (25, 10);
const ROOK_HALF_OPEN: (i32, i32) = (12, 6);

/// Raw (midgame, endgame) value of every term for one color.
type RawTerms = [(i32, i32); TERM_COUNT];

/// Game phase: 24 with all minor and major pieces, 0 with none.
pub fn game_phase(pos: &Position) -> i32 {
    let phase: i32 = PieceKind::ALL
        .iter()
        .map(|&k| PHASE_WEIGHT[k.index()] * pos.pieces_of_kind(k).count() as i32)
        .sum();
    phase.min(MAX_PHASE)
}

/// Evaluation from the side to move's point of view, in centipawns,
/// within `-MAX_EVAL..=MAX_EVAL`.
pub fn evaluate(pos: &Position, weights: &Weights) -> i32 {
    let terms = weighted_terms(pos, weights);
    // At most 2 * TERM_COUNT * MAX_EVAL in magnitude: cannot overflow.
    let white = terms
        .iter()
        .map(|t| t[0] - t[1])
        .sum::<i32>()
        .clamp(-MAX_EVAL, MAX_EVAL);
    match pos.side_to_move() {
        Color::White => white,
        Color::Black => -white,
    }
}

/// The evaluation broken down by term (in [`TERM_NAMES`] order). The sum of
/// `white - black` over all terms equals the evaluation from White's point
/// of view ([`evaluate`] negated when Black is to move), except that
/// [`evaluate`] saturates the sum at [`MAX_EVAL`] (only reachable with
/// extreme [`Weights`]).
pub fn breakdown(pos: &Position, weights: &Weights) -> Vec<EvalTerm> {
    weighted_terms(pos, weights)
        .iter()
        .zip(TERM_NAMES)
        .map(|(t, name)| EvalTerm {
            name: name.to_string(),
            white: t[0],
            black: t[1],
        })
        .collect()
}

/// Per term, `[white, black]` contributions after tapering and weighting.
fn weighted_terms(pos: &Position, weights: &Weights) -> [[i32; 2]; TERM_COUNT] {
    let phase = game_phase(pos);
    let raw = raw_terms(pos);
    let w = weights.as_array();
    let mut out = [[0; 2]; TERM_COUNT];
    for (term, slot) in out.iter_mut().enumerate() {
        for color in 0..2 {
            let (mg, eg) = raw[color][term];
            let tapered = (mg * phase + eg * (MAX_PHASE - phase)) / MAX_PHASE;
            let weighted = i64::from(tapered) * i64::from(w[term]) / 100;
            // Lossless: clamped into the i32 range.
            slot[color] = weighted.clamp(-i64::from(MAX_EVAL), i64::from(MAX_EVAL)) as i32;
        }
    }
    out
}

/// Squares attacked by the pawns of `color`.
fn pawn_attack_set(pawns: Bitboard, color: Color) -> Bitboard {
    let not_a = !Bitboard::FILES[0].0;
    let not_h = !Bitboard::FILES[7].0;
    let p = pawns.0;
    Bitboard(match color {
        Color::White => ((p & not_a) << 7) | ((p & not_h) << 9),
        Color::Black => ((p & not_a) >> 9) | ((p & not_h) >> 7),
    })
}

/// Files adjacent to `file` (not including it).
fn adjacent_files(file: u8) -> Bitboard {
    let mut bb = Bitboard::EMPTY;
    if file > 0 {
        bb |= Bitboard::FILES[usize::from(file) - 1];
    }
    if file < 7 {
        bb |= Bitboard::FILES[usize::from(file) + 1];
    }
    bb
}

/// All squares on ranks strictly in front of `sq` from `color`'s view.
fn ranks_in_front(sq: Square, color: Color) -> Bitboard {
    let rank = u32::from(sq.rank());
    Bitboard(match color {
        Color::White if rank < 7 => !0u64 << (8 * (rank + 1)),
        Color::Black => (1u64 << (8 * rank)) - 1,
        Color::White => 0,
    })
}

/// Rank of `sq` from `color`'s point of view (0 = own back rank).
fn relative_rank(sq: Square, color: Color) -> u8 {
    match color {
        Color::White => sq.rank(),
        Color::Black => 7 - sq.rank(),
    }
}

fn add(acc: &mut (i32, i32), v: (i32, i32)) {
    acc.0 += v.0;
    acc.1 += v.1;
}

fn sub(acc: &mut (i32, i32), v: (i32, i32)) {
    acc.0 -= v.0;
    acc.1 -= v.1;
}

/// Raw midgame/endgame values of every term, indexed by color.
fn raw_terms(pos: &Position) -> [RawTerms; 2] {
    let mut out = [[(0, 0); TERM_COUNT]; 2];
    // King-zone attack (attackers, units) suffered by each color's king.
    let mut danger = [(0, 0); 2];
    for us in Color::ALL {
        let them = !us;
        let t = &mut out[us.index()];
        material_and_placement(pos, us, t);
        let (attackers, units) = mobility(pos, us, &mut t[MOBILITY]);
        danger[them.index()] = (attackers, units);
        pawn_structure(pos, us, &mut t[PAWNS]);
        pieces_bonus(pos, us, t);
    }
    for us in Color::ALL {
        out[us.index()][KING_SAFETY] = king_safety(pos, us, danger[us.index()]);
    }
    out
}

fn material_and_placement(pos: &Position, us: Color, t: &mut RawTerms) {
    for kind in PieceKind::ALL {
        let bb = pos.pieces(us, kind);
        let n = bb.count() as i32;
        add(
            &mut t[MATERIAL],
            (n * PIECE_MG[kind.index()], n * PIECE_EG[kind.index()]),
        );
        for sq in bb {
            add(&mut t[PLACEMENT], pst::value(us, kind, sq));
        }
    }
}

/// Adds the mobility of `us` to `acc` and returns the (number of attackers,
/// attack units) of `us` against the enemy king zone.
fn mobility(pos: &Position, us: Color, acc: &mut (i32, i32)) -> (i32, i32) {
    let them = !us;
    let occ = pos.occupied();
    let their_pawn_attacks = pawn_attack_set(pos.pieces(them, PieceKind::Pawn), them);
    let area = !pos.occupied_by(us) & !their_pawn_attacks;
    let their_king = pos.king_square(them);
    let zone = king_attacks(their_king) | Bitboard::from_square(their_king);
    let mut attackers = 0;
    let mut units = 0;
    for (i, kind) in [
        PieceKind::Knight,
        PieceKind::Bishop,
        PieceKind::Rook,
        PieceKind::Queen,
    ]
    .into_iter()
    .enumerate()
    {
        for sq in pos.pieces(us, kind) {
            let attacks = match kind {
                PieceKind::Knight => knight_attacks(sq),
                PieceKind::Bishop => bishop_attacks(sq, occ),
                PieceKind::Rook => rook_attacks(sq, occ),
                _ => bishop_attacks(sq, occ) | rook_attacks(sq, occ),
            };
            let count = (attacks & area).count() as i32 - MOBILITY_BASE[i];
            let (mg, eg) = MOBILITY_WEIGHT[i];
            add(acc, (count * mg, count * eg));
            let hits = (attacks & zone).count() as i32;
            if hits > 0 {
                attackers += 1;
                units += hits * KING_ATTACK_UNITS[i];
            }
        }
    }
    (attackers, units)
}

/// Doubled, isolated and passed pawns of `us`.
fn pawn_structure(pos: &Position, us: Color, acc: &mut (i32, i32)) {
    let our_pawns = pos.pieces(us, PieceKind::Pawn);
    let their_pawns = pos.pieces(!us, PieceKind::Pawn);
    for sq in our_pawns {
        let file = sq.file();
        let file_bb = Bitboard::FILES[usize::from(file)];
        let in_front = ranks_in_front(sq, us);
        let own_in_front = our_pawns & file_bb & in_front;
        if own_in_front.any() {
            // Another own pawn further up the same file: doubled.
            sub(acc, DOUBLED);
        }
        if (our_pawns & adjacent_files(file)).is_empty() {
            sub(acc, ISOLATED);
        }
        let blockers = (file_bb | adjacent_files(file)) & in_front & their_pawns;
        if blockers.is_empty() && own_in_front.is_empty() {
            let r = usize::from(relative_rank(sq, us));
            add(acc, (PASSED_MG[r], PASSED_EG[r]));
        }
    }
}

/// Bishop pair and rooks on open / half-open files.
fn pieces_bonus(pos: &Position, us: Color, t: &mut RawTerms) {
    let our_pawns = pos.pieces(us, PieceKind::Pawn);
    let their_pawns = pos.pieces(!us, PieceKind::Pawn);
    if pos.pieces(us, PieceKind::Bishop).count() >= 2 {
        add(&mut t[BISHOP_PAIR], BISHOP_PAIR_BONUS);
    }
    for sq in pos.pieces(us, PieceKind::Rook) {
        let file_bb = Bitboard::FILES[usize::from(sq.file())];
        if (file_bb & our_pawns).is_empty() {
            if (file_bb & their_pawns).is_empty() {
                add(&mut t[ROOK_FILE], ROOK_OPEN);
            } else {
                add(&mut t[ROOK_FILE], ROOK_HALF_OPEN);
            }
        }
    }
}

/// King safety of `us` (midgame only): pawn shield of a castled king, and a
/// penalty when two or more enemy pieces attack the king zone, growing with
/// the square of the attack units.
fn king_safety(pos: &Position, us: Color, (attackers, units): (i32, i32)) -> (i32, i32) {
    let our_pawns = pos.pieces(us, PieceKind::Pawn);
    let ksq = pos.king_square(us);
    let mut mg = 0;

    // Pawn shield: only for a king on its back rank on either wing.
    let file = ksq.file();
    if relative_rank(ksq, us) == 0 && (file <= 2 || file >= 5) {
        let (near, far) = match us {
            Color::White => (1, 2),
            Color::Black => (6, 5),
        };
        for f in file.saturating_sub(1)..=(file + 1).min(7) {
            let has = |rank| Square::from_file_rank(f, rank).is_some_and(|s| our_pawns.contains(s));
            if !has(near) {
                mg -= if has(far) {
                    SHIELD_ADVANCED
                } else {
                    SHIELD_MISSING
                };
            }
        }
    }

    if attackers >= 2 {
        mg -= (units * units / 4).min(KING_ATTACK_MAX);
    }
    (mg, 0)
}
