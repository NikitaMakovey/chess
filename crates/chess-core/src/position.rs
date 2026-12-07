//! The [`Position`] type: board state, make/unmake and attack queries.

use core::fmt;

use crate::attacks::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, queen_attacks, rook_attacks,
};
use crate::bitboard::Bitboard;
use crate::moves::Move;
use crate::types::{CastlingRights, Color, Piece, PieceKind, Square};
use crate::zobrist;

/// FEN of the standard starting position.
pub const STARTPOS_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// Castling rights that survive a move touching each square (from or to).
const CASTLE_MASK: [u8; 64] = {
    let mut m = [15u8; 64];
    m[0] = 15 & !2; // a1: white queen-side rook
    m[4] = 15 & !3; // e1: white king
    m[7] = 15 & !1; // h1: white king-side rook
    m[56] = 15 & !8; // a8
    m[60] = 15 & !12; // e8
    m[63] = 15 & !4; // h8
    m
};

/// A complete chess position.
///
/// Positions are created with [`Position::startpos`] or
/// [`Position::from_fen`] and modified only through legal moves, so they
/// always satisfy the invariants checked by [`Position::is_consistent`]
/// (exactly one king per side, side not to move not in check, ...).
///
/// The Zobrist [`hash`](Position::hash) is maintained incrementally by
/// [`make_move`](Position::make_move) / [`unmake_move`](Position::unmake_move);
/// see [`crate::zobrist`] for what it covers.
///
/// With the `serde` feature a position is (de)serialized as its FEN string.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pieces: [[Bitboard; 6]; 2],
    occupancy: [Bitboard; 2],
    board: [Option<Piece>; 64],
    side_to_move: Color,
    castling: CastlingRights,
    ep_square: Option<Square>,
    halfmove_clock: u16,
    fullmove_number: u16,
    hash: u64,
    checkers: Bitboard,
}

/// State needed to undo a move made with [`Position::make_move`] or
/// [`Position::make_null_move`]. Opaque; pass it back to the matching unmake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Undo {
    captured: Option<Piece>,
    castling: CastlingRights,
    ep_square: Option<Square>,
    halfmove_clock: u16,
    fullmove_number: u16,
    hash: u64,
    checkers: Bitboard,
}

impl Undo {
    /// The piece captured by the move, if any (the pawn, for en passant).
    #[inline]
    pub const fn captured(&self) -> Option<Piece> {
        self.captured
    }
}

impl Position {
    /// An empty board with white to move; only used while building positions.
    pub(crate) const fn empty() -> Position {
        Position {
            pieces: [[Bitboard::EMPTY; 6]; 2],
            occupancy: [Bitboard::EMPTY; 2],
            board: [None; 64],
            side_to_move: Color::White,
            castling: CastlingRights::NONE,
            ep_square: None,
            halfmove_clock: 0,
            fullmove_number: 1,
            hash: 0,
            checkers: Bitboard::EMPTY,
        }
    }

    /// The standard starting position.
    pub fn startpos() -> Position {
        let mut pos = Position::empty();
        let back = [
            PieceKind::Rook,
            PieceKind::Knight,
            PieceKind::Bishop,
            PieceKind::Queen,
            PieceKind::King,
            PieceKind::Bishop,
            PieceKind::Knight,
            PieceKind::Rook,
        ];
        for (file, &kind) in (0u8..).zip(back.iter()) {
            pos.put(Square::new_masked(file), Piece::new(Color::White, kind));
            pos.put(
                Square::new_masked(8 + file),
                Piece::new(Color::White, PieceKind::Pawn),
            );
            pos.put(
                Square::new_masked(48 + file),
                Piece::new(Color::Black, PieceKind::Pawn),
            );
            pos.put(
                Square::new_masked(56 + file),
                Piece::new(Color::Black, kind),
            );
        }
        pos.castling = CastlingRights::ALL;
        pos.refresh_derived();
        pos
    }

    /// Recomputes the hash and checkers from scratch (after direct setup).
    pub(crate) fn refresh_derived(&mut self) {
        self.checkers = self.compute_checkers();
        self.hash = self.compute_hash();
    }

    // ----- low-level board editing (no hash update) -----

