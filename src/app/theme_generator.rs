//! A draft-only theme workbench: every theme color is picked from its preview and
//! edited in one color editor; four controls can generate a palette to start from.
use super::{
    App, InspectorTab, Message, color_editor,
    icons::{Glyph, Icon},
    palettes::PERIODIC_TABLE,
};
use crate::canvas::{DrawingThumbnail, layered::canvas};
use iced::widget::{
    Space, button, column, container, mouse_area, responsive, row, scrollable, slider, stack, text,
    tooltip,
};
use iced::{Alignment, Border, Color, Element, Length, Task};
use reshiki::{
    canvas_theme::{CanvasTheme, ColorTheme},
    color_contrast,
    document::{Document, Point},
    palette::{Color as Paint, Hue, Hues, Palette, Row},
    theme_files::{self, ThemeFile},
    theme_generator::{Recipe, Reference, Tone},
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preview {
    Labels,
    Colors,
    Tiles,
    Rings,
}
impl std::fmt::Display for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Labels => "Element labels",
            Self::Colors => "Color tiles",
            Self::Tiles => "Interface tiles",
            Self::Rings => "On ring fills",
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReferenceChoice {
    Jmol,
    Theme { id: String, name: String },
}
impl std::fmt::Display for ReferenceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Jmol => "Jmol",
            Self::Theme { name, .. } => name,
        })
    }
}
impl From<&Reference> for ReferenceChoice {
    fn from(reference: &Reference) -> Self {
        Self::Theme {
            id: reference.id.clone(),
            name: reference.name.clone(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    New,
    Builtin(ColorTheme),
    Saved { id: String, name: String },
    Draft,
}
impl std::fmt::Display for Selection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::New => f.write_str("New theme…"),
            Self::Builtin(theme) => theme.fmt(f),
            Self::Saved { name, .. } => f.write_str(name),
            Self::Draft => f.write_str("Unsaved theme"),
        }
    }
}
/// Recipe for a theme without one: Pastel keeps its settings, VESTA its own
/// reference; everything else starts from Presentation over Jmol.
fn default_recipe(base: ColorTheme) -> Recipe {
    match base {
        ColorTheme::Pastel => Recipe::PASTEL,
        ColorTheme::Vesta => Recipe {
            reference: Some(Reference::vesta()),
            ..Recipe::PRESENTATION
        },
        _ => Recipe::PRESENTATION,
    }
}
/// Use a recipe's snapshot in place of a listed reference with its ID, keeping
/// the list order (VESTA stays next to Jmol); otherwise add it at the end.
fn keep_reference(references: &mut Vec<Reference>, reference: &Reference) {
    match references.iter_mut().find(|r| r.id == reference.id) {
        Some(listed) => *listed = reference.clone(),
        None => references.push(reference.clone()),
    }
}
pub(super) fn fresh_id() -> String {
    format!(
        "generated-{:x}",
        iced::time::SystemTime::now()
            .duration_since(iced::time::SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
/// The color an edit changes. Every one is edited for both canvases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An element's label on the canvas.
    Element(String),
    /// An element's tile in the periodic table and atom palettes.
    Tile(String),
    Swatch(Hue, Row),
    /// The positive (0) or negative (1) lobe of 3D orbitals.
    Phase(usize),
}
impl Target {
    fn all() -> impl Iterator<Item = Self> {
        let elements = reshiki::editing::ELEMENTS
            .iter()
            .flat_map(|&e| [Self::Element(e.into()), Self::Tile(e.into())]);
        let swatches = Hue::ALL
            .into_iter()
            .flat_map(|hue| [Row::Strong, Row::Tint].map(|row| Self::Swatch(hue, row)));
        elements.chain(swatches).chain([0, 1].map(Self::Phase))
    }
    fn element(&self) -> Option<&str> {
        match self {
            Self::Element(symbol) | Self::Tile(symbol) => Some(symbol),
            _ => None,
        }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Phase(phase) => *phase < 2,
            _ => self
                .element()
                .is_none_or(|e| reshiki::editing::ELEMENTS.contains(&e)),
        }
    }
    fn name(&self) -> String {
        match self {
            Self::Element(symbol) | Self::Tile(symbol) => element_name(symbol).into(),
            Self::Swatch(hue, row) => format!("{} · {}", hue.name(), row.name()),
            Self::Phase(0) => "Positive orbital phase".into(),
            Self::Phase(_) => "Negative orbital phase".into(),
        }
    }
    fn role(&self) -> &'static str {
        match self {
            Self::Element(_) => "Element label",
            Self::Tile(_) => "Periodic tile",
            Self::Swatch(_, Row::Strong) => "Bonds, text and strokes",
            Self::Swatch(_, Row::Tint) => "Ring fills and highlights",
            Self::Phase(_) => "3D molecular orbitals",
        }
    }
    /// The authored color, before a label is adjusted for contrast.
    fn seed(&self, theme: &ThemeFile, mode: CanvasTheme) -> [u8; 3] {
        match self {
            Self::Element(symbol) => theme.palette(mode).elements.get(symbol).map_or_else(
                || theme.base.element_color(symbol, mode),
                theme_files::ColorValue::rgb,
            ),
            Self::Tile(symbol) => theme
                .element_swatch(symbol, mode)
                .unwrap_or_else(|| mode.background()),
            Self::Swatch(hue, row) => theme.swatches(mode).swatch(*hue, *row),
            Self::Phase(phase) => {
                let [positive, negative] = theme.orbital_phases(mode);
                if *phase == 0 { positive } else { negative }
            }
        }
    }
    /// The theme's lightness for this kind of color, which a locked L keeps.
    /// Tile seeds are toned like labels; the interface derives its tiles from them.
    fn lightness(&self, theme: &ThemeFile, mode: CanvasTheme) -> f64 {
        let row = match self {
            Self::Swatch(_, row) => *row,
            Self::Element(_) | Self::Tile(_) | Self::Phase(_) => Row::Strong,
        };
        theme.tones(mode).lightness(row)
    }
    fn write(&self, theme: &mut ThemeFile, mode: CanvasTheme, rgb: [u8; 3]) {
        let value = theme_files::ColorValue::Rgb(rgb);
        match self {
            Self::Element(symbol) => {
                theme
                    .palette_mut(mode)
                    .elements
                    .insert(symbol.clone(), value);
            }
            Self::Tile(symbol) => {
                theme
                    .palette_mut(mode)
                    .tile_seeds
                    .insert(symbol.clone(), value);
            }
            Self::Swatch(hue, row) => theme.set_swatch(mode, *hue, *row, Some(rgb)),
            Self::Phase(phase) => {
                let mut phases = theme.orbital_phases(mode);
                if let Some(color) = phases.get_mut(*phase) {
                    *color = rgb;
                }
                theme.palette_mut(mode).orbital_phases =
                    Some(phases.map(theme_files::ColorValue::Rgb));
            }
        }
    }
    /// Return to the color the base has, removing the override where the file
    /// format can leave it out.
    fn clear(&self, theme: &mut ThemeFile, base: &ThemeFile, mode: CanvasTheme) {
        match self {
            Self::Swatch(hue, row) => theme.set_swatch(mode, *hue, *row, None),
            Self::Tile(symbol) if base.element_swatch(symbol, mode).is_none() => {
                theme.palette_mut(mode).tile_seeds.remove(symbol);
            }
            _ => self.write(theme, mode, self.seed(base, mode)),
        }
        if matches!(self, Self::Phase(_)) && theme.orbital_phases(mode) == base.orbital_phases(mode)
        {
            theme.palette_mut(mode).orbital_phases = None;
        }
    }
    /// Copy the stored color, or its absence, exactly as another version of the
    /// theme has it. Both orbital phases are stored, and so copied, together.
    fn copy(&self, from: &ThemeFile, to: &mut ThemeFile, mode: CanvasTheme) {
        fn entry<K: Ord + Clone, V: Clone>(
            from: &std::collections::BTreeMap<K, V>,
            to: &mut std::collections::BTreeMap<K, V>,
            key: &K,
        ) {
            if let Some(value) = from.get(key) {
                to.insert(key.clone(), value.clone());
            } else {
                to.remove(key);
            }
        }
        let (from, to) = (from.palette(mode), to.palette_mut(mode));
        match self {
            Self::Element(symbol) => entry(&from.elements, &mut to.elements, symbol),
            Self::Tile(symbol) => entry(&from.tile_seeds, &mut to.tile_seeds, symbol),
            Self::Swatch(hue, Row::Strong) => entry(&from.strong, &mut to.strong, hue),
            Self::Swatch(hue, Row::Tint) => entry(&from.tint, &mut to.tint, hue),
            Self::Phase(_) => to.orbital_phases.clone_from(&from.orbital_phases),
        }
    }
    /// Whether the theme's color differs from the base's.
    fn changed(&self, theme: &ThemeFile, base: &ThemeFile, mode: CanvasTheme) -> bool {
        match self {
            Self::Swatch(hue, row) => theme.swatch_override(mode, *hue, *row).is_some(),
            Self::Tile(symbol) => {
                theme.element_swatch(symbol, mode) != base.element_swatch(symbol, mode)
            }
            _ => self.seed(theme, mode) != self.seed(base, mode),
        }
    }
    /// The dark color that follows a light one: its hue and chroma at the theme's
    /// dark lightness. A Tint must also stay readable under white ink, or the
    /// theme could not be saved.
    fn dark_match(&self, theme: &ThemeFile, light: [u8; 3]) -> [u8; 3] {
        let dark = color_contrast::Oklch {
            l: self.lightness(theme, CanvasTheme::Dark),
            ..color_contrast::Oklch::from_rgb(light)
        }
        .to_rgb();
        if matches!(self, Self::Swatch(_, Row::Tint)) {
            let ink = CanvasTheme::Dark.color([0; 3]);
            color_contrast::ensure_contrast(dark, &[ink], color_contrast::TEXT_TARGET)
                .unwrap_or(dark)
        } else {
            dark
        }
    }
}
/// English element names in atomic order, for the heading and the search.
fn element_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        reshiki::editing::ELEMENTS
            .iter()
            .map(|e| reshiki::naming::element_name(e).unwrap_or_else(|| (*e).into()))
            .collect()
    })
}
fn atomic_number(symbol: &str) -> usize {
    reshiki::editing::ELEMENTS
        .iter()
        .position(|e| *e == symbol)
        .map_or(0, |i| i + 1)
}
fn element_name(symbol: &str) -> &str {
    atomic_number(symbol)
        .checked_sub(1)
        .and_then(|i| element_names().get(i))
        .map_or(symbol, String::as_str)
}
/// Whether an element's symbol, name or atomic number starts with, or is, the query.
fn matches_element(symbol: &str, query: &str) -> bool {
    symbol.to_lowercase().starts_with(query)
        || atomic_number(symbol).to_string() == query
        || element_name(symbol).to_lowercase().starts_with(query)
}
/// The element a query means: its exact symbol, or the first match.
fn find_element(query: &str) -> Option<&'static str> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    let elements = reshiki::editing::ELEMENTS;
    elements
        .iter()
        .find(|e| e.to_lowercase() == query)
        .or_else(|| elements.iter().find(|e| matches_element(e, &query)))
        .copied()
}
/// The theme with other hues. A changed hue regenerates its Strong and Tint.
pub(super) fn with_hues(theme: ThemeFile, hues: Hues) -> ThemeFile {
    let mut doc = Document {
        custom_theme: Some(Box::new(theme.clone())),
        ..Default::default()
    };
    reshiki::palette::set_hues(&mut doc, hues);
    doc.custom_theme.map_or(theme, |theme| *theme)
}
/// The ID of the theme a drawing uses, built-in or embedded.
fn theme_source(doc: &Document) -> String {
    doc.custom_theme.as_ref().map_or_else(
        || doc.color_theme.to_string().to_lowercase(),
        |theme| theme.id.clone(),
    )
}
/// What a theme's colors are compared with and reset to: the palette its recipe
/// generates, or its built-in base.
fn base_of(theme: &ThemeFile) -> ThemeFile {
    let mut base = theme
        .generator
        .as_ref()
        .and_then(|recipe| recipe.generate(theme).ok())
        .unwrap_or_else(|| {
            let mut base = ThemeFile::capture(&Document {
                color_theme: theme.base,
                ..Default::default()
            });
            base.hues = theme.hues;
            for mode in CanvasTheme::ALL {
                let palette = theme.palette(mode);
                let (strong, tint) = (palette.strong.clone(), palette.tint.clone());
                let base = base.palette_mut(mode);
                (base.strong, base.tint) = (strong, tint);
            }
            base
        });
    for mode in CanvasTheme::ALL {
        base.palette_mut(mode).orbital_phases = None;
    }
    base
}
/// Whether a theme brings a palette of its own instead of a few edits to its
/// base. Generating new colors replaces such a palette, but keeps edits.
fn own_palette(theme: &ThemeFile, base: &ThemeFile) -> bool {
    theme.generator.is_none()
        && CanvasTheme::ALL.into_iter().any(|mode| {
            let elements = reshiki::editing::ELEMENTS;
            let changed = elements
                .iter()
                .filter(|e| Target::Element((**e).into()).changed(theme, base, mode))
                .count();
            changed * 2 > elements.len()
        })
}
/// The name as it is saved, numbered if a library theme has it. The number stays
/// within the 80 characters of a theme file's name.
pub(super) fn unique_name(name: &str, library: &[ThemeFile]) -> String {
    let name = name.trim();
    let mut result = name.to_owned();
    let mut number = 2;
    while library.iter().any(|t| t.name.trim() == result) {
        let suffix = format!(" {number}");
        let room = 80 - suffix.len();
        result = format!("{name:.room$}{suffix}");
        number += 1;
    }
    result
}
#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Back,
    Select(Selection),
    Import,
    Delete,
    Name(String),
    Preset(ColorTheme),
    Reference(ReferenceChoice),
    Lightness(CanvasTheme, f64),
    Chroma(CanvasTheme, f64),
    Preview(Preview),
    Bold(bool),
    /// A cell of the table: its label, or its tile while tiles are shown.
    Element(String),
    /// Choose the color to edit, opening the manager first if needed.
    EditColor(Target),
    /// Edit and show the colors of this canvas.
    Mode(CanvasTheme),
    Color(color_editor::Action),
    /// Take the exact color of a swatch, as if its HEX were entered.
    Use([u8; 3]),
    /// Take back the last edit of the draft; the drawing's Undo is not involved.
    Undo,
    Redo,
    /// Return the chosen color to what it was when it was chosen.
    Revert,
    /// Return the chosen color to the base theme's on both canvases.
    ResetColor,
    /// Derive the dark color from the light one again.
    MatchDark,
    /// Move a Tint to the nearest color that is readable under ink.
    FixTint,
    Find(String),
    FindFirst,
    /// Show or hide the generation controls.
    Recipe,
    /// Bring back one of the drafts set aside by leaving a theme.
    Restore(usize),
    /// Drop the edits made since the theme was opened or saved.
    Discard,
    Apply,
    Export,
}
#[derive(Clone)]
pub(super) struct Editor {
    /// The drawing the draft was made in, unique across tabs and opened files.
    epoch: u64,
    /// The ID of the built-in, saved or embedded theme it started from.
    source: String,
    /// The theme as it was opened or last saved.
    started: Arc<ThemeFile>,
    selection: Selection,
    template: ThemeFile,
    recipe: Recipe,
    references: Vec<Reference>,
    palette: ThemeFile,
    name: String,
    preview: Preview,
    bold: bool,
    /// The hue shown by the ring-fill preview: the last chosen swatch's.
    fill: Hue,
    /// The last chosen element, marked in the table and named in its previews.
    element: String,
    target: Target,
    mode: CanvasTheme,
    color: color_editor::Editor,
    /// What colors are compared with and reset to; see [`base_of`].
    base: ThemeFile,
    own_palette: bool,
    /// Colors edited since the theme was loaded.
    edits: Vec<(Target, CanvasTheme)>,
    /// Colors whose dark version was chosen, so it no longer follows the light one.
    manual_dark: Vec<Target>,
    find: String,
    recipe_open: bool,
    /// The draft when the current color was chosen, for Revert.
    before: Option<Arc<Editor>>,
    /// The draft before each edit since the theme was loaded, for Undo.
    history: Vec<Editor>,
    /// Undone versions, until the next edit.
    redo: Vec<Editor>,
    /// The last edit and its time: a drag or typed name is one Undo step.
    last_edit: Option<(EditKind, iced::time::Instant)>,
    /// Whether the theme was imported or changed and not saved since.
    edited: bool,
}
/// Undo steps kept for a draft.
const HISTORY_LIMIT: usize = 100;
type EditKind = (
    std::mem::Discriminant<Action>,
    Option<ColorControl>,
    Target,
    CanvasTheme,
);
/// A control of the color editor, with its channel for the numeric fields.
type ColorControl = (std::mem::Discriminant<color_editor::Action>, Option<usize>);
impl Editor {
    fn new(doc: &Document, epoch: u64, library: &[ThemeFile]) -> Self {
        // The library's copy is the latest; a drawing may embed an older one.
        let saved = doc
            .custom_theme
            .as_ref()
            .and_then(|theme| library.iter().find(|t| t.id == theme.id));
        let (template, selection) = if let Some(theme) = saved {
            (
                theme.clone(),
                Selection::Saved {
                    id: theme.id.clone(),
                    name: theme.name.clone(),
                },
            )
        } else {
            let mut theme = ThemeFile::capture(doc);
            theme.id = fresh_id();
            if doc.custom_theme.is_some() {
                // Known only from this drawing. Its ID may be another theme's elsewhere.
                theme.name = unique_name(&theme.name, library);
                (theme, Selection::Draft)
            } else {
                theme.name = unique_name(&format!("{} copy", theme.name), library);
                (theme, Selection::Builtin(doc.color_theme))
            }
        };
        let recipe = template
            .generator
            .clone()
            .unwrap_or_else(|| default_recipe(template.base));
        // VESTA, like Jmol, offers its raw published colors as seeds.
        let mut references: Vec<_> = std::iter::once(Reference::vesta())
            .chain(
                [
                    ColorTheme::Publication,
                    ColorTheme::Presentation,
                    ColorTheme::Pastel,
                ]
                .into_iter()
                .map(|color_theme| {
                    Reference::capture(&ThemeFile::capture(&Document {
                        color_theme,
                        ..Default::default()
                    }))
                }),
            )
            .collect();
        let embedded = doc.custom_theme.as_deref().filter(|_| saved.is_none());
        for theme in library.iter().chain(embedded) {
            references.retain(|r| r.id != theme.id);
            references.push(Reference::capture(theme));
        }
        if let Some(reference) = &recipe.reference {
            // Reopening uses the saved snapshot, even if the library later changed.
            keep_reference(&mut references, reference);
        }
        // Preview the authored palette exactly. A recipe is applied only after
        // a generation control changes, never merely by opening/importing it.
        let palette = template.clone();
        let base = base_of(&template);
        let target = Target::Element("N".into());
        let mode = doc.canvas_theme;
        let mut editor = Self {
            epoch,
            source: theme_source(doc),
            started: Arc::new(template.clone()),
            selection,
            name: template.name.clone(),
            color: color_editor::Editor::new(
                target.seed(&template, mode),
                mode,
                target.lightness(&template, mode),
            ),
            own_palette: own_palette(&template, &base),
            base,
            target,
            mode,
            edits: Vec::new(),
            manual_dark: Vec::new(),
            find: String::new(),
            recipe_open: false,
            template,
            recipe,
            references,
            palette,
            preview: Preview::Labels,
            bold: true,
            fill: Hue::Blue,
            element: "N".into(),
            before: None,
            history: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            edited: false,
        };
        editor.keep_original();
        editor
    }
    /// The draft without its history. References are only ever added, so they
    /// stay with the live draft; the started and original versions are shared.
    fn snapshot(&mut self) -> Self {
        let history = std::mem::take(&mut self.history);
        let redo = std::mem::take(&mut self.redo);
        let references = std::mem::take(&mut self.references);
        let snapshot = self.clone();
        (self.history, self.redo, self.references) = (history, redo, references);
        snapshot
    }
    /// Make the current colors the ones Revert returns to.
    fn keep_original(&mut self) {
        self.before = None;
        self.before = Some(Arc::new(self.snapshot()));
    }
    /// Go one edit back, or forward again.
    fn step(&mut self, forward: bool) {
        let steps = if forward {
            &mut self.redo
        } else {
            &mut self.history
        };
        let Some(mut target) = steps.pop() else {
            return;
        };
        let current = self.snapshot();
        target.epoch = self.epoch;
        target.history = std::mem::take(&mut self.history);
        target.redo = std::mem::take(&mut self.redo);
        target.references = std::mem::take(&mut self.references);
        if forward {
            target.history.push(current);
        } else {
            target.redo.push(current);
        }
        // Lightness locks and the open sections belong to the view.
        target.color = self.color.clone();
        target.recipe_open = self.recipe_open;
        target.last_edit = None;
        *self = target;
        self.sync_color();
    }
    /// Whether closing the editor would lose something the user imported or changed.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) fn edited(&self) -> bool {
        self.edited
    }
    fn load_theme(&mut self, theme: ThemeFile, selection: Selection) {
        self.recipe = theme
            .generator
            .clone()
            .unwrap_or_else(|| default_recipe(theme.base));
        if let Some(reference) = &self.recipe.reference {
            keep_reference(&mut self.references, reference);
        }
        self.name = theme.name.clone();
        self.source = match &selection {
            Selection::Builtin(base) => base.to_string().to_lowercase(),
            _ => theme.id.clone(),
        };
        self.started = Arc::new(theme.clone());
        self.template = theme.clone();
        self.base = base_of(&theme);
        self.own_palette = own_palette(&theme, &self.base);
        self.edits.clear();
        self.manual_dark.clear();
        self.palette = theme;
        self.selection = selection;
        self.edited = false;
        self.forget_history();
        self.sync_color();
    }
    /// Earlier versions no longer apply, as after saving or an outside change.
    fn forget_history(&mut self) {
        self.history.clear();
        self.redo.clear();
        self.last_edit = None;
        self.keep_original();
    }
    /// Follow hues saved outside the editor in theme `id`. Another import with
    /// that ID, not saved yet, is a different theme.
    pub(super) fn take_hues(&mut self, id: &str, hues: Hues) {
        if self.palette.id != id || !matches!(self.selection, Selection::Saved { .. }) {
            return;
        }
        for theme in [
            Arc::make_mut(&mut self.started),
            &mut self.template,
            &mut self.palette,
            &mut self.base,
        ] {
            *theme = with_hues(theme.clone(), hues);
        }
        self.forget_history();
        self.sync_color();
    }
    /// Show the chosen color in the color editor.
    fn sync_color(&mut self) {
        self.color.set_color(
            self.target.seed(&self.palette, self.mode),
            self.mode,
            self.target.lightness(&self.palette, self.mode),
        );
        if let Some(before) = &self.before {
            self.color
                .set_original(self.target.seed(&before.palette, self.mode));
        }
    }
    fn choose(&mut self, target: Target) {
        match &target {
            Target::Element(symbol) => {
                self.element = symbol.clone();
                if self.preview == Preview::Tiles {
                    self.preview = Preview::Labels;
                }
            }
            Target::Tile(symbol) => {
                self.element = symbol.clone();
                self.preview = Preview::Tiles;
            }
            Target::Swatch(hue, _) => self.fill = *hue,
            Target::Phase(_) => {}
        }
        self.set_target(target);
    }
    fn set_target(&mut self, target: Target) {
        if self.target != target {
            self.target = target;
            self.keep_original();
        }
        self.sync_color();
    }
    /// Choose a table cell: its tile while tiles are shown, otherwise its label.
    fn choose_element(&mut self, element: String) {
        self.choose(if self.preview == Preview::Tiles {
            Target::Tile(element)
        } else {
            Target::Element(element)
        });
    }
    fn changed(&self, target: &Target) -> bool {
        CanvasTheme::ALL
            .into_iter()
            .any(|mode| target.changed(&self.palette, &self.base, mode))
    }
    /// Whether the dark color follows edits of the light one.
    fn dark_follows(&self, target: &Target) -> bool {
        !self.manual_dark.contains(target)
            && (!self.changed(target)
                || target.seed(&self.palette, CanvasTheme::Dark) == self.matched_dark(target))
    }
    fn matched_dark(&self, target: &Target) -> [u8; 3] {
        let light = target.seed(&self.palette, CanvasTheme::Light);
        target.dark_match(&self.palette, light)
    }
    fn write(&mut self, target: &Target, mode: CanvasTheme, rgb: [u8; 3]) {
        for theme in [&mut self.palette, &mut self.template] {
            target.write(theme, mode, rgb);
        }
        if matches!(target, Target::Swatch(..)) {
            // Orbital phases may take their base color from the swatches.
            target.write(&mut self.base, mode, rgb);
        }
        self.edited = true;
        if !self.edits.iter().any(|(t, m)| t == target && *m == mode) {
            self.edits.push((target.clone(), mode));
        }
    }
    fn edit_color(&mut self, rgb: [u8; 3]) {
        let target = self.target.clone();
        if self.mode.is_dark() {
            if !self.manual_dark.contains(&target) {
                self.manual_dark.push(target.clone());
            }
        } else if self.dark_follows(&target) {
            self.write(
                &target,
                CanvasTheme::Dark,
                target.dark_match(&self.palette, rgb),
            );
        } else if !self.manual_dark.contains(&target) {
            self.manual_dark.push(target.clone());
        }
        self.write(&target, self.mode, rgb);
    }
    fn match_dark(&mut self) {
        let target = self.target.clone();
        self.manual_dark.retain(|t| *t != target);
        self.write(&target, CanvasTheme::Dark, self.matched_dark(&target));
        self.sync_color();
    }
    fn reset_color(&mut self) {
        let target = self.target.clone();
        for mode in CanvasTheme::ALL {
            for theme in [&mut self.palette, &mut self.template] {
                target.clear(theme, &self.base, mode);
            }
            if let Target::Swatch(hue, row) = target {
                self.base.set_swatch(mode, hue, row, None);
            }
        }
        self.edits.retain(|(t, _)| *t != target);
        self.manual_dark.retain(|t| *t != target);
        self.edited = true;
        self.sync_color();
    }
    /// Whether the dark color was chosen since the original was kept.
    fn dark_chosen(&self, before: &Self) -> bool {
        let dark = |theme| self.target.seed(theme, CanvasTheme::Dark);
        self.manual_dark.contains(&self.target) && dark(&self.palette) != dark(&before.palette)
    }
    /// Whether Revert would change anything.
    fn can_revert(&self) -> bool {
        self.before.as_ref().is_some_and(|before| {
            let differs = |mode| {
                self.target.seed(&self.palette, mode) != self.target.seed(&before.palette, mode)
            };
            differs(self.mode)
                || (self.mode.is_light() && self.revert_dark(before) && differs(CanvasTheme::Dark))
        })
    }
    /// A light color takes the dark one it changed back with it, but not a dark
    /// color the user chose since.
    fn revert_dark(&self, before: &Self) -> bool {
        self.mode.is_dark() || !self.dark_chosen(before)
    }
    fn revert_color(&mut self) {
        let Some(before) = self.before.take() else {
            return;
        };
        let target = self.target.clone();
        let light = self.mode.is_light();
        let dark = self.revert_dark(&before);
        for (mode, revert) in [(CanvasTheme::Light, light), (CanvasTheme::Dark, dark)] {
            if !revert {
                continue;
            }
            for theme in [&mut self.palette, &mut self.template] {
                target.copy(&before.palette, theme, mode);
            }
            if matches!(target, Target::Swatch(..)) {
                target.copy(&before.palette, &mut self.base, mode);
            }
            let edit = (target.clone(), mode);
            self.edits.retain(|e| *e != edit);
            if before.edits.contains(&edit) {
                self.edits.push(edit);
            }
        }
        if dark {
            self.manual_dark.retain(|t| *t != target);
            if before.manual_dark.contains(&target) {
                self.manual_dark.push(target);
            }
        }
        if self.palette == before.palette && self.name == before.name {
            self.edited = before.edited;
        }
        self.before = Some(before);
        self.sync_color();
    }
    fn candidate(&self) -> Result<ThemeFile, String> {
        let mut theme = self.palette.clone();
        theme.name = self.name.trim().into();
        theme.validate()?;
        Ok(theme)
    }
    fn refresh(&mut self) {
        // Swatches play no part in generation. Left in, a Tint that is not
        // readable yet would fail validation and stop the controls.
        let mut template = self.template.clone();
        for mode in CanvasTheme::ALL {
            let palette = template.palette_mut(mode);
            palette.strong.clear();
            palette.tint.clear();
        }
        let Ok(mut generated) = self.recipe.generate(&template) else {
            return;
        };
        let following: Vec<_> = Target::all()
            .filter(|target| self.changed(target) && self.dark_follows(target))
            .collect();
        for mode in CanvasTheme::ALL {
            let swatches = self.palette.palette(mode).clone();
            let palette = generated.palette_mut(mode);
            (palette.strong, palette.tint) = (swatches.strong, swatches.tint);
        }
        let mut next = generated.clone();
        // Colors edited by hand outlive the palette they were edited in.
        for mode in CanvasTheme::ALL {
            for &element in reshiki::editing::ELEMENTS {
                for target in [
                    Target::Element(element.into()),
                    Target::Tile(element.into()),
                ] {
                    let by_hand = !self.own_palette
                        || self.edits.iter().any(|(t, m)| *t == target && *m == mode);
                    if by_hand && target.changed(&self.palette, &self.base, mode) {
                        target.write(&mut next, mode, target.seed(&self.palette, mode));
                    }
                }
            }
        }
        self.palette = next;
        self.base = generated;
        self.own_palette = false;
        for mode in CanvasTheme::ALL {
            self.base.palette_mut(mode).orbital_phases = None;
        }
        // Dark colors that follow edited light ones take the new dark lightness.
        for target in following {
            if self.changed(&target) {
                self.write(&target, CanvasTheme::Dark, self.matched_dark(&target));
            }
        }
        self.keep_original();
        self.sync_color();
    }
    /// The sample molecule in the draft's colors. The draft is not validated, so
    /// that colors which cannot be saved yet are shown too.
    fn sample_molecule(&self, mode: CanvasTheme) -> Document {
        let mut molecule = preview_molecule();
        molecule.canvas_theme = mode;
        self.palette.base.apply(&mut molecule);
        molecule.custom_theme = Some(Box::new(self.palette.clone()));
        let tint = match self.target {
            Target::Swatch(hue, Row::Tint) => Some(hue),
            Target::Swatch(hue, Row::Strong) => {
                for bond in &mut molecule.bonds {
                    bond.color = Paint::Palette(hue, Row::Strong);
                }
                None
            }
            _ => (self.preview == Preview::Rings).then_some(self.fill),
        };
        if let Some(hue) = tint {
            let ids = molecule.all_ids();
            reshiki::ring_fills::apply(&mut molecule, &ids, Some(Paint::Palette(hue, Row::Tint)));
        }
        molecule
    }
    /// Ring interiors use the draft theme's Tint row.
    fn fill_color(&self, hue: Hue, mode: CanvasTheme) -> [u8; 3] {
        self.palette.swatches(mode).swatch(hue, Row::Tint)
    }
    fn colors(&self, element: &str, mode: CanvasTheme) -> ([u8; 3], [u8; 3]) {
        let paper = mode.background();
        let ink = self.palette.element_color(element, mode);
        match self.preview {
            Preview::Labels => (ink, paper),
            Preview::Colors => {
                let text = if color_contrast::contrast([0; 3], ink)
                    >= color_contrast::contrast([255; 3], ink)
                {
                    [0; 3]
                } else {
                    [255; 3]
                };
                (text, ink)
            }
            Preview::Tiles => {
                let bg = self
                    .palette
                    .element_swatch(element, mode)
                    .map(|seed| color_contrast::tile(seed, mode.is_dark(), false, false))
                    .unwrap_or(paper);
                (
                    if mode.is_dark() {
                        [231, 236, 241]
                    } else {
                        [37, 43, 51]
                    },
                    bg,
                )
            }
            Preview::Rings => {
                let bg = self.fill_color(self.fill, mode);
                let ink =
                    color_contrast::ensure_contrast(ink, &[paper, bg], color_contrast::TEXT_TARGET)
                        .or_else(|| {
                            color_contrast::ensure_contrast(
                                ink,
                                &[paper, bg],
                                color_contrast::TEXT_MIN,
                            )
                        })
                        .unwrap_or(ink);
                (ink, bg)
            }
        }
    }
}
fn action(action: Action) -> Message {
    Message::ThemeGenerator(action)
}
fn command(
    id: &'static str,
    name: &'static str,
    label: &'static str,
    message: Action,
) -> reshiki::accessibility::Button<'static, Message> {
    reshiki::accessibility::button(id, name, text(label).size(12))
        .padding([8, 10])
        .on_press(action(message))
        .style(crate::appearance::secondary)
}
fn rgb(c: [u8; 3]) -> Color {
    crate::appearance::from_rgb(c)
}
fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn preview_control<'a>(
    id: &'static str,
    content: impl Into<Element<'a, Message>>,
    hint: &'static str,
    event: Action,
    selected: bool,
) -> Element<'a, Message> {
    super::workspace::hover_hint(
        reshiki::accessibility::button(id, hint, container(content).center(Length::Fill))
            .checked(selected)
            .width(36)
            .height(34)
            .padding(5)
            .style(super::workspace::control(selected))
            .on_press(action(event)),
        hint,
        tooltip::Position::Bottom,
    )
    .into()
}

