//! Unified 3D calculation engine setup for Force Fields, xTB, and Machine Learning
//! Interatomic Potentials (MLIP), with a monotonically converging backtracking
//! line-search Local Preview relaxer, read-only trajectory frames (with per-frame
//! coordinates, cells, forces), auto-selected UMA task (OMol / OMat / OC20),
//! and a dual-axis Energy/Fmax vector convergence chart.
mod constrained;
pub(super) use constrained::run_constrained_opt_cancellable;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use constrained::run_relax_after_edit as run_relax_after_edit_cancellable;
#[cfg(target_arch = "wasm32")]
pub(super) use constrained::run_relax_after_edit as run_relax_after_edit_wasm;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use constrained::run_relaxed_scan_cancellable;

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
    OrbMolV2Fp16,
    OrbMolV2Fp32,
    OrbV3Omat,
    UmaS1p1,
    MaceMp0b3,
    SevenNetOmpa,
    LocalDemo,
    CustomStdio,
}

impl MlipModel {
    pub(super) const MOLECULAR: [Self; 6] = [
        Self::OrbMolV2Fp16,
        Self::OrbMolV2Fp32,
        Self::OrbV3Omat,
        Self::UmaS1p1,
        Self::LocalDemo,
        Self::CustomStdio,
    ];

    pub(super) const PERIODIC: [Self; 6] = [
        Self::OrbV3Omat,
        Self::UmaS1p1,
        Self::MaceMp0b3,
        Self::SevenNetOmpa,
        Self::LocalDemo,
        Self::CustomStdio,
    ];

    pub(super) fn options_for(periodic: bool) -> &'static [Self] {
        if periodic {
            &Self::PERIODIC
        } else {
            &Self::MOLECULAR
        }
    }

    pub(super) fn supports_periodic(self) -> bool {
        !matches!(self, Self::OrbMolV2Fp16 | Self::OrbMolV2Fp32)
    }

    pub(super) fn catalog_id(self) -> Option<&'static str> {
        match self {
            Self::OrbMolV2Fp16 => Some("orbmol-v2-fp16"),
            Self::OrbMolV2Fp32 => Some("orbmol-v2"),
            Self::OrbV3Omat => Some("orb-v3-conservative-20-omat"),
            _ => None,
        }
    }

    pub(super) fn is_native_mlip(self) -> bool {
        self.catalog_id().is_some()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn installed_checkpoint(
        self,
    ) -> Option<(std::path::PathBuf, &'static reshiki_mlip::CatalogEntry)> {
        let id = self.catalog_id()?;
        let entry = reshiki_mlip::find_catalog(id)?;
        let path = entry.installed_path()?;
        path.is_file().then_some((path, entry))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn preferred_installed_native_for(periodic: bool) -> Option<Self> {
        if !reshiki_xtb_worker::MLIP_INCLUDED {
            return None;
        }
        if periodic {
            [Self::OrbV3Omat]
                .into_iter()
                .find(|m| m.installed_checkpoint().is_some())
        } else {
            [Self::OrbMolV2Fp16, Self::OrbMolV2Fp32, Self::OrbV3Omat]
                .into_iter()
                .find(|m| m.installed_checkpoint().is_some())
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::OrbMolV2Fp16 => "OrbMol-v2 (FP16 · molecules)",
            Self::OrbMolV2Fp32 => "OrbMol-v2 (FP32 · molecules)",
            Self::OrbV3Omat => "Orb-v3 OMat (native · PBC & crystals)",
            Self::UmaS1p1 => "UMA-S-1p1 (external worker)",
            Self::MaceMp0b3 => "MACE-MP-0b3 (external worker)",
            Self::SevenNetOmpa => "SevenNet-MF (external worker)",
            Self::LocalDemo => "Local Preview (Harmonic+LJ)",
            Self::CustomStdio => "Custom JSONL worker…",
        }
    }

    pub(super) fn short_id(self) -> &'static str {
        match self {
            Self::OrbMolV2Fp16 => "orbmol-v2-fp16",
            Self::OrbMolV2Fp32 => "orbmol-v2",
            Self::OrbV3Omat => "orb-v3-conservative-20-omat",
            Self::UmaS1p1 => "uma-s-1p1",
            Self::MaceMp0b3 => "mace-mp-0b3",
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
    Frequencies,
}

impl ComputeTask {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::SinglePoint => "Single point",
            Self::GeometryOpt => "Optimize atoms",
            Self::CellOpt => "Cell + ions",
            Self::MolecularDynamics => "MD (NVT)",
            Self::Frequencies => "Freq / IR",
        }
    }

    pub(super) fn protocol_name(self) -> &'static str {
        match self {
            Self::SinglePoint => "single_point",
            Self::GeometryOpt => "opt",
            Self::CellOpt => "cell_opt",
            Self::MolecularDynamics => "md_nvt",
            Self::Frequencies => "frequencies",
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
    /// Remembered MLIP choice for non-periodic molecular structures (e.g. OrbMol-v2).
    pub molecular_mlip_model: MlipModel,
    /// Remembered MLIP choice for periodic crystals & slabs (e.g. Orb-v3 OMat).
    pub periodic_mlip_model: MlipModel,
    pub force_field: ForceFieldKind,
    pub xtb_method: XtbMethod,
    pub task: ComputeTask,
    pub device: Device,
    /// Native MLIP / xTB optimizer preset (`false` = Level::Normal 0.023 eV/Å, `true` = Level::Tight 0.0008 eV/Å).
    pub native_tight: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub low_memory: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub threads: u32,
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
        #[cfg(not(target_arch = "wasm32"))]
        let (molecular_mlip_model, periodic_mlip_model, worker_status) = {
            let mol =
                MlipModel::preferred_installed_native_for(false).unwrap_or(MlipModel::UmaS1p1);
            let pbc = MlipModel::preferred_installed_native_for(true).unwrap_or(MlipModel::UmaS1p1);
            let status = if mol.is_native_mlip() {
                format!("Ready · Native {} installed", mol.short_id())
            } else {
                "Offline · Local Preview active".into()
            };
            (mol, pbc, status)
        };
        #[cfg(target_arch = "wasm32")]
        let (molecular_mlip_model, periodic_mlip_model, worker_status) = (
            MlipModel::UmaS1p1,
            MlipModel::UmaS1p1,
            "Browser · MMFF94s / UFF & Local Preview active".into(),
        );
        let mlip_model = molecular_mlip_model;
        Self {
            family: BackendFamily::Mlip,
            mlip_model,
            molecular_mlip_model,
            periodic_mlip_model,
            force_field: ForceFieldKind::Mmff94s,
            xtb_method: XtbMethod::Gfn2Xtb,
            task: ComputeTask::GeometryOpt,
            device: Device::Auto,
            native_tight: false,
            #[cfg(not(target_arch = "wasm32"))]
            low_memory: false,
            #[cfg(not(target_arch = "wasm32"))]
            threads: reshiki_xtb_jobs::threads(0),
            fmax_input: "0.05".into(),
            steps_input: "40".into(),
            temp_k_input: "300".into(),
            worker_cmd: format!(
                "reshiki-mlip-worker --model {} --jsonl",
                mlip_model.short_id()
            ),
            worker_status,
            show_protocol: false,
            show_force_vectors: false,
        }
    }
}

impl ComputeConfig {
    pub(super) fn set_mlip_model_for(&mut self, model: MlipModel, periodic: bool) {
        self.mlip_model = model;
        if periodic {
            if model.supports_periodic() {
                self.periodic_mlip_model = model;
            }
        } else {
            self.molecular_mlip_model = model;
        }
        if model != MlipModel::CustomStdio {
            self.worker_cmd = format!("reshiki-mlip-worker --model {} --jsonl", model.short_id());
        }
    }

