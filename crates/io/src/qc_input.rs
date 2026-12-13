//! Quantum chemistry input files and Cartesian geometry exports.

use std::{borrow::Cow, fmt::Write};

use reshiki_model::chemistry::{ELEMENTS, Element};
use serde::{Deserialize, Serialize};

use crate::qcdata::{CalcResult, Frame, Status, Task};

mod current;
mod gamess;
mod gaussian;
mod hess;
mod metal_basis;
mod orca;
mod sdf;
mod solvation;
mod templates;
mod xyz;

#[cfg(test)]
mod tests;

pub use current::CurrentPreset;
pub use hess::{read_orca_hess, write_orca_hess};
pub use metal_basis::{GAMESS_METAL_BASIS_NOTE, SAME_AS_MAIN, metal_elements};
pub use sdf::{SdfEntry, write_sdf};
pub use solvation::{Solvation, Solvent};
pub use templates::{output_check, recommended_templates};
pub use xyz::{parse_xyz, write_irc_xyz, write_xyz_trajectory, write_xyz_trajectory_with_comments};

/// The zero-based species and first Cartesian coordinate columns in an XYZ file.
pub struct XyzColumns {
    pub species: usize,
    pub position: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Program {
    Gaussian,
    Orca,
    Gamess,
    Xyz,
}

impl Program {
    pub const ALL: [Self; 4] = [Self::Gaussian, Self::Orca, Self::Gamess, Self::Xyz];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gaussian => "Gaussian",
            Self::Orca => "ORCA",
            Self::Gamess => "GAMESS",
            Self::Xyz => "XYZ",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Gaussian => "gjf",
            Self::Orca | Self::Gamess => "inp",
            Self::Xyz => "xyz",
        }
    }

    pub fn jobs(self) -> &'static [Job] {
        use Job::*;
        match self {
            Self::Gaussian => &[
                SinglePoint,
                Optimize,
                OptFreq,
                TransitionState,
                Qst2,
                Qst3,
                Irc,
                ExcitedStates,
                Frequencies,
                Stability,
                Nmr,
                RingCurrent,
                Hirshfeld,
                Nbo,
                Nbo7,
                TwoLevel,
            ],
            Self::Orca => &[
                SinglePoint,
                Optimize,
                OptFreq,
                TransitionState,
                Irc,
                NebTs,
                ExcitedStates,
                Frequencies,
                Stability,
                Nmr,
                RingCurrent,
                Hirshfeld,
                Nbo,
                TwoLevel,
            ],
            Self::Gamess => &[
                SinglePoint,
                Optimize,
                OptFreq,
                TransitionState,
                Frequencies,
                Nbo,
            ],
            Self::Xyz => &[],
        }
    }
}

