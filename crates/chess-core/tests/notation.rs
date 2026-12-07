//! Adversarial tests: SAN/UCI/PGN notation and Game semantics.

use chess_core::pgn::{MAX_LINE_LEN, export};
use chess_core::{
    Game, GameError, GameResult, Move, Outcome, OutcomeReason, Position, parse_pgn, parse_pgn_multi,
};

fn pos(fen: &str) -> Position {
    Position::from_fen(fen).unwrap()
}

fn san(fen: &str, uci: &str) -> String {
    let p = pos(fen);
    let m = p.parse_uci(uci).unwrap();
    p.to_san(m)
}

fn play(g: &mut Game, sans: &[&str]) {
    for s in sans {
        g.push_san(s)
            .unwrap_or_else(|e| panic!("{s}: {e} in {:?}", g.position()));
    }
}

// ------------------------------------------------------------------ SAN

#[test]
fn san_disambiguation_per_pgn_spec() {
    // Three queens (h4, e4, h1) all reach e1: h4 along the diagonal, e4
    // along the file, h1 along the rank.
    let fen = "8/8/k7/8/4Q2Q/8/8/K6Q w - - 0 1";
    // h4 shares file with h1 and rank with e4 -> full square.
    assert_eq!(san(fen, "h4e1"), "Qh4e1");
    // e4 is the only queen on the e-file -> file letter.
    assert_eq!(san(fen, "e4e1"), "Qee1");
    // h1 shares the h-file with h4 but not the rank -> rank digit.
    assert_eq!(san(fen, "h1e1"), "Q1e1");

    // Rooks on the same rank -> file; on the same file -> rank.
    assert_eq!(san("7k/8/8/8/8/8/8/R4RK1 w - - 0 1", "a1d1"), "Rad1");
    assert_eq!(san("7k/R7/8/8/8/8/8/R5K1 w - - 0 1", "a1a4"), "R1a4");

    // Knights: file preferred even when ranks also differ.
    assert_eq!(san("k7/8/8/8/8/8/8/KN3N2 w - - 0 1", "b1d2"), "Nbd2");

    // A pinned knight does not cause disambiguation.
    // Knights c3 and g1 both reach e2, but c3 is pinned by Ba5.
    let pinned = "4k3/8/8/b7/8/2N5/8/4K1N1 w - - 0 1";
    assert_eq!(san(pinned, "g1e2"), "Ne2");
    assert!(pos(pinned).parse_uci("c3e2").is_err());
}

#[test]
fn san_pawns_promotions_castling_and_suffixes() {
    // Pawn captures always include the file.
    assert_eq!(
        san(
            "rnbqkbnr/ppp1pppp/8/3p4/4P3/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 2",
            "e4d5"
        ),
        "exd5"
    );
    // En passant.
    assert_eq!(
        san(
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
            "e5f6"
        ),
        "exf6"
    );
    // Promotion with capture and check, and underpromotion.
    assert_eq!(san("3r3k/4P3/8/8/8/8/8/K7 w - - 0 1", "e7d8q"), "exd8=Q+");
    assert_eq!(san("3r3k/4P3/8/8/8/8/8/K7 w - - 0 1", "e7d8n"), "exd8=N");
    // Promotion with mate.
    assert_eq!(san("k7/2P5/1K6/8/8/8/8/8 w - - 0 1", "c7c8q"), "c8=Q#");
    // Castling with check (rook gives check on f-file).
    assert_eq!(san("5k2/8/8/8/8/8/8/4K2R w K - 0 1", "e1g1"), "O-O+");
    assert_eq!(san("8/8/8/8/8/7k/8/R3K3 w Q - 0 1", "e1c1"), "O-O-O");
    // Mate suffix computed after the move.
    assert_eq!(san("k7/2K5/8/8/8/8/8/1R6 w - - 0 1", "b1a1"), "Ra1#");
}

// ------------------------------------------------------------------ PGN export

