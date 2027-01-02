//! Interface preferences and defaults for new drawings. Existing drawings keep their page colors.
use iced::advanced::{Clipboard, Layout, Shell, layout, overlay, renderer, widget};
use iced::{Color, Theme};
pub use reshiki::calculation_model::stages::Model3dMethod;
pub use reshiki::graphics::EnergyUnit;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    MatchCanvas,
    Light,
    Dark,
}
impl Mode {
    pub const ALL: [Self; 3] = [Self::MatchCanvas, Self::Light, Self::Dark];
    pub fn is_dark(self, canvas: reshiki::canvas_theme::CanvasTheme) -> bool {
        match self {
            Self::MatchCanvas => canvas.is_dark(),
            Self::Light => false,
            Self::Dark => true,
        }
    }
}
impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::MatchCanvas => "Match canvas",
            Self::Light => "Light",
            Self::Dark => "Dark",
        })
    }
}
/// The background of copied pictures or exported files.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    #[default]
    Transparent,
    Canvas,
    White,
    Black,
    /// The chosen color of [`Settings::background_colors`].
    Custom,
}
impl Background {
    /// The exporter's background, with `custom` as the Custom color.
    pub fn paper(self, custom: [u8; 3]) -> reshiki::export::Background {
        use reshiki::export::Background as Paper;
        match self {
            Self::Transparent => Paper::Transparent,
            Self::Canvas => Paper::Canvas,
            Self::White => Paper::Color([255; 3]),
            Self::Black => Paper::Color([0; 3]),
            Self::Custom => Paper::Color(custom),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Transparent => "Transparent",
            Self::Canvas => "Canvas",
            Self::White => "White",
            Self::Black => "Black",
            Self::Custom => "Custom",
        }
    }
}

/// The ChemDraw file ReShiki writes without asking: Export's ChemDraw
/// choice, the first ChemDraw entry in Save as, and their Copy.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChemDrawFormat {
    #[default]
    Cdxml,
    Cdx,
}
impl ChemDrawFormat {
    /// The other ChemDraw format.
    pub fn other(self) -> Self {
        match self {
            Self::Cdxml => Self::Cdx,
            Self::Cdx => Self::Cdxml,
        }
    }
}

/// A PNG resolution: one of the presets. A file from a newer build with
/// another value does not load, like an unknown background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct Dpi(u32);
impl Dpi {
    pub const ALL: [Self; 4] = [Self(150), Self(300), Self(600), Self(1200)];
    pub fn get(self) -> u32 {
        self.0
    }
}
impl TryFrom<u32> for Dpi {
    type Error = String;
    fn try_from(dpi: u32) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.0 == dpi)
            .ok_or_else(|| format!("{dpi} dpi is not a PNG resolution preset"))
    }
}
impl From<Dpi> for u32 {
    fn from(dpi: Dpi) -> u32 {
        dpi.0
    }
}

/// Compute device preference for Machine Learning Interatomic Potentials.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MlipDevicePref {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl MlipDevicePref {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Gpu, Self::Cpu];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Gpu => "GPU",
            Self::Cpu => "CPU",
        }
    }
}

/// xTB method used for single-point electronic properties (orbitals, ESP & bond orders)
/// when running an MLIP calculation while preserving the MLIP energy.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MlipElectronicMethod {
    #[default]
    Gfn2Xtb,
    GXtb,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl MlipElectronicMethod {
    pub const ALL: [Self; 2] = [Self::Gfn2Xtb, Self::GXtb];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Gfn2Xtb => "GFN2-xTB",
            Self::GXtb => "g-xTB",
        }
    }

    pub const fn xtb_method(self) -> reshiki::qcdata::XtbMethod {
        match self {
            Self::Gfn2Xtb => reshiki::qcdata::XtbMethod::Gfn2Xtb,
            Self::GXtb => reshiki::qcdata::XtbMethod::GXtb,
        }
    }
}

/// An installed catalog or user-selected local `.safetensors` MLIP checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MlipLocalModel {
    /// Catalog entry ID (e.g. `"orbmol-v2-fp16"`) or unique local ID (e.g. `"local-1"`).
    pub id: String,
    /// Display name shown in Settings, Calculate, TS, and Results.
    pub name: String,
    /// Absolute path to the `.safetensors` checkpoint on disk.
    pub path: String,
    /// Whether this entry came from the curated catalog (vs user-picked local file).
    #[serde(default)]
    pub from_catalog: bool,
    /// Verified or recorded lowercase hex SHA-256 digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Whether the checkpoint supports non-zero charge and open-shell spin states.
    #[serde(default)]
    pub charge_spin_aware: bool,
    /// Whether weights are stored as compact FP16 (upcast to FP32 at load).
    #[serde(default)]
    pub compact_fp16: bool,
    /// Checkpoint file size in bytes.
    #[serde(default)]
    pub file_bytes: u64,
}

