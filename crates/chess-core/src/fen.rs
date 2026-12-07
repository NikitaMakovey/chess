//! FEN (Forsyth-Edwards Notation) parsing and serialization.
//!
//! Parsing is strict about syntax but forgiving about a few semantic details:
//!
//! * Only the first four fields are required; missing counters default to
//!   `0 1`. Exactly 4 or 6 whitespace-separated fields are accepted.
//! * A full-move number of `0` (emitted by some tools) is read as `1`.
//! * Castling rights that are impossible given the king/rook placement (e.g.
//!   `K` without a white king on e1 and rook on h1) are **silently dropped**.
//! * An en-passant square on the correct rank for which no pawn could just
//!   have made a double push (enemy pawn in front of it, both squares it
//!   passed empty) is **silently dropped**. An en-passant square on the wrong
//!   rank is an error.
//! * Positions that cannot occur in a game in an obvious way are rejected:
//!   not exactly one king per side, pawns on the first/eighth rank, the side
//!   not to move in check, more than 16 pieces or 8 pawns per side, or more
//!   promoted pieces than missing pawns (which also guarantees the legal-move
//!   count fits in a [`MoveList`](crate::MoveList)).
//!
//! No input string can cause a panic.

use core::fmt;
use core::str::FromStr;

use crate::bitboard::Bitboard;
use crate::position::Position;
use crate::types::{CastlingRights, Color, Piece, PieceKind, Square};

/// Error returned by [`Position::from_fen`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FenError {
    /// Wrong number of whitespace-separated fields (4 or 6 expected).
    WrongFieldCount(usize),
    /// The board field does not have exactly 8 `/`-separated ranks.
    WrongRankCount(usize),
    /// A rank (1-8) describes more than 8 squares.
    RankTooLong(u8),
    /// A rank (1-8) describes fewer than 8 squares.
    RankTooShort(u8),
    /// A character in the board field that is neither a piece nor a digit 1-8,
    /// or two consecutive digits.
    BadPieceChar(char),
    /// The side-to-move field is not `w` or `b`.
    BadSideToMove(String),
    /// The castling field is not `-` or a duplicate-free subset of `KQkq`.
    BadCastling(String),
    /// The en-passant field is not `-` or a square on the 3rd/6th rank
    /// matching the side to move.
    BadEnPassant(String),
    /// The half-move clock is not a number in `0..=65535`.
    BadHalfmoveClock(String),
    /// The full-move number is not a number in `0..=65535`.
    BadFullmoveNumber(String),
    /// The given side has no king.
    MissingKing(Color),
    /// The given side has more than one king.
    TooManyKings(Color),
    /// A pawn stands on the first or eighth rank.
    PawnOnBackRank(Square),
    /// The side that is not to move is in check.
    OpponentInCheck,
    /// The given side has more pieces/pawns/promoted pieces than possible.
    TooManyPieces(Color),
}

impl fmt::Display for FenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FenError::WrongFieldCount(n) => {
                write!(f, "FEN has {n} fields, expected 4 or 6")
            }
            FenError::WrongRankCount(n) => write!(f, "board has {n} ranks, expected 8"),
            FenError::RankTooLong(r) => write!(f, "rank {r} has more than 8 squares"),
            FenError::RankTooShort(r) => write!(f, "rank {r} has fewer than 8 squares"),
            FenError::BadPieceChar(c) => write!(f, "invalid character {c:?} in board"),
            FenError::BadSideToMove(s) => write!(f, "invalid side to move {s:?}, expected w or b"),
            FenError::BadCastling(s) => write!(f, "invalid castling field {s:?}"),
            FenError::BadEnPassant(s) => write!(f, "invalid en-passant field {s:?}"),
            FenError::BadHalfmoveClock(s) => write!(f, "invalid half-move clock {s:?}"),
            FenError::BadFullmoveNumber(s) => write!(f, "invalid full-move number {s:?}"),
            FenError::MissingKing(c) => write!(f, "{c} has no king"),
            FenError::TooManyKings(c) => write!(f, "{c} has more than one king"),
            FenError::PawnOnBackRank(sq) => write!(f, "pawn on back rank at {sq}"),
            FenError::OpponentInCheck => write!(f, "the side not to move is in check"),
            FenError::TooManyPieces(c) => write!(f, "{c} has an impossible amount of material"),
        }
    }
}