#[test]
fn export_tags_order_escaping_and_setup() {
    let mut g = Game::from_fen("4k3/8/8/8/8/8/4P3/4K3 b - - 3 40").unwrap();
    g.set_tag("Annotator", "Bob").unwrap();
    g.set_tag("White", "O\"Brien \\ Jr\n").unwrap();
    g.set_tag("Event", "Test").unwrap();
    play(&mut g, &["Kd7", "e4"]);
    g.set_comment(0, Some("a}b {c} ; d".into())).unwrap();
    let text = export(&g);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "[Event \"Test\"]");
    assert_eq!(lines[1], "[Site \"?\"]");
    assert_eq!(lines[2], "[Date \"????.??.??\"]");
    assert_eq!(lines[3], "[Round \"?\"]");
    assert_eq!(lines[4], "[White \"O\\\"Brien \\\\ Jr \"]");
    assert_eq!(lines[5], "[Black \"?\"]");
    assert_eq!(lines[6], "[Result \"*\"]");
    assert_eq!(lines[7], "[SetUp \"1\"]");
    assert_eq!(lines[8], "[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 3 40\"]");
    assert_eq!(lines[9], "[Annotator \"Bob\"]");
    assert_eq!(lines[10], "");
    assert_eq!(lines[11], "40... Kd7 {ab {c ; d} 41. e4 *");
    // Round trip.
    let back = parse_pgn(&text).unwrap();
    assert_eq!(back.tag("White"), Some("O\"Brien \\ Jr "));
    assert_eq!(export(&back), text);
}

#[test]
fn export_line_length_and_tokens_intact() {
    let mut g = Game::new();
    let moves = [
        "e4", "e5", "Nf3", "Nc6", "Bb5", "a6", "Ba4", "Nf6", "O-O", "Be7", "Re1", "b5", "Bb3",
        "d6", "c3", "O-O", "h3", "Nb8", "d4", "Nbd7", "c4", "c6", "cxb5", "axb5", "Nc3", "Bb7",
        "Bg5", "b4", "Nb1", "h6", "Bh4", "c5", "dxe5",
    ];
    play(&mut g, &moves);
    for i in (0..g.ply_count()).step_by(3) {
        g.set_comment(i, Some(format!("comment number {i} with several words")))
            .unwrap();
    }
    let text = export(&g);
    let movetext = text.split("\n\n").nth(1).unwrap();
    for line in movetext.lines() {
        assert!(line.chars().count() <= MAX_LINE_LEN, "{line}");
        assert!(!line.starts_with(' ') && !line.ends_with(' '), "{line:?}");
    }
    let back = parse_pgn(&text).unwrap();
    assert_eq!(back.moves(), g.moves());
    assert_eq!(export(&back), text);
}

#[test]
fn export_result_token_matches_result_tag() {
    let mut g = Game::new();
    play(&mut g, &["f3", "e5", "g4", "Qh4#"]);
    g.set_tag("Result", "1-0").unwrap(); // contradicts the board
    let text = export(&g);
    assert!(text.contains("[Result \"0-1\"]"));
    assert!(text.ends_with(" 0-1\n"));
}

// ------------------------------------------------------------------ PGN import

const MULTI: &str = r#"[Event "Paris"]
[Site "Paris FRA"]
[Date "1858.??.??"]
[Round "?"]
[White "Morphy, Paul"]
[Black "Duke Karl / Count Isouard"]

[Result "1-0"]
[ECO "C41"]

