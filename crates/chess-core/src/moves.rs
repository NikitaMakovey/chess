//! Compact move encoding and a fixed-capacity move list.

use core::fmt;
use core::ops::{Deref, DerefMut};

use crate::types::{PieceKind, Square};

/// A chess move packed into 16 bits.
///
/// Layout: bits 0-5 = from square, bits 6-11 = to square, bits 12-15 = flags:
///
/// | flag | meaning                 |
/// |------|-------------------------|
/// | 0    | quiet move              |
/// | 1    | double pawn push        |
/// | 2    | king-side castle        |
/// | 3    | queen-side castle       |
/// | 4    | capture                 |
/// | 5    | en-passant capture      |
/// | 8-11 | promotion to N, B, R, Q |
/// | 12-15| capture + promotion     |
///
/// Castling is encoded as the king's move (`e1g1`, `e1c1`, ...). A `Move` is
/// only meaningful together with the position it was generated for; obtain
/// moves from [`Position::legal_moves`](crate::Position::legal_moves) or
/// [`Position::parse_uci`](crate::Position::parse_uci).
///
/// # Serde
///
/// Because the flags (capture, en passant, castle, double push) cannot be
/// recovered from a UCI string without a position, a `Move` is serialized
/// losslessly as its raw `u16`. Use [`Move::to_uci`] / `Display` for text, or
/// annotate a field with `#[serde(serialize_with = "chess_core::serde_uci::serialize")]`
/// to emit the UCI string in human-facing JSON.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "u16", into = "u16")
)]
pub struct Move(u16);

pub(crate) const QUIET: u16 = 0;
pub(crate) const DOUBLE_PUSH: u16 = 1;
pub(crate) const KING_CASTLE: u16 = 2;
pub(crate) const QUEEN_CASTLE: u16 = 3;
pub(crate) const CAPTURE: u16 = 4;
pub(crate) const EN_PASSANT: u16 = 5;
pub(crate) const PROMOTION: u16 = 8;

impl Move {
    /// The null move (`"0000"`), used e.g. for null-move pruning bookkeeping.
    /// It is never returned by move generation.
    pub const NULL: Move = Move(0);

    #[inline]
    pub(crate) const fn new(from: Square, to: Square, flags: u16) -> Move {
        Move(from.to_u8() as u16 | (to.to_u8() as u16) << 6 | flags << 12)
    }

    /// Promotion move; `capture` sets the capture bit.
    #[inline]
    pub(crate) const fn promotion_move(
        from: Square,
        to: Square,
        kind: PieceKind,
        capture: bool,
    ) -> Move {
        let p = match kind {
            PieceKind::Knight => 0,
            PieceKind::Bishop => 1,
            PieceKind::Rook => 2,
            _ => 3,
        };
        let flags = PROMOTION | p | if capture { CAPTURE } else { 0 };
        Move::new(from, to, flags)
    }

    /// Raw 16-bit encoding.
    #[inline]
    pub const fn to_raw(self) -> u16 {
        self.0
    }

    /// Decodes a raw value; `None` for the unused flag values 6 and 7.
    #[inline]
    pub const fn from_raw(raw: u16) -> Option<Move> {
        match raw >> 12 {
            6 | 7 => None,
            _ => Some(Move(raw)),
        }
    }

    /// Origin square.
    #[inline]
    pub const fn from(self) -> Square {
        Square::new_masked((self.0 & 63) as u8)
    }

    /// Destination square (for castling: the king's destination).
    #[inline]
    pub const fn to(self) -> Square {
        Square::new_masked(((self.0 >> 6) & 63) as u8)
    }

    #[inline]
    pub(crate) const fn flags(self) -> u16 {
        self.0 >> 12
    }

    /// Promotion piece, if this is a promotion.
    #[inline]
    pub const fn promotion(self) -> Option<PieceKind> {
        if self.flags() & PROMOTION == 0 {
            return None;
        }
        Some(match self.flags() & 3 {
            0 => PieceKind::Knight,
            1 => PieceKind::Bishop,
            2 => PieceKind::Rook,
            _ => PieceKind::Queen,
        })
    }

    /// True for captures, including en passant and capture-promotions.
    #[inline]
    pub const fn is_capture(self) -> bool {
        self.flags() & CAPTURE != 0
    }

    /// True for en-passant captures.
    #[inline]
    pub const fn is_en_passant(self) -> bool {
        self.flags() == EN_PASSANT
    }

    /// True for castling moves (either side).
    #[inline]
    pub const fn is_castle(self) -> bool {
        matches!(self.flags(), KING_CASTLE | QUEEN_CASTLE)
    }

    /// True for king-side castling.
    #[inline]
    pub const fn is_kingside_castle(self) -> bool {
        self.flags() == KING_CASTLE
    }

    /// True for queen-side castling.
    #[inline]
    pub const fn is_queenside_castle(self) -> bool {
        self.flags() == QUEEN_CASTLE
    }

    /// True for a pawn's two-square advance.
    #[inline]
    pub const fn is_double_push(self) -> bool {
        self.flags() == DOUBLE_PUSH
    }

    /// True if this is [`Move::NULL`].
    #[inline]
    pub const fn is_null(self) -> bool {
        self.0 == 0
    }

    /// UCI long-algebraic notation, e.g. `"e2e4"`, `"e7e8q"`, `"e1g1"`;
    /// `"0000"` for the null move.
    pub fn to_uci(self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_null() {
            return f.write_str("0000");
        }
        write!(f, "{}{}", self.from(), self.to())?;
        if let Some(p) = self.promotion() {
            write!(f, "{}", p.to_char())?;
        }
        Ok(())
    }
}

