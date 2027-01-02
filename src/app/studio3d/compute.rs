//! Calculation settings, native engine dispatch, and trajectory results for Studio 3D.
mod chart;
#[cfg(not(target_arch = "wasm32"))]
mod constrained;
mod local;
mod worker;
pub(super) use chart::ConvergenceChart;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use constrained::{
    run_conformer_search_cancellable, run_constrained_opt_cancellable, run_neb_cancellable,
    run_relax_after_edit, run_relaxed_scan_cancellable,
};
#[cfg(test)]
pub(super) use local::run_local_calculation;
#[cfg(any(target_arch = "wasm32", test))]
pub(super) use local::run_local_calculation_async;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use local::run_local_calculation_cancellable;
pub(super) use worker::mlip_protocol_preview;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use worker::{resolve_worker_exe, split_command_args, try_run_stdio_worker_cancellable};

use super::structure::{Lattice, Structure, element_info, len3, scale3, sub3};
/// Molecular inputs used by the native engine pickers and launch guards.
#[derive(Debug, Clone, Copy)]
pub(super) struct EngineInput {
    max_z: u8,
    pub(super) charge: i32,
    pub(super) electrons: i64,
    periodic: bool,
}

impl Structure {
    pub(super) fn engine_input(&self) -> EngineInput {
        let mut max_z = 0;
        let mut charge = 0;
        let mut nuclear_charge = 0_i64;
        for atom in &self.atoms {
            let z = super::structure::lookup_atomic_number(&atom.element).unwrap_or(0);
            max_z = max_z.max(z);
            charge += i32::from(atom.charge);
            nuclear_charge += i64::from(z);
        }
        EngineInput {
            max_z,
            charge,
            electrons: nuclear_charge - i64::from(charge),
            periodic: self.cell.is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendFamily {
    Mlip,
    ForceField,
    Xtb,
}

impl BackendFamily {
    pub(super) const ALL: [Self; 3] = [Self::Mlip, Self::ForceField, Self::Xtb];

    pub(super) fn unavailability(self, periodic: bool) -> Option<&'static str> {
        match self {
            Self::Xtb if periodic => Some(
                "Built-in xTB runs molecular systems — switch to ML Potential or Periodic DFT Input.",
            ),
            #[cfg(target_arch = "wasm32")]
            Self::ForceField => Some("MMFF94s and UFF run in the desktop app."),
            #[cfg(target_arch = "wasm32")]
            Self::Xtb => Some("xTB runs in the desktop app."),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Xtb if !reshiki_xtb_worker::INCLUDED => {
                Some("xTB engine not compiled in this build (build with --features xtb)")
            }
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Mlip => "ML Potential",
            Self::ForceField => "Force Field",
            Self::Xtb => "xTB",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MlipModel {
    OrbMolV2Fp16,
    OrbMolV2Fp32,
    OrbV3Omat,
    UmaS1p1,
    MaceMetal,
    PetOamL,
    MaceMp0b3,
    SevenNetOmpa,
    LocalDemo,
    CustomStdio,
}

const PRESET_WORKER: &str = "reshiki-mlip-worker";

impl MlipModel {
    pub(super) const MOLECULAR: [Self; 6] = [
        Self::OrbMolV2Fp16,
        Self::OrbMolV2Fp32,
        Self::OrbV3Omat,
        Self::UmaS1p1,
        Self::LocalDemo,
        Self::CustomStdio,
    ];

    pub(super) const PERIODIC: &'static [Self] = &[
        Self::OrbV3Omat,
        Self::UmaS1p1,
        #[cfg(all(
            target_os = "macos",
            target_arch = "aarch64",
            any(feature = "mlip", feature = "xtb")
        ))]
        Self::MaceMetal,
        Self::PetOamL,
        Self::MaceMp0b3,
        Self::SevenNetOmpa,
        Self::LocalDemo,
        Self::CustomStdio,
    ];

    pub(super) fn options_for(periodic: bool) -> &'static [Self] {
        if periodic {
            Self::PERIODIC
        } else {
            &Self::MOLECULAR
        }
    }

    pub(super) fn supports_periodic(self) -> bool {
        !matches!(self, Self::OrbMolV2Fp16 | Self::OrbMolV2Fp32)
    }

    pub(super) fn catalog_id(self) -> Option<&'static str> {
        match self {
            Self::OrbMolV2Fp16 | Self::OrbMolV2Fp32 | Self::OrbV3Omat => Some(self.short_id()),
            _ => None,
        }
    }

    pub(super) fn is_native_mlip(self) -> bool {
        self.is_direct_mlip() || self.catalog_id().is_some()
    }

    /// Periodic models evaluated through FixedModel, outside the Orb worker protocol.
    fn is_direct_mlip(self) -> bool {
        matches!(self, Self::MaceMetal | Self::PetOamL)
    }

    pub(super) fn is_external_worker(self) -> bool {
        !self.is_native_mlip() && self != Self::LocalDemo
    }

    fn preset_command(self) -> String {
        format!("{PRESET_WORKER} --model {} --jsonl", self.short_id())
    }

    pub(super) const WEIGHTS_REQUIRED: &str =
        "Model weights required. Open the model list to download them.";

    pub(super) const UNSUPPORTED_OG: &str =
        "Native Orb models support atomic numbers 1–117. Og (118) is unsupported.";

    pub(super) const PET_SETUP_REQUIRED: &str =
        "PET-OAM-L requires a native build and a supported device.";

    pub(super) const PET_OVERRIDE_INVALID: &str = "RESHIKI_PET_MODEL does not point to a file. Correct the path or unset it and restart ReShiki to download PET-OAM-L.";

    pub(super) const PET_DISABLED: &str =
        "PET-OAM-L is disabled in Studio. Enable it in the model picker or choose another model.";

    #[cfg(not(target_arch = "wasm32"))]
    fn pet_checkpoint_unavailability() -> Option<&'static str> {
        // A GPU preference from another model must not prevent selecting PET on a CPU-only host.
        if reshiki_xtb_jobs::periodic::PetConfig::from_env(Some(false)).is_ok() {
            return None;
        }
        if !cfg!(any(feature = "mlip", feature = "xtb")) {
            return Some(Self::PET_SETUP_REQUIRED);
        }
        // Downloads always use the standard model directory. A custom path would mask the file.
        if reshiki::mlip_download::pet_override().is_some() {
            return Some(Self::PET_OVERRIDE_INVALID);
        }
        Some(Self::WEIGHTS_REQUIRED)
    }

    /// Match the inputs sent to the native worker, independent of installed weights.
    pub(super) fn input_unavailability(self, input: EngineInput) -> Option<&'static str> {
        if self.is_direct_mlip() {
            if !input.periodic {
                return Some("This potential requires a periodic cell.");
            }
            return (input.charge != 0).then_some("This potential requires a neutral cell.");
        }
        if self.catalog_id().is_none() || cfg!(target_arch = "wasm32") {
            return None;
        }
        // Studio validates symbols against the 118-element table. Orb stops at 117.
        if input.max_z > 117 {
            return Some(Self::UNSUPPORTED_OG);
        }
        if self == Self::OrbV3Omat && input.charge != 0 {
            return Some(if input.periodic {
                "OMat requires a neutral cell. Choose a charge-aware periodic worker."
            } else {
                "OMat requires a neutral structure. Choose a charge-aware model such as OrbMol-v2."
            });
        }
        None
    }

    fn unavailability(self, periodic: bool, worker_ready: bool) -> Option<&'static str> {
        if self == Self::LocalDemo {
            return None;
        }
        if cfg!(target_arch = "wasm32") {
            return Some(BROWSER_MLIP_ERROR);
        }
        if periodic && !self.supports_periodic() {
            return Some(
                "OrbMol-v2 is molecular — switch to Orb-v3 OMat for periodic crystals & slabs.",
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self == Self::PetOamL {
            if !periodic {
                return Some("PET-OAM-L requires a periodic cell.");
            }
            return Self::pet_checkpoint_unavailability();
        }
        if self == Self::MaceMetal {
            if !periodic || !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                return Some("MACE Metal requires a periodic cell on Apple silicon.");
            }
            if !cfg!(any(feature = "mlip", feature = "xtb")) {
                return Some("MACE Metal requires a build with mlip or xtb enabled.");
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                if !reshiki_mlip::mace_model_dir()
                    .is_some_and(|d| d.join("manifest.toml").is_file())
                {
                    return Some(
                        "Install the converted MACE-MP-0b3 medium weights. See the MACE Metal setup guide.",
                    );
                }
            }
            return None;
        }
        if self.is_external_worker() {
            return (!worker_ready)
                .then_some("External worker executable not found or not runnable.");
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !reshiki_xtb_worker::MLIP_INCLUDED {
                return Some(
                    "Native MLIP engine requires a desktop build with --features mlip or xtb.",
                );
            }
            if self.installed_checkpoint().is_none() {
                return Some(Self::WEIGHTS_REQUIRED);
            }
        }
        None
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
        Self::options_for(periodic)
            .iter()
            .copied()
            .find(|m| m.installed_checkpoint().is_some())
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::OrbMolV2Fp16 => "OrbMol-v2 (FP16 · molecules)",
            Self::OrbMolV2Fp32 => "OrbMol-v2 (FP32 · molecules)",
            Self::OrbV3Omat => "Orb-v3 OMat · clusters & PBC",
            Self::UmaS1p1 => "UMA-S-1p1 (external worker)",
            Self::MaceMetal => "MACE-MP-0b3 (native Metal)",
            Self::PetOamL => "PET-OAM-L (Rust)",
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
            Self::MaceMetal => "mace-mp-0b3-metal",
            Self::PetOamL => "pet-oam-l",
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
    GXtb,
}

