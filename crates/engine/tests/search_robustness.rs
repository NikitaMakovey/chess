//! Adversarial search-correctness checks: mate distances for both colours
//! (verified by an independent brute-force solver), transposition-table mate
//! ply adjustment, the 50-move rule inside the tree, repetition avoidance,
//! degenerate limits and principal-variation legality.

use std::time::Instant;

use chess_core::{Game, Move, Position};
use engine::{AlphaBeta, Engine, Limits, MATE, Thought};

/// Mirrors a FEN: flips the ranks, swaps piece colours, side to move,
/// castling rights and the en-passant rank.
fn mirror_fen(fen: &str) -> String {
    let f: Vec<&str> = fen.split_whitespace().collect();
    let swap = |c: char| {
        if c.is_ascii_uppercase() {
            c.to_ascii_lowercase()
        } else {
            c.to_ascii_uppercase()
        }
    };
    let board: Vec<String> = f[0]
        .split('/')
        .rev()
        .map(|r| r.chars().map(swap).collect())
        .collect();
    let side = if f[1] == "w" { "b" } else { "w" };
    let castling = if f[2] == "-" {
        "-".to_string()
    } else {
        let s: String = f[2].chars().map(swap).collect();
        let mut up: Vec<char> = s.chars().filter(char::is_ascii_uppercase).collect();
        let mut low: Vec<char> = s.chars().filter(char::is_ascii_lowercase).collect();
        up.sort_by_key(|&c| if c == 'K' { 0 } else { 1 });
        low.sort_by_key(|&c| if c == 'k' { 0 } else { 1 });
        up.into_iter().chain(low).collect()
    };
    let ep = if f[3] == "-" {
        "-".to_string()
    } else {
        let b = f[3].as_bytes();
        let rank = if b[1] == b'3' { '6' } else { '3' };
        format!("{}{rank}", b[0] as char)
    };
    format!(
        "{} {side} {castling} {ep} {} {}",
        board.join("/"),
        f.get(4).unwrap_or(&"0"),
        f.get(5).unwrap_or(&"1")
    )
}

/// Exact search score of `mv` in `pos` at `depth`: its candidate entry when
/// every root move is listed as a candidate.
fn move_score(pos: &Position, history: &[u64], mv: Move, depth: u8) -> i32 {
    let mut e = AlphaBeta::new().with_candidate_count(usize::MAX);
    e.set_history(history);
    let t = e.think(pos, Limits::depth(depth), &mut |_| {});
    t.candidates.iter().find(|c| c.mv == mv).unwrap().score_cp
}

/// Plays `moves` from `fen`; returns the position and the keys of the
/// positions before it (for `set_history`).
fn play(fen: &str, moves: &[&str]) -> (Position, Vec<u64>) {
    let mut game = Game::from_fen(fen).unwrap();
    for uci in moves {
        game.push_uci(uci).unwrap();
    }
    let mut keys = game.hash_history().to_vec();
    keys.pop();
    (*game.position(), keys)
}

/// Independent brute force: can the side to move force mate within `n`
/// of its own moves?
fn forced_mate_within(pos: &Position, n: u32) -> bool {
    if n == 0 {
        return false;
    }
    pos.legal_moves().iter().any(|&m| {
        let next = pos.with_move(m);
        if next.is_checkmate() {
            return true;
        }
        let replies = next.legal_moves();
        !replies.is_empty()
            && replies
                .iter()
                .all(|&r| forced_mate_within(&next.with_move(r), n - 1))
    })
}

fn assert_pv_legal(pos: &Position, t: &Thought) {
    assert_eq!(t.principal_variation.first(), Some(&t.best_move));
    let mut p = *pos;
    for &m in &t.principal_variation {
        assert!(p.is_legal(m), "illegal PV move {m} in {}", p.to_fen());
        p.make_move(m);
    }
}