/// Persisted Machine Learning Potential configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MlipPrefs {
    /// ID of the ★ starred default model used by Calculate, TS search, and Energy Profiles.
    pub default_model: Option<String>,
    /// Installed catalog models and user-selected local `.safetensors` checkpoints.
    pub models: Vec<MlipLocalModel>,
    /// Studio opt-out. Keep downloaded weights and saved projects intact.
    pub pet_disabled: bool,
    /// Compute device routing preference.
    pub device: MlipDevicePref,
    /// Always use gradient checkpointing instead of auto (> 6,000 edges).
    pub low_memory: bool,
    /// Run a single-point xTB pass at the final MLIP geometry for orbitals, ESP & bond orders,
    /// keeping MLIP energy/forces/frequencies strictly unchanged.
    pub electronic_properties: bool,
    /// Electronic-properties xTB method (`GFN2-xTB` or `g-xTB`).
    pub electronic_method: MlipElectronicMethod,
}

impl Default for MlipPrefs {
    fn default() -> Self {
        Self {
            default_model: None,
            models: Vec::new(),
            pet_disabled: false,
            device: MlipDevicePref::Auto,
            low_memory: false,
            electronic_properties: true,
            electronic_method: MlipElectronicMethod::Gfn2Xtb,
        }
    }
}

impl MlipPrefs {
    /// Installed models whose checkpoint files currently exist on disk.
    pub fn ready_models(&self) -> Vec<&MlipLocalModel> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.models
                .iter()
                .filter(|m| std::path::Path::new(&m.path).is_file())
                .collect()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = self;
            Vec::new()
        }
    }

    /// Return the explicitly requested model if `override_id` is `Some` (never silently
    /// substituting a different model if it is missing), otherwise the ★ starred default
    /// model or the first ready model.
    pub fn active_model(&self, override_id: Option<&str>) -> Option<&MlipLocalModel> {
        let ready = self.ready_models();
        if let Some(id) = override_id {
            return ready.into_iter().find(|m| m.id == id);
        }
        if let Some(default_id) = &self.default_model
            && let Some(found) = ready.iter().copied().find(|m| m.id == *default_id)
        {
            return Some(found);
        }
        ready.into_iter().next()
    }

    /// Ensure `default_model` points to a ready model when any exists.
    pub fn reconcile_default(&mut self) {
        let valid = self.default_model.as_deref().is_some_and(|id| {
            self.models
                .iter()
                .any(|m| m.id == id && std::path::Path::new(&m.path).is_file())
        });
        if !valid {
            self.default_model = self
                .models
                .iter()
                .find(|m| std::path::Path::new(&m.path).is_file())
                .map(|m| m.id.clone());
        }
    }

    /// Build the worker's `MlipOpen` payload for the active (or overridden) model.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn to_worker_open(
        &self,
        override_id: Option<&str>,
        electronic_override: reshiki::calculation_result::MlipElectronicOverride,
    ) -> Option<reshiki_xtb_worker::protocol::MlipOpen> {
        use reshiki::calculation_result::MlipElectronicOverride;

        let model = self.active_model(override_id)?;
        let device = match self.device {
            MlipDevicePref::Auto => reshiki_xtb_worker::protocol::MlipDevice::Auto,
            MlipDevicePref::Gpu => reshiki_xtb_worker::protocol::MlipDevice::Gpu,
            MlipDevicePref::Cpu => reshiki_xtb_worker::protocol::MlipDevice::Cpu,
        };
        let electronic_properties = if !reshiki_xtb_worker::INCLUDED {
            None
        } else {
            match electronic_override {
                MlipElectronicOverride::FollowPreference => self
                    .electronic_properties
                    .then(|| self.electronic_method.xtb_method()),
                MlipElectronicOverride::Disabled => None,
                MlipElectronicOverride::Method(method) => Some(method),
            }
        };
        Some(reshiki_xtb_worker::protocol::MlipOpen {
            weights_path: model.path.clone(),
            model_id: model.id.clone(),
            model_name: model.name.clone(),
            weights_sha256: model.sha256.clone(),
            device,
            low_memory: self.low_memory,
            electronic_properties,
            cell_ang: None,
        })
    }
}

/// Whether a built-in drawing style is listed or stored under `name`.
pub fn builtin_style_name(name: &str) -> bool {
    name == "JACS"
        || reshiki::document_styles::Preset::ALL
            .into_iter()
            .any(|preset| preset.to_string() == name || preset.style().name == name)
}

/// A saved style in a list, told apart from a built-in one of the same name.
pub fn saved_style_label(name: &str) -> String {
    if builtin_style_name(name) {
        format!("{name} (saved)")
    } else {
        name.into()
    }
}

