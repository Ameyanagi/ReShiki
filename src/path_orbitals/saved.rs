//! Select a saved search for a path report, movie or editable electron-flow arrows.
use crate::{
    document::Document,
    qcdata::{IrcPath, Settings, TransitionStateRun, XtbSettings, walsh::IboStatus},
    science::{Freshness, Stored},
    xtb_data::{arrow::saved_search_stale, ts},
};
use reshiki_xtb_worker::client::Cancel;

pub(crate) struct Selected<'a> {
    pub index: usize,
    pub stored: &'a Stored,
    pub search: &'a TransitionStateRun,
    pub path: &'a IrcPath,
    pub settings: &'a XtbSettings,
    pub warnings: Vec<String>,
}

/// Indices count all the drawing's calculations, including minima.
pub(crate) fn select(doc: &Document, index: Option<usize>) -> Result<Selected<'_>, String> {
    let results = &doc.science.results;
    let (index, stored) = if let Some(i) = index {
        (
            i,
            results
                .get(i)
                .ok_or_else(|| format!("no saved result at index {i}"))?,
        )
    } else {
        let mut paths = results.iter().enumerate().filter(|(_, s)| {
            ts::is_ts(&s.result) && ts::saved_search(&s.result).is_some_and(|s| s.irc.is_some())
        });
        let first = paths.next().ok_or("no saved transition-state IRC")?;
        if paths.next().is_some() {
            return Err("multiple saved IRCs, select a zero-based result index".into());
        }
        first
    };
    let result = &stored.result;
    let search = ts::saved_search(result)
        .filter(|_| ts::is_ts(result))
        .ok_or("the selected result is not a transition-state search")?;
    let path = search
        .irc
        .as_ref()
        .ok_or("the selected search has no IRC")?;
    let standalone = search.arrow.is_none() && search.context.is_none();
    if doc
        .science
        .attachment(stored.attachment)
        .is_none_or(|a| a.freshness(doc) == Freshness::Stale)
        || (!standalone && saved_search_stale(doc, search))
    {
        return Err("the saved transition-state search is stale for this drawing".into());
    }
    let Settings::Xtb(settings) = &result.settings else {
        return Err("missing xTB settings for the saved search".into());
    };
    let mut warnings = Vec::new();
    if standalone {
        warnings.push("standalone IRC has no reaction arrow to check against the drawing".into());
    }
    if let Some(reason) = ts::assess_result(result, None).fallback_reason {
        warnings.push(format!("unverified transition-state candidate: {reason}"));
    }
    Ok(Selected {
        index,
        stored,
        search,
        path,
        settings,
        warnings,
    })
}

/// A cloned path shares its cache with the open document. Keep read-only reports
/// and failed jobs from publishing a new diagram into the caller's drawing.
pub(crate) fn compute(
    path: &mut IrcPath,
    settings: &XtbSettings,
    forming: &[[usize; 2]],
    breaking: &[[usize; 2]],
    cancel: &Cancel,
    progress: impl FnMut(usize, usize),
) -> Result<(), String> {
    let cached = path.orbitals.get();
    if !path.has_frames() && path.orbital_geometries.is_empty() {
        // Older light saves kept the energy tracks and populations but no
        // geometries for another calculation. Reports can still use those data.
        if cached.is_some() {
            return Ok(());
        }
        return Err("missing IRC frames, save the search with Keep full results enabled".into());
    }
    if cached.is_some_and(|d| d.has_coefficients() && d.ibo_status() != IboStatus::NotRun) {
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map_err(|error| format!("cannot locate the xTB worker executable: {error}"))?;
    let diagram = reshiki_xtb_jobs::walsh::calculate(
        &exe, path, settings, forming, breaking, cancel, progress,
    )?;
    path.orbitals = Default::default();
    path.orbitals.publish(diagram.into());
    Ok(())
}
