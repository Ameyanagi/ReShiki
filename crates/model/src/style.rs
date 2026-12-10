//! Default ACS structure settings, shared with the exchange worker.
pub mod units;
use resvg::usvg::{self, fontdb};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError, RwLock, RwLockReadGuard},
};

/// Display notation for hydrogen-2 and hydrogen-3; atom isotopes stay numeric.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HydrogenIsotopes {
    /// Use D/T unless another labelled nuclide occurs in the molecule.
    #[default]
    Auto,
    Letters,
    MassNumbers,
}
impl HydrogenIsotopes {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Letters, Self::MassNumbers];

    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}
impl std::fmt::Display for HydrogenIsotopes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "Auto",
            Self::Letters => "D, T",
            Self::MassNumbers => "²H, ³H",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawingStyle {
    pub name: String,
    pub font_family: String,
    pub bond_length_world: f32,
    pub bond_length_pt: f32,
    pub font_size_pt: f32,
    pub line_width_pt: f32,
    pub bold_width_pt: f32,
    pub margin_width_pt: f32,
    pub hash_spacing_pt: f32,
    pub bond_spacing_ratio: f32,
    /// Extra gap around a front stroke where a rear bond or ring curve passes behind it.
    #[serde(
        default = "legacy_crossing_clearance",
        skip_serializing_if = "is_legacy_crossing_clearance"
    )]
    pub crossing_clearance_pt: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub center_chain_double_bonds: bool,
    /// Draw a wedge and hash pair at stereocentres with four explicit substituents.
    #[serde(default, skip_serializing_if = "is_false")]
    pub two_wedge_stereocentres: bool,
    /// Keep explicit hydrogen labels at stereogenic ring junctions during layout.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub ring_fusion_hydrogens: bool,
    /// Mark unknown alkene geometry with a wavy substituent bond.
    #[serde(default, skip_serializing_if = "is_false")]
    pub wavy_unknown_alkenes: bool,
    pub png_dpi: u32,
    /// Print radical-ion charges first, as commonly used in mass spectrometry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub charge_before_radical: bool,
    /// Choose hydrogen isotope labels without changing chemical identity.
    #[serde(default, skip_serializing_if = "HydrogenIsotopes::is_auto")]
    pub hydrogen_isotopes: HydrogenIsotopes,
}
fn yes() -> bool {
    true
}
fn is_true(value: &bool) -> bool {
    *value
}
fn is_false(value: &bool) -> bool {
    !value
}
/// Crossing clearance for new drawings and built-in styles.
pub const CROSSING_CLEARANCE_PT: f32 = 0.8;
/// Crossing clearance when a file does not specify one.
pub const LEGACY_CROSSING_CLEARANCE_PT: f32 = 1.1;
fn legacy_crossing_clearance() -> f32 {
    LEGACY_CROSSING_CLEARANCE_PT
}
pub(crate) fn is_legacy_crossing_clearance(value: &f32) -> bool {
    value.to_bits() == LEGACY_CROSSING_CLEARANCE_PT.to_bits()
}
impl Default for DrawingStyle {
    fn default() -> Self {
        (*DEFAULT).clone()
    }
}
pub static DEFAULT: LazyLock<DrawingStyle> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../assets/drawing_style.json")).unwrap_or_else(|_| {
        DrawingStyle {
            name: "JACS / ACS".into(),
            font_family: "Arial".into(),
            bond_length_world: 42.,
            bond_length_pt: 14.4,
            font_size_pt: 10.,
            line_width_pt: 0.6,
            bold_width_pt: 2.,
            margin_width_pt: 1.6,
            hash_spacing_pt: 2.5,
            bond_spacing_ratio: 0.18,
            crossing_clearance_pt: CROSSING_CLEARANCE_PT,
            center_chain_double_bonds: false,
            two_wedge_stereocentres: false,
            ring_fusion_hydrogens: true,
            wavy_unknown_alkenes: false,
            png_dpi: 1200,
            charge_before_radical: false,
            hydrogen_isotopes: HydrogenIsotopes::Auto,
        }
    })
});
static LEGACY_DEFAULT: LazyLock<DrawingStyle> = LazyLock::new(|| DrawingStyle {
    crossing_clearance_pt: LEGACY_CROSSING_CLEARANCE_PT,
    ..DrawingStyle::default()
});
impl DrawingStyle {
    pub(crate) fn legacy_default() -> Self {
        (*LEGACY_DEFAULT).clone()
    }
    /// Matches the drawing style implied by an absent native style.
    pub fn is_legacy_default(&self) -> bool {
        self == &*LEGACY_DEFAULT
    }
    pub fn is_default(&self) -> bool {
        self == &*DEFAULT
    }
    pub fn text_style(&self) -> crate::typography::TextStyle {
        crate::typography::TextStyle {
            family: self.font_family.clone(),
            size_pt: self.font_size_pt,
            ..Default::default()
        }
    }
    /// Molecular projections use one fixed-length drawing bond per 1.54 Å,
    /// the conventional length of an ordinary carbon–carbon single bond.
    pub fn molecular_units_per_angstrom(&self) -> f32 {
        self.bond_length_world / 1.54
    }
    pub fn set_bond_length(&mut self, points: f32) {
        self.bond_length_pt = points;
        self.bond_length_world = self.world(points);
    }
    pub fn validate(&self) -> Result<(), String> {
        self.text_style().validate()?;
        if self.name.trim().is_empty() || self.name.len() > 120 {
            return Err("Give the drawing style a name of 1–120 characters.".into());
        }
        for dimension in units::Dimension::ALL {
            dimension.validate(dimension.get(self), units::Unit::Points)?;
        }
        let spacing = self.bond_spacing_ratio * 100.;
        if !spacing.is_finite() || !(5. ..=40.).contains(&spacing) {
            return Err("Bond spacing must be between 5 and 40%.".into());
        }
        if self.bold_width_pt < self.line_width_pt {
            return Err("Bold width must be at least the line width.".into());
        }
        if !self.bond_length_world.is_finite()
            || (self.bond_length_world - self.world(self.bond_length_pt)).abs() > 0.001
        {
            return Err("Drawing style uses incompatible coordinate units.".into());
        }
        if self.png_dpi != 1200 {
            return Err("Drawing styles currently use 1200 dpi PNG output.".into());
        }
        Ok(())
    }
    pub fn points_per_world(&self) -> f32 {
        // Document coordinates retain physical size when style defaults change.
        14.4 / 42.
    }
    pub fn world(&self, points: f32) -> f32 {
        points / self.points_per_world()
    }
    pub fn font_size(&self) -> f32 {
        self.world(self.font_size_pt)
    }
    pub fn line_width(&self) -> f32 {
        self.world(self.line_width_pt)
    }
    pub fn line_height(&self) -> f32 {
        self.font_size() * 1.2
    }
}