impl XtbMethod {
    pub(super) const ALL: [Self; 3] = [Self::Gfn2Xtb, Self::GfnFf, Self::GXtb];

    // Match the element ranges of the parameter sets in axtb.
    pub(super) fn input_unavailability(self, input: EngineInput) -> Option<&'static str> {
        match self {
            Self::Gfn2Xtb if input.max_z > 86 => {
                Some("GFN2-xTB supports elements only up to Rn (86).")
            }
            Self::GXtb if input.max_z > 103 => Some("g-xTB supports elements only up to Lr (103)."),
            Self::GfnFf if input.max_z > 103 => {
                Some("GFN-FF supports elements only up to Lr (103).")
            }
            Self::GfnFf if input.electrons % 2 != 0 => {
                Some("GFN-FF requires an even electron count.")
            }
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Gfn2Xtb => "GFN2-xTB",
            Self::GfnFf => "GFN-FF",
            Self::GXtb => "g-xTB",
        }
    }
}

/// Serializable Compute method identity for `.rsk3d` files, separate from
/// `InputConfig::method` (the quantum-chemistry input generator).
/// Stores only the engine/method choice — never worker commands, devices or paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SavedComputeMethod {
    Mlip(MlipModel),
    ForceField(ForceFieldKind),
    Polymer,
    Xtb(XtbMethod),
    /// A method identifier written by another build/version that this build does not recognize.
    Unknown(String),
}

impl SavedComputeMethod {
    pub(super) fn as_id(&self) -> &str {
        match self {
            Self::Mlip(model) => model.short_id(),
            Self::Polymer => "polymer-ff",
            Self::ForceField(ForceFieldKind::Mmff94s) => "mmff94s",
            Self::ForceField(ForceFieldKind::Uff) => "uff",
            Self::Xtb(XtbMethod::Gfn2Xtb) => "gfn2-xtb",
            Self::Xtb(XtbMethod::GfnFf) => "gfn-ff",
            Self::Xtb(XtbMethod::GXtb) => "g-xtb",
            Self::Unknown(id) => id.as_str(),
        }
    }

    pub(super) fn from_id(id: &str) -> Self {
        match id {
            "orbmol-v2-fp16" => Self::Mlip(MlipModel::OrbMolV2Fp16),
            "orbmol-v2" => Self::Mlip(MlipModel::OrbMolV2Fp32),
            "orb-v3-conservative-20-omat" => Self::Mlip(MlipModel::OrbV3Omat),
            "uma-s-1p1" => Self::Mlip(MlipModel::UmaS1p1),
            "mace-mp-0b3-metal" => Self::Mlip(MlipModel::MaceMetal),
            "pet-oam-l" => Self::Mlip(MlipModel::PetOamL),
            "mace-mp-0b3" => Self::Mlip(MlipModel::MaceMp0b3),
            "sevennet-mf-ompa" => Self::Mlip(MlipModel::SevenNetOmpa),
            "local-preview-lj" => Self::Mlip(MlipModel::LocalDemo),
            "custom-jsonl-stdio" => Self::Mlip(MlipModel::CustomStdio),
            "polymer-ff" => Self::Polymer,
            "mmff94s" => Self::ForceField(ForceFieldKind::Mmff94s),
            "uff" => Self::ForceField(ForceFieldKind::Uff),
            "gfn2-xtb" => Self::Xtb(XtbMethod::Gfn2Xtb),
            "gfn-ff" => Self::Xtb(XtbMethod::GfnFf),
            "g-xtb" => Self::Xtb(XtbMethod::GXtb),
            other => Self::Unknown(other.to_owned()),
        }
    }
}

impl serde::Serialize for SavedComputeMethod {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_id())
    }
}

impl<'de> serde::Deserialize<'de> for SavedComputeMethod {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Ok(Self::from_id(&id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ComputeTask {
    SinglePoint,
    GeometryOpt,
    CellOpt,
    MolecularDynamics,
    Frequencies,
    Conformers,
    Neb,
}

impl ComputeTask {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::SinglePoint => "Single point",
            Self::GeometryOpt => "Optimize atoms",
            Self::CellOpt => "Cell + ions",
            Self::MolecularDynamics => "MD (NVT)",
            Self::Frequencies => "Freq / IR",
            Self::Conformers => "Conformers",
            Self::Neb => "NEB / TS",
        }
    }

    pub(super) fn protocol_name(self) -> &'static str {
        match self {
            Self::SinglePoint => "single_point",
            Self::GeometryOpt => "opt",
            Self::CellOpt => "cell_opt",
            Self::MolecularDynamics => "md_nvt",
            Self::Frequencies => "frequencies",
            Self::Conformers => "conformers",
            Self::Neb => "neb",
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
    pub polymer_ff: bool,
    pub xtb_method: XtbMethod,
    pub task: ComputeTask,
    pub device: Device,
    pub native_device: crate::appearance::MlipDevicePref,
    /// Native MLIP / xTB optimizer preset (`false` = Level::Normal 0.023 eV/Å, `true` = Level::Tight 0.0008 eV/Å).
    pub native_tight: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub low_memory: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub threads: u32,
    pub fmax_input: String,
    pub steps_input: String,
    pub md_steps_input: Option<String>,
    pub temp_k_input: String,
    pub md_schedule_input: String,
    pub md_timestep_input: String,
    pub worker_cmd: String,
    /// A command belongs to one worker. Keep overrides when changing models or cells.
    pub(super) worker_commands: std::collections::HashMap<MlipModel, String>,
    pub worker_status: String,
    pub show_protocol: bool,
    pub show_force_vectors: bool,
    /// Preserves a saved molecular-only MLIP choice on a periodic document across sync/Undo.
    pub(super) saved_periodic_mlip: Option<MlipModel>,
    /// Unrecognized saved Compute method from another build/version.
    /// Cleared as soon as the user explicitly chooses a method.
    pub unavailable_saved_method: Option<String>,
    /// True when an older `.rsk3d` document had no saved Compute method.
    /// Cleared as soon as the user explicitly chooses a method.
    pub legacy_method_unset: bool,
}

impl Default for ComputeConfig {
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let (molecular_mlip_model, periodic_mlip_model) = (
            MlipModel::preferred_installed_native_for(false).unwrap_or(MlipModel::LocalDemo),
            MlipModel::preferred_installed_native_for(true).unwrap_or(MlipModel::LocalDemo),
        );
        #[cfg(target_arch = "wasm32")]
        let (molecular_mlip_model, periodic_mlip_model) =
            (MlipModel::LocalDemo, MlipModel::LocalDemo);
        let mlip_model = molecular_mlip_model;
        Self {
            family: BackendFamily::Mlip,
            mlip_model,
            molecular_mlip_model,
            periodic_mlip_model,
            force_field: ForceFieldKind::Mmff94s,
            polymer_ff: false,
            xtb_method: XtbMethod::Gfn2Xtb,
            task: ComputeTask::GeometryOpt,
            device: Device::Auto,
            native_device: crate::appearance::MlipDevicePref::Auto,
            native_tight: false,
            #[cfg(not(target_arch = "wasm32"))]
            low_memory: false,
            #[cfg(not(target_arch = "wasm32"))]
            threads: reshiki_xtb_jobs::threads(0),
            fmax_input: "0.05".into(),
            steps_input: "40".into(),
            md_steps_input: None,
            temp_k_input: "300".into(),
            md_schedule_input: String::new(),
            md_timestep_input: "1".into(),
            worker_cmd: String::new(),
            worker_commands: Default::default(),
            worker_status: String::new(),
            show_protocol: false,
            show_force_vectors: false,
            saved_periodic_mlip: None,
            unavailable_saved_method: None,
            legacy_method_unset: false,
        }
    }
}

impl ComputeConfig {
    pub(super) fn saved_method(&self) -> SavedComputeMethod {
        if let Some(id) = &self.unavailable_saved_method {
            return SavedComputeMethod::Unknown(id.clone());
        }
        match self.family {
            BackendFamily::Mlip => SavedComputeMethod::Mlip(self.mlip_model),
            BackendFamily::ForceField if self.polymer_ff => SavedComputeMethod::Polymer,
            BackendFamily::ForceField => SavedComputeMethod::ForceField(self.force_field),
            BackendFamily::Xtb => SavedComputeMethod::Xtb(self.xtb_method),
        }
    }

