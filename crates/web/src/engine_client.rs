//! The UI side of the engine worker: request ids, dropping stale replies,
//! cancelling a search by terminating the worker (see the [`worker`] crate
//! docs on cancellation), and turning a worker that fails or never answers
//! into an error reply.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use engine::Limits;
use worker::{EngineWorker, FromWorker, ThinkRequest, ToWorker};

/// Extra time, on top of the search's time limit, before a request that
/// got no answer counts as failed. Covers loading the worker (download and
/// compile) on a slow connection.
const ANSWER_GRACE: Duration = Duration::from_secs(15);

/// How long to wait for the answer to a search with `limits` before giving
/// up, or `None` if the search has no time limit.
pub fn answer_deadline(limits: &Limits) -> Option<Duration> {
    limits
        .max_time_ms
        .map(|ms| Duration::from_millis(ms) + ANSWER_GRACE)
}

/// Which request the UI is waiting for. Pure bookkeeping, tested natively.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RequestTracker {
    next_id: u32,
    awaited: Option<u32>,
}

impl RequestTracker {
    /// Starts a new request and returns its id; replies to any earlier
    /// request become stale.
    pub fn begin(&mut self) -> u32 {
        self.next_id = self.next_id.wrapping_add(1);
        self.awaited = Some(self.next_id);
        self.next_id
    }

    /// The id of the outstanding request, if any.
    pub fn awaited(&self) -> Option<u32> {
        self.awaited
    }

    /// True if a reply with `id` answers the request the UI waits for.
    pub fn is_current(&self, id: u32) -> bool {
        self.awaited == Some(id)
    }

    /// True while a request is outstanding.
    pub fn is_busy(&self) -> bool {
        self.awaited.is_some()
    }

    /// Accepts a reply: returns false for stale ones, and marks the request
    /// finished when `msg` is its final reply.
    pub fn accept(&mut self, msg: &FromWorker) -> bool {
        if msg.id().is_none_or(|id| !self.is_current(id)) {
            return false;
        }
        if !matches!(msg, FromWorker::Update { .. }) {
            self.awaited = None;
        }
        true
    }

    /// Forgets the outstanding request; returns true if there was one.
    pub fn cancel(&mut self) -> bool {
        self.awaited.take().is_some()
    }
}

/// Owns the engine worker. The worker is spawned on first use and
/// respawned after a cancel or a failure; replies reach `on_reply` only if
/// they answer the current request. A failure (the worker did not load,
/// crashed, or did not answer in time) reaches `on_reply` as a
/// [`FromWorker::Error`] for the current request.
pub struct EngineClient {
    inner: Rc<Inner>,
}

struct Inner {
    tracker: RefCell<RequestTracker>,
    worker: RefCell<Option<EngineWorker>>,
    /// The worker broke: replace it before the next request.
    broken: Cell<bool>,
    on_reply: Box<dyn Fn(FromWorker)>,
}

impl Inner {
    /// Passes `msg` on if it answers the current request.
    fn reply(&self, msg: FromWorker) {
        // Release the borrow before the handler runs.
        let current = self.tracker.borrow_mut().accept(&msg);
        if current {
            (self.on_reply)(msg);
        }
    }

    /// The worker broke: fail the outstanding request, if any, and use a
    /// new worker from the next request on.
    fn fail(&self, message: String) {
        self.broken.set(true);
        let awaited = self.tracker.borrow().awaited();
        if let Some(id) = awaited {
            self.reply(FromWorker::Error { id, message });
        }
    }
}

impl EngineClient {
    /// A client that passes current replies to `on_reply` (on the UI
    /// thread). No worker is started yet.
    pub fn new(on_reply: impl Fn(FromWorker) + 'static) -> EngineClient {
        EngineClient {
            inner: Rc::new(Inner {
                tracker: RefCell::default(),
                worker: RefCell::new(None),
                broken: Cell::new(false),
                on_reply: Box::new(on_reply),
            }),
        }
    }

    /// True while a search is running.
    pub fn is_busy(&self) -> bool {
        self.inner.tracker.borrow().is_busy()
    }

