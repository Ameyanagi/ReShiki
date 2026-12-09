//! Unified molecular & periodic calculation input generator for ReShiki 3D Studio.
//! Reuses `reshiki::qc_input::write` for Gaussian/ORCA/GAMESS/XYZ and adds periodic
//! VASP (`POSCAR`, `INCAR`, `KPOINTS`), Quantum ESPRESSO (`pw.in`), ASE/MLIP Python,
//! and Extended XYZ writers.
use super::compute::{ComputeConfig, ComputeTask};
use super::structure::{Structure, element_mass, len3};
use reshiki::qc_input::{
    self, Geometry, Job as QcJob, Program as QcProgram, Settings as QcSettings,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFormat {
    Gaussian,
    Orca,
    Gamess,
    Xyz,
    Vasp,
    QuantumEspresso,
    AseMlip,
    ExtXyz,
}

impl InputFormat {
    pub(super) const MOLECULAR: [Self; 4] = [Self::Gaussian, Self::Orca, Self::Gamess, Self::Xyz];

    pub(super) const PERIODIC_AND_MLIP: [Self; 4] = [
        Self::Vasp,
        Self::QuantumEspresso,
        Self::AseMlip,
        Self::ExtXyz,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Gaussian => "Gaussian",
            Self::Orca => "ORCA",
            Self::Gamess => "GAMESS",
            Self::Xyz => "XYZ",
            Self::Vasp => "VASP",
            Self::QuantumEspresso => "Quantum ESPRESSO",
            Self::AseMlip => "ASE / MLIP",
            Self::ExtXyz => "extXYZ",
        }
    }

    pub(super) fn is_periodic_code(self) -> bool {
        matches!(self, Self::Vasp | Self::QuantumEspresso)
    }
}

#[derive(Debug, Clone)]
pub(super) struct GeneratedFile {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub(super) struct InputConfig {
    pub format: InputFormat,
    pub qc_job: QcJob,
    pub method: String,
    pub basis: String,
    pub charge: String,
    pub multiplicity: String,
    pub kspacing: String,
    pub encut_ev: String,
    pub direct_coords: bool,
    pub active_file: usize,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            format: InputFormat::Orca,
            qc_job: QcJob::Optimize,
            method: "r2SCAN-3c".into(),
            basis: "def2-TZVP".into(),
            charge: "0".into(),
            multiplicity: "1".into(),
            kspacing: "0.25".into(),
            encut_ev: "520".into(),
            direct_coords: true,
            active_file: 0,
        }
    }
}

impl InputConfig {
    pub(super) fn sync_from_structure(&mut self, structure: &Structure) {
        self.charge = structure.total_charge().to_string();
        self.multiplicity = structure.recommended_multiplicity().to_string();
        if structure.cell.is_some()
            && !self.format.is_periodic_code()
            && self.format != InputFormat::AseMlip
            && self.format != InputFormat::ExtXyz
        {
            self.format = InputFormat::Vasp;
            self.active_file = 0;
        } else if structure.cell.is_none() && self.format.is_periodic_code() {
            self.format = InputFormat::Orca;
            self.active_file = 0;
        }
    }

    fn parsed_charge(&self, structure: &Structure) -> i32 {
        self.charge
            .trim()
            .parse::<i32>()
            .unwrap_or_else(|_| structure.total_charge())
    }

    fn parsed_mult(&self, structure: &Structure) -> u32 {
        self.multiplicity
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&m| m >= 1)
            .unwrap_or_else(|| structure.recommended_multiplicity())
    }

    fn parsed_kspacing(&self) -> f64 {
        self.kspacing
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.02)
            .unwrap_or(0.25)
    }

    fn parsed_encut(&self) -> u32 {
        self.encut_ev
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&e| e >= 100)
            .unwrap_or(520)
    }
}

