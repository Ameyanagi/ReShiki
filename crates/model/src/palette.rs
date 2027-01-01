//! Theme palettes: eight named hues plus Ink, in a Strong row (bonds, text,
//! strokes) and a Tint row (fills, ring interiors, highlight boxes). Each row has
//! one OKLCH lightness and target chroma per theme and canvas, unless the
//! author has given individual swatches an exact color.
use crate::{
    canvas_theme::{CanvasTheme, ColorTheme},
    color_contrast::{Oklch, Rgb},
    document::Document,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hue {
    Red,
    Orange,
    Amber,
    Green,
    Teal,
    Blue,
    Indigo,
    Purple,
}
impl Hue {
    pub const ALL: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Amber,
        Self::Green,
        Self::Teal,
        Self::Blue,
        Self::Indigo,
        Self::Purple,
    ];
    pub fn default_degrees(self) -> u16 {
        slot([25, 55, 85, 145, 185, 255, 285, 320], self)
    }
    pub fn name(self) -> &'static str {
        slot(
            [
                "Red", "Orange", "Amber", "Green", "Teal", "Blue", "Indigo", "Purple",
            ],
            self,
        )
    }
    fn key(self) -> &'static str {
        slot(
            [
                "red", "orange", "amber", "green", "teal", "blue", "indigo", "purple",
            ],
            self,
        )
    }
}
fn slot<T>(values: [T; 8], hue: Hue) -> T {
    let [red, orange, amber, green, teal, blue, indigo, purple] = values;
    match hue {
        Hue::Red => red,
        Hue::Orange => orange,
        Hue::Amber => amber,
        Hue::Green => green,
        Hue::Teal => teal,
        Hue::Blue => blue,
        Hue::Indigo => indigo,
        Hue::Purple => purple,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Row {
    Strong,
    Tint,
}
impl Row {
    pub fn name(self) -> &'static str {
        match self {
            Self::Strong => "Strong",
            Self::Tint => "Tint",
        }
    }
}

/// A document color. Palette colors follow the theme, canvas and hues; custom
/// colors are exact on both canvases. Stored as "blue.strong" or "blue.tint",
/// as `[r, g, b]` (read with the `legacy` table, so Ink is black), as
/// "#1F4E79" for a custom color that the table would turn into a swatch, or as
/// "paper".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Color {
    #[default]
    Ink,
    Palette(Hue, Row),
    Custom(Rgb),
    /// The canvas color: white on the light canvas, black on the dark one.
    Paper,
}
impl Color {
    /// The five hard-coded swatches and four fill swatches of earlier versions.
    pub fn legacy(rgb: Rgb) -> Self {
        use {Hue::*, Row::*};
        match rgb {
            [0, 0, 0] => Self::Ink,
            [32, 80, 145] => Self::Palette(Blue, Strong),
            [17, 126, 108] => Self::Palette(Teal, Strong),
            [180, 50, 55] => Self::Palette(Red, Strong),
            [116, 65, 147] => Self::Palette(Purple, Strong),
            [220, 239, 233] => Self::Palette(Teal, Tint),
            [221, 232, 248] => Self::Palette(Blue, Tint),
            [253, 239, 203] => Self::Palette(Amber, Tint),
            [249, 223, 225] => Self::Palette(Red, Tint),
            rgb => Self::Custom(rgb),
        }
    }
    /// Colors read from ChemDraw or another program. Black is ChemDraw's default
    /// foreground, so it stays visible on the dark canvas as Ink.
    pub fn imported(rgb: Rgb) -> Self {
        if rgb == [0; 3] {
            Self::Ink
        } else {
            Self::Custom(rgb)
        }
    }
    /// Stored bytes: black for Ink and the exact value of a custom color, which
    /// scene primitives hold in canonical light-canvas form. Palette colors need a
    /// `Palette`; here they fall back to Publication on the light canvas.
    pub fn rgb(self) -> Rgb {
        match self {
            Self::Ink => [0; 3],
            Self::Paper => [255; 3],
            Self::Custom(rgb) => rgb,
            Self::Palette(hue, row) => Palette::new(
                ColorTheme::Publication.tones(CanvasTheme::Light),
                Hues::default(),
                CanvasTheme::Light,
            )
            .swatch(hue, row),
        }
    }
    pub fn name(self) -> String {
        match self {
            Self::Ink => "Ink".into(),
            Self::Paper => "Paper".into(),
            Self::Palette(hue, row) => format!("{} · {}", hue.name(), row.name()),
            Self::Custom(rgb) => hex(rgb),
        }
    }
}
impl std::str::FromStr for Color {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        if let Some(hex) = s.strip_prefix('#') {
            return parse_hex(hex)
                .map(Self::Custom)
                .ok_or_else(|| format!("Invalid color {s}"));
        }
        if s == "paper" {
            return Ok(Self::Paper);
        }
        let (hue, row) = s
            .split_once('.')
            .ok_or_else(|| format!("Unknown color {s}"))?;
        let hue = Hue::ALL
            .into_iter()
            .find(|h| h.key() == hue)
            .ok_or_else(|| format!("Unknown hue {hue}"))?;
        let row = match row {
            "strong" => Row::Strong,
            "tint" => Row::Tint,
            _ => return Err(format!("Unknown palette row {row}")),
        };
        Ok(Self::Palette(hue, row))
    }
}
impl Serialize for Color {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Palette(hue, row) => {
                serializer.serialize_str(&format!("{}.{}", hue.key(), row.name().to_lowercase()))
            }
            Self::Paper => serializer.serialize_str("paper"),
            // Ink and custom colors that cannot be taken for an old swatch keep
            // the byte form, so earlier versions still open such drawings.
            color if Self::legacy(color.rgb()) == color => color.rgb().serialize(serializer),
            color => serializer.serialize_str(&hex(color.rgb())),
        }
    }
}
/// Stored form: a current string or a legacy byte array.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum StoredColor {
    Legacy(Rgb),
    Current(String),
}
impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match StoredColor::deserialize(deserializer)? {
            StoredColor::Legacy(rgb) => Ok(Self::legacy(rgb)),
            StoredColor::Current(s) => s.parse().map_err(serde::de::Error::custom),
        }
    }
}

pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}
fn parse_hex(hex: &str) -> Option<Rgb> {
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// Hue angles in degrees, one per slot. Slots keep their names when moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "BTreeMap<Hue, u16>", into = "BTreeMap<Hue, u16>")]
pub struct Hues(pub [u16; 8]);
impl Default for Hues {
    fn default() -> Self {
        Self(Hue::ALL.map(Hue::default_degrees))
    }
}
impl Hues {
    /// The document theme's hues.
    pub fn of(doc: &Document) -> Self {
        doc.custom_theme
            .as_ref()
            .map_or_else(Self::default, |t| t.hues)
    }
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn get(&self, hue: Hue) -> u16 {
        slot(self.0, hue)
    }
    pub fn set(&mut self, hue: Hue, degrees: u16) {
        *slot(self.0.each_mut(), hue) = degrees % 360;
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.0.iter().any(|&h| h >= 360) {
            return Err("Palette hues must be 0–359 degrees".into());
        }
        Ok(())
    }
}
impl From<BTreeMap<Hue, u16>> for Hues {
    fn from(map: BTreeMap<Hue, u16>) -> Self {
        let mut hues = Self::default();
        for (hue, degrees) in map {
            *slot(hues.0.each_mut(), hue) = degrees;
        }
        hues
    }
}
impl From<Hues> for BTreeMap<Hue, u16> {
    fn from(hues: Hues) -> Self {
        Hue::ALL.into_iter().map(|h| (h, hues.get(h))).collect()
    }
}

/// OKLCH lightness and target chroma of each row on one canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tones {
    pub strong: [f64; 2],
    pub tint: [f64; 2],
}
impl Tones {
    /// The document's theme (built-in or embedded) on a canvas.
    pub fn of(doc: &Document, canvas: CanvasTheme) -> Self {
        doc.custom_theme.as_ref().map_or_else(
            || doc.color_theme.tones(canvas),
            |theme| theme.tones(canvas),
        )
    }
    fn row(&self, row: Row) -> [f64; 2] {
        match row {
            Row::Strong => self.strong,
            Row::Tint => self.tint,
        }
    }
    /// The theme's OKLCH lightness, before gamut mapping or RGB rounding.
    pub fn lightness(&self, row: Row) -> f64 {
        self.row(row)[0]
    }
    /// A row's color at any hue angle; chroma drops at fixed L and h to fit sRGB.
    pub fn rgb(&self, row: Row, degrees: u16) -> Rgb {
        let [l, c] = self.row(row);
        Oklch {
            l,
            c,
            h: f64::from(degrees).to_radians(),
        }
        .to_rgb()
    }
}
impl ColorTheme {
    pub fn tones(self, canvas: CanvasTheme) -> Tones {
        let (strong, tint) = match (self, canvas.is_dark()) {
            (Self::Publication, false) => ([0.50, 0.13], [0.93, 0.040]),
            (Self::Publication, true) => ([0.70, 0.12], [0.49, 0.065]),
            (Self::Presentation, false) => ([0.50, 0.17], [0.90, 0.060]),
            (Self::Presentation, true) => ([0.70, 0.15], [0.45, 0.080]),
            (Self::Pastel, false) => ([0.55, 0.07], [0.95, 0.030]),
            // Tint L 0.53, not 0.55, keeps white ink and bonds at 5:1 on every hue.
            (Self::Pastel, true) => ([0.83, 0.06], [0.53, 0.040]),
            (Self::Jmol | Self::Vesta, false) => ([0.50, 0.14], [0.92, 0.045]),
            (Self::Jmol | Self::Vesta, true) => ([0.70, 0.13], [0.49, 0.065]),
        };
        Tones { strong, tint }
    }
}

