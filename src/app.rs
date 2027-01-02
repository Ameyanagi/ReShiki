use crate::canvas::{self, Camera, Edit, Tool};
use iced::{Element, Subscription, Task, Theme};
use reshiki::{
    document::{Arrow, Document, History, Point},
    editing::{self, Arrange, Transform},
    engine::{LocalEngine, Request, Response},
    graphics::{BracketSides, Graphic, GraphicChange},
    recovery::{Draft, Recovery},
    transaction::chemistry_changed,
};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::{Arc, Weak};

/// `impl From<$action> for Message` that wraps the action on its way up, so
/// panels write `Action::Foo.into()` instead of a per-module `send`.
macro_rules! message_from {
    ($action:ty, $wrap:expr) => {
        impl From<$action> for crate::app::Message {
            fn from(action: $action) -> Self {
                ($wrap)(action)
            }
        }
    };
}

mod abbreviations;
mod accessibility;
#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
pub(crate) mod agent;
pub(crate) mod animation;
mod arcs;
mod arrow_labels;
mod arrows;
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop-lite"),
    path = "app/assistant_browser.rs"
)]
mod assistant;
mod atom_edits;
mod atom_labels;
mod atom_text;
mod autosave;
mod bond_edits;
#[cfg(test)]
mod browser_fonts_tests;
mod canvas_edit;
mod cleanup;
mod clipboard;
mod color_editor;
mod color_pick;
mod color_popover;
mod color_swatches;
mod command_palette;
mod context_menu;
mod cycles;
mod depth_appearance;
mod dispatch;
mod document_styles;
mod document_tab;
#[cfg(test)]
mod drawing_panel_capture;
mod tables;
use document_tab::DocumentTab;
mod cube;
mod engine_jobs;
pub(crate) mod equipment;
mod equipment_authoring;
mod event_slot;
mod figure_export;
mod figure_panels;
mod file_shortcuts;
mod files;
pub(crate) mod icon_browser;
#[cfg(target_os = "macos")]
mod macos_files;
#[cfg(any(target_os = "macos", test))]
mod macos_menu;
mod model_export;
#[cfg(target_os = "macos")]
pub(crate) use macos_files::install_document_events;
#[cfg(target_os = "macos")]
pub(crate) use macos_menu::install as install_menu_bar;
mod compound_numbers;
#[cfg(any(windows, target_os = "linux"))]
mod desktop;
mod gates;
mod generic;
#[cfg(not(target_arch = "wasm32"))]
mod gif_export;
#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
mod github;
mod graphics;
mod help;
mod history;
#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(any(target_arch = "wasm32", test))]
mod host_tabs;
mod icons;
mod import;
mod inline_text;
mod inspector;
mod inspector_pages;
mod ir_figure;
mod joining;
mod key_object;
mod keyboard_drawing;
mod label_refresh;
mod linked_properties;
mod molecule_shortcuts;
mod naming;
mod nmr;
mod numeric_transforms;
mod object_toolbar;
mod office;
mod symbol_picker;
mod tlc;
#[cfg(any(windows, target_os = "linux"))]
pub(crate) use desktop::install_document_events as install_desktop_events;
mod add_panel;
mod energy_plot;
mod frames_import;
#[cfg(test)]
mod hover_qa;
mod mlip;
mod models3d;
#[cfg(test)]
mod ops_parity_tests;
mod optimization;
mod pages;
mod palettes;
#[cfg(test)]
mod performance;
mod phone;
mod pictures;
mod piece_libraries;
mod popover;
mod printing;
pub(crate) mod profile_animation;
mod prompt;
mod qc_export;
mod reaction_mapping;
mod reactions;
#[cfg(test)]
mod recovery_capture;
mod recovery_manager;
mod results;
mod ring_edits;
#[cfg(test)]
mod rotation_tests;
mod selection_edits;
mod settings_page;
mod shortcut_examples;
#[cfg(test)]
mod shortcut_focus_tests;
mod shortcuts;
mod star_prompt;
mod startup;
mod status_style;
mod stereo;
mod studio3d;
mod style_library;
mod tabs;
mod template_library;
#[cfg(test)]
mod template_style_evidence;
mod theme_files;
mod theme_generator;
mod tool_button;
#[cfg(test)]
mod transaction_tests;
mod typography;
mod updates;
mod view_settings;
mod viewer;
#[cfg(all(target_os = "linux", feature = "wayland-qa"))]
mod wayland_qa;
mod widgets;
#[cfg(windows)]
mod windows_libreoffice_save;
mod workspace;
mod xtb;
#[cfg(target_arch = "wasm32")]
pub(crate) use files::read_length;
#[cfg(target_arch = "wasm32")]
pub(crate) use files::{Picked, check_unread_companions};
#[cfg(target_arch = "wasm32")]
pub(crate) use host_tabs::Front;
pub(crate) use shortcuts::keys as shortcut_keys;
pub(crate) use workspace::text_width;
#[cfg(test)]
pub(crate) use xtb::uv_vis::figure::spectrum as uv_vis_figure;

/// The status bar's idle message.
const READY: &str = "";
const CELL_REMOVED_NOTICE: &str = "Unit cell removed by the edit";

// App::fit_bounds: screen pixels kept free around the fitted drawing, the
// smallest usable viewport side (pixels) and the smallest fitted extent (world
// units), so a tiny drawing is not zoomed in without bound.
const FIT_MARGIN: f32 = 80.0;
const MIN_VIEWPORT: f32 = 100.0;
const MIN_FIT_WIDTH: f32 = 240.0;
const MIN_FIT_HEIGHT: f32 = 200.0;
/// Fit's zoom range; interactive zoom elsewhere clamps to 0.005..5.
const MIN_ZOOM: f32 = 0.005;
const MAX_FIT_ZOOM: f32 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InspectorTab {
    Reactions,
    DrawingStyle,
    ThemeGenerator,
    Assistant,
    Pages,
    Abbreviations,
    Properties,
    IsotopeEnvelope,
    /// Slow, model-based estimates that come with a report; NMR is its one
    /// section today. Instant calculated values stay in Properties.
    Predict,
    Labels,
    Templates,
    /// The Equipment browser, opened by its tool.
    Equipment,
    /// The Icons browser, opened by its tool.
    Icons,
    Import,
    Names,
    Export,
    /// A GitHub drawing's saves and commits.
    #[cfg_attr(
        any(target_arch = "wasm32", all(feature = "desktop-lite", not(test))),
        expect(dead_code, reason = "This edition has no GitHub sign-in")
    )]
    Versions,
}

