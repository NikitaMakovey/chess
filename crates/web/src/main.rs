//! # web
//!
//! Explainable Chess in the browser: a Leptos client-side-rendered app,
//! built with Trunk (`trunk serve` / `trunk build --release` in this
//! directory). The engine runs in a Web Worker (the [`worker`] crate) so
//! the UI never blocks.
//!
//! * [`model`]: the game model and per-ply thinking (pure, unit-tested
//!   natively); [`review`]: eval series, swings and mistake marks;
//!   [`thinking`]: what the thinking panel and arrows show; [`watch`]:
//!   Watch mode's play/pause/step/speed state machine. All pure.
//! * [`share`]: share links (URL query and fragment, PGN compression);
//!   [`storage`]: what is kept in `localStorage`. Both pure.
//! * [`engine_client`]: request ids and cancellation for a worker.
//! * [`app`], [`board`], [`panel`] and [`graph`]: the Leptos components.
//! * [`pieces`]: the project's piece images; [`browser`]: small web helpers.
//!
//! The crate compiles natively too (for `cargo clippy` / `cargo test`), but
//! the app itself only runs in the browser.

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod app;
mod board;
mod browser;
mod engine_client;
mod graph;
mod model;
mod panel;
mod pieces;
mod review;
mod share;
mod storage;
mod thinking;
mod watch;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