    #[inline]
    pub(crate) fn put(&mut self, sq: Square, piece: Piece) {
        let bb = Bitboard::from_square(sq);
        self.pieces[piece.color.index()][piece.kind.index()] |= bb;
        self.occupancy[piece.color.index()] |= bb;
        self.board[sq.index()] = Some(piece);
    }

    #[inline]
    fn take(&mut self, sq: Square) -> Option<Piece> {
        let piece = self.board[sq.index()].take()?;
        let bb = !Bitboard::from_square(sq);
        self.pieces[piece.color.index()][piece.kind.index()] &= bb;
        self.occupancy[piece.color.index()] &= bb;
        Some(piece)
    }

    #[inline]
    pub(crate) fn set_side_to_move(&mut self, c: Color) {
        self.side_to_move = c;
    }

    #[inline]
    pub(crate) fn set_castling(&mut self, c: CastlingRights) {
        self.castling = c;
    }

    #[inline]
    pub(crate) fn set_ep_square(&mut self, sq: Option<Square>) {
        self.ep_square = sq;
    }

    #[inline]
    pub(crate) fn set_counters(&mut self, halfmove: u16, fullmove: u16) {
        self.halfmove_clock = halfmove;
        self.fullmove_number = fullmove;
    }

    // ----- accessors -----

    /// The piece on `sq`, if any.
    #[inline]
    pub fn piece_at(&self, sq: Square) -> Option<Piece> {
        self.board[sq.index()]
    }

    /// Squares holding pieces of `color` and `kind`.
    #[inline]
    pub fn pieces(&self, color: Color, kind: PieceKind) -> Bitboard {
        self.pieces[color.index()][kind.index()]
    }

    /// Squares holding pieces of `kind` of either color.
    #[inline]
    pub fn pieces_of_kind(&self, kind: PieceKind) -> Bitboard {
        self.pieces[0][kind.index()] | self.pieces[1][kind.index()]
    }

    /// Squares occupied by `color`.
    #[inline]
    pub fn occupied_by(&self, color: Color) -> Bitboard {
        self.occupancy[color.index()]
    }

    /// All occupied squares.
    #[inline]
    pub fn occupied(&self) -> Bitboard {
        self.occupancy[0] | self.occupancy[1]
    }

    /// Square of `color`'s king. (Every valid position has exactly one king
    /// per side; `a1` would be returned only for a kingless board, which
    /// cannot be constructed through the public API.)
    #[inline]
    pub fn king_square(&self, color: Color) -> Square {
        self.pieces(color, PieceKind::King)
            .lsb()
            .unwrap_or(Square::A1)
    }

    /// The side to move.
    #[inline]
    pub fn side_to_move(&self) -> Color {
        self.side_to_move
    }

    /// Current castling rights.
    #[inline]
    pub fn castling_rights(&self) -> CastlingRights {
        self.castling
    }

    /// En-passant target square: set after every double pawn push (or as
    /// given in the FEN), whether or not a capture is actually possible.
    #[inline]
    pub fn ep_square(&self) -> Option<Square> {
        self.ep_square
    }

    /// Half-moves since the last capture or pawn move (fifty-move rule).
    #[inline]
    pub fn halfmove_clock(&self) -> u16 {
        self.halfmove_clock
    }

    /// Full-move number, starting at 1 and incremented after black moves.
    #[inline]
    pub fn fullmove_number(&self) -> u16 {
        self.fullmove_number
    }

    /// Incrementally maintained Zobrist hash.
    #[inline]
    pub fn hash(&self) -> u64 {
        self.hash
    }

    /// Enemy pieces giving check to the side to move.
    #[inline]
    pub fn checkers(&self) -> Bitboard {
        self.checkers
    }

    /// True if the side to move is in check.
    #[inline]
    pub fn is_check(&self) -> bool {
        self.checkers.any()
    }

    // ----- attack queries -----