struct Fonts {
    /// Shared with every export's usvg tree, so parsing an SVG neither scans
    /// the system fonts again nor copies the database.
    db: Arc<resvg::usvg::fontdb::Database>,
    names: &'static [&'static str],
    /// Families of the fonts added at runtime, searched after the usual
    /// fallbacks for glyphs a label's own font lacks.
    added: Vec<&'static str>,
}

static FONTS: LazyLock<RwLock<Fonts>> = LazyLock::new(|| {
    let mut db = resvg::usvg::fontdb::Database::new();
    load_fonts(&mut db);
    #[cfg(not(target_arch = "wasm32"))]
    font::keep_resident(&mut db, &[&DEFAULT.font_family]);
    let names = family_names(&db);
    RwLock::new(Fonts {
        db: Arc::new(db),
        names,
        added: Vec::new(),
    })
});

fn fonts() -> RwLockReadGuard<'static, Fonts> {
    FONTS.read().unwrap_or_else(PoisonError::into_inner)
}

/// The fonts text is measured with, for drawing and export: one database for
/// the whole process, so exports reuse it instead of loading their own.
pub fn fontdb() -> Arc<resvg::usvg::fontdb::Database> {
    fonts().db.clone()
}

/// Fonts a page added at runtime, after the system's or the bundled ones.
static ADDED: Mutex<Vec<resvg::usvg::fontdb::Source>> = Mutex::new(Vec::new());

/// Load fonts for text measurement and drawing: system fonts on the desktop,
/// bundled Arial when absent, then any fonts added at runtime.
pub fn load_fonts(db: &mut resvg::usvg::fontdb::Database) {
    #[cfg(not(target_arch = "wasm32"))]
    db.load_system_fonts();
    load_bundled_fonts(db);
    for source in added_fonts(0) {
        db.load_font_source(source);
    }
    prefer_added_arial(db);
}

/// Use an Arial added at runtime instead of the bundled stand-in, for each
/// weight and style it supplies. A renderer with its own font database calls
/// this after loading [`added_fonts`].
pub fn prefer_added_arial(db: &mut resvg::usvg::fontdb::Database) {
    font::yield_arial(db);
}

/// Register the bundled Arial-compatible faces when the database lacks Arial.
/// Native builds also supply Helvetica when absent, while retaining an existing
/// generic sans-serif preference and leaving installed Arial faces untouched.
pub fn load_bundled_fonts(db: &mut resvg::usvg::fontdb::Database) {
    font::load_bundled(db);
    font::load_symbols(db);
}

