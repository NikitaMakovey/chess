//! The random engine.

use chess_core::{Game, Position};
use engine::{Engine, Limits, RandomEngine};

#[test]
fn random_engine_always_plays_legal_moves() {
    let mut engine = RandomEngine::new(42);
    let mut plies = 0;
    for _ in 0..20 {
        let mut game = Game::new();
        while game.outcome().is_none() {
            let pos = *game.position();
            let t = engine.think(&pos, Limits::default(), &mut |_| {});
            assert!(
                pos.is_legal(t.best_move),
                "{} in {}",
                t.best_move,
                pos.to_fen()
            );
            assert_eq!(t.depth, 0);
            assert_eq!(t.summary, "Random move");
            game.push(t.best_move).unwrap();
            plies += 1;
        }
        // Game over: no move, or the engine still finds a legal one (e.g.
        // a draw by rule with moves left).
        let pos = *game.position();
        let t = engine.think(&pos, Limits::default(), &mut |_| {});
        assert!(t.best_move.is_null() == pos.legal_moves().is_empty());
    }
    assert!(plies > 1000);
}

#[test]
fn random_engine_is_deterministic_per_seed() {
    let pos = Position::startpos();
    let moves = |seed| {
        let mut e = RandomEngine::new(seed);
        (0..30)
            .map(|_| e.think(&pos, Limits::default(), &mut |_| {}).best_move)
            .collect::<Vec<_>>()
    };
    assert_eq!(moves(1), moves(1));
    assert_ne!(moves(1), moves(2));
    let mut d = RandomEngine::default();
    assert_eq!(d.name(), "Random");
    let first = d.think(&pos, Limits::default(), &mut |_| {}).best_move;
    assert_eq!(
        first,
        RandomEngine::new(RandomEngine::DEFAULT_SEED)
            .think(&pos, Limits::default(), &mut |_| {})
            .best_move
    );
}
