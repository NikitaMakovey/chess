//! PGN export/import tests: formatting, round trips, real-world style input
//! and error handling.

use chess_core::pgn::{MAX_LINE_LEN, export};
use chess_core::{Game, GameResult, OutcomeReason, PgnError, parse_pgn, parse_pgn_multi};

fn game_from_sans(sans: &[&str]) -> Game {
    let mut g = Game::new();
    for s in sans {
        g.push_san(s).unwrap();
    }
    g
}

fn assert_round_trip(g: &Game) -> String {
    let text = export(g);
    let parsed = parse_pgn(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(export(&parsed), text);
    assert_eq!(parsed.ply_count(), g.ply_count());
    assert_eq!(parsed.position(), g.position());
    for (a, b) in parsed.moves().iter().zip(g.moves()) {
        assert_eq!(a.mv, b.mv);
    }
    for line in text.lines().filter(|l| !l.starts_with('[')) {
        assert!(line.chars().count() <= MAX_LINE_LEN, "long line: {line}");
    }
    text
}

const OPERA: &[&str] = &[
    "e4", "e5", "Nf3", "d6", "d4", "Bg4", "dxe5", "Bxf3", "Qxf3", "dxe5", "Bc4", "Nf6", "Qb3",
    "Qe7", "Nc3", "c6", "Bg5", "b5", "Nxb5", "cxb5", "Bxb5+", "Nbd7", "O-O-O", "Rd8", "Rxd7",
    "Rxd7", "Rd1", "Qe6", "Bxd7+", "Nxd7", "Qb8+", "Nxb8", "Rd8#",
];

#[test]
fn export_simple_game() {
    let mut g = game_from_sans(&["f3", "e5", "g4", "Qh4#"]);
    g.set_tag("Event", "Fool's \"mate\" \\ test").unwrap();
    g.set_tag("Annotator", "chess-core").unwrap();
    let text = export(&g);
    assert_eq!(
        text,
        "[Event \"Fool's \\\"mate\\\" \\\\ test\"]\n\
         [Site \"?\"]\n\
         [Date \"????.??.??\"]\n\
         [Round \"?\"]\n\
         [White \"?\"]\n\
         [Black \"?\"]\n\
         [Result \"0-1\"]\n\
         [Annotator \"chess-core\"]\n\
         \n\
         1. f3 e5 2. g4 Qh4# 0-1\n"
    );
    let back = parse_pgn(&text).unwrap();
    assert_eq!(back.tag("Event"), Some("Fool's \"mate\" \\ test"));
    assert_eq!(back.tag("Annotator"), Some("chess-core"));
    assert_round_trip(&g);
}

#[test]
fn export_empty_and_unfinished() {
    let g = Game::new();
    assert!(export(&g).ends_with("[Result \"*\"]\n\n*\n"));
    assert_round_trip(&g);
    let g = game_from_sans(&["e4"]);
    assert!(export(&g).ends_with("\n1. e4 *\n"));
    assert_round_trip(&g);
}

#[test]
fn export_from_fen_with_black_to_move() {
    let mut g = Game::from_fen("4k3/8/8/8/8/8/4P3/4K3 b - - 3 12").unwrap();
    g.push_san("Kd7").unwrap();
    g.push_san("e4").unwrap();
    g.push_san("Ke6").unwrap();
    let text = export(&g);
    assert!(text.contains("[SetUp \"1\"]\n[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 3 12\"]\n"));
    assert!(text.ends_with("\n12... Kd7 13. e4 Ke6 *\n"), "{text}");
    let back = assert_round_trip(&g);
    assert_eq!(back, text);
    let parsed = parse_pgn(&text).unwrap();
    assert_eq!(parsed.start_position(), g.start_position());
    // SetUp/FEN are derived, not stored as ordinary tags.
    assert!(parsed.tag("FEN").is_none());
}

#[test]
fn comments_round_trip_and_wrapping() {
    let mut g = game_from_sans(OPERA);
    g.set_game_comment(Some("Paris Opera, 1858.".into()));
    g.set_comment(0, Some("Best by test.".into())).unwrap();
    g.set_comment(
        5,
        Some(
            "The engine thinks: this pin is annoying,\n  but {braces} are stripped and the \
             explanation is long enough that it must be wrapped across several lines of \
             the movetext without exceeding eighty columns."
                .into(),
        ),
    )
    .unwrap();
    g.set_comment(6, Some("   ".into())).unwrap(); // empty -> omitted
    g.set_comment(32, Some("Mate.".into())).unwrap();
    g.set_tag("White", "Paul Morphy").unwrap();
    g.set_tag("Black", "Duke Karl / Count Isouard").unwrap();
    let text = assert_round_trip(&g);
    assert!(text.contains("\n\n{Paris Opera, 1858.} 1. e4 {Best by test.} 1... e5 2. Nf3"));
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("3. d4 Bg4 {The engine thinks: this pin is annoying, but {braces are"));
    assert!(!flat.contains("braces}"));
    assert!(flat.contains("columns.} 4. dxe5"), "{text}");
    assert!(flat.ends_with("17. Rd8# {Mate.} 1-0"), "{text}");
    assert!(text.ends_with("1-0\n"));
    let parsed = parse_pgn(&text).unwrap();
    assert_eq!(parsed.game_comment(), Some("Paris Opera, 1858."));
    assert_eq!(parsed.comment(0), Some("Best by test."));
    assert_eq!(parsed.comment(6), None);
    assert_eq!(parsed.outcome().unwrap().reason, OutcomeReason::Checkmate);
    assert_eq!(parsed.tag("Result"), Some("1-0"));
}