/// Resolves document colors for one canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub canvas: CanvasTheme,
    strong: [Rgb; 8],
    tint: [Rgb; 8],
}
impl Palette {
    pub fn new(tones: Tones, hues: Hues, canvas: CanvasTheme) -> Self {
        let row = |row| Hue::ALL.map(|hue| tones.rgb(row, hues.get(hue)));
        Self {
            canvas,
            strong: row(Row::Strong),
            tint: row(Row::Tint),
        }
    }
    /// The document's theme (built-in or embedded) on its own canvas.
    pub fn of(doc: &Document) -> Self {
        Self::in_mode(doc, doc.canvas_theme)
    }
    pub fn in_mode(doc: &Document, canvas: CanvasTheme) -> Self {
        match &doc.custom_theme {
            Some(theme) => theme.swatches(canvas),
            None => Self::new(doc.color_theme.tones(canvas), Hues::default(), canvas),
        }
    }
    pub(crate) fn set_swatch(&mut self, hue: Hue, row: Row, rgb: Rgb) {
        let colors = match row {
            Row::Strong => &mut self.strong,
            Row::Tint => &mut self.tint,
        };
        *slot(colors.each_mut(), hue) = rgb;
    }
    pub fn swatch(&self, hue: Hue, row: Row) -> Rgb {
        slot(
            match row {
                Row::Strong => self.strong,
                Row::Tint => self.tint,
            },
            hue,
        )
    }
    /// Display sRGB on this palette's canvas.
    pub fn rgb(&self, color: Color) -> Rgb {
        match color {
            Color::Ink => self.canvas.color([0; 3]),
            Color::Paper => self.canvas.background(),
            Color::Palette(hue, row) => self.swatch(hue, row),
            Color::Custom(rgb) => rgb,
        }
    }
    /// Stored light-canvas bytes whose single canvas conversion shows `rgb(color)`.
    pub fn canonical(&self, color: Color) -> Rgb {
        self.canvas.color(self.rgb(color))
    }
    /// The palette color (Ink or a swatch) nearest to `rgb`, with its OKLab
    /// distance ×100.
    pub fn closest(&self, rgb: Rgb) -> (Color, f64) {
        let swatches = Hue::ALL
            .into_iter()
            .flat_map(|hue| [Row::Strong, Row::Tint].map(|row| Color::Palette(hue, row)));
        std::iter::once(Color::Ink)
            .chain(swatches)
            .map(|color| (color, crate::color_contrast::delta_e(rgb, self.rgb(color))))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((Color::Ink, 0.))
    }
}

