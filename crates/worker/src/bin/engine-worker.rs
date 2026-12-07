//! Entry point of the engine Web Worker, built by Trunk with
//! `<link data-trunk rel="rust" data-type="worker" data-bin="engine-worker" ...>`.
//! See the `worker` library docs.

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

fn main() {
    // Only meaningful inside a browser worker; natively this binary does
    // nothing (it is built there only by workspace-wide cargo commands).
    #[cfg(target_arch = "wasm32")]
    if let Err(e) = worker::run() {
        web_sys::console::error_2(&"engine worker failed to start:".into(), &e);
    }
}
