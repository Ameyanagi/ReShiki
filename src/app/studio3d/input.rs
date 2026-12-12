//! Unified molecular & periodic calculation input generator for ReShiki 3D Studio.
//! Reuses `reshiki::qc_input::write` for Gaussian/ORCA/GAMESS/XYZ, enforces electron-parity
//! validation, exports frozen atom constraints (Gaussian `-1`, ORCA `%geom Constraints`,
//! VASP `Selective dynamics`), wraps periodic Direct coordinates cleanly into `[0, 1)`,
//! and supports one-click VASP / ASE bundle export.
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
            Self::QuantumEspresso => "QE",
            Self::AseMlip => "ASE / MLIP",
            Self::ExtXyz => "extXYZ",
        }
    }

    pub(super) fn is_periodic_code(self) -> bool {
        matches!(self, Self::Vasp | Self::QuantumEspresso)
    }

    pub(super) fn is_molecular_qc(self) -> bool {
        matches!(self, Self::Gaussian | Self::Orca | Self::Gamess)
    }

    /// Whether this format actually emits frozen-atom constraint flags.
    pub(super) fn supports_constraints(self) -> bool {
        matches!(
            self,
            Self::Gaussian | Self::Orca | Self::Vasp | Self::QuantumEspresso | Self::AseMlip
        )
    }
}

#[derive(Debug, Clone)]
pub(super) struct GeneratedFile {
    pub name: String,
    pub text: String,
    pub warnings: Vec<String>,
}

impl GeneratedFile {
    fn new(name: impl Into<String>, text: String) -> Self {
        Self {
            name: name.into(),
            text,
            warnings: Vec::new(),
        }
    }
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
            format: InputFormat::Gaussian,
            qc_job: QcJob::OptFreq,
            method: "B3LYP".into(),
            basis: "6-311+G(d,p)".into(),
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
            self.format = InputFormat::Gaussian;
            self.active_file = 0;
        }
    }

    pub(super) fn parsed_charge(&self, structure: &Structure) -> i32 {
        self.charge
            .trim()
            .parse::<i32>()
            .unwrap_or_else(|_| structure.total_charge())
    }

    pub(super) fn parsed_mult(&self, structure: &Structure) -> u32 {
        self.multiplicity
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&m| m >= 1)
            .unwrap_or_else(|| structure.recommended_multiplicity())
    }

    /// Validate spin multiplicity against total electron count parity.
    pub(super) fn parity_warning(&self, structure: &Structure) -> Option<String> {
        let charge = self.parsed_charge(structure);
        let mult = self.parsed_mult(structure);
        let z_sum: i32 = structure
            .atoms
            .iter()
            .map(|a| i32::from(super::structure::element_info(&a.element).0))
            .sum();
        let electrons = z_sum - charge;
        if electrons <= 0 {
            return Some(format!(
                "Invalid electron count ({electrons}) for charge {charge:+}"
            ));
        }
        let even_electrons = electrons % 2 == 0;
        let odd_mult = mult % 2 == 1;
        if even_electrons != odd_mult {
            return Some(format!(
                "Electron parity mismatch: {electrons} e⁻ requires {} multiplicity (got {mult}).",
                if even_electrons {
                    "odd (1, 3, …)"
                } else {
                    "even (2, 4, …)"
                }
            ));
        }
        None
    }

    /// Validate numeric periodic settings (ENCUT, k-spacing) inline without silent fallbacks.
    pub(super) fn numeric_warnings(&self) -> Vec<String> {
        let mut warns = Vec::new();
        if self.format.is_periodic_code() {
            match self.encut_ev.trim().parse::<u32>() {
                Ok(v) if (100..=2000).contains(&v) => {}
                _ => warns.push("ENCUT must be 100–2000 eV (using 520 eV fallback).".into()),
            }
            match self.kspacing.trim().parse::<f64>() {
                Ok(v) if v.is_finite() && (0.04..=2.0).contains(&v) => {}
                _ => warns.push("k-spacing must be 0.04–2.0 Å⁻¹ (using 0.25 Å⁻¹ fallback).".into()),
            }
        }
        warns
    }

    fn parsed_kspacing(&self) -> f64 {
        self.kspacing
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.04 && *v <= 2.0)
            .unwrap_or(0.25)
    }

    fn parsed_encut(&self) -> u32 {
        self.encut_ev
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&e| (100..=2000).contains(&e))
            .unwrap_or(520)
    }
}

