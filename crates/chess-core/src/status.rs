//! Position-level game status: checkmate, stalemate, insufficient material.
//!
//! History-dependent rules (repetition, the fifty-move rule as applied to a
//! game) live in [`crate::game`].

use crate::bitboard::Bitboard;
use crate::position::Position;
use crate::types::PieceKind;

impl Position {
    /// True if the side to move is in check and has no legal move.
    pub fn is_checkmate(&self) -> bool {
        self.is_check() && !self.has_legal_moves()
    }

    /// True if the side to move is not in check and has no legal move.
    pub fn is_stalemate(&self) -> bool {
        !self.is_check() && !self.has_legal_moves()
    }

    /// True if neither side can possibly deliver checkmate with the material
    /// on the board ("dead position" by material alone).
    ///
    /// Recognized cases (kings are always present):
    /// * K v K,
    /// * K+N v K (a single knight, either side, nothing else),
    /// * kings plus any number of bishops (either side) that all stand on
    ///   squares of the same color (this covers K+B v K).
    ///
    /// Anything else, e.g. K+N v K+N or K+B v K+N, returns `false` since a
    /// (help)mate is possible. Positions that are dead only because of a
    /// pawn blockade are not detected.
    pub fn is_insufficient_material(&self) -> bool {
        let heavy = self.pieces_of_kind(PieceKind::Pawn)
            | self.pieces_of_kind(PieceKind::Rook)
            | self.pieces_of_kind(PieceKind::Queen);
        if heavy.any() {
            return false;
        }
        let knights = self.pieces_of_kind(PieceKind::Knight);
        let bishops = self.pieces_of_kind(PieceKind::Bishop);
        match (knights.count(), bishops.is_empty()) {
            (0, _) => {
                (bishops & Bitboard::DARK_SQUARES).is_empty()
                    || (bishops & Bitboard::LIGHT_SQUARES).is_empty()
            }
            (1, true) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Position;

    fn insufficient(fen: &str) -> bool {
        Position::from_fen(fen).unwrap().is_insufficient_material()
    }

    #[test]
    fn insufficient_material_table() {
        let cases = [
            ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", true),       // K v K
            ("4k3/8/8/8/8/8/8/4KN2 w - - 0 1", true),      // KN v K
            ("4kn2/8/8/8/8/8/8/4K3 w - - 0 1", true),      // K v KN
            ("4k3/8/8/8/8/8/8/4KB2 w - - 0 1", true),      // KB v K
            ("4kb2/8/8/8/8/8/8/4K3 w - - 0 1", true),      // K v KB
            ("4kb2/8/8/8/8/8/8/2B1K3 w - - 0 1", true),    // KB v KB, both dark (f8, c1)
            ("4k3/8/8/8/8/8/8/2B1KB2 w - - 0 1", false),   // bishop pair
            ("4kb2/8/8/8/8/8/8/3BK3 w - - 0 1", false),    // KB v KB opposite colors
            ("2b1kb2/8/8/8/8/8/8/2B1K3 w - - 0 1", false), // c8 light, f8/c1 dark
            ("4k3/8/8/8/8/8/8/3NKN2 w - - 0 1", false),    // KNN v K
            ("4kn2/8/8/8/8/8/8/4KN2 w - - 0 1", false),    // KN v KN
            ("4kn2/8/8/8/8/8/8/4KB2 w - - 0 1", false),    // KB v KN
            ("4k3/8/8/8/8/8/4P3/4K3 w - - 0 1", false),    // pawn
            ("4k3/8/8/8/8/8/8/4KR2 w - - 0 1", false),     // rook
            ("4k3/8/8/8/8/8/8/3QK3 w - - 0 1", false),     // queen
        ];
        for (fen, expected) in cases {
            assert_eq!(insufficient(fen), expected, "{fen}");
        }
        assert!(!Position::startpos().is_insufficient_material());
    }

    #[test]
    fn mate_and_stalemate() {
        let mate =
            Position::from_fen("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3")
                .unwrap();
        assert!(mate.is_checkmate());
        assert!(!mate.is_stalemate());
        let stale = Position::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1").unwrap();
        assert!(stale.is_stalemate());
        assert!(!stale.is_checkmate());
        assert!(!Position::startpos().is_checkmate());
        assert!(!Position::startpos().is_stalemate());
    }
}
