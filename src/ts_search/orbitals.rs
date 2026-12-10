//! Determine, calculate, and publish orbitals for a transition-state path.

use crate::{
    qcdata::{
        CalcResult, IrcPath, Settings,
        walsh::{IboStatus, OrbitalCache, WalshDiagram},
    },
    science::{MAX_SCIENCE_BYTES, Science},
    xtb_data::ts::saved_search,
};
use reshiki_xtb_worker::client::Cancel;
use std::sync::Arc;

/// Whether this result's settings provide an orbital basis for path orbitals.
///
/// Pure MLIP runs (without hybrid xTB electronic properties) and GFN-FF return `false`.
pub fn supports_orbitals(result: &CalcResult) -> bool {
    matches!(
        &result.settings,
        Settings::Xtb(settings) if settings.orbital_method().is_some()
    )
}

/// The saved path to sample, if it still needs orbital work.
pub fn needs_calculation(result: &CalcResult) -> Option<&IrcPath> {
    if !supports_orbitals(result) {
        return None;
    }
    let path = saved_search(result)?.irc.as_ref()?;
    // Older caches may be missing localized orbitals or forming weights.
    let complete = path.orbitals.get().is_some_and(|diagram| {
        diagram.has_coefficients()
            && diagram.ibo_status() != IboStatus::NotRun
            && diagram
                .symmetry
                .as_ref()
                .is_none_or(|s| s.has_forming_weights())
    });
    (!complete).then_some(path)
}

/// Compute the path orbitals with the current executable's xTB worker.
/// Blocks through sampling, localization and tracking.
pub fn calculate(
    result: &CalcResult,
    cancel: &Cancel,
    progress: impl FnMut(usize, usize),
) -> Result<Arc<WalshDiagram>, String> {
    let Settings::Xtb(settings) = &result.settings else {
        return Err("This path requires xTB settings".into());
    };
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let search = saved_search(result).ok_or("Missing transition state details")?;
    let path = search.irc.as_ref().ok_or("This result has no IRC")?;
    reshiki_xtb_jobs::walsh::calculate(
        &executable,
        path,
        settings,
        &search.forming_bonds,
        &search.breaking_bonds,
        cancel,
        progress,
    )
    .map(Arc::new)
}

/// Whether the result still shares this job's path cache.
pub fn owns_cache(result: &CalcResult, cache: &OrbitalCache) -> bool {
    saved_search(result)
        .and_then(|search| search.irc.as_ref())
        .is_some_and(|path| path.orbitals.shares(cache))
}

/// Outcome of publishing a finished orbital diagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    /// A document result took the orbitals and advanced the orbital revision.
    Attached,
    /// An inspector path took the orbitals without changing the document.
    Detached,
    /// A formerly attached path no longer has a result in this document.
    Stale,
}

/// Publish a finished job's diagram to its shared cache. Pass `was_attached`
/// when the path has belonged to the document, including for headless jobs
/// started from stored results. If that path was replaced or removed, return
/// [`Publication::Stale`]. The app also cancels those jobs during reconciliation.
pub fn publish(
    science: &mut Science,
    cache: &OrbitalCache,
    was_attached: bool,
    diagram: Arc<WalshDiagram>,
) -> Result<Publication, String> {
    let copies = science
        .results
        .iter()
        .filter(|r| owns_cache(&r.result, cache))
        .count();
    if was_attached && copies == 0 {
        return Ok(Publication::Stale);
    }
    let previous = cache.get().map_or(0, |d| d.heap_bytes());
    if science
        .heap_bytes()
        .saturating_sub(previous.saturating_mul(copies))
        .saturating_add(diagram.heap_bytes().saturating_mul(copies))
        > MAX_SCIENCE_BYTES
    {
        return Err("Path orbitals exceed the document calculation storage limit".into());
    }
    cache.publish(diagram);
    if copies > 0 {
        science.mark_orbitals_changed();
        Ok(Publication::Attached)
    } else {
        Ok(Publication::Detached)
    }
}

#[cfg(test)]
mod tests;
