//! `Mcts`: legality, tactics, limits, determinism and the reported thought.

use std::time::{Duration, Instant};

use chess_core::{Color, PieceKind, Position, STARTPOS_FEN};
use engine::{Engine, Limits, Mcts, Thought};

const POSITIONS: &[&str] = &[
    STARTPOS_FEN,
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "4k3/8/8/8/8/8/4P3/4K3 b - - 0 1",
];

fn think(pos: &Position, limits: Limits) -> Thought {
    Mcts::new().think(pos, limits, &mut |_| {})
}

/// Visit counts quoted in the candidate reasons ("412 visits").
fn visits(t: &Thought) -> Vec<u64> {
    t.candidates
        .iter()
        .map(|c| {
            let (head, _) = c.reason.split_once(" visits").unwrap();
            head.rsplit(' ').next().unwrap().parse().unwrap()
        })
        .collect()
}

#[test]
fn always_plays_legal_moves() {
    for fen in POSITIONS {
        let pos = Position::from_fen(fen).unwrap();
        for limits in [
            Limits::nodes(0),
            Limits::nodes(1),
            Limits::nodes(50),
            Limits::depth(2),
            Limits::time(0),
        ] {
            let t = think(&pos, limits);
            assert!(pos.is_legal(t.best_move), "{fen} {limits:?}");
        }
    }
}

#[test]
fn plays_a_game_of_legal_moves_against_itself() {
    let mut white = Mcts::new();
    let mut black = Mcts::new();
    let mut pos = Position::startpos();
    let mut keys = Vec::new();
    for ply in 0..60 {
        if pos.legal_moves().is_empty() {
            break;
        }
        let engine = if ply % 2 == 0 { &mut white } else { &mut black };
        engine.set_history(&keys);
        let t = engine.think(&pos, Limits::nodes(300), &mut |_| {});
        assert!(pos.is_legal(t.best_move), "{}", pos.to_fen());
        keys.push(pos.hash());
        pos.make_move(t.best_move);
    }
}

#[test]
fn finds_mate_in_one() {
    let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
    let t = think(&pos, Limits::nodes(500));
    assert_eq!(t.best_move.to_uci(), "d1d8");
    assert_eq!(t.mate_in, Some(1));
    assert!(t.summary.starts_with("White mates in 1"), "{}", t.summary);
    assert!(
        t.candidates[0].reason.contains("checkmates"),
        "{:?}",
        t.candidates
    );
}

#[test]
fn takes_a_hanging_queen_and_does_not_hang_its_own() {
    // Black's queen on g5 is en prise to the c1 bishop.
    let pos = Position::from_fen("rnb1kbnr/pppp1ppp/8/4p1q1/4P3/3P4/PPP2PPP/RNBQKBNR w KQkq - 1 3")
        .unwrap();
    assert_eq!(think(&pos, Limits::nodes(2000)).best_move.to_uci(), "c1g5");

    // White's queen on d4 is attacked by the e5 pawn: it must not stay
    // en prise or move to another attacked square.
    let pos =
        Position::from_fen("rnbqkbnr/pppp1ppp/8/4p3/3Q4/8/PPPPPPPP/RNB1KBNR w KQkq - 0 2").unwrap();
    let t = think(&pos, Limits::nodes(2000));
    let after = pos.with_move(t.best_move);
    let queen = after.pieces(Color::White, PieceKind::Queen);
    assert_eq!(queen.count(), 1);
    for sq in queen {
        let attackers = after.attackers_to(sq, after.occupied()) & after.occupied_by(Color::Black);
        assert!(
            attackers.is_empty(),
            "{} leaves the queen en prise",
            t.best_move.to_uci()
        );
    }
}

#[test]
fn node_limit_is_the_iteration_count() {
    let pos = Position::startpos();
    for n in [1, 63, 64, 300, 1000] {
        assert_eq!(think(&pos, Limits::nodes(n)).nodes, n);
    }
    // A depth limit maps to 2^(depth + 6) iterations.
    assert_eq!(think(&pos, Limits::depth(1)).nodes, 128);
    assert_eq!(think(&pos, Limits::depth(3)).nodes, 512);
    let both = Limits {
        max_nodes: Some(200),
        ..Limits::depth(3)
    };
    assert_eq!(think(&pos, both).nodes, 200);
}