pub(super) fn generate_files(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
) -> Result<Vec<GeneratedFile>, String> {
    if structure.atoms.is_empty() {
        return Err("Add at least one atom to generate calculation inputs.".into());
    }
    let stem = safe_stem(&structure.name);
    match input.format {
        InputFormat::Gaussian | InputFormat::Orca | InputFormat::Gamess | InputFormat::Xyz => {
            generate_qc_input(structure, input, &stem)
        }
        InputFormat::Vasp => Ok(generate_vasp_bundle(structure, input, compute)),
        InputFormat::QuantumEspresso => {
            Ok(vec![generate_qe_input(structure, input, compute, &stem)])
        }
        InputFormat::AseMlip => Ok(generate_ase_mlip_bundle(structure, compute, &stem)),
        InputFormat::ExtXyz => Ok(vec![GeneratedFile {
            name: format!("{stem}.extxyz"),
            text: write_extxyz(structure),
        }]),
    }
}

fn generate_qc_input(
    structure: &Structure,
    input: &InputConfig,
    stem: &str,
) -> Result<Vec<GeneratedFile>, String> {
    let program = match input.format {
        InputFormat::Gaussian => QcProgram::Gaussian,
        InputFormat::Orca => QcProgram::Orca,
        InputFormat::Gamess => QcProgram::Gamess,
        InputFormat::Xyz => QcProgram::Xyz,
        _ => QcProgram::Orca,
    };
    let charge = input.parsed_charge(structure);
    let multiplicity = input.parsed_mult(structure);
    let Some(frame) = structure.to_qc_frame(charge, multiplicity) else {
        return Err("Could not build a valid molecular frame for QC export.".into());
    };
    let settings = QcSettings {
        program,
        job: if program == QcProgram::Xyz {
            QcJob::SinglePoint
        } else {
            input.qc_job
        },
        method: input.method.clone(),
        basis: input.basis.clone(),
        charge,
        multiplicity,
        cores: 8,
        memory_gb: 16,
        title: format!("{} — ReShiki 3D Studio", structure.name),
        extra: String::new(),
        irc_points: 30,
        neb_images: 12,
    };
    let geometry = Geometry {
        frame: &frame,
        reactant: None,
        product: None,
        result: None,
    };
    let out = qc_input::write(&settings, &geometry, stem, "ReShiki 3D Studio")
        .map_err(|e| e.to_string())?;
    let mut files = vec![GeneratedFile {
        name: out.main.name,
        text: out.main.text,
    }];
    for comp in out.companions {
        files.push(GeneratedFile {
            name: comp.name,
            text: comp.text,
        });
    }
    Ok(files)
}

fn effective_cell(structure: &Structure) -> super::structure::Lattice {
    if let Some(cell) = structure.cell {
        return cell;
    }
    // Box a molecule inside a 15 Å padded orthorhombic box for periodic codes.
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for atom in &structure.atoms {
        lo = [
            lo[0].min(atom.xyz[0]),
            lo[1].min(atom.xyz[1]),
            lo[2].min(atom.xyz[2]),
        ];
        hi = [
            hi[0].max(atom.xyz[0]),
            hi[1].max(atom.xyz[1]),
            hi[2].max(atom.xyz[2]),
        ];
    }
    let span = [
        (hi[0] - lo[0] + 12.0).max(12.0),
        (hi[1] - lo[1] + 12.0).max(12.0),
        (hi[2] - lo[2] + 12.0).max(12.0),
    ];
    super::structure::Lattice {
        vectors: [
            [span[0], 0.0, 0.0],
            [0.0, span[1], 0.0],
            [0.0, 0.0, span[2]],
        ],
    }
}

fn kmesh_from_kspacing(cell: &super::structure::Lattice, kspacing: f64) -> [usize; 3] {
    let Some(recip) = cell.reciprocal() else {
        return [1, 1, 1];
    };
    recip.map(|vec| ((len3(vec) / kspacing).ceil() as usize).clamp(1, 24))
}

