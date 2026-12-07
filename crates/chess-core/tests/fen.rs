//! FEN parsing/serialization tests, including error reporting and
//! robustness against arbitrary input.

use chess_core::{CastlingRights, Color, FenError, Position, STARTPOS_FEN, Square};

#[test]
fn startpos_round_trip() {
    let pos = Position::from_fen(STARTPOS_FEN).unwrap();
    assert_eq!(pos, Position::startpos());
    assert_eq!(pos.to_fen(), STARTPOS_FEN);
    assert_eq!(STARTPOS_FEN.parse::<Position>().unwrap(), pos);
}

#[test]
fn well_known_round_trips() {
    for fen in [
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
        "4k3/8/8/8/8/8/8/4K3 b - - 99 200",
    ] {
        assert_eq!(Position::from_fen(fen).unwrap().to_fen(), fen);
    }
}

#[test]
fn four_fields_default_counters() {
    let pos = Position::from_fen("4k3/8/8/8/8/8/8/4K3 w - -").unwrap();
    assert_eq!(pos.halfmove_clock(), 0);
    assert_eq!(pos.fullmove_number(), 1);
    assert_eq!(pos.to_fen(), "4k3/8/8/8/8/8/8/4K3 w - - 0 1");
    // Extra whitespace is fine.
    assert!(Position::from_fen("  4k3/8/8/8/8/8/8/4K3   w  -  -  ").is_ok());
}

#[test]
fn accessors() {
    let pos = Position::from_fen("4k3/8/8/8/8/8/8/R3K2R b KQ - 3 17").unwrap();
    assert_eq!(pos.side_to_move(), Color::Black);
    assert_eq!(pos.castling_rights(), {
        let mut c = CastlingRights::WHITE_KINGSIDE;
        c.insert(CastlingRights::WHITE_QUEENSIDE);
        c
    });
    assert_eq!(pos.halfmove_clock(), 3);
    assert_eq!(pos.fullmove_number(), 17);
    assert_eq!(pos.king_square(Color::White), Square::E1);
}

fn err(fen: &str) -> FenError {
    Position::from_fen(fen).unwrap_err()
}

