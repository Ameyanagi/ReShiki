//! Studio tabs, undo history and action dispatch for molecular and crystal editing.
mod analyze;
mod buried;
pub(super) mod cif;
mod cluster;
mod compute;
mod editing;
mod ensemble;
mod hpc;
pub(crate) mod icons;
mod input;
mod jobs;
mod particles;
mod persistence;
mod phase;
pub(super) use phase::data::Diagram;
mod polymer;
mod solid;
mod structure;
mod surface;
mod tolman;
mod transfer;
mod view;
mod viewport;
mod zmatrix;

#[cfg(not(target_arch = "wasm32"))]
mod orbital;

use super::document_tab::{DocumentTab, TabId};
use super::{App, Message};
pub use analyze::TrajectoryPlotMode;
pub use buried::BuriedPick;
use buried::Contributors;
use cluster::PendingCluster;
pub use cluster::TransformAxis;
use compute::{
    BackendFamily, CleanOutcome, ComputeConfig, ComputeResult, ComputeTask, Device, ForceFieldKind,
    InternalConstraint, MlipModel, XtbMethod,
};
pub use hpc::HpcScheduler;
use iced::{Element, Size, Subscription, Task, time::Instant};
use input::{InputConfig, InputFormat};
use persistence::InputSetup;
pub(super) use persistence::prepare_import;
pub use polymer::{MonomerKind, PolymerArchitecture, PolymerTacticity};
use reshiki::models3d::{InteractionFrame, Look};
use reshiki::qc_input::Job as QcJob;
use std::cell::OnceCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
pub use structure::OniomLayer;
use structure::{
    AdsorbateKind, AdsorbateSite, CoordMoveMode, ElementGeometry, ElementPlacement,
    FragmentCategory, Lattice, SmartSelectKind, SolventKind, Structure, add3,
};
pub(super) use structure::{FragmentKind, Preset};
pub use tolman::Mode as TolmanMode;
pub(super) use view::GroupClipboard;
use viewport::{Camera3d, LabelMode, RenderStyle};
pub(super) use viewport::{Tool, ViewportEvent};

#[cfg(not(target_arch = "wasm32"))]
type StudioSave = (PathBuf, super::files::watch::Fingerprint);
#[cfg(target_arch = "wasm32")]
type StudioSave = (PathBuf, wasm_bindgen::JsValue);

/// Detached atoms and internal connectivity, independent of the source tab.
pub(super) struct ClusterClipboard(Arc<structure::SurfaceCluster>);

const SYMMETRY_TOLERANCE_ANG: f64 = 0.18;

static NEXT_STUDIO_IMAGE_OWNER: AtomicU64 = AtomicU64::new(0x5354_3344_0000_0001);

/// Tool shortcuts shared by the viewport, command palette and Keys.
pub(super) const TOOL_SHORTCUTS: [(&str, &str, &str, Tool); 3] = [
    (
        "v",
        "Rotate / Select",
        "Drag to orbit the model or click to select an atom",
        Tool::Select,
    ),
    (
        "s",
        "Box select",
        "Drag a rectangle to select atoms",
        Tool::BoxSelect,
    ),
    (
        "l",
        "Lasso select",
        "Draw a freehand selection around atoms",
        Tool::Lasso,
    ),
];

pub(super) const INSPECTOR_SCROLL_ID: &str = "studio3d-inspector-scroll";
pub(super) const WORKER_COMMAND_ID: &str = "studio3d-worker-command";

fn periodic_element_id(symbol: &str) -> String {
    format!("studio3d-element-{symbol}")
}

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
    Analyze,
    Input,
}

