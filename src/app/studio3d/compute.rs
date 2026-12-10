//! Unified 3D calculation engine setup for Force Fields, xTB, and Machine Learning
//! Interatomic Potentials (MLIP), with a monotonically converging backtracking
//! line-search Local Preview relaxer, read-only trajectory frames (with per-frame
//! coordinates, cells, forces), auto-selected UMA task (OMol / OMat / OC20),
//! and a dual-axis Energy/Fmax vector convergence chart.
use super::structure::{Lattice, Structure, add3, element_info, len3, scale3, sub3};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
#[cfg(not(target_arch = "wasm32"))]
use serde::Deserialize;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendFamily {
    Mlip,
    ForceField,
    Xtb,
}

impl BackendFamily {
    pub(super) const ALL: [Self; 3] = [Self::Mlip, Self::ForceField, Self::Xtb];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Mlip => "ML Potential",
            Self::ForceField => "Force Field",
            Self::Xtb => "xTB",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MlipModel {
    UmaS1p1,
    MaceMp0b3,
    OrbV3,
    SevenNetOmpa,
    LocalDemo,
    CustomStdio,
}

impl MlipModel {
    pub(super) const ALL: [Self; 6] = [
        Self::UmaS1p1,
        Self::MaceMp0b3,
        Self::OrbV3,
        Self::SevenNetOmpa,
        Self::LocalDemo,
        Self::CustomStdio,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::UmaS1p1 => "UMA-S-1p1 (auto task)",
            Self::MaceMp0b3 => "MACE-MP-0b3 (materials)",
            Self::OrbV3 => "Orb-v3 (conservative)",
            Self::SevenNetOmpa => "SevenNet-MF-ompa",
            Self::LocalDemo => "Local Preview (Harmonic+LJ)",
            Self::CustomStdio => "Custom JSONL worker…",
        }
    }

    pub(super) fn short_id(self) -> &'static str {
        match self {
            Self::UmaS1p1 => "uma-s-1p1",
            Self::MaceMp0b3 => "mace-mp-0b3",
            Self::OrbV3 => "orb-v3",
            Self::SevenNetOmpa => "sevennet-mf-ompa",
            Self::LocalDemo => "local-preview-lj",
            Self::CustomStdio => "custom-jsonl-stdio",
        }
    }

    /// Choose the right UMA task head automatically based on structure domain.
    pub(super) fn uma_task_head(structure: &Structure) -> &'static str {
        if structure.cell.is_none() {
            "OMol"
        } else if structure.is_slab() {
            "OC20"
        } else {
            "OMat"
        }
    }
}

impl std::fmt::Display for MlipModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceFieldKind {
    Mmff94s,
    Uff,
}

impl ForceFieldKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Mmff94s => "MMFF94s",
            Self::Uff => "UFF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XtbMethod {
    Gfn2Xtb,
    GfnFf,
}

impl XtbMethod {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Gfn2Xtb => "GFN2-xTB",
            Self::GfnFf => "GFN-FF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeTask {
    SinglePoint,
    GeometryOpt,
    CellOpt,
    MolecularDynamics,
}

impl ComputeTask {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::SinglePoint => "Single point",
            Self::GeometryOpt => "Optimize atoms",
            Self::CellOpt => "Cell + ions",
            Self::MolecularDynamics => "MD (NVT)",
        }
    }

    pub(super) fn protocol_name(self) -> &'static str {
        match self {
            Self::SinglePoint => "single_point",
            Self::GeometryOpt => "opt",
            Self::CellOpt => "cell_opt",
            Self::MolecularDynamics => "md_nvt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Auto,
    Metal,
    Cuda,
    Cpu,
}

impl Device {
    pub(super) const ALL: [Self; 4] = [Self::Auto, Self::Metal, Self::Cuda, Self::Cpu];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Metal => "Metal",
            Self::Cuda => "CUDA",
            Self::Cpu => "CPU",
        }
    }
}

impl std::fmt::Display for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone)]
pub(super) struct ComputeConfig {
    pub family: BackendFamily,
    pub mlip_model: MlipModel,
    pub force_field: ForceFieldKind,
    pub xtb_method: XtbMethod,
    pub task: ComputeTask,
    pub device: Device,
    pub fmax_input: String,
    pub steps_input: String,
    pub temp_k_input: String,
    pub worker_cmd: String,
    pub worker_status: String,
    pub show_protocol: bool,
    pub show_force_vectors: bool,
}

