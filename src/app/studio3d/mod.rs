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
    XtbMethod,
};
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
    EndSliderDrag,
    SetSelectedBond(u8),
    RemoveSelectedBond,
    DeleteSelected,
    AddHydrogens,
    RemoveHydrogens,
    DetectBonds,
    CenterStructure,
    LoadPreset(Preset),
    ImportFile,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    ImportedFile(TabId, Result<Option<(PathBuf, String, String)>, String>),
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
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    ComputeFinished(TabId, u64, u64, bool, Result<ComputeResult, String>),
    SetInputFormat(InputFormat),
    SetQcJob(QcJob),
    InputField(InputField, String),
    SetDirectCoords(bool),
    SelectInputFile(usize),
    CopyActiveInput,
    SaveActiveInput,
    SaveInputBundle,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    SavedInput(TabId, Result<Option<PathBuf>, String>),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    SavedStudioDoc(TabId, u64, Result<Option<PathBuf>, String>),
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
        let mut doc: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if doc.format != Self::FORMAT_ID {
            return Err(format!(
                "Unsupported 3D Studio document format `{}`",
                doc.format
            ));
        }
        doc.structure.normalize_bonds();
        Ok(doc)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    BondLength,
    BondAngle,
    Dihedral,
    CopyOpacity,
}

#[derive(Debug, Clone)]
struct StudioSnapshot {
    structure: Structure,
    repeat: [u8; 3],
    copy_opacity: f32,
    show_cell: bool,
    show_polyhedra: bool,
    state_id: u64,
    geometry_state_id: u64,
}

/// Tracks a linked source 2D tab + model when opened from a 2D drawing.
#[derive(Debug, Clone)]
struct Origin {
    tab: TabId,
    file_epoch: u64,
    model: Option<usize>,
    source_atom_ids: Vec<Option<u64>>,
    original_atom_count: usize,
    original_elements: Vec<String>,
    _original_bonds: Vec<Bond3>,
}

pub(super) struct Studio {
    origin: Option<Origin>,
    origin_stale: bool,
    structure: Structure,
    active_preset: Option<Preset>,
    undo_stack: Vec<StudioSnapshot>,
    redo_stack: Vec<StudioSnapshot>,
    next_state_id: u64,
    state_id: u64,
    geometry_state_id: u64,
    saved_state_id: u64,
    active_slider: Option<SliderKind>,
    page: InspectorPage,
    tool: Tool,
    active_element: String,
    active_fragment: FragmentKind,
    periodic_picker_open: bool,
    fragments_expanded: bool,
    selection: Vec<usize>,
    hover: Option<usize>,
    bond_anchor: Option<usize>,
    dragging_snapshot: Option<StudioSnapshot>,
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
    compute_is_worker: bool,
    compute_job_id: u64,
    compute_source_state_id: Option<u64>,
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

    pub(super) fn saved_path(&self) -> Option<&PathBuf> {
        self.saved_path.as_ref()
    }

    pub(super) fn to_recovery_json(&self) -> Option<String> {
        StudioDocument::from_studio(self).to_json_pretty().ok()
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.state_id != self.saved_state_id
    }