/// Default journal preset or saved style for new blank documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalPresetDefault {
    Builtin(reshiki::document_styles::Preset),
    Custom(String),
}

impl std::fmt::Display for JournalPresetDefault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Builtin(preset) => preset.fmt(f),
            Self::Custom(name) => f.write_str(&saved_style_label(name)),
        }
    }
}

/// Default color theme for new blank documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorThemeDefault {
    Builtin(reshiki::canvas_theme::ColorTheme),
    Library { id: String, name: String },
}

impl std::fmt::Display for ColorThemeDefault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Builtin(theme) => theme.fmt(f),
            Self::Library { name, .. } => f.write_str(name),
        }
    }
}

/// A reusable, exact sRGB color. Renaming it never recolors existing artwork.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedColor {
    pub name: String,
    pub rgb: [u8; 3],
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    /// Last explicitly chosen canvas brightness, used only for new blank drawings.
    pub canvas_theme: reshiki::canvas_theme::CanvasTheme,
    /// Simplify drawing tabs without changing the document or Studio tabs.
    pub drawing_focus: bool,
    /// Arrange group in the Select context row. A new key: the retired
    /// `object_toolbar` preference (off by default) must not hide it.
    pub arrange_controls: bool,
    /// Start with keyboard drawing on. The toolbar control and F8 then change
    /// it for the window without changing this preference.
    pub keyboard_drawing: bool,
    /// Snap dragged objects to other objects' edges, centers and gaps.
    pub smart_guides: bool,
    /// Draw new coordination contacts and SMILES-imported dative bonds as arrows
    /// instead of solid lines (off = solid line by default).
    pub dative_arrows: bool,
    /// Include advisory IUPAC stereochemical drawing conventions in Check drawing.
    pub iupac_style_notes: bool,
    /// Display molecular weight with two decimal places instead of three.
    pub two_decimal_weight: bool,
    /// Typeset chemical names when placing a new caption.
    pub name_typography: bool,
    /// Write IUPAC Ξ/ξ descriptors for explicitly unknown configuration.
    pub write_unknown_stereo: bool,
    /// Include an editable drawing in exported PNG, SVG and figure PDF files (on by default).
    pub export_editable_drawing: bool,
    /// Keep text as `<text>` in exported SVG files instead of outlines (off by default).
    pub export_svg_live_text: bool,
    /// Display/input preference for the five physical Drawing Style fields.
    pub drawing_style_unit: reshiki::style::units::Unit,
    /// Units of the canvas rulers, coordinate readout and arrow label gap.
    pub ruler_unit: crate::canvas::guides::Unit,
    pub energy_unit: EnergyUnit,
    /// Default calculation method used when generating a 3D model ("Show as 3D" / "Show as 2D and 3D").
    pub model_3d_method: Model3dMethod,
    pub(crate) playback_mode: crate::app::animation::PlaybackMode,
    pub(crate) playback_speed: crate::app::animation::PlaybackSpeed,
    pub(crate) profile_motion: crate::app::profile_animation::Motion,
    /// Draw at the drawing style's bond length when using Clean up.
    pub cleanup_style_bond_length: bool,
    /// Background of copied pictures (transparent by default).
    pub copy_background: Background,
    /// Background of exported files (the canvas by default).
    pub export_background: Background,
    /// The color that Custom uses.
    pub custom_background: [u8; 3],
    /// Saved colors for Custom, newest first.
    pub background_colors: Vec<[u8; 3]>,
    /// Named drawing swatches, independent of document history and export paper.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub saved_colors: Vec<SavedColor>,
    /// PNG resolution of copied pictures (300 dpi by default).
    pub copy_dpi: Dpi,
    /// PNG resolution of exported files (1200 dpi by default).
    pub export_dpi: Dpi,
    /// The ChemDraw format written without asking (CDXML by default).
    pub chemdraw_format: ChemDrawFormat,
    /// Symbols inserted from the picker, newest first.
    pub recent_symbols: Vec<String>,
    /// The user's templates for Export input for Gaussian, ORCA and GAMESS.
    pub input_templates: Vec<reshiki::qc_input::Template>,
    /// Explicit drawing choices survive switching between fixed and remembered defaults.
    pub last_drawing_style: Option<reshiki::style::DrawingStyle>,
    pub last_color_theme: Option<ColorThemeDefault>,
    /// A fixed preset overrides the last applied style for new blank drawings.
    pub default_journal_preset: Option<JournalPresetDefault>,
    /// The file name of a default saved style, which tells it from a style of
    /// the same name in another file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_style_file: Option<String>,
    /// Imported styles of earlier versions that have no file of their own yet;
    /// see `app::style_library`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_journal_styles: Vec<reshiki::style::DrawingStyle>,
    /// A fixed theme overrides the last applied colors for new blank drawings.
    pub default_color_theme: Option<ColorThemeDefault>,
    /// Machine learning interatomic potential models, default ★, device & xTB electronic fallback.
    pub mlip: MlipPrefs,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            canvas_theme: Default::default(),
            drawing_focus: false,
            arrange_controls: true,
            keyboard_drawing: true,
            smart_guides: true,
            dative_arrows: false,
            iupac_style_notes: false,
            two_decimal_weight: false,
            name_typography: true,
            write_unknown_stereo: false,
            export_editable_drawing: true,
            export_svg_live_text: false,
            drawing_style_unit: Default::default(),
            ruler_unit: Default::default(),
            energy_unit: Default::default(),
            model_3d_method: Default::default(),
            playback_mode: Default::default(),
            playback_speed: Default::default(),
            profile_motion: Default::default(),
            cleanup_style_bond_length: false,
            copy_background: Background::Transparent,
            export_background: Background::Canvas,
            custom_background: [244, 239, 230],
            background_colors: Vec::new(),
            saved_colors: Vec::new(),
            copy_dpi: Dpi(300),
            export_dpi: Dpi(1200),
            chemdraw_format: ChemDrawFormat::Cdxml,
            recent_symbols: Vec::new(),
            input_templates: Vec::new(),
            last_drawing_style: None,
            last_color_theme: None,
            default_journal_preset: None,
            default_style_file: None,
            custom_journal_styles: Vec::new(),
            default_color_theme: None,
            mlip: MlipPrefs::default(),
        }
    }
}