fn generate_vasp_bundle(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
) -> Vec<GeneratedFile> {
    let cell = effective_cell(structure);
    // Group atoms by element in deterministic order for VASP 5 POSCAR.
    let mut by_element: BTreeMap<String, Vec<[f64; 3]>> = BTreeMap::new();
    for atom in &structure.atoms {
        by_element
            .entry(atom.element.clone())
            .or_default()
            .push(atom.xyz);
    }
    let mut poscar = String::new();
    let _ = writeln!(poscar, "{} — ReShiki 3D Studio", structure.name);
    let _ = writeln!(poscar, "1.000000000000");
    for v in cell.vectors {
        let _ = writeln!(poscar, "  {:12.6} {:12.6} {:12.6}", v[0], v[1], v[2]);
    }
    let elements: Vec<&str> = by_element.keys().map(String::as_str).collect();
    let counts: Vec<String> = by_element.values().map(|v| v.len().to_string()).collect();
    let _ = writeln!(poscar, "  {}", elements.join("  "));
    let _ = writeln!(poscar, "  {}", counts.join("  "));
    if input.direct_coords {
        let _ = writeln!(poscar, "Direct");
        for positions in by_element.values() {
            for &xyz in positions {
                let frac = cell.fractional(xyz).unwrap_or([0.0; 3]);
                let _ = writeln!(
                    poscar,
                    "  {:12.6} {:12.6} {:12.6}",
                    frac[0], frac[1], frac[2]
                );
            }
        }
    } else {
        let _ = writeln!(poscar, "Cartesian");
        for positions in by_element.values() {
            for &xyz in positions {
                let _ = writeln!(poscar, "  {:12.6} {:12.6} {:12.6}", xyz[0], xyz[1], xyz[2]);
            }
        }
    }

    let (ibrion, isif, nsw) = match compute.task {
        ComputeTask::SinglePoint => (-1, 2, 0),
        ComputeTask::GeometryOpt => (2, 2, compute.max_steps()),
        ComputeTask::CellOpt => (2, 3, compute.max_steps()),
        ComputeTask::MolecularDynamics => (0, 2, compute.max_steps().max(200)),
    };
    let encut = input.parsed_encut();
    let fmax = compute.fmax();
    let mut incar = String::new();
    let _ = writeln!(incar, "SYSTEM = {} (ReShiki 3D Studio)", structure.name);
    let _ = writeln!(incar, "ENCUT  = {encut}");
    let _ = writeln!(incar, "PREC   = Accurate");
    let _ = writeln!(incar, "EDIFF  = 1E-6");
    let _ = writeln!(incar, "EDIFFG = -{fmax:.3}");
    let _ = writeln!(incar, "IBRION = {ibrion}");
    let _ = writeln!(incar, "ISIF   = {isif}");
    let _ = writeln!(incar, "NSW    = {nsw}");
    let _ = writeln!(incar, "ISMEAR = 0");
    let _ = writeln!(incar, "SIGMA  = 0.05");
    if compute.task == ComputeTask::MolecularDynamics {
        let _ = writeln!(incar, "TEBEG  = {:.1}", compute.temp_k());
        let _ = writeln!(incar, "POTIM  = 1.0");
    }
    let _ = writeln!(incar, "LWAVE  = .FALSE.");
    let _ = writeln!(incar, "LCHARG = .FALSE.");

    let kspacing = input.parsed_kspacing();
    let kmesh = if structure.cell.is_some() {
        kmesh_from_kspacing(&cell, kspacing)
    } else {
        [1, 1, 1]
    };
    let mut kpoints = String::new();
    let _ = writeln!(kpoints, "Automatic mesh (kspacing = {kspacing:.2} A^-1)");
    let _ = writeln!(kpoints, "0");
    let _ = writeln!(kpoints, "Gamma");
    let _ = writeln!(kpoints, "  {}  {}  {}", kmesh[0], kmesh[1], kmesh[2]);
    let _ = writeln!(kpoints, "  0  0  0");

    vec![
        GeneratedFile {
            name: "POSCAR".into(),
            text: poscar,
        },
        GeneratedFile {
            name: "INCAR".into(),
            text: incar,
        },
        GeneratedFile {
            name: "KPOINTS".into(),
            text: kpoints,
        },
    ]
}