    /// All pieces of either color attacking `sq`, computed with occupancy
    /// `occupied` for sliders (useful for x-ray / SEE).
    pub fn attackers_to(&self, sq: Square, occupied: Bitboard) -> Bitboard {
        let bq = self.pieces_of_kind(PieceKind::Bishop) | self.pieces_of_kind(PieceKind::Queen);
        let rq = self.pieces_of_kind(PieceKind::Rook) | self.pieces_of_kind(PieceKind::Queen);
        (pawn_attacks(Color::White, sq) & self.pieces(Color::Black, PieceKind::Pawn))
            | (pawn_attacks(Color::Black, sq) & self.pieces(Color::White, PieceKind::Pawn))
            | (knight_attacks(sq) & self.pieces_of_kind(PieceKind::Knight))
            | (king_attacks(sq) & self.pieces_of_kind(PieceKind::King))
            | (bishop_attacks(sq, occupied) & bq)
            | (rook_attacks(sq, occupied) & rq)
    }

    /// True if any piece of color `by` attacks `sq` (current occupancy).
    pub fn is_square_attacked(&self, sq: Square, by: Color) -> bool {
        let occ = self.occupied();
        let them = |k| self.pieces(by, k);
        (pawn_attacks(!by, sq) & them(PieceKind::Pawn)).any()
            || (knight_attacks(sq) & them(PieceKind::Knight)).any()
            || (king_attacks(sq) & them(PieceKind::King)).any()
            || (bishop_attacks(sq, occ) & (them(PieceKind::Bishop) | them(PieceKind::Queen))).any()
            || (rook_attacks(sq, occ) & (them(PieceKind::Rook) | them(PieceKind::Queen))).any()
    }

    /// Squares attacked by the piece standing on `sq` (empty if none).
    pub fn attacks_from(&self, sq: Square) -> Bitboard {
        let occ = self.occupied();
        match self.piece_at(sq) {
            None => Bitboard::EMPTY,
            Some(p) => match p.kind {
                PieceKind::Pawn => pawn_attacks(p.color, sq),
                PieceKind::Knight => knight_attacks(sq),
                PieceKind::Bishop => bishop_attacks(sq, occ),
                PieceKind::Rook => rook_attacks(sq, occ),
                PieceKind::Queen => queen_attacks(sq, occ),
                PieceKind::King => king_attacks(sq),
            },
        }
    }

    fn compute_checkers(&self) -> Bitboard {
        let us = self.side_to_move;
        if self.pieces(us, PieceKind::King).is_empty() {
            return Bitboard::EMPTY;
        }
        self.attackers_to(self.king_square(us), self.occupied()) & self.occupied_by(!us)
    }

    /// True if the en-passant file is part of the hash, i.e. the side to
    /// move has a *legal* en-passant capture. `checkers` must be the
    /// checkers of the side to move in the current board state.
    #[inline]
    fn ep_hashed(&self, checkers: Bitboard) -> bool {
        self.ep_square.is_some() && self.has_legal_en_passant(checkers)
    }

    /// Computes the Zobrist hash from scratch (the incremental [`hash`](Self::hash)
    /// must always equal this).
    pub fn compute_hash(&self) -> u64 {
        let mut h = 0;
        for sq in self.occupied() {
            if let Some(p) = self.board[sq.index()] {
                h ^= zobrist::piece_key(p.color, p.kind, sq);
            }
        }
        if self.side_to_move == Color::Black {
            h ^= zobrist::side_key();
        }
        h ^= zobrist::castling_key(self.castling);
        if let Some(ep) = self.ep_square {
            if self.has_legal_en_passant(self.compute_checkers()) {
                h ^= zobrist::en_passant_key(ep);
            }
        }
        h
    }

    /// Checks all internal invariants: bitboards agree with the mailbox,
    /// occupancies are disjoint, one king per side, the hash and checkers
    /// are up to date and the side not to move is not in check.
    /// Intended for tests and debug assertions.
    pub fn is_consistent(&self) -> bool {
        for c in Color::ALL {
            let mut all = Bitboard::EMPTY;
            for k in PieceKind::ALL {
                let bb = self.pieces(c, k);
                if (all & bb).any() {
                    return false;
                }
                all |= bb;
                if bb
                    .iter()
                    .any(|sq| self.board[sq.index()] != Some(Piece::new(c, k)))
                {
                    return false;
                }
            }
            if all != self.occupied_by(c) || self.pieces(c, PieceKind::King).count() != 1 {
                return false;
            }
        }
        if (self.occupancy[0] & self.occupancy[1]).any() {
            return false;
        }
        let mailbox_count = self.board.iter().filter(|p| p.is_some()).count();
        if mailbox_count != self.occupied().count() as usize {
            return false;
        }
        let them = !self.side_to_move;
        self.hash == self.compute_hash()
            && self.checkers == self.compute_checkers()
            && !self.is_square_attacked(self.king_square(them), self.side_to_move)
    }

