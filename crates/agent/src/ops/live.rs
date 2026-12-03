//! Per-connection live tab grants and scratch document routing.
pub mod ticket;

use super::{
    apply,
    budget::Budgets,
    error::{ErrorKind, OpError},
    policy::{self, Access, HandleKind, LiveGrant, TabKey, unknown_document},
    result::ToolResult,
    session::SessionStore,
    store::{
        Change, Created, Document, Documents, Edit, IdempotencyKey, Listed, ListedTab, Req,
        Selected, Snapshot, StepTarget,
    },
    wire::{DocHandle, ObjectId, Principal, Revision},
};
use std::{
    collections::HashSet,
    hash::{BuildHasher, RandomState},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const TAB_HANDLE_PREFIX: &str = "tab_";
/// How long the first document call waits for the user's answer to the
/// consent banner.
pub const CONSENT_WAIT: Duration = Duration::from_secs(60);
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

pub(super) fn is_tab(handle: &DocHandle) -> bool {
    is_tab_str(handle.as_str())
}

pub(super) fn is_tab_str(handle: &str) -> bool {
    handle.starts_with(TAB_HANDLE_PREFIX)
}

/// Consent on an authenticated connection. The app observes Pending to
/// present its prompt and resolves it with `allow` or `deny`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    Unrequested,
    Pending,
    Allowed,
    Denied,
    Disconnected,
}

/// Metadata the app returns for a shared tab.
pub struct TabListing {
    pub tab: TabKey,
    pub revision: Revision,
    pub objects: usize,
    pub title: String,
    pub active: bool,
    pub dirty: bool,
    pub selected: bool,
}

/// What a read requests from the app.
pub enum SnapshotScope<'a> {
    Drawing,
    /// A projection retaining these IDs, their expansions and the original
    /// object IDs. The app can take this even when the full drawing is too large.
    Inspect(&'a [ObjectId]),
    Selection,
}

/// App-side operations on the exact tab and epoch in a grant. Implementations
/// check the epoch and current grant again on the UI thread before reading or
/// claiming an edit. The same check covers any live source in `Req::source`
/// on receipt lookups and commits. No grant lock is held across these calls.
pub trait LiveTabs: Send + Sync {
    /// Asks the user for access and blocks until they answer or the
    /// request's deadline passes. The app answers after it calls
    /// [`CompositeStore::allow`] or [`CompositeStore::deny`].
    fn consent(&self, req: &Req) -> Result<(), OpError>;

    fn list(&self, req: &Req, grants: &[LiveGrant]) -> Result<Vec<TabListing>, OpError>;

    /// Check the object limit before copying the drawing or its projection.
    /// For Selection, return the selection and revision in the same read.
    fn snapshot(
        &self,
        req: &Req,
        grant: &LiveGrant,
        scope: SnapshotScope<'_>,
        max_objects: usize,
    ) -> Result<Selected, OpError>;

    fn receipt(
        &self,
        req: &Req,
        grant: &LiveGrant,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError>;

    fn commit(
        &self,
        req: &Req,
        grant: &LiveGrant,
        change: Change,
    ) -> Result<Arc<ToolResult>, OpError>;
}

struct State {
    consent: Consent,
    grants: Vec<LiveGrant>,
    scratch: Option<Arc<SessionStore>>,
}

impl State {
    fn resolve(
        &self,
        who: &Principal,
        handle: &DocHandle,
        access: Access,
    ) -> Result<&LiveGrant, OpError> {
        let grant = self
            .grants
            .iter()
            .find(|grant| grant.handle == *handle && grant.connection == *who)
            .ok_or_else(unknown_document)?;
        policy::check(access, Some(grant.access))?;
        Ok(grant)
    }

