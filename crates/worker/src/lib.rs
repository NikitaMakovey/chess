//! # worker
//!
//! Runs the chess [`engine`] in a dedicated Web Worker so the UI thread never
//! blocks, using plain [`web_sys::Worker`] messaging and Trunk's worker
//! support.
//!
//! * [`protocol`]: the serde messages, [`ToWorker`] and [`FromWorker`], and
//!   their postcard [`encode`] / [`decode`].
//! * [`Session`]: the worker's logic (engine state across requests),
//!   independent of the browser and unit-tested natively.
//! * [`run`]: the worker's entry point; the `engine-worker` binary calls it.
//! * [`EngineWorker`]: the UI's handle to a worker: spawn, send, and
//!   terminate on drop.
//!
//! ## Building with Trunk
//!
//! The web app's `index.html` builds the worker binary next to the app:
//!
//! ```html
//! <link data-trunk rel="rust" href="../worker/Cargo.toml" data-type="worker"
//!       data-bin="engine-worker" data-bindgen-target="no-modules" data-loader-shim />
//! ```
//!
//! Trunk then emits `engine-worker.js`, `engine-worker_bg.wasm` and
//! `engine-worker_loader.js` (worker files are never content-hashed), and
//! [`EngineWorker::spawn`] loads [`LOADER_PATH`] as a classic (non-module)
//! worker.
//!
//! ## Protocol
//!
//! Once loaded, the worker sends [`FromWorker::Ready`] (the UI queues
//! requests until then). The UI sends [`ToWorker::Think`] with an `id` it
//! chooses; the worker answers with one [`FromWorker::Update`] per completed
//! search depth, then one [`FromWorker::Done`] (or a single
//! [`FromWorker::Error`]), all carrying that `id`. Requests are served one at
//! a time, in order. The engine and its state (transposition table, the
//! memory behind [`Thought::opponent_read`](engine::Thought::opponent_read))
//! live across requests until [`ToWorker::NewGame`] or a request for another
//! engine.
//!
//! ## Cancellation
//!
//! A search runs synchronously inside the worker, so the worker cannot read
//! a "stop" message until the search ends. To cancel (undo, new game), drop
//! the [`EngineWorker`]: that calls `Worker.terminate()`, which stops the
//! search at once, and a new worker is spawned for the next request. The UI
//! should also discard replies whose [`FromWorker::id`] is not the id it is
//! waiting for.
//!
//! ```ignore
//! // UI side (wasm only).
//! let worker = EngineWorker::spawn(
//!     move |msg| match msg {
//!         FromWorker::Update { id, thought } if id == current_id() => show(thought),
//!         FromWorker::Done { id, thought } if id == current_id() => play(thought.best_move),
//!         FromWorker::Error { id, message } if id == current_id() => report(message),
//!         _ => {} // stale reply
//!     },
//!     move |failure| report(failure), // did not load, crashed, ...
//! )?;
//! worker.send(ToWorker::Think(request));
//! drop(worker); // cancel: terminates the search; spawn a fresh worker next time
//! ```

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod engine_worker;
pub mod protocol;
mod session;

pub use engine_worker::{EngineWorker, LOADER_PATH, run};
pub use protocol::{FromWorker, ThinkRequest, ToWorker, decode, encode};
pub use session::Session;
