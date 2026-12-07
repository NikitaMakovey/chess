//! `EngineSpec`: parsing, display, serde and building.

use chess_core::Position;
use engine::{EngineSpec, Limits, SpecError};

#[test]
fn parse_display_round_trip() {
    for s in ["random", "alphabeta"] {
        let spec: EngineSpec = s.parse().unwrap();
        assert_eq!(spec.to_string(), s);
        assert_eq!(spec.to_string().parse::<EngineSpec>().unwrap(), spec);
    }
    assert_eq!("random".parse(), Ok(EngineSpec::Random));
    assert_eq!("alphabeta".parse(), Ok(EngineSpec::AlphaBeta));
}

#[test]
fn parse_errors() {
    assert_eq!("".parse::<EngineSpec>(), Err(SpecError::Empty));
    assert_eq!(
        "stockfish".parse::<EngineSpec>(),
        Err(SpecError::UnknownEngine("stockfish".into()))
    );
    assert_eq!(
        "AlphaBeta".parse::<EngineSpec>(),
        Err(SpecError::UnknownEngine("AlphaBeta".into()))
    );
    let err = "alphabeta:aggressive".parse::<EngineSpec>().unwrap_err();
    assert_eq!(err, SpecError::UnknownPersonality("aggressive".into()));
    assert_eq!(
        err.to_string(),
        "unknown personality 'aggressive' (available: none yet)"
    );
    assert_eq!(
        "random:x".parse::<EngineSpec>(),
        Err(SpecError::NoPersonalities("random".into()))
    );
    assert!(
        "mcts"
            .parse::<EngineSpec>()
            .unwrap_err()
            .to_string()
            .contains("unknown engine 'mcts'")
    );
}

#[test]
fn serde_as_string() {
    let json = serde_json::to_string(&EngineSpec::AlphaBeta).unwrap();
    assert_eq!(json, "\"alphabeta\"");
    let back: EngineSpec = serde_json::from_str("\"random\"").unwrap();
    assert_eq!(back, EngineSpec::Random);
    assert!(serde_json::from_str::<EngineSpec>("\"alphabeta:x\"").is_err());
}

#[test]
fn build_plays_legal_moves() {
    let pos = Position::startpos();
    for spec in [EngineSpec::Random, EngineSpec::AlphaBeta] {
        let mut engine = spec.build();
        let t = engine.think(&pos, Limits::depth(1), &mut |_| {});
        assert!(pos.is_legal(t.best_move), "{spec}");
    }
}

#[test]
fn seeded_random_is_reproducible() {
    let pos = Position::startpos();
    let line = |seed| {
        let mut e = EngineSpec::Random.build_with_seed(seed);
        let mut p = pos;
        let mut moves = Vec::new();
        for _ in 0..10 {
            let m = e.think(&p, Limits::default(), &mut |_| {}).best_move;
            moves.push(m);
            p = p.with_move(m);
        }
        moves
    };
    assert_eq!(line(7), line(7));
    assert_ne!(line(7), line(8));
}