/// Add a TrueType or OpenType font (or collection) for measuring, drawing and
/// export, as the browser does with a page's fonts. Labels whose own family
/// lacks a glyph fall back to it. Returns how many faces it holds.
pub fn add_font(bytes: Vec<u8>) -> Result<usize, String> {
    let source = resvg::usvg::fontdb::Source::Binary(Arc::new(bytes));
    let mut fonts = FONTS.write().unwrap_or_else(PoisonError::into_inner);
    // Trees parsed earlier keep the database they were laid out with.
    let db = Arc::make_mut(&mut fonts.db);
    let ids = db.load_font_source(source.clone());
    if ids.is_empty() {
        return Err("Not a TrueType or OpenType font".into());
    }
    font::yield_arial(db);
    fonts.names = family_names(&fonts.db);
    for id in &ids {
        let families = fonts.db.face(*id).map(|face| face.families.clone());
        for (family, _) in families.unwrap_or_default() {
            let name = fonts.names.iter().find(|name| **name == family).copied();
            if let Some(name) = name
                && !fonts.added.contains(&name)
            {
                fonts.added.push(name);
            }
        }
    }
    ADDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(source);
    let faces = ids.len();
    drop(fonts);
    GLYPHS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    GLYPH_INK
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    GLYPH_REACH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    CLUSTERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    Ok(faces)
}

/// The fonts added since the first `from`; their count changes with each
/// [`add_font`], so a renderer with its own font database can catch up.
pub fn added_fonts(from: usize) -> Vec<resvg::usvg::fontdb::Source> {
    let added = ADDED.lock().unwrap_or_else(PoisonError::into_inner);
    added.get(from..).unwrap_or_default().to_vec()
}

/// How many fonts were added at runtime; caches of laid-out text compare it.
pub fn font_generation() -> usize {
    ADDED.lock().unwrap_or_else(PoisonError::into_inner).len()
}

/// Whether any loaded face draws `c`.
pub fn has_glyph(c: char) -> bool {
    let fonts = fonts();
    fonts.db.faces().any(|face| {
        fonts
            .db
            .with_face_data(face.id, |bytes, index| {
                ttf_parser::Face::parse(bytes, index)
                    .ok()
                    .and_then(|face| face.glyph_index(c))
            })
            .flatten()
            .is_some()
    })
}

mod font;

#[cfg(test)]
#[path = "style/added_font_tests.rs"]
mod added_font_tests;
#[cfg(test)]
#[path = "style/serialization_tests.rs"]
mod serialization_tests;

#[cfg(test)]
#[path = "style/stereo_options_tests.rs"]
mod stereo_options_tests;
#[cfg(test)]
#[path = "style/tests.rs"]
mod tests;

/// Measure advances in the same font used by the drawing renderers.
pub fn text_width(text: &str, size: f32) -> f32 {
    styled_text_width(text, size, &crate::typography::TextStyle::default())
}

pub fn text_ascent(style: &crate::typography::TextStyle) -> f32 {
    text_ascent_ratio(style) * style.size()
}

fn text_ascent_ratio(style: &crate::typography::TextStyle) -> f32 {
    use fontdb::{Family, Query};
    let fonts = fonts();
    let weight = fontdb::Weight(if style.bold { 700 } else { 400 });
    fonts
        .db
        .query(&Query {
            families: &[Family::Name(&style.family), Family::SansSerif],
            weight,
            style: if style.italic {
                resvg::usvg::fontdb::Style::Italic
            } else {
                resvg::usvg::fontdb::Style::Normal
            },
            ..Query::default()
        })
        .or_else(|| glyph_face('N', style, &fonts))
        .and_then(|id| ascent_ratio(&fonts.db, id, weight.0))
        .unwrap_or(0.9)
}

fn ascent_ratio(db: &fontdb::Database, id: fontdb::ID, weight: u16) -> Option<f32> {
    db.with_face_data(id, |bytes, index| {
        let face = font::face(bytes, index, weight)?;
        Some(face.ascender() as f32 / face.units_per_em() as f32)
    })
    .flatten()
}

/// Resolve SVG text the same way for baseline measurements and vector or raster export.
pub fn svg_font_resolver() -> usvg::FontResolver<'static> {
    usvg::FontResolver {
        select_font: Box::new(select_svg_font),
        select_fallback: usvg::FontResolver::default_fallback_selector(),
    }
}

fn select_svg_font(font: &usvg::Font, db: &mut Arc<fontdb::Database>) -> Option<fontdb::ID> {
    static SELECT_DEFAULT: LazyLock<usvg::FontSelectionFn<'static>> =
        LazyLock::new(usvg::FontResolver::default_font_selector);
    SELECT_DEFAULT(font, db).or_else(|| {
        let family = font.families().iter().find_map(|family| match family {
            usvg::FontFamily::Named(name) => Some(name.as_str()),
            _ => None,
        })?;
        // usvg selects the base face before it exposes characters;
        // its default glyph fallback handles the rest of the span.
        resolve_font(
            db,
            family,
            fontdb::Weight(font.weight()),
            font.style().into(),
            'N',
        )
    })
}

