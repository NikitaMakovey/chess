//! SAN and UCI notation tests: generation of tricky cases, lenient parsing,
//! rejections, and exhaustive round trips over perft trees.

use chess_core::{Move, Position, SanError, parse_san, to_san};

fn pos(fen: &str) -> Position {
    Position::from_fen(fen).unwrap()
}

fn mv(p: &Position, uci: &str) -> Move {
    p.parse_uci(uci).unwrap()
}

fn san(fen: &str, uci: &str) -> String {
    let p = pos(fen);
    to_san(&p, mv(&p, uci))
}

#[test]
fn basic_san() {
    let p = Position::startpos();
    assert_eq!(to_san(&p, mv(&p, "e2e4")), "e4");
    assert_eq!(to_san(&p, mv(&p, "g1f3")), "Nf3");
    assert_eq!(p.to_san(mv(&p, "b1c3")), "Nc3");
    // Illegal / null moves fall back to UCI.
    assert_eq!(to_san(&p, Move::NULL), "0000");
}

#[test]
fn disambiguation() {
    // By file.
    let knights = "4k3/8/8/8/8/8/8/1N2KN2 w - - 0 1";
    assert_eq!(san(knights, "b1d2"), "Nbd2");
    assert_eq!(san(knights, "f1d2"), "Nfd2");
    assert_eq!(san(knights, "b1c3"), "Nc3");
    // By rank.
    let rooks = "4k3/8/8/R7/8/8/8/R3K3 w - - 0 1";
    assert_eq!(san(rooks, "a1a3"), "R1a3");
    assert_eq!(san(rooks, "a5a3"), "R5a3");
    // By both, file and rank.
    let queens = "8/8/k7/8/4Q2Q/K7/8/7Q w - - 0 1";
    assert_eq!(san(queens, "h4e1"), "Qh4e1");
    assert_eq!(san(queens, "e4e1"), "Qee1");
    assert_eq!(san(queens, "h1e1"), "Q1e1");
    // Pinned knight on f3 cannot go to d2: no disambiguation.
    let pinned = "4k3/8/8/3b4/8/5N2/8/1N5K w - - 0 1";
    assert_eq!(san(pinned, "b1d2"), "Nd2");
    assert_eq!(pos(pinned).parse_san("Nd2"), Ok(mv(&pos(pinned), "b1d2")));
}

#[test]
fn special_moves() {
    // En passant.
    assert_eq!(san("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6"), "exd6");
    // Promotions, with check, with capture.
    let promo = "r3k3/1P6/8/8/8/8/8/4K3 w - - 0 1";
    assert_eq!(san(promo, "b7b8q"), "b8=Q+");
    assert_eq!(san(promo, "b7b8n"), "b8=N");
    assert_eq!(san(promo, "b7a8q"), "bxa8=Q+");
    assert_eq!(san(promo, "b7a8r"), "bxa8=R+");
    assert_eq!(san(promo, "b7a8b"), "bxa8=B");
    // Castling with check.
    assert_eq!(san("5k2/8/8/8/8/8/8/4K2R w K - 0 1", "e1g1"), "O-O+");
    assert_eq!(san("3k4/8/8/8/8/8/8/R3K3 w Q - 0 1", "e1c1"), "O-O-O+");
    assert_eq!(san("r3k2r/8/8/8/8/8/8/R3K2R b KQkq - 0 1", "e8c8"), "O-O-O");
    // Mate.
    assert_eq!(
        san(
            "rnbqkbnr/pppp1ppp/8/4p3/6P1/5P2/PPPPP2P/RNBQKBNR b KQkq - 0 2",
            "d8h4"
        ),
        "Qh4#"
    );
    assert_eq!(san("6k1/5ppp/8/8/8/8/8/R3K3 w Q - 0 1", "a1a8"), "Ra8#");
    // Discovered check by a pawn capture.
    assert_eq!(san("4k3/8/8/3p4/4P3/8/8/4R1K1 w - - 0 1", "e4d5"), "exd5+");
}

