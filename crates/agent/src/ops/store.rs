//! The documents store: the seam between the operations and where documents
//! live.
//!
//! [`SessionStore`](super::session::SessionStore) implements it over session
//! documents. A live store can implement it over open app tabs.
//!
//! Every method is synchronous and may block on the store's lock, so
//! operations call them only inside
//! [`Context::blocking`](super::exec::Context::blocking), or
//! [`Context::effect`](super::exec::Context::effect) for mutations.
use super::{
    error::{ErrorKind, OpError},
    exec::CancelToken,
    policy::{Access, HandleKind},
    result::ToolResult,
    wire::{DocHandle, ObjectId, Principal, Revision},
};
pub use crate::document::Document;
use crate::{atom_labels::refresh::Refresh, transaction::Reconciled};
use std::{sync::Arc, time::Instant};

/// The caller and constraints for one document store call.
///
/// A live store may return [`ErrorKind::Busy`], [`ErrorKind::Timeout`] or
/// [`ErrorKind::Cancelled`] from commit before claiming the edit. Once it
/// claims the edit, it finishes and returns the outcome of that edit.
#[derive(Clone)]
pub struct Req {
    pub who: Principal,
    /// The requested level for snapshots. Edit-only calls require
    /// [`Access::Edit`] regardless of this field.
    pub access: Access,
    /// For an insertion, the source whose Read grant must still hold when
    /// replaying a receipt or claiming the edit.
    pub source: Option<DocHandle>,
    /// The executor's cancellation signal, including during an effect.
    pub cancel: CancelToken,
    /// The executor's absolute deadline, when representable.
    pub deadline: Option<Instant>,
}

impl Req {
    /// Context for a direct store call with no deadline or cancellation.
    pub fn detached(who: Principal, access: Access) -> Self {
        Self {
            who,
            access,
            source: None,
            cancel: CancelToken::default(),
            deadline: None,
        }
    }

    pub(super) fn require_edit(&self) -> Result<(), OpError> {
        if self.access == Access::Edit {
            Ok(())
        } else {
            Err(OpError::new(ErrorKind::Rejected, "Edit access is required"))
        }
    }
}

/// Identifies one exact request, so a retry replays its receipt instead of
/// applying the edit again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKey {
    /// The caller's key, at most
    /// [`Budgets::max_idempotency_key_bytes`](super::budget::Budgets::max_idempotency_key_bytes)
    /// (128) bytes, checked when the arguments are decoded.
    pub key: String,
    /// A digest of the request's arguments. Reusing `key` with a different
    /// digest is an error.
    pub digest: u64,
}

/// A newly created document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub handle: DocHandle,
    pub revision: Revision,
}

/// A document as of one revision.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub handle: DocHandle,
    pub kind: HandleKind,
    pub doc: Arc<Document>,
    pub revision: Revision,
    /// Counts computed-label writes at the same revision. A live tab's label
    /// refresh moves label geometry without a new revision; session documents
    /// keep 0.
    pub label_generation: u64,
}

/// The drawing and canvas selection from the same store read.
#[derive(Debug)]
pub struct Selected {
    pub snapshot: Snapshot,
    pub ids: Vec<u64>,
    /// The selected bond's two endpoint IDs.
    pub bond: Option<(u64, u64)>,
}

/// What an undo, or with `redo` a redo, would restore.
#[derive(Debug, Clone)]
pub struct StepTarget {
    /// The revision the step applies to.
    pub revision: Revision,
    /// The document now.
    pub current: Arc<Document>,
    /// The document the step restores; `None` when there is nothing to undo
    /// or redo.
    pub target: Option<Document>,
}

/// One live document in [`Documents::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub handle: DocHandle,
    pub revision: Revision,
    /// [`objects`](super::budget::objects) in the current document.
    pub objects: usize,
    pub tab: Option<ListedTab>,
}

/// Extra metadata for an open app tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedTab {
    pub title: String,
    pub active: bool,
    pub dirty: bool,
    pub selected: bool,
    pub access: Access,
}

/// The mutation a [`Change`] makes.
#[expect(
    clippy::large_enum_variant,
    reason = "one Edit is built per commit and moved into it once"
)]
pub enum Edit {
    /// Replaces the document with `doc`, already prepared by
    /// [`transaction::prepare_edit`](crate::transaction::prepare_edit) from
    /// the edit snapshot. The commit records one history step.
    Replace {
        doc: Document,
        reconciled: Reconciled,
    },
    /// Undoes, or with `redo` redoes, one history step. `chemistry_changed`
    /// is [`transaction::chemistry_changed`](crate::transaction::chemistry_changed)
    /// from the current document to the [`StepTarget::target`].
    Step { redo: bool, chemistry_changed: bool },
}

/// Builds the result of a commit from what it does. It runs under the store's
/// lock before the commit changes anything, so it must be cheap: JSON from
/// data computed beforehand.
pub type Receipt = Box<dyn FnOnce(&Applied) -> ToolResult + Send>;

