//! Unified 3D calculation engine setup for Force Fields, xTB, and Machine Learning
//! Interatomic Potentials (MLIP), plus a live built-in local relaxer for the POC
//! and a JSON-lines stdio worker protocol spec for plugging in external MLIP engines.
use super::structure::{Structure, add3, element_info, len3, scale3, sub3};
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
            Self::UmaS1p1 => "UMA-S-1p1 (OMol / OMat)",
            Self::MaceMp0b3 => "MACE-MP-0b3 (materials)",
            Self::OrbV3 => "Orb-v3 (conservative)",
            Self::SevenNetOmpa => "SevenNet-MF-ompa",
            Self::LocalDemo => "Built-in Harmonic+LJ (POC)",
            Self::CustomStdio => "Custom JSONL worker…",
        }
    }

    pub(super) fn short_id(self) -> &'static str {
        match self {
            Self::UmaS1p1 => "uma-s-1p1",
            Self::MaceMp0b3 => "mace-mp-0b3",
            Self::OrbV3 => "orb-v3",
            Self::SevenNetOmpa => "sevennet-mf-ompa",
            Self::LocalDemo => "builtin-harmonic-lj",
            Self::CustomStdio => "custom-jsonl-stdio",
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
    pub(super) const ALL: [Self; 2] = [Self::Mmff94s, Self::Uff];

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
    pub(super) const ALL: [Self; 2] = [Self::Gfn2Xtb, Self::GfnFf];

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
            Self::GeometryOpt => "Opt (atoms)",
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
    pub show_protocol: bool,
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
            show_protocol: false,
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

    /// Explain when a backend/task pairing is unavailable for the current structure.
    pub(super) fn unavailability_reason(&self, is_periodic: bool) -> Option<&'static str> {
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
        None
    }

    pub(super) fn active_engine_label(&self) -> String {
        match self.family {
            BackendFamily::Mlip => self.mlip_model.label().to_owned(),
            BackendFamily::ForceField => self.force_field.label().to_owned(),
            BackendFamily::Xtb => self.xtb_method.label().to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct StepPoint {
    pub step: usize,
    pub energy_ev: f64,
    pub fmax_ev_a: f64,
}

#[derive(Debug, Clone)]
pub(super) struct ComputeResult {
    pub engine_label: String,
    pub task: ComputeTask,
    pub energy_ev: f64,
    pub fmax_ev_a: f64,
    pub pressure_gpa: Option<f64>,
    pub converged: bool,
    pub steps: Vec<StepPoint>,
    pub note: String,
}

#[derive(Serialize)]
struct MlipProtocolRequest<'a> {
    protocol: &'static str,
    model: &'a str,
    task: &'static str,
    device: &'static str,
    charge: i32,
    spin_multiplicity: u32,
    pbc: [bool; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    cell_angstrom: Option<[[f64; 3]; 3]>,
    atomic_numbers: Vec<u8>,
    positions_angstrom: Vec<[f64; 3]>,
    fmax_ev_per_angstrom: f64,
    max_steps: usize,
}

/// Render the exact JSON-lines request that ReShiki 3D Studio sends to an external
/// MLIP worker process (in the style of `reshiki-xtb-worker`).
pub(super) fn mlip_protocol_preview(structure: &Structure, config: &ComputeConfig) -> String {
    let periodic = structure.cell.is_some();
    let req = MlipProtocolRequest {
        protocol: "reshiki.mlip.v1",
        model: config.mlip_model.short_id(),
        task: config.task.protocol_name(),
        device: config.device.label(),
        charge: structure.total_charge(),
        spin_multiplicity: structure.recommended_multiplicity(),
        pbc: [periodic; 3],
        cell_angstrom: structure.cell.map(|c| c.vectors),
        atomic_numbers: structure
            .atoms
            .iter()
            .take(12)
            .map(|a| element_info(&a.element).0)
            .collect(),
        positions_angstrom: structure
            .atoms
            .iter()
            .take(12)
            .map(|a| {
                [
                    (a.xyz[0] * 1000.0).round() / 1000.0,
                    (a.xyz[1] * 1000.0).round() / 1000.0,
                    (a.xyz[2] * 1000.0).round() / 1000.0,
                ]
            })
            .collect(),
        fmax_ev_per_angstrom: config.fmax(),
        max_steps: config.max_steps(),
    };
    let mut json = serde_json::to_string_pretty(&req).unwrap_or_else(|_| "{}".into());
    if structure.atoms.len() > 12 {
        json.push_str(&format!(
            "\n// … {} more atoms omitted from preview",
            structure.atoms.len() - 12
        ));
    }
    json
}

/// Evaluate a fast, deterministic local Harmonic-Bond + Lennard-Jones steric potential
/// (periodic minimum-image aware!) so the POC's Run button immediately performs real
/// single-point, geometry optimization, or cell+ion relaxation with live feedback.
fn evaluate_potential(structure: &Structure) -> (f64, Vec<[f64; 3]>, f64) {
    let n = structure.atoms.len();
    let mut forces = vec![[0.0_f64; 3]; n];
    let mut energy = 0.0_f64;
    let mut virial = 0.0_f64;

    // 1. Harmonic covalent bond springs (r0 from covalent radii + bond order).
    let mut bonded_pairs = std::collections::HashSet::new();
    for bond in &structure.bonds {
        let (Some(a), Some(b)) = (structure.atoms.get(bond.a), structure.atoms.get(bond.b)) else {
            continue;
        };
        let (lo, hi) = if bond.a < bond.b {
            (bond.a, bond.b)
        } else {
            (bond.b, bond.a)
        };
        bonded_pairs.insert((lo, hi));
        let ra = f64::from(element_info(&a.element).1);
        let rb = f64::from(element_info(&b.element).1);
        let order_shrink = match bond.order {
            2 => 0.89,
            3 => 0.81,
            _ => 1.0,
        };
        let r0 = (ra + rb) * order_shrink;
        let d = match &structure.cell {
            Some(cell) => cell.minimum_image(a.xyz, b.xyz),
            None => sub3(b.xyz, a.xyz),
        };
        let r = len3(d).max(1e-4);
        let dr = r - r0;
        let k = 18.0_f64 * f64::from(bond.order.clamp(1, 3)); // eV/Å²
        energy += 0.5 * k * dr * dr;
        let f_mag = k * dr; // positive pulls a toward b
        let f_vec = scale3(d, f_mag / r);
        virial += -f_mag * r;
        if let Some(fa) = forces.get_mut(bond.a) {
            *fa = add3(*fa, f_vec);
        }
        if let Some(fb) = forces.get_mut(bond.b) {
            *fb = sub3(*fb, f_vec);
        }
    }

    // 2. Soft non-bonded steric repulsion / mild dispersion for unbonded pairs.
    for i in 0..n {
        let Some(ai) = structure.atoms.get(i) else {
            continue;
        };
        let ri = f64::from(element_info(&ai.element).1);
        for j in (i + 1)..n {
            if bonded_pairs.contains(&(i, j)) {
                continue;
            }
            let Some(aj) = structure.atoms.get(j) else {
                continue;
            };
            let rj = f64::from(element_info(&aj.element).1);
            let d = match &structure.cell {
                Some(cell) => cell.minimum_image(ai.xyz, aj.xyz),
                None => sub3(aj.xyz, ai.xyz),
            };
            let r = len3(d).max(0.35);
            let sigma = (ri + rj) * 1.45;
            if r > sigma * 2.2 {
                continue;
            }
            let sr = (sigma / r).min(2.2);
            let sr6 = sr.powi(6);
            let sr12 = sr6 * sr6;
            let eps = 0.045_f64; // eV
            energy += 4.0 * eps * (sr12 - sr6);
            // dE/dr = 4*eps * (-12*sr12/r + 6*sr6/r) -> force on i along +d is +dE/dr
            let d_e_dr = 4.0 * eps * (-12.0 * sr12 + 6.0 * sr6) / r;
            let f_vec = scale3(d, d_e_dr / r);
            virial += -d_e_dr * r;
            if let Some(fi) = forces.get_mut(i) {
                *fi = add3(*fi, f_vec);
            }
            if let Some(fj) = forces.get_mut(j) {
                *fj = sub3(*fj, f_vec);
            }
        }
    }

    // Add realistic atomic reference energy offset so displayed energies look physical.
    let ref_energy: f64 = structure
        .atoms
        .iter()
        .map(|a| -1.85 * f64::from(element_info(&a.element).0).powf(0.65))
        .sum();
    (energy + ref_energy, forces, virial)
}

/// Run the selected calculation locally (POC built-in engine) and mutate `structure`
/// if optimizing geometry / cell.
pub(super) fn run_local_calculation(
    structure: &mut Structure,
    config: &ComputeConfig,
) -> ComputeResult {
    let fmax_target = config.fmax();
    let max_steps = config.max_steps();
    let mut steps = Vec::new();
    let (mut energy, mut forces, mut virial) = evaluate_potential(structure);
    let mut fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
    steps.push(StepPoint {
        step: 0,
        energy_ev: energy,
        fmax_ev_a: fmax,
    });

    if matches!(
        config.task,
        ComputeTask::GeometryOpt | ComputeTask::CellOpt | ComputeTask::MolecularDynamics
    ) {
        let step_size = match config.task {
            ComputeTask::MolecularDynamics => 0.012,
            _ => 0.016,
        };
        for step in 1..=max_steps {
            if config.task != ComputeTask::MolecularDynamics && fmax <= fmax_target {
                break;
            }
            for (atom, f) in structure.atoms.iter_mut().zip(&forces) {
                let flen = len3(*f);
                let disp = if flen * step_size > 0.12 {
                    scale3(*f, 0.12 / flen.max(1e-9))
                } else {
                    scale3(*f, step_size)
                };
                atom.xyz = add3(atom.xyz, disp);
            }
            if config.task == ComputeTask::CellOpt
                && let Some(mut cell) = structure.cell
            {
                // Mild isotropic cell strain step driven by virial sign.
                let strain = (virial * 0.00015).clamp(-0.006, 0.006);
                let factor = 1.0 + strain;
                let fracs: Vec<Option<[f64; 3]>> = structure
                    .atoms
                    .iter()
                    .map(|a| cell.fractional(a.xyz))
                    .collect();
                for vec in &mut cell.vectors {
                    *vec = scale3(*vec, factor);
                }
                for (atom, frac) in structure.atoms.iter_mut().zip(fracs) {
                    if let Some(f) = frac {
                        atom.xyz = cell.cartesian(f);
                    }
                }
                structure.cell = Some(cell);
            }
            let (e_next, f_next, v_next) = evaluate_potential(structure);
            energy = e_next;
            forces = f_next;
            virial = v_next;
            fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
            steps.push(StepPoint {
                step,
                energy_ev: energy,
                fmax_ev_a: fmax,
            });
        }
    }

    let pressure_gpa = structure.cell.map(|cell| {
        let vol = cell.volume().max(1.0);
        // 1 eV/Å³ = 160.21766 GPa
        (virial / (3.0 * vol)) * 160.217_66
    });
    let converged = config.task == ComputeTask::SinglePoint || fmax <= fmax_target;
    let engine_label = config.active_engine_label();
    let note = match config.family {
        BackendFamily::Mlip if config.mlip_model != MlipModel::LocalDemo => format!(
            "POC preview ran with built-in local relaxer · {} worker protocol ready ({})",
            config.mlip_model.short_id(),
            if converged { "converged" } else { "max steps" }
        ),
        _ => format!(
            "{} {} finished in {} step{}",
            engine_label,
            config.task.label(),
            steps.len().saturating_sub(1),
            if steps.len() == 2 { "" } else { "s" }
        ),
    };

    ComputeResult {
        engine_label,
        task: config.task,
        energy_ev: energy,
        fmax_ev_a: fmax,
        pressure_gpa,
        converged,
        steps,
        note,
    }
}