fn generate_qe_input(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
    stem: &str,
) -> GeneratedFile {
    let cell = effective_cell(structure);
    let calc = match compute.task {
        ComputeTask::SinglePoint => "scf",
        ComputeTask::GeometryOpt => "relax",
        ComputeTask::CellOpt => "vc-relax",
        ComputeTask::MolecularDynamics => "md",
    };
    let mut species: Vec<String> = structure.atoms.iter().map(|a| a.element.clone()).collect();
    species.sort();
    species.dedup();
    let ecutwfc_ry = (f64::from(input.parsed_encut()) / 13.6057).round() as u32;
    let kmesh = if structure.cell.is_some() {
        kmesh_from_kspacing(&cell, input.parsed_kspacing())
    } else {
        [1, 1, 1]
    };

    let mut out = String::new();
    let _ = writeln!(out, "&CONTROL");
    let _ = writeln!(out, "  calculation = '{calc}',");
    let _ = writeln!(out, "  prefix = '{stem}',");
    let _ = writeln!(out, "  pseudo_dir = './pseudo',");
    let _ = writeln!(out, "  tprnfor = .true.,");
    let _ = writeln!(out, "  tstress = .true.,");
    let _ = writeln!(out, "/");
    let _ = writeln!(out, "&SYSTEM");
    let _ = writeln!(out, "  ibrav = 0,");
    let _ = writeln!(out, "  nat = {},", structure.atoms.len());
    let _ = writeln!(out, "  ntyp = {},", species.len());
    let _ = writeln!(out, "  ecutwfc = {ecutwfc_ry}.0,");
    let _ = writeln!(out, "  ecutrho = {}.0,", ecutwfc_ry * 8);
    let _ = writeln!(out, "  occupations = 'smearing',");
    let _ = writeln!(out, "  degauss = 0.01,");
    let _ = writeln!(out, "/");
    let _ = writeln!(out, "&ELECTRONS");
    let _ = writeln!(out, "  conv_thr = 1.0d-8,");
    let _ = writeln!(out, "/");
    if calc != "scf" {
        let _ = writeln!(out, "&IONS\n/");
    }
    if calc == "vc-relax" {
        let _ = writeln!(out, "&CELL\n/");
    }
    let _ = writeln!(out, "ATOMIC_SPECIES");
    for sym in &species {
        let _ = writeln!(out, "  {sym:<3} {:8.4}  {sym}.UPF", element_mass(sym));
    }
    let _ = writeln!(out, "CELL_PARAMETERS angstrom");
    for v in cell.vectors {
        let _ = writeln!(out, "  {:14.8} {:14.8} {:14.8}", v[0], v[1], v[2]);
    }
    if input.direct_coords {
        let _ = writeln!(out, "ATOMIC_POSITIONS crystal");
        for atom in &structure.atoms {
            let f = cell.fractional(atom.xyz).unwrap_or([0.0; 3]);
            let _ = writeln!(
                out,
                "  {:<3} {:14.8} {:14.8} {:14.8}",
                atom.element, f[0], f[1], f[2]
            );
        }
    } else {
        let _ = writeln!(out, "ATOMIC_POSITIONS angstrom");
        for atom in &structure.atoms {
            let _ = writeln!(
                out,
                "  {:<3} {:14.8} {:14.8} {:14.8}",
                atom.element, atom.xyz[0], atom.xyz[1], atom.xyz[2]
            );
        }
    }
    let _ = writeln!(out, "K_POINTS automatic");
    let _ = writeln!(out, "  {} {} {}  0 0 0", kmesh[0], kmesh[1], kmesh[2]);

    GeneratedFile {
        name: format!("{stem}.pw.in"),
        text: out,
    }
}

