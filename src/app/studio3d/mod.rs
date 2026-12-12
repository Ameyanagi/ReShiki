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
    BackendFamily, CleanOutcome, ComputeConfig, ComputeResult, ComputeTask, Device, ForceFieldKind,
    InternalConstraint, MlipModel, XtbMethod,
};
use iced::{Element, Size, Subscription, Task, time::Instant};
use input::{InputConfig, InputFormat, generate_files};
use reshiki::document::Point as World;
use reshiki::models3d::{self, Display, Hydrogen, Look, Model3d, Placed};
use reshiki::qc_input::Job as QcJob;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use structure::{
    AdsorbateKind, AdsorbateSite, Bond3, CoordMoveMode, ElementGeometry, ElementPlacement,
    FragmentCategory, FragmentKind, Lattice, Preset, SmartSelectKind, SolventKind, Structure, add3,
};
use viewport::{Camera3d, LabelMode, RenderStyle, Tool, ViewportEvent};

static NEXT_STUDIO_IMAGE_OWNER: AtomicU64 = AtomicU64::new(0x5354_3344_0000_0001);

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
pub enum BuildPalette {
    Element,
    FunctionalGroup,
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
    SetElementGeometry(ElementGeometry),
    TogglePeriodicPicker,
    PickPeriodicElement(String),
    SetBuildPalette(BuildPalette),
    SelectFragmentCategory(FragmentCategory),
    SelectFragmentKind(FragmentKind),
    AttachActiveFragmentToSelected,
    QuickCleanGeometry,
    CancelClean,
    CleanFinished(TabId, u64, u64, bool, Result<CleanOutcome, String>),
    ToggleRelaxAfterEdit,
    RelaxNow,
    SmartSelect(SmartSelectKind),
    ReverseSelection,
    DuplicateSelected,
    RotateSelected([f64; 3], f64),
    InvertStereocenter,
    SymmetrizeStructure,
    SetAtomCharge(i8),
    SetAtomMagmomInput(String),
    SetAtomIsotopeInput(String),
    ApplyAtomProperties,
    ToggleInternalFreeze,
    SetScanStepsInput(String),
    SetScanStepSizeInput(String),
    AddInternalScan,
    RemoveInternalConstraint(usize),
    SelectClashPair(usize, usize),
    SetRenderStyle(RenderStyle),
    CycleLabelMode,
    ToggleHydrogens,
    TogglePolyhedra,
    ToggleLook,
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
    SetAtomCoord(usize, String),
    ApplyAtomCoords,
    SetNudgeStep(f64),
    ClearSelection,
    SelectAllAtoms,
    CloseContextMenu,
    CopySelectedXyz,
    ContextAddValence,
    ResetView,
    SubstituteSelected(String),
    ToggleFreezeSelected,
    NudgeSelected([f64; 3]),
    BondLengthInput(String),
    ApplyBondLength,
    BondAngleInput(String),
    ApplyBondAngle,
    DihedralInput(String),
    ApplyDihedral,
    SetCoordEnd1Mode(CoordMoveMode),
    SetCoordEnd2Mode(CoordMoveMode),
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
    ToggleMillerPreview,
    SetAdsorbateSite(AdsorbateSite),
    SetAdsorbateKind(AdsorbateKind),
    SetAdsorbateHeight(String),
    SetAdsorbateTilt(String),
    PlaceAdsorbate,
    ToggleAdsorptionSites,
    ReduceCellMinkowski,
    SetInterfaceTopPreset(Preset),
    SetInterfaceGap(String),
    BuildInterfaceSlab,
    AlignFrameToStart,
    SetDopeFrom(String),
    SetDopeTo(String),
    SetDopeCount(String),
    ApplyDoping,
    CreateVacancy,
    SetInterstitialElement(String),
    InsertInterstitial,
    SetSolventKind(SolventKind),
    SetSolventCount(String),
    PackSolvent,
    SetVacuumInput(String),
    AddVacuumSlab,
    WrapToCell,
    SetBackendFamily(BackendFamily),
    SetMlipModel(MlipModel),
    SetForceField(ForceFieldKind),
    SetXtbMethod(XtbMethod),
    SetComputeTask(ComputeTask),
    SetDevice(Device),
    SetNativeTight(bool),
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
    #[cfg(not(target_arch = "wasm32"))]
    RunScan(usize),
    #[cfg(not(target_arch = "wasm32"))]
    DownloadMlip(String),
    SelectMode(usize),
    ToggleModeAnimation,
    SetModeAmplitude(f32),
    ModeTick(TabId, Instant),
    RunLocalPreview,
    CancelCompute,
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

#[derive(Debug, Clone, Copy)]
pub(super) struct ContextMenuState {
    pub pos: iced::Point,
}

/// Tracks a linked source 2D tab + model when opened from a 2D drawing.
#[derive(Debug, Clone)]
struct Origin {
    tab: TabId,
    file_epoch: u64,
    model: Option<usize>,
    source_atom_ids: Vec<Option<u64>>,
    /// Maps each `Model3d` frame atom slot `k` to its Studio atom index `model_frame_order[k]`.
    model_frame_order: Vec<usize>,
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
    active_geometry: ElementGeometry,
    active_fragment: FragmentKind,
    fragment_category: FragmentCategory,
    build_palette: BuildPalette,
    periodic_picker_open: bool,
    selection: Vec<usize>,
    hover: Option<usize>,
    bond_anchor: Option<usize>,
    dragging_snapshot: Option<StudioSnapshot>,
    context_menu: Option<ContextMenuState>,
    camera: Camera3d,
    viewport_size: Size,
    render_style: RenderStyle,
    look: Look,
    label_mode: LabelMode,
    show_hydrogens: bool,
    show_polyhedra: bool,
    show_cell: bool,
    image_owner: u64,
    repeat: [u8; 3],
    copy_opacity: f32,
    cell_inputs: [String; 6],
    miller_inputs: [String; 3],
    show_miller_preview: bool,
    slab_layers_input: String,
    vacuum_input: String,
    adsorbate_site: AdsorbateSite,
    adsorbate_kind: AdsorbateKind,
    adsorbate_height_input: String,
    adsorbate_tilt_input: String,
    show_adsorption_sites: bool,
    interface_top_preset: Preset,
    interface_gap_input: String,
    dope_from_input: String,
    dope_to_input: String,
    dope_count_input: String,
    interstitial_element_input: String,
    solvent_kind: SolventKind,
    solvent_count_input: String,
    bond_length_input: String,
    bond_angle_input: String,
    dihedral_input: String,
    scan_steps_input: String,
    scan_step_size_input: String,
    coord_end1_mode: CoordMoveMode,
    coord_end2_mode: CoordMoveMode,
    relax_after_edit: bool,
    pending_slider_constraint: Option<InternalConstraint>,
    atom_coord_inputs: [String; 3],
    atom_magmom_input: String,
    atom_isotope_input: String,
    nudge_step: f64,
    atom_filter: String,
    atom_table_fractional: bool,
    show_all_atoms: bool,
    compute: ComputeConfig,
    compute_result: Option<ComputeResult>,
    compute_result_rev: u64,
    compute_running: bool,
    compute_is_scan: bool,
    active_mode: usize,
    mode_animating: bool,
    mode_amplitude: f32,
    mode_phase: f64,
    mode_last_tick: Option<Instant>,
    compute_is_worker: bool,
    compute_job_id: u64,
    compute_source_state_id: Option<u64>,
    compute_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    compute_xtb_cancel: Option<reshiki_xtb_worker::client::Cancel>,
    clean_running: bool,
    clean_job_id: u64,
    clean_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    clean_xtb_cancel: Option<reshiki_xtb_worker::client::Cancel>,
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
        let mut compute = ComputeConfig::default();
        compute.sync_for_structure(&structure);
        let cell_inputs = format_cell_inputs(structure.cell.as_ref());
        let first_el = structure
            .atoms
            .first()
            .map_or_else(|| "Pb".into(), |a| a.element.clone());
        let is_periodic = structure.cell.is_some();
        let has_poly = structure.has_polyhedra();
        let status = if structure.atoms.is_empty() {
            "Ready".into()
        } else {
            format!(
                "Ready · {} ({})",
                structure.name,
                plural(structure.atoms.len(), "atom", "atoms")
            )
        };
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
            active_geometry: ElementGeometry::default_for("C"),
            active_fragment: FragmentKind::Methyl,
            fragment_category: FragmentCategory::Groups,
            build_palette: BuildPalette::Element,
            periodic_picker_open: false,
            selection: Vec::new(),
            hover: None,
            bond_anchor: None,
            dragging_snapshot: None,
            context_menu: None,
            camera,
            viewport_size,
            render_style: RenderStyle::BallAndStick,
            look: Look::Flat,
            label_mode: LabelMode::None,
            show_hydrogens: true,
            show_polyhedra: has_poly,
            show_cell: true,
            image_owner: NEXT_STUDIO_IMAGE_OWNER.fetch_add(1, Ordering::Relaxed),
            repeat,
            copy_opacity: 0.34,
            cell_inputs,
            miller_inputs: ["1".into(), "1".into(), "1".into()],
            show_miller_preview: false,
            slab_layers_input: "3".into(),
            vacuum_input: "12.0".into(),
            adsorbate_site: AdsorbateSite::Top,
            adsorbate_kind: AdsorbateKind::Co,
            adsorbate_height_input: "1.95".into(),
            adsorbate_tilt_input: "0".into(),
            show_adsorption_sites: false,
            interface_top_preset: Preset::TiO2Rutile,
            interface_gap_input: "2.6".into(),
            dope_from_input: first_el,
            dope_to_input: "Sn".into(),
            dope_count_input: "1".into(),
            interstitial_element_input: "Li".into(),
            solvent_kind: SolventKind::Water,
            solvent_count_input: "6".into(),
            bond_length_input: "1.50".into(),
            bond_angle_input: "109.5".into(),
            dihedral_input: "180.0".into(),
            scan_steps_input: "10".into(),
            scan_step_size_input: "0.05".into(),
            coord_end1_mode: CoordMoveMode::Fixed,
            coord_end2_mode: CoordMoveMode::Group,
            relax_after_edit: false,
            pending_slider_constraint: None,
            atom_coord_inputs: ["0.000".into(), "0.000".into(), "0.000".into()],
            atom_magmom_input: "0.0".into(),
            atom_isotope_input: String::new(),
            nudge_step: 0.25,
            atom_filter: String::new(),
            atom_table_fractional: is_periodic,
            show_all_atoms: false,
            compute,
            compute_result: None,
            compute_result_rev: 0,
            compute_running: false,
            compute_is_scan: false,
            active_mode: 0,
            mode_animating: false,
            mode_amplitude: 0.6,
            mode_phase: 0.0,
            mode_last_tick: None,
            compute_is_worker: false,
            compute_job_id: 0,
            compute_source_state_id: None,
            compute_cancel: None,
            #[cfg(not(target_arch = "wasm32"))]
            compute_xtb_cancel: None,
            clean_running: false,
            clean_job_id: 0,
            clean_cancel: None,
            #[cfg(not(target_arch = "wasm32"))]
            clean_xtb_cancel: None,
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
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(xtb_cancel) = self.compute_xtb_cancel.take() {
                xtb_cancel.cancel();
            }
            self.compute_job_id = self.compute_job_id.wrapping_add(1);
            self.compute_running = false;
            self.compute_is_scan = false;
            if self.compute_is_worker {
                self.compute.worker_status = reason.into();
            }
            self.compute_is_worker = false;
        }
    }

    fn cancel_clean_if_running(&mut self) {
        if self.clean_running {
            if let Some(flag) = self.clean_cancel.take() {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(xtb_cancel) = self.clean_xtb_cancel.take() {
                xtb_cancel.cancel();
            }
            self.clean_job_id = self.clean_job_id.wrapping_add(1);
            self.clean_running = false;
        }
    }

    fn current_selection_constraint(&self) -> Option<InternalConstraint> {
        match *self.selection.as_slice() {
            [a, b] => Some(InternalConstraint::Bond { a, b }),
            [a, b, c] => Some(InternalConstraint::Angle { a, b, c }),
            [a, b, c, d] => Some(InternalConstraint::Dihedral { a, b, c, d }),
            _ => None,
        }
    }

    fn bump_compute_rev(&mut self) {
        self.compute_result_rev = self.compute_result_rev.wrapping_add(1);
    }

    fn reset_mode_animation(&mut self) {
        self.active_mode = 0;
        self.mode_animating = false;
        self.mode_phase = 0.0;
        self.mode_last_tick = None;
    }

    fn invalidate_compute(&mut self) {
        self.reset_mode_animation();
        self.cancel_compute_if_running("Canceled (structure edited)");
        self.cancel_clean_if_running();
        self.compute_result = None;
        self.bump_compute_rev();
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
            if structure_changed {
                self.invalidate_compute();
            }
        }
    }

    fn sync_cell_inputs(&mut self) {
        self.cell_inputs = format_cell_inputs(self.structure.cell.as_ref());
    }

    fn sync_selection_inputs(&mut self) {
        let z0 = |v: f64| if v.abs() < 0.0005 { 0.0 } else { v };
        if self.selection.len() == 1
            && let Some(&idx) = self.selection.first()
            && let Some(atom) = self.structure.atoms.get(idx)
        {
            self.atom_coord_inputs = [
                format!("{:.3}", z0(atom.xyz[0])),
                format!("{:.3}", z0(atom.xyz[1])),
                format!("{:.3}", z0(atom.xyz[2])),
            ];
            self.atom_magmom_input = format!("{:.1}", atom.magmom);
            self.atom_isotope_input = atom.isotope.map_or_else(String::new, |m| m.to_string());
        }
        if self.selection.len() == 2
            && let (Some(&a), Some(&b)) = (self.selection.first(), self.selection.get(1))
            && let Some(d) = self.structure.measure_distance(a, b)
        {
            self.bond_length_input = format!("{d:.3}");
            if matches!(self.scan_step_size_input.trim(), "" | "5.0" | "15.0") {
                self.scan_step_size_input = "0.05".into();
            }
        }
        if self.selection.len() == 3
            && let (Some(&a), Some(&b), Some(&c)) = (
                self.selection.first(),
                self.selection.get(1),
                self.selection.get(2),
            )
            && let Some(ang) = self.structure.measure_angle_deg(a, b, c)
        {
            self.bond_angle_input = format!("{ang:.1}");
            if matches!(self.scan_step_size_input.trim(), "" | "0.05" | "15.0") {
                self.scan_step_size_input = "5.0".into();
            }
        }
        if self.selection.len() >= 4
            && let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                self.selection.first(),
                self.selection.get(1),
                self.selection.get(2),
                self.selection.get(3),
            )
            && let Some(dih) = self.structure.measure_dihedral_deg(a, b, c, d)
        {
            self.dihedral_input = format!("{dih:.1}");
            if matches!(self.scan_step_size_input.trim(), "" | "0.05" | "5.0") {
                self.scan_step_size_input = "15.0".into();
            }
        }
    }

    pub(super) fn geometry_readout(&self) -> Option<String> {
        let z0 = |v: f64| if v.abs() < 0.0005 { 0.0 } else { v };
        match self.selection.as_slice() {
            [i] => {
                let atom = self.structure.atoms.get(*i)?;
                let mut text = format!(
                    "{} #{} · ({:.3}, {:.3}, {:.3}) Å",
                    atom.element,
                    i + 1,
                    z0(atom.xyz[0]),
                    z0(atom.xyz[1]),
                    z0(atom.xyz[2])
                );
                if let Some(cell) = &self.structure.cell
                    && let Some(f) = cell.fractional(atom.xyz)
                {
                    text.push_str(&format!(
                        " · frac ({:.3}, {:.3}, {:.3})",
                        z0(f[0]),
                        z0(f[1]),
                        z0(f[2])
                    ));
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

impl Drop for Studio {
    fn drop(&mut self) {
        crate::canvas::forget_model_images(self.image_owner);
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
                &self.settings.mlip,
            )
            .map(Message::Studio3d),
        )
    }

    pub(super) fn studio3d_animation_subscription(&self) -> Subscription<Message> {
        if self
            .tab
            .studio3d
            .as_ref()
            .is_some_and(|studio| studio.mode_animating && studio.page == InspectorPage::Compute)
        {
            iced::time::every(std::time::Duration::from_millis(33))
                .with(self.tab.id)
                .map(|(tab, _)| Message::Studio3d(Action::ModeTick(tab, Instant::now())))
        } else {
            Subscription::none()
        }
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
                    let had_overlay_or_sel = studio.context_menu.is_some()
                        || studio.periodic_picker_open
                        || studio.bond_anchor.is_some()
                        || !studio.selection.is_empty();
                    studio.selection.clear();
                    studio.bond_anchor = None;
                    studio.periodic_picker_open = false;
                    studio.context_menu = None;
                    if had_overlay_or_sel {
                        studio.status = "Selection cleared".into();
                    } else if studio.tool != Tool::Select {
                        studio.tool = Tool::Select;
                        studio.status = "Rotate / Select tool".into();
                    }
                }
                Some(Task::none())
            }
            Message::Shortcut(super::shortcuts::Action::DeleteKey) | Message::Delete => {
                Some(self.studio3d_action(Action::DeleteSelected))
            }
            Message::SelectAll => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.selection = (0..studio.structure.atoms.len()).collect();
                    studio.context_menu = None;
                    studio.sync_selection_inputs();
                    studio.status = format!(
                        "Selected {}",
                        plural(studio.selection.len(), "atom", "atoms")
                    );
                }
                Some(Task::none())
            }
            Message::Fit => Some(self.studio3d_action(Action::FitCamera)),
            Message::ContextKey(k) if k.eq_ignore_ascii_case("v") => {
                Some(self.studio3d_action(Action::SetTool(Tool::Select)))
            }
            Message::ContextKey(k) if k.eq_ignore_ascii_case("s") => {
                Some(self.studio3d_action(Action::SetTool(Tool::BoxSelect)))
            }
            Message::ContextKey(k) if k.eq_ignore_ascii_case("l") => {
                Some(self.studio3d_action(Action::SetTool(Tool::Lasso)))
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
            | Message::Assistant(super::assistant::Action::Open)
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
                if let Some(studio) = &mut self.tab.studio3d {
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
            Action::CopySelectedXyz => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.context_menu = None;
                    let indices: Vec<usize> = if studio.selection.is_empty() {
                        (0..studio.structure.atoms.len()).collect()
                    } else {
                        studio.selection.clone()
                    };
                    if indices.is_empty() {
                        studio.status = "No atoms to copy".into();
                        return Task::none();
                    }
                    let mut xyz = format!("{}\n{}\n", indices.len(), studio.structure.name);
                    for &idx in &indices {
                        if let Some(a) = studio.structure.atoms.get(idx) {
                            xyz.push_str(&format!(
                                "{:<2} {:>12.6} {:>12.6} {:>12.6}\n",
                                a.element, a.xyz[0], a.xyz[1], a.xyz[2]
                            ));
                        }
                    }
                    studio.status =
                        format!("Copied {} as XYZ", plural(indices.len(), "atom", "atoms"));
                    return iced::clipboard::write(xyz);
                }
                Task::none()
            }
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
            Action::RunCompute => self.run_studio3d_compute(false, None),
            #[cfg(not(target_arch = "wasm32"))]
            Action::RunScan(index) => self.run_studio3d_compute(false, Some(index)),
            #[cfg(not(target_arch = "wasm32"))]
            Action::DownloadMlip(id) => {
                self.mlip_settings_action(super::mlip::Action::Download(id))
            }
            Action::ModeTick(tab, now) => {
                if self.tab.id == tab
                    && let Some(studio) = &mut self.tab.studio3d
                    && studio.mode_animating
                {
                    let previous = studio.mode_last_tick.replace(now);
                    if let Some(previous) = previous {
                        let elapsed = now
                            .saturating_duration_since(previous)
                            .as_secs_f64()
                            .min(0.1);
                        studio.mode_phase = (studio.mode_phase + elapsed * std::f64::consts::TAU)
                            .rem_euclid(std::f64::consts::TAU);
                        studio.bump_compute_rev();
                    }
                }
                Task::none()
            }
            Action::RunLocalPreview => self.run_studio3d_compute(true, None),
            Action::QuickCleanGeometry => self.run_studio3d_clean(None, false),
            Action::RelaxNow => {
                let constraint = self
                    .tab
                    .studio3d
                    .as_ref()
                    .and_then(|s| s.current_selection_constraint());
                self.run_studio3d_clean(constraint, false)
            }
            Action::CancelClean => {
                if let Some(studio) = &mut self.tab.studio3d
                    && studio.clean_running
                {
                    studio.cancel_clean_if_running();
                    studio.status = "Clean canceled".into();
                }
                Task::none()
            }
            Action::CleanFinished(tab_id, job_id, source_geom_id, is_post_edit_relax, result) => {
                let mut state_changed = false;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id)
                    && studio.clean_job_id == job_id
                {
                    studio.clean_running = false;
                    studio.clean_cancel = None;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        studio.clean_xtb_cancel = None;
                    }
                    if studio.geometry_state_id != source_geom_id {
                        return Task::none();
                    }
                    match result {
                        Ok(outcome) => {
                            if outcome.coords.len() == studio.structure.atoms.len() {
                                if !is_post_edit_relax {
                                    studio.push_undo();
                                }
                                for (atom, &xyz) in
                                    studio.structure.atoms.iter_mut().zip(outcome.coords.iter())
                                {
                                    if !atom.frozen {
                                        atom.xyz = xyz;
                                    }
                                }
                                if is_post_edit_relax {
                                    studio.allocate_state_id(true);
                                    studio.compute_result = None;
                                    studio.reset_mode_animation();
                                    studio.bump_compute_rev();
                                    studio.pre_apply_structure = None;
                                    studio.compute_source_state_id = None;
                                }
                                studio.sync_selection_inputs();
                                let verb = if is_post_edit_relax
                                    || outcome.internal_constraint_count > 0
                                {
                                    "Relaxed"
                                } else {
                                    "Cleaned"
                                };
                                let mut details = format!(
                                    "{verb} · {} (ΔE {:+.2} eV)",
                                    outcome.engine_label, outcome.delta_e_ev
                                );
                                if outcome.internal_constraint_count > 0 {
                                    details.push_str(&format!(
                                        " · {} internal coordinates held by Wilson-B / SHAKE",
                                        outcome.internal_constraint_count
                                    ));
                                }
                                if outcome.held_frozen > 0 {
                                    details.push_str(&format!(" · {} frozen", outcome.held_frozen));
                                }
                                if let Some(note) = outcome.fallback_note {
                                    details.push_str(&format!(" [{note}]"));
                                }
                                studio.status = details;
                                state_changed = true;
                            }
                        }
                        Err(err) => {
                            if err != "Canceled" {
                                studio.status = err;
                            }
                        }
                    }
                }
                if state_changed {
                    self.in_tab(tab_id, |app| {
                        app.tab.revision = app.tab.revision.wrapping_add(1);
                        app.tab.forget_unsaved();
                    });
                }
                Task::none()
            }
            Action::ApplyBondLength
            | Action::ApplyBondAngle
            | Action::ApplyDihedral
            | Action::EndSliderDrag => {
                let mut state_changed = false;
                let mut now_clean = false;
                let mut trigger_relax: Option<InternalConstraint> = None;
                if let Some(studio) = &mut self.tab.studio3d {
                    let before_state = studio.state_id;
                    let slider_constraint = if matches!(action, Action::EndSliderDrag) {
                        studio.pending_slider_constraint.take()
                    } else {
                        None
                    };
                    let apply_constraint = match &action {
                        Action::ApplyBondLength => match *studio.selection.as_slice() {
                            [a, b] => Some(InternalConstraint::Bond { a, b }),
                            _ => None,
                        },
                        Action::ApplyBondAngle => match *studio.selection.as_slice() {
                            [a, b, c] => Some(InternalConstraint::Angle { a, b, c }),
                            _ => None,
                        },
                        Action::ApplyDihedral => match *studio.selection.as_slice() {
                            [a, b, c, d] => Some(InternalConstraint::Dihedral { a, b, c, d }),
                            _ => None,
                        },
                        _ => None,
                    };
                    handle_studio_local_action(studio, action);
                    state_changed = studio.state_id != before_state;
                    now_clean = !studio.is_dirty();
                    if studio.relax_after_edit {
                        if let Some(c) = slider_constraint {
                            trigger_relax = Some(c);
                        } else if state_changed && let Some(c) = apply_constraint {
                            trigger_relax = Some(c);
                        }
                    }
                }
                if state_changed {
                    self.tab.revision = self.tab.revision.wrapping_add(1);
                    if now_clean {
                        self.clear_recovery();
                    }
                }
                self.tab.forget_unsaved();
                if let Some(constraint) = trigger_relax {
                    return self.run_studio3d_clean(Some(constraint), true);
                }
                Task::none()
            }
            Action::CancelCompute => {
                if let Some(studio) = &mut self.tab.studio3d
                    && studio.compute_running
                {
                    let was_worker = studio.compute_is_worker;
                    let label = if studio.compute_is_scan {
                        "Relaxed scan canceled"
                    } else if was_worker {
                        "Worker run canceled"
                    } else if studio.compute.task == ComputeTask::Frequencies {
                        "Frequency calculation canceled"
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
                    studio.compute_is_scan = false;
                    studio.compute_is_worker = false;
                    studio.compute_cancel = None;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        studio.compute_xtb_cancel = None;
                    }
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
                            let final_crit =
                                res.current_frame().and_then(|f| res.frame_criterion(f));
                            let crit_lbl = if res.fmax_is_component {
                                "max |Fα|"
                            } else {
                                "Fmax"
                            };
                            if is_worker {
                                studio.compute.worker_status = "Completed via JSONL worker".into();
                            }
                            studio.status = if res.task == ComputeTask::Frequencies {
                                format!("Frequency analysis complete · {} modes", res.modes.len())
                            } else if res.task == ComputeTask::MolecularDynamics {
                                match res.final_frame().and_then(|f| f.time_fs) {
                                    Some(t) => {
                                        format!("MD complete · {final_idx} steps ({t:.1} fs)")
                                    }
                                    None => format!("MD complete · {final_idx} steps"),
                                }
                            } else if res.task == ComputeTask::SinglePoint {
                                match final_crit {
                                    Some(fm) => {
                                        format!("Single point complete ({crit_lbl} {fm:.3} eV/Å)")
                                    }
                                    None => "Single point complete".into(),
                                }
                            } else if res
                                .frames
                                .first()
                                .is_some_and(|frame| frame.scan_value.is_some())
                            {
                                let count = res.frames.len();
                                if res.converged {
                                    format!("Relaxed scan complete · {count} points")
                                } else {
                                    format!(
                                        "Relaxed scan complete · {count} points (some did not converge)"
                                    )
                                }
                            } else {
                                match (res.converged, final_crit) {
                                    (true, Some(fm)) => {
                                        if let Some(sm) =
                                            res.final_frame().and_then(|f| f.stress_max_gpa)
                                        {
                                            format!(
                                                "Converged in {final_idx} steps (Fmax {fm:.3} · σmax {sm:.2} GPa)"
                                            )
                                        } else {
                                            format!(
                                                "Converged in {final_idx} steps ({crit_lbl} {fm:.3} eV/Å)"
                                            )
                                        }
                                    }
                                    (true, None) => format!("Converged in {final_idx} steps"),
                                    (false, Some(fm)) => {
                                        format!(
                                            "Stopped at step {final_idx} ({crit_lbl} {fm:.3} eV/Å)"
                                        )
                                    }
                                    (false, None) => format!("Stopped at step {final_idx}"),
                                }
                            };
                            studio.reset_mode_animation();
                            studio.compute_source_state_id = Some(source_geom_id);
                            studio.compute_result = Some(res);
                            studio.bump_compute_rev();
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
                    let mut new_title = None;
                    let mut now_clean = false;
                    if let Some(studio) = &mut self.tab.studio3d {
                        handle_studio_local_action(studio, Action::LoadPreset(preset));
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
                if let Some(studio) = &mut self.tab.studio3d {
                    handle_studio_local_action(studio, Action::SelectPage(page));
                }
                iced::widget::operation::snap_to(
                    INSPECTOR_SCROLL_ID,
                    iced::widget::operation::RelativeOffset::START,
                )
            }
            other => {
                let mut state_changed = false;
                let mut now_clean = false;
                if let Some(studio) = &mut self.tab.studio3d {
                    let before_state = studio.state_id;
                    handle_studio_local_action(studio, other);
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
        let active_preset = None;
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
                repeat = m.map_or([1, 1, 1], |x| x.repeat.map(|r| r.clamp(1, 4)));
                let source_atom_ids = m.map(|x| x.frame_sources()).unwrap_or_default();
                origin = Some(Origin {
                    tab: self.tab.id,
                    file_epoch: self.tab.file_epoch,
                    model: Some(idx),
                    source_atom_ids,
                    model_frame_order: (0..s.atoms.len()).collect(),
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
                    model_frame_order: (0..s.atoms.len()).collect(),
                    original_atom_count: s.atoms.len(),
                    original_elements: s.atoms.iter().map(|a| a.element.clone()).collect(),
                    _original_bonds: s.bonds.clone(),
                });
                s
            } else {
                Structure::empty()
            }
        } else {
            Structure::empty()
        };

        let studio = Studio::new(origin, structure, active_preset, rotation, repeat);
        self.add_tab();
        self.tab.untitled_name = Some(studio.title_name().to_owned());
        self.tab.studio3d = Some(Box::new(studio));
    }

    /// Send the active 3D tab's structure back into its linked 2D tab or an open 2D tab,
    /// leaving the 3D tab open.
    fn send_studio3d_to_2d(&mut self) {
        let studio_tab_id = self.tab.id;
        let Some(studio) = self.tab.studio3d.as_ref() else {
            return;
        };
        if studio.structure.atoms.is_empty() {
            return;
        }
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
            let frame_order = origin.as_ref().map(|o| o.model_frame_order.as_slice());
            let positions: Vec<[f64; 3]> = if let Some(order) = frame_order
                && order.len() == structure.atoms.len()
            {
                order
                    .iter()
                    .filter_map(|&si| structure.atoms.get(si).map(|a| a.xyz))
                    .collect()
            } else {
                structure.atoms.iter().map(|a| a.xyz).collect()
            };
            // Both orbital figures and sampled fields belong to the original
            // molecular geometry. Keep them on camera and style edits.
            if structure.cell.is_some()
                || model
                    .frame_positions()
                    .iter()
                    .copied()
                    .ne(positions.iter().map(|p| p.map(|x| x as f32)))
            {
                model.panels.clear();
                model.surface = None;
                model.volume = None;
            }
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
                model.repeat = repeat.map(|r| r.clamp(1, 4));
                model.copy_opacity = copy_opacity;
                model.display = Display::ThreeD;
            } else {
                model.cell = None;
                model.repeat = [1, 1, 1];
            }
            // Reconcile bond additions, order edits, and deletions within the linked source atoms
            // using the recorded `model_frame_order` so interleaved hydrogens never scramble IDs.
            let sources = model.frame_sources();
            if sources.len() == structure.atoms.len() {
                let mut studio_to_doc: Vec<Option<u64>> = vec![None; structure.atoms.len()];
                if let Some(order) = frame_order
                    && order.len() == structure.atoms.len()
                {
                    for (frame_idx, &studio_idx) in order.iter().enumerate() {
                        if let Some(slot) = studio_to_doc.get_mut(studio_idx) {
                            *slot = sources.get(frame_idx).copied().flatten();
                        }
                    }
                } else {
                    studio_to_doc.clone_from(&sources);
                }
                let linked_ids: std::collections::HashSet<u64> =
                    sources.iter().flatten().copied().collect();
                let mut desired_bonds: std::collections::HashSet<(u64, u64)> =
                    std::collections::HashSet::new();
                for bond in &structure.bonds {
                    if let (Some(&Some(id_a)), Some(&Some(id_b))) =
                        (studio_to_doc.get(bond.a), studio_to_doc.get(bond.b))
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
                // Reconcile implicit-hydrogen parent assignments when a model H was reparented in 3D.
                // Generated models store local geometry indices in `atoms[slot].id` and `hydrogens[h].parent`,
                // while ungenerated models store drawing IDs in both; reading `model.atoms[slot].id`
                // produces the exact valid parent identifier in both representations.
                if let Some(model) = self.tab.doc.models.get_mut(model_idx) {
                    let heavy_count = model.atoms.len();
                    let mut studio_to_atom_id: Vec<Option<u64>> = vec![None; structure.atoms.len()];
                    for frame_idx in 0..sources.len() {
                        let studio_idx = frame_order
                            .and_then(|o| o.get(frame_idx).copied())
                            .unwrap_or(frame_idx);
                        let slot_idx = model
                            .frame_atom_order
                            .get(frame_idx)
                            .copied()
                            .unwrap_or(frame_idx);
                        if let (Some(atom), Some(target)) = (
                            model.atoms.get(slot_idx),
                            studio_to_atom_id.get_mut(studio_idx),
                        ) {
                            *target = Some(atom.id);
                        }
                    }
                    for frame_idx in 0..sources.len() {
                        if sources.get(frame_idx).copied().flatten().is_some() {
                            continue;
                        }
                        let studio_idx = frame_order
                            .and_then(|o| o.get(frame_idx).copied())
                            .unwrap_or(frame_idx);
                        let slot_idx = model
                            .frame_atom_order
                            .get(frame_idx)
                            .copied()
                            .unwrap_or(frame_idx);
                        let Some(h_idx) = slot_idx.checked_sub(heavy_count) else {
                            continue;
                        };
                        let new_parent = structure.bonds.iter().find_map(|b| {
                            let other = if b.a == studio_idx {
                                Some(b.b)
                            } else if b.b == studio_idx {
                                Some(b.a)
                            } else {
                                None
                            }?;
                            studio_to_atom_id.get(other).copied().flatten()
                        });
                        if let (Some(parent_id), Some(h_slot)) =
                            (new_parent, model.hydrogens.get_mut(h_idx))
                        {
                            h_slot.parent = parent_id;
                        }
                    }
                }
            }
            models3d::require_version(&mut self.tab.doc);
            self.error = false;
            self.commit_model(before, false);
            if !self.error {
                self.status = format!(
                    "Updated linked 3D model ({})",
                    plural(structure.atoms.len(), "atom", "atoms")
                );
            }
            return;
        }

        // Insert into 2D tab:
        // - Molecules arrive as crisp, directly editable 2D skeletal structures (heavy atoms + Kekulé bonds)
        //   with their full 3D conformer and explicit hydrogens attached in `Model3d`.
        // - Periodic crystals arrive as rotatable 3D models with unit cell + supercell repeats preserved.
        let was_empty_unnamed = self.tab.doc.atoms.is_empty()
            && self.tab.path.is_none()
            && self.tab.untitled_name.is_none();
        let center = structure.center_of_mass();
        let insert_origin = self.tab.camera.center;
        let is_periodic = structure.cell.is_some();
        let scale_2d = 32.0_f32;
        let mut placed = Vec::with_capacity(structure.atoms.len());
        let mut hydrogens: Vec<Hydrogen> = Vec::new();
        let mut placed_studio_indices: Vec<usize> = Vec::with_capacity(structure.atoms.len());
        let mut hydrogen_studio_indices: Vec<usize> = Vec::new();
        let mut h_recorded = vec![false; structure.atoms.len()];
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
            placed_studio_indices.push(i);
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
                && h_recorded.get(bond.b).copied() == Some(false)
                && let Some(h_atom) = structure.atoms.get(bond.b)
            {
                if let Some(flag) = h_recorded.get_mut(bond.b) {
                    *flag = true;
                }
                hydrogens.push(Hydrogen {
                    parent,
                    xyz: h_atom.xyz.map(|v| v as f32),
                });
                hydrogen_studio_indices.push(bond.b);
            } else if let (None, Some(parent)) = (id_a, id_b)
                && h_recorded.get(bond.a).copied() == Some(false)
                && let Some(h_atom) = structure.atoms.get(bond.a)
            {
                if let Some(flag) = h_recorded.get_mut(bond.a) {
                    *flag = true;
                }
                hydrogens.push(Hydrogen {
                    parent,
                    xyz: h_atom.xyz.map(|v| v as f32),
                });
                hydrogen_studio_indices.push(bond.a);
            }
        }
        let mut model_frame_order = placed_studio_indices;
        model_frame_order.extend(hydrogen_studio_indices);
        let skeletal_count = placed.len();
        let implicit_h_count = hydrogens.len();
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
            model.repeat = repeat.map(|r| r.clamp(1, 4));
            model.copy_opacity = copy_opacity;
        }
        let source_atom_ids = model.frame_sources();
        let inserted_model_idx = self.tab.doc.models.len();
        self.tab.doc.models.push(model);
        models3d::require_version(&mut self.tab.doc);
        self.set_selection(new_ids);
        self.error = false;
        self.commit_model(before, false);
        if self.error {
            return;
        }
        if was_empty_unnamed && !structure.name.trim().is_empty() {
            self.tab.untitled_name = Some(structure.name.clone());
        }

        // Link the originating 3D Studio tab to this newly inserted 2D model so subsequent
        // "Send to 2D" actions update it in place instead of appending duplicates.
        let dest_tab_id = self.tab.id;
        let dest_epoch = self.tab.file_epoch;
        if let Some(src_studio) = self.studio3d_for_tab_mut(studio_tab_id) {
            for (atom, doc_id) in src_studio
                .structure
                .atoms
                .iter_mut()
                .zip(idx_to_doc_id.iter())
            {
                atom.source = *doc_id;
            }
            src_studio.origin = Some(Origin {
                tab: dest_tab_id,
                file_epoch: dest_epoch,
                model: Some(inserted_model_idx),
                source_atom_ids,
                model_frame_order,
                original_atom_count: structure.atoms.len(),
                original_elements: structure.atoms.iter().map(|a| a.element.clone()).collect(),
                _original_bonds: structure.bonds.clone(),
            });
        }

        self.status = if implicit_h_count > 0 {
            format!(
                "Sent {} ({skeletal_count} skeletal · {implicit_h_count} implicit H) to 2D",
                structure.name
            )
        } else {
            format!(
                "Sent {} ({}) to 2D",
                structure.name,
                plural(structure.atoms.len(), "atom", "atoms")
            )
        };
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
            if name.ends_with(".xyz") || name.ends_with(".extxyz") {
                match Structure::parse_multiframe_xyz(&name, &text) {
                    Ok(Some((s, frames))) => {
                        let frame_count = frames.len();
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
                        studio.compute.sync_for_structure(&studio.structure);
                        studio.compute_result = Some(ComputeResult {
                            executed_backend: format!("Imported trajectory ({name})"),
                            target_engine: name.clone(),
                            task: ComputeTask::MolecularDynamics,
                            fmax_target: 0.05,
                            smax_target_gpa: None,
                            fmax_is_component: false,
                            converged: true,
                            frames,
                            active_frame: 0,
                            applied_frame: None,
                            modes: Vec::new(),
                            zpe_ev: None,
                            enthalpy_correction_ev: None,
                            gibbs_correction_ev: None,
                        });
                        studio.compute_source_state_id = Some(studio.geometry_state_id);
                        studio.bump_compute_rev();
                        studio.page = InspectorPage::Compute;
                        studio.camera = Camera3d::for_structure(&studio.structure);
                        studio
                            .camera
                            .fit(&studio.structure, studio.repeat, studio.viewport_size);
                        studio.status = format!("Imported {frame_count} trajectory frames");
                        app.tab.untitled_name = Some(name);
                        app.tab.revision = app.tab.revision.wrapping_add(1);
                        app.tab.forget_unsaved();
                        return;
                    }
                    Err(err) => {
                        studio.status = err;
                        return;
                    }
                    Ok(None) => {}
                }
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
                        studio.compute.sync_for_structure(&studio.structure);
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

    #[cfg(not(target_arch = "wasm32"))]
    fn studio3d_job_settings(&self, mut config: ComputeConfig) -> ComputeConfig {
        config.low_memory = self.appearance.mlip.low_memory;
        config.threads = self.xtb.settings.threads();
        config
    }

    fn run_studio3d_compute(
        &mut self,
        force_local: bool,
        #[cfg_attr(target_arch = "wasm32", allow(unused_variables))] scan_index: Option<usize>,
    ) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if let Err(err) = studio.structure.validate_elements() {
            studio.status = err;
            return Task::none();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let scan = if let Some(index) = scan_index {
            let Some(scan) = studio
                .structure
                .constraints
                .get(index)
                .filter(|c| c.scan.is_some())
            else {
                studio.status = "Select an active scan constraint.".into();
                return Task::none();
            };
            Some(scan.clone())
        } else {
            None
        };
        #[cfg(not(target_arch = "wasm32"))]
        let is_scan = scan.is_some();
        #[cfg(target_arch = "wasm32")]
        let is_scan = false;
        let has_frozen_internal = studio
            .structure
            .constraints
            .iter()
            .any(|c| c.scan.is_none());
        if !is_scan
            && has_frozen_internal
            && !matches!(
                studio.compute.task,
                ComputeTask::GeometryOpt | ComputeTask::SinglePoint
            )
        {
            studio.status = "Frozen coordinates run in Opt or Scans".into();
            return Task::none();
        }
        if !is_scan
            && let Some(reason) = studio
                .compute
                .unavailability_reason(studio.structure.cell.is_some(), force_local)
        {
            studio.status = reason.into();
            return Task::none();
        }
        studio.pre_apply_structure = None;
        studio.active_slider = None;
        let source_geom_id = studio.geometry_state_id;

        let is_periodic = studio.structure.cell.is_some();
        let use_native =
            !is_scan && !force_local && studio.compute.native_engine_ready(is_periodic);
        let use_worker =
            !is_scan && !force_local && !use_native && studio.compute.worker_is_available();
        let tab_id = self.tab.id;
        studio.cancel_compute_if_running("Replaced by newer run");
        studio.compute_job_id = studio.compute_job_id.wrapping_add(1);
        let job_id = studio.compute_job_id;
        let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        studio.compute_cancel = Some(cancel_flag.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let xtb_cancel = reshiki_xtb_worker::client::Cancel::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            studio.compute_xtb_cancel = Some(xtb_cancel.clone());
        }
        studio.compute_running = true;
        studio.compute_is_scan = is_scan;
        studio.compute_is_worker = use_worker;
        studio.compute_source_state_id = Some(source_geom_id);
        studio.mode_animating = false;
        studio.mode_last_tick = None;
        if is_scan {
            studio.page = InspectorPage::Compute;
            studio.status = "Running relaxed scan…".into();
        } else if use_native {
            studio.status = format!(
                "Running native {}…",
                studio.compute.target_engine_label(&studio.structure)
            );
        } else if use_worker {
            studio.compute.worker_status = "Running MLIP worker…".into();
            studio.status = format!(
                "Running {} in background…",
                studio.compute.target_engine_label(&studio.structure)
            );
        } else {
            studio.status = format!("Running local preview ({})…", studio.compute.task.label());
        }
        let structure = studio.structure.clone();
        let config = studio.compute.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let config = self.studio3d_job_settings(config);

        #[cfg(not(target_arch = "wasm32"))]
        let future = async move {
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let has_frozen_internal = structure.constraints.iter().any(|c| c.scan.is_none());
                let res = if let Some(scan) = scan {
                    compute::run_relaxed_scan_cancellable(
                        &structure,
                        &scan,
                        &config,
                        &xtb_cancel,
                        &cancel_flag,
                    )
                } else if use_native
                    && config.task == ComputeTask::GeometryOpt
                    && has_frozen_internal
                {
                    compute::run_constrained_opt_cancellable(
                        &structure,
                        &config,
                        &xtb_cancel,
                        &cancel_flag,
                    )
                } else if use_native {
                    match config.family {
                        BackendFamily::ForceField => {
                            compute::run_native_forcefield(&structure, &config)
                        }
                        BackendFamily::Mlip | BackendFamily::Xtb => {
                            compute::run_native_xtb_or_mlip(&structure, &config, &xtb_cancel)
                        }
                    }
                } else if use_worker {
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
        };

        #[cfg(target_arch = "wasm32")]
        let future = async move {
            if use_native && config.family == BackendFamily::ForceField {
                compute::run_native_forcefield(&structure, &config)
            } else {
                compute::run_local_calculation_async(&structure, &config, Some(&cancel_flag)).await
            }
        };

        Task::perform(future, move |res| {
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
        })
    }

    fn run_studio3d_clean(
        &mut self,
        constraint: Option<InternalConstraint>,
        is_post_edit_relax: bool,
    ) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if studio.structure.atoms.is_empty() {
            studio.status = "Nothing to clean".into();
            return Task::none();
        }
        if let Err(err) = studio.structure.validate_elements() {
            studio.status = err;
            return Task::none();
        }
        let source_geom_id = studio.geometry_state_id;
        let tab_id = self.tab.id;
        studio.cancel_clean_if_running();
        studio.clean_job_id = studio.clean_job_id.wrapping_add(1);
        let job_id = studio.clean_job_id;
        let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        studio.clean_cancel = Some(cancel_flag.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let xtb_cancel = reshiki_xtb_worker::client::Cancel::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            studio.clean_xtb_cancel = Some(xtb_cancel.clone());
        }
        studio.clean_running = true;
        studio.status = if let Some(c) = constraint {
            format!("Relaxing around edited {}…", c.label())
        } else if studio.structure.cell.is_some() {
            "Cleaning periodic structure (MLIP)…".into()
        } else {
            "Cleaning geometry (MLIP)…".into()
        };

        let structure = studio.structure.clone();
        let config = studio.compute.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let config = self.studio3d_job_settings(config);

        #[cfg(not(target_arch = "wasm32"))]
        let future = async move {
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let res = if let Some(c) = constraint {
                    compute::run_relax_after_edit_cancellable(
                        &structure,
                        c,
                        &config,
                        &xtb_cancel,
                        &cancel_flag,
                    )
                } else {
                    compute::run_clean_cascade_cancellable(
                        &structure,
                        &config,
                        40,
                        3.5,
                        &xtb_cancel,
                        &cancel_flag,
                    )
                };
                let _ = tx.send(res);
            });
            rx.await
                .unwrap_or_else(|_| Err("Clean thread terminated".into()))
        };

        #[cfg(target_arch = "wasm32")]
        let future = async move {
            if let Some(c) = constraint {
                compute::run_relax_after_edit_wasm(&structure, c, &config)
            } else {
                compute::run_clean_cascade_wasm(&structure, &config, 40, 3.5)
            }
        };

        Task::perform(future, move |res| {
            Message::Tab(
                tab_id,
                Box::new(Message::Studio3d(Action::CleanFinished(
                    tab_id,
                    job_id,
                    source_geom_id,
                    is_post_edit_relax,
                    res,
                ))),
            )
        })
    }
}

