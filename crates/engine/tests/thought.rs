//! Serde round trips of the engine's output types.

use chess_core::Position;
use engine::{AlphaBeta, Engine, Limits, Thought};

#[test]
fn thought_json_round_trip() {
    let pos =
        Position::from_fen("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1")
            .unwrap();
    let mut e = AlphaBeta::new();
    let t = e.think(&pos, Limits::depth(3), &mut |_| {});
    assert!(!t.eval_breakdown.is_empty());
    assert!(!t.principal_variation.is_empty());
    let json = serde_json::to_string(&t).unwrap();
    let back: Thought = serde_json::from_str(&json).unwrap();
    assert_eq!(back, t);

    let limits = Limits::for_level(4);
    let json = serde_json::to_string(&limits).unwrap();
    assert_eq!(serde_json::from_str::<Limits>(&json).unwrap(), limits);
}
