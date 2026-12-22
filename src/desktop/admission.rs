//! The UI's one-shot answer to a desktop request; the listener waits on it.
use super::protocol::{Activation, Status};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

#[derive(Debug)]
struct State {
    status: Status,
    #[cfg(target_os = "linux")]
    activation: Option<Activation>,
}

#[derive(Debug)]
pub(crate) struct Admission {
    state: Mutex<State>,
    changed: Condvar,
}
impl Admission {
    pub(crate) fn new() -> Arc<Self> {
        Self::open(None)
    }
    /// An ordinary Open answer carrying that request's activation token.
    pub(super) fn open(activation: Option<Activation>) -> Arc<Self> {
        #[cfg(not(target_os = "linux"))]
        let _ = activation;
        Arc::new(Self {
            state: Mutex::new(State {
                status: Status::Pending,
                #[cfg(target_os = "linux")]
                activation,
            }),
            changed: Condvar::new(),
        })
    }
    /// The launcher's Wayland activation token, if its compositor gave one.
    /// Yields it at most once; take it before `set`, which drops an unused
    /// token. Hand it to the window task that focuses the GUI; never log or
    /// store it.
    #[cfg(target_os = "linux")]
    pub(crate) fn take_activation_token(&self) -> Option<String> {
        self.state
            .lock()
            .ok()?
            .activation
            .take()
            .map(Activation::into_string)
    }
    pub(crate) fn set(&self, status: Status) {
        if let Ok(mut state) = self.state.lock() {
            // UI admission is a one-shot decision. A late callback must not
            // change a rejection/expiry into an accepted request.
            if state.status == Status::Pending && status != Status::Pending {
                state.status = status;
                // The deduplication record outlives the answer; keep no token.
                #[cfg(target_os = "linux")]
                state.activation.take();
                self.changed.notify_all();
            }
        }
    }
    pub(crate) fn get(&self, timeout: Duration) -> Status {
        let Ok(state) = self.state.lock() else {
            return Status::Busy;
        };
        self.changed
            .wait_timeout_while(state, timeout, |state| state.status == Status::Pending)
            .map_or(Status::Busy, |(state, _)| state.status)
    }
}