/// Mate-in-n positions (white to move); each is also tested mirrored.
const MATES: &[(&str, i32)] = &[
    ("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1", 1),
    ("kbK5/pp6/1P6/8/8/8/8/R7 w - - 0 1", 2),
    (
        "r1b2k1r/ppp1bppp/8/1B1Q4/5q2/2P5/PPP2PPP/R3R1K1 w - - 1 1",
        2,
    ),
    ("k7/8/2K5/8/8/8/8/7R w - - 0 1", 2),
    ("7k/8/5K2/8/8/8/8/R7 w - - 0 1", 2),
    ("k7/8/8/3K4/8/8/8/7R w - - 0 1", 3),
    ("7k/8/8/4K3/8/8/8/R7 w - - 0 1", 3),
    ("r5rk/5p1p/5R2/4B3/8/8/7P/7K w - - 0 1", 3),
];

#[test]
fn mate_distances_both_colours_and_both_sides() {
    for &(fen, n) in MATES {
        for fen in [fen.to_string(), mirror_fen(fen)] {
            let pos = Position::from_fen(&fen).unwrap();
            // The test data itself: mate in exactly n.
            assert!(forced_mate_within(&pos, n as u32), "{fen}");
            assert!(!forced_mate_within(&pos, n as u32 - 1), "{fen}");

            let mut e = AlphaBeta::new();
            // Searching deeper than needed must not change the distance
            // (mate scores pass through the TT at many plies).
            let t = e.think(&pos, Limits::depth(2 * n as u8 + 3), &mut |_| {});
            assert_eq!(t.mate_in, Some(n), "{fen}: {t:?}");
            assert_eq!(t.score_cp, MATE - (2 * n - 1), "{fen}");
            assert_pv_legal(&pos, &t);
            assert_eq!(t.principal_variation.len(), (2 * n - 1) as usize, "{fen}");
            let mut end = pos;
            for &m in &t.principal_variation {
                end.make_move(m);
            }
            assert!(end.is_checkmate(), "{fen}: PV does not end in mate");

            if n >= 2 {
                // Same engine (warm TT, entries stored at other plies): the
                // defender is mated in n - 1.
                let after = pos.with_move(t.best_move);
                let d = e.think(&after, Limits::depth(2 * n as u8 + 2), &mut |_| {});
                assert_eq!(d.mate_in, Some(-(n - 1)), "{fen}: {d:?}");
                assert_eq!(d.score_cp, -MATE + 2 * (n - 1), "{fen}");
                // And after the defender's reply, mate in n - 1 again.
                let reply = d.best_move;
                let next = after.with_move(reply);
                let a = e.think(&next, Limits::depth(2 * n as u8), &mut |_| {});
                assert_eq!(a.mate_in, Some(n - 1), "{fen}: {a:?}");
            }
        }
    }
}

#[test]
fn mate_on_the_hundredth_half_move_counts_and_otherwise_draws() {
    // Halfmove clock 99: Rd8# makes it 100, but mate takes precedence.
    let fen = "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 99 80";
    for fen in [fen.to_string(), mirror_fen(fen)] {
        let pos = Position::from_fen(&fen).unwrap();
        let t = AlphaBeta::new().think(&pos, Limits::depth(4), &mut |_| {});
        assert_eq!(t.mate_in, Some(1), "{fen}: {t:?}");
    }
    // A queen up but every move except a capture or pawn move ends the game
    // by the 50-move rule; there is no mate in one and no such move.
    let fen = "7k/8/8/8/8/8/8/K5Q1 w - - 99 80";
    for fen in [fen.to_string(), mirror_fen(fen)] {
        let pos = Position::from_fen(&fen).unwrap();
        let t = AlphaBeta::new().think(&pos, Limits::depth(4), &mut |_| {});
        assert_eq!(t.score_cp, 0, "{fen}: {t:?}");
        assert!(pos.is_legal(t.best_move));
    }
    // With clock 98 the opponent's reply hits 100: still a draw.
    let pos = Position::from_fen("7k/8/8/8/8/8/8/K5Q1 w - - 98 80").unwrap();
    let t = AlphaBeta::new().think(&pos, Limits::depth(4), &mut |_| {});
    assert_eq!(t.score_cp, 0, "{t:?}");
}