    fn source(&self, req: &Req) -> Result<Option<&LiveGrant>, OpError> {
        req.source
            .as_ref()
            .filter(|handle| is_tab(handle))
            .map(|source| self.resolve(&req.who, source, Access::Read))
            .transpose()
    }
}

/// The first document call while it waits for the user's answer. Dropped
/// before the answer or the end of the wait (the call was cancelled, or never
/// ran), it hands the prompt back, so the next document call asks again.
pub(super) struct Asking {
    store: Arc<CompositeStore>,
    settled: bool,
}

impl Asking {
    /// Waits at most [`CONSENT_WAIT`] for the answer. Without one the call is
    /// refused, and the prompt stays until the user answers it or the
    /// connection closes.
    pub(super) fn wait(mut self, req: &Req) -> Result<(), OpError> {
        let wait = Instant::now().checked_add(CONSENT_WAIT);
        let deadline = match (req.deadline, wait) {
            (Some(deadline), Some(wait)) => Some(deadline.min(wait)),
            (deadline, wait) => deadline.or(wait),
        };
        let req = Req {
            deadline,
            ..req.clone()
        };
        match self.store.tabs.consent(&req) {
            Ok(()) => {
                self.settled = true;
                self.store.check_call(true).map(drop)
            }
            Err(error) if error.kind == ErrorKind::Timeout => {
                self.settled = true;
                Err(OpError::new(ErrorKind::Rejected, "No answer in ReShiki"))
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        let mut state = self.store.lock();
        if !self.settled && state.consent == Consent::Pending {
            state.consent = Consent::Unrequested;
        }
    }
}

/// Routes live handles through their connection's tab grants and all other
/// handles through a scratch store owned by that connection.
pub struct CompositeStore {
    connection: Principal,
    tabs: Arc<dyn LiveTabs>,
    state: Mutex<State>,
    budgets: Budgets,
}

impl CompositeStore {
    pub fn new(tabs: Arc<dyn LiveTabs>) -> Self {
        let id = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
        let connection = Principal::new(&format!("attach-{id}"));
        let budgets = Budgets::attach();
        Self {
            connection,
            tabs,
            state: Mutex::new(State {
                consent: Consent::Unrequested,
                grants: Vec::new(),
                scratch: Some(Arc::new(SessionStore::new(budgets.clone()))),
            }),
            budgets,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// The unique identity for this connection's requests and grants.
    pub fn principal(&self) -> &Principal {
        &self.connection
    }

    pub fn consent(&self) -> Consent {
        self.lock().consent
    }

    /// Moves the first decoded document call to Pending and returns true:
    /// that call waits for the user's answer with [`CompositeStore::ask`].
    /// Every other call before consent is refused.
    pub(super) fn check_call(&self, document: bool) -> Result<bool, OpError> {
        let mut state = self.lock();
        let message = match state.consent {
            Consent::Allowed => return Ok(false),
            Consent::Unrequested if document => {
                state.consent = Consent::Pending;
                return Ok(true);
            }
            Consent::Unrequested => "Call document_list to request access in ReShiki",
            Consent::Pending => "Waiting for access in ReShiki",
            Consent::Denied => "Access was denied in ReShiki",
            Consent::Disconnected => return Err(unknown_document()),
        };
        Err(OpError::new(ErrorKind::Rejected, message))
    }

    /// The call [`CompositeStore::check_call`] chose to wait for the answer.
    pub(super) fn asking(self: &Arc<Self>) -> Asking {
        Asking {
            store: Arc::clone(self),
            settled: false,
        }
    }

    /// Whether a result that used these handles must not reach the agent:
    /// one of its live handles was revoked or disconnected meanwhile.
    pub(super) fn suppressed<'a>(&self, mut handles: impl Iterator<Item = &'a str>) -> bool {
        let state = self.lock();
        handles.any(|handle| {
            is_tab_str(handle)
                && !state
                    .grants
                    .iter()
                    .any(|grant| grant.handle.as_str() == handle)
        })
    }

    /// Approves the exact tabs offered by the app when the user consents.
    /// Late consent after denial or disconnect has no effect.
    pub fn allow(&self, tabs: &[TabKey], access: Access) {
        let mut state = self.lock();
        if state.consent != Consent::Pending || tabs.is_empty() {
            return;
        }
        let seeds = (RandomState::new(), RandomState::new());
        let mut seen = HashSet::new();
        state.grants = tabs
            .iter()
            .copied()
            .filter(|tab| seen.insert(tab.id))
            .enumerate()
            .filter_map(|(index, tab)| {
                let a = seeds.0.hash_one(tab);
                let b = seeds.1.hash_one(tab);
                let handle =
                    DocHandle::new(format!("{TAB_HANDLE_PREFIX}{a:016x}{b:016x}{index:x}"))?;
                Some(LiveGrant {
                    connection: self.connection.clone(),
                    tab,
                    handle,
                    access,
                })
            })
            .collect();
        state.consent = Consent::Allowed;
    }

    pub fn deny(&self) {
        let mut state = self.lock();
        if state.consent == Consent::Pending {
            state.consent = Consent::Denied;
        }
    }

    /// Invalidates the handle for this exact tab drawing. The returned grant
    /// identifies which pending tickets and queued results the app can drop.
    pub fn revoke_tab(&self, tab: TabKey) -> Option<LiveGrant> {
        self.revoke_where(|grant| grant.tab == tab)
    }

    /// Drops a tab grant on reset or close using only the stable tab ID.
    pub fn drop_tab(&self, id: u64) -> Option<LiveGrant> {
        self.revoke_where(|grant| grant.tab.id == id)
    }

    fn revoke_where(&self, matches: impl FnMut(&LiveGrant) -> bool) -> Option<LiveGrant> {
        let mut state = self.lock();
        let index = state.grants.iter().position(matches)?;
        Some(state.grants.remove(index))
    }

    /// Invalidates all handles and clears the connection's scratch store.
    pub fn revoke_connection(&self) -> Vec<LiveGrant> {
        let mut state = self.lock();
        state.consent = Consent::Disconnected;
        let scratch = state.scratch.take();
        let grants = std::mem::take(&mut state.grants);
        drop(state);
        drop(scratch);
        grants
    }

    /// Recheck a grant and the request's live source on the app thread, just
    /// before using the tab. The app also checks its actual tab epoch.
    pub fn check_grant(&self, req: &Req, grant: &LiveGrant) -> Result<Option<LiveGrant>, OpError> {
        let state = self.lock();
        if state.resolve(&req.who, &grant.handle, req.access)? != grant {
            return Err(unknown_document());
        }
        Ok(state.source(req)?.cloned())
    }

    fn grant(&self, req: &Req, handle: &DocHandle, access: Access) -> Result<LiveGrant, OpError> {
        let state = self.lock();
        state.source(req)?;
        Ok(state.resolve(&req.who, handle, access)?.clone())
    }

    fn scratch_in<'a>(
        &self,
        state: &'a State,
        req: &Req,
    ) -> Result<&'a Arc<SessionStore>, OpError> {
        if req.who != self.connection || state.consent != Consent::Allowed {
            return Err(unknown_document());
        }
        state.source(req)?;
        state.scratch.as_ref().ok_or_else(unknown_document)
    }

    fn scratch(&self, req: &Req) -> Result<Arc<SessionStore>, OpError> {
        self.scratch_in(&self.lock(), req).map(Arc::clone)
    }

    fn tab_snapshot(
        &self,
        req: &Req,
        handle: &DocHandle,
        scope: SnapshotScope<'_>,
    ) -> Result<Selected, OpError> {
        let grant = self.grant(req, handle, req.access)?;
        let with_hint = |mut error: OpError| {
            if error.kind == ErrorKind::Budget {
                error
                    .message
                    .push_str(". Use inspect with a smaller set of IDs");
            }
            error
        };
        let mut selected = self
            .tabs
            .snapshot(req, &grant, scope, self.budgets.max_objects)
            .map_err(with_hint)?;
        self.check_grant(req, &grant)?;
        self.budgets
            .check_objects(&selected.snapshot.doc)
            .map_err(with_hint)?;
        selected.snapshot.handle = grant.handle;
        selected.snapshot.kind = HandleKind::Live;
        Ok(selected)
    }
}

fn live_history() -> OpError {
    OpError::new(ErrorKind::Rejected, "Undo belongs to the user")
}

impl Documents for CompositeStore {
    fn create(&self, req: &Req, doc: Document) -> Result<Created, OpError> {
        self.scratch(req)?.create(req, doc)
    }

