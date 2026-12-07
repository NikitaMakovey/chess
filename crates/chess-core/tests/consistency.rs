//! Walks move trees checking that make/unmake is exact, the incremental
//! Zobrist hash matches a from-scratch computation, FEN round-trips, and the
//! captures-only generator agrees with the full generator.

use chess_core::{GenType, MoveList, Position};

const POSITIONS: &[(&str, u32)] = &[
    (chess_core::STARTPOS_FEN, 4),
    (
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        3,
    ),
    ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", 4),
    (
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        3,
    ),
    (
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        3,
    ),
    (
        "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
        3,
    ),
    ("8/8/1k6/2b5/2pP4/8/5K2/8 b - d3 0 1", 4),
];

fn walk(pos: &mut Position, depth: u32) {
    assert!(pos.is_consistent(), "inconsistent: {pos:?}");
    assert_eq!(pos.hash(), pos.compute_hash(), "hash mismatch: {pos:?}");
    let fen = pos.to_fen();
    let reparsed = Position::from_fen(&fen).unwrap();
    assert_eq!(&reparsed, pos, "FEN round trip of {fen}");
    assert_eq!(reparsed.to_fen(), fen);

    let all = pos.legal_moves();
    let caps = pos.legal_captures();
    let expected_caps: MoveList = all.iter().copied().filter(|m| m.is_capture()).collect();
    assert_eq!(caps, expected_caps, "captures mismatch in {fen}");
    assert_eq!(pos.is_check(), pos.checkers().any());

    if depth == 0 {
        return;
    }
    for &m in &all {
        let before = *pos;
        let copied = pos.with_move(m);
        let undo = pos.make_move(m);
        assert_eq!(*pos, copied, "with_move differs from make_move");
        assert_eq!(pos.hash(), pos.compute_hash(), "hash after {m} in {fen}");
        walk(pos, depth - 1);
        pos.unmake_move(m, undo);
        assert_eq!(*pos, before, "unmake of {m} in {fen}");

        if !pos.is_check() {
            let undo = pos.make_null_move();
            assert_eq!(pos.hash(), pos.compute_hash(), "null-move hash in {fen}");
            pos.unmake_null_move(undo);
            assert_eq!(*pos, before, "null unmake in {fen}");
        }
    }
}

#[test]
fn make_unmake_hash_and_fen_consistency() {
    for &(fen, depth) in POSITIONS {
        let mut pos = Position::from_fen(fen).unwrap();
        walk(&mut pos, depth);
    }
}

#[test]
fn transpositions_hash_equal() {
    let start = Position::startpos();
    let play = |moves: &[&str]| {
        let mut p = start;
        for uci in moves {
            let m = p.parse_uci(uci).unwrap();
            p.make_move(m);
        }
        p
    };
    let a = play(&["g1f3", "g8f6", "b1c3", "b8c6"]);
    let b = play(&["b1c3", "b8c6", "g1f3", "g8f6"]);
    assert_eq!(a.hash(), b.hash());
    // After 1.e4 no black pawn can capture en passant: the ep square is
    // recorded but not hashed, so the hash equals the FEN without it.
    let e4 = play(&["e2e4"]);
    assert_eq!(e4.ep_square(), Some(chess_core::Square::E3));
    let no_ep =
        Position::from_fen("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1").unwrap();
    assert_eq!(e4.hash(), no_ep.hash());
    // A capturable ep square changes the hash.
    let ep = Position::from_fen("4k3/8/8/8/3Pp3/8/8/4K3 b - d3 0 1").unwrap();
    let no = Position::from_fen("4k3/8/8/8/3Pp3/8/8/4K3 b - - 0 1").unwrap();
    assert_ne!(ep.hash(), no.hash());
    // Side to move and castling rights are hashed.
    let w = Position::from_fen("4k3/8/8/8/8/8/8/4K2R w K - 0 1").unwrap();
    let b2 = Position::from_fen("4k3/8/8/8/8/8/8/4K2R b K - 0 1").unwrap();
    let w2 = Position::from_fen("4k3/8/8/8/8/8/8/4K2R w - - 0 1").unwrap();
    assert_ne!(w.hash(), b2.hash());
    assert_ne!(w.hash(), w2.hash());
}

#[test]
fn castling_rights_updates() {
    // Rook captured on its home square removes the right.
    let pos = Position::from_fen("r3k2r/8/8/8/8/8/6b1/R3K2R b KQkq - 0 1").unwrap();
    let m = pos.parse_uci("g2h1").unwrap();
    assert!(m.is_capture());
    assert_eq!(pos.with_move(m).castling_rights().to_string(), "Qkq");
    // King move removes both.
    let m = pos.parse_uci("e8d8").unwrap();
    assert_eq!(pos.with_move(m).castling_rights().to_string(), "KQ");
    // Rook move removes one.
    let m = pos.parse_uci("a8b8").unwrap();
    assert_eq!(pos.with_move(m).castling_rights().to_string(), "KQk");
    // Castling moves the rook.
    let w = Position::from_fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1").unwrap();
    let oo = w.parse_uci("e1g1").unwrap();
    assert!(oo.is_castle());
    assert_eq!(
        w.with_move(oo).to_fen(),
        "r3k2r/8/8/8/8/8/8/R4RK1 b kq - 1 1"
    );
    let ooo = w.parse_uci("e1c1").unwrap();
    assert_eq!(
        w.with_move(ooo).to_fen(),
        "r3k2r/8/8/8/8/8/8/2KR3R b kq - 1 1"
    );
}