#[test]
fn time_limit_is_honoured() {
    let pos = Position::from_fen(POSITIONS[1]).unwrap();
    let start = Instant::now();
    let t = think(
        &pos,
        Limits {
            max_time_ms: Some(100),
            ..Limits::nodes(u64::MAX)
        },
    );
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_millis(400), "{elapsed:?}");
    assert!(t.nodes > 0);
    assert!(pos.is_legal(t.best_move));
}

#[test]
fn stop_flag_ends_the_search() {
    let pos = Position::startpos();
    let mut engine = Mcts::new();
    let flag = engine.stop_flag();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        flag.stop();
    });
    let start = Instant::now();
    let t = engine.think(&pos, Limits::nodes(u64::MAX), &mut |_| {});
    stopper.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(pos.is_legal(t.best_move));
    // A flag stopped before the search is cleared by think.
    engine.stop_flag().stop();
    assert_eq!(
        engine.think(&pos, Limits::nodes(100), &mut |_| {}).nodes,
        100
    );
}

#[test]
fn deterministic_for_the_same_input() {
    for fen in POSITIONS {
        let pos = Position::from_fen(fen).unwrap();
        let mut a = think(&pos, Limits::nodes(1500));
        let mut b = think(&pos, Limits::nodes(1500));
        a.time_ms = 0;
        b.time_ms = 0;
        assert_eq!(a, b, "{fen}");
    }
}

#[test]
fn candidates_are_sorted_by_visits() {
    for fen in POSITIONS {
        let pos = Position::from_fen(fen).unwrap();
        let t = think(&pos, Limits::nodes(2000));
        assert!(!t.candidates.is_empty(), "{fen}");
        assert!(t.candidates.len() <= 4);
        assert_eq!(t.candidates[0].mv, t.best_move);
        let v = visits(&t);
        assert!(v.windows(2).all(|w| w[0] >= w[1]), "{fen}: {v:?}");
        assert!(v.iter().sum::<u64>() <= t.nodes, "{fen}: {v:?}");
        assert!(t.candidates[0].reason.contains("most explored"));
        for c in &t.candidates[1..] {
            assert!(c.reason.contains("rejected"), "{}", c.reason);
        }
        for c in &t.candidates {
            assert!(pos.is_legal(c.mv));
            assert!(c.reason.contains("% of") || c.reason.contains("%), win rate"));
        }
        assert!(t.summary.contains("MCTS prefers"), "{}", t.summary);
    }
}

#[test]
fn solver_proves_a_mate_in_two_and_stops() {
    // 1. Kf7 Kh7 2. Rh1#.
    let pos = Position::from_fen("7k/8/5K2/8/8/8/8/6R1 w - - 0 1").unwrap();
    let t = think(&pos, Limits::nodes(20_000));
    assert_eq!(t.best_move.to_uci(), "f6f7");
    assert_eq!(t.mate_in, Some(2));
    assert!(t.nodes < 20_000, "the solved root ends the search");
    assert!(
        t.candidates[0].reason.contains("forces mate in 2"),
        "{:?}",
        t.candidates
    );
    assert!(t.summary.starts_with("White mates in 2"), "{}", t.summary);
}

#[test]
fn reasons_do_not_claim_differences_that_are_not_there() {
    for fen in [
        "6k1/5ppp/8/8/8/1Q6/5PPP/6K1 w - - 0 1",
        "6k1/5ppp/8/8/8/8/1Q3PPP/3R2K1 w - - 0 1",
        "8/8/8/4k3/8/8/8/R3K2R w - - 0 1",
        POSITIONS[0],
    ] {
        let pos = Position::from_fen(fen).unwrap();
        for level in [1, 6] {
            let t = think(&pos, Limits::for_level(level));
            let v = visits(&t);
            let most = t.candidates[0].reason.contains("most explored");
            if most && !t.candidates[0].reason.contains("tied for") {
                assert!(
                    v[1..].iter().all(|&x| x < v[0]),
                    "{fen}: {:?}",
                    t.candidates
                );
            }
            for (c, &n) in t.candidates.iter().zip(&v).skip(1) {
                if n == v[0] {
                    assert!(!c.reason.contains("fewer visits"), "{fen}: {}", c.reason);
                }
            }
        }
    }
}