    pub(super) fn sync_for_structure(&mut self, structure: &Structure) {
        let periodic = structure.cell.is_some();
        let target = if periodic {
            if self.periodic_mlip_model.supports_periodic() {
                self.periodic_mlip_model
            } else {
                MlipModel::UmaS1p1
            }
        } else {
            self.molecular_mlip_model
        };
        if self.mlip_model != target {
            self.mlip_model = target;
            if target != MlipModel::CustomStdio {
                self.worker_cmd =
                    format!("reshiki-mlip-worker --model {} --jsonl", target.short_id());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((_, entry)) = self.mlip_model.installed_checkpoint() {
            let domain = if periodic { "PBC" } else { "molecular" };
            self.worker_status =
                format!("Ready · Native {} ({domain}) installed", entry.short_label);
        }
    }

    pub(super) fn native_engine_ready(&self, is_periodic: bool) -> bool {
        match self.family {
            BackendFamily::ForceField => !is_periodic,
            BackendFamily::Xtb => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    !is_periodic && reshiki_xtb_worker::INCLUDED
                }
                #[cfg(target_arch = "wasm32")]
                {
                    false
                }
            }
            BackendFamily::Mlip => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    (!is_periodic || self.mlip_model.supports_periodic())
                        && reshiki_xtb_worker::MLIP_INCLUDED
                        && self.mlip_model.installed_checkpoint().is_some()
                }
                #[cfg(target_arch = "wasm32")]
                {
                    false
                }
            }
        }
    }

    pub(super) fn native_engine_status(&self, is_periodic: bool) -> Option<String> {
        match self.family {
            BackendFamily::ForceField => {
                (!is_periodic).then(|| format!("Built-in {} (COSMolKit)", self.force_field.label()))
            }
            BackendFamily::Xtb => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if is_periodic {
                        return None;
                    }
                    if reshiki_xtb_worker::INCLUDED {
                        Some(format!(
                            "Built-in {} (native axtb)",
                            self.xtb_method.label()
                        ))
                    } else {
                        Some(
                            "xTB engine not compiled in this build (build with --features xtb)"
                                .into(),
                        )
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    None
                }
            }
            BackendFamily::Mlip => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if !self.mlip_model.is_native_mlip() {
                        return None;
                    }
                    if is_periodic && !self.mlip_model.supports_periodic() {
                        return Some(
                            "OrbMol-v2 is molecular — switch to Orb-v3 OMat for periodic crystals & slabs."
                                .into(),
                        );
                    }
                    if !reshiki_xtb_worker::MLIP_INCLUDED {
                        return Some(
                            "Native MLIP not compiled in this build (build with --features xtb)."
                                .into(),
                        );
                    }
                    if self.mlip_model.installed_checkpoint().is_some() {
                        let domain = if is_periodic { "PBC" } else { "molecular" };
                        Some(format!(
                            "Installed locally · native {} ({domain} · {} device)",
                            self.mlip_model.short_id(),
                            self.device.label()
                        ))
                    } else {
                        Some("Model weights required.".into())
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    None
                }
            }
        }
    }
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
                && !self.mlip_model.is_native_mlip()
                && self.mlip_model != MlipModel::LocalDemo
                && resolve_worker_exe(&self.worker_cmd).is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    pub(super) fn unavailability_for_structure(
        &self,
        structure: &Structure,
        force_local: bool,
    ) -> Option<&'static str> {
        let periodic = structure.cell.is_some();
        if has_frozen_internal(structure) && self.task != ComputeTask::SinglePoint {
            if self.task != ComputeTask::GeometryOpt {
                return Some(CONSTRAINT_TASK_ERROR);
            }
            if !force_local && self.worker_is_available() {
                return Some(WORKER_CONSTRAINT_ERROR);
            }
            #[cfg(target_arch = "wasm32")]
            if force_local || !self.native_engine_ready(periodic) {
                return Some(BROWSER_CONSTRAINT_ERROR);
            }
        }
        self.unavailability_reason(periodic, force_local)
    }

    pub(super) fn unavailability_reason(
        &self,
        is_periodic: bool,
        force_local: bool,
    ) -> Option<&'static str> {
        if self.task == ComputeTask::Frequencies
            && (is_periodic
                || force_local
                || !match self.family {
                    BackendFamily::Xtb => self.native_engine_ready(false),
                    BackendFamily::Mlip => matches!(
                        self.mlip_model,
                        MlipModel::OrbMolV2Fp16 | MlipModel::OrbMolV2Fp32
                    ),
                    BackendFamily::ForceField => false,
                })
        {
            return Some(
                "Freq / IR requires a molecule and native OrbMol-v2, GFN2-xTB, or GFN-FF.",
            );
        }
        if self.task == ComputeTask::CellOpt && !is_periodic {
            return Some("Cell + ion relaxation requires an active periodic unit cell.");
        }
        if is_periodic && self.family == BackendFamily::ForceField {
            return Some(
                "Classical MMFF94s/UFF does not support periodic boundary conditions — switch to ML Potential.",
            );
        }
        if is_periodic && self.family == BackendFamily::Xtb {
            return Some(
                "Built-in xTB runs molecular systems — switch to ML Potential or Periodic DFT Input.",
            );
        }
        if !force_local && self.family == BackendFamily::Mlip && self.mlip_model.is_native_mlip() {
            if is_periodic && !self.mlip_model.supports_periodic() {
                return Some(
                    "OrbMol-v2 is molecular — switch to Orb-v3 OMat for periodic crystals & slabs.",
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                if !reshiki_xtb_worker::MLIP_INCLUDED {
                    return Some(
                        "Native MLIP engine requires a desktop build with --features xtb.",
                    );
                }
                if self.mlip_model.installed_checkpoint().is_none() {
                    return Some("Model weights required.");
                }
            }
            #[cfg(target_arch = "wasm32")]
            return Some("Native MLIP runs in the desktop app.");
        }
        let native_md_ready = !force_local
            && matches!(self.family, BackendFamily::Mlip | BackendFamily::Xtb)
            && self.native_engine_ready(is_periodic);
        if self.task == ComputeTask::MolecularDynamics
            && (force_local || (!native_md_ready && !self.worker_is_available()))
        {
            return Some(if force_local {
                "NVT MD requires a native MLIP/xTB engine or external worker (not available in Local preview)."
            } else if self.family == BackendFamily::ForceField {
                "NVT MD requires native MLIP, xTB, or an external worker — switch from Force Field."
            } else {
                "NVT MD requires native MLIP/xTB weights or an external worker."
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

pub(super) fn has_frozen_internal(structure: &Structure) -> bool {
    structure
        .constraints
        .iter()
        .any(|constraint| constraint.scan.is_none())
}

const CONSTRAINT_TASK_ERROR: &str =
    "Frozen internal coordinates require Optimize atoms or a relaxed scan.";
const WORKER_CONSTRAINT_ERROR: &str = "External workers cannot hold frozen internal coordinates. Use Local Preview or a built-in engine.";
#[cfg(target_arch = "wasm32")]
const BROWSER_CONSTRAINT_ERROR: &str = "Browser Local Preview cannot hold frozen internal coordinates. Use Force Field for molecules, Clean, or the desktop app.";

/// Complete immutable snapshot of one optimization step (coordinates + cell + forces + scalars).
#[derive(Debug, Clone)]
pub(super) struct TrajectoryFrame {
    /// Physical energy (eV) from the engine (zero fabricated offsets).
    #[cfg_attr(not(test), allow(dead_code))]
    pub energy_ev: f64,
    /// Change in energy relative to step 0 (eV).
    pub delta_e_ev: f64,
    /// Measured maximum atomic force norm `max_i ||F_i||` (eV/Å) on movable atoms (all atoms for full-molecule frequencies).
    pub fmax_ev_a: Option<f64>,
    /// Measured maximum Cartesian force component `max_{i,α} |F_{i,α}|` (eV/Å), matching `reshiki-optimize`.
    pub fmax_comp_ev_a: Option<f64>,
    pub pressure_gpa: Option<f64>,
    pub stress_max_gpa: Option<f64>,
    pub temperature_k: Option<f64>,
    pub time_fs: Option<f64>,
    pub scan_value: Option<f64>,
    pub scan_unit: Option<String>,
    pub point_converged: Option<bool>,
    pub coords: Vec<[f64; 3]>,
    pub cell: Option<Lattice>,
    pub forces: Vec<[f64; 3]>,
}

#[derive(Debug, Clone)]
pub(super) struct VibrationalMode {
    pub freq_cm1: f64,
    pub ir_intensity_km_mol: Option<f64>,
    pub displacements: Vec<[f64; 3]>,
}

#[derive(Debug, Clone)]
pub(crate) struct ComputeResult {
    pub(super) executed_backend: String,
    #[allow(dead_code)]
    pub(super) target_engine: String,
    pub(super) task: ComputeTask,
    pub(super) fmax_target: f64,
    /// Optional stress convergence threshold (GPa) for variable-cell (`CellOpt`) runs.
    pub(super) smax_target_gpa: Option<f64>,
    /// True when convergence is checked on Cartesian component max `max |F_α|` (native MLIP/xTB).
    pub(super) fmax_is_component: bool,
    /// Optimizer status. Full-molecule stationarity is checked separately for frequencies.
    pub(super) converged: bool,
    pub(super) frames: Vec<TrajectoryFrame>,
    pub(super) modes: Vec<VibrationalMode>,
    pub(super) zpe_ev: Option<f64>,
    pub(super) enthalpy_correction_ev: Option<f64>,
    pub(super) gibbs_correction_ev: Option<f64>,
    /// Currently inspected frame in the trajectory scrubber (read-only until Apply).
    pub(super) active_frame: usize,
    /// Whether the user has applied a frame back onto the working structure.
    pub(super) applied_frame: Option<usize>,
}

const STATIONARY_FMAX_EV_A: f64 = 0.05;

/// Equilibrium thermochemistry requires measured forces on the full molecule.
pub(super) fn stationary_for_thermochemistry(fmax_ev_a: Option<f64>) -> bool {
    fmax_ev_a.is_some_and(|fm| fm <= STATIONARY_FMAX_EV_A)
}

impl ComputeResult {
    pub(super) fn is_local_preview(&self) -> bool {
        self.executed_backend.contains("Local Preview")
    }

    pub(super) fn current_frame(&self) -> Option<&TrajectoryFrame> {
        self.frames
            .get(self.active_frame)
            .or_else(|| self.frames.last())
    }

    pub(super) fn final_frame(&self) -> Option<&TrajectoryFrame> {
        self.frames.last()
    }

    pub(super) fn non_stationary_frequencies(&self) -> bool {
        self.task == ComputeTask::Frequencies
            && !stationary_for_thermochemistry(self.final_frame().and_then(|f| f.fmax_ev_a))
    }

    // A frequency run still records the optimizer's projected criterion, but
    // its plot and readout describe stationarity of the full molecule.
    pub(super) fn uses_projected_force(&self) -> bool {
        self.task != ComputeTask::Frequencies && self.fmax_is_component
    }

    pub(super) fn force_target(&self) -> f64 {
        if self.task == ComputeTask::Frequencies {
            STATIONARY_FMAX_EV_A
        } else {
            self.fmax_target
        }
    }

    pub(super) fn frame_criterion(&self, frame: &TrajectoryFrame) -> Option<f64> {
        if self.uses_projected_force() {
            frame.fmax_comp_ev_a
        } else {
            frame.fmax_ev_a
        }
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

/// Execute a configured `reshiki.mlip.v1` JSONL stdio worker subprocess with cooperative
/// cancellation (terminates the child process immediately on cancel) and a 120 s timeout.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn try_run_stdio_worker_cancellable(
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
pub(super) fn parse_worker_output(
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
            let input = original.cell.ok_or_else(|| {
                format!("Frame {frame_idx}: unexpected cell_angstrom for a molecule")
            })?;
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
            if config.task == ComputeTask::CellOpt {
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
                        "Frame {frame_idx}: worker changed the fixed cell_angstrom"
                    ));
                }
                Some(input)
            }
        } else if config.task == ComputeTask::CellOpt {
            return Err(format!(
                "Frame {frame_idx}: missing cell_angstrom for cell relaxation"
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
            // NVT and fixed-cell relaxation keep frozen Cartesian coordinates.
            // Cell relaxation can rescale them along with the lattice.
            if atom.frozen
                && matches!(
                    config.task,
                    ComputeTask::GeometryOpt | ComputeTask::MolecularDynamics
                )
            {
                check_frozen_position(atom.xyz, position)
                    .map_err(|message| format!("Frame {frame_idx}: {message}"))?;
            }
            let active_f = if atom.frozen { [0.0; 3] } else { f };
            fmax = fmax.max(len3(active_f));
            forces.push(active_f);
        }

        last_converged = wf.converged;
        frames.push(TrajectoryFrame {
            energy_ev: wf.energy_ev,
            delta_e_ev: wf.energy_ev - e0,
            fmax_ev_a: Some(fmax),
            fmax_comp_ev_a: None,
            pressure_gpa: wf.pressure_gpa.filter(|p| p.is_finite()),
            stress_max_gpa: None,
            temperature_k: None,
            time_fs: None,
            scan_value: None,
            scan_unit: None,
            point_converged: None,
            coords,
            cell,
            forces,
        });
    }
    let final_fmax = frames.last().and_then(|f| f.fmax_ev_a).unwrap_or(0.0);
    let converged = match config.task {
        // Only the worker can confirm stress convergence for a variable cell.
        ComputeTask::CellOpt => last_converged == Some(true) && final_fmax <= fmax_target,
        ComputeTask::GeometryOpt => last_converged.unwrap_or(true) && final_fmax <= fmax_target,
        ComputeTask::SinglePoint | ComputeTask::MolecularDynamics | ComputeTask::Frequencies => {
            last_converged.unwrap_or(true)
        }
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

const ANGSTROM_PER_BOHR: f64 = reshiki_optimize::ANGSTROM_PER_BOHR;
const HARTREE_TO_EV: f64 = 27.211_386_245_988;
const EV_PER_ANG_PER_HA_BOHR: f64 = HARTREE_TO_EV / ANGSTROM_PER_BOHR;
const EV_PER_KCAL: f64 = 1.0 / 23.060_547_830_619_03;

/// Run ReShiki's built-in COSMolKit MMFF94s / UFF force field on a molecular structure.
pub(super) fn run_native_forcefield(
    original: &Structure,
    config: &ComputeConfig,
) -> Result<ComputeResult, String> {
    if original.cell.is_some() {
        return Err("Classical MMFF94s/UFF does not support periodic cells.".into());
    }
    original.validate_elements()?;
    let n_atoms = original.atoms.len();
    if n_atoms == 0 {
        return Err("Structure has no atoms.".into());
    }
    let req = forcefield_request(original, config);
    let is_opt = req.operation == reshiki_geometry::Operation::Relax;
    let coords0 = req.coordinates.clone();
    let field = req.field;
    let resp = reshiki_geometry::solve(&req)?;
    let e0 = resp.initial_energy * EV_PER_KCAL;
    let e_end = resp.energy * EV_PER_KCAL;
    let final_coords = if resp.coordinates.len() >= n_atoms {
        resp.coordinates.get(..n_atoms).unwrap_or(&coords0).to_vec()
    } else {
        coords0.clone()
    };
    let mut final_forces = vec![[0.0; 3]; n_atoms];
    let mut fmax_end: Option<f64> = None;
    if let Some(grad) = resp.gradient {
        let mut max_f = 0.0_f64;
        for (i, g) in grad.into_iter().take(n_atoms).enumerate() {
            let frozen = original.atoms.get(i).is_some_and(|a| a.frozen);
            let f = if frozen {
                [0.0, 0.0, 0.0]
            } else {
                [
                    -g[0] * EV_PER_KCAL,
                    -g[1] * EV_PER_KCAL,
                    -g[2] * EV_PER_KCAL,
                ]
            };
            max_f = max_f.max(len3(f));
            if let Some(slot) = final_forces.get_mut(i) {
                *slot = f;
            }
        }
        fmax_end = Some(max_f);
    }
    let mut frames = Vec::new();
    if is_opt {
        let mut f0 = vec![[0.0; 3]; n_atoms];
        let mut fmax0: Option<f64> = None;
        let eval_req = reshiki_geometry::Request {
            relaxed: true,
            rough: false,
            atoms: req.atoms,
            bonds: req.bonds,
            field,
            operation: reshiki_geometry::Operation::Evaluate,
            ensemble: None,
            coordinates: coords0.clone(),
            fixed_atoms: Vec::new(),
            conformers: 1,
            seed: 1,
            max_iterations: 1,
        };
        if let Ok(eval_resp) = reshiki_geometry::solve(&eval_req)
            && let Some(grad0) = eval_resp.gradient
        {
            let mut max_f0 = 0.0_f64;
            for (i, g) in grad0.into_iter().take(n_atoms).enumerate() {
                let frozen = original.atoms.get(i).is_some_and(|a| a.frozen);
                let fv = if frozen {
                    [0.0, 0.0, 0.0]
                } else {
                    [
                        -g[0] * EV_PER_KCAL,
                        -g[1] * EV_PER_KCAL,
                        -g[2] * EV_PER_KCAL,
                    ]
                };
                max_f0 = max_f0.max(len3(fv));
                if let Some(slot) = f0.get_mut(i) {
                    *slot = fv;
                }
            }
            fmax0 = Some(max_f0);
        }
        frames.push(TrajectoryFrame {
            energy_ev: e0,
            delta_e_ev: 0.0,
            fmax_ev_a: fmax0,
            fmax_comp_ev_a: None,
            pressure_gpa: None,
            stress_max_gpa: None,
            temperature_k: None,
            time_fs: None,
            scan_value: None,
            scan_unit: None,
            point_converged: None,
            coords: coords0,
            cell: None,
            forces: if fmax0.is_some() { f0 } else { Vec::new() },
        });
        frames.push(TrajectoryFrame {
            energy_ev: e_end,
            delta_e_ev: e_end - e0,
            fmax_ev_a: fmax_end,
            fmax_comp_ev_a: None,
            pressure_gpa: None,
            stress_max_gpa: None,
            temperature_k: None,
            time_fs: None,
            scan_value: None,
            scan_unit: None,
            point_converged: None,
            coords: final_coords,
            cell: None,
            forces: if fmax_end.is_some() {
                final_forces
            } else {
                Vec::new()
            },
        });
    } else {
        frames.push(TrajectoryFrame {
            energy_ev: e_end,
            delta_e_ev: 0.0,
            fmax_ev_a: fmax_end,
            fmax_comp_ev_a: None,
            pressure_gpa: None,
            stress_max_gpa: None,
            temperature_k: None,
            time_fs: None,
            scan_value: None,
            scan_unit: None,
            point_converged: None,
            coords: final_coords,
            cell: None,
            forces: if fmax_end.is_some() {
                final_forces
            } else {
                Vec::new()
            },
        });
    }
    let active_frame = frames.len().saturating_sub(1);
    let label = config.force_field.label();
    Ok(ComputeResult {
        executed_backend: format!("Native {label} (COSMolKit)"),
        target_engine: label.to_owned(),
        task: config.task,
        fmax_target: config.fmax(),
        smax_target_gpa: None,
        fmax_is_component: false,
        converged: resp.converged || !is_opt,
        frames,
        active_frame,
        applied_frame: None,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
    })
}

fn forcefield_request(original: &Structure, config: &ComputeConfig) -> reshiki_geometry::Request {
    let n_atoms = original.atoms.len();
    let field = match config.force_field {
        ForceFieldKind::Mmff94s => reshiki_geometry::ForceField::MMFF94s,
        ForceFieldKind::Uff => reshiki_geometry::ForceField::UFF,
    };
    let is_opt = config.task == ComputeTask::GeometryOpt;
    let atoms_in: Vec<reshiki_geometry::AtomInput> = original
        .atoms
        .iter()
        .map(|a| reshiki_geometry::AtomInput {
            atomic_number: u32::from(element_info(&a.element).0),
            isotope: u32::from(a.isotope.unwrap_or(0)),
            charge: i32::from(a.charge),
            explicit_h: 0,
            no_implicit: true,
            aromatic: false,
            radical: 0,
            chiral_tag: 0,
        })
        .collect();
    let bonds_in: Vec<reshiki_geometry::BondInput> = original
        .bonds
        .iter()
        .filter(|b| b.a < n_atoms && b.b < n_atoms && b.a != b.b)
        .map(|b| reshiki_geometry::BondInput {
            a: b.a,
            b: b.b,
            order: u32::from(b.order.clamp(1, 3)),
            aromatic: false,
            stereo: 0,
            stereo_atoms: None,
        })
        .collect();
    reshiki_geometry::Request {
        relaxed: true,
        rough: false,
        atoms: atoms_in,
        bonds: bonds_in,
        field,
        operation: if is_opt {
            reshiki_geometry::Operation::Relax
        } else {
            reshiki_geometry::Operation::Evaluate
        },
        ensemble: None,
        coordinates: original.atoms.iter().map(|a| a.xyz).collect(),
        fixed_atoms: original
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (is_opt && a.frozen).then_some(i))
            .collect(),
        conformers: 1,
        seed: 1,
        max_iterations: (config.max_steps() as u32)
            .saturating_mul(8)
            .clamp(40, 2000),
    }
}

/// Outcome of an async MLIP-first geometry cleanup or post-edit relaxation.
#[derive(Debug, Clone)]
pub struct CleanOutcome {
    pub coords: Vec<[f64; 3]>,
    pub engine_label: String,
    pub delta_e_ev: f64,
    pub fallback_note: Option<String>,
    pub internal_constraint_count: usize,
    pub held_frozen: usize,
}

/// Internal coordinate to hold fixed while relaxing surrounding atoms after an edit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum InternalConstraint {
    Bond {
        a: usize,
        b: usize,
    },
    Angle {
        a: usize,
        b: usize,
        c: usize,
    },
    Dihedral {
        a: usize,
        b: usize,
        c: usize,
        d: usize,
    },
}

impl InternalConstraint {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Bond { .. } => "bond",
            Self::Angle { .. } => "angle",
            Self::Dihedral { .. } => "dihedral",
        }
    }
}

fn validate_clean_result(
    original: &Structure,
    res: &ComputeResult,
    max_jump_ang: f64,
) -> Result<(Vec<[f64; 3]>, f64), String> {
    let Some(final_f) = res.final_frame() else {
        return Err("engine returned no trajectory frames".into());
    };
    validate_clean_frame(original, final_f, max_jump_ang)
}

fn check_frozen_position(original: [f64; 3], xyz: [f64; 3]) -> Result<(), String> {
    let drift = len3(sub3(xyz, original));
    if drift > 1e-3 {
        return Err(format!("frozen atom drifted by {drift:.4} Å"));
    }
    Ok(())
}

fn validate_clean_frame(
    original: &Structure,
    final_f: &TrajectoryFrame,
    max_jump_ang: f64,
) -> Result<(Vec<[f64; 3]>, f64), String> {
    if final_f.coords.len() != original.atoms.len() {
        return Err("engine returned mismatched atom count".into());
    }
    if !final_f.delta_e_ev.is_finite() {
        return Err("engine returned non-finite energy".into());
    }
    if final_f.delta_e_ev > 1e-3 {
        return Err(format!("energy increased ({:+.3} eV)", final_f.delta_e_ev));
    }
    let mut out = Vec::with_capacity(original.atoms.len());
    for (atom, &xyz) in original.atoms.iter().zip(final_f.coords.iter()) {
        if !xyz[0].is_finite() || !xyz[1].is_finite() || !xyz[2].is_finite() {
            return Err("engine returned non-finite coordinates".into());
        }
        if atom.frozen {
            check_frozen_position(atom.xyz, xyz)?;
            out.push(atom.xyz);
        } else {
            let jump = original.distance_between(atom.xyz, xyz);
            if jump > max_jump_ang {
                return Err(format!("unphysical atom jump ({jump:.2} Å)"));
            }
            out.push(xyz);
        }
    }
    Ok((out, final_f.delta_e_ev))
}

/// Async MLIP-first Clean cascade:
/// - Molecules: Native MLIP (`OrbMol-v2` / active molecular MLIP) → native `GFN2-xTB` →
///   `GFN-FF` → native COSMolKit `MMFF94s` → `UFF` → Local Harmonic+LJ.
/// - Periodic crystals/slabs: Native periodic MLIP (`Orb-v3 OMat` with full 3D PBC) →
///   configured external periodic MLIP worker → Local fixed-cell Harmonic+LJ.
///
/// When MLIP is available, it runs directly from step 1 with no mandatory force-field pre-clean.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_clean_cascade_cancellable(
    structure: &Structure,
    config: &ComputeConfig,
    max_steps: usize,
    max_jump_ang: f64,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> Result<CleanOutcome, String> {
    use std::sync::atomic::Ordering;

    if structure.atoms.is_empty() {
        return Err("Nothing to clean".into());
    }
    structure.validate_elements()?;
    let held_frozen = structure.atoms.iter().filter(|a| a.frozen).count();
    if held_frozen >= structure.atoms.len() {
        return Err("All atoms are frozen — unfreeze atoms to clean".into());
    }
    if has_frozen_internal(structure) {
        return constrained::run_constrained_clean(
            structure,
            None,
            config,
            max_steps,
            max_jump_ang,
            cancel,
            cancel_flag,
        );
    }

    let is_periodic = structure.cell.is_some();
    let mut fallback_reasons: Vec<String> = Vec::new();
    let check_cancelled = || -> Result<(), String> {
        if cancel.is_cancelled() || cancel_flag.load(Ordering::Relaxed) {
            Err("Canceled".into())
        } else {
            Ok(())
        }
    };

    // 1. Direct native MLIP first (OrbMol-v2 for molecules, Orb-v3 OMat for periodic PBC)
    let preferred_mlip = if is_periodic {
        if config.periodic_mlip_model.supports_periodic()
            && config.periodic_mlip_model.installed_checkpoint().is_some()
        {
            Some(config.periodic_mlip_model)
        } else {
            MlipModel::preferred_installed_native_for(true)
        }
    } else if config.molecular_mlip_model.installed_checkpoint().is_some() {
        Some(config.molecular_mlip_model)
    } else {
        MlipModel::preferred_installed_native_for(false)
    };

    if reshiki_xtb_worker::MLIP_INCLUDED
        && let Some(mlip_model) = preferred_mlip
    {
        check_cancelled()?;
        let mlip_cfg = ComputeConfig {
            family: BackendFamily::Mlip,
            mlip_model,
            task: ComputeTask::GeometryOpt,
            device: config.device,
            native_tight: false,
            steps_input: max_steps.to_string(),
            ..config.clone()
        };
        match run_native_xtb_or_mlip(structure, &mlip_cfg, cancel) {
            Ok(res) => match validate_clean_result(structure, &res, max_jump_ang) {
                Ok((coords, delta_e_ev)) => {
                    return Ok(CleanOutcome {
                        coords,
                        engine_label: res.executed_backend,
                        delta_e_ev,
                        fallback_note: None,
                        internal_constraint_count: 0,
                        held_frozen,
                    });
                }
                Err(why) => fallback_reasons.push(format!("{}: {why}", mlip_model.short_id())),
            },
            Err(err) => {
                check_cancelled()?;
                fallback_reasons.push(format!("{}: {err}", mlip_model.short_id()));
            }
        }
    }

    // 2. For periodic cells, try configured external MLIP worker if present before Local fallback
    if is_periodic && !config.worker_cmd.trim().is_empty() && config.worker_is_available() {
        check_cancelled()?;
        let ext_cfg = ComputeConfig {
            family: BackendFamily::Mlip,
            mlip_model: config.periodic_mlip_model,
            task: ComputeTask::GeometryOpt,
            steps_input: max_steps.to_string(),
            ..config.clone()
        };
        match try_run_stdio_worker_cancellable(structure, &ext_cfg, cancel_flag) {
            Ok(res) => match validate_clean_result(structure, &res, max_jump_ang) {
                Ok((coords, delta_e_ev)) => {
                    return Ok(CleanOutcome {
                        coords,
                        engine_label: res.executed_backend,
                        delta_e_ev,
                        fallback_note: (!fallback_reasons.is_empty())
                            .then(|| fallback_reasons.join("; ")),
                        internal_constraint_count: 0,
                        held_frozen,
                    });
                }
                Err(why) => fallback_reasons.push(format!("external MLIP: {why}")),
            },
            Err(err) => {
                check_cancelled()?;
                fallback_reasons.push(format!("external MLIP: {err}"));
            }
        }
    }

    // 3. For molecules: native GFN2-xTB → GFN-FF if MLIP wasn't available or failed
    if !is_periodic && reshiki_xtb_worker::INCLUDED {
        for xtb in [XtbMethod::Gfn2Xtb, XtbMethod::GfnFf] {
            check_cancelled()?;
            let xtb_cfg = ComputeConfig {
                family: BackendFamily::Xtb,
                xtb_method: xtb,
                task: ComputeTask::GeometryOpt,
                native_tight: false,
                steps_input: max_steps.to_string(),
                ..config.clone()
            };
            match run_native_xtb_or_mlip(structure, &xtb_cfg, cancel) {
                Ok(res) => match validate_clean_result(structure, &res, max_jump_ang) {
                    Ok((coords, delta_e_ev)) => {
                        return Ok(CleanOutcome {
                            coords,
                            engine_label: res.executed_backend,
                            delta_e_ev,
                            fallback_note: (!fallback_reasons.is_empty())
                                .then(|| fallback_reasons.join("; ")),
                            internal_constraint_count: 0,
                            held_frozen,
                        });
                    }
                    Err(why) => fallback_reasons.push(format!("{}: {why}", xtb.label())),
                },
                Err(err) => {
                    check_cancelled()?;
                    fallback_reasons.push(format!("{}: {err}", xtb.label()));
                }
            }
        }
    }

    // 4. For molecules: native COSMolKit MMFF94s → UFF
    if !is_periodic {
        for ff in [ForceFieldKind::Mmff94s, ForceFieldKind::Uff] {
            check_cancelled()?;
            let ff_cfg = ComputeConfig {
                family: BackendFamily::ForceField,
                force_field: ff,
                task: ComputeTask::GeometryOpt,
                steps_input: max_steps.max(60).to_string(),
                ..config.clone()
            };
            if let Ok(res) = run_native_forcefield(structure, &ff_cfg) {
                match validate_clean_result(structure, &res, max_jump_ang) {
                    Ok((coords, delta_e_ev)) => {
                        return Ok(CleanOutcome {
                            coords,
                            engine_label: ff.label().to_owned(),
                            delta_e_ev,
                            fallback_note: (!fallback_reasons.is_empty())
                                .then(|| fallback_reasons.join("; ")),
                            internal_constraint_count: 0,
                            held_frozen,
                        });
                    }
                    Err(why) => fallback_reasons.push(format!("{}: {why}", ff.label())),
                }
            }
        }
    }

    // 5. Final fallback: Local Harmonic+LJ relaxer (fixed-cell for periodic)
    check_cancelled()?;
    let local_cfg = ComputeConfig {
        family: BackendFamily::Mlip,
        mlip_model: MlipModel::LocalDemo,
        task: ComputeTask::GeometryOpt,
        steps_input: max_steps.min(35).to_string(),
        ..config.clone()
    };
    let res = run_local_calculation_cancellable(structure, &local_cfg, Some(cancel_flag))?;
    let (coords, delta_e_ev) = validate_clean_result(structure, &res, max_jump_ang)?;
    Ok(CleanOutcome {
        coords,
        engine_label: "Local Preview (Harmonic+LJ)".into(),
        delta_e_ev,
        fallback_note: (!fallback_reasons.is_empty()).then(|| fallback_reasons.join("; ")),
        internal_constraint_count: 0,
        held_frozen,
    })
}

/// Wasm fallback clean cascade (COSMolKit MMFF94s/UFF → Local Preview).
#[cfg(target_arch = "wasm32")]
pub(super) fn run_clean_cascade_wasm(
    structure: &Structure,
    config: &ComputeConfig,
    max_steps: usize,
    max_jump_ang: f64,
) -> Result<CleanOutcome, String> {
    if structure.atoms.is_empty() {
        return Err("Nothing to clean".into());
    }
    structure.validate_elements()?;
    let held_frozen = structure.atoms.iter().filter(|a| a.frozen).count();
    if held_frozen >= structure.atoms.len() {
        return Err("All atoms are frozen — unfreeze atoms to clean".into());
    }
    if has_frozen_internal(structure) {
        return constrained::run_constrained_clean(
            structure,
            None,
            config,
            max_steps,
            max_jump_ang,
        );
    }
    if structure.cell.is_none() {
        for ff in [ForceFieldKind::Mmff94s, ForceFieldKind::Uff] {
            let ff_cfg = ComputeConfig {
                family: BackendFamily::ForceField,
                force_field: ff,
                task: ComputeTask::GeometryOpt,
                steps_input: max_steps.max(60).to_string(),
                ..config.clone()
            };
            if let Ok(res) = run_native_forcefield(structure, &ff_cfg)
                && let Ok((coords, delta_e_ev)) =
                    validate_clean_result(structure, &res, max_jump_ang)
            {
                return Ok(CleanOutcome {
                    coords,
                    engine_label: ff.label().to_owned(),
                    delta_e_ev,
                    fallback_note: None,
                    internal_constraint_count: 0,
                    held_frozen,
                });
            }
        }
    }
    let local_cfg = ComputeConfig {
        family: BackendFamily::Mlip,
        mlip_model: MlipModel::LocalDemo,
        task: ComputeTask::GeometryOpt,
        steps_input: max_steps.min(35).to_string(),
        ..config.clone()
    };
    let res = run_local_calculation_cancellable(structure, &local_cfg, None)?;
    let (coords, delta_e_ev) = validate_clean_result(structure, &res, max_jump_ang)?;
    Ok(CleanOutcome {
        coords,
        engine_label: "Local Preview (Harmonic+LJ)".into(),
        delta_e_ev,
        fallback_note: None,
        internal_constraint_count: 0,
        held_frozen,
    })
}

/// Synchronous geometry cleanup helper (used in unit tests).
#[cfg(test)]
pub(super) fn quick_clean_geometry(structure: &mut Structure) -> Result<String, String> {
    if structure.atoms.is_empty() {
        return Err("Nothing to clean".into());
    }
    structure.validate_elements()?;
    if structure.cell.is_none() {
        for ff in [ForceFieldKind::Mmff94s, ForceFieldKind::Uff] {
            let cfg = ComputeConfig {
                family: BackendFamily::ForceField,
                force_field: ff,
                task: ComputeTask::GeometryOpt,
                steps_input: "60".into(),
                ..ComputeConfig::default()
            };
            if let Ok(res) = run_native_forcefield(structure, &cfg)
                && let Some(final_f) = res.final_frame()
                && final_f.coords.len() == structure.atoms.len()
            {
                for (atom, xyz) in structure.atoms.iter_mut().zip(final_f.coords.iter()) {
                    if !atom.frozen {
                        atom.xyz = *xyz;
                    }
                }
                return Ok(format!(
                    "Cleaned with {} (ΔE {:+.2} eV)",
                    ff.label(),
                    final_f.delta_e_ev
                ));
            }
        }
    }
    let cfg = ComputeConfig {
        task: ComputeTask::GeometryOpt,
        steps_input: "35".into(),
        ..ComputeConfig::default()
    };
    let res = run_local_calculation_cancellable(structure, &cfg, None)?;
    if let Some(final_f) = res.final_frame()
        && final_f.coords.len() == structure.atoms.len()
    {
        for (atom, xyz) in structure.atoms.iter_mut().zip(final_f.coords.iter()) {
            if !atom.frozen {
                atom.xyz = *xyz;
            }
        }
        Ok(format!(
            "Cleaned geometry (ΔE {:+.2} eV)",
            final_f.delta_e_ev
        ))
    } else {
        Err("Geometry cleanup produced no frames".into())
    }
}

/// A full-molecule Hessian requires stationarity even on atoms held fixed
/// during relaxation. Optimization still reports only the movable forces.
pub(super) fn forces_from_gradient(
    structure: &Structure,
    task: ComputeTask,
    gradient: &[[f64; 3]],
) -> (Vec<[f64; 3]>, Option<f64>) {
    let forces: Vec<_> = structure
        .atoms
        .iter()
        .zip(gradient)
        .map(|(atom, &g)| {
            if atom.frozen && task != ComputeTask::Frequencies {
                [0.0; 3]
            } else {
                scale3(g, -EV_PER_ANG_PER_HA_BOHR)
            }
        })
        .collect();
    let fmax = forces.iter().copied().map(len3).reduce(f64::max);
    (forces, fmax)
}

/// Run ReShiki's built-in native Rust MLIP (`OrbMol-v2` / `Orb-v3` on Apple Metal GPU or CPU)
/// or native `GFN2-xTB` / `GFN-FF` via ReShiki's isolated worker subprocess (`--xtb-worker`).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_native_xtb_or_mlip(
    original: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
) -> Result<ComputeResult, String> {
    if config.family == BackendFamily::ForceField {
        return run_native_forcefield(original, config);
    }
    let exe =
        std::env::current_exe().map_err(|e| format!("Could not locate ReShiki binary: {e}"))?;
    run_native_worker(&exe, original, config, cancel)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_native_worker(
    exe: &std::path::Path,
    original: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
) -> Result<ComputeResult, String> {
    let (job, backend_tag, target_engine) = native_job(original, config)?;
    let n_atoms = job.numbers.len();
    let positions = job.positions.clone();
    let optimize = job.optimize;
    let tight = job.tight;
    let frequencies = job.frequencies;

    if config.task == ComputeTask::CellOpt {
        let opts = reshiki_xtb_jobs::periodic::CellOptOptions {
            is_slab: original.is_slab(),
            fmax_ev_per_ang: config.fmax(),
            smax_gpa: 0.1,
            max_steps: config.max_steps(),
        };
        let report = reshiki_xtb_jobs::periodic::run_cell_opt(exe, job, opts, cancel, |_| {})
            .map_err(|f| f.to_string())?;
        let resolved_backend_tag = format_native_backend_tag(
            &backend_tag,
            &report.backend_label,
            config.family,
            original.cell.is_some(),
        );
        let e0_ev = report.frames.first().map_or(0.0, |f| f.energy_ev);
        let frames: Vec<TrajectoryFrame> = report
            .frames
            .into_iter()
            .map(|f| TrajectoryFrame {
                energy_ev: f.energy_ev,
                delta_e_ev: f.energy_ev - e0_ev,
                fmax_ev_a: Some(f.fmax_ev_per_ang),
                fmax_comp_ev_a: None,
                pressure_gpa: Some(f.pressure_gpa),
                stress_max_gpa: Some(f.stress_max_gpa),
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords: f.positions_ang,
                cell: Some(Lattice {
                    vectors: f.cell_ang,
                }),
                forces: f.forces_ev_per_ang,
            })
            .collect();
        if frames.is_empty() {
            return Err("Cell + ions optimization returned no frames.".into());
        }
        let active_frame = frames.len().saturating_sub(1);
        return Ok(ComputeResult {
            executed_backend: resolved_backend_tag,
            target_engine,
            task: config.task,
            fmax_target: opts.fmax_ev_per_ang,
            smax_target_gpa: Some(opts.smax_gpa),
            fmax_is_component: false,
            converged: report.converged,
            frames,
            modes: Vec::new(),
            zpe_ev: None,
            enthalpy_correction_ev: None,
            gibbs_correction_ev: None,
            active_frame,
            applied_frame: None,
        });
    }

    if config.task == ComputeTask::MolecularDynamics {
        let opts = reshiki_xtb_jobs::periodic::MdOptions {
            temperature_k: config.temp_k(),
            timestep_fs: 1.0,
            friction_per_fs: 0.01,
            steps: config.max_steps(),
            seed: 42,
        };
        let report = reshiki_xtb_jobs::periodic::run_nvt_md(exe, job, opts, cancel, |_| {})
            .map_err(|f| f.to_string())?;
        let resolved_backend_tag = format_native_backend_tag(
            &backend_tag,
            &report.backend_label,
            config.family,
            original.cell.is_some(),
        );
        let e0_ev = report.frames.first().map_or(0.0, |f| f.potential_ev);
        let frames: Vec<TrajectoryFrame> = report
            .frames
            .into_iter()
            .map(|f| TrajectoryFrame {
                energy_ev: f.potential_ev,
                delta_e_ev: f.potential_ev - e0_ev,
                fmax_ev_a: Some(f.fmax_ev_per_ang),
                fmax_comp_ev_a: None,
                pressure_gpa: f.pressure_gpa,
                stress_max_gpa: None,
                temperature_k: Some(f.temperature_k),
                time_fs: Some(f.time_fs),
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords: f.positions_ang,
                cell: original.cell,
                forces: f.forces_ev_per_ang,
            })
            .collect();
        if frames.is_empty() {
            return Err("Molecular dynamics returned no frames.".into());
        }
        let active_frame = frames.len().saturating_sub(1);
        return Ok(ComputeResult {
            executed_backend: resolved_backend_tag,
            target_engine,
            task: config.task,
            fmax_target: config.fmax(),
            smax_target_gpa: None,
            fmax_is_component: false,
            converged: true,
            frames,
            modes: Vec::new(),
            zpe_ev: None,
            enthalpy_correction_ev: None,
            gibbs_correction_ev: None,
            active_frame,
            applied_frame: None,
        });
    }

    let (report, step_gradients) =
        reshiki_xtb_jobs::run::run_with_step_gradients(exe, job, cancel, |_| {})
            .map_err(|f| f.to_string())?;

    let resolved_backend_tag = format_native_backend_tag(
        &backend_tag,
        report.computed.backend_label(),
        config.family,
        original.cell.is_some(),
    );

    let (final_forces, final_fmax) = report
        .computed
        .gradient
        .as_deref()
        .map(|gradient| forces_from_gradient(original, config.task, gradient))
        .unwrap_or_else(|| (Vec::new(), None));
    let final_pressure_gpa = report
        .computed
        .stress_gpa
        .map(|s| -(s[0][0] + s[1][1] + s[2][2]) / 3.0)
        .filter(|p| p.is_finite());

    let mut frames = Vec::new();
    let e0_ev = report.energies.first().copied().unwrap_or(report.energy) * HARTREE_TO_EV;

    if optimize
        && !report.energies.is_empty()
        && report.path.len() >= report.energies.len() * n_atoms * 3
    {
        let total_frames = report.energies.len();
        let path = report.path.as_chunks::<3>().0.chunks_exact(n_atoms);
        for (k, (&eh, xyz)) in report.energies.iter().zip(path).enumerate() {
            let e_ev = eh * HARTREE_TO_EV;
            let coords = xyz.to_vec();
            let is_last = k + 1 == total_frames;
            // Only populate `fmax_comp_ev_a` from the optimizer's actual projected `step.max_gradient`;
            // never substitute raw unprojected Cartesian gradients or vector norms under `max |Fα|`.
            let opt_proj_comp = step_gradients
                .get(k)
                .map(|sg| sg.max_projected_gradient * EV_PER_ANG_PER_HA_BOHR)
                .filter(|v| v.is_finite());
            let (forces, fmax) = if is_last {
                (final_forces.clone(), final_fmax)
            } else if let Some(step_grad) = step_gradients.get(k) {
                forces_from_gradient(original, config.task, &step_grad.gradient)
            } else {
                // Never fabricate forces from step displacement when measured gradients are absent.
                (Vec::new(), None)
            };
            frames.push(TrajectoryFrame {
                energy_ev: e_ev,
                delta_e_ev: e_ev - e0_ev,
                fmax_ev_a: fmax,
                fmax_comp_ev_a: opt_proj_comp,
                pressure_gpa: if is_last { final_pressure_gpa } else { None },
                stress_max_gpa: None,
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords,
                cell: original.cell,
                forces,
            });
        }
    } else {
        let e_ev = report.energy * HARTREE_TO_EV;
        let coords = if report.positions.len() == n_atoms {
            report.positions
        } else {
            positions
        };
        frames.push(TrajectoryFrame {
            energy_ev: e_ev,
            delta_e_ev: 0.0,
            fmax_ev_a: final_fmax,
            fmax_comp_ev_a: None,
            pressure_gpa: final_pressure_gpa,
            stress_max_gpa: None,
            temperature_k: None,
            time_fs: None,
            scan_value: None,
            scan_unit: None,
            point_converged: None,
            coords,
            cell: original.cell,
            forces: final_forces,
        });
    }

    let modes = if let Some(vibrations) = &report.computed.vibrations {
        vibrations
            .frequencies_cm1
            .iter()
            .copied()
            .enumerate()
            .map(|(i, freq_cm1)| {
                let start = i * n_atoms * 3;
                let displacements = report
                    .computed
                    .normal_modes
                    .get(start..start + n_atoms * 3)
                    .map_or_else(Vec::new, |mode| mode.as_chunks::<3>().0.to_vec());
                let ir_intensity_km_mol = vibrations
                    .ir_intensities_km_mol
                    .as_ref()
                    .and_then(|intensities| intensities.get(i).copied());
                VibrationalMode {
                    freq_cm1,
                    ir_intensity_km_mol,
                    displacements,
                }
            })
            .collect()
    } else if frequencies {
        return Err("Native engine returned no vibrational analysis.".into());
    } else {
        Vec::new()
    };
    let is_stationary = !frequencies || stationary_for_thermochemistry(final_fmax);
    let thermo = if is_stationary {
        report.computed.thermo.as_ref()
    } else {
        None
    };
    let active_frame = frames.len().saturating_sub(1);
    let level = if tight {
        reshiki_optimize::Level::Tight
    } else {
        reshiki_optimize::Level::Normal
    };
    Ok(ComputeResult {
        executed_backend: resolved_backend_tag,
        target_engine,
        task: config.task,
        fmax_target: level.criteria().max_gradient * EV_PER_ANG_PER_HA_BOHR,
        smax_target_gpa: None,
        fmax_is_component: frames.iter().any(|f| f.fmax_comp_ev_a.is_some()),
        converged: report.converged,
        frames,
        modes,
        zpe_ev: thermo.map(|t| t.zero_point_energy_hartree * HARTREE_TO_EV),
        enthalpy_correction_ev: thermo.map(|t| t.enthalpy_correction_hartree * HARTREE_TO_EV),
        gibbs_correction_ev: thermo.map(|t| t.gibbs_correction_hartree * HARTREE_TO_EV),
        active_frame,
        applied_frame: None,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn format_native_backend_tag(
    backend_tag: &str,
    resolved_dev: &str,
    family: BackendFamily,
    is_periodic: bool,
) -> String {
    if family == BackendFamily::Mlip {
        let short_model = backend_tag
            .split(" (")
            .next()
            .unwrap_or(backend_tag)
            .trim_start_matches("Native ");
        let pbc_suffix = if is_periodic { " · PBC" } else { "" };
        if resolved_dev.trim().is_empty() {
            format!("{short_model}{pbc_suffix}")
        } else {
            format!("{short_model} · {resolved_dev}{pbc_suffix}")
        }
    } else {
        backend_tag.to_owned()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native_job(
    original: &Structure,
    config: &ComputeConfig,
) -> Result<(reshiki_xtb_jobs::run::Job, String, String), String> {
    use reshiki_xtb_worker::protocol::{
        Conventions, Method, MlipDevice, MlipOpen, ScfSettings, ThermoRequest,
    };

    if original.cell.is_some()
        && !(config.family == BackendFamily::Mlip && config.mlip_model.supports_periodic())
    {
        return Err(
            "Periodic boundary conditions require a periodic MLIP (select Orb-v3 OMat).".into(),
        );
    }
    original.validate_elements()?;
    if original.atoms.is_empty() {
        return Err("Structure has no atoms.".into());
    }
    let (method, mlip, backend_tag, target_engine) = match config.family {
        BackendFamily::Mlip => {
            if !reshiki_xtb_worker::MLIP_INCLUDED {
                return Err("Native MLIP engine requires a build with --features xtb.".into());
            }
            let Some((path, entry)) = config.mlip_model.installed_checkpoint() else {
                return Err(format!(
                    "Download weights for {} in the Compute card.",
                    config.mlip_model.short_id()
                ));
            };
            let device = match config.device {
                Device::Auto => MlipDevice::Auto,
                Device::Metal | Device::Cuda => MlipDevice::Gpu,
                Device::Cpu => MlipDevice::Cpu,
            };
            let open = MlipOpen {
                weights_path: path.to_string_lossy().into_owned(),
                model_id: entry.id.to_owned(),
                model_name: entry.name.to_owned(),
                weights_sha256: Some(entry.sha256.to_owned()),
                device,
                low_memory: config.low_memory,
                electronic_properties: None,
                cell_ang: original.cell.map(|c| c.vectors),
            };
            (
                Method::Mlip,
                Some(open),
                format!("Native {} ({})", entry.short_label, config.device.label()),
                entry.name.to_owned(),
            )
        }
        BackendFamily::Xtb => {
            if !reshiki_xtb_worker::INCLUDED {
                return Err("Native xTB engine requires a build with --features xtb.".into());
            }
            let (m, lbl) = match config.xtb_method {
                XtbMethod::Gfn2Xtb => (Method::Gfn2, "GFN2-xTB"),
                XtbMethod::GfnFf => (Method::Gfnff, "GFN-FF"),
            };
            (m, None, format!("Native {lbl} (axtb)"), lbl.to_owned())
        }
        BackendFamily::ForceField => {
            return Err("Expected a native MLIP or xTB backend.".into());
        }
    };

    let numbers: Vec<u8> = original
        .atoms
        .iter()
        .map(|a| element_info(&a.element).0)
        .collect();
    let positions: Vec<[f64; 3]> = original.atoms.iter().map(|a| a.xyz).collect();
    let fixed: Vec<usize> = original
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();
    let charge = original.total_charge();
    let uhf = original.recommended_multiplicity().saturating_sub(1);
    // Tight relaxation respects frozen atoms. The full-molecule force check
    // after relaxation decides whether to show thermochemistry.
    let optimize = matches!(
        config.task,
        ComputeTask::GeometryOpt | ComputeTask::Frequencies
    );
    let tight = config.native_tight || config.task == ComputeTask::Frequencies;
    let frequencies = config.task == ComputeTask::Frequencies;
    let need_masses = frequencies || config.task == ComputeTask::MolecularDynamics;
    let (masses, isotope_labels) =
        if need_masses && let Some(frame) = original.to_qc_frame(charge, uhf + 1) {
            let masses = reshiki::science::isotope_masses(&frame);
            let labels = if masses.is_some() {
                numbers
                    .iter()
                    .zip(frame.isotopes)
                    .map(|(&z, mass)| u32::from(z) * 1000 + u32::from(mass))
                    .collect()
            } else {
                Vec::new()
            };
            (masses, labels)
        } else {
            (None, Vec::new())
        };
    let job = reshiki_xtb_jobs::run::Job {
        optimize,
        frequencies,
        masses,
        isotope_labels,
        numbers,
        positions,
        charge,
        uhf,
        method,
        conventions: Conventions::Axtb,
        scf: ScfSettings::default(),
        solvent: None,
        threads: config.threads,
        fixed,
        tight,
        topology: None,
        mlip,
        max_steps: Some(config.max_steps()),
        properties: Some(reshiki_xtb_jobs::run::Properties {
            gradient: true,
            bond_orders: false,
            orbitals: reshiki_xtb_worker::protocol::OrbitalOutput::None,
        }),
        thermo: ThermoRequest {
            temperature_k: frequencies.then(|| config.temp_k()),
            ..ThermoRequest::default()
        },
    };

    Ok((job, backend_tag, target_engine))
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

/// Run Local Preview on a working copy, using Wilson-B / SHAKE for frozen
/// coordinates and a backtracking line search for unconstrained relaxation.
#[cfg(test)]
pub(super) fn run_local_calculation(original: &Structure, config: &ComputeConfig) -> ComputeResult {
    run_local_calculation_cancellable(original, config, None)
        .expect("uncanceled non-MD local calculation should succeed")
}

/// Cancellable variant of [`run_local_calculation`] safe to run on a background thread.
pub(super) fn run_local_calculation_cancellable(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ComputeResult, String> {
    if config.task != ComputeTask::SinglePoint && has_frozen_internal(original) {
        if config.task != ComputeTask::GeometryOpt {
            return Err(CONSTRAINT_TASK_ERROR.into());
        }
        let local = ComputeConfig {
            family: BackendFamily::Mlip,
            mlip_model: MlipModel::LocalDemo,
            ..config.clone()
        };
        return run_constrained_opt_cancellable(
            original,
            &local,
            #[cfg(not(target_arch = "wasm32"))]
            &reshiki_xtb_worker::client::Cancel::default(),
            cancel.unwrap_or(&std::sync::atomic::AtomicBool::new(false)),
        );
    }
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
        fmax_ev_a: Some(fmax),
        fmax_comp_ev_a: None,
        pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
        stress_max_gpa: None,
        temperature_k: None,
        time_fs: None,
        scan_value: None,
        scan_unit: None,
        point_converged: None,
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
                fmax_ev_a: Some(fmax),
                fmax_comp_ev_a: None,
                pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
                stress_max_gpa: None,
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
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

/// Cooperatively chunked async variant for the browser (`wasm32`) that yields
/// to the event loop between pair-evaluation chunks and optimization steps so
/// the UI stays responsive and accepts cancellation.
#[cfg(target_arch = "wasm32")]
pub(super) async fn run_local_calculation_async(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ComputeResult, String> {
    // The synchronous constrained optimizer cannot yield between pair evaluations.
    if config.task != ComputeTask::SinglePoint && has_frozen_internal(original) {
        return Err(BROWSER_CONSTRAINT_ERROR.into());
    }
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
        fmax_ev_a: Some(fmax),
        fmax_comp_ev_a: None,
        pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
        stress_max_gpa: None,
        temperature_k: None,
        time_fs: None,
        scan_value: None,
        scan_unit: None,
        point_converged: None,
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
                fmax_ev_a: Some(fmax),
                fmax_comp_ev_a: None,
                pressure_gpa: local_pressure(&work, virial, is_slab, config.task),
                stress_max_gpa: None,
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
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

        let has_stress_series = self.result.task == ComputeTask::CellOpt
            && self
                .result
                .frames
                .iter()
                .any(|s| s.stress_max_gpa.is_some());
        let has_temp_series = self.result.task == ComputeTask::MolecularDynamics
            && self.result.frames.iter().any(|s| s.temperature_k.is_some());
        let sec_target = if has_stress_series {
            self.result.smax_target_gpa
        } else if matches!(
            self.result.task,
            ComputeTask::GeometryOpt | ComputeTask::CellOpt | ComputeTask::Frequencies
        ) {
            Some(self.result.force_target())
        } else {
            None
        };
        let secondary_val = |s: &TrajectoryFrame| -> Option<f64> {
            if has_stress_series {
                s.stress_max_gpa
            } else if has_temp_series {
                s.temperature_k
            } else {
                self.result.frame_criterion(s)
            }
        };
        let has_secondary = self
            .result
            .frames
            .iter()
            .any(|s| secondary_val(s).is_some());
        frame.fill_text(Text {
            content: "● ΔE (eV)".into(),
            position: Point::new(8.0, 4.0),
            color: teal,
            size: iced::Pixels(10.0),
            ..Text::default()
        });
        if has_secondary {
            let f_legend = if has_stress_series {
                match sec_target {
                    Some(t) => format!("● σmax (GPa, ≤ {t:.2})"),
                    None => "● σmax (GPa)".to_owned(),
                }
            } else if has_temp_series {
                "● T (K)".to_owned()
            } else if let Some(target) = sec_target {
                if self.result.uses_projected_force() {
                    format!("● max |Fα| (eV/Å, ≤ {target:.3})")
                } else {
                    format!("● Fmax (eV/Å, ≤ {target:.3})")
                }
            } else {
                "● Fmax (eV/Å)".to_owned()
            };
            frame.fill_text(Text {
                content: f_legend,
                position: Point::new(bounds.width - 8.0, 4.0),
                color: amber,
                size: iced::Pixels(10.0),
                align_x: iced::widget::text::Alignment::Right,
                ..Text::default()
            });
        }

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
        let e_span = (e_max - e_min).max(1e-4);
        let e_bot = e_max - e_span;
        let fmt_e = |v: f64| -> String {
            if e_span >= 0.05 {
                format!("{v:+.2}")
            } else if e_span >= 0.005 {
                format!("{v:+.3}")
            } else {
                format!("{v:+.4}")
            }
        };

        let sec_max = steps
            .iter()
            .filter_map(secondary_val)
            .fold(sec_target.unwrap_or(0.05) * 2.0, f64::max)
            .max(if has_temp_series { 50.0 } else { 0.1 });

        // Numeric Left Y-axis (ΔE eV) & Right Y-axis (Fmax / σmax / T)
        frame.fill_text(Text {
            content: fmt_e(e_max),
            position: Point::new(pad_l - 4.0, pad_t - 4.0),
            color: teal,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: fmt_e(e_bot),
            position: Point::new(pad_l - 4.0, pad_t + ph - 6.0),
            color: teal,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        if has_secondary {
            let (top_lbl, bot_lbl) = if has_temp_series {
                (format!("{sec_max:.0}"), "0".to_owned())
            } else {
                (format!("{sec_max:.2}"), "0.00".to_owned())
            };
            frame.fill_text(Text {
                content: top_lbl,
                position: Point::new(pad_l + pw + 4.0, pad_t - 4.0),
                color: amber,
                size: iced::Pixels(9.0),
                ..Text::default()
            });
            frame.fill_text(Text {
                content: bot_lbl,
                position: Point::new(pad_l + pw + 4.0, pad_t + ph - 6.0),
                color: amber,
                size: iced::Pixels(9.0),
                ..Text::default()
            });
        }

        // Unified Y-axis transforms: traces, markers, axis limits, and target threshold share one scale.
        let e_y = |val: f64| -> f32 {
            let norm = ((val - e_bot) / e_span).clamp(0.0, 1.0) as f32;
            pad_t + ph * (1.0 - norm)
        };
        let f_y = |val: f64| -> f32 {
            let norm = (val / sec_max).clamp(0.0, 1.0) as f32;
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

        // Use the same threshold for the dashed line and the legend.
        if has_secondary && let Some(target_val) = sec_target {
            let target_y = f_y(target_val);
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

            let measured_f: Vec<(usize, f64)> = steps
                .iter()
                .enumerate()
                .filter_map(|(i, s)| secondary_val(s).map(|v| (i, v)))
                .collect();
            if measured_f.len() >= 2 {
                let f_path = Path::new(|b| {
                    for (k, &(i, v)) in measured_f.iter().enumerate() {
                        let p = f_pt(i, v);
                        if k == 0 {
                            b.move_to(p);
                        } else {
                            b.line_to(p);
                        }
                    }
                });
                frame.stroke(&f_path, Stroke::default().with_width(1.7).with_color(amber));
            } else if let Some(&(i, v)) = measured_f.first() {
                frame.fill(&Path::circle(f_pt(i, v), 3.0), amber);
            }

            // Highlight unconverged PES scan points with hollow amber-ringed dots.
            for (i, s) in steps.iter().enumerate() {
                if s.scan_value.is_some() && s.point_converged == Some(false) {
                    let p = e_pt(i, s.delta_e_ev);
                    frame.fill(&Path::circle(p, 3.3), bg);
                    frame.stroke(
                        &Path::circle(p, 3.3),
                        Stroke::default().with_width(1.6).with_color(amber),
                    );
                }
            }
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
            if let Some(fv) = secondary_val(st) {
                frame.fill(&Path::circle(f_pt(active, fv), 3.2), amber);
            }
        }

        let scan_label = |frame: &TrajectoryFrame| {
            let v = frame.scan_value?;
            let unit = frame.scan_unit.as_deref()?;
            if unit == "°" {
                Some(format!("{v:.1}°"))
            } else {
                Some(format!("{v:.2} {unit}"))
            }
        };
        frame.fill_text(Text {
            content: steps
                .first()
                .and_then(scan_label)
                .unwrap_or_else(|| "Step 0".into()),
            position: Point::new(pad_l, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: steps
                .last()
                .and_then(scan_label)
                .unwrap_or_else(|| format!("Step {}", steps.len().saturating_sub(1))),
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