fn icon_control(
    icon: Icon,
    id: &'static str,
    name: &'static str,
    hint: &'static str,
    event: Action,
    enabled: bool,
) -> Element<'static, Message> {
    super::workspace::hover_hint(
        reshiki::accessibility::button(id, name, canvas(Glyph(icon, enabled)).width(24).height(24))
            .padding(5)
            .width(36)
            .height(34)
            .style(super::workspace::control(false))
            .on_press_maybe(enabled.then_some(action(event))),
        hint,
        tooltip::Position::Bottom,
    )
    .into()
}

/// Piperidin-3-one: one NH and one carbonyl, with H above the ring.
fn preview_molecule() -> Document {
    let mut doc = reshiki::rings::Preset::Regular.document(42., false);
    if let Some(atom) = doc.atoms.first_mut() {
        atom.element = "N".into();
    }
    if let Some(atom) = doc.atoms.get(2) {
        let (id, p) = (atom.id, atom.position);
        let oxygen = doc.add_atom("O", Point::new(p.x * 2., p.y * 2.));
        doc.add_bond(id, oxygen, 2, "plain");
    }
    // Bond edits clear computed labels, so fill this cache after the graph is complete.
    if let Some(atom) = doc.atoms.first_mut() {
        atom.label_h = 1;
    }
    doc
}

