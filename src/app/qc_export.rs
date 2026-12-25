//! Export input for Gaussian, ORCA and GAMESS: a dialog that writes another
//! program's input file from the selected molecule's 3D model. Nothing runs
//! here; the text comes from `reshiki::qc_input`.
use super::{
    App, Message,
    document_tab::TabId,
    help::{Placement, modal, no_modal},
    widgets::{Fit, Segment, segmented},
    workspace::{accessible_command, control, muted_text},
    xtb::Source,
};
use crate::branding::LITE;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{
    Space, checkbox, column, container, rich_text, row, scrollable, span, text, tooltip,
};
use iced::{Alignment, Border, Color, Element, Font, Length, Task};
use reshiki::document::Document;
use reshiki::models3d::Display;
use reshiki::qc_input::{
    self, Geometry, Job, Output, Program, Refinement, SAME_AS_MAIN, Settings, Solvation, Solvent,
    Template,
};
use reshiki::qcdata::{CalcResult, Frame, FrameHash, Status, Task as CalcTask};
use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::xtb::ts::export::Source as TsSource;

const COMMON_JOBS: [(Job, &str); 6] = [
    (Job::OptFreq, "Opt + Freq"),
    (Job::TransitionState, "TS"),
    (Job::Irc, "IRC"),
    (Job::SinglePoint, "Single point"),
    (Job::ExcitedStates, "Excited states"),
    (Job::TwoLevel, "Opt + refine energy"),
];
const GAUSSIAN_B3LYP_D3BJ: &str = "B3LYP-D3(BJ)";
const ACCENT: Color = Color::from_rgb8(47, 122, 95);
const WARNING: Color = Color::from_rgb8(161, 98, 7);
const ERROR: Color = Color::from_rgb8(185, 28, 28);
const METHOD: &str = "qc-export-method";
const BASIS: &str = "qc-export-basis";
const METAL_BASIS: &str = "qc-export-metal-basis";
const GAUSSIAN_METAL_BASIS_PRESETS: [&str; 4] = [SAME_AS_MAIN, "SDD", "LANL2DZ", "def2-TZVP"];
const ORCA_METAL_BASIS_PRESETS: [&str; 4] = [SAME_AS_MAIN, "LANL2DZ", "def2-TZVP", "LANL2TZ(f)"];
const METHOD_PRESETS: [&str; 15] = [
    "B3LYP-D3(BJ)",
    "B3LYP",
    "ωB97X-D",
    "ωB97X-D3",
    "wB97M-V",
    "PBE0-D3(BJ)",
    "PBE0",
    "M06-2X",
    "CAM-B3LYP",
    "r2SCAN-3c",
    "B97-3c",
    "HF",
    "MP2",
    "DLPNO-CCSD(T)",
    "DLPNO-CCSD(T1)",
];
const GAMESS_BASIS_PRESETS: [&str; 12] = [
    "cc-pVDZ",
    "cc-pVTZ",
    "aug-cc-pVDZ",
    "aug-cc-pVTZ",
    "6-31G",
    "6-31G(d)",
    "6-31G(d,p)",
    "6-31+G(d)",
    "6-31+G(d,p)",
    "6-311G",
    "6-311+G(d,p)",
    "STO-3G",
];
const BASIS_PRESETS: [&str; 10] = [
    "def2-SVP",
    "def2-TZVP",
    "def2-TZVPP",
    "def2-QZVP",
    "6-31G(d)",
    "6-31+G(d,p)",
    "6-311+G(d,p)",
    "cc-pVDZ",
    "cc-pVTZ",
    "aug-cc-pVTZ",
];
const GEOMETRY_CHANGED: &str =
    "That xTB geometry is no longer available. Choose a geometry to export.";
static NEXT_DIALOG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Method,
    Basis,
    MetalBasis,
    Charge,
    Multiplicity,
    Cores,
    Memory,
    Title,
    Extra,
    IrcPoints,
    RefinementMethod,
    RefinementBasis,
    RefinementExtra,
}

#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Close,
    Program(Program),
    Job(Job),
    Template(Choice),
    Source(SourceChoice),
    Field(Field, String),
    /// ORCA excited states: write NTOs for every state.
    Ntos(bool),
    BasisPreset(&'static str),
    Solvation(Solvation),
    NebGuess(bool),
    /// Show the name field for a new template.
    NameTemplate,
    TemplateName(String),
    SaveTemplate,
    DeleteTemplate,
    /// Make the molecule's 3D model, shown beside the drawing.
    Generate,
    /// Remake a 3D model the drawing has changed since.
    Update,
    Copy,
    Save,
    /// A save finished for the dialog with this id.
    Saved(u64, Result<Option<PathBuf>, String>),
}

/// A template in the menu, shown by its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice(Template);

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct JobChoice(Job);

impl std::fmt::Display for JobChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.label())
    }
}

/// A geometry in the menu, shown by its provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceChoice {
    index: usize,
    label: String,
    frame: Option<FrameHash>,
}

impl std::fmt::Display for SourceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Default)]
struct GeometrySources {
    key: Option<(TabId, u64, u64)>,
    entries: Vec<(SourceChoice, Source)>,
}

/// The open dialog. Numbers stay as typed so a half-typed field is not
/// rewritten; they are read when the file is written.
pub(super) struct Dialog {
    /// Tells this dialog's save receipts from an earlier dialog's.
    id: u64,
    atoms: Vec<u64>,
    /// A TS export uses the saved frames rather than the drawing's model.
    ts_source: Option<TsSource>,
    name: String,
    program: Program,
    job: Job,
    /// The template the fields started from.
    template: Template,
    method: String,
    method_program: Program,
    basis: String,
    basis_before_gamess: Option<String>,
    method_basis_edited: bool,
    metal_basis: String,
    solvation: Solvation,
    last_solvent: Solvent,
    refinement: Refinement,
    refinement_program: Program,
    refinement_extra_program: Option<Program>,
    neb_use_guess: bool,
    charge: String,
    multiplicity: String,
    electronic_state_edited: bool,
    cores: String,
    memory: String,
    title: String,
    title_edited: bool,
    source: Cell<usize>,
    source_frame: Option<FrameHash>,
    sources: RefCell<GeometrySources>,
    extra: String,
    extra_program: Option<Program>,
    irc_points: String,
    /// The new template's name while it is being typed.
    template_name: Option<String>,
    message: String,
    saved: bool,
}

pub(super) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    super::widgets::standard_modal_key(
        key,
        modifiers,
        Message::QcExport(Action::Close),
        Some(Message::QcExport(Action::Save)),
    )
}

/// A file stem from a molecule name: letters, digits, `-` and `_`.
fn stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim_matches('_');
    if stem.is_empty() {
        "molecule".into()
    } else {
        stem.into()
    }
}

/// Lines of the preview with their colour: comments muted, keyword and block
/// lines in the accent colour.
fn line_color(program: Program, line: &str) -> Option<Color> {
    let comment = match program {
        Program::Orca => line.starts_with('#'),
        Program::Gaussian | Program::Gamess => line.starts_with('!'),
        Program::Xyz => false,
    };
    let keyword = match program {
        Program::Gaussian => line.starts_with('%') || line.starts_with('#'),
        Program::Orca => {
            line.starts_with(['!', '%', '*', '$']) || line.trim().eq_ignore_ascii_case("end")
        }
        Program::Gamess => line.starts_with(" $"),
        Program::Xyz => false,
    };
    if comment {
        Some(super::workspace::muted())
    } else if keyword {
        Some(ACCENT)
    } else {
        None
    }
}

impl Dialog {
    pub(super) fn new(atoms: Vec<u64>, name: String, charge: i32, multiplicity: u32) -> Self {
        let default = qc_input::recommended_templates(Program::Gaussian).remove(0);
        let mut dialog = Self {
            id: NEXT_DIALOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            atoms,
            ts_source: None,
            title: String::new(),
            title_edited: false,
            source: Cell::new(0),
            source_frame: None,
            sources: RefCell::default(),
            name,
            program: Program::Gaussian,
            job: Job::OptFreq,
            template: default.clone(),
            method: String::new(),
            method_program: Program::Gaussian,
            basis: String::new(),
            basis_before_gamess: None,
            method_basis_edited: false,
            metal_basis: String::new(),
            solvation: Solvation::GasPhase,
            last_solvent: Solvent::Water,
            refinement: Refinement::for_program(Program::Gaussian),
            refinement_program: Program::Gaussian,
            refinement_extra_program: None,
            neb_use_guess: false,
            charge: charge.to_string(),
            multiplicity: multiplicity.to_string(),
            electronic_state_edited: false,
            cores: String::new(),
            memory: String::new(),
            extra: String::new(),
            extra_program: None,
            irc_points: "30".into(),
            template_name: None,
            message: String::new(),
            saved: false,
        };
        dialog.apply(default);
        dialog
    }

