//! Request tickets that carry one live agent call to the UI thread and its reply back.
//!
//! The caller (the waiter, on a blocking pool thread) sends a [`Ticket`] to the
//! app with [`call`] and waits. Exactly one side settles the ticket, by one
//! compare-and-swap from Pending:
//!
//! - the UI [claims](Ticket::claim) it (Pending → Claimed) after its checks and
//!   just before it mutates or answers, and must then reply;
//! - the waiter abandons it (Pending → Abandoned) once its deadline passes or the
//!   executor cancels the call. A claim that comes later fails, and the UI does
//!   nothing.
//!
//! When the waiter loses that race, it waits a short bounded grace for the
//! reply the UI thread is writing. So `Timeout` and `Cancelled` mean the UI
//! never claimed the request, and a claimed request never reports them. Reads
//! use the same protocol.
use crate::ops::{
    error::{ErrorKind, OpError},
    exec::CancelToken,
    policy::unknown_document,
};
use std::{
    fmt,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{self, error::TrySendError};

const PENDING: u8 = 0;
const CLAIMED: u8 = 1;
const ABANDONED: u8 = 2;

/// How long a waiter that lost the race waits for the claimed reply.
const GRACE: Duration = Duration::from_secs(5);
/// How often a waiter or a blocked enqueue looks at the cancel token.
const POLL: Duration = Duration::from_millis(10);

type Reply<T> = Option<Result<T, OpError>>;

struct Shared<T> {
    state: AtomicU8,
    reply: Mutex<Reply<T>>,
    ready: Condvar,
}

impl<T> Shared<T> {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: AtomicU8::new(PENDING),
            reply: Mutex::new(None),
            ready: Condvar::new(),
        })
    }

    fn settle(&self, to: u8) -> Result<(), u8> {
        self.state
            .compare_exchange(PENDING, to, Ordering::AcqRel, Ordering::Acquire)
            .map(drop)
    }

    fn lock(&self) -> MutexGuard<'_, Reply<T>> {
        self.reply.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The UI's side of one request. Clones share it; one claim at most succeeds.
/// When the last clone is dropped unclaimed, the waiter returns
/// `UnknownDocument` at once.
pub struct Ticket<T>(Arc<Handle<T>>);

struct Handle<T>(Arc<Shared<T>>);

impl<T> Drop for Handle<T> {
    fn drop(&mut self) {
        if self.0.settle(ABANDONED).is_ok() {
            // Take the lock so a waiter between its state check and its
            // wait cannot miss this wakeup.
            let _reply = self.0.lock();
            self.0.ready.notify_all();
        }
    }
}

impl<T> Clone for Ticket<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> fmt::Debug for Ticket<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self.0.0.state.load(Ordering::Acquire) {
            PENDING => "Pending",
            CLAIMED => "Claimed",
            _ => "Abandoned",
        };
        f.debug_tuple("Ticket").field(&state).finish()
    }
}

impl<T> Ticket<T> {
    /// Whether the caller still waits and nobody claimed it. The UI may skip
    /// work for a closed ticket; only [`Ticket::claim`] decides.
    pub fn is_open(&self) -> bool {
        self.0.0.state.load(Ordering::Acquire) == PENDING
    }

    /// Pending → Claimed, after every check and just before the UI mutates.
    /// `None` when the caller gave up or another clone claimed it: then the
    /// UI must not change anything.
    pub fn claim(&self) -> Option<Claim<T>> {
        let shared = &self.0.0;
        shared.settle(CLAIMED).ok()?;
        Some(Claim {
            shared: Arc::clone(shared),
            replied: false,
        })
    }

    /// Claims and replies in one step, for answers that change nothing: a
    /// read, a stored receipt, Busy, Stale or a refused grant. False when the
    /// caller had already given up.
    pub fn answer(&self, reply: Result<T, OpError>) -> bool {
        self.claim().map(|claim| claim.reply(reply)).is_some()
    }
}

/// A claimed ticket. Reply in the same UI step as the mutation, before the
/// routed tail, so the waiter's grace covers it. Dropped without a reply, it
/// answers `Failed`.
#[must_use = "a claimed ticket must be answered"]
pub struct Claim<T> {
    shared: Arc<Shared<T>>,
    replied: bool,
}

impl<T> Claim<T> {
    pub fn reply(mut self, reply: Result<T, OpError>) {
        self.write(reply);
    }

    fn write(&mut self, reply: Result<T, OpError>) {
        *self.shared.lock() = Some(reply);
        self.shared.ready.notify_all();
        self.replied = true;
    }
}