#[cfg(test)]
mod settings_tests;
impl Settings {
    /// The background of copied pictures.
    pub fn copy_paper(&self) -> reshiki::export::Background {
        self.copy_background.paper(self.custom_background)
    }
    fn path() -> Result<std::path::PathBuf, String> {
        let root = reshiki::compatibility::data_directory_location()?.path;
        Ok(root.join("appearance.json"))
    }
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        Self::path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }
    fn load_from(path: &std::path::Path) -> Self {
        reshiki::storage::read(path)
            .ok()
            .and_then(|bytes| Self::parse(&bytes))
            .unwrap_or_default()
    }
    /// `None` for a file this build cannot read, such as a newer build's.
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut settings: Self = serde_json::from_slice(bytes).ok()?;
        settings.last_drawing_style = settings
            .last_drawing_style
            .filter(|style| style.validate().is_ok());
        settings.default_journal_preset =
            settings
                .default_journal_preset
                .filter(|choice| match choice {
                    // Its file may only be unavailable for now.
                    JournalPresetDefault::Custom(_) => true,
                    JournalPresetDefault::Builtin(preset) => {
                        reshiki::document_styles::Preset::ALL.contains(preset)
                    }
                });
        let legacy: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        if legacy.get("mode").is_none()
            && let Some(dark) = legacy.get("dark").and_then(|v| v.as_bool())
        {
            settings.mode = if dark { Mode::Dark } else { Mode::Light };
        }
        // A preference saved by an xTB build may be unavailable here.
        if !Model3dMethod::ALL.contains(&settings.model_3d_method) {
            settings.model_3d_method = Model3dMethod::Auto;
        }
        Some(settings)
    }
    pub fn save(&self) -> Result<(), String> {
        self.save_with(vec![])
    }
    /// Saves `files`, then the preferences; see [`reshiki::storage::write_all`].
    pub fn save_with(&self, files: Vec<(std::path::PathBuf, Vec<u8>)>) -> Result<(), String> {
        if cfg!(test) {
            return reshiki::storage::write_all(&files);
        }
        self.save_files(&Self::path()?, files)
    }
    #[cfg(test)]
    fn save_to(&self, path: &std::path::Path) -> Result<(), String> {
        self.save_files(path, vec![])
    }
    fn save_files(
        &self,
        path: &std::path::Path,
        mut files: Vec<(std::path::PathBuf, Vec<u8>)>,
    ) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            reshiki::storage::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // A file this build cannot read is replaced only once a copy of it is kept.
        if let Ok(old) = reshiki::storage::read(path)
            && Self::parse(&old).is_none()
        {
            let bad = path.with_extension("json.bad");
            reshiki::storage::write_atomic(&bad, &old).map_err(|e| {
                format!(
                    "this version cannot read {}, and a copy could not be kept as {}: {e}",
                    path.display(),
                    bad.display()
                )
            })?;
        }
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        files.push((path.to_owned(), bytes));
        reshiki::storage::write_all(&files)
    }
}