    fn snapshot(&self, req: &Req, handle: &DocHandle) -> Result<Snapshot, OpError> {
        if is_tab(handle) {
            Ok(self
                .tab_snapshot(req, handle, SnapshotScope::Drawing)?
                .snapshot)
        } else {
            self.scratch_snapshot(req, handle)
        }
    }

    fn inspect_snapshot(
        &self,
        req: &Req,
        handle: &DocHandle,
        ids: Option<&[ObjectId]>,
    ) -> Result<Snapshot, OpError> {
        if is_tab(handle) {
            let scope = ids.map_or(SnapshotScope::Drawing, SnapshotScope::Inspect);
            Ok(self.tab_snapshot(req, handle, scope)?.snapshot)
        } else {
            self.scratch_snapshot(req, handle)
        }
    }

    fn selection(&self, req: &Req, handle: &DocHandle) -> Result<Selected, OpError> {
        if is_tab(handle) {
            self.tab_snapshot(req, handle, SnapshotScope::Selection)
        } else {
            self.scratch(req)?.selection(req, handle)
        }
    }

    fn scratch_snapshot(&self, req: &Req, handle: &DocHandle) -> Result<Snapshot, OpError> {
        self.scratch(req)?.snapshot(req, handle)
    }

    fn step_target(
        &self,
        req: &Req,
        handle: &DocHandle,
        redo: bool,
    ) -> Result<StepTarget, OpError> {
        if is_tab(handle) {
            self.grant(req, handle, Access::Read)?;
            Err(live_history())
        } else {
            self.scratch(req)?.step_target(req, handle, redo)
        }
    }

