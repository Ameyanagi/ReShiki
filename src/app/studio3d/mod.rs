//! ReShiki 3D Studio (POC): an independent full-window 3D structure editor for
//! molecules, periodic crystals, supercells, MLIP/FF/xTB setup, and QC/periodic
//! input generation, with clean round-trip Apply back to the active 2D drawing.
mod compute;
mod input;
mod structure;
mod view;
mod viewport;

use super::document_tab::TabId;
use super::{App, Message};
use compute::{
    BackendFamily, ComputeConfig, ComputeResult, ComputeTask, Device, ForceFieldKind, MlipModel,
    XtbMethod, run_local_calculation,
};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::{Element, Task};
use input::{InputConfig, InputFormat, generate_files};
use reshiki::document::Point as World;
use reshiki::models3d::{self, Display, Look, Model3d, Placed};
use reshiki::qc_input::Job as QcJob;
use std::path::PathBuf;
use structure::{Lattice, Preset, Structure, add3, element_info, scale3};
use viewport::{Camera3d, LabelMode, RenderStyle, Tool, ViewportEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorPage {
    Build,
    Cell,
    Compute,
    Input,
}

impl InspectorPage {
    pub(super) const ALL: [Self; 4] = [Self::Build, Self::Cell, Self::Compute, Self::Input];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Cell => "Cell",
            Self::Compute => "Compute",
            Self::Input => "Input",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellField {
    A,
    B,
    C,
    Alpha,
    Beta,
    Gamma,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputField {
    Method,
    Basis,
    Charge,
    Multiplicity,
    Encut,
    Kspacing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewDirection {
    A,
    B,
    C,
    AStar,
    Iso,
}

#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Cancel,
    Apply,
    Undo,
    Redo,
    SelectPage(InspectorPage),
    SetTool(Tool),
    SetActiveElement(String),
    SetRenderStyle(RenderStyle),
    SetLabelMode(LabelMode),
    ToggleHydrogens,
    ToggleFigureLook,
    ToggleShowCell,
    LookAlong(ViewDirection),
    FitCamera,
    Viewport(ViewportEvent),
    SelectAtomFromList(usize),
    ClearSelection,
    SubstituteSelected(String),
    NudgeSelected([f64; 3]),
    BondLengthInput(String),
    ApplyBondLength,
    SetSelectedBond(u8),
    RemoveSelectedBond,
    DeleteSelected,
    AddHydrogens,
    RemoveHydrogens,
    DetectBonds,
    CenterStructure,
    LoadPreset(Preset),
    ImportFile,
    ImportedFile(Result<Option<(String, String)>, String>),
    SetPeriodic(bool),
    CellField(CellField, String),
    ApplyCellParameters,
    SetRepeat(usize, u8),
    ResetRepeat,
    SetCopyOpacity(f32),
    BakeSupercell,
    SetVacuumAxis(usize),
    SetVacuumInput(String),
    AddVacuumSlab,
    WrapToCell,
    SetBackendFamily(BackendFamily),
    SetMlipModel(MlipModel),
    SetForceField(ForceFieldKind),
    SetXtbMethod(XtbMethod),
    SetComputeTask(ComputeTask),
    SetDevice(Device),
    SetFmaxInput(String),
    SetStepsInput(String),
    SetTempInput(String),
    SetWorkerCmd(String),
    ToggleProtocolPreview,
    RunCompute,
    SetInputFormat(InputFormat),
    SetQcJob(QcJob),
    InputField(InputField, String),
    SetDirectCoords(bool),
    SelectInputFile(usize),
    CopyActiveInput,
    SaveActiveInput,
    SavedInput(Result<Option<PathBuf>, String>),
}

/// Captures where the studio was launched from so Apply knows whether it can
/// update the original model in place or should insert a new one.
#[derive(Debug, Clone)]
pub(super) struct Origin {
    pub tab: TabId,
    pub file_epoch: u64,
    pub revision: u64,
    pub model: Option<usize>,
    pub atoms: Vec<u64>,
    pub original_atom_count: usize,
    pub original_elements: Vec<String>,
}

pub(super) struct Studio {
    origin: Origin,
    origin_stale: bool,
    structure: Structure,
    active_preset: Option<Preset>,
    undo_stack: Vec<Structure>,
    redo_stack: Vec<Structure>,
    page: InspectorPage,
    tool: Tool,
    active_element: String,
    selection: Vec<usize>,
    hover: Option<usize>,
    bond_anchor: Option<usize>,
    dragging_snapshot: Option<Structure>,
    camera: Camera3d,
    render_style: RenderStyle,
    label_mode: LabelMode,
    show_hydrogens: bool,
    show_cell: bool,
    figure_look: bool,
    figure_image: Option<crate::canvas::ModelImage>,
    repeat: [u8; 3],
    copy_opacity: f32,
    cell_inputs: [String; 6],
    vacuum_axis: usize,
    vacuum_input: String,
    bond_length_input: String,
    compute: ComputeConfig,
    compute_result: Option<ComputeResult>,
    input: InputConfig,
    status: String,
}

impl Studio {
    pub(super) fn title_name(&self) -> &str {
        &self.structure.name
    }
    fn new(
        origin: Origin,
        structure: Structure,
        active_preset: Option<Preset>,
        rotation: Option<[f32; 4]>,
        repeat: [u8; 3],
    ) -> Self {
        let mut camera = Camera3d::default();
        if let Some(rot) = rotation {
            camera.rotation = rot;
        }
        camera.fit(&structure, repeat);
        let mut input = InputConfig::default();
        input.sync_from_structure(&structure);
        let cell_inputs = format_cell_inputs(structure.cell.as_ref());
        let status = format!(
            "Loaded {} ({} atoms) · Ready",
            structure.name,
            structure.atoms.len()
        );
        Self {
            origin,
            origin_stale: false,
            structure,
            active_preset,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            page: InspectorPage::Build,
            tool: Tool::Select,
            active_element: "C".into(),
            selection: Vec::new(),
            hover: None,
            bond_anchor: None,
            dragging_snapshot: None,
            camera,
            render_style: RenderStyle::BallAndStick,
            label_mode: LabelMode::Heteroatoms,
            show_hydrogens: true,
            show_cell: true,
            figure_look: false,
            figure_image: None,
            repeat,
            copy_opacity: 0.38,
            cell_inputs,
            vacuum_axis: 2,
            vacuum_input: "12.0".into(),
            bond_length_input: "1.50".into(),
            compute: ComputeConfig::default(),
            compute_result: None,
            input,
            status,
        }
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(self.structure.clone());
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.figure_image = None;
    }

    fn sync_cell_inputs(&mut self) {
        self.cell_inputs = format_cell_inputs(self.structure.cell.as_ref());
    }

    fn sync_bond_length_input(&mut self) {
        if self.selection.len() == 2
            && let (Some(&a), Some(&b)) = (self.selection.first(), self.selection.get(1))
            && let Some(d) = self.structure.measure_distance(a, b)
        {
            self.bond_length_input = format!("{d:.3}");
        }
    }

    fn refresh_figure_preview(&mut self, canvas_theme: reshiki::canvas_theme::CanvasTheme) {
        let doc = self.structure.to_reshiki_document(
            self.camera.rotation,
            self.repeat,
            self.render_style.to_model3d_style(),
            Look::Flat,
            canvas_theme,
        );
        let primitives = models3d::primitives(&doc);
        if primitives.is_empty() {
            self.figure_image = None;
            return;
        }
        let (lo, hi) = reshiki::scene::bounds(&primitives);
        let pad = 6.0;
        self.figure_image = Some(crate::canvas::ModelImage::new(
            primitives,
            World::new(lo.x - pad, lo.y - pad),
            World::new(hi.x + pad, hi.y + pad),
        ));
    }

    pub(super) fn geometry_readout(&self) -> Option<String> {
        match self.selection.as_slice() {
            [i] => {
                let atom = self.structure.atoms.get(*i)?;
                let mut text = format!(
                    "{}{} ({:.3}, {:.3}, {:.3}) Å",
                    atom.element,
                    i + 1,
                    atom.xyz[0],
                    atom.xyz[1],
                    atom.xyz[2]
                );
                if let Some(cell) = &self.structure.cell
                    && let Some(f) = cell.fractional(atom.xyz)
                {
                    text.push_str(&format!(" · frac ({:.3}, {:.3}, {:.3})", f[0], f[1], f[2]));
                }
                Some(text)
            }
            [i, j] => {
                let a = self.structure.atoms.get(*i)?;
                let b = self.structure.atoms.get(*j)?;
                let d = self.structure.measure_distance(*i, *j)?;
                Some(format!(
                    "{}{}–{}{}: {d:.3} Å",
                    a.element,
                    i + 1,
                    b.element,
                    j + 1
                ))
            }
            [i, j, k] => {
                let d1 = self.structure.measure_distance(*i, *j)?;
                let d2 = self.structure.measure_distance(*j, *k)?;
                let ang = self.structure.measure_angle_deg(*i, *j, *k)?;
                Some(format!("d12={d1:.3} Å · d23={d2:.3} Å · ∠={ang:.1}°"))
            }
            [i, j, k, l, ..] => {
                let ang = self.structure.measure_angle_deg(*i, *j, *k)?;
                let dih = self.structure.measure_dihedral_deg(*i, *j, *k, *l)?;
                Some(format!("∠={ang:.1}° · Dihedral={dih:+.1}°"))
            }
            [] => None,
        }
    }
}

fn format_cell_inputs(cell: Option<&Lattice>) -> [String; 6] {
    let params = cell.map_or([10.0, 10.0, 10.0, 90.0, 90.0, 90.0], Lattice::parameters);
    [
        format!("{:.3}", params[0]),
        format!("{:.3}", params[1]),
        format!("{:.3}", params[2]),
        format!("{:.2}", params[3]),
        format!("{:.2}", params[4]),
        format!("{:.2}", params[5]),
    ]
}

/// Modal keyboard handler while ReShiki 3D Studio is open.
pub(super) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    if modifiers.command() {
        return match key {
            Key::Character(c) if c.eq_ignore_ascii_case("z") && modifiers.shift() => {
                Some(Message::Studio3d(Action::Redo))
            }
            Key::Character(c) if c.eq_ignore_ascii_case("z") => {
                Some(Message::Studio3d(Action::Undo))
            }
            Key::Named(Named::Enter) => Some(Message::Studio3d(Action::Apply)),
            _ => None,
        };
    }
    if modifiers.is_empty() {
        return match key {
            Key::Named(Named::Escape) => Some(Message::Studio3d(Action::ClearSelection)),
            Key::Named(Named::Delete | Named::Backspace) => {
                Some(Message::Studio3d(Action::DeleteSelected))
            }
            _ => None,
        };
    }
    None
}

impl App {
    pub(super) fn studio3d_workspace(&self) -> Option<Element<'_, Message>> {
        let studio = self.studio3d.as_ref()?;
        let content = view::view(studio, self.tab.doc.canvas_theme, self.tab.doc.color_theme)
            .map(Message::Studio3d);
        Some(content)
    }

    pub(super) fn studio3d_gate(&mut self, message: &Message) -> Option<Task<Message>> {
        if self.studio3d.is_none() {
            return None;
        }
        match message {
            Message::Studio3d(_)
            | Message::Close(_)
            | Message::WindowSize(_)
            | Message::ModifiersChanged(_)
            | Message::Accessibility(_)
            | Message::Autosaved(..)
            | Message::Tick => None,
            Message::Escape => {
                if let Some(studio) = &mut self.studio3d {
                    if !studio.selection.is_empty() || studio.bond_anchor.is_some() {
                        studio.selection.clear();
                        studio.bond_anchor = None;
                        studio.status = "Selection cleared".into();
                        return Some(Task::none());
                    }
                }
                self.studio3d = None;
                self.status = "Closed ReShiki 3D Studio".into();
                Some(Task::none())
            }
            // Swallow 2D canvas shortcuts while 3D Studio is active.
            _ => Some(Task::none()),
        }
    }

    pub(super) fn studio3d_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Open => {
                self.open_studio3d();
                Task::none()
            }
            Action::Cancel => {
                self.studio3d = None;
                self.status = "Returned to 2D drawing".into();
                self.error = false;
                Task::none()
            }
            Action::Apply => {
                self.apply_studio3d_to_document();
                Task::none()
            }
            Action::ImportFile => self.pick_studio3d_import(),
            Action::ImportedFile(result) => {
                self.handle_studio3d_import(result);
                Task::none()
            }
            Action::CopyActiveInput => self.copy_studio3d_input(),
            Action::SaveActiveInput => self.save_studio3d_input(),
            Action::SavedInput(result) => {
                if let Some(studio) = &mut self.studio3d {
                    match result {
                        Ok(Some(path)) => {
                            studio.status = format!("Saved {}", path.display());
                        }
                        Ok(None) => {}
                        Err(err) => {
                            studio.status = format!("Save failed: {err}");
                        }
                    }
                }
                Task::none()
            }
            other => {
                let canvas_theme = self.tab.doc.canvas_theme;
                if let Some(studio) = &mut self.studio3d {
                    handle_studio_local_action(studio, other, canvas_theme);
                }
                Task::none()
            }
        }
    }

    fn open_studio3d(&mut self) {
        // 1. Prefer the currently selected molecule's 3D model, or the first 3D model on the canvas.
        let model_idx = self
            .selected_model()
            .and_then(|(_, idx)| idx)
            .or_else(|| (!self.tab.doc.models.is_empty()).then_some(0));

        let (structure, active_preset, rotation, repeat, origin_model, origin_atoms) =
            if let Some(idx) = model_idx
                && let Some(s) = Structure::from_document_model(&self.tab.doc, idx)
            {
                let m = self.tab.doc.models.get(idx);
                let rot = m.map(|x| x.rotation);
                let rep = m.map_or([1, 1, 1], |x| x.repeat);
                let atoms = m.map_or_else(Vec::new, |x| x.linked_ids(&self.tab.doc));
                (s, None, rot, rep, Some(idx), atoms)
            } else if !self.tab.selected.is_empty()
                && let Some(s) = Structure::from_document_2d(&self.tab.doc, &self.tab.selected)
            {
                (s, None, None, [1, 1, 1], None, self.tab.selected.clone())
            } else if !self.tab.doc.atoms.is_empty() {
                let all_ids: Vec<u64> = self.tab.doc.atoms.iter().map(|a| a.id).collect();
                if let Some(s) = Structure::from_document_2d(&self.tab.doc, &all_ids) {
                    (s, None, None, [1, 1, 1], None, all_ids)
                } else {
                    (
                        Structure::preset(Preset::Benzene),
                        Some(Preset::Benzene),
                        None,
                        [1, 1, 1],
                        None,
                        Vec::new(),
                    )
                }
            } else {
                // Empty canvas: open with Benzene starter so the 3D Studio is immediately rich & interactive!
                (
                    Structure::preset(Preset::Benzene),
                    Some(Preset::Benzene),
                    None,
                    [1, 1, 1],
                    None,
                    Vec::new(),
                )
            };

        let origin = Origin {
            tab: self.tab.id,
            file_epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            model: origin_model,
            atoms: origin_atoms,
            original_atom_count: structure.atoms.len(),
            original_elements: structure.atoms.iter().map(|a| a.element.clone()).collect(),
        };
        let studio = Studio::new(origin, structure, active_preset, rotation, repeat);
        self.studio3d = Some(Box::new(studio));
    }

    fn apply_studio3d_to_document(&mut self) {
        let Some(studio) = self.studio3d.take() else {
            return;
        };
        let same_origin = self.tab.id == studio.origin.tab
            && self.tab.file_epoch == studio.origin.file_epoch
            && self.tab.revision == studio.origin.revision;

        let geometry_only = same_origin
            && studio.origin.model.is_some()
            && studio.structure.atoms.len() == studio.origin.original_atom_count
            && studio
                .structure
                .atoms
                .iter()
                .map(|a| a.element.as_str())
                .eq(studio.origin.original_elements.iter().map(String::as_str));

        let before = self.tab.doc.clone();
        if geometry_only
            && let Some(model_idx) = studio.origin.model
            && let Some(model) = self.tab.doc.models.get_mut(model_idx)
        {
            let positions: Vec<[f64; 3]> = studio.structure.atoms.iter().map(|a| a.xyz).collect();
            let _ = model.set_frame_positions(&positions);
            model.rotation = studio.camera.rotation;
            model.style = studio.render_style.to_model3d_style();
            if let Some(lattice) = studio.structure.cell {
                let crossing = model
                    .cell
                    .as_ref()
                    .map_or_else(Vec::new, |c| c.crossing.clone());
                model.cell = Some(lattice.to_cell(crossing));
                model.repeat = studio.repeat.map(|r| r.clamp(1, 5));
                model.copy_opacity = studio.copy_opacity;
            } else {
                model.cell = None;
                model.repeat = [1, 1, 1];
            }
            if model.display == Display::TwoD {
                model.display = Display::ThreeD;
            }
            models3d::require_version(&mut self.tab.doc);
            self.commit_model(before, false);
            self.status = format!(
                "Updated 3D model from ReShiki 3D ({} atoms)",
                studio.structure.atoms.len()
            );
            self.error = false;
            return;
        }

        // Topology changed or new structure: insert as a clean 3D-backed molecule in the active document!
        let center = studio.structure.center_of_mass();
        let insert_origin = self.tab.camera.center;
        let scale_2d = 28.0_f32;
        let mut placed = Vec::with_capacity(studio.structure.atoms.len());
        let mut new_ids = Vec::with_capacity(studio.structure.atoms.len());
        for atom in &studio.structure.atoms {
            let p2d = World::new(
                insert_origin.x + ((atom.xyz[0] - center[0]) as f32) * scale_2d,
                insert_origin.y - ((atom.xyz[1] - center[1]) as f32) * scale_2d,
            );
            let id = self.tab.doc.add_atom(&atom.element, p2d);
            if let Some(a) = self.tab.doc.atom_mut(id) {
                a.charge = i32::from(atom.charge);
            }
            placed.push(Placed {
                id,
                xyz: atom.xyz.map(|v| v as f32),
            });
            new_ids.push(id);
        }
        for bond in &studio.structure.bonds {
            if let (Some(a), Some(b)) = (placed.get(bond.a), placed.get(bond.b)) {
                self.tab
                    .doc
                    .add_bond(a.id, b.id, bond.order.clamp(1, 3), "plain");
            }
        }
        let mut model = Model3d::new(
            &self.tab.doc,
            placed,
            Vec::new(),
            models3d::ForceField::Mmff94s,
        );
        model.display = Display::ThreeD;
        model.rotation = studio.camera.rotation;
        model.style = studio.render_style.to_model3d_style();
        model.size = 190.0;
        if let Some(lattice) = studio.structure.cell {
            model.cell = Some(lattice.to_cell(Vec::new()));
            model.repeat = studio.repeat.map(|r| r.clamp(1, 5));
            model.copy_opacity = studio.copy_opacity;
        }
        self.tab.doc.models.push(model);
        models3d::require_version(&mut self.tab.doc);
        self.set_selection(new_ids);
        self.commit_model(before, false);
        self.status = format!(
            "Inserted {} ({} atoms) from ReShiki 3D",
            studio.structure.name,
            studio.structure.atoms.len()
        );
        self.error = false;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pick_studio3d_import(&self) -> Task<Message> {
        Task::perform(
            async move {
                let file = rfd::AsyncFileDialog::new()
                    .set_title("Open 3D or Crystal Structure")
                    .add_filter(
                        "3D Structures",
                        &["cif", "xyz", "extxyz", "vasp", "poscar", "contcar", "pdb"],
                    )
                    .pick_file()
                    .await;
                let Some(handle) = file else {
                    return Ok(None);
                };
                let name = handle.file_name();
                let bytes = handle.read().await;
                let text =
                    String::from_utf8(bytes).map_err(|e| format!("File is not UTF-8 text: {e}"))?;
                Ok(Some((name, text)))
            },
            |res| Message::Studio3d(Action::ImportedFile(res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn pick_studio3d_import(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.studio3d {
            studio.status = "File import dialog is desktop-only in this POC".into();
        }
        Task::none()
    }

    fn handle_studio3d_import(&mut self, result: Result<Option<(String, String)>, String>) {
        let Some(studio) = &mut self.studio3d else {
            return;
        };
        let (name, text) = match result {
            Ok(Some(pair)) => pair,
            Ok(None) => return,
            Err(err) => {
                studio.status = format!("Import failed: {err}");
                return;
            }
        };
        let format = reshiki::crystal::format_of(&name).unwrap_or("xyz");
        match reshiki::crystal::read(format, &text) {
            Ok((doc, warnings)) => {
                if let Some(mut s) = Structure::from_document_model(&doc, 0) {
                    s.name = name.clone();
                    s.notes.extend(warnings);
                    studio.push_undo();
                    studio.structure = s;
                    studio.active_preset = None;
                    studio.selection.clear();
                    studio.repeat = [1, 1, 1];
                    studio.compute_result = None;
                    studio.sync_cell_inputs();
                    studio.input.sync_from_structure(&studio.structure);
                    studio.camera.fit(&studio.structure, studio.repeat);
                    studio.status =
                        format!("Imported {name} ({} atoms)", studio.structure.atoms.len());
                } else {
                    studio.status = format!("Could not read 3D atoms from {name}");
                }
            }
            Err(err) => {
                studio.status = format!("Could not parse {name}: {err}");
            }
        }
    }

    fn copy_studio3d_input(&mut self) -> Task<Message> {
        let Some(studio) = &mut self.studio3d else {
            return Task::none();
        };
        match generate_files(&studio.structure, &studio.input, &studio.compute) {
            Ok(files) => {
                let idx = studio.input.active_file.min(files.len().saturating_sub(1));
                if let Some(file) = files.get(idx) {
                    studio.status = format!("Copied {} to clipboard", file.name);
                    return iced::clipboard::write(file.text.clone());
                }
            }
            Err(err) => {
                studio.status = err;
            }
        }
        Task::none()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_studio3d_input(&mut self) -> Task<Message> {
        let Some(studio) = &self.studio3d else {
            return Task::none();
        };
        let Ok(files) = generate_files(&studio.structure, &studio.input, &studio.compute) else {
            return Task::none();
        };
        let idx = studio.input.active_file.min(files.len().saturating_sub(1));
        let Some(active) = files.get(idx).cloned() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Save Calculation Input")
                    .set_file_name(&active.name)
                    .save_file()
                    .await;
                let Some(file) = handle else {
                    return Ok(None);
                };
                let path = file.path().to_path_buf();
                std::fs::write(&path, active.text.as_bytes()).map_err(|e| e.to_string())?;
                Ok(Some(path))
            },
            |res| Message::Studio3d(Action::SavedInput(res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn save_studio3d_input(&mut self) -> Task<Message> {
        self.copy_studio3d_input()
    }
}

fn handle_studio_local_action(
    studio: &mut Studio,
    action: Action,
    canvas_theme: reshiki::canvas_theme::CanvasTheme,
) {
    match action {
        Action::Undo => {
            if let Some(prev) = studio.undo_stack.pop() {
                studio.redo_stack.push(studio.structure.clone());
                studio.structure = prev;
                studio.selection.clear();
                studio.sync_cell_inputs();
                studio.figure_image = None;
                studio.status = "Undone".into();
            }
        }
        Action::Redo => {
            if let Some(next) = studio.redo_stack.pop() {
                studio.undo_stack.push(studio.structure.clone());
                studio.structure = next;
                studio.selection.clear();
                studio.sync_cell_inputs();
                studio.figure_image = None;
                studio.status = "Redone".into();
            }
        }
        Action::SelectPage(page) => {
            studio.page = page;
        }
        Action::SetTool(tool) => {
            studio.tool = tool;
            studio.bond_anchor = None;
            studio.status = tool.hint().into();
        }
        Action::SetActiveElement(el) => {
            studio.active_element = el.clone();
            studio.tool = Tool::Atom;
            studio.status = format!("Atom tool: {el}");
        }
        Action::SetRenderStyle(style) => {
            studio.render_style = style;
            studio.figure_look = false;
        }
        Action::SetLabelMode(mode) => {
            studio.label_mode = mode;
        }
        Action::ToggleHydrogens => {
            studio.show_hydrogens = !studio.show_hydrogens;
        }
        Action::ToggleFigureLook => {
            studio.figure_look = !studio.figure_look;
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
                studio.status = "Showing ReShiki publication figure preview (resvg)".into();
            } else {
                studio.status = "Interactive 3D viewport".into();
            }
        }
        Action::ToggleShowCell => {
            studio.show_cell = !studio.show_cell;
        }
        Action::LookAlong(dir) => {
            match dir {
                ViewDirection::Iso => {
                    let prev_scale = studio.camera.scale;
                    studio.camera = Camera3d::default();
                    studio.camera.scale = prev_scale;
                }
                ViewDirection::A => {
                    let v = studio
                        .structure
                        .cell
                        .map_or([1.0, 0.0, 0.0], |c| c.vectors[0]);
                    studio.camera.look_along_direction(v);
                }
                ViewDirection::B => {
                    let v = studio
                        .structure
                        .cell
                        .map_or([0.0, 1.0, 0.0], |c| c.vectors[1]);
                    studio.camera.look_along_direction(v);
                }
                ViewDirection::C => {
                    let v = studio
                        .structure
                        .cell
                        .map_or([0.0, 0.0, 1.0], |c| c.vectors[2]);
                    studio.camera.look_along_direction(v);
                }
                ViewDirection::AStar => {
                    let v = studio
                        .structure
                        .cell
                        .and_then(|c| c.reciprocal())
                        .map_or([1.0, 0.0, 0.0], |r| r[0]);
                    studio.camera.look_along_direction(v);
                }
            }
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
            }
        }
        Action::FitCamera => {
            studio.camera.fit(&studio.structure, studio.repeat);
        }
        Action::Viewport(ev) => handle_viewport_event(studio, ev, canvas_theme),
        Action::SelectAtomFromList(idx) => {
            if idx < studio.structure.atoms.len() {
                studio.selection = vec![idx];
                studio.sync_bond_length_input();
            }
        }
        Action::ClearSelection => {
            studio.selection.clear();
            studio.bond_anchor = None;
        }
        Action::SubstituteSelected(el) => {
            if !studio.selection.is_empty() {
                studio.push_undo();
                let sel = studio.selection.clone();
                studio.structure.substitute_atoms(&sel, &el);
                studio.compute_result = None;
                studio.status = format!("Substituted {} atom(s) with {el}", sel.len());
            }
        }
        Action::NudgeSelected(delta) => {
            if !studio.selection.is_empty() {
                studio.push_undo();
                for &idx in &studio.selection {
                    if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                        atom.xyz = add3(atom.xyz, delta);
                    }
                }
                studio.sync_bond_length_input();
                studio.compute_result = None;
            }
        }
        Action::BondLengthInput(v) => {
            studio.bond_length_input = v;
        }
        Action::ApplyBondLength => {
            if studio.selection.len() == 2
                && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
                && let Ok(target) = studio.bond_length_input.trim().parse::<f64>()
            {
                studio.push_undo();
                if studio.structure.set_bond_length(a, b, target) {
                    studio.compute_result = None;
                    studio.status = format!("Set distance #{}-#{} to {target:.3} Å", a + 1, b + 1);
                }
            }
        }
        Action::SetSelectedBond(order) => {
            if studio.selection.len() == 2
                && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
            {
                studio.push_undo();
                studio.structure.toggle_or_set_bond(a, b, order);
                studio.status = format!("Set bond #{}-#{} order to {order}", a + 1, b + 1);
            }
        }
        Action::RemoveSelectedBond => {
            if studio.selection.len() == 2
                && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
            {
                studio.push_undo();
                studio.structure.remove_bond(a, b);
                studio.status = format!("Removed bond #{}-#{}", a + 1, b + 1);
            }
        }
        Action::DeleteSelected => {
            if !studio.selection.is_empty() {
                studio.push_undo();
                let count = studio.selection.len();
                let sel = studio.selection.clone();
                studio.structure.delete_atoms(&sel);
                studio.selection.clear();
                studio.bond_anchor = None;
                studio.compute_result = None;
                studio.status = format!("Deleted {count} atom(s)");
            }
        }
        Action::AddHydrogens => {
            studio.push_undo();
            let added = studio.structure.add_hydrogens();
            studio.compute_result = None;
            studio.status = format!("Added {added} hydrogen atom(s)");
        }
        Action::RemoveHydrogens => {
            studio.push_undo();
            let removed = studio.structure.remove_hydrogens();
            studio.selection.clear();
            studio.compute_result = None;
            studio.status = format!("Removed {removed} hydrogen atom(s)");
        }
        Action::DetectBonds => {
            studio.push_undo();
            studio.structure.detect_bonds();
            studio.status = format!("Detected {} covalent bonds", studio.structure.bonds.len());
        }
        Action::CenterStructure => {
            studio.push_undo();
            studio.structure.center_in_cell_or_origin();
            studio.camera.fit(&studio.structure, studio.repeat);
            studio.status = "Centered structure".into();
        }
        Action::LoadPreset(preset) => {
            studio.push_undo();
            studio.structure = Structure::preset(preset);
            studio.active_preset = Some(preset);
            studio.selection.clear();
            studio.bond_anchor = None;
            studio.repeat = if preset.is_periodic() {
                [2, 2, 1]
            } else {
                [1, 1, 1]
            };
            studio.compute_result = None;
            studio.sync_cell_inputs();
            studio.input.sync_from_structure(&studio.structure);
            studio.camera = Camera3d::default();
            studio.camera.fit(&studio.structure, studio.repeat);
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
            }
            studio.status = format!("Loaded preset: {}", preset.label());
        }
        Action::SetPeriodic(enabled) => {
            studio.push_undo();
            if enabled {
                studio.structure.enable_default_cell();
                studio.status = "Enabled periodic unit cell".into();
            } else {
                studio.structure.cell = None;
                studio.repeat = [1, 1, 1];
                studio.status = "Switched to non-periodic molecular mode".into();
            }
            studio.sync_cell_inputs();
            studio.input.sync_from_structure(&studio.structure);
            studio.camera.fit(&studio.structure, studio.repeat);
        }
        Action::CellField(field, value) => {
            let idx = match field {
                CellField::A => 0,
                CellField::B => 1,
                CellField::C => 2,
                CellField::Alpha => 3,
                CellField::Beta => 4,
                CellField::Gamma => 5,
            };
            if let Some(slot) = studio.cell_inputs.get_mut(idx) {
                *slot = value;
            }
        }
        Action::ApplyCellParameters => {
            let parsed: Option<Vec<f64>> = studio
                .cell_inputs
                .iter()
                .map(|s| s.trim().parse::<f64>().ok())
                .collect();
            if let Some(vals) = parsed
                && let [a, b, c, al, be, ga] = vals.as_slice()
                && let Some(new_cell) = Lattice::from_parameters(*a, *b, *c, *al, *be, *ga)
            {
                studio.push_undo();
                // Preserve fractional coordinates when reshaping an existing crystal cell.
                if let Some(old_cell) = studio.structure.cell {
                    for atom in &mut studio.structure.atoms {
                        if let Some(frac) = old_cell.fractional(atom.xyz) {
                            atom.xyz = new_cell.cartesian(frac);
                        }
                    }
                }
                studio.structure.cell = Some(new_cell);
                studio.structure.detect_bonds();
                studio.compute_result = None;
                studio.sync_cell_inputs();
                studio.camera.fit(&studio.structure, studio.repeat);
                studio.status = format!("Updated cell (V = {:.2} Å³)", new_cell.volume());
            } else {
                studio.status =
                    "Invalid lattice parameters (lengths > 0.5 Å, angles 20°–160°)".into();
            }
        }
        Action::SetRepeat(axis, val) => {
            if let Some(slot) = studio.repeat.get_mut(axis) {
                *slot = val.clamp(1, 5);
                studio.status = format!(
                    "Supercell preview {}×{}×{}",
                    studio.repeat[0], studio.repeat[1], studio.repeat[2]
                );
            }
        }
        Action::ResetRepeat => {
            studio.repeat = [1, 1, 1];
            studio.status = "Reset preview repeat to 1×1×1".into();
        }
        Action::SetCopyOpacity(v) => {
            studio.copy_opacity = v.clamp(0.15, 0.80);
        }
        Action::BakeSupercell => {
            studio.push_undo();
            let rep = studio.repeat;
            match studio.structure.bake_supercell(rep) {
                Ok(n) => {
                    studio.repeat = [1, 1, 1];
                    studio.selection.clear();
                    studio.compute_result = None;
                    studio.sync_cell_inputs();
                    studio.camera.fit(&studio.structure, studio.repeat);
                    studio.status = format!(
                        "Baked {}×{}×{} supercell ({n} real atoms)",
                        rep[0], rep[1], rep[2]
                    );
                }
                Err(err) => {
                    let _ = studio.undo_stack.pop();
                    studio.status = err;
                }
            }
        }
        Action::SetVacuumAxis(axis) => {
            studio.vacuum_axis = axis.min(2);
        }
        Action::SetVacuumInput(v) => {
            studio.vacuum_input = v;
        }
        Action::AddVacuumSlab => {
            let vac = studio.vacuum_input.trim().parse::<f64>().unwrap_or(12.0);
            studio.push_undo();
            match studio.structure.add_vacuum_slab(studio.vacuum_axis, vac) {
                Ok(()) => {
                    studio.compute_result = None;
                    studio.sync_cell_inputs();
                    studio.camera.fit(&studio.structure, studio.repeat);
                    let axis_name = match studio.vacuum_axis {
                        0 => "a",
                        1 => "b",
                        _ => "c",
                    };
                    studio.status = format!("Added {vac:.1} Å vacuum along axis {axis_name}");
                }
                Err(err) => {
                    let _ = studio.undo_stack.pop();
                    studio.status = err;
                }
            }
        }
        Action::WrapToCell => {
            studio.push_undo();
            studio.structure.wrap_into_cell();
            studio.status = "Wrapped atoms into primary unit cell [0, 1)³".into();
        }
        Action::SetBackendFamily(fam) => {
            studio.compute.family = fam;
        }
        Action::SetMlipModel(model) => {
            studio.compute.mlip_model = model;
            studio.compute.worker_cmd =
                format!("reshiki-mlip-worker --model {} --jsonl", model.short_id());
        }
        Action::SetForceField(ff) => {
            studio.compute.force_field = ff;
        }
        Action::SetXtbMethod(m) => {
            studio.compute.xtb_method = m;
        }
        Action::SetComputeTask(task) => {
            studio.compute.task = task;
        }
        Action::SetDevice(dev) => {
            studio.compute.device = dev;
        }
        Action::SetFmaxInput(v) => studio.compute.fmax_input = v,
        Action::SetStepsInput(v) => studio.compute.steps_input = v,
        Action::SetTempInput(v) => studio.compute.temp_k_input = v,
        Action::SetWorkerCmd(v) => studio.compute.worker_cmd = v,
        Action::ToggleProtocolPreview => {
            studio.compute.show_protocol = !studio.compute.show_protocol;
        }
        Action::RunCompute => {
            if let Some(reason) = studio
                .compute
                .unavailability_reason(studio.structure.cell.is_some())
            {
                studio.status = reason.into();
                return;
            }
            if studio.compute.task != ComputeTask::SinglePoint {
                studio.push_undo();
            }
            let result = run_local_calculation(&mut studio.structure, &studio.compute);
            studio.sync_cell_inputs();
            studio.sync_bond_length_input();
            studio.status = result.note.clone();
            studio.compute_result = Some(result);
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
            }
        }
        Action::SetInputFormat(fmt) => {
            studio.input.format = fmt;
            studio.input.active_file = 0;
        }
        Action::SetQcJob(job) => {
            studio.input.qc_job = job;
        }
        Action::InputField(field, value) => match field {
            InputField::Method => studio.input.method = value,
            InputField::Basis => studio.input.basis = value,
            InputField::Charge => studio.input.charge = value,
            InputField::Multiplicity => studio.input.multiplicity = value,
            InputField::Encut => studio.input.encut_ev = value,
            InputField::Kspacing => studio.input.kspacing = value,
        },
        Action::SetDirectCoords(direct) => {
            studio.input.direct_coords = direct;
        }
        Action::SelectInputFile(idx) => {
            studio.input.active_file = idx;
        }
        Action::Open
        | Action::Cancel
        | Action::Apply
        | Action::ImportFile
        | Action::ImportedFile(_)
        | Action::CopyActiveInput
        | Action::SaveActiveInput
        | Action::SavedInput(_) => {}
    }
}

fn handle_viewport_event(
    studio: &mut Studio,
    ev: ViewportEvent,
    canvas_theme: reshiki::canvas_theme::CanvasTheme,
) {
    match ev {
        ViewportEvent::Orbit(dx, dy, roll) => {
            studio.camera.rotation = models3d::turn(studio.camera.rotation, dx, dy, roll);
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
            }
        }
        ViewportEvent::Pan(dx, dy) => {
            studio.camera.pan[0] += dx;
            studio.camera.pan[1] += dy;
        }
        ViewportEvent::Zoom(factor) => {
            studio.camera.scale = (studio.camera.scale * factor).clamp(6.0, 220.0);
        }
        ViewportEvent::HoverAtom(h) => {
            studio.hover = h;
        }
        ViewportEvent::BeginAtomDrag { index } => {
            studio.dragging_snapshot = Some(studio.structure.clone());
            if !studio.selection.contains(&index) {
                studio.selection = vec![index];
            }
        }
        ViewportEvent::DragAtom { index, delta_world } => {
            let targets: Vec<usize> = if studio.selection.contains(&index) {
                studio.selection.clone()
            } else {
                vec![index]
            };
            for idx in targets {
                if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                    atom.xyz = add3(atom.xyz, delta_world);
                }
            }
            studio.compute_result = None;
            studio.sync_bond_length_input();
        }
        ViewportEvent::EndAtomDrag => {
            if let Some(before) = studio.dragging_snapshot.take()
                && before != studio.structure
            {
                studio.undo_stack.push(before);
                studio.redo_stack.clear();
                studio.status = "Moved atom(s) in 3D".into();
            }
        }
        ViewportEvent::ClickAtom { index, shift } => match studio.tool {
            Tool::Select | Tool::Move => {
                if shift {
                    if let Some(pos) = studio.selection.iter().position(|&i| i == index) {
                        studio.selection.remove(pos);
                    } else {
                        studio.selection.push(index);
                    }
                } else {
                    studio.selection = vec![index];
                }
                studio.sync_bond_length_input();
            }
            Tool::Measure => {
                if studio.selection.len() >= 4 || studio.selection.contains(&index) {
                    studio.selection = vec![index];
                } else {
                    studio.selection.push(index);
                }
                studio.sync_bond_length_input();
                if let Some(r) = studio.geometry_readout() {
                    studio.status = format!("Measure: {r}");
                }
            }
            Tool::Atom => {
                if let Some(parent) = studio.structure.atoms.get(index).cloned() {
                    studio.push_undo();
                    let r_bond = f64::from(
                        element_info(&parent.element).1 + element_info(&studio.active_element).1,
                    )
                    .clamp(0.95, 2.8);
                    let dir = studio.camera.unrotate_vec([0.65, 0.45, 0.61]);
                    let pos = add3(parent.xyz, scale3(dir, r_bond));
                    let new_idx =
                        studio
                            .structure
                            .add_atom(&studio.active_element, pos, Some(index));
                    studio.selection = vec![new_idx];
                    studio.compute_result = None;
                    studio.status = format!(
                        "Attached {} (#{}) to {}{}",
                        studio.active_element,
                        new_idx + 1,
                        parent.element,
                        index + 1
                    );
                }
            }
            Tool::Bond => {
                if let Some(anchor) = studio.bond_anchor.take() {
                    if anchor != index {
                        studio.push_undo();
                        studio.structure.toggle_or_set_bond(anchor, index, 1);
                        studio.status = format!("Updated bond #{}–#{}", anchor + 1, index + 1);
                    }
                } else {
                    studio.bond_anchor = Some(index);
                    studio.selection = vec![index];
                    studio.status = format!("Bond from atom #{} — click a second atom", index + 1);
                }
            }
            Tool::Erase => {
                studio.push_undo();
                studio.structure.delete_atoms(&[index]);
                studio.selection.clear();
                studio.bond_anchor = None;
                studio.compute_result = None;
                studio.status = format!("Deleted atom #{}", index + 1);
            }
        },
        ViewportEvent::ClickEmpty { world } => match studio.tool {
            Tool::Atom => {
                studio.push_undo();
                let new_idx = studio
                    .structure
                    .add_atom(&studio.active_element, world, None);
                studio.selection = vec![new_idx];
                studio.compute_result = None;
                studio.status = format!("Placed {} (#{})", studio.active_element, new_idx + 1);
            }
            _ => {
                studio.selection.clear();
                studio.bond_anchor = None;
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::compute::{ComputeConfig, ComputeTask, run_local_calculation};
    use super::input::{InputConfig, InputFormat, generate_files};
    use super::structure::{Lattice, Preset, Structure};

    #[test]
    fn supercell_bakes_nacl_2x2x2_to_64_atoms() {
        let mut s = Structure::preset(Preset::NaCl);
        assert_eq!(s.atoms.len(), 8);
        let n = s.bake_supercell([2, 2, 2]).expect("bake 2x2x2 NaCl");
        assert_eq!(n, 64);
        assert_eq!(s.atoms.len(), 64);
        let cell = s.cell.expect("periodic cell");
        let params = cell.parameters();
        assert!((params[0] - 11.2804).abs() < 1e-2);
    }

    #[test]
    fn vacuum_slab_expands_c_axis_and_preserves_atoms() {
        let mut s = Structure::preset(Preset::Silicon);
        let v_before = s.cell.expect("cell").volume();
        s.add_vacuum_slab(2, 10.0).expect("add vacuum");
        let v_after = s.cell.expect("cell").volume();
        assert!(v_after > v_before * 2.5);
        assert_eq!(s.atoms.len(), 8);
    }

    #[test]
    fn lattice_round_trip_parameters_and_fractional() {
        let lat = Lattice::from_parameters(4.5, 5.2, 6.8, 85.0, 95.0, 110.0).expect("valid cell");
        let p = lat.parameters();
        assert!((p[0] - 4.5).abs() < 1e-6);
        assert!((p[1] - 5.2).abs() < 1e-6);
        assert!((p[2] - 6.8).abs() < 1e-6);
        assert!((p[3] - 85.0).abs() < 1e-4);
        assert!((p[4] - 95.0).abs() < 1e-4);
        assert!((p[5] - 110.0).abs() < 1e-4);
        let frac = [0.25, 0.5, 0.75];
        let cart = lat.cartesian(frac);
        let back = lat.fractional(cart).expect("fractional");
        assert!((back[0] - frac[0]).abs() < 1e-6);
        assert!((back[1] - frac[1]).abs() < 1e-6);
        assert!((back[2] - frac[2]).abs() < 1e-6);
    }

    #[test]
    fn generates_orca_vasp_qe_and_ase_mlip_inputs() {
        let mol = Structure::preset(Preset::Benzene);
        let cfg = ComputeConfig::default();
        let mut inp = InputConfig::default();
        inp.format = InputFormat::Orca;
        let orca = generate_files(&mol, &inp, &cfg).expect("orca");
        assert_eq!(orca.len(), 1);
        assert!(orca[0].text.contains("* xyz 0 1"));

        let crys = Structure::preset(Preset::CsPbI3Perovskite);
        inp.format = InputFormat::Vasp;
        let vasp = generate_files(&crys, &inp, &cfg).expect("vasp");
        assert_eq!(vasp.len(), 3);
        assert_eq!(vasp[0].name, "POSCAR");
        assert_eq!(vasp[1].name, "INCAR");
        assert_eq!(vasp[2].name, "KPOINTS");

        inp.format = InputFormat::QuantumEspresso;
        let qe = generate_files(&crys, &inp, &cfg).expect("qe");
        assert!(qe[0].text.contains("CELL_PARAMETERS angstrom"));

        inp.format = InputFormat::AseMlip;
        let ase = generate_files(&crys, &inp, &cfg).expect("ase");
        assert_eq!(ase.len(), 2);
        assert!(ase[0].text.contains("build_calculator"));
    }

    #[test]
    fn local_optimizer_reduces_energy_on_perturbed_molecule() {
        let mut s = Structure::preset(Preset::Ethanol);
        s.atoms[0].xyz[0] -= 0.45;
        let cfg = ComputeConfig {
            task: ComputeTask::GeometryOpt,
            ..ComputeConfig::default()
        };
        let res = run_local_calculation(&mut s, &cfg);
        assert!(res.steps.len() > 2);
        assert!(res.steps.last().unwrap().energy_ev < res.steps[0].energy_ev);
    }
}
