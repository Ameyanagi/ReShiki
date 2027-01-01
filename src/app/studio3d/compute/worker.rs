//! External MLIP worker requests, process lifetime and trajectory validation.

#[cfg(not(target_arch = "wasm32"))]
use super::super::structure::dot3;
use super::{ComputeConfig, ComputeTask, MlipModel, Structure, element_info};
#[cfg(not(target_arch = "wasm32"))]
use super::{
    ComputeResult, Lattice, TrajectoryFrame, WORKER_CONSTRAINT_ERROR, WORKER_ISOTOPE_MD_ERROR,
    check_frozen_position, has_frozen_internal, len3, scale3, sub3,
};
#[cfg(not(target_arch = "wasm32"))]
use serde::Deserialize;
use serde::Serialize;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

fn build_protocol_request<'a>(
    structure: &Structure,
    config: &'a ComputeConfig,
    truncate_preview: bool,
) -> MlipProtocolRequest<'a> {
    let periodic = structure.cell.is_some();
    let frozen_indices: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();
    let uma_task =
        (config.mlip_model == MlipModel::UmaS1p1).then(|| MlipModel::uma_task_head(structure));
    let take_n = if truncate_preview {
        12
    } else {
        structure.atoms.len()
    };
    MlipProtocolRequest {
        protocol: "reshiki.mlip.v1",
        model: config.mlip_model.short_id(),
        uma_task,
        task: config.task.protocol_name(),
        device: config.device.label(),
        charge: structure.total_charge(),
        spin_multiplicity: structure.recommended_multiplicity(),
        pbc: [periodic; 3],
        slab_cell_opt: config.task == ComputeTask::CellOpt && structure.is_slab(),
        cell_angstrom: structure.cell.map(|c| c.vectors),
        atomic_numbers: structure
            .atoms
            .iter()
            .take(take_n)
            .map(|a| element_info(&a.element).0)
            .collect(),
        positions_angstrom: structure
            .atoms
            .iter()
            .take(take_n)
            .map(|a| {
                if truncate_preview {
                    [
                        (a.xyz[0] * 1000.0).round() / 1000.0,
                        (a.xyz[1] * 1000.0).round() / 1000.0,
                        (a.xyz[2] * 1000.0).round() / 1000.0,
                    ]
                } else {
                    a.xyz
                }
            })
            .collect(),
        frozen_indices,
        fmax_ev_per_angstrom: config.fmax(),
        max_steps: config.max_steps(),
        temperature_k: (config.task == ComputeTask::MolecularDynamics).then(|| config.temp_k()),
    }
}

#[derive(Serialize)]
struct MlipProtocolRequest<'a> {
    protocol: &'static str,
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    uma_task: Option<&'static str>,
    task: &'static str,
    device: &'static str,
    charge: i32,
    spin_multiplicity: u32,
    pbc: [bool; 3],
    /// Relax a and b in their original plane and leave c unchanged.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    slab_cell_opt: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cell_angstrom: Option<[[f64; 3]; 3]>,
    atomic_numbers: Vec<u8>,
    positions_angstrom: Vec<[f64; 3]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    frozen_indices: Vec<usize>,
    fmax_ev_per_angstrom: f64,
    max_steps: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature_k: Option<f64>,
}

