//! Attach finished results to their drawn species.

use crate::document::Document;
use crate::qcdata::{CalcResult, Frame};
use crate::science::{self, Freshness, Launch, ScienceError};
use std::sync::Arc;

/// Whether the linked order names exactly the drawing atoms of a species.
pub fn same_drawn_atoms(order: &[Option<u64>], molecule: &[u64]) -> bool {
    order.iter().flatten().count() == molecule.len()
        && molecule.iter().all(|id| order.contains(&Some(*id)))
}

/// Attach a result to its original drawing atoms if it is current and new.
/// Species without drawing atoms stay in the owning report or figure.
pub fn attach_drawn_result(
    doc: &mut Document,
    atoms: &[u64],
    launch: Option<&Launch>,
    result: &Arc<CalcResult>,
    frames: &[Arc<Frame>],
) -> Result<(), ScienceError> {
    if atoms.is_empty() {
        return Ok(());
    }
    // A cached single-card minimum may have acquired frequencies in this run.
    // In that case the original input frame and drawing order are already stored.
    let stored_launch;
    let launch = match launch {
        Some(launch) if same_drawn_atoms(&launch.atoms, atoms) => launch,
        Some(_) => return Ok(()),
        None => {
            let hash = result.input_frame.unwrap_or(result.frame);
            let existing = doc.science.attachments.iter().find(|link| {
                link.frame == hash
                    && same_drawn_atoms(&link.atoms, atoms)
                    && link.freshness(doc) == Freshness::Current
            });
            let Some(link) = existing else {
                return Ok(());
            };
            let Some(frame) = doc.science.frame(&hash) else {
                return Ok(());
            };
            stored_launch = Launch {
                frame: Arc::clone(frame),
                atoms: link.atoms.clone(),
                baseline: link.baseline.clone(),
            };
            &stored_launch
        }
    };
    let ids: Vec<_> = launch.atoms.iter().flatten().copied().collect();
    if science::baseline(doc, &ids) != launch.baseline {
        return Ok(());
    }
    if doc.science.results.iter().any(|stored| {
        doc.science
            .attachment(stored.attachment)
            .is_some_and(|link| link.atoms == launch.atoms)
            && (Arc::ptr_eq(&stored.result, result) || stored.result == *result)
    }) {
        return Ok(());
    }
    science::attach(
        doc,
        launch,
        frames.iter().map(|f| f.as_ref().clone()).collect(),
        result.as_ref().clone(),
    )
    .map(|_| ())
}
