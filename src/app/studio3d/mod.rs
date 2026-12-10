//! ReShiki 3D Studio (POC v2): first-class independent 3D tabs inside ReShiki's
//! unified tab strip, supporting standalone 3D editing (Gaussian/ORCA/VASP/QE/MLIP)
//! AND live linked round-trips with 2D drawing tabs.
mod compute;
pub(crate) mod icons;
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
use iced::{Element, Size, Task};
use input::{InputConfig, InputFormat, generate_files};
use reshiki::document::Point as World;
use reshiki::models3d::{self, Display, Hydrogen, Look, Model3d, Placed};
use reshiki::qc_input::Job as QcJob;
use std::path::PathBuf;
use structure::{Bond3, FragmentKind, Lattice, Preset, Structure, add3, element_info, scale3};
use viewport::{Camera3d, LabelMode, RenderStyle, Tool, ViewportEvent};

pub(super) const INSPECTOR_SCROLL_ID: &str = "studio3d-inspector-scroll";

fn plural(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("{n} {singular}")
    } else {
        format!("{n} {plural}")
    }
}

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
    /// Open a brand-new standalone 3D tab (independent of any 2D drawing).
    OpenNewTab,
    /// Open the active 2D tab's selected molecule/3D model in a linked 3D tab.
    OpenLinkedFromSelection,
    /// Send or apply this 3D tab's structure to the linked 2D tab (or a 2D tab).
    SendTo2d,
    OpenHelp,
    Undo,
    Redo,
    SelectPage(InspectorPage),
    SetTool(Tool),
    SetActiveElement(String),
    TogglePeriodicPicker,
    PickPeriodicElement(String),
    AttachOrSelectFragment(FragmentKind),
    SetRenderStyle(RenderStyle),
    CycleLabelMode,
    ToggleHydrogens,
    TogglePolyhedra,
    ToggleFigureLook,
    ToggleShowCell,
    ToggleCanvasTheme,
    SetColorTheme(reshiki::canvas_theme::ColorTheme),
    TogglePerspective,
    LookAlong(ViewDirection),
    FitCamera,
    ViewportSize(Size),
    Viewport(ViewportEvent),
    SelectAtomFromList(usize),
    SetAtomFilter(String),
    SetAtomTableFractional(bool),
    ToggleShowAllAtoms,
    ToggleFragmentsExpanded,
    SetAtomCoord(usize, String),
    ApplyAtomCoords,
    SetNudgeStep(f64),
    ClearSelection,
    SubstituteSelected(String),
    ToggleFreezeSelected,
    NudgeSelected([f64; 3]),
    BondLengthInput(String),
    ApplyBondLength,
    SlideBondLength(f32),
    SlideBondAngle(f32),
    SlideDihedral(f32),
    SetSelectedBond(u8),
    RemoveSelectedBond,
    DeleteSelected,
    AddHydrogens,
    RemoveHydrogens,
    DetectBonds,
    CenterStructure,
    LoadPreset(Preset),
    ImportFile,
    ImportedFile(Result<Option<(PathBuf, String, String)>, String>),
    SetPeriodic(bool),
    CellField(CellField, String),
    ApplyCellParameters,
    SetRepeat(usize, u8),
    ResetRepeat,
    SetCopyOpacity(f32),
    BakeSupercell,
    SetMiller(usize, String),
    SetMillerPreset(i32, i32, i32),
    SetSlabLayers(String),
    CleaveMillerSlab,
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
    TestMlipWorker,
    CopyWorkerCmd,
    ToggleProtocolPreview,
    ToggleForceVectors,
    ScrubTrajectory(usize),
    ApplyTrajectoryFrame,
    RevertTrajectory,
    RunCompute,
    RunLocalPreview,
    CancelCompute,
    ComputeFinished(TabId, u64, Result<ComputeResult, String>),
    SetInputFormat(InputFormat),
    SetQcJob(QcJob),
    InputField(InputField, String),
    SetDirectCoords(bool),
    SelectInputFile(usize),
    CopyActiveInput,
    SaveActiveInput,
    SaveInputBundle,
    SavedInput(Result<Option<PathBuf>, String>),
    SavedStudioDoc(TabId, usize, Result<Option<PathBuf>, String>),
}

/// Serializable ReShiki 3D Studio document (`.rsk3d.json`) persisted by native Save / Save As.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct StudioDocument {
    format: String,
    structure: Structure,
    repeat: [u8; 3],
    copy_opacity: f32,
    show_cell: bool,
    show_polyhedra: bool,
}

impl StudioDocument {
    const FORMAT_ID: &'static str = "reshiki.studio3d.v1";

    fn from_studio(studio: &Studio) -> Self {
        Self {
            format: Self::FORMAT_ID.into(),
            structure: studio.structure.clone(),
            repeat: studio.repeat,
            copy_opacity: studio.copy_opacity,
            show_cell: studio.show_cell,
            show_polyhedra: studio.show_polyhedra,
        }
    }

    fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    fn from_json(text: &str) -> Result<Self, String> {
        let doc: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if doc.format != Self::FORMAT_ID {
            return Err(format!(
                "Unsupported 3D Studio document format `{}`",
                doc.format
            ));
        }
        Ok(doc)
    }
}

/// Tracks a linked source 2D tab + model when opened from a 2D drawing.
#[derive(Debug, Clone)]
struct Origin {
    tab: TabId,
    file_epoch: u64,
    model: Option<usize>,
    original_atom_count: usize,
    original_elements: Vec<String>,
    _original_bonds: Vec<Bond3>,
}

pub(super) struct Studio {
    origin: Option<Origin>,
    origin_stale: bool,
    structure: Structure,
    active_preset: Option<Preset>,
    undo_stack: Vec<Structure>,
    redo_stack: Vec<Structure>,
    edit_revision: usize,
    saved_revision: usize,
    page: InspectorPage,
    tool: Tool,
    active_element: String,
    active_fragment: FragmentKind,
    periodic_picker_open: bool,
    fragments_expanded: bool,
    selection: Vec<usize>,
    hover: Option<usize>,
    bond_anchor: Option<usize>,
    dragging_snapshot: Option<Structure>,
    camera: Camera3d,
    viewport_size: Size,
    render_style: RenderStyle,
    label_mode: LabelMode,
    show_hydrogens: bool,
    show_polyhedra: bool,
    show_cell: bool,
    figure_look: bool,
    figure_image: Option<crate::canvas::ModelImage>,
    repeat: [u8; 3],
    copy_opacity: f32,
    cell_inputs: [String; 6],
    miller_inputs: [String; 3],
    slab_layers_input: String,
    vacuum_input: String,
    bond_length_input: String,
    atom_coord_inputs: [String; 3],
    nudge_step: f64,
    atom_filter: String,
    atom_table_fractional: bool,
    show_all_atoms: bool,
    compute: ComputeConfig,
    compute_result: Option<ComputeResult>,
    compute_running: bool,
    compute_job_id: u64,
    compute_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pre_apply_structure: Option<Structure>,
    saved_path: Option<PathBuf>,
    input: InputConfig,
    status: String,
}

impl Studio {
    pub(super) fn title_name(&self) -> &str {
        &self.structure.name
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.edit_revision != self.saved_revision
    }