    pub(super) fn apply_saved_method(&mut self, method: SavedComputeMethod, periodic: bool) {
        self.clear_saved_method_notices();
        self.saved_periodic_mlip = None;
        self.worker_status.clear();
        match method {
            SavedComputeMethod::Mlip(model) => {
                self.family = BackendFamily::Mlip;
                self.set_mlip_model_for(model, periodic);
                self.saved_periodic_mlip =
                    (periodic && !model.supports_periodic()).then_some(model);
            }
            SavedComputeMethod::Polymer => {
                self.family = BackendFamily::ForceField;
                self.polymer_ff = true;
            }
            SavedComputeMethod::ForceField(ff) => {
                self.family = BackendFamily::ForceField;
                self.polymer_ff = false;
                self.force_field = ff;
            }
            SavedComputeMethod::Xtb(xtb) => {
                self.family = BackendFamily::Xtb;
                self.xtb_method = xtb;
            }
            SavedComputeMethod::Unknown(id) => {
                self.unavailable_saved_method = Some(id);
            }
        }
    }

    pub(super) fn clear_saved_method_notices(&mut self) {
        self.unavailable_saved_method = None;
        self.legacy_method_unset = false;
    }

    pub(super) fn set_mlip_model_for(&mut self, model: MlipModel, periodic: bool) {
        if self.mlip_model != model {
            if self.mlip_model.is_external_worker() {
                self.worker_commands
                    .insert(self.mlip_model, std::mem::take(&mut self.worker_cmd));
            }
            self.worker_cmd = self.worker_commands.remove(&model).unwrap_or_else(|| {
                if model.is_external_worker() && model != MlipModel::CustomStdio {
                    model.preset_command()
                } else {
                    String::new()
                }
            });
            self.worker_status.clear();
            self.mlip_model = model;
        }
        if periodic {
            if model.supports_periodic() {
                self.periodic_mlip_model = model;
                self.saved_periodic_mlip = None;
            }
        } else {
            self.molecular_mlip_model = model;
        }
    }

    pub(super) fn sync_for_structure(&mut self, structure: &Structure) {
        let periodic = structure.cell.is_some();
        let target = if periodic {
            if let Some(saved) = self.saved_periodic_mlip {
                saved
            } else if self.periodic_mlip_model.supports_periodic() {
                self.periodic_mlip_model
            } else {
                MlipModel::LocalDemo
            }
        } else {
            self.molecular_mlip_model
        };
        self.set_mlip_model_for(target, periodic);
    }

    pub(super) fn disabled_model(&self, pet_disabled: bool) -> Option<&'static str> {
        (pet_disabled
            && self.family == BackendFamily::Mlip
            && self.mlip_model == MlipModel::PetOamL)
            .then_some(MlipModel::PET_DISABLED)
    }

    fn clean_base(&self) -> Self {
        let mut base = self.clone();
        base.clear_saved_method_notices();
        base.saved_periodic_mlip = None;
        base
    }

    /// Free cleanup can use a selected direct potential before the worker fallbacks.
    #[cfg(not(target_arch = "wasm32"))]
    fn native_clean_engines(&self, structure: &Structure) -> Vec<Self> {
        let mut engines = self.worker_clean_engines(structure);
        if structure.cell.is_some()
            && self.family == BackendFamily::Mlip
            && self.mlip_model.is_direct_mlip()
        {
            // Clean always optimizes atoms at fixed lattice, regardless of the task picker.
            let selected = Self {
                task: ComputeTask::GeometryOpt,
                ..self.clone()
            };
            if selected
                .unavailability_for_structure(structure, false)
                .is_none()
            {
                engines.insert(0, selected);
            }
        }
        engines
    }

    /// Worker-backed fallbacks shared with constrained cleanup, which cannot use direct MLIPs.
    #[cfg(not(target_arch = "wasm32"))]
    fn worker_clean_engines(&self, structure: &Structure) -> Vec<Self> {
        let periodic = structure.cell.is_some();
        let preferred = if periodic {
            self.periodic_mlip_model
        } else {
            self.molecular_mlip_model
        };
        let input = structure.engine_input();
        let model = std::iter::once(preferred)
            .chain(MlipModel::options_for(periodic).iter().copied())
            .find(|model| {
                model.catalog_id().is_some()
                    && model.input_unavailability(input).is_none()
                    && model.unavailability(periodic, false).is_none()
            });
        let base = self.clean_base();
        let mut engines = Vec::new();
        if let Some(mlip_model) = model {
            engines.push(ComputeConfig {
                family: BackendFamily::Mlip,
                mlip_model,
                task: ComputeTask::GeometryOpt,
                ..base.clone()
            });
        }
        if !periodic && reshiki_xtb_worker::INCLUDED {
            engines.extend(
                // The more expensive g-xTB method is opt-in under Compute.
                [XtbMethod::Gfn2Xtb, XtbMethod::GfnFf]
                    .into_iter()
                    .filter(|method| method.input_unavailability(input).is_none())
                    .map(|xtb_method| ComputeConfig {
                        family: BackendFamily::Xtb,
                        xtb_method,
                        task: ComputeTask::GeometryOpt,
                        ..base.clone()
                    }),
            );
        }
        engines
    }