impl fmt::Debug for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Move({self})")
    }
}

impl From<Move> for u16 {
    fn from(m: Move) -> u16 {
        m.0
    }
}

/// Error for an invalid raw [`Move`] encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidMoveEncoding(pub u16);

impl fmt::Display for InvalidMoveEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid move encoding 0x{:04x}", self.0)
    }
}

impl std::error::Error for InvalidMoveEncoding {}

impl TryFrom<u16> for Move {
    type Error = InvalidMoveEncoding;
    fn try_from(raw: u16) -> Result<Move, InvalidMoveEncoding> {
        Move::from_raw(raw).ok_or(InvalidMoveEncoding(raw))
    }
}

/// Serde helper emitting a [`Move`] as its UCI string.
///
/// Serialize-only, since parsing UCI back into a [`Move`] needs a position
/// (use [`Position::parse_uci`](crate::Position::parse_uci)).
///
/// ```
/// #[derive(serde::Serialize)]
/// struct Thought {
///     #[serde(serialize_with = "chess_core::serde_uci::serialize")]
///     best: chess_core::Move,
/// }
/// ```
#[cfg(feature = "serde")]
pub mod serde_uci {
    use super::Move;

    /// Serializes `m` as a UCI string such as `"e7e8q"`.
    pub fn serialize<S: serde::Serializer>(m: &Move, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(m)
    }
}

/// Maximum number of moves a [`MoveList`] holds. The maximum number of legal
/// moves in any reachable chess position is 218.
pub const MAX_MOVES: usize = 256;

/// A fixed-capacity, stack-allocated list of moves.
///
/// Dereferences to `[Move]`, so all slice methods (`iter`, `contains`,
/// `sort_by_key`, ...) are available.
#[derive(Clone)]
pub struct MoveList {
    moves: [Move; MAX_MOVES],
    len: usize,
}

impl MoveList {
    /// An empty list.
    #[inline]
    pub const fn new() -> MoveList {
        MoveList {
            moves: [Move::NULL; MAX_MOVES],
            len: 0,
        }
    }

    /// Appends a move. If the list is full the move is dropped (this cannot
    /// happen for positions accepted by the FEN parser).
    #[inline]
    pub fn push(&mut self, m: Move) {
        if let Some(slot) = self.moves.get_mut(self.len) {
            *slot = m;
            self.len += 1;
        }
    }

    /// Removes all moves.
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Number of moves.
    #[inline]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// True if there are no moves.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The moves as a slice.
    #[inline]
    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }

    /// The moves as a mutable slice (e.g. for in-place ordering).
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [Move] {
        &mut self.moves[..self.len]
    }
}

impl Default for MoveList {
    fn default() -> MoveList {
        MoveList::new()
    }
}

impl Deref for MoveList {
    type Target = [Move];
    #[inline]
    fn deref(&self) -> &[Move] {
        self.as_slice()
    }
}

impl DerefMut for MoveList {
    #[inline]
    fn deref_mut(&mut self) -> &mut [Move] {
        self.as_mut_slice()
    }
}

impl fmt::Debug for MoveList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq for MoveList {
    fn eq(&self, other: &MoveList) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for MoveList {}

impl<'a> IntoIterator for &'a MoveList {
    type Item = &'a Move;
    type IntoIter = core::slice::Iter<'a, Move>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

/// Owning iterator over a [`MoveList`].
#[derive(Clone, Debug)]
pub struct MoveListIntoIter {
    list: MoveList,
    pos: usize,
}

impl Iterator for MoveListIntoIter {
    type Item = Move;
    fn next(&mut self) -> Option<Move> {
        let m = self.list.as_slice().get(self.pos).copied()?;
        self.pos += 1;
        Some(m)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.list.len - self.pos;
        (n, Some(n))
    }
}

impl ExactSizeIterator for MoveListIntoIter {}

impl IntoIterator for MoveList {
    type Item = Move;
    type IntoIter = MoveListIntoIter;
    fn into_iter(self) -> MoveListIntoIter {
        MoveListIntoIter { list: self, pos: 0 }
    }
}

impl FromIterator<Move> for MoveList {
    fn from_iter<I: IntoIterator<Item = Move>>(iter: I) -> MoveList {
        let mut list = MoveList::new();
        for m in iter {
            list.push(m);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding() {
        let m = Move::new(Square::E2, Square::E4, DOUBLE_PUSH);
        assert_eq!(m.from(), Square::E2);
        assert_eq!(m.to(), Square::E4);
        assert!(m.is_double_push());
        assert!(!m.is_capture());
        assert_eq!(m.to_uci(), "e2e4");
        let p = Move::promotion_move(Square::E7, Square::D8, PieceKind::Knight, true);
        assert_eq!(p.promotion(), Some(PieceKind::Knight));
        assert!(p.is_capture());
        assert_eq!(p.to_string(), "e7d8n");
        assert_eq!(Move::from_raw(p.to_raw()), Some(p));
        assert_eq!(Move::from_raw(6 << 12), None);
        assert_eq!(Move::NULL.to_uci(), "0000");
    }

    #[test]
    fn list_capacity_is_safe() {
        let mut l = MoveList::new();
        for _ in 0..300 {
            l.push(Move::NULL);
        }
        assert_eq!(l.len(), MAX_MOVES);
    }
}