    pub(super) fn with_source(mut self, source: TsSource, job: Job) -> Self {
        self.neb_use_guess = !source.frame.numbers.is_empty();
        self.ts_source = Some(source);
        self.job = job;
        self
    }

    fn apply(&mut self, template: Template) {
        let used_method_basis = self.uses_method_basis();
        self.method = template.method.clone();
        self.method_program = self.program;
        self.basis = template.basis.clone();
        self.basis_before_gamess = None;
        self.method_basis_edited = false;
        self.metal_basis = template.metal_basis.clone();
        self.set_solvation(template.solvation);
        self.job = template.job;
        self.refinement = template
            .refinement
            .clone()
            .unwrap_or_else(|| Refinement::for_program(self.program));
        self.refinement_program = self.program;
        self.refinement_extra_program = Some(self.program);
        self.cores = template.cores.to_string();
        self.memory = template.memory_gb.to_string();
        self.extra = template.extra.clone();
        self.extra_program = Some(self.program);
        self.template = template;
        self.method_changed(used_method_basis);
    }

    fn change_program(&mut self, program: Program) {
        if self.program == program {
            return;
        }
        self.program = program;
        self.message.clear();
        if let Some(previous) = self.basis_before_gamess.take() {
            self.basis = previous;
        }
        if program == Program::Gamess
            && let Some(substitute) = qc_input::nearest_gamess_basis(&self.basis)
        {
            self.basis_before_gamess = Some(std::mem::replace(&mut self.basis, substitute.into()));
        }
        if program == Program::Xyz {
            return;
        }
        let mut notes = Vec::new();
        match qc_input::switch_method(self.method_program, program, &self.method) {
            Ok(method) => {
                if self.method_program == Program::Gaussian
                    && program == Program::Orca
                    && method.starts_with("B3LYP/G")
                    && method != self.method
                {
                    notes.push(format!("ORCA spells this {method}."));
                }
                self.method = method;
                self.method_program = program;
            }
            Err(qc_input::Error::GaussianB3lypVariant) => {}
            Err(error) => notes.push(error.to_string()),
        }
        if let Ok(method) =
            qc_input::switch_method(self.refinement_program, program, &self.refinement.method)
        {
            if self.job == Job::TwoLevel
                && self.refinement_program == Program::Gaussian
                && program == Program::Orca
                && method.starts_with("B3LYP/G")
                && method != self.refinement.method
            {
                let note = format!("ORCA spells this {method}.");
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            self.refinement.method = method;
            self.refinement_program = program;
        }
        let mut cleared = false;
        for (extra, origin) in [
            (&mut self.extra, &mut self.extra_program),
            (
                &mut self.refinement.extra,
                &mut self.refinement_extra_program,
            ),
        ] {
            if origin.is_some_and(|owner| owner != program) {
                cleared |= !extra.trim().is_empty();
                extra.clear();
                *origin = None;
            }
        }
        if cleared {
            notes.push("Cleared template Extra keywords.".into());
        }
        self.message = notes.join("\n");
    }

    fn gaussian_b3lyp_fix(&self) -> Option<Field> {
        let needs_vwn3 = |method: &str, origin| {
            matches!(
                qc_input::switch_method(origin, self.program, method),
                Err(qc_input::Error::GaussianB3lypVariant)
            )
        };
        if needs_vwn3(&self.method, self.method_program) {
            Some(Field::Method)
        } else if self.job == Job::TwoLevel
            && needs_vwn3(&self.refinement.method, self.refinement_program)
        {
            Some(Field::RefinementMethod)
        } else {
            None
        }
    }

    fn set_solvation(&mut self, solvation: Solvation) {
        if let Some(solvent) = solvation.solvent() {
            self.last_solvent = solvent;
        }
        self.solvation = solvation;
    }

    fn solvation_choices(&self) -> [Solvation; 3] {
        [
            Solvation::GasPhase,
            Solvation::Smd(self.last_solvent),
            Solvation::Cpcm(self.last_solvent),
        ]
    }

    fn method_changed(&mut self, used_method_basis: bool) {
        if used_method_basis && !self.uses_method_basis() && self.basis.trim().is_empty() {
            self.basis = "def2-SVP".into();
        }
        if self.single_point_only() {
            self.job = Job::SinglePoint;
        }
    }

    fn single_point_only(&self) -> bool {
        self.program == Program::Orca && qc_input::method_requires_single_point(&self.method)
    }

    fn offers_job(&self, job: Job) -> bool {
        self.program.jobs().contains(&job) && (!self.single_point_only() || job == Job::SinglePoint)
    }

    fn uses_method_basis(&self) -> bool {
        qc_input::method_has_builtin_basis(self.program, &self.method)
    }

    fn metal_basis_note(&self) -> Option<&'static str> {
        match self.program {
            Program::Gamess => Some(qc_input::GAMESS_METAL_BASIS_NOTE),
            _ if self.uses_method_basis() => Some("Included in the method."),
            _ => None,
        }
    }

    fn basis_note(&self) -> Option<String> {
        let previous = self.basis_before_gamess.as_deref()?.trim();
        Some(if previous.is_empty() {
            format!("Using {} for GAMESS", self.basis)
        } else {
            format!("{previous} → {} for GAMESS", self.basis)
        })
    }

    fn field(&mut self, field: Field) -> &mut String {
        match field {
            Field::Method => {
                self.method_basis_edited = true;
                self.method_program = self.program;
                &mut self.method
            }
            Field::Basis => {
                self.basis_before_gamess = None;
                self.method_basis_edited = true;
                &mut self.basis
            }
            Field::MetalBasis => &mut self.metal_basis,
            Field::Charge => {
                self.electronic_state_edited = true;
                &mut self.charge
            }
            Field::Multiplicity => {
                self.electronic_state_edited = true;
                &mut self.multiplicity
            }
            Field::Cores => &mut self.cores,
            Field::Memory => &mut self.memory,
            Field::Title => {
                self.title_edited = true;
                &mut self.title
            }
            Field::Extra => {
                self.extra_program = None;
                &mut self.extra
            }
            Field::IrcPoints => &mut self.irc_points,
            Field::RefinementMethod => {
                self.refinement_program = self.program;
                &mut self.refinement.method
            }
            Field::RefinementBasis => &mut self.refinement.basis,
            Field::RefinementExtra => {
                self.refinement_extra_program = None;
                &mut self.refinement.extra
            }
        }
    }