/// ReShiki's interface theme, light or dark.
pub fn theme(dark: bool) -> Theme {
    if dark {
        return Theme::custom(
            "ReShiki Dark",
            iced::theme::Palette {
                background: Color::from_rgb8(20, 23, 28),
                text: Color::from_rgb8(231, 236, 241),
                primary: Color::from_rgb8(82, 193, 163),
                success: Color::from_rgb8(82, 193, 163),
                danger: Color::from_rgb8(239, 119, 111),
                warning: Color::from_rgb8(225, 176, 86),
            },
        );
    }
    Theme::custom(
        "ReShiki",
        iced::theme::Palette {
            background: Color::from_rgb8(239, 241, 244),
            text: Color::from_rgb8(37, 43, 51),
            primary: Color::from_rgb8(17, 126, 108),
            success: Color::from_rgb8(17, 126, 108),
            danger: Color::from_rgb8(182, 66, 61),
            warning: Color::from_rgb8(174, 120, 42),
        },
    )
}

pub fn is_dark(theme: &Theme) -> bool {
    theme.extended_palette().is_dark
}

/// Colors for UI chrome, which can use a different mode from the drawing.
pub struct PanelColors {
    pub panel: Color,
    pub card: Color,
    pub raised: Color,
    pub hover: Color,
    pub border: Color,
    pub control_border: Color,
    pub disabled: Color,
    pub selection: Color,
    pub selected_segment: Color,
    pub segment_muted_text: Color,
    pub selection_text: Color,
    pub tooltip: Color,
    pub tooltip_text: Color,
    danger: iced::theme::palette::Danger,
}

pub fn panel_colors(theme: &Theme) -> PanelColors {
    let color = |light, dark| from_rgb(if is_dark(theme) { dark } else { light });
    PanelColors {
        panel: color([250, 251, 252], [24, 28, 34]),
        card: color([255, 255, 255], [24, 28, 34]),
        raised: color([242, 244, 246], [36, 42, 50]),
        hover: color([233, 237, 241], [44, 51, 59]),
        border: color([218, 225, 230], [72, 83, 94]),
        control_border: color([126, 135, 144], [116, 127, 138]),
        disabled: color([119, 128, 136], [109, 120, 132]),
        selection: color([222, 240, 234], [29, 64, 55]),
        selected_segment: color([255, 255, 255], [60, 70, 82]),
        segment_muted_text: color([93, 101, 111], [179, 189, 200]),
        selection_text: color([15, 103, 85], [162, 230, 207]),
        tooltip: color([40, 48, 57], [49, 58, 68]),
        tooltip_text: color([255, 255, 255], [245, 247, 250]),
        danger: theme.extended_palette().danger,
    }
}

/// Invert lightness while retaining hue, saturation and alpha. Black ink becomes
/// white and white paper becomes black; chemical highlight colors retain their hue.
pub fn color(dark: bool, c: Color) -> Color {
    if !dark {
        return c;
    }
    let high = c.r.max(c.g).max(c.b);
    let low = c.r.min(c.g).min(c.b);
    let offset = 1. - high - low;
    Color {
        r: (c.r + offset).clamp(0., 1.),
        g: (c.g + offset).clamp(0., 1.),
        b: (c.b + offset).clamp(0., 1.),
        a: c.a,
    }
}
pub fn themed(theme: &Theme, c: Color) -> Color {
    color(is_dark(theme), c)
}

pub fn rgb(color: Color) -> [u8; 3] {
    [color.r, color.g, color.b].map(|v| (v * 255.).round().clamp(0., 255.) as u8)
}
pub fn from_rgb([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb8(r, g, b)
}

/// Semantic ink and indicator roles are checked against the actual surfaces.
pub fn readable(seed: Color, backgrounds: &[Color], target: f64) -> Color {
    let backgrounds: Vec<_> = backgrounds.iter().map(|&c| rgb(c)).collect();
    reshiki::color_contrast::ensure_contrast(rgb(seed), &backgrounds, target)
        .map(from_rgb)
        .unwrap_or(seed)
}
pub fn muted(theme: &Theme) -> Color {
    readable(
        themed(theme, Color::from_rgb8(107, 116, 127)),
        &[theme.palette().background, panel_colors(theme).raised],
        reshiki::color_contrast::TEXT_TARGET,
    )
}
pub fn focus_border(theme: &Theme, inner: Color) -> Color {
    readable(
        theme.palette().primary,
        &[
            inner,
            theme.palette().background,
            panel_colors(theme).raised,
        ],
        reshiki::color_contrast::OUTLINE_TARGET,
    )
}

/// The font fallback locale for Han characters in the interface: the forms of
/// the first preferred language that names a CJK language, script or region.
/// In order: a ja or ko language, Hans, HK or MO, Hant or TW, a zh language,
/// and last a CN, JP or KR region. cosmic-text matches only "ja", "ko",
/// "zh-HK" and "zh-TW" (anything else gets Simplified Chinese forms) and
/// reads only the first preferred language, so under "ja-JP", or "en-JP" then
/// "ja-JP", kanji fell back to PingFang SC.
pub fn han_locale(preferred: impl IntoIterator<Item = impl AsRef<str>>) -> Option<&'static str> {
    const SUBTAGS: [(&str, &str); 11] = [
        ("ja", "ja"),
        ("ko", "ko"),
        ("Hans", "zh-CN"),
        ("HK", "zh-HK"),
        ("MO", "zh-HK"),
        ("Hant", "zh-TW"),
        ("TW", "zh-TW"),
        ("zh", "zh-CN"),
        ("CN", "zh-CN"),
        ("JP", "ja"),
        ("KR", "ko"),
    ];
    preferred.into_iter().find_map(|locale| {
        let locale = locale.as_ref();
        (SUBTAGS.iter())
            .find(|(tag, _)| locale.split('-').any(|subtag| subtag == *tag))
            .map(|(_, han)| *han)
    })
}

