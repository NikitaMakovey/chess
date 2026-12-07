//! Adversarial input robustness: every string-accepting API is fed garbage,
//! truncations, multibyte insertions, huge inputs and a deterministic
//! mutation fuzzer. Nothing may panic, and every `Ok` result must be
//! internally consistent (re-export parses again to the same thing).

use std::panic::{AssertUnwindSafe, catch_unwind};

use chess_core::{
    FenError, Game, MAX_MOVES, Position, parse_pgn, parse_pgn_multi, parse_san, parse_uci, perft,
};

const FENS: &[&str] = &[
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
    "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1",
];

const PGNS: &[&str] = &[
    "[Event \"Paris\"]\n[Site \"?\"]\n[Result \"1-0\"]\n\n1. e4 e5 2. Nf3 d6 {Philidor} 3. d4 Bg4 \
     (3... exd4 4. Nxd4) 4. dxe5 Bxf3 5. Qxf3 dxe5 6. Bc4 Nf6 7. Qb3 Qe7 $1 8. Nc3 c6 9. Bg5 b5 \
     10. Nxb5 cxb5 11. Bxb5+ Nbd7 12. O-O-O Rd8 13. Rxd7 Rxd7 14. Rd1 Qe6 15. Bxd7+ Nxd7 \
     16. Qb8+ Nxb8 17. Rd8# 1-0\n",
    "[FEN \"4k3/8/8/8/8/8/4P3/4K3 w - - 0 1\"]\n[SetUp \"1\"]\n\n1. e4 Kd7 2. e5 ; rest\n Ke6 *\n",
    "1. f3 e5 2. g4 Qh4# 0-1\n\n[Event \"two\"]\n\n1. d4 d5 1/2-1/2\n",
];

/// Deterministic xorshift64* PRNG.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const ALPHABET: &str =
    "pnbrqkPNBRQK0123456789/ -waehx=+#.(){}[]\"\\;%$!?*\n\r\t\0é♔\u{feff}\u{a0}\u{10ffff}Oo";

fn mutate(rng: &mut Rng, src: &str) -> String {
    let alphabet: Vec<char> = ALPHABET.chars().collect();
    let mut chars: Vec<char> = src.chars().collect();
    for _ in 0..=rng.below(4) {
        let c = alphabet[rng.below(alphabet.len())];
        let i = rng.below(chars.len() + 1);
        match rng.below(4) {
            0 if i < chars.len() => chars[i] = c,
            1 if i < chars.len() => {
                chars.remove(i);
            }
            2 => chars.insert(i, c),
            _ if !chars.is_empty() => {
                let j = rng.below(chars.len());
                chars.truncate(j.max(1));
            }
            _ => chars.insert(i, c),
        }
    }
    chars.into_iter().collect()
}

/// Checks everything that can be checked about a parsed position.
fn check_position(pos: &Position, label: &str) {
    assert!(pos.is_consistent(), "inconsistent: {label}");
    let fen = pos.to_fen();
    let again = Position::from_fen(&fen).unwrap_or_else(|e| panic!("{fen} ({label}): {e}"));
    assert_eq!(again, *pos, "FEN round trip: {label}");
    let moves = pos.legal_moves();
    assert!(
        moves.len() < MAX_MOVES,
        "move list may be truncated: {label}"
    );
    for &m in &moves {
        let next = pos.with_move(m);
        assert!(next.is_consistent(), "{label} after {m}");
        let san = pos.to_san(m);
        assert_eq!(pos.parse_san(&san), Ok(m), "{label}: {san}");
        assert_eq!(pos.parse_uci(&m.to_uci()), Ok(m), "{label}");
    }
    let _ = perft(pos, 2);
    let _ = pos.is_checkmate();
    let _ = pos.is_stalemate();
    let _ = pos.is_insufficient_material();
}

fn exercise_fen(s: &str) {
    if let Ok(pos) = Position::from_fen(s) {
        check_position(&pos, s);
    }
    let _ = Game::from_fen(s);
}

fn exercise_move_text(s: &str) {
    let start = Position::startpos();
    let _ = parse_uci(&start, s);
    let _ = parse_san(&start, s);
    let mut g = Game::new();
    let _ = g.push_san(s);
    let _ = g.push_uci(s);
    let _ = g.set_tag(s, s);
    let _ = g.to_pgn();
}

fn check_game(g: &Game, label: &str) {
    let text = g.to_pgn();
    let back = parse_pgn(&text).unwrap_or_else(|e| panic!("{label}: {e}\n{text}"));
    assert_eq!(back.to_pgn(), text, "PGN round trip: {label}");
    assert_eq!(back.position(), g.position(), "{label}");
    assert!(g.position().is_consistent(), "{label}");
    let _ = g.outcome();
}

