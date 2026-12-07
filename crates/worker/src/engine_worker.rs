//! The browser side of the worker: [`run`] is the worker's entry point and
//! [`EngineWorker`] is the UI's handle to it. Both use plain
//! [`web_sys::Worker`] messaging (as in Trunk's web worker example), with
//! the [`protocol`](crate::protocol) messages encoded by
//! [`encode`](crate::protocol::encode).

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::Uint8Array;
use serde::Serialize;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{DedicatedWorkerGlobalScope, ErrorEvent, Event, MessageEvent, Worker};

use crate::protocol::{FromWorker, ToWorker, decode, encode};
use crate::session::Session;

/// Path of the loader script Trunk emits for the `engine-worker` binary
/// (`data-loader-shim`), relative to the page.
pub const LOADER_PATH: &str = "./engine-worker_loader.js";

/// The worker's entry point (called by the `engine-worker` binary): serves
/// requests with a [`Session`] and announces itself with
/// [`FromWorker::Ready`].
///
/// Browser-only: it fails outside a dedicated worker.
pub fn run() -> Result<(), JsValue> {
    let scope: DedicatedWorkerGlobalScope = js_sys::global().dyn_into()?;
    let out = scope.clone();
    let mut session = Session::new();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        let bytes = Uint8Array::new(&ev.data()).to_vec();
        match decode::<ToWorker>(&bytes) {
            // Replies are posted as they are produced, so search updates
            // reach the UI while the (blocking) search is still running.
            Ok(msg) => session.handle(msg, &mut |reply| post(&out, &reply)),
            Err(e) => web_sys::console::error_1(&format!("engine worker: bad message: {e}").into()),
        }
    });
    scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    // The handler lives as long as the worker.
    on_message.forget();
    post(&scope, &FromWorker::Ready);
    Ok(())
}

/// Posts `msg` to the UI (errors can only be logged).
fn post(scope: &DedicatedWorkerGlobalScope, msg: &FromWorker) {
    let sent = to_js(msg).and_then(|data| scope.post_message(&data));
    if let Err(e) = sent {
        web_sys::console::error_2(&"engine worker: cannot post reply:".into(), &e);
    }
}

fn to_js(msg: &impl Serialize) -> Result<JsValue, JsValue> {
    let bytes = encode(msg).map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(Uint8Array::from(bytes.as_slice()).into())
}

/// The UI's handle to one engine worker.
///
/// Requests sent before the worker is [ready](FromWorker::Ready) are queued.
/// Dropping the handle terminates the worker at once, even in the middle
/// of a search: that is how a search is cancelled (see the
/// [crate docs](crate#cancellation)).
pub struct EngineWorker {
    worker: Worker,
    /// `Some` until the worker is ready.
    pending: Rc<RefCell<Option<Vec<ToWorker>>>>,
    on_error: Rc<dyn Fn(String)>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(Event)>,
}

impl EngineWorker {
    /// Starts the worker from Trunk's loader shim ([`LOADER_PATH`]).
    /// Replies (other than [`FromWorker::Ready`]) go to `on_message`;
    /// failures (the worker could not load, crashed, or sent something
    /// unreadable) go to `on_error`. Both run on the UI thread.
    pub fn spawn(
        on_message: impl Fn(FromWorker) + 'static,
        on_error: impl Fn(String) + 'static,
    ) -> Result<EngineWorker, String> {
        let worker = Worker::new(LOADER_PATH).map_err(|e| describe(&e))?;
        let pending: Rc<RefCell<Option<Vec<ToWorker>>>> = Rc::new(RefCell::new(Some(Vec::new())));
        let on_error: Rc<dyn Fn(String)> = Rc::new(on_error);

        let on_message = {
            let worker = worker.clone();
            let pending = Rc::clone(&pending);
            let on_error = Rc::clone(&on_error);
            Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
                let bytes = Uint8Array::new(&ev.data()).to_vec();
                match decode::<FromWorker>(&bytes) {
                    Ok(FromWorker::Ready) => {
                        let queued = pending.borrow_mut().take().unwrap_or_default();
                        for msg in queued {
                            if let Err(e) = post_to(&worker, &msg) {
                                on_error(e);
                            }
                        }
                    }
                    Ok(reply) => on_message(reply),
                    Err(e) => on_error(format!("unreadable reply from the engine: {e}")),
                }
            })
        };
        let error_handler = {
            let on_error = Rc::clone(&on_error);
            Closure::<dyn FnMut(Event)>::new(move |ev: Event| {
                // A script that fails to load gives a plain `Event`; an
                // uncaught exception (e.g. a panic) gives an `ErrorEvent`.
                let message = ev
                    .dyn_ref::<ErrorEvent>()
                    .map(ErrorEvent::message)
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "the engine worker failed to load".to_owned());
                on_error(message);
            })
        };
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(error_handler.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(error_handler.as_ref().unchecked_ref()));
        Ok(EngineWorker {
            worker,
            pending,
            on_error,
            _on_message: on_message,
            _on_error: error_handler,
        })
    }

    /// Sends `msg` now, or once the worker is ready. Failures go to the
    /// `on_error` callback.
    pub fn send(&self, msg: ToWorker) {
        if let Some(queue) = self.pending.borrow_mut().as_mut() {
            queue.push(msg);
            return;
        }
        if let Err(e) = post_to(&self.worker, &msg) {
            (self.on_error)(e);
        }
    }
}

impl Drop for EngineWorker {
    fn drop(&mut self) {
        // Detach the handlers before their closures are freed.
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.set_onmessageerror(None);
        self.worker.terminate();
    }
}

fn post_to(worker: &Worker, msg: &ToWorker) -> Result<(), String> {
    to_js(msg)
        .and_then(|data| worker.post_message(&data))
        .map_err(|e| describe(&e))
}

/// A readable message for a JS error value.
fn describe(e: &JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"))
}
