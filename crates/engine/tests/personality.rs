//! Personalities: lookup, presets, and that they really play differently.

use chess_core::Position;
use engine::personality::{self, Personality};
use engine::{AlphaBeta, Engine, EngineSpec, Limits, Weights};

/// Middlegame positions (fixed test set) where evaluation style matters.
const POSITIONS: &[&str] = &[
    "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R b KQkq - 3 3",
    "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/3P1N2/PPP2PPP/RNBQK2R w KQkq - 1 5",
    "rnbqkb1r/pp2pppp/3p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R b KQkq - 2 5",
    "rnbqk2r/ppp1bppp/4pn2/3p2B1/2PP4/2N5/PP2PPPP/R2QKBNR w KQkq - 4 5",
    "r1bq1rk1/ppp2ppp/2np1n2/2b1p3/2B1P3/2PP1N2/PP3PPP/RNBQ1RK1 w - - 0 7",
    "r2q1rk1/pp2bppp/2n1pn2/3p4/3P1B2/2PB1N2/PP1N1PPP/R2QK2R w KQ - 2 9",
    "r1bqr1k1/pp3ppp/2pb1n2/3p4/3P4/2NBPN2/PPQ2PPP/R3K2R w KQ - 2 10",
    "rnbq1rk1/pp2ppbp/3p1np1/8/3NP3/2N1BP2/PPPQ2PP/R3KB1R b KQ - 2 7",
    "r1b2rk1/2q1bppp/p2p1n2/np2p3/3PP3/5N1P/PPBN1PP1/R1BQR1K1 b - - 0 12",
    "2rq1rk1/pp1bppbp/3p1np1/4n3/3NP2P/1BN1BP2/PPPQ2P1/2KR3R b - - 0 12",
    "r4rk1/pp2qppp/2n1b3/3p4/3P4/P1PBP3/5PPP/R2Q1RK1 w - - 1 14",
    "2kr3r/ppp2ppp/2n5/2b1p3/4P1b1/2PP1N2/PP3PPP/RNB2RK1 w - - 0 11",
];

#[test]
fn lookup_and_list() {
    let names: Vec<&str> = personality::ALL.iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        ["balanced", "aggressive", "positional", "materialist"]
    );
    for p in &personality::ALL {
        assert_eq!(personality::find(p.name), Some(p));
        assert!(!p.description.is_empty());
    }
    assert_eq!(personality::find("Aggressive"), None);
    assert_eq!(personality::find(""), None);
    assert_eq!(personality::balanced(), &personality::BALANCED);
    assert_eq!(Personality::default(), personality::BALANCED);
    assert_eq!(personality::BALANCED.weights, Weights::default());
    assert_eq!(
        personality::names(),
        "balanced, aggressive, positional, materialist"
    );
}

#[test]
fn presets_have_the_documented_weights() {
    let a = personality::AGGRESSIVE.weights;
    assert_eq!((a.king_safety, a.mobility, a.material), (180, 160, 90));
    let p = personality::POSITIONAL.weights;
    assert_eq!(
        (p.pawn_structure, p.piece_placement, p.mobility),
        (170, 160, 110)
    );
    let m = personality::MATERIALIST.weights;
    assert_eq!((m.material, m.mobility, m.king_safety), (130, 70, 70));
    // Every pair of presets differs.
    for (i, x) in personality::ALL.iter().enumerate() {
        for y in &personality::ALL[i + 1..] {
            assert_ne!(x.weights, y.weights, "{} {}", x.name, y.name);
        }
    }
}

fn best_moves(p: &Personality) -> Vec<String> {
    POSITIONS
        .iter()
        .map(|fen| {
            let pos = Position::from_fen(fen).unwrap();
            let mut engine = AlphaBeta::with_weights(p.weights).with_candidate_count(1);
            engine
                .think(&pos, Limits::depth(4), &mut |_| {})
                .best_move
                .to_uci()
        })
        .collect()
}

/// The behavioural difference: on the fixed position set, each preset
/// chooses a different move from `balanced` in some positions, and the
/// aggressive and positional presets differ from each other.
#[test]
fn personalities_choose_different_moves() {
    let moves: Vec<Vec<String>> = personality::ALL.iter().map(best_moves).collect();
    let differ = |a: &[String], b: &[String]| a.iter().zip(b).filter(|(x, y)| x != y).count();
    for (i, p) in personality::ALL.iter().enumerate().skip(1) {
        let d = differ(&moves[0], &moves[i]);
        eprintln!(
            "{} vs balanced: {d}/{} positions differ",
            p.name,
            POSITIONS.len()
        );
        assert!(d > 0, "{} plays like balanced", p.name);
    }
    let d = differ(&moves[1], &moves[2]);
    eprintln!(
        "aggressive vs positional: {d}/{} positions differ",
        POSITIONS.len()
    );
    assert!(d > 0);
}

#[test]
fn specs_build_engines_with_the_personality() {
    let pos = Position::from_fen(POSITIONS[4]).unwrap();
    for p in &personality::ALL {
        for spec in [EngineSpec::AlphaBeta(p), EngineSpec::Mcts(p)] {
            assert_eq!(spec.personality(), Some(p));
            let mut engine = spec.build();
            let t = engine.think(&pos, Limits::depth(2), &mut |_| {});
            assert!(pos.is_legal(t.best_move), "{spec}");
            // The breakdown is computed with the personality's weights.
            assert_eq!(
                t.eval_breakdown,
                engine::breakdown(&pos, &p.weights),
                "{spec}"
            );
        }
    }
}
