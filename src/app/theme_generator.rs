//! A draft-only theme workbench: full periodic-table previews and four controls.
use super::{
    App, InspectorTab, Message,
    icons::{Glyph, Icon},
    palettes::PERIODIC_TABLE,
};
use crate::canvas::{DrawingThumbnail, layered::canvas};
use iced::widget::{Space, button, column, container, row, scrollable, slider, text, tooltip};
use iced::{Alignment, Border, Color, Element, Length, Task};
use reshiki::{
    canvas_theme::{CanvasTheme, ColorTheme},
    color_contrast,
    document::{Document, Point},
    palette::{Color as Paint, Hue, Palette, Row},
    theme_files::{self, ThemeFile},
    theme_generator::{Recipe, Reference, Tone},
};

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
fn fresh_id() -> String {
    format!(
        "generated-{:x}",
        iced::time::SystemTime::now()
            .duration_since(iced::time::SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
fn unique_name(name: &str, library: &[ThemeFile]) -> String {
    let mut result = name.to_owned();
    let mut suffix = 2;
    while library.iter().any(|t| t.name == result) {
        result = format!("{name} {suffix}");
        suffix += 1;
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
    OrbitalPhase(CanvasTheme, usize, String),
    ApplyOrbitalPhase(CanvasTheme, usize),
    ResetOrbitalPhases(CanvasTheme),
    Preview(Preview),
    Bold(bool),
    Fill(Hue),
    Element(String),
    Apply,
    Export,
}
pub(super) struct Editor {
    epoch: u64,
    selection: Selection,
    original: ThemeFile,
    template: ThemeFile,
    recipe: Recipe,
    references: Vec<Reference>,
    palette: ThemeFile,
    name: String,
    preview: Preview,
    bold: bool,
    fill: Hue,
    element: String,
    orbital_inputs: OrbitalPhaseInputs,
    /// Whether the theme was imported or changed and not saved since.
    #[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
    edited: bool,
}
struct OrbitalPhaseInputs {
    light: [String; 2],
    dark: [String; 2],
}
impl OrbitalPhaseInputs {
    fn from_theme(theme: &ThemeFile) -> Self {
        Self {
            light: theme.orbital_phases(CanvasTheme::Light).map(hex),
            dark: theme.orbital_phases(CanvasTheme::Dark).map(hex),
        }
    }
    fn mode(&self, mode: CanvasTheme) -> &[String; 2] {
        if mode.is_dark() {
            &self.dark
        } else {
            &self.light
        }
    }
    fn mode_mut(&mut self, mode: CanvasTheme) -> &mut [String; 2] {
        if mode.is_dark() {
            &mut self.dark
        } else {
            &mut self.light
        }
    }
}
impl Editor {
    fn new(doc: &Document, epoch: u64, library: &[ThemeFile]) -> Self {
        let original = ThemeFile::capture(doc);
        let recipe = original
            .generator
            .clone()
            .unwrap_or_else(|| default_recipe(doc.color_theme));
        let mut template = original.clone();
        let selection = if doc.custom_theme.is_none() {
            template.id = fresh_id();
            template.name = unique_name(&format!("{} copy", original.name), library);
            Selection::Builtin(doc.color_theme)
        } else if library.iter().any(|t| t.id == original.id) {
            Selection::Saved {
                id: original.id.clone(),
                name: original.name.clone(),
            }
        } else {
            Selection::Draft
        };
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
        for theme in library.iter().chain(doc.custom_theme.as_deref()) {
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
        let orbital_inputs = OrbitalPhaseInputs::from_theme(&palette);
        Self {
            epoch,
            selection,
            name: template.name.clone(),
            original,
            template,
            recipe,
            references,
            palette,
            preview: Preview::Labels,
            bold: true,
            fill: Hue::Blue,
            element: "N".into(),
            orbital_inputs,
            edited: false,
        }
    }
    /// Whether closing the editor would lose something the user imported or
    /// changed. A theme only opened or picked from the list has nothing to lose.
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
        self.template = theme.clone();
        self.orbital_inputs = OrbitalPhaseInputs::from_theme(&theme);
        self.palette = theme;
        self.selection = selection;
        self.edited = false;
    }
    fn candidate(&self) -> Result<ThemeFile, String> {
        for mode in CanvasTheme::ALL {
            let inputs = self.orbital_inputs.mode(mode);
            for (index, sign) in [(0, "+"), (1, "−")] {
                let raw = inputs.get(index).map(String::as_str).unwrap_or_default();
                if reshiki::palette::parse_color(raw).is_none() {
                    return Err(format!(
                        "{mode} orbital {sign} color is invalid: enter #RRGGBB, rgb(…), or oklch(…)"
                    ));
                }
            }
        }
        let mut theme = self.palette.clone();
        theme.name = self.name.trim().into();
        theme.validate()?;
        Ok(theme)
    }
    fn refresh(&mut self) {
        if let Ok(palette) = self.recipe.generate(&self.template) {
            self.palette = palette;
            for mode in CanvasTheme::ALL {
                if self.palette.palette(mode).orbital_phases.is_none() {
                    *self.orbital_inputs.mode_mut(mode) =
                        self.palette.orbital_phases(mode).map(hex);
                }
            }
        }
    }
    /// Ring interiors use the draft theme's Tint row.
    fn fill_color(&self, hue: Hue, mode: CanvasTheme) -> [u8; 3] {
        Palette::new(self.palette.tones(mode), self.palette.hues, mode).swatch(hue, Row::Tint)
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
fn command(label: &str, message: Action) -> iced::widget::Button<'_, Message> {
    button(text(label).size(12))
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
    content: impl Into<Element<'a, Message>>,
    hint: &'static str,
    event: Action,
    selected: bool,
) -> Element<'a, Message> {
    super::workspace::hover_hint(
        button(container(content).center(Length::Fill))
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
    hint: &'static str,
    event: Action,
    enabled: bool,
) -> Element<'static, Message> {
    super::workspace::hover_hint(
        button(canvas(Glyph(icon, enabled)).width(24).height(24))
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

impl App {
    pub(super) fn review_imported_theme(&mut self, theme: ThemeFile) {
        let Some(editor) = &mut self.theme_library.editor else {
            return;
        };
        if let Err(error) = theme.validate() {
            self.status = error;
            self.error = true;
            return;
        }
        let reference = Reference::capture(&theme);
        editor.references.retain(|r| r.id != reference.id);
        editor.references.push(reference);
        editor.load_theme(theme, Selection::Draft);
        editor.edited = true;
        self.status = "Imported for preview · Save to add it to the library".into();
        self.error = false;
    }
    pub(super) fn theme_generator_action(&mut self, event: Action) -> Task<Message> {
        // Any intervening manager action invalidates an older import dialog.
        self.theme_library.serial = self.theme_library.serial.wrapping_add(1);
        match event {
            Action::Open => {
                self.cancel_join();
                if !self.finish_inline(true) {
                    return Task::none();
                }
                self.status_style_open = false;
                self.theme_library.editor = Some(Editor::new(
                    &self.tab.doc,
                    self.tab.file_epoch,
                    self.theme_library.themes(),
                ));
                self.inspector_tab = InspectorTab::ThemeGenerator;
                self.inspector_open = true;
                self.palette = None;
                self.tab.styles.editor = None;
                self.error = false;
                self.status = "Preview only · Save keeps and applies your theme".into();
            }
            Action::Back => {
                self.theme_library.editor = None;
                self.inspector_tab = InspectorTab::Properties;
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
                    self.status = "Preview only · Save to keep and apply this theme".into();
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
                    }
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
                let candidate = if editor.epoch != self.tab.file_epoch
                    || editor.original != ThemeFile::capture(&self.tab.doc)
                {
                    Err("The document theme changed. Reopen the generator before saving.".into())
                } else {
                    editor.candidate()
                };
                let theme = match candidate {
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
                // Persist first: a failed save must not change the drawing or lose the draft.
                if let Err(error) = self.theme_library.persist(theme.clone()) {
                    self.status = format!("Could not save theme: {error}");
                    self.error = true;
                    return Task::none();
                }
                if self.apply_theme_file(theme.clone()) {
                    let reference = Reference::capture(&theme);
                    let original = ThemeFile::capture(&self.tab.doc);
                    if let Some(editor) = &mut self.theme_library.editor {
                        editor.references.retain(|r| r.id != reference.id);
                        editor.references.push(reference);
                        editor.load_theme(
                            theme.clone(),
                            Selection::Saved {
                                id: theme.id.clone(),
                                name: theme.name.clone(),
                            },
                        );
                        editor.original = original;
                    }
                    if !self.error {
                        self.status = "Theme saved and applied".into();
                    }
                }
            }

            edit => {
                let Some(editor) = &mut self.theme_library.editor else {
                    return Task::none();
                };
                self.error = false;
                // The rest only change what the preview shows.
                editor.edited |= !matches!(
                    edit,
                    Action::Preview(_) | Action::Bold(_) | Action::Fill(_) | Action::Element(_)
                );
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
                    Action::OrbitalPhase(mode, phase, value) if phase < 2 => {
                        if let Some(slot) = editor.orbital_inputs.mode_mut(mode).get_mut(phase) {
                            *slot = value.clone();
                        }
                        if let Some(rgb) = reshiki::palette::parse_color(&value) {
                            let mut phases = editor.palette.orbital_phases(mode);
                            if let Some(target_phase) = phases.get_mut(phase) {
                                *target_phase = rgb;
                            }
                            let stored = phases.map(theme_files::ColorValue::Rgb);
                            for target in [&mut editor.template, &mut editor.palette] {
                                let palette = if mode.is_dark() {
                                    &mut target.dark
                                } else {
                                    &mut target.light
                                };
                                palette.orbital_phases = Some(stored.clone());
                            }
                        }
                    }
                    Action::ApplyOrbitalPhase(mode, phase) if phase < 2 => {
                        let raw = editor
                            .orbital_inputs
                            .mode(mode)
                            .get(phase)
                            .cloned()
                            .unwrap_or_default();
                        if let Some(rgb) = reshiki::palette::parse_color(&raw) {
                            let mut phases = editor.palette.orbital_phases(mode);
                            if let Some(target_phase) = phases.get_mut(phase) {
                                *target_phase = rgb;
                            }
                            let stored = phases.map(theme_files::ColorValue::Rgb);
                            for target in [&mut editor.template, &mut editor.palette] {
                                let palette = if mode.is_dark() {
                                    &mut target.dark
                                } else {
                                    &mut target.light
                                };
                                palette.orbital_phases = Some(stored.clone());
                            }
                            if let Some(slot) = editor.orbital_inputs.mode_mut(mode).get_mut(phase)
                            {
                                *slot = hex(rgb);
                            }
                        } else {
                            self.error = true;
                            self.status =
                                "Enter a color such as #3A78BD, rgb(58 120 189), or oklch(…)"
                                    .into();
                        }
                    }
                    Action::ResetOrbitalPhases(mode) => {
                        for target in [&mut editor.template, &mut editor.palette] {
                            let palette = if mode.is_dark() {
                                &mut target.dark
                            } else {
                                &mut target.light
                            };
                            palette.orbital_phases = None;
                        }
                        *editor.orbital_inputs.mode_mut(mode) =
                            editor.palette.orbital_phases(mode).map(hex);
                    }
                    Action::Preview(preview) => editor.preview = preview,
                    Action::Bold(bold) => editor.bold = bold,
                    Action::Fill(fill) => editor.fill = fill,
                    Action::Element(element)
                        if reshiki::editing::ELEMENTS.contains(&element.as_str()) =>
                    {
                        editor.element = element
                    }
                    _ => {}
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
        let mut choices: Vec<_> = ColorTheme::ALL
            .into_iter()
            .map(Selection::Builtin)
            .collect();
        choices.extend(
            self.theme_library
                .themes()
                .iter()
                .map(|t| Selection::Saved {
                    id: t.id.clone(),
                    name: t.name.clone(),
                }),
        );
        if editor.selection == Selection::Draft {
            choices.push(Selection::Draft);
        }
        choices.push(Selection::New);
        let can_delete = matches!(&editor.selection, Selection::Saved { id, .. } if self.theme_library.themes().iter().any(|t| t.id == *id));
        let controls = row![
            command("‹ Back to drawing", Action::Back),
            text("Themes").size(20),
            crate::appearance::pick_list(choices, Some(editor.selection.clone()), |s| action(
                Action::Select(s)
            ))
            .width(220)
            .text_size(13),
            icon_control(
                Icon::Trash,
                if can_delete {
                    "Delete saved theme from library"
                } else {
                    "Only saved custom themes can be deleted"
                },
                Action::Delete,
                can_delete
            ),
            Space::new().width(Length::Fill),
            preview_control(
                text("B").size(18).font(iced::Font {
                    weight: iced::font::Weight::Bold,
                    ..iced::Font::with_name(reshiki::style::ui_font_family())
                }),
                "Bold preview symbols",
                Action::Bold(!editor.bold),
                editor.bold,
            ),
            icon_control(
                Icon::Import,
                "Import theme for preview",
                Action::Import,
                true
            ),
            icon_control(
                Icon::Save,
                "Save theme to library and apply to drawing",
                Action::Apply,
                valid
            ),
            icon_control(Icon::Export, "Export theme…", Action::Export, valid),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let mut tables = column![].spacing(18);
        for mode in CanvasTheme::ALL {
            tables = tables.push(self.theme_table(editor, mode));
        }
        tables = tables.push(
            text("Light and dark previews · Select an element to inspect its contrast")
                .size(11)
                .style(super::workspace::muted_text),
        );
        column![
            container(controls)
                .padding([14, 20])
                .style(super::workspace::panel),
            row![
                scrollable(container(tables).padding(20))
                    .id("theme-preview")
                    .width(Length::Fill)
                    .height(Length::Fill),
                container(self.theme_generator_panel())
                    .width(310)
                    .height(Length::Fill)
                    .style(super::workspace::panel)
            ]
            .height(Length::Fill),
        ]
        .height(Length::Fill)
        .into()
    }
    fn theme_table<'a>(&self, editor: &'a Editor, mode: CanvasTheme) -> Element<'a, Message> {
        let paper = rgb(mode.background());
        let foreground = rgb(mode.color([0; 3]));
        let mut molecule = preview_molecule();
        molecule.canvas_theme = mode;
        let _ = editor.palette.clone().apply(&mut molecule);
        if editor.preview == Preview::Rings {
            let ids = molecule.all_ids();
            reshiki::ring_fills::apply(
                &mut molecule,
                &ids,
                Some(Paint::Palette(editor.fill, Row::Tint)),
            );
        }
        let [pos_phase, neg_phase] = editor.palette.orbital_phases(mode);
        let phase_dot = |c: [u8; 3]| {
            container(Space::new().width(14).height(14)).style(move |_| container::Style {
                background: Some(rgb(c).into()),
                border: Border {
                    color: foreground.scale_alpha(0.35),
                    width: 1.,
                    radius: 7.into(),
                },
                ..Default::default()
            })
        };
        let mut body = column![
            row![
                column![
                    text(format!("{mode} · {}", editor.preview))
                        .size(17)
                        .color(foreground),
                    row![
                        text("Orbitals:")
                            .size(11)
                            .color(foreground.scale_alpha(0.75)),
                        phase_dot(pos_phase),
                        text("+").size(11).color(foreground),
                        phase_dot(neg_phase),
                        text("−").size(11).color(foreground),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                ]
                .spacing(4),
                Space::new().width(Length::Fill),
                canvas(DrawingThumbnail(molecule)).width(150).height(100),
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(5);
        for symbols in PERIODIC_TABLE {
            let mut cells = row![].spacing(4);
            for symbol in symbols.split_whitespace() {
                if symbol == "." {
                    cells = cells.push(Space::new().width(Length::Fill).height(46));
                    continue;
                }
                let (ink, bg) = editor.colors(symbol, mode);
                let number = reshiki::editing::ELEMENTS
                    .iter()
                    .position(|e| *e == symbol)
                    .map_or(0, |i| i + 1);
                let selected = editor.element == symbol;
                let symbol_font = iced::Font {
                    weight: if editor.bold {
                        iced::font::Weight::Bold
                    } else {
                        iced::font::Weight::Normal
                    },
                    ..iced::Font::with_name(reshiki::style::ui_font_family())
                };
                let label = column![
                    text(number.to_string()).size(9),
                    text(symbol).size(16).font(symbol_font)
                ]
                .spacing(1)
                .width(Length::Fill)
                .align_x(Alignment::Center);
                cells = cells.push(
                    button(label)
                        .padding(2)
                        .width(Length::Fill)
                        .height(46)
                        .on_press(action(Action::Element(symbol.into())))
                        .style(move |_, status| button::Style {
                            text_color: rgb(ink),
                            background: Some(rgb(bg).into()),
                            border: Border {
                                color: rgb(ink),
                                width: if selected || matches!(status, button::Status::Hovered) {
                                    1.5
                                } else {
                                    0.
                                },
                                radius: 5.into(),
                            },
                            ..Default::default()
                        }),
                );
            }
            body = body.push(cells);
        }
        let (ink, bg) = editor.colors(&editor.element, mode);
        let role = if matches!(editor.preview, Preview::Colors | Preview::Tiles) {
            "Symbol / tile"
        } else {
            "Label / background"
        };
        body = body.push(super::workspace::hover_hint(
            text(format!(
                "{}   {} on {}   ·   {role} {:.2}:1",
                editor.element,
                hex(ink),
                hex(bg),
                color_contrast::contrast(ink, bg)
            ))
            .size(11)
            .color(foreground),
            "Contrast measures brightness separation: 1:1 is identical, 21:1 is black and white. Small text needs at least 4.5:1; automatic canvas labels target 5:1.",
            tooltip::Position::Top,
        ));
        container(body)
            .padding(16)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(paper.into()),
                border: Border {
                    color: Color::from_rgb8(120, 130, 130),
                    width: 0.5,
                    radius: 10.into(),
                },
                ..Default::default()
            })
            .into()
    }
    pub(super) fn theme_generator_panel(&self) -> Element<'_, Message> {
        let Some(editor) = &self.theme_library.editor else {
            return command("Manage themes…", Action::Open).into();
        };
        let mut body = column![
            text("Make it yours").size(19),
            text("Choose a reference. Adjust its lightness and color intensity.")
                .size(12)
                .style(super::workspace::muted_text),
            row![
                preview_control(
                    text("N").size(17),
                    "Element labels",
                    Action::Preview(Preview::Labels),
                    editor.preview == Preview::Labels
                ),
                preview_control(
                    canvas(Glyph(Icon::ColorTiles(false), true))
                        .width(24)
                        .height(24),
                    "Color tiles",
                    Action::Preview(Preview::Colors),
                    editor.preview == Preview::Colors
                ),
                preview_control(
                    canvas(Glyph(Icon::ColorTiles(true), true))
                        .width(24)
                        .height(24),
                    "Interface tiles",
                    Action::Preview(Preview::Tiles),
                    editor.preview == Preview::Tiles
                ),
                preview_control(
                    canvas(Glyph(Icon::Ring(6, false), true))
                        .width(24)
                        .height(24),
                    "Labels on ring fills",
                    Action::Preview(Preview::Rings),
                    editor.preview == Preview::Rings
                ),
            ]
            .spacing(6),
            text(editor.preview.to_string())
                .size(12)
                .style(super::workspace::muted_text),
        ]
        .spacing(12);
        if editor.preview == Preview::Rings {
            let fills = [Hue::Blue, Hue::Teal, Hue::Red, Hue::Purple, Hue::Amber].map(|hue| {
                let color = editor.fill_color(hue, CanvasTheme::Light);
                preview_control(
                    container(Space::new().width(18).height(18)).style(move |_| container::Style {
                        background: Some(rgb(color).into()),
                        border: Border {
                            radius: 4.into(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                    hue.name(),
                    Action::Fill(hue),
                    editor.fill == hue,
                )
            });
            body = body.push(row(fills).spacing(5));
        }
        if matches!(editor.selection, Selection::Builtin(_)) {
            body = body.push(
                text("Built-in theme · Save creates a custom copy.")
                    .size(11)
                    .style(super::workspace::muted_text),
            );
        }
        if editor.selection == Selection::Draft
            && let Some(existing) = self
                .theme_library
                .themes()
                .iter()
                .find(|t| t.id == editor.palette.id)
        {
            body = body.push(
                text(format!(
                    "Save will update {} in your library.",
                    existing.name
                ))
                .size(11)
                .style(super::workspace::muted_text),
            );
        }
        if editor.palette.generator.is_none() {
            body = body.push(
                text("Original palette shown. Adjust a generation control to create new colors.")
                    .size(11)
                    .style(super::workspace::muted_text),
            );
        }
        body = body.push(
            column![
                text("Theme name").size(12),
                crate::appearance::text_input("My theme", &editor.name)
                    .on_input(|v| action(Action::Name(v)))
                    .padding(8)
                    .size(13),
                text("Reference theme").size(12),
                crate::appearance::pick_list(
                    std::iter::once(ReferenceChoice::Jmol)
                        .chain(editor.references.iter().map(ReferenceChoice::from))
                        .collect::<Vec<_>>(),
                    Some(
                        editor
                            .recipe
                            .reference
                            .as_ref()
                            .map_or(ReferenceChoice::Jmol, ReferenceChoice::from)
                    ),
                    |choice| action(Action::Reference(choice)),
                )
                .text_size(13)
                .width(Length::Fill),
                row![
                    super::workspace::hover_hint(
                        command("Presentation", Action::Preset(ColorTheme::Presentation)),
                        "Use Presentation settings with Jmol as the reference",
                        tooltip::Position::Top
                    ),
                    super::workspace::hover_hint(
                        command("Pastel", Action::Preset(ColorTheme::Pastel)),
                        "Use Pastel settings with Jmol as the reference",
                        tooltip::Position::Top
                    )
                ]
                .spacing(6),
            ]
            .spacing(12),
        );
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
            let [pos_rgb, neg_rgb] = editor.palette.orbital_phases(mode);
            let [pos_input, neg_input] = editor.orbital_inputs.mode(mode);
            let custom_phases = editor.palette.palette(mode).orbital_phases.is_some()
                || reshiki::palette::parse_color(pos_input).is_none()
                || reshiki::palette::parse_color(neg_input).is_none();
            let phase_field = |phase: usize, sign: &'static str, c: [u8; 3], val: &str| {
                row![
                    container(Space::new().width(16).height(16)).style(move |_| container::Style {
                        background: Some(rgb(c).into()),
                        border: Border {
                            color: Color::from_rgba8(128, 128, 128, 0.45),
                            width: 1.,
                            radius: 4.into(),
                        },
                        ..Default::default()
                    }),
                    text(sign).size(12).width(10),
                    crate::appearance::text_input("#RRGGBB", val)
                        .on_input(move |v| action(Action::OrbitalPhase(mode, phase, v)))
                        .on_submit(action(Action::ApplyOrbitalPhase(mode, phase)))
                        .padding([4, 6])
                        .size(11)
                        .width(Length::Fill),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
            };
            let mut phase_header = row![
                text("Orbital phases").size(12),
                Space::new().width(Length::Fill)
            ]
            .align_y(Alignment::Center);
            if custom_phases {
                phase_header = phase_header.push(
                    button(text("Reset").size(11))
                        .padding([2, 6])
                        .style(crate::appearance::secondary)
                        .on_press(action(Action::ResetOrbitalPhases(mode))),
                );
            }
            body = body.push(phase_header).push(
                row![
                    phase_field(0, "+", pos_rgb, pos_input),
                    phase_field(1, "−", neg_rgb, neg_input),
                ]
                .spacing(8),
            );
        }
        body = body.push(text("Lightness: dark → light\nIntensity: 0% gray · 100% reference chroma · 200% twice reference chroma").size(11).style(super::workspace::muted_text))
            .push(text("Very vivid colors may reach the RGB display limit before 200%.").size(11).style(super::workspace::muted_text))
            .push(text("Contrast: 4.5:1 minimum for small text. Canvas labels aim for 5:1 and may adjust lightness to stay readable.").size(11).style(super::workspace::muted_text));
        body = body.push(super::workspace::horizontal_line())
            .push(text("Generation formula · OKLCH").size(13))
            .push(text("Reference RGB → OKLCH\nL = lightness / 100\nC = reference C × intensity / 100\nh = reference h").size(12))
            .push(text(format!("Light: L = {:.2}, C = reference C × {:.2}\nDark: L = {:.2}, C = reference C × {:.2}",
                editor.recipe.light.lightness, editor.recipe.light.chroma, editor.recipe.dark.lightness, editor.recipe.dark.chroma)).size(11).style(super::workspace::muted_text))
            .push(text("Each mode uses its matching reference palette, with separate seeds for labels and interface tiles. C and H labels stay neutral. RGB conversion reduces chroma if needed; the contrast check can then adjust label lightness.").size(11).style(super::workspace::muted_text));
        let candidate = editor.candidate();
        let mut footer = column![].spacing(8);
        if let Err(error) = &candidate {
            footer = footer.push(text(error.clone()).size(11));
        }
        if self.error {
            footer = footer.push(text(&self.status).size(11));
        }
        if !self.error {
            footer = footer.push(
                text(&self.status)
                    .size(11)
                    .style(super::workspace::muted_text),
            );
        }
        container(
            column![
                scrollable(container(body).padding(iced::Padding {
                    right: 14.,
                    ..Default::default()
                }))
                .height(Length::Fill),
                footer
            ]
            .spacing(14),
        )
        .padding(18)
        .height(Length::Fill)
        .into()
    }
}

#[cfg(test)]
mod tests;
