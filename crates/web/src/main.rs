//! # web
//!
//! Explainable Chess in the browser: a Leptos client-side-rendered app,
//! built with Trunk (`trunk serve` / `trunk build --release` in this
//! directory). The engine runs in a Web Worker (the [`worker`] crate) so
//! the UI never blocks.
//!
//! * [`model`]: the game model (pure, unit-tested natively).
//! * [`engine_client`]: request ids and cancellation for the worker.
//! * [`app`] and [`board`]: the Leptos components.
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
mod model;
mod pieces;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