impl std::error::Error for FenError {}

/// Copies at most a short prefix of `s` for error messages (huge inputs
/// must not produce huge errors).
fn snippet(s: &str) -> String {
    s.chars().take(16).collect()
}

fn parse_counter(s: &str) -> Option<u16> {
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_board(board: &str, pos: &mut Position) -> Result<(), FenError> {
    let ranks: Vec<&str> = board.split('/').take(9).collect();
    if ranks.len() != 8 {
        let count = if ranks.len() == 9 {
            board.split('/').count()
        } else {
            ranks.len()
        };
        return Err(FenError::WrongRankCount(count));
    }
    for (i, rank_str) in (0u8..).zip(ranks.iter()) {
        let rank = 7 - i;
        let mut file: u8 = 0;
        let mut prev_digit = false;
        for c in rank_str.chars() {
            if let Some(d) = c.to_digit(10) {
                if !(1..=8).contains(&d) || prev_digit {
                    return Err(FenError::BadPieceChar(c));
                }
                prev_digit = true;
                file += d as u8;
                if file > 8 {
                    return Err(FenError::RankTooLong(rank + 1));
                }
            } else {
                prev_digit = false;
                let piece = Piece::from_char(c).ok_or(FenError::BadPieceChar(c))?;
                if file >= 8 {
                    return Err(FenError::RankTooLong(rank + 1));
                }
                pos.put(Square::new_masked(rank * 8 + file), piece);
                file += 1;
            }
        }
        if file < 8 {
            return Err(FenError::RankTooShort(rank + 1));
        }
    }
    Ok(())
}

fn parse_castling(s: &str) -> Result<CastlingRights, FenError> {
    let mut rights = CastlingRights::NONE;
    if s == "-" {
        return Ok(rights);
    }
    if s.is_empty() || s.len() > 4 {
        return Err(FenError::BadCastling(snippet(s)));
    }
    for c in s.chars() {
        let r = match c {
            'K' => CastlingRights::WHITE_KINGSIDE,
            'Q' => CastlingRights::WHITE_QUEENSIDE,
            'k' => CastlingRights::BLACK_KINGSIDE,
            'q' => CastlingRights::BLACK_QUEENSIDE,
            _ => return Err(FenError::BadCastling(snippet(s))),
        };
        if rights.contains(r) {
            return Err(FenError::BadCastling(snippet(s)));
        }
        rights.insert(r);
    }
    Ok(rights)
}

/// Drops castling rights whose king or rook is not on its home square.
fn sanitize_castling(pos: &Position, mut rights: CastlingRights) -> CastlingRights {
    for color in Color::ALL {
        let rank = color.back_rank() * 8;
        let king_home = pos
            .pieces(color, PieceKind::King)
            .contains(Square::new_masked(rank + 4));
        let rooks = pos.pieces(color, PieceKind::Rook);
        if !king_home || !rooks.contains(Square::new_masked(rank + 7)) {
            rights.remove(CastlingRights::kingside(color));
        }
        if !king_home || !rooks.contains(Square::new_masked(rank)) {
            rights.remove(CastlingRights::queenside(color));
        }
    }
    rights
}

fn parse_ep(s: &str, pos: &Position) -> Result<Option<Square>, FenError> {
    if s == "-" {
        return Ok(None);
    }
    let sq: Square = s.parse().map_err(|_| FenError::BadEnPassant(snippet(s)))?;
    let us = pos.side_to_move();
    let (expected_rank, dir) = match us {
        Color::White => (5, -1i8),
        Color::Black => (2, 1i8),
    };
    if sq.rank() != expected_rank {
        return Err(FenError::BadEnPassant(snippet(s)));
    }
    // The opponent's pawn must stand in front of the ep square, and the ep
    // square plus the pawn's start square must be empty.
    let occ = pos.occupied();
    let plausible = match (sq.offset(0, dir), sq.offset(0, -dir)) {
        (Some(pawn_sq), Some(start_sq)) => {
            pos.pieces(!us, PieceKind::Pawn).contains(pawn_sq)
                && !occ.contains(sq)
                && !occ.contains(start_sq)
        }
        _ => false,
    };
    Ok(plausible.then_some(sq))
}

fn validate_material(pos: &Position) -> Result<(), FenError> {
    for color in Color::ALL {
        match pos.pieces(color, PieceKind::King).count() {
            0 => return Err(FenError::MissingKing(color)),
            1 => {}
            _ => return Err(FenError::TooManyKings(color)),
        }
        let count = |k| pos.pieces(color, k).count();
        let pawns = count(PieceKind::Pawn);
        let promoted = count(PieceKind::Queen).saturating_sub(1)
            + count(PieceKind::Rook).saturating_sub(2)
            + count(PieceKind::Bishop).saturating_sub(2)
            + count(PieceKind::Knight).saturating_sub(2);
        if pos.occupied_by(color).count() > 16 || pawns > 8 || pawns + promoted > 8 {
            return Err(FenError::TooManyPieces(color));
        }
    }
    let back_ranks = Bitboard::RANKS[0] | Bitboard::RANKS[7];
    if let Some(sq) = (pos.pieces_of_kind(PieceKind::Pawn) & back_ranks).lsb() {
        return Err(FenError::PawnOnBackRank(sq));
    }
    Ok(())
}

impl Position {
    /// Parses a FEN string. See the [module docs](crate::fen) for the exact
    /// rules. Never panics.
    pub fn from_fen(fen: &str) -> Result<Position, FenError> {
        let fields: Vec<&str> = fen.split_ascii_whitespace().take(7).collect();
        if fields.len() != 4 && fields.len() != 6 {
            let n = if fields.len() == 7 {
                fen.split_ascii_whitespace().count()
            } else {
                fields.len()
            };
            return Err(FenError::WrongFieldCount(n));
        }
        let mut pos = Position::empty();
        parse_board(fields[0], &mut pos)?;

        let side = match fields[1] {
            "w" => Color::White,
            "b" => Color::Black,
            other => return Err(FenError::BadSideToMove(snippet(other))),
        };
        pos.set_side_to_move(side);

        let castling = parse_castling(fields[2])?;
        validate_material(&pos)?;
        pos.set_castling(sanitize_castling(&pos, castling));

        let ep = parse_ep(fields[3], &pos)?;
        pos.set_ep_square(ep);

        let (halfmove, fullmove) = if fields.len() == 6 {
            let h = parse_counter(fields[4])
                .ok_or_else(|| FenError::BadHalfmoveClock(snippet(fields[4])))?;
            let f = parse_counter(fields[5])
                .ok_or_else(|| FenError::BadFullmoveNumber(snippet(fields[5])))?;
            (h, f.max(1))
        } else {
            (0, 1)
        };
        pos.set_counters(halfmove, fullmove);

        if pos.is_square_attacked(pos.king_square(!side), side) {
            return Err(FenError::OpponentInCheck);
        }
        pos.refresh_derived();
        Ok(pos)
    }

    /// Serializes the position as a six-field FEN string.
    pub fn to_fen(&self) -> String {
        let mut s = String::with_capacity(90);
        for rank in (0..8u8).rev() {
            let mut empty = 0u8;
            for file in 0..8u8 {
                match self.piece_at(Square::new_masked(rank * 8 + file)) {
                    Some(p) => {
                        if empty > 0 {
                            s.push(char::from(b'0' + empty));
                            empty = 0;
                        }
                        s.push(p.to_char());
                    }
                    None => empty += 1,
                }
            }
            if empty > 0 {
                s.push(char::from(b'0' + empty));
            }
            if rank > 0 {
                s.push('/');
            }
        }
        s.push(' ');
        s.push(self.side_to_move().to_char());
        s.push(' ');
        s.push_str(&self.castling_rights().to_string());
        s.push(' ');
        match self.ep_square() {
            Some(sq) => s.push_str(sq.name()),
            None => s.push('-'),
        }
        s.push_str(&format!(
            " {} {}",
            self.halfmove_clock(),
            self.fullmove_number()
        ));
        s
    }
}

impl FromStr for Position {
    type Err = FenError;
    fn from_str(s: &str) -> Result<Position, FenError> {
        Position::from_fen(s)
    }
}
