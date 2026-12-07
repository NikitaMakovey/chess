//! Messages between the UI thread and the engine worker.
//!
//! Both enums are plain serde types, sent through `postMessage` as postcard
//! bytes ([`encode`] / [`decode`]). They compile natively, so the web crate
//! can use them in native unit tests.

use engine::{EngineSpec, Limits, Thought};
use serde::{Deserialize, Serialize};

/// A message from the UI to the worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToWorker {
    /// Search a position. The worker answers with zero or more
    /// [`FromWorker::Update`]s followed by exactly one [`FromWorker::Done`]
    /// or [`FromWorker::Error`], all carrying the request's `id`.
    Think(ThinkRequest),
    /// A new game starts: the engine clears its transposition table and
    /// game memory (no reply). Building a different engine (see
    /// [`ThinkRequest::engine`]) or spawning a new worker also starts fresh.
    NewGame,
}

/// One search request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThinkRequest {
    /// Chosen by the UI and echoed in every reply, so the UI can ignore
    /// replies to requests it no longer cares about (after an undo or a new
    /// game).
    pub id: u32,
    /// The position to search, as FEN.
    pub fen: String,
    /// Zobrist keys of the game's positions before `fen`, oldest first, NOT
    /// including `fen`'s own position (for repetition detection), i.e.
    /// [`Game::hash_history`](chess_core::Game::hash_history) without its
    /// last entry.
    pub history: Vec<u64>,
    /// Which engine searches.
    pub engine: EngineSpec,
    /// Search limits, e.g. [`Limits::for_level`].
    pub limits: Limits,
    /// Seed for engines that use randomness. The worker keeps its engine
    /// (and the engine's state) across requests while `engine` and `seed`
    /// stay the same, so keep the seed fixed for a game.
    pub seed: u64,
}

/// A message from the worker to the UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromWorker {
    /// The worker has loaded and listens for requests (sent once, first).
    /// Messages posted to a worker before this are lost, so the UI queues
    /// them until it arrives.
    Ready,
    /// Progress of a running search (one per completed depth).
    Update {
        /// The request's id.
        id: u32,
        /// The engine's current thought.
        thought: Thought,
    },
    /// The search finished; `thought.best_move` is the move to play
    /// ([`Move::NULL`](chess_core::Move::NULL) if the position has no legal
    /// move).
    Done {
        /// The request's id.
        id: u32,
        /// The engine's final thought.
        thought: Thought,
    },
    /// The request could not be served (e.g. invalid FEN).
    Error {
        /// The request's id.
        id: u32,
        /// What went wrong.
        message: String,
    },
}

impl FromWorker {
    /// The id of the request this message answers (`None` for
    /// [`FromWorker::Ready`]).
    pub fn id(&self) -> Option<u32> {
        match self {
            FromWorker::Ready => None,
            FromWorker::Update { id, .. }
            | FromWorker::Done { id, .. }
            | FromWorker::Error { id, .. } => Some(*id),
        }
    }
}

/// Encodes a message for `postMessage` (postcard).
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_stdvec(msg)
}

/// Decodes a message produced by [`encode`].
pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, postcard::Error> {
    postcard::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chess_core::Position;
    use engine::{AlphaBeta, Engine};

    fn round_trip<T: Serialize + for<'de> Deserialize<'de>>(value: &T) -> T {
        decode(&encode(value).unwrap()).unwrap()
    }

    fn thought() -> Thought {
        let pos = Position::from_fen("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1").unwrap();
        AlphaBeta::new().think(&pos, Limits::depth(3), &mut |_| {})
    }

    #[test]
    fn to_worker_round_trips() {
        let msgs = [
            ToWorker::Think(ThinkRequest {
                id: 42,
                fen: Position::startpos().to_fen(),
                history: vec![1, u64::MAX, 0xDEAD_BEEF],
                engine: EngineSpec::ALPHABETA,
                limits: Limits::for_level(7),
                seed: 123,
            }),
            ToWorker::Think(ThinkRequest {
                id: 0,
                fen: String::new(),
                history: Vec::new(),
                engine: EngineSpec::Random,
                limits: Limits::default(),
                seed: 0,
            }),
            ToWorker::NewGame,
        ];
        for msg in msgs {
            assert_eq!(round_trip(&msg), msg);
        }
    }

    #[test]
    fn from_worker_round_trips() {
        let thought = thought();
        assert!(!thought.candidates.is_empty());
        let msgs = [
            FromWorker::Update {
                id: 1,
                thought: thought.clone(),
            },
            FromWorker::Done { id: 2, thought },
            FromWorker::Error {
                id: 3,
                message: "bad".into(),
            },
        ];
        for (msg, id) in msgs.into_iter().zip(1..) {
            assert_eq!(msg.id(), Some(id));
            assert_eq!(round_trip(&msg), msg);
        }
        assert_eq!(FromWorker::Ready.id(), None);
        assert_eq!(round_trip(&FromWorker::Ready), FromWorker::Ready);
        assert!(decode::<ToWorker>(&[0xff, 0xff]).is_err());
    }
}
