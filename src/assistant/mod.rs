//! Reviewed, editable drawing proposals. Model output never mutates the document.
//! The GUI-free proposal layer lives in reshiki-agent. Provider clients and
//! preferences stay in this crate.
pub mod codex;
pub mod local;
pub mod settings;
#[doc(hidden)]
pub use reshiki_agent::render_progress;
pub use reshiki_agent::{
    DrawingSettings, Molecule, Proposal, Step, candidate, canvas_tools, composition, progress,
    render, review, schema, sketch,
};