impl Default for ComputeConfig {
    fn default() -> Self {
        Self {
            family: BackendFamily::Mlip,
            mlip_model: MlipModel::UmaS1p1,
            force_field: ForceFieldKind::Mmff94s,
            xtb_method: XtbMethod::Gfn2Xtb,
            task: ComputeTask::GeometryOpt,
            device: Device::Auto,
            fmax_input: "0.05".into(),
            steps_input: "40".into(),
            temp_k_input: "300".into(),
            worker_cmd: "reshiki-mlip-worker --model uma-s-1p1 --jsonl".into(),
            worker_status: "Offline · Local Preview active".into(),
            show_protocol: false,
            show_force_vectors: false,
        }
    }
}

impl ComputeConfig {
    pub(super) fn fmax(&self) -> f64 {
        self.fmax_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.05)
    }

    pub(super) fn max_steps(&self) -> usize {
        self.steps_input
            .trim()
            .parse::<usize>()
            .ok()
            .unwrap_or(40)
            .clamp(1, 300)
    }

    pub(super) fn temp_k(&self) -> f64 {
        self.temp_k_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(300.0)
    }

    pub(super) fn worker_is_available(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.family == BackendFamily::Mlip
                && self.mlip_model != MlipModel::LocalDemo
                && resolve_worker_exe(&self.worker_cmd).is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    pub(super) fn unavailability_reason(
        &self,
        is_periodic: bool,
        force_local: bool,
    ) -> Option<&'static str> {
        if self.task == ComputeTask::CellOpt && !is_periodic {
            return Some("Cell + ion relaxation requires an active periodic unit cell.");
        }
        if is_periodic && self.family == BackendFamily::ForceField {
            return Some(
                "Classical MMFF94s/UFF does not support periodic boundary conditions — switch to ML Potential.",
            );
        }
        if is_periodic && self.family == BackendFamily::Xtb && self.task == ComputeTask::CellOpt {
            return Some(
                "Periodic cell stress is handled by ML Potential (or periodic DFT input).",
            );
        }
        if self.task == ComputeTask::MolecularDynamics
            && (force_local || !self.worker_is_available())
        {
            return Some(if force_local {
                "NVT MD requires an external MLIP/xTB worker (not available in Local preview)."
            } else {
                "NVT MD requires an external MLIP/xTB worker (use ASE / MLIP in Input tab or connect worker)."
            });
        }
        None
    }

    pub(super) fn target_engine_label(&self, structure: &Structure) -> String {
        match self.family {
            BackendFamily::Mlip => {
                if self.mlip_model == MlipModel::UmaS1p1 {
                    format!("UMA-S-1p1 ({})", MlipModel::uma_task_head(structure))
                } else {
                    self.mlip_model.label().to_owned()
                }
            }
            BackendFamily::ForceField => self.force_field.label().to_owned(),
            BackendFamily::Xtb => self.xtb_method.label().to_owned(),
        }
    }
}

/// Complete immutable snapshot of one optimization step (coordinates + cell + forces + scalars).
#[derive(Debug, Clone)]
pub(super) struct TrajectoryFrame {
    /// Physical strain energy (eV) of the local Harmonic+WCA model (zero fake per-element offsets).
    #[cfg_attr(not(test), allow(dead_code))]
    pub energy_ev: f64,
    /// Change in energy relative to step 0 (<= 0.0 eV monotonically).
    pub delta_e_ev: f64,
    pub fmax_ev_a: f64,
    pub pressure_gpa: Option<f64>,
    pub coords: Vec<[f64; 3]>,
    pub cell: Option<Lattice>,
    pub forces: Vec<[f64; 3]>,
}

#[derive(Debug, Clone)]
pub(crate) struct ComputeResult {
    pub(super) executed_backend: String,
    pub(super) target_engine: String,
    pub(super) task: ComputeTask,
    pub(super) fmax_target: f64,
    pub(super) converged: bool,
    pub(super) frames: Vec<TrajectoryFrame>,
    /// Currently inspected frame in the trajectory scrubber (read-only until Apply).
    pub(super) active_frame: usize,
    /// Whether the user has applied a frame back onto the working structure.
    pub(super) applied_frame: Option<usize>,
}

impl ComputeResult {
    pub(super) fn current_frame(&self) -> Option<&TrajectoryFrame> {
        self.frames
            .get(self.active_frame)
            .or_else(|| self.frames.last())
    }

    pub(super) fn final_frame(&self) -> Option<&TrajectoryFrame> {
        self.frames.last()
    }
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
pub(super) fn split_command_args(cmd: &str) -> Vec<String> {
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
pub(super) fn resolve_worker_exe(cmd: &str) -> Option<(String, Vec<String>)> {
    let parts = split_command_args(cmd);
    let exe = parts.first()?.clone();
    let exists = std::path::Path::new(&exe).is_file()
        || std::env::var_os("PATH")
            .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(&exe).is_file()));
    exists.then(|| (exe, parts.get(1..).unwrap_or(&[]).to_vec()))
}

