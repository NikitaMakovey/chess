//! Standard Algebraic Notation (SAN): `"Nf3"`, `"exd5"`, `"e8=Q+"`, `"O-O"`.
//!
//! * [`to_san`] produces canonical SAN: minimal disambiguation computed among
//!   **legal** moves only (so a pinned piece never forces disambiguation),
//!   `x` for captures, `=Q` for promotions, `O-O`/`O-O-O` for castling and a
//!   `+`/`#` suffix.
//! * [`parse_san`] is deliberately lenient (see its docs) and always resolves
//!   the text against the legal moves of the position.

use core::fmt;

use crate::moves::Move;
use crate::position::Position;
use crate::types::{PieceKind, Square};
use crate::uci::{quote, split_uci};

/// Error returned by [`parse_san`] / [`Position::parse_san`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SanError {
    /// The text is not recognizable as a move.
    InvalidSyntax(String),
    /// Well-formed, but no legal move matches.
    IllegalMove(String),
    /// More than one legal move matches (e.g. `"Nd2"` when both knights can
    /// go to d2, or a promotion without the promotion piece).
    AmbiguousMove(String),
}

impl fmt::Display for SanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SanError::InvalidSyntax(s) => write!(f, "invalid SAN syntax '{s}'"),
            SanError::IllegalMove(s) => write!(f, "illegal move '{s}'"),
            SanError::AmbiguousMove(s) => write!(f, "ambiguous move '{s}'"),
        }
    }
}

impl std::error::Error for SanError {}

/// Formats `m` in SAN for position `pos`.
///
/// If `m` is not legal in `pos` (including [`Move::NULL`]) the UCI string is
/// returned instead (`"0000"` for the null move), so this never panics.
pub fn to_san(pos: &Position, m: Move) -> String {
    let legal = pos.legal_moves();
    if !legal.contains(&m) {
        return m.to_uci();
    }
    let mut out = String::with_capacity(8);
    if m.is_kingside_castle() {
        out.push_str("O-O");
    } else if m.is_queenside_castle() {
        out.push_str("O-O-O");
    } else {
        let kind = pos.piece_at(m.from()).map_or(PieceKind::Pawn, |p| p.kind);
        if kind == PieceKind::Pawn {
            if m.is_capture() {
                out.push(file_char(m.from()));
            }
        } else {
            out.push(kind.to_char().to_ascii_uppercase());
            let (mut others, mut same_file, mut same_rank) = (false, false, false);
            for &o in &legal {
                if o.to() == m.to()
                    && o.from() != m.from()
                    && !o.is_castle()
                    && pos.piece_at(o.from()).map(|p| p.kind) == Some(kind)
                {
                    others = true;
                    same_file |= o.from().file() == m.from().file();
                    same_rank |= o.from().rank() == m.from().rank();
                }
            }
            if others {
                if !same_file {
                    out.push(file_char(m.from()));
                } else if !same_rank {
                    out.push(rank_char(m.from()));
                } else {
                    out.push_str(m.from().name());
                }
            }
        }
        if m.is_capture() {
            out.push('x');
        }
        out.push_str(m.to().name());
        if let Some(p) = m.promotion() {
            out.push('=');
            out.push(p.to_char().to_ascii_uppercase());
        }
    }
    let next = pos.with_move(m);
    if next.is_check() {
        out.push(if next.has_legal_moves() { '+' } else { '#' });
    }
    out
}

fn file_char(sq: Square) -> char {
    char::from(b'a' + sq.file())
}

fn rank_char(sq: Square) -> char {
    char::from(b'1' + sq.rank())
}

/// Strips trailing check/mate markers, annotation glyphs (`!`, `?`, `!!`,
/// `?!`, ...), `e.p.` and whitespace.
fn strip_suffixes(mut s: &str) -> &str {
    loop {
        let t = s.trim_end_matches(['+', '#', '!', '?', ' ', '\t']);
        let t = t
            .strip_suffix("e.p.")
            .or_else(|| t.strip_suffix("ep"))
            .unwrap_or(t);
        if t.len() == s.len() {
            return t;
        }
        s = t;
    }
}