    fn selected_source<'a>(
        &self,
        sources: &'a [(SourceChoice, Source)],
    ) -> Option<&'a (SourceChoice, Source)> {
        // A run can finish while the dialog is open and move a geometry in the list.
        let Some(frame) = self.source_frame else {
            return sources.first();
        };
        let matches = |(choice, _): &&(SourceChoice, Source)| choice.frame == Some(frame);
        let selected = sources
            .get(self.source.get())
            .filter(matches)
            .or_else(|| sources.iter().find(matches));
        self.source
            .set(selected.map_or(0, |(choice, _)| choice.index));
        selected
    }

    fn electronic_fields(&self, source: Option<&Source>) -> (Cow<'_, str>, Cow<'_, str>) {
        if !self.electronic_state_edited
            && let Some((charge, multiplicity)) = source.and_then(Source::electronic_state)
        {
            (charge.to_string().into(), multiplicity.to_string().into())
        } else {
            (
                self.charge.as_str().into(),
                self.multiplicity.as_str().into(),
            )
        }
    }

    fn electronic_state_warning(&self, source: Option<&Source>) -> Option<String> {
        let (charge, multiplicity) = source.and_then(Source::electronic_state)?;
        (self.electronic_state_edited
            && (self.charge.trim().parse() != Ok(charge)
                || self.multiplicity.trim().parse() != Ok(multiplicity)))
        .then(|| {
            format!(
                "This geometry was calculated with charge {charge} and multiplicity {multiplicity}."
            )
        })
    }

    fn title(&self, source: Option<&Source>) -> String {
        if self.title_edited {
            self.title.clone()
        } else if let Some(source) = source.filter(|source| !source.short.is_empty()) {
            format!("{}, {} (ReShiki)", self.name, source.short)
        } else {
            self.name.clone()
        }
    }

    fn settings(&self, source: Option<&Source>) -> Result<Settings, String> {
        // XYZ disables the number fields and writes none of them.
        let xyz = self.program == Program::Xyz;
        let number = |text: &str, what: &str| -> Result<u32, String> {
            match text.trim().parse() {
                Ok(value) => Ok(value),
                Err(_) if xyz => Ok(1),
                Err(_) => Err(format!("{what} must be a whole number.")),
            }
        };
        let (charge, multiplicity) = self.electronic_fields(source);
        let charge = match charge.trim().parse() {
            Ok(charge) => charge,
            Err(_) if xyz => 0,
            Err(_) => return Err("Charge must be a whole number.".into()),
        };
        if self.method_program != self.program && !xyz {
            qc_input::switch_method(self.method_program, self.program, &self.method)
                .map_err(|error| error.to_string())?;
        }
        let refinement = (self.job == Job::TwoLevel && !xyz)
            .then(|| {
                let method = qc_input::switch_method(
                    self.refinement_program,
                    self.program,
                    &self.refinement.method,
                )
                .map_err(|error| format!("Refine energy: {error}"))?;
                Ok::<_, String>(Refinement {
                    method,
                    ..self.refinement.clone()
                })
            })
            .transpose()?;
        Ok(Settings {
            program: self.program,
            job: self.job,
            excited_states: {
                // The NTO toggle is ORCA's; another program keeps the rest.
                let mut options = self.template.excited_states.clone();
                if self.program != Program::Orca {
                    options.nto_states.clear();
                }
                options
            },
            method: self.method.clone(),
            basis: if self.uses_method_basis() {
                String::new()
            } else {
                self.basis.clone()
            },
            metal_basis: if self.uses_method_basis() {
                String::new()
            } else if self.metal_basis.trim().is_empty() {
                SAME_AS_MAIN.into()
            } else {
                self.metal_basis.clone()
            },
            solvation: self.solvation,
            charge,
            multiplicity: number(&multiplicity, "Multiplicity")?,
            cores: number(&self.cores, "Cores")?,
            memory_gb: number(&self.memory, "Memory")?,
            title: self.title(source),
            extra: self.extra.clone(),
            // A hidden field never blocks the file.
            irc_points: if self.job == Job::Irc {
                number(&self.irc_points, "IRC points")?
            } else {
                30
            },
            neb_images: 12,
            neb_use_guess: self.neb_use_guess,
            refinement,
        })
    }

    fn file_name(&self) -> String {
        format!("{}.{}", self.file_stem(), self.program.extension())
    }

    fn file_stem(&self) -> String {
        let stem = self
            .ts_source
            .as_ref()
            .map_or_else(|| stem(&self.name), |source| source.stem(self.job));
        qc_input::default_stem(&stem, self.program)
    }
}

/// What the molecule's 3D model gives the dialog.
enum Model {
    Ready { frame: Frame, stale: bool },
    Generating,
    Missing,
    Unsupported(String),
}

/// A snapshot that can render again after the save dialog chooses a file name.
pub(super) struct Input {
    settings: Settings,
    stem: String,
    geometry: InputGeometry,
    unit: crate::appearance::EnergyUnit,
}

enum InputGeometry {
    Molecule(Frame, Option<Arc<CalcResult>>),
    TransitionState(TsSource),
}

impl Input {
    fn output(&self) -> Result<Output, String> {
        let generator = format!("ReShiki {}", env!("CARGO_PKG_VERSION"));
        match &self.geometry {
            InputGeometry::TransitionState(source) => {
                source.output(&self.settings, &self.stem, &generator, self.unit)
            }
            InputGeometry::Molecule(frame, result) => qc_input::write(
                &self.settings,
                &Geometry {
                    frame,
                    reactant: None,
                    product: None,
                    result: result.as_deref(),
                },
                &self.stem,
                &generator,
            )
            .map_err(|error| error.to_string()),
        }
    }

    pub(super) fn write(mut self, path: &Path) -> Result<(), String> {
        if self.settings.program == Program::Orca {
            self.stem = path
                .file_stem()
                .ok_or("Choose an input file name.")?
                .to_string_lossy()
                .into_owned();
        }
        let output = self.output()?;
        if let Some(directory) = path.parent() {
            // Never replace a file the save dialog did not ask about, or write
            // an input that would refer to a previous export's companion.
            let kept: Vec<_> = output
                .companions
                .iter()
                .filter(|file| directory.join(&file.name).exists())
                .map(|file| file.name.as_str())
                .collect();
            if !kept.is_empty() {
                return Err(format!(
                    "Input not saved; {} already exists beside it and was not replaced.",
                    kept.join(", ")
                ));
            }
        }
        super::files::write(path, output.main.text.as_bytes())?;
        if let Some(directory) = path.parent() {
            for file in output.companions {
                super::files::write(&directory.join(&file.name), file.text.as_bytes())?;
            }
        }
        Ok(())
    }
}

impl App {
    fn input_templates(&self, program: Program) -> Vec<Template> {
        qc_input::recommended_templates(program)
            .into_iter()
            .chain(self.appearance.input_templates.iter().cloned())
            .collect()
    }

    /// The drawn molecule of the selection, or of the drawing's only 3D model
    /// when nothing is selected. Its charge and spin come from the drawing as
    /// it is now, even when the model is older.
    fn export_molecule(&self) -> Option<Vec<u64>> {
        let doc = &self.tab.doc;
        let seed = if self.tab.selected.is_empty() {
            match doc.models.as_slice() {
                [model] => model.linked_ids(doc).first().copied(),
                _ => None,
            }
        } else {
            reshiki::models3d::selected_molecule(doc, &self.tab.selected)?
                .first()
                .copied()
        }?;
        // A model can join several drawn molecules (ions read from a file):
        // its atoms all go into the file, so they all count for the charge.
        let mut atoms = reshiki::molecule_names::component(doc, seed);
        if let Some(model) = doc.models.iter().find(|model| model.contains(seed)) {
            for id in model.linked_ids(doc) {
                if !atoms.contains(&id) {
                    atoms.push(id);
                }
            }
        }
        Some(atoms)
    }

    fn open_qc_export(&mut self) -> Task<Message> {
        let Some(atoms) = self.export_molecule() else {
            self.status = "Select one molecule to export as calculation input.".into();
            self.error = true;
            return Task::none();
        };
        let doc = &self.tab.doc;
        let (charge, unpaired) = doc
            .atoms
            .iter()
            .filter(|atom| atoms.contains(&atom.id))
            .fold((0, 0u32), |(charge, unpaired), atom| {
                let radicals = if atom.singlet {
                    0
                } else {
                    u32::from(atom.radical_electrons)
                };
                (charge + atom.charge, unpaired + radicals)
            });
        let name = reshiki::molecule_names::label(doc, &atoms)
            .map(|name| name.text.clone())
            .or_else(|| self.export_stem())
            .unwrap_or_else(|| "molecule".into());
        let dialog = Dialog::new(atoms, name, charge, unpaired + 1);
        self.show_qc_export(dialog)
    }

    pub(super) fn show_qc_export(&mut self, dialog: Dialog) -> Task<Message> {
        self.qc_export = Some(dialog);
        self.context_menu = None;
        self.palette = None;
        iced::widget::operation::focus(METHOD)
    }

