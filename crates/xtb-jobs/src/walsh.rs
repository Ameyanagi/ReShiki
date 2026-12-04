//! Single points for a Walsh diagram. One supervised worker stays warm across the path.
use crate::run::worker_method;
use reshiki_qcdata::{
    Frame, IrcPath, XtbSettings,
    walsh::{OrbitalFrame, WalshDiagram},
};
use reshiki_xtb_worker::{
    client::{Cancel, Limits, Session},
    protocol::{Compute, Open, OrbitalOutput, ScfSettings, Units},
};
use std::path::Path;

/// Recompute from a full path or its saved sample geometries. Completion is
/// transactional: the caller receives a diagram only after every frame succeeds.
/// Both bond lists inform orbital character. Only forming bonds define the
/// reactant AO population used for scan selection rules.
/// Extra samples added between neighbours a frontier line does not carry across.
const DENSER: usize = 8;

/// A path frame between two sampled ones, nearest their middle, that still has its
/// geometry: a light save keeps only the sampled frames.
fn between(path: &IrcPath, a: usize, b: usize) -> Option<usize> {
    let middle = a + (b - a) / 2;
    (a + 1..b)
        .filter(|&i| path.orbital_frame(i).is_some())
        .min_by_key(|&i| i.abs_diff(middle))
}

pub fn calculate(
    executable: &Path,
    path: &IrcPath,
    settings: &XtbSettings,
    forming: &[[usize; 2]],
    breaking: &[[usize; 2]],
    cancel: &Cancel,
    progress: impl FnMut(usize, usize),
) -> Result<WalshDiagram, String> {
    path.validate().map_err(|e| e.to_string())?;
    let at = |indices: Vec<usize>| {
        indices
            .into_iter()
            .map(|i| {
                let frame = path
                    .orbital_frame(i)
                    .ok_or("Missing sampled path geometry")?;
                let coordinate = *path
                    .orbital_coordinates()
                    .get(i)
                    .ok_or("Missing sampled path geometry")?;
                Ok((i, coordinate, frame))
            })
            .collect::<Result<Vec<_>, String>>()
    };
    let mut frames = sample(
        executable,
        at(path.orbital_sample_indices())?,
        settings,
        None,
        cancel,
        progress,
    )?
    .frames;
    let mut added = 0;
    loop {
        let diagram = analyze(path, frames.clone(), forming, breaking, cancel)?;
        // Where a frontier line does not carry over, weakly or too steeply, the frames
        // between the two samples show what happened: sample those that exist, then
        // follow the lines again. Without any, the line stays broken there.
        let weak = diagram
            .weak_steps(
                |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
                || cancel.is_cancelled(),
            )
            .map_err(|e| e.to_string())?;
        let extra: Vec<usize> = weak
            .into_iter()
            .filter_map(|k| {
                between(
                    path,
                    frames.get(k - 1)?.path_index,
                    frames.get(k)?.path_index,
                )
            })
            .take(DENSER - added)
            .collect();
        if extra.is_empty() {
            return Ok(diagram);
        }
        added += extra.len();
        frames.extend(sample(executable, at(extra)?, settings, None, cancel, |_, _| {})?.frames);
        frames.sort_by_key(|f| f.path_index);
    }
}

pub(crate) struct Samples {
    pub energies: Vec<f64>,
    pub frames: Vec<OrbitalFrame>,
    pub reference: Option<reshiki_qcdata::CalcResult>,
    pub scf_iterations: Vec<u32>,
}

