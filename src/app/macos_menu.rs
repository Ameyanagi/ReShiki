//! Native macOS menu bar specification, action dispatch, and event subscription.
use super::{
    App, InspectorTab, Message, cleanup, command_palette, import, keyboard_drawing, naming, pages,
    printing, qc_export, reaction_mapping, reactions, settings_page, shortcuts, stereo, tabs,
    updates, view_settings,
};
use crate::appearance::Mode;
use iced::Task;
use reshiki::clipboard::CopyFormat;
use reshiki::editing::{Arrange, Transform};

#[cfg(target_os = "macos")]
use super::event_slot;
#[cfg(target_os = "macos")]
use iced::Subscription;
#[cfg(target_os = "macos")]
use tokio::sync::mpsc::UnboundedReceiver;

#[cfg(test)]
mod tests;

#[cfg(target_os = "macos")]
static EVENTS: event_slot::Slot<UnboundedReceiver<u32>> = event_slot::Slot::new();
#[cfg(target_os = "macos")]
const EVENT_CAPACITY: usize = 32;

/// Modifier keys shown beside a menu item's key equivalent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Modifiers {
    pub(crate) command: bool,
    pub(crate) shift: bool,
    pub(crate) option: bool,
    pub(crate) control: bool,
}

impl Modifiers {
    const CMD: Self = Self {
        command: true,
        shift: false,
        option: false,
        control: false,
    };
    const CMD_SHIFT: Self = Self {
        command: true,
        shift: true,
        option: false,
        control: false,
    };
    const CMD_OPT: Self = Self {
        command: true,
        shift: false,
        option: true,
        control: false,
    };
    const CMD_CTRL: Self = Self {
        command: true,
        shift: false,
        option: false,
        control: true,
    };
    const CMD_SHIFT_OPT: Self = Self {
        command: true,
        shift: true,
        option: true,
        control: false,
    };
    const NONE: Self = Self {
        command: false,
        shift: false,
        option: false,
        control: false,
    };
}

/// Key equivalent shown for a menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shortcut {
    pub(crate) key: &'static str,
    pub(crate) modifiers: Modifiers,
}

const fn shortcut(key: &'static str, modifiers: Modifiers) -> Option<Shortcut> {
    Some(Shortcut { key, modifiers })
}

/// Standard AppKit responder-chain actions handled natively by macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SystemAction {
    Hide,
    HideOthers,
    ShowAll,
    Minimize,
    Zoom,
    BringAllToFront,
    ToggleFullScreen,
}

/// Role of a top-level menu in macOS `NSApplication`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuRole {
    Application,
    Standard,
    Window,
    Help,
}

/// One entry in a macOS menu or submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Command {
        command: Command,
        title: &'static str,
        shortcut: Option<Shortcut>,
    },
    System {
        title: &'static str,
        action: SystemAction,
        shortcut: Option<Shortcut>,
    },
    Services {
        title: &'static str,
    },
    Submenu {
        title: &'static str,
        items: Vec<MenuItem>,
    },
    Separator,
}

/// One top-level menu in the macOS menu bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MenuSection {
    pub(crate) title: &'static str,
    pub(crate) role: MenuRole,
    pub(crate) passthrough_keys: bool,
    pub(crate) items: Vec<MenuItem>,
}