/// The status while there is nothing to report but what saving would do.
const PREVIEW_STATUS: &str = "Preview only";
/// The status when a draft's theme was saved or deleted by other means.
fn separate_status(name: &str) -> String {
    format!("{name} is now a separate theme · Not in your library yet")
}

impl super::theme_files::State {
    /// The save button's label and hint, which say what pressing it does: a
    /// saved theme without edits is only applied.
    fn save_command(&self, editor: &Editor) -> (&'static str, &'static str) {
        if self.conflicts(editor) || !self.themes().iter().any(|t| t.id == editor.palette.id) {
            (
                "Create theme",
                "Saves a custom theme and recolors this drawing. New drawings use it; built-in themes stay as they are.",
            )
        } else if editor.edited {
            (
                "Update theme",
                "Overwrites this saved theme and recolors this drawing. New drawings use it; other drawings keep their colors.",
            )
        } else {
            (
                "Use theme",
                "Recolors this drawing. New drawings use it; other drawings keep their colors.",
            )
        }
    }
    /// What saving affects, while the editor shows something not yet applied.
    fn save_note(&self, editor: &Editor, status: &str) -> Option<String> {
        (editor.edited || status == PREVIEW_STATUS).then(|| {
            let (save, _) = self.save_command(editor);
            format!("{save} applies here and to new drawings")
        })
    }
    /// Keep a copy of the open draft's unsaved edits before another theme
    /// replaces it.
    fn set_aside_edits(&mut self) {
        self.set_aside
            .extend(self.editor.as_ref().filter(|e| e.edited).cloned());
    }
    /// Close the editor, keeping a draft with unsaved edits.
    pub(super) fn leave_editor(&mut self) {
        self.set_aside
            .extend(self.editor.take().filter(|e| e.edited));
    }
    /// Whether saving the draft would replace a library theme it did not start
    /// from, or bring back one that was deleted.
    fn conflicts(&self, draft: &Editor) -> bool {
        let saved = self.themes().iter().find(|t| t.id == draft.palette.id);
        if matches!(draft.selection, Selection::Saved { .. }) {
            saved != Some(draft.started.as_ref())
        } else {
            // Another draft with this ID, such as the same import, was saved.
            saved.is_some()
        }
    }
    /// Reopen a draft that was set aside, and say whether a conflict made it a
    /// theme of its own.
    fn resume(&mut self, index: usize, doc: &Document, epoch: u64) -> bool {
        if index >= self.set_aside.len() {
            return false;
        }
        let mut draft = self.set_aside.remove(index);
        draft.epoch = epoch;
        draft.mode = doc.canvas_theme;
        let separate = self.conflicts(&draft);
        if separate {
            let id = fresh_id();
            let started = Arc::make_mut(&mut draft.started);
            // Discard returns to this name, whatever the draft is called now.
            started.name = unique_name(&started.name, self.themes());
            for theme in [
                started,
                &mut draft.template,
                &mut draft.palette,
                &mut draft.base,
            ] {
                theme.id.clone_from(&id);
            }
            draft.name = unique_name(draft.name.trim(), self.themes());
            draft.selection = Selection::Draft;
            // Undo would bring the old ID back.
            draft.forget_history();
        }
        draft.sync_color();
        self.leave_editor();
        self.editor = Some(draft);
        separate
    }
}