/// Give programs that share the `.inp` extension distinct default file stems.
pub fn default_stem(stem: &str, program: Program) -> String {
    match program {
        Program::Gaussian | Program::Xyz => stem.to_owned(),
        Program::Orca => format!("{stem}-orca"),
        Program::Gamess => format!("{stem}-gamess"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Job {
    SinglePoint,
    Optimize,
    OptFreq,
    TransitionState,
    Qst2,
    Qst3,
    Irc,
    NebTs,
    ExcitedStates,
    Frequencies,
    Stability,
    Nmr,
    RingCurrent,
    Hirshfeld,
    Nbo,
    Nbo7,
    TwoLevel,
}

impl Job {
    pub const ALL: [Self; 17] = [
        Self::SinglePoint,
        Self::Optimize,
        Self::OptFreq,
        Self::TransitionState,
        Self::Qst2,
        Self::Qst3,
        Self::Irc,
        Self::NebTs,
        Self::ExcitedStates,
        Self::Frequencies,
        Self::Stability,
        Self::Nmr,
        Self::RingCurrent,
        Self::Hirshfeld,
        Self::Nbo,
        Self::Nbo7,
        Self::TwoLevel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SinglePoint => "Single point",
            Self::Optimize => "Optimize",
            Self::OptFreq => "Opt + freq",
            Self::TransitionState => "Transition state",
            Self::Qst2 => "QST2",
            Self::Qst3 => "QST3",
            Self::Irc => "IRC",
            Self::NebTs => "NEB-TS",
            Self::ExcitedStates => "Excited states",
            Self::Frequencies => "Frequencies",
            Self::Stability => "SCF stability",
            Self::Nmr => "NMR shieldings",
            Self::RingCurrent => "Ring current",
            Self::Hirshfeld => "Hirshfeld charges",
            Self::Nbo => "NBO analysis",
            Self::Nbo7 => "NBO 7 analysis",
            Self::TwoLevel => "Optimize + refine energy",
        }
    }

    pub fn is_transition_state(self) -> bool {
        matches!(
            self,
            Self::TransitionState | Self::Qst2 | Self::Qst3 | Self::Irc | Self::NebTs
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "single-point" | "sp" => Some(Self::SinglePoint),
            "optimize" | "opt" => Some(Self::Optimize),
            "opt-freq" | "opt+freq" => Some(Self::OptFreq),
            "transition-state" | "ts" => Some(Self::TransitionState),
            "qst2" => Some(Self::Qst2),
            "qst3" => Some(Self::Qst3),
            "irc" => Some(Self::Irc),
            "neb-ts" => Some(Self::NebTs),
            "excited-states" | "td-dft" | "tddft" | "td" => Some(Self::ExcitedStates),
            "frequencies" | "freq" => Some(Self::Frequencies),
            "stability" => Some(Self::Stability),
            "nmr" => Some(Self::Nmr),
            "ring-current" => Some(Self::RingCurrent),
            "hirshfeld" => Some(Self::Hirshfeld),
            "nbo" => Some(Self::Nbo),
            "nbo7" => Some(Self::Nbo7),
            "two-level" => Some(Self::TwoLevel),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub name: String,
    pub method: String,
    pub basis: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub metal_basis: String,
    pub job: Job,
    #[serde(default, skip_serializing_if = "ExcitedStateSettings::is_default")]
    pub excited_states: ExcitedStateSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refinement: Option<Refinement>,
    pub cores: u32,
    pub memory_gb: u32,
    #[serde(default)]
    pub extra: String,
    #[serde(default, skip_serializing_if = "Solvation::is_gas_phase")]
    pub solvation: Solvation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Program>,
}

pub fn builtin_templates() -> [Template; 3] {
    [
        (
            "B3LYP-D3BJ/def2-SVP opt+freq",
            "B3LYP-D3BJ",
            "def2-SVP",
            Job::OptFreq,
            None,
        ),
        (
            "r2SCAN-3c opt+freq",
            "r2SCAN-3c",
            "",
            Job::OptFreq,
            Some(Program::Orca),
        ),
        (
            "HF/6-31G(d) single point",
            "HF",
            "6-31G(d)",
            Job::SinglePoint,
            None,
        ),
    ]
    .map(|(name, method, basis, job, only)| Template {
        name: name.into(),
        method: method.into(),
        basis: basis.into(),
        metal_basis: String::new(),
        job,
        excited_states: ExcitedStateSettings::default(),
        refinement: None,
        cores: 8,
        memory_gb: 16,
        extra: String::new(),
        solvation: Solvation::GasPhase,
        only,
    })
}

/// Default TD-DFT input settings for Gaussian and ORCA.
pub fn excited_states_template() -> Template {
    Template {
        name: "CAM-B3LYP/def2-TZVP excited states".into(),
        method: "CAM-B3LYP".into(),
        basis: "def2-TZVP".into(),
        metal_basis: String::new(),
        job: Job::ExcitedStates,
        excited_states: ExcitedStateSettings::default(),
        refinement: None,
        cores: 8,
        memory_gb: 16,
        extra: String::new(),
        solvation: Solvation::GasPhase,
        only: None,
    }
}

/// Options for the excited-states input job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExcitedStateSettings {
    /// Number of roots in each requested manifold.
    pub n_states: u32,
    /// Use the Tamm–Dancoff approximation.
    pub tda: bool,
    /// Request both singlets and triplets from a closed-shell reference.
    pub triplets: bool,
    /// One-based ORCA roots for natural transition orbital output. Empty disables NTOs.
    pub nto_states: Vec<u32>,
}

impl Default for ExcitedStateSettings {
    fn default() -> Self {
        Self {
            n_states: 10,
            tda: false,
            triplets: false,
            nto_states: Vec::new(),
        }
    }
}

impl ExcitedStateSettings {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }

    fn validate(&self, settings: &Settings) -> Result<(), Error> {
        if self.n_states == 0 {
            return Err(Error::Invalid("Request at least one excited state.".into()));
        }
        if self.triplets && settings.multiplicity != 1 {
            return Err(Error::Invalid(
                "Triplet roots require a singlet reference.".into(),
            ));
        }
        if !self.nto_states.is_empty() {
            if settings.program != Program::Orca {
                return Err(Error::Invalid(
                    "The NTO state list is available for ORCA.".into(),
                ));
            }
            if self.nto_states.iter().any(|&n| n == 0 || n > self.n_states) {
                return Err(Error::Invalid(format!(
                    "NTO state numbers must be between 1 and {}.",
                    self.n_states
                )));
            }
        }
        Ok(())
    }
}

/// Suggest a built-in GAMESS basis, or keep an already supported name or alias.
pub fn nearest_gamess_basis(basis: &str) -> Option<&'static str> {
    let basis = basis.trim();
    if gamess::basis_keywords(basis).is_some() {
        return None;
    }
    let upper = basis.to_ascii_uppercase();
    let substitute = match upper.as_str() {
        basis if basis.starts_with("STO-") => "STO-3G",
        "3-21G" | "3-21+G" | "3-21++G" | "4-31G" | "4-31+G" | "4-31++G" | "6-21G" | "6-21+G"
        | "6-21++G" | "6-31+G" | "6-31++G" | "6-311+G" | "6-311++G" | "SV" | "DEF-SV"
        | "DEF2-SV" => "6-31G",
        _ => "6-31G(d)",
    };
    Some(substitute)
}

/// Electronic energy level evaluated on the optimized geometry in a two-level job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refinement {
    pub method: String,
    pub basis: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub extra: String,
}