impl InspectorPage {
    pub(super) const ALL: [Self; 5] = [
        Self::Build,
        Self::Cell,
        Self::Compute,
        Self::Analyze,
        Self::Input,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Cell => "Cell",
            Self::Compute => "Compute",
            Self::Analyze => "Analyze",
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
    Extra,
    Charge,
    Multiplicity,
    Encut,
    Kspacing,
}

enum NebSource {
    Studio(TabId, String),
    Drawing(TabId, u64, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NebEndpoint {
    Reactant,
    Product,
}

impl NebEndpoint {
    fn label(self) -> &'static str {
        match self {
            Self::Reactant => "Reactant",
            Self::Product => "Product",
        }
    }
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
    SlabSide,
    Iso,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlabPosition {
    Bottom,
    Center,
    Custom,
}

#[derive(Debug, Clone)]
pub enum Action {
    Phase(u64, phase::Action),
    /// Switch between 3D Studio and the 2D drawing tab; opens a 3D Studio tab if none exists.
    ToggleStudio,
    /// Open a brand-new standalone 3D tab (independent of any 2D drawing).
    OpenNewTab,
    /// Open the active 2D tab's selected molecule/3D model in a linked 3D tab.
    OpenLinkedFromSelection,
    /// Source atom of a specific model under the drawing's context menu.
    OpenLinkedModel(u64),
    /// Send or apply this 3D tab's structure to the linked 2D tab (or a 2D tab).
    SendTo2d,
    SendWithPhosphines {
        source: (u64, u64),
        contacts: Vec<(usize, usize)>,
    },
    OpenHelp,
    Undo,
    Redo,
    SelectPage(InspectorPage),
    SetTool(Tool),
    SetActiveElement(String),
    SetElementGeometry(ElementGeometry),
    SetPeriodicPicker(Option<&'static str>),
    PickPeriodicElement(u64, String),
    SetBuildPalette(BuildPalette),
    SelectFragmentCategory(FragmentCategory),
    SelectFragmentKind(FragmentKind),
    SetFragmentAttachSite(Option<usize>),
    AttachActiveFragmentToSelected,
    CopyCluster,
    PasteCluster,
    SetClusterHeight(String),
    SetClusterTilt(String),
    SetClusterAzimuth(String),
    SetClusterSite(AdsorbateSite),
    ApplyCluster,
    CancelCluster,
    SetTransformAxis(TransformAxis),
    SetTransformAngle(String),
    SetTransformStep(String),
    RotateSelection(bool),
    MoveSelection(bool),
    CopyGroup,
    ClearCopiedGroup,
    AttachCopiedGroup {
        owner: u64,
        target: usize,
        group: Arc<structure::CopiedGroup>,
    },
    QuickCleanGeometry,
    CancelClean,
    CleanFinished(TabId, u64, u64, bool, Result<CleanOutcome, String>),
    ToggleRelaxAfterEdit,
    RelaxNow,
    SmartSelect(SmartSelectKind),
    ReverseSelection,
    DuplicateSelected,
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
    ToggleBondOrders,
    TogglePolyhedra,
    ToggleLook,
    ToggleShowCell,
    ToggleSection(&'static str),
    ToggleCanvasTheme,
    SetColorTheme(reshiki::canvas_theme::ColorTheme),
    TogglePerspective,
    LookAlong(ViewDirection),
    FitCamera,
    ViewportSize(u64, Size),
    Viewport(ViewportEvent),
    /// Physical input belongs to the foreground visit that produced it.
    ViewportInput((u64, u64), ViewportEvent),
    SelectAtomFromList(usize),
    SetAtomFilter(String),
    SetMeasurementAtom(String),
    SetAtomTableFractional(bool),
    SetAtomTablePage(Option<usize>),
    SetAtomCoord(usize, String),
    ApplyAtomCoords,
    ClearSelection,
    SelectAllAtoms,
    CloseContextMenu,
    CopySelectedXyz,
    ContextAddValence,
    ResetView,
    SubstituteSelected(String),
    ToggleFreezeSelected,
    #[cfg(test)]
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
    EditParticle(particles::Edit),
    CreateNanoparticle,
    ImportFile,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    ImportedFile(TabId, Result<Option<persistence::StudioImport>, String>),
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
    SetSlabBottomInput(String),
    PositionSlab(SlabPosition),
    SetVacuumInput(String),
    AddVacuumSlab,
    WrapToCell,
    SetBackendFamily(BackendFamily),
    CellInput((u64, u64), Box<Action>),
    MlipInput((u64, u64), MlipModel, Box<Action>),
    ToggleMlipModels,
    SetMlipModel(MlipModel),
    SetupMlipWorker(MlipModel),
    SetForceField(ForceFieldKind),
    SetXtbMethod(XtbMethod),
    SetComputeTask(ComputeTask),
    SetDevice(Device),
    SetNativeDevice(crate::appearance::MlipDevicePref),
    SetNativeTight(bool),
    SetFmaxInput(String),
    SetStepsInput(String),
    SetTempInput(String),
    UseHeatCoolExample,
    SetMdScheduleInput(String),
    SetMdTimestepInput(String),
    SetWorkerCmd(String),
    TestMlipWorker,
    CopyWorkerCmd,
    ToggleProtocolPreview,
    ToggleForceVectors,
    ResultInput((u64, u64), Box<Action>),
    ScrubTrajectory(usize),
    ApplyTrajectoryFrame,
    ReturnToWorkingStructure,
    RevertTrajectory,
    RunCompute,
    #[cfg(not(target_arch = "wasm32"))]
    RunScan(usize),
    #[cfg(not(target_arch = "wasm32"))]
    DownloadMlip(String),
    #[cfg(not(target_arch = "wasm32"))]
    EnablePet,
    SelectMode(usize),
    ToggleModeAnimation,
    SetModeAmplitude(f32),
    ModeTick(TabId, Instant),
    #[cfg(not(target_arch = "wasm32"))]
    RunOrbitals,
    #[cfg(not(target_arch = "wasm32"))]
    SelectOrbital(usize, usize),
    #[cfg(not(target_arch = "wasm32"))]
    SetOrbitalIsovalue(usize),
    #[cfg(not(target_arch = "wasm32"))]
    ToggleOrbital,
    #[cfg(not(target_arch = "wasm32"))]
    CancelOrbitals,
    #[cfg(not(target_arch = "wasm32"))]
    OrbitalFinished(TabId, u64, Result<Arc<orbital::Preview>, String>),
    RunLocalPreview,
    CancelCompute,
    #[cfg(not(target_arch = "wasm32"))]
    MdProgress(TabId, u64, u64, jobs::MdProgress),
    ComputeFinished(TabId, u64, u64, bool, Result<ComputeResult, String>),
    SetInputFormat(InputFormat),
    ApplyQcTemplate(reshiki::qc_input::Template),
    SetQcJob(QcJob),
    InputField(InputField, String),
    SetDirectCoords(bool),
    SelectInputFile(usize),
    SelectInputPage(usize),
    CopyActiveInput,
    ExportTrajectory,
    SaveActiveInput,
    SaveInputBundle,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    SavedInput(TabId, Result<Option<PathBuf>, String>),
    SavedStudioDoc(TabId, u64, Result<Option<StudioSave>, String>),
    // Analyze tab: steric descriptors, structure overlay and trajectories
    SetSterimolFromSelection,
    UnpinSterimolAxis,
    SwapSterimolAxis,
    ToggleSterimolAxes,
    SetBuriedCenterAtom(usize),
    UnpinBuriedCenter,
    ToggleBuriedVolume,
    AlignBuriedVolume,
    SetBuriedRadius(f64),
    SlideBuriedRadius(f64),
    ToggleBuriedIncludeH,
    PickBuried(Option<BuriedPick>),
    UseBuriedSelection,
    ExcludeBuriedPicks(bool),
    ResetBuriedPicks,
    SetSolidAngleMode(bool),
    ToggleSolidShadow,
    AlignSolidAngle {
        back: bool,
    },
    ToggleTolmanCone,
    AlignTolmanCone,
    SetTolmanObserved(bool),
    SetTolmanMode(TolmanMode),
    SnapshotReferenceOverlay,
    ImportReferenceOverlay,
    ImportedReferenceOverlay(TabId, Result<Option<persistence::StudioImport>, String>),
    SetReferenceFromFrame0,
    ClearReferenceOverlay,
    ToggleShowReferenceOverlay,
    ToggleOverlayHeavyOnly,
    ApplyOverlayAlignment,
    SetTrajectoryPlotMode(TrajectoryPlotMode),
    SetRdfPair(String),
    ExportAnimationGif,
    ExportAnimationPngs,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    ExportFinished(TabId, Result<Option<String>, String>),
    // Conformer Search & NEB / Transition-State Reaction Paths
    SetConformerStarts(String),
    SetConformerWindow(String),
    CompareConformerToBest,
    ExportConformersXyz,
    ToggleNebSources,
    CaptureNebTab(TabId, NebEndpoint),
    CreateNebProductTab,
    OpenNebPair,
    SetNebReactant,
    SetNebProduct,
    ImportNebProduct,
    Import2dTsResult(TabId, u64),
    ImportedNebProduct(TabId, Result<Option<persistence::StudioImport>, String>),
    SwapNebEndpoints,
    ClearNebEndpoints,
    SetNebImages(String),
    PreviewNebIdpp,
    JumpToNebTs,
    OpenNebInInput,
    SetNebInputMode(bool),
    EnsembleFinished(
        TabId,
        u64,
        u64,
        Result<
            (
                ComputeResult,
                Option<ensemble::ConformerEnsemble>,
                Option<ensemble::NebPathSummary>,
            ),
            String,
        >,
    ),
    // Tier 2 #6: Crystal Cell Utilities & Spherical Solvent-Shell Extraction
    ConvertToPrimitiveCell,
    ConvertToConventionalCell,
    HexagonalToOrthorhombic,
    SetStrainField(usize, String),
    ApplyCellStrain,
    SetDedupeTol(String),
    RemoveDuplicateAtoms,
    SetShellRadius(String),
    ToggleShellWholeMolecules,
    ExtractSphericalShell,
    // Tier 2 #7: Polymer Builder
    SetPolymerMonomerA(MonomerKind),
    SetPolymerMonomerB(MonomerKind),
    SetPolymerArch(PolymerArchitecture),
    SetPolymerTacticity(PolymerTacticity),
    SetPolymerDegree(String),
    BuildPolymerChain,
    // Tier 2 #8: QM/MM & ONIOM layers, per-atom initial spin, XYZ <-> Z-Matrix
    SetSelectedLayer(OniomLayer),
    ClearAllLayers,
    SetSpinInput(String),
    ApplySelectedSpin,
    SyncZMatrixFromStructure,
    SetZMatrixInput(String),
    ApplyZMatrix,
    CopyZMatrix,
    // Tier 2 #9: Batch Screening (Project Mode) & Remote SSH/HPC Runner
    BatchAddCurrent,
    BatchAddTrajectory,
    BatchLoadEntry(usize),
    BatchRemoveEntry(usize),
    BatchClear,
    ExportBatchProject,
    SetHpcScheduler(HpcScheduler),
    SetHpcHost(String),
    SetHpcRemoteDir(String),
    SetHpcPartition(String),
    SetHpcWalltime(String),
    CopyHpcScript,
    SubmitHpcRemote,
    PollHpcQueue,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    HpcSubmitted(TabId, Result<String, String>),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    HpcQueuePolled(TabId, Result<String, String>),
}

/// Serializable ReShiki 3D Studio document (`.rsk3d` or `.rsk3d.json`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct StudioDocument {
    format: String,
    #[serde(default)]
    setup: Option<InputSetup>,
    structure: Structure,
    repeat: [u8; 3],
    copy_opacity: f32,
    #[serde(default)]
    render_style: RenderStyle,
    #[serde(default)]
    look: Look,
    show_cell: bool,
    show_polyhedra: bool,
}

impl StudioDocument {
    const FORMAT_ID: &'static str = "reshiki.studio3d.v1";

    fn from_studio(studio: &Studio) -> Self {
        Self {
            format: Self::FORMAT_ID.into(),
            setup: Some(InputSetup::capture(&studio.input, &studio.compute)),
            // A recovery tick can arrive before release. Explicit Save ends
            // the gesture first, so it still writes the completed move.
            structure: studio
                .dragging_snapshot
                .as_ref()
                .map_or(&studio.structure, |before| &before.structure)
                .clone(),
            repeat: studio.repeat,
            copy_opacity: studio.copy_opacity,
            render_style: studio.render_style,
            look: studio.look,
            show_cell: studio.show_cell,
            show_polyhedra: studio.show_polyhedra,
        }
    }

    fn to_json_pretty(&self) -> Result<String, String> {
        self.structure.validate_bond_images(false)?;
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    pub(super) fn from_json(text: &str) -> Result<Self, String> {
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
    BuriedRadius,
}

#[derive(Debug, Clone)]
struct CalculationSnapshot {
    // Frame data is shared until Align replaces the displayed trajectory.
    result: Arc<ComputeResult>,
    source_state_id: Option<u64>,
    ensemble: Option<ensemble::ConformerEnsemble>,
    neb: Option<ensemble::NebPathSummary>,
    neb_revision: u64,
    active_mode: usize,
    active: usize,
    applied: Option<usize>,
    original: Option<Structure>,
    show_working: bool,
}

#[derive(Debug, Clone)]
struct StudioSnapshot {
    calculation: Option<CalculationSnapshot>,
    replaced_input: Option<Box<InputConfig>>,
    camera: Camera3d,
    atom_table_fractional: bool,
    mode_input: Option<Box<InputConfig>>,
    molecular_format: InputFormat,
    periodic_format: InputFormat,
    structure: Structure,
    active_preset: Option<Preset>,
    interaction_frame: Option<InteractionFrame>,
    repeat: [u8; 3],
    copy_opacity: f32,
    render_style: RenderStyle,
    look: Look,
    show_cell: bool,
    show_polyhedra: bool,
    selection: Vec<usize>,
    sterimol_axis: Option<(usize, usize)>,
    buried_center_atom: Option<usize>,
    buried_contributors: Option<Contributors>,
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
    model: Option<transfer::LinkedModel>,
    opened_from_drawing: bool,
    last_view: transfer::StudioView,
    /// Maps each `Model3d` frame atom slot `k` to its Studio atom index `model_frame_order[k]`.
    model_frame_order: Vec<usize>,
    original_nuclei: Vec<(String, Option<u16>)>,
    original_bonds: Vec<(structure::Bond3, [i8; 3])>,
    /// A replaced element can return via Studio Undo, with its typed H policy.
    fixed_h: std::collections::HashMap<u64, (String, bool)>,
    // Only an unchanged bond drawn by the most recent group transfer
    // may be removed on Undo without discarding the entire link.
    copied_sites: std::collections::HashMap<u64, u64>,
    copied_wedges: Vec<reshiki::document::Bond>,
}

impl Origin {
    fn matches_drawing(&self, tab: &DocumentTab) -> bool {
        tab.studio3d.is_none() && self.tab == tab.id && self.file_epoch == tab.file_epoch
    }

    // Capture all periodic connections, including multiple images of one pair.
    fn bonds(structure: &Structure) -> Vec<(structure::Bond3, [i8; 3])> {
        structure
            .bonded_images()
            .map(|(bond, image)| (bond, image.unwrap_or_default()))
            .collect()
    }

    fn nuclei(structure: &Structure) -> Vec<(String, Option<u16>)> {
        structure
            .atoms
            .iter()
            .map(|a| (a.element.clone(), a.isotope))
            .collect()
    }
}

pub(super) struct Studio {
    phase: Option<phase::Browser>,
    origin: Option<Origin>,
    structure: Structure,
    active_preset: Option<Preset>,
    undo_stack: Vec<StudioSnapshot>,
    redo_stack: Vec<StudioSnapshot>,
    next_state_id: u64,
    state_id: u64,
    geometry_state_id: u64,
    saved_state_id: u64,
    saved_setup: InputSetup,
    saving_setup: Option<InputSetup>,
    active_input_file: usize,
    input_preview_page: usize,
    active_slider: Option<SliderKind>,
    page: InspectorPage,
    tool: Tool,
    active_element: String,
    active_geometry: ElementGeometry,
    active_fragment: FragmentKind,
    fragment_attach_site: Option<usize>,
    fragment_category: FragmentCategory,
    build_palette: BuildPalette,
    periodic_picker_opener: Option<&'static str>,
    periodic_picker_visit: u64,
    selection: Vec<usize>,
    hover: Option<usize>,
    bond_anchor: Option<usize>,
    dragging_snapshot: Option<StudioSnapshot>,
    #[cfg(not(target_arch = "wasm32"))]
    suspended_orbitals: Option<Box<orbital::State>>,
    context_menu: Option<ContextMenuState>,
    camera: Camera3d,
    interaction_frame: Option<InteractionFrame>,
    viewport_size: Size,
    viewport_measured: bool,
    render_style: RenderStyle,
    look: Look,
    label_mode: LabelMode,
    show_hydrogens: bool,
    show_bond_orders: bool,
    show_polyhedra: bool,
    show_cell: bool,
    image_owner: u64,
    viewport_visit: u64,
    // Alt-scroll adjusts this tab's placement plane until its structure changes.
    placement_depth: std::cell::Cell<Option<(u64, f64)>>,
    repeat: [u8; 3],
    copy_opacity: f32,
    particle: particles::Builder,
    cell_inputs: [String; 6],
    miller_inputs: [String; 3],
    show_miller_preview: bool,
    slab_bottom_input: String,
    slab_layers_input: String,
    vacuum_input: String,
    pending_cluster: Option<PendingCluster>,
    transform_axis: TransformAxis,
    transform_angle: String,
    transform_step: String,
    adsorbate_site: AdsorbateSite,
    adsorbate_kind: AdsorbateKind,
    adsorbate_height_input: String,
    adsorbate_tilt_input: String,
    show_adsorption_sites: bool,
    view_cache: view::ViewCache,
    collapsed_sections: std::collections::HashSet<&'static str>,
    surface_cache: surface::SurfaceCache,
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
    atom_coord_inputs: [String; 3],
    atom_magmom_input: String,
    atom_isotope_input: String,
    atom_filter: String,
    measurement_atom: String,
    atom_table_fractional: bool,
    atom_table_page: Option<usize>,
    compute: ComputeConfig,
    mlip_models_open: bool,
    worker_focused: std::cell::Cell<bool>,
    compute_result: Option<ComputeResult>,
    result_history: OnceCell<Arc<ComputeResult>>,
    preview_structure: OnceCell<Structure>,
    md_structure: OnceCell<Structure>,
    md_progress: Option<jobs::MdProgress>,
    running_engine: String,
    displaced_structure: OnceCell<Structure>,
    show_working: bool,
    // Preview caches key on active_frame separately. Navigation leaves the result intact.
    compute_result_rev: u64,
    #[cfg(not(target_arch = "wasm32"))]
    orbitals: orbital::State,
    compute_job: jobs::Job,
    compute_running_task: Option<ComputeTask>,
    clean_job: jobs::Job,
    compute_is_scan: bool,
    active_mode: usize,
    mode_animating: bool,
    mode_amplitude: f32,
    mode_phase: f64,
    mode_last_tick: Option<Instant>,
    compute_is_worker: bool,
    // These belong to the displayed result, even while another run is in flight.
    // Each job carries its own starting geometry ID in the completion message.
    compute_source_state_id: Option<u64>,
    pre_apply_structure: Option<Structure>,
    // The header can temporarily use a blank drawing tab for Studio.
    drawing_canvas: Option<reshiki::canvas_theme::CanvasTheme>,
    saved_path: Option<PathBuf>,
    // A recovery may suggest a filename, but must never bind Save to the original.
    recovered_name: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    saved_fingerprint: Option<super::files::watch::Fingerprint>,
    pending_imports: usize,
    input: InputConfig,
    // Tab-local choices for automatic format switches. Only the active
    // program belongs to the saved calculation setup.
    molecular_format: InputFormat,
    periodic_format: InputFormat,
    sterimol_axis: Option<(usize, usize)>,
    show_sterimol_axes: bool,
    buried_center_atom: Option<usize>,
    buried_contributors: Option<Contributors>,
    buried_pick: Option<BuriedPick>,
    buried_radius_a: f64,
    buried_include_h: bool,
    show_buried_volume: bool,
    solid_angle_mode: bool,
    show_solid_shadow: bool,
    show_tolman_cone: bool,
    tolman_observed: bool,
    tolman_mode: TolmanMode,
    minimum_target: Option<tolman::Target>,
    reference_overlay: Option<analyze::ReferenceOverlay>,
    reference_overlay_rev: u64,
    show_reference_overlay: bool,
    overlay_heavy_only: bool,
    trajectory_plot_mode: analyze::TrajectoryPlotMode,
    rdf_pair: String,
    conformer_starts_input: String,
    conformer_window_input: String,
    conformer_ensemble: Option<ensemble::ConformerEnsemble>,
    compare_conformers: bool,
    neb_revision: u64,
    neb_sources_open: bool,
    neb_reactant: Option<Structure>,
    neb_product: Option<Structure>,
    neb_images_input: String,
    neb_summary: Option<ensemble::NebPathSummary>,
    neb_input_mode: bool,
    strain_inputs: [String; 4],
    dedupe_tol_input: String,
    shell_radius_input: String,
    shell_whole_molecules: bool,
    polymer_monomer_a: MonomerKind,
    polymer_monomer_b: MonomerKind,
    polymer_arch: PolymerArchitecture,
    polymer_tacticity: PolymerTacticity,
    polymer_degree_input: String,
    spin_input: String,
    zmatrix_input: String,
    zmatrix_synced: bool,
    batch_queue: Vec<hpc::BatchEntry>,
    hpc: hpc::HpcConfig,
    hpc_submitting: bool,
    hpc_receipt: String,
    hpc_queue_output: String,
    status: String,
}

impl Studio {
    pub(super) fn is_phase_diagram(&self) -> bool {
        self.phase.is_some()
    }

    pub(super) fn title_name(&self) -> &str {
        &self.structure.name
    }

    pub(super) fn saved_path(&self) -> Option<&PathBuf> {
        self.saved_path.as_ref()
    }

    pub(super) fn recovery_snapshot(&self) -> Box<StudioDocument> {
        // Recovery must retain unwrapped edits even when a normal save is blocked.
        let mut doc = StudioDocument::from_studio(self);
        // Discovery filters only blank untitled drafts (`source.is_none()`).
        // Keep `setup` on saved documents so recovering a cleared modern file
        // is not mistaken for a setup-less legacy document.
        if self.saved_path.is_none()
            && doc.structure.atoms.is_empty()
            && doc.structure.cell.is_none()
            && doc.render_style == RenderStyle::default()
            && doc.look == Look::default()
        {
            let default_setup =
                InputSetup::capture(&InputConfig::default(), &ComputeConfig::default());
            if default_setup.matches(&self.input, &self.compute) {
                doc.setup = None;
            }
        }
        Box::new(doc)
    }

    #[cfg(test)]
    pub(super) fn to_recovery_json(&self) -> Option<String> {
        serde_json::to_string(&self.recovery_snapshot()).ok()
    }

    pub(super) fn begin_import(&mut self) {
        self.pending_imports = self.pending_imports.saturating_add(1);
    }

    pub(super) fn import_failed(&mut self, reason: &str) {
        self.status = format!("Import failed: {reason}");
    }

    // Replacing a file or a linked drawing would detach its Undo history
    // from the destination that owns it.
    pub(super) fn has_destination(&self) -> bool {
        self.saved_path.is_some() || self.origin.is_some()
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.state_id != self.saved_state_id
            || !self.saved_setup.matches(&self.input, &self.compute)
    }

    pub(super) fn has_trajectory(&self) -> bool {
        self.compute_result
            .as_ref()
            .is_some_and(|r| r.frames.len() > 1)
    }

    pub(super) fn is_blank(&self) -> bool {
        self.phase.is_none()
            && self.structure.atoms.is_empty()
            && self.origin.is_none()
            && self.saved_path.is_none()
            && !self.is_dirty()
            && self.undo_stack.is_empty()
            && self.redo_stack.is_empty()
            && !self.compute_job.running()
            && !self.clean_job.running()
            && !self.hpc_submitting
            && self.pending_imports == 0
            && self.zmatrix_input.trim().is_empty()
            && self.batch_queue.is_empty()
            && self.neb_reactant.is_none()
            && self.neb_product.is_none()
            && self.reference_overlay.is_none()
    }

    pub(super) fn mark_saved(&mut self) {
        self.saved_state_id = self.state_id;
        self.saved_setup = InputSetup::capture(&self.input, &self.compute);
    }

    pub(super) fn effective_sterimol_pair(&self) -> Option<(usize, usize)> {
        let n = self.structure.atoms.len();
        if let Some((a, b)) = self.sterimol_axis
            && a < n
            && b < n
            && a != b
        {
            return Some((a, b));
        }
        if let (Some(&a), Some(&b)) = (self.selection.first(), self.selection.get(1))
            && a < n
            && b < n
            && a != b
        {
            return Some((a, b));
        }
        None
    }

    fn set_reference_overlay(&mut self, overlay: Option<analyze::ReferenceOverlay>) {
        self.reference_overlay = overlay;
        self.reference_overlay_rev = self.reference_overlay_rev.wrapping_add(1);
    }

    fn active_sterimol_overlay(&self) -> Option<Arc<analyze::SterimolResult>> {
        if !self.show_sterimol_axes {
            return None;
        }
        let (a, b) = self.effective_sterimol_pair()?;
        self.sterimol_result(a, b)
    }

    fn active_reference_overlay(&self) -> Option<Arc<analyze::OverlayAlignment>> {
        if !self.show_reference_overlay {
            return None;
        }
        self.overlay_alignment_result()?.ok()
    }

    pub(super) fn active_mode_for_export(&self) -> Option<usize> {
        let res = self.compute_result.as_ref()?;
        (!res.modes.is_empty()).then_some(self.active_mode)
    }

    fn choosing_neb_source(&self) -> bool {
        self.neb_sources_open
            && self.page == InspectorPage::Compute
            && self.compute.task == ComputeTask::Neb
    }

    fn neb_snapshot(&self) -> Structure {
        self.equilibrium_structure().clone()
    }

    fn capture_neb_endpoint(&mut self, endpoint: NebEndpoint, structure: Structure) {
        let atoms = structure.atoms.len();
        if atoms < 2 {
            self.status = "An NEB endpoint needs at least two atoms.".into();
            return;
        }
        self.status = format!(
            "Captured {} from {} ({atoms} atoms)",
            endpoint.label(),
            structure.name
        );
        match endpoint {
            NebEndpoint::Reactant => self.neb_reactant = Some(structure),
            NebEndpoint::Product => self.neb_product = Some(structure),
        }
        self.neb_sources_open = false;
        self.invalidate_neb_path();
    }

    fn neb_setup(&self) -> Result<usize, String> {
        let (r, p) = match (&self.neb_reactant, &self.neb_product) {
            (None, None) => {
                return Err(
                    "Set the reactant, then choose a product with the same atom order.".into(),
                );
            }
            (None, Some(_)) => {
                return Err("Choose a reactant with the same atom order as the product.".into());
            }
            (Some(_), None) => {
                return Err("Reactant captured. Set the product from another tab, a file or edited coordinates.".into());
            }
            (Some(r), Some(p)) => (r, p),
        };
        self.neb_geometry_check(r, p)?;
        self.neb_images_input
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (5..=19).contains(n))
            .ok_or_else(|| "Use 5–19 images including both endpoints.".into())
    }

    fn showing_neb_images(&self) -> bool {
        self.compute_result
            .as_ref()
            .is_some_and(|result| result.task == ComputeTask::Neb)
    }

    fn first_frame_label(&self) -> &'static str {
        if self.showing_neb_images() {
            "Image #1"
        } else {
            "Frame #1"
        }
    }

    pub(super) fn has_neb_endpoints(&self) -> bool {
        self.neb_reactant.is_some() && self.neb_product.is_some()
    }

    fn input_endpoints(&self) -> Option<(&Structure, &Structure)> {
        if self.neb_input_mode {
            self.neb_reactant.as_ref().zip(self.neb_product.as_ref())
        } else {
            None
        }
    }

    fn select_input_file(&mut self, index: usize) {
        self.active_input_file = index;
        self.input_preview_page = 0;
    }

    fn generated_input_files(&self) -> Result<Vec<input::GeneratedFile>, String> {
        if let Some((r, p)) = self.input_endpoints() {
            let ts_guess = self
                .neb_summary
                .as_ref()
                .filter(|s| s.has_ts_guess())
                .and_then(|s| {
                    self.compute_result
                        .as_ref()
                        .and_then(|res| res.frames.get(s.ts_image))
                        .map(|f| f.coords.as_slice())
                });
            let n_images = self.neb_setup()?;
            return input::generate_neb_files(r, p, ts_guess, &self.input, n_images);
        }
        input::generate_files(&self.structure, &self.input, &self.compute)
    }

    fn plain_canvas(&self) -> bool {
        !self.has_atoms()
            && self.structure.cell.is_none()
            && self.tool == Tool::Select
            && self.pending_cluster.is_none()
            && self.reference_overlay.is_none()
    }

    pub(super) fn has_atoms(&self) -> bool {
        !self.structure.atoms.is_empty()
    }

    pub(super) fn has_selection(&self) -> bool {
        !self.selection.is_empty()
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
        if structure.cell.is_some() {
            input.format = InputFormat::Vasp;
        }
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
            phase: None,
            origin,
            structure,
            active_preset,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_state_id: 1,
            state_id: 1,
            geometry_state_id: 1,
            saved_state_id: 1,
            saved_setup: InputSetup::capture(&input, &compute),
            saving_setup: None,
            active_input_file: 0,
            input_preview_page: 0,
            active_slider: None,
            page: InspectorPage::Build,
            tool: Tool::Select,
            active_element: "C".into(),
            active_geometry: ElementGeometry::default_for("C"),
            active_fragment: FragmentKind::Methyl,
            fragment_attach_site: None,
            fragment_category: FragmentCategory::Groups,
            build_palette: BuildPalette::Element,
            periodic_picker_opener: None,
            periodic_picker_visit: 0,
            selection: Vec::new(),
            hover: None,
            bond_anchor: None,
            dragging_snapshot: None,
            #[cfg(not(target_arch = "wasm32"))]
            suspended_orbitals: None,
            context_menu: None,
            camera,
            interaction_frame: None,
            viewport_size,
            viewport_measured: false,
            render_style: RenderStyle::BallAndStick,
            look: Look::Flat,
            label_mode: LabelMode::None,
            show_hydrogens: true,
            show_bond_orders: true,
            show_polyhedra: has_poly,
            show_cell: true,
            image_owner: NEXT_STUDIO_IMAGE_OWNER.fetch_add(1, Ordering::Relaxed),
            viewport_visit: 0,
            placement_depth: Default::default(),
            repeat,
            copy_opacity: 0.34,
            cell_inputs,
            miller_inputs: ["1".into(), "1".into(), "1".into()],
            show_miller_preview: false,
            slab_bottom_input: String::new(),
            slab_layers_input: "3".into(),
            vacuum_input: "12.0".into(),
            pending_cluster: None,
            transform_axis: TransformAxis::Z,
            transform_angle: "15".into(),
            transform_step: "0.25".into(),
            adsorbate_site: AdsorbateSite::Top,
            adsorbate_kind: AdsorbateKind::Co,
            adsorbate_height_input: "1.95".into(),
            adsorbate_tilt_input: "0".into(),
            show_adsorption_sites: false,
            view_cache: view::ViewCache::default(),
            particle: particles::Builder::default(),
            collapsed_sections: [particles::SECTION].into(),
            surface_cache: surface::SurfaceCache::default(),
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
            atom_coord_inputs: ["0.000".into(), "0.000".into(), "0.000".into()],
            atom_magmom_input: "0.0".into(),
            atom_isotope_input: String::new(),
            atom_filter: String::new(),
            measurement_atom: String::new(),
            atom_table_fractional: is_periodic,
            atom_table_page: None,
            compute,
            compute_result: None,
            result_history: OnceCell::new(),
            preview_structure: OnceCell::new(),
            md_structure: OnceCell::new(),
            md_progress: None,
            running_engine: String::new(),
            displaced_structure: OnceCell::new(),
            show_working: false,
            compute_result_rev: 0,
            #[cfg(not(target_arch = "wasm32"))]
            orbitals: orbital::State::default(),
            compute_job: jobs::Job::default(),
            mlip_models_open: false,
            worker_focused: Default::default(),
            compute_running_task: None,
            clean_job: jobs::Job::default(),
            compute_is_scan: false,
            active_mode: 0,
            mode_animating: false,
            mode_amplitude: 0.6,
            mode_phase: 0.0,
            mode_last_tick: None,
            compute_is_worker: false,
            compute_source_state_id: None,
            pre_apply_structure: None,
            drawing_canvas: None,
            saved_path: None,
            recovered_name: None,
            #[cfg(not(target_arch = "wasm32"))]
            saved_fingerprint: None,
            pending_imports: 0,
            input,
            molecular_format: InputFormat::Gaussian,
            periodic_format: InputFormat::Vasp,
            sterimol_axis: None,
            show_sterimol_axes: false,
            buried_center_atom: None,
            buried_contributors: None,
            buried_pick: None,
            buried_radius_a: 3.5,
            buried_include_h: true,
            show_buried_volume: false,
            solid_angle_mode: false,
            show_solid_shadow: false,
            show_tolman_cone: false,
            tolman_observed: false,
            tolman_mode: TolmanMode::Current,
            minimum_target: None,
            reference_overlay: None,
            reference_overlay_rev: 0,
            show_reference_overlay: true,
            overlay_heavy_only: true,
            trajectory_plot_mode: analyze::TrajectoryPlotMode::Geometry,
            rdf_pair: "All–All".into(),
            conformer_starts_input: "12".into(),
            conformer_window_input: "10.0".into(),
            conformer_ensemble: None,
            compare_conformers: false,
            neb_revision: 0,
            neb_sources_open: false,
            neb_reactant: None,
            neb_product: None,
            neb_images_input: "9".into(),
            neb_summary: None,
            neb_input_mode: false,
            strain_inputs: ["0".into(), "0".into(), "0".into(), "0".into()],
            dedupe_tol_input: "0.25".into(),
            shell_radius_input: "5.0".into(),
            shell_whole_molecules: true,
            polymer_monomer_a: MonomerKind::Polypropylene,
            polymer_monomer_b: MonomerKind::Polystyrene,
            polymer_arch: PolymerArchitecture::Homo,
            polymer_tacticity: PolymerTacticity::Syndiotactic,
            polymer_degree_input: "6".into(),
            spin_input: "2.0".into(),
            zmatrix_input: String::new(),
            zmatrix_synced: false,
            batch_queue: Vec::new(),
            hpc: hpc::HpcConfig::default(),
            hpc_submitting: false,
            hpc_receipt: String::new(),
            hpc_queue_output: String::new(),
            status,
        }
    }

    fn picker_symbol(&self) -> Option<&str> {
        if self.periodic_picker_opener == Some(particles::TABLE_ID) {
            self.particle.symbol()
        } else {
            let symbol = self.active_element.trim();
            structure::lookup_atomic_number(symbol).map(|_| symbol)
        }
    }

    pub(super) fn viewport_scope(&self) -> (u64, u64) {
        (self.image_owner, self.viewport_visit)
    }

    /// Resolve assistive edits against the same document and model as typed input.
    pub(super) fn native_value_edit(&self) -> impl Fn(Action) -> Message + use<> {
        let scope = self.viewport_scope();
        let model = self.compute.mlip_model;
        move |input| {
            Message::Studio3d(match input {
                Action::SetWorkerCmd(_) => Action::MlipInput(scope, model, Box::new(input)),
                _ => Action::CellInput(scope, Box::new(input)),
            })
        }
    }

    fn result_control_id(&self, control: &str) -> String {
        format!("studio3d-result-{control}-{}", self.image_owner)
    }

    fn calculation_snapshot(&self, result: Arc<ComputeResult>) -> CalculationSnapshot {
        CalculationSnapshot {
            source_state_id: self.compute_source_state_id,
            ensemble: self.conformer_ensemble.clone(),
            neb: self.neb_summary.clone(),
            neb_revision: self.neb_revision,
            active_mode: self.active_mode,
            active: result.active_frame,
            applied: result.applied_frame,
            original: self.pre_apply_structure.clone(),
            show_working: self.show_working,
            result,
        }
    }

    fn snapshot(&self) -> StudioSnapshot {
        let mut snapshot = self.geometry_snapshot();
        if let Some(result) = &self.compute_result {
            let shared = self.result_history.get_or_init(|| Arc::new(result.clone()));
            let mut saved = self.calculation_snapshot(shared.clone());
            // Scrubbing and applying update only the cursor in the live result.
            saved.active = result.active_frame;
            saved.applied = result.applied_frame;
            snapshot.calculation = Some(saved);
        }
        snapshot
    }

    fn geometry_snapshot(&self) -> StudioSnapshot {
        StudioSnapshot {
            calculation: None,
            replaced_input: None,
            camera: self.camera,
            atom_table_fractional: self.atom_table_fractional,
            mode_input: None,
            molecular_format: self.molecular_format,
            periodic_format: self.periodic_format,
            structure: self.structure.clone(),
            active_preset: self.active_preset,
            interaction_frame: self.interaction_frame,
            repeat: self.repeat,
            copy_opacity: self.copy_opacity,
            render_style: self.render_style,
            look: self.look,
            show_cell: self.show_cell,
            show_polyhedra: self.show_polyhedra,
            selection: self.selection.clone(),
            sterimol_axis: self.sterimol_axis,
            buried_center_atom: self.buried_center_atom,
            buried_contributors: self.active_contributors().cloned(),
            state_id: self.state_id,
            geometry_state_id: self.geometry_state_id,
        }
    }

    fn picker_available(&self, id: &str) -> bool {
        match id {
            particles::TABLE_ID => {
                self.page == InspectorPage::Cell
                    && !self.collapsed_sections.contains(particles::SECTION)
            }
            "studio3d-build-table" => {
                self.page == InspectorPage::Build
                    && self.build_palette == BuildPalette::Element
                    && !self.collapsed_sections.contains("Build Fragment")
            }
            _ => true,
        }
    }

    // Keep analysis and native control identities stable while coordinates
    // move. The live measurement still follows the current atom positions.
    fn geometry_gesture_start(&self) -> Option<&StudioSnapshot> {
        self.dragging_snapshot
            .as_ref()
            .or_else(|| match self.active_slider {
                Some(SliderKind::BondLength | SliderKind::BondAngle | SliderKind::Dihedral) => {
                    self.undo_stack.last()
                }
                _ => None,
            })
    }

    // Pure camera motion changes only the pixels. For geometry gestures,
    // publish the first change (dirty state, Undo and any result removal)
    // and the final value on release or cancel, not every intermediate pose.
    pub(super) fn defer_control_refresh(&self, action: &Action) -> bool {
        if self.context_menu.is_some() || self.periodic_picker_opener.is_some() {
            return false;
        }
        let action = match action {
            Action::CellInput(_, input) => input.as_ref(),
            action => action,
        };
        match action {
            Action::ViewportInput(_, event) | Action::Viewport(event) => match event {
                ViewportEvent::Orbit(..)
                | ViewportEvent::Pan(..)
                | ViewportEvent::Zoom { .. }
                | ViewportEvent::HoverAtom(_) => self.active_slider.is_none(),
                ViewportEvent::DragAtom { .. } => self
                    .dragging_snapshot
                    .as_ref()
                    .is_some_and(|start| start.geometry_state_id != self.geometry_state_id),
                _ => false,
            },
            Action::SlideBondLength(_) => self.active_slider == Some(SliderKind::BondLength),
            Action::SlideBondAngle(_) => self.active_slider == Some(SliderKind::BondAngle),
            Action::SlideDihedral(_) => self.active_slider == Some(SliderKind::Dihedral),
            Action::SlideBuriedRadius(_) => self.active_slider == Some(SliderKind::BuriedRadius),
            _ => false,
        }
    }

    pub(super) fn accessibility_context(&self) -> (u64, Vec<usize>, FragmentKind, Option<u64>) {
        (
            self.geometry_gesture_start()
                .map_or(self.geometry_state_id, |s| s.geometry_state_id),
            self.selection.clone(),
            self.active_fragment,
            self.periodic_picker_opener
                .map(|_| self.periodic_picker_visit),
        )
    }

    fn restore_snapshot(&mut self, snap: StudioSnapshot) {
        let structure_changed = self.geometry_state_id != snap.geometry_state_id;
        // Loading the same geometry from the queue only changed charge and
        // spin. Later edits to the shared job settings are independent.
        if !structure_changed && let Some(input) = &snap.replaced_input {
            self.input.charge.clone_from(&input.charge);
            self.input.multiplicity.clone_from(&input.multiplicity);
            self.select_input_file(0);
            return;
        }
        let periodicity_changed = self.structure.cell.is_some() != snap.structure.cell.is_some();
        // Pins are independent of edit history while they still refer to
        // the same sites. Even a same-formula import replaces those sites.
        if snap.replaced_input.is_some()
            || (structure_changed
                && !self.structure.same_atom_order(&snap.structure)
                && !self.structure.same_site_positions(&snap.structure))
        {
            self.sterimol_axis = snap.sterimol_axis;
            self.buried_center_atom = snap.buried_center_atom;
            self.buried_contributors = snap.buried_contributors;
        }
        // A bond-only Undo or Redo can keep the measured cone on the same
        // donor. Re-evaluate it against the restored graph and geometry.
        if let Some(target) = &mut self.minimum_target
            && snap.replaced_input.is_none()
            && !periodicity_changed
            && self.structure.same_atom_order(&snap.structure)
            && self.structure.same_site_positions(&snap.structure)
        {
            target.geometry = snap.geometry_state_id;
        }
        self.structure = snap.structure;
        self.active_preset = snap.active_preset;
        self.interaction_frame = snap.interaction_frame;
        self.bond_anchor = None;
        if periodicity_changed {
            self.compute.sync_for_structure(&self.structure);
        }
        // Mode changes and imports refit the camera. Ordinary atom edits
        // should keep the user's current pan, zoom and coordinate display.
        if periodicity_changed || snap.replaced_input.is_some() {
            self.camera = snap.camera;
            self.atom_table_fractional = snap.atom_table_fractional;
            self.select_input_file(0);
        }
        if let Some(input) = snap.replaced_input {
            self.input = *input;
            self.molecular_format = snap.molecular_format;
            self.periodic_format = snap.periodic_format;
        } else if let Some(input) = snap.mode_input {
            self.remember_input_format();
            // A crystal can use a molecular preset. Keep each program's
            // method and keywords together, without undoing independent edits.
            if self.input.method_program != input.method_program {
                self.input = InputConfig {
                    charge: std::mem::take(&mut self.input.charge),
                    multiplicity: std::mem::take(&mut self.input.multiplicity),
                    kspacing: std::mem::take(&mut self.input.kspacing),
                    encut_ev: std::mem::take(&mut self.input.encut_ev),
                    direct_coords: self.input.direct_coords,
                    ..*input
                };
            } else {
                self.input.format = input.format;
            }
        }
        self.repeat = snap.repeat;
        self.copy_opacity = snap.copy_opacity;
        self.render_style = snap.render_style;
        self.look = snap.look;
        self.show_cell = snap.show_cell;
        self.show_polyhedra = snap.show_polyhedra;
        // The snapshot owns both the indices and their original atom order.
        self.selection = snap.selection;
        self.hover = None;
        self.state_id = snap.state_id;
        self.set_geometry_state(snap.geometry_state_id);
        self.active_slider = None;
        if structure_changed {
            self.pending_cluster = None;
            self.invalidate_compute();
            if let Some(snapshot) = snap.calculation
                && (snapshot.result.task != ComputeTask::Neb
                    || snapshot.neb_revision == self.neb_revision)
            {
                let mut result = match Arc::try_unwrap(snapshot.result) {
                    Ok(result) => result,
                    Err(shared) => {
                        let result = (*shared).clone();
                        self.result_history = OnceCell::from(shared);
                        result
                    }
                };
                result.active_frame = snapshot.active;
                result.applied_frame = snapshot.applied;
                self.compute_result = Some(result);
                self.conformer_ensemble = snapshot.ensemble;
                self.neb_summary = snapshot.neb;
                self.active_mode = snapshot.active_mode;
                self.compute_source_state_id = snapshot.source_state_id;
                self.pre_apply_structure = snapshot.original;
                self.show_working = snapshot.show_working;
            }
        }
        self.sync_selection_inputs();
    }

    fn set_geometry_state(&mut self, id: u64) {
        // Generated text is a snapshot. Typed drafts belong to the user.
        if self.geometry_state_id != id && self.zmatrix_synced {
            self.zmatrix_input.clear();
            self.zmatrix_synced = false;
        }
        self.geometry_state_id = id;
    }

    fn allocate_state_id(&mut self, structure_changed: bool) -> u64 {
        self.next_state_id = self.next_state_id.wrapping_add(1).max(1);
        self.state_id = self.next_state_id;
        if structure_changed {
            self.pending_cluster = None;
            self.bond_anchor = None;
            self.set_geometry_state(self.state_id);
            #[cfg(not(target_arch = "wasm32"))]
            self.orbitals.clear();
            if self.dragging_snapshot.is_none() {
                self.interaction_frame = None;
            }
        }
        self.state_id
    }

    fn clear_worker_status(&mut self) {
        // A later, unrelated status still belongs in the bottom bar.
        if self.status == self.compute.worker_status {
            self.status.clear();
        }
        self.compute.worker_status.clear();
    }

    fn cancel_compute_if_running(&mut self, reason: &str) {
        if self.compute_job.cancel() {
            self.clear_md_preview();
            self.compute_is_scan = false;
            self.compute_running_task = None;
            if self.compute_is_worker {
                self.compute.worker_status = reason.into();
            }
            self.compute_is_worker = false;
        }
    }

    pub(super) fn invalidate_neb_path(&mut self) {
        self.neb_revision = self.neb_revision.wrapping_add(1);
        self.neb_summary = None;
        if !self.has_neb_endpoints() {
            self.neb_input_mode = false;
        }
        if self
            .compute_result
            .as_ref()
            .is_some_and(|r| r.task == ComputeTask::Neb)
        {
            self.compute_source_state_id = None;
            self.compute_result = None;
            self.result_history.take();
            self.show_working = false;
            self.bump_compute_rev();
            self.sync_selection_inputs();
            self.pre_apply_structure = None;
        }
        if !self.compute_is_scan && self.compute_running_task == Some(ComputeTask::Neb) {
            self.cancel_compute_if_running("NEB endpoints changed");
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

    fn mode_preview(&self) -> bool {
        self.page == InspectorPage::Compute && (self.mode_animating || self.mode_phase != 0.)
    }

    fn live_md(&self) -> Option<&jobs::MdProgress> {
        self.md_progress
            .as_ref()
            .filter(|_| self.page == InspectorPage::Compute)
    }

    fn clear_md_preview(&mut self) {
        self.md_structure.take();
        if self.md_progress.take().is_some() && self.page == InspectorPage::Compute {
            self.bump_compute_rev();
            self.sync_selection_inputs();
        }
    }

    fn previewing(&self) -> bool {
        if self.live_md().is_some() {
            return true;
        }
        self.page == InspectorPage::Compute
            && !self.show_working
            && self.compute_result.as_ref().is_some_and(|result| {
                self.mode_preview()
                    || ((result.frames.len() > 1 || !self.frame_matches_working())
                        && result.applied_frame != Some(result.active_frame))
            })
    }

    fn sync_minimum_target(&mut self) {
        self.minimum_target = self.minimum_pose().map(|_| self.tolman_target());
        // Leaving an edit tool active would block even the first click on a
        // contact atom. Measurement and selection tools remain usable.
        if self.minimum_target.is_some() && self.tool.edits_structure() {
            self.tool = Tool::Select;
            self.bond_anchor = None;
        }
    }

    pub(super) fn preview_edit_block(&self) -> Option<&'static str> {
        if self.live_md().is_some() {
            return Some("Cancel MD before editing the live preview.");
        }
        if self.minimum_pose().is_some() {
            return Some("Switch to Current geometry or hide the 3D cone before editing.");
        }
        self.previewing().then(|| {
            if self.mode_preview() {
                "Return to the working structure before editing."
            } else {
                "To edit, apply this frame or return to working structure."
            }
        })
    }

    fn block_preview_edit(&mut self) -> bool {
        let Some(reason) = self.preview_edit_block() else {
            return false;
        };
        self.context_menu = None;
        self.mlip_models_open = false;
        self.status = reason.into();
        true
    }

    fn preview_frame(&self, vibration: bool) -> Option<(usize, &compute::TrajectoryFrame)> {
        let result = self.compute_result.as_ref()?;
        if vibration
            && let Some(saddle) = self
                .neb_summary
                .as_ref()
                .and_then(|path| path.mode_saddle.as_deref())
        {
            // Use a distinct scene cache key without adding a fictitious path image.
            return Some((result.frames.len(), saddle));
        }
        Some((result.active_frame, result.current_frame()?))
    }

    fn structure_for_frame(&self, frame: &compute::TrajectoryFrame) -> Structure {
        // Image indices and symmetry are relative to the start of the run,
        // even when another frame has already been applied.
        let source = self.pre_apply_structure.as_ref().unwrap_or(&self.structure);
        let mut structure = source.clone();
        structure.apply_frame(&frame.coords, frame.cell);
        structure.retire_changed_symmetry(source);
        structure
    }

    fn trajectory_structure(&self) -> Option<&Structure> {
        let (_, frame) = self.preview_frame(self.mode_preview())?;
        Some(
            self.preview_structure
                .get_or_init(|| self.structure_for_frame(frame)),
        )
    }

    fn equilibrium_structure(&self) -> &Structure {
        if let Some(md) = self.live_md() {
            return self.md_structure.get_or_init(|| {
                let mut preview = self.structure.clone();
                preview.apply_frame(&md.coords, self.structure.cell);
                preview.space_group = None;
                preview
            });
        }
        if self.page == InspectorPage::Compute
            && !self.show_working
            && let Some(preview) = self.trajectory_structure()
        {
            preview
        } else {
            &self.structure
        }
    }

    fn mode_displacement(&self) -> Option<(&[[f64; 3]], f64)> {
        if self.live_md().is_some()
            || self.page != InspectorPage::Compute
            || self.show_working
            || self.mode_phase == 0.0
        {
            return None;
        }
        let mode = self.compute_result.as_ref()?.modes.get(self.active_mode)?;
        Some((
            &mode.displacements,
            self.mode_phase.sin() * f64::from(self.mode_amplitude),
        ))
    }

    // Playback reuses a fixed equilibrium scene for projection. Materialize
    // displaced positions only when measuring or copying the moving atoms.
    fn displayed_structure(&self) -> &Structure {
        let structure = self.equilibrium_structure();
        let Some((vectors, amplitude)) = self.mode_displacement() else {
            return structure;
        };
        self.displaced_structure.get_or_init(|| {
            let mut displaced = structure.clone();
            for (atom, &vector) in displaced.atoms.iter_mut().zip(vectors) {
                atom.xyz = add3(atom.xyz, structure::scale3(vector, amplitude));
            }
            displaced
        })
    }

    fn refresh_displayed_frame(&mut self) {
        self.preview_structure.take();
        self.displaced_structure.take();
        self.sync_selection_inputs();
    }

    fn bump_compute_rev(&mut self) {
        self.preview_structure.take();
        self.displaced_structure.take();
        self.compute_result_rev = self.compute_result_rev.wrapping_add(1);
        #[cfg(not(target_arch = "wasm32"))]
        self.discard_stale_orbitals();
    }

    fn show_selected_mode(&mut self) {
        if let Some(path) = &self.neb_summary
            && path.mode_saddle.is_some()
            && let Some(result) = &mut self.compute_result
        {
            result.active_frame = path.ts_image;
            self.show_working = false;
            self.preview_structure.take();
        }
        self.displaced_structure.take();
        self.sync_selection_inputs();
    }

    fn reset_mode_animation(&mut self) {
        self.active_mode = 0;
        self.mode_animating = false;
        self.mode_phase = 0.0;
        self.mode_last_tick = None;
    }

    fn invalidate_compute(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.orbitals.clear();
        self.reset_mode_animation();
        self.cancel_compute_if_running("Canceled (structure edited)");
        self.clean_job.cancel();
        self.compute_result = None;
        self.result_history.take();
        self.show_working = false;
        self.conformer_ensemble = None;
        self.compare_conformers = false;
        self.neb_summary = None;
        self.bump_compute_rev();
        self.pre_apply_structure = None;
        self.compute_source_state_id = None;
    }

    fn record_undo(
        &mut self,
        mut before: StudioSnapshot,
        structure_changed: bool,
        invalidate_compute: bool,
    ) {
        if before.structure.cell.is_some() != self.structure.cell.is_some() {
            before.mode_input = Some(Box::new(self.input.clone()));
        }
        if !before.structure.same_atom_order(&self.structure)
            && !before.structure.same_site_positions(&self.structure)
        {
            self.sterimol_axis = None;
            self.buried_center_atom = None;
            self.buried_contributors = None;
            self.buried_pick = None;
        }
        self.push_undo_snapshot(before);
        self.allocate_state_id(structure_changed);
        self.active_slider = None;
        if invalidate_compute {
            self.invalidate_compute();
        }
    }

    fn push_undo_snapshot(&mut self, before: StudioSnapshot) {
        self.undo_stack.push(before);
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn remember_input_format(&mut self) {
        let format = self.input.format;
        if InputFormat::MOLECULAR.contains(&format) {
            self.molecular_format = format;
        } else if format.is_periodic_code() {
            self.periodic_format = format;
        }
    }

    // ASE and extXYZ work in both modes. Only switch incompatible programs.
    fn sync_input_format(&mut self) {
        let format = self.input.format;
        let next = if self.structure.cell.is_some() && InputFormat::MOLECULAR.contains(&format) {
            self.periodic_format
        } else if self.structure.cell.is_none() && format.is_periodic_code() {
            // A molecular preset can also be chosen while the cell is active.
            // Returning from VASP or QE must use the program that owns it.
            if self.molecular_format.is_molecular_qc() {
                InputFormat::MOLECULAR
                    .into_iter()
                    .find(|fmt| fmt.qc_program() == Some(self.input.method_program))
                    .unwrap_or(self.molecular_format)
            } else {
                self.molecular_format
            }
        } else {
            return;
        };
        self.remember_input_format();
        self.input.format = next;
        self.select_input_file(0);
    }

    // Replacing a structure resets its electronic overrides. Ordinary geometry
    // edits deliberately leave the current input settings alone.
    fn begin_replacement(&mut self) {
        let mut before = self.snapshot();
        before.replaced_input = Some(Box::new(self.input.clone()));
        self.input.charge.clear();
        self.input.multiplicity.clear();
        self.record_undo(before, true, true);
        self.selection.clear();
        self.sterimol_axis = None;
        self.buried_center_atom = None;
        self.buried_contributors = None;
        self.buried_pick = None;
        self.bond_anchor = None;
        self.hover = None;
        self.select_input_file(0);
    }

    fn replace_structure(&mut self, structure: Structure) {
        self.begin_replacement();
        self.structure = structure;
        self.active_preset = None;
        self.repeat = [1; 3];
        self.show_polyhedra = self.structure.has_polyhedra();
        self.atom_table_fractional = self.structure.cell.is_some();
        self.sync_cell_inputs();
        self.sync_input_format();
        self.compute.sync_for_structure(&self.structure);
        self.camera = Camera3d::for_structure(&self.structure);
        self.fit_camera();
    }

    fn history_inverse(&self, target: &StudioSnapshot) -> StudioSnapshot {
        let mut inverse = if target.geometry_state_id == self.geometry_state_id {
            self.geometry_snapshot()
        } else {
            self.snapshot()
        };
        if target.replaced_input.is_some() {
            inverse.replaced_input = Some(Box::new(self.input.clone()));
        } else if target.mode_input.is_some() {
            inverse.mode_input = Some(Box::new(self.input.clone()));
        }
        inverse
    }

    fn push_undo(&mut self) {
        self.record_undo(self.snapshot(), true, true);
    }

    fn finish_trajectory_edit(&mut self, before: StudioSnapshot) {
        // Applying an identical frame changes the preview controls only.
        // Compare after resolving the cell, bond images and symmetry.
        if self.structure != before.structure {
            self.record_undo(before, true, false);
            self.compute_source_state_id = Some(self.geometry_state_id);
            self.sync_cell_inputs();
        }
        self.bump_compute_rev();
        self.sync_selection_inputs();
    }

    fn push_undo_view_setting(&mut self) {
        self.record_undo(self.geometry_snapshot(), false, false);
    }

    // Only committed edits may clear Redo, invalidate results or cancel jobs.
    fn try_edit<T>(&mut self, edit: impl FnOnce(&mut Structure) -> Result<T, String>) -> Option<T> {
        let before = self.snapshot();
        match edit(&mut self.structure) {
            Ok(_) if self.structure == before.structure => {
                self.status = "No change".into();
                None
            }
            Ok(value) => {
                self.record_undo(before, true, true);
                Some(value)
            }
            Err(reason) => {
                self.structure = before.structure;
                self.status = reason;
                None
            }
        }
    }

    fn miller_indices(&self) -> Option<(i32, i32, i32)> {
        let [h, k, l] = self.miller_inputs.each_ref().map(|v| v.trim().parse().ok());
        let hkl = (h?, k?, l?);
        (hkl != (0, 0, 0)).then_some(hkl)
    }

    fn slab_layers(&self) -> Option<u8> {
        self.slab_layers_input
            .trim()
            .parse()
            .ok()
            .filter(|n| (1..=12).contains(n))
    }

    fn custom_slab_gap(&self) -> Result<f64, String> {
        self.slab_bottom_input
            .trim()
            .parse::<f64>()
            .map_err(|_| "Enter a bottom gap in Å.".into())
    }

    // The renderer's base frame already includes the entire repeated cell,
    // atom radii and axis labels. Skip the extra zoom toward occupied layers.
    fn fit_whole_cell(&mut self) {
        self.interaction_frame = None;
        self.camera.preview_fit = None;
        self.camera.zoom = 1.;
        self.camera.pan = [0.; 2];
    }

    fn vacuum_thickness(&self) -> Option<f64> {
        self.vacuum_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.)
    }

    fn fit_camera(&mut self) {
        self.interaction_frame = None;
        let mut camera = self.camera;
        camera.fit(self.displayed_structure(), self.repeat, self.viewport_size);
        self.camera = camera;
    }

    fn sync_cell_inputs(&mut self) {
        self.cell_inputs = format_cell_inputs(self.structure.cell.as_ref());
    }

    fn select_atom(&mut self, index: usize) {
        self.selection = vec![index];
        self.sync_selection_inputs();
    }

    fn sync_selection_inputs(&mut self) {
        if let [idx] = self.selection[..]
            && let Some(atom) = self.displayed_structure().atoms.get(idx).cloned()
        {
            self.atom_coord_inputs = atom.xyz.map(format_atom_coord);
            self.atom_magmom_input = atom.magmom.to_string();
            self.atom_isotope_input = atom.isotope.map_or_else(String::new, |m| m.to_string());
        }
        if let [a, b] = self.selection[..]
            && let Some(d) = self.displayed_structure().measure_distance(a, b)
        {
            self.bond_length_input = format!("{d:.3}");
            if matches!(self.scan_step_size_input.trim(), "" | "5.0" | "15.0") {
                self.scan_step_size_input = "0.05".into();
            }
        }
        if let [a, b, c] = self.selection[..]
            && let Some(ang) = self.displayed_structure().measure_angle_deg(a, b, c)
        {
            self.bond_angle_input = format!("{ang:.1}");
            if matches!(self.scan_step_size_input.trim(), "" | "0.05" | "15.0") {
                self.scan_step_size_input = "5.0".into();
            }
        }
        if let [a, b, c, d, ..] = self.selection[..]
            && let Some(dih) = self.displayed_structure().measure_dihedral_deg(a, b, c, d)
        {
            self.dihedral_input = format!("{dih:.1}");
            if matches!(self.scan_step_size_input.trim(), "" | "0.05" | "5.0") {
                self.scan_step_size_input = "15.0".into();
            }
        }
    }

    fn selected_xyz(&self) -> Option<(usize, String)> {
        use std::fmt::Write;
        let pose = self.minimum_pose();
        let structure = pose
            .as_deref()
            .unwrap_or_else(|| self.displayed_structure());
        let mut body = String::new();
        let mut count = 0;
        let mut append = |a: &structure::Atom3| {
            if let Some(mass) = a.isotope {
                let _ = write!(body, "{mass}");
            }
            let _ = writeln!(
                body,
                "{:<2} {:>12.6} {:>12.6} {:>12.6}",
                a.element, a.xyz[0], a.xyz[1], a.xyz[2]
            );
            count += 1;
        };
        if self.selection.is_empty() {
            structure.atoms.iter().for_each(append);
        } else {
            for &idx in &self.selection {
                append(structure.atoms.get(idx)?);
            }
        }
        if count == 0 {
            return None;
        }
        let comment = if let Some(cell) = structure.cell {
            let vectors = cell
                .vectors
                .iter()
                .flatten()
                .map(f64::to_string)
                .collect::<Vec<_>>()
                .join(" ");
            format!("Lattice=\"{vectors}\" Properties=species:S:1:pos:R:3")
        } else if pose.is_some() {
            format!("{} · Minimum cone preview", structure.name)
        } else {
            structure.name.clone()
        };
        Some((count, format!("{count}\n{comment}\n{body}")))
    }

    pub(super) fn geometry_readout(&self) -> Option<String> {
        self.selection.first()?;
        let pose = self.minimum_pose();
        let structure = pose
            .as_deref()
            .unwrap_or_else(|| self.displayed_structure());
        let z0 = |v: f64| if v.abs() < 0.0005 { 0.0 } else { v };
        match self.selection.as_slice() {
            [i] => {
                let atom = structure.atoms.get(*i)?;
                let mut text = format!(
                    "{} #{} · ({:.3}, {:.3}, {:.3}) Å",
                    atom.element,
                    i + 1,
                    z0(atom.xyz[0]),
                    z0(atom.xyz[1]),
                    z0(atom.xyz[2])
                );
                if let Some(cell) = &structure.cell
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
                let a = structure.atoms.get(*i)?;
                let b = structure.atoms.get(*j)?;
                let d = structure.measure_distance(*i, *j)?;
                Some(format!(
                    "{} #{} – {} #{}: {d:.3} Å",
                    a.element,
                    i + 1,
                    b.element,
                    j + 1
                ))
            }
            [i, j, k] => {
                let d1 = structure.measure_distance(*i, *j)?;
                let d2 = structure.measure_distance(*j, *k)?;
                let ang = structure.measure_angle_deg(*i, *j, *k)?;
                Some(format!("d12={d1:.3} Å · d23={d2:.3} Å · θ={ang:.1}°"))
            }
            [i, j, k, l, ..] => {
                let ang = structure.measure_angle_deg(*i, *j, *k)?;
                let dih = structure.measure_dihedral_deg(*i, *j, *k, *l)?;
                Some(format!("θ={ang:.1}° · φ={dih:+.1}°"))
            }
            [] => None,
        }
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.cancel_compute_if_running("Studio closed");
        self.clean_job.cancel();
        crate::canvas::forget_model_images(self.image_owner);
    }
}

fn format_atom_coord(value: f64) -> String {
    format!("{:.3}", if value.abs() < 0.0005 { 0. } else { value })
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

/// The command that edits a drawing's 3D model: here, or for ReShiki Lite in
/// the full app.
#[cfg(not(feature = "desktop-lite"))]
pub(super) const EDIT_MODEL: &str = "Edit in 3D";
#[cfg(feature = "desktop-lite")]
pub(super) use super::files::feedback::full::OPEN as EDIT_MODEL;

/// Suggest a native Studio filename with the canonical `.rsk3d` suffix.
pub(super) fn native_studio_name(name: &str) -> String {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".rsk3d.json") {
        name[..name.len() - ".json".len()].to_owned()
    } else if lower.ends_with(".rsk3d") {
        name.to_owned()
    } else {
        format!("{name}.rsk3d")
    }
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

/// Validates a serialized Studio document before opening it as a 3D Studio tab.
pub(super) fn validate_studio3d_json(text: &str) -> Result<(), String> {
    StudioDocument::from_json(text).map(|_| ())
}

impl App {
    pub(super) fn active_is_studio3d(&self) -> bool {
        self.tab.studio3d.is_some()
    }

    pub(super) fn studio_move_active(&self) -> bool {
        self.tab
            .studio3d
            .as_ref()
            .is_some_and(|studio| studio.dragging_snapshot.is_some())
    }

    pub(super) fn dismiss_studio_inspector_pickers(&mut self) -> bool {
        // Panel visibility is shared by all tabs. The left rail stays present.
        let active = self.tab.id;
        let mut restore_focus = false;
        for tab in std::iter::once(&mut self.tab).chain(&mut self.tabs.background) {
            if let Some(studio) = &mut tab.studio3d {
                studio.set_buried_pick(None);
                if matches!(
                    studio.periodic_picker_opener,
                    Some(particles::TABLE_ID | "studio3d-build-table")
                ) {
                    studio.periodic_picker_opener = None;
                    restore_focus |= tab.id == active;
                }
            }
        }
        restore_focus
    }

    pub(super) fn restore_studio_worker_focus(&self) -> Task<Message> {
        if self
            .tab
            .studio3d
            .as_ref()
            .is_some_and(|studio| studio.worker_focused.get())
        {
            iced::advanced::widget::operate(reshiki::accessibility::FocusControl::new(
                WORKER_COMMAND_ID,
            ))
            .discard()
        } else {
            Task::none()
        }
    }

    fn preferred_workspace_tab(&self, want_studio: bool) -> Option<usize> {
        let preferred = if want_studio {
            self.tabs.last_3d_tab
        } else {
            self.tabs.last_2d_tab
        };
        // Prefer the other half of this linked pair. A document reload
        // invalidates the link even though the tab itself remains open.
        self.strip()
            .enumerate()
            .filter(|(_, tab)| tab.studio3d.is_some() == want_studio)
            .min_by_key(|(i, tab)| {
                let (studio, drawing) = if want_studio {
                    (*tab, &self.tab)
                } else {
                    (&self.tab, *tab)
                };
                let linked = studio
                    .studio3d
                    .as_ref()
                    .and_then(|s| s.origin.as_ref())
                    .is_some_and(|origin| origin.matches_drawing(drawing));
                (
                    !linked,
                    Some(tab.id) != preferred,
                    i.abs_diff(self.tabs.active),
                )
            })
            .map(|(i, _)| i)
    }

    fn start_blank_studio(&mut self) {
        let mut studio = Studio::new(None, Structure::empty(), None, None, [1; 3]);
        studio.drawing_canvas = Some(self.tab.doc.canvas_theme);
        self.tab.doc.canvas_theme = reshiki::canvas_theme::CanvasTheme::Dark;
        self.tab.studio3d = Some(Box::new(studio));
    }

    pub(super) fn studio3d_body(&self) -> Option<Element<'_, Message>> {
        if crate::branding::LITE {
            return None;
        }
        let studio = self.tab.studio3d.as_ref()?;
        let destination = self
            .studio_send_target(studio.origin.as_ref())
            .and_then(|idx| self.strip().nth(idx));
        let can_update = destination.is_some_and(|tab| {
            studio
                .origin
                .as_ref()
                .and_then(|o| o.model.as_ref())
                .is_some_and(|link| link.source_current(&tab.doc, tab.revision))
        });
        let sources = if studio.choosing_neb_source() {
            self.neb_sources()
        } else {
            Vec::new()
        };
        Some(
            view::view(
                studio,
                self.tab.doc.canvas_theme,
                self.tab.doc.color_theme,
                self.studio_inspector_width(),
                can_update,
                destination.map(|tab| tab.name()),
                view::ModelControls {
                    download: self.settings.mlip.download.as_ref(),
                    error: self.settings.mlip.error.as_deref(),
                    pet_disabled: self.appearance.mlip.pet_disabled,
                },
                self.studio_group.as_ref(),
                self.studio_cluster.as_ref().map(|c| c.0.atoms.len()),
                &self.appearance.input_templates,
                sources,
            )
            .map(Message::Studio3d),
        )
    }

    pub(super) fn studio3d_animation_subscription(&self) -> Subscription<Message> {
        if crate::branding::LITE {
            return Subscription::none();
        }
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
        if crate::branding::LITE {
            return None;
        }
        let studio = self.tab.studio3d.as_ref()?;
        if studio.phase.is_some()
            && matches!(
                message,
                Message::Undo
                    | Message::Redo
                    | Message::Delete
                    | Message::SelectAll
                    | Message::Fit
                    | Message::Save
                    | Message::SaveAs
                    | Message::ToggleInspector
                    | Message::Commands(super::command_palette::Action::Open)
                    | Message::Paste
                    | Message::Copy(_)
                    | Message::ContextKey(_)
                    | Message::Escape
                    | Message::Shortcut(super::shortcuts::Action::DeleteKey)
            )
        {
            return Some(Task::none());
        }
        match message {
            Message::Undo
            | Message::Redo
            | Message::Shortcut(_)
            | Message::Delete
            | Message::SelectAll
            | Message::Fit
            | Message::ContextKey(_)
            | Message::Copy(_)
            | Message::Paste
                if self.modal_dialog_open() =>
            {
                Some(Task::none())
            }
            Message::Copy(false) => Some(self.studio3d_action(Action::CopyCluster)),
            Message::Paste => Some(self.studio3d_action(Action::PasteCluster)),
            Message::Escape
                if self.tab.studio3d.as_ref().is_some_and(|studio| {
                    studio.pending_cluster.is_some()
                        && studio.dragging_snapshot.is_none()
                        && studio.context_menu.is_none()
                        && matches!(studio.page, InspectorPage::Cell | InspectorPage::Build)
                }) =>
            {
                Some(self.studio3d_action(Action::CancelCluster))
            }
            Message::Undo => Some(self.studio3d_action(Action::Undo)),
            Message::Redo => Some(self.studio3d_action(Action::Redo)),
            Message::Save => Some(self.save_studio3d_document(false, None)),
            Message::SaveAs => Some(self.save_studio3d_document(true, None)),
            Message::Escape => {
                if let Some(studio) = &mut self.tab.studio3d {
                    if studio.mlip_models_open && studio.dragging_snapshot.is_none() {
                        studio.mlip_models_open = false;
                        return Some(
                            iced::advanced::widget::operate(
                                reshiki::accessibility::FocusControl::new("studio3d-model-picker"),
                            )
                            .discard(),
                        );
                    }
                    if let Some(start) = studio.dragging_snapshot.take() {
                        let changed = studio.state_id != start.state_id;
                        studio.cancel_move(start);
                        studio.status = "Move canceled".into();
                        self.finish_studio_change(changed);
                        self.end_studio_gesture();
                        return Some(Task::none());
                    }
                    if studio.periodic_picker_opener.is_some() {
                        return Some(self.studio3d_action(Action::SetPeriodicPicker(None)));
                    }
                    if studio.buried_pick.is_some() && studio.context_menu.is_none() {
                        return Some(self.studio3d_action(Action::PickBuried(None)));
                    }
                    let had_overlay_or_sel = studio.context_menu.is_some()
                        || studio.bond_anchor.is_some()
                        || !studio.selection.is_empty();
                    studio.selection.clear();
                    studio.bond_anchor = None;
                    studio.context_menu = None;
                    if had_overlay_or_sel {
                        studio.status = "Selection cleared".into();
                    } else if studio.tool != Tool::Select {
                        studio.tool = Tool::Select;
                        studio.status = "Rotate / Select tool".into();
                    }
                }
                self.end_studio_gesture();
                Some(Task::none())
            }
            Message::Shortcut(super::shortcuts::Action::DeleteKey) | Message::Delete => {
                Some(self.studio3d_action(Action::DeleteSelected))
            }
            Message::SelectAll => {
                self.end_studio_gesture();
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
            Message::ContextKey(k) => Some(
                TOOL_SHORTCUTS
                    .iter()
                    .find(|(key, ..)| k.eq_ignore_ascii_case(key))
                    .map_or_else(Task::none, |&(_, _, _, tool)| {
                        self.studio3d_action(Action::SetTool(tool))
                    }),
            ),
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
            // Native menu commands can bypass the drawing-only controls.
            // Reject requests here, leaving completions for other tabs alone.
            Message::Imports(super::import::Action::ChooseSvg)
            | Message::PastePicture
            | Message::Inspector(super::InspectorTab::Import | super::InspectorTab::Export)
            | Message::Printing(super::printing::Action::Start(_))
            | Message::Copy(true)
            | Message::CopyImage
            | Message::CopyImageOn(..)
            | Message::CopyForOffice
            | Message::Export(_)
            | Message::ExportAgain
            | Message::ExportFigure(..)
            | Message::ExportSelectionFigure(..)
            | Message::QcExport(super::qc_export::Action::Open)
            | Message::Pages(super::pages::Action::Open)
            | Message::CopyAs(_)
            | Message::CopyChemicalText
            | Message::Duplicate
            | Message::Analyze
            | Message::Stereo(super::stereo::Action::Redraw)
            | Message::Naming(super::naming::Action::Generate)
            | Message::Nmr(super::nmr::Action::Open)
            | Message::Reaction(super::reactions::Action::Open)
            | Message::Mapping(super::reaction_mapping::Action::Open)
            | Message::ObjectToolbar(super::object_toolbar::Action::Layer(_)) => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status = "Switch to a drawing tab to use this command".into();
                }
                Some(Task::none())
            }
            // Ignore 2D-canvas-only edits and shortcuts while viewing a 3D tab.
            Message::Canvas(_)
            | Message::Tool(_)
            | Message::Element(_)
            | Message::Shortcut(_)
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

    /// Finish a visible move before a tab change, close prompt or keyboard
    /// edit can take the release away from the canvas.
    pub(super) fn end_studio_gesture(&mut self) {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.set_buried_pick(None);
        }
        self.finish_studio_drag();
    }

    // Fit, Copy and Save settle pending edits without handing the next
    // atom click back to the editing tool underneath the steric picker.
    fn finish_studio_drag(&mut self) {
        let Some(studio) = &mut self.tab.studio3d else {
            return;
        };
        studio.viewport_visit = studio.viewport_visit.wrapping_add(1);
        // The old inspector no longer owns a slider release. Keep its last
        // accepted value, ending any preview and its Undo group here.
        studio.active_slider = None;
        studio.hover = None;
        studio.context_menu = None;
        if studio.dragging_snapshot.is_some() {
            let _ = self.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
        }
    }

    pub(super) fn studio3d_action(&mut self, action: Action) -> Task<Message> {
        // Lite never opens a Studio tab. Returning here and at the other entry
        // points also lets the compiler leave the Studio out of its executable.
        if crate::branding::LITE {
            return Task::none();
        }
        // Diagram tabs use the Studio tab strip but have no editable structure.
        if self
            .tab
            .studio3d
            .as_deref()
            .is_some_and(Studio::is_phase_diagram)
            && !matches!(
                action,
                Action::Phase(..)
                    | Action::ToggleStudio
                    | Action::OpenNewTab
                    | Action::ImportFile
                    | Action::ImportedFile(..)
                    | Action::OpenHelp
            )
        {
            return Task::none();
        }
        // A tab shortcut can precede an edit or activation from the old
        // inspector in the same widget batch. Only accept the current visit.
        let action = match action {
            Action::CellInput(scope, input) => {
                if !self
                    .tab
                    .studio3d
                    .as_ref()
                    .is_some_and(|studio| studio.viewport_scope() == scope)
                {
                    return Task::none();
                }
                *input
            }
            Action::MlipInput(scope, model, input) => {
                if !self.tab.studio3d.as_ref().is_some_and(|studio| {
                    studio.viewport_scope() == scope && studio.compute.mlip_model == model
                }) {
                    return Task::none();
                }
                *input
            }
            action => action,
        };
        if !self.inspector_open
            && matches!(
                action,
                Action::SetPeriodicPicker(Some(particles::TABLE_ID | "studio3d-build-table"))
            )
        {
            return Task::none();
        }
        match action {
            Action::FitCamera | Action::CopyCluster | Action::SendTo2d => self.finish_studio_drag(),
            Action::Undo
            | Action::Redo
            | Action::PasteCluster
            | Action::ApplyCluster
            | Action::CancelCluster
            | Action::RotateSelection(_)
            | Action::MoveSelection(_)
            | Action::DeleteSelected
            | Action::LoadPreset(_)
            | Action::SetTool(_) => self.end_studio_gesture(),
            _ => {}
        }
        if matches!(
            action,
            Action::PasteCluster
                | Action::ApplyCluster
                | Action::QuickCleanGeometry
                | Action::RelaxNow
        ) && self
            .tab
            .studio3d
            .as_deref_mut()
            .is_some_and(Studio::block_preview_edit)
        {
            return Task::none();
        }
        match action {
            Action::ToggleStudio => {
                let want_studio = !self.active_is_studio3d();
                // Switching back should restore the last document even when
                // the tab we are leaving is still blank.
                if let Some(index) = self.preferred_workspace_tab(want_studio) {
                    self.select_tab(index);
                    return Task::none();
                }
                if want_studio && self.tab.reusable() {
                    self.start_blank_studio();
                    self.tabs.last_3d_tab = Some(self.tab.id);
                    if self.tabs.last_2d_tab == Some(self.tab.id) {
                        self.tabs.last_2d_tab = None;
                    }
                    return Task::none();
                }
                if !want_studio && self.tab.reusable_studio3d() {
                    if let Some(theme) = self.tab.studio3d.take().and_then(|s| s.drawing_canvas) {
                        self.tab.doc.canvas_theme = theme;
                    }
                    self.tool = super::Tool::Select;
                    self.sync_typography();
                    self.error = false;
                    self.tabs.last_2d_tab = Some(self.tab.id);
                    if self.tabs.last_3d_tab == Some(self.tab.id) {
                        self.tabs.last_3d_tab = None;
                    }
                    return Task::none();
                }
                self.add_tab();
                if want_studio {
                    self.start_blank_studio();
                }
                Task::none()
            }
            Action::OpenNewTab => {
                self.add_tab();
                self.start_blank_studio();
                Task::none()
            }
            Action::OpenLinkedFromSelection | Action::OpenLinkedModel(_) => {
                let clicked = if let Action::OpenLinkedModel(atom) = action {
                    Some(atom)
                } else {
                    None
                };
                if let Err(reason) = self.open_linked_studio3d_tab(clicked) {
                    self.status = format!("Edit in 3D — {reason}");
                    self.error = true;
                }
                Task::none()
            }
            Action::SendTo2d => {
                self.request_studio_transfer();
                Task::none()
            }
            Action::SendWithPhosphines { source, contacts } => {
                self.send_with_phosphines(source, contacts);
                Task::none()
            }
            Action::OpenHelp => self.toggle_help(),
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
            Action::Phase(owner, action) => {
                if self
                    .tab
                    .studio3d
                    .as_ref()
                    .is_some_and(|s| s.image_owner == owner)
                {
                    self.phase_action(action)
                } else {
                    Task::none()
                }
            }
            Action::ImportFile => self.pick_studio3d_import(persistence::ImportTarget::Document),
            Action::ImportedFile(tab_id, result) => self.handle_studio3d_import(tab_id, result),
            Action::ImportReferenceOverlay => {
                self.pick_studio3d_import(persistence::ImportTarget::Reference)
            }
            Action::ImportedReferenceOverlay(tab_id, result) => {
                self.handle_reference_overlay_import(tab_id, result);
                Task::none()
            }
            Action::ExportAnimationGif => self.export_studio3d_animation_gif(),
            Action::ExportAnimationPngs => self.export_studio3d_animation_pngs(),
            Action::ExportConformersXyz => self.export_conformers_multixyz(),
            Action::PreviewNebIdpp => self.run_studio_neb(true, false),
            Action::CaptureNebTab(id, endpoint) => {
                let snapshot = self
                    .strip()
                    .find(|tab| tab.id == id)
                    .and_then(|tab| tab.studio3d.as_deref())
                    .map(Studio::neb_snapshot);
                if let Some(studio) = self.tab.studio3d.as_mut() {
                    if let Some(structure) = snapshot {
                        studio.capture_neb_endpoint(endpoint, structure);
                    } else {
                        studio.status = "The source Studio tab was closed.".into();
                    }
                }
                Task::none()
            }
            Action::CreateNebProductTab | Action::OpenNebPair => {
                let Some(source) = self.tab.studio3d.as_deref() else {
                    return Task::none();
                };
                let Some(mut reactant) = source.neb_reactant.clone() else {
                    return Task::none();
                };
                let mut product = if matches!(action, Action::OpenNebPair) {
                    let Some(p) = source.neb_product.as_ref() else {
                        return Task::none();
                    };
                    if let Err(reason) = ensemble::validate_and_align_endpoints(&reactant, p) {
                        if let Some(studio) = &mut self.tab.studio3d {
                            studio.status = reason;
                        }
                        return Task::none();
                    }
                    Some(p.clone())
                } else {
                    None
                };
                // The new tab has no link back to either drawing or original file.
                for atom in reactant
                    .atoms
                    .iter_mut()
                    .chain(product.iter_mut().flat_map(|p| &mut p.atoms))
                {
                    atom.source = None;
                    atom.drawing_input = None;
                    atom.was_drawn_hydrogen = false;
                }
                let mut structure = reactant.clone();
                let role = if product.is_some() { "NEB" } else { "Product" };
                structure.name = format!("{role} · {}", structure.name);
                let mut path = Studio::new(
                    None,
                    structure,
                    None,
                    Some(source.camera.rotation),
                    source.repeat,
                );
                path.compute = source.compute.clone();
                path.compute.legacy_method_unset = false;
                path.compute.sync_for_structure(&path.structure);
                path.neb_images_input.clone_from(&source.neb_images_input);
                path.neb_reactant = Some(reactant);
                path.neb_product = product;
                if path.has_neb_endpoints() {
                    path.status = "Opened both endpoints on a copy of the reactant.".into();
                } else {
                    path.tool = Tool::Move;
                    path.status = "Move atoms, then choose Use current under Product.".into();
                }
                self.open_neb_tab(path);
                Task::none()
            }
            Action::ImportNebProduct => {
                self.pick_studio3d_import(persistence::ImportTarget::NebProduct)
            }
            Action::Import2dTsResult(tab, row) => {
                self.import_2d_ts_result_into_studio(tab, row);
                Task::none()
            }
            Action::ImportedNebProduct(tab_id, result) => {
                self.handle_neb_product_import(tab_id, result);
                Task::none()
            }
            Action::EnsembleFinished(tab_id, job_id, source_geom_id, result) => {
                let visible =
                    self.tabs.temporary_depth == 0 && self.tab.id == tab_id && self.inspector_open;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id)
                    && studio.compute_job.finish(job_id)
                {
                    studio.compute_running_task = None;
                    match result {
                        Ok((comp, ensemble, neb)) => {
                            if studio.geometry_state_id == source_geom_id {
                                let status_msg = if let Some(ens) = &ensemble {
                                    format!(
                                        "Found {} conformers ({} starts, {})",
                                        ens.entries.len(),
                                        ens.generated_starts,
                                        ens.backend_label
                                    )
                                } else if let Some(n) = &neb {
                                    if n.is_idpp_only {
                                        format!(
                                            "IDPP preview · {} images · No energies calculated",
                                            comp.frames.len()
                                        )
                                    } else {
                                        format!(
                                            "CI-NEB · {} · {} · {}",
                                            if comp.converged {
                                                "Converged"
                                            } else {
                                                "Not converged"
                                            },
                                            n.target_label(),
                                            n.barrier_label()
                                        )
                                    }
                                } else {
                                    "Calculation finished".into()
                                };
                                studio.conformer_ensemble = ensemble;
                                studio.compare_conformers = false;
                                studio.neb_summary = neb;
                                studio.compute_source_state_id = Some(source_geom_id);
                                studio.compute_result = Some(comp);
                                studio.result_history.take();
                                studio.show_working = false;
                                studio.reset_mode_animation();
                                studio.pre_apply_structure = None;
                                studio.bump_compute_rev();
                                studio.sync_selection_inputs();
                                studio.status = status_msg;
                                // The expanded endpoint picker can fill the entire inspector.
                                // Reveal only the band the user is still waiting for here.
                                if visible
                                    && studio.page == InspectorPage::Compute
                                    && studio.compute.task == ComputeTask::Neb
                                    && studio.showing_neb_images()
                                    && !studio.choosing_neb_source()
                                {
                                    studio.collapsed_sections.remove("Calculation Results");
                                    return iced::widget::operation::snap_to(
                                        INSPECTOR_SCROLL_ID,
                                        iced::widget::operation::RelativeOffset::END,
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            studio.status = err;
                        }
                    }
                }
                Task::none()
            }
            Action::ExportFinished(tab_id, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    match result {
                        Ok(Some(msg)) => studio.status = msg,
                        Ok(None) => {}
                        Err(err) => studio.status = format!("Export failed: {err}"),
                    }
                }
                Task::none()
            }
            Action::CopyActiveInput => self.copy_studio3d_input(),
            Action::SetInputFormat(fmt) => {
                if let Some(studio) = &mut self.tab.studio3d {
                    match studio
                        .input
                        .set_format(fmt, &self.appearance.input_templates)
                    {
                        Ok(()) => {
                            studio.select_input_file(0);
                            self.finish_studio_change(true);
                        }
                        Err(err) => studio.status = err,
                    }
                }
                Task::none()
            }
            Action::FitCamera
            | Action::AlignBuriedVolume
            | Action::AlignTolmanCone
            | Action::SetTolmanMode(_)
            | Action::AlignSolidAngle { .. } => {
                let width = self.studio_inspector_width();
                if let Some(studio) = &mut self.tab.studio3d {
                    handle_studio_local_action(studio, action);
                    if studio.page == InspectorPage::Analyze
                        && (studio.show_tolman_cone
                            || if studio.solid_angle_mode {
                                studio.show_solid_shadow
                            } else {
                                studio.show_buried_volume
                            })
                    {
                        studio.fit_whole_cell();
                        let vp = view::viewport(
                            studio,
                            self.tab.doc.canvas_theme,
                            self.tab.doc.color_theme,
                        );
                        // Fit both analysis guides along with the model, including
                        // an off-center site or a virtual metal beyond the ligand.
                        let mut guides = Vec::new();
                        if let Some((origin, radius)) = vp
                            .buried_volume
                            .as_ref()
                            .map(|vb| (vb.origin, vb.sphere_radius_a))
                            .or_else(|| {
                                vp.solid_angle
                                    .as_ref()
                                    .map(|angle| (angle.origin, solid::DISPLAY_RADIUS))
                            })
                        {
                            guides.extend((0..8).map(|i| {
                                let offset = [1, 2, 4]
                                    .map(|mask| if i & mask == 0 { -radius } else { radius });
                                add3(origin, studio.camera.unrotate_vec(offset))
                            }));
                        }
                        if let Some(cone) = &vp.tolman_cone {
                            guides.push(cone.apex);
                            guides.extend_from_slice(&cone.rim);
                        }
                        if !guides.is_empty() {
                            studio.camera = vp.fit_preview(studio.viewport_size, &guides);
                        }
                    } else if let Some(positions) = studio
                        .pending_cluster
                        .as_ref()
                        .filter(|_| {
                            matches!(studio.page, InspectorPage::Build | InspectorPage::Cell)
                        })
                        .and_then(|p| p.positions.as_ref().ok())
                    {
                        studio.camera.zoom = 1.;
                        studio.camera.pan = [0.; 2];
                        let vp = view::viewport(
                            studio,
                            self.tab.doc.canvas_theme,
                            self.tab.doc.color_theme,
                        );
                        studio.camera = vp.fit_preview(studio.viewport_size, positions);
                    } else if let Some((_, plan)) =
                        view::group_preview(studio, width, self.studio_group.as_ref())
                    {
                        let vp = view::viewport(
                            studio,
                            self.tab.doc.canvas_theme,
                            self.tab.doc.color_theme,
                        );
                        studio.camera = vp.fit_preview(studio.viewport_size, &plan.positions);
                    }
                }
                Task::none()
            }
            Action::CopyCluster => {
                if let Some(studio) = &mut self.tab.studio3d {
                    let preview = studio
                        .compute_result
                        .as_ref()
                        .filter(|_| studio.page == InspectorPage::Compute && !studio.show_working)
                        .and_then(|r| r.current_frame().map(|frame| (r.active_frame, frame)));
                    let minimum = studio.minimum_pose();
                    let copied = match preview {
                        Some((_, frame))
                            if studio.compute_source_state_id != Some(studio.geometry_state_id)
                                || frame.coords.len() != studio.structure.atoms.len() =>
                        {
                            Err("Frame out of date. Copy the structure from Build.".into())
                        }
                        _ => minimum
                            .as_deref()
                            .unwrap_or_else(|| studio.displayed_structure())
                            .copy_surface_cluster(&studio.selection),
                    };
                    match copied {
                        Ok(cluster) => {
                            let count = plural(cluster.atoms.len(), "atom", "atoms");
                            studio.status = match preview {
                                Some((i, _)) => format!("Copied {count} from frame {}", i + 1),
                                None if minimum.is_some() => {
                                    format!("Copied {count} from Minimum cone preview")
                                }
                                None => format!("Copied {count} for pasting in Studio"),
                            };
                            self.studio_cluster = Some(ClusterClipboard(Arc::new(cluster)));
                        }
                        Err(reason) if self.studio_cluster.is_some() => {
                            studio.status = format!("Previous Studio copy kept. {reason}");
                        }
                        Err(reason) => studio.status = reason,
                    }
                }
                Task::none()
            }
            Action::PasteCluster | Action::ApplyCluster | Action::CancelCluster => {
                let Some(studio) = &mut self.tab.studio3d else {
                    return Task::none();
                };
                let before = studio.state_id;
                let placing = studio.pending_cluster.is_some();
                if matches!(action, Action::PasteCluster) {
                    let Some(clipboard) = &self.studio_cluster else {
                        studio.status = "Copy atoms from a Studio tab first.".into();
                        return Task::none();
                    };
                    studio.paste_cluster(Arc::clone(&clipboard.0));
                } else {
                    handle_studio_local_action(studio, action);
                }
                // Paste and the preview replace each other in the inspector.
                let focus = match (placing, studio.pending_cluster.is_some()) {
                    (false, true) => Some("studio3d-cluster-site-Top"),
                    (true, false) if studio.collapsed_sections.contains("Studio clipboard") => {
                        Some("studio3d-section-Studio clipboard")
                    }
                    (true, false) => Some("studio3d-paste-cluster"),
                    _ => None,
                };
                let changed = studio.state_id != before;
                self.inspector_open = true;
                self.finish_studio_change(changed);
                let scroll = iced::widget::operation::snap_to(
                    INSPECTOR_SCROLL_ID,
                    iced::widget::operation::RelativeOffset::START,
                );
                if let Some(id) = focus {
                    scroll.chain(
                        iced::advanced::widget::operate(reshiki::accessibility::FocusControl::new(
                            id,
                        ))
                        .discard(),
                    )
                } else {
                    scroll
                }
            }
            Action::CopyGroup => {
                let Some(studio) = &mut self.tab.studio3d else {
                    return Task::none();
                };
                match studio.selected_group() {
                    Ok(group) => {
                        let clipboard = GroupClipboard::new(group);
                        studio.status = format!("Copied {} for reuse in Studio", clipboard.formula);
                        self.studio_group = Some(clipboard);
                        studio.tool = Tool::Select;
                        studio.selection.clear();
                        studio.bond_anchor = None;
                        studio.context_menu = None;
                        iced::widget::operation::snap_to(
                            INSPECTOR_SCROLL_ID,
                            iced::widget::operation::RelativeOffset::START,
                        )
                    }
                    Err(reason) => {
                        studio.status = reason;
                        Task::none()
                    }
                }
            }
            Action::ClearCopiedGroup => {
                self.studio_group = None;
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status = "Cleared copied group".into();
                }
                Task::none()
            }
            Action::CopySelectedXyz => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.context_menu = None;
                    let Some((count, xyz)) = studio.selected_xyz() else {
                        studio.status = "No atoms to copy".into();
                        return Task::none();
                    };
                    studio.status = format!("Copied {} as XYZ", plural(count, "atom", "atoms"));
                    return iced::clipboard::write(xyz);
                }
                Task::none()
            }
            Action::SetupMlipWorker(_) => {
                if let Some(studio) = &mut self.tab.studio3d {
                    handle_studio_local_action(studio, action);
                } else {
                    return Task::none();
                }
                self.finish_studio_change(true);
                // The picker button is gone. Reveal and focus the replacement
                // field so Select All and Delete stay inside the command.
                iced::advanced::widget::operate(reshiki::accessibility::FocusControl::new(
                    WORKER_COMMAND_ID,
                ))
                .discard()
            }
            Action::CopyWorkerCmd => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status = "Copied worker command to clipboard".into();
                    return iced::clipboard::write(studio.compute.worker_cmd.clone());
                }
                Task::none()
            }
            Action::CopyZMatrix => {
                if let Some(studio) = &mut self.tab.studio3d {
                    let zm = if studio.zmatrix_input.trim().is_empty() {
                        zmatrix::format_zmatrix(&zmatrix::structure_to_zmatrix(&studio.structure))
                    } else {
                        studio.zmatrix_input.clone()
                    };
                    studio.status = "Copied Z-Matrix to clipboard".into();
                    return iced::clipboard::write(zm);
                }
                Task::none()
            }
            Action::CopyHpcScript => {
                if let Some(studio) = &mut self.tab.studio3d {
                    let script = match studio.submission_script() {
                        Ok(script) => script,
                        Err(error) => {
                            studio.status = error;
                            return Task::none();
                        }
                    };
                    studio.status = format!(
                        "Copied {} submit script · {}",
                        studio.hpc.scheduler.label(),
                        studio.script_target()
                    );
                    return iced::clipboard::write(script);
                }
                Task::none()
            }
            Action::ExportBatchProject => self.export_studio3d_batch_project(),
            Action::SubmitHpcRemote => self.submit_studio3d_hpc_remote(),
            Action::PollHpcQueue => self.poll_studio3d_hpc_queue(),
            Action::HpcSubmitted(tab_id, result) => {
                let failed = result.is_err();
                let output = result.unwrap_or_else(|error| format!("Submission failed: {error}"));
                let first = output.lines().next().unwrap_or("Done");
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.hpc_submitting = false;
                    studio.status = format!("HPC: {first}");
                    studio.hpc_receipt = output;
                } else {
                    // Closing a tab cannot cancel work already sent to a scheduler.
                    let status = format!("Closed Studio tab · HPC: {first}");
                    if let Some(studio) = &mut self.tab.studio3d {
                        studio.status = status;
                    } else {
                        self.status = status;
                        self.error = failed;
                    }
                }
                Task::none()
            }
            Action::HpcQueuePolled(tab_id, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.hpc_queue_output = match result {
                        Ok(output) => output,
                        Err(error) => format!("Queue check failed: {error}"),
                    };
                    if !studio.hpc_submitting {
                        let first = studio
                            .hpc_queue_output
                            .lines()
                            .next()
                            .unwrap_or("Queue empty");
                        studio.status = format!("HPC: {first}");
                    }
                }
                Task::none()
            }
            Action::SaveActiveInput => self.save_studio3d_input(false),
            Action::ExportTrajectory => self.save_studio3d_input(true),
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
            #[cfg(not(target_arch = "wasm32"))]
            Action::RunOrbitals | Action::SelectOrbital(..) | Action::SetOrbitalIsovalue(..) => {
                self.studio_orbital(action)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::OrbitalFinished(tab, id, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab) {
                    studio.finish_orbital(id, result);
                }
                Task::none()
            }
            Action::RunCompute => self.run_studio3d_compute(false, None),
            #[cfg(not(target_arch = "wasm32"))]
            Action::RunScan(index) => self.run_studio3d_compute(false, Some(index)),
            #[cfg(not(target_arch = "wasm32"))]
            Action::EnablePet => {
                self.mlip_settings_action(super::mlip::Action::SetPetEnabled(true))
            }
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
                        studio.displaced_structure.take();
                        studio.mode_phase = (studio.mode_phase + elapsed * std::f64::consts::TAU)
                            .rem_euclid(std::f64::consts::TAU);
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
                    && studio.clean_job.cancel()
                {
                    studio.status = "Clean canceled".into();
                }
                Task::none()
            }
            Action::CleanFinished(tab_id, job_id, source_geom_id, is_post_edit_relax, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id)
                    && studio.clean_job.finish(job_id)
                    && studio.geometry_state_id == source_geom_id
                    && studio.apply_clean_result(result, is_post_edit_relax)
                {
                    self.in_tab(tab_id, |app| {
                        app.tab.revision = app.tab.revision.wrapping_add(1);
                        app.tab.forget_unsaved();
                    });
                }
                Task::none()
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::MdProgress(tab, job_id, source_geom_id, progress) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab)
                    && studio.compute_job.running()
                    && studio.compute_job.id == job_id
                    && studio.geometry_state_id == source_geom_id
                {
                    studio.md_progress = Some(progress);
                    studio.md_structure.take();
                    if studio.live_md().is_some() {
                        studio.bump_compute_rev();
                        studio.sync_selection_inputs();
                    }
                }
                Task::none()
            }
            Action::CancelCompute => {
                if let Some(studio) = &mut self.tab.studio3d
                    && studio.compute_job.running()
                {
                    let was_worker = studio.compute_is_worker;
                    let label = if studio.compute_is_scan {
                        "Relaxed scan canceled"
                    } else if was_worker {
                        "Worker run canceled"
                    } else if studio.md_progress.is_some()
                        || studio.compute_running_task == Some(ComputeTask::MolecularDynamics)
                    {
                        "MD canceled"
                    } else if studio.compute_running_task == Some(ComputeTask::Frequencies) {
                        "Frequency calculation canceled"
                    } else {
                        "Calculation canceled"
                    };
                    studio.cancel_compute_if_running(label);
                    studio.status = label.into();
                }
                Task::none()
            }
            Action::ComputeFinished(tab_id, job_id, source_geom_id, is_worker, result) => {
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id)
                    && studio.compute_job.finish(job_id)
                {
                    studio.compute_running_task = None;
                    studio.clear_md_preview();
                    studio.finish_compute(source_geom_id, is_worker, result);
                }
                Task::none()
            }
            Action::CreateNanoparticle => {
                let Some(studio) = &mut self.tab.studio3d else {
                    return Task::none();
                };
                let structure = match studio.particle.preview() {
                    Ok(particle) => particle.structure(),
                    Err(reason) => {
                        studio.status = reason.into();
                        return Task::none();
                    }
                };
                let mut fresh = Studio::new(None, structure, None, None, [1; 3]);
                fresh.saved_state_id = 0;
                fresh.particle = studio.particle.clone();
                fresh.collapsed_sections.remove(particles::SECTION);
                if fresh.structure.has_metals() {
                    fresh.render_style = RenderStyle::SpaceFilling;
                }
                self.add_imported_studio(fresh);
                iced::widget::operation::snap_to(
                    INSPECTOR_SCROLL_ID,
                    iced::widget::operation::RelativeOffset::START,
                )
            }
            Action::LoadPreset(preset) => {
                let should_open_new_tab = self.tab.studio3d.as_ref().is_some_and(|s| {
                    s.is_dirty() || s.has_destination() || s.compute_result.is_some()
                });
                if should_open_new_tab {
                    let s = Structure::preset(preset);
                    let rep = preset.preview_repeat();
                    let studio = Studio::new(None, s, Some(preset), None, rep);
                    self.add_tab();
                    self.tab.studio3d = Some(Box::new(studio));
                    self.tab.forget_unsaved();
                } else {
                    let mut now_clean = false;
                    if let Some(studio) = &mut self.tab.studio3d {
                        handle_studio_local_action(studio, Action::LoadPreset(preset));
                        // Loading a preset into a clean tab starts a fresh clean document state.
                        studio.mark_saved();
                        now_clean = !studio.is_dirty();
                    }
                    self.tab.untitled_name = None;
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
            // The resize sensor spans tabs and can report a size after a tab switch.
            Action::ViewportSize(owner, size) => {
                if let Some(studio) = &mut self.tab.studio3d
                    && studio.image_owner == owner
                    && size.width > 100.
                    && size.height > 100.
                {
                    studio.viewport_size = size;
                    if !studio.viewport_measured {
                        studio.viewport_measured = true;
                        studio.fit_camera();
                    }
                }
                Task::none()
            }
            other => {
                let Some(studio) = &mut self.tab.studio3d else {
                    self.tab.forget_unsaved();
                    return Task::none();
                };
                // History can precede the release in the same input batch.
                // Finish at key-down and ignore later motion until a new press.
                match other {
                    Action::Undo | Action::Redo if studio.dragging_snapshot.is_some() => {
                        studio.handle_viewport_event(ViewportEvent::EndAtomDrag);
                    }
                    Action::Viewport(ViewportEvent::DragAtom { .. })
                        if studio.dragging_snapshot.is_none() =>
                    {
                        return Task::none();
                    }
                    _ => {}
                }
                let before = studio.state_id;
                // A slider has already committed its edit by the time the drag ends.
                let released = matches!(other, Action::EndSliderDrag);
                let constraint = match other {
                    Action::EndSliderDrag
                        if matches!(
                            studio.active_slider,
                            Some(
                                SliderKind::BondLength
                                    | SliderKind::BondAngle
                                    | SliderKind::Dihedral
                            )
                        ) =>
                    {
                        studio.current_selection_constraint()
                    }
                    Action::ApplyBondLength | Action::ApplyBondAngle | Action::ApplyDihedral => {
                        studio.current_selection_constraint()
                    }
                    _ => None,
                };
                // A retained button can publish Enter after a tab shortcut in the same batch.
                // When the action disables or removes its button, keep focus in the result.
                let mut result_focus = None;
                let other = if let Action::ResultInput(scope, input) = other {
                    let Some(res) = studio
                        .compute_result
                        .as_ref()
                        .filter(|_| studio.viewport_scope() == scope)
                    else {
                        return Task::none();
                    };
                    result_focus = match *input {
                        Action::ScrubTrajectory(0) => Some("next"),
                        Action::ScrubTrajectory(i) if i + 1 == res.frames.len() => Some("previous"),
                        Action::ApplyTrajectoryFrame => Some("revert"),
                        Action::RevertTrajectory => Some("apply"),
                        _ => None,
                    }
                    .map(|key| studio.result_control_id(key));
                    *input
                } else {
                    other
                };
                // Selecting an atom rebuilds the measurement controls. Keep the
                // number field ready for the next endpoint after Return or Pick.
                if matches!(other, Action::SelectAtomFromList(_))
                    && (studio.tool == Tool::Measure || studio.buried_pick.is_some())
                    && !studio.measurement_atom.is_empty()
                {
                    result_focus = Some("studio3d-measure-number".to_owned());
                }
                let editing_setup = matches!(
                    other,
                    Action::ApplyQcTemplate(_)
                        | Action::SetQcJob(_)
                        | Action::InputField(..)
                        | Action::BatchLoadEntry(_)
                        | Action::Undo
                        | Action::Redo
                        | Action::SetDirectCoords(_)
                        | Action::SetBackendFamily(_)
                        | Action::SetMlipModel(_)
                        | Action::SetForceField(_)
                        | Action::SetXtbMethod(_)
                        | Action::SetNativeTight(_)
                        | Action::SetComputeTask(_)
                        | Action::SetFmaxInput(_)
                        | Action::SetStepsInput(_)
                        | Action::SetTempInput(_)
                        | Action::UseHeatCoolExample
                        | Action::SetMdScheduleInput(_)
                        | Action::SetMdTimestepInput(_)
                );
                let opener = studio.periodic_picker_opener;
                let picked = matches!(other, Action::PickPeriodicElement(..));
                handle_studio_local_action(studio, other);
                let focus = match (opener, studio.periodic_picker_opener) {
                    (previous, Some(id)) if previous != Some(id) => {
                        Some(periodic_element_id(studio.picker_symbol().unwrap_or("H")))
                    }
                    (Some(_), None)
                        if picked
                            && studio.structure.atoms.is_empty()
                            && studio.tool == Tool::Atom =>
                    {
                        Some("studio3d-place-origin".to_owned())
                    }
                    (Some(id), None) if !studio.picker_available(id) => {
                        Some(format!("studio3d-tab-{:?}", studio.page))
                    }
                    (Some(id), None) => Some(id.to_owned()),
                    _ => result_focus,
                };
                let changed = studio.state_id != before;
                let relax = studio.relax_after_edit && (released || changed);
                self.finish_studio_change(changed || editing_setup);
                if relax && let Some(constraint) = constraint {
                    return self.run_studio3d_clean(Some(constraint), true);
                }
                focus.map_or_else(Task::none, |id| {
                    iced::advanced::widget::operate(reshiki::accessibility::FocusControl::new(id))
                        .discard()
                })
            }
        }
    }

    fn finish_studio_change(&mut self, changed: bool) {
        if changed {
            self.tab.revision = self.tab.revision.wrapping_add(1);
            if !self.tab.dirty() {
                self.clear_recovery();
            }
        }
        self.tab.forget_unsaved();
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

    fn neb_sources(&self) -> Vec<NebSource> {
        let mut sources = Vec::new();
        for (index, tab) in self.strip().enumerate() {
            if tab.id == self.tab.id {
                continue;
            }
            let number = index + 1;
            if let Some(s) = &tab.studio3d {
                if s.structure.atoms.len() >= 2 {
                    let title = tab.label();
                    let mut label = format!("{number} · {title}");
                    // XYZ imports keep their filename as an unsaved drawing's name.
                    // Resolve it live so Save As and replacement tabs stay distinct.
                    if let Some(origin) = &s.origin
                        && let Some(drawing_index) = self.studio_drawing_index(origin)
                        && let Some(drawing) = self.strip().nth(drawing_index)
                        && (drawing.path.is_some() || drawing.untitled_name.is_some())
                    {
                        let name = drawing.name();
                        if name != title {
                            label.push_str(" · ");
                            label.push_str(&name);
                        }
                    }
                    if s.page == InspectorPage::Compute
                        && !s.show_working
                        && let Some(res) = &s.compute_result
                    {
                        if res.task == ComputeTask::Neb {
                            label.push_str(&format!(" · image {}", res.active_frame + 1));
                        } else {
                            label.push_str(&format!(" · frame {}", res.active_frame + 1));
                        }
                    }
                    sources.push(NebSource::Studio(tab.id, label));
                }
            } else {
                for (i, stored) in tab.doc.science.results.iter().enumerate().rev() {
                    if stored.result.task == reshiki::qcdata::Task::TransitionState {
                        sources.push(NebSource::Drawing(
                            tab.id,
                            stored.row,
                            format!("{number} · {} · 2D TS #{}", tab.label(), i + 1),
                        ));
                    }
                }
            }
        }
        sources
    }

    fn open_neb_tab(&mut self, mut path: Studio) {
        path.page = InspectorPage::Compute;
        path.compute.task = ComputeTask::Neb;
        self.add_tab();
        self.tab.studio3d = Some(Box::new(path));
        self.inspector_open = true;
    }

    fn import_2d_ts_result_into_studio(&mut self, tab: TabId, row: u64) {
        let found = self
            .strip()
            .find(|t| t.id == tab && t.studio3d.is_none())
            .and_then(|t| {
                t.doc
                    .science
                    .results
                    .iter()
                    .find(|s| {
                        s.row == row && s.result.task == reshiki::qcdata::Task::TransitionState
                    })
                    .map(|s| (&t.doc, s.result.as_ref()))
            });
        let Some((doc, calc)) = found else {
            if let Some(studio) = self.tab.studio3d.as_deref_mut() {
                studio.status =
                    "That 2D path is no longer available. Choose another result.".into();
            }
            return;
        };

        match ensemble::import_from_2d_ts_result(doc, calc) {
            Ok((reactant, product, comp, summary)) => {
                let ts_coords = comp
                    .frames
                    .get(summary.ts_image)
                    .map(|f| f.coords.clone())
                    .unwrap_or_else(|| reactant.atoms.iter().map(|a| a.xyz).collect());
                let mut saddle = reactant.clone();
                saddle.name = if summary.has_ts_guess() {
                    "2D Transition State"
                } else {
                    "2D path image"
                }
                .into();
                for (atom, &xyz) in saddle.atoms.iter_mut().zip(&ts_coords) {
                    atom.xyz = xyz;
                }
                saddle.detect_bonds();
                let frames = comp.frames.len();
                let detail = summary.barrier_label();
                let mut path = Studio::new(None, saddle, None, None, [1; 3]);
                path.neb_reactant = Some(reactant);
                path.neb_product = Some(product);
                path.neb_summary = Some(summary);
                path.compute_result = Some(comp);
                path.compute_source_state_id = Some(path.geometry_state_id);
                path.status = format!("Loaded 2D TS path ({frames} images, {detail})");
                self.open_neb_tab(path);
            }
            Err(err) => {
                if let Some(studio) = self.tab.studio3d.as_deref_mut() {
                    studio.status = err;
                }
            }
        }
    }
}