/// Execute a configured `reshiki.mlip.v1` JSONL stdio worker subprocess.
#[cfg(all(test, unix))]
pub(super) fn try_run_stdio_worker(
    original: &Structure,
    config: &ComputeConfig,
) -> Result<ComputeResult, String> {
    try_run_stdio_worker_cancellable(original, config, None)
}

/// Execute a configured `reshiki.mlip.v1` JSONL stdio worker subprocess with cooperative
/// cancellation (terminates the child process immediately on cancel) and a 120 s timeout.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn try_run_stdio_worker_cancellable(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<ComputeResult, String> {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    original.validate_elements()?;

    let Some((exe, args)) = resolve_worker_exe(&config.worker_cmd) else {
        let head = split_command_args(&config.worker_cmd)
            .into_iter()
            .next()
            .unwrap_or_default();
        return Err(if head.is_empty() {
            "Empty worker command".into()
        } else {
            format!("`{head}` not found on PATH or as file")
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
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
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

    let stdout = String::from_utf8_lossy(&stdout_bytes);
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

    for (frame_idx, wf) in parsed_frames.into_iter().enumerate() {
        if !wf.energy_ev.is_finite() {
            return Err(format!("Frame {frame_idx}: non-finite energy_ev"));
        }
        let coords = if wf.positions_angstrom.len() == n_atoms {
            if !wf
                .positions_angstrom
                .iter()
                .all(|p| p.iter().all(|v| v.is_finite()))
            {
                return Err(format!("Frame {frame_idx}: non-finite positions_angstrom"));
            }
            wf.positions_angstrom
        } else if config.task == ComputeTask::SinglePoint && wf.positions_angstrom.is_empty() {
            original.atoms.iter().map(|a| a.xyz).collect()
        } else {
            return Err(format!(
                "Frame {frame_idx}: expected {n_atoms} positions, got {}",
                wf.positions_angstrom.len()
            ));
        };

        if wf.forces_ev_per_angstrom.len() != n_atoms {
            return Err(format!(
                "Frame {frame_idx}: expected {n_atoms} force vectors, got {}",
                wf.forces_ev_per_angstrom.len()
            ));
        }
        if !wf
            .forces_ev_per_angstrom
            .iter()
            .all(|f| f.iter().all(|v| v.is_finite()))
        {
            return Err(format!("Frame {frame_idx}: non-finite force vector"));
        }

        let cell = if let Some(vectors) = wf.cell_angstrom {
            if !vectors.iter().all(|v| v.iter().all(|c| c.is_finite())) {
                return Err(format!("Frame {frame_idx}: non-finite cell_angstrom"));
            }
            let lat = Lattice { vectors };
            if !lat.volume().is_finite() || lat.volume() < 1.0 {
                return Err(format!(
                    "Frame {frame_idx}: degenerate cell_angstrom (volume {:.3} Å³)",
                    lat.volume()
                ));
            }
            Some(lat)
        } else {
            original.cell
        };

        // Exclude frozen atoms from forces and Fmax, consistent with the local relaxer.
        let mut forces = Vec::with_capacity(n_atoms);
        let mut fmax = 0.0_f64;
        for (i, f) in wf.forces_ev_per_angstrom.into_iter().enumerate() {
            let is_frozen = original.atoms.get(i).is_some_and(|a| a.frozen);
            let active_f = if is_frozen { [0.0, 0.0, 0.0] } else { f };
            fmax = fmax.max(len3(active_f));
            forces.push(active_f);
        }

        last_converged = wf.converged;
        frames.push(TrajectoryFrame {
            energy_ev: wf.energy_ev,
            delta_e_ev: wf.energy_ev - e0,
            fmax_ev_a: fmax,
            pressure_gpa: wf.pressure_gpa.filter(|p| p.is_finite()),
            coords,
            cell,
            forces,
        });
    }
    let final_fmax = frames.last().map_or(0.0, |f| f.fmax_ev_a);
    let converged = match config.task {
        ComputeTask::GeometryOpt | ComputeTask::CellOpt => {
            last_converged.unwrap_or(true) && final_fmax <= fmax_target
        }
        ComputeTask::SinglePoint | ComputeTask::MolecularDynamics => last_converged.unwrap_or(true),
    };
    let active_frame = frames.len().saturating_sub(1);
    let target_engine = config.target_engine_label(original);

    Ok(ComputeResult {
        executed_backend: format!("MLIP Worker ({target_engine})"),
        target_engine,
        task: config.task,
        fmax_target,
        converged,
        frames,
        active_frame,
        applied_frame: None,
    })
}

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

pub(super) fn mlip_protocol_preview(structure: &Structure, config: &ComputeConfig) -> String {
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

fn ideal_bond_length(e1: &str, e2: &str, order: u8) -> f64 {
    match (e1, e2) {
        ("Pb", "I") | ("I", "Pb") => 3.145,
        ("Na", "Cl") | ("Cl", "Na") => 2.820,
        ("Ti", "O") | ("O", "Ti") => 1.960,
        ("Si", "Si") => 2.352,
        ("Pt", "Pt") => 2.775,
        ("Pt", "C") | ("C", "Pt") => 1.860,
        ("C", "O") | ("O", "C") if order >= 3 => 1.150,
        ("C", "O") | ("O", "C") if order == 2 => 1.220,
        _ => {
            let ra = f64::from(element_info(e1).1);
            let rb = f64::from(element_info(e2).1);
            let shrink = match order {
                2 => 0.89,
                3 => 0.81,
                _ => 1.0,
            };
            (ra + rb) * shrink
        }
    }
}

struct PotentialEval {
    bonded_pairs: std::collections::HashSet<(usize, usize)>,
    forces: Vec<[f64; 3]>,
    energy: f64,
    virial: f64,
    next_i: usize,
    next_j: usize,
}

impl PotentialEval {
    fn begin(structure: &Structure) -> Self {
        let n = structure.atoms.len();
        let mut forces = vec![[0.0_f64; 3]; n];
        let mut energy = 0.0_f64;
        let mut virial = 0.0_f64;

        let mut bonded_pairs = std::collections::HashSet::new();
        for bond in &structure.bonds {
            let (Some(a), Some(b)) = (structure.atoms.get(bond.a), structure.atoms.get(bond.b))
            else {
                continue;
            };
            let (lo, hi) = if bond.a < bond.b {
                (bond.a, bond.b)
            } else {
                (bond.b, bond.a)
            };
            bonded_pairs.insert((lo, hi));
            let r0 = ideal_bond_length(&a.element, &b.element, bond.order);
            let d = match &structure.cell {
                Some(cell) => cell.minimum_image(a.xyz, b.xyz),
                None => sub3(b.xyz, a.xyz),
            };
            let r = len3(d).max(1e-4);
            let dr = r - r0;
            let k = if a.element == "Pt" && b.element == "Pt" {
                8.0
            } else {
                match bond.order {
                    3 => 18.0,
                    2 => 14.0,
                    _ => 10.0,
                }
            };
            energy += 0.5 * k * dr * dr;
            let f_mag = k * dr;
            let f_vec = scale3(d, f_mag / r);
            virial += -f_mag * r;
            if let Some(fa) = forces.get_mut(bond.a) {
                *fa = add3(*fa, f_vec);
            }
            if let Some(fb) = forces.get_mut(bond.b) {
                *fb = sub3(*fb, f_vec);
            }
        }

        Self {
            bonded_pairs,
            forces,
            energy,
            virial,
            next_i: 0,
            next_j: 1,
        }
    }

    /// Evaluates at most `max_pairs` non-bonded atom pairs, returning `true` when complete.
    fn advance(&mut self, structure: &Structure, max_pairs: usize) -> bool {
        let n = structure.atoms.len();
        let mut checked = 0usize;
        while self.next_i < n {
            let i = self.next_i;
            let Some(ai) = structure.atoms.get(i) else {
                self.next_i += 1;
                self.next_j = self.next_i + 1;
                continue;
            };
            let ri = f64::from(element_info(&ai.element).1);
            let mut j = self.next_j.max(i + 1);
            while j < n {
                checked += 1;
                if !self.bonded_pairs.contains(&(i, j))
                    && let Some(aj) = structure.atoms.get(j)
                {
                    let rj = f64::from(element_info(&aj.element).1);
                    let d = match &structure.cell {
                        Some(cell) => cell.minimum_image(ai.xyz, aj.xyz),
                        None => sub3(aj.xyz, ai.xyz),
                    };
                    let r = len3(d).max(0.55);
                    // Smooth C1 Weeks-Chandler-Andersen (WCA) short-range steric repulsion (zero beyond r_cut).
                    let sigma = (ri + rj) * 0.78;
                    let r_cut = sigma * 1.122_462_048; // 2^(1/6) * sigma
                    if r < r_cut {
                        let sr = sigma / r;
                        let sr6 = sr.powi(6);
                        let sr12 = sr6 * sr6;
                        let eps = 0.04_f64;
                        self.energy += 4.0 * eps * (sr12 - sr6) + eps;
                        let d_e_dr = 4.0 * eps * (-12.0 * sr12 + 6.0 * sr6) / r;
                        let f_vec = scale3(d, d_e_dr / r);
                        self.virial += -d_e_dr * r;
                        if let Some(fi) = self.forces.get_mut(i) {
                            *fi = add3(*fi, f_vec);
                        }
                        if let Some(fj) = self.forces.get_mut(j) {
                            *fj = sub3(*fj, f_vec);
                        }
                    }
                }
                j += 1;
                if checked >= max_pairs {
                    self.next_j = j;
                    return false;
                }
            }
            self.next_i += 1;
            self.next_j = self.next_i + 1;
        }
        true
    }

    fn finish(mut self, structure: &Structure) -> (f64, Vec<[f64; 3]>, f64) {
        // Zero forces on frozen atoms; remove rigid-body drift only when no atoms are anchored/frozen.
        let mut any_frozen = false;
        let mut free_count = 0usize;
        let mut net_f = [0.0_f64; 3];
        for (atom, f) in structure.atoms.iter().zip(&mut self.forces) {
            if atom.frozen {
                any_frozen = true;
                *f = [0.0, 0.0, 0.0];
            } else {
                free_count += 1;
                net_f = add3(net_f, *f);
            }
        }
        if !any_frozen && free_count > 1 {
            let drift = scale3(net_f, 1.0 / (free_count as f64));
            for (atom, f) in structure.atoms.iter().zip(&mut self.forces) {
                if !atom.frozen {
                    *f = sub3(*f, drift);
                }
            }
        }

        // Physical Harmonic + WCA strain energy with no per-element baseline offset.
        (self.energy, self.forces, self.virial)
    }
}

fn is_canceled(cancel: Option<&std::sync::atomic::AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

#[cfg(any(not(target_arch = "wasm32"), test))]
fn evaluate_potential_cancellable(
    structure: &Structure,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(f64, Vec<[f64; 3]>, f64), String> {
    let mut eval = PotentialEval::begin(structure);
    while !eval.advance(structure, 32_768) {
        if is_canceled(cancel) {
            return Err("Local preview canceled".into());
        }
    }
    Ok(eval.finish(structure))
}

#[cfg(target_arch = "wasm32")]
async fn evaluate_potential_async(
    structure: &Structure,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(f64, Vec<[f64; 3]>, f64), String> {
    let mut eval = PotentialEval::begin(structure);
    while !eval.advance(structure, 16_384) {
        if is_canceled(cancel) {
            return Err("Local preview canceled".into());
        }
        crate::web::yield_now().await;
    }
    Ok(eval.finish(structure))
}

fn apply_trial_step(
    work: &mut Structure,
    prev_atoms: &[[f64; 3]],
    prev_cell: Option<Lattice>,
    forces: &[[f64; 3]],
    virial: f64,
    alpha: f64,
    cell_opt: bool,
) {
    for (atom, (prev_xyz, f)) in work.atoms.iter_mut().zip(prev_atoms.iter().zip(forces)) {
        if atom.frozen {
            atom.xyz = *prev_xyz;
            continue;
        }
        let flen = len3(*f);
        let raw_step = flen * alpha;
        let disp = if raw_step > 0.06 {
            scale3(*f, 0.06 / flen.max(1e-9))
        } else {
            scale3(*f, alpha)
        };
        atom.xyz = add3(*prev_xyz, disp);
    }
    if cell_opt && let Some(mut cell) = prev_cell {
        let strain = (virial * 0.0012 * (alpha / 0.022)).clamp(-0.02, 0.02);
        let factor = 1.0 + strain;
        let fracs: Vec<Option<[f64; 3]>> =
            work.atoms.iter().map(|a| cell.fractional(a.xyz)).collect();
        for vec in &mut cell.vectors {
            *vec = scale3(*vec, factor);
        }
        for (atom, (prev_xyz, frac)) in work.atoms.iter_mut().zip(prev_atoms.iter().zip(fracs)) {
            if atom.frozen {
                atom.xyz = *prev_xyz;
            } else if let Some(f) = frac {
                atom.xyz = cell.cartesian(f);
            }
        }
        work.cell = Some(cell);
    }
}

fn wrap_frame_coords(work: &Structure) -> Vec<[f64; 3]> {
    if let Some(cell) = work.cell {
        work.atoms
            .iter()
            .map(|a| {
                if a.frozen {
                    a.xyz
                } else {
                    cell.fractional(a.xyz).map_or(a.xyz, |f| {
                        cell.cartesian(f.map(|x| {
                            let w = x.rem_euclid(1.0);
                            if w > 0.999_999 { 0.0 } else { w }
                        }))
                    })
                }
            })
            .collect()
    } else {
        work.atoms.iter().map(|a| a.xyz).collect()
    }
}

const CELL_PRESSURE_TOL_GPA: f64 = 0.05;

fn local_pressure(s: &Structure, v: f64, is_slab: bool, task: ComputeTask) -> Option<f64> {
    if is_slab && task == ComputeTask::GeometryOpt {
        return None;
    }
    s.cell
        .map(|cell| (v / (3.0 * cell.volume().max(1.0))) * 160.217_66)
}

fn local_cell_converged(s: &Structure, v: f64, is_slab: bool, task: ComputeTask) -> bool {
    if task != ComputeTask::CellOpt || s.cell.is_none() {
        return true;
    }
    local_pressure(s, v, is_slab, task).is_none_or(|p| p.abs() <= CELL_PRESSURE_TOL_GPA)
}

/// Run the honest Local Preview (Harmonic+LJ) potential on a **cloned working copy**
/// with backtracking line search so Energy NEVER rises and the user's editable structure
/// stays untouched until they explicitly click "Apply frame".
#[cfg(test)]
pub(super) fn run_local_calculation(original: &Structure, config: &ComputeConfig) -> ComputeResult {
    run_local_calculation_cancellable(original, config, None)
        .expect("uncanceled non-MD local calculation should succeed")
}

/// Cancellable variant of [`run_local_calculation`] safe to run on a background thread.
#[cfg(any(not(target_arch = "wasm32"), test))]
pub(super) fn run_local_calculation_cancellable(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ComputeResult, String> {
    if config.task == ComputeTask::MolecularDynamics {
        return Err(
            "NVT MD requires an external MLIP/xTB worker (not available in Local preview).".into(),
        );
    }
    if is_canceled(cancel) {
        return Err("Local preview canceled".into());
    }
    let mut work = original.clone();
    let is_slab = work.is_slab();
    let fmax_target = config.fmax();
    let max_steps = config.max_steps();

    let (mut energy, mut forces, mut virial) = evaluate_potential_cancellable(&work, cancel)?;
    let e0 = energy;
    let mut fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);

    let mut frames = vec![TrajectoryFrame {
        energy_ev: energy,
        delta_e_ev: 0.0,
        fmax_ev_a: fmax,
        pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
        coords: work.atoms.iter().map(|a| a.xyz).collect(),
        cell: work.cell,
        forces: forces.clone(),
    }];

    if matches!(config.task, ComputeTask::GeometryOpt | ComputeTask::CellOpt) {
        // Gentle conservative step size keeps both ΔE and Fmax decaying smoothly without oscillation.
        let mut alpha = 0.022_f64;
        for _ in 1..=max_steps {
            if is_canceled(cancel) {
                return Err("Local preview canceled".into());
            }
            if fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task) {
                break;
            }
            let prev_atoms: Vec<[f64; 3]> = work.atoms.iter().map(|a| a.xyz).collect();
            let prev_cell = work.cell;
            let mut accepted = false;

            // Monotonic backtracking line search ensures energy does not increase.
            for _bt in 0..8 {
                if is_canceled(cancel) {
                    return Err("Local preview canceled".into());
                }
                apply_trial_step(
                    &mut work,
                    &prev_atoms,
                    prev_cell,
                    &forces,
                    virial,
                    alpha,
                    config.task == ComputeTask::CellOpt,
                );
                let (e_try, f_try, v_try) = evaluate_potential_cancellable(&work, cancel)?;
                if e_try <= energy + 1e-9 {
                    energy = e_try;
                    forces = f_try;
                    virial = v_try;
                    fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
                    alpha = (alpha * 1.04).min(0.026);
                    accepted = true;
                    break;
                }
                alpha *= 0.5;
            }
            if !accepted {
                // Restore last accepted geometry and stop cleanly.
                for (atom, prev_xyz) in work.atoms.iter_mut().zip(prev_atoms) {
                    atom.xyz = prev_xyz;
                }
                work.cell = prev_cell;
                break;
            }
            frames.push(TrajectoryFrame {
                energy_ev: energy,
                delta_e_ev: energy - e0,
                fmax_ev_a: fmax,
                pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
                coords: wrap_frame_coords(&work),
                cell: work.cell,
                forces: forces.clone(),
            });
        }
    }

    let converged = config.task == ComputeTask::SinglePoint
        || (fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task));
    let target_engine = config.target_engine_label(original);
    let executed_backend = "Local Preview (Harmonic+LJ)".to_owned();
    let active_frame = frames.len().saturating_sub(1);

    Ok(ComputeResult {
        executed_backend,
        target_engine,
        task: config.task,
        fmax_target,
        converged,
        frames,
        active_frame,
        applied_frame: None,
    })
}

/// Cooperatively chunked async variant for the browser (`wasm32`) that yields
/// to the event loop between pair-evaluation chunks and optimization steps so
/// the UI stays responsive and accepts cancellation.
#[cfg(target_arch = "wasm32")]
pub(super) async fn run_local_calculation_async(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ComputeResult, String> {
    if config.task == ComputeTask::MolecularDynamics {
        return Err(
            "NVT MD requires an external MLIP/xTB worker (not available in Local preview).".into(),
        );
    }
    crate::web::after_paint().await;
    if is_canceled(cancel) {
        return Err("Local preview canceled".into());
    }
    let mut work = original.clone();
    let is_slab = work.is_slab();
    let fmax_target = config.fmax();
    let max_steps = config.max_steps();

    let (mut energy, mut forces, mut virial) = evaluate_potential_async(&work, cancel).await?;
    let e0 = energy;
    let mut fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);

    let mut frames = vec![TrajectoryFrame {
        energy_ev: energy,
        delta_e_ev: 0.0,
        fmax_ev_a: fmax,
        pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
        coords: work.atoms.iter().map(|a| a.xyz).collect(),
        cell: work.cell,
        forces: forces.clone(),
    }];

    if matches!(config.task, ComputeTask::GeometryOpt | ComputeTask::CellOpt) {
        let mut alpha = 0.022_f64;
        for _ in 1..=max_steps {
            if is_canceled(cancel) {
                return Err("Local preview canceled".into());
            }
            if fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task) {
                break;
            }
            let prev_atoms: Vec<[f64; 3]> = work.atoms.iter().map(|a| a.xyz).collect();
            let prev_cell = work.cell;
            let mut accepted = false;

            for _bt in 0..8 {
                if is_canceled(cancel) {
                    return Err("Local preview canceled".into());
                }
                apply_trial_step(
                    &mut work,
                    &prev_atoms,
                    prev_cell,
                    &forces,
                    virial,
                    alpha,
                    config.task == ComputeTask::CellOpt,
                );
                let (e_try, f_try, v_try) = evaluate_potential_async(&work, cancel).await?;
                if e_try <= energy + 1e-9 {
                    energy = e_try;
                    forces = f_try;
                    virial = v_try;
                    fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
                    alpha = (alpha * 1.04).min(0.026);
                    accepted = true;
                    break;
                }
                alpha *= 0.5;
            }
            if !accepted {
                for (atom, prev_xyz) in work.atoms.iter_mut().zip(prev_atoms) {
                    atom.xyz = prev_xyz;
                }
                work.cell = prev_cell;
                break;
            }
            frames.push(TrajectoryFrame {
                energy_ev: energy,
                delta_e_ev: energy - e0,
                fmax_ev_a: fmax,
                pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
                coords: wrap_frame_coords(&work),
                cell: work.cell,
                forces: forces.clone(),
            });
            crate::web::yield_now().await;
        }
    }

    let converged = config.task == ComputeTask::SinglePoint
        || (fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task));
    let target_engine = config.target_engine_label(original);
    let executed_backend = "Local Preview (Harmonic+LJ)".to_owned();
    let active_frame = frames.len().saturating_sub(1);

    Ok(ComputeResult {
        executed_backend,
        target_engine,
        task: config.task,
        fmax_target,
        converged,
        frames,
        active_frame,
        applied_frame: None,
    })
}

/// Crisp dual-axis vector plot with labeled Left Y-axis (Energy eV), Right Y-axis (Fmax eV/Å),
/// dashed target threshold line, and synchronized active-frame marker.
pub(super) struct ConvergenceChart<'a> {
    pub result: &'a ComputeResult,
}

impl<Message> canvas::Program<Message> for ConvergenceChart<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let dark = crate::appearance::is_dark(theme);
        let palette = theme.palette();
        let bg = if dark {
            Color::from_rgb8(17, 20, 25)
        } else {
            Color::from_rgb8(245, 247, 250)
        };
        let grid = if dark {
            Color::from_rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            Color::from_rgba(0.10, 0.14, 0.20, 0.09)
        };
        let teal = palette.primary;
        let amber = palette.warning;
        let muted = crate::appearance::muted(theme);

        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);

        let pad_l = 52.0_f32;
        let pad_r = 42.0_f32;
        let pad_t = 22.0_f32;
        let pad_b = 18.0_f32;
        let pw = (bounds.width - pad_l - pad_r).max(20.0);
        let ph = (bounds.height - pad_t - pad_b).max(20.0);

        frame.fill_text(Text {
            content: "● ΔE (eV)".into(),
            position: Point::new(8.0, 4.0),
            color: teal,
            size: iced::Pixels(10.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("● Fmax (eV/Å, ≤ {:.2})", self.result.fmax_target),
            position: Point::new(bounds.width - 8.0, 4.0),
            color: amber,
            size: iced::Pixels(10.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        for g in 0..=2 {
            let y = pad_t + ph * (g as f32 / 2.0);
            frame.stroke(
                &Path::line(Point::new(pad_l, y), Point::new(pad_l + pw, y)),
                Stroke::default().with_width(1.0).with_color(grid),
            );
        }

        let steps = &self.result.frames;
        if steps.is_empty() {
            return vec![frame.into_geometry()];
        }

        let n_max = (steps.len().saturating_sub(1)).max(1) as f32;
        let e_min = steps
            .iter()
            .map(|s| s.delta_e_ev)
            .fold(f64::INFINITY, f64::min);
        let e_max = steps
            .iter()
            .map(|s| s.delta_e_ev)
            .fold(f64::NEG_INFINITY, f64::max);
        let e_span = (e_max - e_min).max(0.005);
        let e_bot = e_max - e_span;

        let f_max = steps
            .iter()
            .map(|s| s.fmax_ev_a)
            .fold(self.result.fmax_target * 2.0, f64::max)
            .max(0.1);

        // Numeric Left Y-axis (ΔE eV) & Right Y-axis (Fmax eV/Å)
        frame.fill_text(Text {
            content: format!("{e_max:+.2}"),
            position: Point::new(pad_l - 4.0, pad_t - 4.0),
            color: teal,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("{e_bot:+.2}"),
            position: Point::new(pad_l - 4.0, pad_t + ph - 6.0),
            color: teal,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("{f_max:.2}"),
            position: Point::new(pad_l + pw + 4.0, pad_t - 4.0),
            color: amber,
            size: iced::Pixels(9.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: "0.00".into(),
            position: Point::new(pad_l + pw + 4.0, pad_t + ph - 6.0),
            color: amber,
            size: iced::Pixels(9.0),
            ..Text::default()
        });

        // Unified Y-axis transforms: traces, markers, axis limits, and target threshold share one scale.
        let e_y = |val: f64| -> f32 {
            let norm = ((val - e_bot) / e_span).clamp(0.0, 1.0) as f32;
            pad_t + ph * (1.0 - norm)
        };
        let f_y = |val: f64| -> f32 {
            let norm = (val / f_max).clamp(0.0, 1.0) as f32;
            pad_t + ph * (1.0 - norm)
        };
        let e_pt = |idx: usize, val: f64| -> Point {
            let px = pad_l + (idx as f32 / n_max) * pw;
            Point::new(px, e_y(val))
        };
        let f_pt = |idx: usize, val: f64| -> Point {
            let px = pad_l + (idx as f32 / n_max) * pw;
            Point::new(px, f_y(val))
        };

        // Target Fmax dashed line on the exact Fmax scale
        let target_y = f_y(self.result.fmax_target);
        let mut x = pad_l;
        while x < pad_l + pw {
            let x2 = (x + 5.0).min(pad_l + pw);
            frame.stroke(
                &Path::line(Point::new(x, target_y), Point::new(x2, target_y)),
                Stroke::default()
                    .with_width(1.0)
                    .with_color(Color { a: 0.65, ..amber }),
            );
            x += 9.0;
        }

        if steps.len() > 1 {
            let e_area = Path::new(|b| {
                b.move_to(Point::new(pad_l, pad_t + ph));
                for (i, s) in steps.iter().enumerate() {
                    b.line_to(e_pt(i, s.delta_e_ev));
                }
                b.line_to(Point::new(pad_l + pw, pad_t + ph));
                b.close();
            });
            frame.fill(
                &e_area,
                Color {
                    a: if dark { 0.22 } else { 0.18 },
                    ..teal
                },
            );

            let e_path = Path::new(|b| {
                for (i, s) in steps.iter().enumerate() {
                    let p = e_pt(i, s.delta_e_ev);
                    if i == 0 {
                        b.move_to(p);
                    } else {
                        b.line_to(p);
                    }
                }
            });
            frame.stroke(&e_path, Stroke::default().with_width(2.0).with_color(teal));

            let f_path = Path::new(|b| {
                for (i, s) in steps.iter().enumerate() {
                    let p = f_pt(i, s.fmax_ev_a);
                    if i == 0 {
                        b.move_to(p);
                    } else {
                        b.line_to(p);
                    }
                }
            });
            frame.stroke(&f_path, Stroke::default().with_width(1.7).with_color(amber));
        }

        let active = self.result.active_frame.min(steps.len().saturating_sub(1));
        if let Some(st) = steps.get(active) {
            let ax = pad_l + (active as f32 / n_max) * pw;
            frame.stroke(
                &Path::line(Point::new(ax, pad_t), Point::new(ax, pad_t + ph)),
                Stroke::default()
                    .with_width(1.0)
                    .with_color(Color { a: 0.45, ..muted }),
            );
            frame.fill(&Path::circle(e_pt(active, st.delta_e_ev), 3.6), teal);
            frame.fill(&Path::circle(f_pt(active, st.fmax_ev_a), 3.2), amber);
        }

        frame.fill_text(Text {
            content: "Step 0".into(),
            position: Point::new(pad_l, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("Step {}", steps.len().saturating_sub(1)),
            position: Point::new(pad_l + pw, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        frame.stroke(
            &Path::rectangle(
                Point::new(0.5, 0.5),
                Size::new(bounds.width - 1.0, bounds.height - 1.0),
            ),
            Stroke::default().with_width(1.0).with_color(grid),
        );

        vec![frame.into_geometry()]
    }
}