impl App {
    pub(super) fn review_imported_theme(&mut self, mut theme: ThemeFile) {
        if self.theme_library.editor.is_none() {
            return;
        }
        if let Err(error) = theme.validate() {
            self.status = error;
            self.error = true;
            return;
        }
        let library = self.theme_library.themes();
        let saved = library.iter().find(|t| t.id == theme.id);
        let mut selection = Selection::Draft;
        let mut status = "Imported for preview · Not in your library yet".to_owned();
        if saved == Some(&theme) {
            selection = Selection::Saved {
                id: theme.id.clone(),
                name: theme.name.clone(),
            };
            status = format!("{} is already in your library", theme.name);
        } else if saved.is_some()
            || ColorTheme::ALL
                .iter()
                .any(|t| t.to_string().to_lowercase() == theme.id)
        {
            // The same ID with other colors is a different theme or version:
            // saving it must not replace the one in the library.
            theme.id = fresh_id();
            theme.name = unique_name(&theme.name, library);
            status = format!(
                "Imported as {} · Separate theme, not in your library yet",
                theme.name
            );
        }
        let reference = Reference::capture(&theme);
        let imported = selection == Selection::Draft;
        self.theme_library.set_aside_edits();
        if let Some(editor) = &mut self.theme_library.editor {
            editor.references.retain(|r| r.id != reference.id);
            editor.references.push(reference);
            editor.load_theme(theme, selection);
            editor.edited = imported;
        }
        self.status = status;
        self.error = false;
    }
    /// Whether the theme editor is in front with unsaved edits, or with any to
    /// undo or redo, so that Undo must not reach the drawing behind it.
    pub(in crate::app) fn editing_theme_draft(&self) -> bool {
        self.inspector_tab == InspectorTab::ThemeGenerator
            && self
                .theme_library
                .editor
                .as_ref()
                .is_some_and(|e| e.edited || !e.history.is_empty() || !e.redo.is_empty())
    }
    /// Show the editor for the drawing's theme, or continue an unsaved draft.
    fn open_theme_editor(&mut self) -> bool {
        self.cancel_join();
        if !self.finish_inline(true) {
            return false;
        }
        self.status_style_open = false;
        self.inspector_tab = InspectorTab::ThemeGenerator;
        self.inspector_open = true;
        self.palette = None;
        self.tab.styles.editor = None;
        self.error = false;
        if let Some(editor) = &self.theme_library.editor
            && editor.edited
            && editor.epoch == self.tab.file_epoch
        {
            self.status = format!("Continuing unsaved changes to {}", editor.name.trim());
            return true;
        }
        // Continue the draft left in this drawing, if it still has that theme.
        let (epoch, source) = (self.tab.file_epoch, theme_source(&self.tab.doc));
        let library = &mut self.theme_library;
        if let Some(index) = library
            .set_aside
            .iter()
            .rposition(|draft| draft.epoch == epoch && draft.source == source)
        {
            let separate = library.resume(index, &self.tab.doc, epoch);
            if let Some(editor) = &library.editor {
                let name = editor.name.trim();
                self.status = if separate {
                    separate_status(name)
                } else {
                    format!("Continuing unsaved changes to {name}")
                };
            }
            return true;
        }
        library.leave_editor();
        library.editor = Some(Editor::new(&self.tab.doc, epoch, library.themes()));
        self.status = PREVIEW_STATUS.into();
        true
    }
    pub(super) fn theme_generator_action(&mut self, event: Action) -> Task<Message> {
        // Any intervening manager action invalidates an older import dialog.
        self.theme_library.serial = self.theme_library.serial.wrapping_add(1);
        match event {
            Action::Open => {
                self.open_theme_editor();
            }
            Action::EditColor(target) => {
                if !target.valid() {
                    return Task::none();
                }
                let open = self.inspector_tab == InspectorTab::ThemeGenerator
                    && self.theme_library.editor.is_some();
                if (open || self.open_theme_editor())
                    && let Some(editor) = &mut self.theme_library.editor
                {
                    editor.choose(target);
                }
            }
            Action::Back => {
                if let Some(editor) = self.theme_library.editor.as_ref().filter(|e| e.edited) {
                    self.status = format!(
                        "{} is not saved · Reopen in Manage themes until you quit",
                        editor.name.trim()
                    );
                    self.error = false;
                }
                self.theme_library.leave_editor();
                self.inspector_tab = InspectorTab::Properties;
            }
            Action::Restore(index) => {
                let epoch = self.tab.file_epoch;
                let separate = self.theme_library.resume(index, &self.tab.doc, epoch);
                if let Some(editor) = &self.theme_library.editor {
                    let name = editor.name.trim();
                    self.status = if separate {
                        separate_status(name)
                    } else {
                        format!("Restored unsaved changes to {name}")
                    };
                    self.error = false;
                }
            }
            Action::Discard => {
                if let Some(editor) = &mut self.theme_library.editor
                    && editor.edited
                {
                    let discarded = editor.snapshot();
                    editor.load_theme(editor.started.as_ref().clone(), editor.selection.clone());
                    // One Undo brings all the edits back.
                    editor.history.push(discarded);
                    self.status = "Changes discarded".into();
                    self.error = false;
                }
            }
            Action::Import => return self.theme_file_action(super::theme_files::Action::Import),
            Action::Select(selection) => {
                let theme = match &selection {
                    Selection::New => {
                        let mut template = ThemeFile::capture(&Document {
                            color_theme: ColorTheme::Presentation,
                            ..Default::default()
                        });
                        template.id = fresh_id();
                        template.name = unique_name("My theme", self.theme_library.themes());
                        Recipe::PRESENTATION.generate(&template).ok()
                    }
                    Selection::Builtin(color_theme) => {
                        let mut theme = ThemeFile::capture(&Document {
                            color_theme: *color_theme,
                            ..Default::default()
                        });
                        theme.id = fresh_id();
                        theme.name = unique_name(
                            &format!("{} copy", theme.name),
                            self.theme_library.themes(),
                        );
                        Some(theme)
                    }
                    Selection::Saved { id, .. } => self
                        .theme_library
                        .themes()
                        .iter()
                        .find(|t| t.id == *id)
                        .cloned(),
                    Selection::Draft => None,
                };
                if theme.is_some() {
                    self.theme_library.set_aside_edits();
                }
                if let Some(theme) = theme
                    && let Some(editor) = &mut self.theme_library.editor
                {
                    editor.load_theme(
                        theme,
                        if selection == Selection::New {
                            Selection::Draft
                        } else {
                            selection
                        },
                    );
                    self.error = false;
                    self.status = PREVIEW_STATUS.into();
                }
            }
            Action::Delete => {
                let Some(editor) = &self.theme_library.editor else {
                    return Task::none();
                };
                let Selection::Saved { id, .. } = &editor.selection else {
                    return Task::none();
                };
                let id = id.clone();
                if let Err(error) = self.theme_library.remove(&id) {
                    self.status = error;
                    self.error = true;
                } else {
                    if let Some(editor) = &mut self.theme_library.editor {
                        editor.references.retain(|r| r.id != id);
                        // The deleted theme's own edits go with it.
                        editor.edited = false;
                    }
                    // Another import with its ID was never an edit of it.
                    self.theme_library.set_aside.retain(|draft| {
                        draft.palette.id != id
                            || !matches!(draft.selection, Selection::Saved { .. })
                    });
                    let _ = self.theme_generator_action(Action::Select(Selection::New));
                    self.status = "Theme removed · Drawings keep their colors".into();
                    self.error = false;
                    if self.sync_theme_preferences() {
                        self.save_preference(
                            super::settings_page::Section::Appearance,
                            "color theme",
                        );
                    }
                }
            }
            Action::Apply | Action::Export => {
                let Some(editor) = &self.theme_library.editor else {
                    return Task::none();
                };
                let candidate = if editor.epoch != self.tab.file_epoch {
                    Err("Another drawing was opened. Reopen the editor before saving.".into())
                } else {
                    editor.candidate()
                };
                let mut theme = match candidate {
                    Ok(theme) => theme,
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                        return Task::none();
                    }
                };
                if matches!(event, Action::Export) {
                    // Freeze inherited roles for a portable export while retaining
                    // authored RGB/OKLCH values and the generator recipe.
                    let mut snapshot = Document::default();
                    if let Err(error) = theme.apply(&mut snapshot) {
                        self.status = error;
                        self.error = true;
                        return Task::none();
                    }
                    let theme = ThemeFile::capture(&snapshot);
                    return Task::perform(
                        async move {
                            let Some(path) = super::files::save_path(
                                "Export theme (light and dark)",
                                &format!("{}.reshiki-theme", theme.id),
                                "reshiki-theme",
                            )
                            .await
                            else {
                                return Ok(false);
                            };
                            reshiki::task::spawn_blocking(move || {
                                super::files::write(&path, &theme_files::to_bytes(&theme)?)
                            })
                            .await
                            .map_err(|e| e.to_string())??;
                            Ok(true)
                        },
                        |r| Message::ThemeFile(super::theme_files::Action::Saved(r)),
                    );
                }
                // The library can change while the editor is open. The draft takes
                // the new ID and name only once they are saved.
                if self.theme_library.conflicts(editor) {
                    theme.id = fresh_id();
                    theme.name = unique_name(&theme.name, self.theme_library.themes());
                }
                let updated = self.theme_library.themes().iter().any(|t| t.id == theme.id);
                // A failed save leaves the drawing, the default and the draft alone.
                if self.save_theme(theme.clone()) {
                    let reference = Reference::capture(&theme);
                    let name = theme.name.clone();
                    if let Some(editor) = &mut self.theme_library.editor {
                        editor.references.retain(|r| r.id != reference.id);
                        editor.references.push(reference);
                        let selection = Selection::Saved {
                            id: theme.id.clone(),
                            name: name.clone(),
                        };
                        // Dark colors set by hand stay so after saving.
                        let manual_dark = std::mem::take(&mut editor.manual_dark);
                        editor.load_theme(theme, selection);
                        editor.manual_dark = manual_dark;
                    }
                    if !self.error {
                        self.status = format!(
                            "{name} {} · Colors this drawing and new drawings",
                            if updated { "updated" } else { "created" }
                        );
                    }
                }
            }

            edit => {
                let Some(editor) = &mut self.theme_library.editor else {
                    return Task::none();
                };
                self.error = false;
                if matches!(edit, Action::Undo | Action::Redo) {
                    editor.step(matches!(edit, Action::Redo));
                    self.status = PREVIEW_STATUS.into();
                    return Task::none();
                }
                // Focus, partial input and lock changes pick no color.
                let picked = match &edit {
                    Action::Color(event) if *event != color_editor::Action::Revert => {
                        let Some(rgb) = editor.color.update(event.clone()) else {
                            return Task::none();
                        };
                        Some(rgb)
                    }
                    Action::Use(rgb) => {
                        let entered = color_editor::Action::HexInput(hex(*rgb));
                        let Some(rgb) = editor.color.update(entered) else {
                            return Task::none();
                        };
                        Some(rgb)
                    }
                    _ => None,
                };
                // These only change what the preview shows.
                let view_only = matches!(
                    edit,
                    Action::Preview(_)
                        | Action::Bold(_)
                        | Action::Element(_)
                        | Action::Mode(_)
                        | Action::Find(_)
                        | Action::FindFirst
                        | Action::Recipe
                );
                let kind = (
                    std::mem::discriminant(&edit),
                    match &edit {
                        Action::Color(event) => Some((
                            std::mem::discriminant(event),
                            match event {
                                color_editor::Action::ChannelInput(channel, _)
                                | color_editor::Action::ChannelCommit(channel)
                                | color_editor::Action::StepChannel(channel, _) => Some(*channel),
                                _ => None,
                            },
                        )),
                        _ => None,
                    },
                    editor.target.clone(),
                    match edit {
                        // Each canvas has its own generation sliders.
                        Action::Lightness(mode, _) | Action::Chroma(mode, _) => mode,
                        _ => editor.mode,
                    },
                );
                // Each swatch is a choice of its own, never part of a drag.
                let continued = !matches!(edit, Action::Use(_))
                    && editor
                        .last_edit
                        .as_ref()
                        .is_some_and(|(last, at)| *last == kind && at.elapsed().as_secs() < 1);
                let previous = (!view_only && !continued).then(|| editor.snapshot());
                editor.edited |= !view_only
                    && !matches!(edit, Action::Color(_) | Action::Use(_) | Action::Revert);
                match edit {
                    Action::Name(name) => editor.name = name,
                    Action::Reference(choice) => {
                        editor.recipe.reference = match choice {
                            ReferenceChoice::Jmol => None,
                            ReferenceChoice::Theme { id, .. } => {
                                let Some(reference) = editor.references.iter().find(|r| r.id == id)
                                else {
                                    return Task::none();
                                };
                                Some(reference.clone())
                            }
                        };
                        editor.refresh();
                    }
                    Action::Preset(preset) => {
                        editor.recipe = if preset == ColorTheme::Pastel {
                            Recipe::PASTEL
                        } else {
                            Recipe::PRESENTATION
                        };
                        editor.refresh();
                    }
                    Action::Lightness(mode, value) | Action::Chroma(mode, value)
                        if value.is_finite() =>
                    {
                        let tone = if mode.is_dark() {
                            &mut editor.recipe.dark
                        } else {
                            &mut editor.recipe.light
                        };
                        if matches!(edit, Action::Lightness(_, _)) {
                            tone.lightness = value.clamp(0., 100.) / 100.;
                        } else {
                            tone.chroma = value.clamp(0., Tone::MAX_CHROMA_FACTOR * 100.) / 100.;
                        }
                        editor.refresh();
                    }
                    Action::Preview(preview) => {
                        editor.preview = preview;
                        // Tiles and labels are separate colors: edit the kind shown.
                        let element = editor.element.clone();
                        match (&editor.target, preview) {
                            (Target::Element(_), Preview::Tiles) => {
                                editor.set_target(Target::Tile(element));
                            }
                            (
                                Target::Tile(_),
                                Preview::Labels | Preview::Colors | Preview::Rings,
                            ) => {
                                editor.set_target(Target::Element(element));
                            }
                            _ => {}
                        }
                    }
                    Action::Bold(bold) => editor.bold = bold,
                    Action::Element(element)
                        if reshiki::editing::ELEMENTS.contains(&element.as_str()) =>
                    {
                        editor.choose_element(element);
                    }
                    Action::Mode(mode) => {
                        editor.mode = mode;
                        editor.sync_color();
                    }
                    Action::Revert | Action::Color(color_editor::Action::Revert) => {
                        editor.revert_color();
                    }
                    Action::Color(_) | Action::Use(_) => {
                        if let Some(rgb) = picked {
                            editor.edit_color(rgb);
                        }
                    }
                    Action::ResetColor => editor.reset_color(),
                    Action::MatchDark => editor.match_dark(),
                    Action::FixTint => {
                        let seed = editor.target.seed(&editor.palette, editor.mode);
                        let ink = editor.mode.color([0; 3]);
                        if let Some(rgb) = color_contrast::ensure_contrast(
                            seed,
                            &[ink],
                            color_contrast::TEXT_TARGET,
                        ) {
                            editor.edit_color(rgb);
                            editor.sync_color();
                        }
                    }
                    Action::Find(query) => editor.find = query,
                    Action::FindFirst => {
                        if let Some(element) = find_element(&editor.find) {
                            editor.choose_element(element.into());
                            editor.find.clear();
                        }
                    }
                    Action::Recipe => {
                        editor.recipe_open = !editor.recipe_open;
                        // Show the reference and presets that open below, or the
                        // color editor again. Keyboard focus stays on the button.
                        return if editor.recipe_open {
                            iced::advanced::widget::operate(
                                reshiki::accessibility::FocusControl::reveal("theme-preset-pastel"),
                            )
                            .discard()
                        } else {
                            iced::widget::operation::snap_to(
                                "theme-controls",
                                iced::widget::operation::RelativeOffset::START,
                            )
                        };
                    }
                    _ => {}
                }
                let now = iced::time::Instant::now();
                if let Some(previous) = previous {
                    if previous.palette != editor.palette
                        || previous.name != editor.name
                        || previous.recipe != editor.recipe
                    {
                        editor.history.push(previous);
                        if editor.history.len() > HISTORY_LIMIT {
                            editor.history.remove(0);
                        }
                        editor.redo.clear();
                        editor.last_edit = Some((kind, now));
                        // The last import or export is no longer news.
                        self.status = PREVIEW_STATUS.into();
                    }
                } else if continued {
                    editor.last_edit = Some((kind, now));
                }
            }
        }
        Task::none()
    }
    pub(super) fn theme_generator_workspace(&self) -> Element<'_, Message> {
        let Some(editor) = &self.theme_library.editor else {
            return self.theme_generator_panel();
        };
        let valid = editor.candidate().is_ok();
        let library = self.theme_library.themes();
        let mut choices: Vec<_> = ColorTheme::ALL
            .into_iter()
            .map(Selection::Builtin)
            .collect();
        choices.extend(library.iter().map(|t| Selection::Saved {
            id: t.id.clone(),
            name: t.name.clone(),
        }));
        if editor.selection == Selection::Draft {
            choices.push(Selection::Draft);
        }
        choices.push(Selection::New);
        let saved = library.iter().any(|t| t.id == editor.palette.id);
        let can_delete = saved && matches!(editor.selection, Selection::Saved { .. });
        let (save, save_hint) = self.theme_library.save_command(editor);
        let controls = row![
            command("theme-back", "Back to drawing", "‹ Drawing", Action::Back),
            reshiki::accessibility::select(
                "theme-select",
                "Theme to edit",
                choices.clone(),
                editor.selection.to_string(),
                |s| action(Action::Select(s)),
                crate::appearance::pick_list(choices, Some(editor.selection.clone()), |s| action(
                    Action::Select(s)
                ))
                .width(180)
                .text_size(13),
            ),
            icon_control(
                Icon::Trash,
                "theme-delete",
                "Delete theme",
                if can_delete {
                    "Delete saved theme from library"
                } else {
                    "Only saved custom themes can be deleted"
                },
                Action::Delete,
                can_delete
            ),
            icon_control(
                Icon::Import,
                "theme-import",
                "Import theme",
                "Import theme for preview",
                Action::Import,
                true
            ),
            icon_control(
                Icon::Export,
                "theme-export",
                "Export theme",
                "Export theme…",
                Action::Export,
                valid
            ),
            icon_control(
                Icon::Undo,
                "theme-undo",
                "Undo theme edit",
                "Undo the last theme edit",
                Action::Undo,
                !editor.history.is_empty()
            ),
            icon_control(
                Icon::Redo,
                "theme-redo",
                "Redo theme edit",
                "Redo the theme edit",
                Action::Redo,
                !editor.redo.is_empty()
            ),
            Space::new().width(Length::Fill),
            text("Name").size(12).style(super::workspace::muted_text),
            reshiki::accessibility::text_input(
                "theme-name",
                "Theme name",
                "My theme",
                &editor.name
            )
            .on_input(|v| action(Action::Name(v)))
            .padding(8)
            .size(13)
            .width(200)
            .style(crate::appearance::input_style),
            super::workspace::hover_hint(
                reshiki::accessibility::button("theme-save", save, text(save).size(13))
                    .padding([8, 14])
                    .style(crate::appearance::primary)
                    .on_press_maybe(valid.then(|| action(Action::Apply))),
                save_hint,
                tooltip::Position::Bottom,
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        column![
            container(controls)
                .padding([10, 16])
                .style(super::workspace::panel),
            row![
                responsive(move |size| {
                    // Spare height goes to larger cells and previews.
                    let spare = (size.height - 600.).clamp(0., 180.);
                    scrollable(
                        container(self.theme_sheet(editor, 30. + spare / 18., 124. + spare * 0.4))
                            .padding([14, 16]),
                    )
                    .id("theme-preview")
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
                }),
                container(self.theme_generator_panel())
                    .width(332)
                    .height(Length::Fill)
                    .style(super::workspace::panel)
            ]
            .height(Length::Fill),
        ]
        .height(Length::Fill)
        .into()
    }
    /// The canvas switch, the table for that canvas, swatches and both previews.
    fn theme_sheet<'a>(
        &self,
        editor: &'a Editor,
        cell: f32,
        preview_height: f32,
    ) -> Element<'a, Message> {
        let mode = editor.mode;
        let tools = row![
            super::workspace::inspector_tabs(CanvasTheme::ALL.map(|m| (
                format!("theme-canvas-{}", m.to_string().to_lowercase()),
                if m.is_dark() { "Dark" } else { "Light" },
                mode == m,
                action(Action::Mode(m)),
            )))
            .width(150),
            Space::new().width(8),
            preview_control(
                "theme-preview-labels",
                text("N").size(17),
                "Element labels",
                Action::Preview(Preview::Labels),
                editor.preview == Preview::Labels
            ),
            preview_control(
                "theme-preview-colors",
                canvas(Glyph(Icon::ColorTiles(false), true))
                    .width(24)
                    .height(24),
                "Color tiles",
                Action::Preview(Preview::Colors),
                editor.preview == Preview::Colors
            ),
            preview_control(
                "theme-preview-tiles",
                canvas(Glyph(Icon::ColorTiles(true), true))
                    .width(24)
                    .height(24),
                "Interface tiles",
                Action::Preview(Preview::Tiles),
                editor.preview == Preview::Tiles
            ),
            preview_control(
                "theme-preview-rings",
                canvas(Glyph(Icon::Ring(6, false), true))
                    .width(24)
                    .height(24),
                "Labels on ring fills",
                Action::Preview(Preview::Rings),
                editor.preview == Preview::Rings
            ),
            text(editor.preview.to_string())
                .size(12)
                .style(super::workspace::muted_text),
            Space::new().width(Length::Fill),
            preview_control(
                "theme-preview-bold",
                text("B").size(18).font(symbol_font(true)),
                "Bold preview symbols",
                Action::Bold(!editor.bold),
                editor.bold,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let previews =
            row(CanvasTheme::ALL.map(|mode| self.theme_preview(editor, mode, preview_height)))
                .spacing(12);
        column![
            tools,
            theme_table(editor, cell),
            theme_swatches(editor),
            previews
        ]
        .spacing(12)
        .into()
    }
    /// The chosen color in use on one canvas, with its contrast.
    fn theme_preview<'a>(
        &self,
        editor: &'a Editor,
        mode: CanvasTheme,
        height: f32,
    ) -> Element<'a, Message> {
        let paper = rgb(mode.background());
        let foreground = rgb(mode.color([0; 3]));
        let molecule = editor.sample_molecule(mode);
        let (sample, note): (Element<'_, Message>, _) = match &editor.target {
            Target::Element(symbol) | Target::Tile(symbol) => {
                let (ink, background) = editor.colors(symbol, mode);
                let sample = container(
                    text(symbol.as_str())
                        .size(26)
                        .font(symbol_font(editor.bold))
                        .color(rgb(ink)),
                )
                .center(48)
                .style(color_chip(background, 7.));
                (sample.into(), contrast_note(ink, background))
            }
            Target::Swatch(_, row) => {
                let color = editor.target.seed(&editor.palette, mode);
                let against = match row {
                    Row::Strong => mode.background(),
                    Row::Tint => mode.color([0; 3]),
                };
                (
                    container(Space::new())
                        .width(48)
                        .height(48)
                        .style(color_chip(color, 7.))
                        .into(),
                    contrast_note(color, against),
                )
            }
            Target::Phase(_) => {
                let lobe = |color| {
                    container(Space::new())
                        .width(30)
                        .height(48)
                        .style(color_chip(color, 15.))
                };
                let [positive, negative] = editor.palette.orbital_phases(mode);
                (
                    row![lobe(positive), lobe(negative)].spacing(3).into(),
                    contrast_note(editor.target.seed(&editor.palette, mode), mode.background()),
                )
            }
        };
        let details = column![
            text(mode.to_string()).size(13).color(foreground),
            sample,
            super::workspace::hover_hint(
                text(note).size(11).color(foreground.scale_alpha(0.8)),
                "Contrast measures brightness separation: 1:1 is identical, 21:1 is black and white. Small text needs at least 4.5:1; automatic canvas labels target 5:1.",
                tooltip::Position::Top,
            ),
        ]
        .spacing(7);
        container(
            row![
                details,
                canvas(DrawingThumbnail(molecule))
                    .width(Length::Fill)
                    .height(Length::Fill)
            ]
            .spacing(6),
        )
        .padding(12)
        .width(Length::Fill)
        .height(height)
        .style(move |theme| sheet(theme, paper))
        .into()
    }
    pub(super) fn theme_generator_panel(&self) -> Element<'_, Message> {
        let Some(editor) = &self.theme_library.editor else {
            return command(
                "theme-manage",
                "Manage themes",
                "Manage themes…",
                Action::Open,
            )
            .into();
        };
        // Without spare height, "Generate palette" must still show unscrolled.
        let compact = self.window_size.height < 760.;
        let body = column![
            color_controls(editor, compact),
            if compact {
                super::workspace::hairline()
            } else {
                super::workspace::horizontal_line()
            },
            super::workspace::disclosure("theme-recipe", "Generate palette", editor.recipe_open)
                .on_press(action(Action::Recipe)),
        ]
        .push(editor.recipe_open.then(|| recipe_controls(editor)))
        .push(self.reusable_colors(editor))
        .spacing(if compact { 6 } else { 12 });
        let mut footer = column![].spacing(6);
        let draft_row =
            |label: String, id: String, name: String, button_label: &'static str, event| {
                row![
                    text(label).size(12).width(Length::Fill),
                    reshiki::accessibility::button(id, name, text(button_label).size(12))
                        .padding([4, 8])
                        .style(crate::appearance::secondary)
                        .on_press(action(event)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            };
        for (index, draft) in self.theme_library.set_aside.iter().enumerate() {
            footer = footer.push(draft_row(
                format!("Other draft: {}", draft.name.trim()),
                format!("theme-draft-restore-{index}"),
                // Drafts can share a name.
                format!("Restore {}, draft {}", draft.name.trim(), index + 1),
                "Restore",
                Action::Restore(index),
            ));
        }
        if editor.edited {
            footer = footer.push(draft_row(
                "● Unsaved changes".into(),
                "theme-discard".into(),
                "Discard unsaved changes".into(),
                "Discard",
                Action::Discard,
            ));
        }
        let problem = editor.candidate().err();
        if let Some(error) = &problem {
            footer = footer.push(
                text(error.clone())
                    .size(12)
                    .style(super::workspace::error_text),
            );
        }
        if self.error && problem.as_ref() != Some(&self.status) {
            footer = footer.push(
                text(&self.status)
                    .size(12)
                    .style(super::workspace::error_text),
            );
        } else if problem.is_none() {
            let news = (self.status != PREVIEW_STATUS).then(|| self.status.clone());
            let note = self.theme_library.save_note(editor, &self.status);
            for line in news.into_iter().chain(note) {
                footer = footer.push(text(line).size(12).style(super::workspace::muted_text));
            }
        }
        container(
            column![
                scrollable(container(body).padding(iced::Padding::default().right(12)))
                    .id("theme-controls")
                    .height(Length::Fill),
                footer
            ]
            .spacing(if compact { 6 } else { 10 }),
        )
        .padding(iced::Padding::from([if compact { 8 } else { 14 }, 16]).right(8))
        .height(Length::Fill)
        .into()
    }
    /// The names and displayed colors of the drawing, the saved swatches and the
    /// recent colors, without empty lists.
    fn color_sources(&self) -> Vec<(&'static str, Vec<NamedColor>)> {
        let doc = &self.tab.doc;
        let shown = Palette::of(doc);
        let uses = self.color_uses();
        let saved = self.saved_colors().iter();
        let recent = doc.recent_colors.iter();
        let mut sources: Vec<(_, Vec<_>)> = vec![
            (
                "Document",
                uses.iter()
                    .map(|&(paint, _)| (paint.name(), shown.rgb(paint)))
                    .collect(),
            ),
            (
                "Saved",
                saved.map(|color| (color.name.clone(), color.rgb)).collect(),
            ),
            ("Recent", recent.map(|&color| (hex(color), color)).collect()),
        ];
        sources.retain(|(_, colors)| !colors.is_empty());
        sources
    }
    /// Colors to use in the theme. They come last, so that a long list moves no
    /// other control.
    fn reusable_colors(&self, editor: &Editor) -> Option<Element<'static, Message>> {
        let sources = self.color_sources();
        if sources.is_empty() {
            return None;
        }
        let current = editor.color.color();
        let mut body = column![
            super::workspace::horizontal_line(),
            text("Use a color").size(12)
        ]
        .spacing(8);
        for (label, colors) in sources {
            let source = label.to_lowercase();
            let mut chips = row![].spacing(4);
            for (index, (name, color)) in colors.into_iter().enumerate() {
                let code = hex(color);
                let hint = if name == code {
                    code
                } else {
                    format!("{name} · {code}")
                };
                let selected = color == current;
                let chip = reshiki::accessibility::button(
                    format!("theme-source-{source}-{index}"),
                    format!("Use {hint}, {source} color"),
                    Space::new(),
                )
                .checked(selected)
                .padding(0)
                .width(22)
                .height(22)
                .style(move |theme: &iced::Theme, status| {
                    let active = selected || matches!(status, button::Status::Hovered);
                    button::Style {
                        background: Some(rgb(color).into()),
                        border: Border {
                            color: if active {
                                crate::appearance::focus_border(theme, rgb(color))
                            } else {
                                Color::from_rgba8(128, 128, 128, 0.45)
                            },
                            width: if active { 2. } else { 1. },
                            radius: 5.into(),
                        },
                        ..Default::default()
                    }
                })
                .on_press(action(Action::Use(color)));
                chips = chips.push(super::workspace::hover_hint(
                    chip,
                    hint,
                    tooltip::Position::Top,
                ));
            }
            body = body.push(row![
                text(label)
                    .size(12)
                    .width(68)
                    .style(super::workspace::muted_text),
                container(chips.wrap().vertical_spacing(4)).width(Length::Fill),
            ]);
        }
        Some(body.into())
    }
}
/// A color's name, or its HEX without one, and its bytes.
type NamedColor = (String, [u8; 3]);
fn symbol_font(bold: bool) -> iced::Font {
    iced::Font {
        weight: if bold {
            iced::font::Weight::Bold
        } else {
            iced::font::Weight::Normal
        },
        ..iced::Font::with_name(reshiki::style::ui_font_family())
    }
}
fn contrast_note(ink: [u8; 3], background: [u8; 3]) -> String {
    // Rounded down like the color editor's, so that 4.96 never reads as 5.0.
    let ratio = (color_contrast::contrast(ink, background) * 10.).floor() / 10.;
    format!("Contrast {ratio:.1}:1")
}
fn color_chip(color: [u8; 3], radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(rgb(color).into()),
        border: Border {
            color: Color::from_rgba8(128, 128, 128, 0.45),
            width: 1.,
            radius: radius.into(),
        },
        ..Default::default()
    }
}
fn sheet(theme: &iced::Theme, paper: Color) -> container::Style {
    container::Style {
        background: Some(paper.into()),
        border: Border {
            color: crate::appearance::panel_colors(theme).border,
            width: 1.,
            radius: 9.into(),
        },
        ..Default::default()
    }
}
/// A mark on colors that differ from the base theme.
fn changed_dot(color: Color) -> Element<'static, Message> {
    container(Space::new())
        .width(5)
        .height(5)
        .style(move |_| container::Style {
            background: Some(color.into()),
            border: iced::border::rounded(2.5),
            ..Default::default()
        })
        .into()
}
fn theme_table(editor: &Editor, height: f32) -> Element<'_, Message> {
    const GAP: f32 = 3.;
    let mode = editor.mode;
    let paper = rgb(mode.background());
    let foreground = rgb(mode.color([0; 3]));
    let query = editor.find.trim().to_lowercase();
    let mut body = column![].spacing(GAP);
    for (index, symbols) in PERIODIC_TABLE.into_iter().enumerate() {
        if index == 7 {
            body = body.push(Space::new().height(4));
        }
        let mut cells = row![].spacing(GAP);
        for symbol in symbols.split_whitespace() {
            if symbol == "." {
                cells = cells.push(Space::new().width(Length::Fill).height(height));
                continue;
            }
            let (ink, background) = editor.colors(symbol, mode);
            let found = matches_element(symbol, &query);
            let fade = if found { 1. } else { 0.22 };
            let (ink, background) = (rgb(ink).scale_alpha(fade), rgb(background));
            let target = if editor.preview == Preview::Tiles {
                Target::Tile(symbol.into())
            } else {
                Target::Element(symbol.into())
            };
            let changed = editor.changed(&target);
            let selected = editor.target == target;
            let label = column![
                row![
                    text(atomic_number(symbol).to_string())
                        .size(8)
                        .line_height(1.),
                    Space::new().width(Length::Fill),
                ]
                .push(changed.then(|| changed_dot(ink)))
                .align_y(Alignment::Center),
                text(symbol)
                    .size(14)
                    .line_height(1.)
                    .font(symbol_font(editor.bold))
                    .width(Length::Fill)
                    .center(),
            ]
            .spacing(1);
            let name = format!(
                "{}, {}{}",
                element_name(symbol),
                target.role().to_lowercase(),
                if changed { ", changed" } else { "" }
            );
            let cell =
                reshiki::accessibility::button(format!("theme-element-{symbol}"), name, label)
                    .checked(selected)
                    .padding([3, 4])
                    .width(Length::Fill)
                    .height(height)
                    .on_press(action(Action::Element(symbol.into())))
                    .style(move |_, status| button::Style {
                        text_color: ink,
                        background: Some(background.into()),
                        border: Border {
                            color: if selected {
                                foreground
                            } else if matches!(status, button::Status::Hovered) {
                                foreground.scale_alpha(0.6)
                            } else {
                                foreground.scale_alpha(0.12)
                            },
                            width: if selected { 2. } else { 1. },
                            radius: 4.into(),
                        },
                        ..Default::default()
                    });
            cells =
                cells.push(mouse_area(cell).on_right_press(action(Action::Element(symbol.into()))));
        }
        body = body.push(cells);
    }
    // The gap above the transition metals holds the search.
    let search = container(
        reshiki::accessibility::text_input(
            "theme-find",
            "Find element",
            "Find: Pt, platinum, 78",
            &editor.find,
        )
        .on_input(|query| action(Action::Find(query)))
        .on_submit(action(Action::FindFirst))
        .size(13)
        .padding([5, 8])
        .width(200)
        .style(move |_, status| {
            use iced::widget::text_input::{Status, Style};
            Style {
                background: paper.into(),
                border: Border {
                    color: foreground.scale_alpha(if matches!(status, Status::Focused { .. }) {
                        0.9
                    } else {
                        0.4
                    }),
                    width: 1.,
                    radius: 6.into(),
                },
                icon: foreground,
                placeholder: foreground.scale_alpha(0.7),
                value: foreground,
                selection: foreground.scale_alpha(0.25),
            }
        }),
    )
    .center(Length::Fill)
    .height(height * 3. + GAP * 2.);
    let gap = |portion| Space::new().width(Length::FillPortion(portion));
    container(stack![
        body,
        row![
            gap(2),
            container(search).width(Length::FillPortion(10)),
            gap(6)
        ]
    ])
    .padding(9)
    .width(Length::Fill)
    .style(move |theme| sheet(theme, paper))
    .into()
}
/// The theme's Strong and Tint rows, with an orbital phase at the end of each.
fn theme_swatches(editor: &Editor) -> Element<'_, Message> {
    let mode = editor.mode;
    let swatch = |target: Target, id: String| {
        let color = target.seed(&editor.palette, mode);
        let selected = editor.target == target;
        let changed = editor.changed(&target);
        let ink = rgb(if color_contrast::luminance(color) > 0.18 {
            [0; 3]
        } else {
            [255; 3]
        });
        let hint = format!("{} · {}", target.name(), target.role());
        let press = action(Action::EditColor(target));
        super::workspace::hover_hint(
            mouse_area(
                reshiki::accessibility::button(
                    id,
                    hint.clone(),
                    container(changed.then(|| changed_dot(ink)))
                        .align_right(Length::Fill)
                        .height(Length::Fill),
                )
                .checked(selected)
                .padding(4)
                .width(Length::Fill)
                .height(24)
                .style(move |theme: &iced::Theme, status| button::Style {
                    background: Some(rgb(color).into()),
                    border: Border {
                        color: if selected || matches!(status, button::Status::Hovered) {
                            theme.palette().text
                        } else {
                            Color::from_rgba8(128, 128, 128, 0.45)
                        },
                        width: if selected { 2. } else { 1. },
                        radius: 5.into(),
                    },
                    ..Default::default()
                })
                .on_press(press.clone()),
            )
            .on_right_press(press),
            hint,
            tooltip::Position::Top,
        )
    };
    let label = |label| text(label).size(12).style(super::workspace::muted_text);
    column(
        [(Row::Strong, 0, "+"), (Row::Tint, 1, "−")].map(|(kind, phase, sign)| {
            let mut line = row![label(kind.name()).width(44)]
                .spacing(6)
                .align_y(Alignment::Center);
            for hue in Hue::ALL {
                line = line.push(swatch(
                    Target::Swatch(hue, kind),
                    format!("theme-swatch-{}-{}", hue.name(), kind.name()).to_lowercase(),
                ));
            }
            line.push(
                row![
                    label(if phase == 0 { "Orbital" } else { "" }).width(46),
                    label(sign).width(8),
                    swatch(Target::Phase(phase), format!("theme-phase-{phase}")),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .width(100),
            )
            .into()
        }),
    )
    .spacing(6)
    .into()
}
/// What is being edited, its light and dark colors, and the color editor.
fn color_controls(editor: &Editor, compact: bool) -> Element<'_, Message> {
    let target = &editor.target;
    let mode = editor.mode;
    let changed = editor.changed(target);
    let follows = editor.dark_follows(target);
    let seed = target.seed(&editor.palette, mode);
    let sample: Element<'_, Message> = if let Some(symbol) = target.element() {
        let (ink, background) = editor.colors(symbol, mode);
        container(
            text(symbol)
                .size(17)
                .font(symbol_font(true))
                .color(rgb(ink)),
        )
        .center(40)
        .style(color_chip(background, 7.))
        .into()
    } else {
        container(Space::new())
            .width(40)
            .height(40)
            .style(color_chip(seed, 7.))
            .into()
    };
    let base = if editor.palette.generator.is_some() {
        "generated".into()
    } else {
        editor.palette.base.to_string()
    };
    let match_dark = |label: &'static str| {
        reshiki::accessibility::button(
            "theme-match-dark",
            "Match dark to light",
            text(label).size(12),
        )
        .padding([4, 8])
        .style(crate::appearance::secondary)
        .on_press(action(Action::MatchDark))
    };
    let mut body = column![
        row![
            sample,
            column![
                text(target.name()).size(16),
                text(target.role())
                    .size(12)
                    .style(super::workspace::muted_text),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .push((compact && !follows).then(|| match_dark("Match dark")))
        .spacing(10)
        .align_y(Alignment::Center)
    ]
    .spacing(if compact { 6 } else { 10 });
    if let Some(symbol) = target.element() {
        body = body.push(super::workspace::inspector_tabs([
            (
                "theme-scope-label".into(),
                "Element label",
                matches!(target, Target::Element(_)),
                action(Action::EditColor(Target::Element(symbol.into()))),
            ),
            (
                "theme-scope-tile".into(),
                "Periodic tile",
                matches!(target, Target::Tile(_)),
                action(Action::EditColor(Target::Tile(symbol.into()))),
            ),
        ]));
    }
    body = body.push(
        row![
            text(if changed {
                format!("Edited from {base}")
            } else {
                format!("Original {base} color")
            })
            .size(12)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill)
            .style(super::workspace::muted_text),
            super::workspace::hover_hint(
                reshiki::accessibility::button(
                    "theme-color-revert",
                    format!("Revert {} color", mode.to_string().to_lowercase()),
                    text(format!("Revert {mode}")).size(12)
                )
                .padding([4, 8])
                .style(crate::appearance::secondary)
                .on_press_maybe(editor.can_revert().then(|| action(Action::Revert))),
                "Back to the color you started from, also after switching canvas. A color you chose for the other canvas stays.",
                tooltip::Position::Bottom,
            ),
            reshiki::accessibility::button(
                "theme-color-reset",
                "Reset light and dark color",
                text("Reset").size(12)
            )
            .padding([4, 8])
            .style(crate::appearance::secondary)
            .on_press_maybe(changed.then(|| action(Action::ResetColor))),
        ]
        .spacing(6)
        .height(26)
        .align_y(Alignment::Center),
    );
    body = body.push(
        row(CanvasTheme::ALL.map(|m| {
            let color = target.seed(&editor.palette, m);
            let state = match (m.is_dark(), changed, follows) {
                (true, true, true) => " · auto",
                (true, true, false) => " · manual",
                _ => "",
            };
            let (paper, ink) = (rgb(m.background()), rgb(m.color([0; 3])));
            let selected = mode == m;
            reshiki::accessibility::button(
                format!("theme-edit-{}", m.to_string().to_lowercase()),
                format!(
                    "Edit {} color {}{state}",
                    m.to_string().to_lowercase(),
                    hex(color)
                ),
                row![
                    container(Space::new())
                        .width(22)
                        .height(22)
                        .style(color_chip(color, 5.)),
                    column![
                        text(format!("{m}{state}")).size(12),
                        text(hex(color)).size(11)
                    ]
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .checked(selected)
            .padding([5, 8])
            .width(Length::Fill)
            .style(move |theme: &iced::Theme, _| button::Style {
                background: Some(paper.into()),
                text_color: ink,
                border: Border {
                    color: if selected {
                        crate::appearance::focus_border(theme, paper)
                    } else {
                        crate::appearance::panel_colors(theme).border
                    },
                    width: if selected { 2. } else { 1. },
                    radius: 7.into(),
                },
                ..Default::default()
            })
            .on_press(action(Action::Mode(m)))
            .into()
        }))
        .spacing(8),
    );
    if !compact {
        let row: Element<'_, Message> = if follows {
            text("Dark follows light until you edit it")
                .size(12)
                .style(super::workspace::muted_text)
                .into()
        } else {
            match_dark("Match dark to light").into()
        };
        body = body.push(container(row).center_y(26));
    }
    // A tint is read against the ink on it, other colors against the paper.
    let picker = if matches!(target, Target::Swatch(_, Row::Tint)) {
        editor.color.view_for_tint()
    } else {
        editor.color.view()
    };
    body = body.push(picker.map(|event| action(Action::Color(event))));
    if matches!(target, Target::Swatch(_, Row::Tint))
        && color_contrast::contrast(seed, mode.color([0; 3])) < color_contrast::TEXT_TARGET
    {
        body = body.push(
            column![
                text(format!(
                    "Too {} for labels on this fill. A tint needs 5:1 contrast.",
                    if mode.is_dark() { "light" } else { "dark" }
                ))
                .size(12)
                .style(super::workspace::error_text),
                command(
                    "theme-tint-fix",
                    "Use nearest readable color",
                    "Use nearest readable color",
                    Action::FixTint
                ),
            ]
            .spacing(6),
        );
    }
    if matches!(target, Target::Element(_)) {
        let drawn = target
            .element()
            .map(|symbol| editor.palette.element_color(symbol, mode));
        if let Some(drawn) = drawn.filter(|drawn| *drawn != seed) {
            body = body.push(
                text(format!("Drawn as {} to stay readable at 5:1", hex(drawn)))
                    .size(12)
                    .style(super::workspace::muted_text),
            );
        }
    }
    body.into()
}
/// The generation controls: a reference, its presets, and each canvas's tone.
fn recipe_controls(editor: &Editor) -> Element<'_, Message> {
    let references: Vec<_> = std::iter::once(ReferenceChoice::Jmol)
        .chain(editor.references.iter().map(ReferenceChoice::from))
        .collect();
    let reference = editor
        .recipe
        .reference
        .as_ref()
        .map_or(ReferenceChoice::Jmol, ReferenceChoice::from);
    let mut body = column![
        text("Recolors all elements from a reference. Colors you edited by hand stay.")
            .size(12)
            .style(super::workspace::muted_text),
        text("Reference theme").size(12),
        reshiki::accessibility::select(
            "theme-reference",
            "Reference theme",
            references.clone(),
            reference.to_string(),
            |choice| action(Action::Reference(choice)),
            crate::appearance::pick_list(references, Some(reference), |choice| {
                action(Action::Reference(choice))
            })
            .text_size(13)
            .width(Length::Fill),
        ),
        row![
            super::workspace::hover_hint(
                command(
                    "theme-preset-presentation",
                    "Use Presentation settings",
                    "Presentation",
                    Action::Preset(ColorTheme::Presentation)
                ),
                "Use Presentation settings with Jmol as the reference",
                tooltip::Position::Top
            ),
            super::workspace::hover_hint(
                command(
                    "theme-preset-pastel",
                    "Use Pastel settings",
                    "Pastel",
                    Action::Preset(ColorTheme::Pastel)
                ),
                "Use Pastel settings with Jmol as the reference",
                tooltip::Position::Top
            )
        ]
        .spacing(6),
    ]
    .spacing(10);
    for mode in CanvasTheme::ALL {
        let tone = editor.recipe.tone(mode);
        body = body
            .push(super::workspace::horizontal_line())
            .push(text(format!("{mode} mode")).size(15));
        for (label, value, is_lightness) in [
            ("Lightness", tone.lightness, true),
            ("Color intensity", tone.chroma, false),
        ] {
            let maximum = if is_lightness {
                100.
            } else {
                Tone::MAX_CHROMA_FACTOR * 100.
            };
            body = body
                .push(row![
                    text(label).size(12),
                    Space::new().width(Length::Fill),
                    text(format!("{:.0}%", value * 100.)).size(12)
                ])
                .push(
                    slider(0. ..=maximum, value * 100., move |v| {
                        action(if is_lightness {
                            Action::Lightness(mode, v)
                        } else {
                            Action::Chroma(mode, v)
                        })
                    })
                    .step(1.),
                );
        }
    }
    body.push(text("Lightness: dark → light\nIntensity: 0% gray · 100% reference · 200% twice reference").size(12).style(super::workspace::muted_text))
        .push(text("Very vivid colors may reach the RGB display limit before 200%. Label lightness may shift to keep 5:1 contrast. C and H labels stay neutral.").size(12).style(super::workspace::muted_text))
        .into()
}

#[cfg(test)]
mod tests;