#[test]
fn error_variants() {
    use FenError::*;
    assert_eq!(err(""), WrongFieldCount(0));
    assert_eq!(err("8/8/8/8/8/8/8/8 w -"), WrongFieldCount(3));
    assert_eq!(err("4k3/8/8/8/8/8/8/4K3 w - - 0"), WrongFieldCount(5));
    assert_eq!(err("4k3/8/8/8/8/8/8/4K3 w - - 0 1 x y"), WrongFieldCount(8));
    assert_eq!(err("4k3/8/8/8/8/8/4K3 w - - 0 1"), WrongRankCount(7));
    assert_eq!(err("4k3/8/8/8/8/8/8/8/4K3 w - - 0 1"), WrongRankCount(9));
    assert_eq!(err("4k4/8/8/8/8/8/8/4K3 w - - 0 1"), RankTooLong(8));
    assert_eq!(err("4k2/8/8/8/8/8/8/4K3 w - - 0 1"), RankTooShort(8));
    assert_eq!(err("4k3/8/8/8/8/8/8/4K3p w - - 0 1"), RankTooLong(1));
    assert_eq!(err("4k3/8/8/8/8/8/8/4X3 w - - 0 1"), BadPieceChar('X'));
    assert_eq!(err("4k3/8/8/8/8/8/8/4K03 w - - 0 1"), BadPieceChar('0'));
    assert_eq!(err("4k3/8/8/8/8/8/8/4K9 w - - 0 1"), BadPieceChar('9'));
    assert_eq!(err("4k3/8/8/8/8/8/8/44K w - - 0 1"), BadPieceChar('4'));
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 x - - 0 1"),
        BadSideToMove("x".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w KK - 0 1"),
        BadCastling("KK".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w A - 0 1"),
        BadCastling("A".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w - e4 0 1"),
        BadEnPassant("e4".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w - e3 0 1"),
        BadEnPassant("e3".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w - z9 0 1"),
        BadEnPassant("z9".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w - - -1 1"),
        BadHalfmoveClock("-1".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w - - +1 1"),
        BadHalfmoveClock("+1".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/4K3 w - - 0 99999"),
        BadFullmoveNumber("99999".into())
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/8 w - - 0 1"),
        MissingKing(Color::White)
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/3KK3 w - - 0 1"),
        TooManyKings(Color::White)
    );
    assert_eq!(
        err("k3k3/8/8/8/8/8/8/4K3 w - - 0 1"),
        TooManyKings(Color::Black)
    );
    assert_eq!(
        err("P3k3/8/8/8/8/8/8/4K3 w - - 0 1"),
        PawnOnBackRank(Square::A8)
    );
    assert_eq!(
        err("4k3/8/8/8/8/8/8/p3K3 w - - 0 1"),
        PawnOnBackRank(Square::A1)
    );
    assert_eq!(err("4k3/4R3/8/8/8/8/8/4K3 w - - 0 1"), OpponentInCheck);
    assert_eq!(
        err("QQQQQQQQ/QQQk4/8/8/8/8/8/4K3 w - - 0 1"),
        TooManyPieces(Color::White)
    );
    // Errors render a helpful message.
    assert!(err("").to_string().contains("fields"));
}

#[test]
fn zero_fullmove_is_normalized() {
    let pos = Position::from_fen("4k3/8/8/8/8/8/8/4K3 w - - 0 0").unwrap();
    assert_eq!(pos.fullmove_number(), 1);
}

#[test]
fn impossible_castling_rights_are_dropped() {
    // No rook on h1 / king not on e8.
    let pos = Position::from_fen("3k3r/8/8/8/8/8/8/R3K3 w KQkq - 0 1").unwrap();
    assert_eq!(pos.castling_rights().to_string(), "Q");
    assert_eq!(pos.hash(), pos.compute_hash());
}

#[test]
fn implausible_ep_square_is_dropped() {
    // No black pawn on e5 that could have come from e7.
    let pos = Position::from_fen("4k3/8/8/8/8/8/8/4K3 w - e6 0 1").unwrap();
    assert_eq!(pos.ep_square(), None);
    // e7 occupied: the pawn could not have passed.
    let pos = Position::from_fen("4k3/4n3/8/4p3/8/8/8/4K3 w - e6 0 1").unwrap();
    assert_eq!(pos.ep_square(), None);
    // Plausible: kept, even though no white pawn can capture.
    let pos = Position::from_fen("4k3/8/8/4p3/8/8/8/4K3 w - e6 0 1").unwrap();
    assert_eq!(pos.ep_square(), Some(Square::E6));
}

/// Deterministic pseudo-random strings must never panic the parser.
#[test]
fn never_panics_on_garbage() {
    let alphabet: Vec<char> = "pnbrqkPNBRQK12345678/ -wbKQkqa1e3e6h8 0123456789é漢\u{0}\t\n"
        .chars()
        .collect();
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..20_000 {
        let len = (next() % 90) as usize;
        let s: String = (0..len)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
            .collect();
        let _ = Position::from_fen(&s);
    }
    // Mutations of a valid FEN.
    let base: Vec<char> = STARTPOS_FEN.chars().collect();
    for _ in 0..20_000 {
        let mut s = base.clone();
        for _ in 0..(next() % 4 + 1) {
            let i = (next() % s.len() as u64) as usize;
            s[i] = alphabet[(next() % alphabet.len() as u64) as usize];
        }
        let s: String = s.into_iter().collect();
        if let Ok(pos) = Position::from_fen(&s) {
            assert!(pos.is_consistent(), "{s}");
            let _ = pos.legal_moves();
        }
    }
    let huge = "8/".repeat(100_000);
    assert!(Position::from_fen(&huge).is_err());
    let huge_field = format!("4k3/8/8/8/8/8/8/4K3 w {} - 0 1", "K".repeat(100_000));
    assert!(
        matches!(Position::from_fen(&huge_field), Err(FenError::BadCastling(s)) if s.len() <= 16)
    );
}
