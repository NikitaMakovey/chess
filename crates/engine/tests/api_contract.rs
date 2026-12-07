//! API fitness for later milestones: Send bounds, serde of the data types,
//! evaluation symmetry / breakdown identity on random playouts, Thought JSON
//! size and degenerate limits.

use chess_core::{Position, STARTPOS_FEN};
use engine::{AlphaBeta, Engine, Limits, RandomEngine, StopFlag, Thought, Weights};
use engine::{breakdown, evaluate};
use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};

const ROOTS: &[&str] = &[
    STARTPOS_FEN,
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
];

fn swap_case(c: char) -> char {
    if c.is_ascii_uppercase() {
        c.to_ascii_lowercase()
    } else {
        c.to_ascii_uppercase()
    }
}

/// Color-flipped FEN: ranks mirrored, case/side/castling/ep swapped.
fn mirror_fen(fen: &str) -> String {
    let f: Vec<&str> = fen.split_whitespace().collect();
    let board: Vec<String> = f[0]
        .split('/')
        .rev()
        .map(|r| r.chars().map(swap_case).collect())
        .collect();
    let side = if f[1] == "w" { "b" } else { "w" };
    let castling = if f[2] == "-" {
        "-".to_string()
    } else {
        let mut v: Vec<char> = f[2].chars().map(swap_case).collect();
        v.sort_by_key(|c| "KQkq".find(*c));
        v.into_iter().collect()
    };
    let ep = if f[3] == "-" {
        "-".to_string()
    } else {
        let b = f[3].as_bytes();
        format!("{}{}", b[0] as char, if b[1] == b'3' { '6' } else { '3' })
    };
    format!(
        "{} {side} {castling} {ep} {} {}",
        board.join("/"),
        f[4],
        f[5]
    )
}

/// 200 positions from random playouts of the roots.
fn sample_positions() -> Vec<Position> {
    let mut rng = SmallRng::seed_from_u64(42);
    let mut out = Vec::new();
    while out.len() < 200 {
        let fen = ROOTS[out.len() % ROOTS.len()];
        let mut pos = Position::from_fen(fen).unwrap();
        let plies = rng.random_range(0..60);
        for _ in 0..plies {
            let moves = pos.legal_moves();
            if moves.is_empty() {
                break;
            }
            pos.make_move(moves[rng.random_range(0..moves.len())]);
        }
        out.push(pos);
    }
    out
}

#[test]
fn engines_and_data_are_send_sync_where_needed() {
    fn send<T: Send>() {}
    fn sync<T: Sync>() {}
    send::<AlphaBeta>();
    send::<RandomEngine>();
    send::<Thought>();
    send::<StopFlag>();
    sync::<StopFlag>();
    send::<Box<dyn Engine + Send>>();
    let mut engines: Vec<Box<dyn Engine + Send>> = vec![
        Box::new(RandomEngine::default()),
        Box::new(AlphaBeta::new()),
    ];
    let pos = Position::startpos();
    for e in &mut engines {
        let t = e.think(&pos, Limits::depth(1), &mut |_| {});
        assert!(pos.is_legal(t.best_move), "{}", e.name());
    }
}

#[test]
fn eval_symmetry_and_breakdown_identity_on_random_playouts() {
    let w = Weights::default();
    for pos in sample_positions() {
        let fen = pos.to_fen();
        let mirrored = Position::from_fen(&mirror_fen(&fen)).unwrap();
        assert_eq!(
            evaluate(&pos, &w),
            evaluate(&mirrored, &w),
            "symmetry (stm POV): {fen}"
        );
        let white_pov: i32 = breakdown(&pos, &w).iter().map(|t| t.white - t.black).sum();
        let stm = evaluate(&pos, &w);
        let expected = if fen.split_whitespace().nth(1) == Some("w") {
            stm
        } else {
            -stm
        };
        assert_eq!(white_pov, expected, "breakdown sum: {fen}");
    }
}

