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

fn sample_open(
    first: &Frame,
    settings: &XtbSettings,
    heap_bytes: u64,
) -> Result<(reshiki_qcdata::XtbMethod, Open), String> {
    let effective_method = settings
        .orbital_method()
        .ok_or("This method has no orbital basis")?;
    // Inline hybrid MLIP passes always run axtb conventions.
    let conventions = if settings.method == reshiki_qcdata::XtbMethod::Mlip {
        reshiki_qcdata::XtbConventions::Axtb
    } else {
        settings.conventions
    };
    let open = Open {
        method: worker_method(effective_method),
        numbers: first.numbers.clone(),
        positions: first.positions_angstrom.clone(),
        units: Units::Angstrom,
        charge: first.charge,
        uhf: Some(first.multiplicity - 1),
        conventions,
        solvent: settings
            .solvent
            .clone()
            .filter(|_| crate::method::supports_solvent(effective_method)),
        scf: ScfSettings {
            accuracy: settings.accuracy,
            electronic_temperature_k: settings.electronic_temperature_k,
            max_iterations: settings.max_iterations,
            retries: settings.scf_retries.clone(),
        },
        gfnff: None,
        mlip: None,
        // Background sampling can overlap a scheme worker, including a scheme
        // started after sampling. Reserve its foreground thread budget.
        threads: 1,
        heap_bytes,
    };
    Ok((effective_method, open))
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
    let (effective_method, mut open) = sample_open(first, settings, limits.heap_bytes)?;
    let (mut session, hello) =
        Session::start(executable, limits, cancel).map_err(|e| e.to_string())?;
    let opened = crate::run::open_valence(executable, limits, &mut session, &mut open, cancel)
        .map_err(|e| e.to_string())?;
    let nao = opened
        .basis_functions
        .ok_or("This method has no orbital basis")? as usize;
    let spins = if opened.uhf > 0 && effective_method == reshiki_qcdata::XtbMethod::GXtb {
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

    #[test]
    fn sample_open_resolves_hybrid_mlip_and_rejects_pure_mlip_and_gfnff() {
        use reshiki_qcdata::{MlipSettings, XtbConventions, XtbMethod};
        use reshiki_xtb_worker::protocol::Method;

        let frame = Frame {
            numbers: vec![1, 1],
            positions_angstrom: vec![[0., 0., 0.], [0.74, 0., 0.]],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        };

        let pure_mlip: XtbSettings = serde_json::from_value(serde_json::json!({
            "method": "mlip",
            "mlip": { "model_id": "orbmol-v2-fp16", "model_name": "OrbMol-v2" }
        }))
        .unwrap();
        assert_eq!(
            sample_open(&frame, &pure_mlip, 1024).unwrap_err(),
            "This method has no orbital basis"
        );

        let gfnff: XtbSettings =
            serde_json::from_value(serde_json::json!({ "method": "gfn_ff" })).unwrap();
        assert_eq!(
            sample_open(&frame, &gfnff, 1024).unwrap_err(),
            "This method has no orbital basis"
        );

        let mut hybrid_gfn2 = pure_mlip.clone();
        hybrid_gfn2.conventions = XtbConventions::Xtb68;
        hybrid_gfn2.mlip = Some(Box::new(MlipSettings {
            model_id: "orbmol-v2-fp16".into(),
            model_name: "OrbMol-v2".into(),
            weights_sha256: None,
            backend: None,
            electronic_properties: Some(XtbMethod::Gfn2Xtb),
        }));
        let (eff, open) = sample_open(&frame, &hybrid_gfn2, 1024).unwrap();
        assert_eq!(eff, XtbMethod::Gfn2Xtb);
        assert_eq!(open.method, Method::Gfn2);
        assert_eq!(open.conventions, XtbConventions::Axtb);
        assert!(open.mlip.is_none());

        let mut hybrid_gxtb = hybrid_gfn2;
        hybrid_gxtb.mlip.as_mut().unwrap().electronic_properties = Some(XtbMethod::GXtb);
        let (eff, open) = sample_open(&frame, &hybrid_gxtb, 1024).unwrap();
        assert_eq!(eff, XtbMethod::GXtb);
        assert_eq!(open.method, Method::Gxtb);
        assert_eq!(open.conventions, XtbConventions::Axtb);
        assert!(open.mlip.is_none());
    }

    /// The Claisen IRC of `qcdata/tests/fixtures/claisen-irc.json` (allyl vinyl
    /// ether, GFN2) with its GFN2 path orbitals, saved with full results as the
    /// headless scene's path fixture. Run with a worker built with `--features
    /// engine`: `RESHIKI_XTB_EXECUTABLE=<worker> cargo test -p reshiki-xtb-jobs
    /// claisen_path_fixture -- --ignored`.
    #[test]
    #[ignore = "writes crates/io/tests/fixtures/orbital-scene/claisen-path.rsk with a real worker"]
    fn claisen_path_fixture() {
        let executable = std::path::PathBuf::from(
            std::env::var_os("RESHIKI_XTB_EXECUTABLE").expect("RESHIKI_XTB_EXECUTABLE"),
        );
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../qcdata/tests/fixtures/claisen-irc.json"))
                .unwrap();
        let mut t: Trajectory = serde_json::from_value(fixture["irc"].clone()).unwrap();
        // The fixture keeps a relaxed minimum at each end; the traced path is between.
        let width = t.numbers.len() * 3;
        let last = t.steps() - 1;
        t.positions_angstrom = t.positions_angstrom[width..width * last].to_vec();
        t.energies_hartree = t.energies_hartree[1..last].to_vec();
        let path = IrcPath::new(
            t,
            fixture["ts_index"].as_u64().unwrap() as usize - 1,
            [IrcEndpoint::Reactant, IrcEndpoint::Product],
            [true; 2],
            std::array::from_fn(|_| IrcRelaxedEnd {
                energy_hartree: 0.,
                positions_angstrom: vec![],
            }),
        )
        .unwrap();
        let settings: XtbSettings =
            serde_json::from_value(serde_json::json!({"method": "gfn2_xtb"})).unwrap();
        // Allyl vinyl ether forms C1–C6 and breaks O3–C4.
        let (forming, breaking) = ([[0, 5]], [[2, 3]]);
        let diagram = calculate(
            &executable,
            &path,
            &settings,
            &forming,
            &breaking,
            &Cancel::default(),
            |_, _| {},
        )
        .unwrap();
        path.orbitals.publish(std::sync::Arc::new(diagram));
        // The worker that made the samples, for the result's provenance.
        let (session, hello) =
            Session::start(&executable, Limits::default(), &Cancel::default()).unwrap();
        session.close(&Cancel::default()).unwrap();
        let engine = hello.engine.unwrap();
        let ts = path.frame(path.ts_index).unwrap();
        // The transition-state result of the Diels–Alder scene fixture, made
        // this path's: its frame, bonds and path.
        let template: serde_json::Value = serde_json::from_str(include_str!(
            "../../io/tests/fixtures/orbital-scene/diels-alder-ts.rsk"
        ))
        .unwrap();
        let mut result = template["science"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["result"]["run"]["transition_state"].is_object())
            .unwrap()["result"]
            .clone();
        let object = result.as_object_mut().unwrap();
        for stale in [
            "energy_terms",
            "input_frame",
            "gradient_hartree_per_bohr",
            "charges",
            "dipole_e_bohr",
        ] {
            object.remove(stale);
        }
        let ends = [
            path.frame(0).unwrap(),
            path.frame(path.steps() - 1).unwrap(),
        ];
        object.insert("frame".into(), serde_json::to_value(ts.hash()).unwrap());
        object.insert(
            "energy_hartree".into(),
            path.trajectory.energies_hartree[path.ts_index].into(),
        );
        // The traced path stands in for the band the saddle was found on.
        object.insert(
            "trajectory".into(),
            serde_json::to_value(&path.trajectory).unwrap(),
        );
        object.insert("settings".into(), serde_json::json!({"xtb": settings}));
        object["provenance"] = serde_json::json!({
            "program": engine.name,
            "program_version": engine.version,
            "method": "GFN2-xTB",
            "source": {"calculated": {"engine_revision": engine.rev}},
        });
        // The template's run took its own time and SCF steps; this one has none.
        let summary = object["run"].as_object_mut().unwrap();
        for stale in ["finished", "scf_iterations"] {
            summary.remove(stale);
        }
        summary.insert("seconds".into(), 0.into());
        object.insert(
            "endpoints".into(),
            serde_json::json!({"reactant": ends[0].hash(), "product": ends[1].hash()}),
        );
        let run = object["run"]["transition_state"].as_object_mut().unwrap();
        run.remove("arrow");
        run.insert("diagnostics".into(), serde_json::json!([]));
        run.insert("method".into(), "gfn2_xtb".into());
        run.insert("climbing_image".into(), path.ts_index.into());
        let energies = &path.trajectory.energies_hartree;
        run.insert(
            "endpoint_energies_hartree".into(),
            serde_json::json!([energies[0], energies[energies.len() - 1]]),
        );
        run.insert("irc".into(), serde_json::to_value(&path).unwrap());
        run.insert("forming_bonds".into(), serde_json::json!(forming));
        run.insert("breaking_bonds".into(), serde_json::json!(breaking));
        run.insert(
            "mapping".into(),
            serde_json::json!({"formed": [], "broken": [], "hydrogen_moves": [], "automatic": true}),
        );
        // The scheme context names the Diels–Alder template's chemistry.
        run.remove("context");
        let result: reshiki_qcdata::CalcResult = serde_json::from_value(result).unwrap();
        let mut xyz = format!("{}\n\n", ts.numbers.len());
        for (number, [x, y, z]) in ts.numbers.iter().zip(&ts.positions_angstrom) {
            xyz.push_str(&format!("{number} {x} {y} {z}\n"));
        }
        let (mut doc, _) = reshiki_io::crystal::read("xyz", &xyz).unwrap();
        reshiki_model::science::import(&mut doc, 0, ts, ends.to_vec(), result).unwrap();
        for stored in &mut doc.science.results {
            stored.keep_full = true;
        }
        let out = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../io/tests/fixtures/orbital-scene/claisen-path.rsk"
        );
        // Compact, as the other scene fixtures are kept.
        let json: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
        std::fs::write(out, serde_json::to_string(&json).unwrap()).unwrap();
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
