//! Molecular and periodic calculations through the same worker jobs as Studio.
use super::{
    args::{SimTask, Simulate},
    host::{CliError, labelled},
    io,
};
use crate::qcdata::{ANGSTROM_PER_BOHR, HARTREE_TO_EV};
use reshiki_agent::ops::budget::Budgets;
use reshiki_xtb_jobs::{
    periodic::{CellOptOptions, FixedModel, MdJob, MdOptions, run_cell_opt, run_nvt_md_streaming},
    run::{Job, Properties, run_with_step_gradients},
};
use reshiki_xtb_worker::{
    client::Cancel,
    protocol::{Conventions, Engine, Method, MlipDevice, MlipOpen, OrbitalOutput},
};
use serde_json::{Map, json};
use std::{io::Write, time::Instant};

pub(super) fn mlip_open(model: &str, device: MlipDevice) -> Result<MlipOpen, String> {
    if !reshiki_xtb_worker::MLIP_INCLUDED {
        return Err("ML potentials require a build with mlip or xtb enabled".into());
    }
    let entry = reshiki_mlip::find_catalog(model)
        .ok_or_else(|| format!("unknown ML potential `{model}`"))?;
    let path = entry
        .installed_path()
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            format!("download {model} in Settings → Calculations under ML potentials · Models")
        })?;
    Ok(MlipOpen {
        weights_path: path.to_string_lossy().into_owned(),
        model_id: entry.id.into(),
        model_name: entry.name.into(),
        weights_sha256: Some(entry.sha256.into()),
        device,
        low_memory: false,
        electronic_properties: None,
        cell_ang: None,
    })
}

type Cell = [[f64; 3]; 3];

struct Snapshot<'a> {
    step: usize,
    energy_ev: f64,
    cell: Option<Cell>,
    positions: &'a [[f64; 3]],
    forces: &'a [[f64; 3]],
    md: Option<MdSnapshot>,
}

struct MdSnapshot {
    time_fs: f64,
    temperature_k: f64,
    target_k: Option<f64>,
}