#[test]
fn limits_and_weights_serde_round_trip() {
    let l = Limits::for_level(7);
    let json = serde_json::to_string(&l).unwrap();
    assert_eq!(serde_json::from_str::<Limits>(&json).unwrap(), l);
    let w = Weights {
        mobility: 150,
        ..Weights::default()
    };
    let json = serde_json::to_string(&w).unwrap();
    assert_eq!(serde_json::from_str::<Weights>(&json).unwrap(), w);
    // Presets may name only the terms they change.
    let partial: Weights = serde_json::from_str(r#"{"king_safety":50}"#).unwrap();
    assert_eq!(partial.king_safety, 50);
    assert_eq!(partial.material, 100);
}

#[test]
fn final_thought_json_is_small() {
    let pos = Position::from_fen(ROOTS[1]).unwrap();
    let mut engine = AlphaBeta::new();
    let mut updates = Vec::new();
    let t = engine.think(&pos, Limits::depth(4), &mut |u| {
        updates.push(serde_json::to_string(u).unwrap().len());
    });
    let json = serde_json::to_string(&t).unwrap();
    eprintln!(
        "final thought JSON: {} bytes; streamed updates: {:?}",
        json.len(),
        updates
    );
    assert!(json.len() < 4096, "{} bytes", json.len());
    assert_eq!(serde_json::from_str::<Thought>(&json).unwrap(), t);
}

#[test]
fn zero_limits_still_return_legal_moves() {
    for fen in ROOTS {
        let pos = Position::from_fen(fen).unwrap();
        for limits in [
            Limits::depth(0),
            Limits::time(0),
            Limits::nodes(0),
            Limits::nodes(1),
        ] {
            let mut engine = AlphaBeta::new();
            let t = engine.think(&pos, limits, &mut |_| {});
            assert!(pos.is_legal(t.best_move), "{fen} {limits:?}");
        }
    }
}

#[test]
fn pre_stopped_flag_is_cleared_by_think() {
    let pos = Position::startpos();
    let mut engine = AlphaBeta::new();
    engine.stop_flag().stop();
    let t = engine.think(&pos, Limits::depth(3), &mut |_| {});
    assert_eq!(t.depth, 3);
}

/// Large (but plausible for a personality preset) weights must not turn a
/// material advantage into a fake mate score: the static evaluation should
/// stay inside the non-mate range.
#[test]
fn large_weights_do_not_produce_fake_mate_scores() {
    // White is a queen and a rook up, no mate anywhere near.
    let pos = Position::from_fen("4k3/pppp4/8/8/8/8/PPPP4/QR2K3 w - - 0 1").unwrap();
    let weights = Weights {
        material: 2500,
        ..Weights::default()
    };
    let mut engine = AlphaBeta::with_weights(weights);
    let t = engine.think(&pos, Limits::depth(1), &mut |_| {});
    assert_eq!(t.mate_in, None, "score {} reported as mate", t.score_cp);
}

/// Extreme weights neither overflow (a panic in debug builds) nor leave
/// the non-mate range.
#[test]
fn extreme_weights_saturate() {
    let pos = Position::from_fen("4k3/pppp4/8/8/8/8/PPPP4/QR2K3 w - - 0 1").unwrap();
    for pct in [i32::MAX, i32::MIN] {
        let weights = Weights {
            material: pct,
            mobility: pct,
            ..Weights::default()
        };
        let score = evaluate(&pos, &weights);
        assert!(score.abs() <= engine::eval::MAX_EVAL, "{score}");
        let t = AlphaBeta::with_weights(weights).think(&pos, Limits::depth(2), &mut |_| {});
        assert!(pos.is_legal(t.best_move));
        assert_eq!(t.mate_in, None, "{}", t.score_cp);
    }
}

/// The trait's stop flag stops a boxed engine from another thread.
#[test]
fn stop_flag_through_the_trait_object() {
    let pos = Position::startpos();
    let mut engine: Box<dyn Engine + Send> = Box::new(AlphaBeta::new());
    let flag = engine.stop_flag();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        flag.stop();
    });
    let t = engine.think(&pos, Limits::depth(64), &mut |_| {});
    stopper.join().unwrap();
    assert!(pos.is_legal(t.best_move));
    assert!(t.depth < 64);
    // Engines without a long search get a flag nothing watches.
    let random: Box<dyn Engine> = Box::new(RandomEngine::default());
    assert!(!random.stop_flag().is_stopped());
}

/// Time-limited searches (the strongest levels) still list alternatives:
/// they come from the MultiPV lines of the last completed iteration.
#[test]
fn time_limited_searches_still_list_candidates() {
    for fen in ROOTS.iter().take(2) {
        let pos = Position::from_fen(fen).unwrap();
        let start = std::time::Instant::now();
        let t = AlphaBeta::new().think(&pos, Limits::time(500), &mut |_| {});
        assert!(start.elapsed().as_millis() < 700, "{fen}");
        assert!(t.candidates.len() > 1, "{fen}: {:?}", t.candidates);
    }
}
