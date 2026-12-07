//! The worker's logic, free of any browser API so it is tested natively.

use core::fmt;

use chess_core::Position;
use engine::{Engine, EngineSpec};

use crate::protocol::{FromWorker, ThinkRequest, ToWorker};

/// The engine state a worker keeps between requests.
///
/// The engine is built on the first [`ToWorker::Think`] and kept (with its
/// transposition table and game memory) for later requests with the same
/// [`EngineSpec`] and seed; a request with a different one replaces it.
#[derive(Default)]
pub struct Session {
    engine: Option<Loaded>,
}

/// The current engine and what it was built from.
struct Loaded {
    spec: EngineSpec,
    seed: u64,
    engine: Box<dyn Engine + Send>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let engine = self.engine.as_ref().map(|l| (l.spec, l.seed));
        f.debug_struct("Session").field("engine", &engine).finish()
    }
}

impl Session {
    /// A session with no engine yet.
    pub fn new() -> Session {
        Session::default()
    }

    /// Handles one message, passing every reply to `emit` as soon as it is
    /// produced (search updates are emitted while the search runs).
    pub fn handle(&mut self, msg: ToWorker, emit: &mut dyn FnMut(FromWorker)) {
        match msg {
            ToWorker::Think(req) => self.think(req, emit),
            ToWorker::NewGame => {
                if let Some(loaded) = &mut self.engine {
                    loaded.engine.new_game();
                }
            }
        }
    }

    fn think(&mut self, req: ThinkRequest, emit: &mut dyn FnMut(FromWorker)) {
        let id = req.id;
        let pos = match Position::from_fen(&req.fen) {
            Ok(pos) => pos,
            Err(e) => {
                let message = format!("invalid FEN '{}': {e}", req.fen);
                emit(FromWorker::Error { id, message });
                return;
            }
        };
        let engine = self.engine_for(req.engine, req.seed);
        engine.set_history(&req.history);
        let thought = engine.think(&pos, req.limits, &mut |t| {
            emit(FromWorker::Update {
                id,
                thought: t.clone(),
            });
        });
        emit(FromWorker::Done { id, thought });
    }

    /// The engine for `spec` and `seed`, building it if needed.
    fn engine_for(&mut self, spec: EngineSpec, seed: u64) -> &mut dyn Engine {
        let current = matches!(&self.engine, Some(l) if l.spec == spec && l.seed == seed);
        if !current {
            self.engine = None;
        }
        let loaded = self.engine.get_or_insert_with(|| Loaded {
            spec,
            seed,
            engine: spec.build_with_seed(seed),
        });
        loaded.engine.as_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chess_core::{Game, Move};
    use engine::Limits;

    fn request(id: u32, game: &Game, engine: EngineSpec, limits: Limits) -> ToWorker {
        let keys = game.hash_history();
        ToWorker::Think(ThinkRequest {
            id,
            fen: game.position().to_fen(),
            history: keys[..keys.len() - 1].to_vec(),
            engine,
            limits,
            seed: 7,
        })
    }

    fn run(session: &mut Session, msg: ToWorker) -> Vec<FromWorker> {
        let mut out = Vec::new();
        session.handle(msg, &mut |m| out.push(m));
        out
    }

    #[test]
    fn think_streams_updates_then_done() {
        let mut session = Session::new();
        let game = Game::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
        let out = run(
            &mut session,
            request(3, &game, EngineSpec::ALPHABETA, Limits::depth(3)),
        );
        let (last, updates) = out.split_last().unwrap();
        assert_eq!(updates.len(), 3, "one update per depth");
        for (i, u) in updates.iter().enumerate() {
            match u {
                FromWorker::Update { id: 3, thought } => assert_eq!(thought.depth as usize, i + 1),
                other => panic!("expected update, got {other:?}"),
            }
        }
        match last {
            FromWorker::Done { id: 3, thought } => {
                assert_eq!(thought.best_move.to_uci(), "d1d8");
                assert_eq!(thought.mate_in, Some(1));
            }
            other => panic!("expected done, got {other:?}"),
        }
    }

    #[test]
    fn mcts_with_a_personality_through_the_protocol() {
        let mut session = Session::new();
        let game = Game::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
        let spec: EngineSpec = "mcts:aggressive".parse().unwrap();
        // The spec survives the wire encoding.
        let msg = request(1, &game, spec, Limits::nodes(500));
        let bytes = postcard::to_stdvec(&msg).unwrap();
        let msg: ToWorker = postcard::from_bytes(&bytes).unwrap();
        let out = run(&mut session, msg);
        // The mate is proven within a few iterations, which ends the
        // search before its first streamed update.
        let last = out.last().unwrap();
        match last {
            FromWorker::Done { id: 1, thought } => {
                assert_eq!(thought.best_move.to_uci(), "d1d8");
                assert_eq!(thought.mate_in, Some(1));
                assert!(thought.nodes < 500);
                assert!(thought.summary.contains("MCTS prefers"));
            }
            other => panic!("expected done, got {other:?}"),
        }
    }

    #[test]
    fn invalid_fen_is_an_error() {
        let mut session = Session::new();
        let out = run(
            &mut session,
            ToWorker::Think(ThinkRequest {
                id: 9,
                fen: "not a fen".into(),
                history: Vec::new(),
                engine: EngineSpec::Random,
                limits: Limits::default(),
                seed: 0,
            }),
        );
        assert_eq!(out.len(), 1);
        assert!(
            matches!(&out[0], FromWorker::Error { id: 9, message } if message.contains("not a fen"))
        );
    }

    #[test]
    fn no_legal_move_gives_null_move() {
        let mut session = Session::new();
        let mut game = Game::new();
        for san in ["f3", "e5", "g4", "Qh4#"] {
            game.push_san(san).unwrap();
        }
        let out = run(
            &mut session,
            request(1, &game, EngineSpec::ALPHABETA, Limits::depth(2)),
        );
        match out.last() {
            Some(FromWorker::Done { thought, .. }) => assert_eq!(thought.best_move, Move::NULL),
            other => panic!("expected done, got {other:?}"),
        }
    }

    #[test]
    fn engine_is_kept_across_requests_and_rebuilt_on_change() {
        let mut session = Session::new();
        let mut game = Game::new();
        let limits = Limits::depth(2);
        let out = run(
            &mut session,
            request(1, &game, EngineSpec::ALPHABETA, limits),
        );
        let Some(FromWorker::Done { thought, .. }) = out.last() else {
            panic!("expected done");
        };
        game.push(thought.best_move).unwrap();
        game.push(game.position().legal_moves()[0]).unwrap();

        // Same engine: it remembers its last move, so it reads the reply.
        let out = run(
            &mut session,
            request(2, &game, EngineSpec::ALPHABETA, limits),
        );
        let Some(FromWorker::Done { thought, .. }) = out.last() else {
            panic!("expected done");
        };
        assert!(thought.opponent_read.is_some());

        // A new game forgets that memory.
        run(&mut session, ToWorker::NewGame);
        let out = run(
            &mut session,
            request(3, &game, EngineSpec::ALPHABETA, limits),
        );
        let Some(FromWorker::Done { thought, .. }) = out.last() else {
            panic!("expected done");
        };
        assert!(thought.opponent_read.is_none());

        // Switching engines builds the new one.
        let out = run(&mut session, request(4, &game, EngineSpec::Random, limits));
        let Some(FromWorker::Done { thought, .. }) = out.last() else {
            panic!("expected done");
        };
        assert_eq!(thought.summary, "Random move");
        assert!(format!("{session:?}").contains("Random"));
    }
}
