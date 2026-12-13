//! Calculation settings, native engine dispatch, and trajectory results for Studio 3D.
mod chart;
mod constrained;
mod local;
mod worker;
pub(super) use chart::ConvergenceChart;
pub(super) use constrained::run_constrained_opt_cancellable;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use constrained::run_relax_after_edit as run_relax_after_edit_cancellable;
#[cfg(target_arch = "wasm32")]
pub(super) use constrained::run_relax_after_edit as run_relax_after_edit_wasm;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use constrained::run_relaxed_scan_cancellable;
#[cfg(test)]
pub(super) use local::run_local_calculation;
#[cfg(target_arch = "wasm32")]
pub(super) use local::run_local_calculation_async;
pub(super) use local::run_local_calculation_cancellable;
pub(super) use worker::mlip_protocol_preview;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use worker::{resolve_worker_exe, split_command_args, try_run_stdio_worker_cancellable};

use super::structure::{Lattice, Structure, element_info, len3, scale3, sub3};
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

    fn is_isotope_md(&self, structure: &Structure) -> bool {
        self.task == ComputeTask::MolecularDynamics
            && structure.atoms.iter().any(|atom| atom.isotope.is_some())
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
        if !force_local && self.is_isotope_md(structure) && self.worker_is_available() {
            return Some(WORKER_ISOTOPE_MD_ERROR);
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
const WORKER_ISOTOPE_MD_ERROR: &str = "External worker protocol v1 cannot send isotope masses for NVT MD. Use native MLIP or molecular xTB.";
#[cfg(target_arch = "wasm32")]
const BROWSER_CONSTRAINT_ERROR: &str = "Browser Local Preview cannot hold frozen internal coordinates. Use Force Field for molecules, Clean, or the desktop app.";

/// Three-dimensional pressure uses the whole cell volume. Local slab
/// relaxation instead measures the in-plane pressure per unit length.
#[derive(Debug, Clone, Copy)]
pub(super) enum Pressure {
    CellGpa(f64),
    InPlaneNPerM(f64),
}

/// Complete immutable snapshot of one optimization step (coordinates + cell + forces + scalars).
#[derive(Debug, Clone)]
pub(super) struct TrajectoryFrame {
    /// Physical energy (eV), when reported by the engine or input file.
    #[cfg_attr(not(test), allow(dead_code))]
    pub energy_ev: Option<f64>,
    /// Change in energy (eV) when this step and step zero both report energy.
    pub delta_e_ev: Option<f64>,
    /// Measured maximum atomic force norm `max_i ||F_i||` (eV/Å) on movable atoms (all atoms for full-molecule frequencies).
    pub fmax_ev_a: Option<f64>,
    /// Measured maximum Cartesian force component `max_{i,α} |F_{i,α}|` (eV/Å), matching `reshiki-optimize`.
    pub fmax_comp_ev_a: Option<f64>,
    pub pressure: Option<Pressure>,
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

impl TrajectoryFrame {
    /// RMS and maximum motion in Å. Remove rigid motion for molecules. In a
    /// crystal, compare to the starting sites carried with the current cell,
    /// so neither homogeneous strain nor the choice of image counts as motion.
    pub(super) fn displacements_from(&self, start: &Self) -> Option<(f64, f64)> {
        let (cell, initial) = match (self.cell, start.cell) {
            (Some(cell), Some(initial)) => (cell, initial),
            (None, None) => {
                let fit = reshiki::materials3d::kabsch_align(&self.coords, &start.coords)?;
                return Some((fit.rmsd_ang, fit.max_deviation_ang));
            }
            _ => return None,
        };
        if self.coords.is_empty() || self.coords.len() != start.coords.len() {
            return None;
        }
        let minimum_image = reshiki::materials3d::minimum_image_search(Some(cell.vectors));
        let mut sum_sq = 0.;
        let mut max = 0_f64;
        for (&now, &old) in self.coords.iter().zip(&start.coords) {
            let reference = if cell == initial {
                old
            } else {
                cell.cartesian(initial.fractional(old)?)
            };
            let d = len3(minimum_image(sub3(now, reference)));
            sum_sq += d * d;
            max = max.max(d);
        }
        Some(((sum_sq / self.coords.len() as f64).sqrt(), max))
    }

    pub(super) fn energy_change_label(&self, precision: usize) -> String {
        self.delta_e_ev
            .map_or_else(|| "—".into(), |v| format!("{v:+.precision$} eV"))
    }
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

const ANGSTROM_PER_BOHR: f64 = reshiki_optimize::ANGSTROM_PER_BOHR;
const HARTREE_TO_EV: f64 = 27.211_386_245_988;
pub(super) const EV_PER_ANG_PER_HA_BOHR: f64 = HARTREE_TO_EV / ANGSTROM_PER_BOHR;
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
            energy_ev: Some(e0),
            delta_e_ev: Some(0.0),
            fmax_ev_a: fmax0,
            fmax_comp_ev_a: None,
            pressure: None,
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
            energy_ev: Some(e_end),
            delta_e_ev: Some(e_end - e0),
            fmax_ev_a: fmax_end,
            fmax_comp_ev_a: None,
            pressure: None,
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
            energy_ev: Some(e_end),
            delta_e_ev: Some(0.0),
            fmax_ev_a: fmax_end,
            fmax_comp_ev_a: None,
            pressure: None,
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

pub(super) fn forcefield_request(
    original: &Structure,
    config: &ComputeConfig,
) -> reshiki_geometry::Request {
    let n_atoms = original.atoms.len();
    let field = match config.force_field {
        ForceFieldKind::Mmff94s => reshiki_geometry::ForceField::MMFF94s,
        ForceFieldKind::Uff => reshiki_geometry::ForceField::UFF,
    };
    let is_opt = config.task == ComputeTask::GeometryOpt;
    let mut atoms_in: Vec<reshiki_geometry::AtomInput> = original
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
        .map(|b| {
            let aromatic = b.order == 4;
            if aromatic {
                for idx in [b.a, b.b] {
                    if let Some(atom) = atoms_in.get_mut(idx) {
                        atom.aromatic = true;
                    }
                }
            }
            reshiki_geometry::BondInput {
                a: b.a,
                b: b.b,
                // The native geometry worker uses RDKit bond codes.
                order: match b.order {
                    4 => 12,
                    reshiki::bonds::DATIVE => 17,
                    6 => 4,
                    n => u32::from(n),
                },
                aromatic,
                stereo: 0,
                stereo_atoms: None,
            }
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
    let delta = final_f
        .delta_e_ev
        .ok_or("engine returned no energy change")?;
    if !delta.is_finite() {
        return Err("engine returned non-finite energy".into());
    }
    if delta > 1e-3 {
        return Err(format!("energy increased ({delta:+.3} eV)"));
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
    Ok((out, delta))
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
                    final_f.delta_e_ev.unwrap()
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
            final_f.delta_e_ev.unwrap()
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

/// Cell and MD engines retain raw forces for stress calculations. Match the
/// movable-site maximum reported by those engines in Studio's force arrows.
#[cfg(not(target_arch = "wasm32"))]
fn movable_forces(structure: &Structure, mut forces: Vec<[f64; 3]>) -> Vec<[f64; 3]> {
    for (atom, force) in structure.atoms.iter().zip(&mut forces) {
        if atom.frozen {
            *force = [0.0; 3];
        }
    }
    forces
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
                energy_ev: Some(f.energy_ev),
                delta_e_ev: Some(f.energy_ev - e0_ev),
                fmax_ev_a: Some(f.fmax_ev_per_ang),
                fmax_comp_ev_a: None,
                pressure: Some(Pressure::CellGpa(f.pressure_gpa)),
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
                forces: movable_forces(original, f.forces_ev_per_ang),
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
                energy_ev: Some(f.potential_ev),
                delta_e_ev: Some(f.potential_ev - e0_ev),
                fmax_ev_a: Some(f.fmax_ev_per_ang),
                fmax_comp_ev_a: None,
                pressure: f.pressure_gpa.map(Pressure::CellGpa),
                stress_max_gpa: None,
                temperature_k: Some(f.temperature_k),
                time_fs: Some(f.time_fs),
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords: f.positions_ang,
                cell: original.cell,
                forces: movable_forces(original, f.forces_ev_per_ang),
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
    let final_pressure = report
        .computed
        .stress_gpa
        .map(|s| -(s[0][0] + s[1][1] + s[2][2]) / 3.0)
        .filter(|p| p.is_finite())
        .map(Pressure::CellGpa);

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
                energy_ev: Some(e_ev),
                delta_e_ev: Some(e_ev - e0_ev),
                fmax_ev_a: fmax,
                fmax_comp_ev_a: opt_proj_comp,
                pressure: if is_last { final_pressure } else { None },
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
            energy_ev: Some(e_ev),
            delta_e_ev: Some(0.0),
            fmax_ev_a: final_fmax,
            fmax_comp_ev_a: None,
            pressure: final_pressure,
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