    /// Asks the worker to search: `make` builds the request for the id it
    /// is given. Any earlier request's replies are ignored from now on.
    pub fn think(&self, make: impl FnOnce(u32) -> ThinkRequest) {
        let id = self.inner.tracker.borrow_mut().begin();
        let request = make(id);
        if let Some(deadline) = answer_deadline(&request.limits) {
            let inner = Rc::downgrade(&self.inner);
            leptos::prelude::set_timeout(
                move || {
                    let Some(inner) = inner.upgrade() else { return };
                    if inner.tracker.borrow().is_current(id) {
                        // Stop the silent worker (e.g. it never loaded).
                        inner.worker.borrow_mut().take();
                        inner.fail("the engine did not answer in time".to_owned());
                    }
                },
                deadline,
            );
        }
        self.send(ToWorker::Think(request));
    }

    /// Stops the running search, if any, by terminating the worker (a
    /// fresh one is spawned for the next request).
    pub fn cancel(&self) {
        if self.inner.tracker.borrow_mut().cancel() {
            self.inner.worker.borrow_mut().take();
        }
    }

    /// Starts a new game: cancels a running search, otherwise tells the
    /// idle worker to clear its engine state.
    pub fn new_game(&self) {
        if self.is_busy() {
            self.cancel();
        } else if let Some(worker) = self.inner.worker.borrow().as_ref() {
            worker.send(ToWorker::NewGame);
        }
    }

    fn send(&self, msg: ToWorker) {
        let mut slot = self.inner.worker.borrow_mut();
        if self.inner.broken.replace(false) {
            slot.take();
        }
        if slot.is_none() {
            match self.spawn() {
                Ok(worker) => *slot = Some(worker),
                Err(e) => {
                    drop(slot);
                    self.inner
                        .fail(format!("cannot start the engine worker: {e}"));
                    return;
                }
            }
        }
        if let Some(worker) = slot.as_ref() {
            worker.send(msg);
        }
    }

    fn spawn(&self) -> Result<EngineWorker, String> {
        // Weak: the worker's handlers must not keep the client alive.
        let on_message: Weak<Inner> = Rc::downgrade(&self.inner);
        let on_error = Weak::clone(&on_message);
        EngineWorker::spawn(
            move |msg| {
                if let Some(inner) = on_message.upgrade() {
                    inner.reply(msg);
                }
            },
            move |message| {
                if let Some(inner) = on_error.upgrade() {
                    inner.fail(message);
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chess_core::Move;
    use engine::Thought;

    fn thought() -> Thought {
        Thought {
            best_move: Move::NULL,
            score_cp: 0,
            mate_in: None,
            depth: 1,
            nodes: 1,
            time_ms: 1,
            eval_breakdown: Vec::new(),
            principal_variation: Vec::new(),
            candidates: Vec::new(),
            opponent_read: None,
            summary: String::new(),
        }
    }

    #[test]
    fn tracks_current_request() {
        let mut t = RequestTracker::default();
        assert!(!t.is_busy());
        let a = t.begin();
        assert!(t.is_busy());
        let update = FromWorker::Update {
            id: a,
            thought: thought(),
        };
        assert!(t.accept(&update));
        assert!(t.is_busy(), "updates do not finish a request");
        let b = t.begin();
        assert_ne!(a, b);
        let stale = FromWorker::Done {
            id: a,
            thought: thought(),
        };
        assert!(!t.accept(&stale));
        assert!(t.is_busy());
        let err = FromWorker::Error {
            id: b,
            message: "bad".to_owned(),
        };
        assert!(t.accept(&err));
        assert!(!t.is_busy());
        // Nothing awaited: everything is stale.
        assert!(!t.accept(&err));
        assert_eq!(t.awaited(), None);
        // `Ready` never answers a request.
        let c = t.begin();
        assert_eq!(t.awaited(), Some(c));
        assert!(!t.accept(&FromWorker::Ready));
        assert!(t.is_busy());
    }

    #[test]
    fn answer_deadline_covers_search_time_and_loading() {
        assert_eq!(
            answer_deadline(&Limits::for_level(10)),
            Some(Duration::from_millis(2000) + ANSWER_GRACE)
        );
        assert_eq!(answer_deadline(&Limits::depth(4)), None);
    }

    #[test]
    fn cancel_makes_replies_stale() {
        let mut t = RequestTracker::default();
        let id = t.begin();
        assert!(t.cancel());
        assert!(!t.cancel());
        let done = FromWorker::Done {
            id,
            thought: thought(),
        };
        assert!(!t.accept(&done));
    }
}