    pub(super) fn mark_saved(&mut self) {
        self.saved_state_id = self.state_id;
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
            next_state_id: 1,
            state_id: 1,
            geometry_state_id: 1,
            saved_state_id: 1,
            active_slider: None,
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
            compute_is_worker: false,
            compute_job_id: 0,
            compute_source_state_id: None,
            compute_cancel: None,
            pre_apply_structure: None,
            saved_path: None,
            input,
            status,
        }
    }

    fn snapshot(&self) -> StudioSnapshot {
        StudioSnapshot {
            structure: self.structure.clone(),
            repeat: self.repeat,
            copy_opacity: self.copy_opacity,
            show_cell: self.show_cell,
            show_polyhedra: self.show_polyhedra,
            state_id: self.state_id,
            geometry_state_id: self.geometry_state_id,
        }
    }

    fn restore_snapshot(&mut self, snap: StudioSnapshot) {
        let structure_changed = self.structure != snap.structure;
        self.structure = snap.structure;
        self.repeat = snap.repeat;
        self.copy_opacity = snap.copy_opacity;
        self.show_cell = snap.show_cell;
        self.show_polyhedra = snap.show_polyhedra;
        self.state_id = snap.state_id;
        self.geometry_state_id = snap.geometry_state_id;
        self.active_slider = None;
        if structure_changed {
            self.invalidate_compute();
        }
    }

    fn allocate_state_id(&mut self, structure_changed: bool) -> u64 {
        self.next_state_id = self.next_state_id.wrapping_add(1).max(1);
        self.state_id = self.next_state_id;
        if structure_changed {
            self.geometry_state_id = self.state_id;
        }
        self.state_id
    }

    fn cancel_compute_if_running(&mut self, reason: &str) {
        if self.compute_running {
            if let Some(flag) = self.compute_cancel.take() {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.compute_job_id = self.compute_job_id.wrapping_add(1);
            self.compute_running = false;
            if self.compute_is_worker {
                self.compute.worker_status = reason.into();
            }
            self.compute_is_worker = false;
        }
    }

    fn invalidate_compute(&mut self) {
        self.cancel_compute_if_running("Canceled (structure edited)");
        self.compute_result = None;
        self.pre_apply_structure = None;
        self.compute_source_state_id = None;
    }

    fn push_undo_inner(&mut self, structure_changed: bool, invalidate_compute: bool) {
        self.undo_stack.push(self.snapshot());
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.allocate_state_id(structure_changed);
        self.figure_image = None;
        self.active_slider = None;
        if invalidate_compute {
            self.invalidate_compute();
        }
    }

    fn push_undo(&mut self) {
        self.push_undo_inner(true, true);
    }

    fn push_undo_keeping_compute(&mut self) {
        self.push_undo_inner(true, false);
    }

    fn push_undo_view_setting(&mut self) {
        self.push_undo_inner(false, false);
    }

    fn rollback_last_undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            self.state_id = prev.state_id;
            self.geometry_state_id = prev.geometry_state_id;
        }
    }

    fn begin_or_continue_slider(&mut self, kind: SliderKind, structure_changed: bool) {
        if self.active_slider != Some(kind) {
            self.push_undo_inner(structure_changed, structure_changed);
            self.active_slider = Some(kind);
        } else {
            self.allocate_state_id(structure_changed);
            self.figure_image = None;
            if structure_changed {
                self.invalidate_compute();
            }
        }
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
                Some(format!("d12={d1:.3} Å · d23={d2:.3} Å · θ={ang:.1}°"))
            }
            [i, j, k, l, ..] => {
                let ang = self.structure.measure_angle_deg(*i, *j, *k)?;
                let dih = self.structure.measure_dihedral_deg(*i, *j, *k, *l)?;
                Some(format!("θ={ang:.1}° · φ={dih:+.1}°"))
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
        if matches!(message, Message::Save) {
            self.front_pending();
        }
        self.tab.studio3d.as_ref()?;
        match message {
            Message::Undo => Some(self.studio3d_action(Action::Undo)),
            Message::Redo => Some(self.studio3d_action(Action::Redo)),
            Message::Save => Some(self.save_studio3d_document(false)),
            Message::SaveAs => Some(self.save_studio3d_document(true)),
            Message::Escape => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.selection.clear();
                    studio.bond_anchor = None;
                    studio.periodic_picker_open = false;
                    studio.status = "Selection cleared".into();
                }
                Some(Task::none())
            }
            Message::Shortcut(super::shortcuts::Action::DeleteKey) | Message::Delete => {
                Some(self.studio3d_action(Action::DeleteSelected))
            }
            Message::SelectAll => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.selection = (0..studio.structure.atoms.len()).collect();
                    studio.sync_selection_inputs();
                    studio.status = format!(
                        "Selected {}",
                        plural(studio.selection.len(), "atom", "atoms")
                    );
                }
                Some(Task::none())
            }
            Message::Fit => Some(self.studio3d_action(Action::FitCamera)),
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
            // Ignore 2D-canvas-only edits and shortcuts while viewing a 3D tab.
            Message::Canvas(_)
            | Message::Tool(_)
            | Message::Element(_)
            | Message::ContextKey(_)
            | Message::Shortcut(_)
            | Message::Copy(_)
            | Message::CopyImage
            | Message::Paste
            | Message::Group
            | Message::Ungroup
            | Message::InvertSelection
            | Message::Arrange(_)
            | Message::Transform(_)
            | Message::Cleanup(_)
            | Message::Optimization(_)
            | Message::Xtb(_)
            | Message::Zoom(_)
            | Message::AromaticDisplay
            | Message::BondDepth(_)
            | Message::KeyboardDrawing(_)
            | Message::InlineText(_)
            | Message::Printing(_)
            | Message::Inspector(_) => Some(Task::none()),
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
            Action::ImportedFile(tab_id, result) => {
                self.handle_studio3d_import(tab_id, result);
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
            Action::SavedInput(tab_id, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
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
            Action::SavedStudioDoc(tab_id, saved_state_id, result) => {
                self.finish_studio3d_save(tab_id, saved_state_id, result)
            }
            Action::RunCompute => self.run_studio3d_compute(false),
            Action::RunLocalPreview => self.run_studio3d_compute(true),
            Action::CancelCompute => {
                if let Some(studio) = &mut self.tab.studio3d
                    && studio.compute_running
                {
                    let was_worker = studio.compute_is_worker;
                    let label = if was_worker {
                        "Worker run canceled"
                    } else {
                        "Local preview canceled"
                    };
                    studio.cancel_compute_if_running(label);
                    studio.compute_source_state_id = None;
                    studio.status = label.into();
                }
                Task::none()
            }
            Action::ComputeFinished(tab_id, job_id, source_geom_id, is_worker, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id)
                    && studio.compute_job_id == job_id
                {
                    studio.compute_running = false;
                    studio.compute_is_worker = false;
                    studio.compute_cancel = None;
                    if studio.geometry_state_id != source_geom_id {
                        studio.compute_source_state_id = None;
                        if is_worker {
                            studio.compute.worker_status = "Discarded stale worker result".into();
                        }
                        return Task::none();
                    }
                    match result {
                        Ok(res) => {
                            let final_idx = res.active_frame;
                            let final_fmax = res.current_frame().map_or(0.0, |f| f.fmax_ev_a);
                            if is_worker {
                                studio.compute.worker_status = "Completed via JSONL worker".into();
                            }
                            studio.status = if res.converged {
                                format!(
                                    "Converged in {final_idx} steps (Fmax {final_fmax:.3} eV/Å)"
                                )
                            } else {
                                format!("Stopped at step {final_idx} (Fmax {final_fmax:.3} eV/Å)")
                            };
                            studio.compute_source_state_id = Some(source_geom_id);
                            studio.compute_result = Some(res);
                        }
                        Err(err) => {
                            studio.compute_source_state_id = None;
                            if is_worker {
                                studio.compute.worker_status = format!("Worker error: {err}");
                                studio.status = format!("Worker failed: {err}");
                            } else {
                                studio.status = err;
                            }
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
                    let mut now_clean = false;
                    if let Some(studio) = &mut self.tab.studio3d {
                        handle_studio_local_action(
                            studio,
                            Action::LoadPreset(preset),
                            canvas_theme,
                        );
                        // Loading a preset into a clean tab starts a fresh clean document state.
                        studio.mark_saved();
                        now_clean = !studio.is_dirty();
                        new_title = Some(studio.title_name().to_owned());
                    }
                    if let Some(title) = new_title {
                        self.tab.untitled_name = Some(title);
                    }
                    self.tab.revision = self.tab.revision.wrapping_add(1);
                    if now_clean {
                        self.clear_recovery();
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
                let mut state_changed = false;
                let mut now_clean = false;
                if let Some(studio) = &mut self.tab.studio3d {
                    let before_state = studio.state_id;
                    handle_studio_local_action(studio, other, canvas_theme);
                    state_changed = studio.state_id != before_state;
                    now_clean = !studio.is_dirty();
                }
                if state_changed {
                    self.tab.revision = self.tab.revision.wrapping_add(1);
                    if now_clean {
                        self.clear_recovery();
                    }
                }
                self.tab.forget_unsaved();
                Task::none()
            }
        }
    }

    /// Restore a 3D Studio tab from an autosaved recovery snapshot.
    pub(super) fn restore_studio3d_candidate(
        &mut self,
        json: &str,
        source: Option<&std::path::Path>,
        original: reshiki::recovery::Source,
    ) -> bool {
        let Ok(doc) = StudioDocument::from_json(json) else {
            return false;
        };
        let mut studio = Studio::new(None, doc.structure, None, None, doc.repeat);
        studio.copy_opacity = doc.copy_opacity;
        studio.show_cell = doc.show_cell;
        studio.show_polyhedra = doc.show_polyhedra;
        // Recovered unsaved work must remain dirty until explicitly saved.
        studio.saved_state_id = 0;
        let base_name = source
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| studio.title_name().to_owned());
        studio.status = format!("Recovered {base_name}");
        self.target_tab();
        self.tab.path = None;
        self.tab.untitled_name = Some(format!("{base_name} (recovered)"));
        self.tab.studio3d = Some(Box::new(studio));
        self.begin_file_epoch();
        self.tab.revision = self.tab.revision.wrapping_add(1);
        self.recover_candidate(original);
        self.tab.forget_unsaved();
        true
    }

    pub(super) fn finish_studio3d_save(
        &mut self,
        tab_id: TabId,
        saved_state_id: u64,
        result: Result<Option<PathBuf>, String>,
    ) -> Task<Message> {
        self.file_io.saving = false;
        self.file_io.saving_tab = None;
        let matches_pending_tab = matches!(
            self.pending,
            Some(super::Pending::CloseTab(asked) | super::Pending::CloseWindow(_, asked, _))
                if asked == tab_id
        );
        let tab_is_front = self.tab.id == tab_id;
        match result {
            Ok(Some(path)) => {
                let mut tab_clean = false;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.saved_path = Some(path.clone());
                    studio.saved_state_id = saved_state_id;
                    studio.status = format!("Saved {}", path.display());
                    tab_clean = !studio.is_dirty();
                }
                self.in_tab(tab_id, |app| {
                    app.tab.forget_unsaved();
                    if tab_clean {
                        app.clear_recovery();
                    }
                });
                if !self.exit.frozen()
                    && (matches_pending_tab || (tab_is_front && self.pending.is_some()))
                {
                    if matches_pending_tab {
                        self.front_pending();
                    }
                    if !self.dirty() {
                        if let Some(action) = self.pending.take() {
                            return self.perform(action);
                        }
                    } else if self.pending.is_some() {
                        #[cfg(target_arch = "wasm32")]
                        {
                            self.prompt = Some(super::prompt::Prompt::Save(self.document_name()));
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        return super::files::ask_to_save(self.document_name());
                    }
                }
            }
            Ok(None) => {
                if matches_pending_tab || tab_is_front {
                    self.pending = None;
                }
            }
            Err(err) => {
                if matches_pending_tab || tab_is_front {
                    self.pending = None;
                }
                self.cancel_close();
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.status = format!("Save failed: {err}");
                }
                self.status = format!("Save failed: {err}");
                self.error = true;
            }
        }
        Task::none()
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
                let source_atom_ids = m.map(|x| x.frame_sources()).unwrap_or_default();
                origin = Some(Origin {
                    tab: self.tab.id,
                    file_epoch: self.tab.file_epoch,
                    model: Some(idx),
                    source_atom_ids,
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
                    source_atom_ids: s.atoms.iter().map(|a| a.source).collect(),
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

        let matched_model_idx = origin.as_ref().and_then(|orig| {
            let basic_match = self.tab.id == orig.tab
                && self.tab.file_epoch == orig.file_epoch
                && orig.model.is_some()
                && !orig.source_atom_ids.is_empty()
                && structure.atoms.len() == orig.original_atom_count
                && structure
                    .atoms
                    .iter()
                    .map(|a| a.element.as_str())
                    .eq(orig.original_elements.iter().map(String::as_str));
            if !basic_match {
                return None;
            }
            let preferred = orig.model?;
            if self
                .tab
                .doc
                .models
                .get(preferred)
                .is_some_and(|m| m.frame_sources() == orig.source_atom_ids)
            {
                return Some(preferred);
            }
            // If an earlier model was deleted, locate the original model by its source atom IDs.
            self.tab
                .doc
                .models
                .iter()
                .position(|m| m.frame_sources() == orig.source_atom_ids)
        });

        let before = self.tab.doc.clone();
        if let Some(model_idx) = matched_model_idx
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
            // Reconcile bond additions, order edits, and deletions within the linked source atoms.
            let sources = model.frame_sources();
            if sources.len() == structure.atoms.len() {
                let linked_ids: std::collections::HashSet<u64> =
                    sources.iter().flatten().copied().collect();
                let mut desired_bonds: std::collections::HashSet<(u64, u64)> =
                    std::collections::HashSet::new();
                for bond in &structure.bonds {
                    if let (Some(&Some(id_a)), Some(&Some(id_b))) =
                        (sources.get(bond.a), sources.get(bond.b))
                    {
                        desired_bonds.insert((id_a.min(id_b), id_a.max(id_b)));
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
                self.tab.doc.bonds.retain(|eb| {
                    !(linked_ids.contains(&eb.a)
                        && linked_ids.contains(&eb.b)
                        && !desired_bonds.contains(&(eb.a.min(eb.b), eb.a.max(eb.b))))
                });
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
        let tab_id = self.tab.id;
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
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::ImportedFile(tab_id, res))),
                )
            },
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
        tab_id: TabId,
        result: Result<Option<(PathBuf, String, String)>, String>,
    ) {
        self.in_tab(tab_id, |app| {
            let Some(studio) = &mut app.tab.studio3d else {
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
                let title = studio.title_name().to_owned();
                app.tab.untitled_name = Some(title);
                app.tab.revision = app.tab.revision.wrapping_add(1);
                app.clear_recovery();
                app.tab.forget_unsaved();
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
                        app.tab.untitled_name = Some(name);
                        app.tab.revision = app.tab.revision.wrapping_add(1);
                        app.tab.forget_unsaved();
                    } else {
                        studio.status = format!("Could not read 3D atoms from {name}");
                    }
                }
                Err(err) => {
                    studio.status = format!("Could not parse {name}: {err}");
                }
            }
        });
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
        let tab_id = self.tab.id;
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
                reshiki::storage::write_saved(&path, active.text.as_bytes())?;
                Ok(Some(path))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::SavedInput(tab_id, res))),
                )
            },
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
        let tab_id = self.tab.id;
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
                    reshiki::storage::write_saved(&folder.join(&f.name), f.text.as_bytes())?;
                }
                Ok(Some(folder))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::SavedInput(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn save_studio3d_bundle(&mut self) -> Task<Message> {
        self.copy_studio3d_input()
    }

    fn studio3d_default_filename(name: &str) -> String {
        let stem: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let stem = stem.trim_matches('_');
        let stem = if stem.is_empty() { "structure" } else { stem };
        format!("{stem}.rsk3d.json")
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_studio3d_document(&mut self, force_save_as: bool) -> Task<Message> {
        if self.file_io.saving {
            // Only this tab's own save can go on with the dialog's action.
            if self.file_io.saving_tab != Some(self.tab.id) {
                self.pending = None;
            }
            let msg = "A document save is already in progress";
            if let Some(studio) = &mut self.tab.studio3d {
                studio.status = msg.into();
            }
            self.status = msg.into();
            return Task::none();
        }
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let saved_state_id = studio.state_id;
        let json = match StudioDocument::from_studio(studio).to_json_pretty() {
            Ok(json) => json,
            Err(err) => {
                return self.finish_studio3d_save(tab_id, saved_state_id, Err(err));
            }
        };
        let existing_path = (!force_save_as)
            .then(|| studio.saved_path.clone())
            .flatten();
        let default_name = Self::studio3d_default_filename(&studio.structure.name);
        self.file_io.saving = true;
        self.file_io.saving_tab = Some(tab_id);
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
                reshiki::storage::write_saved(&path, json.as_bytes())?;
                Ok(Some(path))
            },
            move |res| Message::Studio3d(Action::SavedStudioDoc(tab_id, saved_state_id, res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn save_studio3d_document(&mut self, _force_save_as: bool) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let saved_state_id = studio.state_id;
        let json = match StudioDocument::from_studio(studio).to_json_pretty() {
            Ok(json) => json,
            Err(err) => {
                return self.finish_studio3d_save(tab_id, saved_state_id, Err(err));
            }
        };
        let path = studio.saved_path.clone().unwrap_or_else(|| {
            PathBuf::from(Self::studio3d_default_filename(&studio.structure.name))
        });
        let res = super::files::write(&path, json.as_bytes()).map(|()| Some(path));
        self.finish_studio3d_save(tab_id, saved_state_id, res)
    }

    fn run_studio3d_compute(
        &mut self,
        #[cfg_attr(target_arch = "wasm32", allow(unused_variables))] force_local: bool,
    ) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if let Err(err) = studio.structure.validate_elements() {
            studio.status = err;
            return Task::none();
        }
        if let Some(reason) = studio
            .compute
            .unavailability_reason(studio.structure.cell.is_some(), force_local)
        {
            studio.status = reason.into();
            return Task::none();
        }
        studio.pre_apply_structure = None;
        studio.active_slider = None;
        let source_geom_id = studio.geometry_state_id;

        #[cfg(not(target_arch = "wasm32"))]
        {
            let use_worker = !force_local && studio.compute.worker_is_available();
            let tab_id = self.tab.id;
            studio.cancel_compute_if_running("Replaced by newer run");
            studio.compute_job_id = studio.compute_job_id.wrapping_add(1);
            let job_id = studio.compute_job_id;
            let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            studio.compute_cancel = Some(cancel_flag.clone());
            studio.compute_running = true;
            studio.compute_is_worker = use_worker;
            studio.compute_source_state_id = Some(source_geom_id);
            if use_worker {
                studio.compute.worker_status = "Running MLIP worker…".into();
                studio.status = format!(
                    "Running {} in background…",
                    studio.compute.target_engine_label(&studio.structure)
                );
            } else {
                studio.status = format!(
                    "Running local preview ({}) in background…",
                    studio.compute.task.label()
                );
            }
            let structure = studio.structure.clone();
            let config = studio.compute.clone();
            Task::perform(
                async move {
                    let (tx, rx) = iced::futures::channel::oneshot::channel();
                    std::thread::spawn(move || {
                        let res = if use_worker {
                            compute::try_run_stdio_worker_cancellable(
                                &structure,
                                &config,
                                Some(cancel_flag),
                            )
                        } else {
                            compute::run_local_calculation_cancellable(
                                &structure,
                                &config,
                                Some(&cancel_flag),
                            )
                        };
                        let _ = tx.send(res);
                    });
                    rx.await
                        .unwrap_or_else(|_| Err("Compute thread terminated".into()))
                },
                move |res| {
                    Message::Tab(
                        tab_id,
                        Box::new(Message::Studio3d(Action::ComputeFinished(
                            tab_id,
                            job_id,
                            source_geom_id,
                            use_worker,
                            res,
                        ))),
                    )
                },
            )
        }

        #[cfg(target_arch = "wasm32")]
        {
            match compute::run_local_calculation_cancellable(
                &studio.structure,
                &studio.compute,
                None,
            ) {
                Ok(result) => {
                    let final_idx = result.active_frame;
                    let final_fmax = result.current_frame().map_or(0.0, |f| f.fmax_ev_a);
                    studio.status = if result.converged {
                        format!("Converged in {final_idx} steps (Fmax {final_fmax:.3} eV/Å)")
                    } else {
                        format!("Stopped at step {final_idx} (Fmax {final_fmax:.3} eV/Å)")
                    };
                    studio.compute_source_state_id = Some(source_geom_id);
                    studio.compute_result = Some(result);
                }
                Err(err) => {
                    studio.compute_source_state_id = None;
                    studio.status = err;
                }
            }
            Task::none()
        }
    }
}

fn handle_studio_local_action(
    studio: &mut Studio,
    action: Action,
    canvas_theme: reshiki::canvas_theme::CanvasTheme,
) {
    if !matches!(
        action,
        Action::SlideBondLength(_)
            | Action::SlideBondAngle(_)
            | Action::SlideDihedral(_)
            | Action::SetCopyOpacity(_)
            | Action::EndSliderDrag
    ) {
        studio.active_slider = None;
    }
    match action {
        Action::Undo => {
            if let Some(prev) = studio.undo_stack.pop() {
                studio.redo_stack.push(studio.snapshot());
                studio.restore_snapshot(prev);
                studio.selection.clear();
                studio.sync_cell_inputs();
                studio.figure_image = None;
                studio.status = "Undone".into();
            }
        }
        Action::Redo => {
            if let Some(next) = studio.redo_stack.pop() {
                studio.undo_stack.push(studio.snapshot());
                studio.restore_snapshot(next);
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
            studio.push_undo_view_setting();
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
            studio.push_undo_view_setting();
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
            {
                let before = studio.structure.clone();
                if studio.structure.set_bond_length(a, b, f64::from(val))
                    && studio.structure != before
                {
                    let updated = studio.structure.clone();
                    studio.structure = before;
                    studio.begin_or_continue_slider(SliderKind::BondLength, true);
                    studio.structure = updated;
                    studio.bond_length_input = format!("{val:.3}");
                }
            }
        }
        Action::SlideBondAngle(deg) => {
            if studio.selection.len() == 3
                && let (Some(&a), Some(&b), Some(&c)) = (
                    studio.selection.first(),
                    studio.selection.get(1),
                    studio.selection.get(2),
                )
            {
                let before = studio.structure.clone();
                if studio.structure.set_bond_angle_deg(a, b, c, f64::from(deg))
                    && studio.structure != before
                {
                    let updated = studio.structure.clone();
                    studio.structure = before;
                    studio.begin_or_continue_slider(SliderKind::BondAngle, true);
                    studio.structure = updated;
                }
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
            {
                let before = studio.structure.clone();
                if studio
                    .structure
                    .set_dihedral_deg(a, b, c, d, f64::from(deg))
                    && studio.structure != before
                {
                    let updated = studio.structure.clone();
                    studio.structure = before;
                    studio.begin_or_continue_slider(SliderKind::Dihedral, true);
                    studio.structure = updated;
                }
            }
        }
        Action::EndSliderDrag => {
            studio.active_slider = None;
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
                studio.status = "Invalid lattice (lengths > 0.5 Å, angles 20°–160°)".into();
            }
        }
        Action::SetRepeat(axis, val) => {
            let clamped = val.clamp(1, 5);
            if studio.repeat.get(axis).is_some_and(|&cur| cur != clamped) {
                studio.push_undo_view_setting();
                if let Some(slot) = studio.repeat.get_mut(axis) {
                    *slot = clamped;
                }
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
            if studio.repeat != [1, 1, 1] {
                studio.push_undo_view_setting();
                studio.repeat = [1, 1, 1];
                studio
                    .camera
                    .fit(&studio.structure, studio.repeat, studio.viewport_size);
                studio.status = "Reset preview repeat to 1×1×1".into();
            }
        }
        Action::SetCopyOpacity(v) => {
            let clamped = v.clamp(0.15, 0.80);
            if (studio.copy_opacity - clamped).abs() > 1e-4 {
                studio.begin_or_continue_slider(SliderKind::CopyOpacity, false);
                studio.copy_opacity = clamped;
            }
        }
        Action::BakeSupercell => {
            studio.push_undo();
            let rep = studio.repeat;
            match studio.structure.bake_supercell(rep) {
                Ok(n) => {
                    studio.repeat = [1, 1, 1];
                    studio.selection.clear();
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
                    studio.rollback_last_undo();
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
                    studio.show_polyhedra = studio.structure.has_polyhedra();
                    studio.sync_cell_inputs();
                    studio.camera = Camera3d::for_structure(&studio.structure);
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status = format!(
                        "Cleaved ({h}{k}{l}) slab ({}, {} frozen)",
                        plural(n, "atom", "atoms"),
                        studio.structure.frozen_count()
                    );
                }
                Err(err) => {
                    studio.rollback_last_undo();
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
                    studio.sync_cell_inputs();
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status = format!("Added {vac:.1} Å vacuum along c");
                }
                Err(err) => {
                    studio.rollback_last_undo();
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
            if studio.compute_source_state_id != Some(studio.geometry_state_id) {
                studio.invalidate_compute();
                studio.status = "Cleared stale calculation result after edits".into();
                return;
            }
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
                studio.push_undo_keeping_compute();
                for (atom, xyz) in studio.structure.atoms.iter_mut().zip(coords) {
                    atom.xyz = xyz;
                }
                if let Some(lat) = cell {
                    studio.structure.cell = Some(lat);
                }
                if let Some(res) = &mut studio.compute_result {
                    res.applied_frame = Some(idx);
                }
                studio.compute_source_state_id = Some(studio.geometry_state_id);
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
                studio.push_undo_keeping_compute();
                studio.structure = prev;
                if let Some(res) = &mut studio.compute_result {
                    res.applied_frame = None;
                    res.active_frame = 0;
                }
                studio.compute_source_state_id = Some(studio.geometry_state_id);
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
        | Action::ImportedFile(..)
        | Action::CopyActiveInput
        | Action::CopyWorkerCmd
        | Action::SaveActiveInput
        | Action::SaveInputBundle
        | Action::SavedInput(..)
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
            studio.dragging_snapshot = Some(studio.snapshot());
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
            let mut moved = false;
            for idx in targets {
                if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                    atom.xyz = add3(atom.xyz, delta_world);
                    moved = true;
                }
            }
            if moved {
                studio.allocate_state_id(true);
                studio.invalidate_compute();
                studio.sync_selection_inputs();
            }
        }
        ViewportEvent::EndAtomDrag => {
            if let Some(before) = studio.dragging_snapshot.take() {
                if before.structure != studio.structure {
                    studio.undo_stack.push(before);
                    studio.redo_stack.clear();
                    studio.allocate_state_id(true);
                    studio.status = format!(
                        "Moved {} in 3D",
                        plural(studio.selection.len().max(1), "atom", "atoms")
                    );
                } else {
                    studio.state_id = before.state_id;
                    studio.geometry_state_id = before.geometry_state_id;
                }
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
        let mut inp = InputConfig {
            format: InputFormat::Vasp,
            ..InputConfig::default()
        };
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

    #[test]
    fn save_undo_then_different_edit_remains_dirty() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Caffeine),
            Some(Preset::Caffeine),
            None,
            [1, 1, 1],
        );
        assert!(!studio.is_dirty());
        // Edit 1, then Save.
        studio.selection = vec![0];
        super::handle_studio_local_action(
            &mut studio,
            super::Action::NudgeSelected([0.1, 0.0, 0.0]),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!(studio.is_dirty());
        studio.mark_saved();
        assert!(!studio.is_dirty());
        // Undo edit 1 -> dirty, then make a DIFFERENT edit -> must STAY dirty!
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Undo,
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!(studio.is_dirty());
        studio.selection = vec![0];
        super::handle_studio_local_action(
            &mut studio,
            super::Action::NudgeSelected([0.0, 0.25, 0.0]),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!(
            studio.is_dirty(),
            "branching after Undo must never collide with saved state"
        );
    }

    #[test]
    fn slider_drags_group_into_one_undo_step_and_track_saved_fields() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Caffeine),
            Some(Preset::Caffeine),
            None,
            [1, 1, 1],
        );
        studio.selection = vec![0, 1];
        let orig_dist = studio.structure.measure_distance(0, 1).expect("distance");
        assert!(!studio.is_dirty());
        // Multi-tick slider drag should record a single undo step and mark dirty.
        super::handle_studio_local_action(
            &mut studio,
            super::Action::SlideBondLength(1.60),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        super::handle_studio_local_action(
            &mut studio,
            super::Action::SlideBondLength(1.75),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        super::handle_studio_local_action(
            &mut studio,
            super::Action::EndSliderDrag,
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!(studio.is_dirty());
        assert_eq!(studio.undo_stack.len(), 1);
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Undo,
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!(!studio.is_dirty());
        let restored = studio.structure.measure_distance(0, 1).expect("distance");
        assert!((restored - orig_dist).abs() < 1e-6);

        // Persisted view/cell settings (`repeat`, `copy_opacity`, `show_cell`) also track dirty & undo.
        super::handle_studio_local_action(
            &mut studio,
            super::Action::SetRepeat(0, 2),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!(studio.is_dirty());
        super::handle_studio_local_action(
            &mut studio,
            super::Action::SetCopyOpacity(0.55),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        super::handle_studio_local_action(
            &mut studio,
            super::Action::SetCopyOpacity(0.65),
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        super::handle_studio_local_action(
            &mut studio,
            super::Action::EndSliderDrag,
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert_eq!(studio.undo_stack.len(), 2);
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Undo,
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert!((studio.copy_opacity - 0.34).abs() < 1e-4);
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Undo,
            reshiki::canvas_theme::CanvasTheme::Light,
        );
        assert_eq!(studio.repeat, [1, 1, 1]);
        assert!(!studio.is_dirty());
    }

    #[test]
    fn save_close_pending_completes_and_cancels_cleanly() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let studio_id = app.tab.id;
        assert_eq!(app.strip().count(), 2);
        // Make tab dirty.
        if let Some(studio) = &mut app.tab.studio3d {
            studio.selection = vec![0];
        }
        let _ = app.studio3d_action(super::Action::NudgeSelected([0.1, 0.0, 0.0]));
        assert!(app.dirty());
        let saved_state_id = app.tab.studio3d.as_ref().unwrap().state_id;

        // Canceled save clears `self.pending`.
        app.pending = Some(crate::app::Pending::CloseTab(studio_id));
        let _ = app.studio3d_action(super::Action::SavedStudioDoc(
            studio_id,
            saved_state_id,
            Ok(None),
        ));
        assert!(app.pending.is_none());
        assert_eq!(app.strip().count(), 2);

        // Failed save clears `self.pending`.
        app.pending = Some(crate::app::Pending::CloseTab(studio_id));
        let _ = app.studio3d_action(super::Action::SavedStudioDoc(
            studio_id,
            saved_state_id,
            Err("disk full".into()),
        ));
        assert!(app.pending.is_none());
        assert_eq!(app.strip().count(), 2);

        // Successful save finishes `Pending::CloseTab` and closes the tab!
        app.pending = Some(crate::app::Pending::CloseTab(studio_id));
        let _ = app.studio3d_action(super::Action::SavedStudioDoc(
            studio_id,
            saved_state_id,
            Ok(Some(std::path::PathBuf::from("caffeine.rsk3d.json"))),
        ));
        assert!(app.pending.is_none());
        assert_eq!(app.strip().count(), 1);
    }

    #[test]
    fn recovery_saves_and_restores_studio3d_tab_and_tracks_revision() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        app.tab.recovery = Some(reshiki::recovery::Recovery::in_directory(dir.path()).unwrap());
        let rev0 = app.tab.revision;
        if let Some(studio) = &mut app.tab.studio3d {
            studio.selection = vec![0];
        }
        let _ = app.studio3d_action(super::Action::NudgeSelected([0.42, 0.0, 0.0]));
        assert_ne!(app.tab.revision, rev0, "Studio edit must bump tab.revision");
        let edited_x = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz[0];
        let json = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .to_recovery_json()
            .expect("studio recovery json");
        let store = reshiki::recovery::Recovery::in_directory(dir.path()).unwrap();
        let draft_path = dir.path().join("4294967294-studio-test.json");
        let rec = reshiki::recovery::Recovery {
            session: draft_path.clone(),
        };
        rec.save_replacing_with_studio3d(
            &app.tab.doc,
            Some(std::path::PathBuf::from("my_mol.rsk3d.json")),
            None,
            Some(&json),
        )
        .expect("write studio recovery draft");

        let drafts = store.discover().drafts;
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].atoms, 24, "Draft metadata reports 3D atom count");
        let cand = drafts[0].load().expect("load candidate");
        let (mut app2, _) = crate::app::App::new();
        app2.restore_candidate(cand);
        let restored = app2.tab.studio3d.as_ref().expect("restored 3D Studio tab");
        assert!(app2.dirty(), "recovered unsaved Studio tab must stay dirty");
        assert!((restored.structure.atoms[0].xyz[0] - edited_x).abs() < 1e-6);
    }

    #[test]
    fn import_targets_originating_tab_even_after_switching_tabs() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let tab_a = app.tab.id;
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let tab_b = app.tab.id;
        assert_ne!(tab_a, tab_b);
        let tab_b_atoms_before = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
        let xyz = "2\nH2\nH 0.0 0.0 0.0\nH 0.0 0.0 0.74\n".to_owned();
        let _ = app.studio3d_action(super::Action::ImportedFile(
            tab_a,
            Ok(Some((
                std::path::PathBuf::from("h2.xyz"),
                "h2.xyz".into(),
                xyz,
            ))),
        ));
        // Active tab B must be untouched!
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
            tab_b_atoms_before
        );
        // Originating tab A must have received the 2-atom H2 import!
        let tab_a_atoms = app
            .tabs
            .background
            .iter()
            .find(|t| t.id == tab_a)
            .and_then(|t| t.studio3d.as_ref())
            .map(|s| s.structure.atoms.len());
        assert_eq!(tab_a_atoms, Some(2));
    }

    #[test]
    fn stale_compute_results_are_discarded_and_refused_after_edits() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let tab_id = app.tab.id;
        let initial_state = app.tab.studio3d.as_ref().unwrap().state_id;
        let fake_res = run_local_calculation(
            &app.tab.studio3d.as_ref().unwrap().structure,
            &ComputeConfig {
                task: ComputeTask::SinglePoint,
                ..ComputeConfig::default()
            },
        );
        if let Some(studio) = &mut app.tab.studio3d {
            studio.compute_job_id = 7;
            studio.compute_running = true;
            studio.compute_source_state_id = Some(initial_state);
            studio.selection = vec![0];
        }
        // User edits an atom while compute is in flight!
        let _ = app.studio3d_action(super::Action::NudgeSelected([0.5, 0.0, 0.0]));
        let edited_x = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz[0];
        // Late worker completion from `initial_state` must be discarded!
        let _ = app.studio3d_action(super::Action::ComputeFinished(
            tab_id,
            7,
            initial_state,
            true,
            Ok(fake_res.clone()),
        ));
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_none());
        // Even if a stale result were somehow present, Apply must refuse to overwrite newer edits.
        if let Some(studio) = &mut app.tab.studio3d {
            studio.compute_result = Some(fake_res);
            studio.compute_source_state_id = Some(initial_state);
        }
        let _ = app.studio3d_action(super::Action::ApplyTrajectoryFrame);
        assert!(
            (app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz[0] - edited_x).abs() < 1e-6
        );
    }

    #[test]
    fn linked_2d_update_matches_source_atoms_and_reconciles_bond_deletions() {
        let (mut app, _) = crate::app::App::new();
        // Build a 2D tab with Model A (atoms 1-2, bonded) and Model B (atoms 3-4, bonded).
        let a1 = app
            .tab
            .doc
            .add_atom("C", reshiki::document::Point::new(0.0, 0.0));
        let a2 = app
            .tab
            .doc
            .add_atom("O", reshiki::document::Point::new(30.0, 0.0));
        app.tab.doc.add_bond(a1, a2, 1, "plain");
        let b1 = app
            .tab
            .doc
            .add_atom("N", reshiki::document::Point::new(100.0, 0.0));
        let b2 = app
            .tab
            .doc
            .add_atom("S", reshiki::document::Point::new(130.0, 0.0));
        app.tab.doc.add_bond(b1, b2, 1, "plain");

        let make_model = |doc: &reshiki::document::Document, id1: u64, id2: u64| {
            reshiki::models3d::Model3d::new(
                doc,
                vec![
                    reshiki::models3d::Placed {
                        id: id1,
                        xyz: [0.0, 0.0, 0.0],
                    },
                    reshiki::models3d::Placed {
                        id: id2,
                        xyz: [1.4, 0.0, 0.0],
                    },
                ],
                Vec::new(),
                reshiki::models3d::ForceField::Mmff94s,
            )
        };
        let model_a = make_model(&app.tab.doc, a1, a2);
        let model_b = make_model(&app.tab.doc, b1, b2);
        app.tab.doc.models.push(model_a);
        app.tab.doc.models.push(model_b);
        let tab_2d = app.tab.id;

        // Open Model A in linked 3D Studio tab.
        let _ = app.studio3d_action(super::Action::OpenLinkedFromSelection);
        // Remove the C-O bond in Studio and send back -> 2D bond (a1, a2) must be removed!
        if let Some(studio) = &mut app.tab.studio3d {
            studio.selection = vec![0, 1];
        }
        let _ = app.studio3d_action(super::Action::RemoveSelectedBond);
        let _ = app.studio3d_action(super::Action::SendTo2d);
        assert_eq!(app.tab.id, tab_2d);
        assert!(
            !app.tab
                .doc
                .bonds
                .iter()
                .any(|b| (b.a == a1 && b.b == a2) || (b.a == a2 && b.b == a1)),
            "bond deleted in Studio must be removed from linked 2D drawing"
        );
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .any(|b| (b.a == b1 && b.b == b2) || (b.a == b2 && b.b == b1)),
            "unrelated molecule B bond must stay untouched"
        );

        // Now delete Model A in the 2D tab so Model B shifts to index 0, then switch to 3D tab and SendTo2d.
        let b_pos_before = app.tab.doc.models[1].frame_positions();
        app.tab.doc.models.remove(0);
        assert_eq!(app.tab.doc.models.len(), 1);
        app.select_tab(1);
        if let Some(studio) = &mut app.tab.studio3d {
            studio.selection = vec![0];
        }
        let _ = app.studio3d_action(super::Action::NudgeSelected([2.0, 0.0, 0.0]));
        let _ = app.studio3d_action(super::Action::SendTo2d);
        // Model B at index 0 must NOT be overwritten; Studio inserts a new model instead.
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_eq!(app.tab.doc.models[0].frame_positions(), b_pos_before);
    }

    #[test]
    fn elements_cover_full_periodic_table_and_reject_unknown_symbols() {
        assert_eq!(super::structure::element_info("Se").0, 34);
        assert_eq!(super::structure::element_info("V").0, 23);
        assert_eq!(super::structure::element_info("W").0, 74);
        assert!((super::structure::element_mass("W") - 183.84).abs() < 0.1);
        assert_eq!(super::structure::element_info("Xx").0, 0);

        let mut s = Structure::preset(Preset::Ethanol);
        s.atoms[0].element = "Xx".into();
        assert!(s.validate_elements().is_err());
        assert!(s.to_qc_frame(0, 1).is_none());
        let err = generate_files(&s, &InputConfig::default(), &ComputeConfig::default())
            .expect_err("unknown element must be rejected before input export");
        assert!(err.contains("Xx"));
    }

    #[test]
    fn oversized_slab_cleave_fails_without_modifying_structure_and_002_matches_001() {
        // Equivalent Miller indices (0, 0, 2) must reduce to (0, 0, 1).
        let mut s001 = Structure::preset(Preset::CsPbI3Perovskite);
        let mut s002 = Structure::preset(Preset::CsPbI3Perovskite);
        let d001 = s001.miller_d_spacing(0, 0, 1).expect("d(001)");
        let d002 = s002.miller_d_spacing(0, 0, 2).expect("d(002)");
        assert!((d001 - d002).abs() < 1e-9);
        let n1 = s001.cleave_miller_slab(0, 0, 1, 1, 10.0).expect("(001)");
        let n2 = s002.cleave_miller_slab(0, 0, 2, 1, 10.0).expect("(002)");
        assert_eq!(n1, n2);

        // Oversized slab cleave must return Err and leave original bulk structure intact.
        let mut big = Structure::preset(Preset::CsPbI3Perovskite);
        big.bake_supercell([4, 4, 4]).expect("64*5 = 320 atoms");
        let before = big.clone();
        let err = big
            .cleave_miller_slab(1, 0, 0, 12, 10.0)
            .expect_err("320 * 12 = 3840 > MAX_STUDIO_ATOMS must error");
        assert!(err.contains("limit"));
        assert_eq!(
            big, before,
            "failed cleave must not mutate working structure"
        );
    }

    #[test]
    fn cell_opt_preserves_frozen_atoms_and_relaxes_pressurized_symmetric_crystal() {
        // Uniformly stretched symmetric cubic CsPbI3: atomic forces cancel by symmetry (fmax ≈ 0)
        // while hydrostatic pressure is nonzero -> CellOpt must still relax the cell!
        let mut stretched = Structure::preset(Preset::CsPbI3Perovskite);
        let mut cell = stretched.cell.expect("cell");
        for v in &mut cell.vectors {
            *v = super::structure::scale3(*v, 1.06);
        }
        for a in &mut stretched.atoms {
            a.xyz = super::structure::scale3(a.xyz, 1.06);
        }
        stretched.cell = Some(cell);
        let start_a = cell.parameters()[0];
        let cfg = ComputeConfig {
            task: ComputeTask::CellOpt,
            steps_input: "30".into(),
            ..ComputeConfig::default()
        };
        let res = run_local_calculation(&stretched, &cfg);
        assert!(
            res.frames.len() > 1,
            "stretched symmetric crystal under pressure must not exit at step 0"
        );
        let end_a = res.frames.last().unwrap().cell.unwrap().parameters()[0];
        assert!(
            end_a < start_a - 0.05,
            "CellOpt should shrink stretched cell ({start_a:.3} -> {end_a:.3})"
        );

        // With atom 0 frozen, CellOpt must preserve its exact Cartesian coordinates.
        stretched.atoms[0].frozen = true;
        let frozen_xyz = stretched.atoms[0].xyz;
        let res_frozen = run_local_calculation(&stretched, &cfg);
        for frame in &res_frozen.frames {
            let p = frame.coords[0];
            assert!(
                super::structure::len3(super::structure::sub3(p, frozen_xyz)) < 1e-9,
                "frozen atom moved during CellOpt: {frozen_xyz:?} -> {p:?}"
            );
        }
    }

    #[test]
    fn compute_view_at_frame_zero_does_not_panic() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            Some(Preset::Pt111Slab),
            None,
            [1, 1, 1],
        );
        studio.page = super::InspectorPage::Compute;
        let mut res = run_local_calculation(&studio.structure, &ComputeConfig::default());
        res.active_frame = 0;
        studio.compute_result = Some(res);
        // Building the iced view tree at frame 0 must not underflow/panic in debug builds.
        let _tree = super::view::view(
            &studio,
            reshiki::canvas_theme::CanvasTheme::Light,
            reshiki::canvas_theme::ColorTheme::default(),
            true,
        );
    }

    #[test]
    fn closing_window_during_studio_save_completes_exit_without_freezing() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let studio_id = app.tab.id;
        let state_id = app.tab.studio3d.as_ref().unwrap().state_id;
        // Simulate Save As in progress on an already-clean tab while the window closes.
        app.file_io.saving = true;
        app.file_io.saving_tab = Some(studio_id);
        let win_id = iced::window::Id::unique();
        let _ = app.close_after_recovery(win_id);
        assert!(app.exit.closing());
        assert!(
            !app.exit.committed(),
            "exit waits while Studio save is running"
        );
        // Delivering SavedStudioDoc through App::update must bypass exit_gate, clear file_io.saving,
        // and let start_autosave() finish exiting cleanly!
        let _ = app.update(crate::app::Message::Studio3d(
            super::Action::SavedStudioDoc(studio_id, state_id, Ok(None)),
        ));
        assert!(!app.file_io.saving);
        assert!(
            app.exit.committed(),
            "exit must complete once Studio save finishes"
        );
    }

    #[test]
    fn display_setting_changes_do_not_discard_valid_calculations() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Pt111Slab));
        let tab_id = app.tab.id;
        let geom_id = app.tab.studio3d.as_ref().unwrap().geometry_state_id;
        let local_res = run_local_calculation(
            &app.tab.studio3d.as_ref().unwrap().structure,
            &app.tab.studio3d.as_ref().unwrap().compute,
        );
        let _ = app.studio3d_action(super::Action::RunLocalPreview);
        let job_id = app.tab.studio3d.as_ref().unwrap().compute_job_id;
        assert!(app.tab.studio3d.as_ref().unwrap().compute_running);
        assert!(!app.tab.studio3d.as_ref().unwrap().compute_is_worker);
        let _ = app.studio3d_action(super::Action::ComputeFinished(
            tab_id,
            job_id,
            geom_id,
            false,
            Ok(local_res),
        ));
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
        let expected_final_xyz = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .compute_result
            .as_ref()
            .unwrap()
            .current_frame()
            .unwrap()
            .coords[0];

        // Changing ghost repeat, opacity, or cell box visibility must keep the calculation valid!
        let _ = app.studio3d_action(super::Action::SetRepeat(0, 3));
        let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.55));
        let _ = app.studio3d_action(super::Action::EndSliderDrag);
        let _ = app.studio3d_action(super::Action::ToggleShowCell);
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());

        // Clicking Apply must still apply the computed coordinates!
        let _ = app.studio3d_action(super::Action::ApplyTrajectoryFrame);
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
        let applied_xyz = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz;
        assert!(
            super::structure::len3(super::structure::sub3(applied_xyz, expected_final_xyz)) < 1e-6
        );

        // Changing display settings during an in-flight worker job must also still accept ComputeFinished!
        let tab_id = app.tab.id;
        let geom_id = app.tab.studio3d.as_ref().unwrap().geometry_state_id;
        let fake_res = run_local_calculation(
            &app.tab.studio3d.as_ref().unwrap().structure,
            &ComputeConfig {
                task: ComputeTask::SinglePoint,
                ..ComputeConfig::default()
            },
        );
        if let Some(studio) = &mut app.tab.studio3d {
            studio.compute_result = None;
            studio.compute_job_id = 42;
            studio.compute_running = true;
            studio.compute_is_worker = true;
            studio.compute_source_state_id = Some(geom_id);
        }
        let _ = app.studio3d_action(super::Action::SetRepeat(1, 3));
        let _ = app.studio3d_action(super::Action::ComputeFinished(
            tab_id,
            42,
            geom_id,
            true,
            Ok(fake_res),
        ));
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
    }

    #[test]
    fn overlapping_save_clears_other_tabs_pending_close() {
        let (mut app, _) = crate::app::App::new();
        let tab_a = app.tab.id;
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let tab_b = app.tab.id;
        assert_ne!(tab_a, tab_b);
        // Tab A is already saving while the user closes dirty Studio tab B and chooses Save.
        app.file_io.saving = true;
        app.file_io.saving_tab = Some(tab_a);
        app.pending = Some(crate::app::Pending::CloseTab(tab_b));
        let _ = app.save_studio3d_document(false);
        assert!(
            app.pending.is_none(),
            "overlapping save from another tab must clear pending close"
        );
        assert!(app.status.contains("already in progress"));
    }

    #[test]
    fn preset_and_unnormalized_bonds_can_be_edited_and_removed() {
        for preset in [Preset::Caffeine, Preset::Benzene, Preset::Ferrocene] {
            let s = Structure::preset(preset);
            assert!(
                s.bonds.iter().all(|b| b.a < b.b),
                "{preset:?} must normalize all stored bonds"
            );
        }
        let mut caff = Structure::preset(Preset::Caffeine);
        assert_eq!(caff.bonds.len(), 25);
        caff.toggle_or_set_bond(5, 0, 2);
        assert_eq!(
            caff.bonds.len(),
            25,
            "updating bond (5, 0) must edit existing bond instead of duplicating"
        );
        assert!(
            caff.bonds
                .iter()
                .any(|b| b.a == 0 && b.b == 5 && b.order == 2)
        );
        caff.remove_bond(5, 0);
        assert_eq!(caff.bonds.len(), 24, "removing bond (5, 0) must delete it");

        // Even if a raw unnormalized bond (5, 0) is present, both methods must match it.
        caff.bonds.push(super::Bond3 {
            a: 5,
            b: 0,
            order: 1,
        });
        caff.toggle_or_set_bond(0, 5, 2);
        assert_eq!(caff.bonds.len(), 25);
        assert!(
            caff.bonds
                .iter()
                .any(|b| b.a == 0 && b.b == 5 && b.order == 2)
        );
        caff.remove_bond(0, 5);
        assert_eq!(caff.bonds.len(), 24);
    }

    #[test]
    fn md_local_preview_is_rejected_even_when_worker_is_configured() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        {
            let studio = app.tab.studio3d.as_mut().unwrap();
            studio.compute.task = ComputeTask::MolecularDynamics;
            // Point worker_cmd at a real executable so worker_is_available() is true.
            studio.compute.worker_cmd = std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert!(studio.compute.worker_is_available());
            assert!(studio.compute.unavailability_reason(false, false).is_none());
            assert!(studio.compute.unavailability_reason(false, true).is_some());
        }
        let _ = app.studio3d_action(super::Action::RunLocalPreview);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(!studio.compute_running);
        assert!(studio.compute_result.is_none());
        assert!(studio.status.contains("NVT MD"));
    }

    #[test]
    fn local_preview_runs_in_background_and_respects_cancellation() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let initial_worker_status = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .compute
            .worker_status
            .clone();
        let _ = app.studio3d_action(super::Action::RunLocalPreview);
        {
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(studio.compute_running);
            assert!(!studio.compute_is_worker);
            assert!(studio.compute_cancel.is_some());
        }
        let _ = app.studio3d_action(super::Action::CancelCompute);
        {
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(!studio.compute_running);
            assert_eq!(studio.compute.worker_status, initial_worker_status);
            assert_eq!(studio.status, "Local preview canceled");
        }
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let s = Structure::preset(Preset::Caffeine);
        let err = super::compute::run_local_calculation_cancellable(
            &s,
            &ComputeConfig::default(),
            Some(&cancel),
        )
        .unwrap_err();
        assert!(err.contains("canceled"));
    }

    #[test]
    fn studio3d_shortcuts_run_through_gate_without_capturing_file_shortcuts() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let initial_atoms = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
        app.tab.studio3d.as_mut().unwrap().selection = vec![0];

        // DeleteKey from global shortcut subscription (after unfocused widgets) deletes selected atom.
        let _ = app.update(crate::app::Message::Shortcut(
            crate::app::shortcuts::Action::DeleteKey,
        ));
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
            initial_atoms - 1
        );

        // Undo restores it cleanly.
        let _ = app.update(crate::app::Message::Undo);
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
            initial_atoms
        );

        // 2D-only shortcuts like ContextKey must not mutate the hidden 2D document.
        let doc_before = app.tab.doc.clone();
        let _ = app.update(crate::app::Message::ContextKey("c".into()));
        assert_eq!(app.tab.doc, doc_before);
    }
}