#[test]
fn winning_side_avoids_threefold_losing_side_takes_it() {
    // White is a queen up. The position "Ka1, Kg8, Black to move" arose
    // after 2.Ka1 and 4.Ka1 (from b2 and from a2); from b1, Ka1 would make
    // it a threefold repetition.
    let fen = "7k/8/8/8/8/8/8/K1Q5 w - - 0 1";
    let (pos, history) = play(
        fen,
        &[
            "a1b2", "h8g8", "b2a1", "g8h8", "a1a2", "h8g8", "a2a1", "g8h7", "a1b1", "h7g8",
        ],
    );
    let repeat = pos.parse_uci("b1a1").unwrap();
    assert_eq!(move_score(&pos, &history, repeat, 3), 0);
    let mut e = AlphaBeta::new();
    e.set_history(&history);
    let t = e.think(&pos, Limits::depth(4), &mut |_| {});
    assert_ne!(t.best_move, repeat);
    assert!(t.score_cp > 500, "{t:?}");

    // Black (queen down) to move, the current position for the second time:
    // ...Kh8 repeats the start position a third time, the best Black can do.
    let (pos, history) = play(
        fen,
        &["a1b2", "h8g8", "b2a1", "g8h8", "a1b2", "h8g8", "b2a1"],
    );
    let mut e = AlphaBeta::new();
    e.set_history(&history);
    let t = e.think(&pos, Limits::depth(4), &mut |_| {});
    assert_eq!(t.score_cp, 0, "{t:?}");
    assert_eq!(t.best_move.to_uci(), "g8h8");
}

#[test]
fn second_occurrence_in_game_history_is_not_a_draw() {
    // Black to move after 1...Kg8 2.Kb2 Kh8 3.Ka1: ...Kg8 only repeats a
    // game position for the second time. White can play on, so Black stays
    // lost (a single repetition counts as a draw only inside the tree).
    let (pos, history) = play(
        "7k/8/8/8/8/8/8/K1Q5 b - - 0 1",
        &["h8g8", "a1b2", "g8h8", "b2a1"],
    );
    let mut e = AlphaBeta::new();
    e.set_history(&history);
    let t = e.think(&pos, Limits::depth(4), &mut |_| {});
    assert!(t.score_cp < -500, "{t:?}");
}

#[test]
fn degenerate_limits_return_legal_moves_quickly() {
    let fens = [
        chess_core::STARTPOS_FEN,
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        // In check, one legal move.
        "k7/8/8/8/8/8/1q6/K7 w - - 0 1",
    ];
    let limit_sets = [
        Limits {
            max_depth: None,
            max_time_ms: Some(0),
            max_nodes: None,
        },
        Limits::nodes(1),
        Limits {
            max_depth: Some(255),
            max_time_ms: Some(150),
            max_nodes: None,
        },
        Limits {
            max_depth: Some(255),
            max_time_ms: None,
            max_nodes: Some(30_000),
        },
    ];
    for fen in fens {
        let pos = Position::from_fen(fen).unwrap();
        for limits in limit_sets {
            let start = Instant::now();
            let t = AlphaBeta::new().think(&pos, limits, &mut |_| {});
            let ms = start.elapsed().as_millis();
            assert!(pos.is_legal(t.best_move), "{fen} {limits:?}");
            assert_pv_legal(&pos, &t);
            assert!(ms <= 150 + 150, "{fen} {limits:?}: {ms} ms");
            if let Some(n) = limits.max_nodes {
                assert!(t.nodes <= n.div_ceil(1024) * 1024, "{}", t.nodes);
            }
        }
    }
}

