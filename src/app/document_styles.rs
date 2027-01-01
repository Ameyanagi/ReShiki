use super::{
    App, InspectorTab, Message,
    icons::{Glyph, Icon},
};
use crate::canvas::{DrawingThumbnail, layered::canvas};
use iced::widget::{
    Space, button, checkbox, column, combo_box, container, row, scrollable, text, tooltip,
};
use iced::{Alignment, Element, Length, Task};
use reshiki::{
    document_styles::Preset,
    style::{
        DrawingStyle, HydrogenIsotopes,
        units::{self, Dimension, Unit},
    },
};

fn command(label: &str) -> iced::widget::Button<'_, Message> {
    button(text(label).size(12))
        .padding([7, 9])
        .style(crate::appearance::secondary)
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Bond,
    FontSize,
    Line,
    Bold,
    Margin,
    Hash,
    Spacing,
    Crossing,
}
impl Field {
    fn dimension(self) -> Option<Dimension> {
        Some(match self {
            Self::Bond => Dimension::Bond,
            Self::Line => Dimension::Line,
            Self::Bold => Dimension::Bold,
            Self::Margin => Dimension::Margin,
            Self::Crossing => Dimension::Crossing,
            Self::Hash => Dimension::Hash,
            Self::FontSize | Self::Spacing => return None,
        })
    }
    fn label(self, unit: Unit) -> String {
        if let Some(dimension) = self.dimension() {
            format!("{} ({unit})", dimension.name())
        } else {
            match self {
                Self::FontSize => "Label size (pt)",
                _ => "Bond spacing (%)",
            }
            .into()
        }
    }
    fn format(self, value: f32, unit: Unit) -> String {
        if self.dimension().is_some() {
            units::format(value, unit)
        } else {
            value.to_string()
        }
    }
    fn parse(self, text: &str, unit: Unit) -> Result<f32, String> {
        let value = if self == Self::Spacing {
            text.trim()
                .parse::<f32>()
                .map_err(|_| "Enter a number for bond spacing (%).".to_string())?
        } else {
            let parsed = units::parse(
                text,
                if self == Self::FontSize {
                    Unit::Points
                } else {
                    unit
                },
            )
            .map_err(|error| format!("{}: {error}", self.label(unit)))?;
            if self == Self::FontSize && parsed.unit != Unit::Points {
                return Err("Label size uses pt; enter a bare number or add pt.".into());
            }
            parsed.points
        };
        self.validate(value, unit)?;
        Ok(value)
    }
    fn validate(self, value: f32, unit: Unit) -> Result<(), String> {
        if let Some(dimension) = self.dimension() {
            return dimension.validate(value, unit);
        }
        let (min, max, suffix) = if self == Self::FontSize {
            (4., 144., "pt")
        } else {
            (5., 40., "%")
        };
        if value.is_finite() && (min..=max).contains(&value) {
            Ok(())
        } else {
            Err(format!(
                "{} must be between {min} and {max} {suffix}.",
                self.label(unit)
            ))
        }
    }
}