pub(crate) fn sample(
    executable: &Path,
    samples: Vec<(usize, f64, Frame)>,
    settings: &XtbSettings,
    reference_index: Option<usize>,
    cancel: &Cancel,
    mut progress: impl FnMut(usize, usize),
) -> Result<Samples, String> {
    let first = &samples.first().ok_or("Empty orbital path")?.2;
    let limits = Limits::default();
    let open = Open {
        method: worker_method(settings.method),
        numbers: first.numbers.clone(),
        positions: first.positions_angstrom.clone(),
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
    let (mut session, hello) =
        Session::start(executable, limits, cancel).map_err(|e| e.to_string())?;
    let opened = session.open(&open, cancel).map_err(|e| e.to_string())?;
    let nao = opened
        .basis_functions
        .ok_or("This method has no orbital basis")? as usize;
    let spins = if opened.uhf > 0 && settings.method == reshiki_qcdata::XtbMethod::GXtb {
        2
    } else {
        1
    };
    let total = samples.len();
    let estimate = nao.saturating_mul(nao).saturating_mul(4 * spins * total);
    if estimate > reshiki_model::science::MAX_SCIENCE_BYTES {
        return Err(
            "Path orbital coefficients exceed the document calculation storage limit".into(),
        );
    }
    let mut frames = Vec::with_capacity(total);
    let mut energies = Vec::with_capacity(total);
    let mut reference = None;
    let mut scf_iterations = Vec::with_capacity(total);
    for (sample, (index, coordinate, frame)) in samples.into_iter().enumerate() {
        let mut response = session
            .compute(
                &Compute {
                    positions: Some(frame.positions_angstrom.clone()),
                    units: Units::Angstrom,
                    orbitals: OrbitalOutput::All,
                    ..Default::default()
                },
                cancel,
            )
            .map_err(|error| format!("Path frame {}: {error}", index + 1))?;
        energies.push(response.energy);
        scf_iterations.push(response.scf.as_ref().map_or(0, |s| s.iterations as u32));
        frames.push(
            OrbitalFrame::from_worker(
                index,
                coordinate,
                &frame,
                response
                    .orbitals
                    .take()
                    .ok_or("The worker returned no orbital spectrum")?,
            )
            .map_err(|e| e.to_string())?,
        );
        if reference_index == Some(index) {
            let engine = hello
                .engine
                .as_ref()
                .ok_or("Missing xTB engine provenance")?;
            reference = Some(
                response
                    .to_calc_result(&frame, reshiki_qcdata::Task::Energy, engine, None)
                    .map_err(|e| e.to_string())?,
            );
        }
        progress(sample + 1, total);
    }
    session.close(cancel).map_err(|e| e.to_string())?;
    Ok(Samples {
        energies,
        frames,
        reference,
        scf_iterations,
    })
}

pub(crate) fn analyze(
    path: &IrcPath,
    frames: Vec<OrbitalFrame>,
    forming: &[[usize; 2]],
    breaking: &[[usize; 2]],
    cancel: &Cancel,
) -> Result<WalshDiagram, String> {
    let total = frames.len();
    let nao = frames
        .first()
        .and_then(|f| f.channels.first())
        .ok_or("Missing path orbitals")?
        .energies_hartree
        .len();
    let mut diagram = WalshDiagram::new(frames);
    let ts = path
        .orbital_frame(path.ts_index)
        .ok_or("Missing path reference frame")?;
    let symbols: Vec<_> = ts
        .numbers
        .iter()
        .map(|&z| reshiki_model::chemistry::ELEMENTS[usize::from(z)].symbol)
        .collect();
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
        diagram.ibo_warning =
            Some("IBO-style xTB orbitals exceed the document calculation storage limit".into());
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
    diagram
        .follow(
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            || cancel.is_cancelled(),
        )
        .map_err(|e| e.to_string())?;
    let changes: Vec<_> = forming.iter().chain(breaking).copied().collect();
    diagram
        .characterize(
            path.ts_index,
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            &symbols,
            &reaction_changes(path, &changes)?,
            || cancel.is_cancelled(),
        )
        .map_err(|e| e.to_string())?;
    if !path.forming_distances_angstrom.is_empty() {
        diagram
            .label_scan(path, forming, || cancel.is_cancelled())
            .map_err(|e| e.to_string())?;
    }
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

#[cfg(test)]
mod refine_tests {
    use super::between;
    use reshiki_qcdata::IrcPath;
    use reshiki_qcdata::walsh::WalshDiagram;

    #[test]
    fn a_light_save_refines_only_between_frames_it_kept() {
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(include_bytes!(
            "../../qcdata/tests/fixtures/wh-diels-alder-irc.json.zlib"
        ))
        .unwrap();
        let fixture: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        let diagram: WalshDiagram = serde_json::from_value(fixture["diagram"].clone()).unwrap();
        let path: IrcPath = serde_json::from_value(fixture["path"].clone()).unwrap();
        let sampled: Vec<usize> = diagram.frames.iter().map(|f| f.path_index).collect();
        path.orbitals.publish(std::sync::Arc::new(diagram));
        // The full path has frames between samples 7 and 11; its light save does not.
        assert_eq!(between(&path, 7, 11), Some(9));
        let light = path.light();
        for pair in sampled.windows(2) {
            assert_eq!(between(&light, pair[0], pair[1]), None, "{pair:?}");
        }
        // Neighbouring frames have nothing between them.
        assert_eq!(between(&path, 0, 1), None);
    }
}