fn handle_studio_local_action(studio: &mut Studio, action: Action) {
    // A shortcut and mouse events can arrive in the same batch.
    let action = match action {
        Action::ViewportInput(scope, event) if scope == studio.viewport_scope() => {
            Action::Viewport(event)
        }
        Action::ViewportInput(..) => return,
        Action::PickPeriodicElement(visit, _)
            if visit != studio.periodic_picker_visit || studio.periodic_picker_opener.is_none() =>
        {
            return;
        }
        action => action,
    };
    // Picking contributors borrows atom clicks without changing the active
    // editing tool or the ordinary selection. Drags still turn the model.
    if let Some(kind) = studio.buried_pick {
        match &action {
            Action::Viewport(
                ViewportEvent::ClickAtom { index, .. }
                | ViewportEvent::DoubleClickAtom { index, .. },
            )
            | Action::SelectAtomFromList(index) => {
                studio.pick_contributor(*index, kind);
                studio.sync_minimum_target();
                studio.measurement_atom.clear();
                return;
            }
            Action::Viewport(ViewportEvent::ClickEmpty { .. }) => {
                studio.set_buried_pick(None);
                studio.status = "Finished picking atoms".into();
                return;
            }
            Action::SelectPage(_)
            | Action::SetTool(_)
            | Action::ToggleSection("Molecular & Steric Descriptors")
            | Action::Undo
            | Action::Redo
            | Action::ClearSelection
            | Action::Viewport(ViewportEvent::ContextMenu { .. }) => {
                studio.set_buried_pick(None);
            }
            _ => {}
        }
    }
    // Keyboard, tool rail, context menu and viewport commands share the same
    // boundary. Selection, measurement and camera navigation remain available.
    if studio.preview_edit_block().is_some() {
        use Action::*;
        let edits = match &action {
            SetTool(tool) => tool.edits_structure(),
            SetActiveElement(_)
            | PickPeriodicElement(..)
            | SetElementGeometry(_)
            | SetBuildPalette(_)
            | SelectFragmentCategory(_)
            | SelectFragmentKind(_)
            | AttachActiveFragmentToSelected
            | QuickCleanGeometry
            | RelaxNow
            | DuplicateSelected
            | RotateSelection(_)
            | MoveSelection(_)
            | SetFragmentAttachSite(_)
            | AttachCopiedGroup { .. }
            | ApplyCluster
            | PositionSlab(_)
            | ApplyOverlayAlignment
            | ConvertToPrimitiveCell
            | ConvertToConventionalCell
            | HexagonalToOrthorhombic
            | ApplyCellStrain
            | RemoveDuplicateAtoms
            | ExtractSphericalShell
            | BuildPolymerChain
            | SetSelectedLayer(_)
            | ClearAllLayers
            | ApplySelectedSpin
            | ApplyZMatrix
            | BatchLoadEntry(_)
            | InvertStereocenter
            | SymmetrizeStructure
            | SetAtomCharge(_)
            | ApplyAtomProperties
            | ToggleInternalFreeze
            | AddInternalScan
            | RemoveInternalConstraint(_)
            | ApplyAtomCoords
            | ContextAddValence
            | SubstituteSelected(_)
            | ToggleFreezeSelected
            | ApplyBondLength
            | ApplyBondAngle
            | ApplyDihedral
            | SlideBondLength(_)
            | SlideBondAngle(_)
            | SlideDihedral(_)
            | SetSelectedBond(_)
            | RemoveSelectedBond
            | DeleteSelected
            | AddHydrogens
            | RemoveHydrogens
            | DetectBonds
            | CenterStructure
            | LoadPreset(_)
            | SetPeriodic(_)
            | ApplyCellParameters
            | BakeSupercell
            | CleaveMillerSlab
            | PlaceAdsorbate
            | ReduceCellMinkowski
            | BuildInterfaceSlab
            | ApplyDoping
            | CreateVacancy
            | InsertInterstitial
            | PackSolvent
            | AddVacuumSlab
            | WrapToCell
            | Viewport(
                ViewportEvent::BeginAtomDrag { .. }
                | ViewportEvent::DragAtom { .. }
                | ViewportEvent::ClickAdsorptionSite(_),
            ) => true,
            Viewport(ViewportEvent::ClickAtom { .. } | ViewportEvent::ClickEmpty { .. }) => {
                matches!(
                    studio.tool,
                    Tool::Atom | Tool::AddValence | Tool::Fragment | Tool::Bond | Tool::Erase
                )
            }
            #[cfg(test)]
            NudgeSelected(_) => true,
            _ => false,
        };
        if edits && studio.block_preview_edit() {
            return;
        }
    }
    let previous_geometry = studio.geometry_state_id;
    let edited_isotope = matches!(action, Action::ApplyAtomProperties);
    let appended_hydrogens = matches!(action, Action::AddHydrogens);
    let preserve_group = matches!(
        action,
        Action::Undo
            | Action::Redo
            // DragAtom already handled symmetry. A rejected drop restores a snapshot.
            | Action::Viewport(ViewportEvent::EndAtomDrag)
            | Action::LoadPreset(_)
            | Action::ApplyTrajectoryFrame
            | Action::RevertTrajectory
            | Action::WrapToCell
            | Action::PositionSlab(_)
            | Action::CenterStructure
            | Action::ReduceCellMinkowski
            | Action::BakeSupercell
    );
    apply_local_action(studio, action);
    studio.sync_minimum_target();
    // Local path previews and TS jumps can replace the displayed frame
    // without editing the structure or starting a new calculation.
    #[cfg(not(target_arch = "wasm32"))]
    studio.discard_stale_orbitals();
    if studio
        .periodic_picker_opener
        .is_some_and(|id| !studio.picker_available(id))
    {
        studio.periodic_picker_opener = None;
    }
    if studio.tool != Tool::Bond {
        studio.bond_anchor = None;
    }
    // Bond and freeze edits keep the same sites. A displaced or replaced
    // site can break the symmetry recorded in the undo snapshot.
    if !preserve_group
        && studio.geometry_state_id != previous_geometry
        && let Some(previous) = studio
            .dragging_snapshot
            .as_ref()
            .or(studio.undo_stack.last())
    {
        let atom_identities_changed = !previous.structure.same_atom_order(&studio.structure);
        // Linked drawings start with a formula title. Compare the old formula
        // only on composition edits, so camera and drag events stay cheap.
        if (atom_identities_changed || edited_isotope)
            && studio.origin.is_some()
            && studio.saved_path.is_none()
            && studio.structure.name == previous.structure.name
            && previous.structure.name == previous.structure.formula_unicode()
        {
            studio.structure.name = studio.structure.formula_unicode();
        }
        if atom_identities_changed {
            if appended_hydrogens {
                // Add H only appends new sites. Keep the exact picked sites,
                // including the distinction between Include and Exclude.
                studio.sterimol_axis = previous.sterimol_axis;
                studio.buried_center_atom = previous.buried_center_atom;
                if let Some(mut set) = previous.buried_contributors.clone() {
                    let mut picked = set.picked.to_vec();
                    picked.resize(studio.structure.atoms.len(), false);
                    set.picked = picked.into();
                    studio.buried_contributors = Some(set);
                    studio.status.push_str(" · New H are not picked");
                }
            } else if !previous.structure.same_site_positions(&studio.structure) {
                if previous.sterimol_axis.is_some()
                    || previous.buried_center_atom.is_some()
                    || previous.buried_contributors.is_some()
                {
                    studio.status.push_str(" · Analysis pins and picks reset");
                }
                studio.sterimol_axis = None;
                studio.buried_center_atom = None;
                studio.buried_contributors = None;
                studio.buried_pick = None;
            }
            // Keep the substrate title useful after removing the starter CO,
            // even if a different adsorbate is placed later.
            let s = &mut studio.structure;
            if studio.active_preset == Some(Preset::Pt111Slab)
                && s.slab
                && s.name == Preset::PT111_CO_NAME
                && ["C", "O"]
                    .into_iter()
                    .any(|element| !s.atoms.iter().any(|a| a.adsorbate && a.element == element))
            {
                studio.active_preset = None;
                s.notes.retain(|note| note != Preset::PT111_CO_NOTE);
                s.name = if s.atoms.iter().any(|a| !a.adsorbate && a.element == "Pt") {
                    "Pt(111) slab".into()
                } else {
                    s.formula_unicode()
                };
            }
        }
        studio
            .structure
            .retire_changed_symmetry(&previous.structure);
    }
}