fn handle_studio_local_action(studio: &mut Studio, action: Action) {
    if !matches!(action, Action::Viewport(_)) {
        studio.context_menu = None;
    }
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
                studio.status = "Undone".into();
            }
        }
        Action::Redo => {
            if let Some(next) = studio.redo_stack.pop() {
                studio.undo_stack.push(studio.snapshot());
                studio.restore_snapshot(next);
                studio.selection.clear();
                studio.sync_cell_inputs();
                studio.status = "Redone".into();
            }
        }
        Action::SelectPage(page) => {
            if page != InspectorPage::Compute {
                studio.mode_animating = false;
                studio.mode_last_tick = None;
            }
            studio.page = page;
            studio.status = format!("{} · {}", studio.structure.name, page.label());
        }
        Action::SetTool(tool) => {
            studio.tool = tool;
            studio.bond_anchor = None;
            if tool == Tool::Fragment {
                studio.build_palette = BuildPalette::FunctionalGroup;
            } else if tool == Tool::Atom {
                studio.build_palette = BuildPalette::Element;
            }
            studio.status = tool.hint().into();
        }
        Action::SetActiveElement(el) => {
            studio.active_element = el.clone();
            studio.active_geometry = ElementGeometry::default_for(&el);
            studio.build_palette = BuildPalette::Element;
            studio.tool = Tool::Atom;
            studio.status = format!(
                "Element fragment: {} ({})",
                studio.active_geometry.fragment_preview(&el, false),
                studio.active_geometry.short_label()
            );
        }
        Action::SetElementGeometry(geom) => {
            studio.active_geometry = geom;
            studio.build_palette = BuildPalette::Element;
            studio.tool = Tool::Atom;
            studio.status = format!(
                "Element fragment: {} ({})",
                geom.fragment_preview(&studio.active_element, false),
                geom.short_label()
            );
        }
        Action::TogglePeriodicPicker => {
            studio.periodic_picker_open = !studio.periodic_picker_open;
        }
        Action::PickPeriodicElement(el) => {
            studio.active_element = el.clone();
            studio.active_geometry = ElementGeometry::default_for(&el);
            studio.build_palette = BuildPalette::Element;
            studio.tool = Tool::Atom;
            studio.periodic_picker_open = false;
            studio.status = format!(
                "Element fragment: {} ({})",
                studio.active_geometry.fragment_preview(&el, false),
                studio.active_geometry.short_label()
            );
        }
        Action::SetBuildPalette(palette) => {
            studio.build_palette = palette;
            match palette {
                BuildPalette::Element => {
                    studio.tool = Tool::Atom;
                    studio.status = format!(
                        "Element fragment: {} ({})",
                        studio
                            .active_geometry
                            .fragment_preview(&studio.active_element, false),
                        studio.active_geometry.short_label()
                    );
                }
                BuildPalette::FunctionalGroup => {
                    studio.tool = Tool::Fragment;
                    studio.status = format!(
                        "Group {}: click H, atom, or space",
                        studio.active_fragment.full_label()
                    );
                }
            }
        }
        Action::SelectFragmentCategory(cat) => {
            studio.fragment_category = cat;
            studio.build_palette = BuildPalette::FunctionalGroup;
            if studio.active_fragment.category() != cat
                && let Some(&first) = FragmentKind::for_category(cat).first()
            {
                studio.active_fragment = first;
            }
            studio.tool = Tool::Fragment;
        }
        Action::SelectFragmentKind(kind) => {
            studio.active_fragment = kind;
            studio.fragment_category = kind.category();
            studio.build_palette = BuildPalette::FunctionalGroup;
            studio.tool = Tool::Fragment;
            studio.status = format!("Group {}: click H, atom, or space", kind.full_label());
        }
        Action::AttachActiveFragmentToSelected => {
            if let Some(&anchor) = studio.selection.first() {
                if !studio.structure.can_attach_fragment_to(anchor) {
                    studio.status = "Selected atom has no open valence".into();
                } else {
                    let kind = studio.active_fragment;
                    studio.push_undo();
                    let new_idx = studio.structure.attach_fragment(Some(anchor), kind);
                    studio.selection = vec![new_idx];
                    studio.sync_selection_inputs();
                    studio.status = format!("Attached {} fragment", kind.label());
                }
            }
        }
        Action::QuickCleanGeometry
        | Action::CancelClean
        | Action::CleanFinished(..)
        | Action::RelaxNow => {}
        Action::ToggleRelaxAfterEdit => {
            studio.relax_after_edit = !studio.relax_after_edit;
            studio.status = if studio.relax_after_edit {
                "Relax after edit enabled (MLIP-first)".into()
            } else {
                "Relax after edit disabled".into()
            };
        }
        Action::SmartSelect(kind) => match studio.structure.smart_select(&studio.selection, kind) {
            Ok((next, msg)) => {
                studio.selection = next;
                studio.sync_selection_inputs();
                studio.status = msg;
            }
            Err(err) => {
                studio.status = err;
            }
        },
        Action::ReverseSelection => {
            if studio.selection.len() >= 2 {
                studio.selection.reverse();
                studio.sync_selection_inputs();
                studio.status = "Reversed selection order".into();
            }
        }
        Action::DuplicateSelected => {
            if !studio.selection.is_empty() {
                let shift = studio.camera.unrotate_vec([1.8, 0.4, 0.0]);
                let sel = studio.selection.clone();
                let mut next = studio.structure.clone();
                let created = next.duplicate_atoms(&sel, shift);
                if !created.is_empty() {
                    studio.push_undo();
                    studio.structure = next;
                    let n = created.len();
                    studio.selection = created;
                    studio.sync_selection_inputs();
                    studio.status = format!("Duplicated {}", plural(n, "atom", "atoms"));
                }
            }
        }
        Action::RotateSelected(axis, deg) => {
            if !studio.selection.is_empty() {
                studio.push_undo();
                let sel = studio.selection.clone();
                studio.structure.rotate_atoms(&sel, axis, deg);
                studio.sync_selection_inputs();
                studio.status = format!("Rotated selection by {deg:+.0}°");
            }
        }
        Action::InvertStereocenter => {
            if studio.selection.len() == 1
                && let Some(&idx) = studio.selection.first()
            {
                let mut next = studio.structure.clone();
                match next.invert_stereocenter(idx) {
                    Ok(()) => {
                        studio.push_undo();
                        studio.structure = next;
                        studio.sync_selection_inputs();
                        studio.status = format!("Inverted stereocenter #{}", idx + 1);
                    }
                    Err(err) => {
                        studio.status = err;
                    }
                }
            }
        }
        Action::SymmetrizeStructure => {
            if studio.structure.cell.is_none() && studio.structure.atoms.len() > 1 {
                studio.push_undo();
                let pg = studio.structure.symmetrize(0.18);
                studio.sync_selection_inputs();
                studio.status = format!("Symmetrized geometry ({pg})");
            }
        }
        Action::SetAtomCharge(q) => {
            if studio.selection.len() == 1
                && let Some(&idx) = studio.selection.first()
                && studio
                    .structure
                    .atoms
                    .get(idx)
                    .is_some_and(|a| a.charge != q)
            {
                studio.push_undo();
                if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                    atom.charge = q.clamp(-4, 4);
                }
                studio.input.sync_from_structure(&studio.structure);
                studio.status = format!("Set atom #{} charge to {q:+}", idx + 1);
            }
        }
        Action::SetAtomMagmomInput(v) => studio.atom_magmom_input = v,
        Action::SetAtomIsotopeInput(v) => studio.atom_isotope_input = v,
        Action::ApplyAtomProperties => {
            if studio.selection.len() == 1
                && let Some(&idx) = studio.selection.first()
            {
                let mag = studio
                    .atom_magmom_input
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(-10.0, 10.0));
                let iso_trim = studio.atom_isotope_input.trim();
                let iso = if iso_trim.is_empty() {
                    Some(None)
                } else {
                    iso_trim
                        .parse::<u16>()
                        .ok()
                        .filter(|&m| (1..=300).contains(&m))
                        .map(Some)
                };
                if let (Some(mag), Some(iso)) = (mag, iso) {
                    studio.push_undo();
                    if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                        atom.magmom = mag;
                        atom.isotope = iso;
                    }
                    studio.status = format!("Updated spin/isotope on #{}", idx + 1);
                } else {
                    studio.status = "Enter finite spin (μB) and isotope mass".into();
                }
            }
        }
        Action::ToggleInternalFreeze => {
            if (2..=4).contains(&studio.selection.len()) {
                let sel = studio.selection.clone();
                studio.push_undo();
                let frozen = studio.structure.toggle_internal_freeze(&sel);
                studio.status = if frozen {
                    "Froze internal coordinate for QC export".into()
                } else {
                    "Unfroze internal coordinate".into()
                };
            }
        }
        Action::SetScanStepsInput(v) => studio.scan_steps_input = v,
        Action::SetScanStepSizeInput(v) => studio.scan_step_size_input = v,
        Action::AddInternalScan => {
            if (2..=4).contains(&studio.selection.len()) {
                let steps = studio
                    .scan_steps_input
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(10)
                    .clamp(1, 100);
                let default_step = match studio.selection.len() {
                    2 => 0.05,
                    3 => 5.0,
                    _ => 15.0,
                };
                let step_sz = studio
                    .scan_step_size_input
                    .trim()
                    .parse::<f64>()
                    .unwrap_or(default_step);
                let sel = studio.selection.clone();
                studio.push_undo();
                if studio.structure.set_internal_scan(&sel, steps, step_sz) {
                    studio.status = format!("Added {steps}-step 1D PES scan ({step_sz:+.3})");
                } else {
                    studio.rollback_last_undo();
                    studio.status = "Enter nonzero scan step size".into();
                }
            }
        }
        Action::RemoveInternalConstraint(idx) => {
            if idx < studio.structure.constraints.len() {
                studio.push_undo();
                studio.structure.constraints.remove(idx);
                studio.status = "Removed coordinate constraint".into();
            }
        }
        Action::SelectClashPair(a, b) => {
            if a < studio.structure.atoms.len() && b < studio.structure.atoms.len() {
                studio.selection = vec![a, b];
                studio.sync_selection_inputs();
                studio.status = format!("Selected clashing pair #{}–#{}", a + 1, b + 1);
            }
        }
        Action::SetRenderStyle(style) => {
            studio.render_style = style;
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
        Action::ToggleLook => {
            studio.look = match studio.look {
                Look::Flat => Look::Glossy,
                Look::Glossy => Look::Flat,
            };
            studio.status = match studio.look {
                Look::Flat => "3D look: Flat (CYLview / journal)".into(),
                Look::Glossy => "3D look: Glossy".into(),
            };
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
        Action::Viewport(ev) => handle_viewport_event(studio, ev),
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
        Action::SelectAllAtoms => {
            studio.selection = (0..studio.structure.atoms.len()).collect();
            studio.sync_selection_inputs();
            studio.status = format!(
                "Selected {}",
                plural(studio.selection.len(), "atom", "atoms")
            );
        }
        Action::CloseContextMenu => {
            studio.context_menu = None;
        }
        Action::ResetView => {
            studio.camera = Camera3d::for_structure(&studio.structure);
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
            studio.status = "Reset 3D view".into();
        }
        Action::ContextAddValence => {
            if let Some(&index) = studio.selection.first()
                && let Some(parent) = studio.structure.atoms.get(index).cloned()
            {
                let mut next = studio.structure.clone();
                match next.add_single_valence_h(index) {
                    Ok(h_idx) => {
                        studio.push_undo();
                        studio.structure = next;
                        studio.selection = vec![index];
                        studio.sync_selection_inputs();
                        studio.status = format!(
                            "Added H #{} to {} #{}",
                            h_idx + 1,
                            parent.element,
                            index + 1
                        );
                    }
                    Err(err) => {
                        studio.status = err;
                    }
                }
            }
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
                let mut next = studio.structure.clone();
                if next.set_bond_length_with_modes(
                    a,
                    b,
                    target,
                    studio.coord_end1_mode,
                    studio.coord_end2_mode,
                ) {
                    studio.push_undo();
                    studio.structure = next;
                    studio.sync_selection_inputs();
                    studio.status = format!("Set distance #{}–#{} to {target:.3} Å", a + 1, b + 1);
                } else if !(0.4..=12.0).contains(&target) {
                    studio.status = "Distance must be between 0.4 and 12.0 Å".into();
                } else {
                    studio.status = "Cannot move frozen atoms — unfreeze or hold that side".into();
                }
            }
        }
        Action::BondAngleInput(v) => studio.bond_angle_input = v,
        Action::ApplyBondAngle => {
            if studio.selection.len() == 3
                && let (Some(&a), Some(&b), Some(&c)) = (
                    studio.selection.first(),
                    studio.selection.get(1),
                    studio.selection.get(2),
                )
                && let Ok(target) = studio.bond_angle_input.trim().parse::<f64>()
            {
                let mut next = studio.structure.clone();
                if next.set_bond_angle_deg_with_modes(
                    a,
                    b,
                    c,
                    target,
                    studio.coord_end1_mode,
                    studio.coord_end2_mode,
                ) {
                    studio.push_undo();
                    studio.structure = next;
                    studio.sync_selection_inputs();
                    studio.status =
                        format!("Set angle #{}–#{}–#{} to {target:.1}°", a + 1, b + 1, c + 1);
                } else if !(15.0..=179.5).contains(&target) {
                    studio.status = "Angle must be between 15° and 179.5°".into();
                } else {
                    studio.status = "Cannot move frozen atoms — unfreeze or hold that side".into();
                }
            }
        }
        Action::DihedralInput(v) => studio.dihedral_input = v,
        Action::ApplyDihedral => {
            if studio.selection.len() == 4
                && let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                    studio.selection.first(),
                    studio.selection.get(1),
                    studio.selection.get(2),
                    studio.selection.get(3),
                )
                && let Ok(target) = studio.dihedral_input.trim().parse::<f64>()
            {
                let mut next = studio.structure.clone();
                if next.set_dihedral_deg_with_modes(
                    [a, b, c, d],
                    target,
                    studio.coord_end1_mode,
                    studio.coord_end2_mode,
                ) {
                    studio.push_undo();
                    studio.structure = next;
                    studio.sync_selection_inputs();
                    studio.status = format!("Set dihedral to {target:+.1}°");
                } else if !target.is_finite() {
                    studio.status = "Enter a valid dihedral angle (°)".into();
                } else {
                    studio.status = "Cannot move frozen atoms — unfreeze or hold that side".into();
                }
            }
        }
        Action::SetCoordEnd1Mode(mode) => {
            studio.coord_end1_mode = mode;
            if mode == CoordMoveMode::Fixed && studio.coord_end2_mode == CoordMoveMode::Fixed {
                studio.coord_end2_mode = CoordMoveMode::Group;
            }
        }
        Action::SetCoordEnd2Mode(mode) => {
            studio.coord_end2_mode = mode;
            if mode == CoordMoveMode::Fixed && studio.coord_end1_mode == CoordMoveMode::Fixed {
                studio.coord_end1_mode = CoordMoveMode::Group;
            }
        }
        Action::SlideBondLength(val) => {
            if studio.selection.len() == 2
                && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
            {
                let before = studio.structure.clone();
                if studio.structure.set_bond_length_with_modes(
                    a,
                    b,
                    f64::from(val),
                    studio.coord_end1_mode,
                    studio.coord_end2_mode,
                ) && studio.structure != before
                {
                    let updated = studio.structure.clone();
                    studio.structure = before;
                    studio.begin_or_continue_slider(SliderKind::BondLength, true);
                    studio.structure = updated;
                    studio.bond_length_input = format!("{val:.3}");
                    studio.pending_slider_constraint = Some(InternalConstraint::Bond { a, b });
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
                if studio.structure.set_bond_angle_deg_with_modes(
                    a,
                    b,
                    c,
                    f64::from(deg),
                    studio.coord_end1_mode,
                    studio.coord_end2_mode,
                ) && studio.structure != before
                {
                    let updated = studio.structure.clone();
                    studio.structure = before;
                    studio.begin_or_continue_slider(SliderKind::BondAngle, true);
                    studio.structure = updated;
                    studio.bond_angle_input = format!("{deg:.1}");
                    studio.pending_slider_constraint = Some(InternalConstraint::Angle { a, b, c });
                }
            }
        }
        Action::SlideDihedral(deg) => {
            if studio.selection.len() == 4
                && let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                    studio.selection.first(),
                    studio.selection.get(1),
                    studio.selection.get(2),
                    studio.selection.get(3),
                )
            {
                let before = studio.structure.clone();
                if studio.structure.set_dihedral_deg_with_modes(
                    [a, b, c, d],
                    f64::from(deg),
                    studio.coord_end1_mode,
                    studio.coord_end2_mode,
                ) && studio.structure != before
                {
                    let updated = studio.structure.clone();
                    studio.structure = before;
                    studio.begin_or_continue_slider(SliderKind::Dihedral, true);
                    studio.structure = updated;
                    studio.dihedral_input = format!("{deg:.1}");
                    studio.pending_slider_constraint =
                        Some(InternalConstraint::Dihedral { a, b, c, d });
                }
            }
        }
        Action::EndSliderDrag => {
            studio.active_slider = None;
            studio.pending_slider_constraint = None;
        }
        Action::SetSelectedBond(order) => {
            if studio.selection.len() == 2
                && let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
            {
                studio.push_undo();
                studio.structure.set_bond_order(a, b, order);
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
            studio.copy_opacity = if studio.structure.is_slab() {
                0.14
            } else {
                0.34
            };
            studio.show_polyhedra = studio.structure.has_polyhedra();
            studio.atom_table_fractional = preset.is_periodic();
            studio.compute_result = None;
            studio.sync_cell_inputs();
            studio.input.sync_from_structure(&studio.structure);
            studio.compute.sync_for_structure(&studio.structure);
            if let Some(first) = studio.structure.atoms.first() {
                studio.dope_from_input = first.element.clone();
            }
            studio.camera = Camera3d::for_structure(&studio.structure);
            studio
                .camera
                .fit(&studio.structure, studio.repeat, studio.viewport_size);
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
            studio.compute.sync_for_structure(&studio.structure);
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
            let clamped = val.clamp(1, 4);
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
            let clamped = v.clamp(0.05, 0.80);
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
        Action::ToggleMillerPreview => {
            studio.show_miller_preview = !studio.show_miller_preview;
        }
        Action::SetAdsorbateSite(site) => studio.adsorbate_site = site,
        Action::SetAdsorbateKind(kind) => studio.adsorbate_kind = kind,
        Action::SetAdsorbateHeight(v) => studio.adsorbate_height_input = v,
        Action::SetAdsorbateTilt(v) => studio.adsorbate_tilt_input = v,
        Action::PlaceAdsorbate => {
            let h = studio
                .adsorbate_height_input
                .trim()
                .parse::<f64>()
                .unwrap_or(1.95);
            let tilt = studio
                .adsorbate_tilt_input
                .trim()
                .parse::<f64>()
                .unwrap_or(0.0);
            let mut next = studio.structure.clone();
            match next.place_adsorbate_on_slab(
                studio.adsorbate_site,
                studio.adsorbate_kind,
                h,
                tilt,
            ) {
                Ok(added) => {
                    studio.push_undo();
                    studio.structure = next;
                    studio.selection = added;
                    studio.sync_selection_inputs();
                    studio.status = format!(
                        "Placed {} on {} site ({h:.2} Å)",
                        studio.adsorbate_kind.label(),
                        studio.adsorbate_site.label()
                    );
                }
                Err(err) => {
                    studio.status = err;
                }
            }
        }
        Action::ToggleAdsorptionSites => {
            studio.show_adsorption_sites = !studio.show_adsorption_sites;
            if studio.show_adsorption_sites {
                let h = studio
                    .adsorbate_height_input
                    .trim()
                    .parse::<f64>()
                    .unwrap_or(1.95);
                let sites = studio.structure.enumerated_adsorption_sites(h);
                let free = sites.iter().filter(|s| !s.occupied).count();
                studio.status = format!(
                    "{} sites ({free} free) — click marker to place {}",
                    sites.len(),
                    studio.adsorbate_kind.label()
                );
            } else {
                studio.status = "Hidden surface site markers".into();
            }
        }
        Action::ReduceCellMinkowski => {
            let mut next = studio.structure.clone();
            match next.reduce_cell_minkowski() {
                Ok(system) => {
                    studio.push_undo();
                    studio.structure = next;
                    studio.cell_inputs = format_cell_inputs(studio.structure.cell.as_ref());
                    studio.sync_selection_inputs();
                    studio.status = format!("Reduced unit cell (Minkowski) · {system}");
                }
                Err(err) => {
                    studio.status = err;
                }
            }
        }
        Action::SetInterfaceTopPreset(preset) => studio.interface_top_preset = preset,
        Action::SetInterfaceGap(v) => studio.interface_gap_input = v,
        Action::BuildInterfaceSlab => {
            let gap = studio
                .interface_gap_input
                .trim()
                .parse::<f64>()
                .unwrap_or(2.6);
            match studio
                .structure
                .build_interface_with(studio.interface_top_preset, gap)
            {
                Ok((iface, strain, bot_rep, top_rep)) => {
                    studio.push_undo();
                    studio.structure = iface;
                    studio.repeat = [1, 1, 1];
                    studio.selection.clear();
                    studio.show_adsorption_sites = false;
                    studio.cell_inputs = format_cell_inputs(studio.structure.cell.as_ref());
                    studio.compute.sync_for_structure(&studio.structure);
                    studio.input.sync_from_structure(&studio.structure);
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status = format!(
                        "Interface ({}×{}/{}×{} · {:.2}% strain)",
                        bot_rep[0], bot_rep[1], top_rep[0], top_rep[1], strain
                    );
                }
                Err(err) => {
                    studio.status = err;
                }
            }
        }
        Action::AlignFrameToStart => {
            if studio.structure.atoms.iter().any(|a| a.frozen) {
                studio.status = "Align is disabled when atoms are frozen".into();
                return;
            }
            let aligned_info = if let Some(res) = &mut studio.compute_result
                && res.frames.len() >= 2
                && let (Some(first), Some(active)) = (
                    res.frames.first().cloned(),
                    res.frames.get(res.active_frame).cloned(),
                )
                && let Some(aligned) =
                    reshiki::materials3d::kabsch_align(&active.coords, &first.coords)
            {
                let frame_idx = res.active_frame;
                if let Some(frame_mut) = res.frames.get_mut(frame_idx) {
                    let r = aligned.rotation;
                    frame_mut.coords = aligned.aligned;
                    for f in &mut frame_mut.forces {
                        *f = [
                            r[0][0] * f[0] + r[0][1] * f[1] + r[0][2] * f[2],
                            r[1][0] * f[0] + r[1][1] * f[1] + r[1][2] * f[2],
                            r[2][0] * f[0] + r[2][1] * f[1] + r[2][2] * f[2],
                        ];
                    }
                }
                Some((frame_idx, aligned.rmsd_ang, aligned.max_deviation_ang))
            } else {
                None
            };
            if let Some((frame_idx, rmsd, max_dev)) = aligned_info {
                studio.bump_compute_rev();
                studio.status = format!(
                    "Aligned frame {frame_idx} to start (RMSD {rmsd:.3} Å · max {max_dev:.3} Å)"
                );
            }
        }
        Action::SetDopeFrom(v) => studio.dope_from_input = v,
        Action::SetDopeTo(v) => studio.dope_to_input = v,
        Action::SetDopeCount(v) => studio.dope_count_input = v,
        Action::ApplyDoping => {
            let count = studio
                .dope_count_input
                .trim()
                .parse::<usize>()
                .unwrap_or(1)
                .max(1);
            let from = studio.dope_from_input.clone();
            let to = studio.dope_to_input.clone();
            let mut next = studio.structure.clone();
            match next.substitute_doping(&from, &to, count) {
                Ok(n) => {
                    studio.push_undo();
                    studio.structure = next;
                    studio.input.sync_from_structure(&studio.structure);
                    studio.status = format!("Substituted {n} {from} → {to}");
                }
                Err(err) => {
                    studio.status = err;
                }
            }
        }
        Action::CreateVacancy => {
            let el = studio.dope_from_input.clone();
            let mut next = studio.structure.clone();
            match next.create_vacancy(&el) {
                Ok(idx) => {
                    studio.push_undo();
                    studio.structure = next;
                    studio.selection.clear();
                    studio.input.sync_from_structure(&studio.structure);
                    studio.status = format!("Created {el} vacancy (removed #{})", idx + 1);
                }
                Err(err) => {
                    studio.status = err;
                }
            }
        }
        Action::SetInterstitialElement(v) => studio.interstitial_element_input = v,
        Action::InsertInterstitial => {
            let el = studio.interstitial_element_input.clone();
            let mut next = studio.structure.clone();
            match next.insert_interstitial(&el) {
                Ok(idx) => {
                    studio.push_undo();
                    studio.structure = next;
                    studio.selection = vec![idx];
                    studio.sync_selection_inputs();
                    studio.input.sync_from_structure(&studio.structure);
                    studio.status = format!("Inserted interstitial {el} (#{})", idx + 1);
                }
                Err(err) => {
                    studio.status = err;
                }
            }
        }
        Action::SetSolventKind(kind) => studio.solvent_kind = kind,
        Action::SetSolventCount(v) => studio.solvent_count_input = v,
        Action::PackSolvent => {
            let count = studio
                .solvent_count_input
                .trim()
                .parse::<usize>()
                .unwrap_or(6)
                .clamp(1, 64);
            let mut next = studio.structure.clone();
            match next.pack_solvent(studio.solvent_kind, count) {
                Ok(placed) => {
                    studio.push_undo();
                    studio.structure = next;
                    studio.sync_cell_inputs();
                    studio.input.sync_from_structure(&studio.structure);
                    studio
                        .camera
                        .fit(&studio.structure, studio.repeat, studio.viewport_size);
                    studio.status =
                        format!("Packed {placed} {} molecules", studio.solvent_kind.label());
                }
                Err(err) => {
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
            let is_periodic = studio.structure.cell.is_some();
            studio.compute.set_mlip_model_for(model, is_periodic);
        }
        Action::SetForceField(ff) => studio.compute.force_field = ff,
        Action::SetXtbMethod(m) => studio.compute.xtb_method = m,
        Action::SetComputeTask(task) => studio.compute.task = task,
        Action::SetDevice(dev) => studio.compute.device = dev,
        Action::SetNativeTight(tight) => studio.compute.native_tight = tight,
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
                studio.bump_compute_rev();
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
                studio.bump_compute_rev();
                studio.compute_source_state_id = Some(studio.geometry_state_id);
                studio.sync_cell_inputs();
                studio.sync_selection_inputs();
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
                studio.bump_compute_rev();
                studio.compute_source_state_id = Some(studio.geometry_state_id);
                studio.sync_cell_inputs();
                studio.sync_selection_inputs();
                studio.status = "Reverted applied frame back to pre-run structure".into();
            } else if let Some(res) = &mut studio.compute_result {
                res.active_frame = 0;
                studio.bump_compute_rev();
                studio.status = "Previewing initial frame 0 (working structure unchanged)".into();
            }
        }
        Action::SelectMode(index) => {
            if let Some(mode) = studio
                .compute_result
                .as_ref()
                .and_then(|r| r.modes.get(index))
            {
                studio.active_mode = index;
                studio.mode_phase = 0.0;
                studio.mode_last_tick = None;
                if mode.displacements.is_empty() {
                    studio.mode_animating = false;
                }
                studio.bump_compute_rev();
            }
        }
        Action::ToggleModeAnimation => {
            if studio
                .compute_result
                .as_ref()
                .and_then(|r| r.modes.get(studio.active_mode))
                .is_some_and(|mode| !mode.displacements.is_empty())
            {
                studio.mode_animating = !studio.mode_animating;
                studio.mode_last_tick = None;
            }
        }
        Action::SetModeAmplitude(amplitude) => {
            studio.mode_amplitude = amplitude;
            studio.bump_compute_rev();
        }
        #[cfg(not(target_arch = "wasm32"))]
        Action::RunScan(_) | Action::DownloadMlip(_) => {}
        Action::ModeTick(..)
        | Action::RunCompute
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
        | Action::CopySelectedXyz
        | Action::CopyWorkerCmd
        | Action::SaveActiveInput
        | Action::SaveInputBundle
        | Action::SavedInput(..)
        | Action::SavedStudioDoc(..) => {}
    }
}

