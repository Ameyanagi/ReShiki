//! Recompute the coefficient rows of a stored xTB result.
use reshiki_qcdata::{self as qcdata, CalcResult, Frame, Orbitals};
use reshiki_xtb_worker::client::Cancel;
use std::path::Path;

/// The settings and worker method that recompute `result`, or why it cannot be.
pub fn method(
    result: &CalcResult,
) -> Result<(&qcdata::XtbSettings, reshiki_xtb_worker::protocol::Method), String> {
    use reshiki_xtb_worker::protocol::Method;

    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return Err("Imported orbitals cannot be recomputed".into());
    };
    let method = match settings.method {
        qcdata::XtbMethod::Gfn2Xtb => Method::Gfn2,
        qcdata::XtbMethod::GXtb => Method::Gxtb,
        qcdata::XtbMethod::GfnFf => return Err("GFN-FF has no orbitals".into()),
        qcdata::XtbMethod::Mlip => {
            match settings.mlip.as_ref().and_then(|m| m.electronic_properties) {
                Some(qcdata::XtbMethod::Gfn2Xtb) => Method::Gfn2,
                Some(qcdata::XtbMethod::GXtb) => Method::Gxtb,
                _ => {
                    return Err(
                        "This ML Potential calculation has no hybrid xTB orbitals to recompute"
                            .into(),
                    );
                }
            }
        }
    };
    Ok((settings, method))
}

/// Orbitals `rows` of `result` at its own frame, from the worker, in the
/// canonical contract. The engine is pinned, so the levels match the
/// stored ones; a mismatch is reported rather than shown.
pub fn recompute(
    result: &CalcResult,
    frame: &Frame,
    rows: Vec<u32>,
    cancel: &Cancel,
) -> Result<Orbitals, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    recompute_with_worker(&exe, result, frame, rows, cancel)
}

/// Recompute orbital rows using the worker hosted by this executable.
pub fn recompute_with_worker(
    executable: &Path,
    result: &CalcResult,
    frame: &Frame,
    rows: Vec<u32>,
    cancel: &Cancel,
) -> Result<Orbitals, String> {
    use reshiki_xtb_worker::client::{Limits, Session};
    use reshiki_xtb_worker::protocol::{Compute, Open, OrbitalOutput, ScfSettings, Units};

    let (settings, method) = method(result)?;
    let limits = Limits::default();
    let (mut session, _) =
        Session::start(executable, limits, cancel).map_err(|error| error.to_string())?;
    let mut open = Open {
        numbers: frame.numbers.clone(),
        positions: frame.positions_angstrom.clone(),
        units: Units::Angstrom,
        charge: frame.charge,
        uhf: Some(frame.multiplicity.saturating_sub(1)),
        method,
        conventions: settings.conventions,
        solvent: settings.solvent.clone(),
        scf: ScfSettings {
            accuracy: settings.accuracy,
            electronic_temperature_k: settings.electronic_temperature_k,
            max_iterations: settings.max_iterations,
            retries: settings.scf_retries.clone(),
        },
        gfnff: None,
        mlip: None,
        threads: 1,
        heap_bytes: limits.heap_bytes,
    };
    crate::run::open_valence(executable, limits, &mut session, &mut open, cancel)
        .map_err(|error| error.to_string())?;
    let computed = session
        .compute(
            &Compute {
                orbitals: OrbitalOutput::Rows(rows),
                ..Compute::default()
            },
            cancel,
        )
        .map_err(|error| error.to_string())?;
    let _ = session.close(cancel);
    let orbitals = computed
        .orbitals
        .ok_or("The xTB worker returned no orbitals")?;
    // Same build, same levels: anything else would draw another orbital
    // than the one listed.
    let stored = result.orbitals.as_ref().map(|o| &o.alpha.energies_hartree);
    let same = stored.is_none_or(|stored| {
        stored.len() == orbitals.alpha.energies_hartree.len()
            && stored
                .iter()
                .zip(&orbitals.alpha.energies_hartree)
                .all(|(a, b)| (a - b).abs() < 1e-5)
    });
    if !same {
        return Err("The recomputed orbitals differ from the stored levels".into());
    }
    Ok(orbitals)
}