#[derive(Debug, Clone)]
pub enum Message {
    ModifiersChanged(iced::keyboard::Modifiers),
    WindowSize(iced::Size),
    #[cfg(target_os = "linux")]
    LinuxClipboardWindow(iced::window::Id),
    Accessibility(accessibility::Action),
    /// A request from an attached agent, or the user's answer about its access.
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    Agent(agent::Action),
    ContextMenu(context_menu::Action),
    StyleMenu(color_popover::Action),
    ColorStudio(color_popover::StudioAction),
    ObjectToolbar(object_toolbar::Action),
    InspectorAction(inspector::Action),
    NumericTransform(numeric_transforms::Action),
    Nmr(nmr::Action),
    Phone(phone::Action),
    Updates(updates::Action),
    Star(star_prompt::Action),
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    GitHub(github::Action),
    Reaction(reactions::Action),
    Mapping(reaction_mapping::Action),
    Generic(generic::Action),
    DrawingStyle(document_styles::Action),
    DepthAppearance(depth_appearance::Action),
    InlineText(inline_text::Action),
    AtomText(atom_text::Action),
    Join(joining::Action),
    KeyboardDrawing(keyboard_drawing::Action),
    Optimization(optimization::Action),
    Models3d(models3d::Action),
    Studio3d(studio3d::Action),
    Pages(pages::Action),
    Printing(printing::Action),
    Pictures(pictures::Action),
    Escape,
    Palette(palettes::Action),
    Assistant(assistant::Action),
    ContextKey(String),
    Shortcut(shortcuts::Action),
    AromaticDisplay,
    Abbreviations(abbreviations::Action),
    Labels(atom_labels::Action),
    LabelsReady(
        label_refresh::Key,
        Result<std::sync::Arc<reshiki::atom_labels::refresh::Refresh>, String>,
    ),
    Templates(template_library::Action),
    Equipment(equipment::Action),
    EquipmentAuthoring(equipment_authoring::Action),
    Icons(icon_browser::Action),
    TemplateNavigate(bool),
    InspectorScroll(f32),
    ResetBondDrawing,
    FixedLength(bool),
    FixedAngles(bool),
    DrawingLength(String),
    ChainAtoms(String),
    ChainAngle(String),
    ApplyBondPreset(reshiki::bonds::BondPreset),
    SetBondDative(bool),
    BondPosition(reshiki::bonds::DoublePosition),
    BondColor(String),
    ApplyBondColor,
    Arc(arcs::Action),
    Graphics(graphics::Action),
    Tlc(tlc::Action),
    IrFigure(ir_figure::Action),
    /// Figure panels and lasting layouts.
    Figure(figure_panels::Action),
    /// Catalytic cycles.
    Cycle(cycles::Action),
    Table(tables::Action),
    RemoveMark(u64, usize),
    RotateMark(u64, usize),
    AtomRadical(u8),
    AtomSinglet(bool),
    ToggleInspector,
    Inspector(InspectorTab),
    ReactionBondHover(u64, canvas::BondChangeKind, [u32; 2], bool),
    Imports(import::Action),
    Naming(naming::Action),
    InsertInput,
    ToggleHelp,
    Settings(settings_page::Action),
    /// Export input for Gaussian, ORCA or GAMESS.
    QcExport(qc_export::Action),
    #[cfg(not(target_arch = "wasm32"))]
    GifExport(gif_export::Action),
    ProfileAnimation(profile_animation::Action),
    /// The "Choose what to import" sheet for a file of several frames.
    FramesImport(frames_import::Action),
    CifImport(studio3d::cif::Action),
    /// Predict → xTB: the Calculate card and its runs.
    Xtb(xtb::Action),
    Help(help::Action),
    Commands(command_palette::Action),
    OpenShortcutExamples,
    /// Help › Examples: a mapped reaction for the orbital-symmetry scan.
    OpenScanExample(shortcut_examples::ScanExample),
    Viewport(iced::Size),
    ResizeInspector(f32),
    CanvasInput((u64, u64), Edit),
    Canvas(Edit),
    Tool(Tool),
    MsLabelThreshold(u8),
    Element(String),
    CaptionAction(iced::widget::text_editor::Action),
    TextStyle(reshiki::typography::StyleChange),
    FormatChemicalName,
    /// A callout card beside the selected atom, bond, molecule or object.
    AddCallout,
    /// Show or hide one property line under a whole molecule.
    ToggleProperty(Vec<u64>, reshiki::linked_properties::Property),
    /// Show Formula, Mol. Wt. and Exact Mass under a whole molecule.
    ShowMasses(Vec<u64>),
    NumberCompound(Vec<u64>),
    CompoundLabels(compound_numbers::Action),
    #[cfg(not(target_arch = "wasm32"))]
    CompoundBatch(compound_numbers::batch::Action),
    RenumberCompounds,
    /// The decimal places of a mass line under a whole molecule.
    PropertyPlaces(Vec<u64>, reshiki::linked_properties::Property, u8),
    FontSize(String),
    ApplyFontSize,
    ColorScope(typography::ColorScope),
    ClearRingFill,
    RingEffect(reshiki::ring_fills::RingEffect),
    HighlightStyle(reshiki::highlights::HighlightStyle),
    ClearHighlights,
    TextColor(String),
    ApplyTextColor,
    TextAlign(reshiki::typography::TextAlign),
    LabelAlign(reshiki::abbreviations::LabelAlignment),
    TextSpacing(f32),
    TextWidth(String),
    ApplyTextWidth,
    TextBackground(typography::background::Action),
    Import,
    Example(&'static str),
    Cleanup(cleanup::Action),
    Analyze,
    Stereo(stereo::Action),
    Undo,
    Redo,
    Delete,
    SelectAll,
    InvertSelection,
    Group,
    Ungroup,
    IntegralGroup(bool),
    AddFrame(reshiki::graphics::GraphicKind),
    BracketIon,
    DrawChargeSeparated(Vec<u64>),
    NormalizeDepiction,
    View(view_settings::Action),
    StatusStyle(status_style::Action),
    Appearance(crate::appearance::Mode),
    CanvasTheme(reshiki::canvas_theme::CanvasTheme),
    ColorTheme(reshiki::canvas_theme::ColorTheme),
    QuickDrawingStyle(document_styles::Choice),
    ThemeFile(theme_files::Action),
    ThemeGenerator(theme_generator::Action),
    Fit,
    Zoom(f32),
    New,
    Open,
    Save,
    Export(&'static str),
    /// Export the figure from the Export tab, with or without the editable
    /// drawing.
    ExportAgain,
    ExportFigure(&'static str, bool),
    ExportSelectionFigure(&'static str, bool),
    CopySmiles,
    CopyAnalysis,
    CopyChemicalText,
    Copy(bool),
    CopyImage,
    /// Rich Office copy from Export, using the selection or the whole drawing.
    CopyForOffice,
    /// Copy image on this background, with or without the editable drawing,
    /// for this copy only.
    CopyImageOn(reshiki::export::Background, bool),
    CopyAs(reshiki::clipboard::CopyFormat),
    CopyFrame(clipboard::FrameAction),
    CopyAsPrepared(
        clipboard::CopyAsKey,
        Box<Result<reshiki::clipboard::PreparedCopy, String>>,
    ),
    CopyAsWritten(clipboard::CopyAsKey, Result<Vec<String>, String>),
    ClipboardWritten {
        epoch: u64,
        revision: u64,
        cut_ids: Vec<u64>,
        result: Result<clipboard::CopyReceipt, String>,
    },
    ClipboardRead {
        epoch: u64,
        revision: u64,
        result: Box<Result<reshiki::clipboard::PasteOutcome, String>>,
    },
    Paste,
    PastePicture,
    Pasted(Option<String>),
    Duplicate,
    Transform(Transform),
    Arrange(Arrange),
    /// Give the selected molecules and arrows this purpose.
    Purpose(reshiki::purpose::Purpose),
    ReverseBonds,
    MakeIonic,
    CenterRingCharge,
    BondDepth(bool),
    RingSize(u8),
    AromaticRing(bool),
    ToggleAromaticRing,
    ToggleSelectedRing,
    ArrowStyle(reshiki::arrows::Preset),
    ArrowAction(arrows::Action),
    ArrowLabelGap(arrow_labels::Action),
    CustomElement(String),
    ApplyElement,
    InsertTemplate(usize),
    SaveAs,
    #[cfg(not(target_arch = "wasm32"))]
    SaveAsPicked(
        document_tab::TabId,
        u64,
        Result<Option<std::path::PathBuf>, String>,
    ),
    #[cfg(not(target_arch = "wasm32"))]
    SaveAsPath(std::path::PathBuf),
    /// Save as in this format, by its extension.
    SaveFormat(&'static str),
    /// Save a ChemDraw or MOL file in its own format, now and from now on.
    KeepFormat,
    Tick,
    Autosaved(
        autosave::Key,
        Result<reshiki::recovery::Replacement, String>,
    ),
    Restore,
    DismissRecovery,
    FileFeedback(files::feedback::Action),
    Recovery(recovery_manager::Action),
    Charge(i32),
    Isotope(String),
    ApplyIsotope,
    SetIsotope(u32),
    CancelEngine(engine_jobs::Key),
    EngineFinished {
        key: engine_jobs::Key,
        result: Box<Result<Response, String>>,
    },
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Legacy completion for editor-boundary tests")
    )]
    EngineDone {
        revision: u64,
        kind: Job,
        result: Box<Result<Response, String>>,
    },
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Legacy open event retained for editor-boundary tests"
        )
    )]
    Opened(Option<(PathBuf, Result<Vec<u8>, String>)>),
    FilePrepared(files::Opened),
    #[cfg(not(target_arch = "wasm32"))]
    Disk(files::watch::Event),
    #[cfg(not(target_arch = "wasm32"))]
    Orca(files::orca::Action),
    Cube(cube::Action),
    OfficePrepared(crate::session::Binding, files::Opened),
    #[cfg(any(windows, target_os = "linux"))]
    Desktop(desktop::Action),
    /// A request from the page hosting the browser editor.
    #[cfg(target_arch = "wasm32")]
    Host(crate::web::Request),
    #[cfg(target_os = "macos")]
    MacFiles(macos_files::Action),
    #[cfg(any(target_os = "macos", test))]
    MacMenu(Option<macos_menu::Command>),
    Tabs(tabs::Action),
    /// A task result for the drawing in this tab, which may no longer be in front.
    Tab(document_tab::TabId, Box<Message>),
    Saved(u64, Box<Document>, Result<Option<files::Saved>, String>),
    #[cfg(target_arch = "wasm32")]
    SaveDownload(String),
    /// The browser reads chosen files on the page's thread; say so first.
    #[cfg(target_arch = "wasm32")]
    Opening,
    DownloadName(String),
    ExportReady(figure_export::Prepared),
    SaveExport(String, figure_export::Prepared),
    Exported(Result<Option<figure_export::Saved>, String>),
    FigureExported(Result<Option<figure_export::Saved>, String>),
    Close(iced::window::Id),
    Discard,
    Cancel,
    /// The answer to the app's own dialog; see prompt.rs.
    Prompt(prompt::Answer),
}
#[derive(Debug, Clone)]
pub enum Job {
    AromaticDisplay,
    Abbreviate,
    Import,
    /// The source file: a ChemDraw or MOL file stays the tab's file, and any
    /// other becomes an Untitled drawing with its basename.
    ImportFile(std::path::PathBuf),
    Insert,
    InsertAtView,
    Analyze,
    Clean(cleanup::CleanupJob),
    Projection(&'static str),
    Export(&'static str),
}
/// What the save dialog's answer continues.
#[derive(Debug, Clone)]
enum Pending {
    /// Close this tab, which is in front.
    CloseTab(document_tab::TabId),
    /// Close the window after asking about each unsaved tab: the one asked
    /// about now, and those whose changes were discarded.
    CloseWindow(
        iced::window::Id,
        document_tab::TabId,
        Vec<document_tab::TabId>,
    ),
}

pub struct App {
    accessibility: accessibility::State,
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    agent: agent::State,
    /// A pointer gesture on the drawing, which agent edits wait for.
    canvas_pointer: canvas::Pointer,
    /// The active document; see `document_tab` for what is per document.
    tab: DocumentTab,
    tabs: tabs::State,
    context_menu: Option<context_menu::State>,
    style_menu: Option<color_popover::Menu>,
    color_studio: color_popover::Studio,
    updates: updates::State,
    star: star_prompt::State,
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    github: github::State,
    theme_library: theme_files::State,
    style_library: style_library::State,
    palette: Option<palettes::Family>,
    toolbar: palettes::Memory,
    assistant: assistant::State,
    abbreviations: abbreviations::State,
    generic: generic::State,
    tool: Tool,
    element: String,
    printing: printing::State,
    font_options: iced::widget::combo_box::State<String>,
    imports: import::State,
    grid: bool,
    guides: canvas::guides::Guides,
    view_open: bool,
    status_style_open: bool,
    /// The list of Check drawing findings is open.
    check_results: bool,
    /// The Clean up options menu is open.
    cleanup_menu: bool,
    /// What Clean up runs with; its scope applies to a selection.
    cleanup_options: reshiki::cleanup::Options,
    appearance: crate::appearance::Settings,
    engine: LocalEngine,
    figure_exporting: Option<figure_export::Origin>,
    recent_export: Option<figure_export::Recent>,
    /// Serializes clipboard preparation/publication across document tabs.
    copy_as_busy: bool,
    pdf_copy: clipboard::PdfCopy,
    /// Native writes can outlive a closed tab; do not let them overtake a new copy.
    native_copy_busy: bool,
    // The current tab's status; parked with its document when it leaves the front.
    status: String,
    error: bool,
    bond_text_hint: Option<(String, bool, String)>,
    file_io: files::State,
    file_feedback: Option<files::feedback::Feedback>,
    office: office::State,
    #[cfg(any(windows, target_os = "linux"))]
    desktop: desktop::State,
    pending: Option<Pending>,
    /// The question the app's own dialog asks, in the browser.
    prompt: Option<prompt::Prompt>,
    ring_size: u8,
    aromatic_ring: bool,
    custom_element: String,
    custom_element_invalid: bool,
    recovered: Vec<Draft>,
    recovery_manager: recovery_manager::State,
    exit: autosave::Exit,
    inspector_open: bool,
    inspector_preferred_width: f32,
    inspector_tab: InspectorTab,
    inspector_pages: inspector_pages::State,
    /// The Export tab's Include editable drawing choice; `None` follows the
    /// Settings default.
    export_tab_editable: Option<bool>,
    /// A swatch chosen in Export; none keeps each destination's Settings default.
    export_tab_background: Option<crate::appearance::Background>,
    help_open: bool,
    settings: settings_page::State,
    qc_export: Option<qc_export::Dialog>,
    compound_labels: compound_numbers::State,
    #[cfg(not(target_arch = "wasm32"))]
    compound_batch: compound_numbers::batch::State,
    #[cfg(not(target_arch = "wasm32"))]
    gif_export: Option<gif_export::Dialog>,
    profile_animation: Option<profile_animation::Session>,
    path_animation: Option<xtb::ts::path_animation::Session>,
    #[cfg(test)]
    profile_reduced_motion: Option<bool>,
    cif_imports: std::collections::VecDeque<studio3d::cif::Dialog>,
    // A detached substituent for this session, shared by the Studio tabs.
    studio_group: Option<studio3d::GroupClipboard>,
    studio_cluster: Option<studio3d::ClusterClipboard>,
    frames_import: Option<frames_import::Dialog>,
    cubes: cube::State,
    #[cfg(not(target_arch = "wasm32"))]
    orca: files::orca::State,
    /// Files of several frames opened together, asked about in turn.
    frames_queue: std::collections::VecDeque<(std::path::PathBuf, frames_import::File)>,
    xtb: xtb::Window,
    help: help::State,
    commands: command_palette::State,
    /// The complete window in logical points, independent of the drawing viewport.
    window_size: iced::Size,
    viewport: iced::Size,
    template_index: usize,
    templates: template_library::State,
    equipment: equipment::State,
    icons: icon_browser::State,
    /// The last committed atom label, which a Text-tool double-click repeats.
    last_label: Option<atom_text::RememberedLabel>,
    /// The last Text-tool click on an atom, to recognize a double-click.
    text_click: Option<(iced::time::Instant, u64)>,
    path_click: Option<(iced::time::Instant, (document_tab::TabId, u64, usize))>,
    shift_held: bool,
    /// The drawing can be viewed, loaded and exported but not changed; see
    /// viewer.rs.
    read_only: bool,
    /// The hosting page's interface brightness until the user chooses one,
    /// never saved with the user's own Appearance setting.
    host_dark: Option<bool>,
    phone: phone::State,
}
/// How often drafts catch up with their drawings. A browser page can be
/// reloaded or closed at any moment, and cannot write when it unloads, so it
/// writes sooner; a draft is written only when its drawing changed.
const DRAFT_INTERVAL: std::time::Duration = if cfg!(target_arch = "wasm32") {
    std::time::Duration::from_secs(1)
} else {
    std::time::Duration::from_secs(5)
};

/// Leaves the focused field or control, so the next key reaches the drawing.
fn focus_drawing() -> Task<Message> {
    iced::advanced::widget::operate(iced::advanced::widget::operation::focusable::unfocus())
}

/// Logical window dimensions share the always-on input path on every platform.
fn window_size_event(event: &iced::window::Event) -> Option<Message> {
    match event {
        iced::window::Event::Opened { size, .. } | iced::window::Event::Resized(size) => {
            Some(Message::WindowSize(*size))
        }
        _ => None,
    }
}

impl App {
    /// 2D drawing mode, which ReShiki Lite never leaves on drawing tabs.
    fn drawing_focus(&self) -> bool {
        (crate::branding::LITE || self.appearance.drawing_focus) && !self.active_is_studio3d()
    }

    fn show_tilt(&self) -> bool {
        !self.drawing_focus() || !self.tab.doc.models.is_empty()
    }

    fn show_predict_tab(&self) -> bool {
        !self.drawing_focus()
            || self.tab.nmr.is_pending()
            || self.nmr_has_report()
            || self.xtb_has_work_or_results()
    }

    fn sync_drawing_focus(&mut self) {
        if !self.drawing_focus() {
            return;
        }
        if self.tool == Tool::Tilt && self.structure_controls().is_none() {
            self.select_tool(Tool::Select);
        }
        if self.inspector_tab == InspectorTab::Predict && !self.show_predict_tab() {
            let open = self.inspector_open;
            let _ = self.show_inspector_tab(InspectorTab::Properties);
            self.inspector_open = open;
        }
    }

    /// Starts a file epoch, dropping per-file work so late results are ignored and new work can start.
    pub(super) fn begin_file_epoch(&mut self) {
        self.cancel_canvas_gesture();
        if self.tabs.temporary_depth == 0 {
            self.view_open = false;
            self.status_style_open = false;
        }
        self.sync_drawing_panel_context();
        self.cancel_engine_job();
        // A file import has no engine job, and its result for the old epoch is ignored.
        self.tab.busy = false;
        self.tab.reading_files = 0;
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        self.agent_forget_tab(self.tab.id);
        self.tab.file_epoch = self.next_epoch();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.tab.disk = None;
        }
        self.tab.xtb.esp = None;
        self.tab.xtb.esp_notes.clear();
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        self.tab.xtb.stop_path_orbitals();
        self.tab.stereo_notes.clear();
        self.tab.equipment_authoring = None;
        self.tab.tube_bend = None;
        // Invalidate tickets before clearing gestures that may switch the front tab's tool.
        self.tab.naming.invalidate_name();
        self.tab.mapping.clear_pending();
        self.tab.arrows.cancel_source();
        self.cancel_reference_stretch();
        self.tab.nmr.clear_pending();
        self.sync_drawing_panel_context();
    }

    #[cfg(test)]
    pub fn new() -> (Self, Task<Message>) {
        Self::with_startup(crate::session::Arguments::default())
    }

    pub fn with_startup(startup: crate::session::Arguments) -> (Self, Task<Message>) {
        Self::with_preferences(
            startup,
            crate::appearance::Settings::load(),
            theme_files::State::load(),
        )
    }

    fn with_preferences(
        startup: crate::session::Arguments,
        appearance: crate::appearance::Settings,
        theme_library: theme_files::State,
    ) -> (Self, Task<Message>) {
        // A read-only editor has no work to keep, nor may it restore any.
        let recovery = if cfg!(test) || startup.read_only {
            None
        } else {
            Recovery::standard().ok()
        };
        let discovery = recovery.clone();
        let recovery_root = recovery
            .as_ref()
            .and_then(|r| r.session.parent().map(PathBuf::from));
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        agent::install();
        // RESHIKI_ATTACH=1 opts in at startup; Settings › Agents turns the
        // listener on and off at runtime. ReShiki Lite has no listener.
        #[cfg(all(
            any(windows, target_os = "macos", target_os = "linux"),
            not(any(test, feature = "desktop-lite"))
        ))]
        if std::env::var_os(crate::attach::ENABLE_VARIABLE).is_some_and(|value| value == "1")
            && let Err(error) = crate::attach::start("ReShiki")
        {
            eprintln!("reshiki: agent attach is unavailable: {error}");
        }
        let mut app = Self {
            accessibility: accessibility::State::default(),
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            agent: agent::State::default(),
            canvas_pointer: canvas::Pointer::default(),
            tab: DocumentTab::new(recovery, appearance.canvas_theme),
            tabs: tabs::State::new(recovery_root),
            updates: updates::State::new(),
            star: star_prompt::State::load(),
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            github: github::State::new(),
            theme_library,
            style_library: style_library::State::load(&appearance),
            palette: None,
            toolbar: palettes::Memory::default(),
            assistant: assistant::State::new(),
            abbreviations: Default::default(),
            generic: Default::default(),
            context_menu: None,
            style_menu: None,
            color_studio: Default::default(),
            tool: Tool::Select,
            element: "C".into(),
            printing: printing::State::default(),
            font_options: iced::widget::combo_box::State::new(
                reshiki::style::font_families()
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
            ),
            imports: Default::default(),
            grid: false,
            guides: Default::default(),
            view_open: false,
            status_style_open: false,
            check_results: false,
            cleanup_menu: false,
            cleanup_options: reshiki::cleanup::Options {
                scope: reshiki::cleanup::Scope::SelectedAtoms,
                ..Default::default()
            },
            appearance,
            engine: LocalEngine::default(),
            figure_exporting: None,
            recent_export: figure_export::Recent::load(),
            copy_as_busy: false,
            pdf_copy: Default::default(),
            native_copy_busy: false,
            // A recovery offer in the status bar is the launch message.
            status: String::new(),
            error: false,
            bond_text_hint: None,
            file_io: files::State::default(),
            file_feedback: None,
            office: office::State::default(),
            #[cfg(any(windows, target_os = "linux"))]
            desktop: desktop::State::default(),
            pending: None,
            prompt: None,
            ring_size: 6,
            aromatic_ring: false,
            custom_element: String::new(),
            custom_element_invalid: false,
            recovered: Vec::new(),
            recovery_manager: recovery_manager::State::default(),
            exit: autosave::Exit::default(),
            inspector_open: !startup.read_only,
            inspector_preferred_width: workspace::INSPECTOR_WIDTH,
            inspector_tab: InspectorTab::Properties,
            inspector_pages: Default::default(),
            export_tab_editable: None,
            export_tab_background: None,
            help_open: false,
            settings: settings_page::State::default(),
            qc_export: None,
            compound_labels: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            compound_batch: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            gif_export: None,
            profile_animation: None,
            path_animation: None,
            #[cfg(test)]
            profile_reduced_motion: Some(false),
            cif_imports: Default::default(),
            studio_group: None,
            studio_cluster: None,
            frames_import: None,
            cubes: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            orca: Default::default(),
            frames_queue: Default::default(),
            xtb: xtb::Window::default(),
            help: help::State::default(),
            commands: command_palette::State::default(),
            // Replaced by the real size, which can arrive after the first drawing.
            window_size: if startup.phone {
                iced::Size::new(390.0, 720.0)
            } else {
                iced::Size::new(1280.0, 820.0)
            },
            viewport: iced::Size::new(850.0, 600.0),
            template_index: 0,
            templates: template_library::State::load(),
            equipment: equipment::State::default(),
            icons: icon_browser::State::default(),
            last_label: None,
            text_click: None,
            path_click: None,
            shift_held: false,
            read_only: startup.read_only,
            host_dark: startup.host_dark,
            phone: phone::State::new(startup.phone),
        };
        if let Some(message) = abbreviations::load_user_catalog() {
            if app.recovered.is_empty() {
                app.status = message.clone();
                app.error = true;
            }
            // Opening a drawing replaces the status; the panel keeps it.
            app.abbreviations.catalog_warning = Some(message);
        }
        app.sync_ruler_unit();
        app.sync_theme_preferences();
        app.migrate_saved_styles();
        app.tab
            .keyboard_drawing
            .set_enabled(app.appearance.keyboard_drawing);
        app.initialize_blank_drawing();
        let data_warning = startup.data_warning.clone();
        let task = app.open_startup(startup);
        // After startup's own messages, such as the shortcut examples'.
        // Opening a drawing replaces the status; About keeps it.
        if let Some(message) = data_warning {
            app.status = message.clone();
            app.error = true;
            app.updates.data_warning = Some(message);
        }
        #[cfg(any(windows, target_os = "linux"))]
        let task = task.chain(Task::done(Message::Desktop(desktop::Action::Ready)));
        let update_check = app.update_action(updates::Action::Check(false));
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let update_check = Task::batch([update_check, app.github_start()]);
        app.sync_keyboard_drawing();
        let libraries = app.load_piece_libraries();
        let discovery = app.discover_recovery(discovery);
        (app, Task::batch([task, update_check, libraries, discovery]))
    }
    pub fn title(&self) -> String {
        if self.tab.studio3d.is_some() {
            let dot = if self.tab.shown_dirty() { " •" } else { "" };
            return format!(
                "{}{dot} — {} 3D",
                self.document_name(),
                crate::branding::NAME
            );
        }
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let repo = self.github_title();
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        let repo = None;
        window_title(&self.document_name(), repo, self.tab.shown_dirty())
    }
    fn document_name(&self) -> String {
        self.tab.name()
    }
    /// The saved document's file name without its extension, for exports.
    fn export_stem(&self) -> Option<String> {
        let stem = self.tab.path.as_ref()?.file_stem()?;
        Some(stem.to_string_lossy().into_owned())
    }
    pub fn theme(&self) -> Theme {
        crate::appearance::theme(self.dark_interface())
    }
    /// The interface shown: as the hosting page asks, or else as the user set it.
    fn interface_mode(&self) -> crate::appearance::Mode {
        use crate::appearance::Mode;
        match self.host_dark {
            Some(true) => Mode::Dark,
            Some(false) => Mode::Light,
            None => self.appearance.mode,
        }
    }
    fn dark_interface(&self) -> bool {
        self.interface_mode().is_dark(self.tab.doc.canvas_theme)
    }
    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            accessibility::subscription(),
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            agent::subscription(),
            self.pdf_copy_subscription(),
            #[cfg(any(windows, target_os = "linux"))]
            desktop::subscription(self),
            #[cfg(target_os = "macos")]
            macos_files::subscription(),
            #[cfg(target_os = "macos")]
            macos_menu::subscription(),
            #[cfg(target_os = "linux")]
            iced::window::open_events().map(Message::LinuxClipboardWindow),
            self.updates.subscription(),
            self.star_subscription(),
            self.properties_subscription(),
            self.engine_subscription(),
            self.file_feedback_subscription(),
            #[cfg(not(target_arch = "wasm32"))]
            self.disk_subscription(),
            self.xtb_subscription(),
            #[cfg(not(target_arch = "wasm32"))]
            self.gif_export_subscription(),
            self.profile_animation_subscription(),
            self.studio3d_animation_subscription(),
            self.path_animation_subscription(),
            self.pulse_subscription(),
            #[cfg(target_arch = "wasm32")]
            self.naming_subscription(),
            if self.assistant.needs_poll() {
                iced::time::every(std::time::Duration::from_millis(200))
                    .map(|_| Message::Assistant(assistant::Action::Poll))
            } else {
                Subscription::none()
            },
            if self.strip().any(|tab| self.needs_draft(tab)) {
                iced::time::every(DRAFT_INTERVAL).map(|_| Message::Tick)
            } else {
                Subscription::none()
            },
            iced::window::close_requests().map(Message::Close),
            iced::event::listen_with(|event, status, _window| {
                if let iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) =
                    event
                {
                    return Some(Message::ModifiersChanged(modifiers));
                }
                if let iced::Event::Window(event) = &event {
                    if let Some(message) = window_size_event(event) {
                        return Some(message);
                    }
                    // Back in the window: may read-only repositories be sent to now?
                    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                    if matches!(event, iced::window::Event::Focused) {
                        return Some(Message::GitHub(github::Action::Focused));
                    }
                    return import::drag_event(event);
                }
                if status == iced::event::Status::Ignored
                    && let Some(forward) = template_library::navigation_event(&event)
                {
                    return Some(Message::TemplateNavigate(forward));
                }
                let event = crate::platform::shortcut_event(&event).unwrap_or(event);
                let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key,
                    modified_key,
                    modifiers,
                    repeat,
                    ..
                }) = event
                else {
                    return None;
                };
                if status == iced::event::Status::Captured {
                    return None;
                }
                if repeat
                    && (command_palette::is_shortcut(&key, modifiers)
                        || (modifiers.is_empty()
                            && key == iced::keyboard::Key::Named(iced::keyboard::key::Named::F8)))
                {
                    return None;
                }
                shortcuts::key_message(&key, &modified_key, modifiers)
            }),
        ])
    }
    fn dirty(&self) -> bool {
        self.tab.dirty()
    }
    fn office_document(&self) -> bool {
        self.tab.office.as_ref().is_some_and(|binding| {
            self.tab.path.as_ref() == Some(&binding.path) && binding.writable()
        })
    }
    fn changed(&mut self, before: Document) {
        if self.tab.doc != before {
            self.tab.erase_stroke = false;
        }
        self.reconcile_edit(before, false, None);
    }
    fn changed_continuing(&mut self, before: Document, continuing: bool) {
        self.changed_continuing_anchored(before, continuing, None);
    }
    fn changed_continuing_anchored(
        &mut self,
        before: Document,
        continuing: bool,
        anchor: Option<u64>,
    ) {
        self.reconcile_edit(before, continuing, anchor);
    }
    fn reconcile_edit(&mut self, before: Document, continuing: bool, anchor: Option<u64>) {
        self.prepare_document_change(self.tab.doc != before);
        use reshiki::transaction;
        let result =
            transaction::prepare_edit(&mut self.tab.doc, before, |doc, before| match anchor {
                Some(id) => transaction::reconcile_with_layout_anchor(doc, before, id),
                None => transaction::reconcile(doc, before),
            });
        match result {
            Ok(reconciled) => self.commit_changed(reconciled, continuing),
            Err(rejection) => self.reject_edit(rejection),
        }
    }
    fn reject_edit(&mut self, rejection: reshiki::transaction::Rejection) {
        self.error = true;
        self.status = match rejection {
            reshiki::transaction::Rejection::Reactions(error) => error,
            reshiki::transaction::Rejection::Invalid(error) => {
                format!("Edit canceled: {error}")
            }
        };
        // The rollback removed whatever the edit added and had selected.
        let ids: std::collections::HashSet<_> = self.tab.doc.object_ids().collect();
        self.tab.selected.retain(|id| ids.contains(id));
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
    }
    fn try_replace_document(
        &mut self,
        mut candidate: Document,
        selected: Vec<u64>,
    ) -> Result<(), String> {
        let Some((reconciled, changed)) =
            reshiki::transaction::reconcile_replacement(&mut candidate, &self.tab.doc)
                .map_err(|error| error.message().to_owned())?
        else {
            self.tab.selected = selected;
            self.tab
                .key_object
                .refresh(&self.tab.doc, &self.tab.selected);
            return Ok(());
        };
        if changed {
            self.tab.erase_stroke = false;
        }
        self.prepare_document_change(changed);
        self.tab.doc = candidate;
        self.tab.selected = selected;
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        self.commit_changed(reconciled, false);
        Ok(())
    }
    /// Shows a stored drawing, such as a version from GitHub, in place of this
    /// one as one undoable edit. It comes back exactly as stored: an edit's
    /// repairs would place its captions against the drawing it replaces.
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    fn replace_with_stored(&mut self, stored: Document) {
        self.tab.selected.clear();
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        if stored == self.tab.doc {
            return;
        }
        let reconciled = reshiki::transaction::replace(&mut self.tab.doc, stored);
        self.tab.erase_stroke = false;
        self.prepare_document_change(true);
        self.commit_changed(reconciled, false);
    }
    /// Adopt an imported or pasted drawing as authored. The edit pipeline's
    /// repairs belong to editing and Clean Up, not to snapshot adoption.
    fn adopt_changed_document(&mut self, before: Document) -> bool {
        if let Err(error) = self.tab.doc.validate() {
            self.tab.doc = before;
            let ids: std::collections::HashSet<_> = self.tab.doc.object_ids().collect();
            self.tab.selected.retain(|id| ids.contains(id));
            self.error = true;
            self.status = format!("Could not adopt drawing: {error}");
            return false;
        }
        // Publish the same derived H labels used to measure placement, while
        // retaining every authored endpoint, caption and chemical assignment.
        reshiki::atom_labels::refresh::refresh_hydrogens(&before, &mut self.tab.doc);
        let stored = std::mem::replace(&mut self.tab.doc, before);
        let changed = stored != self.tab.doc;
        let replacement = reshiki::transaction::replace(&mut self.tab.doc, stored);
        if changed {
            self.tab.erase_stroke = false;
        }
        self.prepare_document_change(changed);
        self.commit_changed(replacement, false);
        true
    }
    fn prepare_document_change(&mut self, changed: bool) {
        if changed {
            self.tab.arrows.cancel_source();
        }
    }
    fn commit_changed(&mut self, reconciled: reshiki::transaction::Reconciled, continuing: bool) {
        let unit_cell_removed = self.observe_commit(reconciled.before(), continuing);
        let committed = reconciled.commit(&mut self.tab.doc, &mut self.tab.history, continuing);
        self.finish_commit(committed, unit_cell_removed);
    }
    /// What follows a change from `before` to the drawing now. Returns
    /// whether the change removed a unit cell.
    fn observe_commit(&mut self, before: &Document, continuing: bool) -> bool {
        self.tab
            .recent_molecules
            .record(before, &self.tab.doc, self.tab.file_epoch, continuing);
        self.tab
            .keyboard_drawing
            .record(before, &self.tab.doc, self.tab.file_epoch, continuing);
        self.tab
            .nmr
            .invalidate_if_changed(&self.tab.doc, self.tab.file_epoch);
        let unit_cell_removed = before.models.iter().any(|old| {
            old.cell.is_some()
                && !self.tab.doc.models.iter().any(|m| {
                    m.cell.is_some()
                        && m.atoms.len() == old.atoms.len()
                        && old.atoms.iter().all(|atom| m.contains(atom.id))
                })
        });
        self.retain_transformed_profile_animation(before);
        unit_cell_removed
    }
    /// What every committed edit needs once history has recorded it.
    fn finish_commit(
        &mut self,
        committed: reshiki::transaction::Committed,
        unit_cell_removed: bool,
    ) {
        if committed.recorded {
            self.trim_histories(tabs::HISTORY_BYTES);
            if committed.chemistry_changed {
                self.reconcile_studio_sources(None, false);
            }
            self.drawing_revised(committed.chemistry_changed);
            self.status = if unit_cell_removed {
                CELL_REMOVED_NOTICE
            } else if committed.chemistry_changed {
                "Drawing changed"
            } else {
                "Drawing updated"
            }
            .into();
            self.sync_pictures();
        }
        if committed.drawing_style_changed {
            self.sync_drawing_defaults();
        }
        let existing: std::collections::HashSet<_> = self.tab.doc.all_ids().into_iter().collect();
        self.tab.selected.retain(|id| existing.contains(id));
        self.sync_arrow_label_gap_input();
        // A flip or another edit can reorder a selected panel's titles.
        self.sync_figure();
        self.sync_cycle();
        self.sync_tlc();
        self.sync_ir_figure();
    }
    /// What every recorded change of the drawing needs, whether an edit made
    /// it or Undo or Redo restored it. Results for the previous revision are
    /// dropped when the chemistry changed and carried over when it did not.
    fn drawing_revised(&mut self, chemistry_changed: bool) {
        // An edit or history step can remove the last model. Only the
        // drawing in front owns the active tool during background updates.
        if self.tool == Tool::Tilt && self.tabs.temporary_depth == 0 && !self.show_tilt() {
            self.select_tool(Tool::Select);
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        self.xtb_reconcile_walsh();
        self.tab.stereo_notes.clear();
        let previous = self.tab.revision;
        self.tab.revision = previous.wrapping_add(1);
        if chemistry_changed {
            // An atom edit can arrive from Properties while the cutter is
            // active. Discard its overlay and queued releases with the cut.
            if self.tool == Tool::MsScissors && self.tabs.temporary_depth == 0 {
                self.cancel_canvas_gesture();
            }
            self.tab.inspector_ui.clear_ms_measurement();
            self.tab.analysis = None;
            self.tab.chemistry_notice = None;
            self.tab.labels_dirty = true;
        } else {
            let (epoch, revision) = (self.tab.file_epoch, self.tab.revision);
            self.tab
                .inspector_ui
                .advance_revision(epoch, previous, revision);
        }
        self.error = false;
        self.sync_tlc();
    }
    fn fit(&mut self) {
        if self.display_document().all_ids().is_empty() {
            self.tab.pages.fit = None;
            self.tab.camera = Camera::default();
            self.tab.fit_to_view = false;
            return;
        }
        self.fit_bounds(self.display_document().bounds());
    }
    /// Centers and zooms the camera so the world rectangle `(lo, hi)` fits the paper viewport.
    pub(super) fn fit_bounds(&mut self, (lo, hi): (Point, Point)) {
        self.tab.pages.fit = None;
        self.tab.camera.center = Point::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
        let viewport = self.guides.paper(iced::Rectangle::with_size(self.viewport));
        let margin = if self.phone_layout() {
            phone::FIT_MARGIN
        } else {
            FIT_MARGIN
        };
        let across = (viewport.width - margin).max(MIN_VIEWPORT) / (hi.x - lo.x).max(MIN_FIT_WIDTH);
        let down = (viewport.height - margin).max(MIN_VIEWPORT) / (hi.y - lo.y).max(MIN_FIT_HEIGHT);
        self.tab.camera.zoom = across.min(down).clamp(MIN_ZOOM, MAX_FIT_ZOOM);
        self.tab.fit_to_view = true;
    }
    /// Shows the save dialog for the tab in front; its answer continues `action`.
    fn ask(&mut self, action: Pending) -> Task<Message> {
        // The save dialog, or the save it started, still answers an earlier request.
        if self.pending.is_some() {
            return Task::none();
        }
        self.pending = Some(action);
        #[cfg(target_arch = "wasm32")]
        {
            self.prompt = Some(prompt::Prompt::Save(self.document_name()));
            Task::none()
        }
        #[cfg(not(target_arch = "wasm32"))]
        files::ask_to_save(self.document_name())
    }
    /// Save chosen in the save dialog passes the gates of transient editors,
    /// whose Close already reached the dialog.
    fn answers_save_dialog(&self, message: &Message) -> bool {
        self.pending.is_some()
            && matches!(
                message,
                Message::Save | Message::SaveFormat(_) | Message::KeepFormat
            )
    }
    /// Continues the save dialog's action once the tab in front is saved.
    fn perform(&mut self, action: Pending) -> Task<Message> {
        match action {
            Pending::CloseTab(id) if id == self.tab.id => self.close_active_tab(),
            Pending::CloseTab(_) => Task::none(),
            Pending::CloseWindow(window, _, discarded) => self.close_window(window, discarded),
        }
    }
    /// The save dialog's answer acts on the tab it asked about, even if a file
    /// opened from Finder took the front meanwhile.
    fn front_pending(&mut self) {
        let (Some(Pending::CloseTab(id)) | Some(Pending::CloseWindow(_, id, _))) = self.pending
        else {
            return;
        };
        if let Some(index) = self.tab_index(id) {
            self.select_tab(index);
        }
    }
    /// A new drawing in a new tab, or in the tab in front if it is an unchanged
    /// empty Untitled drawing.
    fn new_document(&mut self) -> Task<Message> {
        if self.tab.reusable() {
            self.reset_tab();
        } else {
            self.add_tab();
        }
        self.tool = Tool::Select;
        self.sync_typography();
        self.error = false;
        self.status = "New document".into();
        focus_drawing()
    }
    fn display_document(&self) -> &Document {
        if let Some(preview) = self.tube_bend_preview() {
            return preview;
        }
        if let Some(preview) = self
            .tab
            .equipment_authoring
            .as_ref()
            .and_then(|s| s.preview.as_ref())
        {
            return preview;
        }
        if let Some(session) =
            self.tab.optimization.as_ref().filter(|session| {
                session.current(self.tab.id, self.tab.file_epoch, self.tab.revision)
            })
        {
            return session.preview_document();
        }
        self.cycle_proposal_document()
            .or_else(|| self.xtb_preview())
            .unwrap_or(&self.tab.doc)
    }
    /// The runtime's entry point. A finished export or copy counts
    /// toward the GitHub star prompt here, once, even when its drawing has
    /// since closed or changed.
    pub fn receive(&mut self, message: Message) -> Task<Message> {
        if star_prompt::counts(&message) {
            self.star.used();
        }
        self.update(message)
    }

    fn canvas_scope(&self) -> (u64, u64) {
        (self.tabs.canvas_generation, self.tab.file_epoch)
    }

    // A batch can still contain a release for the drawing we just left
    // or undid. A background file load never owns the visible pointer.
    fn cancel_canvas_gesture(&mut self) {
        // A different drawing or history state can reuse the same object IDs.
        self.cancel_color_pick();
        self.tab.erase_stroke = false;
        if self.tabs.temporary_depth == 0 {
            self.tabs.canvas_generation = self.tabs.canvas_generation.wrapping_add(1);
            self.canvas_pointer.forget();
        }
    }

    // A tab shortcut and a release can arrive in a single batch, before
    // the widget tree has been reconciled with the new drawing.
    fn resolve_canvas_input(&self, message: Message) -> Option<Message> {
        match message {
            Message::CanvasInput(scope, Edit::Fit) => {
                (scope == self.canvas_scope()).then_some(Message::Fit)
            }
            Message::Canvas(Edit::Fit) => Some(Message::Fit),
            Message::CanvasInput(scope, edit) => {
                (scope == self.canvas_scope()).then_some(Message::Canvas(edit))
            }
            message => Some(message),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let Some(message) = self.resolve_canvas_input(message) else {
            return Task::none();
        };
        // Before anything else, so no gate or shortcut handles it first.
        if self.read_only && !viewer::allows(&message) {
            return Task::none();
        }
        if let Message::ResizeInspector(width) = message {
            self.resize_inspector(width);
            return Task::none();
        }
        // Vibration playback changes the pose only. Leave the edit pipeline
        // and pending gestures alone between user actions.
        if let Message::Xtb(xtb::Action::Vibrations(tick @ xtb::VibrationsAction::Tick)) = message {
            return self.xtb_vibrations_action(tick);
        }
        if let Message::Studio3d(action @ studio3d::Action::ModeTick(..)) = message {
            let tick = self.studio3d_action(action);
            // The selection readout follows the displaced atoms during playback.
            if self
                .tab
                .studio3d
                .as_ref()
                .is_some_and(|studio| studio.has_selection())
            {
                return Task::batch([tick, self.accessibility_refresh()]);
            }
            return tick;
        }
        // A layout notification must not dismiss menus or commit pending edits.
        if let Message::Studio3d(action @ studio3d::Action::ViewportSize(..)) = message {
            return self.studio3d_action(action);
        }
        if let Message::ProfileAnimation(profile_animation::Action::Tick { deadline, now }) =
            message
        {
            self.tick_profile_animation(deadline, now);
            return Task::none();
        }
        if let Message::ReactionBondHover(arrow, kind, pair, entered) = message {
            self.xtb_hover_bond((arrow, kind, pair), entered);
            return Task::none();
        }
        if let Message::Xtb(xtb::Action::Palette(xtb::palette::Action::HoverBond(bond, entered))) =
            message
        {
            self.xtb_hover_result_bond(bond, entered);
            return Task::none();
        }
        // Modifier releases must reach buttons even when a widget or modal captures input.
        if let Message::ModifiersChanged(modifiers) = message {
            self.shift_held = modifiers.shift();
            return Task::none();
        }
        // Input timing and the toast's own buttons skip the editing pipeline.
        if let Message::Star(action) = message {
            return self.star_action(action);
        }
        if let Message::Phone(action) = message {
            return self.phone_action(action);
        }
        // GitHub's messages change no drawing directly; see github.rs.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        if let Message::GitHub(action) = message {
            let task = self.github_action(action);
            // Resolving a conflict can bring another drawing forward. The
            // banner follows it; GitHub's message stays.
            let said = (self.status.clone(), self.error);
            let follow = self.agent_follow_front();
            (self.status, self.error) = said;
            return Task::batch([
                task,
                self.github_follow(),
                follow,
                self.accessibility_refresh(),
                tagged(self.xtb_esp_sync(), self.tab.id),
            ]);
        }
        // A touch can confirm its mouse press and move/release together. Each
        // edit still passes through the same focus and preview gates as a mouse.
        let message =
            match message {
                Message::Canvas(canvas::Edit::Touch(edits)) => {
                    return Task::batch(
                        edits
                            .into_iter()
                            .map(|edit| self.update(Message::Canvas(edit))),
                    );
                }
                Message::Naming(naming::Action::PreviewEdit(canvas::Edit::Touch(edits))) => {
                    return Task::batch(edits.into_iter().map(|edit| {
                        self.update(Message::Naming(naming::Action::PreviewEdit(edit)))
                    }));
                }
                message => message,
            };
        // Readiness polling only redraws; it must not commit drafts or dismiss menus.
        #[cfg(target_arch = "wasm32")]
        if matches!(message, Message::Naming(naming::Action::Refresh)) {
            return Task::none();
        }
        // Passive motion leaves the drawing and its inspector inputs alone.
        // Closing the color menu can commit an in-place hue preview on pan.
        let passive = self.tab.studio3d.is_none()
            && self.style_menu.is_none()
            && (matches!(&message, Message::Canvas(edit) if edit.is_hover() || edit.is_camera())
                || matches!(&message, Message::InspectorScroll(_)));
        self.sync_drawing_panel_context();
        let document = (self.tab.id, self.tab.file_epoch);
        let reaction = (document, self.xtb_selected_reaction());
        let xtb_page_was_shown = self.nmr_xtb_page_shown();
        let revision = self.tab.revision;
        let vibrations_were_running = self.xtb_running() && self.xtb_vibrations_visible();
        let vibration_result = self
            .xtb_vibration_entry()
            .map(|stored| (stored.attachment, Arc::downgrade(&stored.result)));
        let menu = self.context_menu.is_some();
        let dock_result = self.xtb_dock_result();
        let inspector_was_open = self.inspector_open;
        let mut task = self.handle(message);
        self.phone_settle();
        if inspector_was_open && !self.inspector_open && self.dismiss_studio_inspector_pickers() {
            // Compact resize bypasses the normal accessibility refresh.
            task = Task::batch([
                task,
                iced::advanced::widget::operate(reshiki::accessibility::FocusControl::new(
                    "header-inspector",
                ))
                .discard(),
                self.accessibility_refresh(),
            ]);
        }
        self.sync_profile_animation();
        self.sync_path_animation();
        self.xtb_irc_viewer_sync();
        self.xtb_sync_conformer_inversion();
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        self.xtb_finish_pending_scheme();
        self.xtb_clear_selection_hint();
        let document_changed = document != (self.tab.id, self.tab.file_epoch);
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        if document_changed {
            task = Task::batch([task, self.agent_follow_front()]);
        }
        if !xtb_page_was_shown || document_changed {
            self.nmr_clear_status_if_xtb();
        }
        self.sync_requested_molecular_properties();
        task = Task::batch([task, self.sync_inspector_page_selection()]);
        let reaction_result_changed = self.xtb_sync_reaction_palette(
            reaction
                != (
                    (self.tab.id, self.tab.file_epoch),
                    self.xtb_selected_reaction(),
                ),
        );
        // Whatever changed what the dock shows (molecule selection, a tab, Undo),
        // the reaction-path headline in the status line follows it.
        if self.xtb_dock_result() != dock_result {
            self.xtb_path_headline(false);
        }
        self.xtb_invalidate_bond_hover();
        let shown = self
            .xtb_vibration_entry()
            .map(|stored| (stored.attachment, Arc::as_ptr(&stored.result)));
        let result_changed = vibration_result
            .as_ref()
            .map(|(attachment, result)| (*attachment, Weak::as_ptr(result)))
            != shown;
        if reaction_result_changed
            || result_changed
            || (shown.is_some() && (document_changed || revision != self.tab.revision))
        {
            let reveal = document_changed || (result_changed && !vibrations_were_running);
            task = Task::batch([
                task,
                tagged(self.xtb_vibrations_resume(reveal), self.tab.id),
            ]);
        }
        // The canvas forgets the pointer when a context menu closes
        // (canvas::reset_menu_pointer), so the hovered atom or bond goes too:
        // a key pressed later acts on what the pointer touches next, never on
        // the object right-clicked, even when the pointer left during the menu.
        // Menu items (Move & attach) still read the hover while they run.
        if menu && self.context_menu.is_none() {
            self.tab.hover = None;
        }
        self.sync_drawing_panel_context();
        task = Task::batch([
            task,
            self.render_png_preview(),
            self.xtb_orbitals_sync(),
            self.xtb_path_orbitals_sync(),
            self.xtb_uv_sync(),
            self.path_animation_meshes(),
            tagged(self.xtb_esp_sync(), self.tab.id),
            self.cube_sync(),
        ]);
        // Previews and background labels can change a drawing without a revision.
        if !passive || document_changed || revision != self.tab.revision {
            self.tab.forget_unsaved();
            self.tab.last_selection.take();
        }
        // All Properties pages share one scrollable, which keeps its offset
        // even while a short page hides it. Another tab or a newly opened
        // drawing starts from the top, whichever path brought it forward.
        if document_changed {
            task = Task::batch([
                task,
                self.restore_studio_worker_focus(),
                iced::widget::operation::snap_to(
                    "inspector-content",
                    iced::widget::operation::RelativeOffset::START,
                ),
            ]);
        }
        // Versions follows the drawing in front.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let task = Task::batch([task, self.github_follow()]);
        task
    }
    fn handle(&mut self, message: Message) -> Task<Message> {
        // Bypass input gates that would commit a draft, while still refreshing
        // the inspector and agent session after a document replacement.
        #[cfg(not(target_arch = "wasm32"))]
        if let Message::Disk(action) = message {
            return self.disk_event(action);
        }
        let message = match self.update_untagged(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(message) => message,
        };
        let keyboard_before = (
            self.tab.keyboard_drawing.target(),
            self.tab.keyboard_drawing.marked(),
        );
        let hover = matches!(
            &message,
            Message::Canvas(Edit::Hover(_) | Edit::PointerHover(_))
        );
        let controls_unchanged = matches!(
            &message,
            Message::Canvas(
                Edit::Hover(_)
                    | Edit::PointerHover(_)
                    | Edit::RelaxDragTarget { .. }
                    | Edit::RelaxRotate { .. }
            ) | Message::ContextMenu(context_menu::Action::Pointer)
                | Message::Nmr(
                    nmr::Action::Moving(_)
                        | nmr::Action::Resizing(_)
                        | nmr::Action::RenderedSize(_)
                )
        ) || matches!((&message, self.tab.studio3d.as_deref()),
                (Message::Studio3d(action), Some(studio))
                    if !self.view_open && !self.status_style_open && studio.defer_control_refresh(action));
        let task = self.update_routed(message);
        let keyboard_after = (
            self.tab.keyboard_drawing.target(),
            self.tab.keyboard_drawing.marked(),
        );
        // Blank motion changes the drawing point, but not its available controls.
        // Menu pointer ownership likewise leaves the native controls unchanged.
        // Keep that point and ownership current without scheduling another native
        // Collect/Snapshot round trip. Actual target identities and marks remain exact.
        let same_target = keyboard_before.0 == keyboard_after.0
            || (hover
                && matches!(
                    (keyboard_before.0, keyboard_after.0),
                    (
                        reshiki::keyboard_drawing::Target::Blank(_),
                        reshiki::keyboard_drawing::Target::Blank(_)
                    )
                ));
        if controls_unchanged && same_target && keyboard_before.1 == keyboard_after.1 {
            task
        } else {
            Task::batch([task, self.accessibility_refresh()])
        }
    }

    /// Native desktop ownership and accessibility actions belong to the window.
    /// Handle them before tab routing, modal gates and the routing tail; their
    /// tasks must not acquire a document tag.
    fn update_untagged(&mut self, message: Message) -> ControlFlow<Task<Message>, Message> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Message::SaveAsPicked(tab, epoch, result) = message {
            let task = self.save_as_picked(tab, epoch, result);
            return ControlFlow::Break(tagged(task, self.tab.id));
        }
        if let Message::FileFeedback(
            action @ (files::feedback::Action::Expired(_) | files::feedback::Action::Hover(_)),
        ) = message
        {
            return ControlFlow::Break(self.file_feedback_action(action));
        }
        let message = match message {
            Message::WindowSize(size) => {
                let compact = self.compact_inspector();
                let phone = self.phone_layout();
                let resized = self.window_size != size;
                self.xtb_palette_resized(size);
                self.window_size = size;
                // A press in the old layout means another point in the new one.
                if resized && (phone || self.phone_layout()) {
                    self.cancel_canvas_gesture();
                }
                if phone != self.phone_layout() {
                    self.phone.sheet = None;
                }
                if !compact && self.compact_inspector() {
                    self.inspector_open = false;
                }
                return ControlFlow::Break(Task::none());
            }
            Message::Recovery(action) if recovery_manager::completion(&action) => {
                let task = self.recovery_action(action);
                return ControlFlow::Break(Task::batch([task, self.accessibility_refresh()]));
            }
            // Settle shared-library work even if an exit may fail. Dropping a
            // receipt would leave that folder unable to start its next scan.
            Message::Equipment(action @ equipment::Action::LibrariesLoaded(..)) => {
                let task = self.library_action(action);
                return ControlFlow::Break(Task::batch([task, self.accessibility_refresh()]));
            }
            message => message,
        };
        #[cfg(any(windows, target_os = "linux"))]
        if let Message::Desktop(action) = message {
            return ControlFlow::Break(self.desktop_update(action));
        }
        #[cfg(target_arch = "wasm32")]
        if let Message::Host(request) = message {
            return ControlFlow::Break(self.host_request(request));
        }
        if let Message::Accessibility(action) = message {
            return ControlFlow::Break(self.accessibility_action(action));
        }
        // Agent requests check the app's state themselves (see agent.rs), so
        // no gate may drop their tickets. `update` still runs its tail.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        if let Message::Agent(action) = message {
            // The user's own actions change the banner or the access list, so
            // the native tree follows; requests refresh it where they do.
            let request = matches!(action, agent::Action::Request(..));
            let task = self.agent_action(action);
            return ControlFlow::Break(if request {
                task
            } else {
                Task::batch([task, self.accessibility_refresh()])
            });
        }
        let message = match message {
            Message::Settings(
                action @ (settings_page::Action::Preview(..)
                | settings_page::Action::CloseUps(..)
                | settings_page::Action::JournalStyleLoaded(..)
                | settings_page::Action::ColorThemeLoaded(..)
                | settings_page::Action::Mlip(
                    mlip::Action::DownloadProgress { .. }
                    | mlip::Action::DownloadFinished { .. }
                    | mlip::Action::HardwareDetected(_)
                    | mlip::Action::LocalPicked(_)
                    | mlip::Action::LocalValidated(_),
                )),
            ) => {
                return ControlFlow::Break(self.settings_action(action));
            }
            message => message,
        };
        if let Message::CopyFrame(action) = message {
            return ControlFlow::Break(self.copy_frame(action));
        }
        match message {
            Message::DownloadName(name) => {
                if let Some(prompt::Prompt::Download { name: current, .. }) = &mut self.prompt {
                    *current = name;
                }
                return ControlFlow::Break(Task::none());
            }
            #[cfg(target_arch = "wasm32")]
            Message::SaveDownload(name) => {
                let task = self.save_download(name);
                return ControlFlow::Break(tagged(task, self.tab.id));
            }
            #[cfg(target_arch = "wasm32")]
            Message::Opening => {
                self.status = files::OPENING.into();
                self.error = false;
                return ControlFlow::Break(Task::none());
            }
            _ => {}
        }
        // The answer goes on as the system dialog's would have.
        if let Message::Prompt(answer) = message {
            return ControlFlow::Break(match self.prompt.take() {
                Some(prompt) => match self.xtb_size_answer(prompt, answer) {
                    Some(message) => self.update(message),
                    None => Task::none(),
                },
                None => Task::none(),
            });
        }
        ControlFlow::Continue(message)
    }

    fn update_routed(&mut self, mut message: Message) -> Task<Message> {
        #[cfg(all(target_os = "linux", feature = "wayland-qa"))]
        let qa_event = wayland_qa::event(&message);
        // Timer polls belong to the Assistant's drawing before any front-tab
        // focus or menu handling runs.
        if matches!(&message, Message::Assistant(assistant::Action::Poll))
            && let Some(id) = self.assistant.tab.filter(|id| *id != self.tab.id)
        {
            message = Message::Tab(id, Box::new(message));
        }
        let task = match message {
            Message::Tab(id, message) if id == self.tab.id => self.update(*message),
            Message::Tab(id, message) => {
                let task = tagged(self.background_result(id, *message), id);
                Task::batch([task, self.start_autosave()])
            }
            message => {
                let task = self.update_front(message, false);
                // Results belong to the tab this message opened or brought forward.
                tagged(task, self.tab.id)
            }
        };
        #[cfg(all(target_os = "linux", feature = "wayland-qa"))]
        if let Some(event) = qa_event {
            wayland_qa::record(self, event);
        }
        if self.exit.frozen() {
            return task;
        }
        let task = Task::batch([task, self.finish_office_closes()]);
        // A failed draft removal, explicit save or library write may have
        // cancelled exit. Deliver held completions with their original tags
        // and ordinary epoch/revision guards before accepting more input.
        let deferred = std::mem::take(&mut self.tabs.deferred_results);
        Task::batch(
            std::iter::once(task).chain(
                deferred
                    .into_iter()
                    .map(|(id, message)| self.update(Message::Tab(id, Box::new(message)))),
            ),
        )
    }

    fn update_front(&mut self, message: Message, background: bool) -> Task<Message> {
        if !background && !view_settings::keeps_open(&message) {
            self.view_open = false;
        }
        if !background && !status_style::keeps_open(&message) {
            self.status_style_open = false;
        }
        let message = match self.update_ungated(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(message) => message,
        };
        let previous = self.inspector_tab;
        let inspector_before = (
            self.tab.id,
            self.tab.file_epoch,
            self.inspector_open,
            self.inspector_docked_width(),
            self.viewport,
        );
        let (message, release_point) = match message {
            Message::Canvas(Edit::Release(edit, point)) => (Message::Canvas(*edit), Some(point)),
            message => (message, None),
        };
        let pointer_selection = match &message {
            Message::Canvas(Edit::Select(_)) => Some(
                self.tab
                    .hover
                    .filter(|(_, epoch)| *epoch == self.tab.file_epoch)
                    .map(|(point, _)| point),
            ),
            Message::Canvas(
                Edit::Click(point)
                | Edit::SelectAt(_, point)
                | Edit::SelectBond(_, _, point)
                | Edit::SelectBeforeInspector { point, .. },
            ) => Some(Some(*point)),
            _ => None,
        };
        // These open the inspector at the section they edit and scroll to it.
        let reveals_section = matches!(
            &message,
            Message::Canvas(Edit::BeginTransform(_))
                | Message::Mapping(reaction_mapping::Action::Open)
                | Message::Xtb(xtb::Action::Ts(xtb::ts::Action::ReviewSheet(
                    xtb::ts::review::Action::EditMap
                )))
        ) || matches!(
            &message,
            Message::Commands(action) if self.commands.reveals_section(action)
        );
        let refresh_dimensions = matches!(
            &message,
            Message::EngineDone { .. } | Message::EngineFinished { .. } | Message::LabelsReady(..)
        );
        let task = if background {
            self.update_document_result(message)
        } else {
            self.update_inner(message)
        };
        if background {
            // A background result belongs to this document, but the selected
            // tool belongs to the front tab. Only discard stale targets here.
            self.tab
                .keyboard_drawing
                .reconcile(&self.tab.doc, self.tab.file_epoch);
        } else {
            self.sync_keyboard_drawing();
        }
        if let Some(point) = pointer_selection {
            self.keyboard_pointer_selection(point);
        }
        self.tab.selected_bond = self.selected_bond().map(|bond| (bond, self.tab.file_epoch));
        self.tab.selected_model_view = self
            .selected_model_view()
            .map(|atom| (atom, self.tab.file_epoch));
        if let Some(point) = release_point {
            self.keyboard_pointer_target(Some(point), true);
        }
        let task = Task::batch([task, self.sync_drawing_follow_ups(refresh_dimensions)]);
        if !background
            && inspector_before.0 == self.tab.id
            && inspector_before.1 == self.tab.file_epoch
            && inspector_before.2
            && self.inspector_open
            && previous != self.inspector_tab
        {
            self.preserve_inspector_page_position(inspector_before.3, inspector_before.4);
        }
        // Include inspector changes made by tool-specific handlers, which can
        // return early. Ordinary updates within a panel retain its scroll state.
        if !background
            && !reveals_section
            && previous != self.inspector_tab
            && self.inspector_tab != InspectorTab::Assistant
        {
            Task::batch([
                task,
                iced::widget::operation::snap_to(
                    "inspector-content",
                    iced::widget::operation::RelativeOffset::START,
                ),
            ])
        } else {
            task
        }
    }

    /// What follows any update of the drawing in front, whoever changed it:
    /// labels, caption names and drafts start, and the NMR cache, locant
    /// hovers, numeric fields and the mapping preview catch up.
    fn sync_drawing_follow_ups(&mut self, refresh_dimensions: bool) -> Task<Message> {
        let task = Task::batch([
            self.start_label_refresh(),
            self.start_caption_names(),
            self.start_autosave(),
        ]);
        self.tab.nmr.invalidate_if_changed_cached(
            &self.tab.doc,
            self.tab.file_epoch,
            self.tab.revision,
        );
        self.invalidate_locant_hover();
        self.invalidate_locant_numbering();
        self.sync_numeric_transforms();
        if refresh_dimensions {
            self.refresh_numeric_dimensions();
        }
        self.sync_mapping_preview();
        task
    }

    /// Open completions bypass modal gates inside the routed front update,
    /// including its background-tab path. Their tasks still receive tab tags
    /// and run the routing tail that closes Office tabs and replays held results.
    fn update_ungated(&mut self, message: Message) -> ControlFlow<Task<Message>, Message> {
        if let Message::OfficePrepared(binding, opened) = message {
            return ControlFlow::Break(self.office_prepared(binding, opened));
        }
        #[cfg(target_os = "macos")]
        if let Message::MacFiles(action) = message {
            return ControlFlow::Break(self.mac_file_action(action));
        }
        #[cfg(any(target_os = "macos", test))]
        if let Message::MacMenu(command) = message {
            return ControlFlow::Break(self.mac_menu_action(command));
        }
        ControlFlow::Continue(message)
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        let message = match self.gate(message) {
            ControlFlow::Continue(message) => message,
            ControlFlow::Break(task) => return task,
        };
        // Read before dispatch: handlers change the inspector tab and the selection.
        let reveal_inspector = self.reveals_inspector(&message);
        match self.dispatch_message(message) {
            Some(task) => task,
            None if reveal_inspector => iced::widget::operation::snap_to(
                "inspector-content",
                iced::widget::operation::RelativeOffset::START,
            ),
            None => Task::none(),
        }
    }

    fn numbering_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.compound_batch.open() {
            return true;
        }
        self.compound_labels.open()
    }

    fn modal_dialog_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.gif_export.is_some() {
            return true;
        }
        self.prompt.is_some()
            || self.github_dialog()
            || self.recovery_manager.open()
            || self.updates.open
            || self.assistant.viewed_image.is_some()
            || self.help_open
            || self.commands.open
            || self.phone.sheet.is_some()
            || self.settings.open
            || self.qc_export.is_some()
            || self.numbering_open()
            || self.ts_review_visible()
            || self.scheme_sheet_visible()
            || !self.cif_imports.is_empty()
            || self.frames_import.is_some()
            || self.tab.atom_text.is_some()
            || self.palette.is_some()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let drawing = (self.tab.id, self.tab.file_epoch, self.tab.revision);
        let selection = self
            .tab
            .last_selection
            .take()
            .filter(|v| {
                v.drawing == Some(drawing)
                    && v.selected == self.tab.selected
                    && v.model_view == self.tab.selected_model_view
            })
            .unwrap_or_else(|| {
                Box::new(models3d::ViewSelection {
                    drawing: Some(drawing),
                    selected: self.tab.selected.clone(),
                    model_view: self.tab.selected_model_view,
                    ..Default::default()
                })
            });
        self.tab.view_selection.replace(Some(selection));
        let view = self.build_view();
        self.tab.last_selection.set(self.tab.view_selection.take());
        view
    }

    fn build_view(&self) -> Element<'_, Message> {
        if self.read_only {
            return self.viewer();
        }
        let preview = (self.tab.optimization.is_some() || self.tab.equipment_authoring.is_some())
            && self.inspector_open
            && self.inspector_tab == InspectorTab::Properties;
        let github = self.github_dialog();
        #[cfg(not(target_arch = "wasm32"))]
        let gif_open = self.gif_export.is_some();
        #[cfg(target_arch = "wasm32")]
        let gif_open = false;
        // The command palette's Tab cycles its filter, unless a dialog is over it.
        // A visible 3D preview keeps Tab within its own controls.
        let traverse = (!preview || self.modal_dialog_open())
            && (!(self.commands.open || self.help_open)
                || self.updates.open
                || self.assistant.viewed_image.is_some());
        let workspace = self.with_ts_review(self.with_scheme_sheet(self.with_frames_import(
            self.with_commands(
                self.with_nmr(self.with_atom_text(self.with_palette(self.workspace()))),
            ),
        )));
        #[cfg(not(target_arch = "wasm32"))]
        let workspace = self.with_gif_export(workspace);
        #[cfg(not(target_arch = "wasm32"))]
        let workspace = self.with_compound_batch(workspace);
        reshiki::accessibility::focus_scope_with(
            file_shortcuts::wrap(
                // The command palette and Settings sit above the floating NMR
                // panel so their modals also keep that panel from taking clicks.
                self.with_prompt(self.with_github_dialog(self.with_recovery_manager(
                    self.with_updates(self.with_assistant_image(
                        self.with_settings(
                            self.with_compound_labels(self.with_qc_export(workspace)),
                        ),
                    )),
                ))),
                if self.prompt.is_some() {
                    Some(prompt::modal_key)
                } else if github {
                    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                    {
                        Some(self.github_keys())
                    }
                    #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
                    None
                } else if self.recovery_manager.open() {
                    Some(recovery_manager::modal_key)
                } else if self.settings.open {
                    Some(settings_page::modal_key)
                } else if self.numbering_open() {
                    #[cfg(not(target_arch = "wasm32"))]
                    let key = if self.compound_batch.open() {
                        compound_numbers::batch::modal_key
                    } else {
                        compound_numbers::modal_key
                    };
                    #[cfg(target_arch = "wasm32")]
                    let key = compound_numbers::modal_key;
                    Some(key)
                } else if self.qc_export.is_some() {
                    Some(qc_export::modal_key)
                } else if gif_open {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        Some(gif_export::modal_key)
                    }
                    #[cfg(target_arch = "wasm32")]
                    None
                } else if self.ts_review_visible() {
                    Some(xtb::ts::review::modal_key)
                } else if self.scheme_sheet_visible() {
                    Some(xtb::ts::scheme::modal_key)
                } else if !self.cif_imports.is_empty() {
                    Some(studio3d::cif::modal_key)
                } else if self.frames_import.is_some() {
                    Some(frames_import::modal_key)
                } else if self.help_open {
                    Some(help::modal_key)
                } else if self.commands.open {
                    Some(command_palette::modal_key)
                } else if self.phone.sheet.is_some() {
                    Some(phone::modal_key)
                } else if self.tab.equipment_authoring.is_some() {
                    Some(equipment_authoring::modal_key)
                } else {
                    None
                },
                if github {
                    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                    {
                        Some(github::leftover_key)
                    }
                    #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
                    None
                } else if self.tab.equipment_authoring.is_some() {
                    Some(equipment_authoring::leftover_key)
                } else {
                    None
                },
                self.assistant.viewed_image.is_some(),
                self.updates.open,
                self.tab.atom_text.is_some(),
                self.inspector_open
                    && (self.tube_bend_active()
                        || (self.inspector_tab == InspectorTab::DrawingStyle
                            && self.tab.styles.editor.is_some())
                        || (self.inspector_tab == InspectorTab::Properties
                            && self.requested_molecular_properties())
                        || (self.inspector_tab == InspectorTab::Templates
                            && self.templates.editor.is_some())
                        || self.inspector_tab == InspectorTab::Icons)
                    && self.tab.inline_text.is_none()
                    && self.context_menu.is_none()
                    // Queue Escape before a release in the same input batch.
                    // The ignored-key subscription would arrive after it.
                    || self.studio_move_active(),
            ),
            traverse,
        )
    }
}