/// Gives the interface's font fallback the Han forms of the user's preferred
/// languages. Call before any text is shaped.
pub fn prepare_han_fallback() {
    use iced::advanced::graphics::text::{
        cosmic_text::{FontSystem, fontdb::Database},
        font_system,
    };
    let Some(locale) = han_locale(sys_locale::get_locales()) else {
        return;
    };
    let mut fonts = font_system()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fonts = fonts.raw();
    let system = std::mem::replace(
        fonts,
        FontSystem::new_with_locale_and_db(locale.into(), Database::new()),
    );
    *fonts = FontSystem::new_with_locale_and_db(locale.into(), system.into_locale_and_db().1);
}

/// Shared dropdown styling for toolbar controls and inspector fields.
pub fn pick_list<'a, T, L, V, Message>(
    options: L,
    selected: Option<V>,
    on_selected: impl Fn(T) -> Message + 'a,
) -> iced::widget::PickList<'a, T, L, V, Message>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
    Message: Clone + 'a,
{
    iced::widget::pick_list(options, selected, on_selected)
        .handle(iced::widget::pick_list::Handle::Arrow {
            size: Some(iced::Pixels(9.)),
        })
        .style(dropdown)
        .menu_style(dropdown_menu)
}

pub fn dropdown(
    theme: &Theme,
    status: iced::widget::pick_list::Status,
) -> iced::widget::pick_list::Style {
    let colors = panel_colors(theme);
    let active = !matches!(status, iced::widget::pick_list::Status::Active);
    let background = if active { colors.hover } else { colors.raised };
    iced::widget::pick_list::Style {
        text_color: theme.palette().text,
        placeholder_color: readable(
            muted(theme),
            &[background],
            reshiki::color_contrast::TEXT_TARGET,
        ),
        handle_color: muted(theme),
        background: background.into(),
        border: iced::Border {
            color: if active {
                focus_border(theme, background)
            } else {
                colors.control_border
            },
            width: if active { 2. } else { 1. },
            radius: 6.0.into(),
        },
    }
}

pub fn dropdown_menu(theme: &Theme) -> iced::overlay::menu::Style {
    let colors = panel_colors(theme);
    iced::overlay::menu::Style {
        background: colors.card.into(),
        border: iced::Border {
            color: colors.border,
            width: 1.,
            radius: 6.0.into(),
        },
        text_color: theme.palette().text,
        selected_text_color: colors.selection_text,
        selected_background: colors.selection.into(),
        shadow: surface_shadow(iced::Shadow {
            color: Color::from_rgba(0., 0., 0., if is_dark(theme) { 0.25 } else { 0.1 }),
            offset: iced::Vector::new(0., 3.),
            blur_radius: 12.,
        }),
    }
}

/// A raised panel used by modal dialogs, menus and popovers.
pub fn panel_surface(
    theme: &Theme,
    radius: f32,
    shadow: iced::Shadow,
) -> iced::widget::container::Style {
    let colors = panel_colors(theme);
    iced::widget::container::Style {
        background: Some(colors.card.into()),
        text_color: Some(theme.palette().text),
        border: iced::Border {
            color: colors.border,
            width: 1.,
            radius: radius.into(),
        },
        shadow: surface_shadow(shadow),
        ..Default::default()
    }
}

pub fn surface_shadow(shadow: iced::Shadow) -> iced::Shadow {
    // Windows uses Tiny Skia. Its shadow pass ignores the damage clip and
    // repeatedly blends over retained pixels during partial redraws, darkening
    // even the inside of menus and dialogs. Keep their surface borders instead.
    if cfg!(windows) {
        iced::Shadow::default()
    } else {
        shadow
    }
}

// Application surfaces use charcoal rather than the canvas's pure black paper.
fn surface(theme: &Theme, c: Color) -> Color {
    if is_dark(theme)
        && c.r.min(c.g).min(c.b) > 0.9
        && c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b) < 0.06
    {
        return Color {
            a: c.a,
            ..panel_colors(theme).panel
        };
    }
    themed(theme, c)
}