#[test]
fn tactical_suite_moves_and_pv_legal() {
    // Well-known easy tactics (WAC-style), solution verified by hand.
    let suite = [
        // WAC.001: Qg6! (fxg6 Nxg6#-style threats; mate follows).
        (
            "2rr3k/pp3pp1/1nnqbN1p/3pN3/2pP4/2P3Q1/PPB4P/R4RK1 w - - 0 1",
            "g3g6",
            5,
        ),
        // Fork: Nc7+ wins the rook on a8.
        ("r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1", "d5c7", 4),
        // Skewer: Rh8+ wins the queen on a8... king on e8 in line.
        ("q3k3/8/8/8/8/8/8/4K2R w - - 0 1", "h1h8", 4),
    ];
    for (fen, best, depth) in suite {
        for (fen, mirrored) in [(fen.to_string(), false), (mirror_fen(fen), true)] {
            let pos = Position::from_fen(&fen).unwrap();
            let t = AlphaBeta::new().think(&pos, Limits::depth(depth), &mut |_| {});
            assert_pv_legal(&pos, &t);
            let expected = if mirrored {
                let b = best.as_bytes();
                let flip = |r: u8| (b'1' + b'8' - r) as char;
                format!(
                    "{}{}{}{}",
                    b[0] as char,
                    flip(b[1]),
                    b[2] as char,
                    flip(b[3])
                )
            } else {
                best.to_string()
            };
            assert_eq!(t.best_move.to_uci(), expected, "{fen}: {t:?}");
        }
    }
}

#[test]
fn every_streamed_thought_is_consistent() {
    let pos = Position::from_fen("kbK5/pp6/1P6/8/8/8/8/R7 w - - 0 1").unwrap();
    let mut updates: Vec<Thought> = Vec::new();
    let t = AlphaBeta::new().think(&pos, Limits::depth(6), &mut |u| updates.push(u.clone()));
    for u in &updates {
        assert!(pos.is_legal(u.best_move));
        assert_pv_legal(&pos, u);
        match u.mate_in {
            Some(m) => assert_eq!(u.score_cp, MATE - (2 * m - 1)),
            None => assert!(u.score_cp.abs() < MATE - 200),
        }
    }
    assert_eq!(t.mate_in, Some(2));
    assert!(updates.iter().all(|u| u.best_move != Move::NULL));
}

#[test]
fn deterministic_with_node_limit() {
    let pos =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    let run = || {
        let mut t = AlphaBeta::new().think(&pos, Limits::nodes(40_000), &mut |_| {});
        t.time_ms = 0;
        t
    };
    assert_eq!(run(), run());
}

#[test]
fn quiescence_in_check_searches_evasions_not_stand_pat() {
    // Rxa7?? deserts the back rank: ...Rxe1# is a capture, so a depth-1
    // search only sees it in quiescence, where White is in check with no
    // evasions. Standing pat there would miss the mate.
    let fen = "4r1k1/p4ppp/8/8/8/8/5PPP/R3B1K1 w - - 0 1";
    for (fen, rxa7) in [(fen.to_string(), "a1a7"), (mirror_fen(fen), "a8a2")] {
        let pos = Position::from_fen(&fen).unwrap();
        let blunder = pos.parse_uci(rxa7).unwrap();
        assert_eq!(move_score(&pos, &[], blunder, 1), -MATE + 2, "{fen}");
        let t = AlphaBeta::new().think(&pos, Limits::depth(1), &mut |_| {});
        assert_ne!(t.best_move, blunder, "{fen}");
    }
}

#[test]
fn stop_flag_from_another_thread_returns_legal_move() {
    let pos =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    let mut e = AlphaBeta::new();
    let flag = e.stop_flag();
    let start = Instant::now();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        flag.stop();
    });
    let t = e.think(&pos, Limits::depth(255), &mut |_| {});
    stopper.join().unwrap();
    assert!(start.elapsed().as_millis() < 600);
    assert!(pos.is_legal(t.best_move));
    assert_pv_legal(&pos, &t);
}

#[test]
fn max_depth_255_with_time_limit_reaches_the_depth_cap_safely() {
    // Blocked pawns, kings only: iterations are cheap, so the search runs
    // to the engine's depth cap. Must not overflow any per-ply table.
    let pos = Position::from_fen("7k/8/8/p1p1p1p1/P1P1P1P1/8/8/K7 w - - 0 1").unwrap();
    let limits = Limits {
        max_depth: Some(255),
        max_time_ms: Some(1000),
        max_nodes: None,
    };
    let start = Instant::now();
    let t = AlphaBeta::new().think(&pos, limits, &mut |_| {});
    assert!(start.elapsed().as_millis() <= 1000 + 150);
    assert!(pos.is_legal(t.best_move));
    assert_pv_legal(&pos, &t);
    assert_eq!(t.score_cp, 0);
}