    pub(super) fn mark_saved(&mut self) {
        self.saved_revision = self.edit_revision;
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    fn new(
        origin: Option<Origin>,
        structure: Structure,
        active_preset: Option<Preset>,
        rotation: Option<[f32; 4]>,
        repeat: [u8; 3],
    ) -> Self {
        let viewport_size = Size::new(860.0, 660.0);
        let mut camera = Camera3d::for_structure(&structure);
        if let Some(rot) = rotation {
            camera.rotation = rot;
        }
        camera.fit(&structure, repeat, viewport_size);
        let mut input = InputConfig::default();
        input.sync_from_structure(&structure);
        let cell_inputs = format_cell_inputs(structure.cell.as_ref());
        let is_periodic = structure.cell.is_some();
        let has_poly = structure.has_polyhedra();
        let status = format!(
            "Ready · {} ({})",
            structure.name,
            plural(structure.atoms.len(), "atom", "atoms")
        );
        Self {
            origin,
            origin_stale: false,
            structure,
            active_preset,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            edit_revision: 0,
            saved_revision: 0,
            page: InspectorPage::Build,
            tool: Tool::Select,
            active_element: "C".into(),
            active_fragment: FragmentKind::Methyl,
            periodic_picker_open: false,
            fragments_expanded: false,
            selection: Vec::new(),
            hover: None,
            bond_anchor: None,
            dragging_snapshot: None,
            camera,
            viewport_size,
            render_style: RenderStyle::BallAndStick,
            label_mode: LabelMode::Heteroatoms,
            show_hydrogens: true,
            show_polyhedra: has_poly,
            show_cell: true,
            figure_look: false,
            figure_image: None,
            repeat,
            copy_opacity: 0.34,
            cell_inputs,
            miller_inputs: ["1".into(), "1".into(), "1".into()],
            slab_layers_input: "3".into(),
            vacuum_input: "12.0".into(),
            bond_length_input: "1.50".into(),
            atom_coord_inputs: ["0.000".into(), "0.000".into(), "0.000".into()],
            nudge_step: 0.25,
            atom_filter: String::new(),
            atom_table_fractional: is_periodic,
            show_all_atoms: false,
            compute: ComputeConfig::default(),
            compute_result: None,
            compute_running: false,
            compute_job_id: 0,
            compute_cancel: None,
            pre_apply_structure: None,
            saved_path: None,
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
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.figure_image = None;
    }

    fn sync_cell_inputs(&mut self) {
        self.cell_inputs = format_cell_inputs(self.structure.cell.as_ref());
    }

    fn sync_selection_inputs(&mut self) {
        if self.selection.len() == 1
            && let Some(&idx) = self.selection.first()
            && let Some(atom) = self.structure.atoms.get(idx)
        {
            self.atom_coord_inputs = [
                format!("{:.3}", atom.xyz[0]),
                format!("{:.3}", atom.xyz[1]),
                format!("{:.3}", atom.xyz[2]),
            ];
        }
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
                    "{} #{} · ({:.3}, {:.3}, {:.3}) Å",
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
                    "{} #{} – {} #{}: {d:.3} Å",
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
                Some(format!("∠={ang:.1}° · φ={dih:+.1}°"))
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

/// Returns true when `path` uses a ReShiki 3D Studio document suffix (`.rsk3d` or `.rsk3d.json`).
pub(super) fn is_studio3d_path(path: &std::path::Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    name.ends_with(".rsk3d") || name.ends_with(".rsk3d.json")
}

/// Validates serialized `.rsk3d.json` content before opening it as a 3D Studio tab.
pub(super) fn validate_studio3d_json(text: &str) -> Result<(), String> {
    StudioDocument::from_json(text).map(|_| ())
}

/// Keyboard handler while the active tab is a 3D Studio tab.
/// Escape clears selection and closes popovers without closing the tab.
pub(super) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    if modifiers.command() {
        return match key {
            Key::Character(c) if c.eq_ignore_ascii_case("z") && modifiers.shift() => {
                Some(Message::Studio3d(Action::Redo))
            }
            Key::Character(c) if c.eq_ignore_ascii_case("z") => {
                Some(Message::Studio3d(Action::Undo))
            }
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
    pub(super) fn active_is_studio3d(&self) -> bool {
        self.tab.studio3d.is_some()
    }

    pub(super) fn studio3d_body(&self) -> Option<Element<'_, Message>> {
        let studio = self.tab.studio3d.as_ref()?;
        Some(
            view::view(
                studio,
                self.tab.doc.canvas_theme,
                self.tab.doc.color_theme,
                self.inspector_open,
            )
            .map(Message::Studio3d),
        )
    }

    /// Gate 2D canvas messages while a 3D tab is active while letting the
    /// tab strip, header buttons, Settings, Command Palette, and Undo/Redo work normally.
    pub(super) fn studio3d_gate(&mut self, message: &Message) -> Option<Task<Message>> {
        if self.tab.studio3d.is_none() {
            return None;
        }
        match message {
            Message::Undo => {
                let task = self.studio3d_action(Action::Undo);
                return Some(task);
            }
            Message::Redo => {
                let task = self.studio3d_action(Action::Redo);
                return Some(task);
            }
            Message::Save => {
                return Some(self.save_studio3d_document(false));
            }
            Message::SaveAs => {
                return Some(self.save_studio3d_document(true));
            }
            Message::Escape => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.selection.clear();
                    studio.bond_anchor = None;
                    studio.periodic_picker_open = false;
                    studio.status = "Selection cleared".into();
                }
                return Some(Task::none());
            }
            // Allow app-wide and tab-strip navigation.
            Message::Studio3d(_)
            | Message::Tabs(_)
            | Message::New
            | Message::Open
            | Message::ToggleInspector
            | Message::Settings(_)
            | Message::Commands(_)
            | Message::Updates(_)
            | Message::ToggleHelp
            | Message::Help(_)
            | Message::Close(_)
            | Message::WindowSize(_)
            | Message::ModifiersChanged(_)
            | Message::Accessibility(_)
            | Message::Autosaved(..)
            | Message::Tick => None,
            // Ignore 2D-canvas-only edits while viewing a 3D tab.
            Message::Canvas(_) | Message::Tool(_) | Message::Element(_) => Some(Task::none()),
            _ => None,
        }
    }

    pub(super) fn studio3d_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::OpenNewTab => {
                self.open_studio3d_tab(false);
                Task::none()
            }
            Action::OpenLinkedFromSelection => {
                self.open_studio3d_tab(true);
                Task::none()
            }
            Action::SendTo2d => {
                self.send_studio3d_to_2d();
                Task::none()
            }
            Action::OpenHelp => {
                self.help_open = !self.help_open;
                Task::none()
            }
            Action::ToggleCanvasTheme => {
                let next = self.tab.doc.canvas_theme.toggled();
                self.set_canvas_theme(next);
                let ct = self.tab.doc.canvas_theme;
                if let Some(studio) = &mut self.tab.studio3d {
                    if studio.figure_look {
                        studio.refresh_figure_preview(ct);
                    }
                    studio.status = if ct.is_dark() {
                        "Switched 3D canvas to Dark theme".into()
                    } else {
                        "Switched 3D canvas to Light theme".into()
                    };
                }
                Task::none()
            }
            Action::SetColorTheme(color_theme) => {
                self.tab.doc.color_theme = color_theme;
                let ct = self.tab.doc.canvas_theme;
                if let Some(studio) = &mut self.tab.studio3d {
                    if studio.figure_look {
                        studio.refresh_figure_preview(ct);
                    }
                    studio.status = format!("3D element palette: {color_theme}");
                }
                Task::none()
            }
            Action::ImportFile => self.pick_studio3d_import(),
            Action::ImportedFile(result) => {
                self.handle_studio3d_import(result);
                Task::none()
            }
            Action::CopyActiveInput => self.copy_studio3d_input(),
            Action::CopyWorkerCmd => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status = "Copied worker command to clipboard".into();
                    return iced::clipboard::write(studio.compute.worker_cmd.clone());
                }
                Task::none()
            }
            Action::SaveActiveInput => self.save_studio3d_input(),
            Action::SaveInputBundle => self.save_studio3d_bundle(),
            Action::SavedInput(result) => {
                if let Some(studio) = &mut self.tab.studio3d {
                    match result {
                        Ok(Some(path)) => {
                            studio.status = format!("Exported {}", path.display());
                        }
                        Ok(None) => {}
                        Err(err) => {
                            studio.status = format!("Export failed: {err}");
                        }
                    }
                }
                Task::none()
            }
            Action::SavedStudioDoc(tab_id, saved_rev, result) => {
                let is_active = self.tab.id == tab_id;
                let mut saved_active = false;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    match result {
                        Ok(Some(path)) => {
                            studio.saved_path = Some(path.clone());
                            studio.saved_revision = saved_rev;
                            studio.status = format!("Saved 3D Studio document {}", path.display());
                            saved_active = is_active && !studio.is_dirty();
                        }
                        Ok(None) => {}
                        Err(err) => {
                            studio.status = format!("Save failed: {err}");
                        }
                    }
                }
                if saved_active {
                    self.tab.forget_unsaved();
                }
                Task::none()
            }
            Action::RunCompute => self.run_studio3d_compute(false),
            Action::RunLocalPreview => self.run_studio3d_compute(true),
            Action::CancelCompute => {
                if let Some(studio) = &mut self.tab.studio3d
                    && studio.compute_running
                {
                    if let Some(flag) = studio.compute_cancel.take() {
                        flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    studio.compute_job_id = studio.compute_job_id.wrapping_add(1);
                    studio.compute_running = false;
                    studio.compute.worker_status = "Worker run canceled".into();
                    studio.status = "Worker run canceled".into();
                }
                Task::none()
            }
            Action::ComputeFinished(tab_id, job_id, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id)
                    && studio.compute_job_id == job_id
                {
                    studio.compute_running = false;
                    studio.compute_cancel = None;
                    match result {
                        Ok(res) => {
                            let final_idx = res.active_frame;
                            let final_fmax = res.current_frame().map_or(0.0, |f| f.fmax_ev_a);
                            studio.compute.worker_status = "Completed via JSONL worker".into();
                            studio.status = if res.converged {
                                format!(
                                    "{} converged in {final_idx} steps (Fmax {final_fmax:.3} eV/Å) — click Apply frame to commit",
                                    res.executed_backend
                                )
                            } else {
                                format!(
                                    "{} stopped at step {final_idx} (Fmax {final_fmax:.3} > {:.2} eV/Å)",
                                    res.executed_backend, res.fmax_target
                                )
                            };
                            studio.compute_result = Some(res);
                        }
                        Err(err) => {
                            studio.compute.worker_status = format!("Worker error: {err}");
                            studio.status = format!("Worker failed: {err}");
                        }
                    }
                }
                Task::none()
            }
            Action::LoadPreset(preset) => {
                // Protect unsaved edits by opening a new preset in a fresh 3D tab when dirty.
                let should_open_new_tab = self
                    .tab
                    .studio3d
                    .as_ref()
                    .is_some_and(|s| s.is_dirty() && s.active_preset != Some(preset));
                if should_open_new_tab {
                    let s = Structure::preset(preset);
                    let rep = if preset.is_periodic() {
                        [2, 2, 1]
                    } else {
                        [1, 1, 1]
                    };
                    let studio = Studio::new(None, s, Some(preset), None, rep);
                    self.add_tab();
                    self.tab.untitled_name = Some(studio.title_name().to_owned());
                    self.tab.studio3d = Some(Box::new(studio));
                    self.tab.forget_unsaved();
                } else {
                    let canvas_theme = self.tab.doc.canvas_theme;
                    let mut new_title = None;
                    if let Some(studio) = &mut self.tab.studio3d {
                        handle_studio_local_action(
                            studio,
                            Action::LoadPreset(preset),
                            canvas_theme,
                        );
                        // Loading a preset into a clean tab starts a fresh clean document state.
                        studio.mark_saved();
                        new_title = Some(studio.title_name().to_owned());
                    }
                    if let Some(title) = new_title {
                        self.tab.untitled_name = Some(title);
                    }
                    self.tab.forget_unsaved();
                }
                iced::widget::operation::snap_to(
                    INSPECTOR_SCROLL_ID,
                    iced::widget::operation::RelativeOffset::START,
                )
            }
            Action::SelectPage(page) => {
                self.inspector_open = true;
                let canvas_theme = self.tab.doc.canvas_theme;
                if let Some(studio) = &mut self.tab.studio3d {
                    handle_studio_local_action(studio, Action::SelectPage(page), canvas_theme);
                }
                iced::widget::operation::snap_to(
                    INSPECTOR_SCROLL_ID,
                    iced::widget::operation::RelativeOffset::START,
                )
            }
            other => {
                let canvas_theme = self.tab.doc.canvas_theme;
                if let Some(studio) = &mut self.tab.studio3d {
                    handle_studio_local_action(studio, other, canvas_theme);
                }
                self.tab.forget_unsaved();
                Task::none()
            }
        }
    }

    /// Open a saved `.rsk3d.json` document from the native File -> Open path into a 3D Studio tab.
    pub(super) fn open_studio3d_from_file(&mut self, path: PathBuf, text: String) {
        let Ok(doc) = StudioDocument::from_json(&text) else {
            self.status = format!("Could not read 3D Studio document {}", path.display());
            self.error = true;
            return;
        };
        let mut studio = Studio::new(None, doc.structure, None, None, doc.repeat);
        studio.copy_opacity = doc.copy_opacity;
        studio.show_cell = doc.show_cell;
        studio.show_polyhedra = doc.show_polyhedra;
        studio.saved_path = Some(path.clone());
        studio.mark_saved();
        studio.status = format!("Opened {}", path.display());
        let title = studio.title_name().to_owned();
        self.add_tab();
        self.tab.untitled_name = Some(title);
        self.tab.studio3d = Some(Box::new(studio));
        self.tab.forget_unsaved();
        self.error = false;
    }

    fn studio3d_for_tab_mut(&mut self, tab_id: TabId) -> Option<&mut Studio> {
        if self.tab.id == tab_id {
            self.tab.studio3d.as_deref_mut()
        } else {
            self.tabs
                .background
                .iter_mut()
                .find(|t| t.id == tab_id)
                .and_then(|t| t.studio3d.as_deref_mut())
        }
    }

    /// Open a first-class independent 3D tab in ReShiki's tab strip.
    /// When `link_selection` is true and the active 2D tab has a selected model or molecule,
    /// link the new 3D tab to it; otherwise open a standalone 3D tab.
    fn open_studio3d_tab(&mut self, link_selection: bool) {
        let mut origin = None;
        let mut rotation = None;
        let mut repeat = [1, 1, 1];
        let mut active_preset = None;
        let structure = if link_selection && self.tab.studio3d.is_none() {
            let model_idx = self
                .selected_model()
                .and_then(|(_, idx)| idx)
                .or_else(|| (!self.tab.doc.models.is_empty()).then_some(0));
            if let Some(idx) = model_idx
                && let Some(s) = Structure::from_document_model(&self.tab.doc, idx)
            {
                let m = self.tab.doc.models.get(idx);
                rotation = m.map(|x| x.rotation);
                repeat = m.map_or([1, 1, 1], |x| x.repeat);
                origin = Some(Origin {
                    tab: self.tab.id,
                    file_epoch: self.tab.file_epoch,
                    model: Some(idx),
                    original_atom_count: s.atoms.len(),
                    original_elements: s.atoms.iter().map(|a| a.element.clone()).collect(),
                    _original_bonds: s.bonds.clone(),
                });
                s
            } else if !self.tab.selected.is_empty()
                && let Some(s) = Structure::from_document_2d(&self.tab.doc, &self.tab.selected)
            {
                origin = Some(Origin {
                    tab: self.tab.id,
                    file_epoch: self.tab.file_epoch,
                    model: None,
                    original_atom_count: s.atoms.len(),
                    original_elements: s.atoms.iter().map(|a| a.element.clone()).collect(),
                    _original_bonds: s.bonds.clone(),
                });
                s
            } else {
                active_preset = Some(Preset::Caffeine);
                Structure::preset(Preset::Caffeine)
            }
        } else {
            active_preset = Some(Preset::Caffeine);
            Structure::preset(Preset::Caffeine)
        };

        let studio = Studio::new(origin, structure, active_preset, rotation, repeat);
        self.add_tab();
        self.tab.untitled_name = Some(studio.title_name().to_owned());
        self.tab.studio3d = Some(Box::new(studio));
    }

    /// Send the active 3D tab's structure back into its linked 2D tab or an open 2D tab,
    /// leaving the 3D tab open.
    fn send_studio3d_to_2d(&mut self) {
        let Some(studio) = self.tab.studio3d.as_ref() else {
            return;
        };
        let structure = studio.structure.clone();
        let rotation = studio.camera.rotation;
        let render_style = studio.render_style;
        let repeat = studio.repeat;
        let copy_opacity = studio.copy_opacity;
        let origin = studio.origin.clone();

        // Pick target 2D tab: linked tab if still open and 2D, else first open 2D tab, else create one.
        let target_index = origin
            .as_ref()
            .and_then(|orig| self.tab_index(orig.tab))
            .filter(|&idx| self.strip().nth(idx).is_some_and(|t| t.studio3d.is_none()))
            .or_else(|| self.strip().position(|t| t.studio3d.is_none()));

        if let Some(idx) = target_index {
            self.select_tab(idx);
        } else {
            self.add_tab();
        }

        let in_place_match = origin.as_ref().is_some_and(|orig| {
            self.tab.id == orig.tab
                && self.tab.file_epoch == orig.file_epoch
                && orig.model.is_some()
                && structure.atoms.len() == orig.original_atom_count
                && structure
                    .atoms
                    .iter()
                    .map(|a| a.element.as_str())
                    .eq(orig.original_elements.iter().map(String::as_str))
        });

        let before = self.tab.doc.clone();
        if in_place_match
            && let Some(orig) = &origin
            && let Some(model_idx) = orig.model
            && let Some(model) = self.tab.doc.models.get_mut(model_idx)
        {
            let positions: Vec<[f64; 3]> = structure.atoms.iter().map(|a| a.xyz).collect();
            let _ = model.set_frame_positions(&positions);
            model.rotation = rotation;
            model.style = render_style.to_model3d_style();
            model.notes.retain(|n| !n.starts_with("studio_name:"));
            if let Some(lattice) = structure.cell {
                let crossing = model
                    .cell
                    .as_ref()
                    .map_or_else(Vec::new, |c| c.crossing.clone());
                model.cell = Some(lattice.to_cell(crossing));
                model.repeat = repeat.map(|r| r.clamp(1, 5));
                model.copy_opacity = copy_opacity;
            } else {
                model.cell = None;
                model.repeat = [1, 1, 1];
            }
            if model.display == Display::TwoD {
                model.display = Display::ThreeD;
            }
            // Sync bond-order changes back to linked drawing atoms without duplicating models.
            let sources = model.frame_sources();
            if sources.len() == structure.atoms.len() {
                for bond in &structure.bonds {
                    if let (Some(&Some(id_a)), Some(&Some(id_b))) =
                        (sources.get(bond.a), sources.get(bond.b))
                    {
                        if let Some(existing) = self.tab.doc.bonds.iter_mut().find(|eb| {
                            (eb.a == id_a && eb.b == id_b) || (eb.a == id_b && eb.b == id_a)
                        }) {
                            existing.order = bond.order.clamp(1, 3);
                        } else {
                            self.tab
                                .doc
                                .add_bond(id_a, id_b, bond.order.clamp(1, 3), "plain");
                        }
                    }
                }
            }
            models3d::require_version(&mut self.tab.doc);
            self.commit_model(before, false);
            self.status = format!(
                "Updated linked 3D model ({})",
                plural(structure.atoms.len(), "atom", "atoms")
            );
            self.error = false;
            return;
        }

        // Insert into 2D tab:
        // - Molecules arrive as crisp, directly editable 2D skeletal structures (heavy atoms + Kekulé bonds)
        //   with their full 3D conformer and explicit hydrogens attached in `Model3d`.
        // - Periodic crystals arrive as rotatable 3D models with unit cell + supercell repeats preserved.
        let center = structure.center_of_mass();
        let insert_origin = self.tab.camera.center;
        let is_periodic = structure.cell.is_some();
        let scale_2d = 32.0_f32;
        let mut placed = Vec::with_capacity(structure.atoms.len());
        let mut hydrogens: Vec<Hydrogen> = Vec::new();
        let mut new_ids = Vec::with_capacity(structure.atoms.len());
        let mut idx_to_doc_id: Vec<Option<u64>> = vec![None; structure.atoms.len()];

        for (i, atom) in structure.atoms.iter().enumerate() {
            // For organic molecules, attach terminal H's as implicit 3D hydrogens on their heavy parent
            // so the 2D skeletal formula stays directly editable.
            let is_implicit_h = !is_periodic
                && atom.element == "H"
                && structure.bonds.iter().any(|b| {
                    let other = if b.a == i {
                        Some(b.b)
                    } else if b.b == i {
                        Some(b.a)
                    } else {
                        None
                    };
                    other.is_some_and(|o| structure.atoms.get(o).is_some_and(|a| a.element != "H"))
                });
            if is_implicit_h {
                continue;
            }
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
            if let Some(slot) = idx_to_doc_id.get_mut(i) {
                *slot = Some(id);
            }
        }
        for bond in &structure.bonds {
            let id_a = idx_to_doc_id.get(bond.a).copied().flatten();
            let id_b = idx_to_doc_id.get(bond.b).copied().flatten();
            if let (Some(a), Some(b)) = (id_a, id_b) {
                self.tab.doc.add_bond(a, b, bond.order.clamp(1, 3), "plain");
            } else if let (Some(parent), None) = (id_a, id_b)
                && let Some(h_atom) = structure.atoms.get(bond.b)
            {
                hydrogens.push(Hydrogen {
                    parent,
                    xyz: h_atom.xyz.map(|v| v as f32),
                });
            } else if let (None, Some(parent)) = (id_a, id_b)
                && let Some(h_atom) = structure.atoms.get(bond.a)
            {
                hydrogens.push(Hydrogen {
                    parent,
                    xyz: h_atom.xyz.map(|v| v as f32),
                });
            }
        }
        let mut model = Model3d::new(
            &self.tab.doc,
            placed,
            hydrogens,
            models3d::ForceField::Mmff94s,
        );
        model.display = if is_periodic {
            Display::ThreeD
        } else {
            Display::TwoD
        };
        model.rotation = rotation;
        model.style = render_style.to_model3d_style();
        model.size = 190.0;
        if let Some(lattice) = structure.cell {
            model.cell = Some(lattice.to_cell(Vec::new()));
            model.repeat = repeat.map(|r| r.clamp(1, 5));
            model.copy_opacity = copy_opacity;
        }
        self.tab.doc.models.push(model);
        models3d::require_version(&mut self.tab.doc);
        self.set_selection(new_ids);
        self.commit_model(before, false);
        self.status = format!(
            "Sent {} ({}) from 3D tab",
            structure.name,
            plural(structure.atoms.len(), "atom", "atoms")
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
                        &[
                            "rsk3d", "json", "cif", "xyz", "extxyz", "vasp", "poscar", "contcar",
                            "pdb",
                        ],
                    )
                    .pick_file()
                    .await;
                let Some(handle) = file else {
                    return Ok(None);
                };
                let path = handle.path().to_path_buf();
                let name = handle.file_name();
                let bytes = handle.read().await;
                let text =
                    String::from_utf8(bytes).map_err(|e| format!("File is not UTF-8 text: {e}"))?;
                Ok(Some((path, name, text)))
            },
            |res| Message::Studio3d(Action::ImportedFile(res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn pick_studio3d_import(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "File import dialog is desktop-only in this POC".into();
        }
        Task::none()
    }

    fn handle_studio3d_import(
        &mut self,
        result: Result<Option<(PathBuf, String, String)>, String>,
    ) {
        let Some(studio) = &mut self.tab.studio3d else {
            return;
        };
        let (path, name, text) = match result {
            Ok(Some(triple)) => triple,
            Ok(None) => return,
            Err(err) => {
                studio.status = format!("Import failed: {err}");
                return;
            }
        };
        if (name.ends_with(".rsk3d.json") || name.ends_with(".rsk3d"))
            && let Ok(doc) = StudioDocument::from_json(&text)
        {
            studio.push_undo();
            let is_periodic = doc.structure.cell.is_some();
            studio.structure = doc.structure;
            studio.active_preset = None;
            studio.saved_path = Some(path);
            studio.selection.clear();
            studio.repeat = doc.repeat;
            studio.copy_opacity = doc.copy_opacity;
            studio.show_cell = doc.show_cell;
            studio.show_polyhedra = doc.show_polyhedra;
            studio.atom_table_fractional = is_periodic;
            studio.compute_result = None;
            studio.sync_cell_inputs();
            studio.input.sync_from_structure(&studio.structure);
            studio.camera = Camera3d::for_structure(&studio.structure);
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
            studio.mark_saved();
            studio.status = format!(
                "Opened {name} ({})",
                plural(studio.structure.atoms.len(), "atom", "atoms")
            );
            self.tab.untitled_name = Some(studio.title_name().to_owned());
            self.tab.forget_unsaved();
            return;
        }
        let format = reshiki::crystal::format_of(&name).unwrap_or("xyz");
        match reshiki::crystal::read(format, &text) {
            Ok((doc, warnings)) => {
                if let Some(mut s) = Structure::from_document_model(&doc, 0) {
                    s.name = name.clone();
                    s.notes.extend(warnings);
                    studio.push_undo();
                    let is_periodic = s.cell.is_some();
                    studio.structure = s;
                    studio.active_preset = None;
                    studio.saved_path = None;
                    studio.selection.clear();
                    studio.repeat = [1, 1, 1];
                    studio.show_polyhedra = studio.structure.has_polyhedra();
                    studio.atom_table_fractional = is_periodic;
                    studio.compute_result = None;
                    studio.sync_cell_inputs();
                    studio.input.sync_from_structure(&studio.structure);
                    studio.camera = Camera3d::for_structure(&studio.structure);
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status = format!(
                        "Imported {name} ({})",
                        plural(studio.structure.atoms.len(), "atom", "atoms")
                    );
                    self.tab.untitled_name = Some(name);
                    self.tab.forget_unsaved();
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
        let Some(studio) = &mut self.tab.studio3d else {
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
        let Some(studio) = &self.tab.studio3d else {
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

    #[cfg(not(target_arch = "wasm32"))]
    fn save_studio3d_bundle(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let Ok(files) = generate_files(&studio.structure, &studio.input, &studio.compute) else {
            return Task::none();
        };
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Choose Folder for Calculation Bundle")
                    .pick_folder()
                    .await;
                let Some(dir) = handle else {
                    return Ok(None);
                };
                let folder = dir.path().to_path_buf();
                for f in &files {
                    std::fs::write(folder.join(&f.name), f.text.as_bytes())
                        .map_err(|e| e.to_string())?;
                }
                Ok(Some(folder))
            },
            |res| Message::Studio3d(Action::SavedInput(res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn save_studio3d_bundle(&mut self) -> Task<Message> {
        self.copy_studio3d_input()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_studio3d_document(&mut self, force_save_as: bool) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let saved_rev = studio.edit_revision;
        let Ok(json) = StudioDocument::from_studio(studio).to_json_pretty() else {
            return Task::none();
        };
        let existing_path = (!force_save_as)
            .then(|| studio.saved_path.clone())
            .flatten();
        let default_name = format!(
            "{}.rsk3d.json",
            studio
                .structure
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                })
                .collect::<String>()
        );
        Task::perform(
            async move {
                let path = if let Some(p) = existing_path {
                    p
                } else {
                    let handle = rfd::AsyncFileDialog::new()
                        .set_title("Save 3D Studio Document")
                        .set_file_name(&default_name)
                        .add_filter("ReShiki 3D Studio", &["rsk3d.json", "rsk3d"])
                        .save_file()
                        .await;
                    let Some(file) = handle else {
                        return Ok(None);
                    };
                    file.path().to_path_buf()
                };
                std::fs::write(&path, json.as_bytes()).map_err(|e| e.to_string())?;
                Ok(Some(path))
            },
            move |res| Message::Studio3d(Action::SavedStudioDoc(tab_id, saved_rev, res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn save_studio3d_document(&mut self, _force_save_as: bool) -> Task<Message> {
        self.copy_studio3d_input()
    }

    fn run_studio3d_compute(&mut self, force_local: bool) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if let Some(reason) = studio
            .compute
            .unavailability_reason(studio.structure.cell.is_some())
        {
            studio.status = reason.into();
            return Task::none();
        }
        studio.pre_apply_structure = None;

        #[cfg(not(target_arch = "wasm32"))]
        if !force_local && studio.compute.worker_is_available() {
            let tab_id = self.tab.id;
            studio.compute_job_id = studio.compute_job_id.wrapping_add(1);
            let job_id = studio.compute_job_id;
            let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            studio.compute_cancel = Some(cancel_flag.clone());
            studio.compute_running = true;
            studio.compute.worker_status = "Running MLIP worker…".into();
            studio.status = format!(
                "Running {} in background…",
                studio.compute.target_engine_label(&studio.structure)
            );
            let structure = studio.structure.clone();
            let config = studio.compute.clone();
            return Task::perform(
                async move {
                    let (tx, rx) = iced::futures::channel::oneshot::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(compute::try_run_stdio_worker_cancellable(
                            &structure,
                            &config,
                            Some(cancel_flag),
                        ));
                    });
                    rx.await
                        .unwrap_or_else(|_| Err("Worker thread terminated".into()))
                },
                move |res| Message::Studio3d(Action::ComputeFinished(tab_id, job_id, res)),
            );
        }

        let result = run_local_calculation(&studio.structure, &studio.compute);
        let final_idx = result.active_frame;
        let final_fmax = result.current_frame().map_or(0.0, |f| f.fmax_ev_a);
        studio.status = if result.converged {
            format!(
                "{} converged in {final_idx} steps (Fmax {final_fmax:.3} eV/Å) — click Apply frame to commit",
                result.executed_backend
            )
        } else {
            format!(
                "{} stopped at step {final_idx} (Fmax {final_fmax:.3} > {:.2} eV/Å)",
                result.executed_backend, result.fmax_target
            )
        };
        studio.compute_result = Some(result);
        Task::none()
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
                studio.edit_revision = studio.edit_revision.wrapping_sub(1);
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
                studio.edit_revision = studio.edit_revision.wrapping_add(1);
                studio.selection.clear();
                studio.sync_cell_inputs();
                studio.figure_image = None;
                studio.status = "Redone".into();
            }
        }
        Action::SelectPage(page) => {
            studio.page = page;
            studio.status = format!("{} · {}", studio.structure.name, page.label());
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
        Action::TogglePeriodicPicker => {
            studio.periodic_picker_open = !studio.periodic_picker_open;
        }
        Action::PickPeriodicElement(el) => {
            studio.active_element = el.clone();
            studio.tool = Tool::Atom;
            studio.periodic_picker_open = false;
            studio.status = format!("Selected element {el} from Periodic Table");
        }
        Action::AttachOrSelectFragment(kind) => {
            studio.active_fragment = kind;
            if let Some(&anchor) = studio.selection.first() {
                studio.push_undo();
                let new_idx = studio.structure.attach_fragment(Some(anchor), kind);
                studio.selection = vec![new_idx];
                studio.compute_result = None;
                studio.status = format!("Attached {} fragment", kind.label());
            } else {
                studio.tool = Tool::Fragment;
                studio.status = format!(
                    "Fragment tool ({}) — click an atom or H in 3D to attach",
                    kind.label()
                );
            }
        }
        Action::SetRenderStyle(style) => {
            studio.render_style = style;
            studio.figure_look = false;
        }
        Action::CycleLabelMode => {
            studio.label_mode = match studio.label_mode {
                LabelMode::None => LabelMode::Heteroatoms,
                LabelMode::Heteroatoms => LabelMode::Elements,
                LabelMode::Elements => LabelMode::Indices,
                LabelMode::Indices => LabelMode::None,
            };
        }
        Action::ToggleHydrogens => {
            studio.show_hydrogens = !studio.show_hydrogens;
        }
        Action::TogglePolyhedra => {
            studio.show_polyhedra = !studio.show_polyhedra;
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
        Action::TogglePerspective => {
            studio.camera.perspective = if studio.camera.is_ortho() { 0.14 } else { 0.0 };
            studio.status = if studio.camera.is_ortho() {
                "Projection: Orthographic".into()
            } else {
                "Projection: Perspective".into()
            };
        }
        Action::LookAlong(dir) => {
            match dir {
                ViewDirection::Iso => {
                    studio.camera = Camera3d::for_structure(&studio.structure);
                }
                ViewDirection::A => {
                    let v = studio
                        .structure
                        .cell
                        .map_or([1.0, 0.0, 0.0], |c| c.vectors[0]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
                ViewDirection::B => {
                    let v = studio
                        .structure
                        .cell
                        .map_or([0.0, 1.0, 0.0], |c| c.vectors[1]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
                ViewDirection::C => {
                    let v = studio
                        .structure
                        .cell
                        .map_or([0.0, 0.0, 1.0], |c| c.vectors[2]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
                ViewDirection::AStar => {
                    let v = studio
                        .structure
                        .cell
                        .and_then(|c| c.reciprocal())
                        .map_or([1.0, 0.0, 0.0], |r| r[0]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
            }
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
            }
        }
        Action::FitCamera => {
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
        }
        Action::ViewportSize(size) => {
            let first_measure = (studio.viewport_size.width - 860.0).abs() < 1.0
                && (studio.viewport_size.height - 660.0).abs() < 1.0;
            studio.viewport_size = size;
            if first_measure && size.width > 100.0 && size.height > 100.0 {
                studio
                    .camera
                    .fit(&studio.structure, studio.repeat, studio.viewport_size);
            }
        }
        Action::Viewport(ev) => handle_viewport_event(studio, ev, canvas_theme),
        Action::SelectAtomFromList(idx) => {
            if idx < studio.structure.atoms.len() {
                studio.selection = vec![idx];
                studio.sync_selection_inputs();
            }
        }
        Action::SetAtomFilter(v) => studio.atom_filter = v,
        Action::SetAtomTableFractional(frac) => {
            studio.atom_table_fractional = frac;
        }
        Action::ToggleShowAllAtoms => {
            studio.show_all_atoms = !studio.show_all_atoms;
        }
        Action::ToggleFragmentsExpanded => {
            studio.fragments_expanded = !studio.fragments_expanded;
        }
        Action::SetAtomCoord(axis, val) => {
            if let Some(slot) = studio.atom_coord_inputs.get_mut(axis) {
                *slot = val;
            }
        }
        Action::ApplyAtomCoords => {
            if studio.selection.len() == 1
                && let Some(&idx) = studio.selection.first()
                && let (Ok(x), Ok(y), Ok(z)) = (
                    studio.atom_coord_inputs[0].trim().parse::<f64>(),
                    studio.atom_coord_inputs[1].trim().parse::<f64>(),
                    studio.atom_coord_inputs[2].trim().parse::<f64>(),
                )
                && x.is_finite()
                && y.is_finite()
                && z.is_finite()
            {
                studio.push_undo();
                if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                    atom.xyz = [x, y, z];
                    studio.status = format!(
                        "Moved {} #{} to ({x:.3}, {y:.3}, {z:.3}) Å",
                        atom.element,
                        idx + 1
                    );
                }
                studio.compute_result = None;
                studio.sync_selection_inputs();
            } else {
                studio.status = "Enter valid finite X, Y, Z coordinates (Å)".into();
            }
        }
        Action::SetNudgeStep(step) => {
            studio.nudge_step = step.clamp(0.05, 2.0);
        }
        Action::ClearSelection => {
            studio.selection.clear();
            studio.bond_anchor = None;
            studio.periodic_picker_open = false;
        }
        Action::SubstituteSelected(el) => {
            if !studio.selection.is_empty() {
                studio.push_undo();
                let sel = studio.selection.clone();
                studio.structure.substitute_atoms(&sel, &el);
                studio.compute_result = None;
                studio.status = format!(
                    "Substituted {} with {el}",
                    plural(sel.len(), "atom", "atoms")
                );
            }
        }
        Action::ToggleFreezeSelected => {
            if !studio.selection.is_empty() {
                studio.push_undo();
                let sel = studio.selection.clone();
                let now_frozen = studio.structure.toggle_freeze_atoms(&sel);
                studio.status = format!(
                    "{} {}",
                    if now_frozen { "Froze" } else { "Unfroze" },
                    plural(sel.len(), "atom", "atoms")
                );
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
                studio.sync_selection_inputs();
                studio.compute_result = None;
            }
        }
        Action::BondLengthInput(v) => studio.bond_length_input = v,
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
        Action::SlideBondLength(val) => {
            if studio.selection.len() == 2
                && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
                && studio.structure.set_bond_length(a, b, f64::from(val))
            {
                studio.bond_length_input = format!("{val:.3}");
                studio.compute_result = None;
            }
        }
        Action::SlideBondAngle(deg) => {
            if studio.selection.len() == 3
                && let (Some(&a), Some(&b), Some(&c)) = (
                    studio.selection.first(),
                    studio.selection.get(1),
                    studio.selection.get(2),
                )
                && studio.structure.set_bond_angle_deg(a, b, c, f64::from(deg))
            {
                studio.compute_result = None;
            }
        }
        Action::SlideDihedral(deg) => {
            if studio.selection.len() >= 4
                && let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                    studio.selection.first(),
                    studio.selection.get(1),
                    studio.selection.get(2),
                    studio.selection.get(3),
                )
                && studio
                    .structure
                    .set_dihedral_deg(a, b, c, d, f64::from(deg))
            {
                studio.compute_result = None;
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
                studio.status = format!("Deleted {}", plural(count, "atom", "atoms"));
            }
        }
        Action::AddHydrogens => {
            studio.push_undo();
            let added = studio.structure.add_hydrogens();
            studio.compute_result = None;
            studio.status = format!("Added {} hydrogen", plural(added, "atom", "atoms"));
        }
        Action::RemoveHydrogens => {
            studio.push_undo();
            let removed = studio.structure.remove_hydrogens();
            studio.selection.clear();
            studio.compute_result = None;
            studio.status = format!("Removed {} hydrogen", plural(removed, "atom", "atoms"));
        }
        Action::DetectBonds => {
            studio.push_undo();
            studio.structure.detect_bonds();
            studio.status = format!(
                "Detected {}",
                plural(studio.structure.bonds.len(), "bond", "bonds")
            );
        }
        Action::CenterStructure => {
            studio.push_undo();
            studio.structure.center_in_cell_or_origin();
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
            studio.status = "Centered structure".into();
        }
        Action::LoadPreset(preset) => {
            studio.push_undo();
            studio.structure = Structure::preset(preset);
            studio.active_preset = Some(preset);
            studio.saved_path = None;
            studio.selection.clear();
            studio.bond_anchor = None;
            studio.repeat = if preset.is_periodic() {
                [2, 2, 1]
            } else {
                [1, 1, 1]
            };
            studio.show_polyhedra = studio.structure.has_polyhedra();
            studio.atom_table_fractional = preset.is_periodic();
            studio.compute_result = None;
            studio.sync_cell_inputs();
            studio.input.sync_from_structure(&studio.structure);
            studio.camera = Camera3d::for_structure(&studio.structure);
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
            if studio.figure_look {
                studio.refresh_figure_preview(canvas_theme);
            }
            studio.status = format!("Loaded {}", preset.label());
        }
        Action::SetPeriodic(enabled) => {
            studio.push_undo();
            if enabled {
                studio.structure.enable_default_cell();
                studio.show_polyhedra = studio.structure.has_polyhedra();
                studio.camera.perspective = 0.0;
                studio.status = "Enabled periodic unit cell".into();
            } else {
                studio.structure.cell = None;
                studio.structure.space_group = None;
                studio.repeat = [1, 1, 1];
                studio.show_polyhedra = false;
                studio.atom_table_fractional = false;
                studio.camera.perspective = 0.14;
                studio.status = "Switched to molecular mode".into();
            }
            studio.sync_cell_inputs();
            studio.input.sync_from_structure(&studio.structure);
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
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
                if let Some(old_cell) = studio.structure.cell {
                    for atom in &mut studio.structure.atoms {
                        if let Some(frac) = old_cell.fractional(atom.xyz) {
                            atom.xyz = new_cell.cartesian(frac);
                        }
                    }
                }
                studio.structure.cell = Some(new_cell);
                studio.structure.space_group = Some("P1 (modified)".into());
                studio.structure.detect_bonds();
                studio.compute_result = None;
                studio.sync_cell_inputs();
                studio
                    .camera
                    .fit(&studio.structure, studio.repeat, studio.viewport_size);
                studio.status = format!("Updated cell (V = {:.2} Å³)", new_cell.volume());
            } else {
                studio.status =
                    "Invalid lattice parameters (lengths > 0.5 Å, angles 20°–160°)".into();
            }
        }
        Action::SetRepeat(axis, val) => {
            if let Some(slot) = studio.repeat.get_mut(axis) {
                *slot = val.clamp(1, 5);
                studio
                    .camera
                    .fit(&studio.structure, studio.repeat, studio.viewport_size);
                studio.status = format!(
                    "Supercell preview {}×{}×{}",
                    studio.repeat[0], studio.repeat[1], studio.repeat[2]
                );
            }
        }
        Action::ResetRepeat => {
            studio.repeat = [1, 1, 1];
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
            studio.status = "Reset preview repeat to 1×1×1".into();
        }
        Action::SetCopyOpacity(v) => studio.copy_opacity = v.clamp(0.15, 0.80),
        Action::BakeSupercell => {
            studio.push_undo();
            let rep = studio.repeat;
            match studio.structure.bake_supercell(rep) {
                Ok(n) => {
                    studio.repeat = [1, 1, 1];
                    studio.selection.clear();
                    studio.compute_result = None;
                    studio.sync_cell_inputs();
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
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
        Action::SetMiller(idx, val) => {
            if let Some(slot) = studio.miller_inputs.get_mut(idx) {
                *slot = val;
            }
        }
        Action::SetMillerPreset(h, k, l) => {
            studio.miller_inputs = [h.to_string(), k.to_string(), l.to_string()];
        }
        Action::SetSlabLayers(v) => studio.slab_layers_input = v,
        Action::CleaveMillerSlab => {
            let h = studio.miller_inputs[0].trim().parse::<i32>().unwrap_or(1);
            let k = studio.miller_inputs[1].trim().parse::<i32>().unwrap_or(1);
            let l = studio.miller_inputs[2].trim().parse::<i32>().unwrap_or(1);
            let layers = studio.slab_layers_input.trim().parse::<u8>().unwrap_or(3);
            let vac = studio.vacuum_input.trim().parse::<f64>().unwrap_or(12.0);
            studio.push_undo();
            match studio.structure.cleave_miller_slab(h, k, l, layers, vac) {
                Ok(n) => {
                    studio.repeat = [1, 1, 1];
                    studio.selection.clear();
                    studio.compute_result = None;
                    studio.show_polyhedra = studio.structure.has_polyhedra();
                    studio.sync_cell_inputs();
                    studio.camera = Camera3d::for_structure(&studio.structure);
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status = format!(
                        "Cleaved ({h}{k}{l}) slab ({}, {} bottom frozen, {vac:.0} Å vacuum)",
                        plural(n, "atom", "atoms"),
                        studio.structure.frozen_count()
                    );
                }
                Err(err) => {
                    let _ = studio.undo_stack.pop();
                    studio.status = err;
                }
            }
        }
        Action::SetVacuumInput(v) => studio.vacuum_input = v,
        Action::AddVacuumSlab => {
            let vac = studio.vacuum_input.trim().parse::<f64>().unwrap_or(12.0);
            studio.push_undo();
            match studio.structure.add_vacuum_slab(2, vac) {
                Ok(()) => {
                    studio.compute_result = None;
                    studio.sync_cell_inputs();
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status = format!("Added {vac:.1} Å vacuum along c");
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
        Action::SetBackendFamily(fam) => studio.compute.family = fam,
        Action::SetMlipModel(model) => {
            studio.compute.mlip_model = model;
            studio.compute.worker_cmd =
                format!("reshiki-mlip-worker --model {} --jsonl", model.short_id());
        }
        Action::SetForceField(ff) => studio.compute.force_field = ff,
        Action::SetXtbMethod(m) => studio.compute.xtb_method = m,
        Action::SetComputeTask(task) => studio.compute.task = task,
        Action::SetDevice(dev) => studio.compute.device = dev,
        Action::SetFmaxInput(v) => studio.compute.fmax_input = v,
        Action::SetStepsInput(v) => studio.compute.steps_input = v,
        Action::SetTempInput(v) => studio.compute.temp_k_input = v,
        Action::SetWorkerCmd(v) => studio.compute.worker_cmd = v,
        Action::TestMlipWorker => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let args = compute::split_command_args(&studio.compute.worker_cmd);
                let exe = args.first().map_or("", String::as_str);
                if exe.is_empty() {
                    studio.compute.worker_status = "Empty worker command".into();
                } else if compute::resolve_worker_exe(&studio.compute.worker_cmd).is_some() {
                    studio.compute.worker_status = format!("Ready · `{exe}` available");
                } else {
                    studio.compute.worker_status =
                        format!("`{exe}` not found · Local Preview active");
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                studio.compute.worker_status = "Worker subprocesses require desktop build".into();
            }
            studio.status = studio.compute.worker_status.clone();
        }
        Action::ToggleProtocolPreview => {
            studio.compute.show_protocol = !studio.compute.show_protocol;
        }
        Action::ToggleForceVectors => {
            studio.compute.show_force_vectors = !studio.compute.show_force_vectors;
        }
        Action::ScrubTrajectory(frame_idx) => {
            if let Some(res) = &mut studio.compute_result {
                let max_idx = res.frames.len().saturating_sub(1);
                res.active_frame = frame_idx.min(max_idx);
                studio.status = format!(
                    "Previewing frame {} / {} (read-only until Apply)",
                    res.active_frame, max_idx
                );
            }
        }
        Action::ApplyTrajectoryFrame => {
            let snapshot = studio.compute_result.as_ref().and_then(|res| {
                let frame = res.current_frame()?;
                Some((res.active_frame, frame.coords.clone(), frame.cell))
            });
            if let Some((idx, coords, cell)) = snapshot
                && coords.len() == studio.structure.atoms.len()
            {
                if studio.pre_apply_structure.is_none() {
                    studio.pre_apply_structure = Some(studio.structure.clone());
                }
                studio.push_undo();
                for (atom, xyz) in studio.structure.atoms.iter_mut().zip(coords) {
                    atom.xyz = xyz;
                }
                if let Some(lat) = cell {
                    studio.structure.cell = Some(lat);
                }
                if let Some(res) = &mut studio.compute_result {
                    res.applied_frame = Some(idx);
                }
                studio.sync_cell_inputs();
                studio.sync_selection_inputs();
                if studio.figure_look {
                    studio.refresh_figure_preview(canvas_theme);
                }
                studio.status = format!("Applied trajectory frame {idx} to working structure");
            }
        }
        Action::RevertTrajectory => {
            if let Some(prev) = studio.pre_apply_structure.take() {
                studio.push_undo();
                studio.structure = prev;
                if let Some(res) = &mut studio.compute_result {
                    res.applied_frame = None;
                    res.active_frame = 0;
                }
                studio.sync_cell_inputs();
                studio.sync_selection_inputs();
                if studio.figure_look {
                    studio.refresh_figure_preview(canvas_theme);
                }
                studio.status = "Reverted applied frame back to pre-run structure".into();
            } else if let Some(res) = &mut studio.compute_result {
                res.active_frame = 0;
                studio.status = "Previewing initial frame 0 (working structure unchanged)".into();
            }
        }
        Action::RunCompute
        | Action::RunLocalPreview
        | Action::CancelCompute
        | Action::ComputeFinished(..) => {}
        Action::SetInputFormat(fmt) => {
            studio.input.format = fmt;
            studio.input.active_file = 0;
        }
        Action::SetQcJob(job) => studio.input.qc_job = job,
        Action::InputField(field, value) => match field {
            InputField::Method => studio.input.method = value,
            InputField::Basis => studio.input.basis = value,
            InputField::Charge => studio.input.charge = value,
            InputField::Multiplicity => studio.input.multiplicity = value,
            InputField::Encut => studio.input.encut_ev = value,
            InputField::Kspacing => studio.input.kspacing = value,
        },
        Action::SetDirectCoords(direct) => studio.input.direct_coords = direct,
        Action::SelectInputFile(idx) => studio.input.active_file = idx,
        Action::OpenNewTab
        | Action::OpenLinkedFromSelection
        | Action::SendTo2d
        | Action::OpenHelp
        | Action::ToggleCanvasTheme
        | Action::SetColorTheme(_)
        | Action::ImportFile
        | Action::ImportedFile(_)
        | Action::CopyActiveInput
        | Action::CopyWorkerCmd
        | Action::SaveActiveInput
        | Action::SaveInputBundle
        | Action::SavedInput(_)
        | Action::SavedStudioDoc(..) => {}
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
            studio.camera.scale = (studio.camera.scale * factor).clamp(6.0, 240.0);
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
            studio.sync_selection_inputs();
        }
        ViewportEvent::EndAtomDrag => {
            if let Some(before) = studio.dragging_snapshot.take()
                && before != studio.structure
            {
                studio.undo_stack.push(before);
                studio.redo_stack.clear();
                studio.edit_revision = studio.edit_revision.wrapping_add(1);
                studio.status = format!(
                    "Moved {} in 3D",
                    plural(studio.selection.len().max(1), "atom", "atoms")
                );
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
                studio.sync_selection_inputs();
            }
            Tool::Measure => {
                if studio.selection.len() >= 4 || studio.selection.contains(&index) {
                    studio.selection = vec![index];
                } else {
                    studio.selection.push(index);
                }
                studio.sync_selection_inputs();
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
            Tool::Fragment => {
                studio.push_undo();
                let kind = studio.active_fragment;
                let new_idx = studio.structure.attach_fragment(Some(index), kind);
                studio.selection = vec![new_idx];
                studio.compute_result = None;
                studio.status = format!("Attached {} fragment", kind.label());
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
            Tool::Fragment => {
                studio.push_undo();
                let kind = studio.active_fragment;
                let new_idx = studio.structure.attach_fragment(None, kind);
                studio.selection = vec![new_idx];
                studio.compute_result = None;
                studio.status = format!("Placed {} fragment", kind.label());
            }
            _ => {
                studio.selection.clear();
                studio.bond_anchor = None;
                studio.periodic_picker_open = false;
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::compute::{ComputeConfig, ComputeTask, run_local_calculation};
    use super::input::{InputConfig, InputFormat, generate_files};
    use super::structure::{FragmentKind, Lattice, Preset, Structure};
    use super::{Studio, StudioDocument};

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
    fn periodic_bond_counts_and_high_index_miller_slabs_are_exact() {
        let mut s = Structure::preset(Preset::CsPbI3Perovskite);
        assert_eq!(
            s.total_bond_count(),
            6,
            "cubic CsPbI3 has 6 unique periodic Pb-I bonds"
        );
        assert!(s.is_cubic());

        let slab_preset = Structure::preset(Preset::Pt111Slab);
        assert_eq!(
            slab_preset.total_bond_count(),
            62,
            "Pt(111)+CO has 60 Pt-Pt + 1 Pt-C + 1 C=O = 62 unique periodic bonds"
        );

        // 12-layer (100) slab of CsPbI3: 12 * 5 = 60 atoms with exact 1:1:3 stoichiometry.
        let n12 = s
            .cleave_miller_slab(1, 0, 0, 12, 12.0)
            .expect("cleave 12-layer (100)");
        assert_eq!(n12, 60);
        assert_eq!(s.atoms.iter().filter(|a| a.element == "Cs").count(), 12);
        assert_eq!(s.atoms.iter().filter(|a| a.element == "Pb").count(), 12);
        assert_eq!(s.atoms.iter().filter(|a| a.element == "I").count(), 36);
        assert!(s.frozen_count() > 0);

        // Ultra-high-index plane (100, 101, 0): true d_hkl = 6.29 / sqrt(100^2+101^2) ≈ 0.04425 Å (< 0.4 Å).
        let mut high = Structure::preset(Preset::CsPbI3Perovskite);
        let d_expected = 6.29 / (100.0_f64.powi(2) + 101.0_f64.powi(2)).sqrt();
        let d_got = high.miller_d_spacing(100, 101, 0).expect("d_hkl");
        assert!((d_got - d_expected).abs() < 1e-6);
        let nh = high
            .cleave_miller_slab(100, 101, 0, 12, 12.0)
            .expect("cleave ultra-high-index (100,101,0)");
        assert_eq!(nh, 60, "exact unimodular basis yields 12 * 5 = 60 atoms");
        assert_eq!(high.atoms.iter().filter(|a| a.element == "Cs").count(), 12);
        assert_eq!(high.atoms.iter().filter(|a| a.element == "Pb").count(), 12);
        assert_eq!(high.atoms.iter().filter(|a| a.element == "I").count(), 36);
    }

    #[cfg(unix)]
    #[test]
    fn stdio_mlip_worker_protocol_validates_request_excludes_frozen_and_rejects_malformed() {
        let mut s = Structure::preset(Preset::Pt111Slab);
        // Trim to 2 atoms (1 frozen Pt, 1 free C) for compact deterministic fixture check.
        s.atoms.truncate(2);
        s.atoms[0].frozen = true;
        s.atoms[1].frozen = false;

        let mut cfg = ComputeConfig::default();
        // Real subprocess fixture: reads stdin JSON request, validates protocol + atom count + frozen_indices,
        // and emits 2 valid JSONL frames where frozen atom 0 has a large force (9.0 eV/Å) that must be excluded.
        let valid_script = "import sys, json; req = json.loads(sys.stdin.readline()); assert req['protocol'] == 'reshiki.mlip.v1'; assert len(req['atomic_numbers']) == 2; assert len(req['positions_angstrom']) == 2; assert req['frozen_indices'] == [0]; print(json.dumps({'energy_ev': -10.0, 'positions_angstrom': [[0,0,2],[0,0,4]], 'forces_ev_per_angstrom': [[9.0,0,0],[0.2,0,0]]})); print(json.dumps({'energy_ev': -10.25, 'positions_angstrom': [[0,0,2],[0,0,3.9]], 'forces_ev_per_angstrom': [[9.0,0,0],[0.03,0,0]], 'converged': True}))";
        cfg.worker_cmd = format!("/usr/bin/python3 -c \"{valid_script}\"");
        let res = super::compute::try_run_stdio_worker(&s, &cfg).expect("live stdio worker");
        assert!(res.executed_backend.starts_with("MLIP Worker"));
        assert!(res.converged);
        assert_eq!(res.frames.len(), 2);
        // Frozen atom's 9.0 eV/Å force must be zeroed out so Fmax reflects only free atom 1.
        assert!((res.frames[0].fmax_ev_a - 0.2).abs() < 1e-6);
        assert!((res.frames[1].fmax_ev_a - 0.03).abs() < 1e-6);
        assert!((res.frames[1].delta_e_ev - (-0.25)).abs() < 1e-6);

        // Malformed response (empty forces array) must be rejected with an error, never Fmax = 0.
        let bad_script = "import sys, json; _ = sys.stdin.readline(); print(json.dumps({'energy_ev': -10.0, 'positions_angstrom': [[0,0,2],[0,0,4]], 'forces_ev_per_angstrom': []}))";
        cfg.worker_cmd = format!("/usr/bin/python3 -c \"{bad_script}\"");
        let err = super::compute::try_run_stdio_worker(&s, &cfg)
            .expect_err("empty forces array must be rejected");
        assert!(err.contains("expected 2 force vectors"));
        // Degenerate returned cell must be rejected.
        let deg_cell_script = "import sys, json; _ = sys.stdin.readline(); print(json.dumps({'energy_ev': -10.0, 'positions_angstrom': [[0,0,2],[0,0,4]], 'forces_ev_per_angstrom': [[0,0,0],[0.01,0,0]], 'cell_angstrom': [[1,0,0],[1,0,0],[0,0,1]]}))";
        cfg.worker_cmd = format!("/usr/bin/python3 -c \"{deg_cell_script}\"");
        let cell_err = super::compute::try_run_stdio_worker(&s, &cfg)
            .expect_err("degenerate cell_angstrom must be rejected");
        assert!(cell_err.contains("degenerate cell_angstrom"));

        // Cooperative cancellation must terminate a sleeping worker promptly.
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_trigger = cancel.clone();
        cfg.worker_cmd = "/usr/bin/python3 -c \"import time; time.sleep(10)\"".into();
        let t0 = std::time::Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            cancel_trigger.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let cancel_err = super::compute::try_run_stdio_worker_cancellable(&s, &cfg, Some(cancel))
            .expect_err("canceled worker must terminate");
        assert!(cancel_err.contains("canceled"));
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn studio_document_disk_round_trips_structure_cell_bonds_and_frozen_flags() {
        let s = Structure::preset(Preset::Pt111Slab);
        let studio = Studio::new(None, s.clone(), Some(Preset::Pt111Slab), None, [2, 2, 1]);
        let doc = StudioDocument::from_studio(&studio);
        let json = doc.to_json_pretty().expect("serialize studio document");
        let tmp = std::env::temp_dir().join("reshiki_studio3d_roundtrip_test.rsk3d.json");
        std::fs::write(&tmp, json.as_bytes()).expect("write temp studio file");
        assert!(super::is_studio3d_path(&tmp));
        let raw = std::fs::read_to_string(&tmp).expect("read temp studio file");
        let _ = std::fs::remove_file(&tmp);
        super::validate_studio3d_json(&raw).expect("validate studio json");
        let back = StudioDocument::from_json(&raw).expect("deserialize studio document");
        assert_eq!(back.structure.atoms.len(), s.atoms.len());
        assert_eq!(back.structure.bonds, s.bonds);
        assert_eq!(
            back.structure
                .atoms
                .iter()
                .map(|a| a.frozen)
                .collect::<Vec<_>>(),
            s.atoms.iter().map(|a| a.frozen).collect::<Vec<_>>(),
        );
        assert_eq!(back.structure.cell, s.cell);
        assert_eq!(back.repeat, [2, 2, 1]);
    }

    #[test]
    fn caffeine_preset_is_true_1_3_7_trimethylxanthine() {
        let s = Structure::preset(Preset::Caffeine);
        assert_eq!(s.atoms.len(), 24);
        assert_eq!(s.bonds.len(), 25);
        // Verify exact textbook valences: every C = 4, every N = 3, every O = 2, every H = 1.
        for (i, atom) in s.atoms.iter().enumerate() {
            let val: u32 = s
                .bonds
                .iter()
                .filter(|b| b.a == i || b.b == i)
                .map(|b| u32::from(b.order))
                .sum();
            let expected = match atom.element.as_str() {
                "C" => 4,
                "N" => 3,
                "O" => 2,
                "H" => 1,
                _ => 0,
            };
            assert_eq!(
                val, expected,
                "atom #{i} ({}) has wrong valence",
                atom.element
            );
        }
        // Methyl #13 must attach to N7 (#6, bonded to C5 #4), not N9 (#8).
        assert!(
            s.bonds
                .iter()
                .any(|b| (b.a == 6 && b.b == 13) || (b.a == 13 && b.b == 6))
        );
        assert!(
            s.bonds
                .iter()
                .any(|b| ((b.a == 7 && b.b == 8) || (b.a == 8 && b.b == 7)) && b.order == 2)
        );
    }

    #[test]
    fn dihedral_and_fragment_attach_work_cleanly() {
        let mut s = Structure::preset(Preset::Ethanol);
        let before_atoms = s.atoms.len();
        // Attach phenyl replacing terminal H on oxygen
        let h_idx = s.atoms.len() - 1;
        let _ = s.attach_fragment(Some(h_idx), FragmentKind::Methyl);
        assert_eq!(s.atoms.len(), before_atoms - 1 + 4);
        assert!(s.set_dihedral_deg(0, 1, 2, before_atoms - 1, 90.0));
    }

    #[test]
    fn coordination_polyhedra_and_pbc_bonds_detected_for_perovskite() {
        let s = Structure::preset(Preset::CsPbI3Perovskite);
        let pbc = s.periodic_image_bonds();
        assert!(!pbc.is_empty());
        let polys = s.coordination_polyhedra();
        assert_eq!(polys.len(), 1);
        assert_eq!(polys[0].center_element, "Pb");
        assert_eq!(polys[0].faces.len(), 8); // Regular PbI6 octahedron has 8 triangular faces.
    }

    #[test]
    fn frozen_atoms_emit_selective_dynamics_and_gaussian_flags() {
        let mut s = Structure::preset(Preset::Pt111Slab);
        assert!(s.frozen_count() > 0);
        let cfg = ComputeConfig::default();
        let mut inp = InputConfig::default();
        inp.format = InputFormat::Vasp;
        let vasp = generate_files(&s, &inp, &cfg).expect("vasp");
        assert!(vasp[0].text.contains("Selective dynamics"));
        assert!(vasp[0].text.contains("F F F"));
        assert!(vasp[0].text.contains("T T T"));
        assert!(vasp[2].text.contains("k_c = 1"));
        assert!(vasp[2].text.contains("  1\n"));

        s.cell = None;
        inp.format = InputFormat::Gaussian;
        let gjf = generate_files(&s, &inp, &cfg).expect("gaussian");
        assert!(gjf[0].text.contains(" -1 "));
    }

    #[test]
    fn lattice_round_trip_parameters_and_fractional() {
        let lat = Lattice::from_parameters(4.5, 5.2, 6.8, 85.0, 95.0, 110.0).expect("valid cell");
        let p = lat.parameters();
        assert!((p[0] - 4.5).abs() < 1e-6);
        assert!((p[1] - 5.2).abs() < 1e-6);
        assert!((p[2] - 6.8).abs() < 1e-6);
        let frac = [0.25, 0.5, 0.75];
        let cart = lat.cartesian(frac);
        let back = lat.fractional(cart).expect("fractional");
        assert!((back[0] - frac[0]).abs() < 1e-6);
    }

    #[test]
    fn local_optimizer_is_monotonic_read_only_and_converges_slab() {
        let s = Structure::preset(Preset::Pt111Slab);
        let orig_coords: Vec<[f64; 3]> = s.atoms.iter().map(|a| a.xyz).collect();
        let cfg = ComputeConfig {
            task: ComputeTask::GeometryOpt,
            ..ComputeConfig::default()
        };
        let res = run_local_calculation(&s, &cfg);
        // Must NEVER mutate original structure during read-only preview run
        assert_eq!(
            s.atoms.iter().map(|a| a.xyz).collect::<Vec<_>>(),
            orig_coords
        );
        assert!(res.frames.len() >= 2);
        // Pure physical strain energy < 5 eV with monotonically non-increasing ΔE.
        assert!(res.frames[0].energy_ev >= 0.0 && res.frames[0].energy_ev < 5.0);
        assert!((res.frames[0].delta_e_ev).abs() < 1e-12);
        for pair in res.frames.windows(2) {
            assert!(
                pair[1].delta_e_ev <= pair[0].delta_e_ev + 1e-9,
                "ΔE rose: {} -> {}",
                pair[0].delta_e_ev,
                pair[1].delta_e_ev
            );
        }
        assert!(
            res.converged,
            "Pt(111)+CO preview should converge (steps={}, dE_end={:.4}, f0={:.3}, f_end={:.3})",
            res.frames.len() - 1,
            res.frames.last().map_or(0.0, |f| f.delta_e_ev),
            res.frames.first().map_or(0.0, |f| f.fmax_ev_a),
            res.frames.last().map_or(0.0, |f| f.fmax_ev_a),
        );
        assert!(res.executed_backend.contains("Local Preview"));
        assert!(res.target_engine.contains("OC20"));
        assert!(res.current_frame().unwrap().pressure_gpa.is_none());
    }
}