pub(crate) fn svg_ascent_ratio(style: &crate::typography::TextStyle) -> f32 {
    static DEFAULT_FAMILY: LazyLock<String> =
        LazyLock::new(|| usvg::Options::default().font_family);
    let font = usvg::Font::from_svg_family(
        &style.family,
        &DEFAULT_FAMILY,
        if style.italic {
            usvg::FontStyle::Italic
        } else {
            usvg::FontStyle::Normal
        },
        usvg::FontStretch::Normal,
        if style.bold { 700 } else { 400 },
    );
    let mut db = fontdb();
    select_svg_font(&font, &mut db)
        .and_then(|id| ascent_ratio(&db, id, font.weight()))
        .unwrap_or_else(|| text_ascent_ratio(style))
}

pub fn styled_text_width(text: &str, size: f32, style: &crate::typography::TextStyle) -> f32 {
    use unicode_segmentation::UnicodeSegmentation;
    text.graphemes(true)
        .map(|cluster| cluster_metrics(cluster, style).1 * size)
        .sum()
}

/// The platform's Latin interface font. Japanese fonts center "…" and other
/// punctuation; CJK text in the interface falls back per script instead.
const UI_FONTS: &[&str] = &[
    #[cfg(target_os = "macos")]
    "Helvetica Neue",
    #[cfg(windows)]
    "Segoe UI",
    #[cfg(not(any(target_os = "macos", windows)))]
    "Noto Sans",
    #[cfg(not(any(target_os = "macos", windows)))]
    "DejaVu Sans",
];

/// Sans-serif faces for glyphs a label's own font lacks. Explicit Japanese
/// sans-serif avoids the platform's generic CJK serif fallback.
const UI_FONT_FALLBACKS: &[&str] = &[
    "Hiragino Sans",
    "Hiragino Kaku Gothic ProN",
    "Yu Gothic",
    "Meiryo",
    "Noto Sans CJK JP",
    "Noto Sans JP",
    "Arial",
    "DejaVu Sans",
];

/// The interface font: the platform's Latin sans-serif, else the first
/// installed fallback. Chemical labels retain their document style.
pub fn ui_font_family() -> &'static str {
    UI_FONTS
        .iter()
        .chain(UI_FONT_FALLBACKS)
        .find_map(|name| {
            fonts()
                .names
                .iter()
                .find(|available| *available == name)
                .copied()
        })
        .unwrap_or("Arial")
}

/// The families a label's glyph is looked up in, in order: its own, the
/// generic sans-serif, the UI fallbacks, then the fonts added at runtime.
fn fallback_families<'a>(
    family: &'a str,
    db: &'a resvg::usvg::fontdb::Database,
    added: &'a [&str],
) -> impl Iterator<Item = &'a str> {
    std::iter::once(family)
        .chain(std::iter::once(
            db.family_name(&resvg::usvg::fontdb::Family::SansSerif),
        ))
        .chain(UI_FONT_FALLBACKS.iter().copied())
        .chain(added.iter().copied())
}

/// Resolve a glyph in the measuring database's fallback order. After named
/// families, match the canvas's last resort: the installed face nearest the
/// requested style, stretch and weight that contains the glyph (hidden system
/// faces such as `.LastResort` excepted). Labels are sans-serif, so a sans
/// family wins over serif and monospaced ones, then database order decides.
pub fn resolve_font(
    db: &resvg::usvg::fontdb::Database,
    family: &str,
    weight: resvg::usvg::fontdb::Weight,
    style: resvg::usvg::fontdb::Style,
    c: char,
) -> Option<resvg::usvg::fontdb::ID> {
    let added = fonts().added.clone();
    resolve_font_in(db, family, weight, style, c, &added)
}