fn exercise_pgn(s: &str) {
    if let Ok(g) = parse_pgn(s) {
        check_game(&g, s);
    }
    for g in parse_pgn_multi(s).into_iter().flatten() {
        check_game(&g, s);
    }
}

/// Runs `f(input)`; on panic, re-panics naming the input.
fn guard(input: &str, f: fn(&str)) {
    if catch_unwind(AssertUnwindSafe(|| f(input))).is_err() {
        let shown: String = input.chars().take(300).collect();
        panic!("panicked on input {shown:?} (len {})", input.len());
    }
}

fn all(input: &str) {
    guard(input, exercise_fen);
    guard(input, exercise_move_text);
    guard(input, exercise_pgn);
}

#[test]
fn garbage_strings() {
    let long_digits = "9".repeat(1000);
    let fixed = [
        "",
        " ",
        "\t\n\r ",
        "\0",
        "\0\0\0\0",
        "\u{feff}",
        "\u{feff}\u{feff}1. e4",
        "é",
        "♔♕♖♗♘♙",
        "e2e4\0",
        "e2\u{0301}e4",
        "e7e8é",
        "O-O-O-O",
        "0-0-0+#!?",
        "e.p.",
        "ep",
        "Pe4ep",
        "=Q",
        "e8=",
        "(Q)",
        "e8(Q)",
        "e8/",
        "x",
        "--",
        "Nxx",
        "K",
        "P",
        "a",
        "a1a1a1a1",
        "[",
        "]",
        "[[[[",
        "[Event",
        "[Event \"",
        "[Event \"x\\",
        "[Event \"x\"",
        "[FEN \"garbage\"]",
        "[FEN \"\"]\n1. e4",
        "{",
        "{{{{",
        "}",
        "(",
        ")",
        ")(",
        "1.",
        "1...",
        "...",
        "$",
        "$99999999999999999999999",
        "!!!!!????",
        "%",
        ";",
        "*",
        "1-0 1-0 1-0",
        "1/2",
        "8/8/8/8/8/8/8/8 w - - 0 1",
        "9/8/8/8/8/8/8/8 w - - 0 1",
        "0k7/8/8/8/8/8/8/K7 w - - 0 1",
        "k8/8/8/8/8/8/8/K7 w - - 0 1",
        "k7/8/8/8/8/8/8/K7 w - - 99999999999 1",
        "k7/8/8/8/8/8/8/K7 w - - 0 99999999999",
        "k7/8/8/8/8/8/8/K7 w - - -1 1",
        "k7/8/8/8/8/8/8/K7 w - - 0 -1",
        "k7/8/8/8/8/8/8/K7 w - - +1 +1",
        "k7/8/8/8/8/8/8/K7 w - - 65535 65535",
        "k7/8/8/8/8/8/8/K7 w - - 65536 65536",
        "k7/8/8/8/8/8/8/K7 w - - 00000 00000",
        "k7/8/8/8/8/8/8/K7 w - - 0",
        "k7/8/8/8/8/8/8/K7 w - - 0 1 extra",
        "k7/8/8/8/8/8/8/K7\u{a0}w - -",
        "k7/8/8/8/8/8/8/K7 w ＫＱ -",
        "k7/8/8/8/8/8/8/K7 w KQkqKQkq -",
        "k7/8/8/8/8/8/8/K7 w KK -",
        "k7/8/8/8/8/8/8/K7 w - e9",
        "k7/8/8/8/8/8/8/K7 w - é6",
        "k7/8/8/8/8/8/8/K7 w - e",
        "k7/8/8/8/8/8/8/K7 w - e66",
        "k7/8/8/8/8/8/8/K7 W - -",
        "k7/8/8/8/8/8/8/K7 white - -",
        "k7/8/8/8/8/8/8/K7/ w - -",
        "k7/8/8/8/8/8/K7 w - -",
        "k7/8/8/8/8/8/8/8/K7 w - -",
        "k7/8/8/8/8/8/8/K6é w - -",
        "k7/8/8/8/8/8/8/K16 w - -",
        "k7/8/8/8/8/8/8/K111111 w - -",
        "k7/8/8/8/8/8/8/K1111111 w - -",
        "k7/8/8/8/8/8/8/K٣4 w - -",
        "kkkkkkkk/8/8/8/8/8/8/KKKKKKKK w - -",
        "////////////// w - -",
        &long_digits,
    ];
    for s in fixed {
        all(s);
    }
}