    // ----- make / unmake -----

    /// Plays `m`, which must be legal in this position (as returned by move
    /// generation or [`parse_uci`](Self::parse_uci)), and returns the
    /// information needed by [`unmake_move`](Self::unmake_move).
    ///
    /// Playing an illegal move never panics but leaves the position in an
    /// unspecified state.
    pub fn make_move(&mut self, m: Move) -> Undo {
        let undo = Undo {
            captured: None,
            castling: self.castling,
            ep_square: self.ep_square,
            halfmove_clock: self.halfmove_clock,
            fullmove_number: self.fullmove_number,
            hash: self.hash,
            checkers: self.checkers,
        };
        let Some(piece) = self.board[m.from().index()] else {
            return undo;
        };
        let us = self.side_to_move;
        let them = !us;
        let (from, to) = (m.from(), m.to());
        let mut hash = self.hash;
        let mut captured = None;

        if self.ep_hashed(self.checkers) {
            if let Some(ep) = self.ep_square {
                hash ^= zobrist::en_passant_key(ep);
            }
        }
        self.ep_square = None;

        if m.is_en_passant() {
            let cap_sq = Square::new_masked(from.rank() * 8 + to.file());
            captured = self.take(cap_sq);
            hash ^= zobrist::piece_key(them, PieceKind::Pawn, cap_sq);
        } else if let Some(cap) = self.take(to) {
            hash ^= zobrist::piece_key(cap.color, cap.kind, to);
            captured = Some(cap);
        }

        self.take(from);
        hash ^= zobrist::piece_key(us, piece.kind, from);
        let placed = match m.promotion() {
            Some(kind) => Piece::new(us, kind),
            None => piece,
        };
        self.put(to, placed);
        hash ^= zobrist::piece_key(us, placed.kind, to);

        if m.is_castle() {
            let rank = from.rank() * 8;
            let (rook_from, rook_to) = if m.is_kingside_castle() {
                (Square::new_masked(rank + 7), Square::new_masked(rank + 5))
            } else {
                (Square::new_masked(rank), Square::new_masked(rank + 3))
            };
            if let Some(rook) = self.take(rook_from) {
                self.put(rook_to, rook);
                hash ^= zobrist::piece_key(us, rook.kind, rook_from)
                    ^ zobrist::piece_key(us, rook.kind, rook_to);
            }
        }

        let old_castling = self.castling;
        self.castling
            .retain_mask(CASTLE_MASK[from.index()] & CASTLE_MASK[to.index()]);
        hash ^= zobrist::castling_key(old_castling) ^ zobrist::castling_key(self.castling);

        if piece.kind == PieceKind::Pawn || captured.is_some() {
            self.halfmove_clock = 0;
        } else {
            self.halfmove_clock = self.halfmove_clock.saturating_add(1);
        }
        if us == Color::Black {
            self.fullmove_number = self.fullmove_number.saturating_add(1);
        }

        self.side_to_move = them;
        hash ^= zobrist::side_key();
        self.checkers = self.compute_checkers();

        if m.is_double_push() {
            let ep = Square::new_masked((from.to_u8() + to.to_u8()) / 2);
            self.ep_square = Some(ep);
            if self.has_legal_en_passant(self.checkers) {
                hash ^= zobrist::en_passant_key(ep);
            }
        }

        self.hash = hash;
        Undo { captured, ..undo }
    }