pub(in super::super) fn mlip_protocol_preview(
    structure: &Structure,
    config: &ComputeConfig,
) -> String {
    let req = build_protocol_request(structure, config, true);
    let mut json = serde_json::to_string_pretty(&req).unwrap_or_else(|_| "{}".into());
    if structure.atoms.len() > 12 {
        json.push_str(&format!(
            "\n// … {} more atoms omitted from preview",
            structure.atoms.len() - 12
        ));
    }
    json
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
struct MlipWorkerFrame {
    energy_ev: f64,
    #[serde(default)]
    forces_ev_per_angstrom: Vec<[f64; 3]>,
    #[serde(default)]
    positions_angstrom: Vec<[f64; 3]>,
    #[serde(default)]
    cell_angstrom: Option<[[f64; 3]; 3]>,
    #[serde(default)]
    pressure_gpa: Option<f64>,
    #[serde(default)]
    converged: Option<bool>,
}

/// Parse a shell-like worker command string, respecting single and double quotes.
#[cfg(not(target_arch = "wasm32"))]
pub(in super::super) fn split_command_args(cmd: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for c in cmd.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            None => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

/// Resolve a worker command to `(executable, args)` when present on `PATH` or as an explicit file.
#[cfg(not(target_arch = "wasm32"))]
pub(in super::super) fn resolve_worker_exe(cmd: &str) -> Option<(String, Vec<String>)> {
    use std::path::{Path, PathBuf};

    let mut parts = split_command_args(cmd).into_iter();
    let program = PathBuf::from(parts.next()?);

    let runnable = |path: &Path| {
        let Ok(metadata) = path.metadata() else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        metadata.is_file()
    };
    let resolve = |path: PathBuf| {
        #[cfg(windows)]
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"))
        {
            // Append, so a dotted basename such as worker.v2 stays intact.
            return ["exe", "com"]
                .into_iter()
                .map(|ext| path.with_added_extension(ext))
                .find(|candidate| runnable(candidate));
        }
        runnable(&path).then_some(path)
    };
    let path = if program.components().count() > 1 {
        resolve(program)?
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .find_map(|dir| resolve(dir.join(&program)))?
    };
    // Launch the checked file instead of repeating the platform's command search.
    let exe = std::path::absolute(path)
        .ok()?
        .into_os_string()
        .into_string()
        .ok()?;
    Some((exe, parts.collect()))
}

/// Execute a configured `reshiki.mlip.v1` JSONL stdio worker subprocess with cooperative
/// cancellation (terminates the child process immediately on cancel) and a 120 s timeout.
#[cfg(not(target_arch = "wasm32"))]
pub(in super::super) fn try_run_stdio_worker_cancellable(
    original: &Structure,
    config: &ComputeConfig,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ComputeResult, String> {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    original.validate_elements()?;
    if config.task != ComputeTask::SinglePoint && has_frozen_internal(original) {
        return Err(WORKER_CONSTRAINT_ERROR.into());
    }
    if matches!(config.task, ComputeTask::Conformers | ComputeTask::Neb) {
        return Err(super::WORKER_ENSEMBLE_ERROR.into());
    }
    if config.is_isotope_md(original) {
        return Err(WORKER_ISOTOPE_MD_ERROR.into());
    }

    let Some((exe, args)) = resolve_worker_exe(&config.worker_cmd) else {
        let head = split_command_args(&config.worker_cmd)
            .into_iter()
            .next()
            .unwrap_or_default();
        return Err(if head.is_empty() {
            "Empty worker command".into()
        } else {
            format!("`{head}` not found or not executable")
        });
    };

    let req = build_protocol_request(original, config, false);
    let payload = serde_json::to_string(&req).map_err(|e| e.to_string())?;

    let mut child = Command::new(&exe)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn `{exe}`: {e}"))?;

    let stdin_pipe = child.stdin.take();
    let stdin_handle = std::thread::spawn(move || {
        if let Some(mut stdin) = stdin_pipe {
            let _ = writeln!(stdin, "{payload}");
        }
    });

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });

    let started = Instant::now();
    let timeout = Duration::from_secs(120);
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Worker run canceled".into());
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Worker timed out after 120 s".into());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Worker wait error: {e}"));
            }
        }
    };

    let _ = stdin_handle.join();
    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let err = String::from_utf8_lossy(&stderr_bytes);
        return Err(format!("Worker exited with {status}: {}", err.trim()));
    }

    parse_worker_output(original, config, &String::from_utf8_lossy(&stdout_bytes))
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_worker_output(
    original: &Structure,
    config: &ComputeConfig,
    stdout: &str,
) -> Result<ComputeResult, String> {
    let mut parsed_frames: Vec<MlipWorkerFrame> = Vec::new();
    for (line_idx, line) in stdout.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let frame = serde_json::from_str::<MlipWorkerFrame>(trimmed)
            .map_err(|e| format!("Malformed JSONL frame on line {}: {e}", line_idx + 1))?;
        parsed_frames.push(frame);
    }
    if parsed_frames.is_empty() {
        return Err("Worker returned no JSONL frames".into());
    }

    let n_atoms = original.atoms.len();
    let e0 = parsed_frames.first().map_or(0.0, |f| f.energy_ev);
    let fmax_target = config.fmax();
    let mut frames: Vec<TrajectoryFrame> = Vec::with_capacity(parsed_frames.len());
    let mut last_converged = None;
    let slab_normal = if config.task == ComputeTask::CellOpt && original.is_slab() {
        original
            .cell
            .and_then(|cell| cell.reciprocal())
            .map(|[_, _, n]| scale3(n, 1. / len3(n)))
    } else {
        None
    };

    for (frame_number, wf) in (1..).zip(parsed_frames) {
        if !wf.energy_ev.is_finite() {
            return Err(format!("Frame {frame_number}: non-finite energy_ev"));
        }
        let coords = if wf.positions_angstrom.len() == n_atoms {
            if !wf
                .positions_angstrom
                .iter()
                .all(|p| p.iter().all(|v| v.is_finite()))
            {
                return Err(format!(
                    "Frame {frame_number}: non-finite positions_angstrom"
                ));
            }
            wf.positions_angstrom
        } else if config.task == ComputeTask::SinglePoint && wf.positions_angstrom.is_empty() {
            original.atoms.iter().map(|a| a.xyz).collect()
        } else {
            return Err(format!(
                "Frame {frame_number}: expected {n_atoms} positions, got {}",
                wf.positions_angstrom.len()
            ));
        };

        if wf.forces_ev_per_angstrom.len() != n_atoms {
            return Err(format!(
                "Frame {frame_number}: expected {n_atoms} force vectors, got {}",
                wf.forces_ev_per_angstrom.len()
            ));
        }
        if !wf
            .forces_ev_per_angstrom
            .iter()
            .all(|f| f.iter().all(|v| v.is_finite()))
        {
            return Err(format!("Frame {frame_number}: non-finite force vector"));
        }

        let cell = if let Some(vectors) = wf.cell_angstrom {
            let input = original.cell.ok_or_else(|| {
                format!("Frame {frame_number}: unexpected cell_angstrom for a molecule")
            })?;
            if !vectors.iter().all(|v| v.iter().all(|c| c.is_finite())) {
                return Err(format!("Frame {frame_number}: non-finite cell_angstrom"));
            }
            let lat = Lattice { vectors };
            if !lat.volume().is_finite() || lat.volume() < 1.0 {
                return Err(format!(
                    "Frame {frame_number}: degenerate cell_angstrom (volume {:.3} Å³)",
                    lat.volume()
                ));
            }
            if config.task == ComputeTask::CellOpt {
                if let Some(normal) = slab_normal {
                    let [a, b, c] = vectors;
                    let changed = len3(sub3(c, input.vectors[2])) > 1e-6
                        || [a, b].iter().any(|&v| dot3(v, normal).abs() > 1e-6);
                    if changed {
                        return Err(format!(
                            "Frame {frame_number}: worker changed the fixed slab vector or tilted the surface plane"
                        ));
                    }
                }
                Some(lat)
            } else {
                // Allow decimal rounding of an echoed cell, but keep the exact input.
                if vectors
                    .iter()
                    .flatten()
                    .zip(input.vectors.iter().flatten())
                    .any(|(a, b)| (a - b).abs() > 1e-6)
                {
                    return Err(format!(
                        "Frame {frame_number}: worker changed the fixed cell_angstrom"
                    ));
                }
                Some(input)
            }
        } else if config.task == ComputeTask::CellOpt {
            return Err(format!(
                "Frame {frame_number}: missing cell_angstrom for cell relaxation"
            ));
        } else {
            original.cell
        };

        // Exclude frozen atoms from forces and Fmax, consistent with the local relaxer.
        let mut forces = Vec::with_capacity(n_atoms);
        let mut fmax = 0.0_f64;
        for ((atom, &position), f) in original
            .atoms
            .iter()
            .zip(&coords)
            .zip(wf.forces_ev_per_angstrom)
        {
            if atom.frozen
                && matches!(
                    config.task,
                    ComputeTask::GeometryOpt
                        | ComputeTask::CellOpt
                        | ComputeTask::MolecularDynamics
                )
            {
                // A changing lattice carries frozen atoms at fixed fractional coordinates.
                let expected = if let (Some(input), Some(current)) = (original.cell, cell)
                    && input != current
                {
                    let frac = input.fractional(atom.xyz).ok_or_else(|| {
                        format!("Frame {frame_number}: degenerate input cell_angstrom")
                    })?;
                    current.cartesian(frac)
                } else {
                    atom.xyz
                };
                check_frozen_position(expected, position)
                    .map_err(|message| format!("Frame {frame_number}: {message}"))?;
            }
            let active_f = if atom.frozen { [0.0; 3] } else { f };
            fmax = fmax.max(len3(active_f));
            forces.push(active_f);
        }

        last_converged = wf.converged;
        frames.push(TrajectoryFrame {
            energy_ev: Some(wf.energy_ev),
            delta_e_ev: Some(wf.energy_ev - e0),
            fmax_ev_a: Some(fmax),
            pressure: wf
                .pressure_gpa
                .filter(|p| p.is_finite())
                .map(super::Pressure::CellGpa),
            coords,
            cell,
            forces,
            ..TrajectoryFrame::default()
        });
    }
    let final_fmax = frames.last().and_then(|f| f.fmax_ev_a).unwrap_or(0.0);
    let converged = match config.task {
        // Only the worker can confirm stress convergence for a variable cell.
        ComputeTask::CellOpt => last_converged == Some(true) && final_fmax <= fmax_target,
        ComputeTask::GeometryOpt => last_converged.unwrap_or(true) && final_fmax <= fmax_target,
        ComputeTask::SinglePoint
        | ComputeTask::MolecularDynamics
        | ComputeTask::Frequencies
        | ComputeTask::Conformers
        | ComputeTask::Neb => last_converged.unwrap_or(true),
    };
    let active_frame = frames.len().saturating_sub(1);
    let target_engine = config.target_engine_label(original);

    Ok(ComputeResult {
        executed_backend: format!("MLIP Worker ({target_engine})"),
        target_engine,
        task: config.task,
        fmax_target,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged,
        frames,
        active_frame,
        applied_frame: None,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
    })
}
