//! UCI (long algebraic) move notation: `"e2e4"`, `"e7e8q"`, `"e1g1"`.
//!
//! Formatting needs no position ([`Move::to_uci`] / `Display`). Parsing does,
//! because a [`Move`] also encodes capture/castle/en-passant flags that the
//! string does not carry; [`parse_uci`] therefore resolves the text against
//! the legal moves of a [`Position`].

use core::fmt;

use crate::moves::Move;
use crate::position::Position;
use crate::types::{PieceKind, Square};

/// Error returned by [`parse_uci`] / [`Position::parse_uci`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MoveParseError {
    /// The text is not of the form `<from><to>[promotion]`.
    InvalidSyntax(String),
    /// Well-formed, but no legal move in the position matches.
    IllegalMove(String),
}

impl fmt::Display for MoveParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MoveParseError::InvalidSyntax(s) => write!(f, "invalid UCI move syntax '{s}'"),
            MoveParseError::IllegalMove(s) => write!(f, "illegal move '{s}'"),
        }
    }
}

impl std::error::Error for MoveParseError {}

/// Truncates user input quoted in error messages (by characters, never
/// splitting UTF-8).
pub(crate) fn quote(s: &str) -> String {
    const MAX: usize = 32;
    if s.chars().count() <= MAX {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(MAX).collect();
        out.push('…');
        out
    }
}

/// Splits a UCI string into `(from, to, promotion)` without consulting a
/// position. The promotion letter may be upper or lower case.
pub(crate) fn split_uci(s: &str) -> Option<(Square, Square, Option<PieceKind>)> {
    if !s.is_ascii() {
        return None;
    }
    let from = s.get(0..2)?.parse().ok()?;
    let to = s.get(2..4)?.parse().ok()?;
    let promotion = match s.get(4..)? {
        "" => None,
        p if p.len() == 1 => {
            let kind = PieceKind::from_char(p.chars().next()?.to_ascii_lowercase())?;
            if !PieceKind::PROMOTIONS.contains(&kind) {
                return None;
            }
            Some(kind)
        }
        _ => return None,
    };
    Some((from, to, promotion))
}

/// Parses a UCI move (`"e2e4"`, `"e7e8q"`; an upper-case promotion letter
/// as in `"e7e8Q"` is accepted) and returns the matching legal move of `pos`.
///
/// Leading/trailing whitespace is ignored. Castling must be given as the
/// king's move (`"e1g1"`). The null move `"0000"` is rejected as illegal.
pub fn parse_uci(pos: &Position, s: &str) -> Result<Move, MoveParseError> {
    let s = s.trim();
    let Some((from, to, promotion)) = split_uci(s) else {
        return Err(MoveParseError::InvalidSyntax(quote(s)));
    };
    pos.find_move(from, to, promotion)
        .ok_or_else(|| MoveParseError::IllegalMove(quote(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_rejects() {
        let pos = Position::startpos();
        assert_eq!(parse_uci(&pos, "e2e4").unwrap().to_uci(), "e2e4");
        assert_eq!(parse_uci(&pos, " g1f3\n").unwrap().to_uci(), "g1f3");
        assert!(matches!(
            parse_uci(&pos, "e2e5"),
            Err(MoveParseError::IllegalMove(_))
        ));
        for bad in ["", "e2", "e2e4qq", "e2e4k", "z2e4", "é2e4", "0000", "e2e4p"] {
            assert!(parse_uci(&pos, bad).is_err(), "{bad}");
        }
        let promo = Position::from_fen("8/4P3/8/8/8/8/k7/4K3 w - - 0 1").unwrap();
        assert_eq!(parse_uci(&promo, "e7e8Q").unwrap().to_uci(), "e7e8q");
        assert_eq!(parse_uci(&promo, "e7e8n").unwrap().to_uci(), "e7e8n");
        assert!(parse_uci(&promo, "e7e8").is_err());
    }
}
