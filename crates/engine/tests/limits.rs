//! Limits, cancellation and the "always a legal move" guarantee.

use std::thread;
use std::time::{Duration, Instant};

use chess_core::Position;
use engine::{AlphaBeta, Engine, Limits, StopFlag, Thought};

const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

fn think(engine: &mut AlphaBeta, fen: &str, limits: Limits) -> (Thought, Vec<Thought>) {
    let pos = Position::from_fen(fen).unwrap();
    let mut updates = Vec::new();
    let t = engine.think(&pos, limits, &mut |t| updates.push(t.clone()));
    assert!(
        pos.is_legal(t.best_move),
        "illegal best move {}",
        t.best_move
    );
    (t, updates)
}

#[test]
fn depth_limit_is_respected_and_each_iteration_reported() {
    let mut e = AlphaBeta::new();
    let (t, updates) = think(&mut e, KIWIPETE, Limits::depth(4));
    assert_eq!(t.depth, 4);
    let depths: Vec<u8> = updates.iter().map(|u| u.depth).collect();
    assert_eq!(depths, [1, 2, 3, 4]);
    assert!(updates.windows(2).all(|w| w[0].nodes < w[1].nodes));
    assert_eq!(t.best_move, updates[3].best_move);
    assert_eq!(t.principal_variation.first(), Some(&t.best_move));
}

#[test]
fn node_limit_is_respected_approximately() {
    let mut e = AlphaBeta::new();
    let (t, _) = think(&mut e, KIWIPETE, Limits::nodes(20_000));
    // The limit is polled every 1024 nodes.
    assert!(t.nodes >= 20_000 && t.nodes <= 20_000 + 1024, "{}", t.nodes);
}

#[test]
fn time_limit_is_respected() {
    let mut e = AlphaBeta::new();
    let start = Instant::now();
    let (t, _) = think(&mut e, KIWIPETE, Limits::time(300));
    let elapsed = start.elapsed().as_millis();
    assert!(elapsed <= 300 + 150, "took {elapsed} ms");
    assert!(t.time_ms <= 300 + 150);
    assert!(t.depth >= 3, "only depth {}", t.depth);
}

#[test]
fn stop_flag_works_from_another_thread() {
    let mut e = AlphaBeta::new();
    let flag: StopFlag = e.stop_flag();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        flag.stop();
    });
    let start = Instant::now();
    // Would take far longer than 150 ms without the stop.
    let (t, _) = think(&mut e, KIWIPETE, Limits::depth(30));
    let elapsed = start.elapsed().as_millis();
    stopper.join().unwrap();
    assert!(elapsed < 1000, "stop ignored: {elapsed} ms");
    assert!(t.depth < 30);
    // The flag is cleared by the next search.
    let (t2, _) = think(&mut e, KIWIPETE, Limits::depth(2));
    assert_eq!(t2.depth, 2);
}

#[test]
fn zero_limits_still_return_a_legal_move() {
    for limits in [
        Limits::depth(0),
        Limits::time(0),
        Limits::nodes(0),
        Limits {
            max_depth: Some(0),
            max_time_ms: Some(0),
            max_nodes: Some(0),
        },
    ] {
        let mut e = AlphaBeta::new();
        for fen in [KIWIPETE, chess_core::STARTPOS_FEN] {
            let (t, _) = think(&mut e, fen, limits);
            assert!(!t.best_move.is_null());
        }
    }
}

#[test]
fn stopped_before_start_still_returns_a_legal_move() {
    let mut e = AlphaBeta::new();
    let pos = Position::from_fen(KIWIPETE).unwrap();
    // think() clears the flag; stop from inside the first update instead.
    let flag = e.stop_flag();
    let t = e.think(&pos, Limits::depth(20), &mut |_| flag.stop());
    assert!(pos.is_legal(t.best_move));
    assert_eq!(t.depth, 1);
}

#[test]
fn no_limits_uses_default_depth() {
    let mut e = AlphaBeta::new();
    let (t, _) = think(&mut e, chess_core::STARTPOS_FEN, Limits::default());
    assert_eq!(t.depth, engine::DEFAULT_DEPTH);
}

#[test]
fn levels_map_to_depth_and_time_and_clamp() {
    assert_eq!(
        Limits::for_level(1),
        Limits {
            max_depth: Some(1),
            max_time_ms: Some(200),
            max_nodes: None
        }
    );
    assert_eq!(Limits::for_level(10).max_depth, Some(10));
    assert_eq!(Limits::for_level(10).max_time_ms, Some(2000));
    assert_eq!(Limits::for_level(0), Limits::for_level(1));
    assert_eq!(Limits::for_level(200), Limits::for_level(10));
    assert_eq!(Limits::depth(3).max_depth, Some(3));
    assert_eq!(Limits::time(50).max_time_ms, Some(50));
    assert_eq!(Limits::nodes(7).max_nodes, Some(7));
    assert!(Limits::default().is_unlimited());
}

#[test]
fn legal_move_at_every_level() {
    let mut e = AlphaBeta::new();
    for level in 1..=Limits::MAX_LEVEL {
        let start = Instant::now();
        let (t, _) = think(&mut e, KIWIPETE, Limits::for_level(level));
        assert!(t.depth <= level);
        assert!(start.elapsed().as_millis() <= u128::from(level) * 200 + 150);
    }
}