fn resolve_font_in(
    db: &resvg::usvg::fontdb::Database,
    family: &str,
    weight: resvg::usvg::fontdb::Weight,
    style: resvg::usvg::fontdb::Style,
    c: char,
    added: &[&str],
) -> Option<resvg::usvg::fontdb::ID> {
    use resvg::usvg::fontdb::{Family, Query};
    let has_glyph = |id| {
        db.with_face_data(id, |bytes, index| {
            font::face(bytes, index, weight.0)?.glyph_index(c)
        })
        .flatten()
        .is_some()
    };
    fallback_families(family, db, added)
        .filter(|name| !name.starts_with('.'))
        .find_map(|name| {
            db.query(&Query {
                families: &[Family::Name(name)],
                weight,
                style,
                ..Default::default()
            })
            .filter(|id| has_glyph(*id))
        })
        .or_else(|| {
            db.faces()
                .filter(|face| {
                    !hidden(face)
                        && !face
                            .families
                            .iter()
                            .any(|(name, _)| name == font::BUNDLED_FAMILY)
                        && has_glyph(face.id)
                })
                .min_by_key(|face| {
                    (
                        face.style != style,
                        !face.families.iter().any(|(name, _)| name.contains("Sans")),
                        face.monospaced,
                        face.stretch != resvg::usvg::fontdb::Stretch::Normal,
                        face.weight.0.abs_diff(weight.0),
                    )
                })
                .map(|face| face.id)
        })
        .or_else(|| {
            [font::BUNDLED_FAMILY, font::SYMBOLS_FAMILY]
                .into_iter()
                .find_map(|name| {
                    db.query(&Query {
                        families: &[Family::Name(name)],
                        weight,
                        style,
                        ..Default::default()
                    })
                    .filter(|id| has_glyph(*id))
                })
        })
}

fn hidden(face: &resvg::usvg::fontdb::FaceInfo) -> bool {
    face.families
        .first()
        .is_none_or(|(name, _)| name.starts_with('.'))
}

fn glyph_face(
    c: char,
    style: &crate::typography::TextStyle,
    fonts: &Fonts,
) -> Option<resvg::usvg::fontdb::ID> {
    use resvg::usvg::fontdb::{Style, Weight};
    resolve_font_in(
        &fonts.db,
        &style.family,
        Weight(if style.bold { 700 } else { 400 }),
        if style.italic {
            Style::Italic
        } else {
            Style::Normal
        },
        c,
        &fonts.added,
    )
}

type GlyphKey = (String, bool, bool, char);
type GlyphMetrics = (&'static str, f32);
static GLYPHS: LazyLock<Mutex<HashMap<GlyphKey, GlyphMetrics>>> = LazyLock::new(Default::default);

/// Resolve a font that actually contains the glyph and measure that same face.
/// Cache bounded metrics so repeated scene layout never rereads every font file.
pub fn glyph_metrics(c: char, style: &crate::typography::TextStyle) -> GlyphMetrics {
    let key = (style.family.clone(), style.bold, style.italic, c);
    if let Ok(cache) = GLYPHS.lock()
        && let Some(result) = cache.get(&key)
    {
        return *result;
    }
    let fonts = fonts();
    let result = glyph_metrics_in(c, style, &fonts);
    drop(fonts);
    if let Ok(mut cache) = GLYPHS.lock() {
        if cache.len() >= 16384 {
            cache.clear();
        }
        cache.insert(key, result);
    }
    result
}

fn glyph_metrics_in(c: char, style: &crate::typography::TextStyle, fonts: &Fonts) -> GlyphMetrics {
    glyph_face(c, style, fonts)
        .and_then(|id| {
            let family = face_family(id, style, fonts)?;
            fonts
                .db
                .with_face_data(id, |bytes, index| {
                    let face = font::face(bytes, index, if style.bold { 700 } else { 400 })?;
                    let advance = face.glyph_hor_advance(face.glyph_index(c)?)?;
                    Some((family, advance as f32 / face.units_per_em() as f32))
                })
                .flatten()
        })
        .unwrap_or_else(|| {
            let family = fonts.names.iter().find(|n| **n == style.family);
            (family.copied().unwrap_or("Arial"), 0.6)
        })
}

/// The family name a face is exported under, preferring the style's own
/// name or alias for it.
fn face_family(
    id: resvg::usvg::fontdb::ID,
    style: &crate::typography::TextStyle,
    fonts: &Fonts,
) -> Option<&'static str> {
    let info = fonts.db.face(id)?;
    // Preserve a named match (including aliases) in exported SVG.
    let name = fallback_families(&style.family, &fonts.db, &fonts.added)
        .find(|name| info.families.iter().any(|(n, _)| n == name))
        .or_else(|| info.families.first().map(|(name, _)| name.as_str()))?;
    fonts
        .names
        .iter()
        .copied()
        .find(|n| *n == name)
        .or((name == font::SYMBOLS_FAMILY).then_some(font::SYMBOLS_FAMILY))
}

type ClusterKey = (String, bool, bool, String);
static CLUSTERS: LazyLock<Mutex<HashMap<ClusterKey, GlyphMetrics>>> =
    LazyLock::new(Default::default);