    fn receipt(
        &self,
        req: &Req,
        handle: &DocHandle,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError> {
        if is_tab(handle) {
            let grant = self.grant(req, handle, Access::Edit)?;
            req.require_edit()?;
            let receipt = self.tabs.receipt(req, &grant, key)?;
            self.check_grant(req, &grant)?;
            Ok(receipt)
        } else {
            let receipt = self.scratch(req)?.receipt(req, handle, key)?;
            self.scratch_in(&self.lock(), req)?;
            Ok(receipt)
        }
    }

    fn fits(
        &self,
        req: &Req,
        handle: &DocHandle,
        before: &Document,
        doc: &Document,
    ) -> Result<(), OpError> {
        if is_tab(handle) {
            self.grant(req, handle, Access::Edit)?;
            req.require_edit()?;
            self.budgets.check_objects(doc)
        } else {
            self.scratch(req)?.fits(req, handle, before, doc)
        }
    }

    fn commit(
        &self,
        req: &Req,
        handle: &DocHandle,
        change: Change,
    ) -> Result<Arc<ToolResult>, OpError> {
        if is_tab(handle) {
            let grant = self.grant(req, handle, Access::Edit)?;
            req.require_edit()?;
            match &change.edit {
                Edit::Step { .. } => return Err(live_history()),
                Edit::Replace { doc, .. } => self.budgets.check_objects(doc)?,
            }
            apply::require_live_key(change.key.as_ref())?;
            // Once the app claims an edit, its outcome is final here. The
            // host still withholds it when the tab is revoked before it is sent.
            self.tabs.commit(req, &grant, change)
        } else if req.source.as_ref().is_some_and(is_tab) {
            // Keep source authorization and the scratch effect together.
            // SessionStore never calls back into the app.
            let state = self.lock();
            self.scratch_in(&state, req)?.commit(req, handle, change)
        } else {
            self.scratch(req)?.commit(req, handle, change)
        }
    }

    fn close(&self, req: &Req, handle: &DocHandle) -> Result<(), OpError> {
        if is_tab(handle) {
            self.grant(req, handle, Access::Read)?;
            Err(OpError::new(
                ErrorKind::Rejected,
                "Only scratch documents can be closed",
            ))
        } else {
            self.scratch(req)?.close(req, handle)
        }
    }

    fn list(&self, req: &Req) -> Result<Vec<Listed>, OpError> {
        let grants = {
            let state = self.lock();
            self.scratch_in(&state, req)?;
            state.grants.clone()
        };
        let mut listed = Vec::new();
        if !grants.is_empty() {
            let tabs = self.tabs.list(req, &grants)?;
            let state = self.lock();
            self.scratch_in(&state, req)?;
            for tab in tabs {
                let Some(grant) = state.grants.iter().find(|grant| grant.tab == tab.tab) else {
                    continue;
                };
                listed.push(Listed {
                    handle: grant.handle.clone(),
                    revision: tab.revision,
                    objects: tab.objects,
                    tab: Some(ListedTab {
                        title: tab.title,
                        active: tab.active,
                        dirty: tab.dirty,
                        selected: tab.selected,
                        access: grant.access,
                    }),
                });
            }
        }
        listed.extend(self.scratch(req)?.list(req)?);
        Ok(listed)
    }
}

#[cfg(test)]
mod tests;