fn apply_local_action(studio: &mut Studio, action: Action) {
    if !matches!(action, Action::Viewport(_)) {
        studio.context_menu = None;
        // Keep the inline list open across hover redraws. Other commands,
        // including opening the element picker, dismiss it first.
        if !matches!(action, Action::ToggleMlipModels) {
            studio.mlip_models_open = false;
        }
    }
    if !matches!(
        action,
        Action::SlideBondLength(_)
            | Action::SlideBondAngle(_)
            | Action::SlideDihedral(_)
            | Action::SetCopyOpacity(_)
            | Action::SlideBuriedRadius(_)
            | Action::EndSliderDrag
            | Action::Viewport(ViewportEvent::HoverAtom(_))
    ) {
        studio.active_slider = None;
    }
    // These overlays describe the working structure. Choosing one leaves
    // the torsion preview, without discarding the cached minimum.
    let resume_working = matches!(
        action,
        Action::ToggleSterimolAxes
            | Action::SetSterimolFromSelection
            | Action::ToggleSolidShadow
            | Action::SetSolidAngleMode(_)
            | Action::ToggleBuriedVolume
            | Action::AlignBuriedVolume
            | Action::AlignSolidAngle { .. }
            | Action::ToggleShowReferenceOverlay
            | Action::SnapshotReferenceOverlay
            | Action::SetReferenceFromFrame0
            | Action::ApplyTrajectoryFrame
    ) && studio.minimum_pose().is_some();
    if resume_working {
        studio.show_tolman_cone = false;
    }
    match action {
        Action::Undo => {
            if let Some(prev) = studio.undo_stack.pop() {
                studio.redo_stack.push(studio.history_inverse(&prev));
                studio.restore_snapshot(prev);
                studio.sync_cell_inputs();
                studio.status = "Undone".into();
            }
        }
        Action::Redo => {
            if let Some(next) = studio.redo_stack.pop() {
                studio.undo_stack.push(studio.history_inverse(&next));
                studio.restore_snapshot(next);
                studio.sync_cell_inputs();
                studio.status = "Redone".into();
            }
        }
        Action::SelectPage(page) => {
            let was_preview = studio.previewing();
            let was_vibration = studio.mode_preview();
            if page != InspectorPage::Compute {
                studio.mode_animating = false;
                studio.mode_last_tick = None;
            }
            studio.page = page;
            if was_vibration != studio.mode_preview() {
                studio.refresh_displayed_frame();
            } else if was_preview != studio.previewing() {
                studio.sync_selection_inputs();
            }
            studio.status = if was_preview && !studio.previewing() {
                "Showing working structure".into()
            } else {
                format!("{} · {}", studio.structure.name, page.label())
            };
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
        Action::SetActiveElement(el) => studio.activate_element(el),
        Action::SetElementGeometry(geom) => {
            studio.active_geometry = geom;
            studio.activate_palette(BuildPalette::Element);
        }
        Action::SetPeriodicPicker(opener) => {
            if opener.is_some() {
                // A queued choice must not acquire a newly opened target.
                studio.periodic_picker_visit = studio.periodic_picker_visit.wrapping_add(1);
            }
            studio.periodic_picker_opener = opener;
        }
        Action::PickPeriodicElement(_, el) => match studio.periodic_picker_opener.take() {
            Some(particles::TABLE_ID) => studio.particle.edit(particles::Edit::Element(el)),
            Some(_) => studio.activate_element(el),
            None => {}
        },
        Action::SetBuildPalette(palette) => studio.activate_palette(palette),
        Action::SelectFragmentCategory(cat) => {
            studio.fragment_category = cat;
            if studio.active_fragment.category() != cat
                && let Some(&first) = FragmentKind::for_category(cat).first()
            {
                studio.active_fragment = first;
                studio.fragment_attach_site = None;
            }
            studio.activate_palette(BuildPalette::FunctionalGroup);
        }
        Action::SelectFragmentKind(kind) => {
            if studio.active_fragment != kind {
                studio.fragment_attach_site = None;
            }
            studio.active_fragment = kind;
            studio.fragment_category = kind.category();
            studio.activate_palette(BuildPalette::FunctionalGroup);
        }
        Action::SetFragmentAttachSite(site) => {
            studio.fragment_attach_site = site;
            studio.activate_palette(BuildPalette::FunctionalGroup);
            studio.status = format!(
                "{}: join at {}",
                studio.active_fragment.full_label(),
                studio.active_fragment.active_site_label(site)
            );
        }
        Action::AttachCopiedGroup {
            owner,
            target,
            group,
        } => {
            if studio.image_owner != owner || studio.selection.as_slice() != [target] {
                return;
            }
            if let Some(root) = studio.try_edit(|s| s.attach_copied_group(&group, target)) {
                for site in studio.structure.atoms.iter_mut().skip(root) {
                    if let Some(structure::GroupSource::Copied { edit, .. }) =
                        &mut site.group_source
                    {
                        *edit = studio.geometry_state_id;
                    }
                }
                // The new scene already includes every atom in its bounds.
                if studio.camera.preview_fit.is_some() {
                    studio.fit_camera();
                }
                studio.select_atom(root);
                studio.tool = Tool::Select;
                studio.status = format!(
                    "Attached copied group {}",
                    group.structure.formula_unicode()
                );
            }
        }
        Action::AttachActiveFragmentToSelected => {
            if let Some(&anchor) = studio.selection.first() {
                studio.place_fragment(Some(anchor), [0.; 3]);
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
        Action::SmartSelect(kind) => match studio
            .displayed_structure()
            .smart_select(&studio.selection, kind)
        {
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
        Action::SetClusterHeight(value) => studio.update_cluster_preview(|p| p.height = value),
        Action::SetClusterTilt(value) => studio.update_cluster_preview(|p| p.tilt = value),
        Action::SetClusterAzimuth(value) => studio.update_cluster_preview(|p| p.azimuth = value),
        Action::SetClusterSite(site) => studio.update_cluster_preview(|p| {
            p.site = site;
            p.selected_site = None;
        }),
        Action::ApplyCluster => studio.apply_cluster(),
        Action::CancelCluster => {
            if studio.pending_cluster.take().is_some() {
                studio.status = "Placement canceled".into();
            }
        }
        Action::SetTransformAxis(axis) => studio.transform_axis = axis,
        Action::SetTransformAngle(value) => studio.transform_angle = value,
        Action::SetTransformStep(value) => studio.transform_step = value,
        Action::RotateSelection(positive) => studio.transform_selected(true, positive),
        Action::MoveSelection(positive) => studio.transform_selected(false, positive),
        Action::InvertStereocenter => {
            if let [idx] = *studio.selection.as_slice()
                && studio.try_edit(|s| s.invert_stereocenter(idx)).is_some()
            {
                studio.sync_selection_inputs();
                studio.status = format!("Inverted stereocenter #{}", idx + 1);
            }
        }
        Action::SymmetrizeStructure => {
            if studio.structure.cell.is_none()
                && studio.structure.atoms.len() > 1
                && let Some(pg) = studio.try_edit(|s| Ok(s.symmetrize(SYMMETRY_TOLERANCE_ANG)))
            {
                studio.sync_selection_inputs();
                studio.status = format!("Symmetry after adjustment: {pg}");
            }
        }
        Action::SetAtomCharge(q) => {
            let q = q.clamp(-4, 4);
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
                    atom.charge = q;
                }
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
                    if studio
                        .try_edit(|s| {
                            let atom = s.atoms.get_mut(idx).ok_or("Select an atom first")?;
                            atom.magmom = mag;
                            atom.isotope = iso;
                            Ok(())
                        })
                        .is_some()
                    {
                        studio.status = format!("Updated spin/isotope on #{}", idx + 1);
                    }
                    studio.atom_magmom_input = mag.to_string();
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
                    "Froze internal coordinate for relaxation and QC export".into()
                } else {
                    "Unfroze internal coordinate".into()
                };
            }
        }
        Action::SetScanStepsInput(v) => studio.scan_steps_input = v,
        Action::SetScanStepSizeInput(v) => studio.scan_step_size_input = v,
        Action::AddInternalScan => {
            if (2..=4).contains(&studio.selection.len()) {
                let Ok(steps @ 1..=100) = studio.scan_steps_input.trim().parse::<u16>() else {
                    studio.status = "Enter 1 to 100 scan steps".into();
                    return;
                };
                let Ok(step_sz) = studio.scan_step_size_input.trim().parse::<f64>() else {
                    studio.status = "Enter a nonzero scan step size".into();
                    return;
                };
                let sel = studio.selection.clone();
                if studio
                    .try_edit(|structure| {
                        structure
                            .set_internal_scan(&sel, steps, step_sz)
                            .then_some(())
                            .ok_or_else(|| "Enter a nonzero scan step size".into())
                    })
                    .is_some()
                {
                    studio.status = format!("Added {steps}-step 1D PES scan ({step_sz:+.3})");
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
            if studio.render_style != style {
                studio.push_undo_view_setting();
                studio.render_style = style;
            }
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
        Action::ToggleBondOrders => {
            studio.show_bond_orders = !studio.show_bond_orders;
            studio.status = if studio.show_bond_orders {
                "Bonds: Bond types (GaussView style)".into()
            } else {
                "Bonds: Uniform single cylinders".into()
            };
        }
        Action::TogglePolyhedra => {
            studio.push_undo_view_setting();
            studio.show_polyhedra = !studio.show_polyhedra;
        }
        Action::ToggleLook => {
            studio.push_undo_view_setting();
            studio.look = match studio.look {
                Look::Flat => Look::Glossy,
                Look::Glossy => Look::Flat,
            };
            studio.status = match studio.look {
                Look::Flat => "3D look: Flat (CYLview / journal)".into(),
                Look::Glossy => "3D look: Glossy".into(),
            };
        }
        Action::ToggleSection(section) => {
            if !studio.collapsed_sections.remove(section) {
                studio.collapsed_sections.insert(section);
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
                    studio.camera = Camera3d::for_structure(studio.displayed_structure());
                }
                ViewDirection::A => {
                    let v = studio
                        .displayed_structure()
                        .cell
                        .map_or([1.0, 0.0, 0.0], |c| c.vectors[0]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
                ViewDirection::B => {
                    let v = studio
                        .displayed_structure()
                        .cell
                        .map_or([0.0, 1.0, 0.0], |c| c.vectors[1]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
                ViewDirection::C => {
                    let v = studio
                        .displayed_structure()
                        .cell
                        .map_or([0.0, 0.0, 1.0], |c| c.vectors[2]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
                ViewDirection::SlabSide => {
                    let structure = studio.displayed_structure();
                    let Some(cell) = structure.cell.filter(|_| structure.is_slab()) else {
                        studio.status = "Create a slab before using Side view.".into();
                        return;
                    };
                    if let Err(reason) = studio.camera.slab_side(cell) {
                        studio.status = reason;
                        return;
                    }
                    studio.fit_whole_cell();
                    studio.status = "Side view · surface normal up · orthographic".into();
                    return;
                }
                ViewDirection::AStar => {
                    let v = studio
                        .displayed_structure()
                        .cell
                        .and_then(|c| c.reciprocal())
                        .map_or([1.0, 0.0, 0.0], |r| r[0]);
                    studio.camera.look_along_direction(v);
                    studio.camera.perspective = 0.0;
                }
            }
            studio.fit_camera();
        }
        Action::FitCamera => {
            studio.fit_camera();
        }
        Action::Viewport(ev) => studio.handle_viewport_event(ev),
        Action::SelectAtomFromList(idx) => {
            if idx < studio.structure.atoms.len() {
                if studio.tool == Tool::Measure {
                    studio.measurement_atom.clear();
                    studio.handle_viewport_event(ViewportEvent::ClickAtom {
                        index: idx,
                        additive: false,
                        alt: false,
                    });
                } else {
                    studio.select_atom(idx);
                }
            }
        }
        Action::SetMeasurementAtom(v) => studio.measurement_atom = v,
        Action::SetAtomFilter(v) => {
            studio.atom_table_page = (!v.trim().is_empty()).then_some(0);
            studio.atom_filter = v;
        }
        Action::SetAtomTableFractional(frac) => {
            studio.atom_table_fractional = frac;
        }
        Action::SetAtomTablePage(page) => studio.atom_table_page = page,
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
                let Some(atom) = studio.structure.atoms.get(idx) else {
                    return;
                };
                // Keep full precision on axes whose rounded display was untouched.
                let mut xyz = atom.xyz;
                for ((coord, field), value) in
                    xyz.iter_mut().zip(&studio.atom_coord_inputs).zip([x, y, z])
                {
                    if field.trim() != format_atom_coord(*coord) {
                        *coord = value;
                    }
                }
                if xyz != atom.xyz {
                    let before = studio.snapshot();
                    let Some(atom) = studio.structure.atoms.get_mut(idx) else {
                        return;
                    };
                    atom.xyz = xyz;
                    let [x, y, z] = xyz.map(format_atom_coord);
                    studio.status =
                        format!("Moved {} #{} to ({x}, {y}, {z}) Å", atom.element, idx + 1);
                    studio.record_undo(before, true, true);
                } else {
                    studio.status = "Coordinates unchanged".into();
                }
                studio.sync_selection_inputs();
            } else {
                studio.status = "Enter valid finite X, Y, Z coordinates (Å)".into();
            }
        }
        Action::ClearSelection => {
            if studio.tool == Tool::Measure && !studio.selection.is_empty() {
                studio.status = "Measurement cleared".into();
            }
            studio.selection.clear();
            studio.bond_anchor = None;
            studio.periodic_picker_opener = None;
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
            studio.fit_camera();
            studio.status = "Reset 3D view".into();
        }
        Action::ContextAddValence => {
            if let Some(&index) = studio.selection.first() {
                studio.add_valence(index);
            }
        }
        Action::SubstituteSelected(el) => {
            let sel = studio.selection.clone();
            let geometry = studio.active_geometry;
            if !sel.is_empty()
                && let Some(updated) = studio.try_edit(|s| {
                    // The inspector and element tool share molecular replacement rules.
                    if let [i] = sel[..]
                        && s.cell.is_none()
                    {
                        let index = s.place_element_fragment(
                            &el,
                            geometry,
                            ElementPlacement::ReplaceAtomInPlace(i),
                        )?;
                        return Ok(vec![index]);
                    }
                    s.substitute_atoms(&sel, &el);
                    Ok(sel)
                })
            {
                studio.selection = updated;
                studio.sync_selection_inputs();
                studio.status = format!(
                    "Substituted {} with {el}",
                    plural(studio.selection.len(), "atom", "atoms")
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
        #[cfg(test)]
        Action::NudgeSelected(delta) => {
            let selection = studio.selection.clone();
            if studio
                .try_edit(|s| {
                    s.transform_selection_along(&selection, delta, 0., structure::len3(delta))
                })
                .is_some()
            {
                studio.sync_selection_inputs();
            }
        }
        Action::BondLengthInput(v) => studio.bond_length_input = v,
        Action::BondAngleInput(v) => studio.bond_angle_input = v,
        Action::DihedralInput(v) => studio.dihedral_input = v,
        Action::ApplyBondLength => studio.edit_coordinate(SliderKind::BondLength, None),
        Action::ApplyBondAngle => studio.edit_coordinate(SliderKind::BondAngle, None),
        Action::ApplyDihedral => studio.edit_coordinate(SliderKind::Dihedral, None),
        Action::SlideBondLength(v) => studio.edit_coordinate(SliderKind::BondLength, Some(v)),
        Action::SlideBondAngle(v) => studio.edit_coordinate(SliderKind::BondAngle, Some(v)),
        Action::SlideDihedral(v) => studio.edit_coordinate(SliderKind::Dihedral, Some(v)),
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
        Action::EndSliderDrag => studio.active_slider = None,
        Action::SetSelectedBond(reshiki::bonds::DATIVE) => {
            if let Some((index, mut bond)) = studio.selected_dative_bond()
                && bond.order == 1
            {
                bond.order = reshiki::bonds::DATIVE;
                let before = studio.snapshot();
                if let Some(selected) = studio.structure.bonds.get_mut(index) {
                    *selected = bond;
                    let excess_h = studio.structure.excess_phosphine_h(bond);
                    if let Some(h) = excess_h {
                        studio.structure.delete_atoms(&[h]);
                        for i in studio
                            .selection
                            .iter_mut()
                            .chain([&mut bond.a, &mut bond.b])
                        {
                            if *i > h {
                                *i -= 1;
                            }
                        }
                        studio.hover = None;
                        studio.sync_selection_inputs();
                    }
                    studio.record_undo(before, true, true);
                    studio.status = format!("Dative bond #{} → #{}", bond.a + 1, bond.b + 1);
                    if excess_h.is_some() {
                        studio.status.push_str(" · removed inferred P–H");
                    }
                }
            }
        }
        Action::SetSelectedBond(order) => {
            if let [a, b] = studio.selection[..]
                && studio
                    .try_edit(|s| {
                        s.set_bond_order(a, b, order)
                            .then_some(())
                            .ok_or_else(|| "Bond order unchanged".into())
                    })
                    .is_some()
            {
                studio.status = format!("Set bond #{}-#{} order to {order}", a + 1, b + 1);
            }
        }
        Action::RemoveSelectedBond => {
            if let [a, b] = studio.selection[..]
                && studio
                    .try_edit(|s| {
                        s.remove_bond(a, b)
                            .then_some(())
                            .ok_or_else(|| "No bond to remove".into())
                    })
                    .is_some()
            {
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
            if let Some(added) = studio.try_edit(|s| Ok(s.add_hydrogens())) {
                studio.status =
                    format!("Added {}", plural(added, "hydrogen atom", "hydrogen atoms"));
            }
        }
        Action::RemoveHydrogens => {
            if let Some(removed) = studio.try_edit(|s| Ok(s.remove_hydrogens())) {
                studio.selection.clear();
                studio.bond_anchor = None;
                studio.status = format!(
                    "Removed {}",
                    plural(removed, "hydrogen atom", "hydrogen atoms")
                );
            }
        }
        Action::DetectBonds => {
            if studio
                .try_edit(|s| {
                    s.detect_bonds();
                    Ok(())
                })
                .is_some()
            {
                studio.status = format!(
                    "Detected {}",
                    plural(studio.structure.total_bond_count(), "bond", "bonds")
                );
            }
        }
        Action::CenterStructure => {
            if studio
                .try_edit(|s| {
                    s.center_in_cell_or_origin();
                    Ok(())
                })
                .is_some()
            {
                studio.sync_selection_inputs();
                studio.status = "Centered structure".into();
            }
            studio.fit_camera();
        }
        Action::LoadPreset(preset) => {
            studio.begin_replacement();
            studio.structure = Structure::preset(preset);
            studio.active_preset = Some(preset);
            studio.repeat = preset.preview_repeat();
            studio.copy_opacity = if studio.structure.is_slab() {
                0.14
            } else {
                0.34
            };
            studio.show_polyhedra = studio.structure.has_polyhedra();
            studio.atom_table_fractional = preset.is_periodic();
            studio.compute_result = None;
            studio.sync_cell_inputs();
            studio.sync_input_format();
            studio.compute.sync_for_structure(&studio.structure);
            if let Some(first) = studio.structure.atoms.first() {
                studio.dope_from_input = first.element.clone();
            }
            studio.camera = Camera3d::for_structure(&studio.structure);
            studio.fit_camera();
            studio.status = format!("Loaded {}", preset.label());
        }
        Action::SetPeriodic(enabled) => {
            if enabled == studio.structure.cell.is_some() {
                return;
            }
            if enabled {
                let before = studio.snapshot();
                studio.structure.enable_default_cell();
                studio.record_undo(before, true, true);
                studio.show_polyhedra = studio.structure.has_polyhedra();
                studio.camera.perspective = 0.0;
                studio.status = "Enabled periodic unit cell".into();
            } else {
                if studio.try_edit(Structure::remove_cell).is_none() {
                    return;
                }
                studio.repeat = [1, 1, 1];
                studio.show_polyhedra = false;
                studio.atom_table_fractional = false;
                studio.camera.perspective = 0.14;
                studio.status = "Switched to molecular mode".into();
            }
            studio.sync_selection_inputs();
            studio.sync_cell_inputs();
            studio.sync_input_format();
            studio.compute.sync_for_structure(&studio.structure);
            studio.fit_camera();
        }
        Action::EditParticle(edit) => studio.particle.edit(edit),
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
            let Some(old_cell) = studio.structure.cell else {
                return;
            };
            let original = old_cell.parameters();
            let mut params = original;
            let displayed = format_cell_inputs(Some(&old_cell));
            for ((param, field), shown) in params.iter_mut().zip(&studio.cell_inputs).zip(displayed)
            {
                if field.trim() != shown {
                    let Ok(value) = field.trim().parse::<f64>() else {
                        studio.status = "Enter a number for each cell length and angle".into();
                        return;
                    };
                    *param = value;
                }
            }
            if params == original {
                studio.status = "Cell unchanged".into();
                return;
            }
            let [a, b, c, alpha, beta, gamma] = params;
            let Some(new_cell) = Lattice::from_parameters(a, b, c, alpha, beta, gamma) else {
                studio.status = "Cell needs volume, lengths > 0.5 Å and angles 20°–160°".into();
                return;
            };
            if studio
                .try_edit(|s| {
                    // Fractional positions and bond images are invariant under strain.
                    s.store_periodic_bonds();
                    for atom in &mut s.atoms {
                        let frac = old_cell
                            .fractional(atom.xyz)
                            .ok_or("Degenerate unit cell")?;
                        atom.xyz = new_cell.cartesian(frac);
                    }
                    s.cell = Some(new_cell);
                    s.slab = s.slab && s.is_slab();
                    s.space_group = Some("P1 (modified)".into());
                    Ok(())
                })
                .is_some()
            {
                studio.sync_selection_inputs();
                studio.sync_cell_inputs();
                studio.fit_camera();
                studio.status = format!("Updated cell (V = {:.2} Å³)", new_cell.volume());
            }
        }
        Action::SetRepeat(axis, val) => {
            let clamped = val.clamp(1, 4);
            if studio.repeat.get(axis).is_some_and(|&cur| cur != clamped) {
                studio.push_undo_view_setting();
                if let Some(slot) = studio.repeat.get_mut(axis) {
                    *slot = clamped;
                }
                studio.fit_camera();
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
                studio.fit_camera();
                studio.status = "Reset preview repeat to 1×1×1".into();
            }
        }
        Action::SetCopyOpacity(v) => {
            let clamped = v.clamp(0.05, 0.80);
            if (studio.copy_opacity - clamped).abs() > 1e-4 {
                studio.record_slider(SliderKind::CopyOpacity, None);
                studio.copy_opacity = clamped;
            }
        }
        Action::BakeSupercell => {
            let rep = studio.repeat;
            if let Some(n) = studio.try_edit(|s| s.bake_supercell(rep)) {
                studio.repeat = [1, 1, 1];
                studio.selection.clear();
                studio.sync_cell_inputs();
                studio.fit_camera();
                studio.status = format!(
                    "Baked {}×{}×{} supercell ({n} real atoms)",
                    rep[0], rep[1], rep[2]
                );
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
            let Some((h, k, l)) = studio.miller_indices() else {
                studio.status = "Enter integer Miller indices, not all zero".into();
                return;
            };
            let Some(layers) = studio.slab_layers() else {
                studio.status = "Enter 1 to 12 slab layers".into();
                return;
            };
            let Some(vac) = studio
                .vacuum_thickness()
                .filter(|v| (4.0..=30.0).contains(v))
            else {
                studio.status = "Enter 4 to 30 Å of vacuum for cleavage".into();
                return;
            };
            let had_constraints = !studio.structure.constraints.is_empty();
            if let Some(n) = studio.try_edit(|s| s.cleave_miller_slab(h, k, l, layers, vac)) {
                studio.repeat = [1, 1, 1];
                studio.selection.clear();
                studio.show_polyhedra = studio.structure.has_polyhedra();
                studio.sync_cell_inputs();
                studio.camera = Camera3d::for_structure(&studio.structure);
                studio.fit_camera();
                studio.status = if had_constraints {
                    "Slab cleaved. Cleared internal freezes and scans".into()
                } else {
                    format!(
                        "Cleaved ({h}{k}{l}) slab ({}, {} frozen)",
                        plural(n, "atom", "atoms"),
                        studio.structure.frozen_count()
                    )
                };
            }
        }
        Action::ToggleMillerPreview => {
            studio.show_miller_preview = !studio.show_miller_preview;
        }
        Action::SetAdsorbateSite(site) => studio.adsorbate_site = site,
        Action::SetAdsorbateKind(kind) => {
            studio.adsorbate_kind = kind;
            studio.refresh_visible_markers();
        }
        Action::SetAdsorbateHeight(v) => {
            studio.adsorbate_height_input = v;
            studio.refresh_visible_markers();
        }
        Action::SetAdsorbateTilt(v) => {
            studio.adsorbate_tilt_input = v;
            studio.refresh_visible_markers();
        }
        Action::PlaceAdsorbate => {
            let (h, tilt) = match studio.adsorbate_inputs() {
                Ok(inputs) => inputs,
                Err(reason) => {
                    studio.status = reason.into();
                    return;
                }
            };
            let site = studio.adsorbate_site;
            let kind = studio.adsorbate_kind;
            if let Some(added) = studio.try_edit(|s| s.place_adsorbate_on_slab(site, kind, h, tilt))
            {
                studio.selection = added;
                studio.sync_selection_inputs();
                studio.status = format!(
                    "Placed {} on {} site ({h:.2} Å)",
                    studio.adsorbate_kind.label(),
                    studio.adsorbate_site.label()
                );
            }
        }
        Action::ToggleAdsorptionSites => {
            if studio.show_adsorption_sites {
                studio.show_adsorption_sites = false;
                studio.status = "Hidden surface site markers".into();
            } else {
                studio.refresh_marker_status();
            }
        }
        Action::ReduceCellMinkowski => {
            if let Some(system) = studio.try_edit(Structure::reduce_cell_minkowski) {
                studio.sync_cell_inputs();
                studio.sync_selection_inputs();
                studio.status = format!("Reduced unit cell (Minkowski) · {system}");
            }
        }
        Action::SetInterfaceTopPreset(preset) => studio.interface_top_preset = preset,
        Action::SetInterfaceGap(v) => studio.interface_gap_input = v,
        Action::BuildInterfaceSlab => {
            let Some(gap) = studio
                .interface_gap_input
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| (1.2..=6.0).contains(v))
            else {
                studio.status = "Enter an interface gap from 1.2 to 6 Å".into();
                return;
            };
            match studio
                .structure
                .build_interface_with(studio.interface_top_preset, gap)
            {
                Ok((iface, strain, bot_rep, top_rep)) => {
                    let before = studio.snapshot();
                    studio.structure = iface;
                    studio.record_undo(before, true, true);
                    studio.repeat = [1, 1, 1];
                    studio.selection.clear();
                    studio.show_adsorption_sites = false;
                    studio.sync_cell_inputs();
                    studio.compute.sync_for_structure(&studio.structure);
                    studio.sync_input_format();
                    studio.fit_camera();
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
        // Scrubbing is safe, but editing the previous result could silently
        // invalidate the solver's starting geometry.
        Action::ApplyTrajectoryFrame | Action::RevertTrajectory | Action::AlignFrameToStart
            if studio.compute_job.running() => {}
        Action::ApplyTrajectoryFrame | Action::AlignFrameToStart if studio.mode_preview() => {
            studio.status = "Return to the working structure before editing.".into();
        }
        Action::AlignFrameToStart => {
            if studio.structure.atoms.iter().any(|a| a.frozen) {
                studio.status = "Align is disabled when atoms are frozen".into();
                return;
            }
            let aligned_info = if let Some(res) = &mut studio.compute_result
                && res.active_frame > 0
                && let (Some(first), Some(active)) = (
                    res.frames.first().cloned(),
                    res.frames.get(res.active_frame).cloned(),
                )
                && let Some(aligned) =
                    reshiki::materials3d::kabsch_align(&active.coords, &first.coords)
            {
                let frame_idx = res.active_frame;
                if let Some(frame_mut) = res.frames.get_mut(frame_idx) {
                    // Only the preview moves. Keep the working geometry and Revert snapshot.
                    if res.applied_frame == Some(frame_idx) && frame_mut.coords != aligned.aligned {
                        res.applied_frame = None;
                    }
                    let rotate = |v| aligned.rotation.map(|row| structure::dot3(row, v));
                    frame_mut.coords = aligned.aligned;
                    for force in &mut frame_mut.forces {
                        *force = rotate(*force);
                    }
                    if let Some(path) = &mut studio.neb_summary
                        && path.ts_image == frame_idx
                        && let Some(saddle) = &mut path.mode_saddle
                    {
                        for point in &mut Arc::make_mut(saddle).coords {
                            *point = add3(rotate(*point), aligned.translation);
                        }
                        for mode in &mut res.modes {
                            for vector in &mut mode.displacements {
                                *vector = rotate(*vector);
                            }
                        }
                    }
                }
                Some((
                    res.frame_label(frame_idx),
                    aligned.rmsd_ang,
                    aligned.max_deviation_ang,
                ))
            } else {
                None
            };
            if let Some((label, rmsd, max_dev)) = aligned_info {
                studio.result_history.take();
                studio.show_working = false;
                studio.bump_compute_rev();
                studio.sync_selection_inputs();
                studio.status =
                    format!("Aligned {label} to start (RMSD {rmsd:.3} Å · max {max_dev:.3} Å)");
            }
        }
        Action::SetDopeFrom(v) => studio.dope_from_input = v,
        Action::SetDopeTo(v) => studio.dope_to_input = v,
        Action::SetDopeCount(v) => studio.dope_count_input = v,
        Action::ApplyDoping => {
            let Some(count) = studio
                .dope_count_input
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|v| *v > 0)
            else {
                studio.status = "Enter a positive whole number for the dopant count".into();
                return;
            };
            let from = studio.dope_from_input.clone();
            let to = studio.dope_to_input.clone();

            if let Some(n) = studio.try_edit(|s| s.substitute_doping(&from, &to, count)) {
                studio.sync_selection_inputs();
                studio.status = format!("Substituted {n} {from} → {to}");
            }
        }
        Action::CreateVacancy => {
            let el = studio.dope_from_input.clone();

            if let Some(idx) = studio.try_edit(|s| s.create_vacancy(&el)) {
                studio.selection.clear();
                studio.status = format!("Created {el} vacancy (removed #{})", idx + 1);
            }
        }
        Action::SetInterstitialElement(v) => studio.interstitial_element_input = v,
        Action::InsertInterstitial => {
            let el = studio.interstitial_element_input.clone();

            if let Some(idx) = studio.try_edit(|s| s.insert_interstitial(&el)) {
                studio.select_atom(idx);
                studio.status = format!("Inserted interstitial {el} (#{})", idx + 1);
            }
        }
        Action::SetSolventKind(kind) => studio.solvent_kind = kind,
        Action::SetSolventCount(v) => studio.solvent_count_input = v,
        Action::PackSolvent => {
            let Some(count) = studio
                .solvent_count_input
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|v| (1..=64).contains(v))
            else {
                studio.status = "Enter a solvent count from 1 to 64".into();
                return;
            };
            let kind = studio.solvent_kind;
            if let Some(placed) = studio.try_edit(|s| s.pack_solvent(kind, count)) {
                studio.sync_selection_inputs();
                studio.sync_cell_inputs();
                studio.sync_input_format();
                studio.compute.sync_for_structure(&studio.structure);
                studio.fit_camera();
                studio.status =
                    format!("Packed {placed} {} molecules", studio.solvent_kind.label());
            }
        }
        Action::SetSlabBottomInput(v) => studio.slab_bottom_input = v,
        Action::PositionSlab(position) => {
            let gap = match position {
                SlabPosition::Bottom => Some(0.),
                SlabPosition::Center => None,
                SlabPosition::Custom => match studio.custom_slab_gap() {
                    Ok(value) => Some(value),
                    Err(reason) => {
                        studio.status = reason;
                        return;
                    }
                },
            };
            if let Some((below, above)) = studio.try_edit(|s| s.position_slab(gap)) {
                studio.slab_bottom_input.clear();
                studio.sync_selection_inputs();
                studio.fit_whole_cell();
                studio.status =
                    format!("Slab positioned · {below:.3} Å below · {above:.3} Å above");
            }
        }
        Action::SetVacuumInput(v) => studio.vacuum_input = v,
        Action::AddVacuumSlab => {
            let Some(vac) = studio.vacuum_thickness() else {
                studio.status = "Enter a positive vacuum thickness".into();
                return;
            };
            if studio.try_edit(|s| s.add_vacuum_slab(2, vac)).is_some() {
                studio.sync_selection_inputs();
                studio.sync_cell_inputs();
                studio.fit_whole_cell();
                studio.status = format!("Added {vac:.1} Å vacuum along c");
            }
        }
        Action::WrapToCell => {
            if let Some(cell) = studio.structure.cell
                && studio.try_edit(|s| s.wrap_into_cell(cell)).is_some()
            {
                studio.sync_selection_inputs();
                studio.status = "Wrapped atoms into primary unit cell [0, 1)³".into();
            }
        }
        Action::SetBackendFamily(fam) => {
            if studio.compute.family != fam {
                studio.clear_worker_status();
            }
            studio.compute.clear_saved_method_notices();
            studio.compute.family = fam;
            if fam == BackendFamily::ForceField {
                studio.compute.polymer_ff = studio.structure.cell.is_some();
            }
        }
        Action::ToggleMlipModels => studio.mlip_models_open = !studio.mlip_models_open,
        Action::SetMlipModel(model) | Action::SetupMlipWorker(model) => {
            if studio.compute.mlip_model != model || matches!(action, Action::SetupMlipWorker(_)) {
                studio.clear_worker_status();
            }
            studio.compute.clear_saved_method_notices();
            studio.compute.family = BackendFamily::Mlip;
            let is_periodic = studio.structure.cell.is_some();
            studio.compute.set_mlip_model_for(model, is_periodic);
        }
        Action::SetForceField(ff) => {
            studio.compute.clear_saved_method_notices();
            studio.compute.family = BackendFamily::ForceField;
            studio.compute.polymer_ff = false;
            studio.compute.force_field = ff;
        }
        Action::SetXtbMethod(m) => {
            studio.compute.clear_saved_method_notices();
            studio.compute.family = BackendFamily::Xtb;
            studio.compute.xtb_method = m;
        }
        Action::SetComputeTask(task) => studio.compute.task = task,
        Action::SetDevice(dev) => studio.compute.device = dev,
        Action::SetNativeDevice(dev) => studio.compute.native_device = dev,
        Action::SetNativeTight(tight) => studio.compute.native_tight = tight,
        Action::SetFmaxInput(v) => studio.compute.fmax_input = v,
        Action::SetStepsInput(v) => studio.compute.set_step_count(v),
        Action::SetTempInput(v) => studio.compute.temp_k_input = v,
        Action::UseHeatCoolExample => {
            studio.compute.md_timestep_input = "0.5".into();
            studio.compute.md_schedule_input =
                "0:300,400:300,1000:500,1400:500,2000:300,2400:300".into();
        }
        Action::SetMdScheduleInput(v) => studio.compute.md_schedule_input = v,
        Action::SetMdTimestepInput(v) => studio.compute.md_timestep_input = v,
        Action::SetWorkerCmd(v) => {
            studio.compute.worker_cmd = v;
            studio.clear_worker_status();
        }
        Action::TestMlipWorker => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let args = compute::split_command_args(&studio.compute.worker_cmd);
                let exe = args.first().map_or("", String::as_str);
                if exe.is_empty() {
                    studio.compute.worker_status = "Empty worker command".into();
                } else if compute::resolve_worker_exe(&studio.compute.worker_cmd).is_some() {
                    studio.compute.worker_status = format!("Found `{exe}`");
                } else {
                    studio.compute.worker_status = format!("`{exe}` not found or not executable");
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
                res.active_frame = frame_idx.min(res.frames.len().saturating_sub(1));
                let state = if res.applied_frame == Some(res.active_frame) {
                    "Applied"
                } else {
                    "Previewing"
                };
                studio.status = format!(
                    "{state} {} of {}",
                    res.frame_label(res.active_frame),
                    res.frames.len()
                );
                studio.show_working = false;
                studio.reset_mode_animation();
                studio.refresh_displayed_frame();
            }
        }
        Action::ReturnToWorkingStructure => {
            if let Some(res) = &mut studio.compute_result {
                studio.show_working = res.applied_frame.is_none();
                if let Some(applied) = res.applied_frame {
                    res.active_frame = applied;
                }
                studio.reset_mode_animation();
                studio.refresh_displayed_frame();
                studio.status = "Showing working structure".into();
            }
        }
        Action::ApplyTrajectoryFrame => {
            if studio.compute_source_state_id != Some(studio.geometry_state_id) {
                studio.invalidate_compute();
                studio.status = "Cleared stale calculation result after edits".into();
                return;
            }
            if let Some(res) = &studio.compute_result
                && let Some(frame) = res.current_frame()
                && frame.coords.len() == studio.structure.atoms.len()
            {
                // The vibration preview may be a refined saddle, distinct
                // from the numbered image selected for Apply.
                let next = studio.structure_for_frame(frame);
                let idx = res.active_frame;
                let label = res.frame_label(idx);
                let before = studio.snapshot();
                let previous = std::mem::replace(&mut studio.structure, next);
                studio.pre_apply_structure.get_or_insert(previous);
                if let Some(res) = &mut studio.compute_result {
                    res.applied_frame = Some(idx);
                }
                studio.show_working = false;
                studio.reset_mode_animation();
                studio.finish_trajectory_edit(before);
                studio.status = format!("Applied {label} to working structure");
            }
        }
        Action::RevertTrajectory => {
            let before = studio
                .pre_apply_structure
                .as_ref()
                .map(|_| studio.snapshot());
            if let (Some(before), Some(original)) = (before, studio.pre_apply_structure.take()) {
                studio.structure = original;
                if let Some(res) = &mut studio.compute_result {
                    res.applied_frame = None;
                    res.active_frame = 0;
                }
                studio.show_working = true;
                studio.reset_mode_animation();
                studio.finish_trajectory_edit(before);
                studio.status = "Restored the pre-run structure".into();
            } else if let Some(res) = &mut studio.compute_result {
                res.active_frame = 0;
                studio.show_working = false;
                studio.status = format!(
                    "Previewing initial {} (working structure unchanged)",
                    res.frame_label(0)
                );
                studio.refresh_displayed_frame();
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
                studio.show_selected_mode();
            }
        }
        Action::ToggleModeAnimation => {
            if studio
                .compute_result
                .as_ref()
                .and_then(|r| r.modes.get(studio.active_mode))
                .is_some_and(|mode| !mode.displacements.is_empty())
            {
                studio.show_working = false;
                studio.mode_animating = !studio.mode_animating;
                studio.mode_last_tick = None;
                studio.show_selected_mode();
            }
        }
        Action::SetModeAmplitude(amplitude) => {
            studio.mode_amplitude = amplitude;
            studio.displaced_structure.take();
            if !studio.mode_animating {
                studio.sync_selection_inputs();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Action::ToggleOrbital => studio.toggle_orbital(),
        #[cfg(not(target_arch = "wasm32"))]
        Action::CancelOrbitals => studio.cancel_orbital(),
        #[cfg(not(target_arch = "wasm32"))]
        Action::RunOrbitals
        | Action::SelectOrbital(..)
        | Action::SetOrbitalIsovalue(..)
        | Action::OrbitalFinished(..) => {}
        #[cfg(not(target_arch = "wasm32"))]
        Action::RunScan(_)
        | Action::DownloadMlip(_)
        | Action::EnablePet
        | Action::MdProgress(..) => {}
        Action::ModeTick(..)
        | Action::RunCompute
        | Action::RunLocalPreview
        | Action::CancelCompute
        | Action::ComputeFinished(..) => {}
        Action::SetInputFormat(fmt) => {
            if let Err(err) = studio.input.set_format(fmt, &[]) {
                studio.status = err;
            }
        }
        Action::ApplyQcTemplate(tpl) => {
            let name = tpl.name.clone();
            studio.input.apply_template(&tpl);
            studio.select_input_file(0);
            studio.status = format!("Applied preset: {name}");
        }
        Action::SetQcJob(job) => {
            studio.input.qc_job = job;
            studio.input.preset_name = None;
        }
        Action::InputField(field, value) => match field {
            InputField::Method => {
                studio.input.method = value;
                studio.input.preset_name = None;
            }
            InputField::Basis => {
                studio.input.basis = value;
                studio.input.basis_before_gamess = None;
                studio.input.preset_name = None;
            }
            InputField::Extra => {
                studio.input.extra = value;
                studio.input.builtin_keywords = false;
                studio.input.preset_name = None;
            }
            InputField::Charge => studio.input.charge = value,
            InputField::Multiplicity => studio.input.multiplicity = value,
            InputField::Encut => studio.input.encut_ev = value,
            InputField::Kspacing => studio.input.kspacing = value,
        },
        Action::SetDirectCoords(direct) => studio.input.direct_coords = direct,
        Action::SelectInputFile(idx) => studio.select_input_file(idx),
        Action::SelectInputPage(page) => studio.input_preview_page = page,
        Action::SetSterimolFromSelection => {
            if let (Some(&a), Some(&b)) = (studio.selection.first(), studio.selection.get(1))
                && a != b
            {
                studio.sterimol_axis = Some((a, b));
                studio.show_sterimol_axes = true;
                studio.status = format!("Pinned Sterimol axis: #{} → #{}", a + 1, b + 1);
            }
        }
        Action::UnpinSterimolAxis => {
            studio.sterimol_axis = None;
            studio.status = "Sterimol follows the first two selected atoms".into();
        }
        Action::SwapSterimolAxis => {
            if let Some((a, b)) = studio.effective_sterimol_pair() {
                studio.sterimol_axis = Some((b, a));
                studio.status = format!("Swapped Sterimol axis: #{} → #{}", b + 1, a + 1);
            }
        }
        Action::ToggleSterimolAxes => {
            studio.show_sterimol_axes = resume_working || !studio.show_sterimol_axes;
        }
        Action::SetSolidAngleMode(solid) => {
            studio.solid_angle_mode = solid;
            studio.status = if solid {
                "Solid angle · Unscaled radii · No distance cutoff"
            } else {
                "Buried volume · Scaled radii inside the probe"
            }
            .into();
        }
        Action::ToggleSolidShadow => {
            studio.show_solid_shadow = resume_working || !studio.show_solid_shadow;
        }
        Action::AlignSolidAngle { back } => {
            if let Ok(angle) = studio.solid_angle_result() {
                let [_, north, forward] = angle.axes;
                studio
                    .camera
                    .look_with_up(if back { forward.map(|v| -v) } else { forward }, north);
                studio.solid_angle_mode = true;
                studio.show_solid_shadow = true;
                studio.fit_whole_cell();
                studio.status = if back {
                    "Showing the back hemisphere"
                } else {
                    "Showing the front hemisphere"
                }
                .into();
            }
        }
        Action::SetTolmanMode(mode) => {
            studio.tolman_mode = mode;
            if mode == TolmanMode::Minimum {
                studio.show_tolman_cone = true;
                studio.status = "Minimum cone · Ligand torsions only".into();
            } else {
                studio.status = "Cone measured on the working structure".into();
            }
        }
        Action::ToggleTolmanCone => {
            studio.show_tolman_cone = !studio.show_tolman_cone;
        }
        Action::SetTolmanObserved(observed) => {
            studio.tolman_observed = observed;
            studio.status = if observed {
                "Using the measured metal–phosphorus distance"
            } else {
                "Using the standard 2.28 Å distance"
            }
            .into();
        }
        Action::AlignTolmanCone => {
            if let Some(Ok(cone)) = studio.tolman_cone() {
                studio.camera.look_with_up(cone.side, cone.axis);
                studio.show_tolman_cone = true;
                studio.fit_whole_cell();
                studio.status = "View aligned with the cone axis".into();
            }
        }
        Action::SetBuriedCenterAtom(idx) => {
            if idx < studio.structure.atoms.len() {
                studio.buried_center_atom = Some(idx);
                studio.status = format!("Set analysis center to atom #{}", idx + 1);
            }
        }
        Action::UnpinBuriedCenter => {
            studio.buried_center_atom = None;
            studio.status = "Center follows the first selected atom".into();
        }
        Action::ToggleBuriedVolume => {
            studio.show_buried_volume = resume_working || !studio.show_buried_volume;
        }
        Action::AlignBuriedVolume => {
            if let Some(vb) = studio.buried_volume_result() {
                let [_, north, toward_viewer] = vb.axes;
                studio.camera.look_with_up(toward_viewer, north);
                studio.solid_angle_mode = false;
                studio.show_buried_volume = true;
                studio.fit_whole_cell();
                studio.status = format!(
                    "View aligned to the buried volume map at {}",
                    vb.center_label
                );
            }
        }
        Action::SetBuriedRadius(r) | Action::SlideBuriedRadius(r) => {
            // A radius adjustment changes the inspection only. It must not
            // open a geometry edit or create an Undo entry.
            if matches!(action, Action::SlideBuriedRadius(_)) {
                studio.active_slider = Some(SliderKind::BuriedRadius);
            }
            studio.buried_radius_a = r.clamp(2.0, 6.0);
        }
        Action::PickBuried(kind) => {
            studio.set_buried_pick(kind);
            studio.measurement_atom.clear();
            studio.status = match kind {
                Some(BuriedPick::Ligand) => "Click an atom to toggle its ligand · Esc to finish",
                Some(BuriedPick::Atom) => "Click atoms to add or remove them · Esc to finish",
                None => "Finished picking atoms",
            }
            .into();
        }
        Action::UseBuriedSelection => studio.use_buried_selection(),
        Action::ExcludeBuriedPicks(exclude) => {
            if let Some(group) = &mut studio.buried_contributors {
                group.exclude = exclude;
                studio.show_buried_pick_status();
            }
        }
        Action::ResetBuriedPicks => {
            studio.buried_pick = None;
            studio.buried_contributors = None;
            studio.status = "Using all surrounding atoms".into();
        }
        Action::ToggleBuriedIncludeH => {
            studio.buried_include_h = !studio.buried_include_h;
            if studio.buried_contributors.is_some() {
                studio.show_buried_pick_status();
            }
        }
        Action::SnapshotReferenceOverlay => {
            if !studio.structure.atoms.is_empty() {
                let label = format!("Snapshot ({})", studio.structure.name);
                studio.set_reference_overlay(Some(analyze::ReferenceOverlay {
                    label,
                    structure: studio.structure.clone(),
                }));
                studio.show_reference_overlay = true;
                studio.status = "Captured current structure as overlay reference".into();
            }
        }
        Action::SetReferenceFromFrame0 => {
            if let Some(frame0) = studio
                .compute_result
                .as_ref()
                .and_then(|r| r.frames.first())
            {
                let ref_struct = studio.structure_for_frame(frame0);
                let label = studio.first_frame_label();
                studio.set_reference_overlay(Some(analyze::ReferenceOverlay {
                    label: label.into(),
                    structure: ref_struct,
                }));
                studio.show_reference_overlay = true;
                studio.status = format!("Set {label} as overlay reference");
            }
        }
        Action::ClearReferenceOverlay => {
            studio.set_reference_overlay(None);
            studio.status = "Cleared overlay reference".into();
        }
        Action::ToggleShowReferenceOverlay => {
            studio.show_reference_overlay = resume_working || !studio.show_reference_overlay;
        }
        Action::ToggleOverlayHeavyOnly => {
            studio.overlay_heavy_only = !studio.overlay_heavy_only;
        }
        Action::ApplyOverlayAlignment => {
            if studio.structure.cell.is_some() {
                studio.status = "Rigid overlay alignment is disabled for periodic cells".into();
            } else if let Some(ref_ov) = studio.reference_overlay.as_ref()
                && let Ok(aligned) = analyze::compute_overlay_alignment(
                    &studio.structure,
                    &ref_ov.structure,
                    studio.overlay_heavy_only,
                )
            {
                let label = ref_ov.label.clone();
                let rmsd = aligned.all_rmsd_ang;
                let coords = aligned.current_in_reference_frame;
                if studio
                    .try_edit(|s| {
                        for (atom, &xyz) in s.atoms.iter_mut().zip(&coords) {
                            atom.xyz = xyz;
                        }
                        Ok(())
                    })
                    .is_some()
                {
                    studio.sync_selection_inputs();
                    studio.status = format!("Aligned structure to {label} (RMSD {rmsd:.3} Å)");
                }
            }
        }
        Action::SetTrajectoryPlotMode(mode) => {
            studio.trajectory_plot_mode = mode;
        }
        Action::SetRdfPair(pair) => {
            studio.rdf_pair = pair;
        }
        Action::SetConformerStarts(v) => studio.conformer_starts_input = v,
        Action::SetConformerWindow(v) => studio.conformer_window_input = v,
        Action::CompareConformerToBest => {
            if studio.conformer_ensemble.is_some() && !studio.show_working {
                studio.compare_conformers = !studio.compare_conformers;
                studio.status = if studio.compare_conformers {
                    "Comparing the displayed conformer with #1".into()
                } else {
                    "Conformer overlay hidden".into()
                };
            }
        }
        Action::ToggleNebSources => studio.neb_sources_open = !studio.neb_sources_open,
        Action::SetNebReactant => {
            studio.capture_neb_endpoint(NebEndpoint::Reactant, studio.neb_snapshot());
        }
        Action::SetNebProduct => {
            studio.capture_neb_endpoint(NebEndpoint::Product, studio.neb_snapshot());
        }
        Action::SwapNebEndpoints => {
            std::mem::swap(&mut studio.neb_reactant, &mut studio.neb_product);
            studio.invalidate_neb_path();
            studio.status = "Swapped NEB Reactant ↔ Product".into();
        }
        Action::ClearNebEndpoints => {
            studio.neb_reactant = None;
            studio.neb_product = None;
            studio.invalidate_neb_path();
            studio.status = "Cleared NEB endpoints".into();
        }
        Action::SetNebImages(v) => {
            if studio.neb_images_input != v {
                studio.neb_images_input = v;
                let was_running = studio.compute_job.running();
                studio.invalidate_neb_path();
                if !studio.compute_job.running() {
                    studio.status = if was_running {
                        "NEB canceled because the image count changed."
                    } else {
                        "NEB image count changed."
                    }
                    .into();
                }
            }
        }
        Action::JumpToNebTs => {
            if let (Some(summary), Some(res)) =
                (studio.neb_summary.as_ref(), studio.compute_result.as_mut())
            {
                res.active_frame = summary.ts_image.min(res.frames.len().saturating_sub(1));
                studio.status = summary.target_label();
                studio.show_working = false;
                studio.reset_mode_animation();
                studio.refresh_displayed_frame();
            }
        }
        Action::OpenNebInInput => {
            if studio.has_neb_endpoints() {
                studio.neb_input_mode = true;
                studio.select_input_file(0);
                studio.page = InspectorPage::Input;
                studio.status = "Switched to Input tab in TS / NEB mode".into();
            }
        }
        Action::SetNebInputMode(enabled) => {
            studio.neb_input_mode = enabled && studio.has_neb_endpoints();
            studio.select_input_file(0);
        }
        Action::ConvertToPrimitiveCell => {
            let mut msg = None;
            if studio
                .try_edit(|s| {
                    let label = s.convert_to_primitive_cell()?;
                    msg = Some(format!("Converted cell: {label} ({} atoms)", s.atoms.len()));
                    Ok(())
                })
                .is_some()
            {
                studio.sync_cell_inputs();
                studio.selection.clear();
                studio.fit_camera();
                if let Some(m) = msg {
                    studio.status = m;
                }
            }
        }
        Action::ConvertToConventionalCell => {
            let mut msg = None;
            if studio
                .try_edit(|s| {
                    let label = s.convert_to_conventional_cell()?;
                    msg = Some(format!("Converted cell: {label} ({} atoms)", s.atoms.len()));
                    Ok(())
                })
                .is_some()
            {
                studio.sync_cell_inputs();
                studio.selection.clear();
                studio.fit_camera();
                if let Some(m) = msg {
                    studio.status = m;
                }
            }
        }
        Action::HexagonalToOrthorhombic => {
            let mut msg = None;
            if studio
                .try_edit(|s| {
                    let count = s.hexagonal_to_orthorhombic()?;
                    msg = Some(format!(
                        "Converted hexagonal cell to orthorhombic ({count} atoms)"
                    ));
                    Ok(())
                })
                .is_some()
            {
                studio.sync_cell_inputs();
                studio.selection.clear();
                studio.fit_camera();
                if let Some(m) = msg {
                    studio.status = m;
                }
            }
        }
        Action::SetStrainField(idx, value) => {
            if let Some(slot) = studio.strain_inputs.get_mut(idx) {
                *slot = value;
            }
        }
        Action::ApplyCellStrain => {
            let parse_strain = |s: &str| -> Result<f64, &'static str> {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Ok(0.0);
                }
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or("Enter finite numeric strain values.")
            };
            let parsed = (|| -> Result<[f64; 4], &'static str> {
                Ok([
                    parse_strain(&studio.strain_inputs[0])?,
                    parse_strain(&studio.strain_inputs[1])?,
                    parse_strain(&studio.strain_inputs[2])?,
                    parse_strain(&studio.strain_inputs[3])?,
                ])
            })();
            let Ok([ea, eb, ec, sh]) = parsed else {
                studio.status = "Enter finite numeric strain values.".into();
                return;
            };
            if studio
                .try_edit(|s| s.apply_cell_strain(ea, eb, ec, sh))
                .is_some()
            {
                studio.sync_cell_inputs();
                studio.sync_selection_inputs();
                studio.status = format!(
                    "Applied strain (εa={ea:+.1}%, εb={eb:+.1}%, εc={ec:+.1}%, γab={sh:+.1}%)"
                );
            }
        }
        Action::SetDedupeTol(v) => studio.dedupe_tol_input = v,
        Action::RemoveDuplicateAtoms => {
            let tol = studio
                .dedupe_tol_input
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.25);
            let mut removed = 0_usize;
            if studio
                .try_edit(|s| {
                    removed = s.remove_duplicate_atoms(tol);
                    if removed == 0 {
                        Err(format!("No duplicate atoms found within {tol:.2} Å."))
                    } else {
                        Ok(())
                    }
                })
                .is_some()
            {
                studio.selection.clear();
                studio.status = format!(
                    "Removed {} within {tol:.2} Å",
                    plural(removed, "duplicate atom", "duplicate atoms")
                );
            }
        }
        Action::SetShellRadius(v) => studio.shell_radius_input = v,
        Action::ToggleShellWholeMolecules => {
            studio.shell_whole_molecules = !studio.shell_whole_molecules;
        }
        Action::ExtractSphericalShell => {
            let radius = studio
                .shell_radius_input
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 1.5)
                .unwrap_or(5.0);
            let whole = studio.shell_whole_molecules;
            let center = studio
                .selection
                .first()
                .and_then(|&i| studio.structure.atoms.get(i))
                .map(|a| a.xyz)
                .or_else(|| studio.structure.cell.map(|c| c.cartesian([0.5, 0.5, 0.5])))
                .unwrap_or([0.0, 0.0, 0.0]);
            let mut count = 0_usize;
            if studio
                .try_edit(|s| {
                    count = s.extract_spherical_shell(center, radius, whole)?;
                    Ok(())
                })
                .is_some()
            {
                studio.selection.clear();
                studio.repeat = [1, 1, 1];
                studio.atom_table_fractional = false;
                studio.sync_cell_inputs();
                studio.sync_input_format();
                studio.compute.sync_for_structure(&studio.structure);
                studio.fit_camera();
                studio.status =
                    format!("Extracted spherical QM cluster (R={radius:.1} Å, {count} atoms)");
            }
        }
        Action::SetPolymerMonomerA(m) => studio.polymer_monomer_a = m,
        Action::SetPolymerMonomerB(m) => studio.polymer_monomer_b = m,
        Action::SetPolymerArch(arch) => studio.polymer_arch = arch,
        Action::SetPolymerTacticity(tac) => studio.polymer_tacticity = tac,
        Action::SetPolymerDegree(deg) => studio.polymer_degree_input = deg,
        Action::BuildPolymerChain => {
            let degree = studio
                .polymer_degree_input
                .trim()
                .parse::<usize>()
                .unwrap_or(6)
                .clamp(2, 30);
            let spec = polymer::PolymerSpec {
                monomer_a: studio.polymer_monomer_a,
                monomer_b: studio.polymer_monomer_b,
                architecture: studio.polymer_arch,
                tacticity: studio.polymer_tacticity,
                degree,
                seed: 42,
            };
            let chain = polymer::build_polymer_chain(&spec);
            let name = chain.name.clone();
            let atoms = chain.atoms.len();
            if studio
                .try_edit(|s| {
                    *s = chain;
                    Ok(())
                })
                .is_some()
            {
                studio.active_preset = None;
                studio.selection.clear();
                studio.repeat = [1, 1, 1];
                studio.atom_table_fractional = false;
                studio.sync_cell_inputs();
                studio.sync_input_format();
                studio.compute.sync_for_structure(&studio.structure);
                studio.fit_camera();
                studio.status = format!("Built polymer chain: {name} ({atoms} atoms)");
            }
        }
        Action::SetSelectedLayer(layer) => {
            if studio.selection.is_empty() {
                studio.status = "Select atoms first to assign an ONIOM / QM-MM layer.".into();
            } else {
                let sel = studio.selection.clone();
                let count = sel.len();
                if studio
                    .try_edit(|s| {
                        for &idx in &sel {
                            if let Some(atom) = s.atoms.get_mut(idx) {
                                atom.layer = layer;
                            }
                        }
                        Ok(())
                    })
                    .is_some()
                {
                    studio.status = format!(
                        "Assigned {} to {} layer",
                        plural(count, "atom", "atoms"),
                        layer.label()
                    );
                }
            }
        }
        Action::ClearAllLayers => {
            if studio.structure.has_oniom_layers()
                && studio
                    .try_edit(|s| {
                        for atom in &mut s.atoms {
                            atom.layer = OniomLayer::None;
                        }
                        Ok(())
                    })
                    .is_some()
            {
                studio.status = "Cleared all ONIOM / QM-MM layer tags".into();
            }
        }
        Action::SetSpinInput(v) => studio.spin_input = v,
        Action::ApplySelectedSpin => {
            if studio.selection.is_empty() {
                studio.status = "Select atoms first to set initial spin.".into();
            } else if let Ok(spin) = studio.spin_input.trim().parse::<f32>()
                && spin.is_finite()
                && spin.abs() <= 20.0
            {
                let sel = studio.selection.clone();
                let count = sel.len();
                if studio
                    .try_edit(|s| {
                        for &idx in &sel {
                            if let Some(atom) = s.atoms.get_mut(idx) {
                                atom.magmom = spin;
                            }
                        }
                        Ok(())
                    })
                    .is_some()
                {
                    studio.status = format!(
                        "Set initial spin {spin:+.1} μB on {}",
                        plural(count, "atom", "atoms")
                    );
                }
            } else {
                studio.status = "Enter a valid spin moment in [-20, 20] μB.".into();
            }
        }
        Action::SyncZMatrixFromStructure => {
            let rows = zmatrix::structure_to_zmatrix(&studio.structure);
            studio.zmatrix_input = zmatrix::format_zmatrix(&rows);
            studio.zmatrix_synced = true;
            studio.status = format!("Synced Z-Matrix ({} internal coordinate rows)", rows.len());
        }
        Action::SetZMatrixInput(v) => {
            studio.zmatrix_input = v;
            studio.zmatrix_synced = false;
        }
        Action::ApplyZMatrix => match zmatrix::parse_zmatrix(&studio.zmatrix_input) {
            Ok(mut parsed) => {
                let count = parsed.atoms.len();
                if parsed.atoms.iter().map(|a| &a.element).eq(studio
                    .structure
                    .atoms
                    .iter()
                    .map(|a| &a.element))
                {
                    if studio
                        .try_edit(|s| {
                            for (atom, new_atom) in s.atoms.iter_mut().zip(&parsed.atoms) {
                                atom.xyz = new_atom.xyz;
                            }
                            s.detect_bonds();
                            Ok(())
                        })
                        .is_some()
                    {
                        studio.sync_selection_inputs();
                        studio.status = format!(
                            "Updated coordinates from Z-Matrix ({})",
                            plural(count, "atom", "atoms")
                        );
                    }
                } else {
                    if !studio.structure.name.trim().is_empty() {
                        parsed.name.clone_from(&studio.structure.name);
                    }
                    studio.replace_structure(parsed);
                    studio.status = format!(
                        "Rebuilt 3D geometry from Z-Matrix ({})",
                        plural(count, "atom", "atoms")
                    );
                }
            }
            Err(err) => {
                studio.status = format!("Z-Matrix error: {err}");
            }
        },
        Action::BatchAddCurrent => {
            if !studio.structure.atoms.is_empty() {
                let name = if studio.structure.name.trim().is_empty() {
                    format!("Structure_{}", studio.batch_queue.len() + 1)
                } else {
                    studio.structure.name.clone()
                };
                // Only attach an energy when the active result actually describes this geometry.
                let energy_ev = (studio.compute_source_state_id == Some(studio.geometry_state_id))
                    .then_some(studio.compute_result.as_ref())
                    .flatten()
                    .and_then(|r| {
                        let matches_working = r.applied_frame == Some(r.active_frame)
                            || (r.frames.len() == 1 && r.active_frame == 0);
                        matches_working
                            .then(|| r.frames.get(r.active_frame).and_then(|f| f.energy_ev))
                            .flatten()
                    });
                studio.batch_queue.push(hpc::BatchEntry {
                    name: name.clone(),
                    structure: studio.structure.clone(),
                    energy_ev,
                    rel_kcal: None,
                    charge: studio.input.charge.clone(),
                    multiplicity: studio.input.multiplicity.clone(),
                });
                studio.status = format!("Queued '{name}' ({} in batch)", studio.batch_queue.len());
            }
        }
        Action::BatchAddTrajectory => {
            if let Some(res) = &studio.compute_result
                && res.frames.len() >= 2
            {
                let base_structure = studio
                    .pre_apply_structure
                    .as_ref()
                    .unwrap_or(&studio.structure);
                let base_name = base_structure.name.clone();
                let mut min_e = f64::INFINITY;
                for frame in &res.frames {
                    if let Some(e) = frame.energy_ev {
                        min_e = min_e.min(e);
                    }
                }
                let mut added = 0_usize;
                for (i, frame) in res.frames.iter().enumerate() {
                    if frame.coords.len() != base_structure.atoms.len() {
                        continue;
                    }
                    let mut st = base_structure.clone();
                    st.apply_frame(&frame.coords, frame.cell);
                    st.name = format!("{base_name}_frame_{:02}", i + 1);
                    let rel_kcal = frame
                        .energy_ev
                        .filter(|_| min_e.is_finite())
                        .map(|e| (e - min_e) * 23.060548);
                    studio.batch_queue.push(hpc::BatchEntry {
                        name: st.name.clone(),
                        structure: st,
                        energy_ev: frame.energy_ev,
                        rel_kcal,
                        charge: studio.input.charge.clone(),
                        multiplicity: studio.input.multiplicity.clone(),
                    });
                    added += 1;
                }
                let kind = if res.task == ComputeTask::Neb {
                    "images"
                } else {
                    "frames"
                };
                studio.status = format!(
                    "Queued {added} {kind} ({} total in batch)",
                    studio.batch_queue.len()
                );
            }
        }
        Action::BatchLoadEntry(idx) => {
            if let Some(entry) = studio.batch_queue.get(idx) {
                let same_geometry = entry.structure == studio.structure;
                if same_geometry
                    && entry.charge == studio.input.charge
                    && entry.multiplicity == studio.input.multiplicity
                {
                    studio.status = "No change".into();
                    return;
                }
                let charge = entry.charge.clone();
                let multiplicity = entry.multiplicity.clone();
                studio.status = format!("Loaded job {} '{}'", idx + 1, entry.name);
                if same_geometry {
                    // Input edits have their own dirty check. Keep the saved
                    // geometry state and any live calculation on this molecule.
                    let mut before = studio.geometry_snapshot();
                    before.replaced_input = Some(Box::new(studio.input.clone()));
                    studio.push_undo_snapshot(before);
                    studio.select_input_file(0);
                } else {
                    studio.replace_structure(entry.structure.clone());
                }
                studio.input.charge = charge;
                studio.input.multiplicity = multiplicity;
            }
        }
        Action::BatchRemoveEntry(idx) => {
            if idx < studio.batch_queue.len() {
                let removed = studio.batch_queue.remove(idx);
                studio.status = format!("Removed '{}' from batch queue", removed.name);
            }
        }
        Action::BatchClear => {
            studio.batch_queue.clear();
            studio.status = "Cleared batch queue".into();
        }
        Action::SetHpcScheduler(sched) => studio.hpc.scheduler = sched,
        Action::SetHpcHost(host) => studio.hpc.ssh_host = host,
        Action::SetHpcRemoteDir(dir) => studio.hpc.remote_dir = dir,
        Action::SetHpcPartition(part) => studio.hpc.partition = part,
        Action::SetHpcWalltime(wall) => studio.hpc.walltime = wall,
        Action::ToggleStudio
        | Action::OpenNewTab
        | Action::CreateNanoparticle
        | Action::OpenLinkedFromSelection
        | Action::OpenLinkedModel(_)
        | Action::SendTo2d
        | Action::SendWithPhosphines { .. }
        | Action::OpenHelp
        | Action::ViewportInput(..)
        | Action::CellInput(..)
        | Action::MlipInput(..)
        | Action::ResultInput(..)
        | Action::ToggleCanvasTheme
        | Action::SetColorTheme(_)
        | Action::ViewportSize(..)
        | Action::Phase(..)
        | Action::ImportFile
        | Action::ImportedFile(..)
        | Action::ImportReferenceOverlay
        | Action::ImportedReferenceOverlay(..)
        | Action::ExportAnimationGif
        | Action::ExportAnimationPngs
        | Action::ExportFinished(..)
        | Action::ExportConformersXyz
        | Action::PreviewNebIdpp
        | Action::CaptureNebTab(..)
        | Action::CreateNebProductTab
        | Action::OpenNebPair
        | Action::ImportNebProduct
        | Action::Import2dTsResult(..)
        | Action::ImportedNebProduct(..)
        | Action::EnsembleFinished(..)
        | Action::CopyActiveInput
        | Action::CopySelectedXyz
        | Action::CopyCluster
        | Action::PasteCluster
        | Action::CopyGroup
        | Action::ClearCopiedGroup
        | Action::CopyWorkerCmd
        | Action::CopyZMatrix
        | Action::CopyHpcScript
        | Action::ExportBatchProject
        | Action::SubmitHpcRemote
        | Action::PollHpcQueue
        | Action::HpcSubmitted(..)
        | Action::HpcQueuePolled(..)
        | Action::ExportTrajectory
        | Action::SaveActiveInput
        | Action::SaveInputBundle
        | Action::SavedInput(..)
        | Action::SavedStudioDoc(..) => {}
    }
}

#[cfg(test)]
mod tests;