/// `accepted` is never reconstructed from rounded display text. While typing,
/// candidate() reads a provisional value without accepting or applying it.
struct Input {
    text: String,
    rendered: String,
    accepted: f32,
}
impl Input {
    fn new(field: Field, value: f32, unit: Unit) -> Self {
        let text = field.format(value, unit);
        Self {
            rendered: text.clone(),
            text,
            accepted: value,
        }
    }
    fn value(&self, field: Field, unit: Unit) -> Result<f32, String> {
        if self.text == self.rendered {
            field.validate(self.accepted, unit)?;
            Ok(self.accepted)
        } else {
            field.parse(&self.text, unit)
        }
    }
    fn accept(&mut self, field: Field, value: f32, unit: Unit) {
        *self = Self::new(field, value, unit);
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Journal(Preset),
    /// A style from the user's library, by name.
    Saved(String),
    Custom,
    Details,
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Journal(Preset::Jacs) => f.write_str("JACS"),
            Self::Journal(preset) => preset.fmt(f),
            Self::Saved(name) => f.write_str(&crate::appearance::saved_style_label(name)),
            Self::Custom => f.write_str("Custom"),
            Self::Details => f.write_str("Manage styles…"),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFormat {
    Native,
    Cds,
}
impl SaveFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Native => "reshiki-style",
            Self::Cds => "cds",
        }
    }
}
impl std::fmt::Display for SaveFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Native => "ReShiki style",
            Self::Cds => "ChemDraw CDS",
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WedgeChoice {
    One,
    Pair,
}
impl std::fmt::Display for WedgeChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::One => "one wedge",
            Self::Pair => "wedge + hash pair",
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownAlkeneChoice {
    Crossed,
    Wavy,
}
impl std::fmt::Display for UnknownAlkeneChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Crossed => "Crossed",
            Self::Wavy => "Wavy substituent bond (IUPAC)",
        })
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Cancel,
    Apply,
    Preset(Preset),
    Custom,
    /// Start the draft from a saved style.
    SavedStyle(String),
    /// Save the draft under its name in the library, or replace that style.
    SaveStyle,
    /// Give the chosen saved style the draft's name.
    RenameStyle,
    DeleteStyle,
    Source(Preset),
    Name(String),
    Font(String),
    ChargeBeforeRadical(bool),
    HydrogenIsotopes(HydrogenIsotopes),
    Input(Field, String),
    CommitField(Field),
    DisplayUnit(Unit),
    Advanced(bool),
    CenterChainDoubleBonds(bool),
    TwoWedgeStereocentres(bool),
    RingFusionHydrogens(bool),
    WavyUnknownAlkenes(bool),
    Matching(bool),
    Scale(bool),
    Load,
    Save(SaveFormat),
    ExportMenu(bool),
    Loaded(u64, u64, Result<Option<DrawingStyle>, String>),
    Saved(Result<bool, String>),
}
#[derive(Default)]
pub struct State {
    pub editor: Option<Editor>,
    serial: u64,
}
pub struct Editor {
    font_options: iced::widget::combo_box::State<String>,
    original: DrawingStyle,
    base: DrawingStyle,
    epoch: u64,
    /// The saved style the draft started from, for Rename and Delete.
    saved: Option<String>,
    name: String,
    font: String,
    charge_before_radical: bool,
    hydrogen_isotopes: HydrogenIsotopes,
    inputs: Vec<(Field, Input)>,
    display_unit: Unit,
    unit_notice: Option<String>,
    /// Preserve deliberate Apply semantics even if the candidate equals the
    /// original (matching overrides can still be normalized).
    apply_semantics_requested: bool,
    advanced: bool,
    center_chain_double_bonds: bool,
    two_wedge_stereocentres: bool,
    ring_fusion_hydrogens: bool,
    wavy_unknown_alkenes: bool,
    export_menu: bool,
    matching: bool,
    scale: bool,
}
impl Editor {
    fn new(style: &DrawingStyle, epoch: u64, unit: Unit) -> Self {
        let mut editor = Self {
            font_options: iced::widget::combo_box::State::new(
                reshiki::style::font_families()
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
            ),
            original: style.clone(),
            base: style.clone(),
            epoch,
            saved: None,
            name: String::new(),
            font: String::new(),
            charge_before_radical: false,
            hydrogen_isotopes: HydrogenIsotopes::Auto,
            inputs: vec![],
            display_unit: unit,
            unit_notice: None,
            apply_semantics_requested: false,
            advanced: false,
            center_chain_double_bonds: style.center_chain_double_bonds,
            two_wedge_stereocentres: style.two_wedge_stereocentres,
            ring_fusion_hydrogens: style.ring_fusion_hydrogens,
            wavy_unknown_alkenes: style.wavy_unknown_alkenes,
            export_menu: false,
            matching: true,
            scale: false,
        };
        editor.set(style);
        editor
    }
    fn set(&mut self, style: &DrawingStyle) {
        self.base = style.clone();
        self.name = style.name.clone();
        self.font = style.font_family.clone();
        self.center_chain_double_bonds = style.center_chain_double_bonds;
        self.two_wedge_stereocentres = style.two_wedge_stereocentres;
        self.ring_fusion_hydrogens = style.ring_fusion_hydrogens;
        self.wavy_unknown_alkenes = style.wavy_unknown_alkenes;
        self.charge_before_radical = style.charge_before_radical;
        self.hydrogen_isotopes = style.hydrogen_isotopes;
        self.unit_notice = None;
        self.inputs = [
            (Field::FontSize, style.font_size_pt),
            (Field::Bond, style.bond_length_pt),
            (Field::Line, style.line_width_pt),
            (Field::Bold, style.bold_width_pt),
            (Field::Margin, style.margin_width_pt),
            (Field::Hash, style.hash_spacing_pt),
            (Field::Spacing, style.bond_spacing_ratio * 100.),
            (Field::Crossing, style.crossing_clearance_pt),
        ]
        .into_iter()
        .map(|(field, n)| (field, Input::new(field, n, self.display_unit)))
        .collect();
    }
    /// An imported name can have surrounding spaces, which stay until edited.
    fn draft_name(&self) -> &str {
        if self.name == self.base.name {
            &self.name
        } else {
            self.name.trim()
        }
    }
    fn candidate(&self) -> Result<DrawingStyle, String> {
        let mut style = self.base.clone();
        style.two_wedge_stereocentres = self.two_wedge_stereocentres;
        style.ring_fusion_hydrogens = self.ring_fusion_hydrogens;
        style.wavy_unknown_alkenes = self.wavy_unknown_alkenes;
        // Imported styles can contain surrounding whitespace. Preserve an
        // untouched string exactly, just as we preserve untouched dimensions.
        style.name = self.draft_name().into();
        if self.font != self.base.font_family {
            style.font_family = self.font.trim().into();
        }
        style.center_chain_double_bonds = self.center_chain_double_bonds;
        style.charge_before_radical = self.charge_before_radical;
        style.hydrogen_isotopes = self.hydrogen_isotopes;
        for (field, input) in &self.inputs {
            let value = input.value(*field, self.display_unit)?;
            if let Some(dimension) = field.dimension() {
                // Preserve imported/native derived coordinates exactly for an
                // unchanged point value, even within validation tolerance.
                if value.to_bits() != dimension.get(&style).to_bits() {
                    dimension.set(&mut style, value);
                }
                continue;
            }
            match field {
                Field::FontSize => style.font_size_pt = value,
                Field::Spacing if value != style.bond_spacing_ratio * 100. => {
                    style.bond_spacing_ratio = value / 100.
                }
                _ => {}
            }
        }
        style.validate()?;
        Ok(style)
    }