    pub(super) fn qc_export_action(&mut self, action: Action) -> Task<Message> {
        if let Action::Open = action {
            return self.open_qc_export();
        }
        if let Action::Saved(id, result) = action {
            // A receipt for an earlier dialog only reports in the status bar.
            let dialog = self.qc_export.as_mut().filter(|dialog| dialog.id == id);
            match result {
                Ok(None) => {}
                Ok(Some(path)) => {
                    if let Some(dialog) = dialog {
                        let name = path.file_name().unwrap_or(path.as_os_str());
                        dialog.message = format!(
                            "Saved {} · choose another program or Close",
                            name.to_string_lossy()
                        );
                        dialog.saved = true;
                    }
                    (self.status, self.error) = (format!("Saved {}", path.display()), false);
                }
                Err(error) => match dialog {
                    Some(dialog) => dialog.message = error,
                    None => (self.status, self.error) = (error, true),
                },
            }
            return Task::none();
        }
        let state_before_edit = if let Action::Field(Field::Charge | Field::Multiplicity, _) =
            &action
            && let Some(dialog) = self
                .qc_export
                .as_ref()
                .filter(|dialog| !dialog.electronic_state_edited)
        {
            let sources = self.qc_sources(dialog);
            dialog
                .selected_source(&sources)
                .and_then(|(_, source)| source.electronic_state())
        } else {
            None
        };
        let Some(dialog) = &mut self.qc_export else {
            return Task::none();
        };
        match action {
            Action::Open | Action::Saved(..) => {}
            Action::Close => {
                self.qc_export = None;
                return iced::advanced::widget::operate(super::keyboard_drawing::ReleaseFocus);
            }
            Action::Program(program) => dialog.change_program(program),
            Action::Job(job) => {
                if dialog.offers_job(job) {
                    dialog.job = job;
                    if job == Job::ExcitedStates && !dialog.method_basis_edited {
                        let defaults = qc_input::excited_states_template();
                        dialog.method = defaults.method;
                        dialog.basis = defaults.basis;
                        dialog.method_program = dialog.program;
                    }
                }
                dialog.message.clear();
            }
            Action::Ntos(on) => {
                let options = &mut dialog.template.excited_states;
                options.nto_states = if on {
                    (1..=options.n_states).collect()
                } else {
                    Vec::new()
                };
            }
            Action::Template(choice) => {
                dialog.apply(choice.0);
                dialog.method_basis_edited = true;
                dialog.message.clear();
            }
            Action::Source(choice) => {
                dialog.source.set(choice.index);
                dialog.source_frame = choice.frame;
            }
            Action::Field(field, value) => {
                if let Some((charge, multiplicity)) = state_before_edit {
                    dialog.charge = charge.to_string();
                    dialog.multiplicity = multiplicity.to_string();
                }
                let used_method_basis = field == Field::Method && dialog.uses_method_basis();
                *dialog.field(field) = value;
                if field == Field::Method {
                    dialog.method_changed(used_method_basis);
                }
                dialog.message.clear();
            }
            Action::BasisPreset(basis) => {
                *dialog.field(Field::Basis) = basis.into();
            }
            Action::Solvation(solvation) => dialog.set_solvation(solvation),
            Action::NebGuess(use_guess) => dialog.neb_use_guess = use_guess,
            Action::NameTemplate => {
                dialog.template_name = Some(String::new());
                return iced::widget::operation::focus("qc-export-template-name");
            }
            Action::TemplateName(name) => dialog.template_name = Some(name),
            Action::SaveTemplate => {
                let name = dialog.template_name.take().unwrap_or_default();
                let name = name.trim();
                if name.is_empty() {
                    return Task::none();
                }
                let template = match dialog.settings(None) {
                    Ok(settings) => Template {
                        name: name.into(),
                        method: settings.method,
                        basis: dialog.basis.clone(),
                        metal_basis: dialog.metal_basis.clone(),
                        job: settings.job,
                        excited_states: settings.excited_states,
                        refinement: settings.refinement,
                        cores: settings.cores,
                        memory_gb: settings.memory_gb,
                        extra: settings.extra,
                        solvation: settings.solvation,
                        only: Some(settings.program),
                    },
                    Err(error) => {
                        dialog.message = error;
                        return Task::none();
                    }
                };
                let saved = &mut self.appearance.input_templates;
                match saved.iter_mut().find(|t| {
                    t.name == template.name && (t.only == template.only || **t == dialog.template)
                }) {
                    Some(existing) => *existing = template.clone(),
                    None => saved.push(template.clone()),
                }
                dialog.template = template;
                dialog.message = match self.appearance.save() {
                    Ok(()) => format!("Saved the template \u{201c}{name}\u{201d}"),
                    Err(error) => format!("Could not save the template: {error}"),
                };
            }
            Action::DeleteTemplate => {
                let saved = &mut self.appearance.input_templates;
                let Some(index) = saved.iter().position(|t| *t == dialog.template) else {
                    return Task::none();
                };
                let removed = saved.remove(index);
                if let Some(default) = qc_input::recommended_templates(dialog.program)
                    .into_iter()
                    .next()
                {
                    dialog.template = default;
                }
                dialog.message = match self.appearance.save() {
                    Ok(()) => format!("Deleted the template \u{201c}{}\u{201d}", removed.name),
                    Err(error) => format!("Could not save the templates: {error}"),
                };
            }
            Action::Generate => {
                // The model is made for the selection; select the molecule.
                self.tab.selected = dialog.atoms.clone();
                self.tab
                    .key_object
                    .refresh(&self.tab.doc, &self.tab.selected);
                return self.models3d_action(super::models3d::Action::Show(Display::Both));
            }
            Action::Update => {
                self.tab.selected = dialog.atoms.clone();
                self.tab
                    .key_object
                    .refresh(&self.tab.doc, &self.tab.selected);
                return self.models3d_action(super::models3d::Action::Update);
            }
            Action::Copy | Action::Save => {
                let id = dialog.id;
                let (message, task) = match self
                    .qc_input()
                    .and_then(|input| input.output().map(|output| (input, output)))
                {
                    Ok((input, output)) if matches!(action, Action::Save) => {
                        return save(input, output.main.name, id);
                    }
                    Ok((_, output)) => (
                        "Copied the file text".into(),
                        iced::clipboard::write(output.main.text),
                    ),
                    Err(error) => (error, Task::none()),
                };
                if let Some(dialog) = &mut self.qc_export {
                    dialog.message = message;
                }
                return task;
            }
        }
        Task::none()
    }

    fn qc_model(&self, dialog: &Dialog, source: Option<&Source>) -> Model {
        if let Some(frame) = source.and_then(|source| source.frame.as_ref()) {
            return Model::Ready {
                frame: frame.clone(),
                stale: false,
            };
        }
        let doc = &self.tab.doc;
        let Some((index, model)) = doc
            .models
            .iter()
            .enumerate()
            .find(|(_, model)| dialog.atoms.iter().any(|id| model.contains(*id)))
        else {
            return if self.pending(&dialog.atoms).is_some() {
                Model::Generating
            } else {
                Model::Missing
            };
        };
        let Some(points) = model.points(doc) else {
            return Model::Missing;
        };
        let mut numbers = Vec::with_capacity(points.len());
        for (symbol, _) in &points {
            match reshiki::editing::ELEMENTS.iter().position(|e| e == symbol) {
                Some(i) => numbers.push(i as u8 + 1),
                None => {
                    return Model::Unsupported(format!(
                        "The 3D model has an atom no input format can name ({symbol})."
                    ));
                }
            }
        }
        let mut drawing_atoms = model.geometry_sources();
        drawing_atoms.resize(points.len(), None);
        let isotopes = drawing_atoms
            .iter()
            .map(|id| {
                id.and_then(|id| doc.atom(id))
                    .and_then(|atom| u16::try_from(atom.isotope).ok())
                    .unwrap_or(0)
            })
            .collect();
        let frame = Frame {
            numbers,
            positions_angstrom: points.iter().map(|(_, xyz)| xyz.map(f64::from)).collect(),
            isotopes,
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms,
        };
        Model::Ready {
            frame,
            stale: self.model_stale(index),
        }
    }