#[test]
fn castling_through_check_is_illegal() {
    // Black rook on f8 covers f1: no O-O; queen-side still fine.
    let pos = Position::from_fen("4kr2/8/8/8/8/8/8/R3K2R w KQ - 0 1").unwrap();
    assert!(pos.parse_uci("e1g1").is_err());
    assert!(pos.parse_uci("e1c1").is_ok());
    // b1 attacked does not prevent O-O-O.
    let pos = Position::from_fen("1r2k3/8/8/8/8/8/8/R3K2R w KQ - 0 1").unwrap();
    assert!(pos.parse_uci("e1c1").is_ok());
    // In check: no castling.
    let pos = Position::from_fen("4r1k1/8/8/8/8/8/8/R3K2R w KQ - 0 1").unwrap();
    assert!(pos.is_check());
    assert!(pos.parse_uci("e1g1").is_err());
    assert!(pos.parse_uci("e1c1").is_err());
}

#[test]
fn en_passant_special_cases() {
    // Horizontal pin through both pawns.
    let pos = Position::from_fen("8/8/8/KPp4r/8/8/8/7k w - c6 0 1").unwrap();
    assert!(pos.parse_uci("b5c6").is_err());
    // Capturing the checking pawn en passant.
    let pos = Position::from_fen("8/8/8/2k5/3Pp3/8/8/4K3 b - d3 0 1").unwrap();
    assert!(pos.is_check());
    let m = pos.parse_uci("e4d3").unwrap();
    assert!(m.is_en_passant());
    // Diagonally pinned pawn may capture en passant along the pin line...
    let pos = Position::from_fen("8/8/8/4k3/2Pp4/8/1B6/4K3 b - c3 0 1").unwrap();
    assert!(pos.parse_uci("d4c3").is_ok());
    // ...but not off it.
    let pos = Position::from_fen("8/8/8/4k3/3pP3/8/1B6/4K3 b - e3 0 1").unwrap();
    assert!(pos.parse_uci("d4e3").is_err());
    // Removing the captured pawn would open a diagonal onto the king.
    let pos = Position::from_fen("7k/8/8/8/2pP4/8/8/B4K2 b - d3 0 1").unwrap();
    assert!(pos.parse_uci("c4d3").is_err());
    // Plain en passant.
    let pos = Position::from_fen("7k/8/8/8/2pP4/8/8/5K2 b - d3 0 1").unwrap();
    let m = pos.parse_uci("c4d3").unwrap();
    let after = pos.with_move(m);
    assert_eq!(after.to_fen(), "7k/8/8/8/8/3p4/8/5K2 w - - 0 2");
}

#[test]
fn promotions_all_pieces() {
    let pos = Position::from_fen("1n2k3/P7/8/8/8/8/8/4K3 w - - 0 1").unwrap();
    let promos: Vec<String> = pos
        .legal_moves()
        .iter()
        .filter(|m| m.promotion().is_some())
        .map(|m| m.to_uci())
        .collect();
    assert_eq!(promos.len(), 8);
    for s in [
        "a7a8q", "a7a8r", "a7a8b", "a7a8n", "a7b8q", "a7b8r", "a7b8b", "a7b8n",
    ] {
        assert!(promos.iter().any(|p| p == s), "{s} missing");
    }
    let caps = pos.legal_captures();
    assert_eq!(caps.len(), 4);
    let mut gen_caps = MoveList::new();
    pos.generate_moves(GenType::Captures, &mut gen_caps);
    assert_eq!(gen_caps, caps);
}

#[test]
fn double_check_only_king_moves() {
    let pos = Position::from_fen("4k3/8/8/8/8/5n2/8/R3K2r w - - 0 1").unwrap();
    // Knight f3 and rook h1 both give check: only king moves are legal.
    assert_eq!(pos.checkers().count(), 2);
    assert!(
        pos.legal_moves()
            .iter()
            .all(|m| m.from() == chess_core::Square::E1)
    );
}

#[test]
fn null_move() {
    let mut pos = Position::from_fen("4k3/8/8/8/3Pp3/8/8/4K3 b - d3 0 1").unwrap();
    let before = pos;
    let undo = pos.make_null_move();
    assert_eq!(pos.side_to_move(), chess_core::Color::White);
    assert_eq!(pos.ep_square(), None);
    assert_eq!(pos.hash(), pos.compute_hash());
    pos.unmake_null_move(undo);
    assert_eq!(pos, before);
}