impl Refinement {
    pub fn for_program(program: Program) -> Self {
        let (method, basis, extra) = match program {
            Program::Orca => ("wB97M-V", "def2-TZVPP", "def2/J RIJCOSX"),
            _ => ("PBE0-D3BJ", "def2-TZVPP", ""),
        };
        Self {
            method: method.into(),
            basis: basis.into(),
            extra: extra.into(),
        }
    }

    fn settings(&self, low: &Settings) -> Settings {
        Settings {
            job: Job::SinglePoint,
            method: self.method.clone(),
            basis: self.basis.clone(),
            extra: self.extra.clone(),
            refinement: None,
            ..low.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub program: Program,
    pub job: Job,
    #[serde(default, skip_serializing_if = "ExcitedStateSettings::is_default")]
    pub excited_states: ExcitedStateSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refinement: Option<Refinement>,
    pub method: String,
    pub basis: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub metal_basis: String,
    pub charge: i32,
    pub multiplicity: u32,
    pub cores: u32,
    pub memory_gb: u32,
    pub title: String,
    pub extra: String,
    #[serde(default, skip_serializing_if = "Solvation::is_gas_phase")]
    pub solvation: Solvation,
    pub irc_points: u32,
    pub neb_images: u32,
    #[serde(default = "default_neb_use_guess", skip_serializing_if = "is_true")]
    pub neb_use_guess: bool,
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_neb_use_guess() -> bool {
    true
}

impl Settings {
    pub fn from_template(
        t: &Template,
        program: Program,
        charge: i32,
        multiplicity: u32,
        title: String,
    ) -> Self {
        Self {
            program,
            job: t.job,
            excited_states: t.excited_states.clone(),
            refinement: t.refinement.clone(),
            method: t.method.clone(),
            basis: t.basis.clone(),
            metal_basis: t.metal_basis.clone(),
            charge,
            multiplicity,
            cores: t.cores,
            memory_gb: t.memory_gb,
            title,
            extra: t.extra.clone(),
            solvation: t.solvation,
            irc_points: 30,
            neb_images: 12,
            neb_use_guess: true,
        }
    }
}

pub struct Geometry<'a> {
    pub frame: &'a Frame,
    pub reactant: Option<&'a Frame>,
    pub product: Option<&'a Frame>,
    pub result: Option<&'a CalcResult>,
}

impl Geometry<'_> {
    fn hessian(&self) -> Option<&[f64]> {
        self.result
            .map(|result| result.hessian_hartree_per_bohr2.as_slice())
            .filter(|hessian| !hessian.is_empty())
    }

    fn supplied_orca_irc_hessian(&self) -> Option<&[f64]> {
        let result = self.result?;
        // The CLI and Python bindings only wrap a Hessian this way when the
        // caller explicitly supplies it. A saved TS result stays automatic.
        match &result.provenance.source {
            crate::qcdata::Source::Imported { format, .. }
                if result.task == Task::Hessian
                    && matches!(format.as_str(), "orca-hess" | "Python") =>
            {
                self.hessian()
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub text: String,
}

#[derive(Debug)]
pub struct Output {
    /// The input file.
    pub main: File,
    /// Files the input names, written beside it.
    pub companions: Vec<File>,
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Choose a method for Gaussian. Its standard B3LYP uses VWN3.")]
    GaussianB3lypVariant,
    #[error("{0}")]
    Invalid(String),
}

/// Whether a method with known program-specific syntax can be used here.
pub fn validate_method_program(program: Program, method: &str) -> Result<(), Error> {
    let method = method.replace(['ω', 'Ω'], "w");
    let parsed = Method::parse(method.trim(), program);
    let base = parsed.base.to_ascii_uppercase();
    if program == Program::Orca && matches!(base.as_str(), "WB97XD" | "WB97X-D") {
        return Err(Error::Invalid(format!(
            "{method} is available in Gaussian and GAMESS. Choose a method for ORCA."
        )));
    }
    let only = match base.as_str() {
        "WB97M-V" | "B3LYP/G" => Some(Program::Orca),
        "B3LYPV3" => Some(Program::Gamess),
        _ if is_orca_wb97x_d3(&method) || parsed.requires_single_point() || parsed.composite => {
            Some(Program::Orca)
        }
        _ => None,
    };
    if let Some(only) = only.filter(|&only| only != program && program != Program::Xyz) {
        return Err(Error::Invalid(format!(
            "{method} is for {}. Choose a method for {}.",
            only.label(),
            program.label(),
        )));
    }
    if program == Program::Gamess && base == "CCSD(T)" {
        return Err(Error::Invalid(
            "Choose a GAMESS method from the list.".into(),
        ));
    }
    Ok(())
}

/// Translate the spelling of a method while retaining the same functional variant.
pub fn switch_method(from: Program, to: Program, method: &str) -> Result<String, Error> {
    if from == to || to == Program::Xyz {
        return Ok(method.into());
    }
    let upper = method.trim().to_ascii_uppercase();
    for base in ["B3LYP/G", "B3LYPV3", "B3LYP"] {
        let Some(suffix) = upper
            .strip_prefix(base)
            .filter(|s| matches!(*s, "" | "-D3" | "-D3BJ" | "-D3(BJ)"))
        else {
            continue;
        };
        let vwn3 = base != "B3LYP" || from == Program::Gaussian;
        let spelling = match (to, vwn3) {
            (Program::Gaussian, false) => return Err(Error::GaussianB3lypVariant),
            (Program::Orca, true) => "B3LYP/G",
            (Program::Gamess, true) => "B3LYPV3",
            _ => "B3LYP",
        };
        return Ok(format!("{spelling}{suffix}"));
    }
    validate_method_program(to, method)?;
    Ok(method.into())
}

/// Memory available per ORCA process with 25% headroom.
pub fn orca_memory_per_core(cores: u32, memory_gb: u32) -> u64 {
    u64::from(memory_gb) * 768 / u64::from(cores.max(1))
}

/// Flag recognizable syntax from a different program in an expert field.
pub fn extra_syntax_warning(program: Program, extra: &str) -> Option<String> {
    if program == Program::Xyz {
        return None;
    }
    let mut foreign = Vec::new();
    for (_, word) in orca::extra_tokens(extra) {
        let upper = word.to_ascii_uppercase();
        let prefix = upper.split(['(', '=']).next().unwrap_or_default();
        let orca = word.starts_with('%')
            || matches!(
                prefix,
                "RIJCOSX"
                    | "RIJDX"
                    | "RIJK"
                    | "TIGHTSCF"
                    | "TIGHTOPT"
                    | "NUMFREQ"
                    | "AUTOAUX"
                    | "CPCM"
                    | "NOSOSCF"
                    | "DEFGRID1"
                    | "DEFGRID2"
                    | "DEFGRID3"
            )
            || upper
                .rsplit_once('/')
                .is_some_and(|(_, suffix)| matches!(suffix, "J" | "JK" | "C"));
        let gaussian = (upper.contains('=') || upper.contains('('))
            && matches!(
                prefix,
                "SCRF"
                    | "EMPIRICALDISPERSION"
                    | "SCF"
                    | "OPT"
                    | "FREQ"
                    | "GEOM"
                    | "POP"
                    | "STABLE"
                    | "TD"
                    | "NMR"
                    | "INTEGRAL"
                    | "INT"
                    | "IOP"
            )
            || upper == "NOSYMM";
        let gamess = word.starts_with('$');
        if ((program != Program::Orca && orca)
            || (program != Program::Gaussian && gaussian)
            || (program != Program::Gamess && gamess))
            && !foreign.contains(&word)
        {
            foreign.push(word);
        }
    }
    (!foreign.is_empty()).then(|| {
        format!(
            "Check {} in {} Extra keywords.",
            foreign.join(", "),
            program.label()
        )
    })
}

fn validate_model(
    settings: &Settings,
    method: &Method,
    frame: &Frame,
    warnings: &mut Vec<String>,
) -> Result<(), Error> {
    let name = settings.method.trim();
    if name.is_empty() {
        return Err(Error::Invalid("Enter a method.".into()));
    }
    validate_method_program(settings.program, name)?;
    let base = method.base.to_ascii_uppercase();
    if method.requires_single_point() && settings.job != Job::SinglePoint {
        return Err(Error::Invalid("DLPNO: single point only".into()));
    }
    if settings.program == Program::Gaussian
        && base == "CCSD(T)"
        && settings.job != Job::SinglePoint
    {
        return Err(Error::Invalid(
            "Gaussian CCSD(T): choose Single point.".into(),
        ));
    }
    let correlated = base.contains("MP2") || base.contains("CCSD") || base.contains("QCISD");
    if (method.builtin_basis && !method.composite || correlated)
        && matches!(
            settings.job,
            Job::Stability | Job::ExcitedStates | Job::RingCurrent
        )
    {
        return Err(Error::Invalid(format!(
            "Choose HF or DFT for {}.",
            settings.job.label()
        )));
    }
    if settings.job == Job::Nmr
        && ((method.builtin_basis && !method.composite)
            || base.contains("CCSD")
            || base.contains("QCISD"))
    {
        return Err(Error::Invalid(
            "Choose HF, DFT or MP2 for NMR shieldings.".into(),
        ));
    }
    let basis = settings.basis.trim();
    if settings.program == Program::Gaussian
        && !method.builtin_basis
        && basis.is_empty()
        && (!method.base.contains('/') || metal_basis::has_selection(&settings.metal_basis))
    {
        return Err(Error::Invalid("Choose a basis for Gaussian.".into()));
    }
    if settings.program == Program::Orca
        && !method.builtin_basis
        && basis.is_empty()
        && !orca::has_orbital_basis(&settings.extra)
    {
        return Err(Error::Invalid("Choose a basis for ORCA.".into()));
    }
    if !method.builtin_basis {
        if settings.program == Program::Gamess
            && metal_basis::has_selection(&settings.metal_basis)
            && frame
                .numbers
                .iter()
                .copied()
                .any(metal_basis::is_metal_basis_element)
        {
            return Err(Error::Invalid("GAMESS cannot apply the heavy-atom override. Choose Use main basis or another program.".into()));
        }
        let main_elements;
        let numbers = if settings.program != Program::Gamess
            && metal_basis::has_selection(&settings.metal_basis)
        {
            main_elements = frame
                .numbers
                .iter()
                .copied()
                .filter(|&z| !metal_basis::is_metal_basis_element(z))
                .collect::<Vec<_>>();
            &main_elements
        } else {
            &frame.numbers
        };
        if let Some(message) = metal_basis::main_basis_warning(settings, numbers) {
            warnings.push(message);
        }
    } else if method.composite && frame.numbers.iter().any(|&z| z > 86) {
        warnings.push(format!(
            "{name} has no basis for elements beyond radon. Choose a method and basis for these atoms."
        ));
    }
    settings
        .solvation
        .validate(settings.program, &settings.extra)?;
    warnings.extend(extra_syntax_warning(settings.program, &settings.extra));
    Ok(())
}

fn frequency_source_warning(settings: &Settings, result: Option<&CalcResult>) -> &'static str {
    let Some(result) = result.filter(|r| r.task == Task::Optimize && r.status == Status::Converged)
    else {
        return "This geometry has no verified optimization at the selected level.";
    };
    let origin = &result.provenance;
    let compare = |known: Option<&str>, requested: &str| {
        known.is_some_and(|value| !value.eq_ignore_ascii_case(requested))
    };
    if !origin
        .program
        .eq_ignore_ascii_case(settings.program.label())
        || compare(origin.method.as_deref(), &settings.method)
        || compare(origin.basis.as_deref(), &settings.basis)
    {
        "Frequency level differs from optimization level."
    } else {
        "Verify that the optimization used the same dispersion, solvent and electronic state."
    }
}

pub fn write(
    settings: &Settings,
    geometry: &Geometry,
    stem: &str,
    generator: &str,
) -> Result<Output, Error> {
    let frame = geometry.frame;
    if let Some(result) = geometry.result {
        if result.frame != frame.hash() {
            return Err(Error::Invalid(
                "The calculation result belongs to another geometry.".into(),
            ));
        }
        if settings.charge != frame.charge || settings.multiplicity != frame.multiplicity {
            return Err(Error::Invalid(format!(
                "The calculation result is for charge {} and multiplicity {}.",
                frame.charge, frame.multiplicity
            )));
        }
    }
    let program = settings.program;
    let name = format!("{stem}.{}", program.extension());
    let title = clean_title(&settings.title);
    let mut frames = [Some(frame), geometry.reactant, geometry.product]
        .into_iter()
        .flatten();
    let mut drawing_atoms = frames
        .clone()
        .map(|frame| &frame.drawing_atoms)
        .filter(|ids| !ids.is_empty());
    let drawing_atoms_match = drawing_atoms
        .next()
        .is_none_or(|first| drawing_atoms.all(|ids| ids == first));
    let atom_order_error = || {
        Error::Invalid(
            "The reactant, product and TS guess must list the same atoms in the same order.".into(),
        )
    };
    let mut warnings = Vec::new();
    if program == Program::Xyz {
        check_atoms(frame)?;
        if !drawing_atoms_match {
            return Err(atom_order_error());
        }
        return Ok(Output {
            main: File {
                name,
                text: xyz::frame(frame, &title),
            },
            companions: Vec::new(),
            warnings,
        });
    }

    let job = settings.job;
    let mut method_name = single_line(settings.method.trim());
    if method_name.contains(['ω', 'Ω']) {
        method_name = method_name.replace(['ω', 'Ω'], "w");
    }
    if !program.jobs().contains(&job) {
        return Err(Error::Invalid(format!(
            "{} does not offer {}. Choose another task.",
            program.label(),
            job.label(),
        )));
    }
    if settings.multiplicity == 0 {
        return Err(Error::Invalid("Multiplicity must be at least 1.".into()));
    }
    if settings.cores == 0 || settings.memory_gb == 0 {
        return Err(Error::Invalid(
            "Cores and memory must be at least 1.".into(),
        ));
    }
    if job == Job::ExcitedStates {
        settings.excited_states.validate(settings)?;
    }
    let method = Method::parse(&method_name, program);
    let basis = settings.basis.trim();
    let solvation = settings.solvation;
    check_atoms(frame)?;
    validate_model(settings, &method, frame, &mut warnings)?;
    let refinement = (job == Job::TwoLevel).then(|| {
        settings
            .refinement
            .clone()
            .unwrap_or_else(|| Refinement::for_program(program))
            .settings(settings)
    });
    let refinement_name = refinement
        .as_ref()
        .map(|high| single_line(high.method.trim()).replace(['ω', 'Ω'], "w"));
    let refinement = refinement
        .as_ref()
        .zip(refinement_name.as_deref())
        .map(|(high, name)| {
            let high_method = Method::parse(name, program);
            let mut high_warnings = Vec::new();
            validate_model(high, &high_method, frame, &mut high_warnings)
                .map_err(|error| Error::Invalid(format!("Refine energy: {error}")))?;
            warnings.extend(
                high_warnings
                    .into_iter()
                    .map(|note| format!("Refine energy · {note}")),
            );
            Ok::<_, Error>((high, high_method))
        })
        .transpose()?;
    let endpoints = if matches!(job, Job::Qst2 | Job::Qst3 | Job::NebTs) {
        Some(geometry.reactant.zip(geometry.product).ok_or_else(|| {
            Error::Invalid(format!(
                "{} needs the reactant and product of a transition-state search.",
                job.label()
            ))
        })?)
    } else {
        None
    };
    for endpoint in [geometry.reactant, geometry.product].into_iter().flatten() {
        check_atoms(endpoint)?;
    }
    if !drawing_atoms_match || frames.any(|endpoint| endpoint.numbers != frame.numbers) {
        return Err(atom_order_error());
    }

    let charge = settings.charge;
    let multiplicity = settings.multiplicity;
    let electrons = frame.numbers.iter().map(|&z| i64::from(z)).sum::<i64>() - i64::from(charge);
    let unpaired = i64::from(multiplicity - 1);
    if electrons < 1 || unpaired > electrons || (electrons - unpaired) % 2 != 0 {
        return Err(Error::Invalid(format!(
            "Charge {charge} and multiplicity {multiplicity} do not fit {electrons} electrons."
        )));
    }
    if program != Program::Gaussian && frame.isotopes.iter().any(|&isotope| isotope != 0) {
        warnings.push(format!(
            "Isotopes are not written; set them in {} if you need them.",
            program.label()
        ));
    }
    if method.builtin_basis && !basis.is_empty() {
        warnings.push(format!(
            "{method_name} brings its own basis; the Basis field is ignored."
        ));
    }
    let plain_b3lyp = ["B3LYP", "B3LYP/G", "B3LYPV3"]
        .iter()
        .any(|base| method.base.eq_ignore_ascii_case(base));
    if plain_b3lyp
        && method.dispersion.is_none()
        && !["DISPERSION", "D3BJ", "D3ZERO", "D4", "IDCVER"]
            .iter()
            .any(|keyword| settings.extra.to_ascii_uppercase().contains(keyword))
    {
        warnings.push("B3LYP has no dispersion correction.".into());
    }
    if job == Job::Frequencies {
        warnings.push(frequency_source_warning(settings, geometry.result).into());
    }
    if job == Job::TwoLevel {
        warnings.push("G = E(high) + (G − E)(low).".into());
    }
    match (program, job) {
        (Program::Orca, Job::Nbo) => warnings
            .push("ORCA NBO requires a compatible NBO 6 or 7 executable set in NBOEXE.".into()),
        (Program::Gamess, Job::Nbo) => warnings.push("GAMESS needs an NBO-enabled build.".into()),
        (_, Job::Nbo7) => warnings.push("Gaussian Pop=NBO7 requires an NBO 7 installation.".into()),
        _ => {}
    }
    if multiplicity > 1
        && matches!(program, Program::Gaussian | Program::Orca)
        && job != Job::Stability
    {
        warnings.push("Open shell: check ⟨S²⟩ and consider an SCF stability check.".into());
    }
    let header = job
        .is_transition_state()
        .then(|| ts_header(geometry.result, generator));
    let mut companions = Vec::new();
    let text = match program {
        Program::Gaussian => gaussian::write(
            settings,
            frame,
            endpoints,
            &method,
            (&title, header.as_deref()),
            stem,
            refinement.as_ref().map(|(s, m)| (*s, m)),
        )?,
        Program::Orca => {
            if job == Job::TransitionState && geometry.hessian().is_none() {
                warnings.push("No xTB Hessian: ORCA computes the first Hessian itself.".into());
            }
            if job == Job::Irc && geometry.supplied_orca_irc_hessian().is_some() {
                warnings
                    .push("Verify that the supplied IRC Hessian uses the selected level.".into());
            }
            let maxcore = orca_memory_per_core(settings.cores, settings.memory_gb);
            if maxcore < 1000 {
                warnings.push(format!(
                    "ORCA gets only {maxcore} MB per core; raise Memory or lower Cores."
                ));
            }
            orca::warn_about_method(settings, &method, &method_name, &mut warnings);
            let (text, files) = orca::write(
                settings,
                geometry,
                endpoints,
                &method,
                (&title, header.as_deref()),
                stem,
                refinement.as_ref().map(|(s, m)| (*s, m)),
            )?;
            companions = files;
            text
        }
        Program::Gamess => {
            warnings.push(
                "GAMESS takes the number of cores when you start it (rungms), not from the file."
                    .into(),
            );
            if settings.cores > 1
                && method.base.eq_ignore_ascii_case("MP2")
                && !settings.extra.to_ascii_uppercase().contains("MEMDDI")
            {
                warnings.push("Parallel GAMESS MP2 needs MEMDDI: add a line such as  $SYSTEM MEMDDI=100 $END under Extra keywords.".into());
            }
            let text = gamess::write(
                settings,
                frame,
                &method,
                solvation,
                &title,
                header.as_deref(),
            )?;
            if text.lines().any(|line| line.len() > 80) {
                warnings
                    .push("GAMESS reads 80 columns; shorten the title or Extra keywords.".into());
            }
            text
        }
        Program::Xyz => xyz::frame(frame, &title),
    };
    if !method.builtin_basis
        && let Some(warning) = metal_basis::relativistic_basis_warning(settings, &frame.numbers)
    {
        warnings.push(warning);
    }
    Ok(Output {
        main: File { name, text },
        companions,
        warnings,
    })
}

/// What every writer needs: atoms, each with a known element and a finite position.
fn check_atoms(frame: &Frame) -> Result<(), Error> {
    if frame.numbers.is_empty() {
        return Err(Error::Invalid("The structure has no atoms.".into()));
    }
    if frame.positions_angstrom.len() != frame.numbers.len()
        || frame.numbers.iter().any(|z| !(1..=118).contains(z))
        || frame
            .positions_angstrom
            .iter()
            .flatten()
            .any(|x| !x.is_finite())
    {
        return Err(Error::Invalid(
            "The structure has an unknown element or a missing position.".into(),
        ));
    }
    Ok(())
}

enum Dispersion {
    D3Bj,
    D3,
}

struct Method<'a> {
    base: &'a str,
    dispersion: Option<Dispersion>,
    composite: bool,
    builtin_basis: bool,
}

pub fn method_has_builtin_basis(program: Program, method: &str) -> bool {
    Method::parse(method.trim(), program).builtin_basis
}

pub fn method_requires_single_point(method: &str) -> bool {
    Method::parse(method.trim(), Program::Orca).requires_single_point()
}

fn is_orca_wb97x_d3(method: &str) -> bool {
    method.eq_ignore_ascii_case("wB97X-D3") || method.eq_ignore_ascii_case("wB97X-D3BJ")
}

// Simple input keywords from the Gaussian semiempirical, ZIndo and DFTB
// references and the ORCA 6 semiempirical method tables.
fn semiempirical_has_builtin_basis(program: Program, method: &str) -> bool {
    let keyword = method
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, '(' | '='))
        .next()
        .unwrap_or_default();
    match program {
        Program::Gaussian => {
            let keyword = keyword
                .strip_prefix("RO")
                .or_else(|| keyword.strip_prefix(['R', 'U']))
                .unwrap_or(keyword);
            matches!(
                keyword,
                "AM1"
                    | "PM3"
                    | "PM3MM"
                    | "PM6"
                    | "PM7"
                    | "PM7R6"
                    | "PM7MOPAC"
                    | "PDDG"
                    | "CNDO"
                    | "INDO"
                    | "MNDO"
                    | "MINDO3"
                    | "ZINDO"
                    | "DFTB"
                    | "DFTBA"
            )
        }
        Program::Orca => matches!(
            keyword,
            "AM1"
                | "PM3"
                | "MNDO"
                | "ZINDO/S"
                | "ZINDO/1"
                | "ZINDO/2"
                | "NDDO/1"
                | "NDDO/2"
                | "ZNDDO/1"
                | "ZNDDO/2"
                | "XTB"
                | "XTB0"
                | "XTB1"
                | "XTB2"
                | "XTBFF"
                | "GFN-FF"
                | "GFN-XTB"
                | "GFN0-XTB"
                | "GFN1-XTB"
                | "GFN2-XTB"
                | "NATIVE-XTB"
                | "NATIVE-XTB1"
                | "NATIVE-XTB2"
                | "NATIVE-GFN-XTB"
                | "NATIVE-GFN1-XTB"
                | "NATIVE-GFN2-XTB"
                | "NATIVE-SPXTB"
                | "NATIVE-SPXTB1"
                | "NATIVE-SPXTB2"
                | "NATIVE-SPGFN-XTB"
                | "NATIVE-SPGFN1-XTB"
                | "NATIVE-SPGFN2-XTB"
        ),
        Program::Gamess | Program::Xyz => false,
    }
}

