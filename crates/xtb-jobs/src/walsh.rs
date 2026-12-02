//! Single points for a Walsh diagram. One supervised worker stays warm across the path.
use crate::run::worker_method;
use reshiki_qcdata::{
    IrcPath, XtbSettings,
    walsh::{OrbitalFrame, WalshDiagram},
};
use reshiki_xtb_worker::{
    client::{Cancel, Limits, Session},
    protocol::{Compute, Open, OrbitalOutput, ScfSettings, Units},
};
use std::path::Path;

/// Recompute from a full path or its saved sample geometries. Completion is
/// transactional: the caller receives a diagram only after every frame succeeds.
pub fn calculate(
    executable: &Path,
    path: &IrcPath,
    settings: &XtbSettings,
    changes: &[[usize; 2]],
    cancel: &Cancel,
    mut progress: impl FnMut(usize, usize),
) -> Result<WalshDiagram, String> {
    path.validate().map_err(|e| e.to_string())?;
    let indices = path.orbital_sample_indices();
    let geometry = |index| {
        path.orbital_frame(index)
            .ok_or("The sampled IRC geometries are missing. Run the path search again.")
    };
    let first = geometry(indices[0])?;
    let limits = Limits::default();
    let open = Open {
        method: worker_method(settings.method),
        numbers: first.numbers,
        positions: first.positions_angstrom,
        units: Units::Angstrom,
        charge: first.charge,
        uhf: Some(first.multiplicity - 1),
        conventions: settings.conventions,
        solvent: settings.solvent.clone(),
        scf: ScfSettings {
            accuracy: settings.accuracy,
            electronic_temperature_k: settings.electronic_temperature_k,
            max_iterations: settings.max_iterations,
            retries: settings.scf_retries.clone(),
        },
        gfnff: None,
        threads: settings.threads.unwrap_or(1),
        heap_bytes: limits.heap_bytes,
    };
    let (mut session, _) = Session::start(executable, limits, cancel).map_err(|e| e.to_string())?;
    let opened = session.open(&open, cancel).map_err(|e| e.to_string())?;
    let nao = opened
        .basis_functions
        .ok_or("This method has no orbital basis")? as usize;
    let spins = if opened.uhf > 0 && settings.method == reshiki_qcdata::XtbMethod::GXtb {
        2
    } else {
        1
    };
    let total = indices.len();
    let estimate = nao.saturating_mul(nao).saturating_mul(4 * spins * total);
    if estimate > reshiki_model::science::MAX_SCIENCE_BYTES {
        return Err(
            "Path orbital coefficients exceed the document calculation storage limit".into(),
        );
    }
    let mut frames = Vec::with_capacity(total);
    for (sample, index) in indices.into_iter().enumerate() {
        let frame = geometry(index)?;
        let response = session
            .compute(
                &Compute {
                    positions: Some(frame.positions_angstrom.clone()),
                    units: Units::Angstrom,
                    orbitals: OrbitalOutput::All,
                    ..Default::default()
                },
                cancel,
            )
            .map_err(|error| format!("IRC frame {}: {error}", index + 1))?;
        frames.push(
            OrbitalFrame::from_worker(
                index,
                path.arc_lengths_sqrt_amu_bohr[index],
                &frame,
                response
                    .orbitals
                    .ok_or("The worker returned no orbital spectrum")?,
            )
            .map_err(|e| e.to_string())?,
        );
        progress(sample + 1, total);
    }
    session.close(cancel).map_err(|e| e.to_string())?;
    let mut diagram = WalshDiagram::new(frames);
    diagram
        .follow(
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            || cancel.is_cancelled(),
        )
        .map_err(|e| e.to_string())?;
    let ts = geometry(path.ts_index)?;
    let symbols: Vec<_> = ts
        .numbers
        .iter()
        .map(|&z| reshiki_model::chemistry::ELEMENTS[usize::from(z)].symbol)
        .collect();
    diagram
        .characterize(
            path.ts_index,
            &ts.positions_angstrom,
            &symbols,
            changes,
            || cancel.is_cancelled(),
        )
        .map_err(|e| e.to_string())?;
    Ok(diagram)
}