/// A grapheme cluster's family and advance in ems, as one piece the shaper
/// draws: an emoji with a variation selector, joiner, skin tone or flag pair,
/// or a letter with combining marks. An emoji sequence is set in the emoji
/// face. One character is measured as `glyph_metrics` does.
pub fn cluster_metrics(cluster: &str, style: &crate::typography::TextStyle) -> GlyphMetrics {
    let mut chars = cluster.chars();
    let first = chars.next().unwrap_or(' ');
    if chars.next().is_none() {
        return glyph_metrics(first, style);
    }
    let key = (
        style.family.clone(),
        style.bold,
        style.italic,
        cluster.to_owned(),
    );
    if let Ok(cache) = CLUSTERS.lock()
        && let Some(result) = cache.get(&key)
    {
        return *result;
    }
    // The system's colour emoji face, else the family a lone emoji resolves
    // to. A monochrome symbol face may also cover emoji, so name comes first.
    let emoji = emoji_sequence(cluster).then(|| {
        let installed = {
            let fonts = fonts();
            EMOJI_FAMILIES
                .iter()
                .find_map(|family| fonts.names.iter().copied().find(|name| name == family))
        };
        installed.unwrap_or_else(|| glyph_metrics('\u{1F600}', style).0)
    });
    let fonts = fonts();
    let result = cluster_metrics_in(cluster, first, emoji, style, &fonts);
    drop(fonts);
    if let Ok(mut cache) = CLUSTERS.lock() {
        if cache.len() >= 16384 {
            cache.clear();
        }
        cache.insert(key, result);
    }
    result
}

fn cluster_metrics_in(
    cluster: &str,
    first: char,
    emoji: Option<&str>,
    style: &crate::typography::TextStyle,
    fonts: &Fonts,
) -> GlyphMetrics {
    use resvg::usvg::fontdb::{Family, Query, Style, Weight};
    let weight = if style.bold { 700 } else { 400 };
    let has = |id| {
        fonts
            .db
            .with_face_data(id, |bytes, index| {
                font::face(bytes, index, weight)?.glyph_index(first)
            })
            .flatten()
            .is_some()
    };
    emoji
        .and_then(|family| {
            fonts.db.query(&Query {
                families: &[Family::Name(family)],
                weight: Weight(weight),
                style: if style.italic {
                    Style::Italic
                } else {
                    Style::Normal
                },
                ..Default::default()
            })
        })
        .filter(|id| has(*id))
        .or_else(|| glyph_face(first, style, fonts))
        .and_then(|id| {
            let family = face_family(id, style, fonts)?;
            fonts
                .db
                .with_face_data(id, |bytes, index| {
                    let face = rustybuzz::Face::from_face(font::face(bytes, index, weight)?);
                    let mut buffer = rustybuzz::UnicodeBuffer::new();
                    buffer.push_str(cluster);
                    let shaped = rustybuzz::shape(&face, &[], buffer);
                    let advance: i32 = shaped.glyph_positions().iter().map(|p| p.x_advance).sum();
                    Some((family, advance as f32 / face.units_per_em() as f32))
                })
                .flatten()
        })
        .unwrap_or_else(|| glyph_metrics_in(first, style, fonts))
}

/// Colour emoji faces on macOS, Windows and Linux.
const EMOJI_FAMILIES: &[&str] = &["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"];

/// A cluster the system draws as one emoji: it asks for emoji presentation,
/// joins emoji, or holds a skin tone, flag letters, a keycap or a tag.
fn emoji_sequence(cluster: &str) -> bool {
    cluster.chars().any(|c| {
        matches!(
            c,
            '\u{FE0F}'
                | '\u{200D}'
                | '\u{20E3}'
                | '\u{1F1E6}'..='\u{1F1FF}'
                | '\u{1F3FB}'..='\u{1F3FF}'
                | '\u{E0020}'..='\u{E007F}'
        )
    })
}

static GLYPH_REACH: LazyLock<Mutex<HashMap<String, Option<f32>>>> = LazyLock::new(Default::default);