impl<'a> Method<'a> {
    fn requires_single_point(&self) -> bool {
        ["DLPNO-CCSD(T)", "DLPNO-CCSD(T0)", "DLPNO-CCSD(T1)"]
            .iter()
            .any(|keyword| self.base.eq_ignore_ascii_case(keyword))
    }

    fn parse(method: &'a str, program: Program) -> Self {
        if method.eq_ignore_ascii_case("wB97X-D") {
            return Self {
                base: match program {
                    Program::Gaussian => "wB97XD",
                    _ => method,
                },
                dispersion: None,
                composite: false,
                builtin_basis: false,
            };
        }
        // ORCA's native wB97X-D3 and wB97X-D3BJ are complete method keywords.
        if program == Program::Orca && is_orca_wb97x_d3(method) {
            return Self {
                base: method,
                dispersion: None,
                composite: false,
                builtin_basis: false,
            };
        }
        let upper = method.to_ascii_uppercase();
        let (base, dispersion) = if let Some(base) = upper
            .strip_suffix("-D3(BJ)")
            .or_else(|| upper.strip_suffix("-D3BJ"))
        {
            (base, Some(Dispersion::D3Bj))
        } else if let Some(base) = upper.strip_suffix("-D3") {
            (base, Some(Dispersion::D3))
        } else {
            (upper.as_str(), None)
        };
        let spelling = match (program, base) {
            (Program::Gaussian, "PBE0") => "PBE1PBE",
            (Program::Gaussian | Program::Orca, "M06-2X") => "M062X",
            (Program::Gamess, "CAM-B3LYP") => "CAMB3LYP",
            (Program::Orca, "DLPNO-CCSD(T0)") => "DLPNO-CCSD(T)",
            _ => &method[..base.len()],
        };
        let composite = base.ends_with("-3C");
        Self {
            base: spelling,
            dispersion,
            composite,
            builtin_basis: (program == Program::Orca && composite)
                || semiempirical_has_builtin_basis(program, base),
        }
    }
}