fn handle_viewport_event(studio: &mut Studio, ev: ViewportEvent) {
    if !matches!(
        ev,
        ViewportEvent::HoverAtom(_) | ViewportEvent::ContextMenu { .. }
    ) {
        studio.context_menu = None;
    }
    match ev {
        ViewportEvent::Orbit(dx, dy, roll) => {
            studio.camera.rotation = models3d::turn(studio.camera.rotation, dx, dy, roll);
        }
        ViewportEvent::EndOrbit => {}
        ViewportEvent::Pan(dx, dy) => {
            studio.camera.pan[0] += dx;
            studio.camera.pan[1] += dy;
        }
        ViewportEvent::Zoom(factor) => {
            studio.camera.zoom = (studio.camera.zoom * factor).clamp(0.25, 16.0);
        }
        ViewportEvent::HoverAtom(h) => {
            studio.hover = h;
        }
        ViewportEvent::ContextMenu { pos, atom } => {
            if let Some(idx) = atom
                && idx < studio.structure.atoms.len()
                && !studio.selection.contains(&idx)
            {
                studio.selection = vec![idx];
                studio.sync_selection_inputs();
            }
            studio.context_menu = Some(ContextMenuState { pos });
        }
        ViewportEvent::SelectRegion { indices, additive } => {
            if additive {
                for idx in indices {
                    if !studio.selection.contains(&idx) {
                        studio.selection.push(idx);
                    }
                }
            } else {
                studio.selection = indices;
            }
            studio.sync_selection_inputs();
            studio.status = if studio.selection.is_empty() {
                "Selection cleared".into()
            } else {
                format!(
                    "Selected {}",
                    plural(studio.selection.len(), "atom", "atoms")
                )
            };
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
            let mut blocked_frozen = 0usize;
            for idx in targets {
                if let Some(atom) = studio.structure.atoms.get_mut(idx) {
                    if atom.frozen {
                        blocked_frozen += 1;
                    } else {
                        atom.xyz = add3(atom.xyz, delta_world);
                        moved = true;
                    }
                }
            }
            if moved {
                studio.allocate_state_id(true);
                studio.invalidate_compute();
                studio.sync_selection_inputs();
            } else if blocked_frozen > 0 {
                studio.status = "Atom is frozen — unfreeze to move".into();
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
        ViewportEvent::DoubleClickAtom {
            index,
            additive,
            triple,
        } => match studio.tool {
            Tool::Select | Tool::BoxSelect | Tool::Lasso | Tool::Move => {
                let kind = if triple {
                    SmartSelectKind::Molecule
                } else if studio.structure.has_metals()
                    && studio
                        .structure
                        .atoms
                        .get(index)
                        .is_some_and(|a| !structure::is_metal_element(&a.element))
                {
                    SmartSelectKind::Ligand
                } else {
                    SmartSelectKind::Group
                };
                match studio.structure.smart_select(&[index], kind) {
                    Ok((picked, msg)) => {
                        if additive {
                            for idx in picked {
                                if !studio.selection.contains(&idx) {
                                    studio.selection.push(idx);
                                }
                            }
                            studio.status = format!(
                                "{}: selected {}",
                                kind.label(),
                                plural(studio.selection.len(), "atom", "atoms")
                            );
                        } else if !picked.is_empty() {
                            studio.selection = picked;
                            studio.status = msg;
                        }
                        studio.sync_selection_inputs();
                    }
                    Err(err) => {
                        studio.status = err;
                    }
                }
            }
            _ => {}
        },
        ViewportEvent::ClickAtom {
            index,
            additive,
            alt,
        } => match studio.tool {
            Tool::Select | Tool::BoxSelect | Tool::Lasso | Tool::Move => {
                if additive {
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
                studio.status = match studio.selection.len() {
                    1 => format!("Picked atom #{} — pick 1–3 more", index + 1),
                    2 => "Editing bond length".into(),
                    3 => "Editing bond angle".into(),
                    _ => "Editing dihedral angle".into(),
                };
            }
            Tool::AddValence => {
                if let Some(parent) = studio.structure.atoms.get(index).cloned() {
                    let mut next = studio.structure.clone();
                    match next.add_single_valence_h(index) {
                        Ok(h_idx) => {
                            studio.push_undo();
                            studio.structure = next;
                            studio.selection = vec![index];
                            studio.sync_selection_inputs();
                            studio.status = format!(
                                "Added H #{} to {} #{}",
                                h_idx + 1,
                                parent.element,
                                index + 1
                            );
                        }
                        Err(err) => {
                            studio.status = err;
                        }
                    }
                }
            }
            Tool::Atom => {
                if let Some(target) = studio.structure.atoms.get(index).cloned() {
                    let el = studio.active_element.clone();
                    let geom = studio.active_geometry;
                    let (placement, desc) = if alt && target.element != "H" {
                        (
                            ElementPlacement::ReplaceAtomInPlace(index),
                            format!("Replaced {} #{} with {el}", target.element, index + 1),
                        )
                    } else if target.element == "H" {
                        (
                            ElementPlacement::ReplaceHydrogen(index),
                            format!(
                                "Replaced H #{} with {}",
                                index + 1,
                                geom.fragment_preview(&el, true)
                            ),
                        )
                    } else {
                        (
                            ElementPlacement::AttachToAtom(index),
                            format!(
                                "Attached {} to {} #{}",
                                geom.fragment_preview(&el, true),
                                target.element,
                                index + 1
                            ),
                        )
                    };
                    let mut next = studio.structure.clone();
                    match next.place_element_fragment(&el, geom, placement) {
                        Ok(new_idx) => {
                            studio.push_undo();
                            studio.structure = next;
                            studio.selection = vec![new_idx];
                            studio.sync_selection_inputs();
                            studio.status = desc;
                        }
                        Err(err) => {
                            studio.status = err;
                        }
                    }
                }
            }
            Tool::Fragment => {
                studio.push_undo();
                let kind = studio.active_fragment;
                let new_idx = studio.structure.attach_fragment(Some(index), kind);
                studio.selection = vec![new_idx];
                studio.sync_selection_inputs();
                studio.status = format!("Attached {} fragment", kind.label());
            }
            Tool::Bond => {
                if let Some(anchor) = studio.bond_anchor.take() {
                    if anchor != index {
                        studio.push_undo();
                        let order = studio.structure.cycle_bond_order(anchor, index);
                        studio.status =
                            format!("Bond #{}–#{} (order {order})", anchor + 1, index + 1);
                    }
                } else {
                    studio.bond_anchor = Some(index);
                    studio.selection = vec![index];
                    studio.status = format!("Bond from #{} — click a second atom", index + 1);
                }
            }
            Tool::Erase => {
                studio.push_undo();
                studio.structure.delete_atoms(&[index]);
                studio.selection.clear();
                studio.hover = None;
                studio.bond_anchor = None;
                studio.status = format!("Deleted atom #{}", index + 1);
            }
        },
        ViewportEvent::ClickAdsorptionSite(site_idx) => {
            let h = studio
                .adsorbate_height_input
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(1.95);
            let tilt = studio
                .adsorbate_tilt_input
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let sites = studio.structure.enumerated_adsorption_sites(h);
            if let Some(site) = sites.get(site_idx)
                && !site.occupied
            {
                let mut next = studio.structure.clone();
                match next.place_adsorbate_at_position(
                    site.position,
                    site.normal,
                    studio.adsorbate_kind,
                    tilt,
                ) {
                    Ok(added) => {
                        studio.push_undo();
                        studio.structure = next;
                        studio.selection = added;
                        studio.sync_selection_inputs();
                        let kind_lbl = match site.kind {
                            reshiki::materials3d::SurfaceSiteKind::Top => "Top",
                            reshiki::materials3d::SurfaceSiteKind::Bridge => "Bridge",
                            reshiki::materials3d::SurfaceSiteKind::HollowFcc => "FCC hollow",
                            reshiki::materials3d::SurfaceSiteKind::HollowHcp => "HCP hollow",
                            reshiki::materials3d::SurfaceSiteKind::Hollow4Fold => "4-fold hollow",
                        };
                        studio.status = format!(
                            "Placed {} on {kind_lbl} site ({h:.2} Å)",
                            studio.adsorbate_kind.label()
                        );
                    }
                    Err(err) => {
                        studio.status = err;
                    }
                }
            }
        }
        ViewportEvent::ClickEmpty {
            world,
            snap_anchor,
            additive,
        } => match studio.tool {
            Tool::Atom => {
                let el = studio.active_element.clone();
                let geom = studio.active_geometry;
                let (placement, desc) = if let Some(anchor) = snap_anchor {
                    if studio
                        .structure
                        .atoms
                        .get(anchor)
                        .is_some_and(|a| a.element == "H")
                    {
                        (
                            ElementPlacement::ReplaceHydrogen(anchor),
                            format!(
                                "Replaced H #{} with {}",
                                anchor + 1,
                                geom.fragment_preview(&el, true)
                            ),
                        )
                    } else {
                        (
                            ElementPlacement::AttachAtPos {
                                parent: anchor,
                                pos: world,
                            },
                            format!(
                                "Snapped {} onto #{}",
                                geom.fragment_preview(&el, true),
                                anchor + 1
                            ),
                        )
                    }
                } else {
                    (
                        ElementPlacement::EmptySpace(world),
                        format!(
                            "Placed {} at ({:.1}, {:.1}, {:.1}) Å",
                            geom.fragment_preview(&el, false),
                            world[0],
                            world[1],
                            world[2]
                        ),
                    )
                };
                let mut next = studio.structure.clone();
                match next.place_element_fragment(&el, geom, placement) {
                    Ok(new_idx) => {
                        studio.push_undo();
                        studio.structure = next;
                        studio.selection = vec![new_idx];
                        studio.sync_selection_inputs();
                        studio.status = desc;
                    }
                    Err(err) => {
                        studio.status = err;
                    }
                }
            }
            Tool::Fragment => {
                studio.push_undo();
                let kind = studio.active_fragment;
                let new_idx = studio
                    .structure
                    .attach_fragment_at(snap_anchor, world, kind);
                studio.selection = vec![new_idx];
                studio.sync_selection_inputs();
                studio.status = format!("Placed {} fragment", kind.label());
            }
            _ => {
                if !additive {
                    studio.selection.clear();
                }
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
        assert!((res.frames[0].fmax_ev_a.unwrap() - 0.2).abs() < 1e-6);
        assert!((res.frames[1].fmax_ev_a.unwrap() - 0.03).abs() < 1e-6);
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
        assert!(s.set_dihedral_deg_with_modes(
            [0, 1, 2, before_atoms - 1],
            90.0,
            super::structure::CoordMoveMode::Fixed,
            super::structure::CoordMoveMode::Group,
        ));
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
            mlip_model: super::compute::MlipModel::UmaS1p1,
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
            res.frames.first().and_then(|f| f.fmax_ev_a).unwrap_or(0.0),
            res.frames.last().and_then(|f| f.fmax_ev_a).unwrap_or(0.0),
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
        );
        assert!(studio.is_dirty());
        studio.mark_saved();
        assert!(!studio.is_dirty());
        // Undo edit 1 -> dirty, then make a DIFFERENT edit -> must STAY dirty.
        super::handle_studio_local_action(&mut studio, super::Action::Undo);
        assert!(studio.is_dirty());
        studio.selection = vec![0];
        super::handle_studio_local_action(
            &mut studio,
            super::Action::NudgeSelected([0.0, 0.25, 0.0]),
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
        super::handle_studio_local_action(&mut studio, super::Action::SlideBondLength(1.60));
        super::handle_studio_local_action(&mut studio, super::Action::SlideBondLength(1.75));
        super::handle_studio_local_action(&mut studio, super::Action::EndSliderDrag);
        assert!(studio.is_dirty());
        assert_eq!(studio.undo_stack.len(), 1);
        super::handle_studio_local_action(&mut studio, super::Action::Undo);
        assert!(!studio.is_dirty());
        let restored = studio.structure.measure_distance(0, 1).expect("distance");
        assert!((restored - orig_dist).abs() < 1e-6);

        // Persisted view/cell settings (`repeat`, `copy_opacity`, `show_cell`) also track dirty & undo.
        super::handle_studio_local_action(&mut studio, super::Action::SetRepeat(0, 2));
        assert!(studio.is_dirty());
        super::handle_studio_local_action(&mut studio, super::Action::SetCopyOpacity(0.55));
        super::handle_studio_local_action(&mut studio, super::Action::SetCopyOpacity(0.65));
        super::handle_studio_local_action(&mut studio, super::Action::EndSliderDrag);
        assert_eq!(studio.undo_stack.len(), 2);
        super::handle_studio_local_action(&mut studio, super::Action::Undo);
        assert!((studio.copy_opacity - 0.34).abs() < 1e-4);
        super::handle_studio_local_action(&mut studio, super::Action::Undo);
        assert_eq!(studio.repeat, [1, 1, 1]);
        assert!(!studio.is_dirty());
    }

    #[test]
    fn save_close_pending_completes_and_cancels_cleanly() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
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

        // Successful save finishes `Pending::CloseTab` and closes the tab.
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
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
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
        // Active tab B must be untouched.
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().structure.atoms.len(),
            tab_b_atoms_before
        );
        // Originating tab A must have received the 2-atom H2 import.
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
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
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
        // User edits an atom while compute is in flight.
        let _ = app.studio3d_action(super::Action::NudgeSelected([0.5, 0.0, 0.0]));
        let edited_x = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz[0];
        // Late worker completion from `initial_state` must be discarded.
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
        // Remove the C-O bond in Studio and send back -> 2D bond (a1, a2) must be removed.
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
        // while hydrostatic pressure is nonzero -> CellOpt must still relax the cell.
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
        let mlip = crate::app::mlip::State::default();
        let _tree = super::view::view(
            &studio,
            reshiki::canvas_theme::CanvasTheme::Light,
            reshiki::canvas_theme::ColorTheme::default(),
            true,
            &mlip,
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
        // and let start_autosave() finish exiting cleanly.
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

        // Changing ghost repeat, opacity, or cell box visibility must keep the calculation valid.
        let _ = app.studio3d_action(super::Action::SetRepeat(0, 3));
        let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.55));
        let _ = app.studio3d_action(super::Action::EndSliderDrag);
        let _ = app.studio3d_action(super::Action::ToggleShowCell);
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());

        // Clicking Apply must still apply the computed coordinates.
        let _ = app.studio3d_action(super::Action::ApplyTrajectoryFrame);
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_some());
        let applied_xyz = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz;
        assert!(
            super::structure::len3(super::structure::sub3(applied_xyz, expected_final_xyz)) < 1e-6
        );

        // Changing display settings during an in-flight worker job must also still accept ComputeFinished.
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
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
        {
            let studio = app.tab.studio3d.as_mut().unwrap();
            studio.compute.mlip_model = super::compute::MlipModel::UmaS1p1;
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
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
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
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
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

    #[test]
    fn native_models3d_scene_renders_molecules_and_periodic_crystals_with_crossings() {
        for preset in [
            Preset::Caffeine,
            Preset::CsPbI3Perovskite,
            Preset::Pt111Slab,
        ] {
            let s = Structure::preset(preset);
            let opts = super::structure::RenderSceneOptions {
                coords_override: None,
                cell_override: None,
                rotation: [1.0, 0.0, 0.0, 0.0],
                repeat: if preset.is_periodic() {
                    [2, 2, 1]
                } else {
                    [1, 1, 1]
                },
                copy_opacity: 0.34,
                show_cell: true,
                show_hydrogens: true,
                style: reshiki::models3d::Style::BallStick,
                look: reshiki::models3d::Look::Flat,
                labels: reshiki::models3d::Labels::Heteroatoms,
                perspective: 0.14,
                turning: false,
                canvas_theme: reshiki::canvas_theme::CanvasTheme::Light,
                color_theme: reshiki::canvas_theme::ColorTheme::default(),
            };
            let doc = s.to_reshiki_document(opts);
            let model = doc.models.first().expect("model present");
            if let Some(lattice) = s.cell {
                let cell = model.cell.as_ref().expect("periodic cell present");
                assert!(
                    !cell.crossing.is_empty(),
                    "{preset:?} must populate periodic crossing bonds for native renderer"
                );
                // Every crossing endpoint must match an actual model atom ID (1-based via with_cell).
                let model_ids: std::collections::HashSet<u64> =
                    model.atoms.iter().map(|a| a.id).collect();
                for c in &cell.crossing {
                    assert!(
                        model_ids.contains(&c.a) && model_ids.contains(&c.b),
                        "{preset:?} crossing ({}, {}) must match model atom IDs",
                        c.a,
                        c.b
                    );
                }
                // Direct doc.bonds must never contain cross-cell diagonal wrapping sticks.
                let pos_by_id: std::collections::HashMap<u64, [f64; 3]> = model
                    .atoms
                    .iter()
                    .map(|a| (a.id, a.xyz.map(f64::from)))
                    .collect();
                for bond in &doc.bonds {
                    let pa = pos_by_id[&bond.a];
                    let pb = pos_by_id[&bond.b];
                    let direct_d = super::structure::len3(super::structure::sub3(pb, pa));
                    let min_d = super::structure::len3(lattice.minimum_image(pa, pb));
                    assert!(
                        direct_d <= min_d + 0.06,
                        "{preset:?} direct bond ({}, {}) wraps across cell: direct={direct_d:.2} vs min={min_d:.2}",
                        bond.a,
                        bond.b
                    );
                }
            }
            let (lo, hi) = reshiki::models3d::frame(&doc, model).expect("frame bounds");
            assert!(hi.x > lo.x && hi.y > lo.y);
            let prims = reshiki::scene::primitives(&doc);
            assert!(
                !prims.is_empty(),
                "{preset:?} must emit native 3D primitives"
            );
            let xyzs: Vec<[f32; 3]> = s.atoms.iter().map(|a| a.xyz.map(|v| v as f32)).collect();
            let projected = reshiki::models3d::project(&doc, model, &xyzs).expect("projected");
            assert_eq!(projected.len(), s.atoms.len());
        }
    }

    #[test]
    fn gaussview_element_fragments_substitute_hydrogens_and_add_valence() {
        use super::structure::{ElementGeometry, ElementPlacement};

        let mut s = Structure::empty();
        let c0 = s
            .place_element_fragment(
                "C",
                ElementGeometry::default_for("C"),
                ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
            )
            .expect("place CH4");
        assert_eq!(c0, 0);
        assert_eq!(s.atoms.len(), 5);
        assert_eq!(s.bonds.len(), 4);

        // Saturated CH4 carbon refuses a 5th bond and AddValence.
        assert!(s.add_single_valence_h(c0).is_err());
        assert!(
            s.place_element_fragment(
                "C",
                ElementGeometry::Tetrahedral,
                ElementPlacement::AttachToAtom(c0),
            )
            .is_err()
        );

        // 2. Clicking an H on Methane with O (Bent) converts CH4 -> Methanol (CH3OH: 6 atoms, 5 bonds).
        let h_idx = s.atoms.iter().position(|a| a.element == "H").unwrap();
        let o_idx = s
            .place_element_fragment(
                "O",
                ElementGeometry::default_for("O"),
                ElementPlacement::ReplaceHydrogen(h_idx),
            )
            .expect("replace H with -OH");
        assert_eq!(s.atoms[o_idx].element, "O");
        assert_eq!(s.atoms.len(), 6);
        assert_eq!(s.bonds.len(), 5);

        // 3. Clicking an H on Methanol's carbon with C (Tetrahedral) -> Ethanol (C2H5OH: 9 atoms, 8 bonds).
        let h_on_c = s
            .bonds
            .iter()
            .find_map(|b| {
                let other = if b.a == 0 {
                    b.b
                } else if b.b == 0 {
                    b.a
                } else {
                    return None;
                };
                (s.atoms[other].element == "H").then_some(other)
            })
            .unwrap();
        s.place_element_fragment(
            "C",
            ElementGeometry::Tetrahedral,
            ElementPlacement::ReplaceHydrogen(h_on_c),
        )
        .expect("replace H with -CH3");
        assert_eq!(s.atoms.len(), 9);
        assert_eq!(s.bonds.len(), 8);

        // 4. Add Valence (+H) adds 1 H along rotation-invariant VSEPR open directions.
        let mut bare_c = Structure::empty();
        bare_c.add_atom("C", [0.0, 0.0, 0.0], None);
        let h1 = bare_c.add_single_valence_h(0).expect("H1");
        let h2 = bare_c.add_single_valence_h(0).expect("H2");
        let h3 = bare_c.add_single_valence_h(0).expect("H3");
        let h4 = bare_c.add_single_valence_h(0).expect("H4");
        assert!(bare_c.add_single_valence_h(0).is_err(), "CH4 is saturated");
        assert_eq!(bare_c.atoms.len(), 5);
        assert_eq!(bare_c.bonds.len(), 4);
        for &(i, j) in &[(h1, h2), (h1, h3), (h2, h3), (h1, h4), (h2, h4), (h3, h4)] {
            let ang = bare_c.measure_angle_deg(i, 0, j).unwrap();
            assert!(
                (ang - 109.47).abs() < 3.0,
                "CH4 tetrahedral angle ({i}, 0, {j}) should be ~109.5°, got {ang:.2}°"
            );
        }

        // 5. TrigonalPyramidal NH3 must have exact symmetric ~107° H-N-H angles.
        let mut nh3 = Structure::empty();
        let n_idx = nh3
            .place_element_fragment(
                "N",
                ElementGeometry::TrigonalPyramidal,
                ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
            )
            .expect("NH3");
        assert_eq!(nh3.atoms.len(), 4);
        for &(i, j) in &[(1, 2), (1, 3), (2, 3)] {
            let ang = nh3.measure_angle_deg(i, n_idx, j).unwrap();
            assert!(
                (ang - 107.0).abs() < 1.0,
                "NH3 H-N-H angle should be 107.0°, got {ang:.2}°"
            );
        }

        // 6. Alt+click replacing a Benzene C with N trims excess H -> Pyridine (C5H5N: 11 atoms, 11 bonds).
        let mut benz = Structure::preset(Preset::Benzene);
        assert_eq!(benz.atoms.len(), 12);
        benz.place_element_fragment(
            "N",
            ElementGeometry::TrigonalPlanar,
            ElementPlacement::ReplaceAtomInPlace(0),
        )
        .expect("replace C with N");
        assert_eq!(benz.atoms.len(), 11, "Pyridine has 11 atoms (C5H5N)");
        assert_eq!(benz.bonds.len(), 11, "Pyridine has 11 bonds");

        // 7. Replacing H on CH4 with =O (Terminal) drops a sibling H -> Formaldehyde CH2O (4 atoms, 3 bonds).
        let mut ch4 = Structure::empty();
        ch4.place_element_fragment(
            "C",
            ElementGeometry::Tetrahedral,
            ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
        )
        .expect("CH4");
        let h_sub = ch4.atoms.iter().position(|a| a.element == "H").unwrap();
        ch4.place_element_fragment(
            "O",
            ElementGeometry::Terminal,
            ElementPlacement::ReplaceHydrogen(h_sub),
        )
        .expect("CH4 -> CH2O");
        assert_eq!(ch4.atoms.len(), 4, "Formaldehyde CH2O has 4 atoms");
        assert!(
            ch4.bonds.iter().any(|b| b.order == 2),
            "must have C=O double bond"
        );

        // 8. Bond tool cycles order 1 -> 2 -> 3 -> 1.
        let mut h2 = Structure::empty();
        let a = h2.add_atom("C", [0.0, 0.0, 0.0], None);
        let b = h2.add_atom("C", [1.5, 0.0, 0.0], None);
        assert_eq!(h2.cycle_bond_order(a, b), 1);
        assert_eq!(h2.cycle_bond_order(a, b), 2);
        assert_eq!(h2.cycle_bond_order(a, b), 3);
        assert_eq!(h2.cycle_bond_order(a, b), 1);
    }

    #[test]
    fn new_3d_tab_starts_empty_and_context_menu_does_not_mutate_atoms() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        {
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(
                studio.structure.atoms.is_empty(),
                "new standalone 3D tab must start empty"
            );
            assert_eq!(studio.tool, super::Tool::Select);
            assert_eq!(studio.label_mode, super::LabelMode::None);
        }
        // Sending an empty 3D tab to 2D is a clean no-op (stays on 3D tab, creates no empty model).
        let _ = app.studio3d_action(super::Action::SendTo2d);
        assert!(app.tab.studio3d.is_some());
        // Ghost opacity slider handler honors the full 0.05..=0.80 range, including the 0.14 slab default.
        let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.14));
        assert!((app.tab.studio3d.as_ref().unwrap().copy_opacity - 0.14).abs() < 1e-4);
        let _ = app.studio3d_action(super::Action::SetCopyOpacity(0.05));
        assert!((app.tab.studio3d.as_ref().unwrap().copy_opacity - 0.05).abs() < 1e-4);

        // Load a preset, then verify right-click ContextMenu selects atom without mutating structure.
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
        let before = app.tab.studio3d.as_ref().unwrap().structure.clone();
        let _ = app.studio3d_action(super::Action::Viewport(super::ViewportEvent::ContextMenu {
            pos: iced::Point::new(120.0, 140.0),
            atom: Some(2),
        }));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.structure, before);
        assert_eq!(studio.selection, vec![2]);
        assert!(studio.context_menu.is_some());
        let _ = app.studio3d_action(super::Action::CloseContextMenu);
        assert!(app.tab.studio3d.as_ref().unwrap().context_menu.is_none());
    }

    #[test]
    fn box_and_lasso_selection_region_and_shortcuts_work() {
        use iced::Point;

        // Point-in-polygon check on a concave L-shaped lasso polygon.
        let lasso = vec![
            Point::new(0.0, 0.0),
            Point::new(100.0, 0.0),
            Point::new(100.0, 40.0),
            Point::new(40.0, 40.0),
            Point::new(40.0, 100.0),
            Point::new(0.0, 100.0),
        ];
        assert!(super::viewport::point_in_polygon(
            Point::new(20.0, 20.0),
            &lasso
        ));
        assert!(super::viewport::point_in_polygon(
            Point::new(20.0, 80.0),
            &lasso
        ));
        assert!(!super::viewport::point_in_polygon(
            Point::new(80.0, 80.0),
            &lasso
        ));

        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        assert_eq!(app.tab.studio3d.as_ref().unwrap().tool, super::Tool::Select);

        // 'l' switches to Lasso, 's' switches to Box Select, 'v' returns to Arrow (Select).
        let _ = app.update(crate::app::Message::ContextKey("l".into()));
        assert_eq!(app.tab.studio3d.as_ref().unwrap().tool, super::Tool::Lasso);
        let _ = app.update(crate::app::Message::ContextKey("s".into()));
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().tool,
            super::Tool::BoxSelect
        );
        let _ = app.update(crate::app::Message::ContextKey("v".into()));
        assert_eq!(app.tab.studio3d.as_ref().unwrap().tool, super::Tool::Select);

        // SelectRegion replaces selection, and additive=true extends it without duplicates.
        let _ = app.studio3d_action(super::Action::Viewport(
            super::ViewportEvent::SelectRegion {
                indices: vec![0, 1],
                additive: false,
            },
        ));
        assert_eq!(app.tab.studio3d.as_ref().unwrap().selection, vec![0, 1]);
        let _ = app.studio3d_action(super::Action::Viewport(
            super::ViewportEvent::SelectRegion {
                indices: vec![1, 2, 3],
                additive: true,
            },
        ));
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().selection,
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn internal_coordinate_end_modes_and_ring_safety() {
        use super::structure::{CoordMoveMode, len3, sub3};

        // Ethanol: C0 - C1 - O2 - H8 (plus hydrogens on C0: 3,4,5 and C1: 6,7)
        let base = Structure::preset(Preset::Ethanol);
        let c0 = 0;
        let c1 = 1;
        let o2 = 2;

        // 1. Bond length: Fix C0, Move C1 Group -> C0 stays fixed, C1 AND O2 translate identically.
        let mut s = base.clone();
        let orig_c0 = s.atoms[c0].xyz;
        let orig_c1_o2 = s.measure_distance(c1, o2).unwrap();
        assert!(s.set_bond_length_with_modes(
            c0,
            c1,
            2.0,
            CoordMoveMode::Fixed,
            CoordMoveMode::Group
        ));
        assert!(len3(sub3(s.atoms[c0].xyz, orig_c0)) < 1e-9);
        assert!((s.measure_distance(c0, c1).unwrap() - 2.0).abs() < 1e-6);
        assert!((s.measure_distance(c1, o2).unwrap() - orig_c1_o2).abs() < 1e-6);

        // 2. Bond length: Move C0 Group, Fix C1 -> C1 & O2 stay fixed, C0 & its H's move.
        let mut s = base.clone();
        let orig_c1 = s.atoms[c1].xyz;
        assert!(s.set_bond_length_with_modes(
            c0,
            c1,
            2.0,
            CoordMoveMode::Group,
            CoordMoveMode::Fixed
        ));
        assert!(len3(sub3(s.atoms[c1].xyz, orig_c1)) < 1e-9);
        assert!((s.measure_distance(c0, c1).unwrap() - 2.0).abs() < 1e-6);

        // 3. Bond length: Group / Group (symmetric) -> both C0 and C1 move by equal half-shift.
        let mut s = base.clone();
        let d0 = s.measure_distance(c0, c1).unwrap();
        assert!(s.set_bond_length_with_modes(
            c0,
            c1,
            d0 + 0.4,
            CoordMoveMode::Group,
            CoordMoveMode::Group
        ));
        assert!((len3(sub3(s.atoms[c0].xyz, base.atoms[c0].xyz)) - 0.2).abs() < 1e-6);
        assert!((len3(sub3(s.atoms[c1].xyz, base.atoms[c1].xyz)) - 0.2).abs() < 1e-6);

        // 4. Bond length: Fix C0, Move C1 Atom only -> O2 does NOT move.
        let mut s = base.clone();
        let orig_o2 = s.atoms[o2].xyz;
        assert!(s.set_bond_length_with_modes(
            c0,
            c1,
            2.0,
            CoordMoveMode::Fixed,
            CoordMoveMode::Atom
        ));
        assert!(len3(sub3(s.atoms[o2].xyz, orig_o2)) < 1e-9);
        assert!((s.measure_distance(c0, c1).unwrap() - 2.0).abs() < 1e-6);

        // 5. Ring safety: editing C0-C1 in Benzene with Group mode must NOT drag C3..C5 around ring.
        let mut benz = Structure::preset(Preset::Benzene);
        let orig_c3 = benz.atoms[3].xyz;
        assert!(benz.set_bond_length_with_modes(
            0,
            1,
            1.7,
            CoordMoveMode::Fixed,
            CoordMoveMode::Group
        ));
        assert!(
            len3(sub3(benz.atoms[3].xyz, orig_c3)) < 1e-9,
            "ring bond stretch must fall back to moving only atom 1 without tearing ring"
        );

        // 6. Angle C0-C1-O2: Group / Group moves both ends symmetrically to exact target angle.
        let mut s = base.clone();
        assert!(s.set_bond_angle_deg_with_modes(
            c0,
            c1,
            o2,
            125.0,
            CoordMoveMode::Group,
            CoordMoveMode::Group
        ));
        assert!((s.measure_angle_deg(c0, c1, o2).unwrap() - 125.0).abs() < 1e-4);
        assert!(len3(sub3(s.atoms[c0].xyz, base.atoms[c0].xyz)) > 0.05);
        assert!(len3(sub3(s.atoms[o2].xyz, base.atoms[o2].xyz)) > 0.05);

        // 7. Dihedral H3-C0-C1-O2: Fix / Group rotates ALL of C1's substituents (O2 AND C1's H's)
        // together around C0-C1 while keeping C0's H3 fixed.
        let h_on_c0 = base
            .bonds
            .iter()
            .find_map(|b| {
                let o = if b.a == c0 {
                    b.b
                } else if b.b == c0 {
                    b.a
                } else {
                    return None;
                };
                (base.atoms[o].element == "H").then_some(o)
            })
            .unwrap();
        let h_on_c1 = base
            .bonds
            .iter()
            .find_map(|b| {
                let o = if b.a == c1 {
                    b.b
                } else if b.b == c1 {
                    b.a
                } else {
                    return None;
                };
                (base.atoms[o].element == "H").then_some(o)
            })
            .unwrap();
        let mut s = base.clone();
        let orig_o_h_dist = s.measure_distance(o2, h_on_c1).unwrap();
        assert!(s.set_dihedral_deg_with_modes(
            [h_on_c0, c0, c1, o2],
            120.0,
            CoordMoveMode::Fixed,
            CoordMoveMode::Group
        ));
        assert!((s.measure_dihedral_deg(h_on_c0, c0, c1, o2).unwrap() - 120.0).abs() < 1e-4);
        assert!(len3(sub3(s.atoms[h_on_c0].xyz, base.atoms[h_on_c0].xyz)) < 1e-9);
        assert!(
            (s.measure_distance(o2, h_on_c1).unwrap() - orig_o_h_dist).abs() < 1e-6,
            "rotating C1 group must keep rigid O-C1-H geometry intact"
        );
    }

    #[test]
    fn native_forcefield_clean_gaussview_and_materials_tools_work() {
        use super::compute::{
            BackendFamily, ForceFieldKind, quick_clean_geometry, run_native_forcefield,
        };
        use super::structure::{AdsorbateKind, AdsorbateSite, SolventKind};

        // 1. Native COSMolKit MMFF94s force field relaxes perturbed Ethanol & respects frozen atoms.
        let mut eth = Structure::preset(Preset::Ethanol);
        eth.atoms[0].frozen = true;
        let frozen_pos = eth.atoms[0].xyz;
        eth.atoms[2].xyz[0] += 0.35; // Stretch C-O
        let cfg = ComputeConfig {
            family: BackendFamily::ForceField,
            force_field: ForceFieldKind::Mmff94s,
            task: ComputeTask::GeometryOpt,
            ..ComputeConfig::default()
        };
        let ff_res = run_native_forcefield(&eth, &cfg).expect("native MMFF94s");
        assert!(ff_res.executed_backend.contains("Native MMFF94s"));
        assert!(ff_res.final_frame().unwrap().delta_e_ev < 0.0);
        let p0 = ff_res.final_frame().unwrap().coords[0];
        assert!(super::structure::len3(super::structure::sub3(p0, frozen_pos)) < 1e-6);

        // Quick Clean cleans distorted Ethanol cleanly in place.
        let msg = quick_clean_geometry(&mut eth).expect("quick clean");
        assert!(msg.contains("Cleaned"));

        // 2. GaussView Duplicate, Point-Group Symmetry, Stereocenter Inversion, ModRedundant + MAGMOM.
        let mut benz = Structure::preset(Preset::Benzene);
        assert_eq!(benz.detect_point_group(0.05), "D6h");
        benz.atoms[0].xyz[2] += 0.06;
        let pg = benz.symmetrize(0.15);
        assert!(pg == "D6h" || pg == "D2h" || pg == "C2v" || pg == "Cs");
        let dup = benz.duplicate_atoms(&[0, 1, 6, 7], [3.0, 0.0, 0.0]);
        assert_eq!(dup.len(), 4);
        assert_eq!(benz.atoms.len(), 16);

        // Chiral inversion on tetrahedral CHBrClF flips signed volume of the 4 neighbors.
        let mut chiral = Structure::empty();
        let c0 = chiral
            .place_element_fragment(
                "C",
                super::structure::ElementGeometry::Tetrahedral,
                super::structure::ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
            )
            .unwrap();
        chiral.atoms[1].element = "F".into();
        chiral.atoms[2].element = "Cl".into();
        chiral.atoms[3].element = "Br".into();
        let signed_vol = |st: &Structure| -> f64 {
            let v1 = super::structure::sub3(st.atoms[1].xyz, st.atoms[c0].xyz);
            let v2 = super::structure::sub3(st.atoms[2].xyz, st.atoms[c0].xyz);
            let v3 = super::structure::sub3(st.atoms[3].xyz, st.atoms[c0].xyz);
            super::structure::dot3(v1, super::structure::cross3(v2, v3))
        };
        let v_before = signed_vol(&chiral);
        chiral
            .invert_stereocenter(c0)
            .expect("invert chiral center");
        let v_after = signed_vol(&chiral);
        assert!(v_before * v_after < 0.0, "chirality must invert sign");

        // Methane (4 identical H neighbors) must NOT be treated as a stereocenter.
        let mut methane = Structure::empty();
        let ch4_c = methane
            .place_element_fragment(
                "C",
                super::structure::ElementGeometry::Tetrahedral,
                super::structure::ElementPlacement::EmptySpace([0.0, 0.0, 0.0]),
            )
            .unwrap();
        assert!(!methane.is_tetrahedral_stereocenter(ch4_c));
        assert!(methane.invert_stereocenter(ch4_c).is_err());

        // ModRedundant scan + isotope in Gaussian: must produce valid `Opt=(ModRedundant,Tight)` (NO `=Tight` typo)
        // and drop `Freq` when a relaxed PES `S` scan is present.
        chiral.atoms[4].isotope = Some(2);
        chiral.atoms[0].magmom = 2.0;
        assert!(chiral.set_internal_scan(&[0, 1], 8, 0.05));
        let gjf = generate_files(
            &chiral,
            &InputConfig {
                format: InputFormat::Gaussian,
                ..InputConfig::default()
            },
            &ComputeConfig::default(),
        )
        .expect("gaussian");
        let route_line = gjf[0]
            .text
            .lines()
            .find(|l| l.starts_with('#'))
            .expect("route line");
        assert_eq!(
            route_line,
            "#p B3LYP/6-311+G(d,p) Opt=(ModRedundant,Tight) SCF=Tight"
        );
        assert!(gjf[0].text.contains("H(Iso=2)"));
        assert!(gjf[0].text.contains("B 1 2 S 8 0.0500"));

        // Freeze-only ModRedundant also omits `Freq` (constrained geometries are not unconstrained stationary points).
        chiral.constraints.clear();
        assert!(chiral.toggle_internal_freeze(&[0, 1]));
        let gjf_freeze = generate_files(
            &chiral,
            &InputConfig {
                format: InputFormat::Gaussian,
                ..InputConfig::default()
            },
            &ComputeConfig::default(),
        )
        .expect("gaussian freeze");
        let freeze_route = gjf_freeze[0]
            .text
            .lines()
            .find(|l| l.starts_with('#'))
            .expect("freeze route");
        assert_eq!(
            freeze_route,
            "#p B3LYP/6-311+G(d,p) Opt=(ModRedundant,Tight) SCF=Tight"
        );

        // ASE FixInternals uses `None` targets and adds `mic=True` on periodic systems.
        let mut periodic_c = Structure::preset(Preset::Pt111Slab);
        assert!(periodic_c.toggle_internal_freeze(&[12, 13]));
        let ase_files = generate_files(
            &periodic_c,
            &InputConfig {
                format: InputFormat::AseMlip,
                ..InputConfig::default()
            },
            &ComputeConfig::default(),
        )
        .expect("ase periodic");
        assert!(ase_files[0].text.contains("[None, [12, 13]]"));
        assert!(ase_files[0].text.contains("mic=True"));

        // Ring-bond dihedral on Caffeine (O#10–C#2–N#3–C#13) rotates the whole –CH3 methyl intact.
        let mut caf_dih = Structure::preset(Preset::Caffeine);
        let ch_before: Vec<(usize, f64)> = caf_dih
            .bonds
            .iter()
            .filter_map(|b| {
                if b.a == 12 {
                    Some(b.b)
                } else if b.b == 12 {
                    Some(b.a)
                } else {
                    None
                }
            })
            .filter(|&n| caf_dih.atoms[n].element == "H")
            .map(|h| (h, caf_dih.measure_distance(12, h).unwrap()))
            .collect();
        assert_eq!(ch_before.len(), 3, "C#13 on Caffeine is a –CH3 methyl");
        assert!(caf_dih.set_dihedral_deg_with_modes(
            [9, 1, 2, 12],
            45.0,
            super::CoordMoveMode::Fixed,
            super::CoordMoveMode::Group,
        ));
        for (h, d0) in ch_before {
            let d1 = caf_dih.measure_distance(12, h).unwrap();
            assert!(
                (d1 - d0).abs() < 1e-6,
                "ring-bond dihedral must keep methyl C–H intact ({d0} vs {d1})"
            );
        }

        let vasp = generate_files(
            &chiral,
            &InputConfig {
                format: InputFormat::Vasp,
                ..InputConfig::default()
            },
            &ComputeConfig::default(),
        )
        .expect("vasp");
        assert!(vasp[1].text.contains("ISPIN  = 2"));
        assert!(vasp[1].text.contains("MAGMOM ="));

        // 3. Materials Studio: Adsorbate Placer (CO keeps triple bond order 3), Periodic Coordination CN=6,
        //    Miller plane polygon, Doping, Vacancy, Interstitial, Solvation, and strict extXYZ parser.
        let mut slab = Structure::preset(Preset::Pt111Slab);
        let before_n = slab.atoms.len();
        let added = slab
            .place_adsorbate_on_slab(AdsorbateSite::Hollow, AdsorbateKind::Co, 1.95, 0.0)
            .expect("place *CO on hollow site");
        assert_eq!(added.len(), 2);
        assert_eq!(slab.atoms.len(), before_n + 2);
        let co_bond = slab
            .bonds
            .iter()
            .find(|b| b.connects(added[0], added[1]))
            .expect("C-O bond");
        assert_eq!(
            co_bond.order, 3,
            "adsorbate *CO must retain triple bond order 3"
        );

        let mut bulk = Structure::preset(Preset::CsPbI3Perovskite);
        // Image-aware periodic coordination: Pb (#1) has 6 octahedral I neighbors at 3.145 Å.
        let pb_idx = bulk.atoms.iter().position(|a| a.element == "Pb").unwrap();
        let pb_cn = bulk.atom_coordination_summary(pb_idx).unwrap();
        assert!(
            pb_cn.contains("CN = 6"),
            "expected CN = 6 for Pb in CsPbI3, got {pb_cn}"
        );
        assert!(
            pb_cn.contains("I×6"),
            "expected I×6 for Pb in CsPbI3, got {pb_cn}"
        );
        let poly = bulk.miller_plane_polygon(1, 1, 1).expect("(111) plane");
        assert!(poly.len() >= 3);

        // Strict extXYZ parser: ignores `vel:R:3` (never treats velocities as forces) and rejects species mismatch.
        let vel_xyz = "2\nProperties=species:S:1:pos:R:3:vel:R:3 energy=-1.0\nH 0 0 0 9 9 9\nH 0 0 0.74 8 8 8\n2\nProperties=species:S:1:pos:R:3:vel:R:3 energy=-1.1\nH 0 0 0 1 1 1\nH 0 0 0.75 2 2 2\n";
        let (_, vel_frames) = Structure::parse_multiframe_xyz("vel.extxyz", vel_xyz)
            .expect("parse vel extxyz")
            .expect("2 frames");
        assert!(vel_frames[0].fmax_ev_a.is_none());
        let bad_species_xyz =
            "2\nenergy=-1.0\nH 0 0 0\nH 0 0 0.74\n2\nenergy=-1.1\nH 0 0 0\nO 0 0 0.75\n";
        assert!(Structure::parse_multiframe_xyz("bad.xyz", bad_species_xyz).is_err());
        bulk.bake_supercell([2, 2, 2]).unwrap();
        assert_eq!(bulk.substitute_doping("Pb", "Sn", 2).unwrap(), 2);
        assert_eq!(bulk.atoms.iter().filter(|a| a.element == "Sn").count(), 2);
        let before_vac = bulk.atoms.len();
        bulk.create_vacancy("I").unwrap();
        assert_eq!(bulk.atoms.len(), before_vac - 1);
        let inter = bulk.insert_interstitial("Li").unwrap();
        assert_eq!(bulk.atoms[inter].element, "Li");

        let mut box_s = Structure::empty();
        let packed = box_s
            .pack_solvent(SolventKind::Water, 4)
            .expect("pack 4 H2O");
        assert_eq!(packed, 4);
        assert_eq!(box_s.atoms.len(), 12);
        assert!(box_s.steric_clashes().is_empty());

        // 4. Multi-frame ExtXYZ trajectory import.
        let traj_xyz = "\
2
energy=-10.0
H 0.0 0.0 0.0 0.0 0.0 0.2
H 0.0 0.0 0.9 0.0 0.0 -0.2
2
energy=-10.4
H 0.0 0.0 0.0 0.0 0.0 0.01
H 0.0 0.0 0.74 0.0 0.0 -0.01
";
        let (ts, frames) = Structure::parse_multiframe_xyz("h2_traj.extxyz", traj_xyz)
            .expect("traj ok")
            .expect("traj frames");
        assert_eq!(ts.atoms.len(), 2);
        assert_eq!(frames.len(), 2);
        assert!((frames[1].delta_e_ev - (-0.4)).abs() < 1e-6);
    }

    #[test]
    fn full_frequency_stationarity_includes_forces_on_frozen_atoms() {
        use super::compute::{forces_from_gradient, stationary_for_thermochemistry};
        let mut structure = Structure::empty();
        structure.add_atom("O", [0.0; 3], None);
        structure.add_atom("H", [1.3, 0.0, 0.0], None);
        structure.add_atom("H", [-0.25, 0.95, 0.0], None);
        structure.atoms[0].frozen = true;
        structure.atoms[1].frozen = true;
        let gradient = [[-0.01, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0; 3]];
        let (_, movable) = forces_from_gradient(&structure, ComputeTask::GeometryOpt, &gradient);
        let (_, full) = forces_from_gradient(&structure, ComputeTask::Frequencies, &gradient);
        assert_eq!(movable, Some(0.0));
        assert!(full.is_some());
        assert!(!stationary_for_thermochemistry(full));
        assert!(!stationary_for_thermochemistry(None));
        assert!(stationary_for_thermochemistry(Some(0.0)));
    }

    #[test]
    fn background_clean_and_compute_reach_studio_without_switching_tabs() {
        use crate::app::{
            Message,
            results::{self, Modal, Owner},
        };
        let (mut app, _) = crate::app::App::new();
        let drawing = app.tab.id;
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let id = app.tab.id;
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.clean_running = true;
        let result = Message::Studio3d(super::Action::CleanFinished(
            id,
            studio.clean_job_id,
            studio.geometry_state_id,
            false,
            Err("Canceled".into()),
        ));
        assert_eq!(results::async_result(&result), Some(Owner::Document));
        for modal in [
            Modal::AtomText,
            Modal::Preview,
            Modal::Optimization,
            Modal::UpdatesDialog,
        ] {
            assert!(results::admitted(modal, &result));
        }
        app.select_tab(app.tab_index(drawing).unwrap());
        let _ = app.update(Message::Tab(id, Box::new(result)));
        assert_eq!(app.tab.id, drawing);
        let studio = app.studio3d_for_tab_mut(id).unwrap();
        assert!(!studio.clean_running);

        studio.compute_running = true;
        let result = Message::Studio3d(super::Action::ComputeFinished(
            id,
            studio.compute_job_id,
            studio.geometry_state_id,
            false,
            Err("Calculation canceled".into()),
        ));
        let _ = app.update(Message::Tab(id, Box::new(result)));
        assert_eq!(app.tab.id, drawing);
        let studio = app.studio3d_for_tab_mut(id).unwrap();
        assert!(!studio.compute_running);
        assert_eq!(studio.status, "Calculation canceled");
    }

    #[test]
    fn opening_the_studio_inspector_does_not_start_the_drawing_assistant() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        app.inspector_tab = crate::app::InspectorTab::Assistant;
        app.inspector_open = false;
        assert_eq!(app.toggle_inspector().units(), 0);
        assert!(app.inspector_open);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn studio_jobs_use_current_worker_preferences() {
        let (mut app, _) = crate::app::App::new();
        app.appearance.mlip.low_memory = true;
        app.xtb.settings.threads = 3;
        let cfg = app.studio3d_job_settings(ComputeConfig::default());
        assert!(cfg.low_memory);
        assert_eq!(cfg.threads, 3);
    }

    #[test]
    fn element_change_at_fixed_positions_creates_an_independent_2d_model() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let studio_index = app.tab_index(app.tab.id).unwrap();
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.structure.add_atom("C", [0.0; 3], None);
        studio.structure.add_atom("O", [1.2, 0.0, 0.0], Some(0));
        let _ = app.studio3d_action(super::Action::SendTo2d);
        let original = app.tab.doc.models[0].frame_sources();
        app.select_tab(studio_index);
        app.tab.studio3d.as_mut().unwrap().structure.atoms[1].element = "N".into();
        let _ = app.studio3d_action(super::Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_eq!(app.tab.doc.models[0].frame_sources(), original);
        let added = &app.tab.doc.models[1];
        assert_ne!(added.frame_sources(), original);
        assert!(added.panels.is_empty() && added.surface.is_none());
    }

    #[test]
    fn second_send_to_2d_preserves_frame_order_display_and_reparents_hydrogens() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let mut interleaved = Structure::empty();
        interleaved.name = "InterleavedEthane".into();
        let c1 = interleaved.add_atom("C", [0.0, 0.0, 0.0], None);
        let h1 = interleaved.add_atom("H", [-0.6, 0.8, 0.0], Some(c1));
        let c2 = interleaved.add_atom("C", [1.54, 0.0, 0.0], Some(c1));
        let _h2 = interleaved.add_atom("H", [2.14, 0.8, 0.0], Some(c2));
        if let Some(st) = app.tab.studio3d.as_deref_mut() {
            st.structure = interleaved;
        }
        let studio_tab_idx = app.tab_index(app.tab.id).unwrap();
        let _ = app.studio3d_action(super::Action::SendTo2d);
        assert_eq!(app.tab.untitled_name.as_deref(), Some("InterleavedEthane"));
        assert_eq!(app.tab.doc.models.len(), 1);
        assert_eq!(
            app.tab.doc.models[0].display,
            reshiki::models3d::Display::TwoD
        );
        let c1_doc_id = app.tab.doc.models[0].atoms[0].id;
        let c2_doc_id = app.tab.doc.models[0].atoms[1].id;
        assert_eq!(app.tab.doc.models[0].hydrogens[0].parent, c1_doc_id);

        use reshiki::models3d::surface::{Figure, OrbitalRef, Panel};
        let figure = Figure {
            orbital: OrbitalRef {
                result: "orbital".into(),
                spin: reshiki::qcdata::Spin::Alpha,
                index: 0,
                localized: false,
            },
            iso: 0.04,
            look: Default::default(),
            snapshot: None,
        };
        app.tab.doc.models[0].surface = Some(figure.clone());
        app.tab.doc.models[0].panels.push(Panel {
            figure,
            caption: "HOMO".into(),
        });
        app.select_tab(studio_tab_idx);
        let _ = app.studio3d_action(super::Action::SendTo2d);
        assert_eq!(app.tab.doc.models[0].panels.len(), 1);
        assert!(app.tab.doc.models[0].surface.is_some());

        // Edit coordinates AND reparent H1 from C1 to C2 in 3D, then send a second time.
        app.select_tab(studio_tab_idx);
        if let Some(st) = app.tab.studio3d.as_deref_mut() {
            st.structure.atoms[c2].xyz = [1.62, 0.1, 0.2];
            st.structure.atoms[h1].xyz = [1.95, 0.9, 0.1];
            st.structure.bonds.retain(|b| !b.connects(c1, h1));
            st.structure.set_bond_order(c2, h1, 1);
        }
        let _ = app.studio3d_action(super::Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1);
        assert_eq!(
            app.tab.doc.models[0].display,
            reshiki::models3d::Display::TwoD
        );
        assert!(app.tab.doc.models[0].panels.is_empty());
        assert!(app.tab.doc.models[0].surface.is_none());
        let pos_after = app.tab.doc.models[0].frame_positions();
        assert_eq!(app.tab.doc.models[0].atoms.len(), 2);
        assert_eq!(app.tab.doc.models[0].hydrogens.len(), 2);
        assert_eq!(pos_after.len(), 4);
        assert!((pos_after[1][0] - 1.62).abs() < 1e-4);
        assert!((pos_after[2][0] - 1.95).abs() < 1e-4);
        assert_eq!(
            app.tab.doc.models[0].hydrogens[0].parent, c2_doc_id,
            "reparented implicit hydrogen must update its parent ID in the linked 2D model"
        );
    }

    #[test]
    fn adsorbate_placer_avoids_existing_adsorbates_and_errors_when_full() {
        // Pt(111)+CO already has a top *CO at atom index 12 (C) and 13 (O).
        let mut slab = Structure::preset(Preset::Pt111Slab);
        let cell = slab.cell.unwrap();
        let existing_c = slab.atoms[12].xyz;
        let added = slab
            .place_adsorbate_on_slab(
                super::AdsorbateSite::Bridge,
                super::AdsorbateKind::Co,
                1.95,
                0.0,
            )
            .expect("bridge *CO on Pt(111)+CO must choose a non-clashing bridge site");
        let new_c = slab.atoms[added[0]].xyz;
        let cc_dist = super::structure::len3(cell.minimum_image(existing_c, new_c));
        assert!(
            cc_dist >= 2.15,
            "new bridge *CO must clear existing top *CO by >= 2.15 Å, got {cc_dist:.2} Å"
        );

        // Keep placing Top *CO until all 4 top Pt sites are occupied; the 4th placement (since 1 is
        // already occupied) must fail cleanly rather than silently overlapping an occupied site.
        let mut filled = Structure::preset(Preset::Pt111Slab);
        let mut ok_count = 0;
        let mut err_seen = false;
        for _ in 0..6 {
            match filled.place_adsorbate_on_slab(
                super::AdsorbateSite::Top,
                super::AdsorbateKind::Co,
                1.95,
                0.0,
            ) {
                Ok(_) => ok_count += 1,
                Err(msg) => {
                    assert!(msg.contains("occupied or clash"));
                    err_seen = true;
                    break;
                }
            }
        }
        assert!(ok_count >= 1, "at least one free top site should succeed");
        assert!(
            err_seen,
            "once all top sites are occupied, placement must return an error"
        );
    }

    #[test]
    fn separate_molecular_and_periodic_mlip_models_auto_switch_and_filter() {
        use super::compute::MlipModel;

        let mol_opts = MlipModel::options_for(false);
        let pbc_opts = MlipModel::options_for(true);
        assert!(mol_opts.contains(&MlipModel::OrbMolV2Fp16));
        assert!(pbc_opts.contains(&MlipModel::OrbV3Omat));
        assert!(
            !pbc_opts.contains(&MlipModel::OrbMolV2Fp16)
                && !pbc_opts.contains(&MlipModel::OrbMolV2Fp32),
            "molecular-only OrbMol-v2 must not appear in periodic model options"
        );

        let mut cfg = ComputeConfig::default();
        let mol = Structure::preset(Preset::Caffeine);
        let slab = Structure::preset(Preset::Pt111Slab);

        // User chooses different MLIPs for molecules vs periodic cells
        cfg.set_mlip_model_for(MlipModel::OrbMolV2Fp16, false);
        cfg.set_mlip_model_for(MlipModel::OrbV3Omat, true);

        cfg.sync_for_structure(&slab);
        assert_eq!(cfg.mlip_model, MlipModel::OrbV3Omat);
        assert!(cfg.mlip_model.supports_periodic());
        assert!(
            cfg.unavailability_reason(true, false).is_none()
                || cfg.mlip_model.installed_checkpoint().is_none()
        );

        cfg.sync_for_structure(&mol);
        assert_eq!(cfg.mlip_model, MlipModel::OrbMolV2Fp16);
        assert!(!cfg.mlip_model.supports_periodic());

        // Switching back to periodic restores the periodic MLIP automatically
        cfg.sync_for_structure(&slab);
        assert_eq!(cfg.mlip_model, MlipModel::OrbV3Omat);
    }

    #[test]
    fn ordered_picking_double_click_reverse_and_frozen_protection() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Caffeine),
            Some(Preset::Caffeine),
            None,
            [1, 1, 1],
        );

        // Shift/Cmd additive picking preserves order and toggles in place
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Viewport(super::ViewportEvent::ClickAtom {
                index: 2,
                additive: false,
                alt: false,
            }),
        );
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Viewport(super::ViewportEvent::ClickAtom {
                index: 5,
                additive: true,
                alt: false,
            }),
        );
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Viewport(super::ViewportEvent::ClickAtom {
                index: 7,
                additive: true,
                alt: false,
            }),
        );
        assert_eq!(studio.selection, vec![2, 5, 7]);

        // Toggle middle atom off
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Viewport(super::ViewportEvent::ClickAtom {
                index: 5,
                additive: true,
                alt: false,
            }),
        );
        assert_eq!(studio.selection, vec![2, 7]);

        // Reverse order
        super::handle_studio_local_action(&mut studio, super::Action::ReverseSelection);
        assert_eq!(studio.selection, vec![7, 2]);

        // Additive click on empty space does not wipe selection
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Viewport(super::ViewportEvent::ClickEmpty {
                world: [0.0, 0.0, 0.0],
                snap_anchor: None,
                additive: true,
            }),
        );
        assert_eq!(studio.selection, vec![7, 2]);

        // Frozen atoms cannot be dragged or moved by internal-coordinate edits
        studio.structure.atoms[0].frozen = true;
        studio.structure.atoms[1].frozen = true;
        let p0 = studio.structure.atoms[0].xyz;
        let p1 = studio.structure.atoms[1].xyz;
        studio.selection = vec![0];
        super::handle_studio_local_action(
            &mut studio,
            super::Action::Viewport(super::ViewportEvent::DragAtom {
                index: 0,
                delta_world: [1.0, 0.0, 0.0],
            }),
        );
        assert_eq!(studio.structure.atoms[0].xyz, p0);
        assert!(studio.status.contains("frozen"));

        let moved = studio.structure.set_bond_length_with_modes(
            0,
            1,
            2.2,
            super::CoordMoveMode::Group,
            super::CoordMoveMode::Group,
        );
        assert!(
            !moved,
            "bond edit must refuse when both endpoints are frozen"
        );
        assert_eq!(studio.structure.atoms[0].xyz, p0);
        assert_eq!(studio.structure.atoms[1].xyz, p1);
    }

    #[test]
    fn smart_select_covers_groups_rings_slab_layers_and_graph_ops() {
        use super::SmartSelectKind;

        let caf = Structure::preset(Preset::Caffeine);
        // Pick a methyl hydrogen (connected to a methyl carbon hanging off the xanthine ring)
        let h_idx = caf
            .atoms
            .iter()
            .position(|a| a.element == "H")
            .expect("caffeine has hydrogens");
        let (group, _) = caf
            .smart_select(&[h_idx], SmartSelectKind::Group)
            .expect("methyl group");
        assert!(
            group.len() <= 5 && group.contains(&h_idx),
            "methyl group should select methyl branch, got {group:?}"
        );
        let (mol, _) = caf
            .smart_select(&[h_idx], SmartSelectKind::Molecule)
            .expect("whole caffeine molecule");
        assert_eq!(mol.len(), caf.atoms.len());

        let (grown, _) = caf
            .smart_select(&[h_idx], SmartSelectKind::Grow)
            .expect("grow");
        assert!(grown.len() > 1);
        let (inv, _) = caf
            .smart_select(&[h_idx], SmartSelectKind::Invert)
            .expect("invert");
        assert_eq!(inv.len(), caf.atoms.len() - 1);

        // Slab smart select: Layer, LayersBelow, and Adsorbate on Pt(111)+CO
        let slab = Structure::preset(Preset::Pt111Slab);
        let (ads, _) = slab
            .smart_select(&[12], SmartSelectKind::Adsorbate)
            .expect("select CO adsorbate");
        assert_eq!(ads.len(), 2, "CO adsorbate should be 2 atoms, got {ads:?}");
        assert!(ads.iter().all(|&i| slab.atoms[i].element != "Pt"));

        // Pick a middle-layer Pt atom (index 4 is in layer 2 of the 3-layer 2x2 Pt slab)
        let (layer, _) = slab
            .smart_select(&[4], SmartSelectKind::Layer)
            .expect("select single Pt slab layer");
        assert_eq!(layer.len(), 4, "2x2 Pt(111) layer has 4 Pt atoms");
        let (below, _) = slab
            .smart_select(&[4], SmartSelectKind::LayersBelow)
            .expect("select Pt layer and layers below");
        assert_eq!(
            below.len(),
            8,
            "layer 2 + bottom layer 1 of 2x2 Pt slab should be 8 atoms, got {}",
            below.len()
        );
    }

    #[test]
    fn relax_after_edit_holds_the_bond_and_moves_its_defining_atoms() {
        let mut caf = Structure::preset(Preset::Caffeine);
        // Stretch a C-N bond slightly and freeze an unrelated atom
        let bond = caf.bonds[0];
        let (a, b) = (bond.a, bond.b);
        let frozen_idx = (0..caf.atoms.len())
            .find(|&i| i != a && i != b)
            .expect("other atom");
        caf.atoms[frozen_idx].frozen = true;
        assert!(caf.set_bond_length_with_modes(
            a,
            b,
            1.75,
            super::CoordMoveMode::Fixed,
            super::CoordMoveMode::Group,
        ));
        let target_a = caf.atoms[a].xyz;
        let target_b = caf.atoms[b].xyz;
        let target_frozen = caf.atoms[frozen_idx].xyz;

        let cancel = reshiki_xtb_worker::client::Cancel::default();
        let cancel_flag = std::sync::atomic::AtomicBool::new(false);
        let cfg = ComputeConfig {
            family: super::compute::BackendFamily::ForceField,
            force_field: super::compute::ForceFieldKind::Mmff94s,
            ..ComputeConfig::default()
        };
        let outcome = super::compute::run_relax_after_edit_cancellable(
            &caf,
            super::compute::InternalConstraint::Bond { a, b },
            &cfg,
            &cancel,
            &cancel_flag,
        )
        .expect("constrained relax should succeed");
        let movement = caf.distance_between(outcome.coords[a], target_a)
            + caf.distance_between(outcome.coords[b], target_b);
        assert!(movement > 1e-4);
        let distance = caf.distance_between(outcome.coords[a], outcome.coords[b]);
        assert!((distance - 1.75).abs() < 1e-6);
        assert_eq!(outcome.coords[frozen_idx], target_frozen);
        assert_eq!(outcome.internal_constraint_count, 1);
        assert_eq!(outcome.held_frozen, 1);
    }
    #[test]
    fn normal_mode_playback_pauses_without_editing_structure() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Ethanol));
        let tab = app.tab.id;
        let original = {
            let studio = app.tab.studio3d.as_mut().unwrap();
            studio.page = super::InspectorPage::Compute;
            let mut result = run_local_calculation(
                &studio.structure,
                &ComputeConfig {
                    task: ComputeTask::SinglePoint,
                    ..ComputeConfig::default()
                },
            );
            result.task = ComputeTask::Frequencies;
            result.modes.push(super::compute::VibrationalMode {
                freq_cm1: -25.0,
                ir_intensity_km_mol: Some(12.0),
                displacements: vec![[0.1, 0.0, 0.0]; studio.structure.atoms.len()],
            });
            studio.compute_result = Some(result);
            studio.structure.atoms.clone()
        };
        let _ = app.studio3d_action(super::Action::ToggleModeAnimation);
        let start = iced::time::Instant::now();
        let _ = app.studio3d_action(super::Action::ModeTick(tab, start));
        let later = start + std::time::Duration::from_millis(50);
        let _ = app.studio3d_action(super::Action::ModeTick(tab, later));
        let phase = app.tab.studio3d.as_ref().unwrap().mode_phase;
        assert!(phase > 0.0);
        let _ = app.studio3d_action(super::Action::ToggleModeAnimation);
        let _ = app.studio3d_action(super::Action::ModeTick(tab, later));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!((studio.mode_phase - phase).abs() < f64::EPSILON);
        assert_eq!(studio.structure.atoms, original);
        let _view = app.studio3d_body().expect("vibrational modes card");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn relaxed_scan_records_each_increment_and_holds_other_constraints() {
        let mut structure = Structure::empty();
        structure.add_atom("O", [0.0, 0.0, 0.0], None);
        structure.add_atom("H", [0.96, 0.0, 0.0], None);
        structure.add_atom("H", [-0.24, 0.93, 0.0], None);
        structure.detect_bonds();
        structure.atoms[0].frozen = true;
        let original = structure.clone();
        let held_length = structure.measure_distance(0, 2).unwrap();
        structure
            .constraints
            .push(super::structure::InternalConstraint {
                atoms: vec![0, 2],
                scan: None,
            });
        let scan = super::structure::InternalConstraint {
            atoms: vec![0, 1],
            scan: Some((2, 0.05)),
        };
        let cancel = reshiki_xtb_worker::client::Cancel::default();
        let flag = std::sync::atomic::AtomicBool::new(false);
        let config = ComputeConfig {
            family: super::compute::BackendFamily::ForceField,
            force_field: super::compute::ForceFieldKind::Uff,
            ..ComputeConfig::default()
        };
        let result = super::compute::run_relaxed_scan_cancellable(
            &structure, &scan, &config, &cancel, &flag,
        )
        .unwrap();
        assert_eq!(result.frames.len(), 3);
        for (i, frame) in result.frames.iter().enumerate() {
            let target = 0.96 + 0.05 * i as f64;
            assert_eq!(frame.scan_value, Some(target));
            assert_eq!(frame.scan_unit.as_deref(), Some("Å"));
            assert_eq!(frame.coords[0], original.atoms[0].xyz);
            assert!(
                (structure.distance_between(frame.coords[0], frame.coords[1]) - target).abs()
                    < 1e-6
            );
            assert!(
                (structure.distance_between(frame.coords[0], frame.coords[2]) - held_length).abs()
                    < 1e-6
            );
            assert!(
                (frame.delta_e_ev - (frame.energy_ev - result.frames[0].energy_ev)).abs() < 1e-12
            );
        }
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            super::compute::run_relaxed_scan_cancellable(
                &structure, &scan, &config, &cancel, &flag
            )
            .unwrap_err(),
            "Canceled"
        );
    }

    #[test]
    fn native_cell_opt_and_md_availability_gate_correctly() {
        let mut cfg = ComputeConfig {
            family: super::compute::BackendFamily::Mlip,
            mlip_model: super::compute::MlipModel::OrbV3Omat,
            task: ComputeTask::CellOpt,
            ..ComputeConfig::default()
        };
        // CellOpt requires periodic unit cell.
        assert!(cfg.unavailability_reason(false, false).is_some());
        // With periodic cell, Orb-v3 OMat is no longer blocked by task (only by missing weights if uninstalled).
        if cfg.mlip_model.installed_checkpoint().is_some() {
            assert!(cfg.unavailability_reason(true, false).is_none());
        } else {
            assert_eq!(
                cfg.unavailability_reason(true, false),
                Some("Model weights required.")
            );
        }
        // Native NVT MD is rejected for ForceField and Local preview, but allowed for native xTB.
        cfg.task = ComputeTask::MolecularDynamics;
        cfg.family = super::compute::BackendFamily::ForceField;
        assert!(cfg.unavailability_reason(false, false).is_some());
        assert!(cfg.unavailability_reason(false, true).is_some());
        cfg.family = super::compute::BackendFamily::Xtb;
        if reshiki_xtb_worker::INCLUDED {
            assert!(cfg.unavailability_reason(false, false).is_none());
        }
        assert!(cfg.unavailability_reason(false, true).is_some());
    }

    #[test]
    fn materials3d_studio_actions_reduce_sites_interface_and_kabsch_align() {
        let (mut app, _) = crate::app::App::new();
        let _ = app.studio3d_action(super::Action::OpenNewTab);
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Pt111Slab));
        let c_before = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .structure
            .cell
            .unwrap()
            .vectors[2];
        // Shear cell slightly then Minkowski-reduce it; slab must preserve c and C≡O triple bond.
        {
            let studio = app.tab.studio3d.as_mut().unwrap();
            let lat = studio.structure.cell.as_mut().unwrap();
            let a = lat.vectors[0];
            lat.vectors[1][0] += 2.0 * a[0];
            lat.vectors[1][1] += 2.0 * a[1];
            lat.vectors[1][2] += 2.0 * a[2];
        }
        let b_before = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .structure
            .cell
            .unwrap()
            .parameters()[1];
        let _ = app.studio3d_action(super::Action::ReduceCellMinkowski);
        let reduced_struct = &app.tab.studio3d.as_ref().unwrap().structure;
        let b_after = reduced_struct.cell.unwrap().parameters()[1];
        assert!(
            b_after < b_before - 0.1,
            "Minkowski should shorten b ({b_before} -> {b_after})"
        );
        assert_eq!(
            reduced_struct.cell.unwrap().vectors[2],
            c_before,
            "Slab reduction must preserve vacuum vector c"
        );
        assert!(
            reduced_struct.bonds.iter().any(|b| b.order == 3),
            "Reduce must preserve authored C≡O triple bond order"
        );

        // Site placement must reject clashing low height (0.8 Å) and non-finite tilt.
        {
            let studio = app.tab.studio3d.as_mut().unwrap();
            let site0 = studio.structure.enumerated_adsorption_sites(0.8)[0].clone();
            assert!(
                studio
                    .structure
                    .place_adsorbate_at_position(
                        site0.position,
                        site0.normal,
                        super::structure::AdsorbateKind::Co,
                        0.0
                    )
                    .is_err(),
                "0.8 Å Pt-C contact must be rejected as a clash"
            );
            let site_ok = studio.structure.enumerated_adsorption_sites(1.95)[0].clone();
            assert!(
                studio
                    .structure
                    .place_adsorbate_at_position(
                        site_ok.position,
                        site_ok.normal,
                        super::structure::AdsorbateKind::Co,
                        f64::NAN
                    )
                    .is_err(),
                "NaN tilt must be rejected"
            );
        }

        // Toggle adsorption sites and click a free site to place adsorbate cleanly.
        let n_before = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
        let _ = app.studio3d_action(super::Action::ToggleAdsorptionSites);
        assert!(app.tab.studio3d.as_ref().unwrap().show_adsorption_sites);
        let free_idx = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .structure
            .enumerated_adsorption_sites(1.95)
            .iter()
            .position(|s| !s.occupied)
            .unwrap();
        let _ = app.studio3d_action(super::Action::Viewport(
            super::viewport::ViewportEvent::ClickAdsorptionSite(free_idx),
        ));
        assert!(app.tab.studio3d.as_ref().unwrap().structure.atoms.len() > n_before);

        // Build heterojunction interface from default Pt(111) + TiO2(001) pair via Zur-McGill!
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Pt111Slab));
        let _ = app.studio3d_action(super::Action::BuildInterfaceSlab);
        let iface = &app.tab.studio3d.as_ref().unwrap().structure;
        assert_eq!(
            iface.space_group.as_deref(),
            Some("Interface"),
            "Default Pt(111)/TiO2(001) interface must succeed: {}",
            app.tab.studio3d.as_ref().unwrap().status
        );
        assert!(iface.atoms.iter().any(|a| a.element == "Pt"));
        assert!(iface.atoms.iter().any(|a| a.element == "Ti"));

        // Kabsch-align a rotated trajectory frame back to frame 0 orientation AND rotate forces!
        let _ = app.studio3d_action(super::Action::LoadPreset(Preset::Caffeine));
        {
            let studio = app.tab.studio3d.as_mut().unwrap();
            let coords0: Vec<[f64; 3]> = studio.structure.atoms.iter().map(|a| a.xyz).collect();
            // Rotate frame 1 by +90° around Z + translate; rotate its force vector by the same +90°.
            let coords1: Vec<[f64; 3]> = coords0
                .iter()
                .map(|p| [-p[1] + 5.0, p[0] - 2.0, p[2] + 1.0])
                .collect();
            let forces1: Vec<[f64; 3]> = vec![[0.0, 1.0, 0.0]; coords0.len()];
            let make_frame = |coords, forces| super::compute::TrajectoryFrame {
                energy_ev: 0.0,
                delta_e_ev: 0.0,
                fmax_ev_a: Some(0.01),
                fmax_comp_ev_a: None,
                pressure_gpa: None,
                stress_max_gpa: None,
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords,
                cell: None,
                forces,
            };
            studio.compute_result = Some(super::compute::ComputeResult {
                executed_backend: "Test".into(),
                target_engine: "Test".into(),
                task: ComputeTask::GeometryOpt,
                fmax_target: 0.05,
                smax_target_gpa: None,
                fmax_is_component: false,
                converged: true,
                frames: vec![
                    make_frame(coords0.clone(), Vec::new()),
                    make_frame(coords1, forces1),
                ],
                modes: Vec::new(),
                zpe_ev: None,
                enthalpy_correction_ev: None,
                gibbs_correction_ev: None,
                active_frame: 1,
                applied_frame: None,
            });
            studio.compute_source_state_id = Some(studio.geometry_state_id);
        }
        let _ = app.studio3d_action(super::Action::AlignFrameToStart);
        let studio = app.tab.studio3d.as_ref().unwrap();
        let res = studio.compute_result.as_ref().unwrap();
        let aligned =
            reshiki::materials3d::kabsch_align(&res.frames[1].coords, &res.frames[0].coords)
                .unwrap();
        assert!(aligned.rmsd_ang < 1e-6);
        for (a, b) in res.frames[1].coords.iter().zip(res.frames[0].coords.iter()) {
            let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            assert!(
                d < 1e-6,
                "Aligned frame should coincide with frame 0, got d={d}"
            );
        }
        // Rotating [0, 1, 0] back by -90° around Z must produce [1, 0, 0].
        let f_rot = res.frames[1].forces[0];
        assert!(
            (f_rot[0] - 1.0).abs() < 1e-6 && f_rot[1].abs() < 1e-6 && f_rot[2].abs() < 1e-6,
            "Kabsch Align must rotate force vectors along with coordinates, got {f_rot:?}"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn constrained_opt_and_scan_honor_selected_forcefield_family() {
        let mut structure = Structure::empty();
        structure.add_atom("O", [0.0, 0.0, 0.0], None);
        structure.add_atom("H", [1.15, 0.0, 0.0], None);
        structure.add_atom("H", [-0.25, 0.95, 0.0], None);
        structure.detect_bonds();
        structure
            .constraints
            .push(super::structure::InternalConstraint {
                atoms: vec![0, 1],
                scan: None,
            });
        let cfg = ComputeConfig {
            family: super::compute::BackendFamily::ForceField,
            force_field: super::compute::ForceFieldKind::Uff,
            task: ComputeTask::GeometryOpt,
            steps_input: "25".into(),
            ..ComputeConfig::default()
        };
        let cancel = reshiki_xtb_worker::client::Cancel::default();
        let flag = std::sync::atomic::AtomicBool::new(false);
        let res = super::compute::run_constrained_opt_cancellable(&structure, &cfg, &cancel, &flag)
            .unwrap();
        assert!(
            res.executed_backend.contains("UFF"),
            "Constrained opt must honor explicit UFF selection, got {}",
            res.executed_backend
        );
        assert!(res.frames.len() > 1);
        for frame in &res.frames {
            assert_eq!(frame.forces.len(), structure.atoms.len());
            assert!(frame.fmax_ev_a.is_some_and(f64::is_finite));
            assert!(frame.fmax_comp_ev_a.is_some_and(f64::is_finite));
        }
        let final_coords = &res.final_frame().unwrap().coords;
        let held = structure.distance_between(final_coords[0], final_coords[1]);
        assert!(
            (held - 1.15).abs() < 1e-6,
            "Frozen O-H bond must stay at 1.15 Å, got {held:.6}"
        );
    }
}