    fn qc_sources<'a>(&self, dialog: &'a Dialog) -> Ref<'a, [(SourceChoice, Source)]> {
        let key = (self.tab.id, self.tab.file_epoch, self.tab.revision);
        if dialog.sources.borrow().key != Some(key) {
            let model_count = self
                .tab
                .doc
                .models
                .iter()
                .find(|model| dialog.atoms.iter().any(|&id| model.contains(id)))
                .map(|model| model.atoms.len() + model.hydrogens.len());
            let sources = match &dialog.ts_source {
                Some(ts) => vec![Source::saved((*ts.frame).clone(), ts.label())],
                None => self.xtb_geometry_sources(&dialog.atoms),
            };
            let entries = sources
                .into_iter()
                .enumerate()
                .map(|(index, source)| {
                    let count = source
                        .frame
                        .as_ref()
                        .map(|frame| frame.numbers.len())
                        .or(model_count);
                    let label = match count {
                        Some(count) => format!("{} · {count} atoms", source.label),
                        None => source.label.clone(),
                    };
                    let choice = SourceChoice {
                        index,
                        label,
                        frame: source.frame.as_ref().map(Frame::hash),
                    };
                    (choice, source)
                })
                .collect();
            *dialog.sources.borrow_mut() = GeometrySources {
                key: Some(key),
                entries,
            };
        }
        Ref::map(dialog.sources.borrow(), |cache| cache.entries.as_slice())
    }

    /// The files the dialog would write, or why it cannot.
    #[cfg(test)]
    pub(super) fn qc_output(&self) -> Result<Output, String> {
        self.qc_input()?.output()
    }

    pub(super) fn qc_input(&self) -> Result<Input, String> {
        let dialog = self.qc_export.as_ref().ok_or_else(String::new)?;
        let sources = self.qc_sources(dialog);
        let (_, source) = dialog.selected_source(&sources).ok_or(GEOMETRY_CHANGED)?;
        self.qc_input_for(
            dialog,
            source,
            self.qc_model(dialog, Some(source)),
            self.appearance.energy_unit,
        )
    }

    fn qc_output_for(
        &self,
        dialog: &Dialog,
        source: &Source,
        model: Model,
        unit: crate::appearance::EnergyUnit,
    ) -> Result<Output, String> {
        self.qc_input_for(dialog, source, model, unit)?.output()
    }

    fn qc_metal_elements(&self, dialog: &Dialog, model: &Model) -> Vec<u8> {
        if let Some(ts) = &dialog.ts_source {
            return qc_input::metal_elements(ts.frame.numbers.iter().copied());
        }
        if let Model::Ready {
            frame,
            stale: false,
        } = model
        {
            return qc_input::metal_elements(frame.numbers.iter().copied());
        }
        let numbers = dialog.atoms.iter().filter_map(|&id| {
            let atom = self.tab.doc.atom(id)?;
            reshiki::editing::ELEMENTS
                .iter()
                .position(|&symbol| symbol == atom.element)
                .map(|index| index as u8 + 1)
        });
        qc_input::metal_elements(numbers)
    }

    fn metal_basis_field<'a>(
        &self,
        dialog: &'a Dialog,
        model: &Model,
    ) -> Option<Element<'a, Message>> {
        if dialog.program == Program::Xyz {
            return None;
        }
        let metals = self.qc_metal_elements(dialog, model);
        if metals.is_empty() {
            return None;
        }
        let symbols = metals
            .iter()
            .filter_map(|&z| reshiki::editing::ELEMENTS.get(usize::from(z) - 1).copied())
            .collect::<Vec<_>>()
            .join(", ");
        let label = format!("Heavy-atom basis ({symbols})");
        if let Some(note) = dialog.metal_basis_note() {
            return Some(
                column![
                    text(label).size(11).style(muted_text),
                    text(note).size(11).style(muted_text),
                    (dialog.program == Program::Gamess
                        && !dialog.metal_basis.is_empty()
                        && dialog.metal_basis != SAME_AS_MAIN)
                        .then(|| {
                            iced::widget::button(text("Use main basis").size(11)).on_press(
                                Message::QcExport(Action::Field(
                                    Field::MetalBasis,
                                    SAME_AS_MAIN.into(),
                                )),
                            )
                        }),
                ]
                .spacing(3)
                .into(),
            );
        }
        let selected = if dialog.metal_basis.is_empty() {
            SAME_AS_MAIN
        } else {
            &dialog.metal_basis
        };
        let presets = match dialog.program {
            Program::Gaussian => GAUSSIAN_METAL_BASIS_PRESETS,
            Program::Orca => ORCA_METAL_BASIS_PRESETS,
            Program::Gamess | Program::Xyz => return None,
        };
        let field = preset_field(
            METAL_BASIS,
            &label,
            Field::MetalBasis,
            &dialog.metal_basis,
            selected,
            presets.to_vec(),
            select_metal_basis_preset,
        );
        Some(column![field,].spacing(3).into())
    }

    fn qc_input_for(
        &self,
        dialog: &Dialog,
        source: &Source,
        model: Model,
        unit: crate::appearance::EnergyUnit,
    ) -> Result<Input, String> {
        let settings = dialog.settings(Some(source))?;
        if let Some(ts) = &dialog.ts_source {
            return Ok(Input {
                settings,
                stem: dialog.file_stem(),
                geometry: InputGeometry::TransitionState(ts.clone()),
                unit,
            });
        }
        let mut frame = match model {
            Model::Ready { stale: true, .. } => {
                return Err(
                    "The drawing changed since this 3D model was made: update the model first."
                        .into(),
                );
            }
            Model::Ready { frame, .. } => frame,
            _ => return Err("The molecule needs a 3D model first.".into()),
        };
        frame.charge = settings.charge;
        frame.multiplicity = settings.multiplicity;
        let result = if settings.job == Job::Frequencies {
            let hash = frame.hash();
            self.tab
                .doc
                .science
                .results
                .iter()
                .rev()
                .map(|stored| &stored.result)
                .find(|result| {
                    result.frame == hash
                        && result.task == CalcTask::Optimize
                        && result.status == Status::Converged
                })
                .cloned()
        } else {
            None
        };
        Ok(Input {
            settings,
            stem: dialog.file_stem(),
            geometry: InputGeometry::Molecule(frame, result),
            unit,
        })
    }

    pub(super) fn with_qc_export<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let Some(dialog) = &self.qc_export else {
            return no_modal(base);
        };
        let send = |action: Action| Message::QcExport(action);
        let input =
            |id: &'static str, label: &'static str, field: Field, value: &str, enabled: bool| {
                let mut input = reshiki::accessibility::text_input(id, label, "", value)
                    .style(crate::appearance::input_style)
                    .size(12)
                    .padding([6, 8]);
                if enabled {
                    input = input.on_input(move |value| send(Action::Field(field, value)));
                }
                column![text(label).size(11).style(muted_text), input]
                    .spacing(3)
                    .width(Length::Fill)
            };
        let xyz = dialog.program == Program::Xyz;
        let caption = |label: &'static str| text(label).size(11).style(muted_text).width(70);
        let method = (!xyz).then(|| {
            preset_field(
                METHOD,
                "Method",
                Field::Method,
                &dialog.method,
                &dialog.method,
                method_presets(dialog.program),
                select_method_preset,
            )
        });
        let basis = (!xyz).then(|| -> Element<'_, Message> {
            if dialog.uses_method_basis() {
                return column![
                    text("Basis").size(11).style(muted_text),
                    text("Included in the method.").size(12).style(muted_text),
                ]
                .spacing(3)
                .into();
            }
            let field = preset_field(
                BASIS,
                "Basis",
                Field::Basis,
                &dialog.basis,
                &dialog.basis,
                if dialog.program == Program::Gamess {
                    GAMESS_BASIS_PRESETS.to_vec()
                } else {
                    BASIS_PRESETS.to_vec()
                },
                Action::BasisPreset,
            );
            column![
                field,
                dialog
                    .basis_note()
                    .map(|note| text(note).size(11).style(muted_text)),
            ]
            .spacing(3)
            .into()
        });

        // Program
        let programs = row![
            caption("Program"),
            segmented(
                Program::ALL
                    .map(|program| {
                        Segment::new(
                            format!("qc-export-program-{}", program.label().to_lowercase()),
                            program.label(),
                            dialog.program == program,
                            Some(send(Action::Program(program))),
                        )
                    })
                    .into_iter()
                    .chain(["Q-Chem", "Turbomole"].map(|later| {
                        Segment::new(format!("qc-export-program-{later}"), later, false, None)
                            .hint("Coming later")
                    })),
                Fit::Compact,
            ),
            text("coming later").size(11).style(muted_text),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        // Template
        let choices: Vec<Choice> = self
            .input_templates(dialog.program)
            .into_iter()
            .filter(|t| t.only.is_none_or(|only| only == dialog.program))
            .map(Choice)
            .collect();
        let current = choices.iter().find(|c| c.0 == dialog.template).cloned();
        let picker = reshiki::accessibility::select(
            "qc-export-template",
            "Template",
            choices.clone(),
            current
                .as_ref()
                .map_or_else(String::new, ToString::to_string),
            move |choice| send(Action::Template(choice)),
            crate::appearance::close_on_escape(
                crate::appearance::pick_list(choices, current, move |choice| {
                    send(Action::Template(choice))
                })
                .width(Length::Fill)
                .text_size(12)
                .padding([6, 8]),
            ),
        );
        let user_template = self.appearance.input_templates.contains(&dialog.template);
        let template_actions: Element<'_, Message> = match &dialog.template_name {
            Some(name) => row![
                reshiki::accessibility::text_input(
                    "qc-export-template-name",
                    "Template name",
                    "Template name",
                    name
                )
                .style(crate::appearance::input_style)
                .on_input(move |name| send(Action::TemplateName(name)))
                .on_submit(send(Action::SaveTemplate))
                .size(12)
                .padding([5, 8]),
                reshiki::accessibility::button(
                    "qc-export-template-save",
                    "Save template",
                    text("Save").size(12)
                )
                .padding([5, 9])
                .style(control(false))
                .on_press(send(Action::SaveTemplate)),
            ]
            .spacing(4)
            .into(),
            None => row![
                reshiki::accessibility::button(
                    "qc-export-template-new",
                    "Save as template",
                    text("Save as template…").size(11)
                )
                .padding([4, 8])
                .style(crate::appearance::secondary)
                .on_press_maybe((!xyz).then(|| send(Action::NameTemplate))),
                Space::new().width(12),
                reshiki::accessibility::button(
                    "qc-export-template-delete",
                    "Delete template",
                    text("Delete template").size(11)
                )
                .padding([4, 8])
                .style(crate::appearance::destructive)
                .on_press_maybe(user_template.then(|| send(Action::DeleteTemplate))),
            ]
            .into(),
        };

        let endpoints = dialog
            .ts_source
            .as_ref()
            .is_some_and(TsSource::has_endpoints);
        let mut common_tasks = row![].spacing(4);
        for (job, label) in COMMON_JOBS {
            if dialog.program.jobs().contains(&job) {
                common_tasks = common_tasks.push(
                    reshiki::accessibility::button(
                        format!("qc-export-job-{job:?}"),
                        job.label(),
                        text(label).size(12),
                    )
                    .checked(dialog.job == job)
                    .padding([6, 8])
                    .style(control(dialog.job == job))
                    .on_press_maybe(dialog.offers_job(job).then(|| send(Action::Job(job)))),
                );
            }
        }
        let more_choices: Vec<_> = dialog
            .program
            .jobs()
            .iter()
            .copied()
            .filter(|job| {
                dialog.offers_job(*job) && !COMMON_JOBS.iter().any(|&(common, _)| common == *job)
            })
            .map(JobChoice)
            .collect();
        let more_tasks = (!more_choices.is_empty()).then(|| {
            let current = more_choices
                .iter()
                .find(|choice| choice.0 == dialog.job)
                .copied();
            let pick_task = move |choice: JobChoice| send(Action::Job(choice.0));
            reshiki::accessibility::select(
                "qc-export-more-tasks",
                "More tasks",
                more_choices.clone(),
                current.map_or_else(|| "More tasks".into(), |job| job.to_string()),
                pick_task,
                crate::appearance::close_on_escape(
                    crate::appearance::pick_list(more_choices, current, pick_task)
                        .placeholder("More tasks")
                        .text_size(12)
                        .padding([4, 8]),
                ),
            )
        });
        let memory = input(
            "qc-export-memory",
            "Memory (GB)",
            Field::Memory,
            &dialog.memory,
            !xyz,
        );
        let memory: Element<'_, Message> = if dialog.program == Program::Orca {
            let detail = match (
                dialog.cores.trim().parse::<u32>(),
                dialog.memory.trim().parse::<u32>(),
            ) {
                (Ok(cores), Ok(gb)) if cores > 0 && gb > 0 => {
                    let mb = qc_input::orca_memory_per_core(cores, gb);
                    format!("{mb} MB per ORCA core with 25% headroom.")
                }
                _ => "ORCA memory per core uses 25% headroom.".into(),
            };
            tooltip(
                memory,
                container(text(detail).size(12))
                    .padding(6)
                    .style(container::rounded_box),
                tooltip::Position::Top,
            )
            .into()
        } else {
            memory.into()
        };
        if let Some(more_tasks) = more_tasks {
            common_tasks = common_tasks.push(more_tasks);
        }
        let irc = dialog.job == Job::Irc && !xyz;

        let sources = self.qc_sources(dialog);
        let selected = dialog.selected_source(&sources);
        let source = selected.map(|(_, source)| source);
        let title = dialog.title(source);
        let (charge, multiplicity) = dialog.electronic_fields(source);
        let model = self.qc_model(dialog, source);
        let geometry_picker = (sources.len() > 1 || selected.is_none()).then(|| {
            let choices: Vec<_> = sources.iter().map(|(choice, _)| choice.clone()).collect();
            let current = selected.map(|(choice, _)| choice.clone());
            reshiki::accessibility::select(
                "qc-export-geometry",
                "Geometry",
                choices.clone(),
                current
                    .as_ref()
                    .map_or_else(String::new, ToString::to_string),
                move |choice| send(Action::Source(choice)),
                crate::appearance::close_on_escape(
                    crate::appearance::pick_list(choices, current, move |choice| {
                        send(Action::Source(choice))
                    })
                    .placeholder("Choose a geometry")
                    .width(Length::Fill)
                    .text_size(11)
                    .padding([6, 8]),
                ),
            )
        });
        let choosing_geometry = geometry_picker.is_some();
        let geometry: Element<'_, Message> = match &model {
            Model::Ready { frame, stale } => {
                let mut lines = column![source.filter(|_| !choosing_geometry).map(|source| {
                    text(format!("{} · {} atoms", source.label, frame.numbers.len())).size(12)
                })]
                .spacing(2);
                if *stale {
                    lines = lines.push((!LITE).then(|| {
                        reshiki::accessibility::button(
                            "qc-export-update",
                            "Update 3D model",
                            text("Update 3D model").size(12),
                        )
                        .padding([5, 9])
                        .style(control(false))
                        .on_press(send(Action::Update))
                    }));
                    lines = lines.push(
                        text(if LITE {
                            "The drawing changed after this model was made. Update the model in full ReShiki."
                        } else {
                            "The drawing changed after this model was made; update the 3D model first."
                        })
                            .size(11)
                            .style(crate::appearance::text_color(WARNING)),
                    );
                }
                lines.into()
            }
            Model::Generating => text("Making the 3D model…").size(12).into(),
            Model::Missing => row![
                (!choosing_geometry).then(|| {
                    text(if LITE {
                        "No 3D model yet. Make one in full ReShiki."
                    } else {
                        "No 3D model yet."
                    })
                    .size(12)
                    .width(Length::Fill)
                }),
                (!LITE).then(|| {
                    reshiki::accessibility::button(
                        "qc-export-generate",
                        "Generate 3D model",
                        text("Generate 3D model").size(12),
                    )
                    .padding([5, 9])
                    .style(control(false))
                    .on_press(send(Action::Generate))
                }),
            ]
            .align_y(Alignment::Center)
            .into(),
            Model::Unsupported(reason) => text(reason.clone())
                .size(12)
                .style(crate::appearance::text_color(ERROR))
                .into(),
        };

        let job_note = if dialog.single_point_only() {
            "DLPNO single point only"
        } else {
            ""
        };
        let form = column![
            column![
                text("Template").size(11).style(muted_text),
                picker,
                template_actions
            ]
            .spacing(3),
            method,
            basis,
            self.metal_basis_field(dialog, &model),
            (!xyz).then(|| solvent_fields(dialog.solvation, dialog.solvation_choices())),
            column![
                (!xyz).then(|| text("Task").size(11).style(muted_text)),
                common_tasks.wrap(),
                text(job_note).size(11).style(muted_text),
                (dialog.program == Program::Orca && dialog.job == Job::ExcitedStates).then(|| {
                    let options = &dialog.template.excited_states;
                    let on = !options.nto_states.is_empty();
                    // With triplets, ORCA writes NTOs for the singlets only.
                    let label = if options.triplets {
                        "NTOs for singlet states"
                    } else {
                        "NTOs for every state"
                    };
                    reshiki::accessibility::button("qc-export-ntos", label, text(label).size(12))
                        .padding([2, 6])
                        .checked(on)
                        .style(control(on))
                        .on_press(send(Action::Ntos(!on)))
                }),
            ]
            .spacing(4),
            (dialog.job == Job::NebTs && endpoints && !xyz).then(|| {
                checkbox(dialog.neb_use_guess)
                    .label("Use TS guess")
                    .on_toggle(|use_guess| Message::QcExport(Action::NebGuess(use_guess)))
            }),
            (dialog.job == Job::TwoLevel && dialog.program.jobs().contains(&Job::TwoLevel)).then(
                || {
                    column![
                        text("Refine electronic energy").size(11).style(muted_text),
                        input(
                            "qc-export-refine-method",
                            "Method",
                            Field::RefinementMethod,
                            &dialog.refinement.method,
                            true
                        ),
                        input(
                            "qc-export-refine-basis",
                            "Basis",
                            Field::RefinementBasis,
                            &dialog.refinement.basis,
                            true
                        ),
                        input(
                            "qc-export-refine-extra",
                            "Extra keywords",
                            Field::RefinementExtra,
                            &dialog.refinement.extra,
                            true
                        ),
                    ]
                    .spacing(4)
                }
            ),
            row![
                input("qc-export-charge", "Charge", Field::Charge, &charge, !xyz),
                input(
                    "qc-export-multiplicity",
                    "Multiplicity",
                    Field::Multiplicity,
                    &multiplicity,
                    !xyz
                ),
            ]
            .spacing(8),
            (!dialog.electronic_state_edited).then(|| {
                let hint = if dialog.ts_source.is_some() {
                    "Charge and multiplicity from the TS result"
                } else if source.and_then(Source::electronic_state).is_some() {
                    "Charge and multiplicity from the xTB geometry"
                } else {
                    "Charge and multiplicity from the drawing"
                };
                text(hint).size(11).style(muted_text)
            }),
            row![
                input(
                    "qc-export-cores",
                    "Cores",
                    Field::Cores,
                    &dialog.cores,
                    !xyz
                ),
                memory,
            ]
            .spacing(8),
            irc.then(|| input(
                "qc-export-irc",
                "IRC points (each way)",
                Field::IrcPoints,
                &dialog.irc_points,
                true
            )),
            input("qc-export-title", "Title", Field::Title, &title, true),
            input(
                "qc-export-extra",
                "Extra keywords",
                Field::Extra,
                &dialog.extra,
                !xyz
            ),
            column![
                text("Geometry").size(11).style(muted_text),
                geometry_picker,
                geometry
            ]
            .spacing(3),
        ]
        .spacing(10)
        .width(330);

        // Preview
        let output = if let Some(source) = source {
            self.qc_output_for(dialog, source, model, self.appearance.energy_unit)
        } else {
            Err(GEOMETRY_CHANGED.into())
        };
        let file_name = output
            .as_ref()
            .map_or_else(|_| dialog.file_name(), |output| output.main.name.clone());
        let preview: Element<'_, Message> = match &output {
            Ok(output) => {
                let spans: Vec<_> = output
                    .main
                    .text
                    .lines()
                    .map(|line| {
                        let span: text::Span<'_> = span(format!("{line}\n")).font(Font::MONOSPACE);
                        match line_color(dialog.program, line) {
                            Some(color) => span.color(color),
                            None => span,
                        }
                    })
                    .collect();
                rich_text(spans).size(12).into()
            }
            Err(error) => {
                let fix = dialog.gaussian_b3lyp_fix().filter(|_| {
                    error.ends_with(&qc_input::Error::GaussianB3lypVariant.to_string())
                });
                column![
                    text(error.clone())
                        .size(12)
                        .style(crate::appearance::text_color(ERROR)),
                    fix.map(|field| {
                        accessible_command(
                            "qc-export-gaussian-b3lyp",
                            "Use Gaussian B3LYP-D3(BJ)",
                            "Use Gaussian B3LYP-D3(BJ)",
                        )
                        .on_press(send(Action::Field(field, GAUSSIAN_B3LYP_D3BJ.into())))
                    }),
                ]
                .spacing(6)
                .into()
            }
        };
        let preview = container(scrollable(
            container(preview).padding(10).width(Length::Fill),
        ))
        .height(390)
        .width(Length::Fill)
        .style(|theme| {
            crate::appearance::container(
                theme,
                container::Style {
                    background: Some(Color::from_rgb8(248, 250, 250).into()),
                    border: Border {
                        radius: 8.into(),
                        width: 1.,
                        color: Color::from_rgb8(220, 226, 226),
                    },
                    ..Default::default()
                },
            )
        });
        let mut notes = column![].spacing(3);
        if let Some(note) = dialog.electronic_state_warning(source) {
            notes = notes.push(
                text(note)
                    .size(11)
                    .style(crate::appearance::text_color(WARNING)),
            );
        }
        if let Ok(output) = &output {
            if !xyz {
                notes = notes.push(
                    text(qc_input::output_check(dialog.job, &dialog.method))
                        .size(11)
                        .style(muted_text),
                );
                if dialog.ts_source.is_none()
                    && let Some(hint) = conformer_protomer_hint(&self.tab.doc, &dialog.atoms)
                {
                    notes = notes.push(text(hint).size(11).style(muted_text));
                }
                if !dialog.solvation.is_gas_phase()
                    && matches!(dialog.job, Job::OptFreq | Job::Frequencies | Job::TwoLevel)
                {
                    notes = notes.push(
                        text("Check the solution standard state (1 M).")
                            .size(11)
                            .style(muted_text),
                    );
                }
            }
            if !output.companions.is_empty() {
                let also: Vec<_> = output.companions.iter().map(|f| f.name.as_str()).collect();
                notes = notes.push(
                    text(format!("Also written beside it: {}", also.join(", ")))
                        .size(11)
                        .style(muted_text),
                );
            }
            for warning in &output.warnings {
                notes = notes.push(
                    text(warning.clone())
                        .size(11)
                        .style(crate::appearance::text_color(WARNING)),
                );
            }
        }
        if output.is_err() && !xyz {
            if let Some(warning) = qc_input::extra_syntax_warning(dialog.program, &dialog.extra) {
                notes = notes.push(
                    text(warning)
                        .size(11)
                        .style(crate::appearance::text_color(WARNING)),
                );
            }
            if dialog.job == Job::TwoLevel
                && let Some(warning) =
                    qc_input::extra_syntax_warning(dialog.program, &dialog.refinement.extra)
            {
                notes = notes.push(
                    text(format!("Refine energy · {warning}"))
                        .size(11)
                        .style(crate::appearance::text_color(WARNING)),
                );
            }
        }
        let side = column![
            row![
                text("Preview · exact file text")
                    .size(11)
                    .style(muted_text)
                    .width(Length::Fill),
                text(file_name.clone()).size(11).style(muted_text),
            ],
            preview,
            notes,
        ]
        .spacing(6)
        .width(Length::Fill);

        let ready = output.is_ok();
        let companions = output.as_ref().map_or(0, |o| o.companions.len());
        let extension = dialog.program.extension();
        let save_label = match companions {
            0 => format!("Save .{extension}…"),
            1 => format!("Save .{extension} + 1 file…"),
            n => format!("Save .{extension} + {n} files…"),
        };
        let cancel = if dialog.saved { "Close" } else { "Cancel" };
        let footer = super::widgets::dialog_actions(
            [
                reshiki::accessibility::button(
                    "qc-export-copy",
                    "Copy the file text",
                    text("Copy").size(12),
                )
                .padding([7, 12])
                .style(control(false))
                .on_press_maybe(ready.then(|| send(Action::Copy)))
                .into(),
                text(dialog.message.clone())
                    .size(12)
                    .style(muted_text)
                    .width(Length::Fill)
                    .into(),
            ],
            reshiki::accessibility::button("qc-export-cancel", cancel, text(cancel).size(12))
                .padding([7, 12])
                .style(control(false))
                .on_press(send(Action::Close)),
            super::workspace::hover_hint(
                reshiki::accessibility::button(
                    "qc-export-save",
                    save_label.clone(),
                    text(save_label).size(12),
                )
                .padding([7, 12])
                .style(crate::appearance::primary)
                .on_press_maybe(ready.then(|| send(Action::Save))),
                format!("Save {file_name}…"),
                tooltip::Position::Top,
            ),
        );

        let content = column![
            column![
                text(format!("Export input file · {}", dialog.name)).size(16),
                text("Writes a text input for another program. Nothing runs here.")
                    .size(12)
                    .style(muted_text),
            ]
            .spacing(2),
            programs,
            scrollable(row![form, side].spacing(18))
                .height(Length::Fill)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().spacing(8),
                )),
            footer,
        ]
        .spacing(14)
        .height(Length::Fill);
        modal(
            base,
            content.into(),
            960.,
            760.,
            Placement::Center,
            send(Action::Close),
        )
    }
}