/// A typed color: `#1F4E79`, `#17B`, `31, 78, 121`, `rgb(31 78 121)` or
/// `oklch(0.42 0.09 250)`. OKLCH outside sRGB loses chroma at fixed L and h.
pub fn parse_color(text: &str) -> Option<Rgb> {
    let text = text.trim().to_ascii_lowercase();
    let parts = |body: &str| -> Vec<String> {
        body.split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    if let Some(body) = text
        .strip_prefix("oklch(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let [l, c, h] = parts(body).try_into().ok()?;
        let l = match l.strip_suffix('%') {
            Some(percent) => percent.parse::<f64>().ok()? / 100.,
            None => l.parse().ok()?,
        };
        let c: f64 = c.parse().ok()?;
        let h: f64 = h.strip_suffix("deg").unwrap_or(&h).parse().ok()?;
        if !(0. ..=1.).contains(&l) || !(0. ..=0.4).contains(&c) || !(0. ..=360.).contains(&h) {
            return None;
        }
        return Some(
            Oklch {
                l,
                c,
                h: h.to_radians(),
            }
            .to_rgb(),
        );
    }
    let body = text
        .strip_prefix("rgb(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(&text);
    if let Ok([r, g, b]) = <[String; 3]>::try_from(parts(body)) {
        return Some([r.parse().ok()?, g.parse().ok()?, b.parse().ok()?]);
    }
    let hex = text.strip_prefix('#').unwrap_or(&text);
    match hex.len() {
        3 => parse_hex(&hex.chars().flat_map(|c| [c, c]).collect::<String>()),
        _ => parse_hex(hex),
    }
}

/// Every stored document color, for resolution and migration passes.
pub fn for_each_color_mut(doc: &mut Document, mut visit: impl FnMut(&mut Color)) {
    for_each_canvas_color_mut(doc, &mut visit);
    for graphic in &mut doc.graphics {
        if let Some(mo) = &mut graphic.mo {
            for picture in &mut mo.pictures {
                if let Some(phases) = &mut picture.figure.look.phase_colors {
                    visit(&mut phases[0]);
                    visit(&mut phases[1]);
                }
            }
        }
        if let Some(animation) = &mut graphic.path_animation {
            if let Some(figure) = &mut animation.surface
                && let Some(phases) = &mut figure.look.phase_colors
            {
                visit(&mut phases[0]);
                visit(&mut phases[1]);
            }
            for panel in &mut animation.panels {
                if let Some(figure) = &mut panel.surface
                    && let Some(phases) = &mut figure.look.phase_colors
                {
                    visit(&mut phases[0]);
                    visit(&mut phases[1]);
                }
            }
        }
    }
    for model in &mut doc.models {
        if let Some(figure) = &mut model.surface
            && let Some(phases) = &mut figure.look.phase_colors
        {
            visit(&mut phases[0]);
            visit(&mut phases[1]);
        }
        for panel in &mut model.panels {
            if let Some(phases) = &mut panel.figure.look.phase_colors {
                visit(&mut phases[0]);
                visit(&mut phases[1]);
            }
        }
    }
}

/// Stored 2D document colors that rendering backends pass through
/// `CanvasTheme::color`. Excludes 3D surface `phase_colors`, which emit exact
/// RGB values directly into `Primitive::Surface`.
pub(crate) fn for_each_canvas_color_mut(doc: &mut Document, mut visit: impl FnMut(&mut Color)) {
    for atom in &mut doc.atoms {
        if let Some(color) = &mut atom.display.highlight {
            visit(color);
        }
        if let Some(style) = &mut atom.text_style {
            visit(&mut style.color);
        }
        if let Some(color) = &mut atom.display.hydrogen_color {
            visit(color);
        }
        visit(&mut atom.display.stereo.style.color);
        visit(&mut atom.display.mapping.style.color);
        visit(&mut atom.display.stereo_group.style.color);
        if let Some(number) = &mut atom.display.number {
            visit(&mut number.style.color);
        }
    }
    for bond in &mut doc.bonds {
        if let Some(color) = &mut bond.highlight {
            visit(color);
        }
        visit(&mut bond.color);
        visit(&mut bond.indicator.style.color);
    }
    for text in &mut doc.annotations {
        visit(&mut text.format.style.color);
        for span in &mut text.format.spans {
            visit(&mut span.style.color);
        }
        if let Some(background) = &mut text.background {
            visit(&mut background.style.stroke);
            if let Some(fill) = &mut background.style.fill {
                visit(fill);
            }
            if let Some(gradient) = &mut background.style.effects.gradient {
                visit(&mut gradient.from);
            }
        }
    }
    for arrow in &mut doc.arrows {
        if let Some(style) = &mut arrow.style {
            visit(&mut style.color);
        }
    }
    for graphic in &mut doc.graphics {
        if let Some(table) = &mut graphic.table {
            for border in table.cells.iter_mut().flat_map(|cell| &mut cell.borders) {
                visit(&mut border.color);
            }
        }
        if let Some(tlc) = &mut graphic.tlc {
            tlc.for_each_color_mut(&mut visit);
        }
        if let Some(mo) = &mut graphic.mo
            && let Some(color) = &mut mo.label_color
        {
            visit(color);
        }
        visit(&mut graphic.style.stroke);
        if let Some(fill) = &mut graphic.style.fill {
            visit(fill);
        }
        if let Some(gradient) = &mut graphic.style.effects.gradient {
            visit(&mut gradient.from);
        }
    }
    for model in &mut doc.models {
        visit(&mut model.panel_label_color);
    }
    for fill in &mut doc.ring_fills {
        visit(&mut fill.color);
    }
    for group in &mut doc.abbreviations {
        if let Some(style) = &mut group.label_style {
            visit(&mut style.color);
        }
        if let Some(color) = &mut group.highlight {
            visit(color);
        }
    }
}
/// Read-only twin of `for_each_color_mut`. Keep each object's paints together
/// so a label, its stereo indicator and its number count as one object.
fn colors_by_object(doc: &Document) -> impl Iterator<Item = ((u8, usize), Color)> + '_ {
    fn group<T: IntoIterator<Item = Color>>(
        collection: u8,
        items: impl Iterator<Item = T>,
    ) -> impl Iterator<Item = ((u8, usize), Color)> {
        items.enumerate().flat_map(move |(index, paints)| {
            paints
                .into_iter()
                .map(move |paint| ((collection, index), paint))
        })
    }
    let atoms = doc.atoms.iter().map(|a| {
        a.text_style
            .as_ref()
            .map(|s| s.color)
            .into_iter()
            .chain(a.display.highlight)
            .chain(a.display.hydrogen_color)
            .chain([
                a.display.stereo.style.color,
                a.display.mapping.style.color,
                a.display.stereo_group.style.color,
            ])
            .chain(a.display.number.as_ref().map(|n| n.style.color))
    });
    let bonds = doc.bonds.iter().map(|b| {
        [b.color, b.indicator.style.color]
            .into_iter()
            .chain(b.highlight)
    });
    let texts = doc.annotations.iter().map(|t| {
        std::iter::once(t.format.style.color)
            .chain(t.format.spans.iter().map(|s| s.style.color))
            .chain(t.background.iter().flat_map(|b| {
                std::iter::once(b.style.stroke)
                    .chain(b.style.fill)
                    .chain(b.style.effects.gradient.map(|g| g.from))
            }))
    });
    let arrows = doc.arrows.iter().map(|a| a.style.as_ref().map(|s| s.color));
    let graphics = doc.graphics.iter().map(|g| {
        std::iter::once(g.style.stroke)
            .chain(g.style.fill)
            .chain(g.style.effects.gradient.map(|gradient| gradient.from))
            .chain(g.table.iter().flat_map(|table| {
                table
                    .cells
                    .iter()
                    .flat_map(|cell| cell.borders.iter().map(|border| border.color))
            }))
            .chain(g.tlc.iter().flat_map(|t| t.colors()))
            .chain(g.mo.iter().filter_map(|mo| mo.label_color))
            .chain(g.mo.iter().flat_map(|mo| {
                mo.pictures
                    .iter()
                    .filter_map(|p| p.figure.look.phase_colors)
                    .flatten()
            }))
            .chain(g.path_animation.iter().flat_map(|a| {
                a.surface
                    .iter()
                    .chain(a.panels.iter().filter_map(|p| p.surface.as_ref()))
                    .filter_map(|f| f.look.phase_colors)
                    .flatten()
            }))
    });
    let models = doc.models.iter().map(|m| {
        std::iter::once(m.panel_label_color).chain(
            m.surface
                .iter()
                .chain(m.panels.iter().map(|p| &p.figure))
                .filter_map(|f| f.look.phase_colors)
                .flatten(),
        )
    });
    let fills = doc.ring_fills.iter().map(|f| [f.color]);
    let abbreviations = doc.abbreviations.iter().map(|g| {
        g.label_style
            .as_ref()
            .map(|style| style.color)
            .into_iter()
            .chain(g.highlight)
    });
    group(0, atoms)
        .chain(group(1, bonds))
        .chain(group(2, texts))
        .chain(group(3, arrows))
        .chain(group(4, graphics))
        .chain(group(5, models))
        .chain(group(6, fills))
        .chain(group(7, abbreviations))
}

pub fn any_color(doc: &Document, test: impl Fn(Color) -> bool) -> bool {
    colors_by_object(doc).any(|(_, paint)| test(paint))
}

/// Count each paint once per object, in first-use order. Palette references
/// and literal colors remain distinct even when their display bytes coincide.
pub fn color_uses(doc: &Document) -> Vec<(Color, usize)> {
    let mut seen = std::collections::HashMap::new();
    let mut uses = Vec::new();
    for (owner, paint) in colors_by_object(doc) {
        let (index, last) = seen.entry(paint).or_insert_with(|| {
            uses.push((paint, 0));
            (uses.len() - 1, None)
        });
        if *last != Some(owner)
            && let Some((_, count)) = uses.get_mut(*index)
        {
            *count += 1;
            *last = Some(owner);
        }
    }
    uses
}

pub const RECENT_LIMIT: usize = 8;
impl Document {
    /// Remember a custom color for the color picker, newest first.
    pub fn remember_color(&mut self, rgb: Rgb) {
        self.recent_colors.retain(|c| *c != rgb);
        self.recent_colors.insert(0, rgb);
        self.recent_colors.truncate(RECENT_LIMIT);
    }
}

/// Change the theme's hues. A built-in theme is embedded as a copy named
/// "<Theme> · custom hues"; atom color overrides are left as they are.
pub fn set_hues(doc: &mut Document, hues: Hues) {
    if doc.custom_theme.is_none() {
        let base = doc.color_theme;
        let mut theme = crate::theme_files::ThemeFile::capture(doc);
        theme.id = format!("{}-custom-hues", base.to_string().to_lowercase());
        theme.name = format!("{base} · custom hues");
        doc.custom_theme = Some(Box::new(theme));
    }
    if let Some(theme) = &mut doc.custom_theme {
        // Editing a hue regenerates its pair of swatches on both canvases.
        // Unrelated slots keep their custom colors.
        for hue in Hue::ALL {
            if theme.hues.get(hue) != hues.get(hue) {
                for mode in CanvasTheme::ALL {
                    theme.set_swatch(mode, hue, Row::Strong, None);
                    theme.set_swatch(mode, hue, Row::Tint, None);
                }
            }
        }
        theme.hues = hues;
    }
    doc.require_version(crate::document::CUSTOM_THEMES);
}

#[cfg(test)]
mod tests;