/// An upper bound, in ems, on any glyph's advance and ink extent in a label
/// set in `family`, counting the fallback faces its missing glyphs come from.
/// `None` when a face has variation axes: its instances can be wider.
pub fn label_glyph_reach(family: &str) -> Option<f32> {
    if let Ok(cache) = GLYPH_REACH.lock()
        && let Some(reach) = cache.get(family)
    {
        return *reach;
    }
    let fonts = fonts();
    let chain: Vec<_> = fallback_families(family, &fonts.db, &fonts.added)
        .chain(std::iter::once(font::BUNDLED_FAMILY))
        .flat_map(|name| {
            fonts
                .db
                .faces()
                .filter(move |face| face.families.iter().any(|(n, _)| n == name))
        })
        .collect();
    // With none of them installed, labels take any face's glyphs.
    let faces = if chain.is_empty() {
        fonts.db.faces().filter(|face| !hidden(face)).collect()
    } else {
        chain
    };
    // Glyphs no face has are measured 0.6 em wide and 1 em tall.
    let mut reach = Some(1f32);
    for face in faces {
        let extent = fonts
            .db
            .with_face_data(face.id, |bytes, index| {
                let face = ttf_parser::Face::parse(bytes, index).ok()?;
                if face.is_variable() {
                    return None;
                }
                let advance = (0..face.number_of_glyphs())
                    .filter_map(|g| face.glyph_hor_advance(ttf_parser::GlyphId(g)))
                    .max()
                    .unwrap_or(0);
                let abs = |v: i16| i32::from(v).unsigned_abs();
                let b = face.global_bounding_box();
                // Ink is placed from the ascent down, as in `text_ink_shapes`.
                let ink = abs(b.x_min)
                    .max(abs(b.x_max))
                    .max(abs(face.ascender()) + abs(b.y_min).max(abs(b.y_max)));
                Some(u32::from(advance).max(ink) as f32 / f32::from(face.units_per_em()))
            })
            .flatten();
        reach = reach.zip(extent).map(|(r, e)| r.max(e));
    }
    drop(fonts);
    if let Ok(mut cache) = GLYPH_REACH.lock() {
        cache.insert(family.to_owned(), reach);
    }
    reach
}

type InkBox = (crate::document::Point, crate::document::Point);
/// A glyph's ink box and the corner radius (em) its outline leaves free.
type InkShape = (InkBox, f32);
static GLYPH_INK: LazyLock<Mutex<HashMap<GlyphKey, Option<InkShape>>>> =
    LazyLock::new(Default::default);

/// Ink boxes relative to the text's top-left origin, excluding blank line height.
/// Keep individual glyphs separate so superscripts do not mask empty corners.
pub fn text_ink_boxes(text: &str, size: f32, style: &crate::typography::TextStyle) -> Vec<InkBox> {
    text_ink_shapes(text, size, style)
        .into_iter()
        .map(|(bounds, _)| bounds)
        .collect()
}

/// `text_ink_boxes` with each glyph's ink as a rounded rectangle: the largest
/// corner radius (up to half the shorter side) that still holds the outline,
/// so O is nearly round while N and H keep the corners their stems reach.
pub fn text_ink_shapes(
    text: &str,
    size: f32,
    style: &crate::typography::TextStyle,
) -> Vec<InkShape> {
    use crate::document::Point;
    let mut x = 0.;
    let mut shapes = Vec::new();
    for cluster in unicode_segmentation::UnicodeSegmentation::graphemes(text, true) {
        let (_, advance) = cluster_metrics(cluster, style);
        // A letter's marks keep their own ink; an emoji is its first picture.
        let marks = if emoji_sequence(cluster) {
            1
        } else {
            usize::MAX
        };
        let mut local = 0.;
        for c in cluster.chars().take(marks) {
            let (_, own) = glyph_metrics(c, style);
            let key = (style.family.clone(), style.bold, style.italic, c);
            let cached = GLYPH_INK
                .lock()
                .ok()
                .and_then(|cache| cache.get(&key).copied());
            let ink = if let Some(ink) = cached {
                ink
            } else {
                let fonts = fonts();
                let ink = glyph_face(c, style, &fonts)
                    .and_then(|id| {
                        fonts.db.with_face_data(id, |bytes, index| {
                            let face =
                                font::face(bytes, index, if style.bold { 700 } else { 400 })?;
                            let glyph = face.glyph_index(c)?;
                            let bbox = face.glyph_bounding_box(glyph)?;
                            let em = face.units_per_em() as f32;
                            let ascent = face.ascender() as f32;
                            let mut outline = font::Outline::default();
                            face.outline_glyph(glyph, &mut outline);
                            Some((
                                (
                                    Point::new(
                                        bbox.x_min as f32 / em,
                                        (ascent - bbox.y_max as f32) / em,
                                    ),
                                    Point::new(
                                        bbox.x_max as f32 / em,
                                        (ascent - bbox.y_min as f32) / em,
                                    ),
                                ),
                                outline.corner_radius(bbox) / em,
                            ))
                        })
                    })
                    .flatten()
                    .or_else(|| {
                        (!c.is_whitespace())
                            .then_some(((Point::default(), Point::new(own, 1.)), 0.))
                    });
                if let Ok(mut cache) = GLYPH_INK.lock() {
                    if cache.len() >= 16384 {
                        cache.clear();
                    }
                    cache.insert(key, ink);
                }
                ink
            };
            if let Some(((lo, hi), radius)) = ink {
                shapes.push((
                    (
                        Point::new(x + (local + lo.x) * size, lo.y * size),
                        Point::new(x + (local + hi.x) * size, hi.y * size),
                    ),
                    radius * size,
                ));
            }
            local += own;
        }
        if style.underline {
            // Underline metrics differ between backends. Reserve its full band.
            shapes.push((
                (
                    Point::new(x, size * 0.8),
                    Point::new(x + advance * size, size * 1.1),
                ),
                0.,
            ));
        }
        x += advance * size;
    }
    shapes
}