/// Ordered species list matching VASP POSCAR & required POTCAR concatenation order.
pub(super) fn vasp_potcar_order(structure: &Structure) -> String {
    let mut elements: Vec<&str> = structure.atoms.iter().map(|a| a.element.as_str()).collect();
    elements.sort_unstable();
    elements.dedup();
    elements.join(" → ")
}

pub(super) fn generate_files(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
) -> Result<Vec<GeneratedFile>, String> {
    if structure.atoms.is_empty() {
        return Err("Add at least one atom to generate calculation inputs.".into());
    }
    structure.validate_elements()?;
    let stem = safe_stem(&structure.name);
    let mut files = match input.format {
        InputFormat::Gaussian | InputFormat::Orca | InputFormat::Gamess | InputFormat::Xyz => {
            return generate_qc_input(structure, input, &stem);
        }
        InputFormat::Vasp => generate_vasp_bundle(structure, input, compute),
        InputFormat::QuantumEspresso => {
            vec![generate_qe_input(structure, input, compute, &stem)]
        }
        InputFormat::AseMlip => generate_ase_mlip_bundle(structure, compute, &stem)?,
        InputFormat::ExtXyz => vec![GeneratedFile::new(
            format!("{stem}.extxyz"),
            write_extxyz(structure),
        )],
    };
    if structure.atoms.iter().any(|a| a.isotope.is_some())
        && let Some(main) = files.first_mut()
    {
        main.warnings.push(format!(
            "{} export omits isotope labels.",
            input.format.label()
        ));
    }
    Ok(files)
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
        _ => QcProgram::Gaussian,
    };
    let charge = input.parsed_charge(structure);
    let multiplicity = input.parsed_mult(structure);
    let Some(frame) = structure.to_qc_frame(charge, multiplicity) else {
        return Err("Could not build a valid molecular frame for QC export.".into());
    };

    // Build frozen-atom & internal-coordinate constraints/scans for ORCA.
    let mut extra = String::new();
    let frozen_indices: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();
    if program == QcProgram::Orca
        && (!frozen_indices.is_empty() || !structure.constraints.is_empty())
    {
        extra.push_str("%geom\n");
        let frozen_internals: Vec<&super::structure::InternalConstraint> = structure
            .constraints
            .iter()
            .filter(|c| c.scan.is_none())
            .collect();
        if !frozen_indices.is_empty() || !frozen_internals.is_empty() {
            extra.push_str("  Constraints\n");
            for idx in &frozen_indices {
                let _ = writeln!(extra, "    {{ C {idx} C }}");
            }
            for c in &frozen_internals {
                let tag = match c.atoms.len() {
                    2 => "B",
                    3 => "A",
                    4 => "D",
                    _ => continue,
                };
                let ids: Vec<String> = c.atoms.iter().map(usize::to_string).collect();
                let _ = writeln!(extra, "    {{ {tag} {} C }}", ids.join(" "));
            }
            extra.push_str("  end\n");
        }
        let scans: Vec<&super::structure::InternalConstraint> = structure
            .constraints
            .iter()
            .filter(|c| c.scan.is_some())
            .collect();
        if !scans.is_empty() {
            extra.push_str("  Scan\n");
            for c in scans {
                let Some((steps, step_size)) = c.scan else {
                    continue;
                };
                let (tag, cur) = match c.atoms.as_slice() {
                    [a, b] => ("B", structure.measure_distance(*a, *b)),
                    [a, b, k] => ("A", structure.measure_angle_deg(*a, *b, *k)),
                    [a, b, k, l] => ("D", structure.measure_dihedral_deg(*a, *b, *k, *l)),
                    _ => continue,
                };
                if let Some(start) = cur {
                    let end = start + f64::from(steps) * step_size;
                    let ids: Vec<String> = c.atoms.iter().map(usize::to_string).collect();
                    let _ = writeln!(
                        extra,
                        "    {tag} {} = {start:.3}, {end:.3}, {}",
                        ids.join(" "),
                        steps + 1
                    );
                }
            }
            extra.push_str("  end\n");
        }
        extra.push_str("end");
    }

    let settings = QcSettings {
        program,
        job: if program == QcProgram::Xyz {
            QcJob::SinglePoint
        } else {
            input.qc_job
        },
        excited_states: Default::default(),
        refinement: Default::default(),
        method: input.method.clone(),
        basis: input.basis.clone(),
        metal_basis: String::new(),
        charge,
        multiplicity,
        cores: 8,
        memory_gb: 16,
        title: format!("{} - ReShiki 3D Studio", structure.name),
        extra,
        solvation: Default::default(),
        irc_points: 30,
        neb_images: 12,
        neb_use_guess: true,
    };
    let geometry = Geometry {
        frame: &frame,
        reactant: None,
        product: None,
        result: None,
    };
    let out = qc_input::write(&settings, &geometry, stem, "ReShiki 3D Studio")
        .map_err(|e| e.to_string())?;

    let mut main_text = out.main.text;
    // Format Gaussian coordinates compactly (5 decimals + optional `-1` freeze flag)
    // so every X/Y/Z column fits cleanly in the inspector preview without horizontal clipping.
    if program == QcProgram::Gaussian {
        main_text = format_gaussian_coords(&main_text, structure, !frozen_indices.is_empty());
    }

    let mut files = vec![GeneratedFile {
        name: out.main.name,
        text: main_text,
        warnings: out.warnings,
    }];
    for comp in out.companions {
        files.push(GeneratedFile::new(comp.name, comp.text));
    }
    Ok(files)
}

