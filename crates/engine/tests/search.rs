//! Search behaviour: tactics, mates, draws, determinism.

use chess_core::{Color, Game, Move, PieceKind, Position};
use engine::{AlphaBeta, Engine, Limits, MATE, Thought};

/// Exact search score of `mv` in `pos` at `depth`: its candidate entry when
/// every root move is listed as a candidate.
fn move_score(pos: &Position, history: &[u64], mv: Move, depth: u8) -> i32 {
    let mut e = AlphaBeta::new().with_candidate_count(usize::MAX);
    e.set_history(history);
    let t = e.think(pos, Limits::depth(depth), &mut |_| {});
    t.candidates.iter().find(|c| c.mv == mv).unwrap().score_cp
}

fn think_fen(fen: &str, limits: Limits) -> (Position, Thought) {
    let pos = Position::from_fen(fen).unwrap();
    let t = AlphaBeta::new().think(&pos, limits, &mut |_| {});
    (pos, t)
}

#[test]
fn finds_mate_in_one() {
    for (fen, mv) in [
        // Back-rank mate.
        ("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1", "d1d8"),
        // Black to move: back-rank mate.
        ("3r2k1/8/8/8/8/8/5PPP/6K1 b - - 0 1", "d8d1"),
        // Scholar's-mate pattern.
        (
            "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5Q2/PPPP1PPP/RNB1K1NR w KQkq - 0 1",
            "f3f7",
        ),
    ] {
        let (_, t) = think_fen(fen, Limits::depth(3));
        assert_eq!(t.best_move.to_uci(), mv, "{fen}");
        assert_eq!(t.mate_in, Some(1), "{fen}");
        assert_eq!(t.score_cp, MATE - 1);
    }
}

#[test]
fn finds_mate_in_two() {
    for (fen, mv) in [
        // 1.Ra6! bxa6 2.b7#.
        ("kbK5/pp6/1P6/8/8/8/8/R7 w - - 0 1", "a1a6"),
        // 1.Nf6+ gxf6 2.Bxf7#.
        (
            "r2qkb1r/pp2nppp/3p4/2pNN1B1/2BnP3/3P4/PPP2PPP/R2bK2R w KQkq - 1 1",
            "d5f6",
        ),
        // 1.Qd8+ Bxd8 2.Re8#.
        (
            "r1b2k1r/ppp1bppp/8/1B1Q4/5q2/2P5/PPP2PPP/R3R1K1 w - - 1 1",
            "d5d8",
        ),
    ] {
        let (_, t) = think_fen(fen, Limits::depth(4));
        assert_eq!(t.best_move.to_uci(), mv, "{fen}");
        assert_eq!(t.mate_in, Some(2), "{fen}");
        assert_eq!(t.score_cp, MATE - 3);
        assert_eq!(t.principal_variation.len(), 3, "{fen}");
    }
}

#[test]
fn mated_side_reports_negative_mate() {
    // After 1.Ra6 Black is mated next move whatever it plays.
    let (_, t) = think_fen("kbK5/pp6/RP6/8/8/8/8/8 b - - 0 1", Limits::depth(4));
    assert_eq!(t.mate_in, Some(-1));
    assert_eq!(t.score_cp, -MATE + 2);
}

#[test]
fn terminal_positions() {
    // Fool's mate: White is checkmated.
    let (_, t) = think_fen(
        "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3",
        Limits::depth(3),
    );
    assert_eq!(t.best_move, Move::NULL);
    assert_eq!(t.mate_in, Some(0));
    assert!(t.summary.contains("Checkmate"));

    let (pos, t) = think_fen("7k/8/8/8/8/6q1/r7/7K w - - 0 1", Limits::depth(3));
    assert!(pos.is_stalemate());
    assert_eq!(t.best_move, Move::NULL);
    assert_eq!(t.score_cp, 0);
    assert_eq!(t.mate_in, None);
    assert!(t.summary.contains("Stalemate"));
}

#[test]
fn stalemating_move_scores_zero_and_is_avoided() {
    // Qf7?? stalemates; White is otherwise winning easily.
    let pos = Position::from_fen("7k/8/6Q1/8/8/8/8/K7 w - - 0 1").unwrap();
    let stalemate = pos.parse_uci("g6f7").unwrap();
    assert_eq!(move_score(&pos, &[], stalemate, 3), 0);
    let t = AlphaBeta::new().think(&pos, Limits::depth(4), &mut |_| {});
    assert_ne!(t.best_move, stalemate);
    assert!(t.score_cp > 500);
}

#[test]
fn threefold_repetition_with_history_scores_zero() {
    // Black is a queen up. The position after 2.Nb1 (knight b1, queen h5,
    // Black to move) occurred twice: via 1.Nc3 Qh5 2.Nb1 and via
    // 3.Na3 Qh5 4.Nb1. Now 6.Nb1 makes it a threefold repetition, which
    // White happily takes.
    let mut game = Game::from_fen("k7/8/7q/8/8/8/8/KN6 w - - 0 1").unwrap();
    for uci in [
        "b1c3", "h6h5", "c3b1", "h5h6", "b1a3", "h6h5", "a3b1", "h5g5", "b1d2", "g5h5",
    ] {
        game.push_uci(uci).unwrap();
    }
    let pos = *game.position();
    let keys = game.hash_history();
    let history = &keys[..keys.len() - 1];

    let mut e = AlphaBeta::new();
    let without = e.think(&pos, Limits::depth(4), &mut |_| {});
    assert!(without.score_cp < -300, "{}", without.score_cp);

    e.new_game();
    e.set_history(history);
    let t = e.think(&pos, Limits::depth(4), &mut |_| {});
    assert_eq!(t.best_move.to_uci(), "d2b1");
    assert_eq!(t.score_cp, 0);
}