#[test]
fn long_comment_word() {
    let mut g = game_from_sans(&["e4"]);
    let long = "x".repeat(100);
    g.set_comment(0, Some(format!("see {long} here"))).unwrap();
    let text = export(&g);
    let parsed = parse_pgn(&text).unwrap();
    assert_eq!(export(&parsed), text);
    assert_eq!(parsed.comment(0), Some(format!("see {long} here").as_str()));
}

const REAL_WORLD: &str = "\u{feff}% exported by some tool\r\n\
[Event \"Casual \\\"Opera\\\" game\"]\r\n\
[Site \"Paris FRA\"]\r\n\
[Date \"1858.??.??\"]\r\n\
[Round \"?\"]\r\n\
[White \"Paul Morphy\"]\r\n\
[Black \"Duke Karl / Count Isouard\"]\r\n\
[Result \"1-0\"]\r\n\
[ECO \"C41\"]\r\n\
\r\n\
{A famous game.} 1.e4 e5 2.Nf3 d6 {This is the Philidor Defence.} 3.d4 Bg4?! $6\r\n\
(3...exd4 4.Nxd4 (4.Qxd4 {also fine} Nc6) Nf6) 4.dxe5 Bxf3 5.Qxf3 dxe5 ; rest of line comment (with parens\r\n\
6.Bc4 Nf6 7.Qb3! Qe7 8.Nc3 c6 9.Bg5 b5?\r\n\
% an escaped line in the middle 1. e4\r\n\
10.Nxb5! cxb5 11.Bxb5+ Nbd7 12.O-O-O Rd8 13.Rxd7! Rxd7 14.Rd1 Qe6\r\n\
15.Bxd7+ Nxd7 16.Qb8+!! Nxb8 17.Rd8# {A multi-line\r\n\
   final comment} 1-0\r\n";

#[test]
fn real_world_pgn() {
    let g = parse_pgn(REAL_WORLD).unwrap();
    assert_eq!(g.tag("Event"), Some("Casual \"Opera\" game"));
    assert_eq!(g.tag("ECO"), Some("C41"));
    assert_eq!(g.ply_count(), 33);
    assert_eq!(g.game_comment(), Some("A famous game."));
    assert_eq!(g.comment(3), Some("This is the Philidor Defence."));
    assert_eq!(g.comment(32), Some("A multi-line final comment"));
    assert_eq!(g.comment(5), None); // the variation comment is skipped
    let out = g.outcome().unwrap();
    assert_eq!(out.result, GameResult::WhiteWins);
    assert_eq!(out.reason, OutcomeReason::Checkmate);
    assert_eq!(parse_pgn(&export(&g)).unwrap(), g);
    assert_round_trip(&g);
}

#[test]
fn move_number_styles_and_results() {
    for (text, plies, result) in [
        ("1. e4 e5 2. Nf3 *", 3, "*"),
        ("1.e4 1...e5 2.Nf3 2...Nc6 1/2-1/2", 4, "1/2-1/2"),
        ("1. e4 1... e5 0-1", 2, "0-1"),
        ("e4 e5 Nf3", 3, "*"), // no numbers, no result
        ("1.e4e5", 0, ""),     // glued moves are one (invalid) token
    ] {
        match parse_pgn(text) {
            Ok(g) => {
                assert_eq!(g.ply_count(), plies, "{text}");
                assert_eq!(g.result_token(), result, "{text}");
            }
            Err(e) => assert_eq!(plies, 0, "{text}: {e}"),
        }
    }
    let g = parse_pgn("[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 0 12\"]\n12... Kd7 13. e4 *").unwrap();
    assert_eq!(g.ply_count(), 2);
}