impl<T> Drop for Claim<T> {
    fn drop(&mut self) {
        if !self.replied {
            self.write(Err(OpError::failed("ReShiki stopped before answering")));
        }
    }
}

fn timeout() -> OpError {
    OpError::new(ErrorKind::Timeout, "the operation exceeded its deadline")
}

fn cancelled() -> OpError {
    OpError::new(ErrorKind::Cancelled, "request cancelled")
}

/// Never `Timeout`: the UI claimed the request, so an edit may have landed.
fn unconfirmed() -> OpError {
    OpError::failed(
        "ReShiki took the request but did not answer in time. \
         Retry an edit with the same idempotency_key to get its receipt",
    )
}

/// The caller's side once the ticket is enqueued.
struct Waiter<T> {
    shared: Arc<Shared<T>>,
    deadline: Option<Instant>,
    /// Set when the waiter lost the race to a claim after it expired.
    grace: Option<Instant>,
}

impl<T> Waiter<T> {
    fn new(shared: Arc<Shared<T>>, deadline: Option<Instant>) -> Self {
        Self {
            shared,
            deadline,
            grace: None,
        }
    }

    /// One decision on the current state, with the reply lock held. `None`
    /// means keep waiting.
    fn step(&mut self, reply: &mut Reply<T>, now: Instant, cancel: bool) -> Reply<T> {
        if let Some(reply) = reply.take() {
            return Some(reply);
        }
        if let Some(until) = self.grace {
            return (now >= until).then(|| Err(unconfirmed()));
        }
        let expired = cancel || self.deadline.is_some_and(|deadline| now >= deadline);
        if !expired {
            let dropped = self.shared.state.load(Ordering::Acquire) == ABANDONED;
            return dropped.then(|| Err(unknown_document()));
        }
        match self.shared.settle(ABANDONED) {
            Ok(()) => Some(Err(if cancel { cancelled() } else { timeout() })),
            Err(CLAIMED) => {
                self.grace = Some(now + GRACE);
                None
            }
            // Only the UI abandons a ticket the waiter has not settled.
            Err(_) => Some(Err(unknown_document())),
        }
    }

    fn wait(mut self, cancel: &CancelToken) -> Result<T, OpError> {
        let shared = Arc::clone(&self.shared);
        let mut reply = shared.lock();
        loop {
            let now = Instant::now();
            if let Some(result) = self.step(&mut reply, now, cancel.is_cancelled()) {
                return result;
            }
            let until = self.grace.or(self.deadline);
            let limit = until.map_or(POLL, |at| at.saturating_duration_since(now).min(POLL));
            reply = shared
                .ready
                .wait_timeout(reply, limit)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Sends one request to the UI thread and blocks until its reply. `request`
/// wraps the ticket in the app's message. A full queue is retried until the
/// deadline or cancellation, so the enqueue is bounded too; a closed queue
/// (the app is gone) is `UnknownDocument`.
pub fn call<M, T>(
    sender: &mpsc::Sender<M>,
    cancel: &CancelToken,
    deadline: Option<Instant>,
    request: impl FnOnce(Ticket<T>) -> M,
) -> Result<T, OpError> {
    let shared = Shared::new();
    let mut message = request(Ticket(Arc::new(Handle(Arc::clone(&shared)))));
    // Before the UI can see the ticket, a timeout or cancel settles it
    // explicitly, so no clone the request kept can claim it afterwards. If one
    // already claimed it, its reply is the answer.
    let give_up = |shared: Arc<Shared<T>>, error: OpError| match shared.settle(ABANDONED) {
        Ok(()) => Err(error),
        Err(_) => Waiter::new(shared, deadline).wait(cancel),
    };
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return give_up(shared, timeout());
    }
    loop {
        if cancel.is_cancelled() {
            return give_up(shared, cancelled());
        }
        match sender.try_send(message) {
            Ok(()) => break,
            Err(TrySendError::Full(back)) => {
                message = back;
                // Checked after a failed send, so the queue gets one more try
                // after every sleep, including the last one before the deadline.
                let now = Instant::now();
                if deadline.is_some_and(|deadline| now >= deadline) {
                    return give_up(shared, timeout());
                }
                let left = deadline.map_or(POLL, |at| at.saturating_duration_since(now));
                thread::sleep(left.min(POLL));
            }
            Err(TrySendError::Closed(_)) => return give_up(shared, unknown_document()),
        }
    }
    Waiter::new(shared, deadline).wait(cancel)
}

#[cfg(test)]
mod tests;