    /// Reverts `m`, which must be the last move made with
    /// [`make_move`](Self::make_move) returning `undo`.
    pub fn unmake_move(&mut self, m: Move, undo: Undo) {
        let us = !self.side_to_move;
        let (from, to) = (m.from(), m.to());
        self.side_to_move = us;

        if m.is_castle() {
            let rank = from.rank() * 8;
            let (rook_from, rook_to) = if m.is_kingside_castle() {
                (Square::new_masked(rank + 7), Square::new_masked(rank + 5))
            } else {
                (Square::new_masked(rank), Square::new_masked(rank + 3))
            };
            if let Some(rook) = self.take(rook_to) {
                self.put(rook_from, rook);
            }
        }

        if let Some(moved) = self.take(to) {
            let original = if m.promotion().is_some() {
                Piece::new(us, PieceKind::Pawn)
            } else {
                moved
            };
            self.put(from, original);
        }

        if let Some(cap) = undo.captured {
            let cap_sq = if m.is_en_passant() {
                Square::new_masked(from.rank() * 8 + to.file())
            } else {
                to
            };
            self.put(cap_sq, cap);
        }

        self.castling = undo.castling;
        self.ep_square = undo.ep_square;
        self.halfmove_clock = undo.halfmove_clock;
        self.fullmove_number = undo.fullmove_number;
        self.hash = undo.hash;
        self.checkers = undo.checkers;
    }

    /// Passes the turn without moving (for null-move pruning). Must not be
    /// called while in check. Clears the en-passant square.
    pub fn make_null_move(&mut self) -> Undo {
        let undo = Undo {
            captured: None,
            castling: self.castling,
            ep_square: self.ep_square,
            halfmove_clock: self.halfmove_clock,
            fullmove_number: self.fullmove_number,
            hash: self.hash,
            checkers: self.checkers,
        };
        let us = self.side_to_move;
        if self.ep_hashed(self.checkers) {
            if let Some(ep) = self.ep_square {
                self.hash ^= zobrist::en_passant_key(ep);
            }
        }
        self.ep_square = None;
        self.halfmove_clock = self.halfmove_clock.saturating_add(1);
        if us == Color::Black {
            self.fullmove_number = self.fullmove_number.saturating_add(1);
        }
        self.side_to_move = !us;
        self.hash ^= zobrist::side_key();
        self.checkers = self.compute_checkers();
        undo
    }

    /// Reverts [`make_null_move`](Self::make_null_move).
    pub fn unmake_null_move(&mut self, undo: Undo) {
        self.side_to_move = !self.side_to_move;
        self.castling = undo.castling;
        self.ep_square = undo.ep_square;
        self.halfmove_clock = undo.halfmove_clock;
        self.fullmove_number = undo.fullmove_number;
        self.hash = undo.hash;
        self.checkers = undo.checkers;
    }

    /// Returns a copy of the position with `m` (a legal move) played.
    #[must_use]
    pub fn with_move(&self, m: Move) -> Position {
        let mut next = *self;
        next.make_move(m);
        next
    }

    // ----- move lookup -----

    /// Finds the legal move from `from` to `to` (with the given promotion
    /// piece, which is required for promotions and must be `None` otherwise).
    pub fn find_move(
        &self,
        from: Square,
        to: Square,
        promotion: Option<PieceKind>,
    ) -> Option<Move> {
        self.legal_moves_from(from)
            .iter()
            .copied()
            .find(|m| m.from() == from && m.to() == to && m.promotion() == promotion)
    }

    /// Parses a UCI move string (`"e2e4"`, `"e7e8q"`, `"e1g1"`; the
    /// promotion letter may be upper case) and returns the matching legal
    /// move. See [`crate::uci::parse_uci`].
    pub fn parse_uci(&self, uci: &str) -> Result<Move, crate::uci::MoveParseError> {
        crate::uci::parse_uci(self, uci)
    }
}

impl Default for Position {
    fn default() -> Position {
        Position::startpos()
    }
}

impl fmt::Debug for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Position({})", self.to_fen())
    }
}

impl fmt::Display for Position {
    /// ASCII diagram (8th rank first) followed by the FEN.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for rank in (0..8u8).rev() {
            write!(f, "{} ", rank + 1)?;
            for file in 0..8u8 {
                let c = self
                    .piece_at(Square::new_masked(rank * 8 + file))
                    .map_or('.', Piece::to_char);
                write!(f, "{c} ")?;
            }
            writeln!(f)?;
        }
        writeln!(f, "  a b c d e f g h")?;
        write!(f, "{}", self.to_fen())
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for Position {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_fen())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Position {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Position, D::Error> {
        let s = <std::borrow::Cow<'de, str> as serde::Deserialize>::deserialize(deserializer)?;
        Position::from_fen(&s).map_err(serde::de::Error::custom)
    }
}