#[test]
fn truncations_and_multibyte_insertions() {
    let inserts = [
        "é",
        "♔",
        "\0",
        "\u{10ffff}",
        "\u{feff}",
        " ",
        "\n",
        "{",
        "(",
        "\"",
    ];
    for src in FENS.iter().chain(PGNS) {
        for (i, _) in src.char_indices().chain([(src.len(), ' ')]) {
            all(&src[..i]);
            all(&src[i..]);
            for ins in inserts {
                let mut s = String::with_capacity(src.len() + 4);
                s.push_str(&src[..i]);
                s.push_str(ins);
                s.push_str(&src[i..]);
                all(&s);
            }
        }
    }
}

#[test]
fn huge_inputs() {
    let mb = 1 << 20;
    for s in [
        "a".repeat(mb),
        "é".repeat(mb / 2),
        "\0".repeat(mb),
        "(".repeat(100_000),
        ")".repeat(100_000),
        format!("{}{}", "(".repeat(100_000), ")".repeat(100_000)),
        format!("1. e4 {} e5 *", "(".repeat(100_000) + &")".repeat(100_000)),
        format!("{{{}", "x".repeat(mb)),
        format!("[Event \"{}", "x".repeat(mb)),
        format!("[Event \"{}\"]\n\n*", "x".repeat(mb)),
        "[".repeat(mb),
        "{".repeat(mb),
        "1. ".repeat(mb / 3),
        "$1 ".repeat(mb / 3),
        "Nf3 Nf6 Ng1 Ng8 ".repeat(5000),
        "1-0 ".repeat(100_000),
        format!("{} w - -", "8/".repeat(100_000)),
        format!("k7/8/8/8/8/8/8/K7 w - - {} 1", "9".repeat(mb)),
    ] {
        all(&s);
    }
}

#[test]
fn mutation_fuzzer_fen() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for i in 0..40_000 {
        let src = FENS[i % FENS.len()];
        let s = mutate(&mut rng, src);
        guard(&s, exercise_fen);
        if i % 4 == 0 {
            guard(&s, exercise_move_text);
        }
    }
}

#[test]
fn mutation_fuzzer_pgn() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    for i in 0..20_000 {
        let src = PGNS[i % PGNS.len()];
        let s = mutate(&mut rng, src);
        guard(&s, exercise_pgn);
    }
}

#[test]
fn random_playouts_from_every_accepted_fen_mutation() {
    // Random games from (possibly odd) accepted positions: make/unmake,
    // Game bookkeeping and PGN export must hold up.
    let mut rng = Rng(42);
    let mut accepted = 0;
    for i in 0..20_000 {
        let s = mutate(&mut rng, FENS[i % FENS.len()]);
        let Ok(pos) = Position::from_fen(&s) else {
            continue;
        };
        accepted += 1;
        let mut g = Game::from_position(pos);
        for _ in 0..60 {
            let moves = g.position().legal_moves();
            if moves.is_empty() || g.outcome().is_some() {
                break;
            }
            let m = moves[rng.below(moves.len())];
            g.push(m).unwrap();
        }
        assert!(g.position().is_consistent(), "{s}");
        check_game(&g, &s);
        while g.pop().is_some() {}
        assert_eq!(*g.position(), pos, "{s}");
    }
    eprintln!("accepted {accepted}");
    assert!(accepted > 100, "fuzzer produced too few valid FENs");
}

#[test]
fn semantic_validation() {
    let rejected: &[(&str, FenError)] = &[
        // Side not to move in check.
        ("4k3/8/8/8/8/8/8/4K2r b - - 0 1", FenError::OpponentInCheck),
        // Two white kings.
        (
            "4k3/8/8/8/8/8/8/3KK3 w - - 0 1",
            FenError::TooManyKings(chess_core::Color::White),
        ),
        // Pawn on back rank.
        (
            "4k3/8/8/8/8/8/8/P3K3 w - - 0 1",
            FenError::PawnOnBackRank(chess_core::Square::A1),
        ),
        (
            "P3k3/8/8/8/8/8/8/4K3 w - - 0 1",
            FenError::PawnOnBackRank(chess_core::Square::A8),
        ),
        // Ten queens.
        (
            "QQQQQQQQ/QQ6/8/8/8/8/8/k3K3 w - - 0 1",
            FenError::TooManyPieces(chess_core::Color::White),
        ),
    ];
    for (fen, e) in rejected {
        assert_eq!(Position::from_fen(fen).as_ref().err(), Some(e), "{fen}");
    }
    // Nine queens (8 promotions) is reachable and accepted.
    let nine = Position::from_fen("QQQQQQQQ/Q7/8/8/8/8/8/k3K3 b - - 0 1");
    assert!(matches!(nine, Err(FenError::OpponentInCheck)) || nine.is_ok());
    let nine = Position::from_fen("1QQQQQQQ/Q7/Q7/8/8/8/7p/4K2k w - - 0 1").unwrap();
    check_position(&nine, "nine queens");

    // Castling rights without rook / king are dropped, not kept.
    let p = Position::from_fen("4k3/8/8/8/8/8/8/4K3 w KQkq - 0 1").unwrap();
    assert!(p.castling_rights().is_empty());
    check_position(&p, "rights without rooks");

    // Side to move in (impossible) triple check: must not break movegen.
    let p = Position::from_fen("4k3/8/8/8/1b6/5n2/8/r3K3 w - - 0 1").unwrap();
    assert_eq!(p.checkers().count(), 3);
    check_position(&p, "triple check");

    // Maximum-mobility position: no MoveList truncation.
    let p = Position::from_fen(FENS[6]).unwrap();
    assert_eq!(p.legal_moves().len(), 218);
}