{The Opera Game; famous {sort of [x]} 1. e4 e5 2. Nf3 d6 $1 3. d4 Bg4?! (3...
exd4 4. Nxd4 (4. Qxd4 Nc6 (4... Nf6) 5. Qd1) Nf6) 4. dxe5 Bxf3 5. Qxf3 dxe5
; a rest-of-line comment with { brace
%escape line 1. h4 h5
6. Bc4 Nf6 7. Qb3 Qe7 8. Nc3 c6 9. Bg5 b5 $6 10. Nxb5! cxb5 11. Bxb5+ Nbd7
12. O-O-O Rd8 13. Rxd7 Rxd7 14. Rd1 Qe6 15. Bxd7+ Nxd7 16. Qb8+!! Nxb8 17. Rd8#
{mate} 1-0

[Event "From FEN"]
[SetUp "1"]
[FEN "4k3/8/8/8/8/8/4P3/4K3 b - - 0 30"]
[Result "1/2-1/2"]

30... Kd7 31. e4 Ke6 1/2-1/2

[Event "Result only"]
[White "A"]
[Black "B"]
[Result "0-1"]

0-1

[Event "No result tag"]

1. d4 d5 2. c4 *
"#;

#[test]
fn import_realistic_multi_game_file() {
    let games = parse_pgn_multi(MULTI);
    assert_eq!(games.len(), 4, "{games:?}");
    let opera = games[0].as_ref().unwrap();
    assert_eq!(opera.ply_count(), 33);
    assert_eq!(
        opera.game_comment(),
        Some("The Opera Game; famous {sort of [x]")
    );
    assert_eq!(opera.tag("ECO"), Some("C41"));
    assert_eq!(opera.tag("Black"), Some("Duke Karl / Count Isouard"));
    assert_eq!(
        opera.outcome(),
        Some(Outcome {
            result: GameResult::WhiteWins,
            reason: OutcomeReason::Checkmate
        })
    );
    assert_eq!(opera.comment(32), Some("mate"));
    let text = export(opera);
    assert!(text.contains("O-O-O"));
    assert!(text.contains("Nbd7"));
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("17. Rd8# {mate} 1-0"), "{text}");

    let fen_game = games[1].as_ref().unwrap();
    assert_eq!(fen_game.ply_count(), 3);
    assert_eq!(fen_game.result_token(), "1/2-1/2");
    let t = export(fen_game);
    assert!(t.contains("[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 0 30\"]"));
    assert!(t.contains("30... Kd7 31. e4 Ke6 1/2-1/2"));

    let res_only = games[2].as_ref().unwrap();
    assert_eq!(res_only.ply_count(), 0);
    assert_eq!(res_only.result_token(), "0-1");

    let nores = games[3].as_ref().unwrap();
    assert_eq!(nores.ply_count(), 3);
    assert_eq!(nores.tag("Result"), Some("*"));
}

// ------------------------------------------------------------------ Game semantics

#[test]
fn checkmate_beats_fifty_move_rule() {
    let mut g = Game::from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 99 80").unwrap();
    g.push_san("Ra8#").unwrap();
    assert_eq!(g.position().halfmove_clock(), 100);
    assert_eq!(g.outcome().unwrap().reason, OutcomeReason::Checkmate);
}

#[test]
fn threefold_with_pop_undo() {
    let mut g = Game::new();
    let cycle = ["Nf3", "Nf6", "Ng1", "Ng8"];
    play(&mut g, &cycle);
    play(&mut g, &cycle[..3]);
    assert_eq!(g.repetition_count(), 2);
    play(&mut g, &cycle[3..]);
    assert_eq!(g.repetition_count(), 3);
    assert_eq!(
        g.outcome().unwrap().reason,
        OutcomeReason::ThreefoldRepetition
    );
    assert!(matches!(g.push_san("e4"), Err(GameError::GameOver(_))));
    g.pop().unwrap();
    assert_eq!(g.outcome(), None);
    assert_eq!(g.repetition_count(), 2);
    g.push_san("Ng8").unwrap();
    assert_eq!(g.repetition_count(), 3);
}

#[test]
fn castling_rights_difference_prevents_repetition() {
    // Rooks leave and return: same placement, but the K/k rights are lost,
    // so the start position must not count towards the repetition.
    let mut g = Game::from_fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1").unwrap();
    let cycle = ["Rh2", "Rh7", "Rh1", "Rh8"];
    play(&mut g, &cycle);
    assert_eq!(g.position().to_fen(), "r3k2r/8/8/8/8/8/8/R3K2R w Qq - 4 3");
    assert_eq!(g.repetition_count(), 1);
    play(&mut g, &cycle);
    assert_eq!(g.repetition_count(), 2);
    assert_eq!(g.outcome(), None);
}

/// FIDE 9.2.3: positions are the same if the same *legal* moves are
/// available. An en-passant capture that is pseudo-legal but illegal (the
/// capturing pawn is pinned) must not make the position distinct.
#[test]
fn pinned_en_passant_does_not_break_repetition() {
    // Black: Ka4, pe4, Nb8. White: Kg1, Rh4, Pd2, Nf1.
    let mut g = Game::from_fen("1n6/8/8/8/k3p2R/8/3P4/5NK1 w - - 0 1").unwrap();
    g.push_san("d4").unwrap();
    // exd3 would expose the king on a4 to the rook on h4.
    assert!(g.position().parse_san("exd3").is_err());
    let legal_after_push: Vec<Move> = g.position().legal_moves().iter().copied().collect();
    play(&mut g, &["Nc6", "Nd2", "Nb8", "Nf1"]);
    let mut legal_now: Vec<Move> = g.position().legal_moves().iter().copied().collect();
    let mut a = legal_after_push.clone();
    a.sort_by_key(|m| m.to_raw());
    legal_now.sort_by_key(|m| m.to_raw());
    assert_eq!(a, legal_now, "same legal moves -> same position");
    play(&mut g, &["Nc6", "Nd2", "Nb8", "Nf1"]);
    // Third occurrence of the position after 1. d4.
    assert_eq!(g.repetition_count(), 3, "{:?}", g.hash_history());
}

#[test]
fn legal_en_passant_difference_prevents_repetition() {
    let mut g = Game::from_fen("1n2k3/8/8/8/4p3/8/3P4/4K1N1 w - - 0 1").unwrap();
    g.push_san("d4").unwrap();
    assert!(g.position().parse_san("exd3").is_ok());
    play(&mut g, &["Nc6", "Nf3", "Nb8", "Ng1"]);
    play(&mut g, &["Nc6", "Nf3", "Nb8", "Ng1"]);
    assert_eq!(g.repetition_count(), 2);
}

#[test]
fn insufficient_material_edge_cases() {
    let cases = [
        ("4kb2/8/8/8/8/8/8/3BK3 w - - 0 1", false), // KB v KB opposite colors
        ("4k3/8/8/8/8/8/8/3NKN2 w - - 0 1", false), // KNN v K
        ("4kb2/8/8/8/8/8/8/2B1K3 w - - 0 1", true), // KB v KB same color
    ];
    for (fen, insufficient) in cases {
        let g = Game::from_fen(fen).unwrap();
        assert_eq!(g.outcome().is_some(), insufficient, "{fen}");
    }
}

#[test]
fn stalemate_outcome() {
    let mut g = Game::from_fen("7k/8/8/6K1/8/8/8/5Q2 w - - 0 1").unwrap();
    g.push_san("Qf7").unwrap();
    assert_eq!(g.outcome().unwrap().reason, OutcomeReason::Stalemate);
    assert_eq!(g.result_token(), "1/2-1/2");
}

#[test]
fn position_at_comment_bounds_and_illegal_push() {
    let mut g = Game::new();
    play(&mut g, &["e4", "c5", "Nf3"]);
    for i in 0..=3 {
        let p = g.position_at(i).unwrap();
        assert_eq!(p.hash(), g.hash_history()[i]);
    }
    assert_eq!(g.position_at(3).as_ref(), Some(g.position()));
    assert!(g.position_at(4).is_none());
    assert_eq!(
        g.set_comment(3, Some("x".into())),
        Err(GameError::NoSuchPly(3))
    );
    assert!(g.set_comment(2, Some("x".into())).is_ok());

    let before = g.clone();
    // A move legal in another position but not here.
    let other = Position::startpos().parse_uci("e2e4").unwrap();
    assert!(matches!(g.push(other), Err(GameError::IllegalMove(_))));
    assert!(g.push(Move::NULL).is_err());
    assert!(g.push_san("Ke2").is_err());
    assert!(g.push_uci("e1e3").is_err());
    assert_eq!(g, before);
}

/// The PGN importer deliberately replays games past an unclaimed draw, so
/// export must keep the recorded result (here a resignation after the
/// 50-move mark) instead of rewriting it to 1/2-1/2. Mandatory outcomes and
/// games without a recorded result still use the rules.
#[test]
fn imported_result_survives_unclaimed_fifty_move_rule() {
    let text = "[Result \"1-0\"]\n[SetUp \"1\"]\n\
                [FEN \"6k1/5ppp/8/8/8/8/8/R5K1 w - - 99 80\"]\n\n80. Rb1 1-0\n";
    let g = parse_pgn(text).unwrap();
    assert_eq!(g.tag("Result"), Some("1-0"));
    assert!(export(&g).contains("[Result \"1-0\"]"), "{}", export(&g));
    assert!(export(&g).trim_end().ends_with("1-0"), "{}", export(&g));

    // Without a recorded result the (automatic) 50-move draw is reported.
    let mut live = Game::from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 99 80").unwrap();
    live.push_san("Rb1").unwrap();
    assert_eq!(live.result_token(), "1/2-1/2");

    // A mandatory outcome (checkmate) overrides a contradicting tag.
    let mated = "[Result \"0-1\"]\n[SetUp \"1\"]\n\
                 [FEN \"6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1\"]\n\n1. Ra8# 0-1\n";
    let g = parse_pgn(mated).unwrap();
    assert_eq!(g.result_token(), "1-0");
}