impl App {
    /// Whether a GitHub dialog owns input.
    fn github_dialog(&self) -> bool {
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        return self.github.dialog_open();
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        false
    }
    /// The GitHub dialog, on the desktop.
    fn with_github_dialog<'a>(&'a self, content: Element<'a, Message>) -> Element<'a, Message> {
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        return self.with_github(content);
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        content
    }
}

/// The window's title: the document's name, marked while it has unsaved
/// changes, then its GitHub repository, if any.
fn window_title(name: &str, repo: Option<String>, dirty: bool) -> String {
    let dirty = if dirty { " •" } else { "" };
    let app = crate::branding::NAME;
    match repo {
        Some(repo) => format!("{name}{dirty} — {repo} — {app}"),
        None => format!("{name}{dirty} — {app}"),
    }
}

/// Hydrogen labels are a computed display cache, not unsaved drawing edits.
fn same_drawing(a: &Document, b: &Document) -> bool {
    // The canvas brightness is view state: saved with the file, never a change.
    a.science.orbital_revision == b.science.orbital_revision
        && a.science == b.science
        && a.version == b.version
        && a.color_theme == b.color_theme
        && a.custom_theme == b.custom_theme
        && a.drawing_style == b.drawing_style
        && a.page_layout == b.page_layout
        && a.atom_labels == b.atom_labels
        && a.bonds.len() == b.bonds.len()
        && a.bonds.iter().zip(&b.bonds).all(|(a, b)| same_bond(a, b))
        && a.annotations == b.annotations
        && a.molecule_names == b.molecule_names
        && a.property_captions == b.property_captions
        && a.compound_numbers == b.compound_numbers
        && a.arrows == b.arrows
        && a.arrow_labels == b.arrow_labels
        && a.graphics == b.graphics
        && a.groups == b.groups
        && a.reactions == b.reactions
        && a.models == b.models
        && a.generic == b.generic
        && a.abbreviations == b.abbreviations
        && a.ring_fills == b.ring_fills
        && a.highlight_style == b.highlight_style
        && a.depth_appearance == b.depth_appearance
        && a.atoms.len() == b.atoms.len()
        && a.atoms.iter().zip(&b.atoms).all(|(a, b)| same_atom(a, b))
}