fn conformer_protomer_hint(doc: &Document, ids: &[u64]) -> Option<&'static str> {
    let selected: HashSet<_> = ids.iter().copied().collect();
    let heavy: HashMap<_, _> = doc
        .atoms
        .iter()
        .filter(|atom| atom.element != "H" && selected.contains(&atom.id))
        .map(|atom| (atom.id, atom))
        .collect();
    let mut neighbours: HashMap<u64, Vec<(u64, u8)>> = HashMap::new();
    for bond in &doc.bonds {
        if matches!(bond.order, 1..=4) && heavy.contains_key(&bond.a) && heavy.contains_key(&bond.b)
        {
            neighbours
                .entry(bond.a)
                .or_default()
                .push((bond.b, bond.order));
            neighbours
                .entry(bond.b)
                .or_default()
                .push((bond.a, bond.order));
        }
    }
    let links = |id| -> &[(u64, u8)] { neighbours.get(&id).map_or(&[], Vec::as_slice) };
    let element = |id| heavy.get(&id).map_or("", |atom| atom.element.as_str());
    let acyl = |id| {
        links(id)
            .iter()
            .any(|&(next, order)| order == 2 && matches!(element(next), "O" | "S"))
    };
    let ionizable = heavy
        .iter()
        .any(|(&id, atom)| match (atom.element.as_str(), links(id)) {
            ("N", attached) => {
                atom.radical_electrons == 0
                    && attached.len() <= 3
                    && (!atom.aromatic
                        || atom.charge != 0
                        || (attached.len() == 2 && atom.explicit_h == 0))
                    && !attached
                        .iter()
                        .any(|&(next, order)| order == 3 || (order == 1 && acyl(next)))
            }
            ("O" | "S", _) if atom.charge != 0 => true,
            ("O" | "S", [(next, 1)]) => {
                atom.element == "S"
                    || acyl(*next)
                    || heavy.get(next).is_some_and(|atom| atom.aromatic)
            }
            _ => false,
        });
    let rotatable = doc.bonds.iter().any(|bond| {
        let (a, b) = (bond.a, bond.b);
        if bond.order != 1
            || [a, b].into_iter().any(|id| {
                let attached = links(id);
                attached.len() < 2 || attached.iter().any(|&(_, order)| order == 3)
            })
        {
            return false;
        }
        if (element(a) == "N" && acyl(b)) || (element(b) == "N" && acyl(a)) {
            return false;
        }
        // A second path between the endpoints puts this bond in a ring.
        let mut visited = HashSet::from([a]);
        let mut pending: Vec<_> = links(a)
            .iter()
            .map(|&(id, _)| id)
            .filter(|&id| id != b)
            .collect();
        while let Some(next) = pending.pop() {
            if next == b {
                return false;
            }
            if visited.insert(next) {
                pending.extend(links(next).iter().map(|&(id, _)| id));
            }
        }
        true
    });
    match (rotatable, ionizable) {
        (true, true) => Some("Compare conformers and plausible protonation states."),
        (true, false) => Some("Compare conformers."),
        (false, true) => Some("Compare plausible protonation states."),
        (false, false) => None,
    }
}