    fn change_unit(&mut self, unit: Unit) -> Result<(), String> {
        if self.display_unit == unit {
            self.unit_notice = None;
            return Ok(());
        }
        // Preflight the whole conversion before touching any text or value.
        let values = self
            .inputs
            .iter()
            .filter(|(field, _)| field.dimension().is_some())
            .map(|(field, input)| input.value(*field, self.display_unit))
            .collect::<Result<Vec<_>, _>>()?;
        for ((field, input), value) in self
            .inputs
            .iter_mut()
            .filter(|(field, _)| field.dimension().is_some())
            .zip(values)
        {
            input.accept(*field, value, unit);
        }
        self.display_unit = unit;
        self.unit_notice = None;
        Ok(())
    }

    fn commit_field(&mut self, field: Field) -> Result<(), String> {
        if let Some((_, input)) = self.inputs.iter_mut().find(|(f, _)| *f == field) {
            let value = input.value(field, self.display_unit)?;
            input.accept(field, value, self.display_unit);
        }
        Ok(())
    }

    fn mark_custom(&mut self) {
        self.apply_semantics_requested = true;
    }

    /// Whether anything was chosen or typed, valid or not, since it opened.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) fn edited(&self) -> bool {
        self.apply_semantics_requested
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_link(url: &str) -> Result<(), String> {
    open::that(url).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn open_link(url: &str) -> Result<(), String> {
    crate::web::open_url(url)
}

pub(super) async fn pick_import() -> Result<Option<DrawingStyle>, String> {
    let filter = (
        "Drawing styles and ChemDraw stationery",
        &[
            "reshiki-style",
            "moruno-style",
            "json",
            "cds",
            "cdx",
            "cdxml",
        ][..],
    );
    let Some(file) = super::files::pick("Load drawing style", Some(filter), false, |_| {
        reshiki::exchange::LIMIT as u64
    })
    .await?
    .pop() else {
        return Ok(None);
    };
    reshiki::task::spawn_blocking(move || {
        reshiki::document_styles::load_bytes(&file.path, file.contents)
    })
    .await
    .map_err(|e| e.to_string())?
    .map(Some)
}

impl App {
    /// Hidden invalid drafts retain their original unit context. Retry only at
    /// a deliberate boundary, never halfway through typing a number.
    pub(super) fn sync_drawing_style_unit(&mut self) {
        let preferred = self.appearance.drawing_style_unit;
        if let Some(editor) = &mut self.tab.styles.editor
            && editor.change_unit(preferred).is_err()
        {
            editor.unit_notice = Some(format!(
                "This draft still uses {}. Finish the dimension and press Enter to use {preferred}.",
                editor.display_unit
            ));
        }
    }

    pub(super) fn quick_drawing_style(&mut self, choice: Choice) -> Task<Message> {
        match choice {
            Choice::Details | Choice::Custom => {
                let task = self.drawing_style_action(Action::Open);
                if choice == Choice::Custom
                    && let Some(editor) = &mut self.tab.styles.editor
                {
                    editor.apply_semantics_requested = true;
                    editor.name = "Custom".into();
                }
                task
            }
            Choice::Journal(preset) => {
                self.apply_quick_style(preset.style(), &preset.to_string());
                Task::none()
            }
            Choice::Saved(name) => {
                if let Some(style) = self.style_library.get(&name).cloned() {
                    self.apply_quick_style(style, &name);
                }
                Task::none()
            }
        }
    }

    fn apply_quick_style(&mut self, style: DrawingStyle, name: &str) {
        self.cancel_join();
        if !self.finish_inline(true) {
            return;
        }
        match reshiki::document_styles::apply(&self.tab.doc, style, true, true) {
            Ok(doc) => {
                let before = self.tab.doc.clone();
                self.tab.doc = doc;
                self.error = false;
                self.changed(before);
                self.tab.styles.editor = None;
                if self.inspector_tab == InspectorTab::DrawingStyle {
                    self.inspector_tab = InspectorTab::Properties;
                }
                if !self.error {
                    self.status = format!("{name} applied");
                    self.remember_drawing_style();
                }
            }
            Err(error) => {
                self.status = error;
                self.error = true;
            }
        }
    }

    /// The built-in and saved styles, for the status bar and the sidebar.
    pub(super) fn style_choices(&self) -> Vec<Choice> {
        Preset::ALL
            .into_iter()
            .map(Choice::Journal)
            .chain(
                self.style_library
                    .styles()
                    .map(|style| Choice::Saved(style.name.clone())),
            )
            .collect()
    }

    /// The built-in or saved style equal to `style`, or Custom.
    pub(super) fn style_choice(&self, style: &DrawingStyle) -> Choice {
        if let Some(preset) = Preset::ALL.into_iter().find(|p| p.style() == *style) {
            return Choice::Journal(preset);
        }
        self.style_library
            .styles()
            .find(|saved| *saved == style)
            .map_or(Choice::Custom, |saved| Choice::Saved(saved.name.clone()))
    }

    /// Save, rename or delete a library style. The drawing does not change.
    fn style_library_action(&mut self, action: Action) {
        let Some(editor) = &self.tab.styles.editor else {
            return;
        };
        let saved = editor.saved.clone();
        let name = editor.draft_name().to_owned();
        self.error = false;
        let result = match (action, saved) {
            (Action::SaveStyle, _) => editor.candidate().and_then(|style| {
                let name = style.name.clone();
                self.save_style(style)?;
                Ok((format!("{name} saved to your styles"), Some(name)))
            }),
            (Action::RenameStyle, Some(old)) => self
                .rename_style(&old, &name)
                .map(|()| (format!("{old} renamed to {name}"), Some(name))),
            (Action::DeleteStyle, Some(old)) if old == name => self.delete_style(&old).map(|()| {
                (
                    format!("{old} deleted · Drawings that use it keep it"),
                    None,
                )
            }),
            _ => return,
        };
        match result {
            Ok((status, saved)) => {
                if let Some(editor) = &mut self.tab.styles.editor {
                    editor.saved = saved;
                }
                // A failed save of the preferences has its own message.
                if !self.error {
                    self.status = status;
                }
            }
            Err(error) => {
                self.status = error;
                self.error = true;
            }
        }
    }

    fn remember_drawing_style(&mut self) {
        self.appearance.last_drawing_style = Some(self.tab.doc.drawing_style.clone());
        self.save_preference(
            super::settings_page::Section::Appearance,
            "last drawing style",
        );
    }

    pub(super) fn sync_drawing_defaults(&mut self) {
        let style = &self.tab.doc.drawing_style;
        self.tab.bond_drawing.length = style.bond_length_world;
        self.tab.drawing_length_input = style.bond_length_pt.to_string();
        self.tab.caption_format = reshiki::typography::TextFormat {
            style: style.text_style(),
            ..Default::default()
        };
        self.tab.caption_target = None;
        self.tab.graphic_style.width_pt = style.line_width_pt;
        self.tab.graphic_width_input = style.line_width_pt.to_string();
        self.tab.arrows.style.width_pt = style.line_width_pt;
        self.tab
            .arrows
            .refresh_inputs(&reshiki::palette::Palette::of(&self.tab.doc));
        self.sync_style_inputs();
    }

    pub(super) fn drawing_style_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Source(preset) => {
                if let Some(url) = preset.source_url()
                    && let Err(error) = open_link(url)
                {
                    self.status = format!("Could not open publisher instructions: {error}");
                    self.error = true;
                }
            }
            Action::Open => {
                self.cancel_join();
                if !self.finish_inline(true) {
                    return Task::none();
                }
                self.status_style_open = false;
                self.tab.styles.serial = self.tab.styles.serial.wrapping_add(1);
                let mut editor = Editor::new(
                    &self.tab.doc.drawing_style,
                    self.tab.file_epoch,
                    self.appearance.drawing_style_unit,
                );
                if let Choice::Saved(name) = self.style_choice(&self.tab.doc.drawing_style) {
                    editor.saved = Some(name);
                }
                self.tab.styles.editor = Some(editor);
                self.inspector_tab = InspectorTab::DrawingStyle;
                self.inspector_open = true;
                self.palette = None;
            }
            Action::Cancel => {
                self.tab.styles.editor = None;
                self.inspector_tab = InspectorTab::Properties;
            }
            Action::Apply => {
                let Some(editor) = &self.tab.styles.editor else {
                    return Task::none();
                };
                let result = if editor.epoch != self.tab.file_epoch
                    || editor.original != self.tab.doc.drawing_style
                {
                    Err("The document style changed. Reopen Drawing style before applying.".into())
                } else {
                    editor.candidate().and_then(|style| {
                        if !editor.apply_semantics_requested && style == self.tab.doc.drawing_style
                        {
                            return Ok(None);
                        }
                        reshiki::document_styles::apply(
                            &self.tab.doc,
                            style,
                            editor.matching,
                            editor.scale,
                        )
                        .map(Some)
                    })
                };
                match result {
                    Ok(None) => {
                        self.tab.styles.editor = None;
                        self.inspector_tab = InspectorTab::Properties;
                        self.status = "Drawing style unchanged".into();
                        self.error = false;
                    }
                    Ok(Some(doc)) => {
                        let before = self.tab.doc.clone();
                        self.tab.doc = doc;
                        self.error = false;
                        self.changed(before);
                        if !self.error {
                            self.tab.styles.editor = None;
                            self.inspector_tab = InspectorTab::Properties;
                            self.status = "Drawing style applied".into();
                            self.remember_drawing_style();
                        }
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
            }
            Action::DisplayUnit(unit) => {
                let Some(editor) = &mut self.tab.styles.editor else {
                    return Task::none();
                };
                if let Err(error) = editor.change_unit(unit) {
                    editor.unit_notice = Some(format!("Units unchanged. {error}"));
                    return Task::none();
                }
                self.appearance.drawing_style_unit = unit;
                self.save_preference(super::settings_page::Section::Drawing, "dimension unit");
            }
            Action::CommitField(field) => {
                let Some(editor) = &mut self.tab.styles.editor else {
                    return Task::none();
                };
                if let Err(error) = editor.commit_field(field) {
                    editor.unit_notice = Some(error);
                } else {
                    self.sync_drawing_style_unit();
                }
            }
            Action::Load => {
                let serial = self.tab.styles.serial;
                let epoch = self.tab.file_epoch;
                return Task::perform(pick_import(), move |result| {
                    Message::DrawingStyle(Action::Loaded(serial, epoch, result))
                });
            }
            Action::Loaded(serial, epoch, result) => {
                if serial != self.tab.styles.serial
                    || epoch != self.tab.file_epoch
                    || self.tab.styles.editor.is_none()
                {
                    return Task::none();
                }
                match result {
                    Ok(Some(style)) => {
                        if let Some(editor) = &mut self.tab.styles.editor {
                            editor.apply_semantics_requested = true;
                            editor.saved = None;
                            editor.set(&style);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
            }
            Action::Save(format) => {
                let Some(editor) = &mut self.tab.styles.editor else {
                    return Task::none();
                };
                editor.export_menu = false;
                let result = editor.candidate();
                match result {
                    Ok(style) => {
                        return Task::perform(
                            async move {
                                let Some(path) = super::files::save_path(
                                    "Save drawing style",
                                    &format!("Drawing.{}", format.extension()),
                                    format.extension(),
                                )
                                .await
                                else {
                                    return Ok(false);
                                };
                                reshiki::task::spawn_blocking(move || {
                                    let bytes = reshiki::document_styles::to_bytes(&path, &style)?;
                                    super::files::write(&path, &bytes)
                                })
                                .await
                                .map_err(|e| e.to_string())??;
                                Ok(true)
                            },
                            |result| Message::DrawingStyle(Action::Saved(result)),
                        );
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
            }
            Action::Saved(result) => match result {
                Ok(true) => {
                    self.status = "Drawing style saved".into();
                    self.error = false;
                }
                Ok(false) => {}
                Err(error) => {
                    self.status = error;
                    self.error = true;
                }
            },
            Action::SavedStyle(name) => {
                if let Some(editor) = &mut self.tab.styles.editor
                    && let Some(style) = self.style_library.get(&name)
                {
                    editor.apply_semantics_requested = true;
                    editor.set(style);
                    editor.saved = Some(name);
                }
            }
            action @ (Action::SaveStyle | Action::RenameStyle | Action::DeleteStyle) => {
                self.style_library_action(action);
            }
            action => {
                if let Some(editor) = &mut self.tab.styles.editor {
                    match action {
                        Action::Preset(preset) => {
                            editor.apply_semantics_requested = true;
                            editor.saved = None;
                            editor.set(&preset.style());
                        }
                        Action::Custom => {
                            editor.apply_semantics_requested = true;
                            editor.name = "Custom".into();
                        }
                        Action::Name(name) => {
                            editor.apply_semantics_requested |= editor.name != name;
                            editor.name = name;
                        }
                        Action::Font(font) => {
                            if editor.font != font {
                                editor.font = font;
                                editor.mark_custom();
                            }
                        }
                        Action::ChargeBeforeRadical(value) => {
                            if editor.charge_before_radical != value {
                                editor.charge_before_radical = value;
                                editor.mark_custom();
                            }
                        }
                        Action::HydrogenIsotopes(value) => {
                            if editor.hydrogen_isotopes != value {
                                editor.hydrogen_isotopes = value;
                                editor.mark_custom();
                            }
                        }
                        Action::Input(field, value) => {
                            if let Some((_, input)) =
                                editor.inputs.iter_mut().find(|(f, _)| *f == field)
                                && input.text != value
                            {
                                input.text = value;
                                editor.mark_custom();
                                if editor.display_unit == self.appearance.drawing_style_unit {
                                    editor.unit_notice = None;
                                }
                            }
                        }
                        Action::Advanced(value) => editor.advanced = value,
                        Action::CenterChainDoubleBonds(value) => {
                            if editor.center_chain_double_bonds != value {
                                editor.center_chain_double_bonds = value;
                                editor.mark_custom();
                            }
                        }
                        Action::TwoWedgeStereocentres(value) => {
                            if editor.two_wedge_stereocentres != value {
                                editor.two_wedge_stereocentres = value;
                                editor.mark_custom();
                            }
                        }
                        Action::RingFusionHydrogens(value) => {
                            if editor.ring_fusion_hydrogens != value {
                                editor.ring_fusion_hydrogens = value;
                                editor.mark_custom();
                            }
                        }
                        Action::WavyUnknownAlkenes(value) => {
                            if editor.wavy_unknown_alkenes != value {
                                editor.wavy_unknown_alkenes = value;
                                editor.mark_custom();
                            }
                        }
                        Action::ExportMenu(value) => editor.export_menu = value,
                        Action::Matching(value) => {
                            editor.apply_semantics_requested = true;
                            editor.matching = value;
                        }
                        Action::Scale(value) => {
                            editor.apply_semantics_requested = true;
                            editor.scale = value;
                        }
                        _ => {}
                    }
                }
            }
        }
        Task::none()
    }

    /// Save, Rename and Delete for the style library, under the name field.
    /// The same widgets are always present, so that the inputs below keep
    /// their focus.
    fn saved_style_controls<'a>(
        &'a self,
        editor: &'a Editor,
        candidate: Option<&DrawingStyle>,
    ) -> Element<'a, Message> {
        let library = &self.style_library;
        let name = editor.draft_name();
        let reserved = library.reserved(name);
        let replaces = library.get(name).is_some();
        let unchanged = candidate.is_some() && library.get(name) == candidate;
        let chosen = editor
            .saved
            .as_deref()
            .filter(|saved| library.get(saved).is_some());
        let own = chosen == Some(name);
        let rename = chosen.is_some() && !name.is_empty() && !reserved && !replaces;
        let hint = match chosen {
            _ if reserved => format!("{name} is built in. Type another name to save this style."),
            Some(saved) if rename => format!("Rename {saved}, or save a new style named {name}."),
            _ if unchanged && own => format!("{name} is saved in your styles."),
            _ if unchanged => {
                format!("{name} already has these settings. Choose it in the list to manage it.")
            }
            Some(saved) if replaces && !own => {
                format!("Replaces the saved style {name}. {saved} stays as it is.")
            }
            _ if replaces => format!("Replaces the saved style {name}."),
            _ => "Saving to your styles does not change the drawing.".into(),
        };
        let control = |id: &'static str, label: &'static str, spoken, enabled: bool, message| {
            super::workspace::accessible_command(id, spoken, label)
                .on_press_maybe(enabled.then_some(Message::DrawingStyle(message)))
        };
        let (save, spoken) = if replaces {
            (
                "Replace saved style",
                format!("Replace the saved style {name}"),
            )
        } else {
            ("Save as new style", format!("Save as new style {name}"))
        };
        column![
            row![
                control(
                    "style-save",
                    save,
                    spoken,
                    candidate.is_some() && !reserved && !unchanged,
                    Action::SaveStyle,
                ),
                control(
                    "style-rename",
                    "Rename",
                    format!("Rename {} to {name}", chosen.unwrap_or("saved style")),
                    rename,
                    Action::RenameStyle
                ),
                // Only while the name field shows the style it would delete.
                control(
                    "style-delete",
                    "Delete",
                    format!("Delete the saved style {name}"),
                    own,
                    Action::DeleteStyle
                ),
            ]
            .spacing(6),
            text(hint).size(11).style(super::workspace::muted_text),
        ]
        .spacing(5)
        .into()
    }

    pub(super) fn drawing_style_panel(&self) -> Element<'_, Message> {
        let action = Message::DrawingStyle;
        let Some(editor) = &self.tab.styles.editor else {
            return command("Edit drawing style")
                .on_press(action(Action::Open))
                .into();
        };
        let candidate = editor.candidate();
        // The list shows the saved style that Rename and Delete act on, not
        // another one that the draft happens to equal.
        let current = match candidate.as_ref().map(|style| self.style_choice(style)) {
            Ok(Choice::Saved(name)) if editor.saved.as_ref() != Some(&name) => Choice::Custom,
            Ok(choice) => choice,
            Err(_) => Choice::Custom,
        };
        let preset = match current {
            Choice::Journal(preset) => Some(preset),
            _ => None,
        };
        let mut header = column![
            command("‹ Properties").on_press(action(Action::Cancel)),
            text("Drawing style").size(19),
            text("Physical sizes for this document")
                .size(12)
                .style(super::workspace::muted_text),
            crate::appearance::pick_list(self.style_choices(), Some(current), move |choice| {
                action(match choice {
                    Choice::Journal(p) => Action::Preset(p),
                    Choice::Saved(name) => Action::SavedStyle(name),
                    Choice::Custom => Action::Custom,
                    Choice::Details => Action::Open,
                })
            })
            .width(Length::Fill)
            .text_size(13),
        ]
        .spacing(10);
        if let Some(preset) = preset {
            header = header
                .push(
                    text(preset.description())
                        .size(12)
                        .style(super::workspace::muted_text),
                )
                .push(command("Publisher instructions ↗").on_press(action(Action::Source(preset))));
        } else {
            let hint = match &editor.saved {
                Some(name) => format!(
                    "Based on your saved style {name}. Edits change it only when you replace it."
                ),
                None => {
                    "Customize the current settings, then name them and save them to your styles."
                        .into()
                }
            };
            header = header.push(text(hint).size(12).style(super::workspace::muted_text));
        }
        if let Ok(style) = &candidate {
            let mut preview =
                reshiki::rings::Preset::Regular.document(style.bond_length_world, false);
            if let Some(atom) = preview.atoms.first() {
                let (id, p) = (atom.id, atom.position);
                let oxygen = preview.add_atom("O", p.offset(0., -style.bond_length_world));
                preview.add_bond(id, oxygen, 2, "plain");
            }
            let ids = preview.all_ids();
            reshiki::editing::transform_about(
                &mut preview,
                &ids,
                reshiki::document::Point::default(),
                1.,
                90.,
            );
            // A crossing beside the ring previews Crossing clearance.
            let right = preview
                .atoms
                .iter()
                .map(|a| a.position.x)
                .fold(f32::MIN, f32::max);
            let middle = preview.atoms.iter().map(|a| a.position.y).sum::<f32>()
                / preview.atoms.len() as f32;
            let arm = style.bond_length_world * 0.4;
            let centre = reshiki::document::Point::new(right + style.bond_length_world, middle);
            for (dx, dy) in [(-arm, arm), (-arm, -arm)] {
                let a = preview.add_atom("C", centre.offset(dx, dy));
                let b = preview.add_atom("C", centre.offset(-dx, -dy));
                preview.add_bond(a, b, 1, "plain");
            }
            preview.drawing_style = style.clone();
            preview.canvas_theme = self.tab.doc.canvas_theme;
            preview.color_theme = self.tab.doc.color_theme;
            preview.custom_theme = self.tab.doc.custom_theme.clone();
            header = header.push(
                container(
                    canvas(DrawingThumbnail(preview))
                        .height(85)
                        .width(Length::Fill),
                )
                .style(super::workspace::panel),
            );
        }
        // Keep conditional preset guidance and preview in one subtree. Iced
        // reconciles column children by position: removing either before an
        // input would otherwise move its state to a different widget and lose
        // focus in the middle of an incomplete number or unit suffix.
        let mut body = column![header].spacing(10);
        body = body.push(
            reshiki::accessibility::text_input(
                "style-name",
                "Style name",
                "Style name",
                &editor.name,
            )
            .style(crate::appearance::input_style)
            .on_input(move |s| action(Action::Name(s)))
            .size(13)
            .padding(7),
        );
        body = body.push(self.saved_style_controls(editor, candidate.as_ref().ok()));
        body = body.push(text("Label font").size(12));
        body = body.push(
            combo_box(
                &editor.font_options,
                "Search fonts…",
                Some(&editor.font),
                move |s| action(Action::Font(s)),
            )
            .input_style(crate::appearance::input_style)
            .menu_style(crate::appearance::dropdown_menu)
            .size(13)
            .padding(7)
            .width(Length::Fill),
        );
        body = body.push(
            row![
                text("Dimension units").size(12).width(Length::Fill),
                super::workspace::hover_hint(
                    crate::appearance::pick_list(Unit::ALL, Some(editor.display_unit), move |unit| action(Action::DisplayUnit(unit)))
                        .text_size(12).padding(6).width(104),
                    "Bare dimensions use this unit. Add cm, mm or pt to override. Label size always uses pt. Other tools keep their labeled units.",
                    tooltip::Position::Top,
                ),
            ].align_y(Alignment::Center).spacing(8),
        );
        for (field, input) in &editor.inputs {
            if !editor.advanced && !matches!(field, Field::FontSize | Field::Bond | Field::Line) {
                continue;
            }
            let field = *field;
            body = body.push(
                row![
                    text(field.label(editor.display_unit))
                        .size(12)
                        .width(Length::Fill),
                    crate::appearance::text_input("", &input.text)
                        .on_input(move |s| action(Action::Input(field, s)))
                        .on_submit(action(Action::CommitField(field)))
                        .size(13)
                        .padding(6)
                        .width(104)
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            );
        }
        body = body.push(
            crate::app::workspace::disclosure(
                "drawing-style-advanced",
                "Advanced stroke settings",
                editor.advanced,
            )
            .on_press(action(Action::Advanced(!editor.advanced))),
        );
        body = body
            .push(
                row![
                    text("Hydrogen isotopes").size(12).width(Length::Fill),
                    crate::appearance::pick_list(
                        HydrogenIsotopes::ALL,
                        Some(editor.hydrogen_isotopes),
                        move |value| action(Action::HydrogenIsotopes(value)),
                    )
                    .text_size(12)
                    .padding(6)
                    .width(104),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            )
            .push(
                text("Auto: D/T unless the molecule has another labelled nuclide.")
                    .size(11)
                    .style(super::workspace::muted_text),
            )
            .push(
                checkbox(editor.center_chain_double_bonds)
                    .label("Center chain double bonds")
                    .on_toggle(move |v| action(Action::CenterChainDoubleBonds(v)))
                    .text_size(12),
            )
            .push(
                checkbox(editor.charge_before_radical)
                    .label("Charge before radical (mass-spectrometry style, M+•)")
                    .on_toggle(move |v| action(Action::ChargeBeforeRadical(v)))
                    .text_size(12),
            )
            .push(
                text("Default: radical before charge (M•+, IUPAC).")
                    .size(11)
                    .style(super::workspace::muted_text),
            )
            .push(super::workspace::horizontal_line())
            .push(text("Four-substituent stereocenters").size(12))
            .push(
                crate::appearance::pick_list(
                    [WedgeChoice::One, WedgeChoice::Pair],
                    Some(if editor.two_wedge_stereocentres {
                        WedgeChoice::Pair
                    } else {
                        WedgeChoice::One
                    }),
                    move |choice| {
                        action(Action::TwoWedgeStereocentres(choice == WedgeChoice::Pair))
                    },
                )
                .text_size(12)
                .padding(6)
                .width(Length::Fill),
            )
            .push(
                checkbox(editor.ring_fusion_hydrogens)
                    .label("Show H at ring-fusion stereocenters")
                    .on_toggle(move |v| action(Action::RingFusionHydrogens(v)))
                    .text_size(12),
            )
            .push(text("Unknown double-bond geometry").size(12))
            .push(
                crate::appearance::pick_list(
                    [UnknownAlkeneChoice::Crossed, UnknownAlkeneChoice::Wavy],
                    Some(if editor.wavy_unknown_alkenes {
                        UnknownAlkeneChoice::Wavy
                    } else {
                        UnknownAlkeneChoice::Crossed
                    }),
                    move |choice| {
                        action(Action::WavyUnknownAlkenes(
                            choice == UnknownAlkeneChoice::Wavy,
                        ))
                    },
                )
                .text_size(12)
                .padding(6)
                .width(Length::Fill),
            )
            .push(super::workspace::horizontal_line())
            .push(
                checkbox(editor.matching)
                    .label("Update matching text and strokes")
                    .on_toggle(move |v| action(Action::Matching(v)))
                    .text_size(12),
            )
            .push(
                text("Preserve custom fonts, sizes and widths.")
                    .size(11)
                    .style(super::workspace::muted_text),
            )
            .push(
                checkbox(editor.scale)
                    .label("Scale layout with bond length")
                    .on_toggle(move |v| action(Action::Scale(v)))
                    .text_size(12),
            )
            .push(
                text("Off: keep positions. On: scale object geometry; keep paper size.")
                    .size(11)
                    .style(super::workspace::muted_text),
            );
        body = body.push(text("Load .cds, .cdx or .cdxml for label fonts and bond settings. Template artwork and page layout are not imported.")
            .size(11).style(super::workspace::muted_text));
        let mut footer = column![super::workspace::horizontal_line()].spacing(8);
        if let Some(notice) = &editor.unit_notice {
            footer = footer.push(text(notice).size(11).style(super::workspace::muted_text));
        }
        if let Err(error) = &candidate {
            footer = footer.push(text(error.clone()).size(12).style(
                crate::appearance::text_color(iced::Color::from_rgb8(164, 54, 47)),
            ));
        }
        if editor.export_menu {
            footer = footer.push(
                container(
                    column![
                        command("ReShiki style (.reshiki-style)")
                            .on_press(action(Action::Save(SaveFormat::Native)))
                            .width(Length::Fill),
                        command("ChemDraw stationery (.cds)")
                            .on_press(action(Action::Save(SaveFormat::Cds)))
                            .width(Length::Fill),
                    ]
                    .spacing(5),
                )
                .padding(5),
            );
        }
        let icon = |glyph, hint, message, enabled, active| {
            super::workspace::hover_hint(
                button(canvas(Glyph(glyph, enabled)).width(24).height(24))
                    .padding(7)
                    .width(40)
                    .height(38)
                    .style(super::workspace::control(active))
                    .on_press_maybe(enabled.then_some(action(message))),
                hint,
                tooltip::Position::Top,
            )
        };
        footer = footer.push(
            row![
                icon(
                    Icon::Import,
                    "Import drawing style…",
                    Action::Load,
                    true,
                    false
                ),
                icon(
                    Icon::Export,
                    "Export as ReShiki style or ChemDraw CDS",
                    Action::ExportMenu(!editor.export_menu),
                    candidate.is_ok(),
                    editor.export_menu
                ),
                Space::new().width(Length::Fill),
                icon(
                    Icon::Save,
                    "Save style to this drawing",
                    Action::Apply,
                    candidate.is_ok(),
                    true
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        container(
            column![
                scrollable(container(body).padding(iced::Padding {
                    right: 12.,
                    ..Default::default()
                }))
                .id("inspector-content")
                .height(Length::Fill),
                footer
            ]
            .spacing(12),
        )
        .padding(16)
        .height(Length::Fill)
        .into()
    }
}
