//! Unified molecular & periodic calculation input generator for ReShiki 3D Studio.
//! Reuses `reshiki::qc_input::write` for Gaussian/ORCA/GAMESS/XYZ, enforces electron-parity
//! validation, exports frozen atom constraints (Gaussian `-1`, ORCA `%geom Constraints`,
//! VASP `Selective dynamics`), wraps Direct coordinates except for NEB paths,
//! and supports VASP bundle and extXYZ export.
use super::compute::{ComputeConfig, ComputeTask};
use super::structure::{Atom3, Lattice, Structure, add3, element_mass, len3};
use reshiki::qc_input::{
    self, ExcitedStateSettings, Geometry, Job as QcJob, Program as QcProgram, Refinement,
    Settings as QcSettings, Solvation, Template as QcTemplate,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

    pub(super) fn qc_program(self) -> Option<QcProgram> {
        match self {
            Self::Gaussian => Some(QcProgram::Gaussian),
            Self::Orca => Some(QcProgram::Orca),
            Self::Gamess => Some(QcProgram::Gamess),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct TemplateChoice(pub(super) QcTemplate);

impl std::fmt::Display for TemplateChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.name)
    }
}

pub(super) fn templates_for(format: InputFormat, saved: &[QcTemplate]) -> Vec<TemplateChoice> {
    let Some(program) = format.qc_program() else {
        return Vec::new();
    };
    qc_input::recommended_templates(program)
        .into_iter()
        .chain(
            saved
                .iter()
                .filter(|t| t.only.is_none_or(|p| p == program))
                .cloned(),
        )
        .map(TemplateChoice)
        .collect()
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

    fn warn_qe_background(&mut self, charge: i32) {
        if charge != 0 {
            self.warnings.push(format!(
                "QE uses a compensating background for this cell with net charge {charge:+}."
            ));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct InputConfig {
    pub format: InputFormat,
    pub preset_name: Option<String>,
    pub qc_job: QcJob,
    pub method: String,
    pub basis: String,
    pub metal_basis: String,
    pub excited_states: ExcitedStateSettings,
    pub refinement: Option<Refinement>,
    pub cores: u32,
    pub memory_gb: u32,
    pub extra: String,
    pub solvation: Solvation,
    pub(super) method_program: QcProgram,
    pub charge: String,
    pub multiplicity: String,
    pub kspacing: String,
    pub encut_ev: String,
    pub direct_coords: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        let mut config = Self {
            format: InputFormat::Gaussian,
            preset_name: None,
            qc_job: QcJob::OptFreq,
            method: "B3LYP-D3BJ".into(),
            basis: "def2-SVP".into(),
            metal_basis: String::new(),
            excited_states: ExcitedStateSettings::default(),
            refinement: None,
            cores: 8,
            memory_gb: 16,
            extra: String::new(),
            solvation: Solvation::GasPhase,
            method_program: QcProgram::Gaussian,
            charge: String::new(),
            multiplicity: String::new(),
            kspacing: "0.25".into(),
            encut_ev: "520".into(),
            direct_coords: true,
        };
        if let Some(first) = qc_input::recommended_templates(QcProgram::Gaussian)
            .into_iter()
            .next()
        {
            config.apply_template(&first);
        }
        config
    }
}

impl InputConfig {
    pub(super) fn apply_template(&mut self, template: &QcTemplate) {
        self.preset_name = Some(template.name.clone());
        self.qc_job = template.job;
        self.method = template.method.clone();
        self.basis = template.basis.clone();
        self.metal_basis = template.metal_basis.clone();
        self.excited_states = template.excited_states.clone();
        self.refinement = template.refinement.clone();
        self.cores = template.cores;
        self.memory_gb = template.memory_gb;
        self.extra = template.extra.clone();
        self.solvation = template.solvation;
        if let Some(program) = self.format.qc_program() {
            self.method_program = program;
        }
    }

    pub(super) fn set_format(
        &mut self,
        fmt: InputFormat,
        saved: &[QcTemplate],
    ) -> Result<(), String> {
        let Some(program) = fmt.qc_program() else {
            self.format = fmt;
            return Ok(());
        };
        if let Some(name) = self.preset_name.clone() {
            let list = templates_for(fmt, saved);
            if let Some(found) = list
                .iter()
                .find(|t| t.0.name == name)
                .or_else(|| list.first())
            {
                self.format = fmt;
                self.apply_template(&found.0);
                return Ok(());
            }
        }
        let switched = qc_input::switch_method(self.method_program, program, &self.method)
            .map_err(|e| e.to_string())?;
        self.format = fmt;
        if program == QcProgram::Gamess
            && let Some(substitute) = qc_input::nearest_gamess_basis(&self.basis)
        {
            self.basis = substitute.into();
        }
        self.method = switched;
        self.method_program = program;
        Ok(())
    }

    pub(super) fn moves_atoms_qc_job(job: QcJob) -> bool {
        matches!(
            job,
            QcJob::Optimize
                | QcJob::OptFreq
                | QcJob::TransitionState
                | QcJob::Qst2
                | QcJob::Qst3
                | QcJob::Irc
                | QcJob::NebTs
                | QcJob::TwoLevel
        )
    }

    pub(super) fn includes_frozen_atoms(&self) -> bool {
        match self.format {
            InputFormat::Orca => Self::moves_atoms_qc_job(self.qc_job),
            InputFormat::Gaussian | InputFormat::Vasp | InputFormat::QuantumEspresso => true,
            _ => false,
        }
    }

    pub(super) fn sync_from_structure(&mut self, structure: &Structure) {
        self.charge.clear();
        self.multiplicity.clear();
        self.sync_format(structure);
    }

    pub(super) fn sync_format(&mut self, structure: &Structure) {
        if structure.cell.is_some()
            && !self.format.is_periodic_code()
            && self.format != InputFormat::AseMlip
            && self.format != InputFormat::ExtXyz
        {
            self.format = InputFormat::Vasp;
        } else if structure.cell.is_none() && self.format.is_periodic_code() {
            self.format = InputFormat::Gaussian;
        }
    }

    // Store only explicit overrides. Derived values follow the current geometry
    // even when Undo or Redo restores a different set of atoms or charges.
    pub(super) fn electronic_state(
        &self,
        structure: &Structure,
    ) -> Result<(i32, u32), &'static str> {
        let charge = match self.charge.trim() {
            "" => structure.total_charge(),
            value => value
                .parse()
                .map_err(|_| "Enter an integer charge or clear it for Auto.")?,
        };
        let mult = match self.multiplicity.trim() {
            "" => structure.multiplicity_at_charge(charge),
            value => value
                .parse::<u32>()
                .ok()
                .filter(|&m| m > 0)
                .ok_or("Enter a positive integer multiplicity or clear it for Auto.")?,
        };
        Ok((charge, mult))
    }

    /// Validate spin multiplicity against total electron count parity.
    pub(super) fn parity_warning(&self, structure: &Structure) -> Option<String> {
        let (charge, mult) = self.electronic_state(structure).ok()?;
        let electrons = structure.electrons_at_charge(charge);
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

    fn periodic_position(
        &self,
        cell: &Lattice,
        xyz: [f64; 3],
        wrap: bool,
    ) -> Result<[f64; 3], String> {
        if !self.direct_coords {
            return Ok(xyz);
        }
        let frac = cell
            .fractional(xyz)
            .ok_or("Fractional coordinates require a valid unit cell.")?;
        // Wrapping each NEB image separately can erase a whole-cell hop.
        Ok(if wrap { frac.map(wrap_unit) } else { frac })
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
    if input.format.is_periodic_code() {
        if compute.task == ComputeTask::CellOpt && structure.cell.is_none() {
            return Err("Enable a unit cell before exporting a cell relaxation. Choose a fixed-cell optimization to keep molecular vacuum padding.".into());
        }
        if input.format == InputFormat::Vasp {
            require_neutral_vasp(structure)?;
        }
        if !structure.constraints.is_empty()
            && matches!(
                compute.task,
                ComputeTask::GeometryOpt | ComputeTask::CellOpt | ComputeTask::MolecularDynamics
            )
        {
            return Err(format!(
                "{} export does not support internal coordinate freezes or scans. Remove them in Build or choose Single in Compute.",
                input.format.label()
            ));
        }
    }
    let stem = safe_stem(&structure.name);
    let mut files = match input.format {
        InputFormat::Gaussian | InputFormat::Orca | InputFormat::Gamess | InputFormat::Xyz => {
            return generate_qc_input(structure, input, &stem);
        }
        InputFormat::Vasp => generate_vasp_bundle(structure, input, compute)?,
        InputFormat::QuantumEspresso => {
            vec![generate_qe_input(structure, input, compute, &stem)?]
        }
        InputFormat::AseMlip => {
            return Err(
                "ASE / MLIP script export is unavailable because ReShiki has no ASE calculator. Export the structure as extXYZ or run the calculation in Compute.".into(),
            );
        }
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

/// Generates TS / NEB calculation input files (Gaussian QST2/QST3, ORCA NEB-TS, VASP NEB, QE neb.x)
/// when Reactant and Product endpoints are paired in Studio 3D.
pub(super) fn generate_neb_files(
    reactant: &Structure,
    product: &Structure,
    ts_guess: Option<&[[f64; 3]]>,
    input: &InputConfig,
    n_images: usize,
) -> Result<Vec<GeneratedFile>, String> {
    let (r_coords, p_coords) = super::ensemble::validate_and_align_endpoints(reactant, product)?;
    let stem = safe_stem(&reactant.name);
    let method = if input.method.trim().is_empty() {
        "B3LYP"
    } else {
        input.method.trim()
    };
    let basis = if input.basis.trim().is_empty() {
        "def2-SVP"
    } else {
        input.basis.trim()
    };
    let n_interior = n_images.saturating_sub(2).clamp(3, 17);
    if reactant.constraints.iter().any(|c| c.scan.is_some()) {
        return Err(
            "NEB / QST transition-state exports do not support coordinate scans. Remove scans before exporting."
                .into(),
        );
    }
    let frozen_indices: Vec<usize> = reactant
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();
    let any_frozen = !frozen_indices.is_empty();
    let frozen_internals: Vec<&super::structure::InternalConstraint> = reactant
        .constraints
        .iter()
        .filter(|c| c.scan.is_none())
        .collect();
    let has_internal_freezes = !frozen_internals.is_empty();

    let write_block = |coords: &[[f64; 3]]| -> String {
        let mut s = String::new();
        for (a, &xyz) in reactant.atoms.iter().zip(coords) {
            let _ = writeln!(
                s,
                "{:<2} {:>12.6} {:>12.6} {:>12.6}",
                a.element, xyz[0], xyz[1], xyz[2]
            );
        }
        s
    };

    let write_gaussian_block = |coords: &[[f64; 3]]| -> String {
        if !any_frozen {
            return write_block(coords);
        }
        let mut s = String::new();
        for (a, &xyz) in reactant.atoms.iter().zip(coords) {
            let flag = if a.frozen { -1 } else { 0 };
            let _ = writeln!(
                s,
                "{:<2} {:>2} {:>12.6} {:>12.6} {:>12.6}",
                a.element, flag, xyz[0], xyz[1], xyz[2]
            );
        }
        s
    };

    let shared_neb_box = || -> (super::structure::Lattice, [f64; 3]) {
        if let Some(cell) = reactant.cell {
            return (cell, [0.0; 3]);
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let ts_slice = ts_guess
            .filter(|g| g.len() == reactant.atoms.len())
            .unwrap_or(&[]);
        for &xyz in r_coords
            .iter()
            .chain(p_coords.iter())
            .chain(ts_slice.iter())
        {
            lo = [lo[0].min(xyz[0]), lo[1].min(xyz[1]), lo[2].min(xyz[2])];
            hi = [hi[0].max(xyz[0]), hi[1].max(xyz[1]), hi[2].max(xyz[2])];
        }
        let span = [
            (hi[0] - lo[0] + 12.0).max(12.0),
            (hi[1] - lo[1] + 12.0).max(12.0),
            (hi[2] - lo[2] + 12.0).max(12.0),
        ];
        let cell = super::structure::Lattice {
            vectors: [
                [span[0], 0.0, 0.0],
                [0.0, span[1], 0.0],
                [0.0, 0.0, span[2]],
            ],
        };
        let shift = [
            0.5 * (span[0] - (lo[0] + hi[0])),
            0.5 * (span[1] - (lo[1] + hi[1])),
            0.5 * (span[2] - (lo[2] + hi[2])),
        ];
        (cell, shift)
    };

    match input.format {
        InputFormat::Gaussian => {
            let (charge, mult) = input.electronic_state(reactant)?;
            for constraint in &frozen_internals {
                reactant.require_same_image(&constraint.atoms)?;
            }
            let has_ts = ts_guess.is_some_and(|g| g.len() == reactant.atoms.len());
            let qst = if has_ts { "QST3" } else { "QST2" };
            let extra = if input.extra.trim().is_empty() {
                String::new()
            } else {
                format!(" {}", input.extra.trim())
            };
            let opt_clause = if has_internal_freezes {
                format!("Opt=({qst},CalcFC,ModRedundant)")
            } else {
                format!("Opt=({qst},CalcFC) Freq")
            };
            let mut text = format!(
                "%nprocshared={}\n%mem={}GB\n%chk={stem}_{qst}.chk\n#p {method}/{basis} {opt_clause}{extra}\n\nReactant — ReShiki 3D Studio\n\n{charge} {mult}\n{}\nProduct — ReShiki 3D Studio\n\n{charge} {mult}\n{}",
                input.cores,
                input.memory_gb,
                write_gaussian_block(&r_coords),
                write_gaussian_block(&p_coords),
            );
            if let Some(ts) = ts_guess.filter(|g| g.len() == reactant.atoms.len()) {
                text.push_str(&format!(
                    "\nTS Guess — ReShiki 3D Studio\n\n{charge} {mult}\n{}",
                    write_gaussian_block(ts)
                ));
            }
            if has_internal_freezes {
                text.push('\n');
                for c in &frozen_internals {
                    let tag = match c.atoms.len() {
                        2 => "B",
                        3 => "A",
                        4 => "D",
                        _ => continue,
                    };
                    let ids: Vec<String> = c.atoms.iter().map(|i| (i + 1).to_string()).collect();
                    let _ = writeln!(text, "{tag} {} F", ids.join(" "));
                }
            }
            text.push('\n');
            Ok(vec![GeneratedFile::new(format!("{stem}_{qst}.gjf"), text)])
        }
        InputFormat::Orca => {
            let (charge, mult) = input.electronic_state(reactant)?;
            for constraint in &frozen_internals {
                reactant.require_same_image(&constraint.atoms)?;
            }
            let extra = if input.extra.trim().is_empty() {
                String::new()
            } else {
                format!(" {}", input.extra.trim())
            };
            let mut inp = format!(
                "! {method} {basis} NEB-TS Freq{extra}\n%pal nprocs {} end\n%neb\n  NEB_End_XYZFile \"{stem}_product.xyz\"\n  NImages {n_interior}\n",
                input.cores
            );
            let mut files = Vec::new();
            let mut prod_xyz = format!("{}\nProduct — ReShiki 3D Studio\n", reactant.atoms.len());
            prod_xyz.push_str(&write_block(&p_coords));

            if let Some(ts) = ts_guess.filter(|g| g.len() == reactant.atoms.len()) {
                inp.push_str(&format!("  NEB_TS_XYZFile \"{stem}_ts_guess.xyz\"\n"));
                let mut ts_xyz =
                    format!("{}\nTS Guess — ReShiki 3D Studio\n", reactant.atoms.len());
                ts_xyz.push_str(&write_block(ts));
                files.push(GeneratedFile::new(format!("{stem}_ts_guess.xyz"), ts_xyz));
            }
            inp.push_str("end\n");
            if any_frozen || has_internal_freezes {
                inp.push_str("%geom\n  Constraints\n");
                for &idx in &frozen_indices {
                    let _ = writeln!(inp, "    {{ C {idx} C }}");
                }
                for c in &frozen_internals {
                    let tag = match c.atoms.len() {
                        2 => "B",
                        3 => "A",
                        4 => "D",
                        _ => continue,
                    };
                    let ids: Vec<String> = c.atoms.iter().map(usize::to_string).collect();
                    let _ = writeln!(inp, "    {{ {tag} {} C }}", ids.join(" "));
                }
                inp.push_str("  end\nend\n");
            }
            inp.push_str(&format!(
                "\n* xyz {charge} {mult}\n{}*\n",
                write_block(&r_coords)
            ));
            let mut all = vec![
                GeneratedFile::new(format!("{stem}_neb.inp"), inp),
                GeneratedFile::new(format!("{stem}_product.xyz"), prod_xyz),
            ];
            all.extend(files);
            Ok(all)
        }
        InputFormat::Vasp => {
            if has_internal_freezes {
                return Err(
                    "VASP NEB export supports frozen atoms but not internal bond, angle, or dihedral constraints."
                        .into(),
                );
            }
            require_neutral_vasp(reactant)?;
            let (cell, shift) = shared_neb_box();
            let endpoint = |coords: &[[f64; 3]]| {
                vasp_sites(reactant, coords.iter().map(|&xyz| add3(xyz, shift)))
            };
            let start = endpoint(&r_coords);
            let end = endpoint(&p_coords);
            let warning = format!(
                "VASP NEB endpoint template. Add POTCAR and create {n_interior} interior images before running."
            );
            let encut = input.parsed_encut();
            let mut incar = format!(
                "# {warning}\nSYSTEM = {stem} CI-NEB\nENCUT = {encut}\nEDIFF = 1E-5\nEDIFFG = -0.05\nIBRION = 3\nPOTIM = 0.0\nIOPT = 3\nIMAGES = {n_interior}\nSPRING = -5.0\nLCLIMB = .TRUE.\nNSW = 200\n"
            );
            write_vasp_spin(&mut incar, &start);
            let mut incar = GeneratedFile::new("INCAR", incar);
            incar.warnings.push(warning);
            if reactant
                .atoms
                .iter()
                .zip(&product.atoms)
                .any(|(a, b)| a.magmom != b.magmom)
            {
                incar.warnings.push("The endpoints have different magnetic moments. The shared INCAR uses the reactant’s initial moments for every image.".into());
            }
            Ok(vec![
                incar,
                GeneratedFile::new(
                    "00_POSCAR",
                    vasp_poscar(reactant, input, cell, &start, false)?,
                ),
                GeneratedFile::new(
                    format!("{:02}_POSCAR", n_interior + 1),
                    vasp_poscar(reactant, input, cell, &end, false)?,
                ),
                vasp_kpoints(reactant, input, reactant.is_slab()),
            ])
        }
        InputFormat::QuantumEspresso => {
            if has_internal_freezes {
                return Err(
                    "Quantum ESPRESSO NEB export supports frozen atoms but not internal bond, angle, or dihedral constraints."
                        .into(),
                );
            }
            require_nonmagnetic_qe(reactant)?;
            require_nonmagnetic_qe(product)?;
            let ecutwfc_ry = (f64::from(input.parsed_encut()) / 13.6057).round() as u32;
            let (cell, shift) = shared_neb_box();
            let mut species: Vec<String> =
                reactant.atoms.iter().map(|a| a.element.clone()).collect();
            species.sort();
            species.dedup();
            let kmesh = export_kmesh(reactant, input.parsed_kspacing(), reactant.is_slab());
            let mut engine = String::new();
            let _ = writeln!(engine, "&CONTROL");
            let _ = writeln!(engine, "  prefix = '{stem}_neb',");
            let _ = writeln!(engine, "  pseudo_dir = './pseudo',");
            let _ = writeln!(engine, "/");
            let _ = writeln!(engine, "&SYSTEM");
            let _ = writeln!(engine, "  ibrav = 0,");
            let charge = reactant.total_charge();
            if charge != 0 {
                let _ = writeln!(engine, "  tot_charge = {charge},");
            }
            let _ = writeln!(engine, "  nat = {},", reactant.atoms.len());
            let _ = writeln!(engine, "  ntyp = {},", species.len());
            let _ = writeln!(engine, "  ecutwfc = {ecutwfc_ry}.0,");
            let _ = writeln!(engine, "  ecutrho = {}.0,", ecutwfc_ry * 8);
            let _ = writeln!(engine, "  occupations = 'smearing',");
            let _ = writeln!(engine, "  degauss = 0.01,");
            let _ = writeln!(engine, "/");
            let _ = writeln!(engine, "&ELECTRONS");
            let _ = writeln!(engine, "  conv_thr = 1.0d-8,");
            let _ = writeln!(engine, "/");
            let _ = writeln!(engine, "ATOMIC_SPECIES");
            for sym in &species {
                let _ = writeln!(
                    engine,
                    "  {sym:<3} {:8.4}  {sym}.UPF",
                    element_mass(sym, None)
                );
            }
            let _ = writeln!(engine, "CELL_PARAMETERS angstrom");
            for v in cell.vectors {
                let _ = writeln!(engine, " {:14.10} {:14.10} {:14.10}", v[0], v[1], v[2]);
            }
            let _ = writeln!(engine, "K_POINTS automatic");
            let _ = writeln!(engine, "  {} {} {} 0 0 0", kmesh[0], kmesh[1], kmesh[2]);
            let mut positions = String::new();
            let mut image = |name: &str, coords: &[[f64; 3]]| {
                let _ = writeln!(positions, "{name}");
                write_qe_positions(
                    &mut positions,
                    reactant,
                    input,
                    &cell,
                    coords.iter().map(|&xyz| add3(xyz, shift)),
                    false,
                )
            };
            image("FIRST_IMAGE", &r_coords)?;
            if let Some(ts) = ts_guess.filter(|g| g.len() == reactant.atoms.len()) {
                image("INTERMEDIATE_IMAGE", ts)?;
            }
            image("LAST_IMAGE", &p_coords)?;
            let text = format!(
                "BEGIN\nBEGIN_PATH_INPUT\n&PATH\n  string_method = 'neb'\n  nstep_path = 100\n  num_of_images = {n_images}\n  opt_scheme = 'broyden'\n  CI_scheme = 'auto'\n  path_thr = 0.05\n/\nEND_PATH_INPUT\nBEGIN_ENGINE_INPUT\n{engine}BEGIN_POSITIONS\n{positions}END_POSITIONS\nEND_ENGINE_INPUT\nEND\n",
            );
            let mut file = GeneratedFile::new(format!("{stem}_neb.in"), text);
            file.warn_qe_background(charge);
            Ok(vec![file])
        }
        InputFormat::Gamess | InputFormat::Xyz | InputFormat::AseMlip | InputFormat::ExtXyz => {
            let mut xyz = format!(
                "{}\nReactant — ReShiki 3D Studio\n{}",
                reactant.atoms.len(),
                write_block(&r_coords)
            );
            if let Some(ts) = ts_guess.filter(|g| g.len() == reactant.atoms.len()) {
                xyz.push_str(&format!(
                    "{}\nTS Guess — ReShiki 3D Studio\n{}",
                    reactant.atoms.len(),
                    write_block(ts)
                ));
            }
            xyz.push_str(&format!(
                "{}\nProduct — ReShiki 3D Studio\n{}",
                reactant.atoms.len(),
                write_block(&p_coords)
            ));
            Ok(vec![GeneratedFile::new(format!("{stem}_neb.xyz"), xyz)])
        }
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
        _ => QcProgram::Gaussian,
    };
    let (charge, multiplicity) = if input.format.is_molecular_qc() {
        input.electronic_state(structure)?
    } else {
        (
            structure.total_charge(),
            structure.recommended_multiplicity(),
        )
    };
    let Some(frame) = structure.to_qc_frame(charge, multiplicity) else {
        return Err("Could not build a valid molecular frame for QC export.".into());
    };

    // Build frozen-atom & internal-coordinate constraints/scans for ORCA.
    let mut extra = input.extra.trim().to_owned();
    let frozen_indices: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();
    let constrained = !frozen_indices.is_empty() || !structure.constraints.is_empty();
    let optimize = InputConfig::moves_atoms_qc_job(input.qc_job);
    if program == QcProgram::Gamess && optimize && constrained {
        return Err(
            "Studio cannot export frozen atoms, internal freezes or scans for GAMESS optimization. Choose Gaussian or ORCA to keep them.".into(),
        );
    }
    if optimize && matches!(program, QcProgram::Gaussian | QcProgram::Orca) {
        for constraint in &structure.constraints {
            structure.require_same_image(&constraint.atoms)?;
        }
    }
    let orca_constraints = program == QcProgram::Orca && constrained;
    if orca_constraints && input.includes_frozen_atoms() {
        if !extra.is_empty() {
            extra.push('\n');
        }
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

    // ORCA QM/MM block when ONIOM / QM-MM layers are assigned.
    let has_oniom = structure.has_oniom_layers();
    let mut orca_qmmm_block = String::new();
    if program == QcProgram::Orca && has_oniom {
        let qm_atoms: Vec<String> = structure
            .atoms
            .iter()
            .enumerate()
            .filter(|&(_, a)| a.layer == super::structure::OniomLayer::High)
            .map(|(i, _)| i.to_string())
            .collect();
        if !qm_atoms.is_empty() {
            let _ = writeln!(
                orca_qmmm_block,
                "%qmmm\n  QMAtoms {{ {} }} end\nend",
                qm_atoms.join(" ")
            );
            if !extra.is_empty() {
                extra.push('\n');
            }
            extra.push_str(&orca_qmmm_block);
        }
    }

    let omit_frequency = constrained
        && input.qc_job == QcJob::OptFreq
        && matches!(program, QcProgram::Orca | QcProgram::Gaussian);
    let settings = QcSettings {
        program,
        job: if program == QcProgram::Xyz {
            QcJob::SinglePoint
        } else if omit_frequency {
            QcJob::Optimize
        } else {
            input.qc_job
        },
        excited_states: input.excited_states.clone(),
        refinement: (input.qc_job == QcJob::TwoLevel).then(|| {
            let mut r = input
                .refinement
                .clone()
                .unwrap_or_else(|| Refinement::for_program(program));
            if !orca_qmmm_block.is_empty() && !r.extra.contains("%qmmm") {
                if !r.extra.trim().is_empty() {
                    r.extra.push('\n');
                }
                r.extra.push_str(&orca_qmmm_block);
            }
            r
        }),
        method: input.method.clone(),
        basis: input.basis.clone(),
        metal_basis: input.metal_basis.clone(),
        charge,
        multiplicity,
        cores: input.cores,
        memory_gb: input.memory_gb,
        title: format!("{} - ReShiki 3D Studio", structure.name),
        extra,
        solvation: input.solvation,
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
    let mut out = qc_input::write(&settings, &geometry, stem, "ReShiki 3D Studio")
        .map_err(|e| e.to_string())?;

    let mut main_text = out.main.text;
    if omit_frequency {
        out.warnings.push(format!(
            "{} frequency calculation omitted for a constrained optimization or scan.",
            input.format.label()
        ));
    } else if orca_constraints && !optimize {
        out.warnings
            .push("ORCA omitted freezes and scans. Choose Optimize to include them.".into());
    }
    // Format Gaussian coordinates compactly (5 decimals + optional `-1` freeze flag)
    // so every X/Y/Z column fits cleanly in the inspector preview without horizontal clipping.
    if program == QcProgram::Gaussian {
        if !optimize && !structure.constraints.is_empty() {
            out.warnings.push(
                "Gaussian omitted internal coordinate freezes and scans. Choose Optimize to include them.".into(),
            );
        }
        main_text =
            format_gaussian_coords(&main_text, structure, !frozen_indices.is_empty(), optimize);
        if has_oniom {
            main_text = apply_gaussian_oniom(&main_text, structure);
        }
    } else if program == QcProgram::Orca && has_oniom {
        main_text = apply_orca_qmmm_keyword(&main_text);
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

fn apply_orca_qmmm_keyword(raw: &str) -> String {
    let mut lines: Vec<String> = raw.lines().map(ToOwned::to_owned).collect();
    for line in &mut lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with('!') && !trimmed.contains("QMMM") {
            let indent = &line[..(line.len() - trimmed.len())];
            *line = format!("{indent}! QMMM {}", trimmed.trim_start_matches('!').trim());
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn apply_gaussian_oniom(raw: &str, structure: &Structure) -> String {
    let (_h, med_count, _l) = structure.layer_counts();
    let wrap_oniom = |high_level: &str| {
        if med_count > 0 {
            format!("ONIOM({high_level}:PM6:UFF)")
        } else {
            format!("ONIOM({high_level}:UFF)")
        }
    };

    let mut out = Vec::new();
    let mut blank_sections = 0_usize;
    let mut atom_idx = 0_usize;
    let mut seen_charge_mult = false;

    for line in raw.lines() {
        if line.trim().eq_ignore_ascii_case("--Link1--") {
            blank_sections = 0;
            atom_idx = 0;
            seen_charge_mult = false;
            out.push(line.to_owned());
            continue;
        }
        if line.trim().is_empty() {
            blank_sections += 1;
            out.push(line.to_owned());
            continue;
        }
        if blank_sections == 0 && line.trim_start().starts_with('#') {
            // Wrap the Gaussian writer's already-converted model-chemistry token
            // (e.g. `B3LYP/def2SVP` or basis-free `PM6`) inside `ONIOM(...)`.
            let tokens: Vec<&str> = line.split_whitespace().collect();
            let mut replaced = Vec::with_capacity(tokens.len());
            let mut wrapped = false;
            for (idx, &tok) in tokens.iter().enumerate() {
                if !wrapped
                    && ((idx == 1 && !tok.starts_with('#'))
                        || (idx > 1 && tok.contains('/') && !tok.contains('=')))
                {
                    replaced.push(wrap_oniom(tok));
                    wrapped = true;
                } else {
                    replaced.push(tok.to_owned());
                }
            }
            let joined = if wrapped {
                replaced.join(" ")
            } else {
                format!("{line} {}", wrap_oniom("B3LYP/def2SVP"))
            };
            out.push(joined);
            continue;
        }
        if blank_sections == 2 {
            if !seen_charge_mult {
                seen_charge_mult = true;
                out.push(line.to_owned());
                continue;
            }
            if let Some(atom) = structure.atoms.get(atom_idx) {
                atom_idx += 1;
                out.push(format!("{line} {}", atom.layer.gaussian_tag()));
                continue;
            }
        }
        out.push(line.to_owned());
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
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
    tokens.join(" ")
}

fn format_gaussian_coords(
    gjf: &str,
    structure: &Structure,
    include_freeze: bool,
    optimize: bool,
) -> String {
    let has_modred = optimize && !structure.constraints.is_empty();
    let mut modred_lines = String::new();
    if has_modred {
        for c in &structure.constraints {
            let tag = match c.atoms.len() {
                2 => "B",
                3 => "A",
                4 => "D",
                _ => continue,
            };
            let ids: Vec<String> = c.atoms.iter().map(|i| (i + 1).to_string()).collect();
            if let Some((steps, step_size)) = c.scan {
                let _ = writeln!(
                    modred_lines,
                    "{tag} {} S {steps} {step_size:.4}",
                    ids.join(" ")
                );
            } else {
                let _ = writeln!(modred_lines, "{tag} {} F", ids.join(" "));
            }
        }
    }

    let mut out =
        String::with_capacity(gjf.len() + structure.atoms.len() * 8 + modred_lines.len() + 64);
    let mut atom_idx = 0usize;
    let mut in_coords = false;
    let mut in_first_job = true;
    let mut modred_written = false;
    for line in gjf.lines() {
        if line.trim().eq_ignore_ascii_case("--Link1--") {
            if has_modred && !modred_written {
                if !out.ends_with("\n\n") {
                    out.push('\n');
                }
                out.push_str(&modred_lines);
                out.push('\n');
                modred_written = true;
            }
            in_first_job = false;
            in_coords = false;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if !in_coords {
            if in_first_job && has_modred && line.trim_start().starts_with('#') {
                out.push_str(&merge_gaussian_modredundant_route(line));
                out.push('\n');
                continue;
            }
            out.push_str(line);
            out.push('\n');
            if in_first_job {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() == 2
                    && parts.first().is_some_and(|p| p.parse::<i32>().is_ok())
                    && parts.get(1).is_some_and(|p| p.parse::<u32>().is_ok())
                {
                    in_coords = true;
                }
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
    if has_modred && !modred_written {
        if !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str(&modred_lines);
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

fn export_kmesh(structure: &Structure, kspacing: f64, is_slab: bool) -> [usize; 3] {
    let Some(recip) = structure.cell.and_then(|cell| cell.reciprocal()) else {
        return [1, 1, 1];
    };
    let mut mesh = recip.map(|vec| ((len3(vec) / kspacing).ceil() as usize).clamp(1, 24));
    if is_slab {
        mesh[2] = 1;
    }
    mesh
}

fn vasp_kpoints(structure: &Structure, input: &InputConfig, is_slab: bool) -> GeneratedFile {
    let kspacing = input.parsed_kspacing();
    let [a, b, c] = export_kmesh(structure, kspacing, is_slab);
    let title = if is_slab {
        format!("Automatic slab mesh (kspacing = {kspacing:.2} A^-1, k_c = 1 along vacuum)")
    } else {
        format!("Automatic mesh (kspacing = {kspacing:.2} A^-1)")
    };
    GeneratedFile::new(
        "KPOINTS",
        format!("{title}\n0\nGamma\n  {a}  {b}  {c}\n  0  0  0\n"),
    )
}

fn wrap_unit(x: f64) -> f64 {
    let w = x.rem_euclid(1.0);
    if w > 0.999_999 { 0.0 } else { w }
}

/// Both exporters constrain Cartesian axes. An oblique or rotated slab
/// cannot be treated as an XY sheet with vacuum along Z.
fn slab_for_export(structure: &Structure, task: ComputeTask) -> Result<bool, String> {
    let slab = structure.is_slab();
    if slab
        && task == ComputeTask::CellOpt
        && let Some(cell) = structure.cell
    {
        let [a, b, c] = cell.vectors;
        if [a[2], b[2], c[0], c[1]].iter().any(|v| v.abs() > 1e-7) {
            return Err("For slab cell relaxation, align the slab with the XY plane and the vacuum axis with Z, or choose a fixed-cell optimization.".into());
        }
    }
    Ok(slab)
}

fn require_neutral_vasp(structure: &Structure) -> Result<(), String> {
    let charge = structure.total_charge();
    if charge != 0 {
        return Err(format!(
            "The formal charges sum to {charge:+}. Studio needs POTCAR data to set VASP's electron count. Check imported charges or choose QE to export this net charge."
        ));
    }
    Ok(())
}

// POSCAR and MAGMOM must group sites in POTCAR order, keeping atom order within a species.
type VaspSites<'a> = BTreeMap<&'a str, Vec<(&'a Atom3, [f64; 3])>>;

fn vasp_sites(structure: &Structure, coords: impl Iterator<Item = [f64; 3]>) -> VaspSites<'_> {
    let mut sites = VaspSites::new();
    for (atom, xyz) in structure.atoms.iter().zip(coords) {
        sites.entry(&atom.element).or_default().push((atom, xyz));
    }
    sites
}

fn write_vasp_spin(incar: &mut String, sites: &VaspSites<'_>) {
    let moments = sites.values().flatten().map(|(atom, _)| atom.magmom);
    if moments.clone().any(|m| m.abs() > 1e-3) {
        let _ = writeln!(incar, "ISPIN  = 2");
        let values: Vec<_> = moments.map(|m| format!("{m:.2}")).collect();
        let _ = writeln!(incar, "MAGMOM = {}", values.join(" "));
    }
}

fn vasp_poscar(
    structure: &Structure,
    input: &InputConfig,
    cell: Lattice,
    by_element: &VaspSites<'_>,
    wrap: bool,
) -> Result<String, String> {
    let any_frozen = structure.frozen_count() > 0;
    let mut poscar = String::new();
    let _ = writeln!(poscar, "{} - ReShiki 3D Studio", structure.name);
    let _ = writeln!(poscar, "1.000000");
    for v in cell.vectors {
        let _ = writeln!(poscar, " {:14.10} {:14.10} {:14.10}", v[0], v[1], v[2]);
    }
    let elements: Vec<&str> = by_element.keys().copied().collect();
    let counts: Vec<String> = by_element.values().map(|v| v.len().to_string()).collect();
    let _ = writeln!(poscar, "  {}", elements.join("  "));
    let _ = writeln!(poscar, "  {}", counts.join("  "));
    if any_frozen {
        let _ = writeln!(poscar, "Selective dynamics");
    }
    let mode = if input.direct_coords {
        "Direct"
    } else {
        "Cartesian"
    };
    let _ = writeln!(poscar, "{mode}");
    for &(atom, xyz) in by_element.values().flatten() {
        let [x, y, z] = input.periodic_position(&cell, xyz, wrap)?;
        let flags = match (any_frozen, atom.frozen) {
            (false, _) => "",
            (_, true) => " F F F",
            _ => " T T T",
        };
        let _ = writeln!(poscar, " {x:14.10} {y:14.10} {z:14.10}{flags}");
    }
    Ok(poscar)
}

fn generate_vasp_bundle(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
) -> Result<Vec<GeneratedFile>, String> {
    let (ibrion, isif, nsw) = match compute.task {
        ComputeTask::SinglePoint => (-1, 2, 0),
        ComputeTask::Frequencies => {
            return Err(
                "VASP export does not support Freq / IR. Choose another task in Compute.".into(),
            );
        }
        ComputeTask::GeometryOpt | ComputeTask::Conformers | ComputeTask::Neb => {
            (2, 2, compute.max_steps())
        }
        ComputeTask::CellOpt => (2, 3, compute.max_steps()),
        ComputeTask::MolecularDynamics => (0, 2, compute.max_steps()),
    };
    let cell = effective_cell(structure);
    let sites = vasp_sites(structure, structure.atoms.iter().map(|a| a.xyz));
    let poscar = vasp_poscar(structure, input, cell, &sites, true)?;
    let elements: Vec<_> = sites.keys().copied().collect();
    let encut = input.parsed_encut();
    let mut incar = String::new();
    let _ = writeln!(incar, "# POTCAR order: {}", elements.join(" -> "));
    let _ = writeln!(incar, "SYSTEM = {} (ReShiki 3D Studio)", structure.name);
    let _ = writeln!(incar, "ENCUT  = {encut}");
    let _ = writeln!(incar, "PREC   = Accurate");
    let _ = writeln!(incar, "EDIFF  = 1E-6");
    if matches!(
        compute.task,
        ComputeTask::GeometryOpt | ComputeTask::CellOpt
    ) {
        let _ = writeln!(incar, "EDIFFG = -{}", compute.fmax());
    }
    let _ = writeln!(incar, "IBRION = {ibrion}");
    let _ = writeln!(incar, "ISIF   = {isif}");
    let is_slab = slab_for_export(structure, compute.task)?;
    let relax_slab = is_slab && compute.task == ComputeTask::CellOpt;
    if relax_slab {
        let _ = writeln!(
            incar,
            "# Use VASP 6.5.0 or newer to keep the slab vacuum fixed"
        );
        let _ = writeln!(incar, "LATTICE_CONSTRAINTS = .TRUE. .TRUE. .FALSE.");
    }
    let _ = writeln!(incar, "NSW    = {nsw}");
    let _ = writeln!(incar, "ISMEAR = 0");
    let _ = writeln!(incar, "SIGMA  = 0.05");
    write_vasp_spin(&mut incar, &sites);
    if compute.task == ComputeTask::MolecularDynamics {
        // Match Studio's Langevin friction of 0.01/fs for every species.
        let _ = writeln!(incar, "ISYM   = 0");
        let _ = writeln!(incar, "MDALGO = 3");
        let _ = writeln!(incar, "LANGEVIN_GAMMA = {}*10.0", elements.len());
        let _ = writeln!(incar, "TEBEG  = {}", compute.temp_k());
        let _ = writeln!(incar, "TEEND  = {}", compute.temp_k());
        let _ = writeln!(incar, "POTIM  = 1.0");
    }
    let _ = writeln!(incar, "LWAVE  = .FALSE.");
    let _ = writeln!(incar, "LCHARG = .FALSE.");

    let mut incar = GeneratedFile::new("INCAR", incar);
    if relax_slab {
        incar.warnings.push(
            "Use VASP 6.5.0 or newer for slab cell relaxation to keep the vacuum axis fixed."
                .into(),
        );
    }
    Ok(vec![
        GeneratedFile::new("POSCAR", poscar),
        incar,
        vasp_kpoints(structure, input, is_slab),
    ])
}

fn write_qe_positions(
    out: &mut String,
    structure: &Structure,
    input: &InputConfig,
    cell: &Lattice,
    coords: impl Iterator<Item = [f64; 3]>,
    wrap: bool,
) -> Result<(), String> {
    let units = if input.direct_coords {
        "crystal"
    } else {
        "angstrom"
    };
    let _ = writeln!(out, "ATOMIC_POSITIONS {units}");
    let any_frozen = structure.frozen_count() > 0;
    for (atom, xyz) in structure.atoms.iter().zip(coords) {
        let [x, y, z] = input.periodic_position(cell, xyz, wrap)?;
        let flags = match (any_frozen, atom.frozen) {
            (false, _) => "",
            (_, true) => " 0 0 0",
            _ => " 1 1 1",
        };
        let _ = writeln!(
            out,
            " {:<2} {x:14.10} {y:14.10} {z:14.10}{flags}",
            atom.element
        );
    }
    Ok(())
}

fn require_nonmagnetic_qe(structure: &Structure) -> Result<(), String> {
    if structure.atoms.iter().any(|atom| atom.magmom != 0.0) {
        return Err(
            "Studio cannot export initial magnetic moments to QE. Use VASP for a neutral cell or clear the moments for a nonmagnetic calculation.".into(),
        );
    }
    Ok(())
}

fn generate_qe_input(
    structure: &Structure,
    input: &InputConfig,
    compute: &ComputeConfig,
    stem: &str,
) -> Result<GeneratedFile, String> {
    let calc = match compute.task {
        ComputeTask::SinglePoint => "scf",
        ComputeTask::Frequencies => {
            return Err(
                "QE export does not support Freq / IR. Choose another task in Compute.".into(),
            );
        }
        ComputeTask::GeometryOpt | ComputeTask::Conformers | ComputeTask::Neb => "relax",
        ComputeTask::CellOpt => "vc-relax",
        ComputeTask::MolecularDynamics => "md",
    };
    require_nonmagnetic_qe(structure)?;
    let cell = effective_cell(structure);
    let mut species: Vec<String> = structure.atoms.iter().map(|a| a.element.clone()).collect();
    species.sort();
    species.dedup();
    let ecutwfc_ry = (f64::from(input.parsed_encut()) / 13.6057).round() as u32;
    let is_slab = slab_for_export(structure, compute.task)?;
    let kmesh = export_kmesh(structure, input.parsed_kspacing(), is_slab);

    let mut out = String::new();
    let _ = writeln!(out, "&CONTROL");
    let _ = writeln!(out, "  calculation = '{calc}',");
    if calc != "scf" {
        let _ = writeln!(out, "  nstep = {},", compute.max_steps());
    }
    if matches!(calc, "relax" | "vc-relax") {
        // One Rydberg is half a Hartree. pw.x tests force components in Ry/bohr.
        let threshold = 2.0 * compute.fmax() / super::compute::EV_PER_ANG_PER_HA_BOHR;
        let _ = writeln!(out, "  forc_conv_thr = {threshold:.12e},");
    }
    if calc == "md" {
        // pw.x takes time in Rydberg atomic units. Studio uses a 1 fs step.
        let _ = writeln!(out, "  dt = 20.67069,");
    }
    let _ = writeln!(out, "  prefix = '{stem}',");
    let _ = writeln!(out, "  pseudo_dir = './pseudo',");
    let _ = writeln!(out, "  tprnfor = .true.,");
    let _ = writeln!(out, "  tstress = .true.,");
    let _ = writeln!(out, "/");
    let _ = writeln!(out, "&SYSTEM");
    let _ = writeln!(out, "  ibrav = 0,");
    let charge = structure.total_charge();
    if charge != 0 {
        let _ = writeln!(out, "  tot_charge = {charge},");
    }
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
        let _ = writeln!(out, "&IONS");
        if calc == "md" {
            let _ = writeln!(out, "  ion_temperature = 'svr',");
            let _ = writeln!(out, "  tempw = {},", compute.temp_k());
            let _ = writeln!(out, "  nraise = 100,");
        }
        let _ = writeln!(out, "/");
    }
    if calc == "vc-relax" {
        let _ = writeln!(out, "&CELL");
        if is_slab {
            let _ = writeln!(out, "  cell_dofree = '2Dxy',");
        }
        let _ = writeln!(out, "/");
    }
    let _ = writeln!(out, "ATOMIC_SPECIES");
    for sym in &species {
        let _ = writeln!(out, "  {sym:<3} {:8.4}  {sym}.UPF", element_mass(sym, None));
    }
    let _ = writeln!(out, "CELL_PARAMETERS angstrom");
    for v in cell.vectors {
        let _ = writeln!(out, " {:14.10} {:14.10} {:14.10}", v[0], v[1], v[2]);
    }
    write_qe_positions(
        &mut out,
        structure,
        input,
        &cell,
        structure.atoms.iter().map(|a| a.xyz),
        true,
    )?;
    if is_slab {
        let _ = writeln!(out, "# Slab detected: k_c = 1 along vacuum");
    }
    let _ = writeln!(out, "K_POINTS automatic");
    let _ = writeln!(out, "  {} {} {}  0 0 0", kmesh[0], kmesh[1], kmesh[2]);

    let mut file = GeneratedFile::new(format!("{stem}.pw.in"), out);
    file.warn_qe_background(charge);
    if matches!(calc, "relax" | "vc-relax") {
        file.warnings.push("QE applies the force threshold to individual components and also checks energy convergence.".into());
    }
    if calc == "md" {
        file.warnings.push(
            "QE uses stochastic velocity rescaling with a 100 fs time constant. Studio uses Langevin dynamics.".into()
        );
    }
    Ok(file)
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

/// Write the whole trajectory, retaining per-frame cells and measured data.
pub(super) fn trajectory_xyz(
    structure: &Structure,
    frames: &[super::compute::TrajectoryFrame],
) -> String {
    let mut out = String::new();
    for frame in frames {
        let _ = writeln!(out, "{}", frame.coords.len());
        if let Some(cell) = frame.cell.or(structure.cell) {
            let [[a, b, c], [d, e, f], [g, h, i]] = cell.vectors;
            let _ = write!(
                out,
                "Lattice=\"{a} {b} {c} {d} {e} {f} {g} {h} {i}\" pbc=\"T T T\" "
            );
        }
        out.push_str("Properties=species:S:1:pos:R:3");
        let forces = frame.forces.len() == frame.coords.len();
        if forces {
            out.push_str(":forces:R:3");
        }
        if let Some(energy) = frame.energy_ev {
            let _ = write!(out, " energy={energy}");
        }
        out.push('\n');
        for (i, (atom, [x, y, z])) in structure.atoms.iter().zip(&frame.coords).enumerate() {
            if let Some(mass) = atom.isotope {
                let _ = write!(out, "{mass}");
            }
            let _ = write!(out, "{} {x} {y} {z}", atom.element);
            if forces && let Some([fx, fy, fz]) = frame.forces.get(i) {
                let _ = write!(out, " {fx} {fy} {fz}");
            }
            out.push('\n');
        }
    }
    out
}

pub(super) fn safe_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if ('₀'..='₉').contains(&c) {
                char::from(b'0' + (c as u32 - '₀' as u32) as u8)
            } else if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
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
    fn ase_script_export_is_unavailable_but_extxyz_preserves_periodicity() {
        let structure = Structure::preset(Preset::Pt111Slab);
        let mut input = InputConfig {
            format: InputFormat::AseMlip,
            ..InputConfig::default()
        };
        let mut compute = ComputeConfig::default();
        for task in [
            ComputeTask::SinglePoint,
            ComputeTask::GeometryOpt,
            ComputeTask::CellOpt,
            ComputeTask::MolecularDynamics,
            ComputeTask::Frequencies,
        ] {
            compute.task = task;
            let err = generate_files(&structure, &input, &compute).unwrap_err();
            assert!(err.contains("ASE calculator") && err.contains("extXYZ"));
        }

        input.format = InputFormat::ExtXyz;
        let files = generate_files(&structure, &input, &compute).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].name.ends_with(".extxyz"));
        assert!(files[0].text.contains("Lattice="));
        assert!(files[0].text.contains(r#"pbc="T T T""#));
    }

    #[test]
    fn gaussian_single_point_omits_internal_constraints_without_changing_the_job() {
        let mut structure = Structure::preset(Preset::Ethanol);
        let mut input = InputConfig {
            qc_job: QcJob::SinglePoint,
            ..InputConfig::default()
        };
        let compute = ComputeConfig::default();
        let baseline = generate_files(&structure, &input, &compute).unwrap();
        assert!(structure.toggle_internal_freeze(&[0, 1]));
        assert!(structure.set_internal_scan(&[0, 1, 2], 5, 1.0));
        let files = generate_files(&structure, &input, &compute).unwrap();
        assert_eq!(files[0].text, baseline[0].text);
        assert!(
            files[0]
                .warnings
                .iter()
                .any(|w| w.contains("freezes and scans"))
        );

        input.qc_job = QcJob::Optimize;
        let files = generate_files(&structure, &input, &compute).unwrap();
        assert!(files[0].text.contains("Opt=(ModRedundant,Tight)"));
        assert!(files[0].text.contains("B 1 2 F"));
        assert!(files[0].text.contains("A 1 2 3 S 5 1.0000"));
    }

    #[test]
    fn periodic_exports_reject_frequencies_and_keep_single_points() {
        let structure = Structure::preset(Preset::NaCl);
        for format in [InputFormat::Vasp, InputFormat::QuantumEspresso] {
            let input = InputConfig {
                format,
                ..InputConfig::default()
            };
            let mut compute = ComputeConfig {
                task: ComputeTask::Frequencies,
                ..ComputeConfig::default()
            };
            let err = generate_files(&structure, &input, &compute).unwrap_err();
            assert!(err.contains(format.label()) && err.contains("Freq / IR"));

            compute.task = ComputeTask::SinglePoint;
            let files = generate_files(&structure, &input, &compute).unwrap();
            if format == InputFormat::Vasp {
                assert!(files[1].text.contains("IBRION = -1"));
                assert!(files[1].text.contains("NSW    = 0"));
            } else {
                assert!(files[0].text.contains("calculation = 'scf'"));
            }
        }
    }

    #[test]
    fn orca_only_exports_constraints_for_optimization_and_warns_on_omissions() {
        let mut s = Structure::preset(Preset::Ethanol);
        let mut input = InputConfig {
            format: InputFormat::Orca,
            qc_job: QcJob::SinglePoint,
            ..Default::default()
        };
        let compute = ComputeConfig::default();
        let sp = generate_files(&s, &input, &compute).unwrap();
        s.atoms[0].frozen = true;
        assert!(s.set_internal_scan(&[1, 2], 3, 0.1));
        assert!(!input.includes_frozen_atoms());
        let constrained = generate_files(&s, &input, &compute).unwrap();
        assert_eq!(constrained[0].text, sp[0].text);
        assert!(
            constrained[0]
                .warnings
                .iter()
                .any(|w| w.contains("omitted freezes"))
        );
        input.qc_job = QcJob::OptFreq;
        assert!(input.includes_frozen_atoms());
        let opt_freq = generate_files(&s, &input, &compute).unwrap();
        input.qc_job = QcJob::Optimize;
        let opt = generate_files(&s, &input, &compute).unwrap();
        assert!(opt[0].text.contains("Constraints") && opt[0].text.contains("Scan"));
        assert_eq!(opt_freq[0].text, opt[0].text);
        assert!(opt_freq[0].warnings.iter().any(|w| w.contains("frequency")));
    }

    #[test]
    fn gamess_refuses_optimizations_that_would_drop_constraints() {
        let mut s = Structure::preset(Preset::Ethanol);
        let export = |s: &Structure, qc_job| {
            let mut cfg = InputConfig::default();
            cfg.set_format(InputFormat::Gamess, &[]).unwrap();
            cfg.qc_job = qc_job;
            generate_files(s, &cfg, &ComputeConfig::default())
        };
        export(&s, QcJob::Optimize).unwrap();
        s.atoms[0].frozen = true;
        for job in [QcJob::Optimize, QcJob::OptFreq] {
            assert!(export(&s, job).unwrap_err().contains("GAMESS"));
        }
        s.atoms[0].frozen = false;
        assert!(s.toggle_internal_freeze(&[0, 1]));
        assert!(export(&s, QcJob::OptFreq).unwrap_err().contains("freezes"));
        assert!(s.set_internal_scan(&[0, 1], 5, 0.1));
        assert!(export(&s, QcJob::Optimize).unwrap_err().contains("scans"));
        export(&s, QcJob::SinglePoint).unwrap();
    }

    #[test]
    fn charged_cells_are_explicit_in_qe_and_refused_without_vasp_electron_counts() {
        let mut s = Structure::preset(Preset::Silicon);
        let compute = ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        };
        let export = |s: &Structure, format| {
            generate_files(
                s,
                &InputConfig {
                    format,
                    ..Default::default()
                },
                &compute,
            )
        };
        for charge in [-1, 1] {
            s.atoms[0].charge = charge;
            let qe = export(&s, InputFormat::QuantumEspresso).unwrap();
            assert!(qe[0].text.contains(&format!("tot_charge = {charge},")));
            assert!(qe[0].warnings.iter().any(|w| w.contains("background")));
            assert!(
                export(&s, InputFormat::Vasp)
                    .unwrap_err()
                    .contains("POTCAR")
            );
        }
        s.atoms[1].charge = -1;
        export(&s, InputFormat::Vasp).unwrap();
        assert!(
            !export(&s, InputFormat::QuantumEspresso).unwrap()[0]
                .text
                .contains("tot_charge")
        );
    }

    #[test]
    fn constrained_opt_freq_warns_and_omits_frequencies_for_both_molecular_formats() {
        let mut s = Structure::preset(Preset::Ethanol);
        for internal in [false, true] {
            s.atoms[0].frozen = !internal;
            if internal {
                assert!(s.toggle_internal_freeze(&[0, 1]));
            }
            for format in [InputFormat::Gaussian, InputFormat::Orca] {
                let mut input = InputConfig {
                    format,
                    qc_job: QcJob::OptFreq,
                    ..Default::default()
                };
                let compute = ComputeConfig::default();
                let files = generate_files(&s, &input, &compute).unwrap();
                input.qc_job = QcJob::Optimize;
                let opt = generate_files(&s, &input, &compute).unwrap();
                assert_eq!(files[0].text, opt[0].text);
                assert!(
                    files[0]
                        .warnings
                        .iter()
                        .any(|w| w.contains("frequency calculation omitted"))
                );
            }
        }
    }

    #[test]
    fn cell_relaxation_cannot_use_molecular_padding_as_a_crystal() {
        let molecule = Structure::preset(Preset::Ethanol);
        let mut compute = ComputeConfig {
            task: ComputeTask::CellOpt,
            ..Default::default()
        };
        for format in [InputFormat::Vasp, InputFormat::QuantumEspresso] {
            let input = InputConfig {
                format,
                ..Default::default()
            };
            compute.task = ComputeTask::CellOpt;
            assert!(
                generate_files(&molecule, &input, &compute)
                    .unwrap_err()
                    .contains("Enable a unit cell")
            );
            compute.task = ComputeTask::GeometryOpt;
            generate_files(&molecule, &input, &compute).unwrap();
        }
    }

    #[test]
    fn thin_miller_slab_keeps_its_vacuum_in_both_periodic_exports() {
        for (h, k, l) in [(1, 0, 0), (1, 1, 1)] {
            let mut slab = Structure::preset(Preset::NaCl);
            slab.cleave_miller_slab(h, k, l, 1, 4.).unwrap();
            assert!(slab.is_slab());
            let compute = ComputeConfig {
                task: ComputeTask::CellOpt,
                ..Default::default()
            };
            for (format, index, tag) in [
                (InputFormat::Vasp, 1, "LATTICE_CONSTRAINTS"),
                (InputFormat::QuantumEspresso, 0, "cell_dofree"),
            ] {
                let input = InputConfig {
                    format,
                    ..Default::default()
                };
                let files = generate_files(&slab, &input, &compute).unwrap();
                assert!(files[index].text.contains(tag));
            }
        }
    }

    #[test]
    fn periodic_exports_preserve_oblique_lattice_and_fractional_precision() {
        let slab = Structure::preset(Preset::Pt111Slab);
        let cell = slab.cell.unwrap();
        let y = cell.vectors[1][1];
        let z = cell.fractional(slab.atoms[0].xyz).unwrap()[2];
        for format in [InputFormat::Vasp, InputFormat::QuantumEspresso] {
            let input = InputConfig {
                format,
                ..Default::default()
            };
            let files = generate_files(&slab, &input, &ComputeConfig::default()).unwrap();
            let values: Vec<f64> = files[0]
                .text
                .split_whitespace()
                .filter_map(|v| v.parse().ok())
                .collect();
            for expected in [y, z] {
                assert!(
                    values.iter().any(|v| (v - expected).abs() < 1e-9),
                    "{format:?}: {expected}"
                );
            }
        }
    }

    #[test]
    fn small_force_targets_survive_export_in_the_solver_units() {
        let s = Structure::preset(Preset::NaCl);
        for task in [ComputeTask::GeometryOpt, ComputeTask::CellOpt] {
            let compute = ComputeConfig {
                task,
                fmax_input: "0.0001".into(),
                ..Default::default()
            };
            for (format, index, tag, expected) in [
                (InputFormat::Vasp, 1, "EDIFFG", -0.0001),
                (
                    InputFormat::QuantumEspresso,
                    0,
                    "forc_conv_thr",
                    0.0001 * 0.529177210903 / 13.605693122994,
                ),
            ] {
                let input = InputConfig {
                    format,
                    ..Default::default()
                };
                let files = generate_files(&s, &input, &compute).unwrap();
                let value = files[index]
                    .text
                    .lines()
                    .find(|line| line.trim_start().starts_with(tag))
                    .unwrap()
                    .split_once('=')
                    .unwrap()
                    .1
                    .trim()
                    .trim_end_matches(',')
                    .parse::<f64>()
                    .unwrap();
                assert!((value - expected).abs() < 1e-13, "{tag} = {value}");
            }
        }
    }

    #[test]
    fn slab_cell_exports_fix_the_vacuum_axis_only_for_aligned_slabs() {
        let slab = Structure::preset(Preset::Pt111Slab);
        let bulk = Structure::preset(Preset::NaCl);
        for (format, index, tag) in [
            (
                InputFormat::Vasp,
                1,
                "LATTICE_CONSTRAINTS = .TRUE. .TRUE. .FALSE.",
            ),
            (InputFormat::QuantumEspresso, 0, "cell_dofree = '2Dxy'"),
        ] {
            let input = InputConfig {
                format,
                ..Default::default()
            };
            let mut compute = ComputeConfig {
                task: ComputeTask::CellOpt,
                ..Default::default()
            };
            let files = generate_files(&slab, &input, &compute).unwrap();
            assert!(files[index].text.contains(tag));
            if format == InputFormat::Vasp {
                assert!(files[index].warnings.iter().any(|w| w.contains("6.5.0")));
            }
            let files = generate_files(&bulk, &input, &compute).unwrap();
            assert!(!files[index].text.contains(tag));

            let mut tilted = slab.clone();
            tilted.cell.as_mut().unwrap().vectors[2][0] = 4.;
            assert!(
                generate_files(&tilted, &input, &compute)
                    .unwrap_err()
                    .contains("XY plane")
            );
            compute.task = ComputeTask::GeometryOpt;
            let files = generate_files(&tilted, &input, &compute).unwrap();
            assert!(!files[index].text.contains(tag));
        }
    }

    #[test]
    fn periodic_dynamics_preserves_steps_and_temperature() {
        let s = Structure::preset(Preset::NaCl);
        let compute = ComputeConfig {
            task: ComputeTask::MolecularDynamics,
            steps_input: "37".into(),
            temp_k_input: "425.5".into(),
            ..Default::default()
        };
        let export = |format| {
            generate_files(
                &s,
                &InputConfig {
                    format,
                    ..Default::default()
                },
                &compute,
            )
            .unwrap()
        };
        let vasp = export(InputFormat::Vasp);
        let incar = &vasp[1].text;
        for tag in [
            "NSW    = 37",
            "TEBEG  = 425.5",
            "TEEND  = 425.5",
            "ISYM   = 0",
            "MDALGO = 3",
            "LANGEVIN_GAMMA = 2*10.0",
        ] {
            assert!(incar.contains(tag), "{tag}");
        }
        let qe = export(InputFormat::QuantumEspresso);
        for tag in [
            "nstep = 37,",
            "tempw = 425.5,",
            "ion_temperature = 'svr'",
            "dt = 20.67069,",
            "nraise = 100,",
        ] {
            assert!(qe[0].text.contains(tag), "{tag}");
        }
    }

    #[test]
    fn periodic_exports_reject_internal_freezes_and_scans_when_atoms_move() {
        for format in [InputFormat::Vasp, InputFormat::QuantumEspresso] {
            let input = InputConfig {
                format,
                ..InputConfig::default()
            };
            let mut structure = Structure::preset(Preset::NaCl);
            structure.atoms[0].frozen = true;
            let mut compute = ComputeConfig::default();
            let files = generate_files(&structure, &input, &compute).unwrap();
            if format == InputFormat::Vasp {
                assert!(files[0].text.contains("F F F"));
            } else {
                assert!(files[0].text.lines().any(|line| {
                    line.trim_start().starts_with("Na ") && line.ends_with(" 0 0 0")
                }));
            }

            assert!(structure.toggle_internal_freeze(&[0, 4]));
            for task in [
                ComputeTask::GeometryOpt,
                ComputeTask::CellOpt,
                ComputeTask::MolecularDynamics,
            ] {
                compute.task = task;
                let err = generate_files(&structure, &input, &compute).unwrap_err();
                assert!(err.contains(format.label()) && err.contains("freezes"));
            }

            // A scan replaces the freeze on this bond.
            assert!(structure.set_internal_scan(&[0, 4], 5, 0.1));
            compute.task = ComputeTask::GeometryOpt;
            let err = generate_files(&structure, &input, &compute).unwrap_err();
            assert!(err.contains(format.label()) && err.contains("scans"));
            compute.task = ComputeTask::SinglePoint;
            generate_files(&structure, &input, &compute).unwrap();
        }
    }

    #[test]
    fn qe_rejects_nonzero_atomic_moments_even_when_they_cancel() {
        let mut structure = Structure::preset(Preset::NaCl);
        let input = InputConfig {
            format: InputFormat::QuantumEspresso,
            ..InputConfig::default()
        };
        let compute = ComputeConfig::default();
        structure.atoms[0].magmom = 2.0;
        structure.atoms[1].magmom = -2.0;
        let err = generate_files(&structure, &input, &compute).unwrap_err();
        assert!(err.contains("QE") && err.contains("magnetic moments"));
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
            let mut input = InputConfig::default();
            input.set_format(format, &[]).unwrap();
            input.qc_job = QcJob::SinglePoint;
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

        for format in [
            InputFormat::Orca,
            InputFormat::Gamess,
            InputFormat::Vasp,
            InputFormat::QuantumEspresso,
            InputFormat::ExtXyz,
        ] {
            let file = export(format);
            assert!(
                file.warnings
                    .iter()
                    .any(|w| w.to_lowercase().contains("isotope")),
                "{format:?}"
            );
        }
    }

    #[test]
    fn qc_presets_switch_cleanly_across_gaussian_orca_and_gamess() {
        let s = Structure::preset(Preset::Ethanol);
        let compute = ComputeConfig::default();
        let mut cfg = InputConfig::default();
        assert_eq!(cfg.preset_name.as_deref(), Some("Optimize + check minimum"));
        assert_eq!(cfg.method, "B3LYP-D3BJ");
        assert_eq!(cfg.basis, "def2-SVP");

        cfg.set_format(InputFormat::Orca, &[]).unwrap();
        assert_eq!(cfg.preset_name.as_deref(), Some("Optimize + check minimum"));
        assert_eq!(cfg.method, "r2SCAN-3c");
        let orca_opt = generate_files(&s, &cfg, &compute).expect("orca preset");
        assert!(orca_opt[0].text.contains("r2SCAN-3c"));

        let orca_refine = templates_for(InputFormat::Orca, &[])
            .into_iter()
            .find(|t| t.0.name == "Refine electronic energy")
            .expect("orca refine preset");
        cfg.apply_template(&orca_refine.0);
        assert!(cfg.extra.contains("RIJCOSX"));
        let orca_sp = generate_files(&s, &cfg, &compute).expect("orca refine");
        assert!(orca_sp[0].text.contains("wB97M-V"));
        assert!(orca_sp[0].text.contains("RIJCOSX"));

        cfg.set_format(InputFormat::Gamess, &[]).unwrap();
        assert_eq!(cfg.basis, "cc-pVTZ");
        let gamess = generate_files(&s, &cfg, &compute).expect("gamess preset");
        assert!(gamess[0].text.contains("$CONTRL"));

        let mut custom = orca_refine.0.clone();
        custom.name = "My Custom ORCA".into();
        custom.only = Some(QcProgram::Orca);
        let orca_list = templates_for(InputFormat::Orca, std::slice::from_ref(&custom));
        assert!(orca_list.iter().any(|t| t.0.name == "My Custom ORCA"));
        let gauss_list = templates_for(InputFormat::Gaussian, &[custom]);
        assert!(!gauss_list.iter().any(|t| t.0.name == "My Custom ORCA"));

        // Switching ORCA B3LYP -> Gaussian must fail without mutating format.
        let mut b3lyp_cfg = InputConfig::default();
        b3lyp_cfg.set_format(InputFormat::Orca, &[]).unwrap();
        b3lyp_cfg.preset_name = None;
        b3lyp_cfg.method = "B3LYP".into();
        let err = b3lyp_cfg.set_format(InputFormat::Gaussian, &[]);
        assert!(err.is_err());
        assert_eq!(b3lyp_cfg.format, InputFormat::Orca);

        // GAMESS TransitionState must also reject frozen atoms.
        let mut frozen = Structure::preset(Preset::Ethanol);
        frozen.atoms[0].frozen = true;
        let mut gamess_ts = InputConfig::default();
        gamess_ts.set_format(InputFormat::Gamess, &[]).unwrap();
        gamess_ts.qc_job = QcJob::TransitionState;
        assert!(generate_files(&frozen, &gamess_ts, &compute).is_err());

        // Gaussian TwoLevel with internal freeze places ModRedundant constraints before --Link1--.
        let mut constrained = Structure::preset(Preset::Ethanol);
        assert!(constrained.toggle_internal_freeze(&[0, 1]));
        let two_level = InputConfig {
            qc_job: QcJob::TwoLevel,
            refinement: Some(Refinement {
                method: "wB97X-D".into(),
                basis: "def2-TZVP".into(),
                extra: String::new(),
            }),
            ..InputConfig::default()
        };
        let files = generate_files(&constrained, &two_level, &compute).expect("gaussian two-level");
        let text = &files[0].text;
        let link1_pos = text.find("--Link1--").expect("Link1 separator");
        let constraint_pos = text.find("B 1 2 F").expect("ModRedundant freeze line");
        assert!(
            constraint_pos < link1_pos,
            "ModRedundant lines must appear before --Link1--:\n{text}"
        );
        assert!(
            !text[link1_pos..].contains("ModRedundant"),
            "Refinement job after --Link1-- must not receive ModRedundant:\n{text}"
        );
    }

    #[test]
    fn vasp_neb_preserves_a_periodic_hop_and_poscar_spin_order() {
        let mut reactant = Structure::empty();
        // Deliberately reverse POSCAR order. The carbon anchors the diffusion path.
        reactant.add_atom("O", [1.0, 1.0, 0.0], None);
        reactant.add_atom("C", [0.0; 3], None);
        reactant.cell = Some(Lattice {
            vectors: [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]],
        });
        reactant.atoms[0].magmom = -1.5;
        reactant.atoms[1].magmom = 1.5;
        reactant.atoms[1].frozen = true;
        let mut product = reactant.clone();
        product.atoms[0].xyz[0] += 4.0;
        let mut input = InputConfig {
            format: InputFormat::Vasp,
            // Incomplete molecular fields are hidden for periodic codes.
            charge: "-".into(),
            multiplicity: "0".into(),
            ..Default::default()
        };
        let band = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
        let single = generate_files(&product, &input, &ComputeConfig::default()).unwrap();
        let names: Vec<_> = band.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["INCAR", "00_POSCAR", "06_POSCAR", "KPOINTS"]);
        assert!(band[0].text.contains("IMAGES = 5"));
        assert!(band[0].warnings.iter().any(|warning| {
            warning.contains("endpoint template")
                && warning.contains("5 interior images")
                && band[0].text.contains(warning)
        }));
        for incar in [&band[0], &single[1]] {
            assert!(incar.text.contains("ISPIN  = 2"));
            assert!(incar.text.contains("MAGMOM = 1.50 -1.50"));
        }
        fn oxygen_x(poscar: &str, mode: &str) -> f64 {
            let mut rows = poscar.lines().skip(5);
            assert_eq!(rows.next().unwrap().trim(), "C  O");
            assert_eq!(rows.next().unwrap().trim(), "1  1");
            assert_eq!(rows.next(), Some("Selective dynamics"));
            assert_eq!(rows.next(), Some(mode));
            assert!(rows.next().unwrap().ends_with("F F F"));
            let oxygen = rows.next().unwrap();
            assert!(oxygen.ends_with("T T T"));
            oxygen.split_whitespace().next().unwrap().parse().unwrap()
        }
        assert_eq!(oxygen_x(&band[1].text, "Direct"), 0.25);
        assert_eq!(oxygen_x(&band[2].text, "Direct"), 1.25);
        assert_eq!(oxygen_x(&single[0].text, "Direct"), 0.25);
        input.direct_coords = false;
        let cart = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
        assert_eq!(oxygen_x(&cart[1].text, "Cartesian"), 1.0);
        assert_eq!(oxygen_x(&cart[2].text, "Cartesian"), 5.0);
        assert_eq!(cart[0].warnings.len(), 1);
        product.atoms[0].magmom = -0.25;
        let different = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
        assert!(different[0].text.contains("MAGMOM = 1.50 -1.50"));
        assert!(
            different[0]
                .warnings
                .iter()
                .any(|w| w.contains("different magnetic moments"))
        );
    }

    #[test]
    fn vasp_neb_checks_both_endpoint_charges_independently_of_qc_overrides() {
        let input = InputConfig {
            format: InputFormat::Vasp,
            charge: "0".into(),
            ..Default::default()
        };
        let mut reactant = Structure::preset(Preset::Silicon);
        let mut product = reactant.clone();
        product.atoms[1].xyz[0] += 0.2;
        product.atoms[0].charge = 1;
        assert!(generate_neb_files(&reactant, &product, None, &input, 7).is_err());
        for charge in [-1, 1] {
            reactant.atoms[0].charge = charge;
            product.atoms[0].charge = charge;
            let err = generate_neb_files(&reactant, &product, None, &input, 7).unwrap_err();
            let single = generate_files(&reactant, &input, &ComputeConfig::default()).unwrap_err();
            assert_eq!(err, single);
            assert!(err.contains("POTCAR"));
        }
        reactant.atoms[1].charge = -1;
        product.atoms[1].charge = -1;
        let band = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
        assert!(!band[0].text.contains("ISPIN"));
        assert!(!band[0].text.contains("MAGMOM"));
    }

    #[test]
    fn qe_neb_preserves_charge_without_silently_discarding_site_moments() {
        let input = InputConfig {
            format: InputFormat::QuantumEspresso,
            ..Default::default()
        };
        let mut reactant = Structure::preset(Preset::Silicon);
        let mut product = reactant.clone();
        product.atoms[1].xyz[0] += 0.2;
        reactant.atoms[0].charge = -1;
        product.atoms[0].charge = -1;
        let charged = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
        assert!(charged[0].text.contains("tot_charge = -1,"));
        assert!(charged[0].warnings.iter().any(|w| w.contains("background")));
        for (r, p) in [(1.0, 0.0), (0.0, 1.0)] {
            reactant.atoms[0].magmom = r;
            product.atoms[0].magmom = p;
            let err = generate_neb_files(&reactant, &product, None, &input, 7).unwrap_err();
            assert!(err.contains("magnetic moments"));
        }
        reactant.atoms[0].charge = 0;
        product.atoms[0].charge = 0;
        product.atoms[0].magmom = 0.;
        let neutral = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
        assert!(!neutral[0].text.contains("tot_charge"));
        assert!(!neutral[0].warnings.iter().any(|w| w.contains("background")));
    }

    #[test]
    fn slab_neb_respects_k_spacing_and_uses_one_point_along_vacuum() {
        let reactant = Structure::preset(Preset::Pt111Slab);
        let mut product = reactant.clone();
        product.atoms.iter_mut().find(|a| !a.frozen).unwrap().xyz[0] += 0.2;
        let mut previous = None;
        for spacing in ["0.05", "0.5"] {
            let mut input = InputConfig {
                format: InputFormat::Vasp,
                kspacing: spacing.into(),
                ..Default::default()
            };
            let band = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
            let mesh = &band.iter().find(|f| f.name == "KPOINTS").unwrap().text;
            let single = generate_files(&reactant, &input, &ComputeConfig::default()).unwrap();
            assert_eq!(mesh, &single[2].text);
            let dimensions: Vec<_> = mesh.lines().nth(3).unwrap().split_whitespace().collect();
            assert_eq!(dimensions[2], "1");
            let grid = dimensions.join(" ");
            assert_ne!(previous.as_ref(), Some(&grid));
            input.format = InputFormat::QuantumEspresso;
            let qe = generate_neb_files(&reactant, &product, None, &input, 7).unwrap();
            assert!(
                qe[0]
                    .text
                    .contains(&format!("K_POINTS automatic\n  {grid} 0 0 0"))
            );
            previous = Some(grid);
        }
    }

    #[test]
    fn qe_neb_uses_the_selected_coordinates_for_every_image_without_wrapping() {
        let mut reactant = Structure::empty();
        reactant.add_atom("O", [1.0, 1.0, 0.0], None);
        reactant.add_atom("C", [0.0; 3], None);
        reactant.atoms[1].frozen = true;
        reactant.cell = Some(Lattice {
            vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
        });
        let mut product = reactant.clone();
        product.atoms[0].xyz[0] += 4.;
        let ts = [[3., 1., 0.], [0.; 3]];
        for (direct_coords, unit, expected) in [
            (true, "crystal", [0.25, 0.75, 1.25]),
            (false, "angstrom", [1., 3., 5.]),
        ] {
            let input = InputConfig {
                format: InputFormat::QuantumEspresso,
                direct_coords,
                ..Default::default()
            };
            let band = generate_neb_files(&reactant, &product, Some(&ts), &input, 7).unwrap();
            let mut images = band[0].text.split("ATOMIC_POSITIONS ").skip(1);
            for x in expected {
                let mut lines = images.next().unwrap().lines();
                assert_eq!(lines.next(), Some(unit));
                let oxygen = lines.next().unwrap();
                assert_eq!(
                    oxygen
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .parse::<f64>()
                        .unwrap(),
                    x
                );
                assert!(oxygen.ends_with("1 1 1"));
                assert!(lines.next().unwrap().ends_with("0 0 0"));
            }
            assert!(images.next().is_none());
        }
    }

    #[test]
    fn neb_exports_preserve_constraints_and_share_vasp_box() {
        let mut reactant = Structure::preset(Preset::Ethanol);
        reactant.atoms[0].frozen = true;
        assert!(reactant.toggle_internal_freeze(&[0, 1]));
        let mut product = reactant.clone();
        // Stretch a bond so reactant and product have different coordinate spans.
        product.atoms[2].xyz[0] += 3.5;

        let gauss = InputConfig {
            format: InputFormat::Gaussian,
            ..InputConfig::default()
        };
        let g_files =
            generate_neb_files(&reactant, &product, None, &gauss, 7).expect("gaussian neb");
        let g_text = &g_files[0].text;
        assert!(g_text.contains("Opt=(QST2,CalcFC,ModRedundant)"));
        assert!(g_text.contains(" -1 "));
        assert!(g_text.contains("B 1 2 F"));

        let orca = InputConfig {
            format: InputFormat::Orca,
            ..InputConfig::default()
        };
        let o_files = generate_neb_files(&reactant, &product, None, &orca, 7).expect("orca neb");
        let o_text = &o_files[0].text;
        assert!(o_text.contains("%geom\n  Constraints\n"));
        assert!(o_text.contains("{ C 0 C }"));
        assert!(o_text.contains("{ B 0 1 C }"));

        // VASP NEB rejects internal constraints, and with only frozen atoms gives both POSCARs the same lattice.
        let vasp = InputConfig {
            format: InputFormat::Vasp,
            ..InputConfig::default()
        };
        assert!(generate_neb_files(&reactant, &product, None, &vasp, 7).is_err());

        let mut vasp_r = Structure::preset(Preset::Ethanol);
        vasp_r.atoms[0].frozen = true;
        let mut vasp_p = vasp_r.clone();
        vasp_p.atoms[2].xyz[0] += 3.5;
        let v_files = generate_neb_files(&vasp_r, &vasp_p, None, &vasp, 7).expect("vasp neb");
        let pos0 = &v_files
            .iter()
            .find(|f| f.name == "00_POSCAR")
            .expect("00_POSCAR")
            .text;
        let pos6 = &v_files
            .iter()
            .find(|f| f.name == "06_POSCAR")
            .expect("06_POSCAR")
            .text;
        fn lattice_lines(p: &str) -> Vec<&str> {
            p.lines().skip(2).take(3).collect()
        }
        assert_eq!(lattice_lines(pos0), lattice_lines(pos6));
        assert!(pos0.contains("Selective dynamics"));
    }

    #[test]
    fn gaussian_oniom_and_orca_qmmm_emit_layer_sections() {
        let mut s = Structure::preset(Preset::Ethanol);
        s.atoms[0].layer = super::super::structure::OniomLayer::High;
        s.atoms[1].layer = super::super::structure::OniomLayer::High;
        s.atoms[2].layer = super::super::structure::OniomLayer::Low;
        let compute = ComputeConfig::default();

        let mut cfg = InputConfig::default();
        let gauss = generate_files(&s, &cfg, &compute).expect("gaussian oniom");
        assert!(
            gauss[0].text.contains("ONIOM(B3LYP/Def2SVP:UFF)"),
            "{}",
            gauss[0].text
        );
        assert!(!gauss[0].text.contains("B3LYP-D3BJ/"), "{}", gauss[0].text);
        assert!(gauss[0].text.contains(" H\n"), "{}", gauss[0].text);
        assert!(gauss[0].text.contains(" L\n"), "{}", gauss[0].text);

        // Basis-free semi-empirical PM6 must wrap PM6 cleanly without adding a basis or duplicating PM6.
        let pm6_cfg = InputConfig {
            method: "PM6".into(),
            ..InputConfig::default()
        };
        let gauss_pm6 = generate_files(&s, &pm6_cfg, &compute).expect("gaussian pm6 oniom");
        assert!(
            gauss_pm6[0].text.contains("ONIOM(PM6:UFF)"),
            "{}",
            gauss_pm6[0].text
        );
        assert!(!gauss_pm6[0].text.contains("PM6/"), "{}", gauss_pm6[0].text);

        // TwoLevel refinement must keep ONIOM on the --Link1-- refinement step too.
        let gauss_two = InputConfig {
            qc_job: QcJob::TwoLevel,
            refinement: Some(Refinement {
                method: "wB97X-D".into(),
                basis: "def2-TZVP".into(),
                extra: String::new(),
            }),
            ..InputConfig::default()
        };
        let gauss_tl = generate_files(&s, &gauss_two, &compute).expect("gaussian two-level oniom");
        let link1_pos = gauss_tl[0].text.find("--Link1--").expect("Link1");
        assert!(
            gauss_tl[0].text[link1_pos..].contains("ONIOM("),
            "Refinement route must also use ONIOM:\n{}",
            gauss_tl[0].text
        );

        cfg.set_format(InputFormat::Orca, &[])
            .expect("switch to orca");
        let orca = generate_files(&s, &cfg, &compute).expect("orca qmmm");
        assert!(orca[0].text.contains("QMMM"), "{}", orca[0].text);
        assert!(orca[0].text.contains("%qmmm"), "{}", orca[0].text);
        assert!(
            orca[0].text.contains("QMAtoms { 0 1 } end"),
            "{}",
            orca[0].text
        );

        // ORCA TwoLevel must preserve QMMM and %qmmm on the second %compound NewStep too.
        let mut orca_two = cfg.clone();
        orca_two.qc_job = QcJob::TwoLevel;
        orca_two.refinement = Some(Refinement::for_program(QcProgram::Orca));
        let orca_tl = generate_files(&s, &orca_two, &compute).expect("orca two-level qmmm");
        let second_step_pos = orca_tl[0].text.rfind("NewStep").expect("second NewStep");
        assert!(
            orca_tl[0].text[second_step_pos..].contains("QMMM")
                && orca_tl[0].text[second_step_pos..].contains("QMAtoms { 0 1 } end"),
            "ORCA refinement step must keep QMMM and %qmmm:\n{}",
            orca_tl[0].text
        );
    }
}
