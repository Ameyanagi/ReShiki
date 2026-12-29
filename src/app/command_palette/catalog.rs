//! The palette's commands: user intents, each run through the message, hotkey
//! or placement path that its button, menu or key already uses. Keys come
//! from the same tables that menus, tooltips and Help read.
use super::super::{
    App, InspectorTab, Message, abbreviations, arrows, assistant, cleanup, cycles, equipment,
    equipment_authoring, figure_panels, generic, graphics, import, inspector, keyboard_drawing,
    models3d, naming, nmr, numeric_transforms,
    numeric_transforms::Field,
    object_toolbar, optimization, pages, palettes, printing, qc_export, reaction_mapping,
    reactions,
    shortcuts::{self, TabKey, keys, tab_keys},
    studio3d, tabs, template_library, view_settings, xtb,
};
use crate::branding::LITE;
use crate::canvas::Tool;
use iced::keyboard::Modifiers;
use reshiki::{
    bonds::{BondPreset, DoublePosition},
    chains::ChainMode,
    editing::{Arrange, Transform},
    graphics::{Effects, GraphicChange, GraphicKind, LinePattern, TitlePlace},
    models3d::Display,
    naming::element_name,
    rings::Preset as RingPreset,
    typography::{Script, StyleChange, TextAlign},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Category {
    Insert,
    Bond,
    Atom,
    Edit,
    Analyze,
    File,
    View,
    Tool,
    /// The shortcut registry, shown by the unified palette rather than this catalog.
    Keys,
}

impl Category {
    pub(crate) const ALL: [Self; 8] = [
        Self::Insert,
        Self::Bond,
        Self::Atom,
        Self::Edit,
        Self::Analyze,
        Self::File,
        Self::View,
        Self::Tool,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Insert => "Insert",
            Self::Bond => "Bond",
            Self::Atom => "Atom",
            Self::Edit => "Edit",
            Self::Analyze => "Analyze",
            Self::File => "File",
            Self::View => "View",
            Self::Tool => "Tool",
            Self::Keys => "Keys",
        }
    }
}

