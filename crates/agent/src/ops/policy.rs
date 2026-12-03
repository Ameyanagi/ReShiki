//! Who may read or edit which document.
use super::{
    error::{ErrorKind, OpError},
    wire::{DocHandle, Principal},
};
use serde::Serialize;

/// The message for an unknown, expired or foreign session handle. It is the
/// same in every case, so a handle's existence never leaks to another
/// principal.
pub const UNKNOWN_DOCUMENT: &str = "Unknown or expired document handle; create a new document";

/// What a document handle names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandleKind {
    /// A document created through the operation API, owned by one principal.
    Session,
    /// An open app tab.
    Live,
}

/// What an operation needs from a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Edit,
}

/// How a mutation took effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// The document changed.
    Applied,
    /// The change waits for the user's review.
    Proposed,
}

/// The identity of one drawing in an app tab. A reset or close invalidates
/// the identity. A rename or change in tab order preserves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabKey {
    pub id: u64,
    pub epoch: u64,
}

/// One connection's grant for an exact tab and drawing epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveGrant {
    pub connection: Principal,
    pub tab: TabKey,
    pub handle: DocHandle,
    pub access: Access,
}

/// Checks the requested access against the grant. Edit implies Read.
/// Absent grants look like unknown handles. Editing under a Read grant is rejected.
pub fn check(required: Access, granted: Option<Access>) -> Result<(), OpError> {
    match (required, granted) {
        (_, Some(Access::Edit)) | (Access::Read, Some(Access::Read)) => Ok(()),
        (Access::Edit, Some(Access::Read)) => Err(OpError::new(
            ErrorKind::Rejected,
            "This drawing is shared read-only",
        )),
        (_, None) => Err(unknown_document()),
    }
}

/// The error for an unknown, expired, foreign or revoked handle.
pub fn unknown_document() -> OpError {
    OpError::new(ErrorKind::UnknownDocument, UNKNOWN_DOCUMENT)
}

#[cfg(test)]
mod tests;