/// One atomic mutation of a document.
pub struct Change {
    /// The revision the change was computed from. Any other current revision
    /// makes the commit [`Stale`](super::error::ErrorKind::Stale).
    pub base: Revision,
    /// The [`Snapshot::label_generation`] the change was prepared from. A live
    /// store refuses the change, retryably, once a label refresh replaced the
    /// geometry it was prepared against.
    pub label_generation: u64,
    pub edit: Edit,
    /// The objects the edit removed, by their IDs before it, including any
    /// whose ID a new object now reuses.
    pub deleted: Vec<u64>,
    /// When set, the commit stores its receipt under this key, and a repeated
    /// commit with the same key and digest returns it unchanged.
    pub key: Option<IdempotencyKey>,
    /// Computed atom labels for the exact post-commit document, applied when
    /// the chemistry changed. `Err` carries the notice of a failed refresh.
    pub labels: Option<Result<Refresh, String>>,
    pub receipt: Receipt,
}

/// What a commit does, as its [`Receipt`] sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The revision after the commit; unchanged when nothing was recorded.
    pub revision: Revision,
    /// History recorded a step; `false` when the document did not change.
    pub recorded: bool,
    /// The chemistry changed, so computed labels were cleared and refreshed.
    pub chemistry_changed: bool,
    /// The label refresh's notice or error.
    pub label_notice: Option<String>,
}

/// Where documents live. Resolve handles for the principal in [`Req`] under
/// [`policy::check`](super::policy::check). Only [`Documents::snapshot`]
/// uses [`Req::access`] to select the required access level. Edit-only
/// methods enforce edit policy and reject read requests.
///
/// The handle is not a capability: an unknown, expired or foreign handle is
/// the same [`UnknownDocument`](super::error::ErrorKind::UnknownDocument)
/// error.
pub trait Documents: Send + Sync {
    /// Stores `doc` as a new document owned by the caller, within their
    /// document, object, weight and picture budgets. Needs [`Access::Edit`].
    fn create(&self, req: &Req, doc: Document) -> Result<Created, OpError>;

    /// The current document, for the requested access.
    fn snapshot(&self, req: &Req, handle: &DocHandle) -> Result<Snapshot, OpError>;

    /// A snapshot for inspect. A live store can project an ID-scoped
    /// snapshot before copying the drawing.
    fn inspect_snapshot(
        &self,
        req: &Req,
        handle: &DocHandle,
        _ids: Option<&[ObjectId]>,
    ) -> Result<Snapshot, OpError> {
        self.snapshot(req, handle)
    }

    /// The current drawing and its selection. Scratch has no canvas selection.
    fn selection(&self, req: &Req, handle: &DocHandle) -> Result<Selected, OpError> {
        Ok(Selected {
            snapshot: self.snapshot(req, handle)?,
            ids: Vec::new(),
            bond: None,
        })
    }

    /// Reads a scratch document to use its drawing style.
    fn scratch_snapshot(&self, req: &Req, handle: &DocHandle) -> Result<Snapshot, OpError> {
        self.snapshot(req, handle)
    }

    /// What an undo, or with `redo` a redo, would restore. Needs
    /// [`Access::Edit`].
    fn step_target(&self, req: &Req, handle: &DocHandle, redo: bool)
    -> Result<StepTarget, OpError>;

    /// The stored receipt for `key`, if any; the same key with a different
    /// digest is [`InvalidArguments`](super::error::ErrorKind::InvalidArguments).
    /// This is a fast path only: [`Documents::commit`] checks again. Needs
    /// [`Access::Edit`].
    fn receipt(
        &self,
        req: &Req,
        handle: &DocHandle,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError>;

    /// Fails when `doc` could not replace the document, whose drawing is
    /// `before`, within the session's budgets, so an edit over them stops
    /// before its reconciliation and label work. It counts what
    /// [`Documents::commit`] counts for an edit that records a step: `doc`,
    /// `before` as the new undo frame, and the history that is kept. An
    /// edit that changes nothing always fits. The commit checks again. Needs
    /// [`Access::Edit`].
    fn fits(
        &self,
        req: &Req,
        handle: &DocHandle,
        before: &Document,
        doc: &Document,
    ) -> Result<(), OpError>;

    /// Applies `change` atomically and returns its receipt. Needs [`Access::Edit`].
    /// A live store can refuse or abandon an edit before it claims it.
    fn commit(
        &self,
        req: &Req,
        handle: &DocHandle,
        change: Change,
    ) -> Result<Arc<ToolResult>, OpError>;

    /// Discards the document and its history. Needs [`Access::Edit`].
    fn close(&self, req: &Req, handle: &DocHandle) -> Result<(), OpError>;

    /// The principal's live documents, in creation order. Needs [`Access::Read`].
    fn list(&self, req: &Req) -> Result<Vec<Listed>, OpError>;
}

#[cfg(test)]
pub(super) mod tests;