fn method_presets(program: Program) -> Vec<&'static str> {
    METHOD_PRESETS
        .into_iter()
        .filter(|method| qc_input::validate_method_program(program, method).is_ok())
        .collect()
}

fn select_method_preset(label: &str) -> Action {
    Action::Field(Field::Method, label.into())
}

fn select_metal_basis_preset(basis: &str) -> Action {
    let value = if basis == SAME_AS_MAIN { "" } else { basis };
    Action::Field(Field::MetalBasis, value.into())
}

fn preset_field<'a>(
    id: &'static str,
    label: &str,
    field: Field,
    value: &'a str,
    preset_value: &str,
    presets: Vec<&'static str>,
    on_selected: impl Fn(&'static str) -> Action + Copy + 'static,
) -> Element<'a, Message> {
    let select = move |preset| Message::QcExport(on_selected(preset));
    let picker = reshiki::accessibility::select(
        format!("{id}-presets"),
        format!("{label} presets"),
        presets.clone(),
        preset_value,
        select,
        crate::appearance::close_on_escape(
            crate::appearance::pick_list(presets, None::<&str>, select)
                .placeholder("Presets")
                .width(132)
                .text_size(12)
                .padding([6, 8]),
        ),
    );
    let placeholder = if field == Field::MetalBasis {
        SAME_AS_MAIN
    } else {
        ""
    };
    let input = reshiki::accessibility::text_input(id, label, placeholder, value)
        .on_input(move |value| Message::QcExport(Action::Field(field, value)))
        .style(crate::appearance::input_style)
        .size(12)
        .padding([6, 8]);
    column![
        text(label.to_owned()).size(11).style(muted_text),
        row![input, picker].spacing(6).align_y(Alignment::Center),
    ]
    .spacing(3)
    .into()
}

