//! # chess-core
//!
//! Pure, deterministic chess rules library for the Explainable Chess project.
//!
//! * Board representation: bitboards per (color, piece kind) plus a mailbox
//!   ([`Position`]), with an incrementally updated Zobrist [hash](Position::hash).
//! * Attack tables, including magic-bitboard sliders ([`attacks`]).
//! * Strictly legal move generation ([`Position::legal_moves`],
//!   [`Position::legal_captures`]) into an allocation-free [`MoveList`].
//! * Make/unmake (and null moves), FEN parsing/serialization, and
//!   [`perft()`] for verification.
//!
//! The crate performs no I/O, uses no clocks, threads or runtime randomness,
//! and compiles for `wasm32-unknown-unknown`. Library code never panics on
//! any input.
//!
//! ```
//! use chess_core::{Position, perft};
//!
//! let pos = Position::startpos();
//! assert_eq!(pos.legal_moves().len(), 20);
//! let e4 = pos.parse_uci("e2e4").unwrap();
//! let next = pos.with_move(e4);
//! assert_eq!(next.to_fen(), "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1");
//! assert_eq!(perft(&pos, 3), 8902);
//! ```
//!
//! Game-level functionality:
//!
//! * [`uci`] and [`san`]: move notation (formatting and lenient parsing).
//! * [`Game`]: a game record with comments, tags, repetition history and
//!   automatic game-ending rules ([`Game::outcome`]); position-level
//!   helpers [`Position::is_checkmate`], [`Position::is_stalemate`] and
//!   [`Position::is_insufficient_material`].
//! * [`pgn`]: PGN export and import.
//!
//! ```
//! use chess_core::{Game, GameResult, OutcomeReason, pgn};
//!
//! let mut game = Game::new();
//! for san in ["f3", "e5", "g4", "Qh4#"] {
//!     game.push_san(san).unwrap();
//! }
//! let outcome = game.outcome().unwrap();
//! assert_eq!(outcome.result, GameResult::BlackWins);
//! assert_eq!(outcome.reason, OutcomeReason::Checkmate);
//! let text = pgn::export(&game);
//! assert!(text.ends_with("1. f3 e5 2. g4 Qh4# 0-1\n"));
//! assert_eq!(pgn::parse_pgn(&text).unwrap().to_pgn(), text);
//! ```

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod attacks;
pub mod bitboard;
pub mod fen;
pub mod game;
mod magics;
pub mod movegen;
pub mod moves;
pub mod perft;
pub mod pgn;
pub mod position;
pub mod san;
mod status;
pub mod types;
pub mod uci;
pub mod zobrist;

pub use bitboard::Bitboard;
pub use fen::FenError;
pub use game::{Game, GameError, GameMove, GameResult, Outcome, OutcomeReason};
pub use movegen::GenType;
#[cfg(feature = "serde")]
pub use moves::serde_uci;
pub use moves::{MAX_MOVES, Move, MoveList};
pub use perft::{perft, perft_divide};
pub use pgn::{PgnError, parse_pgn, parse_pgn_multi};
pub use position::{Position, STARTPOS_FEN, Undo};
pub use san::{SanError, parse_san, to_san};
pub use types::{CastlingRights, Color, Piece, PieceKind, Square};
pub use uci::{MoveParseError, parse_uci};

#[cfg(all(test, feature = "serde"))]
mod serde_tests {
    use super::*;
    use serde::Deserialize;
    use serde::de::IntoDeserializer;
    use serde::de::value::Error;

    #[test]
    fn deserialize_from_strings_and_raw() {
        let sq = Square::deserialize(
            "e4".into_deserializer() as serde::de::value::StrDeserializer<'_, Error>
        );
        assert_eq!(sq, Ok(Square::E4));
        let bad = Square::deserialize(
            "z9".into_deserializer() as serde::de::value::StrDeserializer<'_, Error>
        );
        assert!(bad.is_err());

        let pos = Position::startpos();
        let m = pos.parse_uci("e2e4").unwrap();
        let raw: u16 = m.into();
        let back =
            Move::deserialize(raw.into_deserializer() as serde::de::value::U16Deserializer<Error>);
        assert_eq!(back, Ok(m));
        let invalid = Move::deserialize(
            (6u16 << 12).into_deserializer() as serde::de::value::U16Deserializer<Error>
        );
        assert!(invalid.is_err());

        let p = Position::deserialize(
            STARTPOS_FEN.into_deserializer() as serde::de::value::StrDeserializer<'_, Error>
        );
        assert_eq!(p, Ok(pos));
    }
}