pub fn container(
    theme: &Theme,
    mut style: iced::widget::container::Style,
) -> iced::widget::container::Style {
    if let Some(iced::Background::Color(c)) = style.background
        && c.a == 1.
    {
        style.background = Some(surface(theme, c).into());
    }
    style.text_color = Some(
        style
            .text_color
            .map_or(theme.palette().text, |c| themed(theme, c)),
    );
    style.border.color = themed(theme, style.border.color);
    style
}
pub fn text_color(color: Color) -> impl Fn(&Theme) -> iced::widget::text::Style {
    move |theme| iced::widget::text::Style {
        color: Some(themed(theme, color)),
    }
}

/// Neutral rounded inputs share surfaces and focus accents with dropdowns.
pub fn text_input<'a, Message: Clone + 'a>(
    placeholder: &str,
    value: &str,
) -> iced::widget::TextInput<'a, Message> {
    iced::widget::text_input(placeholder, value).style(input_style)
}
pub fn input_style(
    theme: &Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    use iced::widget::{pick_list, text_input};
    let focused = matches!(status, text_input::Status::Focused { .. });
    let hovered = matches!(status, text_input::Status::Hovered);
    let dropdown = dropdown(
        theme,
        if focused || hovered {
            pick_list::Status::Hovered
        } else {
            pick_list::Status::Active
        },
    );
    let disabled = matches!(status, text_input::Status::Disabled);
    text_input::Style {
        background: dropdown.background,
        border: dropdown.border,
        icon: dropdown.handle_color,
        placeholder: dropdown.placeholder_color,
        value: if disabled {
            dropdown.placeholder_color
        } else {
            dropdown.text_color
        },
        selection: if is_dark(theme) {
            Color::from_rgb8(39, 87, 75)
        } else {
            Color::from_rgb8(194, 228, 217)
        },
    }
}

/// Multi-line and rich text fields look like [`input_style`] inputs.
pub fn editor_style(
    theme: &Theme,
    status: iced::widget::text_editor::Status,
) -> iced::widget::text_editor::Style {
    use iced::widget::{text_editor, text_input::Status as Input};
    let field = input_style(
        theme,
        match status {
            text_editor::Status::Active => Input::Active,
            text_editor::Status::Hovered => Input::Hovered,
            text_editor::Status::Focused { is_hovered } => Input::Focused { is_hovered },
            text_editor::Status::Disabled => Input::Disabled,
        },
    );
    text_editor::Style {
        background: field.background,
        border: field.border,
        placeholder: field.placeholder,
        value: field.value,
        selection: field.selection,
    }
}

/// The mint button. On the dark theme its label is dark ink, which reads
/// better on mint than white; disabled, it fades with the button.
pub fn primary(theme: &Theme, status: iced::widget::button::Status) -> iced::widget::button::Style {
    use iced::widget::button::Status;
    let mut style = iced::widget::button::primary(theme, status);
    style.border.radius = 6.0.into();
    if status == Status::Disabled {
        style.background = Some(panel_colors(theme).raised.into());
        style.text_color = panel_colors(theme).disabled;
        return style;
    }
    // Dark ink on the bright dark-mode teal, white on the deep light-mode one.
    // Hover moves the fill away from the label (iced's `strong` lightens the
    // light-mode teal toward white text), so every state keeps AA contrast.
    let (ink, away) = if is_dark(theme) {
        (Color::from_rgb8(14, 42, 32), Color::WHITE)
    } else {
        (style.text_color, Color::BLACK)
    };
    let hover = if status == Status::Hovered { 0.15 } else { 0. };
    let fill = iced::theme::palette::mix(theme.palette().primary, away, hover);
    style.background = Some(fill.into());
    style.text_color = ink;
    style
}
/// Final destructive commands use the theme's danger color.
pub fn destructive(
    theme: &Theme,
    status: iced::widget::button::Status,
) -> iced::widget::button::Style {
    use iced::widget::button::{Status, Style};
    if status == Status::Disabled {
        return secondary(theme, status);
    }
    let danger = panel_colors(theme).danger;
    let colors = if status == Status::Hovered {
        danger.strong
    } else {
        danger.base
    };
    Style {
        background: Some(colors.color.into()),
        text_color: readable(
            colors.text,
            &[colors.color],
            reshiki::color_contrast::TEXT_TARGET,
        ),
        border: iced::border::rounded(6),
        ..Default::default()
    }
}