/// Merge `ModRedundant` into a Gaussian route line without producing malformed `Opt=ModRedundant=Tight`.
/// Drops `Freq` whenever `ModRedundant` constraints (scans or freezes) are active, since constrained
/// geometries are not unconstrained stationary points and Gaussian rejects `Opt=ModRedundant Freq` on scans.
fn merge_gaussian_modredundant_route(line: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut found_opt = false;
    for tok in line.split_whitespace() {
        let lower = tok.to_ascii_lowercase();
        if lower == "freq" || lower.starts_with("freq=") || lower.starts_with("freq(") {
            continue;
        }
        if !found_opt && (lower == "opt" || lower.starts_with("opt=") || lower.starts_with("opt("))
        {
            found_opt = true;
            if lower.contains("modredundant") {
                tokens.push(tok.to_owned());
            } else if lower == "opt" {
                tokens.push("Opt=ModRedundant".to_owned());
            } else if let Some(rest) = tok.get(4..)
                && tok.as_bytes().get(3) == Some(&b'=')
            {
                if let Some(inner) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                    tokens.push(format!("Opt=(ModRedundant,{inner})"));
                } else {
                    tokens.push(format!("Opt=(ModRedundant,{rest})"));
                }
            } else if let Some(rest) = tok.get(3..)
                && let Some(inner) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
            {
                tokens.push(format!("Opt=(ModRedundant,{inner})"));
            } else {
                tokens.push(format!("Opt=(ModRedundant,{tok})"));
            }
        } else {
            tokens.push(tok.to_owned());
        }
    }
    if !found_opt {
        tokens.push("Opt=ModRedundant".to_owned());
    }
    tokens.join(" ")
}