fn write_frame(
    out: &mut dyn Write,
    nuclei: &[(u8, u16)],
    frame: Snapshot<'_>,
) -> std::io::Result<()> {
    writeln!(out, "{}", nuclei.len())?;
    if let Some([[a, b, c], [d, e, f], [g, h, i]]) = frame.cell {
        write!(
            out,
            "Lattice=\"{a} {b} {c} {d} {e} {f} {g} {h} {i}\" pbc=\"T T T\" "
        )?;
    }
    write!(out, "Properties=species:S:1:pos:R:3")?;
    if !frame.forces.is_empty() {
        write!(out, ":forces:R:3")?;
    }
    write!(out, " step={} energy={}", frame.step, frame.energy_ev)?;
    if let Some(md) = frame.md {
        write!(
            out,
            " time_fs={} temperature_k={}",
            md.time_fs, md.temperature_k
        )?;
        if let Some(target) = md.target_k {
            write!(out, " target_temperature_k={target}")?;
        }
    }
    writeln!(out)?;
    for (i, (&(z, isotope), [x, y, z_pos])) in nuclei.iter().zip(frame.positions).enumerate() {
        let element = crate::chemistry::ELEMENTS
            .get(usize::from(z))
            .ok_or_else(|| std::io::Error::other("invalid atomic number"))?;
        if isotope != 0 {
            write!(out, "{isotope}")?;
        }
        write!(out, "{} {x} {y} {z_pos}", element.symbol)?;
        if let Some([fx, fy, fz]) = frame.forces.get(i) {
            write!(out, " {fx} {fy} {fz}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

#[cfg(any(feature = "mlip", feature = "xtb"))]
pub(super) fn write_candidate(
    out: &mut dyn Write,
    c: &reshiki_xtb_jobs::search::Candidate,
) -> std::io::Result<()> {
    let structure = &c.structure;
    let nuclei = structure
        .numbers
        .iter()
        .map(|&z| (z, 0))
        .collect::<Vec<_>>();
    write_frame(
        out,
        &nuclei,
        Snapshot {
            step: c.id,
            energy_ev: c.energy_ev_per_atom * nuclei.len() as f64,
            cell: Some(structure.cell_ang),
            positions: &structure.positions_ang,
            forces: &[],
            md: None,
        },
    )
}

fn forces(gradient: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let scale = -HARTREE_TO_EV / ANGSTROM_PER_BOHR;
    gradient.iter().map(|row| row.map(|v| v * scale)).collect()
}

struct Outcome {
    engine: Engine,
    backend: String,
    uhf: u32,
    steps: usize,
    frames: usize,
    energy_ev: f64,
    converged: Option<bool>,
    fmax: Option<f64>,
}

fn md_save_every(steps: usize, atoms: usize, stride: Option<usize>, err: &mut dyn Write) -> usize {
    use crate::qcdata::{MAX_FRAMES, MAX_TRAJECTORY_ATOMS};
    let capacity = MAX_FRAMES.min(MAX_TRAJECTORY_ATOMS / atoms);
    // Reserve the initial frame. A final partial interval also emits one frame.
    let minimum = steps.div_ceil(capacity - 1);
    let chosen = stride.unwrap_or(minimum);
    if chosen < minimum {
        let _ = writeln!(
            err,
            "reshiki: warning: this trajectory exceeds Studio's {capacity}-frame limit for {atoms} atoms. Use --save-every {minimum} or higher to open it in Studio."
        );
    }
    chosen
}

pub(super) fn run(
    command: Simulate,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    if command.method != Method::Mlip && !reshiki_xtb_worker::INCLUDED {
        return Err(CliError::Failed("xTB is not included in this build".into()));
    }
    if let Some(path) = &command.output
        && path
            .try_exists()
            .map_err(|e| CliError::Failed(e.to_string()))?
    {
        return Err(CliError::Failed(format!(
            "{} already exists. Choose a new --out path.",
            path.display()
        )));
    }
    let bytes = io::read_input(Some(&command.file), Budgets::default().max_text_bytes)
        .map_err(CliError::Failed)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| CliError::Failed("XYZ input must be UTF-8".into()))?;
    let crate::crystal::XyzTrajectory { nuclei, frames } = crate::crystal::read_xyz_frame(text)
        .map_err(|e| CliError::Failed(format!("{}: {e}", command.file.display())))?;
    let first = frames
        .into_iter()
        .next()
        .ok_or_else(|| CliError::Failed("missing XYZ frame".into()))?;
    let cell = first.lattice;
    let fixed_cell = match command.model {
        "polymer-ff" => Some(FixedModel::Polymer),
        "mace-mp-0b3" => Some(FixedModel::MaceMetal(
            reshiki_mlip::mace_model_dir().ok_or_else(|| {
                CliError::Failed("Set RESHIKI_MACE_MODEL to the converted model directory".into())
            })?,
        )),
        _ => None,
    }
    .map(|model| {
        cell.map(|c| (model, c)).ok_or_else(|| {
            CliError::Failed(format!("{} requires a periodic XYZ Lattice", command.model))
        })
    })
    .transpose()?;
    if cell.is_some()
        && fixed_cell.is_none()
        && !reshiki_mlip::find_catalog(command.model).is_some_and(|m| m.periodic_capable)
    {
        return Err(CliError::Failed(
            "periodic XYZ requires a periodic model such as orb-v3-conservative-20-omat".into(),
        ));
    }
    if command.task == SimTask::CellOptimize && cell.is_none() {
        return Err(CliError::Failed(
            "cell-optimize requires a periodic XYZ Lattice".into(),
        ));
    }
    if command.task == SimTask::Frequencies && cell.is_some() {
        return Err(CliError::Failed(
            "frequencies requires an isolated molecule".into(),
        ));
    }
    let mlip = if command.method == Method::Mlip && fixed_cell.is_none() {
        let mut open = mlip_open(command.model, command.device).map_err(CliError::Failed)?;
        open.cell_ang = cell;
        Some(open)
    } else {
        None
    };
    let electrons =
        nuclei.iter().map(|&(z, _)| i64::from(z)).sum::<i64>() - i64::from(command.charge);
    let uhf = command.uhf.unwrap_or((electrons & 1) as u32);
    let isotopes = nuclei.iter().any(|&(_, mass)| mass != 0);
    let job = Job {
        optimize: command.task == SimTask::Optimize,
        frequencies: command.task == SimTask::Frequencies,
        masses: isotopes.then(|| {
            nuclei
                .iter()
                .map(|&(z, mass)| crate::science::atomic_mass_amu(z, mass))
                .collect()
        }),
        isotope_labels: if isotopes {
            nuclei
                .iter()
                .map(|&(z, mass)| u32::from(z) * 1000 + u32::from(mass))
                .collect()
        } else {
            Vec::new()
        },
        numbers: nuclei.iter().map(|&(z, _)| z).collect(),
        positions: first.positions,
        charge: command.charge,
        uhf,
        method: command.method,
        conventions: Conventions::Axtb,
        scf: Default::default(),
        solvent: None,
        threads: command.threads,
        fixed: vec![],
        tight: command.tight,
        topology: None,
        mlip,
        max_steps: Some(command.steps),
        properties: Some(Properties {
            gradient: command.task != SimTask::Energy,
            bond_orders: false,
            orbitals: OrbitalOutput::None,
        }),
        thermo: Default::default(),
    };

    let exe = std::env::current_exe()
        .map_err(|e| CliError::Failed(format!("cannot locate worker executable: {e}")))?;
    let cancel = Cancel::default();
    let started = Instant::now();
    let failed = |e: reshiki_xtb_jobs::Failure| CliError::Failed(e.to_string());
    let mut summary = Map::from_iter([
        ("task".into(), json!(command.task)),
        ("model".into(), json!(command.model)),
        ("charge".into(), json!(command.charge)),
        ("threads".into(), json!(command.threads)),
        ("atoms".into(), json!(nuclei.len())),
        ("cell_ang".into(), json!(cell)),
        (
            "out".into(),
            json!(command.output.as_ref().map(|p| p.to_string_lossy())),
        ),
    ]);
    if let Some(open) = &job.mlip {
        summary.insert("weights_sha256".into(), json!(open.weights_sha256));
    }
    if let Some((FixedModel::MaceMetal(_), _)) = &fixed_cell {
        summary.insert(
            "weights_sha256".into(),
            json!("2f2be696351ac9e94fbe01cdfb6f017679acdbd2db7645209ef55fec9826b012"),
        );
    }
    let result = match (command.task, fixed_cell) {
        (SimTask::Md, fixed_cell) => {
            let save_every = md_save_every(command.steps, nuclei.len(), command.save_every, err);
            let opts = MdOptions {
                temperature: command.temperature,
                timestep_fs: command.timestep_fs,
                friction_per_fs: 0.01,
                steps: command.steps,
                seed: command.seed,
            };
            let scheduled = opts.temperature.scheduled_steps().is_some();
            if scheduled {
                summary.insert("temperature_schedule".into(), json!(opts.temperature));
            }
            // Publish the temporary file only after both integration and output succeed.
            let integrate = |mut file: Option<&mut dyn Write>| {
                let mut write_error = None;
                let result = run_nvt_md_streaming(
                    &exe,
                    MdJob { job, fixed_cell },
                    opts.clone(),
                    save_every,
                    &cancel,
                    |state| {
                        if let (Some(file), Some(f)) = (file.as_deref_mut(), state.saved)
                            && let Err(error) = write_frame(
                                file,
                                &nuclei,
                                Snapshot {
                                    step: f.step,
                                    energy_ev: f.potential_ev,
                                    cell,
                                    positions: &f.positions_ang,
                                    forces: &f.forces_ev_per_ang,
                                    md: Some(MdSnapshot {
                                        time_fs: f.time_fs,
                                        temperature_k: f.temperature_k,
                                        target_k: scheduled
                                            .then(|| opts.temperature.target_k(f.step)),
                                    }),
                                },
                            )
                        {
                            write_error = Some(error);
                            cancel.cancel();
                        }
                    },
                );
                if let Some(error) = write_error {
                    return Err(error);
                }
                result.map_err(|e| std::io::Error::other(e.to_string()))
            };
            let report = match &command.output {
                Some(path) => io::write_output_with(path, false, |file| integrate(Some(file)))
                    .map_err(CliError::Failed)?,
                None => integrate(None).map_err(|e| CliError::Failed(e.to_string()))?,
            };
            let last = report
                .frames
                .last()
                .ok_or_else(|| CliError::Failed("missing MD frame".into()))?;
            if let Some(accuracy) = report.scf_accuracy {
                summary.insert("scf_accuracy".into(), json!(accuracy));
            }
            summary.extend([
                ("temperature_k".into(), json!(last.temperature_k)),
                (
                    "target_temperature_k".into(),
                    json!(opts.temperature.target_k(last.step)),
                ),
                ("time_fs".into(), json!(last.time_fs)),
                ("timestep_fs".into(), json!(opts.timestep_fs)),
                ("kinetic_ev".into(), json!(last.kinetic_ev)),
                ("pressure_gpa".into(), json!(last.pressure_gpa)),
                ("seed".into(), json!(opts.seed)),
                ("save_every".into(), json!(save_every)),
                ("friction_per_fs".into(), json!(opts.friction_per_fs)),
            ]);
            Outcome {
                engine: report.engine,
                backend: report.backend_label,
                uhf: report.uhf,
                steps: last.step,
                frames: 1 + opts.steps.div_ceil(save_every),
                energy_ev: last.potential_ev,
                converged: None,
                fmax: Some(last.fmax_ev_per_ang),
            }
        }
        (SimTask::CellOptimize, _) => {
            let opts = CellOptOptions {
                max_steps: command.steps,
                ..Default::default()
            };
            let report = run_cell_opt(&exe, job, opts, &cancel, |_| {}).map_err(failed)?;
            let last = report
                .frames
                .last()
                .ok_or_else(|| CliError::Failed("missing relaxation frame".into()))?;
            if let Some(path) = &command.output {
                io::write_output_with(path, false, |file| {
                    for f in &report.frames {
                        write_frame(
                            file,
                            &nuclei,
                            Snapshot {
                                step: f.step,
                                energy_ev: f.energy_ev,
                                cell: Some(f.cell_ang),
                                positions: &f.positions_ang,
                                forces: &f.forces_ev_per_ang,
                                md: None,
                            },
                        )?;
                    }
                    Ok(())
                })
                .map_err(CliError::Failed)?;
            }
            summary.extend([
                ("cell_ang".into(), json!(last.cell_ang)),
                ("pressure_gpa".into(), json!(last.pressure_gpa)),
                ("positions_ang".into(), json!(last.positions_ang)),
            ]);
            Outcome {
                engine: report.engine,
                backend: report.backend_label,
                uhf: report.uhf,
                steps: last.step,
                frames: report.frames.len(),
                energy_ev: last.energy_ev,
                converged: Some(report.converged),
                fmax: Some(last.fmax_ev_per_ang),
            }
        }
        (_, Some((model, lattice))) => {
            let point = model.single_point(&job, lattice, &cancel).map_err(failed)?;
            let forces = if command.task == SimTask::Gradient {
                let scale = -ANGSTROM_PER_BOHR / HARTREE_TO_EV;
                let gradient: Vec<_> = point
                    .forces_ev_per_ang
                    .iter()
                    .map(|v| v.map(|f| f * scale))
                    .collect();
                summary.insert("gradient_hartree_per_bohr".into(), json!(gradient));
                summary.insert("forces_ev_per_ang".into(), json!(point.forces_ev_per_ang));
                point.forces_ev_per_ang.as_slice()
            } else {
                &[]
            };
            summary.insert("stress_gpa".into(), json!(point.stress_gpa));
            if let Some(path) = &command.output {
                io::write_output_with(path, false, |file| {
                    write_frame(
                        file,
                        &nuclei,
                        Snapshot {
                            step: 0,
                            energy_ev: point.energy_ev,
                            cell,
                            positions: &job.positions,
                            forces,
                            md: None,
                        },
                    )
                })
                .map_err(CliError::Failed)?;
            }
            Outcome {
                engine: model.engine(),
                backend: model.backend().into(),
                uhf,
                steps: 0,
                frames: 1,
                energy_ev: point.energy_ev,
                converged: None,
                fmax: forces
                    .iter()
                    .map(|[x, y, z]| (x * x + y * y + z * z).sqrt())
                    .reduce(f64::max),
            }
        }
        _ => {
            let (report, gradients) =
                run_with_step_gradients(&exe, job, &cancel, |_| {}).map_err(failed)?;
            let energy = report.energy * HARTREE_TO_EV;
            let final_forces = forces(report.computed.gradient.as_deref().unwrap_or_default());
            let frames = if report.path.is_empty() {
                1
            } else {
                report.energies.len()
            };
            if let Some(path) = &command.output {
                if command.task == SimTask::Optimize && report.path.is_empty() {
                    let _ = writeln!(
                        err,
                        "reshiki: warning: optimization history unavailable. Writing the final frame only."
                    );
                }
                io::write_output_with(path, false, |file| {
                    if report.path.is_empty() {
                        return write_frame(
                            file,
                            &nuclei,
                            Snapshot {
                                step: report.steps,
                                energy_ev: energy,
                                cell,
                                positions: &report.positions,
                                forces: &final_forces,
                                md: None,
                            },
                        );
                    }
                    for (step, (xyz, energy)) in report
                        .path
                        .chunks_exact(nuclei.len() * 3)
                        .zip(&report.energies)
                        .enumerate()
                    {
                        let force = gradients
                            .get(step)
                            .map(|g| forces(&g.gradient))
                            .unwrap_or_default();
                        write_frame(
                            file,
                            &nuclei,
                            Snapshot {
                                step,
                                energy_ev: energy * HARTREE_TO_EV,
                                cell,
                                positions: xyz.as_chunks::<3>().0,
                                forces: &force,
                                md: None,
                            },
                        )?;
                    }
                    Ok(())
                })
                .map_err(CliError::Failed)?;
            }
            if command.task == SimTask::Optimize {
                summary.insert(
                    "convergence".into(),
                    json!(if command.tight { "tight" } else { "normal" }),
                );
                summary.insert("positions_ang".into(), json!(report.positions));
            }
            if command.task == SimTask::Gradient {
                summary.insert(
                    "gradient_hartree_per_bohr".into(),
                    json!(report.computed.gradient),
                );
                summary.insert("forces_ev_per_ang".into(), json!(final_forces));
            }
            if let Some(stress) = report.computed.stress_gpa {
                summary.insert("stress_gpa".into(), json!(stress));
            }
            if let Some(vib) = &report.computed.vibrations {
                summary.insert("frequencies_cm1".into(), json!(vib.frequencies_cm1));
            }
            Outcome {
                engine: report.engine,
                backend: report.computed.backend_label().to_owned(),
                uhf: report.computed.settings.uhf,
                steps: report.steps,
                frames,
                energy_ev: energy,
                converged: (command.task == SimTask::Optimize).then_some(report.converged),
                fmax: final_forces
                    .iter()
                    .map(|[x, y, z]| (x * x + y * y + z * z).sqrt())
                    .reduce(f64::max),
            }
        }
    };
    if result.uhf != uhf {
        let _ = writeln!(
            err,
            "reshiki: warning: the worker adjusted the unpaired electron count from {uhf} to {} to match valence electron parity.",
            result.uhf
        );
    }
    if let Some(converged) = result.converged {
        summary.insert("converged".into(), json!(converged));
        if !converged {
            let _ = writeln!(
                err,
                "reshiki: warning: optimization did not converge after {} steps. Results describe the final geometry.",
                result.steps
            );
        }
    }
    if let Some(fmax) = result.fmax {
        summary.insert("fmax_ev_per_ang".into(), json!(fmax));
        // Match Studio's full-molecule stationarity criterion for thermochemistry.
        if command.task == SimTask::Frequencies && fmax > 0.05 {
            let _ = writeln!(
                err,
                "reshiki: warning: the maximum force ({fmax:.5} eV/angstrom) exceeds 0.05 eV/angstrom. Optimize the geometry with --convergence tight before interpreting frequencies."
            );
        }
    }
    let engine = result.engine;
    summary.extend([
        (
            "engine".into(),
            json!({"name": engine.name, "version": engine.version}),
        ),
        ("backend".into(), json!(result.backend)),
        ("uhf".into(), json!(result.uhf)),
        ("energy_ev".into(), json!(result.energy_ev)),
        ("steps".into(), json!(result.steps)),
        ("frames".into(), json!(result.frames)),
        (
            "elapsed_seconds".into(),
            json!(started.elapsed().as_secs_f64()),
        ),
    ]);
    writeln!(out, "{}", labelled(summary)).map_err(CliError::Stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::{self, Command};

    fn parse(tokens: &[&str]) -> Result<Simulate, String> {
        let rest = tokens
            .iter()
            .map(std::ffi::OsString::from)
            .collect::<Vec<_>>();
        let Command::Simulate(command) = args::parse("simulate".as_ref(), &rest)? else {
            panic!("expected a simulation")
        };
        Ok(command)
    }

    #[test]
    fn fixed_cell_models_require_supported_devices_tasks_and_periodicity() {
        for (model, unsupported) in [("polymer-ff", "gpu"), ("mace-mp-0b3", "cpu")] {
            assert!(parse(&["input.xyz", "--model", model, "--device", unsupported]).is_err());
            assert!(parse(&["input.xyz", "--model", model, "--task", "optimize"]).is_err());
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("molecule.xyz");
            std::fs::write(&file, "2\nH2\nH 0 0 0\nH 0 0 0.74\n").unwrap();
            let cmd = parse(&[file.to_str().unwrap(), "--model", model]).unwrap();
            let result = run(cmd, &mut Vec::new(), &mut Vec::new());
            assert!(matches!(result,Err(CliError::Failed(msg)) if msg.contains("Lattice")));
        }
    }

    #[test]
    fn polymer_cli_streams_scheduled_frames_and_matches_single_point() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("traj.extxyz");
        let pe = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/examples/polymers/pe.extxyz"
        );
        let mut out = Vec::new();
        let cmd = parse(&[
            pe,
            "--model",
            "polymer-ff",
            "--task",
            "md",
            "--temperature-schedule",
            "0:300,2:400,5:300",
            "--save-every",
            "2",
            "--out",
            path.to_str().unwrap(),
        ])
        .unwrap();
        run(cmd, &mut out, &mut Vec::new()).unwrap();
        let summary: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(summary["model"], "polymer-ff");
        assert_eq!(summary["frames"], 4);
        assert_eq!(summary["time_fs"], 2.5);
        assert!(summary["pressure_gpa"].is_number());
        let xyz = std::fs::read_to_string(&path).unwrap();
        assert_eq!(xyz.lines().filter(|l| l.contains("Lattice=")).count(), 4);
        assert!(xyz.contains(" step=5 ") && xyz.contains(" target_temperature_k=400"));
        let single = parse(&[pe, "--model", "polymer-ff", "--task", "gradient"]).unwrap();
        out.clear();
        run(single, &mut out, &mut Vec::new()).unwrap();
        let single: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(single["forces_ev_per_ang"].as_array().unwrap().len(), 96);
        assert!(xyz.contains(&format!(
            "step=0 energy={}",
            single["energy_ev"].as_f64().unwrap()
        )));
    }

    #[test]
    fn simulate_parses_native_models_and_md_controls() {
        for (model, method) in [
            ("gfn2", Method::Gfn2),
            ("gfnff", Method::Gfnff),
            ("gxtb", Method::Gxtb),
            ("orbmol-v2", Method::Mlip),
            ("orbmol-v2-fp16", Method::Mlip),
        ] {
            let cmd = parse(&["molecule.xyz", "--model", model]).unwrap();
            assert_eq!(cmd.method, method);
            assert_eq!(cmd.task, SimTask::Energy);
            assert_eq!(cmd.device, MlipDevice::Auto);
        }
        let cmd = parse(&[
            "sample.extxyz",
            "--task",
            "md",
            "--model",
            "orb-v3-conservative-20-omat",
            "--threads",
            "4",
            "--device",
            "gpu",
            "--temperature",
            "250",
            "--steps",
            "30",
            "--timestep-fs",
            "0.25",
            "--save-every",
            "7",
            "--seed",
            "0",
            "--out",
            "traj.extxyz",
        ])
        .unwrap();
        assert_eq!(cmd.task, SimTask::Md);
        assert_eq!(cmd.device, MlipDevice::Gpu);
        assert_eq!(
            (cmd.steps, cmd.threads, cmd.save_every, cmd.seed),
            (30, 4, Some(7), 0)
        );
        assert_eq!((cmd.temperature.target_k(0), cmd.timestep_fs), (250., 0.25));
        assert_eq!(cmd.output.unwrap(), std::path::Path::new("traj.extxyz"));
    }

    #[test]
    fn simulation_uses_requested_convergence_and_sizes_default_md_output_for_studio() {
        let args = &["a.xyz", "--model", "orbmol-v2", "--task", "optimize"][..];
        assert!(!parse(args).unwrap().tight);
        assert!(
            parse(&[args, &["--convergence", "tight"]].concat())
                .unwrap()
                .tight
        );

        let mut err = Vec::new();
        assert_eq!(md_save_every(999, 3, None, &mut err), 1);
        assert_eq!(md_save_every(1000, 3, None, &mut err), 2);
        assert_eq!(md_save_every(1000, 6000, None, &mut err), 7);
        assert!(err.is_empty());
        assert_eq!(md_save_every(1000, 6000, Some(2), &mut err), 2);
        assert!(String::from_utf8(err).unwrap().contains("--save-every 7"));
    }

    #[test]
    fn simulate_rejects_invalid_or_inapplicable_options_before_calculation() {
        let base = &["input.xyz", "--model", "orbmol-v2-fp16"][..];
        for args in [
            &["--threads", "0"][..],
            &["--task", "cell-optimize"],
            &["--convergence", "tight"],
            &["--task", "optimize", "--convergence", "extra"],
            &["--steps", "1"],
            &["--temperature", "300"],
            &["--task", "md", "--temperature", "NaN"],
            &["--task", "md", "--timestep-fs", "-1"],
            &["--task", "md", "--save-every", "0"],
            &["--device", "cuda"],
            &["--out", "-"],
            &["--seed", "42"],
            &["--task", "other"],
        ] {
            assert!(parse(&[base, args].concat()).is_err(), "{args:?}");
        }
        assert!(parse(&["input.xyz", "--model", "gfn2", "--device", "gpu"]).is_err());
        assert!(parse(&["input.xyz", "--model", "missing"]).is_err());
        assert!(parse(&["input.xyz"]).is_err());
    }

    #[test]
    fn md_schedule_sets_duration_and_rejects_conflicting_inputs() {
        let base = &["pe.extxyz", "--model", "orb-v3-conservative-20-omat"][..];
        let schedule = &["--temperature-schedule", "0:300,20:500,40:500,60:300"][..];
        let args = [base, &["--task", "md"], schedule].concat();
        let cmd = parse(&args).unwrap();
        assert_eq!(cmd.steps, 60);
        assert_eq!(cmd.temperature.target_k(50), 400.);
        assert!(parse(&[base, schedule].concat()).is_err());
        assert!(parse(&[&args[..], &["--steps", "60"]].concat()).is_ok());
        for extra in [["--steps", "10"], ["--temperature", "200"]] {
            assert!(parse(&[&args[..], &extra].concat()).is_err());
        }
    }

    #[test]
    fn simulation_preserves_periodic_dynamics_data_and_isotopes_in_extxyz() {
        let cell = [[8., 0., 0.], [0.4, 9., 0.], [-1., 2., 10.]];
        let positions = [[0.15, 0., 0.], [0., 0., 0.76]];
        let force = forces(&[[1.0, 0., 0.], [-1.0, 0., 0.]]);
        assert_eq!(force[0][0], -HARTREE_TO_EV / ANGSTROM_PER_BOHR);
        let mut bytes = Vec::new();
        for step in [0, 3] {
            write_frame(
                &mut bytes,
                &[(1, 2), (1, 0)],
                Snapshot {
                    step,
                    energy_ev: -1.25,
                    cell: Some(cell),
                    positions: &positions,
                    forces: &force,
                    md: Some(MdSnapshot {
                        time_fs: step as f64 * 0.5,
                        temperature_k: 322.5,
                        target_k: Some(350.0),
                    }),
                },
            )
            .unwrap();
        }
        let traj = crate::crystal::read_xyz_trajectory(std::str::from_utf8(&bytes).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(traj.nuclei, [(1, 2), (1, 0)]);
        assert_eq!(traj.frames.len(), 2);
        let last = &traj.frames[1];
        assert_eq!(last.lattice, Some(cell));
        assert_eq!(last.energy, Some(-1.25));
        assert_eq!(last.time_fs, Some(1.5));
        assert_eq!(last.temperature_k, Some(322.5));
        assert_eq!(last.target_temperature_k, Some(350.));
        assert_eq!(last.step, Some(3));
        assert_eq!(last.positions, positions);
        assert_eq!(last.forces, force);
    }

    #[test]
    fn streamed_trajectory_only_publishes_complete_new_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trajectory.extxyz");
        let failure = io::write_output_with(&path, false, |output| {
            output.write_all(b"partial trajectory")?;
            Err::<(), _>(std::io::Error::other("calculation failed"))
        });
        assert!(failure.unwrap_err().contains("calculation failed"));
        assert!(!path.exists());
        let count = io::write_output_with(&path, false, |output| {
            output.write_all(b"complete")?;
            Ok(1)
        })
        .unwrap();
        assert_eq!(count, 1);
        assert!(io::write_output_with(&path, false, |file| file.write_all(b"later")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
    }

    #[test]
    fn simulate_refuses_existing_output_and_incompatible_periodic_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input.extxyz");
        let file = path.to_str().unwrap();
        let input = "1\nLattice=\"5 0 0 0 5 0 0 0 5\"\nSi 0 0 0\n";
        std::fs::write(&path, input).unwrap();
        let mut out = Vec::new();
        for (tokens, reason) in [
            (
                vec![file, "--model", "orbmol-v2-fp16", "--out", file],
                "already exists",
            ),
            (vec![file, "--model", "orbmol-v2-fp16"], "periodic XYZ"),
            (
                vec![
                    file,
                    "--model",
                    "orb-v3-conservative-20-omat",
                    "--task",
                    "frequencies",
                ],
                "isolated molecule",
            ),
        ] {
            let result = run(parse(&tokens).unwrap(), &mut out, &mut Vec::new());
            assert!(matches!(result, Err(CliError::Failed(msg)) if msg.contains(reason)));
        }
        assert!(out.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
    }
}