/// Center the visible chemical symbol, rather than its line-height box.
pub fn label_vertical_center(text: &str, size: f32, style: &crate::typography::TextStyle) -> f32 {
    let mut font = style.clone();
    font.underline = false;
    let boxes = text_ink_boxes(text, size, &font);
    let top = boxes.iter().map(|(lo, _)| lo.y).reduce(f32::min);
    let bottom = boxes.iter().map(|(_, hi)| hi.y).reduce(f32::max);
    match (top, bottom) {
        (Some(top), Some(bottom)) => (top + bottom) / 2.,
        _ => size / 2.,
    }
}

fn family_names(db: &resvg::usvg::fontdb::Database) -> &'static [&'static str] {
    let names: std::collections::BTreeSet<_> = db
        .faces()
        .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
        .filter(|n| !n.starts_with('.') && !n.trim().is_empty() && n != font::SYMBOLS_FAMILY)
        .collect();
    // Leaked once at start and once per added font.
    names
        .into_iter()
        .map(|s| &*Box::leak(s.into_boxed_str()))
        .collect::<Vec<_>>()
        .leak()
}

pub fn font_families() -> &'static [&'static str] {
    fonts().names
}
pub fn font_name(name: &str) -> &'static str {
    font_name_in(name, &fonts())
}

fn font_name_in(name: &str, fonts: &Fonts) -> &'static str {
    let sans = fonts
        .db
        .family_name(&resvg::usvg::fontdb::Family::SansSerif);
    fonts
        .names
        .iter()
        .find(|n| **n == name)
        .or_else(|| fonts.names.iter().find(|n| **n == sans))
        .copied()
        .unwrap_or("Arial")
}

/// Outlines for compact scientific symbols, using the same default font as labels.
/// Coordinates use a baseline origin and retain counters as separate contours.
pub fn outline_text(
    text: &str,
    size: f32,
    origin: crate::document::Point,
) -> Vec<crate::graphics::PathCommand> {
    use crate::{document::Point, graphics::PathCommand};
    struct Outline {
        commands: Vec<PathCommand>,
        at: Point,
        last: Point,
        scale: f32,
    }
    impl Outline {
        fn p(&self, x: f32, y: f32) -> Point {
            self.at.offset(x * self.scale, -y * self.scale)
        }
    }
    impl ttf_parser::OutlineBuilder for Outline {
        fn move_to(&mut self, x: f32, y: f32) {
            let p = self.p(x, y);
            self.commands.push(PathCommand::Move(p));
            self.last = p;
        }
        fn line_to(&mut self, x: f32, y: f32) {
            let p = self.p(x, y);
            self.commands.push(PathCommand::Line(p));
            self.last = p;
        }
        fn quad_to(&mut self, x: f32, y: f32, x1: f32, y1: f32) {
            let c = self.p(x, y);
            let end = self.p(x1, y1);
            self.commands.push(PathCommand::Cubic(
                self.last
                    .offset((c.x - self.last.x) * 2. / 3., (c.y - self.last.y) * 2. / 3.),
                end.offset((c.x - end.x) * 2. / 3., (c.y - end.y) * 2. / 3.),
                end,
            ));
            self.last = end;
        }
        fn curve_to(&mut self, x: f32, y: f32, x1: f32, y1: f32, x2: f32, y2: f32) {
            let end = self.p(x2, y2);
            self.commands
                .push(PathCommand::Cubic(self.p(x, y), self.p(x1, y1), end));
            self.last = end;
        }
        fn close(&mut self) {
            self.commands.push(PathCommand::Close);
        }
    }
    let fonts = fonts();
    let style = DEFAULT.text_style();
    let mut b = Outline {
        commands: vec![],
        at: origin,
        last: origin,
        scale: 0.,
    };
    for c in text.chars() {
        let advance = glyph_face(c, &style, &fonts)
            .and_then(|id| {
                fonts.db.with_face_data(id, |bytes, index| {
                    let face = font::face(bytes, index, 400)?;
                    let glyph = face.glyph_index(c)?;
                    b.scale = size / face.units_per_em() as f32;
                    face.outline_glyph(glyph, &mut b);
                    Some(face.glyph_hor_advance(glyph)? as f32 * b.scale)
                })
            })
            .flatten()
            .unwrap_or(size * 0.6);
        b.at.x += advance;
    }
    b.commands
}