fn format_gaussian_coords(gjf: &str, structure: &Structure, include_freeze: bool) -> String {
    let has_modred = !structure.constraints.is_empty();
    let mut out = String::with_capacity(gjf.len() + structure.atoms.len() * 8 + 64);
    let mut atom_idx = 0usize;
    let mut in_coords = false;
    for line in gjf.lines() {
        if !in_coords {
            if has_modred && line.trim_start().starts_with('#') {
                out.push_str(&merge_gaussian_modredundant_route(line));
                out.push('\n');
                continue;
            }
            out.push_str(line);
            out.push('\n');
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 2
                && parts.first().is_some_and(|p| p.parse::<i32>().is_ok())
                && parts.get(1).is_some_and(|p| p.parse::<u32>().is_ok())
            {
                in_coords = true;
            }
            continue;
        }
        if let Some(atom) = structure.atoms.get(atom_idx)
            && !line.trim().is_empty()
        {
            let sym = match atom.isotope {
                Some(iso) => format!("{}(Iso={iso})", atom.element),
                None => atom.element.clone(),
            };
            if include_freeze {
                let freeze_flag = if atom.frozen { -1 } else { 0 };
                let _ = writeln!(
                    out,
                    " {sym:<2} {:>2} {:9.5} {:9.5} {:9.5}",
                    freeze_flag, atom.xyz[0], atom.xyz[1], atom.xyz[2]
                );
            } else {
                let _ = writeln!(
                    out,
                    " {sym:<2} {:9.5} {:9.5} {:9.5}",
                    atom.xyz[0], atom.xyz[1], atom.xyz[2]
                );
            }
            atom_idx += 1;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if has_modred {
        if !out.ends_with("\n\n") {
            out.push('\n');
        }
        for c in &structure.constraints {
            let tag = match c.atoms.len() {
                2 => "B",
                3 => "A",
                4 => "D",
                _ => continue,
            };
            let ids: Vec<String> = c.atoms.iter().map(|i| (i + 1).to_string()).collect();
            if let Some((steps, step_size)) = c.scan {
                let _ = writeln!(out, "{tag} {} S {steps} {step_size:.4}", ids.join(" "));
            } else {
                let _ = writeln!(out, "{tag} {} F", ids.join(" "));
            }
        }
        out.push('\n');
    }
    out
}

fn effective_cell(structure: &Structure) -> super::structure::Lattice {
    if let Some(cell) = structure.cell {
        return cell;
    }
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

fn wrap_unit(x: f64) -> f64 {
    let w = x.rem_euclid(1.0);
    if w > 0.999_999 { 0.0 } else { w }
}

fn generate_vasp_bundle(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
) -> Vec<GeneratedFile> {
    let cell = effective_cell(structure);
    let any_frozen = structure.frozen_count() > 0;
    let mut by_element: BTreeMap<String, Vec<([f64; 3], bool, f32)>> = BTreeMap::new();
    let any_magmom = structure.atoms.iter().any(|a| a.magmom.abs() > 1e-3);
    for atom in &structure.atoms {
        by_element.entry(atom.element.clone()).or_default().push((
            atom.xyz,
            atom.frozen,
            atom.magmom,
        ));
    }
    let mut poscar = String::new();
    let _ = writeln!(poscar, "{} - ReShiki 3D Studio", structure.name);
    let _ = writeln!(poscar, "1.000000");
    for v in cell.vectors {
        let _ = writeln!(poscar, " {:9.5} {:9.5} {:9.5}", v[0], v[1], v[2]);
    }
    let elements: Vec<&str> = by_element.keys().map(String::as_str).collect();
    let counts: Vec<String> = by_element.values().map(|v| v.len().to_string()).collect();
    let _ = writeln!(poscar, "  {}", elements.join("  "));
    let _ = writeln!(poscar, "  {}", counts.join("  "));
    if any_frozen {
        let _ = writeln!(poscar, "Selective dynamics");
    }
    if input.direct_coords {
        let _ = writeln!(poscar, "Direct");
        for entries in by_element.values() {
            for &(xyz, frozen, _) in entries {
                let frac = cell.fractional(xyz).unwrap_or([0.0; 3]).map(wrap_unit);
                if any_frozen {
                    let sd = if frozen { "F F F" } else { "T T T" };
                    let _ = writeln!(
                        poscar,
                        " {:8.5} {:8.5} {:8.5} {sd}",
                        frac[0], frac[1], frac[2]
                    );
                } else {
                    let _ = writeln!(poscar, " {:8.5} {:8.5} {:8.5}", frac[0], frac[1], frac[2]);
                }
            }
        }
    } else {
        let _ = writeln!(poscar, "Cartesian");
        for entries in by_element.values() {
            for &(xyz, frozen, _) in entries {
                if any_frozen {
                    let sd = if frozen { "F F F" } else { "T T T" };
                    let _ = writeln!(poscar, " {:8.5} {:8.5} {:8.5} {sd}", xyz[0], xyz[1], xyz[2]);
                } else {
                    let _ = writeln!(poscar, " {:8.5} {:8.5} {:8.5}", xyz[0], xyz[1], xyz[2]);
                }
            }
        }
    }

    let (ibrion, isif, nsw) = match compute.task {
        ComputeTask::SinglePoint | ComputeTask::Frequencies => (-1, 2, 0),
        ComputeTask::GeometryOpt => (2, 2, compute.max_steps()),
        ComputeTask::CellOpt => (2, 3, compute.max_steps()),
        ComputeTask::MolecularDynamics => (0, 2, compute.max_steps().max(200)),
    };
    let encut = input.parsed_encut();
    let fmax = compute.fmax();
    let mut incar = String::new();
    let _ = writeln!(incar, "# POTCAR order: {}", elements.join(" -> "));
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
    if any_magmom {
        let _ = writeln!(incar, "ISPIN  = 2");
        let mag_vals: Vec<String> = by_element
            .values()
            .flat_map(|entries| entries.iter().map(|&(_, _, m)| format!("{m:.2}")))
            .collect();
        let _ = writeln!(incar, "MAGMOM = {}", mag_vals.join(" "));
    }
    if compute.task == ComputeTask::MolecularDynamics {
        let _ = writeln!(incar, "TEBEG  = {:.1}", compute.temp_k());
        let _ = writeln!(incar, "POTIM  = 1.0");
    }
    let _ = writeln!(incar, "LWAVE  = .FALSE.");
    let _ = writeln!(incar, "LCHARG = .FALSE.");

    let kspacing = input.parsed_kspacing();
    let is_slab = structure.is_slab();
    let mut kmesh = if structure.cell.is_some() {
        kmesh_from_kspacing(&cell, kspacing)
    } else {
        [1, 1, 1]
    };
    if is_slab {
        kmesh[2] = 1;
    }
    let mut kpoints = String::new();
    if is_slab {
        let _ = writeln!(
            kpoints,
            "Automatic slab mesh (kspacing = {kspacing:.2} A^-1, k_c = 1 along vacuum)"
        );
    } else {
        let _ = writeln!(kpoints, "Automatic mesh (kspacing = {kspacing:.2} A^-1)");
    }
    let _ = writeln!(kpoints, "0");
    let _ = writeln!(kpoints, "Gamma");
    let _ = writeln!(kpoints, "  {}  {}  {}", kmesh[0], kmesh[1], kmesh[2]);
    let _ = writeln!(kpoints, "  0  0  0");

    vec![
        GeneratedFile::new("POSCAR", poscar),
        GeneratedFile::new("INCAR", incar),
        GeneratedFile::new("KPOINTS", kpoints),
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
        ComputeTask::SinglePoint | ComputeTask::Frequencies => "scf",
        ComputeTask::GeometryOpt => "relax",
        ComputeTask::CellOpt => "vc-relax",
        ComputeTask::MolecularDynamics => "md",
    };
    let mut species: Vec<String> = structure.atoms.iter().map(|a| a.element.clone()).collect();
    species.sort();
    species.dedup();
    let ecutwfc_ry = (f64::from(input.parsed_encut()) / 13.6057).round() as u32;
    let is_slab = structure.is_slab();
    let mut kmesh = if structure.cell.is_some() {
        kmesh_from_kspacing(&cell, input.parsed_kspacing())
    } else {
        [1, 1, 1]
    };
    if is_slab {
        kmesh[2] = 1;
    }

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
        let _ = writeln!(out, " {:9.5} {:9.5} {:9.5}", v[0], v[1], v[2]);
    }
    let any_frozen = structure.frozen_count() > 0;
    if input.direct_coords {
        let _ = writeln!(out, "ATOMIC_POSITIONS crystal");
        for atom in &structure.atoms {
            let f = cell.fractional(atom.xyz).unwrap_or([0.0; 3]).map(wrap_unit);
            if any_frozen {
                let flags = if atom.frozen { " 0 0 0" } else { " 1 1 1" };
                let _ = writeln!(
                    out,
                    " {:<2} {:8.5} {:8.5} {:8.5}{flags}",
                    atom.element, f[0], f[1], f[2]
                );
            } else {
                let _ = writeln!(
                    out,
                    " {:<2} {:8.5} {:8.5} {:8.5}",
                    atom.element, f[0], f[1], f[2]
                );
            }
        }
    } else {
        let _ = writeln!(out, "ATOMIC_POSITIONS angstrom");
        for atom in &structure.atoms {
            if any_frozen {
                let flags = if atom.frozen { " 0 0 0" } else { " 1 1 1" };
                let _ = writeln!(
                    out,
                    " {:<2} {:8.5} {:8.5} {:8.5}{flags}",
                    atom.element, atom.xyz[0], atom.xyz[1], atom.xyz[2]
                );
            } else {
                let _ = writeln!(
                    out,
                    " {:<2} {:8.5} {:8.5} {:8.5}",
                    atom.element, atom.xyz[0], atom.xyz[1], atom.xyz[2]
                );
            }
        }
    }
    if is_slab {
        let _ = writeln!(out, "# Slab detected: k_c = 1 along vacuum");
    }
    let _ = writeln!(out, "K_POINTS automatic");
    let _ = writeln!(out, "  {} {} {}  0 0 0", kmesh[0], kmesh[1], kmesh[2]);

    GeneratedFile::new(format!("{stem}.pw.in"), out)
}

fn generate_ase_mlip_bundle(
    structure: &Structure,
    compute: &ComputeConfig,
    stem: &str,
) -> Result<Vec<GeneratedFile>, String> {
    let extxyz = write_extxyz(structure);
    let model_id = compute.mlip_model.short_id();
    let fmax = compute.fmax();
    let steps = compute.max_steps();
    let temp = compute.temp_k();
    let frozen: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();

    let has_internal_freezes = structure.constraints.iter().any(|c| c.scan.is_none());
    let has_scans = structure.constraints.iter().any(|c| c.scan.is_some());
    let mut py = String::new();
    let _ = writeln!(py, "# Generated by ReShiki 3D Studio — MLIP / ASE workflow");
    if compute.task == ComputeTask::SinglePoint {
        let _ = writeln!(py, "import numpy as np");
    }
    let _ = writeln!(py, "from ase.io import read, write");
    match (!frozen.is_empty(), has_internal_freezes) {
        (true, true) => {
            let _ = writeln!(py, "from ase.constraints import FixAtoms, FixInternals");
        }
        (true, false) => {
            let _ = writeln!(py, "from ase.constraints import FixAtoms");
        }
        (false, true) => {
            let _ = writeln!(py, "from ase.constraints import FixInternals");
        }
        (false, false) => {}
    }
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
    let mut constraint_exprs: Vec<String> = Vec::new();
    if !frozen.is_empty() {
        constraint_exprs.push(format!("FixAtoms(indices={frozen:?})"));
    }
    if has_internal_freezes {
        let mut bonds_list = Vec::new();
        let mut angles_list = Vec::new();
        let mut dihedrals_list = Vec::new();
        for c in structure.constraints.iter().filter(|c| c.scan.is_none()) {
            match *c.atoms.as_slice() {
                [a, b] => bonds_list.push(format!("[None, [{a}, {b}]]")),
                [a, b, k] => angles_list.push(format!("[None, [{a}, {b}, {k}]]")),
                [a, b, k, d] => dihedrals_list.push(format!("[None, [{a}, {b}, {k}, {d}]]")),
                _ => {}
            }
        }
        let mut kwargs = Vec::new();
        if !bonds_list.is_empty() {
            kwargs.push(format!("bonds=[{}]", bonds_list.join(", ")));
        }
        if !angles_list.is_empty() {
            kwargs.push(format!("angles_deg=[{}]", angles_list.join(", ")));
        }
        if !dihedrals_list.is_empty() {
            kwargs.push(format!("dihedrals_deg=[{}]", dihedrals_list.join(", ")));
        }
        if !kwargs.is_empty() {
            if structure.cell.is_some() {
                kwargs.push("mic=True".to_owned());
            }
            constraint_exprs.push(format!("FixInternals({})", kwargs.join(", ")));
        }
    }
    if constraint_exprs.len() == 1 {
        if let Some(expr) = constraint_exprs.first() {
            let _ = writeln!(py, "atoms.set_constraint({expr})");
        }
    } else if constraint_exprs.len() > 1 {
        let _ = writeln!(
            py,
            "atoms.set_constraint([{}])",
            constraint_exprs.join(", ")
        );
    }
    if has_scans {
        let _ = writeln!(
            py,
            "# Note: 1D PES scans are exported natively in Gaussian / ORCA input; ASE requires an explicit scan loop."
        );
    }
    if structure.atoms.iter().any(|a| a.magmom.abs() > 1e-3) {
        let mags: Vec<String> = structure
            .atoms
            .iter()
            .map(|a| format!("{:.2}", a.magmom))
            .collect();
        let _ = writeln!(
            py,
            "atoms.set_initial_magnetic_moments([{}])",
            mags.join(", ")
        );
    }
    let _ = writeln!(py);
    let _ = writeln!(
        py,
        "# Plug in your ReShiki MLIP backend ({model_id}, device={})",
        compute.device.label()
    );
    let _ = writeln!(py, "from reshiki_mlip import build_calculator");
    let _ = writeln!(
        py,
        "atoms.calc = build_calculator(model='{model_id}', device='{}')",
        compute.device.label().to_lowercase()
    );
    let _ = writeln!(py);
    match compute.task {
        ComputeTask::Frequencies => {
            return Err(
                "ASE / MLIP export does not support Freq / IR. Choose another task in Compute."
                    .into(),
            );
        }
        ComputeTask::SinglePoint => {
            let _ = writeln!(py, "energy = atoms.get_potential_energy()");
            let _ = writeln!(py, "forces = atoms.get_forces()");
            let _ = writeln!(
                py,
                "fmax = float(np.linalg.norm(forces, axis=1).max()) if len(forces) else 0.0"
            );
            let _ = writeln!(
                py,
                "print(f'E = {{energy:.6f}} eV, Fmax = {{fmax:.4f}} eV/A')"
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

    Ok(vec![
        GeneratedFile::new(format!("run_{stem}_mlip.py"), py),
        GeneratedFile::new(format!("{stem}.extxyz"), extxyz),
    ])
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
            "{:<3} {:12.6} {:12.6} {:12.6}",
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

#[cfg(test)]
mod tests {
    use super::super::structure::Preset;
    use super::*;

    #[test]
    fn ase_export_rejects_frequencies_and_keeps_single_point_runnable() {
        let structure = Structure::preset(Preset::Ethanol);
        let input = InputConfig {
            format: InputFormat::AseMlip,
            ..InputConfig::default()
        };
        let mut compute = ComputeConfig {
            task: ComputeTask::Frequencies,
            ..ComputeConfig::default()
        };
        let err = generate_files(&structure, &input, &compute).unwrap_err();
        assert!(err.contains("ASE") && err.contains("Freq / IR"));

        compute.task = ComputeTask::SinglePoint;
        let files = generate_files(&structure, &input, &compute).unwrap();
        assert!(files[0].text.contains("import numpy as np"));
        assert!(files[0].text.contains("np.linalg.norm(forces"));
        assert!(files[0].warnings.is_empty());
    }

    #[test]
    fn export_preserves_isotopes_or_warns_about_omissions() {
        let mut structure = Structure::preset(Preset::Ethanol);
        assert!(structure.to_qc_frame(0, 1).unwrap().isotopes.is_empty());
        structure.atoms[0].isotope = Some(13);
        structure.atoms[0].frozen = true;
        structure.atoms[3].isotope = Some(2);
        let compute = ComputeConfig::default();
        let export = |format| {
            let input = InputConfig {
                format,
                ..InputConfig::default()
            };
            generate_files(&structure, &input, &compute)
                .unwrap()
                .remove(0)
        };

        let gaussian = export(InputFormat::Gaussian);
        assert!(gaussian.text.contains("C(Iso=13) -1"));
        assert!(gaussian.text.contains("H(Iso=2)"));
        let xyz = export(InputFormat::Xyz);
        let frame = qc_input::parse_xyz(&xyz.text).unwrap();
        assert_eq!(frame.isotopes, [13, 0, 0, 2, 0, 0, 0, 0, 0]);
        assert!(xyz.warnings.is_empty());

        for format in [InputFormat::Orca, InputFormat::Gamess]
            .into_iter()
            .chain(InputFormat::PERIODIC_AND_MLIP)
        {
            let file = export(format);
            assert!(
                file.warnings
                    .iter()
                    .any(|w| w.to_lowercase().contains("isotope")),
                "{format:?}"
            );
        }
    }
}