/// Compares bonds without their computed CIP label; listing every field makes a
/// new one a compile error here instead of an edit the unsaved check misses.
fn same_bond(a: &reshiki::document::Bond, b: &reshiki::document::Bond) -> bool {
    let reshiki::document::Bond {
        distance_derived,
        highlight,
        highlight_style,
        ring_arc,
        projection,
        stereo_authoritative,
        z_order,
        indicator,
        cip_label: _,
        smarts,
        undefined_stereo: _,
        a: start,
        b: end,
        order,
        display,
        stereo,
        stereo_atoms,
        double_position,
        secondary_display,
        color,
    } = a;
    *smarts == b.smarts
        && *distance_derived == b.distance_derived
        && *highlight == b.highlight
        && *highlight_style == b.highlight_style
        && *ring_arc == b.ring_arc
        && *projection == b.projection
        && *stereo_authoritative == b.stereo_authoritative
        && *z_order == b.z_order
        && *indicator == b.indicator
        && *start == b.a
        && *end == b.b
        && *order == b.order
        && *display == b.display
        && *stereo == b.stereo
        && *stereo_atoms == b.stereo_atoms
        && *double_position == b.double_position
        && *secondary_display == b.secondary_display
        && *color == b.color
}

/// Compares atoms without their computed hydrogen count and stereo labels.
fn same_atom(a: &reshiki::document::Atom, b: &reshiki::document::Atom) -> bool {
    let reshiki::document::Atom {
        display,
        cip_label: _,
        steroid_label: _,
        smarts,
        undefined_stereo: _,
        undefined_pseudoasymmetric: _,
        id,
        element,
        position,
        depth,
        centroid,
        attachment,
        charge,
        radical_electrons,
        singlet,
        marks,
        mark_serial,
        isotope,
        explicit_h,
        no_implicit,
        aromatic,
        stereo,
        stereo_group,
        map_num,
        map_origin,
        label_h: _,
        resting_state,
        text_style,
        purpose,
    } = a;
    *smarts == b.smarts
        && *display == b.display
        && *id == b.id
        && *element == b.element
        && *position == b.position
        && *depth == b.depth
        && *centroid == b.centroid
        && *attachment == b.attachment
        && *charge == b.charge
        && *radical_electrons == b.radical_electrons
        && *singlet == b.singlet
        && *marks == b.marks
        && *mark_serial == b.mark_serial
        && *isotope == b.isotope
        && *explicit_h == b.explicit_h
        && *no_implicit == b.no_implicit
        && *aromatic == b.aromatic
        && *stereo == b.stereo
        && *stereo_group == b.stereo_group
        && *map_num == b.map_num
        && *map_origin == b.map_origin
        && *resting_state == b.resting_state
        && *text_style == b.text_style
        && *purpose == b.purpose
}