fn generate_ase_mlip_bundle(
    structure: &Structure,
    compute: &ComputeConfig,
    stem: &str,
) -> Vec<GeneratedFile> {
    let extxyz = write_extxyz(structure);
    let model_id = compute.mlip_model.short_id();
    let fmax = compute.fmax();
    let steps = compute.max_steps();
    let temp = compute.temp_k();

    let mut py = String::new();
    let _ = writeln!(py, "# Generated by ReShiki 3D Studio — MLIP / ASE workflow");
    let _ = writeln!(py, "from ase.io import read, write");
    let _ = writeln!(py, "from ase.optimize import BFGS");
    if compute.task == ComputeTask::CellOpt {
        let _ = writeln!(py, "from ase.filters import FrechetCellFilter");
    }
    if compute.task == ComputeTask::MolecularDynamics {
        let _ = writeln!(py, "from ase import units");
        let _ = writeln!(py, "from ase.md.langevin import Langevin");
    }
    let _ = writeln!(py);
    let _ = writeln!(py, "atoms = read('{stem}.extxyz')");
    let _ = writeln!(
        py,
        "atoms.info.update(charge={}, spin={})",
        structure.total_charge(),
        structure.recommended_multiplicity()
    );
    let _ = writeln!(py);
    let _ = writeln!(
        py,
        "# Plug in your ReShiki MLIP backend ({model_id}, device={})",
        compute.device.label()
    );
    let _ = writeln!(
        py,
        "# e.g. FAIRChemCalculator / MACECalculator / ORBCalculator"
    );
    let _ = writeln!(py, "from reshiki_mlip import build_calculator");
    let _ = writeln!(
        py,
        "atoms.calc = build_calculator(model='{model_id}', device='{}')",
        compute.device.label().to_lowercase()
    );
    let _ = writeln!(py);
    match compute.task {
        ComputeTask::SinglePoint => {
            let _ = writeln!(py, "energy = atoms.get_potential_energy()");
            let _ = writeln!(py, "forces = atoms.get_forces()");
            let _ = writeln!(
                py,
                "print(f'E = {{energy:.6f}} eV, Fmax = {{abs(forces).max():.4f}} eV/A')"
            );
        }
        ComputeTask::GeometryOpt => {
            let _ = writeln!(py, "opt = BFGS(atoms, trajectory='{stem}_opt.traj')");
            let _ = writeln!(py, "opt.run(fmax={fmax:.4}, steps={steps})");
            let _ = writeln!(py, "write('{stem}_relaxed.extxyz', atoms)");
        }
        ComputeTask::CellOpt => {
            let _ = writeln!(py, "ecf = FrechetCellFilter(atoms)");
            let _ = writeln!(py, "opt = BFGS(ecf, trajectory='{stem}_cell_opt.traj')");
            let _ = writeln!(py, "opt.run(fmax={fmax:.4}, steps={steps})");
            let _ = writeln!(py, "write('{stem}_cell_relaxed.extxyz', atoms)");
        }
        ComputeTask::MolecularDynamics => {
            let _ = writeln!(
                py,
                "dyn = Langevin(atoms, 1.0 * units.fs, temperature_K={temp:.1}, friction=0.01)"
            );
            let _ = writeln!(py, "dyn.run(steps={steps})");
            let _ = writeln!(py, "write('{stem}_md_final.extxyz', atoms)");
        }
    }

    vec![
        GeneratedFile {
            name: format!("run_{stem}_mlip.py"),
            text: py,
        },
        GeneratedFile {
            name: format!("{stem}.extxyz"),
            text: extxyz,
        },
    ]
}

pub(super) fn write_extxyz(structure: &Structure) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}", structure.atoms.len());
    if let Some(cell) = structure.cell {
        let v = cell.vectors;
        let _ = writeln!(
            out,
            "Lattice=\"{:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6}\" Properties=species:S:1:pos:R:3 pbc=\"T T T\" charge={} spin={}",
            v[0][0],
            v[0][1],
            v[0][2],
            v[1][0],
            v[1][1],
            v[1][2],
            v[2][0],
            v[2][1],
            v[2][2],
            structure.total_charge(),
            structure.recommended_multiplicity()
        );
    } else {
        let _ = writeln!(
            out,
            "Properties=species:S:1:pos:R:3 pbc=\"F F F\" charge={} spin={}",
            structure.total_charge(),
            structure.recommended_multiplicity()
        );
    }
    for atom in &structure.atoms {
        let _ = writeln!(
            out,
            "{:<3} {:14.8} {:14.8} {:14.8}",
            atom.element, atom.xyz[0], atom.xyz[1], atom.xyz[2]
        );
    }
    out
}

fn safe_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = stem.trim_matches('_');
    if trimmed.is_empty() {
        "structure".into()
    } else {
        trimmed.into()
    }
}