    fn direct_periodic_engine(&self, periodic: bool) -> bool {
        periodic
            && ((self.family == BackendFamily::ForceField && self.polymer_ff)
                || (self.family == BackendFamily::Mlip && self.mlip_model.is_direct_mlip()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn pet_config(&self) -> Result<reshiki_xtb_jobs::periodic::PetConfig, String> {
        use crate::appearance::MlipDevicePref;
        reshiki_xtb_jobs::periodic::PetConfig::from_env(match self.native_device {
            MlipDevicePref::Auto => None,
            MlipDevicePref::Gpu => Some(true),
            MlipDevicePref::Cpu => Some(false),
        })
    }

    pub(super) fn launch_error(&self, reason: &'static str) -> String {
        #[cfg(not(target_arch = "wasm32"))]
        if reason == MlipModel::PET_SETUP_REQUIRED
            && let Err(error) = self.pet_config()
        {
            return error;
        }
        reason.to_owned()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn native_engine_ready(&self, is_periodic: bool) -> bool {
        if self.unavailable_saved_method.is_some() {
            return false;
        }
        match self.family {
            BackendFamily::ForceField => is_periodic == self.polymer_ff,
            BackendFamily::Mlip if self.mlip_model.is_direct_mlip() => {
                self.engine_unavailability(is_periodic).is_none()
            }
            BackendFamily::Xtb => !is_periodic && reshiki_xtb_worker::INCLUDED,
            BackendFamily::Mlip => {
                (!is_periodic || self.mlip_model.supports_periodic())
                    && reshiki_xtb_worker::MLIP_INCLUDED
                    && self.mlip_model.installed_checkpoint().is_some()
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn native_engine_ready(&self, _: bool) -> bool {
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn native_engine_status(&self, is_periodic: bool) -> Option<String> {
        if self.unavailable_saved_method.is_some() {
            return None;
        }
        if self.direct_periodic_engine(is_periodic) {
            return Some(match self.family {
                BackendFamily::ForceField => {
                    "Experimental fixed bonds · explicit H · use 0.5 fs for MD.".into()
                }
                _ if self.mlip_model == MlipModel::PetOamL => format!(
                    "PET-OAM-L · {} · spin-independent",
                    self.pet_config().ok()?.backend()
                ),
                _ => "MACE-MP-0b3 medium · Metal FP32 · spin-independent".into(),
            });
        }
        match self.family {
            BackendFamily::ForceField => {
                Some(format!("Built-in {} (COSMolKit)", self.force_field.label()))
            }
            BackendFamily::Xtb => Some(format!(
                "Built-in {} (native axtb)",
                self.xtb_method.label()
            )),
            BackendFamily::Mlip if self.mlip_model.catalog_id().is_some() => {
                let domain = if is_periodic { "PBC" } else { "molecular" };
                Some(format!(
                    "Installed locally · native {} ({domain})",
                    self.mlip_model.short_id()
                ))
            }
            BackendFamily::Mlip => None,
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

    pub(super) fn step_count_input(&self) -> &str {
        if self.task != ComputeTask::MolecularDynamics {
            return &self.steps_input;
        }
        let external = self.family == BackendFamily::Mlip && !self.mlip_model.is_native_mlip();
        self.md_steps_input
            .as_deref()
            .unwrap_or(if external { "100" } else { "1000" })
    }

    pub(super) fn set_step_count(&mut self, value: String) {
        if self.task == ComputeTask::MolecularDynamics {
            self.md_steps_input = Some(value);
        } else {
            self.steps_input = value;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn md_temperature(&self) -> Result<reshiki_xtb_jobs::periodic::MdTemperature, &'static str> {
        if !self.md_schedule_input.trim().is_empty() {
            return self.md_schedule_input.parse();
        }
        self.temp_k_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|t| t.is_finite() && *t > 0.)
            .map(reshiki_xtb_jobs::periodic::MdTemperature::constant)
            .ok_or("Enter a positive temperature in kelvin.")
    }

    pub(super) fn md_timestep_fs(&self) -> Result<f64, &'static str> {
        self.md_timestep_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|t| t.is_finite() && *t > 0.)
            .ok_or("Enter a positive time step in femtoseconds.")
    }

    pub(super) fn custom_md_protocol(&self) -> bool {
        self.task == ComputeTask::MolecularDynamics
            && (!self.md_schedule_input.trim().is_empty() || self.md_timestep_fs() != Ok(1.))
    }

    pub(super) fn max_steps(&self) -> usize {
        let limit = if self.task == ComputeTask::MolecularDynamics {
            #[cfg(not(target_arch = "wasm32"))]
            if !self.md_schedule_input.trim().is_empty()
                && let Ok(profile) = self.md_temperature()
                && let Some(end) = profile.scheduled_steps()
            {
                return end;
            }
            1_000_000
        } else {
            300
        };
        self.step_count_input()
            .trim()
            .parse::<usize>()
            .ok()
            .unwrap_or(40)
            .clamp(1, limit)
    }

    /// Reserve a slot for step zero and keep the last step even off-stride.
    pub(super) fn md_save_every(&self, atoms: usize) -> usize {
        use reshiki::qcdata::{MAX_FRAMES, MAX_TRAJECTORY_ATOMS};
        let capacity = MAX_FRAMES.min(MAX_TRAJECTORY_ATOMS / atoms.max(1));
        self.max_steps().div_ceil(capacity - 1)
    }

    pub(super) fn temp_k(&self) -> f64 {
        self.temp_k_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(300.0)
    }

    /// Model setup only. The selected task has additional restrictions.
    pub(super) fn mlip_model_options(
        &self,
        periodic: bool,
    ) -> impl Iterator<Item = (MlipModel, Option<&'static str>)> + '_ {
        let preset_ready = worker_command_available(PRESET_WORKER);
        MlipModel::options_for(periodic)
            .iter()
            .copied()
            .map(move |model| {
                let command = if model == self.mlip_model {
                    Some(&self.worker_cmd)
                } else {
                    self.worker_commands.get(&model)
                };
                let ready = match command {
                    Some(cmd) if model.is_external_worker() && cmd != &model.preset_command() => {
                        worker_command_available(cmd)
                    }
                    _ => model != MlipModel::CustomStdio && preset_ready,
                };
                (model, model.unavailability(periodic, ready))
            })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn scan_unavailability(&self, input: EngineInput) -> Option<&'static str> {
        if self.unavailable_saved_method.is_some() {
            return Some(UNAVAILABLE_SAVED_METHOD_ERROR);
        }
        if self.family == BackendFamily::Mlip && self.mlip_model.is_external_worker() {
            return Some("Relaxed scans need a built-in engine or Local Preview.");
        }
        if self.direct_periodic_engine(input.periodic) {
            return Some("This periodic potential does not support relaxed scans.");
        }
        // A scan is a series of constrained optimizations, independent of the task picker.
        self.input_unavailability(input)
            .or_else(|| self.engine_unavailability(input.periodic))
    }

    fn input_unavailability(&self, input: EngineInput) -> Option<&'static str> {
        match self.family {
            BackendFamily::Mlip => self.mlip_model.input_unavailability(input),
            BackendFamily::Xtb => self.xtb_method.input_unavailability(input),
            _ => None,
        }
    }

    pub(super) fn worker_is_available(&self) -> bool {
        self.unavailable_saved_method.is_none()
            && self.family == BackendFamily::Mlip
            && self.mlip_model.is_external_worker()
            && worker_command_available(&self.worker_cmd)
    }

    fn is_isotope_md(&self, structure: &Structure) -> bool {
        self.task == ComputeTask::MolecularDynamics
            && structure.atoms.iter().any(|atom| atom.isotope.is_some())
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) fn browser_unavailability(
        &self,
        structure: &Structure,
        force_local: bool,
    ) -> Option<&'static str> {
        if self.unavailable_saved_method.is_some() {
            return Some(UNAVAILABLE_SAVED_METHOD_ERROR);
        }
        if self.task != ComputeTask::SinglePoint && has_frozen_internal(structure) {
            return Some(BROWSER_CONSTRAINT_ERROR);
        }
        if matches!(self.task, ComputeTask::Conformers | ComputeTask::Neb) {
            return Some("Conformer search and CI-NEB run in the desktop app.");
        }
        match self.family {
            BackendFamily::Mlip if !force_local && self.mlip_model != MlipModel::LocalDemo => {
                Some(BROWSER_MLIP_ERROR)
            }
            BackendFamily::ForceField if !force_local => {
                Some("MMFF94s and UFF run in the desktop app.")
            }
            BackendFamily::Xtb if !force_local => Some("xTB runs in the desktop app."),
            _ => None,
        }
    }

    pub(super) fn unavailability_for_structure(
        &self,
        structure: &Structure,
        force_local: bool,
    ) -> Option<&'static str> {
        self.unavailability_for_input(structure, force_local, structure.engine_input())
    }

    pub(super) fn unavailability_for_input(
        &self,
        structure: &Structure,
        force_local: bool,
        input: EngineInput,
    ) -> Option<&'static str> {
        if structure.atoms.is_empty() {
            return Some("Add atoms or load a structure to run a calculation.");
        }
        if self.unavailable_saved_method.is_some() {
            return Some(UNAVAILABLE_SAVED_METHOD_ERROR);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(reason) = self.browser_unavailability(structure, force_local) {
            return Some(reason);
        }
        let external = !force_local
            && self.family == BackendFamily::Mlip
            && self.mlip_model.is_external_worker();
        let periodic = structure.cell.is_some();
        if has_frozen_internal(structure) && self.task != ComputeTask::SinglePoint {
            if self.direct_periodic_engine(periodic) {
                return Some(
                    "This potential can freeze atoms but cannot hold internal coordinates.",
                );
            }
            if self.task != ComputeTask::GeometryOpt {
                return Some(CONSTRAINT_TASK_ERROR);
            }
            if external {
                return Some(WORKER_CONSTRAINT_ERROR);
            }
        }
        if external && self.is_isotope_md(structure) {
            return Some(WORKER_ISOTOPE_MD_ERROR);
        }
        if !force_local && let Some(reason) = self.input_unavailability(input) {
            return Some(reason);
        }
        self.unavailability_reason(periodic, force_local)
    }

    pub(super) fn unavailability_reason(
        &self,
        is_periodic: bool,
        force_local: bool,
    ) -> Option<&'static str> {
        if self.unavailable_saved_method.is_some() {
            return Some(UNAVAILABLE_SAVED_METHOD_ERROR);
        }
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
                "Freq / IR requires a molecule and native OrbMol-v2, GFN2-xTB, GFN-FF or g-xTB.",
            );
        }
        if self.task == ComputeTask::CellOpt && !is_periodic {
            return Some("Cell + ion relaxation requires an active periodic unit cell.");
        }
        if self.direct_periodic_engine(is_periodic) {
            if force_local || cfg!(target_arch = "wasm32") {
                return Some("This periodic potential requires the desktop app.");
            }
            if let Some(reason) = self.direct_task_unavailability() {
                return Some(reason);
            }
            if self.family == BackendFamily::Mlip
                && self.mlip_model == MlipModel::MaceMetal
                && !matches!(self.device, Device::Metal | Device::Auto)
            {
                return Some("Choose Metal or Auto for MACE-MP-0b3.");
            }
        }
        if self.task == ComputeTask::Conformers && is_periodic {
            return Some("Conformer search is for isolated molecules — switch off Periodic mode.");
        }
        if !force_local {
            if self.family == BackendFamily::Mlip
                && self.mlip_model.is_external_worker()
                && matches!(self.task, ComputeTask::Conformers | ComputeTask::Neb)
            {
                return Some(WORKER_ENSEMBLE_ERROR);
            }
            if let Some(reason) = self.engine_unavailability(is_periodic) {
                return Some(reason);
            }
        }
        if self.task == ComputeTask::MolecularDynamics
            && (force_local
                || (!is_periodic && self.family == BackendFamily::ForceField)
                || (self.family == BackendFamily::Mlip && self.mlip_model == MlipModel::LocalDemo))
        {
            return Some(if force_local {
                "NVT MD requires a native MLIP/xTB engine or external worker (not available in Local preview)."
            } else if self.family == BackendFamily::ForceField {
                "NVT MD requires native MLIP, xTB, or an external worker — switch from Force Field."
            } else {
                "NVT MD requires native MLIP/xTB weights or an external worker."
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.task == ComputeTask::MolecularDynamics {
            let native_md_ready = self.native_engine_ready(is_periodic);
            let temperature = match self.md_temperature() {
                Ok(profile) => profile,
                Err(reason) => return Some(reason),
            };
            let dt = match self.md_timestep_fs() {
                Ok(dt) => dt,
                Err(reason) => return Some(reason),
            };
            if !native_md_ready && (temperature.scheduled_steps().is_some() || dt != 1.) {
                return Some("External MD needs a blank schedule and a 1 fs time step.");
            }
            let steps = temperature
                .scheduled_steps()
                .or_else(|| self.step_count_input().trim().parse().ok());
            let limit = if native_md_ready { 1_000_000 } else { 300 };
            if !steps.is_some_and(|s| (1..=limit).contains(&s)) {
                return Some(if native_md_ready {
                    "Enter 1 to 1,000,000 MD steps."
                } else {
                    "Enter 1 to 300 steps for external MD workers."
                });
            }
        }
        None
    }

    fn direct_task_unavailability(&self) -> Option<&'static str> {
        match self.task {
            ComputeTask::SinglePoint | ComputeTask::MolecularDynamics => None,
            _ if self.family == BackendFamily::ForceField => {
                Some("Choose Single or MD for Polymer FF.")
            }
            ComputeTask::GeometryOpt | ComputeTask::CellOpt => None,
            _ => Some("Choose Single, Opt, Cell or MD for this periodic potential."),
        }
    }

    fn engine_unavailability(&self, is_periodic: bool) -> Option<&'static str> {
        if self.family == BackendFamily::ForceField && self.polymer_ff != is_periodic {
            return Some(if is_periodic {
                "Classical MMFF94s/UFF does not support periodic boundary conditions. Choose Polymer FF or ML Potential."
            } else {
                "Polymer FF requires a periodic cell. Choose MMFF94s or UFF for a molecule."
            });
        }
        if self.family == BackendFamily::Mlip {
            #[cfg(not(target_arch = "wasm32"))]
            if self.mlip_model == MlipModel::PetOamL && is_periodic {
                return self.pet_config().err().map(|_| {
                    MlipModel::pet_checkpoint_unavailability()
                        .unwrap_or(MlipModel::PET_SETUP_REQUIRED)
                });
            }
            self.mlip_model
                .unavailability(is_periodic, self.worker_is_available())
        } else {
            self.family.unavailability(is_periodic)
        }
    }

    pub(super) fn target_engine_label(&self, structure: &Structure) -> String {
        if let Some(saved) = &self.unavailable_saved_method {
            return if saved.trim().is_empty() {
                "Unavailable method".to_owned()
            } else {
                saved.clone()
            };
        }
        match self.family {
            BackendFamily::Mlip => {
                if self.mlip_model == MlipModel::UmaS1p1 {
                    format!("UMA-S-1p1 ({})", MlipModel::uma_task_head(structure))
                } else {
                    self.mlip_model.label().to_owned()
                }
            }
            BackendFamily::ForceField if self.polymer_ff => "Polymer FF".into(),
            BackendFamily::ForceField => self.force_field.label().to_owned(),
            BackendFamily::Xtb => self.xtb_method.label().to_owned(),
        }
    }
}

fn worker_command_available(command: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        resolve_worker_exe(command).is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = command;
        false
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
const UNAVAILABLE_SAVED_METHOD_ERROR: &str =
    "Saved method is unavailable. Choose another method to run.";
const BROWSER_MLIP_ERROR: &str = "Native MLIP and external workers run in the desktop app.";
const WORKER_ENSEMBLE_ERROR: &str =
    "Conformers and NEB require a built-in engine or Local Preview.";
const WORKER_CONSTRAINT_ERROR: &str = "External workers cannot hold frozen internal coordinates. Use Local Preview or a built-in engine.";
const WORKER_ISOTOPE_MD_ERROR: &str = "External worker protocol v1 cannot send isotope masses for NVT MD. Use native MLIP or molecular xTB.";
#[cfg(any(target_arch = "wasm32", test))]
const BROWSER_CONSTRAINT_ERROR: &str =
    "Browser Local Preview cannot hold frozen internal coordinates. Use the desktop app.";

/// Three-dimensional pressure uses the whole cell volume. Local slab
/// relaxation instead measures the in-plane pressure per unit length.
#[derive(Debug, Clone, Copy)]
pub(super) enum Pressure {
    CellGpa(f64),
    InPlaneNPerM(f64),
}

/// Complete immutable snapshot of one optimization step (coordinates + cell + forces + scalars).
#[derive(Debug, Clone, Default)]
pub(super) struct TrajectoryFrame {
    /// Energy from the engine or input file in eV. Local Preview reports strain.
    pub energy_ev: Option<f64>,
    /// Change in energy (eV) when this step and step zero both report energy.
    pub delta_e_ev: Option<f64>,
    /// Measured maximum atomic force norm `max_i ||F_i||` (eV/Å) on movable atoms (all atoms for full-molecule frequencies).
    pub fmax_ev_a: Option<f64>,
    /// Measured maximum Cartesian force component `max_{i,α} |F_{i,α}|` (eV/Å), matching `reshiki-optimize`.
    pub fmax_comp_ev_a: Option<f64>,
    pub pressure: Option<Pressure>,
    pub stress_max_gpa: Option<f64>,
    /// Number of groups on a PET relaxation endpoint. Zero if not evaluated.
    pub pet_component_count: usize,
    pub temperature_k: Option<f64>,
    pub target_temperature_k: Option<f64>,
    pub md_step: Option<usize>,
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
        let displacement = cell.site_displacements_from(initial);
        let mut sum_sq = 0.;
        let mut max = 0_f64;
        for (&now, &old) in self.coords.iter().zip(&start.coords) {
            let d = len3(displacement(now, old)?);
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
    pub(super) fn frame_label(&self, index: usize) -> String {
        if self.task == ComputeTask::Neb {
            format!("image {}", index + 1)
        } else {
            format!("frame {}", index + 1)
        }
    }

    pub(super) fn frame_position(&self) -> String {
        let kind = if self.task == ComputeTask::Neb {
            "Image"
        } else {
            "Frame"
        };
        format!("{kind} {} of {}", self.active_frame + 1, self.frames.len())
    }

    pub(super) fn frame_status(&self) -> String {
        let state = if self.applied_frame == Some(self.active_frame) {
            "Applied"
        } else {
            "Preview"
        };
        format!("{} · {state}", self.frame_position())
    }

    pub(super) fn is_local_preview(&self) -> bool {
        self.executed_backend.contains("Local Preview")
    }

    /// Use the completed task and backend, independent of the next run's controls.
    /// A single point has no energy change to display, even if its energy is missing.
    pub(super) fn single_point_energy(&self) -> Option<String> {
        if self.task != ComputeTask::SinglePoint {
            return None;
        }
        let energy = self.current_frame().and_then(|f| f.energy_ev);
        let Some(ev) = energy.filter(|v| v.is_finite()) else {
            return Some("—".into());
        };
        if ev == 0. {
            return Some("0 eV".into());
        }
        let places = if self.is_local_preview() { 3 } else { 6 };
        let value = if (0.001..1e9).contains(&ev.abs()) {
            format!("{ev:.places$}")
        } else {
            // Keep small residuals and their sign instead of rounding to zero.
            format!("{ev:.places$e}")
        };
        let (number, exponent) = value.split_at(value.find('e').unwrap_or(value.len()));
        let number = number.trim_end_matches('0').trim_end_matches('.');
        Some(format!("{number}{exponent} eV"))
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
#[cfg(not(target_arch = "wasm32"))]
const EV_PER_KCAL: f64 = 1.0 / 23.060_547_830_619_03;

/// Run ReShiki's built-in COSMolKit MMFF94s / UFF force field on a molecular structure.
#[cfg(not(target_arch = "wasm32"))]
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
    let mut req = forcefield_request(original, config);
    let is_opt = req.operation == reshiki_geometry::Operation::Relax;
    let resp = reshiki_geometry::solve(&req)?;
    let e0 = resp.initial_energy * EV_PER_KCAL;
    let e_end = resp.energy * EV_PER_KCAL;
    let final_coords = resp
        .coordinates
        .get(..n_atoms)
        .unwrap_or(&req.coordinates)
        .to_vec();

    let frame = |coords, energy, delta, gradient: Option<Vec<[f64; 3]>>| {
        let mut frame = TrajectoryFrame {
            coords,
            energy_ev: Some(energy),
            delta_e_ev: Some(delta),
            ..TrajectoryFrame::default()
        };
        if let Some(gradient) = gradient {
            // Keep one slot per original atom, excluding any appended hydrogens.
            frame.forces.resize(n_atoms, [0.0; 3]);
            let mut fmax = 0.0_f64;
            for ((atom, force), g) in original.atoms.iter().zip(&mut frame.forces).zip(gradient) {
                if !atom.frozen {
                    *force = scale3(g, -EV_PER_KCAL);
                    fmax = fmax.max(len3(*force));
                }
            }
            frame.fmax_ev_a = Some(fmax);
        }
        frame
    };

    let mut frames = Vec::new();
    if is_opt {
        req.operation = reshiki_geometry::Operation::Evaluate;
        req.fixed_atoms.clear();
        req.max_iterations = 1;
        let gradient = reshiki_geometry::solve(&req).ok().and_then(|r| r.gradient);
        frames.push(frame(req.coordinates, e0, 0.0, gradient));
    }
    let delta = if is_opt { e_end - e0 } else { 0.0 };
    frames.push(frame(final_coords, e_end, delta, resp.gradient));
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

#[cfg(not(target_arch = "wasm32"))]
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
            uff_coordination: None,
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

impl ComputeConfig {
    fn local_clean_config(&self, max_steps: usize) -> Self {
        Self {
            family: BackendFamily::Mlip,
            mlip_model: MlipModel::LocalDemo,
            task: ComputeTask::GeometryOpt,
            steps_input: max_steps.min(35).to_string(),
            ..self.clean_base()
        }
    }
}

impl ComputeResult {
    fn clean_outcome(
        self,
        structure: &Structure,
        max_jump_ang: f64,
        reasons: &[String],
    ) -> Result<CleanOutcome, String> {
        let frame = self
            .final_frame()
            .ok_or("engine returned no trajectory frames")?;
        let (coords, delta_e_ev) = validate_clean_frame(structure, frame, max_jump_ang)?;
        Ok(CleanOutcome {
            coords,
            engine_label: self.executed_backend,
            delta_e_ev,
            fallback_note: (!reasons.is_empty()).then(|| reasons.join("; ")),
            internal_constraint_count: 0,
            held_frozen: structure.frozen_count(),
        })
    }
}

// The browser cannot interrupt a synchronous force-field or constrained optimizer.
#[cfg(any(target_arch = "wasm32", test))]
pub(super) async fn run_browser_clean(
    structure: &Structure,
    config: &ComputeConfig,
    cancel: &std::sync::atomic::AtomicBool,
    yield_now: impl AsyncFn(),
) -> Result<CleanOutcome, String> {
    if structure.frozen_count() == structure.atoms.len() {
        return Err("All atoms are frozen — unfreeze atoms to clean".into());
    }
    let config = config.local_clean_config(40);
    run_local_calculation_async(structure, &config, Some(cancel), yield_now)
        .await?
        .clean_outcome(structure, 3.5, &[])
}

/// Desktop tries native MLIP first, then molecular xTB or a periodic external worker.
/// Fall back to MMFF94s and UFF for molecules, then fixed-cell Local Preview.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_clean_cascade(
    structure: &Structure,
    config: &ComputeConfig,
    max_steps: usize,
    max_jump_ang: f64,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> Result<CleanOutcome, String> {
    if structure.atoms.is_empty() {
        return Err("Nothing to clean".into());
    }
    structure.validate_elements()?;
    let held_frozen = structure.frozen_count();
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

    let periodic = structure.cell.is_some();
    let mut reasons = Vec::new();
    let check_cancelled = || -> Result<(), String> {
        if cancel.is_cancelled() || local::is_canceled(Some(cancel_flag)) {
            return Err("Canceled".into());
        }
        Ok(())
    };

    let mut try_engine = |label: &str,
                          result: Result<ComputeResult, String>|
     -> Result<Option<CleanOutcome>, String> {
        if result.is_err() {
            check_cancelled()?;
        }
        match result.and_then(|res| res.clean_outcome(structure, max_jump_ang, &reasons)) {
            Ok(outcome) => Ok(Some(outcome)),
            Err(error) => {
                reasons.push(format!("{label}: {error}"));
                Ok(None)
            }
        }
    };

    for mut engine in config.native_clean_engines(structure) {
        check_cancelled()?;
        engine.native_tight = false;
        engine.steps_input = max_steps.to_string();
        let label = if engine.family == BackendFamily::Mlip {
            engine.mlip_model.short_id()
        } else {
            engine.xtb_method.label()
        };
        let result = run_native_xtb_or_mlip(structure, &engine, cancel, |_| {});
        if let Some(outcome) = try_engine(label, result)? {
            return Ok(outcome);
        }
    }
    if periodic && !config.worker_cmd.trim().is_empty() && config.worker_is_available() {
        check_cancelled()?;
        let engine = ComputeConfig {
            family: BackendFamily::Mlip,
            mlip_model: config.periodic_mlip_model,
            task: ComputeTask::GeometryOpt,
            steps_input: max_steps.to_string(),
            ..config.clean_base()
        };
        let result = try_run_stdio_worker_cancellable(structure, &engine, cancel_flag);
        if let Some(outcome) = try_engine("external MLIP", result)? {
            return Ok(outcome);
        }
    }

    if !periodic {
        for ff in [ForceFieldKind::Mmff94s, ForceFieldKind::Uff] {
            check_cancelled()?;
            let ff_cfg = ComputeConfig {
                family: BackendFamily::ForceField,
                force_field: ff,
                task: ComputeTask::GeometryOpt,
                steps_input: max_steps.max(60).to_string(),
                ..config.clean_base()
            };
            if let Ok(mut res) = run_native_forcefield(structure, &ff_cfg) {
                res.executed_backend = ff.label().to_owned();
                if let Some(outcome) = try_engine(ff.label(), Ok(res))? {
                    return Ok(outcome);
                }
            }
        }
    }

    check_cancelled()?;
    let local_cfg = config.local_clean_config(max_steps);
    let res = run_local_calculation_cancellable(structure, &local_cfg, Some(cancel_flag))?;
    res.clean_outcome(structure, max_jump_ang, &reasons)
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
#[cfg(not(target_arch = "wasm32"))]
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

/// Dispatch a Studio job to the selected built-in evaluator or isolated worker.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_native_xtb_or_mlip(
    original: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    on_md: impl FnMut(super::jobs::MdProgress),
) -> Result<ComputeResult, String> {
    if config.family == BackendFamily::ForceField && original.cell.is_none() {
        return run_native_forcefield(original, config);
    }
    let exe =
        std::env::current_exe().map_err(|e| format!("Could not locate ReShiki binary: {e}"))?;
    run_native_worker(&exe, original, config, cancel, on_md)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn run_native_worker(
    exe: &std::path::Path,
    original: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    mut on_md: impl FnMut(super::jobs::MdProgress),
) -> Result<ComputeResult, String> {
    use reshiki_xtb_jobs::periodic::{FixedModel, MdJob};
    let (job, backend_tag, target_engine) = native_job(original, config)?;
    let direct = if let Some(cell) = original.cell
        && config.direct_periodic_engine(true)
    {
        let model = if config.family == BackendFamily::ForceField {
            FixedModel::Polymer
        } else if config.mlip_model == MlipModel::PetOamL {
            FixedModel::Pet(config.pet_config()?)
        } else {
            FixedModel::MaceMetal(
                reshiki_mlip::mace_model_dir().ok_or("Missing MACE model directory")?,
            )
        };
        Some((model, cell.vectors))
    } else {
        None
    };
    let n_atoms = job.numbers.len();
    let positions = job.positions.clone();
    let optimize = job.optimize;
    let level = if job.tight {
        reshiki_optimize::Level::Tight
    } else {
        reshiki_optimize::Level::Normal
    };
    let frequencies = job.frequencies;

    let relax_cell = config.task == ComputeTask::CellOpt;
    if relax_cell || (direct.is_some() && config.task == ComputeTask::GeometryOpt) {
        let opts = reshiki_xtb_jobs::periodic::CellOptOptions {
            is_slab: original.is_slab(),
            fmax_ev_per_ang: config.fmax(),
            smax_gpa: 0.1,
            max_steps: config.max_steps(),
        };
        let report = if let Some((model, cell)) = direct {
            model.relax(job, cell, relax_cell.then_some(opts), cancel)
        } else {
            reshiki_xtb_jobs::periodic::run_cell_opt(exe, job, opts, cancel, |_| {})
        }
        .map_err(|f| f.to_string())?;
        let resolved_backend_tag = format_native_backend_tag(
            &backend_tag,
            &report.backend_label,
            config.family,
            original.cell.is_some(),
        );
        let e0_ev = report.frames.first().map_or(0.0, |f| f.energy_ev);
        let mut frames: Vec<TrajectoryFrame> = report
            .frames
            .into_iter()
            .map(|f| TrajectoryFrame {
                energy_ev: Some(f.energy_ev),
                delta_e_ev: Some(f.energy_ev - e0_ev),
                fmax_ev_a: Some(f.fmax_ev_per_ang),
                fmax_comp_ev_a: f.max_gradient_ev_per_ang,
                pressure: Some(Pressure::CellGpa(f.pressure_gpa)),
                stress_max_gpa: relax_cell.then_some(f.stress_max_gpa),
                coords: f.positions_ang,
                cell: Some(Lattice {
                    vectors: f.cell_ang,
                }),
                forces: movable_forces(original, f.forces_ev_per_ang),
                ..TrajectoryFrame::default()
            })
            .collect();
        let last = frames
            .last_mut()
            .ok_or("Periodic relaxation returned no frames.")?;
        last.pet_component_count = report.pet_component_sizes.as_ref().map_or(0, Vec::len);
        let active_frame = frames.len().saturating_sub(1);
        return Ok(ComputeResult {
            executed_backend: resolved_backend_tag,
            target_engine,
            task: config.task,
            fmax_target: if relax_cell {
                opts.fmax_ev_per_ang
            } else {
                level.criteria().max_gradient * EV_PER_ANG_PER_HA_BOHR
            },
            smax_target_gpa: relax_cell.then_some(opts.smax_gpa),
            fmax_is_component: !relax_cell,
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
            temperature: config.md_temperature()?,
            timestep_fs: config.md_timestep_fs()?,
            friction_per_fs: 0.01,
            steps: config.max_steps(),
            seed: 42,
        };
        // A bounded number of snapshots goes to the inspector. Integration and
        // cancellation are independent of both retention and UI refresh rate.
        let stride = config.md_save_every(n_atoms);
        let mut start = None;
        let mut last_update = std::time::Duration::ZERO;
        let mut elapsed = std::time::Duration::ZERO;
        let report = reshiki_xtb_jobs::periodic::run_nvt_md_sampled(
            exe,
            MdJob {
                job,
                fixed_cell: direct,
            },
            opts.clone(),
            stride,
            cancel,
            |state| {
                let step = state.step;
                elapsed = start.get_or_insert_with(std::time::Instant::now).elapsed();
                let since = elapsed - last_update;
                if step != 0 && step != opts.steps && since.as_millis() < 125 {
                    return;
                }
                last_update = elapsed;
                on_md(super::jobs::MdProgress {
                    step,
                    steps: opts.steps,
                    time_fs: step as f64 * opts.timestep_fs,
                    seconds: elapsed.as_secs_f64(),
                    temperature_k: state.temperature_k,
                    coords: std::sync::Arc::from(state.positions_ang),
                });
            },
        )
        .map_err(|f| f.to_string())?;
        let resolved_backend_tag = format_native_backend_tag(
            &backend_tag,
            &report.backend_label,
            config.family,
            original.cell.is_some(),
        );
        let resolved_backend_tag = if !elapsed.is_zero() {
            format!(
                "{resolved_backend_tag} · {:.2} steps/s",
                opts.steps as f64 / elapsed.as_secs_f64()
            )
        } else {
            resolved_backend_tag
        };
        let e0_ev = report.frames.first().map_or(0.0, |f| f.potential_ev);
        let frames: Vec<TrajectoryFrame> = report
            .frames
            .into_iter()
            .map(|f| TrajectoryFrame {
                energy_ev: Some(f.potential_ev),
                delta_e_ev: Some(f.potential_ev - e0_ev),
                fmax_ev_a: Some(f.fmax_ev_per_ang),
                pressure: f.pressure_gpa.map(Pressure::CellGpa),
                temperature_k: Some(f.temperature_k),
                target_temperature_k: opts
                    .temperature
                    .scheduled_steps()
                    .map(|_| opts.temperature.target_k(f.step)),
                md_step: Some(f.step),
                time_fs: Some(f.time_fs),
                coords: f.positions_ang,
                cell: original.cell,
                forces: movable_forces(original, f.forces_ev_per_ang),
                ..TrajectoryFrame::default()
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

    if let Some((model, cell)) = direct {
        let point = model
            .single_point(&job, cell, cancel)
            .map_err(|e| e.to_string())?;
        let forces = point.forces_ev_per_ang;
        let frame = TrajectoryFrame {
            energy_ev: Some(point.energy_ev),
            fmax_ev_a: forces.iter().copied().map(len3).reduce(f64::max),
            pressure: point
                .stress_gpa
                .map(|s| Pressure::CellGpa(-(s[0][0] + s[1][1] + s[2][2]) / 3.)),
            coords: positions,
            cell: original.cell,
            forces,
            ..TrajectoryFrame::default()
        };
        return Ok(ComputeResult {
            executed_backend: format_native_backend_tag(
                &backend_tag,
                model.backend(),
                config.family,
                true,
            ),
            target_engine,
            task: config.task,
            fmax_target: config.fmax(),
            smax_target_gpa: None,
            fmax_is_component: false,
            converged: true,
            frames: vec![frame],
            modes: Vec::new(),
            zpe_ev: None,
            enthalpy_correction_ev: None,
            gibbs_correction_ev: None,
            active_frame: 0,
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
                coords,
                cell: original.cell,
                forces,
                ..TrajectoryFrame::default()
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
            delta_e_ev: Some(e_ev - e0_ev),
            fmax_ev_a: final_fmax,
            pressure: final_pressure,
            coords,
            cell: original.cell,
            forces: final_forces,
            ..TrajectoryFrame::default()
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
pub(super) fn native_job(
    original: &Structure,
    config: &ComputeConfig,
) -> Result<(reshiki_xtb_jobs::run::Job, String, String), String> {
    use reshiki_xtb_worker::protocol::{
        Conventions, Method, MlipDevice, MlipOpen, ScfSettings, ThermoRequest,
    };

    let direct = config.direct_periodic_engine(original.cell.is_some());
    if config.family == BackendFamily::Mlip
        && config.mlip_model.is_direct_mlip()
        && let Some(reason) = config.input_unavailability(original.engine_input())
    {
        return Err(reason.into());
    }
    if direct && let Some(reason) = config.direct_task_unavailability() {
        return Err(reason.into());
    }
    if original.cell.is_some()
        && !direct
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
        _ if direct => {
            let label = if config.family == BackendFamily::ForceField {
                "Polymer FF (experimental) · CPU · PBC"
            } else if config.mlip_model == MlipModel::PetOamL {
                "PET-OAM-L"
            } else {
                "MACE-MP-0b3"
            };
            (
                Method::Mlip,
                None,
                label.into(),
                config.target_engine_label(original),
            )
        }
        BackendFamily::Mlip => {
            if !reshiki_xtb_worker::MLIP_INCLUDED {
                return Err(
                    "Native MLIP engine requires a build with --features mlip or xtb.".into(),
                );
            }
            let Some((path, entry)) = config.mlip_model.installed_checkpoint() else {
                return Err(format!(
                    "Download weights for {} in the Compute card.",
                    config.mlip_model.short_id()
                ));
            };
            use crate::appearance::MlipDevicePref;
            let device = match config.native_device {
                MlipDevicePref::Auto => MlipDevice::Auto,
                MlipDevicePref::Gpu => MlipDevice::Gpu,
                MlipDevicePref::Cpu => MlipDevice::Cpu,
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
                format!(
                    "Native {} ({})",
                    entry.short_label,
                    config.native_device.label()
                ),
                entry.name.to_owned(),
            )
        }
        BackendFamily::Xtb => {
            if !reshiki_xtb_worker::INCLUDED {
                return Err("Native xTB engine requires a build with --features xtb.".into());
            }
            let m = match config.xtb_method {
                XtbMethod::Gfn2Xtb => Method::Gfn2,
                XtbMethod::GfnFf => Method::Gfnff,
                XtbMethod::GXtb => Method::Gxtb,
            };
            let lbl = config.xtb_method.label();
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
    // The isotope-mass frame needs the correct parity even when the potential ignores spin.
    let multiplicity = original.multiplicity_at_charge(charge);
    let uhf = if direct && config.family == BackendFamily::Mlip {
        0
    } else {
        multiplicity.saturating_sub(1)
    };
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
        if need_masses && let Some(frame) = original.to_qc_frame(charge, multiplicity) {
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

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn periodic_clean_prefers_only_the_selected_available_direct_model() {
    let mut cell = Structure::preset(super::Preset::Silicon);
    cell.atoms[0].frozen = true;
    let mut charged = cell.clone();
    charged.atoms[0].charge = 1;
    let mut constrained = cell.clone();
    assert!(constrained.toggle_internal_freeze(&[0, 1]));
    for model in [MlipModel::PetOamL, MlipModel::MaceMetal] {
        let mut cfg = ComputeConfig {
            task: ComputeTask::CellOpt,
            native_device: crate::appearance::MlipDevicePref::Cpu,
            ..Default::default()
        };
        cfg.set_mlip_model_for(model, true);
        let mut candidates = cfg.native_clean_engines(&cell).into_iter();
        if cfg.native_engine_ready(true) {
            let first = candidates.next().unwrap();
            assert_eq!(first.mlip_model, model);
            assert_eq!(first.task, ComputeTask::GeometryOpt);
            assert_eq!(first.native_device, cfg.native_device);
        }
        let fallback = cfg.worker_clean_engines(&cell);
        assert!(fallback.iter().all(|e| !e.mlip_model.is_direct_mlip()));
        assert!(
            candidates
                .map(|e| e.mlip_model)
                .eq(fallback.iter().map(|e| e.mlip_model))
        );
        assert_eq!(cfg.task, ComputeTask::CellOpt);
        let skips_direct = |cfg: &ComputeConfig, s: &Structure| {
            cfg.native_clean_engines(s)
                .iter()
                .all(|e| !e.mlip_model.is_direct_mlip())
        };
        assert!(skips_direct(&cfg, &charged));
        assert!(skips_direct(&cfg, &constrained));
        if model == MlipModel::MaceMetal {
            cfg.device = Device::Cpu;
            assert!(skips_direct(&cfg, &cell));
            cfg.device = Device::Auto;
        }
        cfg.unavailable_saved_method = Some("future-method".into());
        assert!(skips_direct(&cfg, &cell));
        cfg.unavailable_saved_method = None;
        cfg.family = BackendFamily::ForceField;
        assert!(skips_direct(&cfg, &cell));
        cfg.family = BackendFamily::Mlip;
        cfg.set_mlip_model_for(MlipModel::LocalDemo, true);
        assert!(skips_direct(&cfg, &cell));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn clean_fallback_engines_clear_saved_method_markers_and_keep_original_setup() {
    let ethanol = Structure::preset(super::Preset::Ethanol);
    let cfg = ComputeConfig {
        unavailable_saved_method: Some("future-method".into()),
        legacy_method_unset: true,
        saved_periodic_mlip: Some(MlipModel::OrbMolV2Fp16),
        ..ComputeConfig::default()
    };
    assert_eq!(cfg.target_engine_label(&ethanol), "future-method");

    let native = cfg.native_clean_engines(&ethanol);
    if reshiki_xtb_worker::INCLUDED {
        assert!(!native.is_empty());
    }
    let local = cfg.local_clean_config(20);
    assert_eq!(
        local.target_engine_label(&ethanol),
        MlipModel::LocalDemo.label()
    );
    for engine in native.iter().chain(std::iter::once(&local)) {
        assert!(engine.unavailable_saved_method.is_none());
        assert!(!engine.legacy_method_unset);
        assert!(engine.saved_periodic_mlip.is_none());
        assert_ne!(engine.target_engine_label(&ethanol), "future-method");
        assert!(
            engine
                .unavailability_for_structure(&ethanol, false)
                .is_none()
        );
    }

    assert_eq!(
        cfg.unavailable_saved_method.as_deref(),
        Some("future-method")
    );
    assert!(cfg.legacy_method_unset);
    assert_eq!(cfg.saved_periodic_mlip, Some(MlipModel::OrbMolV2Fp16));
    assert_eq!(cfg.target_engine_label(&ethanol), "future-method");
}
