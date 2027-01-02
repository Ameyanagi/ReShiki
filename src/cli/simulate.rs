//! Molecular and periodic calculations through the same worker jobs as Studio.
use super::{
    args::{SimTask, Simulate},
    host::{CliError, labelled},
    io,
};
use crate::qcdata::{ANGSTROM_PER_BOHR, HARTREE_TO_EV};
use reshiki_agent::ops::budget::Budgets;
use reshiki_xtb_jobs::{
    periodic::{
        CellOptOptions, FixedModel, MACE_WEIGHTS_SHA256, MdJob, MdOptions, PET_WEIGHTS_SHA256,
        PetConfig, PetOptimizer, run_cell_opt, run_nvt_md_streaming,
    },
    run::{Job, Properties, run_with_step_gradients},
    search::Structure,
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

fn mace_model() -> Result<FixedModel, CliError> {
    reshiki_mlip::mace_model_dir()
        .map(FixedModel::MaceMetal)
        .ok_or_else(|| {
            CliError::Failed("Set RESHIKI_MACE_MODEL to the converted model directory".into())
        })
}

pub(super) fn pet_config(device: MlipDevice) -> Result<PetConfig, CliError> {
    PetConfig::from_env(match device {
        MlipDevice::Auto => None,
        MlipDevice::Cpu => Some(false),
        MlipDevice::Gpu => Some(true),
    })
    .map_err(CliError::Failed)
}

fn batch_structures(mut text: &str) -> Result<Vec<Structure>, String> {
    use crate::qcdata::{MAX_FRAMES, MAX_TRAJECTORY_ATOMS};
    let mut structures = Vec::new();
    let mut atoms = 0;
    loop {
        text = text.trim_start();
        if text.is_empty() {
            break;
        }
        let index = structures.len() + 1;
        if index > MAX_FRAMES {
            return Err(format!("--batch accepts at most {MAX_FRAMES} frames"));
        }
        // The single-frame reader enforces its atom limit and validates the
        // comment and every atom row. The next frame may change species.
        let crate::crystal::XyzTrajectory { nuclei, mut frames } =
            crate::crystal::read_xyz_frame(text).map_err(|e| {
                let detail = e.to_string();
                let detail = detail.trim_start_matches("Trajectory frame 1: ");
                format!("Batch frame {index}: {detail}")
            })?;
        let frame = frames
            .pop()
            .ok_or_else(|| format!("Batch frame {index}: missing XYZ frame"))?;
        let cell_ang = frame.lattice.ok_or_else(|| {
            format!("Batch frame {index}: --batch requires a periodic XYZ Lattice")
        })?;
        atoms += nuclei.len();
        if atoms > MAX_TRAJECTORY_ATOMS {
            return Err(format!(
                "--batch accepts at most {MAX_TRAJECTORY_ATOMS} atom rows"
            ));
        }
        // Advance exactly the count, comment and validated rows, including
        // their original line endings. Reject any nonblank trailing content.
        let bytes: usize = text
            .split_inclusive('\n')
            .take(2 + nuclei.len())
            .map(str::len)
            .sum();
        text = &text[bytes..];
        structures.push(Structure {
            numbers: nuclei.into_iter().map(|(z, _)| z).collect(),
            positions_ang: frame.positions,
            cell_ang,
        });
    }
    if structures.is_empty() {
        return Err("--batch needs at least one XYZ frame".into());
    }
    Ok(structures)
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
    let mut summary = Map::from_iter([
        ("task".into(), json!(command.task)),
        ("model".into(), json!(command.model)),
    ]);
    if command.model != "pet-oam-l" {
        summary.insert("threads".into(), json!(command.threads));
    }
    if command.batch {
        let structures = batch_structures(text)
            .map_err(|e| CliError::Failed(format!("{}: {e}", command.file.display())))?;
        let started = Instant::now();
        let cancel = Cancel::default();
        let failed = |(index, e)| CliError::Failed(format!("Batch frame {index}: {e}"));
        let (energies, engine, backend, sha) =
            if matches!(command.model, "mace-mp-0b3" | "pet-oam-l") {
                let (model, digest) = if command.model == "pet-oam-l" {
                    (
                        FixedModel::Pet(pet_config(command.device)?),
                        PET_WEIGHTS_SHA256,
                    )
                } else {
                    (mace_model()?, MACE_WEIGHTS_SHA256)
                };
                let energies = model.batch_energies(&structures, &cancel).map_err(failed)?;
                (
                    energies,
                    model.engine(),
                    model.backend().to_owned(),
                    Some(digest.to_owned()),
                )
            } else {
                let config = mlip_open(command.model, command.device).map_err(CliError::Failed)?;
                let sha = config.weights_sha256.clone();
                let exe = std::env::current_exe().map_err(|e| {
                    CliError::Failed(format!("cannot locate worker executable: {e}"))
                })?;
                let batch = reshiki_xtb_jobs::periodic::orb_batch_energies(
                    &exe,
                    config,
                    &structures,
                    command.threads,
                    &cancel,
                )
                .map_err(failed)?;
                (batch.energies_ev, batch.engine, batch.backend, sha)
            };
        let results = structures.iter().zip(energies).map(|(frame, energy_ev)| {
            json!({"atoms": frame.numbers.len(), "cell_ang": frame.cell_ang, "energy_ev": energy_ev})
        }).collect::<Vec<_>>();
        summary.extend([
            ("batch".into(), json!(true)),
            (
                "engine".into(),
                json!({"name": engine.name, "version": engine.version}),
            ),
            ("weights_sha256".into(), json!(sha)),
            ("backend".into(), json!(backend)),
            ("frames".into(), json!(results.len())),
            ("results".into(), serde_json::Value::Array(results)),
            (
                "elapsed_seconds".into(),
                json!(started.elapsed().as_secs_f64()),
            ),
        ]);
        return writeln!(out, "{}", labelled(summary)).map_err(CliError::Stdout);
    }
    let crate::crystal::XyzTrajectory { nuclei, frames } = crate::crystal::read_xyz_frame(text)
        .map_err(|e| CliError::Failed(format!("{}: {e}", command.file.display())))?;
    let first = frames
        .into_iter()
        .next()
        .ok_or_else(|| CliError::Failed("missing XYZ frame".into()))?;
    let cell = first.lattice;
    let direct = match (command.model, cell) {
        ("polymer-ff", Some(c)) => Some((FixedModel::Polymer, c)),
        ("mace-mp-0b3", Some(c)) => Some((mace_model()?, c)),
        ("pet-oam-l", Some(c)) => {
            let mut config = pet_config(command.device)?;
            if command.task == SimTask::Optimize {
                config.optimizer = command.optimizer.resolve(nuclei.len());
                if config.optimizer != PetOptimizer::Lbfgs
                    && nuclei.len() > crate::qcdata::MAX_HESSIAN_ATOMS
                {
                    return Err(CliError::Failed(format!(
                        "ANC-RFO requires at most {} atoms. Use --optimizer auto or lbfgs.",
                        crate::qcdata::MAX_HESSIAN_ATOMS
                    )));
                }
                summary.insert("optimizer".into(), json!(config.optimizer));
            }
            Some((FixedModel::Pet(config), c))
        }
        ("polymer-ff" | "mace-mp-0b3" | "pet-oam-l", None) => {
            return Err(CliError::Failed(format!(
                "{} requires a periodic XYZ Lattice",
                command.model
            )));
        }
        _ => None,
    };
    if cell.is_some()
        && direct.is_none()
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
    let mlip = if command.method == Method::Mlip && direct.is_none() {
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
    summary.extend([
        ("charge".into(), json!(command.charge)),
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
    if let Some((FixedModel::MaceMetal(_), _)) = &direct {
        summary.insert("weights_sha256".into(), json!(MACE_WEIGHTS_SHA256));
    }
    if let Some((FixedModel::Pet(_), _)) = &direct {
        summary.insert("weights_sha256".into(), json!(PET_WEIGHTS_SHA256));
    }
    if command.task == SimTask::Optimize {
        summary.insert(
            "convergence".into(),
            json!(if command.tight { "tight" } else { "normal" }),
        );
    }
    let result = match (command.task, direct) {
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
            // Record only the endpoints. The model setup and first force call
            // can dominate short runs, especially on a cold GPU.
            let mut initial = std::time::Duration::ZERO;
            let mut integration = std::time::Duration::ZERO;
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
                        if state.step == 0 {
                            initial = started.elapsed();
                        } else if state.step == opts.steps {
                            integration = started.elapsed() - initial;
                        }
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
                ("initial_seconds".into(), json!(initial.as_secs_f64())),
                (
                    "integration_seconds".into(),
                    json!(integration.as_secs_f64()),
                ),
                ("evaluations".into(), json!(last.step + 1)),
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
        (SimTask::CellOptimize, direct) | (SimTask::Optimize, direct @ Some(_)) => {
            let opts = CellOptOptions {
                max_steps: command.steps,
                ..Default::default()
            };
            let report = match direct {
                Some((model, lattice)) => model.relax(
                    job,
                    lattice,
                    (command.task == SimTask::CellOptimize).then_some(opts),
                    &cancel,
                ),
                None => run_cell_opt(&exe, job, opts, &cancel, |_| {}),
            }
            .map_err(failed)?;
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
                ("evaluations".into(), json!(report.evaluations)),
                ("cell_ang".into(), json!(last.cell_ang)),
                ("pressure_gpa".into(), json!(last.pressure_gpa)),
                ("positions_ang".into(), json!(last.positions_ang)),
            ]);
            if let Some(step) = report.lbfgs_start {
                summary.insert("lbfgs_start".into(), json!(step));
            }
            if let Some(sizes) = &report.pet_component_sizes {
                summary.insert("pet_component_sizes".into(), json!(sizes));
                if sizes.len() > 1 {
                    let _ = writeln!(
                        err,
                        "reshiki: warning: PET sees {} disconnected groups at the final geometry. Check fragment placement before interpreting the energy.",
                        sizes.len()
                    );
                }
            }
            if command.task == SimTask::CellOptimize {
                summary.insert("stress_max_gpa".into(), json!(last.stress_max_gpa));
            }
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
            let gradients = command.task == SimTask::Gradient;
            let (point, sites) = model
                .single_point_with_sites(&job, lattice, gradients, &cancel)
                .map_err(failed)?;
            if let Some(sites) = sites {
                summary.insert("network_sites".into(), json!(sites));
            }
            if gradients || sites.is_none() {
                summary.insert("stress_gpa".into(), json!(point.stress_gpa));
            }
            let energy_ev = point.energy_ev;
            let positions = job.positions;
            let forces = if gradients {
                point.forces_ev_per_ang
            } else {
                Vec::new()
            };
            if command.task == SimTask::Gradient {
                let scale = -ANGSTROM_PER_BOHR / HARTREE_TO_EV;
                let gradient: Vec<_> = forces.iter().map(|v| v.map(|f| f * scale)).collect();
                summary.insert("gradient_hartree_per_bohr".into(), json!(gradient));
                summary.insert("forces_ev_per_ang".into(), json!(forces));
            }
            if let Some(path) = &command.output {
                io::write_output_with(path, false, |file| {
                    write_frame(
                        file,
                        &nuclei,
                        Snapshot {
                            step: 0,
                            energy_ev,
                            cell,
                            positions: &positions,
                            forces: &forces,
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
                energy_ev,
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
                summary.insert("positions_ang".into(), json!(report.positions));
                summary.insert("evaluations".into(), json!(report.evaluations.len()));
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
    fn orb_batch_uses_automatic_spin_for_each_cell() {
        let base = [
            "input.extxyz",
            "--model",
            "orb-v3-conservative-20-omat",
            "--batch",
        ];
        let cmd = parse(&base).unwrap();
        assert_eq!(cmd.uhf, None);
        assert!(cmd.batch);
        for extra in [["--task", "gradient"], ["--uhf", "0"], ["--charge", "1"]] {
            assert!(parse(&[&base[..], &extra].concat()).is_err());
        }
        assert!(parse(&["input.xyz", "--model", "gfn2", "--batch"]).is_err());
    }

    #[test]
    fn batch_is_opt_in_for_neutral_mace_energies() {
        let base = ["input.extxyz", "--model", "mace-mp-0b3"];
        assert!(!parse(&base).unwrap().batch);
        let batch = |extra: &[&str]| parse(&[&base[..], &["--batch"], extra].concat());
        let default = batch(&[]).unwrap();
        assert!(default.batch);
        assert_eq!(default.task, SimTask::Energy);
        assert_eq!(default.device, MlipDevice::Auto);
        assert_eq!(default.threads, 4);
        assert_eq!((default.charge, default.uhf), (0, Some(0)));
        assert!(batch(&["--task", "energy", "--device", "gpu", "--threads", "4"]).is_ok());
        for extra in [
            ["--device", "cpu"],
            ["--threads", "1"],
            ["--task", "gradient"],
            ["--charge", "1"],
            ["--uhf", "1"],
            ["--out", "results.xyz"],
        ] {
            assert!(batch(&extra).is_err(), "{extra:?}");
        }
        assert!(parse(&["input.xyz", "--batch", "--model", "polymer-ff"]).is_err());
    }

    const AU: &str = "1\r\nLattice=\"4 0 0 0 4 0 0 0 4\"\r\nAu 0 0 0\r\n";

    #[test]
    fn batch_frames_have_independent_species_properties_and_cells() {
        let input = format!(
            "\n{AU}\r\n2\nLattice=\"5 0 0 0.3 6 0 0 0 7\" Properties=pos:R:3:Z:I:1\n0 0 0 46\n1 2 3 8"
        );
        let frames = batch_structures(&input).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].numbers, [79]);
        assert_eq!(frames[0].cell_ang[1], [0., 4., 0.]);
        assert_eq!(frames[1].numbers, [46, 8]);
        assert_eq!(frames[1].positions_ang[1], [1., 2., 3.]);
        assert_eq!(frames[1].cell_ang[1], [0.3, 6., 0.]);
    }

    #[test]
    fn batch_rejects_empty_oversized_and_malformed_frames_before_inference() {
        assert!(batch_structures(" \n").is_err());
        assert!(batch_structures(&AU.repeat(crate::qcdata::MAX_FRAMES + 1)).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("batch.xyz");
        for tail in [
            "extra line",
            "0\n\n",
            "2\nLattice=\"4 0 0 0 4 0 0 0 4\"\nO 0 0 0\n",
            "1\nno lattice\nO 0 0 0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T F\"\nO 0 0 0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\"\nO 0 NaN 0\n",
            "18446744073709551615\n",
        ] {
            std::fs::write(&path, format!("{AU}{tail}")).unwrap();
            let command =
                parse(&[path.to_str().unwrap(), "--batch", "--model", "mace-mp-0b3"]).unwrap();
            let mut out = Vec::new();
            let result = run(command, &mut out, &mut Vec::new());
            assert!(
                matches!(result, Err(CliError::Failed(msg)) if msg.contains("Batch frame 2")),
                "{tail:?}"
            );
            assert!(out.is_empty());
        }
    }

    #[test]
    fn direct_models_require_supported_devices_tasks_and_periodicity() {
        for (model, unsupported) in [("polymer-ff", "gpu"), ("mace-mp-0b3", "cpu")] {
            assert!(parse(&["input.xyz", "--model", model, "--device", unsupported]).is_err());
        }
        for model in ["polymer-ff", "mace-mp-0b3", "pet-oam-l"] {
            assert!(parse(&["input.xyz", "--model", model, "--task", "frequencies"]).is_err());
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("molecule.xyz");
            std::fs::write(&file, "2\nH2\nH 0 0 0\nH 0 0 0.74\n").unwrap();
            let cmd = parse(&[file.to_str().unwrap(), "--model", model]).unwrap();
            let result = run(cmd, &mut Vec::new(), &mut Vec::new());
            assert!(matches!(result,Err(CliError::Failed(msg)) if msg.contains("Lattice")));
        }
    }

    #[test]
    fn optimizer_selection_is_specific_to_pet_fixed_cell_relaxation() {
        let base = ["cell.extxyz", "--model", "pet-oam-l", "--task", "optimize"];
        assert_eq!(parse(&base).unwrap().optimizer, PetOptimizer::Auto);
        for (flag, expected) in [
            ("auto", PetOptimizer::Auto),
            ("anc", PetOptimizer::Anc),
            ("fixed30", PetOptimizer::Fixed30),
            ("adaptive", PetOptimizer::Adaptive),
            ("lbfgs", PetOptimizer::Lbfgs),
        ] {
            let cmd = parse(&[&base[..], &["--optimizer", flag]].concat()).unwrap();
            assert_eq!(cmd.optimizer, expected);
        }
        for (model, task, flag) in [
            ("mace-mp-0b3", "optimize", "lbfgs"),
            ("pet-oam-l", "cell-optimize", "adaptive"),
            ("pet-oam-l", "md", "anc"),
            ("pet-oam-l", "optimize", "unknown"),
        ] {
            assert!(
                parse(&[
                    "cell.extxyz",
                    "--model",
                    model,
                    "--task",
                    task,
                    "--optimizer",
                    flag
                ])
                .is_err()
            );
        }
    }

    #[test]
    fn pet_supports_neutral_periodic_simulations_and_batch_energy() {
        let base = &["input.extxyz", "--model", "pet-oam-l"][..];
        assert_eq!(parse(base).unwrap().device, MlipDevice::Auto);
        for task in ["energy", "gradient", "optimize", "cell-optimize", "md"] {
            let cmd = parse(&[base, &["--task", task, "--device", "cpu"]].concat()).unwrap();
            assert_eq!(cmd.method, Method::Mlip);
            assert_eq!(cmd.device, MlipDevice::Cpu);
            assert_eq!((cmd.charge, cmd.uhf, cmd.threads), (0, Some(0), 1));
        }
        let batch = parse(&[base, &["--batch", "--device", "gpu", "--uhf", "0"]].concat()).unwrap();
        assert!(batch.batch);
        assert_eq!(batch.task, SimTask::Energy);
        assert_eq!(batch.device, MlipDevice::Gpu);
        assert_eq!(batch.threads, 1);
        for flags in [
            &["--charge", "-1"][..],
            &["--uhf", "1"],
            &["--threads", "1"],
            &["--threads", "4"],
            &["--device", "mps"],
            &["--device", "metal"],
            &["--batch", "--charge", "1"],
            &["--batch", "--uhf", "1"],
            &["--batch", "--task", "gradient"],
            &["--batch", "--out", "result.extxyz"],
        ] {
            assert!(parse(&[base, flags].concat()).is_err(), "{flags:?}");
        }
    }

    #[test]
    fn mace_and_pet_default_to_zero_uhf_before_electron_counting() {
        let mace = ["input.xyz", "--model", "mace-mp-0b3"];
        assert_eq!(parse(&mace).unwrap().uhf, Some(0));
        assert_eq!(
            parse(&["input.xyz", "--model", "pet-oam-l"]).unwrap().uhf,
            Some(0)
        );
        let explicit = parse(&[&mace[..], &["--uhf", "1"]].concat()).unwrap();
        assert_eq!(explicit.uhf, Some(1));
        for model in ["polymer-ff", "orb-v3-conservative-20-omat", "gfn2"] {
            assert_eq!(parse(&["input.xyz", "--model", model]).unwrap().uhf, None);
        }
    }

    #[test]
    fn mace_accepts_atomic_and_cell_relaxation() {
        for (task, expected) in [
            ("optimize", SimTask::Optimize),
            ("cell-optimize", SimTask::CellOptimize),
        ] {
            assert!(parse(&["input.xyz", "--model", "polymer-ff", "--task", task]).is_err());
            let args = [
                "input.xyz",
                "--model",
                "mace-mp-0b3",
                "--task",
                task,
                "--steps",
                "7",
            ];
            let command = parse(&args).unwrap();
            assert_eq!(command.task, expected);
            assert_eq!(command.threads, 4);
            assert_eq!(command.steps, 7);
            let tight = parse(&[&args[..], &["--convergence", "tight"]].concat());
            if expected == SimTask::Optimize {
                assert!(tight.unwrap().tight);
            } else {
                assert!(tight.is_err());
            }
            assert!(parse(&[&args[..], &["--threads", "1"]].concat()).is_err());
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
        assert_eq!(summary["evaluations"], 6);
        let initial = summary["initial_seconds"].as_f64().unwrap();
        let integration = summary["integration_seconds"].as_f64().unwrap();
        assert!(initial > 0. && integration > 0.);
        assert!(initial + integration <= summary["elapsed_seconds"].as_f64().unwrap());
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
