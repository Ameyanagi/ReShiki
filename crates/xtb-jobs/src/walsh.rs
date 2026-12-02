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
        // Background sampling can overlap a scheme worker, including a scheme
        // started after sampling. Reserve its foreground thread budget.
        threads: 1,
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
    let ts = geometry(path.ts_index)?;
    let symbols: Vec<_> = ts
        .numbers
        .iter()
        .map(|&z| reshiki_model::chemistry::ELEMENTS[usize::from(z)].symbol)
        .collect();
    #[cfg(feature = "xtb")]
    {
        // Localize unmodified occupied rows. Near-degenerate canonical tracking
        // may subsequently align levels on opposite sides of the occupation gap.
        let occupied = diagram.frames[0]
            .channels
            .iter()
            .flat_map(|s| s.occupations.iter().chain(&s.shared_beta))
            .filter(|&&q| q > 0.5)
            .count();
        let localized_bytes = total
            .saturating_mul(occupied)
            .saturating_mul(nao + symbols.len())
            .saturating_mul(size_of::<f32>());
        if diagram.heap_bytes().saturating_add(localized_bytes)
            > reshiki_model::science::MAX_SCIENCE_BYTES
        {
            diagram.ibo_warning = Some(
                "Localized path orbitals exceed the document calculation storage limit".into(),
            );
        } else if let Err(error) = diagram.localize(
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            &symbols,
            || cancel.is_cancelled(),
        ) {
            if cancel.is_cancelled() {
                return Err(error.to_string());
            }
            diagram.ibo_warning = Some(error.to_string());
        }
    }
    diagram
        .follow(
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            || cancel.is_cancelled(),
        )
        .map_err(|e| e.to_string())?;
    diagram
        .characterize(
            path.ts_index,
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            &symbols,
            &reaction_changes(path, changes)?,
            || cancel.is_cancelled(),
        )
        .map_err(|e| e.to_string())?;
    Ok(diagram)
}

/// Use the requested bond edits only when the IRC actually connects both
/// requested ends. Otherwise compare relaxed end graphs, using the traced
/// end when a light file has only retained its sampled geometry.
fn reaction_changes(path: &IrcPath, planned: &[[usize; 2]]) -> Result<Vec<[usize; 2]>, String> {
    use reshiki_qcdata::{ANGSTROM_PER_BOHR, IrcEndpoint};
    if !planned.is_empty() && path.reached == [IrcEndpoint::Reactant, IrcEndpoint::Product] {
        return Ok(planned.to_vec());
    }
    let graph = |end: usize, index: usize| {
        let xyz = path
            .relaxed_ends
            .as_ref()
            .map(|ends| &ends[end].positions_angstrom)
            .filter(|v| !v.is_empty())
            .cloned()
            .or_else(|| {
                path.orbital_frame(index)
                    .map(|f| f.positions_angstrom.into_flattened())
            })
            .ok_or("Missing IRC endpoint geometry")?;
        let bohr = xyz
            .into_iter()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect::<Vec<_>>();
        reshiki_optimize::ts::bonds(&path.trajectory.numbers, &bohr)
            .map(|pairs| pairs.into_iter().collect::<std::collections::BTreeSet<_>>())
            .map_err(|e| e.to_string())
    };
    let a = graph(0, 0)?;
    let b = graph(1, path.steps() - 1)?;
    Ok(a.symmetric_difference(&b).map(|&(i, j)| [i, j]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_qcdata::{IrcEndpoint, IrcRelaxedEnd, Trajectory};

    #[test]
    fn a_wrong_end_uses_the_relaxed_graph_and_a_light_path_can_use_its_trace() {
        let mut trajectory: Trajectory = serde_json::from_value(serde_json::json!({
            "numbers":[1,1,1], "masses_amu":[1.,1.,1.], "charge":0,
            "multiplicity":2, "energies_hartree":[-1.,-0.9,-1.]
        }))
        .unwrap();
        let ends = [
            [0., 0., 0., 0.75, 0., 0., 3., 0., 0.],
            [0., 0., 0., 2.25, 0., 0., 3., 0., 0.],
        ];
        trajectory.positions_angstrom = [ends[0], ends[0], ends[1]].concat();
        let mut path = IrcPath::new(
            trajectory,
            1,
            [IrcEndpoint::Reactant, IrcEndpoint::Other],
            [true; 2],
            ends.map(|xyz| IrcRelaxedEnd {
                energy_hartree: -1.,
                positions_angstrom: xyz.to_vec(),
            }),
        )
        .unwrap();
        let wrong_plan = [[0, 2]];
        for p in [&path, &path.light()] {
            assert_eq!(reaction_changes(p, &wrong_plan).unwrap(), [[0, 1], [1, 2]]);
        }
        path.reached[1] = IrcEndpoint::Product;
        assert_eq!(reaction_changes(&path, &wrong_plan).unwrap(), wrong_plan);
        assert_eq!(reaction_changes(&path, &[]).unwrap(), [[0, 1], [1, 2]]);
    }
}