/// Parses a SAN move and returns the matching legal move of `pos`.
///
/// Accepted leniently, in addition to canonical SAN:
/// * castling as `O-O`, `0-0`, `o-o` (and the queen-side variants);
/// * trailing `+`, `#`, `!`, `?`, `!!`, `??`, `!?`, `?!` and `e.p.`;
/// * missing or superfluous capture markers (`exd5`/`ed5`, `Nxf3` for a quiet
///   move), and `-` / `:` separators as in `Ng1-f3`;
/// * over-disambiguation (`Ngf3`, `N1f3`, `Ng1f3`) and a `P` pawn prefix;
/// * promotions as `e8=Q`, `e8Q`, `e8=q`, `e8q`, `e8/Q`;
/// * a plain UCI move (`e2e4`, `e1g1`, `e7e8q`) as a fallback.
///
/// Piece letters must be upper case (lower-case `b` is the b-file). A pawn
/// move to the last rank without a promotion piece is reported as
/// [`SanError::AmbiguousMove`]. Never panics on any input.
pub fn parse_san(pos: &Position, text: &str) -> Result<Move, SanError> {
    let trimmed = text.trim();
    let s = strip_suffixes(trimmed);
    if s.is_empty() || !s.is_ascii() || s.len() > 16 {
        return Err(SanError::InvalidSyntax(quote(trimmed)));
    }
    let illegal = || SanError::IllegalMove(quote(trimmed));

    // Castling.
    let castle: String = s
        .chars()
        .map(|c| match c {
            '0' | 'o' => 'O',
            c => c,
        })
        .collect();
    if castle == "O-O" || castle == "O-O-O" {
        let kingside = castle == "O-O";
        return pos
            .legal_moves()
            .iter()
            .copied()
            .find(|m| {
                if kingside {
                    m.is_kingside_castle()
                } else {
                    m.is_queenside_castle()
                }
            })
            .ok_or_else(illegal);
    }

    // Plain UCI fallback (handles castling given as e1g1, too).
    if let Some((from, to, promo)) = split_uci(s) {
        if let Some(m) = pos.find_move(from, to, promo) {
            return Ok(m);
        }
    }

    let bytes = s.as_bytes();
    let mut end = bytes.len();
    // Promotion suffix: a piece letter directly after the destination rank,
    // optionally separated by '=', '/' or wrapped in parentheses.
    let mut promotion = None;
    let mut b = &bytes[..end];
    if let Some((&b')', rest)) = b.split_last() {
        b = rest;
    }
    if let Some((&last, rest)) = b.split_last() {
        if let Some(kind) = PieceKind::from_char(char::from(last.to_ascii_lowercase())) {
            let rest = match rest.split_last() {
                Some((b'=' | b'/' | b'(', r)) => r,
                _ => rest,
            };
            if rest.last().is_some_and(u8::is_ascii_digit) {
                promotion = Some(kind);
                end = rest.len();
            }
        }
    }
    let body = &bytes[..end];
    if body.len() < 2 {
        return Err(SanError::InvalidSyntax(quote(trimmed)));
    }
    let to_file = body[body.len() - 2];
    let to_rank = body[body.len() - 1];
    if !(b'a'..=b'h').contains(&to_file) || !(b'1'..=b'8').contains(&to_rank) {
        return Err(SanError::InvalidSyntax(quote(trimmed)));
    }
    let to = Square::new_masked((to_rank - b'1') * 8 + (to_file - b'a'));

    let mut prefix = &body[..body.len() - 2];
    let kind = match prefix.first() {
        Some(b'N') => Some(PieceKind::Knight),
        Some(b'B') => Some(PieceKind::Bishop),
        Some(b'R') => Some(PieceKind::Rook),
        Some(b'Q') => Some(PieceKind::Queen),
        Some(b'K') => Some(PieceKind::King),
        Some(b'P') => Some(PieceKind::Pawn),
        _ => None,
    };
    if kind.is_some() {
        prefix = &prefix[1..];
    }
    let kind = kind.unwrap_or(PieceKind::Pawn);
    if promotion.is_some() && kind != PieceKind::Pawn {
        return Err(SanError::InvalidSyntax(quote(trimmed)));
    }

    let (mut from_file, mut from_rank) = (None, None);
    for &c in prefix {
        match c {
            b'x' | b'X' | b':' | b'-' => {}
            b'a'..=b'h' if from_file.is_none() && from_rank.is_none() => {
                from_file = Some(c - b'a');
            }
            b'1'..=b'8' if from_rank.is_none() => from_rank = Some(c - b'1'),
            _ => return Err(SanError::InvalidSyntax(quote(trimmed))),
        }
    }

    let mut found: Option<Move> = None;
    let mut needs_promotion = false;
    let mut ambiguous = false;
    for &m in &pos.legal_moves() {
        if m.to() != to
            || m.is_castle()
            || pos.piece_at(m.from()).map(|p| p.kind) != Some(kind)
            || from_file.is_some_and(|f| f != m.from().file())
            || from_rank.is_some_and(|r| r != m.from().rank())
        {
            continue;
        }
        if promotion.is_none() && m.promotion().is_some() {
            needs_promotion = true;
            continue;
        }
        if m.promotion() != promotion {
            continue;
        }
        if found.is_some() {
            ambiguous = true;
        }
        found = Some(m);
    }
    match found {
        _ if ambiguous => Err(SanError::AmbiguousMove(quote(trimmed))),
        Some(m) => Ok(m),
        None if needs_promotion => Err(SanError::AmbiguousMove(quote(trimmed))),
        None => Err(illegal()),
    }
}

impl Position {
    /// Formats `m` in SAN; see [`to_san`].
    pub fn to_san(&self, m: Move) -> String {
        to_san(self, m)
    }

    /// Parses a (leniently written) SAN move; see [`parse_san`].
    pub fn parse_san(&self, san: &str) -> Result<Move, SanError> {
        parse_san(self, san)
    }
}