macro_rules! define_commands {
    ($($(#[$meta:meta])* $variant:ident = $id:expr),* $(,)?) => {
        /// Every ReShiki command exposed in the macOS menu bar.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u32)]
        pub enum Command {
            $($(#[$meta])* $variant = $id,)*
        }

        impl Command {
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[
                $($(#[$meta])* Self::$variant,)*
            ];

            pub(crate) const fn id(self) -> u32 {
                self as u32
            }

            pub(crate) const fn from_id(id: u32) -> Option<Self> {
                match id {
                    $($(#[$meta])* $id => Some(Self::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

define_commands! {
    // Application menu
    About = 1,
    #[cfg(not(feature = "desktop-lite"))]
    CheckForUpdates = 2,
    Settings = 3,
    Quit = 4,

    // File menu
    NewDrawing = 100,
    Open = 101,
    ImportStructureOrName = 102,
    ImportFile = 103,
    ImportSvg = 104,
    CloseTab = 105,
    Save = 106,
    SaveAs = 107,
    ExportPanel = 108,
    ExportAgain = 109,
    ExportSvg = 110,
    ExportPdf = 111,
    ExportPng = 112,
    ExportMol = 113,
    ExportSmiles = 114,
    ExportInchi = 115,
    ExportCdxml = 116,
    ExportCdx = 117,
    ExportQcInput = 118,
    PageSetup = 119,
    Print = 120,

    // Edit menu
    Undo = 200,
    Redo = 201,
    Cut = 202,
    Copy = 203,
    CopyAsImage = 204,
    CopyAsSmiles = 205,
    CopyAsCdxml = 206,
    CopyAsMol = 207,
    CopyAsInchi = 208,
    CopyAsSvg = 209,
    CopyAsPng = 210,
    Paste = 211,
    PastePicture = 212,
    Duplicate = 213,
    Delete = 214,
    SelectAll = 215,
    InvertSelection = 216,

    // View menu
    OpenCommandPalette = 300,
    ZoomIn = 301,
    ZoomOut = 302,
    ActualSize = 303,
    FitToWindow = 304,
    ToggleSidePanel = 305,
    PanelProperties = 306,
    PanelTemplates = 307,
    PanelAbbreviations = 308,
    PanelAtomLabels = 309,
    PanelReactions = 310,
    PanelChemicalNames = 311,
    PanelPredict = 312,
    PanelDrawingStyle = 313,
    PanelPages = 314,
    #[cfg(not(feature = "desktop-lite"))]
    PanelAssistant = 315,
    ToggleGrid = 316,
    ToggleRulers = 317,
    ToggleCrosshair = 318,
    ToggleSmartGuides = 319,
    ToggleKeyboardDrawing = 320,
    AppearanceMatchCanvas = 321,
    AppearanceLight = 322,
    AppearanceDark = 323,
    #[cfg(not(feature = "desktop-lite"))]
    Mode2dDrawing = 324,
    #[cfg(not(feature = "desktop-lite"))]
    ModeShowAllTools = 325,

    // Structure menu
    CleanUpStructure = 400,
    CleanUpReaction = 401,
    CheckDrawing = 402,
    ToggleAromaticDisplay = 403,
    RedrawStereoBonds = 404,
    ConvertToFischer = 405,
    ConvertToWedge = 406,
    #[cfg(not(feature = "desktop-lite"))]
    Optimize3dGeometry = 407,
    NameMolecule = 408,
    #[cfg(not(feature = "desktop-lite"))]
    PredictNmr = 409,
    ReactionRoles = 410,
    AtomMaps = 411,
    JoinFragments = 412,
    ToggleFixedBondLength = 413,
    ToggleFixedAngles = 414,

    // Arrange menu
    Group = 500,
    Ungroup = 501,
    BringToFront = 502,
    SendToBack = 503,
    FlipHorizontal = 504,
    FlipVertical = 505,
    AlignLeft = 506,
    AlignCenter = 507,
    AlignRight = 508,
    AlignTop = 509,
    AlignMiddle = 510,
    AlignBottom = 511,
    DistributeHorizontally = 512,
    DistributeVertically = 513,

    // Window menu
    PreviousTab = 600,
    NextTab = 601,

    // Help menu
    HelpAndShortcuts = 700,
    ShortcutExamples = 701,
    Website = 702,
    ReportIssue = 703,
    OpenDataFolder = 704,
}

fn cmd(command: Command, title: &'static str, shortcut: Option<Shortcut>) -> MenuItem {
    MenuItem::Command {
        command,
        title,
        shortcut,
    }
}

fn sys(title: &'static str, action: SystemAction, shortcut: Option<Shortcut>) -> MenuItem {
    MenuItem::System {
        title,
        action,
        shortcut,
    }
}

/// Complete specification of ReShiki's native macOS menu bar.
pub(crate) fn menu_spec() -> Vec<MenuSection> {
    let [about, hide, quit] = if crate::branding::LITE {
        [
            "About ReShiki Lite",
            "Hide ReShiki Lite",
            "Quit ReShiki Lite",
        ]
    } else {
        ["About ReShiki", "Hide ReShiki", "Quit ReShiki"]
    };
    vec![
        MenuSection {
            title: crate::branding::NAME,
            role: MenuRole::Application,
            passthrough_keys: false,
            items: vec![
                cmd(Command::About, about, None),
                #[cfg(not(feature = "desktop-lite"))]
                cmd(Command::CheckForUpdates, "Check for Updates…", None),
                MenuItem::Separator,
                cmd(
                    Command::Settings,
                    "Settings…",
                    shortcut(",", Modifiers::CMD),
                ),
                MenuItem::Separator,
                MenuItem::Services { title: "Services" },
                MenuItem::Separator,
                sys(hide, SystemAction::Hide, shortcut("h", Modifiers::CMD)),
                sys(
                    "Hide Others",
                    SystemAction::HideOthers,
                    shortcut("h", Modifiers::CMD_OPT),
                ),
                sys("Show All", SystemAction::ShowAll, None),
                MenuItem::Separator,
                cmd(Command::Quit, quit, shortcut("q", Modifiers::CMD)),
            ],
        },
        MenuSection {
            title: "File",
            role: MenuRole::Standard,
            passthrough_keys: true,
            items: vec![
                cmd(
                    Command::NewDrawing,
                    "New Drawing",
                    shortcut("n", Modifiers::CMD),
                ),
                cmd(Command::Open, "Open…", shortcut("o", Modifiers::CMD)),
                MenuItem::Separator,
                cmd(
                    Command::ImportStructureOrName,
                    "Import Structure or Name…",
                    shortcut("i", Modifiers::CMD),
                ),
                cmd(Command::ImportFile, "Import into This Tab…", None),
                cmd(Command::ImportSvg, "Import SVG…", None),
                MenuItem::Separator,
                cmd(
                    Command::CloseTab,
                    "Close Tab",
                    shortcut("w", Modifiers::CMD),
                ),
                cmd(Command::Save, "Save", shortcut("s", Modifiers::CMD)),
                cmd(
                    Command::SaveAs,
                    "Save As…",
                    shortcut("s", Modifiers::CMD_SHIFT),
                ),
                MenuItem::Separator,
                MenuItem::Submenu {
                    title: "Export",
                    items: vec![
                        cmd(
                            Command::ExportPanel,
                            "Export Panel…",
                            shortcut("e", Modifiers::CMD_SHIFT),
                        ),
                        cmd(Command::ExportAgain, "Export Again", None),
                        MenuItem::Separator,
                        cmd(Command::ExportSvg, "SVG…", None),
                        cmd(Command::ExportPdf, "PDF…", None),
                        cmd(Command::ExportPng, "PNG…", None),
                        MenuItem::Separator,
                        cmd(Command::ExportMol, "MOL…", None),
                        cmd(Command::ExportSmiles, "SMILES…", None),
                        cmd(Command::ExportInchi, "InChI…", None),
                        cmd(Command::ExportCdxml, "CDXML…", None),
                        cmd(Command::ExportCdx, "CDX…", None),
                        MenuItem::Separator,
                        cmd(
                            Command::ExportQcInput,
                            "Gaussian / ORCA / GAMESS Input…",
                            None,
                        ),
                    ],
                },
                MenuItem::Separator,
                cmd(Command::PageSetup, "Page Setup…", None),
                cmd(Command::Print, "Print…", shortcut("p", Modifiers::CMD)),
            ],
        },
        MenuSection {
            title: "Edit",
            role: MenuRole::Standard,
            passthrough_keys: true,
            items: vec![
                cmd(Command::Undo, "Undo", shortcut("z", Modifiers::CMD)),
                cmd(Command::Redo, "Redo", shortcut("z", Modifiers::CMD_SHIFT)),
                MenuItem::Separator,
                cmd(Command::Cut, "Cut", shortcut("x", Modifiers::CMD)),
                cmd(Command::Copy, "Copy", shortcut("c", Modifiers::CMD)),
                cmd(
                    Command::CopyAsImage,
                    "Copy as Image",
                    shortcut("c", Modifiers::CMD_SHIFT),
                ),
                MenuItem::Submenu {
                    title: "Copy As",
                    items: vec![
                        cmd(
                            Command::CopyAsSmiles,
                            "SMILES",
                            shortcut("c", Modifiers::CMD_OPT),
                        ),
                        cmd(Command::CopyAsCdxml, "CDXML", shortcut("d", Modifiers::CMD)),
                        cmd(Command::CopyAsMol, "MOL", shortcut("o", Modifiers::CMD_OPT)),
                        cmd(Command::CopyAsInchi, "InChI", None),
                        MenuItem::Separator,
                        cmd(Command::CopyAsSvg, "SVG", None),
                        cmd(Command::CopyAsPng, "PNG", None),
                    ],
                },
                cmd(Command::Paste, "Paste", shortcut("v", Modifiers::CMD)),
                cmd(Command::PastePicture, "Paste Picture", None),
                cmd(Command::Duplicate, "Duplicate", None),
                cmd(
                    Command::Delete,
                    "Delete",
                    shortcut("\u{8}", Modifiers::NONE),
                ),
                MenuItem::Separator,
                cmd(
                    Command::SelectAll,
                    "Select All",
                    shortcut("a", Modifiers::CMD),
                ),
                cmd(
                    Command::InvertSelection,
                    "Invert Selection",
                    shortcut("a", Modifiers::CMD_SHIFT),
                ),
            ],
        },
        MenuSection {
            title: "View",
            role: MenuRole::Standard,
            passthrough_keys: true,
            items: vec![
                cmd(
                    Command::OpenCommandPalette,
                    "Command Palette…",
                    shortcut("k", Modifiers::CMD),
                ),
                MenuItem::Separator,
                cmd(Command::ZoomIn, "Zoom In", shortcut("+", Modifiers::CMD)),
                cmd(Command::ZoomOut, "Zoom Out", shortcut("-", Modifiers::CMD)),
                cmd(Command::ActualSize, "Actual Size", None),
                cmd(
                    Command::FitToWindow,
                    "Fit to Window",
                    shortcut("/", Modifiers::CMD),
                ),
                MenuItem::Separator,
                cmd(Command::ToggleSidePanel, "Toggle Side Panel", None),
                MenuItem::Submenu {
                    title: "Panels",
                    items: vec![
                        cmd(Command::PanelProperties, "Properties", None),
                        cmd(Command::PanelTemplates, "Templates", None),
                        cmd(Command::PanelAbbreviations, "Abbreviations", None),
                        cmd(Command::PanelAtomLabels, "Atom Labels", None),
                        cmd(Command::PanelReactions, "Reactions", None),
                        cmd(Command::PanelChemicalNames, "Chemical Names", None),
                        cmd(Command::PanelPredict, "Predict", None),
                        cmd(Command::PanelDrawingStyle, "Drawing Style", None),
                        cmd(Command::PanelPages, "Pages", None),
                        #[cfg(not(feature = "desktop-lite"))]
                        cmd(Command::PanelAssistant, "Assistant", None),
                    ],
                },
                MenuItem::Separator,
                cmd(Command::ToggleGrid, "Grid", None),
                cmd(
                    Command::ToggleRulers,
                    "Rulers",
                    shortcut(";", Modifiers::CMD),
                ),
                cmd(
                    Command::ToggleCrosshair,
                    "Crosshair",
                    shortcut("x", Modifiers::CMD_OPT),
                ),
                cmd(Command::ToggleSmartGuides, "Smart Guides", None),
                cmd(Command::ToggleKeyboardDrawing, "Keyboard Drawing", None),
                MenuItem::Separator,
                MenuItem::Submenu {
                    title: "Appearance",
                    items: vec![
                        cmd(Command::AppearanceMatchCanvas, "Match Canvas", None),
                        cmd(Command::AppearanceLight, "Light", None),
                        cmd(Command::AppearanceDark, "Dark", None),
                    ],
                },
                #[cfg(not(feature = "desktop-lite"))]
                MenuItem::Submenu {
                    title: "Workspace Mode",
                    items: vec![
                        cmd(Command::Mode2dDrawing, "2D Drawing Mode", None),
                        cmd(Command::ModeShowAllTools, "Show All Tools", None),
                    ],
                },
                MenuItem::Separator,
                sys(
                    "Enter Full Screen",
                    SystemAction::ToggleFullScreen,
                    shortcut("f", Modifiers::CMD_CTRL),
                ),
            ],
        },
        MenuSection {
            title: "Structure",
            role: MenuRole::Standard,
            passthrough_keys: true,
            items: vec![
                cmd(
                    Command::CleanUpStructure,
                    "Clean Up Structure",
                    shortcut("k", Modifiers::CMD_SHIFT),
                ),
                cmd(
                    Command::CleanUpReaction,
                    "Clean Up Reaction",
                    shortcut("x", Modifiers::CMD_SHIFT),
                ),
                cmd(Command::CheckDrawing, "Check Drawing", None),
                MenuItem::Separator,
                cmd(
                    Command::ToggleAromaticDisplay,
                    "Toggle Aromatic Display",
                    shortcut("k", Modifiers::CMD_OPT),
                ),
                cmd(Command::RedrawStereoBonds, "Redraw Stereo Bonds", None),
                cmd(
                    Command::ConvertToFischer,
                    "Convert to Fischer Projection",
                    None,
                ),
                cmd(Command::ConvertToWedge, "Convert to Wedge Drawing", None),
                #[cfg(not(feature = "desktop-lite"))]
                cmd(
                    Command::Optimize3dGeometry,
                    "Optimize 3D Geometry",
                    shortcut("d", Modifiers::CMD_SHIFT),
                ),
                MenuItem::Separator,
                cmd(Command::NameMolecule, "Name Molecule", None),
                #[cfg(not(feature = "desktop-lite"))]
                cmd(Command::PredictNmr, "Predict NMR", None),
                cmd(Command::ReactionRoles, "Reaction Roles", None),
                cmd(Command::AtomMaps, "Atom Maps", None),
                MenuItem::Separator,
                cmd(
                    Command::JoinFragments,
                    "Join Fragments",
                    shortcut("j", Modifiers::CMD),
                ),
                cmd(
                    Command::ToggleFixedBondLength,
                    "Fixed Bond Length",
                    shortcut("l", Modifiers::CMD),
                ),
                cmd(
                    Command::ToggleFixedAngles,
                    "Fixed Angles",
                    shortcut("e", Modifiers::CMD),
                ),
            ],
        },
        MenuSection {
            title: "Arrange",
            role: MenuRole::Standard,
            passthrough_keys: true,
            items: vec![
                cmd(Command::Group, "Group", shortcut("g", Modifiers::CMD)),
                cmd(
                    Command::Ungroup,
                    "Ungroup",
                    shortcut("g", Modifiers::CMD_SHIFT),
                ),
                MenuItem::Separator,
                cmd(
                    Command::BringToFront,
                    "Bring to Front",
                    shortcut("]", Modifiers::CMD),
                ),
                cmd(
                    Command::SendToBack,
                    "Send to Back",
                    shortcut("[", Modifiers::CMD),
                ),
                MenuItem::Separator,
                cmd(
                    Command::FlipHorizontal,
                    "Flip Horizontal",
                    shortcut("v", Modifiers::CMD_SHIFT),
                ),
                cmd(
                    Command::FlipVertical,
                    "Flip Vertical",
                    shortcut("h", Modifiers::CMD_SHIFT),
                ),
                MenuItem::Separator,
                MenuItem::Submenu {
                    title: "Align",
                    items: vec![
                        cmd(
                            Command::AlignLeft,
                            "Align Left",
                            shortcut("l", Modifiers::CMD_SHIFT_OPT),
                        ),
                        cmd(
                            Command::AlignCenter,
                            "Align Center",
                            shortcut("c", Modifiers::CMD_SHIFT_OPT),
                        ),
                        cmd(
                            Command::AlignRight,
                            "Align Right",
                            shortcut("r", Modifiers::CMD_SHIFT_OPT),
                        ),
                        MenuItem::Separator,
                        cmd(
                            Command::AlignTop,
                            "Align Top",
                            shortcut("t", Modifiers::CMD_SHIFT_OPT),
                        ),
                        cmd(
                            Command::AlignMiddle,
                            "Align Middle",
                            shortcut("m", Modifiers::CMD_SHIFT_OPT),
                        ),
                        cmd(
                            Command::AlignBottom,
                            "Align Bottom",
                            shortcut("b", Modifiers::CMD_SHIFT_OPT),
                        ),
                    ],
                },
                MenuItem::Submenu {
                    title: "Distribute",
                    items: vec![
                        cmd(
                            Command::DistributeHorizontally,
                            "Distribute Horizontally",
                            shortcut("h", Modifiers::CMD_SHIFT_OPT),
                        ),
                        cmd(
                            Command::DistributeVertically,
                            "Distribute Vertically",
                            shortcut("v", Modifiers::CMD_SHIFT_OPT),
                        ),
                    ],
                },
            ],
        },
        MenuSection {
            title: "Window",
            role: MenuRole::Window,
            passthrough_keys: false,
            items: vec![
                sys(
                    "Minimize",
                    SystemAction::Minimize,
                    shortcut("m", Modifiers::CMD),
                ),
                sys("Zoom", SystemAction::Zoom, None),
                MenuItem::Separator,
                cmd(Command::PreviousTab, "Show Previous Tab", None),
                cmd(Command::NextTab, "Show Next Tab", None),
                MenuItem::Separator,
                sys("Bring All to Front", SystemAction::BringAllToFront, None),
            ],
        },
        MenuSection {
            title: "Help",
            role: MenuRole::Help,
            passthrough_keys: true,
            items: vec![
                cmd(
                    Command::HelpAndShortcuts,
                    "Help & Shortcuts",
                    shortcut("?", Modifiers::CMD),
                ),
                cmd(Command::ShortcutExamples, "Shortcut Examples", None),
                MenuItem::Separator,
                cmd(Command::Website, "ReShiki Website", None),
                cmd(Command::ReportIssue, "Report an Issue…", None),
                cmd(Command::OpenDataFolder, "Open Data Folder", None),
            ],
        },
    ]
}

/// How a menu command dispatches into ReShiki's `App` update loop.
#[derive(Debug)]
pub(super) enum Dispatch {
    Messages(Vec<Message>),
    Quit,
}

/// Map a macOS menu command to the exact `App` messages it invokes.
pub(super) fn resolve(app: &App, command: Command) -> Dispatch {
    let one = |message| Dispatch::Messages(vec![message]);
    match command {
        Command::About => one(Message::Updates(updates::Action::Show(true))),
        #[cfg(not(feature = "desktop-lite"))]
        Command::CheckForUpdates => Dispatch::Messages(vec![
            Message::Updates(updates::Action::Show(true)),
            Message::Updates(updates::Action::Check(true)),
        ]),
        Command::Settings => one(Message::Settings(settings_page::Action::Open(None))),
        Command::Quit => Dispatch::Quit,

        Command::NewDrawing => one(Message::New),
        Command::Open => one(Message::Open),
        Command::ImportStructureOrName => one(Message::Inspector(InspectorTab::Import)),
        Command::ImportFile => one(Message::Imports(import::Action::Choose)),
        Command::ImportSvg => one(Message::Imports(import::Action::ChooseSvg)),
        Command::CloseTab => one(Message::Tabs(tabs::Action::Close(None))),
        Command::Save => one(Message::Save),
        Command::SaveAs => one(Message::SaveAs),
        Command::ExportPanel => one(Message::Inspector(InspectorTab::Export)),
        Command::ExportAgain => one(Message::ExportAgain),
        Command::ExportSvg => one(Message::Export("svg")),
        Command::ExportPdf => one(Message::Export("pdf")),
        Command::ExportPng => one(Message::Export("png")),
        Command::ExportMol => one(Message::Export("mol")),
        Command::ExportSmiles => one(Message::Export("smiles")),
        Command::ExportInchi => one(Message::Export("inchi")),
        Command::ExportCdxml => one(Message::Export("cdxml")),
        Command::ExportCdx => one(Message::Export("cdx")),
        Command::ExportQcInput => one(Message::QcExport(qc_export::Action::Open)),
        Command::PageSetup => one(Message::Pages(pages::Action::Open)),
        Command::Print => one(Message::Printing(printing::Action::Start(
            reshiki::printing::Scope::Document,
        ))),

        Command::Undo => one(Message::Undo),
        Command::Redo => one(Message::Redo),
        Command::Cut => one(Message::Copy(true)),
        Command::Copy => one(Message::Copy(false)),
        Command::CopyAsImage => one(Message::CopyImage),
        Command::CopyAsSmiles => one(Message::CopyChemicalText),
        Command::CopyAsCdxml => one(Message::CopyAs(CopyFormat::Cdxml)),
        Command::CopyAsMol => one(Message::CopyAs(CopyFormat::Mol)),
        Command::CopyAsInchi => one(Message::CopyAs(CopyFormat::Inchi)),
        Command::CopyAsSvg => one(Message::CopyAs(CopyFormat::Svg)),
        Command::CopyAsPng => one(Message::CopyAs(CopyFormat::Png)),
        Command::Paste => one(Message::Paste),
        Command::PastePicture => one(Message::PastePicture),
        Command::Duplicate => one(Message::Duplicate),
        Command::Delete => one(Message::Delete),
        Command::SelectAll => one(Message::SelectAll),
        Command::InvertSelection => one(Message::InvertSelection),

        Command::OpenCommandPalette => one(Message::Commands(command_palette::Action::Open)),
        Command::ZoomIn => one(Message::Zoom(1.25)),
        Command::ZoomOut => one(Message::Zoom(0.8)),
        Command::ActualSize => {
            let zoom = app.tab.camera.zoom;
            let factor = if zoom.is_finite() && zoom > 0.0 {
                1.0 / zoom
            } else {
                1.0
            };
            one(Message::Zoom(factor))
        }
        Command::FitToWindow => one(Message::Fit),
        Command::ToggleSidePanel => one(Message::ToggleInspector),
        Command::PanelProperties => one(Message::Inspector(InspectorTab::Properties)),
        Command::PanelTemplates => one(Message::Inspector(InspectorTab::Templates)),
        Command::PanelAbbreviations => one(Message::Inspector(InspectorTab::Abbreviations)),
        Command::PanelAtomLabels => one(Message::Inspector(InspectorTab::Labels)),
        Command::PanelReactions => one(Message::Inspector(InspectorTab::Reactions)),
        Command::PanelChemicalNames => one(Message::Inspector(InspectorTab::Names)),
        Command::PanelPredict => one(Message::Inspector(InspectorTab::Predict)),
        Command::PanelDrawingStyle => one(Message::Inspector(InspectorTab::DrawingStyle)),
        Command::PanelPages => one(Message::Inspector(InspectorTab::Pages)),
        #[cfg(not(feature = "desktop-lite"))]
        Command::PanelAssistant => one(Message::Inspector(InspectorTab::Assistant)),
        Command::ToggleGrid => one(Message::View(view_settings::Action::Grid)),
        Command::ToggleRulers => one(Message::Shortcut(shortcuts::Action::Rulers)),
        Command::ToggleCrosshair => one(Message::Shortcut(shortcuts::Action::Crosshair)),
        Command::ToggleSmartGuides => one(Message::View(view_settings::Action::SmartGuides(
            !app.appearance.smart_guides,
        ))),
        Command::ToggleKeyboardDrawing => {
            one(Message::KeyboardDrawing(keyboard_drawing::Action::Toggle))
        }
        Command::AppearanceMatchCanvas => one(Message::Appearance(Mode::MatchCanvas)),
        Command::AppearanceLight => one(Message::Appearance(Mode::Light)),
        Command::AppearanceDark => one(Message::Appearance(Mode::Dark)),
        #[cfg(not(feature = "desktop-lite"))]
        Command::Mode2dDrawing => one(Message::Settings(settings_page::Action::DrawingFocus(true))),
        #[cfg(not(feature = "desktop-lite"))]
        Command::ModeShowAllTools => one(Message::Settings(settings_page::Action::DrawingFocus(
            false,
        ))),

        Command::CleanUpStructure => one(Message::Cleanup(cleanup::Action::Begin)),
        Command::CleanUpReaction => one(Message::Cleanup(cleanup::Action::Scheme)),
        Command::CheckDrawing => one(Message::Analyze),
        Command::ToggleAromaticDisplay => one(Message::AromaticDisplay),
        Command::RedrawStereoBonds => one(Message::Stereo(stereo::Action::Redraw)),
        Command::ConvertToFischer => one(Message::Cleanup(cleanup::Action::ToFischer)),
        Command::ConvertToWedge => one(Message::Cleanup(cleanup::Action::ToWedge)),
        #[cfg(not(feature = "desktop-lite"))]
        Command::Optimize3dGeometry => {
            one(Message::Optimization(super::optimization::Action::Begin))
        }
        Command::NameMolecule => Dispatch::Messages(vec![
            Message::Inspector(InspectorTab::Names),
            Message::Naming(naming::Action::Generate),
        ]),
        #[cfg(not(feature = "desktop-lite"))]
        Command::PredictNmr => one(Message::Nmr(super::nmr::Action::Open)),
        Command::ReactionRoles => one(Message::Reaction(reactions::Action::Open)),
        Command::AtomMaps => one(Message::Mapping(reaction_mapping::Action::Open)),
        Command::JoinFragments => one(Message::Shortcut(shortcuts::Action::Join)),
        Command::ToggleFixedBondLength => one(Message::Shortcut(shortcuts::Action::FixedLength)),
        Command::ToggleFixedAngles => one(Message::Shortcut(shortcuts::Action::FixedAngles)),

        Command::Group => one(Message::Group),
        Command::Ungroup => one(Message::Ungroup),
        Command::BringToFront => one(Message::ObjectToolbar(
            super::object_toolbar::Action::Layer(true),
        )),
        Command::SendToBack => one(Message::ObjectToolbar(
            super::object_toolbar::Action::Layer(false),
        )),
        Command::FlipHorizontal => one(Message::Transform(Transform::FlipHorizontal)),
        Command::FlipVertical => one(Message::Transform(Transform::FlipVertical)),
        Command::AlignLeft => one(Message::Arrange(Arrange::AlignLeft)),
        Command::AlignCenter => one(Message::Arrange(Arrange::AlignHorizontal)),
        Command::AlignRight => one(Message::Arrange(Arrange::AlignRight)),
        Command::AlignTop => one(Message::Arrange(Arrange::AlignTop)),
        Command::AlignMiddle => one(Message::Arrange(Arrange::AlignVertical)),
        Command::AlignBottom => one(Message::Arrange(Arrange::AlignBottom)),
        Command::DistributeHorizontally => one(Message::Arrange(Arrange::DistributeHorizontal)),
        Command::DistributeVertically => one(Message::Arrange(Arrange::DistributeVertical)),

        Command::PreviousTab => one(Message::Tabs(tabs::Action::Cycle(false))),
        Command::NextTab => one(Message::Tabs(tabs::Action::Cycle(true))),

        Command::HelpAndShortcuts => one(Message::ToggleHelp),
        Command::ShortcutExamples => one(Message::OpenShortcutExamples),
        Command::Website => one(Message::Updates(updates::Action::OpenAboutLink(
            "https://reshiki.com/",
        ))),
        Command::ReportIssue => one(Message::Updates(updates::Action::OpenAboutLink(
            "https://github.com/Ameyanagi/ReShiki/issues",
        ))),
        Command::OpenDataFolder => one(Message::Updates(updates::Action::OpenDataFolder)),
    }
}

#[cfg(target_os = "macos")]
fn to_native_shortcut(shortcut: Shortcut) -> reshiki_macos::menu::KeyEquivalent {
    reshiki_macos::menu::KeyEquivalent {
        key: shortcut.key,
        modifiers: reshiki_macos::menu::Modifiers {
            command: shortcut.modifiers.command,
            shift: shortcut.modifiers.shift,
            option: shortcut.modifiers.option,
            control: shortcut.modifiers.control,
        },
    }
}

#[cfg(target_os = "macos")]
fn to_native_item(item: &MenuItem) -> reshiki_macos::menu::Item {
    match item {
        MenuItem::Command {
            command,
            title,
            shortcut,
        } => reshiki_macos::menu::Item::Command {
            id: command.id(),
            title,
            shortcut: shortcut.map(to_native_shortcut),
        },
        MenuItem::System {
            title,
            action,
            shortcut,
        } => reshiki_macos::menu::Item::System {
            title,
            action: match action {
                SystemAction::Hide => reshiki_macos::menu::SystemAction::Hide,
                SystemAction::HideOthers => reshiki_macos::menu::SystemAction::HideOthers,
                SystemAction::ShowAll => reshiki_macos::menu::SystemAction::ShowAll,
                SystemAction::Minimize => reshiki_macos::menu::SystemAction::Minimize,
                SystemAction::Zoom => reshiki_macos::menu::SystemAction::Zoom,
                SystemAction::BringAllToFront => reshiki_macos::menu::SystemAction::BringAllToFront,
                SystemAction::ToggleFullScreen => {
                    reshiki_macos::menu::SystemAction::ToggleFullScreen
                }
            },
            shortcut: shortcut.map(to_native_shortcut),
        },
        MenuItem::Services { title } => reshiki_macos::menu::Item::Services { title },
        MenuItem::Submenu { title, items } => reshiki_macos::menu::Item::Submenu {
            title,
            items: items.iter().map(to_native_item).collect(),
        },
        MenuItem::Separator => reshiki_macos::menu::Item::Separator,
    }
}

#[cfg(target_os = "macos")]
fn to_native_menus(sections: &[MenuSection]) -> Vec<reshiki_macos::menu::TopMenu> {
    sections
        .iter()
        .map(|section| reshiki_macos::menu::TopMenu {
            title: section.title,
            role: match section.role {
                MenuRole::Application => reshiki_macos::menu::MenuRole::Application,
                MenuRole::Standard => reshiki_macos::menu::MenuRole::Standard,
                MenuRole::Window => reshiki_macos::menu::MenuRole::Window,
                MenuRole::Help => reshiki_macos::menu::MenuRole::Help,
            },
            passthrough_keys: section.passthrough_keys,
            items: section.items.iter().map(to_native_item).collect(),
        })
        .collect()
}

/// Install the native macOS menu bar and connect its command stream to `App`.
#[cfg(target_os = "macos")]
pub(crate) fn install() -> Result<reshiki_macos::menu::MenuGuard, String> {
    let native = to_native_menus(&menu_spec());
    let (guard, receiver) = reshiki_macos::menu::install(&native)?;
    EVENTS.install(receiver);
    Ok(guard)
}

#[cfg(target_os = "macos")]
pub(super) fn subscription() -> Subscription<Message> {
    event_slot::subscription(&EVENTS, EVENT_CAPACITY, |id| {
        Message::MacMenu(Command::from_id(id))
    })
}

/// Checks whether any non-button text field or editor currently holds keyboard focus.
/// Mirrors `file_shortcuts::Fields` so native Edit menu commands never hijack a focused
/// inspector or modal input field and modify the drawing behind it.
#[derive(Default)]
struct FocusedTextField {
    focused: bool,
    button: bool,
}

impl iced::advanced::widget::Operation<bool> for FocusedTextField {
    fn custom(
        &mut self,
        _: Option<&iced::widget::Id>,
        _: iced::Rectangle,
        state: &mut dyn std::any::Any,
    ) {
        if state.is::<reshiki::accessibility::ButtonFocus>() {
            self.button = true;
        }
    }

    fn traverse(
        &mut self,
        operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation<bool>),
    ) {
        operate(self);
    }

    fn focusable(
        &mut self,
        _: Option<&iced::widget::Id>,
        _: iced::Rectangle,
        state: &mut dyn iced::advanced::widget::operation::Focusable,
    ) {
        if state.is_focused() && !self.button {
            self.focused = true;
        }
        self.button = false;
    }

    fn finish(&self) -> iced::advanced::widget::operation::Outcome<bool> {
        iced::advanced::widget::operation::Outcome::Some(self.focused)
    }
}

fn route_focused_editor_command(app: &mut App, command: Command) -> Option<Task<Message>> {
    use iced::widget::text_editor;

    if app.tab.atom_text.is_some() {
        let task = match command {
            Command::SelectAll => Task::done(Message::AtomText(super::atom_text::Action::Editor(
                text_editor::Action::SelectAll,
            ))),
            Command::Delete => Task::done(Message::AtomText(super::atom_text::Action::Editor(
                text_editor::Action::Edit(text_editor::Edit::Delete),
            ))),
            Command::Copy => app
                .tab
                .atom_text
                .as_ref()
                .and_then(|s| s.editor.selection())
                .map(iced::clipboard::write)
                .unwrap_or_else(Task::none),
            Command::Cut => match app
                .tab
                .atom_text
                .as_ref()
                .and_then(|s| s.editor.selection())
            {
                Some(selected) if !selected.is_empty() => iced::clipboard::write(selected).chain(
                    Task::done(Message::AtomText(super::atom_text::Action::Editor(
                        text_editor::Action::Edit(text_editor::Edit::Delete),
                    ))),
                ),
                _ => Task::none(),
            },
            Command::Paste => iced::clipboard::read().then(|text| match text {
                Some(text) if !text.is_empty() => {
                    Task::done(Message::AtomText(super::atom_text::Action::Editor(
                        text_editor::Action::Edit(text_editor::Edit::Paste(text.into())),
                    )))
                }
                _ => Task::none(),
            }),
            _ => return None,
        };
        return Some(task);
    }

    if app.tab.inline_text.is_some() {
        let task = match command {
            Command::SelectAll => {
                Task::done(Message::CaptionAction(text_editor::Action::SelectAll))
            }
            Command::Delete => Task::done(Message::CaptionAction(text_editor::Action::Edit(
                text_editor::Edit::Delete,
            ))),
            Command::Copy => app
                .tab
                .caption_editor
                .selection()
                .map(iced::clipboard::write)
                .unwrap_or_else(Task::none),
            Command::Cut => match app.tab.caption_editor.selection() {
                Some(selected) if !selected.is_empty() => {
                    iced::clipboard::write(selected).chain(Task::done(Message::CaptionAction(
                        text_editor::Action::Edit(text_editor::Edit::Delete),
                    )))
                }
                _ => Task::none(),
            },
            Command::Paste => iced::clipboard::read().then(|text| match text {
                Some(text) if !text.is_empty() => Task::done(Message::CaptionAction(
                    text_editor::Action::Edit(text_editor::Edit::Paste(text.into())),
                )),
                _ => Task::none(),
            }),
            _ => return None,
        };
        return Some(task);
    }

    None
}

impl App {
    /// Route a macOS menu bar command through ReShiki's normal message loop
    /// so every modal gate, tab router, and undo step behaves identically to
    /// in-app controls.
    pub(super) fn mac_menu_action(&mut self, command: Option<Command>) -> Task<Message> {
        let Some(command) = command else {
            return Task::none();
        };
        // Opening Predict starts a prediction, so ReShiki Lite opens it only
        // for results or work the drawing already has.
        if crate::branding::LITE && command == Command::PanelPredict && !self.show_predict_tab() {
            self.status = "This drawing has no saved results to show in Predict".into();
            self.error = false;
            return Task::none();
        }
        if matches!(
            command,
            Command::Cut | Command::Copy | Command::Paste | Command::Delete | Command::SelectAll
        ) {
            if let Some(task) = route_focused_editor_command(self, command) {
                return task;
            }
            let Dispatch::Messages(messages) = resolve(self, command) else {
                return Task::none();
            };
            let op = FocusedTextField::default();
            return iced::advanced::widget::operate(op).then(move |focused| {
                if focused {
                    return Task::none();
                }
                let mut iter = messages.clone().into_iter();
                let Some(first) = iter.next() else {
                    return Task::none();
                };
                iter.fold(Task::done(first), |task, message| {
                    task.chain(Task::done(message))
                })
            });
        }
        match resolve(self, command) {
            Dispatch::Messages(messages) => {
                let mut iter = messages.into_iter();
                let Some(first) = iter.next() else {
                    return Task::none();
                };
                iter.fold(Task::done(first), |task, message| {
                    task.chain(Task::done(message))
                })
            }
            Dispatch::Quit => iced::window::latest().then(|window| match window {
                Some(id) => Task::done(Message::Close(id)),
                None => iced::exit(),
            }),
        }
    }
}