#[test]
fn lenient_parsing() {
    let p = Position::startpos();
    let nf3 = mv(&p, "g1f3");
    for s in [
        "Nf3", "Ngf3", "N1f3", "Ng1f3", "Ng1-f3", "Nf3+", "Nf3#", "Nf3!", "Nf3?", "Nf3!!", "Nf3??",
        "Nf3!?", "Nf3?!", "Nxf3", "g1f3", " Nf3 ",
    ] {
        assert_eq!(parse_san(&p, s), Ok(nf3), "{s}");
    }
    let e4 = mv(&p, "e2e4");
    for s in ["e4", "Pe4", "e2e4", "e2-e4", "e4!"] {
        assert_eq!(parse_san(&p, s), Ok(e4), "{s}");
    }

    let castle = pos("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
    let oo = mv(&castle, "e1g1");
    let ooo = mv(&castle, "e1c1");
    for s in ["O-O", "0-0", "o-o", "O-O+", "e1g1"] {
        assert_eq!(parse_san(&castle, s), Ok(oo), "{s}");
    }
    for s in ["O-O-O", "0-0-0", "O-O-O!", "e1c1"] {
        assert_eq!(parse_san(&castle, s), Ok(ooo), "{s}");
    }
    // "Kg1" is a plain king move, not castling.
    assert!(parse_san(&castle, "Kg1").is_err());

    let promo = pos("r3k3/1P6/8/8/8/8/8/4K3 w - - 0 1");
    let q = mv(&promo, "b7b8q");
    for s in [
        "b8=Q", "b8Q", "b8=q", "b8q", "b8=Q+", "b8/Q", "b8(Q)", "b7b8q", "b7b8Q",
    ] {
        assert_eq!(parse_san(&promo, s), Ok(q), "{s}");
    }
    assert_eq!(parse_san(&promo, "b8=b"), Ok(mv(&promo, "b7b8b")));
    assert_eq!(parse_san(&promo, "b8N"), Ok(mv(&promo, "b7b8n")));
    let xq = mv(&promo, "b7a8q");
    for s in ["bxa8=Q", "bxa8Q", "ba8=Q", "bxa8=Q+", "b7xa8=Q"] {
        assert_eq!(parse_san(&promo, s), Ok(xq), "{s}");
    }
    assert!(matches!(
        parse_san(&promo, "b8"),
        Err(SanError::AmbiguousMove(_))
    ));
    assert!(parse_san(&promo, "b8=K").is_err());
    assert!(parse_san(&promo, "Nb8=Q").is_err());

    // En passant, with and without capture marker / suffix.
    let ep = pos("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1");
    let exd6 = mv(&ep, "e5d6");
    for s in ["exd6", "ed6", "exd6e.p.", "exd6 e.p.", "e5xd6", "e5d6"] {
        assert_eq!(parse_san(&ep, s), Ok(exd6), "{s}");
    }
}

#[test]
fn rejections() {
    let knights = pos("4k3/8/8/8/8/8/8/1N2KN2 w - - 0 1");
    assert!(matches!(
        parse_san(&knights, "Nd2"),
        Err(SanError::AmbiguousMove(_))
    ));
    assert!(parse_san(&knights, "Nbd2").is_ok());
    assert!(parse_san(&knights, "N1d2").is_err()); // still ambiguous
    assert!(parse_san(&knights, "Nb1d2").is_ok());

    let p = Position::startpos();
    for s in [
        "Nf6", "Ke2", "O-O", "O-O-O", "e5", "Bc4", "exd5", "Qh5", "e2e5",
    ] {
        assert!(
            matches!(parse_san(&p, s), Err(SanError::IllegalMove(_))),
            "{s}: {:?}",
            parse_san(&p, s)
        );
    }
    for s in [
        "",
        "   ",
        "+",
        "#",
        "!!",
        "Zf3",
        "hello",
        "e9",
        "i4",
        "Nf",
        "ñf3",
        "N",
        "x",
        "O-O-O-O",
        "Nf3f3f3",
        "0000",
        "e4e4e4e4e4e4e4e4e4e4",
    ] {
        assert!(
            matches!(
                parse_san(&p, s),
                Err(SanError::InvalidSyntax(_) | SanError::IllegalMove(_))
            ),
            "{s}: {:?}",
            parse_san(&p, s)
        );
    }
    // Errors format nicely.
    let e = parse_san(&p, "Nf6").unwrap_err();
    assert_eq!(e.to_string(), "illegal move 'Nf6'");
}

#[test]
fn garbage_never_panics() {
    let positions = [
        Position::startpos(),
        pos("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"),
        pos("r3k3/1P6/8/8/8/8/8/4K3 w - - 0 1"),
    ];
    let alphabet: Vec<char> = "abcdefgh12345678NBRQKPxX=+#!?-O0o/():e.p ñ\u{0}é"
        .chars()
        .collect();
    let mut state = 0x1234_5678_9abc_def0_u64;
    for _ in 0..20_000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let len = (state % 9) as usize;
        let s: String = (0..len)
            .map(|i| alphabet[((state >> (i * 6)) % alphabet.len() as u64) as usize])
            .collect();
        for p in &positions {
            if let Ok(m) = parse_san(p, &s) {
                assert!(p.is_legal(m));
            }
            let _ = p.parse_uci(&s);
        }
    }
}

const PERFT_POSITIONS: &[(&str, u32)] = &[
    (chess_core::STARTPOS_FEN, 3),
    (
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        3,
    ),
    ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", 3),
    (
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        3,
    ),
    (
        "r2q1rk1/pP1p2pp/Q4n2/bbp1p3/Np6/1B3NBn/pPPP1PPP/R3K2R b KQ - 0 1",
        2,
    ),
    (
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        3,
    ),
    (
        "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
        3,
    ),
];

/// Checks SAN and UCI round trips for every legal move at every node of the
/// tree; returns the number of moves checked.
fn walk(p: &mut Position, depth: u32) -> u64 {
    let moves = p.legal_moves();
    let mut sans: Vec<String> = Vec::with_capacity(moves.len());
    let mut checked = 0;
    for &m in &moves {
        let s = to_san(p, m);
        assert_eq!(parse_san(p, &s), Ok(m), "SAN {s} in {p:?}");
        let u = m.to_uci();
        assert_eq!(p.parse_uci(&u), Ok(m), "UCI {u} in {p:?}");
        assert_eq!(parse_san(p, &u), Ok(m), "UCI-as-SAN {u} in {p:?}");
        // Check suffix agrees with the resulting position.
        let next = p.with_move(m);
        assert_eq!(s.ends_with('#'), next.is_checkmate(), "{s} in {p:?}");
        assert_eq!(s.ends_with('+'), next.is_check() && !next.is_checkmate());
        assert!(!sans.contains(&s), "duplicate SAN {s} in {p:?}");
        sans.push(s);
        checked += 1;
        if depth > 1 {
            let undo = p.make_move(m);
            checked += walk(p, depth - 1);
            p.unmake_move(m, undo);
        }
    }
    checked
}

#[test]
fn san_and_uci_round_trip_on_perft_trees() {
    let mut total = 0;
    for &(fen, depth) in PERFT_POSITIONS {
        let mut p = pos(fen);
        total += walk(&mut p, depth);
    }
    assert!(total > 200_000, "checked {total}");
}