/// A button with only a border, for choices beside a filled one and for
/// actions that are easy to undo.
pub fn outline(theme: &Theme, status: iced::widget::button::Status) -> iced::widget::button::Style {
    use iced::widget::button;
    let mut style = secondary(theme, status);
    if !matches!(status, button::Status::Hovered | button::Status::Pressed) {
        style.background = None;
    }
    style
}
pub fn secondary(
    theme: &Theme,
    status: iced::widget::button::Status,
) -> iced::widget::button::Style {
    use iced::widget::{button, pick_list};
    let field = dropdown(
        theme,
        if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            pick_list::Status::Hovered
        } else {
            pick_list::Status::Active
        },
    );
    button::Style {
        background: Some(field.background),
        text_color: if matches!(status, button::Status::Disabled) {
            panel_colors(theme).disabled
        } else {
            field.text_color
        },
        border: field.border,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests;

/// Closes an open drop-down list on Escape, like the app's own popovers.
/// iced's pick list ignores the key. Its open menu takes Escape first, so
/// nothing behind it (the drawing, a style draft) acts on the key; the list
/// then closes on the next event, as a press it did not get from its menu.
pub fn close_on_escape<'a, Message: 'a>(
    content: impl Into<iced::Element<'a, Message>>,
) -> iced::Element<'a, Message> {
    iced::Element::new(CloseOnEscape(content.into()))
}

struct CloseOnEscape<'a, Message>(iced::Element<'a, Message>);

/// Set by the open menu on Escape; the list closes on the next update.
struct Closing(bool);

impl<Message> widget::Widget<Message, Theme, iced::Renderer> for CloseOnEscape<'_, Message> {
    fn size(&self) -> iced::Size<iced::Length> {
        self.0.as_widget().size()
    }
    fn size_hint(&self) -> iced::Size<iced::Length> {
        self.0.as_widget().size_hint()
    }
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<Closing>()
    }
    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(Closing(false))
    }
    fn children(&self) -> Vec<widget::Tree> {
        vec![widget::Tree::new(&self.0)]
    }
    fn diff(&self, tree: &mut widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.0));
    }
    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Some(child) = tree.children.first_mut() else {
            return layout::Node::default();
        };
        self.0.as_widget_mut().layout(child, renderer, limits)
    }
    fn draw(
        &self,
        tree: &widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        if let Some(child) = tree.children.first() {
            self.0
                .as_widget()
                .draw(child, renderer, theme, style, layout, cursor, viewport);
        }
    }
    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        if let Some(child) = tree.children.first_mut() {
            self.0
                .as_widget_mut()
                .operate(child, layout, renderer, operation);
        }
    }
    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &iced::Rectangle,
    ) {
        let Some(child) = tree.children.first_mut() else {
            return;
        };
        let closing = tree.state.downcast_mut::<Closing>();
        if std::mem::replace(&mut closing.0, false) {
            // An open list closes on a press its menu did not take. Without a
            // cursor, a closed list ignores it.
            let mut messages = Vec::new();
            self.0.as_widget_mut().update(
                child,
                &iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
                layout,
                iced::mouse::Cursor::Unavailable,
                renderer,
                clipboard,
                &mut Shell::new(&mut messages),
                viewport,
            );
            messages.into_iter().for_each(|m| shell.publish(m));
            // The menu is gone: lay out the overlays left, such as a hint.
            shell.invalidate_layout();
            shell.request_redraw();
        }
        self.0.as_widget_mut().update(
            child, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }
    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        tree.children
            .first()
            .map_or_else(Default::default, |child| {
                self.0
                    .as_widget()
                    .mouse_interaction(child, layout, cursor, viewport, renderer)
            })
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let menu = self.0.as_widget_mut().overlay(
            tree.children.first_mut()?,
            layout,
            renderer,
            viewport,
            translation,
        )?;
        let closing = &mut tree.state.downcast_mut::<Closing>().0;
        Some(overlay::Element::new(Box::new(EscapeMenu {
            menu,
            closing,
        })))
    }
}

struct EscapeMenu<'b, Message> {
    menu: overlay::Element<'b, Message, Theme, iced::Renderer>,
    closing: &'b mut bool,
}

impl<Message> overlay::Overlay<Message, Theme, iced::Renderer> for EscapeMenu<'_, Message> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: iced::Size) -> layout::Node {
        self.menu.as_overlay_mut().layout(renderer, bounds)
    }
    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
    ) {
        self.menu
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }
    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.menu
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }
    fn update(
        &mut self,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        use iced::keyboard::{Event::KeyPressed, Key, key::Named};
        // Closing: later events in the batch go to the list, which closes first.
        if *self.closing {
            return;
        }
        if let iced::Event::Keyboard(KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        }) = event
        {
            *self.closing = true;
            shell.capture_event();
            shell.request_redraw();
            return;
        }
        self.menu
            .as_overlay_mut()
            .update(event, layout, cursor, renderer, clipboard, shell);
    }
    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        self.menu
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }
    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &iced::Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, iced::Renderer>> {
        self.menu.as_overlay_mut().overlay(layout, renderer)
    }
    fn index(&self) -> f32 {
        self.menu.as_overlay().index()
    }
}