#[test]
fn leaf_evaluation_is_short_enough_for_the_level_budget() {
    // Tactical position: a full quiescence search per leaf used to make
    // level 5 run into its 1 s time cap long before its 2048 iterations.
    let pos = Position::from_fen(POSITIONS[1]).unwrap();
    let limits = Limits::for_level(5);
    let t = think(&pos, limits);
    assert_eq!(t.nodes, 2048);
    let cap = limits.max_time_ms.unwrap();
    assert!(t.time_ms < cap / 2, "{} ms of {cap}", t.time_ms);
}

#[test]
fn principal_variation_is_legal_and_starts_with_the_move() {
    for fen in POSITIONS {
        let mut pos = Position::from_fen(fen).unwrap();
        let t = think(&pos, Limits::nodes(3000));
        assert_eq!(t.principal_variation.first(), Some(&t.best_move), "{fen}");
        for &mv in &t.principal_variation {
            assert!(pos.is_legal(mv), "{fen}");
            pos.make_move(mv);
        }
        assert!(t.depth as usize >= t.principal_variation.len().min(2));
        assert_eq!(t.eval_breakdown.len(), engine::eval::TERM_NAMES.len());
    }
}

#[test]
fn streams_about_every_tenth_of_the_budget() {
    let pos = Position::startpos();
    let mut updates = Vec::new();
    let t = Mcts::new().think(&pos, Limits::nodes(1000), &mut |u| updates.push(u.nodes));
    assert!(updates.len() >= 10, "{updates:?}");
    assert!(updates.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(updates.last(), Some(&t.nodes));
}

#[test]
fn no_legal_moves() {
    let mated = Position::from_fen("3R2k1/5ppp/8/8/8/8/5PPP/6K1 b - - 0 1").unwrap();
    let t = think(&mated, Limits::nodes(100));
    assert!(t.best_move.is_null());
    assert_eq!(t.mate_in, Some(0));
    let stalemate = Position::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1").unwrap();
    let t = think(&stalemate, Limits::nodes(100));
    assert!(t.best_move.is_null());
    assert_eq!(t.score_cp, 0);
}

#[test]
fn tiny_tree_still_searches() {
    let pos = Position::from_fen(POSITIONS[1]).unwrap();
    let mut engine = Mcts::with_tree_size(engine::Weights::default(), 0);
    let t = engine.think(&pos, Limits::nodes(5000), &mut |_| {});
    assert_eq!(t.nodes, 5000);
    assert!(pos.is_legal(t.best_move));
}

#[test]
fn reads_the_opponent_after_its_own_move() {
    let mut engine = Mcts::new();
    let pos = Position::startpos();
    let first = engine.think(&pos, Limits::nodes(500), &mut |_| {});
    let after = pos.with_move(first.best_move);
    let reply = after.legal_moves()[0];
    let next = after.with_move(reply);
    let t = engine.think(&next, Limits::nodes(500), &mut |_| {});
    let read = t.opponent_read.expect("opponent read");
    assert!(read.starts_with("Black played"), "{read}");
    assert!(read.contains("our score"), "{read}");
}

#[test]
fn final_thought_serde_round_trip() {
    let pos = Position::from_fen(POSITIONS[5]).unwrap();
    let t = think(&pos, Limits::nodes(2000));
    let json = serde_json::to_string(&t).unwrap();
    assert!(json.len() < 4096, "{} bytes", json.len());
    assert_eq!(serde_json::from_str::<Thought>(&json).unwrap(), t);
}