#[test]
fn counter_saturation() {
    // Full-move number and half-move clock at u16::MAX: playing moves and
    // null moves must not overflow (debug builds would panic).
    let mut g = Game::from_fen("4k3/8/8/8/8/8/8/R3K3 b - - 65535 65535").unwrap();
    // 65535 >= 150 half-moves: the game is already over by the 75-move rule.
    assert!(g.outcome().is_some());
    assert!(g.push_san("Kd7").is_err());
    let mut pos = *g.position();
    for _ in 0..8 {
        let m = pos.legal_moves()[0];
        pos.make_move(m);
        assert!(pos.is_consistent());
    }
    assert_eq!(pos.fullmove_number(), 65535);
    assert_eq!(pos.halfmove_clock(), 65535);
    let u = pos.make_null_move();
    pos.unmake_null_move(u);
    check_position(&pos, "saturated counters");
    let _ = g.to_pgn();
    check_game(&g, "saturated counters");

    // PGN import replays past automatic draws with saturated counters.
    let text = "[FEN \"4k3/8/8/8/8/8/8/R3K3 w - - 65534 65535\"]\n\n\
                1. Ra2 Kd7 2. Ra1 Ke8 3. Ra2 Kd7 *\n";
    let g = parse_pgn(text).unwrap();
    assert_eq!(g.position().fullmove_number(), 65535);
    check_game(&g, "pgn saturated");

    // Shuffling ends the game by repetition; further pushes are refused.
    let mut g = Game::new();
    for s in ["Nf3", "Nf6", "Ng1", "Ng8"].repeat(3) {
        if g.push_san(s).is_err() {
            break;
        }
    }
    assert!(g.outcome().is_some());
    assert!(g.push_san("Nf3").is_err());
}

#[test]
fn null_bytes_and_controls_in_tags_and_comments() {
    let text =
        "[Event \"a\0b\u{7}c\"]\n[White \"\u{202e}evil\"]\n\n{\0 game \u{1b}[31m} 1. e4 {x\0y} *\n";
    let g = parse_pgn(text).unwrap();
    check_game(&g, "controls");
    let mut g = Game::new();
    g.push_uci("e2e4").unwrap();
    g.set_comment(0, Some("}{}{ \0 ( ) ; %\n%".into())).unwrap();
    g.set_game_comment(Some("{ nested { } }".into()));
    g.set_tag("Event", "\"]\n[FEN \"8/8/8/8/8/8/8/8 w - - 0 1\"]")
        .unwrap();
    check_game(&g, "hostile comment/tag");
}

#[test]
fn random_move_text_against_tricky_positions() {
    // Positions with promotions, en passant, castling and pins.
    let positions: Vec<Position> = FENS
        .iter()
        .chain(&[
            "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N b - - 0 1",
            "8/8/8/2k5/3Pp3/8/8/4K3 b - d3 0 1",
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
        ])
        .map(|f| Position::from_fen(f).unwrap())
        .collect();
    let alphabet: Vec<char> = "abcdefgh12345678NBRQKPx=+#-:/()!?Oo0e.p qnbrk"
        .chars()
        .collect();
    let mut rng = Rng(7);
    for _ in 0..200_000 {
        let len = 1 + rng.below(8);
        let s: String = (0..len)
            .map(|_| alphabet[rng.below(alphabet.len())])
            .collect();
        let pos = &positions[rng.below(positions.len())];
        let ok = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(m) = parse_san(pos, &s) {
                assert!(pos.is_legal(m), "{s}");
            }
            if let Ok(m) = parse_uci(pos, &s) {
                assert!(pos.is_legal(m), "{s}");
            }
        }));
        assert!(ok.is_ok(), "panicked on {s:?} in {}", pos.to_fen());
    }
}
