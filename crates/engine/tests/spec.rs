//! `EngineSpec`: parsing, display, serde and building.

use chess_core::Position;
use engine::{EngineSpec, Limits, SpecError, personality};

#[test]
fn parse_display_round_trip() {
    for s in [
        "random",
        "alphabeta",
        "alphabeta:aggressive",
        "alphabeta:positional",
        "alphabeta:materialist",
        "mcts",
        "mcts:aggressive",
        "mcts:positional",
        "mcts:materialist",
    ] {
        let spec: EngineSpec = s.parse().unwrap();
        assert_eq!(spec.to_string(), s);
        assert_eq!(spec.to_string().parse::<EngineSpec>().unwrap(), spec);
    }
    assert_eq!("random".parse(), Ok(EngineSpec::Random));
    assert_eq!("alphabeta".parse(), Ok(EngineSpec::ALPHABETA));
    assert_eq!("mcts".parse(), Ok(EngineSpec::MCTS));
    assert_eq!(
        "mcts:positional".parse(),
        Ok(EngineSpec::Mcts(&personality::POSITIONAL))
    );
    // The default personality may be named; it is omitted when displayed.
    for (s, shown) in [
        ("alphabeta:balanced", "alphabeta"),
        ("mcts:balanced", "mcts"),
    ] {
        let spec: EngineSpec = s.parse().unwrap();
        assert_eq!(spec.to_string(), shown);
        assert_eq!(spec.personality(), Some(&personality::BALANCED));
    }
    // Every preset parses for both engines.
    for p in &personality::ALL {
        assert_eq!(
            format!("alphabeta:{}", p.name).parse(),
            Ok(EngineSpec::AlphaBeta(p))
        );
        assert_eq!(format!("mcts:{}", p.name).parse(), Ok(EngineSpec::Mcts(p)));
    }
    assert_eq!(EngineSpec::Random.engine_name(), "random");
    assert_eq!(EngineSpec::Random.personality(), None);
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
    let err = "alphabeta:reckless".parse::<EngineSpec>().unwrap_err();
    assert_eq!(err, SpecError::UnknownPersonality("reckless".into()));
    assert_eq!(
        err.to_string(),
        "unknown personality 'reckless' (available: balanced, aggressive, positional, materialist)"
    );
    assert_eq!(
        "mcts:".parse::<EngineSpec>(),
        Err(SpecError::UnknownPersonality(String::new()))
    );
    assert_eq!(
        "mcts:Aggressive".parse::<EngineSpec>(),
        Err(SpecError::UnknownPersonality("Aggressive".into()))
    );
    assert_eq!(
        "random:x".parse::<EngineSpec>(),
        Err(SpecError::NoPersonalities("random".into()))
    );
    assert_eq!(
        "random:balanced".parse::<EngineSpec>(),
        Err(SpecError::NoPersonalities("random".into()))
    );
    assert_eq!(
        "uct".parse::<EngineSpec>().unwrap_err().to_string(),
        "unknown engine 'uct' (available: random, alphabeta, mcts)"
    );
}

#[test]
fn serde_as_string() {
    let json = serde_json::to_string(&EngineSpec::ALPHABETA).unwrap();
    assert_eq!(json, "\"alphabeta\"");
    let back: EngineSpec = serde_json::from_str("\"random\"").unwrap();
    assert_eq!(back, EngineSpec::Random);
    assert!(serde_json::from_str::<EngineSpec>("\"alphabeta:x\"").is_err());
    let spec = EngineSpec::Mcts(&personality::AGGRESSIVE);
    let json = serde_json::to_string(&spec).unwrap();
    assert_eq!(json, "\"mcts:aggressive\"");
    assert_eq!(serde_json::from_str::<EngineSpec>(&json).unwrap(), spec);
}

#[test]
fn build_plays_legal_moves() {
    let pos = Position::startpos();
    for spec in [EngineSpec::Random, EngineSpec::ALPHABETA, EngineSpec::MCTS] {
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