fn solvent_fields(solvation: Solvation, models: [Solvation; 3]) -> Element<'static, Message> {
    let solvent = solvation.solvent();
    let select_model = |model| Message::QcExport(Action::Solvation(model));
    let model_picker = reshiki::accessibility::select(
        "qc-export-solvation",
        "Solvent model",
        models.to_vec(),
        solvation.to_string(),
        select_model,
        crate::appearance::close_on_escape(
            crate::appearance::pick_list(models, Some(solvation), select_model)
                .width(112)
                .text_size(12)
                .padding([6, 8]),
        ),
    );
    let solvent_picker = solvent.map(|selected| {
        let select_solvent = move |solvent| {
            Message::QcExport(Action::Solvation(match solvation {
                Solvation::Smd(_) => Solvation::Smd(solvent),
                _ => Solvation::Cpcm(solvent),
            }))
        };
        reshiki::accessibility::select(
            "qc-export-solvent",
            "Solvent",
            Solvent::ALL.to_vec(),
            selected.to_string(),
            select_solvent,
            crate::appearance::close_on_escape(
                crate::appearance::pick_list(Solvent::ALL, Some(selected), select_solvent)
                    .width(Length::Fill)
                    .text_size(12)
                    .padding([6, 8]),
            ),
        )
    });
    column![
        text("Solvent").size(11).style(muted_text),
        row![model_picker, solvent_picker]
            .spacing(6)
            .align_y(Alignment::Center),
    ]
    .spacing(3)
    .into()
}

/// Save the main file through the file dialog and its companions beside it.
fn save(input: Input, suggested_name: String, id: u64) -> Task<Message> {
    Task::perform(
        async move {
            let program = input.settings.program;
            let Some(path) = super::files::save_path(
                &format!("Export {} input", program.label()),
                &suggested_name,
                program.extension(),
            )
            .await
            else {
                return Ok(None);
            };
            input.write(&path)?;
            Ok(Some(path))
        },
        move |result| Message::QcExport(Action::Saved(id, result)),
    )
}

#[cfg(test)]
mod tests;