/// What must be targeted before a command can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Need {
    Nothing,
    Blocked(&'static str),
    Selection,
    StudioSource,
    LastingLayout,
    Layout,
    ObjectOrder,
    Callout,
    DefineEquipment,
    Equipment,
    EquipmentInDrawing,
    CopyEquipmentPartsList,
    EquipmentClips,
    MakeCycle,
    CyclePart,
    Cycle,
    CycleStep,
    Panel,
    GraphicFill,
    RingFill,
    Purpose,
    ReactionPreview,
    EnergyProfile,
    XtbReaction,
    XtbScheme,
    ReactionReady,
    ReactionColors,
    Arrow,
    ArrowBody,
    MakeArc,
    TextBoxes,
    /// A selection the Scale field can resize: none of it shown only in 3D.
    Resizable,
    Flippable,
    Molecule,
    Bond,
    IonicBond,
    ChargedRing,
    Atom,
    OneAtom,
    NmrReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ring {
    Size(u8, bool),
    Preset(RingPreset),
}

impl Ring {
    /// The ring hotkeys at an atom and at a bond, from `hotkeys::ring_edit`.
    pub(crate) fn keys(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            Self::Size(3, false) => (Some("v"), Some("v")),
            Self::Size(4, false) => (Some("u"), Some("4")),
            Self::Size(5, false) => (Some("7"), Some("5")),
            Self::Size(6, false) => (Some("6"), Some("6")),
            Self::Size(7, false) => (None, Some("7")),
            Self::Size(8, false) => (None, Some("8")),
            Self::Preset(RingPreset::Benzene) => (Some("a"), Some("a")),
            Self::Preset(RingPreset::ChairUp) => (None, Some("9")),
            Self::Preset(RingPreset::ChairDown) => (None, Some("0")),
            Self::Preset(RingPreset::Cyclopentadiene) => (None, Some("z")),
            _ => (None, None),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Run {
    /// Messages sent in order, as their buttons send them.
    Send(Vec<Message>),
    /// Show fresh formula and mass for the selection or the whole drawing.
    MolecularProperties,
    /// Restyle the targeted bonds, or choose that bond tool.
    Bond(BondPreset),
    /// A selection message, after selecting the pointed bond.
    OnBonds(Message),
    /// A selection message, after selecting the pointed atom.
    OnAtoms(Message),
    /// A contextual atom key, as if pressed over the target atom.
    AtomKey(&'static str),
    /// Relabel the target atom, or choose the atom tool for this element.
    Element(&'static str),
    /// Label the target atom as this group, or add the group at the center.
    Group(String),
    Ring(Ring),
    /// A library template by index and its id, checked when run.
    Template(usize, String),
    SetCharge(i32),
    Name(String),
    Smiles(String),
    SaveAs(String),
    OpenNamed(String),
    SaveAndClose,
    DiscardAndClose,
    CloseWindow,
}

#[derive(Debug, Clone)]
pub(crate) struct Command {
    pub name: String,
    pub keys: String,
    pub category: Category,
    pub synonyms: String,
    /// An alternate outcome title for searching commands that act on a selection.
    pub search_title: Option<&'static str>,
    pub detail: String,
    /// Vim-style ex commands; an exact alias ranks first.
    pub aliases: &'static [&'static str],
    pub need: Need,
    pub run: Run,
}

impl Command {
    pub(crate) fn new(
        name: impl Into<String>,
        category: Category,
        detail: impl Into<String>,
        synonyms: &str,
        run: Run,
    ) -> Self {
        let keys = match &run {
            Run::Send(messages) => match messages.as_slice() {
                [message] => shortcuts::label(message).unwrap_or_default(),
                _ => String::new(),
            },
            Run::OnBonds(message) | Run::OnAtoms(message) => {
                shortcuts::label(message).unwrap_or_default()
            }
            _ => String::new(),
        };
        Self {
            name: name.into(),
            keys,
            category,
            synonyms: synonyms.into(),
            search_title: None,
            detail: detail.into(),
            aliases: &[],
            need: Need::Nothing,
            run,
        }
    }
    fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
    }
    fn need(mut self, need: Need) -> Self {
        self.need = need;
        self
    }
    fn search_title(mut self, title: &'static str) -> Self {
        self.search_title = Some(title);
        self
    }
    fn alias(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }
    pub(super) fn is_tilt(&self) -> bool {
        matches!(&self.run, Run::Send(messages) if messages.iter().any(|message| matches!(
            message,
            Message::Tool(Tool::Tilt)
                | Message::Transform(Transform::TiltX(_) | Transform::TiltY(_))
        )))
    }
    /// The key hint: vim aliases first, then the chord.
    pub(crate) fn hint(&self) -> String {
        let aliases = self
            .aliases
            .iter()
            .map(|a| format!(":{a}"))
            .collect::<Vec<_>>()
            .join(" ");
        match (aliases.is_empty(), self.keys.is_empty()) {
            (true, _) => self.keys.clone(),
            (false, true) => aliases,
            (false, false) => format!("{aliases} · {}", self.keys),
        }
    }
}

impl super::super::help::search::Searchable for Command {
    fn keys(&self) -> &str {
        &self.keys
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn synonyms(&self) -> String {
        self.synonyms.clone()
    }
    fn description(&self) -> &str {
        &self.detail
    }
    fn scope(&self) -> &str {
        self.category.label()
    }
}

fn send(
    name: impl Into<String>,
    category: Category,
    detail: impl Into<String>,
    synonyms: &str,
    message: Message,
) -> Command {
    Command::new(name, category, detail, synonyms, Run::Send(vec![message]))
}

/// Single-character keys, for reverse lookups in the hotkey tables.
const KEYS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-";

fn key_list(matches: impl Fn(&str) -> bool) -> String {
    KEYS.chars()
        .map(String::from)
        .filter(|k| matches(k))
        .collect::<Vec<_>>()
        .join(" / ")
}

/// Atom hotkeys that are not an element, a group or a ring.
const ATOM_KEYS: &[(&str, &str, &str, &str)] = &[
    (
        "+",
        "Increase charge",
        "Add one positive formal charge",
        "cation plus positive",
    ),
    (
        "-",
        "Decrease charge",
        "Add one negative formal charge",
        "anion minus negative",
    ),
    (
        "1",
        "Extend chain",
        "Extend the zigzag and move to the new carbon",
        "grow add carbon sprout zigzag",
    ),
    (
        "0",
        "Turn a chain or add a long bond",
        "Turn at a chain end. From a carbon with two or three carbon neighbors, add a 1.75× bond. Both move to the new carbon.",
        "turn cyclic add carbon ring closure",
    ),
    (
        ",",
        "Add branch",
        "Add a carbon branch and keep the original atom active",
        "grow substituent",
    ),
    (
        "2",
        "Add carbonyl",
        "Make a terminal acetyl group or an internal ketone",
        "ketone c=o oxo",
    ),
    (
        "4",
        "Grow through a wedge",
        "Add a carbon through a wedged bond",
        "stereo 3d",
    ),
    (
        "5",
        "Grow through a hash",
        "Add a carbon through a hashed bond",
        "stereo 3d",
    ),
    (
        "8",
        "Add =CH₂",
        "Add an exocyclic methylene",
        "methylene alkene",
    ),
    (
        "9",
        "Dimethyl",
        "Add two methyl groups",
        "gem-dimethyl isopropyl",
    ),
    (
        "K",
        "Add tert-butyl",
        "Grow a tert-butyl group",
        "tbu t-butyl",
    ),
    ("k", "Add sulfonyl", "Add a sulfonyl group", "so2 sulfone"),
    (
        "z",
        "Add alkyne",
        "Add a carbon through a triple bond",
        "triple ethynyl",
    ),
    ("d", "Deuterium", "Change the atom to D (²H)", "isotope"),
    (
        "r",
        "Variable R",
        "Label the atom R",
        "substituent generic markush",
    ),
    (
        "x",
        "Variable X",
        "Label the atom X",
        "halide generic markush",
    ),
    (
        "j",
        "Cp ligand",
        "Add a tilted Cp ligand",
        "cyclopentadienyl hapto organometallic",
    ),
    (
        "J",
        "Arene ligand",
        "Add a tilted arene ligand",
        "hapto organometallic",
    ),
    (
        "Enter",
        "Edit atom label",
        "Edit the atom's label",
        "rename type label",
    ),
];

#[cfg(test)]
pub(crate) fn build(app: &App) -> Vec<Command> {
    for_palette(app).0
}

/// Built on opening. Keep the names of commands hidden by drawing mode so
/// typing one exactly cannot run a fuzzy match in its place.
pub(super) fn for_palette(app: &App) -> (Vec<Command>, Vec<String>) {
    if let Some(studio) = app.tab.studio3d.as_deref() {
        return (
            studio_commands(studio, app.studio_cluster.is_some()),
            Vec::new(),
        );
    }
    let mut list = inserts(app);
    list.extend(bonds());
    list.extend(atoms());
    list.extend(edits(app));
    list.extend(analysis(app));
    list.extend(files());
    list.push(
        send(
            "Edit selection in 3D Studio",
            Category::Edit,
            "Open the selected molecule or model in a linked tab",
            "edit in 3d drawing structure",
            Message::Studio3d(studio3d::Action::OpenLinkedFromSelection),
        )
        .need(Need::StudioSource),
    );
    list.push(blank_studio());
    // GitHub rows only where they apply now, such as Send for unsent drawings.
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    list.extend(
        app.github_palette()
            .into_iter()
            .map(|(name, detail, action)| {
                use crate::app::github::Action;
                // Words an exact query ranks first; see `github_word`.
                let words = match &action {
                    Some(Action::ShowVersions) => "github repo history versions saves commits",
                    Some(Action::ShowSend) | None => "github repo send push commit",
                    Some(Action::Review) => "github repo review conflict",
                    Some(Action::CopyLink | Action::OpenOnGitHub) => "github repo link url",
                    Some(Action::SignIn | Action::SignOut) => "github repo account login",
                    // A known drawing or repository goes by its own name.
                    Some(Action::OpenKnown(_) | Action::Picker(_)) if github_place(&name) => "",
                    _ => "github repo repository",
                };
                let command = Command::new(
                    name,
                    Category::File,
                    detail,
                    words,
                    // An unavailable row (Nothing to send) still names Send, so
                    // its words rank it; Blocked keeps it from running.
                    Run::Send(vec![Message::GitHub(
                        action.clone().unwrap_or(Action::ShowSend),
                    )]),
                );
                match action {
                    Some(_) => command,
                    None => command.need(Need::Blocked("Everything is on GitHub")),
                }
            }),
    );
    // What About's Star link does.
    list.extend(app.star_row().map(|(name, detail)| {
        send(
            name,
            Category::File,
            detail,
            "github like support",
            Message::Star(crate::app::star_prompt::Action::Star { toast: false }),
        )
    }));
    list.extend(view(app));
    list.extend(tools());
    if app.tool == Tool::MsScissors {
        for command in &mut list {
            if let Run::Send(messages) = &command.run
                && let Some(reason) = messages.iter().find_map(|m| app.scissors_blocked_edit(m))
            {
                command.need = Need::Blocked(reason);
            }
        }
    }
    let mut hidden = Vec::new();
    if app.drawing_focus() {
        let structure = app.structure_controls();
        let edit_studio = !LITE && matches!(structure, Some((_, Some(_))));
        if !edit_studio {
            hidden.push("studio".into());
        }
        list.retain(|command| {
            let Run::Send(messages) = &command.run else {
                return true;
            };
            let hide = (!app.show_tilt() && command.is_tilt())
                || messages.iter().any(|message| match message {
                    Message::Optimization(_) | Message::Xtb(_) | Message::OpenScanExample(_) => {
                        true
                    }
                    Message::Nmr(nmr::Action::Open) => true,
                    Message::Inspector(InspectorTab::Predict) => !app.show_predict_tab(),
                    Message::Models3d(_) => structure.is_none(),
                    Message::Studio3d(studio3d::Action::OpenLinkedFromSelection) => !edit_studio,
                    Message::Studio3d(studio3d::Action::OpenNewTab) => true,
                    _ => false,
                });
            if hide {
                hidden.push(command.name.clone());
                hidden.extend(command.search_title.map(String::from));
            }
            !hide
        });
    }
    if LITE {
        // Only one is listed at a time, but typing either must run nothing.
        let switches = ["Show all tools", "Use 2D drawing mode"];
        list.retain(|command| !switches.contains(&command.name.as_str()));
        hidden.extend(switches.map(String::from));
    }
    if cfg!(target_arch = "wasm32") || LITE {
        list.retain(|command| match &command.run {
            Run::Send(messages) => !messages.iter().any(browser_unavailable),
            _ => true,
        });
    }
    (list, hidden)
}

/// A row that opens a drawing or repository known here, or a link.
pub(crate) fn github_place(name: &str) -> bool {
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    return name.starts_with(crate::app::github::OPEN_FROM_ROW);
    #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
    {
        let _ = name;
        false
    }
}

/// Whether `query` is a whole word of a GitHub row's name or words, such as
/// `history`, `versions`, `send` or `repo`: that row ranks first. Rows of
/// drawings and repositories known here go by their own names.
pub(crate) fn github_word(command: &Command, query: &str) -> bool {
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    let github = matches!(&command.run, Run::Send(messages)
        if messages.iter().any(|message| matches!(message, Message::GitHub(_))));
    #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
    let github = false;
    github
        && !github_place(&command.name)
        && command
            .name
            .split(|c: char| !c.is_alphanumeric())
            .chain(command.synonyms.split_whitespace())
            .any(|word| word.eq_ignore_ascii_case(query))
}

/// Commands the browser build and ReShiki Lite cannot run: the assistant needs
/// a local Codex process.
pub(super) fn browser_unavailable(message: &Message) -> bool {
    matches!(
        message,
        Message::Assistant(_) | Message::Inspector(InspectorTab::Assistant)
    )
}

fn inserts(app: &App) -> Vec<Command> {
    use Category::Insert;
    let detail = "Attach to the selected or pointed atom or bond, or add at the center of the view";
    let mut list = vec![];
    for (size, name) in [
        (3, "Cyclopropane"),
        (4, "Cyclobutane"),
        (5, "Cyclopentane"),
        (6, "Cyclohexane"),
        (7, "Cycloheptane"),
        (8, "Cyclooctane"),
    ] {
        list.push(Command::new(
            name,
            Insert,
            detail,
            &format!("{size}-membered ring cycloalkane saturated ring{size}"),
            Run::Ring(Ring::Size(size, false)),
        ));
    }
    list.push(Command::new(
        "Benzene",
        Insert,
        detail,
        "phenyl aromatic ring c6h6 arene",
        Run::Ring(Ring::Preset(RingPreset::Benzene)),
    ));
    list.push(Command::new(
        "Benzene (aromatic circle)",
        Insert,
        detail,
        "delocalized robinson aromatic ring",
        Run::Ring(Ring::Size(6, true)),
    ));
    for (preset, synonyms) in [
        (RingPreset::ChairUp, "cyclohexane chair conformation"),
        (RingPreset::ChairDown, "cyclohexane chair conformation"),
        (RingPreset::Cyclopentadiene, "cp diene cyclopentadienyl"),
        (RingPreset::HaworthFive, "furanose sugar haworth"),
        (RingPreset::HaworthSix, "pyranose sugar haworth glucose"),
    ] {
        list.push(Command::new(
            preset.to_string(),
            Insert,
            detail,
            synonyms,
            Run::Ring(Ring::Preset(preset)),
        ));
    }
    for (index, template) in app.templates.library.iter().enumerate() {
        list.push(Command::new(
            template.name.clone(),
            Insert,
            format!("Template · {}", template.group),
            &format!("template {}", template.keywords.join(" ")),
            Run::Template(index, template.id.clone()),
        ));
    }
    for example in import::EXAMPLES {
        list.push(send(
            example.0,
            Insert,
            "Insert this example molecule",
            "example molecule",
            Message::Example(example.1),
        ));
    }
    for group in reshiki::abbreviations::groups() {
        let keys = key_list(|k| {
            reshiki::hotkeys::atom_label(k).map(|(l, _)| l) == Some(group.label.as_str())
        });
        list.push(
            Command::new(
                group.label.clone(),
                Insert,
                "Label the selected or pointed atom as this group, or add it at the center",
                &format!(
                    "group abbreviation substituent {} {} {}",
                    group.category,
                    group.names.join(" "),
                    group.aliases.join(" ")
                ),
                Run::Group(group.label),
            )
            .keys(keys),
        );
    }
    let terminal = app.command_target().atom().is_some_and(|id| {
        app.tab
            .doc
            .bonds
            .iter()
            .filter(|bond| bond.a == id || bond.b == id)
            .count()
            == 1
    });
    for symbol in reshiki::editing::ELEMENTS {
        let name = element_name(symbol).unwrap_or_else(|| symbol.to_string());
        let mut synonyms = format!("element atom {symbol}");
        if *symbol == "O" && terminal {
            synonyms.push_str(" hydroxy hydroxyl");
        }
        list.push(
            Command::new(
                if name == *symbol {
                    format!("Element {symbol}")
                } else {
                    format!("{name} ({symbol})")
                },
                Insert,
                "Change the selected or pointed atom, or choose the atom tool",
                &synonyms,
                Run::Element(symbol),
            )
            .keys(key_list(|k| {
                reshiki::hotkeys::atom_label(k) == Some((symbol, reshiki::atom_text::Mode::Auto))
            })),
        );
    }
    list.push(send(
        equipment::INSERT,
        Insert,
        "Choose lab glassware, then click to place it",
        "equipment apparatus glassware lab flask condenser adapter stopper septum",
        Message::Tool(Tool::Equipment),
    ));
    list.push(send(
        "Icons…",
        Insert,
        "Search over 5,000 line icons and the reaction condition icons, then click to place one",
        "icons icon symbol pictogram clip art tabler condition light heat flask",
        Message::Tool(Tool::Icons),
    ));
    list.push(send(
        "Catalytic cycle",
        Insert,
        "Add an empty cycle to fill with structures or text.",
        "catalytic cycle catalyst loop circle mechanism intermediates",
        Message::Cycle(cycles::Action::Insert),
    ));
    let layouts = reshiki::templates::FIGURE_LAYOUTS;
    list.push(send(
        "Table",
        Insert,
        "Draw a table for structures and text.",
        "table grid cell rows columns chemistry",
        Message::Tool(Tool::Graphic(GraphicKind::Table)),
    ));
    list.push(Command::new(
        layouts,
        Insert,
        "Browse templates for comparison figures and reaction schemes.",
        "template scheme toc panel grid figure layout",
        Run::Send(vec![
            Message::Inspector(InspectorTab::Templates),
            Message::Templates(template_library::Action::Collection(layouts.into())),
        ]),
    ));
    list
}

fn bonds() -> Vec<Command> {
    use Category::Bond;
    let mut list: Vec<_> =
        BondPreset::ALL
            .into_iter()
            .map(|preset| {
                let name = match preset {
                    BondPreset::Dotted => "Hydrogen bond".into(),
                    _ => format!("{} bond", preset.name()),
                };
                let synonyms = match preset {
                    BondPreset::Single => "order",
                    BondPreset::Double => "order alkene",
                    BondPreset::Triple => "order alkyne",
                    BondPreset::Quadruple => "order",
                    BondPreset::Wedge => "stereo up bold wedge chirality",
                    BondPreset::HashedWedge => "stereo down hash dash wedge chirality",
                    BondPreset::HollowWedge => "stereo open wedge",
                    BondPreset::Wavy => "squiggly undefined stereo",
                    BondPreset::Bold => "thick",
                    BondPreset::Dashed => "dotted coordination dash",
                    BondPreset::Dotted => "dotted h-bond",
                    BondPreset::Hashed => "hash",
                    BondPreset::DashedDouble => "aromatic delocalized resonance partial",
                    BondPreset::DoubleDashed => "delocalized partial",
                    BondPreset::BoldDouble => "thick",
                    BondPreset::CrossedDouble => "either e z stereo",
                    BondPreset::Dative => "coordinate arrow",
                    BondPreset::SolidDative => {
                        "dative single coordination metal donor ligand lone pair"
                    }
                };
                Command::new(
                name,
                Bond,
                format!(
                    "Make the selected or pointed bonds {}; with no bond, choose that bond tool",
                    preset.name().to_lowercase()
                ),
                synonyms,
                Run::Bond(preset),
            )
            .keys(key_list(|k| reshiki::hotkeys::bond_preset(k) == Some(preset)))
            })
            .collect();
    for (position, key, name) in [
        (DoublePosition::Left, "l", "Double bond line left"),
        (DoublePosition::Center, "c", "Double bond centered"),
        (DoublePosition::Right, "r", "Double bond line right"),
    ] {
        list.push(
            Command::new(
                name,
                Bond,
                "Place the double bond's second line",
                "placement offset position",
                Run::OnBonds(Message::BondPosition(position)),
            )
            .keys(key)
            .need(Need::Bond),
        );
    }
    list.push(
        Command::new(
            "Reverse bond direction",
            Bond,
            "Swap the ends of wedges and other directional bonds",
            "flip wedge swap",
            Run::OnBonds(Message::ReverseBonds),
        )
        .need(Need::Bond),
    );
    list.push(
        send(
            "Make ionic",
            Bond,
            "Separate selected metal–heteroatom single bonds into charged ions",
            "disconnect salt sodium potassium calcium ionic bond",
            Message::MakeIonic,
        )
        .need(Need::IonicBond),
    );
    list.push(
        send(
            "Center charge in ring",
            Bond,
            "Toggle the net charge at the center of a selected aromatic ion circle",
            "center charge cyclopentadienide tropylium delocalized",
            Message::CenterRingCharge,
        )
        .need(Need::ChargedRing),
    );
    list.push(
        Command::new(
            "Bring bond forward",
            Bond,
            "Draw the bond on top at a crossing",
            "crossing depth front",
            Run::OnBonds(Message::BondDepth(true)),
        )
        .need(Need::Bond),
    );
    list.push(
        Command::new(
            "Send bond behind",
            Bond,
            "Draw the bond underneath at a crossing",
            "crossing depth back",
            Run::OnBonds(Message::BondDepth(false)),
        )
        .need(Need::Bond),
    );
    list
}

fn atoms() -> Vec<Command> {
    use Category::Atom;
    let mut list: Vec<_> = ATOM_KEYS
        .iter()
        .map(|(key, name, detail, synonyms)| {
            Command::new(*name, Atom, *detail, synonyms, Run::AtomKey(key))
                .keys(match *key {
                    "Enter" => keys(Modifiers::empty(), "Enter"),
                    key => key.into(),
                })
                .need(Need::OneAtom)
        })
        .collect();
    list.push(
        Command::new(
            "Remove charge",
            Atom,
            "Make the atom neutral",
            "neutral zero charge",
            Run::SetCharge(0),
        )
        .need(Need::OneAtom),
    );
    for (value, name) in [(1, "Radical"), (0, "Remove radical")] {
        list.push(
            Command::new(
                name,
                Atom,
                "Set the radical electrons of the selected or pointed atoms",
                "unpaired electron dot",
                Run::OnAtoms(Message::AtomRadical(value)),
            )
            .need(Need::Atom),
        );
    }
    list
}

fn edits(app: &App) -> Vec<Command> {
    use Category::Edit;
    let selection = |name: &str, detail: &str, synonyms: &str, message| {
        send(name, Edit, detail, synonyms, message).need(Need::Selection)
    };
    let mut list = vec![
        send(
            "Undo",
            Edit,
            "Step back through your edits",
            "revert history",
            Message::Undo,
        )
        .alias(&["u", "undo"]),
        send(
            "Redo",
            Edit,
            "Step forward through your edits",
            "history",
            Message::Redo,
        )
        .alias(&["red", "redo"]),
        selection(
            "Delete",
            "Delete the selection. Press Delete over a heteroatom to change it to carbon first",
            "remove erase",
            Message::Delete,
        ),
        selection(
            "Duplicate",
            "Copy the selection beside itself",
            "clone copy",
            Message::Duplicate,
        ),
        send(
            "Select all",
            Edit,
            "Select everything",
            "everything",
            Message::SelectAll,
        ),
        send(
            "Invert selection",
            Edit,
            "Select everything that is not selected",
            "reverse inverse",
            Message::InvertSelection,
        ),
        selection(
            "Group",
            "Group the selection so it moves together",
            "combine",
            Message::Group,
        ),
        selection("Ungroup", "Split a group", "split", Message::Ungroup),
        send(
            "Make catalytic cycle",
            Edit,
            "Arrange the selected structures and text in a catalytic cycle.",
            "catalyst loop mechanism intermediates circle",
            Message::Cycle(cycles::Action::Make),
        )
        .need(Need::MakeCycle),
        send(
            "Tidy catalytic cycle",
            Edit,
            "Evenly space intermediates and align reagents and products along the arcs.",
            "tidy cycle clean up align space evenly layout",
            Message::Cycle(cycles::Action::Tidy),
        )
        .need(Need::Cycle),
        send(
            "Remove from cycle",
            Edit,
            "Take the selected parts out of their catalytic cycle.",
            "catalytic loop detach intermediate reagent product",
            Message::Cycle(cycles::Action::Remove),
        )
        .need(Need::CyclePart),
        selection(
            "Wrap in panel",
            "Put a tinted panel with space for titles around the selection.",
            "panel frame box card background figure",
            Message::Figure(figure_panels::Action::Wrap),
        ),
        #[cfg(not(target_arch = "wasm32"))]
        send(
            "Number compounds in files…",
            Edit,
            "Number drawings or embedded Office figures and save copies in a new folder.",
            "batch numbered labels series apply drawings folder office word docx powerpoint pptx excel xlsx embedded",
            Message::CompoundLabels(crate::app::compound_numbers::Action::Files),
        ),
        send(
            "Compound labels…",
            Edit,
            "Number matching structures together or use labels from another drawing.",
            "label compounds number numbering renumber series parent drawing yield",
            Message::CompoundLabels(crate::app::compound_numbers::Action::Open(Vec::new())),
        ),
        send(
            "Define as equipment piece…",
            Edit,
            "Set a measured length and turn the selected shapes into an equipment piece.",
            "equipment glassware apparatus define create shapes vector calibration",
            Message::EquipmentAuthoring(equipment_authoring::Action::Begin),
        )
        .need(Need::DefineEquipment),
        send(
            "Connect…",
            Edit,
            "Find a free joint that fits the selected equipment.",
            "equipment glassware apparatus joint join attach connect",
            Message::Equipment(equipment::Action::Connect),
        )
        .need(Need::Equipment)
        .keys("J"),
        send(
            "Insert equipment parts list",
            Category::Insert,
            "List the equipment, tubing lengths and connections in an editable table.",
            "equipment tubing joint fittings inventory bill of materials bom parts list",
            Message::Equipment(equipment::Action::PartsList),
        )
        .need(Need::EquipmentInDrawing),
        send(
            "Copy equipment parts list",
            Edit,
            "Copy the equipment, tube lengths and connections as tab-separated text.",
            "equipment tubing joint fittings inventory bill of materials bom paste spreadsheet",
            Message::Equipment(equipment::Action::CopyPartsList),
        )
        .need(Need::CopyEquipmentPartsList),
        send(
            "Equipment: Add clips to all joints",
            Edit,
            "Clip each unclipped ground-glass joint in the selected assembly.",
            "equipment glassware keck clip joint apparatus",
            Message::Equipment(equipment::Action::AddClips),
        )
        .need(Need::EquipmentClips),
        send(
            "Add callout",
            Edit,
            "Add a note with a leader pointing to the selection.",
            "annotation text leader label pointer",
            Message::AddCallout,
        )
        .need(Need::Callout),
        selection(
            "Flip horizontal",
            "Mirror the selection left to right",
            "mirror reflect",
            Message::Transform(Transform::FlipHorizontal),
        )
        .need(Need::Flippable),
        selection(
            "Flip vertical",
            "Mirror the selection top to bottom",
            "mirror reflect",
            Message::Transform(Transform::FlipVertical),
        )
        .need(Need::Flippable),
        send(
            "Clean up",
            Edit,
            "Redraw the selection, or the whole drawing, with regular geometry",
            "tidy beautify layout",
            Message::Cleanup(cleanup::Action::Begin),
        )
        .keys(keys(Modifiers::COMMAND | Modifiers::SHIFT, "K")),
        send(
            "Clean up reaction",
            Edit,
            "Line up the selected reaction, or every reaction, on its arrows",
            "tidy scheme align arrow plus conditions",
            Message::Cleanup(cleanup::Action::Scheme),
        )
        .keys(keys(Modifiers::COMMAND | Modifiers::SHIFT, "X")),
        send(
            "Convert to wedge drawing",
            Edit,
            "Replace Fischer projections with ordinary stereochemical drawings",
            "fischer mills stereochemistry projection cleanup",
            Message::Cleanup(cleanup::Action::ToWedge),
        ),
        selection(
            "Convert to Fischer projection",
            "Arrange a selected acyclic molecule as a Fischer projection",
            "wedge carbohydrate amino acid stereochemistry vertical chain",
            Message::Cleanup(cleanup::Action::ToFischer),
        ),
        Command::new(
            "Invert configuration here",
            Edit,
            "Invert the configuration of one selected stereocenter",
            "stereochemistry enantiomer epimer anomer alpha beta fischer haworth",
            Run::OnAtoms(Message::Stereo(super::super::stereo::Action::Invert)),
        )
        .need(Need::OneAtom),
        selection(
            if xtb::can_calculate() {
                "Force-field 3D model (MMFF94s)…"
            } else {
                "3D optimize…"
            },
            "Generate an optimized 3D conformer",
            if xtb::can_calculate() {
                "conformer mmff uff geometry optimize 3d optimize"
            } else {
                "conformer mmff uff geometry optimize"
            },
            Message::Optimization(optimization::Action::Begin),
        ),
        selection(
            "Show as 3D model",
            "Show the selected molecule as a ball & stick model",
            "ball stick conformer structure view",
            Message::Models3d(models3d::Action::Show(Display::ThreeD)),
        ),
        selection(
            "Show as 2D and 3D",
            "Show the 3D model beside the 2D drawing",
            "both ball stick conformer structure view",
            Message::Models3d(models3d::Action::Show(Display::Both)),
        ),
        selection(
            "Show as 2D drawing",
            "Show the selected molecule as its 2D drawing",
            "structure view flat",
            Message::Models3d(models3d::Action::Show(Display::TwoD)),
        ),
        selection(
            "Show as 2D from the 3D view",
            "Flatten the 3D model as it is turned now into the 2D drawing",
            "flatten projection layout structure view",
            Message::Models3d(models3d::Action::Flatten),
        ),
        selection(
            "Join fragments",
            super::super::joining::JOIN_COMMAND_HINT,
            "merge fuse connect",
            Message::Shortcut(shortcuts::Action::Join),
        ),
        selection(
            "Reaction arrow and copy",
            "Add a reaction arrow and a copy of the selected molecule",
            "scheme product next step",
            Message::Shortcut(shortcuts::Action::ReactionCopy),
        )
        .keys(keys(Modifiers::COMMAND | Modifiers::SHIFT, "Right")),
        selection(
            "Aromatic circle / alternating bonds",
            "Switch a selected aromatic ring's display",
            "kekule delocalized benzene",
            Message::AromaticDisplay,
        ),
        selection(
            "Toggle saturated / aromatic ring",
            "Convert a selected complete ring",
            "aromaticity benzene",
            Message::ToggleSelectedRing,
        ),
        selection(
            "Clear ring fill",
            "Remove the selected rings' fill",
            "color",
            Message::ClearRingFill,
        ),
        selection(
            "Clear highlights",
            "Remove highlight colors from the selection",
            "color",
            Message::ClearHighlights,
        )
        .alias(&["noh"]),
        send(
            "Normalize depiction",
            Edit,
            "Draw qualifying nitrogen centers as charge-separated in the selection or whole drawing",
            "nitro oxide nitrone azide dipolar nitrogen structure",
            Message::NormalizeDepiction,
        ),
        selection(
            "Bracket ion",
            "Bracket one complete charged component and hide its local charge labels",
            "charge ion bracket structure",
            Message::BracketIon,
        ),
        selection(
            "Frame selection",
            "Draw a rectangle around the selection",
            "box border rectangle",
            Message::AddFrame(GraphicKind::Rectangle),
        ),
        selection(
            "Smooth",
            "Align gentle joints and remove redundant nodes from paths, curves and curved arrows",
            "pen bezier cleanup bow",
            Message::Graphics(super::super::graphics::Action::Cleanup(
                super::super::graphics::Cleanup::Smooth,
            )),
        ),
        selection(
            "Symmetrize",
            "Average a path, curve or curved arrow across its best mirror axis",
            "symmetric symmetry pen bezier bow",
            Message::Graphics(super::super::graphics::Action::Cleanup(
                super::super::graphics::Cleanup::Symmetrise { upright: false },
            )),
        ),
        selection(
            "Symmetrize upright",
            "Average a path or curve across its best vertical or horizontal mirror axis",
            "symmetric symmetry pen bezier bow",
            Message::Graphics(super::super::graphics::Action::Cleanup(
                super::super::graphics::Cleanup::Symmetrise { upright: true },
            )),
        ),
        selection(
            "Expand abbreviations",
            "Show the atoms of the selected groups",
            "ungroup label",
            Message::Abbreviations(abbreviations::Action::Expand),
        ),
        send(
            "Expand all abbreviations",
            Edit,
            "Show the atoms of every group",
            "label",
            Message::Abbreviations(abbreviations::Action::ExpandAll),
        ),
        selection(
            "Expand generic structure",
            "Expand the selected generic group",
            "markush r group",
            Message::Generic(generic::Action::Expand),
        ),
    ];
    let (update, update_all) = app
        .selected_piece_updates()
        .map_or((None, None), |(update, all)| (Some(update), all));
    for (name, detail, action, unavailable) in [
        (
            "Detach",
            "Disconnect the selected equipment at its joint.",
            app.selected_piece_detach().map(equipment::Action::Detach),
            "Select equipment with one connected joint",
        ),
        (
            "Update",
            "Replace the selected equipment with its latest revision.",
            update,
            "Select equipment with a newer library revision",
        ),
        (
            "Update all in drawing",
            "Replace matching equipment with its latest revision.",
            update_all,
            "Select equipment with matching pieces and a newer revision",
        ),
    ] {
        let need = if action.is_some() {
            Need::Equipment
        } else {
            Need::Blocked(unavailable)
        };
        let run = Run::Send(action.into_iter().map(Message::Equipment).collect());
        list.push(
            Command::new(
                format!("Equipment: {name}"),
                Edit,
                detail,
                "equipment glassware apparatus piece joint",
                run,
            )
            .need(need),
        );
    }
    for (name, degrees) in [
        ("Rotate 15° clockwise", 15.),
        ("Rotate 15° counterclockwise", -15.),
        ("Rotate 1° clockwise", 1.),
        ("Rotate 1° counterclockwise", -1.),
    ] {
        list.push(selection(
            name,
            "Rotate the selection",
            if degrees < 0. {
                "turn spin ccw anticlockwise"
            } else {
                "turn spin cw"
            },
            Message::Transform(Transform::Rotate(degrees)),
        ));
    }
    for (name, transform) in [
        ("Tilt up", Transform::TiltX(-12.)),
        ("Tilt down", Transform::TiltX(12.)),
        ("Tilt left", Transform::TiltY(12.)),
        ("Tilt right", Transform::TiltY(-12.)),
    ] {
        list.push(selection(
            name,
            "Tilt the selection in 3D by 12°",
            "3d perspective",
            Message::Transform(transform),
        ));
    }
    for (name, arrange) in [
        ("Align left", Arrange::AlignLeft),
        ("Align center", Arrange::AlignHorizontal),
        ("Align right", Arrange::AlignRight),
        ("Align top", Arrange::AlignTop),
        ("Align middle", Arrange::AlignVertical),
        ("Align bottom", Arrange::AlignBottom),
        ("Distribute horizontally", Arrange::DistributeHorizontal),
        ("Distribute vertically", Arrange::DistributeVertical),
    ] {
        list.push(selection(
            name,
            "Arrange the selected objects",
            "arrange line up spacing",
            Message::Arrange(arrange),
        ));
    }
    list.push(send(
        "Insert symbol…",
        Category::Insert,
        "Insert an arrow, Greek letter, charge or other symbol into text",
        "symbol character special greek alpha arrow equilibrium omega degree plus minus",
        Message::StyleMenu(super::super::color_popover::Action::Symbols),
    ));
    for flow in figure_panels::LASTING_LAYOUTS {
        list.push(
            send(
                flow.label(),
                Edit,
                "Lay out the selected objects with gutters that stay even.",
                "arrange layout align distribute spacing figure",
                Message::Figure(figure_panels::Action::Arrange(flow)),
            )
            .need(Need::LastingLayout),
        );
    }
    for (command, detail) in object_toolbar::Command::ORDER.into_iter().zip([
        "Move selected graphics or bonds to the front.",
        "Move selected graphics or bonds to the back.",
    ]) {
        list.push(
            send(
                command.name(),
                Edit,
                detail,
                "layer order stack depth foreground background",
                command.message(),
            )
            .need(Need::ObjectOrder),
        );
    }
    list.extend(drawing_styles(app));
    list.push(
        send(
            "Format as chemical name",
            Category::Edit,
            "Typeset descriptors, primes and superscripts in selected text boxes",
            "name typography italic locants annotation",
            Message::FormatChemicalName,
        )
        .need(Need::TextBoxes),
    );
    for (name, change) in [
        ("Bold text", StyleChange::Bold(true)),
        ("Italic text", StyleChange::Italic(true)),
        ("Underline text", StyleChange::Underline(true)),
        ("Subscript text", StyleChange::Script(Script::Subscript)),
        ("Superscript text", StyleChange::Script(Script::Superscript)),
        ("Normal script text", StyleChange::Script(Script::Normal)),
    ] {
        list.push(selection(
            name,
            "Style the selected text",
            "font typography",
            Message::TextStyle(change),
        ));
    }
    for (name, align) in [
        ("Align text left", TextAlign::Left),
        ("Center text", TextAlign::Center),
        ("Align text right", TextAlign::Right),
    ] {
        list.push(selection(
            name,
            "Align the selected text",
            "paragraph justify",
            Message::TextAlign(align),
        ));
    }
    list
}

fn drawing_styles(app: &App) -> Vec<Command> {
    use Category::Edit;
    use figure_panels::Action as Figure;
    use graphics::Action as Graphics;
    use reshiki::layouts::{Align, Flow};

    let panel = app.selected_panels().next();
    let (shadow, need) = if let Some(shape) = panel {
        (
            Message::Figure(Figure::Shadow(shape.style.effects.shadow_pt.is_none())),
            Need::Panel,
        )
    } else {
        let offset = app
            .tab
            .graphic_style
            .effects
            .shadow_pt
            .is_none()
            .then_some(Effects::SHADOW_PT);
        (
            Message::Graphics(Graphics::Style(GraphicChange::Shadow(offset))),
            Need::GraphicFill,
        )
    };
    let mut list = vec![
        send(
            "Shadow",
            Edit,
            "Toggle the drop shadow on the selected shape.",
            "panel frame box card drop shadow depth",
            shadow,
        )
        .need(need),
        send(
            "Graphic: Shaded",
            Edit,
            "Toggle shading from white to the fill color.",
            "shape fill chemdraw shaded tint",
            Message::Graphics(Graphics::Style(GraphicChange::Shaded(
                !app.tab.graphic_style.effects.shaded,
            ))),
        )
        .need(Need::GraphicFill),
        send(
            "Make arc",
            Edit,
            "Bend the selected arrow into a circular arc.",
            "curved arrow sweep semicircle mechanism",
            Message::ArrowAction(arrows::Action::MakeArc),
        )
        .need(Need::MakeArc),
    ];
    for (name, detail, action) in [
        (
            "Outline",
            "Toggle the outline of the selected panel.",
            Figure::Border(
                !panel
                    .and_then(|g| g.panel.as_ref())
                    .is_some_and(|p| p.border),
            ),
        ),
        (
            "Title bar",
            "Move panel titles into a band above the contents.",
            Figure::Place(TitlePlace::Bar),
        ),
        (
            "In border",
            "Place panel titles in the top border.",
            Figure::Place(TitlePlace::Border),
        ),
        (
            "Rounded corners",
            "Round the selected panel’s corners.",
            Figure::Rounded(true),
        ),
        (
            "Square corners",
            "Square the selected panel’s corners.",
            Figure::Rounded(false),
        ),
        (
            "Split columns",
            "Add a vertical divider to the selected panel.",
            Figure::AddDivider(true),
        ),
        (
            "Split rows",
            "Add a horizontal divider to the selected panel.",
            Figure::AddDivider(false),
        ),
        (
            "Fit to contents",
            "Resize the selected panel around its contents.",
            Figure::Fit,
        ),
        (
            "Clear contents",
            "Delete the contents of the selected panel.",
            Figure::Clear,
        ),
    ] {
        list.push(
            send(
                format!("Panel: {name}"),
                Edit,
                detail,
                "panel frame box card figure",
                Message::Figure(action),
            )
            .need(Need::Panel),
        );
    }
    let columns = app
        .selected_layout()
        .and_then(|g| g.layout.as_ref())
        .and_then(|layout| {
            if let Flow::Grid(columns) = layout.flow {
                Some(columns)
            } else {
                None
            }
        })
        .unwrap_or(2);
    for (name, flow) in [
        ("Row", Flow::Row),
        ("Column", Flow::Column),
        ("Grid", Flow::Grid(columns)),
    ] {
        list.push(
            send(
                format!("Layout: {name}"),
                Edit,
                "Change the selected layout’s direction.",
                "lasting layout even gutters arrange",
                Message::Figure(Figure::Arrange(flow)),
            )
            .need(Need::Layout),
        );
    }
    for (name, align) in [
        ("Start", Align::Start),
        ("Center", Align::Center),
        ("End", Align::End),
    ] {
        list.push(
            send(
                format!("Layout: {name}"),
                Edit,
                "Align items inside the selected layout’s cells.",
                "lasting layout align gutter figure panel",
                Message::Figure(Figure::Align(align)),
            )
            .need(Need::Layout),
        );
    }
    for choice in graphics::GradientChoice::ALL {
        list.push(
            send(
                format!("Gradient: {choice}"),
                Edit,
                "Set the gradient of the selected shapes.",
                "graphic fill shade tint panel color",
                Message::Graphics(Graphics::Gradient(choice)),
            )
            .need(Need::GraphicFill),
        );
    }
    for style in reshiki::highlights::HighlightStyle::ALL {
        list.push(send(
            format!("Highlight style: {style}"),
            Edit,
            "Set the style of every highlight in the drawing.",
            "highlight atom bond color halo",
            Message::HighlightStyle(style),
        ));
    }
    for effect in reshiki::ring_fills::RingEffect::ALL {
        list.push(
            send(
                format!("Fill effect: {effect}"),
                Edit,
                "Set the effect of the selected ring fills.",
                "aromatic ring interior tint color opacity",
                Message::RingEffect(effect),
            )
            .need(Need::RingFill),
        );
    }
    for &body in reshiki::arrows::Body::ALL {
        list.push(
            send(
                format!("Arrow body: {body}"),
                Edit,
                "Set the body of the selected arrows.",
                "arrow reaction scheme shaft",
                Message::ArrowAction(arrows::Action::Body(body)),
            )
            .need(Need::ArrowBody),
        );
    }
    for pattern in LinePattern::ALL {
        list.push(
            send(
                format!("Arrow pattern: {pattern}"),
                Edit,
                "Set the line pattern of the selected arrows.",
                "arrow shaft stroke reaction mechanism",
                Message::ArrowAction(arrows::Action::Pattern(pattern)),
            )
            .need(Need::Arrow),
        );
    }
    list
}

fn analysis(app: &App) -> Vec<Command> {
    use Category::Analyze;
    let molecule = |name: &str, detail: &str, synonyms: &str, messages| {
        Command::new(name, Analyze, detail, synonyms, Run::Send(messages)).need(Need::Molecule)
    };
    let mut list = vec![
        molecule(
            "Check drawing",
            "Check chemistry and stereochemical drawing notices",
            "analyze stereo lint wedges hashes undefined",
            vec![Message::Analyze],
        ),
        molecule(
            "Redraw stereo bonds",
            "Choose wedges for the selected molecules while preserving configurations",
            "stereo wedges hashes redraw iupac",
            vec![Message::Stereo(super::super::stereo::Action::Redraw)],
        ),
        Command::new(
            "Isotope envelope",
            Analyze,
            "Preview isotope peaks or ion adducts and insert a table or spectrum below a molecule",
            "mass spec mass spectrum mass spectrometry isotope pattern natural isotopic distribution exact mass abundance insert table fragments adduct ammonium sodium potassium protonated deprotonated m/z",
            Run::Send(vec![Message::Inspector(InspectorTab::IsotopeEnvelope)]),
        ),
        molecule(
            "Predict NMR",
            "Predict ¹H or ¹³C NMR shifts for the selected molecule",
            "nmr predict spectrum shifts 1h 13c proton carbon",
            vec![Message::Nmr(nmr::Action::Open)],
        ),
        Command::new(
            "Molecular formula and properties",
            Analyze,
            "Calculate the formula, mass and other properties",
            "formula molecular weight mass mw analyze logp tpsa",
            Run::MolecularProperties,
        )
        .need(Need::Molecule),
        molecule(
            "Name molecule",
            "Generate the chemical name of the selected molecule",
            "iupac name naming",
            vec![
                Message::Inspector(InspectorTab::Names),
                Message::Naming(naming::Action::Generate),
            ],
        ),
        Command::new(
            "Copy NMR report",
            Analyze,
            "Copy the predicted shifts",
            "nmr clipboard",
            Run::Send(vec![Message::Nmr(nmr::Action::Copy)]),
        )
        .need(Need::NmrReport),
        Command::new(
            "Export NMR report",
            Analyze,
            "Save the predicted shifts",
            "nmr file",
            Run::Send(vec![Message::Nmr(nmr::Action::Export)]),
        )
        .need(Need::NmrReport),
        send(
            "Reaction roles",
            Analyze,
            "Assign reactants, products and agents",
            "reaction scheme roles",
            Message::Reaction(reactions::Action::Open),
        ),
        send(
            "Color by origin",
            Analyze,
            "Carry each reactant’s color into the products along the atom maps.",
            "reaction color fragment highlight bond formed ring legend",
            Message::Reaction(reactions::Action::ColorByOrigin),
        )
        .alias(&["origin"])
        .need(Need::ReactionReady),
        send(
            "Color by origin: Clear colors",
            Analyze,
            "Remove the colors and legend from the chosen reaction.",
            "reaction color origin fragment highlight remove",
            Message::Reaction(reactions::Action::ClearColors),
        )
        .need(Need::ReactionColors),
        send(
            "Preview reaction",
            Analyze,
            "Outline the participants of the selected arrow’s reaction.",
            "reaction scheme detect participants",
            Message::Reaction(reactions::Action::Preview),
        )
        .need(Need::ReactionPreview),
        send(
            "Atom maps",
            Analyze,
            "Open reaction atom mapping",
            "reaction map",
            Message::Mapping(reaction_mapping::Action::Open),
        ),
        Command::new(
            "Map atoms automatically",
            Analyze,
            "Propose a reaction atom mapping",
            "reaction auto map",
            Run::Send(vec![
                Message::Mapping(reaction_mapping::Action::Open),
                Message::Mapping(reaction_mapping::Action::Auto),
            ]),
        ),
        send(
            "Assistant",
            Analyze,
            "Open the drawing assistant",
            "ai codex chat",
            Message::Assistant(assistant::Action::Open),
        ),
    ];
    // Like the molecule commands, the reaction ones need the engine.
    for (name, detail, synonyms, mode) in xtb::available()
        .then_some([
            (
                "Find transition state…",
                "Review the reaction before finding its transition state at the drawing's calculation level",
                "xtb gfn2 ml mlip potential orb orbmol orb-v3 reaction scheme transition state ts saddle neb barrier activation",
                xtb::ts::review::Mode::TransitionState,
            ),
            (
                "Reaction energy…",
                "Review the reaction before calculating its endpoint energies at the drawing's calculation level",
                "xtb gfn2 ml mlip potential orb orbmol orb-v3 reaction scheme reaction energy thermochemistry enthalpy delta",
                xtb::ts::review::Mode::Energy,
            ),
        ])
        .into_iter()
        .flatten()
    {
        list.push(
            send(
                name,
                Analyze,
                detail,
                synonyms,
                Message::Xtb(xtb::Action::Ts(xtb::ts::Action::Review(mode, None))),
            )
            .need(Need::XtbReaction),
        );
    }
    list.push(send(
        "Place MO diagram",
        Analyze,
        "Place the calculated energy levels and frontier orbital pictures",
        "mo diagram energy levels orbital levels homo lumo gap",
        Message::Xtb(xtb::Action::Orbitals(xtb::orbitals::Action::PlaceDiagram {
            for_selection: true,
        })),
    ));
    list.push(send(
        "Place energy profile",
        Analyze,
        "Place the calculated reaction energies and 3D models under the scheme",
        "reaction energy profile diagram barrier transition state irc xtb",
        Message::Xtb(xtb::Action::Ts(xtb::ts::Action::PlaceEnergyProfile(None))),
    ));
    list.push(
        send(
            "Play energy profile",
            Analyze,
            "Play the selected energy profile",
            "animate reaction energy profile diagram irc",
            Message::ProfileAnimation(super::super::profile_animation::Action::Toggle),
        )
        .need(Need::EnergyProfile),
    );
    // Builds that cannot calculate hide it, as they hide Run.
    if xtb::available() {
        list.push(
            send(
                "Calculate scheme…",
                Analyze,
                "Calculate reaction energies and barriers for the selected steps",
                "xtb multi-step reaction scheme energy barrier transition states",
                xtb::ts::scheme::open_message(),
            )
            .need(Need::XtbScheme),
        );
    }
    if xtb::can_calculate() {
        let (detail, synonyms) = if xtb::available() {
            (
                "Energy, geometry optimization or conformer search with GFN2-xTB, g-xTB, GFN-FF or an ML potential",
                "xtb gfn2 gfn-ff gfnff g-xtb gxtb ml mlip potential machine learning neural orb orbmol orb-v3 semiempirical quantum chemistry energy optimize calculate conformer conformers search ensemble dft homo lumo orbital frequencies ir",
            )
        } else {
            (
                "Energy, geometry optimization or frequencies with GFN2-xTB, g-xTB or GFN-FF",
                "xtb gfn2 gfn-ff gfnff g-xtb gxtb semiempirical quantum chemistry energy optimize calculate dft homo lumo orbital frequencies ir",
            )
        };
        list.push(Command::new(
            "Calculate…",
            Analyze,
            detail,
            synonyms,
            Run::Send(xtb::settings_messages().into()),
        ));
        for (name, detail, synonyms, entry, search_title) in [
            (
                "Optimize with GFN2-xTB",
                "Optimize the selected molecule's geometry with GFN2-xTB",
                "optimize optimise optimization geometry minimize minimise minimum relax structure quantum qm semiempirical dft xtb gfn2 energy",
                xtb::Entry::OptimizeGfn2,
                None,
            ),
            (
                "Opt + freq",
                "Optimize the selected molecule and calculate its vibrational frequencies",
                "xtb ml mlip potential orb orbmol frequencies frequency freq vibrations vibrational ir infrared spectrum hessian zpve thermochemistry enthalpy gibbs free energy minimum opt+freq",
                xtb::Entry::Task(xtb::CalcTask::OptFreq),
                Some("IR spectrum and vibrational frequencies"),
            ),
            (
                "Frequencies at the current geometry",
                "Calculate vibrational frequencies without optimizing the current geometry",
                "xtb ml mlip potential orb orbmol frequencies hessian vibrations ir normal modes",
                xtb::Entry::Task(xtb::CalcTask::Frequencies),
                None,
            ),
            (
                "Single-point energy, HOMO and LUMO",
                "Calculate the selected molecule's energy and frontier molecular orbitals",
                "xtb ml mlip potential orb orbmol energy single point sp homo lumo gap orbital orbitals frontier dipole charges quantum",
                xtb::Entry::Orbitals,
                Some("Molecular orbitals"),
            ),
            (
                "Find low-energy conformers",
                "Search for low-energy conformers of the selected molecule",
                "xtb ml mlip potential orb orbmol conformer conformers conformation conformational search ensemble rotamer crest boltzmann",
                xtb::Entry::Task(xtb::CalcTask::Conformers),
                None,
            ),
        ] {
            if matches!(entry, xtb::Entry::Task(task) if !xtb::offers(task)) {
                continue;
            }
            let mut command = molecule(
                name,
                detail,
                synonyms,
                vec![Message::Xtb(xtb::Action::Entry(entry))],
            );
            if let Some(title) = search_title {
                command = command.search_title(title);
            }
            list.push(command);
        }
        list.push(
            Command::new(
                "Run current setup",
                Analyze,
                "Calculate the selected molecule with the current settings",
                "xtb ml mlip potential rerun repeat again calculate calculation last",
                Run::Send(vec![Message::Xtb(xtb::Action::Entry(xtb::Entry::Rerun))]),
            )
            .keys(xtb::rerun_keys())
            .need(Need::Molecule),
        );
    }
    use reshiki::purpose::Purpose;
    for (purpose, detail, synonyms) in [
        (
            Purpose::Chemistry,
            "Include the selection in reactions.",
            "purpose scheme reaction",
        ),
        (
            Purpose::Reference,
            "Show the selection as context outside the reaction.",
            "purpose context known compound",
        ),
        (
            Purpose::Illustration,
            "Use the selection as a picture that chemistry tools skip.",
            "purpose picture decorative",
        ),
    ] {
        list.push(
            send(
                format!("Purpose: {}", purpose.label()),
                Analyze,
                detail,
                synonyms,
                Message::Purpose(purpose),
            )
            .need(Need::Purpose),
        );
    }
    for (name, detail, action) in [
        (
            "Copy step as reaction SMILES",
            "Copy the chosen cycle step as reaction SMILES.",
            cycles::Action::CopySmiles,
        ),
        (
            "Check step balance",
            "Check the chosen step’s atoms and charge.",
            cycles::Action::Check,
        ),
        (
            "Auto-map step",
            "Propose atom maps for the chosen cycle step.",
            cycles::Action::AutoMap,
        ),
        (
            "Color cycle by origin",
            "Color the cycle steps by the origins of their atoms.",
            cycles::Action::Color,
        ),
    ] {
        list.push(
            send(
                name,
                Analyze,
                detail,
                "catalytic cycle loop step reaction atoms charge",
                Message::Cycle(action),
            )
            .need(Need::CycleStep),
        );
    }
    let step = app
        .selected_cycle()
        .zip(app.cycle_step())
        .and_then(|((_, cycle), (_, index))| cycle.steps.get(index));
    for (name, detail, need, action) in [
        (
            "Cycle: Clockwise",
            "Set the cycle to run clockwise.",
            Need::Cycle,
            cycles::Action::Clockwise(true),
        ),
        (
            "Cycle: Counterclockwise",
            "Set the cycle to run counterclockwise.",
            Need::Cycle,
            cycles::Action::Clockwise(false),
        ),
        (
            "Cycle step: Reversible",
            "Toggle whether the chosen cycle step is reversible.",
            Need::CycleStep,
            cycles::Action::Reversible(!step.is_some_and(|s| s.reversible)),
        ),
        (
            "Cycle step: Hide arrow",
            "Toggle the chosen cycle step’s arrow.",
            Need::CycleStep,
            cycles::Action::Hidden(!step.is_some_and(|s| s.hidden)),
        ),
    ] {
        list.push(
            send(
                name,
                Analyze,
                detail,
                "catalytic cycle loop mechanism step arrow",
                Message::Cycle(action),
            )
            .need(need),
        );
    }
    let colors = app.reaction_colors();
    use reactions::ColorSetting;
    for (name, detail, setting) in [
        (
            "Mark new bonds",
            "Toggle highlights on newly formed bonds.",
            ColorSetting::Bonds(!colors.is_some_and(|c| c.bonds)),
        ),
        (
            "Mark broken and changed bonds",
            "Toggle highlights on broken or changed bonds.",
            ColorSetting::Changes(!colors.is_some_and(|c| c.changes)),
        ),
        (
            "Fill new rings",
            "Toggle fills in newly formed rings.",
            ColorSetting::Rings(!colors.is_some_and(|c| c.rings)),
        ),
        (
            "Legend",
            "Toggle the legend for the chosen reaction’s colors.",
            ColorSetting::Legend(!colors.is_some_and(|c| c.legend.is_some())),
        ),
    ] {
        list.push(
            send(
                format!("Color by origin: {name}"),
                Analyze,
                detail,
                "color by origin atom map reaction bond ring",
                Message::Reaction(reactions::Action::ColorSetting(setting)),
            )
            .need(Need::ReactionColors),
        );
    }
    list.push(send(
        "Find abbreviations",
        Analyze,
        "Find groups that can be abbreviated",
        "contract label",
        Message::Abbreviations(abbreviations::Action::Find),
    ));
    list
}

fn document_commands(studio: bool) -> Vec<Command> {
    use Category::File;
    vec![
        send(
            "New drawing",
            File,
            "Create a drawing in a new tab",
            "file document tab",
            Message::New,
        )
        .alias(&["tabnew", "new", "enew"]),
        send(
            "Open…",
            File,
            "Open a document in a new tab",
            "file load",
            Message::Open,
        )
        .alias(&["e", "edit"]),
        send(
            if studio { "Save structure" } else { "Save" },
            File,
            if studio {
                "Save the working structure, display settings and input setup as .rsk3d"
            } else {
                "Save the drawing"
            },
            "file write",
            Message::Save,
        )
        .alias(&["w", "write"]),
        send(
            if studio {
                "Save structure as…"
            } else {
                super::super::files::SAVE_AS
            },
            File,
            "Save a copy under a new name",
            "file write",
            Message::SaveAs,
        )
        .alias(&["sav", "saveas"]),
        Command::new(
            "Save and close tab",
            File,
            "Save, then close the tab",
            "write quit",
            Run::SaveAndClose,
        )
        .alias(&["wq", "x"]),
        send(
            "Close tab",
            File,
            "Close the tab, asking to save changes",
            "quit",
            Message::Tabs(tabs::Action::Close(None)),
        )
        .keys(tab_keys(TabKey::Close))
        .alias(&["q", "quit", "close"]),
        Command::new(
            "Close tab without saving",
            File,
            "Close the tab and discard its changes",
            "quit discard",
            Run::DiscardAndClose,
        )
        .alias(&["q!"]),
        Command::new(
            "Close window",
            File,
            "Close every tab, asking to save changes",
            "quit all exit",
            Run::CloseWindow,
        )
        .alias(&["qa", "qall"]),
        send(
            "Next tab",
            File,
            "Switch to the next tab",
            "cycle switch",
            Message::Tabs(tabs::Action::Cycle(true)),
        )
        .keys(tab_keys(TabKey::Next))
        .alias(&["tabn", "tabnext"]),
        send(
            "Previous tab",
            File,
            "Switch to the previous tab",
            "cycle switch",
            Message::Tabs(tabs::Action::Cycle(false)),
        )
        .keys(tab_keys(TabKey::Previous))
        .alias(&["tabp", "tabprevious"]),
    ]
}

fn blank_studio() -> Command {
    send(
        "New blank Studio",
        Category::File,
        "Open an empty 3D Studio tab",
        "3d create molecule crystal",
        Message::Studio3d(studio3d::Action::OpenNewTab),
    )
}

fn studio_commands(studio: &studio3d::Studio, can_paste: bool) -> Vec<Command> {
    use Category::{Edit, File, View};
    use studio3d::{Action, InspectorPage, Tool};
    let available = |enabled, reason| {
        if enabled {
            Need::Nothing
        } else {
            Need::Blocked(reason)
        }
    };
    let atoms = available(studio.has_atoms(), "Add or import atoms first");
    let edit_block = studio.preview_edit_block();
    let mut list = document_commands(true);
    list.push(blank_studio());
    list.push(send(
        "Import structure…",
        Category::Insert,
        "Import coordinates or a trajectory into Studio",
        "xyz cif pdb",
        Message::Studio3d(Action::ImportFile),
    ));
    list.extend(studio3d::TOOL_SHORTCUTS.map(|(key, name, detail, tool)| {
        send(
            name,
            View,
            detail,
            "",
            Message::Studio3d(Action::SetTool(tool)),
        )
        .keys(key)
    }));
    list.extend([
        send(
            "Measure",
            View,
            "Pick atoms for a distance, angle or torsion",
            "geometry dihedral",
            Message::Studio3d(Action::SetTool(Tool::Measure)),
        ),
        send(
            "Fit structure",
            View,
            "Fit the structure in the viewport",
            "zoom camera",
            Message::Fit,
        )
        .need(atoms),
        send(
            "Select all",
            Edit,
            "Select all atoms",
            "everything",
            Message::SelectAll,
        )
        .need(atoms),
        send(
            "Delete",
            Edit,
            "Delete selected atoms",
            "backspace remove",
            Message::Delete,
        )
        .need(edit_block.map_or_else(
            || available(studio.has_selection(), "Select one or more atoms first"),
            Need::Blocked,
        )),
        send(
            "Undo",
            Edit,
            "Undo the last Studio edit",
            "history",
            Message::Undo,
        )
        .need(available(studio.can_undo(), "Nothing to undo"))
        .alias(&["u", "undo"]),
        send("Redo", Edit, "Redo a Studio edit", "history", Message::Redo)
            .need(available(studio.can_redo(), "Nothing to redo"))
            .alias(&["red", "redo"]),
        send(
            "Copy atoms",
            Edit,
            "Copy selected atoms or the entire structure for pasting in Studio",
            "clipboard cluster",
            Message::Copy(false),
        )
        .need(atoms),
        send(
            "Paste atoms",
            Edit,
            "Paste atoms copied from a Studio tab",
            "clipboard cluster",
            Message::Paste,
        )
        .need(if can_paste {
            edit_block
                .or_else(|| studio.paste_target_block())
                .map_or(Need::Nothing, Need::Blocked)
        } else {
            Need::Blocked("Copy atoms from a Studio tab first")
        }),
        send(
            "Copy XYZ",
            Edit,
            "Copy selected atoms or the entire structure as XYZ",
            "clipboard coordinates",
            Message::Studio3d(Action::CopySelectedXyz),
        )
        .need(atoms),
        send(
            "Export trajectory…",
            File,
            "Save the trajectory as an XYZ file",
            "frames coordinates",
            Message::Studio3d(Action::ExportTrajectory),
        )
        .need(available(
            studio.has_trajectory(),
            "Import or compute a trajectory first",
        )),
        send(
            "Send to 2D",
            File,
            "Send the working structure to a drawing",
            "update model drawing",
            Message::Studio3d(Action::SendTo2d),
        )
        .need(atoms),
        send(
            "Settings",
            View,
            "Open application preferences",
            "options",
            Message::Settings(super::super::settings_page::Action::Open(None)),
        )
        .alias(&["settings", "preferences"]),
        send(
            "Help & shortcuts",
            View,
            "Search Studio shortcuts",
            "keys keyboard",
            Message::ToggleHelp,
        )
        .keys(super::super::help::registry::studio_finder_keys()),
    ]);
    for (page, detail) in [
        (
            InspectorPage::Build,
            "Build a molecule with elements and functional groups",
        ),
        (
            InspectorPage::Cell,
            "Edit the crystal lattice and periodic cell",
        ),
        (
            InspectorPage::Compute,
            "Open calculations and trajectory frames",
        ),
        (
            InspectorPage::Analyze,
            "Inspect measurements, overlays and trajectories",
        ),
        (InspectorPage::Input, "Prepare calculation input files"),
    ] {
        list.push(send(
            page.label(),
            View,
            detail,
            "",
            Message::Studio3d(Action::SelectPage(page)),
        ));
    }
    list
}

fn files() -> Vec<Command> {
    use Category::File;
    let (command, alt, shift) = (Modifiers::COMMAND, Modifiers::ALT, Modifiers::SHIFT);
    let mut list = vec![send(
        import::SVG_IMPORT,
        File,
        "Import SVG artwork as editable shapes",
        "svg svgz vector equipment paths curves",
        Message::Imports(import::Action::ChooseSvg),
    )];
    list.extend(document_commands(false));
    list.extend([
        send(
            "Import structure or name",
            File,
            "Insert SMILES, MOL, InChI or a chemical name",
            "smiles inchi mol paste text",
            Message::Inspector(InspectorTab::Import),
        )
        .keys(keys(command, "I")),
        send(
            "Import into this tab…",
            File,
            "Insert .rsk, CDX/CDXML, MOL/RXN, SMILES or picture files",
            "file files rsk drawing merge combine mixed mol sdf rxn cdxml cdx cds smiles smi picture image png",
            Message::Imports(import::Action::Choose),
        ),
        send(
            "Export panel",
            File,
            "Open Export",
            "save as format",
            Message::Inspector(InspectorTab::Export),
        )
        .keys(keys(command | shift, "E")),
        send(
            "Export input for Gaussian / ORCA / GAMESS…",
            File,
            "Write a calculation input from the 3D model",
            "quantum chemistry gjf com inp xyz dft orca gamess gaussian",
            Message::QcExport(qc_export::Action::Open),
        ),
        send(
            "Print…",
            File,
            "Print the drawing",
            "paper",
            Message::Printing(printing::Action::Start(reshiki::printing::Scope::Document)),
        ),
        send(
            "Page setup…",
            File,
            "Set the page size and orientation",
            "paper layout a4 letter",
            Message::Pages(pages::Action::Open),
        ),
        send(
            "Copy",
            File,
            "Copy the selection",
            "clipboard",
            Message::Copy(false),
        ),
        send(
            "Cut",
            File,
            "Copy and remove the selection",
            "clipboard",
            Message::Copy(true),
        )
        .need(Need::Selection),
        send(
            "Paste",
            File,
            "Paste from the clipboard",
            "clipboard insert",
            Message::Paste,
        ),
        send(
            "Paste picture",
            File,
            "Paste the clipboard's picture",
            "image clipboard",
            Message::PastePicture,
        ),
        send(
            "Copy as image",
            File,
            "Copy as a picture",
            "png picture clipboard",
            Message::CopyImage,
        ),
        send(
            "Copy CDXML",
            File,
            "Copy as ChemDraw CDXML",
            "chemdraw clipboard",
            Message::CopyAs(reshiki::clipboard::CopyFormat::Cdxml),
        )
        .keys(keys(command, "D")),
        send(
            "Copy SMILES",
            File,
            "Copy as SMILES",
            "chemical text clipboard",
            Message::CopyChemicalText,
        )
        .keys(keys(command | alt, "C")),
        send(
            "Copy MOL",
            File,
            "Copy as MOL text",
            "molfile clipboard",
            Message::CopyAs(reshiki::clipboard::CopyFormat::Mol),
        )
        .keys(keys(command | alt, "O")),
    ]);
    #[cfg(feature = "desktop-lite")]
    {
        use super::super::files::feedback;
        list.push(send(
            feedback::full::OPEN,
            File,
            "Open this saved .rsk file in the full app, for calculations and 3D",
            "handoff desktop edition xtb orbitals calculate switch",
            Message::FileFeedback(feedback::Action::OpenInFull),
        ));
    }
    for format in reshiki::clipboard::CopyFormat::ALL {
        list.push(send(
            format!("Copy as {}", format.label()),
            File,
            "Copy in this format",
            "clipboard",
            Message::CopyAs(format),
        ));
    }
    for format in inspector::FigureFormat::ALL {
        list.push(send(
            format!("Export {format}"),
            File,
            "Save the drawing as a figure",
            "file figure image",
            Message::Export(format.code()),
        ));
    }
    for format in inspector::ChemicalFormat::ALL {
        list.push(send(
            format!("Export {format}"),
            File,
            "Save the drawing's structures",
            "file chemical",
            Message::Export(format.code()),
        ));
    }
    list
}

fn view(app: &App) -> Vec<Command> {
    use super::super::atom_labels::{Action as Labels, Scope};
    use Category::View;
    let mut list = vec![
        send(
            if app.appearance.drawing_focus {
                "Show all tools"
            } else {
                "Use 2D drawing mode"
            },
            View,
            "Switch between 2D drawing mode and the full workspace",
            "focus light simple drawing predict",
            Message::Settings(super::super::settings_page::Action::DrawingFocus(
                !app.appearance.drawing_focus,
            )),
        ),
        send(
            "Toggle IUPAC style notes",
            View,
            "Include optional stereochemical style advice in Check drawing",
            "stereo lint drawing check iupac wedges hashes",
            Message::Stereo(super::super::stereo::Action::IupacStyleNotes(
                !app.appearance.iupac_style_notes,
            )),
        ),
        send(
            "Fit drawing",
            View,
            "Zoom so the whole drawing fits",
            "zoom show all",
            Message::Fit,
        ),
        send(
            "Zoom in",
            View,
            "Magnify the view",
            "magnify bigger",
            Message::Zoom(1.25),
        ),
        send(
            "Zoom out",
            View,
            "Shrink the view",
            "smaller",
            Message::Zoom(0.8),
        ),
        send(
            "Actual size",
            View,
            "Zoom to 100%",
            "zoom 100",
            Message::Zoom(1. / app.tab.camera.zoom),
        ),
        send(
            "Toggle grid",
            View,
            "Show or hide the grid",
            "view",
            Message::View(view_settings::Action::Grid),
        ),
        send(
            "Toggle smart guides",
            View,
            "Snap to other objects' edges and centers",
            "snap align",
            Message::View(view_settings::Action::SmartGuides(
                !app.appearance.smart_guides,
            )),
        ),
        send(
            "Toggle 2-decimal molecular weight",
            View,
            "Switch molecular weight between 2 and 3 decimal places",
            "MW mass precision rounding display",
            Message::View(view_settings::Action::TwoDecimalWeight(
                !app.appearance.two_decimal_weight,
            )),
        ),
        send(
            "Toggle rulers",
            View,
            "Show or hide the rulers",
            "guides measure",
            Message::Shortcut(shortcuts::Action::Rulers),
        )
        .keys(keys(Modifiers::COMMAND, ";")),
        send(
            "Toggle crosshair",
            View,
            "Show or hide the crosshair",
            "guides cursor",
            Message::Shortcut(shortcuts::Action::Crosshair),
        )
        .keys(keys(Modifiers::COMMAND | Modifiers::ALT, "X")),
        send(
            "Toggle fixed bond length",
            View,
            "Constrain new bonds to the drawing length",
            "constraint snap geometry",
            Message::Shortcut(shortcuts::Action::FixedLength),
        )
        .keys(keys(Modifiers::COMMAND, "L")),
        send(
            "Toggle fixed angles",
            View,
            "Constrain new bonds to fixed angles",
            "constraint snap geometry",
            Message::Shortcut(shortcuts::Action::FixedAngles),
        )
        .keys(keys(Modifiers::COMMAND, "E")),
        send(
            "View options",
            View,
            "Show or hide the view options bar",
            "settings",
            Message::View(view_settings::Action::Toggle),
        ),
        send(
            "Show/hide side panel",
            View,
            "Show or hide the side panel",
            "panel sidebar",
            Message::ToggleInspector,
        ),
        send(
            "Keyboard drawing",
            View,
            "Turn keyboard drawing on or off",
            "hotspot accessibility",
            Message::KeyboardDrawing(keyboard_drawing::Action::Toggle),
        ),
        Command::new(
            if app.tab.doc.atom_labels.stereo {
                "Hide stereodescriptors"
            } else {
                "Show stereodescriptors"
            },
            View,
            "Show or hide R/S, r/s, E/Z, M/P and seqCis/seqTrans labels throughout the drawing",
            "CIP pseudoasymmetric r/s stereodescriptor R/S E/Z M/P Ra/Sa seqCis seqTrans chirality descriptor",
            Run::Send(vec![
                Message::Labels(Labels::Scope(Scope::Drawing)),
                Message::Labels(Labels::Stereo(!app.tab.doc.atom_labels.stereo)),
                Message::Labels(Labels::Scope(app.tab.labels.scope)),
            ]),
        ),
        Command::new(
            if app.tab.doc.atom_labels.stereo_groups {
                "Hide stereo groups"
            } else {
                "Show stereo groups"
            },
            View,
            "Show or hide the abs, and1 and or1 labels of enhanced stereo groups throughout the drawing",
            "enhanced stereochemistry racemic relative rac rel ABS AND OR and1 or1 stereo group",
            Run::Send(vec![
                Message::Labels(Labels::Scope(Scope::Drawing)),
                Message::Labels(Labels::StereoGroups(!app.tab.doc.atom_labels.stereo_groups)),
                Message::Labels(Labels::Scope(app.tab.labels.scope)),
            ]),
        ),
        send(
            if app.tab.doc.atom_labels.dl_descriptors {
                "Hide D/L for amino acids and sugars"
            } else {
                "Show D/L for amino acids and sugars"
            },
            View,
            "Add D/L names to visible amino acid and sugar stereodescriptors throughout the drawing",
            "D/L amino acid sugar carbohydrate Fischer Haworth chirality descriptor",
            Message::Labels(Labels::DlDescriptors(
                !app.tab.doc.atom_labels.dl_descriptors,
            )),
        ),
        send(
            if app.tab.doc.atom_labels.steroid_alpha_beta {
                "Hide steroid α/β"
            } else {
                "Show steroid α/β"
            },
            View,
            "Use steroid locants and α/β for gonane ring stereocenters; other centers keep R/S",
            "steroid alpha beta gonane 3β 5α",
            Message::Labels(Labels::SteroidAlphaBeta(
                !app.tab.doc.atom_labels.steroid_alpha_beta,
            )),
        ),
        send(
            "Help & shortcuts",
            View,
            "Search every shortcut",
            "help keyboard reference",
            Message::ToggleHelp,
        )
        .keys(super::super::help::registry::finder_keys()),
        send(
            "Settings",
            View,
            if LITE {
                "App-wide preferences: appearance, drawing, copy and export backgrounds, names"
            } else {
                "App-wide preferences: appearance, drawing, copy and export backgrounds, names, updates"
            },
            "preferences options background transparent export copy picture editable",
            Message::Settings(super::super::settings_page::Action::Open(None)),
        )
        .alias(&["settings", "preferences"]),
        send(
            "Shortcut examples",
            View,
            "Open labeled shortcut examples in a new tab",
            "help tutorial",
            Message::OpenShortcutExamples,
        ),
        send(
            "Reset bond drawing",
            View,
            "Restore the default bond length and angles",
            "default length",
            Message::ResetBondDrawing,
        ),
    ];
    // The scan examples open at a review that needs the xTB build.
    if super::super::xtb::available() {
        list.extend([
            send(
                "[2+2] orbital symmetry example",
                View,
                "Open two ethylenes mapped to cyclobutane, ready to follow the orbitals along the path",
                "Woodward-Hoffmann cycloaddition ethylene dimerization correlation diagram orbitals along the path scan teaching",
                Message::OpenScanExample(super::super::shortcut_examples::ScanExample::Cycloaddition),
            ),
            send(
                "[4+2] orbital symmetry example",
                View,
                "Open butadiene and ethylene mapped to cyclohexene, ready to follow the orbitals along the path",
                "Woodward-Hoffmann Diels-Alder cycloaddition correlation diagram orbitals along the path scan teaching",
                Message::OpenScanExample(super::super::shortcut_examples::ScanExample::DielsAlder),
            ),
        ]);
    }
    for (tab, name) in [
        (InspectorTab::Properties, "Properties panel"),
        (InspectorTab::Predict, "Predict panel"),
        (InspectorTab::Names, "Chemical names panel"),
        (InspectorTab::Import, "Import panel"),
        (InspectorTab::Export, "Export panel"),
        (InspectorTab::Templates, "Templates panel"),
        (InspectorTab::Abbreviations, "Abbreviations panel"),
        (InspectorTab::Labels, "Atom labels panel"),
        (InspectorTab::Reactions, "Reactions panel"),
        (InspectorTab::Pages, "Pages panel"),
        (InspectorTab::DrawingStyle, "Drawing style panel"),
        (InspectorTab::ThemeGenerator, "Theme generator panel"),
        (InspectorTab::Assistant, "Assistant panel"),
    ] {
        if tab == InspectorTab::Export {
            continue; // "Export panel" above carries its shortcut.
        }
        list.push(send(
            name,
            View,
            "Open this inspector panel",
            "inspector sidebar tab",
            Message::Inspector(tab),
        ));
    }
    for mode in crate::appearance::Mode::ALL {
        list.push(send(
            format!("Appearance: {mode}"),
            View,
            "Light or dark interface",
            "theme dark mode light mode",
            Message::Appearance(mode),
        ));
    }
    for theme in reshiki::canvas_theme::CanvasTheme::ALL {
        list.push(send(
            format!("Canvas: {theme:?}"),
            View,
            "Paper color of the drawing",
            "theme background paper",
            Message::CanvasTheme(theme),
        ));
    }
    for theme in reshiki::canvas_theme::ColorTheme::ALL {
        list.push(send(
            format!("Color theme: {theme}"),
            View,
            "Atom colors",
            "palette element colors",
            Message::ColorTheme(theme),
        ));
    }
    for choice in app.style_choices() {
        use super::super::document_styles::Choice;
        let (name, detail, synonyms) = match &choice {
            Choice::Journal(preset) => (
                preset.to_string(),
                "Apply a journal drawing style",
                "journal acs style publication",
            ),
            choice => (
                choice.to_string(),
                "Apply one of your saved drawing styles",
                "my custom preset style",
            ),
        };
        list.push(send(
            format!("Drawing style: {name}"),
            View,
            detail,
            synonyms,
            Message::QuickDrawingStyle(choice),
        ));
    }
    list
}

fn tools() -> Vec<Command> {
    use Category::Tool as T;
    let tool = |name: &str, synonyms: &str, tool| {
        send(
            name,
            T,
            "Choose this drawing tool",
            synonyms,
            Message::Tool(tool),
        )
    };
    let mut list = vec![
        tool("Select tool", "pointer arrow pick", Tool::Select).keys("v"),
        tool("Lasso tool", "freehand select", Tool::Lasso).keys("l"),
        tool("Tilt tool", "3d rotate perspective", Tool::Tilt),
        send(
            "MS Scissors",
            T,
            "Drag across bonds to preview exact radical masses and isotope patterns",
            "fragment scissors cut homolysis radical cleavage",
            Message::Tool(Tool::MsScissors),
        ),
        tool(
            "Straight chain tool",
            "alkyl zigzag carbon chain",
            Tool::Chain(ChainMode::Straight),
        )
        .keys(keys(Modifiers::SHIFT, "X")),
        tool(
            "Snaking chain tool",
            "alkyl carbon chain",
            Tool::Chain(ChainMode::Snaking),
        ),
        tool("Atom tool", "element", Tool::Atom),
        tool("Ring tool", "cycle polygon", Tool::Ring).keys("r"),
        tool(
            "Benzene tool",
            "ring preset phenyl aromatic arene",
            Tool::RingPreset(RingPreset::Benzene),
        )
        .keys("j"),
        tool(
            "Cyclopentadiene tool",
            "ring preset cp diene cyclopentadienyl",
            Tool::RingPreset(RingPreset::Cyclopentadiene),
        )
        .keys(keys(Modifiers::SHIFT, "J")),
        tool("Text tool", "caption annotation label write", Tool::Text).keys("t"),
        tool("Eraser", "erase delete rubber", Tool::Erase),
        tool(
            "TLC plate tool",
            "thin layer chromatography lane spot Rf",
            Tool::Graphic(GraphicKind::TlcPlate),
        ),
        tool("Edit points", "path arrow nodes bezier", Tool::EditPoints),
    ];
    for (preset, synonyms) in [
        (
            RingPreset::ChairUp,
            "ring preset cyclohexane chair up conformation",
        ),
        (
            RingPreset::ChairDown,
            "ring preset cyclohexane chair down conformation",
        ),
        (
            RingPreset::HaworthFive,
            "ring preset furanose sugar haworth five",
        ),
        (
            RingPreset::HaworthSix,
            "ring preset pyranose sugar haworth six glucose",
        ),
    ] {
        list.push(tool(
            &format!("{preset} tool"),
            synonyms,
            Tool::RingPreset(preset),
        ));
    }
    for option in palettes::arrow_options() {
        list.push(send(
            option.command_name(),
            T,
            "Draw arrows with this preset.",
            "arrow reaction scheme mechanism electron flow",
            Message::Palette(option.action()),
        ));
    }
    for family in [
        palettes::Family::Rectangles,
        palettes::Family::Ellipses,
        palettes::Family::Brackets,
    ] {
        for (label, option) in palettes::graphic_options(family) {
            list.push(send(
                label,
                T,
                "Choose this shape tool",
                "graphic shape draw",
                Message::Palette(palettes::Action::Graphic(option)),
            ));
        }
    }
    for kind in reshiki::scientific::SymbolKind::ALL {
        // Condition icons are chosen in the Icons tool.
        if kind.is_condition() {
            list.push(send(
                kind.to_string(),
                T,
                "Choose this condition icon in the Icons tool, then click to place it",
                &format!(
                    "icon reaction condition {}",
                    crate::app::icon_browser::condition_words(*kind)
                ),
                Message::Icons(crate::app::icon_browser::Action::Arm(
                    crate::app::icon_browser::Choice::Condition(*kind),
                )),
            ));
            continue;
        }
        let synonyms = match kind {
            reshiki::scientific::SymbolKind::PartialPositive
            | reshiki::scientific::SymbolKind::PartialNegative => {
                "symbol graphic partial charge delta δ"
            }
            _ => "symbol graphic",
        };
        list.push(tool(
            &GraphicKind::Symbol(*kind).to_string(),
            synonyms,
            Tool::Graphic(GraphicKind::Symbol(*kind)),
        ));
    }
    for kind in reshiki::scientific::OrbitalKind::ALL {
        list.push(tool(
            &GraphicKind::Orbital(*kind).to_string(),
            "orbital graphic",
            Tool::Graphic(GraphicKind::Orbital(*kind)),
        ));
    }
    list
}

/// What a command word with a value does.
#[derive(Clone, Copy)]
enum Word {
    Rotate(f32),
    Tilt(Field, f32),
    Scale,
    Zoom,
    Charge,
    FontSize,
    BondLength,
    Ring,
    Chain,
    Element,
}

/// Command words, in the order that settles a shared prefix ("ch" is charge
/// when its value fits). Tilt signs follow the fixed Tilt up/down/left/right
/// rows.
const WORDS: &[(&[&str], Word)] = &[
    (&["rotate"], Word::Rotate(1.)),
    (&["rotate", "cw"], Word::Rotate(1.)),
    (&["rotate", "ccw"], Word::Rotate(-1.)),
    (&["rotate", "clockwise"], Word::Rotate(1.)),
    (&["rotate", "counterclockwise"], Word::Rotate(-1.)),
    (&["tilt", "up"], Word::Tilt(Field::TiltX, -1.)),
    (&["tilt", "down"], Word::Tilt(Field::TiltX, 1.)),
    (&["tilt", "left"], Word::Tilt(Field::TiltY, 1.)),
    (&["tilt", "right"], Word::Tilt(Field::TiltY, -1.)),
    (&["tilt", "x"], Word::Tilt(Field::TiltX, 1.)),
    (&["tilt", "y"], Word::Tilt(Field::TiltY, 1.)),
    (&["scale"], Word::Scale),
    (&["zoom"], Word::Zoom),
    (&["charge"], Word::Charge),
    (&["chain"], Word::Chain),
    (&["font", "size"], Word::FontSize),
    (&["font"], Word::FontSize),
    (&["bond", "length"], Word::BondLength),
    (&["ring"], Word::Ring),
    (&["element"], Word::Element),
];

/// Whether the typed words start the command's words, the first with at
/// least two letters: "rot", "bond len", "tilt x".
fn starts(typed: &[&str], words: &[&str]) -> bool {
    typed.len() == words.len()
        && typed.first().is_some_and(|w| w.len() >= 2)
        && typed.iter().zip(words).all(|(t, w)| w.starts_with(t))
}

/// Commands that take a value typed after their word or its prefix:
/// "rot 37", "rotate ccw 30", "tilt up 20", "scale 150", "zo 150",
/// "ch -1", "el Pd", "font 12", "bond len 14", "ri 7", "chain 5".
pub(crate) fn parameterised(app: &App, query: &str) -> Option<Command> {
    // A github.com link: one row that opens what it names.
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    if !app.active_is_studio3d()
        && let Some((name, detail, action)) = app.github_link_row(query)
    {
        return Some(Command::new(
            name,
            Category::File,
            detail,
            "",
            Run::Send(vec![Message::GitHub(action)]),
        ));
    }
    if let Some((word, name)) = query.trim().split_once(char::is_whitespace)
        && matches!(word, "w" | "sav" | "saveas" | "e" | "edit")
    {
        let name = name.trim();
        if !name.is_empty() {
            let name = if app.active_is_studio3d() {
                if matches!(word, "e" | "edit") {
                    return None;
                }
                studio3d::native_studio_name(name)
            } else {
                super::super::files::native_drawing_name(name)
            };
            let (title, detail, run) = match word {
                "w" | "sav" | "saveas" => (
                    format!("Save as {name}…"),
                    format!("Choose where to save {name}"),
                    Run::SaveAs(name),
                ),
                _ => (
                    format!("Open {name}"),
                    format!("Open {name} next to the current drawing"),
                    Run::OpenNamed(name),
                ),
            };
            return Some(Command::new(title, Category::File, detail, "", run));
        }
    }
    if app.active_is_studio3d() {
        return None;
    }
    let query = query.trim().to_lowercase();
    let (typed, value) = query.rsplit_once(char::is_whitespace)?;
    let typed: Vec<&str> = typed.split_whitespace().collect();
    let number = value.parse::<f32>().ok().filter(|n| n.is_finite());
    WORDS
        .iter()
        .filter(|(words, _)| starts(&typed, words))
        .find_map(|(_, word)| command_with(app, *word, number, value))
}

fn command_with(app: &App, word: Word, number: Option<f32>, value: &str) -> Option<Command> {
    let command = match (word, number) {
        // Through the Rotation field, so full turns keep Undo and Redo.
        (Word::Rotate(sign), Some(n)) => {
            let degrees = sign * n;
            let way = if degrees < 0. {
                "counterclockwise"
            } else {
                "clockwise"
            };
            Command::new(
                format!("Rotate selection {}° {way}", degrees.abs()),
                Category::Edit,
                "Rotate the selection clockwise; negative turns counterclockwise",
                "",
                Run::Send(vec![
                    Message::NumericTransform(numeric_transforms::Action::Input(
                        Field::Rotation,
                        (degrees % 360.).to_string(),
                    )),
                    Message::NumericTransform(numeric_transforms::Action::Apply(Field::Rotation)),
                ]),
            )
            .need(Need::Selection)
        }
        // As the Tilt X and Y fields and the fixed tilt rows: molecules shown
        // as 3D models turn their model.
        (Word::Tilt(field, sign), Some(n)) => {
            let degrees = sign * n;
            let (way, transform) = match field {
                Field::TiltX if degrees < 0. => ("up", Transform::TiltX(degrees)),
                Field::TiltX => ("down", Transform::TiltX(degrees)),
                _ if degrees < 0. => ("right", Transform::TiltY(degrees)),
                _ => ("left", Transform::TiltY(degrees)),
            };
            send(
                format!("Tilt selection {way} {}°", degrees.abs()),
                Category::Edit,
                "Tilt the selection in 3D",
                "",
                Message::Transform(transform),
            )
            .need(Need::Selection)
        }
        // Through the Scale field, so its limits and 3D-model rule apply.
        (Word::Scale, Some(n)) if n > 0. => Command::new(
            format!("Scale selection to {n}%"),
            Category::Edit,
            "Scale the selection uniformly, relative to its size",
            "",
            Run::Send(vec![
                Message::NumericTransform(numeric_transforms::Action::Input(
                    Field::Scale,
                    n.to_string(),
                )),
                Message::NumericTransform(numeric_transforms::Action::Apply(Field::Scale)),
            ]),
        )
        .need(Need::Resizable),
        (Word::Zoom, Some(n)) if n > 0. => send(
            format!("Zoom to {n}%"),
            Category::View,
            "Set the zoom",
            "",
            Message::Zoom(n / 100. / app.tab.camera.zoom),
        ),
        (Word::Charge, Some(n)) if n.fract() == 0. && n.abs() <= 8. => Command::new(
            format!("Set charge to {n:+}"),
            Category::Atom,
            "Set the atom's formal charge",
            "",
            Run::SetCharge(n as i32),
        )
        .need(Need::OneAtom),
        (Word::FontSize, Some(n)) => Command::new(
            format!("Font size {n} pt"),
            Category::Edit,
            "Set the selected text's size",
            "",
            Run::Send(vec![
                Message::FontSize(value.into()),
                Message::ApplyFontSize,
            ]),
        )
        .need(if (4. ..=144.).contains(&n) {
            Need::Nothing
        } else {
            Need::Blocked("Enter a font size from 4 to 144 pt")
        }),
        (Word::BondLength, Some(n)) if n > 0. => send(
            format!("New bond length {n} pt"),
            Category::View,
            "For bonds you draw next; use scale to resize the drawing",
            "",
            Message::DrawingLength(value.into()),
        ),
        (Word::Ring, Some(n)) => Command::new(
            format!("Insert {n}-membered ring"),
            Category::Insert,
            "Attach to the selected or pointed atom or bond, or add at the center",
            "",
            Run::Ring(Ring::Size(n as u8, false)),
        )
        .need(if (3. ..=8.).contains(&n) && n.fract() == 0. {
            Need::Nothing
        } else {
            Need::Blocked("Rings have 3 to 8 atoms")
        }),
        (Word::Chain, Some(n)) => {
            static LIMIT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                format!("Chains have 1 to {} atoms", reshiki::chains::MAX_ATOMS)
            });
            Command::new(
                format!("Chain tool with {n} atoms"),
                Category::Tool,
                "Draw chains of this length",
                "",
                Run::Send(vec![
                    Message::ChainAtoms(n.to_string()),
                    Message::Tool(Tool::Chain(ChainMode::Straight)),
                ]),
            )
            .need(
                if n >= 1. && n.fract() == 0. && n <= reshiki::chains::MAX_ATOMS as f32 {
                    Need::Nothing
                } else {
                    Need::Blocked(&LIMIT)
                },
            )
        }
        (Word::Element, None) => {
            let symbol = reshiki::editing::ELEMENTS
                .iter()
                .find(|s| s.eq_ignore_ascii_case(value))?;
            Command::new(
                format!("Element {symbol}"),
                Category::Insert,
                "Change the selected or pointed atom, or choose the atom tool",
                "",
                Run::Element(symbol),
            )
        }
        _ => return None,
    };
    Some(command)
}