fn clean_title(title: &str) -> String {
    let title = single_line(title.trim());
    let title = title.trim_start_matches(|c: char| c.is_whitespace() || "@!%#$*".contains(c));
    if title.is_empty() {
        "molecule".into()
    } else {
        title.into()
    }
}

fn single_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

fn ts_header(result: Option<&CalcResult>, generator: &str) -> String {
    let source = result
        .and_then(|r| r.provenance.method.as_deref())
        .unwrap_or("the 3D model");
    let mut header = format!("TS guess from {} ({generator})", single_line(source));
    if let Some(frequency) = result
        .and_then(|r| r.vibrations.as_ref())
        .into_iter()
        .flat_map(|v| v.frequencies_cm1.iter().copied())
        .filter(|&f| f < 0.0)
        .min_by(f64::total_cmp)
    {
        let _ = write!(
            header,
            ", imaginary frequency -{:.0} cm-1",
            frequency.abs().round()
        );
    }
    header
}

fn atoms(frame: &Frame) -> impl Iterator<Item = (u8, &'static Element, [f64; 3])> + '_ {
    frame
        .numbers
        .iter()
        .copied()
        .zip(frame.positions_angstrom.iter().copied())
        .filter_map(|(z, pos)| {
            ELEMENTS
                .get(usize::from(z))
                .map(|element| (z, element, pos))
        })
}

fn coordinates_8(pos: [f64; 3]) -> [f64; 3] {
    pos.map(|x| if x.abs() < 0.5e-8 { 0.0 } else { x })
}

fn write_atoms(text: &mut String, frame: &Frame, program: Program) {
    let indent = match program {
        Program::Gaussian | Program::Gamess => " ",
        Program::Orca => "  ",
        Program::Xyz => "",
    };
    for (index, (_, element, pos)) in atoms(frame).enumerate() {
        let isotope = frame.isotopes.get(index).copied().unwrap_or_default();
        let sym = match (program, element.symbol, isotope) {
            (_, symbol, 0) => Cow::Borrowed(symbol),
            (Program::Gaussian, symbol, isotope) => format!("{symbol}(Iso={isotope})").into(),
            (Program::Xyz, "H", 2) => Cow::Borrowed("D"),
            (Program::Xyz, "H", 3) => Cow::Borrowed("T"),
            (Program::Xyz, symbol, isotope) => format!("{isotope}{symbol}").into(),
            (_, symbol, _) => Cow::Borrowed(symbol),
        };
        let [x, y, z] = coordinates_8(pos);
        let _ = writeln!(text, "{indent}{sym:<2} {x:>14.8} {y:>14.8} {z:>14.8}");
    }
}