/// Marks the results of `task` as belonging to tab `id`, unless already marked.
fn tagged(task: Task<Message>, id: document_tab::TabId) -> Task<Message> {
    task.map(move |message| match message {
        Message::Tab(..) | Message::CopyFrame(..) | Message::Cube(cube::Action::Built(..)) => {
            message
        }
        #[cfg(not(target_arch = "wasm32"))]
        Message::Orca(..) | Message::SaveAsPicked(..) => message,
        Message::Settings(..) if results::async_result(&message) == Some(results::Owner::App) => {
            message
        }
        Message::Recovery(action) if recovery_manager::completion(&action) => {
            Message::Recovery(action)
        }
        message => Message::Tab(id, Box::new(message)),
    })
}

fn export_file(
    contents: String,
    format: &'static str,
    stem: Option<String>,
    details: Vec<String>,
) -> Task<Message> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    // The engine gives a CDX file as base64.
    let bytes = if format == "cdx" {
        match STANDARD.decode(&contents) {
            Ok(bytes) => bytes,
            Err(_) => return Task::done(Message::Exported(Err("Invalid binary drawing".into()))),
        }
    } else {
        contents.into_bytes()
    };
    figure_export::Prepared::new(bytes, format, stem, details, figure_export::Kind::Structure)
        .start()
}
fn export_format_label(format: &str) -> String {
    match format {
        "svg-office" => inspector::FigureFormat::SvgOffice.to_string(),
        "glb" => reshiki::model_export::GLB_LABEL.into(),
        _ => format.to_uppercase(),
    }
}

fn input_request(text: &str) -> Request {
    reshiki::clipboard::text_request(text)
}

#[cfg(test)]
mod depiction_tests;
#[cfg(test)]
mod drawing_polish_qa;
#[cfg(test)]
mod tests;