#[test]
fn second_occurrence_of_a_game_position_is_not_a_draw() {
    // Same game, but only one earlier occurrence: after 1.Nc3 Qh5 2.Nb1 Qh6
    // 3.Na3 Qh5, 4.Nb1 repeats the position after 2.Nb1 once. That is no
    // draw (Black can play on), so White stays lost.
    let mut game = Game::from_fen("k7/8/7q/8/8/8/8/KN6 w - - 0 1").unwrap();
    for uci in ["b1c3", "h6h5", "c3b1", "h5h6", "b1a3", "h6h5"] {
        game.push_uci(uci).unwrap();
    }
    let pos = *game.position();
    let keys = game.hash_history();
    let history = &keys[..keys.len() - 1];
    let back = pos.parse_uci("a3b1").unwrap();
    assert!(move_score(&pos, history, back, 4) < -300);
}

#[test]
fn perpetual_check_is_found_as_a_draw_in_the_tree() {
    // White is a rook and more down but has a perpetual: Qe8+ Kh7 Qh5+ Kg8
    // Qe8+ ...; nothing else saves the game.
    let (_, t) = think_fen("6k1/6p1/7p/8/8/8/rr5P/4Q2K w - - 0 1", Limits::depth(7));
    assert_eq!(t.score_cp, 0, "{t:?}");
}

#[test]
fn avoids_hanging_its_queen() {
    // The white queen on e4 is attacked by the d5 pawn; Qxd5 loses it to
    // Qxd5.
    let (pos, t) = think_fen(
        "rnbqkbnr/ppp1pppp/8/3p4/4Q3/8/PPPP1PPP/RNB1KBNR w KQkq - 0 1",
        Limits::depth(4),
    );
    let after = pos.with_move(t.best_move);
    let queen = after.pieces(Color::White, PieceKind::Queen).lsb().unwrap();
    assert!(
        !after.is_square_attacked(queen, Color::Black),
        "queen left en prise after {}",
        t.best_move
    );
}

#[test]
fn captures_a_free_piece() {
    let (_, t) = think_fen("4k3/8/8/3n4/8/8/8/3QK3 w - - 0 1", Limits::depth(4));
    assert_eq!(t.best_move.to_uci(), "d1d5");
    let (_, t) = think_fen("4k3/pp6/8/2n5/8/3B4/PP6/4K3 b - - 0 1", Limits::depth(4));
    assert_eq!(t.best_move.to_uci(), "c5d3");
}

#[test]
fn deterministic_for_same_input() {
    let fen = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
    let pos = Position::from_fen(fen).unwrap();
    let run = |e: &mut AlphaBeta| {
        let mut t = e.think(&pos, Limits::depth(5), &mut |_| {});
        t.time_ms = 0;
        t
    };
    let a = run(&mut AlphaBeta::new());
    let b = run(&mut AlphaBeta::new());
    assert_eq!(a, b);
    let mut e = AlphaBeta::new();
    run(&mut e);
    e.new_game();
    assert_eq!(run(&mut e), a);
}

#[test]
fn candidates_list_every_move_with_exact_scores() {
    let pos = Position::from_fen("4k3/8/8/3n4/8/8/8/3QK3 w - - 0 1").unwrap();
    let mut e = AlphaBeta::new().with_candidate_count(usize::MAX);
    let t = e.think(&pos, Limits::depth(3), &mut |_| {});
    assert_eq!(t.candidates.len(), pos.legal_moves().len());
    assert_eq!(t.candidates[0].mv, t.best_move);
    assert_eq!(t.candidates[0].score_cp, t.score_cp);
    assert!(
        t.candidates
            .windows(2)
            .all(|w| w[0].score_cp >= w[1].score_cp)
    );
    // Each score is the exact value of a depth-2 search after the move
    // (checks are skipped: the reply would be extended by one ply there).
    for c in &t.candidates {
        let after = pos.with_move(c.mv);
        if after.is_check() {
            continue;
        }
        let reply = AlphaBeta::new().think(&after, Limits::depth(2), &mut |_| {});
        assert_eq!(c.score_cp, -reply.score_cp, "{}", c.mv);
    }
}

#[test]
fn persistent_engine_does_not_walk_into_threefold_through_the_tt() {
    // K+Q vs K with one engine instance thinking at every ply, as in a
    // match. After 1.Qd3 Ke6 2.Qe4+ Kd6 3.Kf2 Kc5 4.Qe5+ Kc6 5.Ke3 Kd7
    // 6.Kf2 Kc6 7.Ke3 Kd7, 8.Kf2 allows 8...Kc6 with a threefold
    // repetition. A table score stored during an earlier move (when that
    // line was no repetition yet) must not hide the draw.
    let mut game = Game::from_fen("8/8/8/4k3/8/8/8/3QK3 w - - 0 1").unwrap();
    let mut e = AlphaBeta::new();
    for san in "Qd3 Ke6 Qe4+ Kd6 Kf2 Kc5 Qe5+ Kc6 Ke3 Kd7 Kf2 Kc6 Ke3 Kd7".split_whitespace() {
        let keys = game.hash_history();
        e.set_history(&keys[..keys.len() - 1]);
        e.think(game.position(), Limits::depth(3), &mut |_| {});
        game.push_san(san).unwrap();
    }
    let keys = game.hash_history();
    e.set_history(&keys[..keys.len() - 1]);
    let t = e.think(game.position(), Limits::depth(3), &mut |_| {});
    assert_ne!(chess_core::to_san(game.position(), t.best_move), "Kf2");
    assert!(t.score_cp > 500, "{}", t.score_cp);
}
