use reshiki_qcdata::XtbMethod;
use std::fmt;

/// Why a run failed, as reported by the job.
#[derive(Clone, Debug)]
#[cfg_attr(
    any(test, target_arch = "wasm32"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub enum Failure {
    /// The original xTB client error and the reason used by the Calculate card.
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(test, serde(skip))]
    Worker {
        error: std::sync::Arc<reshiki_xtb_worker::client::Error>,
        reason: Box<Self>,
    },
    /// The SCF did not converge; the worker's message.
    Scf(String),
    /// `by` (the method that said so, if known) has no parameters for `z`.
    Element {
        z: u8,
        by: Option<XtbMethod>,
    },
    TooMany {
        count: usize,
        limit: usize,
    },
    /// The worker stopped: exited, timed out or broke the protocol.
    Crashed {
        summary: String,
        /// Diagnostic from the worker client, which can include worker stderr.
        details: Option<String>,
    },
    /// The evaluator cannot process a pair of nearly coincident atoms.
    AtomOverlap(String),
    Other(String),
}

impl Failure {
    /// The user-facing classification used by the desktop card.
    pub fn reason(&self) -> &Self {
        #[cfg(not(target_arch = "wasm32"))]
        if let Self::Worker { reason, .. } = self {
            return reason;
        }
        self
    }

    pub fn crashed(summary: impl Into<String>) -> Self {
        Self::Crashed {
            summary: summary.into(),
            details: None,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Worker { reason, .. } => reason.fmt(f),
            Self::Scf(message) | Self::AtomOverlap(message) | Self::Other(message) => {
                f.write_str(message)
            }
            Self::Crashed { summary, .. } => f.write_str(summary),
            Self::Element { z, by } => match by {
                Some(method) => write!(f, "{} has no parameters for Z={z}", method.label()),
                None => write!(f, "No xTB parameters for Z={z}"),
            },
            Self::TooMany { count, limit } => write!(
                f,
                "This molecule has {count} atoms. The limit is {limit} atoms."
            ),
        }
    }
}