#[test]
fn multiple_games() {
    let text = format!(
        "{}\n{}\n[Event \"broken\"]\n\n1. e4 Nf6?? 2. Ke3 *\n\n[Event \"last\"]\n1. d4 d5 *\n\n",
        export(&game_from_sans(&["e4", "e5"])),
        export(&game_from_sans(OPERA)),
    );
    let games = parse_pgn_multi(&text);
    assert_eq!(games.len(), 4);
    assert_eq!(games[0].as_ref().unwrap().ply_count(), 2);
    assert_eq!(games[1].as_ref().unwrap().ply_count(), 33);
    assert_eq!(
        games[2].as_ref().unwrap_err().to_string(),
        "illegal move 'Ke3' at ply 3 (line 25)"
    );
    let last = games[3].as_ref().unwrap();
    assert_eq!(last.tag("Event"), Some("last"));
    assert_eq!(last.ply_count(), 2);

    // Games separated only by the result token, no tags.
    let games = parse_pgn_multi("1. e4 e5 1-0 1. d4 0-1");
    assert_eq!(games.len(), 2);
    assert_eq!(games[1].as_ref().unwrap().result_token(), "0-1");

    assert!(parse_pgn_multi("").is_empty());
    assert!(parse_pgn_multi("\u{feff}  \r\n; only a comment\n{and another}\n").is_empty());
    assert_eq!(parse_pgn(""), Err(PgnError::NoGame));
}

#[test]
fn moves_after_automatic_draw_are_replayed() {
    // Players repeated three times without claiming and played on.
    let text = "1. Nf3 Nf6 2. Ng1 Ng8 3. Nf3 Nf6 4. Ng1 Ng8 5. e4 *";
    let g = parse_pgn(text).unwrap();
    assert_eq!(g.ply_count(), 9);
    assert_eq!(g.outcome(), None);
}

#[test]
fn errors() {
    let cases: &[(&str, &str)] = &[
        ("1. e4 e5 2. Nf6 *", "illegal move 'Nf6' at ply 3 (line 1)"),
        (
            "[Event \"x\"]\n\n1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Nf6 *",
            "illegal move 'Nf6' at ply 7 (line 3)",
        ),
        (
            "[FEN \"4k3/8/8/8/8/8/8/1N2KN2 w - - 0 1\"]\n1. Nd2 *",
            "ambiguous move 'Nd2' at ply 1 (line 2)",
        ),
        (
            "1. e4 {never closed",
            "unterminated comment starting at line 1",
        ),
        (
            "1. e4 (1. d4 d5\n2. c4 *",
            "unterminated variation starting at line 1",
        ),
        ("1. e4 ) e5 *", "unmatched ')' at line 1"),
        ("[Event \"open\n1. e4 *", "unterminated string at line 1"),
        ("[Event \"x\"\n1. e4 *", "malformed tag at line 1"),
        ("[Event]\n1. e4 *", "malformed tag at line 1"),
        (
            "[FEN \"garbage\"]\n1. e4 *",
            "invalid FEN tag 'garbage': FEN has 1 fields, expected 4 or 6",
        ),
        ("1. e4 @ e5 *", "unexpected token '@' at line 1"),
        ("hello world", "invalid move 'hello' at ply 1 (line 1)"),
    ];
    for (text, msg) in cases {
        match parse_pgn(text) {
            Ok(g) => panic!("{text:?} parsed: {}", export(&g)),
            Err(e) => assert_eq!(e.to_string(), *msg, "{text:?}"),
        }
    }
    assert!(matches!(
        parse_pgn("1. e4 e5 2. Nf6 *"),
        Err(PgnError::IllegalMove { ply: 3, .. })
    ));
}

#[test]
fn garbage_never_panics() {
    let pieces = [
        "[",
        "]",
        "\"",
        "\\",
        "{",
        "}",
        "(",
        ")",
        ";",
        "%",
        "\n",
        "\r\n",
        " ",
        "1.",
        "...",
        "e4",
        "e5",
        "Nf3",
        "O-O",
        "1-0",
        "*",
        "$1",
        "!?",
        "[Event \"x\"]",
        "é",
        "\u{feff}",
        "1/2-1/2",
        "Qh4#",
        "0-1",
        "Event",
        "\"y\"",
    ];
    let mut state = 0xdead_beef_cafe_f00d_u64;
    for _ in 0..5_000 {
        let mut s = String::new();
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let n = (state % 40) as usize;
        let mut x = state;
        for _ in 0..n {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            s.push_str(pieces[((x >> 33) % pieces.len() as u64) as usize]);
        }
        let _ = parse_pgn_multi(&s);
        if let Ok(g) = parse_pgn(&s) {
            let text = export(&g);
            let again = parse_pgn(&text).unwrap_or_else(|e| panic!("{e}: {s:?}\n{text}"));
            assert_eq!(export(&again), text, "input {s:?}");
        }
    }
    let huge = "1. e4 e5 ".repeat(20_000);
    assert!(parse_pgn(&huge).is_err()); // e4 again is illegal at ply 3
    let deep = "(".repeat(100_000);
    assert!(parse_pgn(&deep).is_err());
}
