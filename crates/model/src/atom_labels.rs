//! Atom-label appearance and owned number/stereochemistry indicators.
//! Indicator appearance never changes the molecular graph or map numbers.
use crate::scene::graph::Graph;
use crate::{
    abbreviations::LabelAlignment,
    document::{Atom, Bond, Document, Point},
    typography::{ScriptRun, TextFormat, TextSpan, TextStyle},
};
use long_numbers::{LongLabel, Obstacles, Spot};
use serde::{Deserialize, Serialize};
mod dl_descriptors;
mod hints;
mod long_numbers;
pub use hints::{HiddenLabelNotes, hidden_label_notes};
mod hydrogen_isotopes;
pub use hydrogen_isotopes::HydrogenIsotopeLabels;
#[cfg(test)]
mod placement_tests;
pub mod refresh;
mod steroid;
#[cfg(test)]
pub(crate) mod test_support;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Carbons {
    #[default]
    Skeletal,
    Terminal,
    Internal,
    All,
}
impl Carbons {
    pub const ALL: [Self; 4] = [Self::Skeletal, Self::Terminal, Self::Internal, Self::All];
}
impl std::fmt::Display for Carbons {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Skeletal => "Skeletal",
            Self::Terminal => "Terminal carbons",
            Self::Internal => "Internal carbons",
            Self::All => "All carbons",
        })
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HydrogenPosition {
    #[default]
    Auto,
    Left,
    Right,
    Above,
    Below,
}
impl HydrogenPosition {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Left,
        Self::Right,
        Self::Above,
        Self::Below,
    ];
}
impl std::fmt::Display for HydrogenPosition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "Automatic",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Above => "Above",
            Self::Below => "Below",
        })
    }
}

/// The glyph of a free text label (MeO, AcS, SPh) that its bonds meet.
/// Flush left/right choose the first/last attachment atom, as for abbreviations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelAttachment {
    /// The attachment atom nearest the bonds, skipping nicknames, H and counts.
    #[default]
    Auto,
    Left,
    /// Centered on the atom, as before attachment glyphs existed.
    Center,
    Right,
    /// A zero-based character of the label, clamped to its last character.
    Character(u8),
}
impl LabelAttachment {
    pub const SIDES: [Self; 4] = [Self::Auto, Self::Left, Self::Center, Self::Right];
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
    /// Byte range of the attachment glyph in `text`. `side` is where the
    /// bonds arrive from: Some(true) the right, Some(false) the left, None
    /// vertically. Automatic text stays centered (None) when it names no atom
    /// (Boc, M) or when other text would lie between the atom and its bond
    /// (MeO bonded from the left), which would hide the bond.
    pub fn range(self, text: &str, side: Option<bool>) -> Option<std::ops::Range<usize>> {
        match self {
            Self::Auto => {
                let range = crate::abbreviations::atom_anchor(text, side == Some(true))?;
                let between = match side {
                    Some(true) => text.get(range.end..),
                    Some(false) => text.get(..range.start),
                    None => None,
                };
                between
                    .is_none_or(|between| !between.chars().any(char::is_alphabetic))
                    .then_some(range)
            }
            Self::Left => Some(crate::abbreviations::anchor_range(text, false)),
            Self::Center => None,
            Self::Right => Some(crate::abbreviations::anchor_range(text, true)),
            Self::Character(index) => text
                .char_indices()
                .nth(usize::from(index))
                .or_else(|| text.char_indices().next_back())
                .map(|(i, c)| i..i + c.len_utf8()),
        }
    }
    /// ChemDraw text justification, when this choice has one.
    pub fn cdxml(self) -> Option<&'static str> {
        match self {
            Self::Left => Some("Left"),
            Self::Center => Some("Center"),
            Self::Right => Some("Right"),
            Self::Auto | Self::Character(_) => None,
        }
    }
    pub fn from_cdxml(value: &str) -> Self {
        match value {
            "Left" => Self::Left,
            "Center" => Self::Center,
            "Right" => Self::Right,
            _ => Self::Auto,
        }
    }
}
impl std::fmt::Display for LabelAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => f.write_str("Automatic"),
            Self::Left => f.write_str("Flush left"),
            Self::Center => f.write_str("Centered"),
            Self::Right => f.write_str("Flush right"),
            Self::Character(index) => write!(f, "Character {}", u16::from(*index) + 1),
        }
    }
}

/// A free text label on a wildcard atom, the one kind of label whose bond
/// attachment is a display choice. Generic lists and link nodes keep theirs.
pub fn free_text(atom: &Atom, doc: &Document) -> bool {
    atom.element == "*" && atom.display.variable.is_some() && !doc.generic.owns_label(atom.id)
}

/// The text alignment of the label on `id`, as ChemDraw's Text menu names it:
/// a group's own placement, a free text label's attachment, or the side of an
/// element's hydrogens (flush left reads OH, flush right HO). None when the
/// atom has no label of its own or its choice has no alignment name.
pub fn alignment(doc: &Document, id: u64) -> Option<LabelAlignment> {
    use LabelAlignment as A;
    if let Some(group) = doc.abbreviation(id) {
        return Some(group.alignment);
    }
    let atom = doc
        .atom(id)
        .filter(|atom| doc.atom_visible(id) && visible(atom, doc))?;
    if free_text(atom, doc) {
        return match atom.display.label_attachment {
            LabelAttachment::Auto => Some(A::Auto),
            LabelAttachment::Left => Some(A::Left),
            LabelAttachment::Center => Some(A::Center),
            LabelAttachment::Right => Some(A::Right),
            LabelAttachment::Character(_) => None,
        };
    }
    match atom.display.hydrogen_position {
        HydrogenPosition::Auto => Some(A::Auto),
        HydrogenPosition::Right => Some(A::Left),
        HydrogenPosition::Left => Some(A::Right),
        HydrogenPosition::Above => Some(A::Above),
        HydrogenPosition::Below => None,
    }
}

/// Sets the label alignment that [`alignment`] reads. Choices a label kind
/// has no form for (a centered element, a stacked free text) leave it as is.
pub fn set_alignment(doc: &mut Document, id: u64, alignment: LabelAlignment) {
    use LabelAlignment as A;
    if let Some(group) = doc.abbreviations.iter_mut().find(|g| g.anchor == id) {
        group.alignment = alignment;
        return;
    }
    let free = doc.atom(id).is_some_and(|atom| free_text(atom, doc));
    let Some(display) = doc
        .atoms
        .iter_mut()
        .find(|a| a.id == id)
        .map(|a| &mut a.display)
    else {
        return;
    };
    if free {
        display.label_attachment = match alignment {
            A::Auto => LabelAttachment::Auto,
            A::Left => LabelAttachment::Left,
            A::Center => LabelAttachment::Center,
            A::Right => LabelAttachment::Right,
            A::Above => return,
        };
    } else {
        display.hydrogen_position = match alignment {
            A::Auto => HydrogenPosition::Auto,
            A::Left => HydrogenPosition::Right,
            A::Right => HydrogenPosition::Left,
            A::Above => HydrogenPosition::Above,
            A::Center => return,
        };
    }
}

/// The glyph of this atom's free text label that its bonds meet, or None to
/// center the label. The side is horizontal unless the bond is within 22.5
/// degrees of vertical. Automatic internal labels (two or more bonds) stay
/// centered, since text toward either side could hide a bond.
pub(crate) fn attachment_range(
    atom: &Atom,
    doc: &Document,
    graph: Option<&Graph<'_>>,
    text: &str,
) -> Option<std::ops::Range<usize>> {
    let attachment = atom.display.label_attachment;
    let directions = bond_directions(atom, doc, graph);
    if attachment.is_auto() && directions.len() > 1 {
        return None;
    }
    attachment.range(text, horizontal_side(&directions))
}

/// Where the bonds arrive from: Some(true) the right, Some(false) the left,
/// None within 22.5 degrees of vertical.
fn horizontal_side(directions: &[Point]) -> Option<bool> {
    let sum_x = directions.iter().map(|p| p.x).sum::<f32>();
    let sum_y = directions.iter().map(|p| p.y).sum::<f32>();
    let vertical_cone = (22.5_f32).to_radians().tan();
    (sum_x.abs() > 0.1 && sum_x.abs() >= sum_y.abs() * vertical_cone).then_some(sum_x > 0.)
}

/// The side a generic label such as [Cl,Br,I] with one horizontal bond meets
/// that bond with, so the text extends away from the molecule. None keeps it
/// centered: no bond, a vertical bond, or two or more bonds (every link node).
pub(crate) fn generic_label_side(
    atom: &Atom,
    doc: &Document,
    graph: Option<&Graph<'_>>,
) -> Option<bool> {
    if !doc.generic.owns_label(atom.id) {
        return None;
    }
    match bond_directions(atom, doc, graph).as_slice() {
        directions @ [_] => horizontal_side(directions),
        _ => None,
    }
}

/// Long automatic terminal text must leave at least half of its horizontal
/// bond visible. Use atom centers here: asking for a trimmed bond would call
/// label layout again. Short, internal and explicit label attachments keep
/// their existing positioning.
pub(crate) fn short_bond_label_side(
    atom: &Atom,
    doc: &Document,
    graph: Option<&Graph<'_>>,
    width: f32,
) -> Option<bool> {
    let &[other] = visible_neighbors(atom, doc, graph).as_slice() else {
        return None;
    };
    let direction = Point::new(
        other.position.x - atom.position.x,
        other.position.y - atom.position.y,
    );
    let horizontal = direction.y.abs() <= direction.x.abs() * 22.5_f32.to_radians().tan();
    (horizontal && width > direction.x.abs()).then_some(direction.x > 0.)
}

/// Resolve the side of an atom-label appendage without changing chemistry or
/// saved preferences. Terminal labels retain the usual inline form.
pub(crate) fn appendage_position(
    atom: &Atom,
    doc: &Document,
    graph: Option<&Graph<'_>>,
) -> HydrogenPosition {
    use HydrogenPosition as H;
    if atom.display.hydrogen_position != H::Auto {
        return atom.display.hydrogen_position;
    }
    let directions = bond_directions(atom, doc, graph);
    // Isolated hydrogen halides conventionally read HF, HCl, HBr and HI.
    let hydrogens = if atom.no_implicit {
        atom.explicit_h
    } else {
        atom.label_h.max(atom.explicit_h)
    };
    if directions.is_empty()
        && hydrogens == 1
        && matches!(atom.element.as_str(), "F" | "Cl" | "Br" | "I")
    {
        return H::Left;
    }
    let sum_x = directions.iter().map(|p| p.x).sum::<f32>();
    let sum_y = directions.iter().map(|p| p.y).sum::<f32>();
    let left = sum_x > 0.1;
    let preferred = if left { H::Left } else { H::Right };
    if directions.len() < 2 {
        return preferred;
    }
    if let [first, second] = directions.as_slice() {
        // Two bonds define an angular bisector. Keep text inline except when
        // that open bisector is within 22.5 degrees of vertical. This avoids
        // unnecessary stacking on oblique chains, while symmetric horizontal
        // chains and shallow peaks get the vertical clearance they need.
        let vertical_cone = (22.5_f32).to_radians().tan();
        if sum_x.hypot(sum_y) > 0.001 {
            if sum_x.abs() < sum_y.abs() * vertical_cone - 0.0001 {
                return if sum_y > 0. { H::Above } else { H::Below };
            }
            return if sum_x > 0. { H::Left } else { H::Right };
        }
        // Opposing bonds have two equal open sectors. Above is the stable tie
        // choice for horizontal bonds; otherwise use the downward bond's side
        // so upright label ink clears the upward bond. Atom ordering is irrelevant.
        let axis = first;
        if axis.y.abs() < axis.x.abs() * vertical_cone - 0.0001 {
            return H::Above;
        }
        let lower = if first.y > second.y { first } else { second };
        return if lower.x < -0.0001 { H::Left } else { H::Right };
    }
    let candidates = if left {
        [(H::Left, -1., 0.), (H::Right, 1., 0.)]
    } else {
        [(H::Right, 1., 0.), (H::Left, -1., 0.)]
    };
    // Minimize the closest bond's cosine: the chosen cardinal direction has
    // the greatest angular clearance. Normalization makes this independent of
    // bond length. Ties retain inline labels, then prefer above over below.
    let mut best = (preferred, f32::INFINITY);
    for (position, x, y) in candidates
        .into_iter()
        .chain([(H::Above, 0., -1.), (H::Below, 0., 1.)])
    {
        let score = directions
            .iter()
            .map(|p| p.x * x + p.y * y)
            .fold(f32::NEG_INFINITY, f32::max);
        if score < best.1 - 0.0001 {
            best = (position, score);
        }
    }
    best.0
}
/// The atoms at the other end of the visible bonds leaving an atom, in bond
/// order. A pass over every label lends its `graph`; without one this scans
/// every bond.
pub(crate) fn visible_neighbors<'d>(
    atom: &Atom,
    doc: &'d Document,
    graph: Option<&Graph<'d>>,
) -> Vec<&'d Atom> {
    let other = |bond: &crate::document::Bond| {
        let id = if bond.a == atom.id {
            bond.b
        } else if bond.b == atom.id {
            bond.a
        } else {
            return None;
        };
        match graph {
            Some(graph) => graph
                .bond_visible(atom.id, id)
                .then(|| graph.atom(id))
                .flatten(),
            None => doc
                .bond_visible(atom.id, id)
                .then(|| doc.atom(id))
                .flatten(),
        }
    };
    match graph {
        Some(graph) => graph
            .bonds(atom.id)
            .filter_map(|(_, bond)| other(bond))
            .collect(),
        None => doc.bonds.iter().filter_map(other).collect(),
    }
}

/// Unit directions of the visible bonds leaving an atom.
fn bond_directions(atom: &Atom, doc: &Document, graph: Option<&Graph<'_>>) -> Vec<Point> {
    visible_neighbors(atom, doc, graph)
        .into_iter()
        .filter_map(|other| {
            let dx = other.position.x - atom.position.x;
            let dy = other.position.y - atom.position.y;
            let length = dx.hypot(dy);
            (length > 0.001).then(|| Point::new(dx / length, dy / length))
        })
        .collect()
}

/// Automatic sides that leave at least 60 degrees to every visible bond, with
/// the greatest bond clearance first. Label layout uses these when the usual
/// automatic side would collide with a nearby label or charge.
pub(crate) fn appendage_alternatives(
    atom: &Atom,
    doc: &Document,
    graph: Option<&Graph<'_>>,
) -> Vec<HydrogenPosition> {
    use HydrogenPosition as H;
    let directions = bond_directions(atom, doc, graph);
    let mut sides: Vec<_> = [
        (H::Above, 0., -1.),
        (H::Below, 0., 1.),
        (H::Left, -1., 0.),
        (H::Right, 1., 0.),
    ]
    .into_iter()
    .map(|(side, x, y)| {
        let score = directions
            .iter()
            .map(|p| p.x * x + p.y * y)
            .fold(f32::NEG_INFINITY, f32::max);
        (side, score)
    })
    .filter(|(_, score)| *score <= 0.5 + 0.0001)
    .collect();
    sides.sort_by(|a, b| a.1.total_cmp(&b.1));
    sides.into_iter().map(|(side, _)| side).collect()
}
fn yes() -> bool {
    true
}
fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxialDescriptors {
    #[default]
    Helicity,
    Ra,
}
impl AxialDescriptors {
    pub const ALL: [Self; 2] = [Self::Helicity, Self::Ra];

    fn is_helicity(&self) -> bool {
        *self == Self::Helicity
    }
}
impl std::fmt::Display for AxialDescriptors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Helicity => "M/P (IUPAC preferred)",
            Self::Ra => "Ra/Sa",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub carbons: Carbons,
    pub hydrogens: bool,
    pub stereo: bool,
    /// Add D/L names to recognized amino-acid and carbohydrate stereodescriptors.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dl_descriptors: bool,
    /// Mark perceived stereogenic units without drawn configuration.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mark_undefined_stereocentres: bool,
    /// Use Ξ/ξ for optional undefined-configuration indicators.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undefined_xi: bool,
    /// Show steroid nucleus stereocentres as locant and α/β face labels.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub steroid_alpha_beta: bool,
    /// Keep stereo punctuation upright while italicizing its descriptor.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub roman_stereo_parentheses: bool,
    /// Chemical atom-map labels are visible on imported mapped reactions.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub maps: bool,
    /// Enhanced stereo group labels (`abs`, `and1`, `or1`).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub stereo_groups: bool,
    #[serde(default, skip_serializing_if = "AxialDescriptors::is_helicity")]
    pub axial_descriptors: AxialDescriptors,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            carbons: Carbons::Skeletal,
            hydrogens: yes(),
            stereo: false,
            dl_descriptors: false,
            mark_undefined_stereocentres: false,
            undefined_xi: false,
            steroid_alpha_beta: false,
            roman_stereo_parentheses: false,
            maps: true,
            stereo_groups: true,
            axial_descriptors: AxialDescriptors::default(),
        }
    }
}
pub fn number_style() -> TextStyle {
    TextStyle {
        size_pt: 7.5,
        ..Default::default()
    }
}
/// The style scripts give predicted-shift labels without a style of their
/// own: the atom-number style at 65% of the drawing's atom-label size, so a
/// row of shift labels stays clearly smaller than the atoms they name.
pub fn shift_label_style(doc: &Document) -> TextStyle {
    TextStyle {
        // Never below the smallest text size a style allows.
        size_pt: (doc.drawing_style.font_size_pt * 0.65).max(4.),
        ..number_style()
    }
}
/// Predicted shifts and partial charges go beside their atom when there is
/// room, else with a leader line. They are the atom numbers that are
/// a decimal (`1.28`, `+0.28`, `−0.56`) or end in ` ppm` (`1.28 ppm`,
/// `#3 · 1.28 ppm`). Every other number (`1`, `12a`, `#3`, `L (S)`, free
/// text) keeps the indicator layout, so whole numbers do too.
pub fn is_shift_label(text: &str) -> bool {
    let decimal = text.split_once('.').is_some_and(|(whole, part)| {
        let whole = whole.strip_prefix(['-', '+', '−']).unwrap_or(whole);
        [whole, part]
            .iter()
            .all(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
    });
    decimal || text.ends_with(" ppm")
}
pub fn stereo_style() -> TextStyle {
    TextStyle {
        italic: true,
        ..number_style()
    }
}
/// D/L prefixes stay upright; optional upright punctuation surrounds the CIP code.
pub fn indicator_format(text: &str, style: &TextStyle, roman_parentheses: bool) -> TextFormat {
    let mut format = TextFormat {
        style: style.clone(),
        ..Default::default()
    };
    let prefix = if text.starts_with("D (") || text.starts_with("L (") {
        2
    } else {
        0
    };
    let roman = roman_parentheses && text[prefix..].starts_with('(') && text.ends_with(')');
    if prefix > 0 || roman {
        format.style.italic = false;
        let mut descriptor = style.clone();
        descriptor.italic = true;
        format.spans.push(TextSpan {
            start: prefix + usize::from(roman),
            end: text.len() - usize::from(roman),
            style: descriptor,
        });
    }
    format
}

/// Drawing text for a stereo indicator. Chemical CIP codes remain unchanged.
pub fn stereo_text(cip: &str, settings: &Settings) -> String {
    if cip.ends_with(['α', 'β']) {
        return cip.into();
    }
    let text = match (cip, settings.axial_descriptors) {
        ("e", _) => "seqTrans",
        ("z", _) => "seqCis",
        ("M", AxialDescriptors::Ra) => "Ra",
        ("P", AxialDescriptors::Ra) => "Sa",
        ("m", AxialDescriptors::Ra) => "ra",
        ("p", AxialDescriptors::Ra) => "sa",
        _ => cip,
    };
    format!("({text})")
}
/// Drawing text for computed atom CIP codes, including optional D/L names.
/// Recognize conventional names once for the drawing. Cached chemical codes
/// remain unmodified for molecular exports.
pub fn atom_stereo_texts(doc: &Document) -> std::collections::HashMap<u64, String> {
    let dl = dl_descriptors::descriptors(doc);
    doc.atoms
        .iter()
        .filter_map(|atom| {
            let code = atom_stereo_code(atom, doc)?;
            let text = stereo_text(code, &doc.atom_labels);
            let text = match dl.get(&atom.id) {
                // Use plain capitals for D/L; IUPAC prefers small capitals.
                // Steroid α/β and (?) markers stay as they are.
                Some(prefix) if atom.cip_label.as_deref() == Some(code) => {
                    format!("{prefix} {text}")
                }
                _ => text,
            };
            Some((atom.id, text))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Number {
    pub text: String,
    #[serde(default)]
    pub offset: Option<Point>,
    #[serde(default = "number_style")]
    pub style: TextStyle,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AtomDisplay {
    /// Persistent paint behind the atom or its complete visible label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<crate::palette::Color>,
    /// An imported highlight's style; absent uses the drawing's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_style: Option<crate::highlights::HighlightStyle>,
    /// Separate attached-H ink when preserving a themed label across paste/export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hydrogen_color: Option<crate::palette::Color>,
    /// Explicit atom ink, including black, takes precedence over the element theme.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub color_override: bool,
    /// Suppress the printed charge only; the chemical charge is retained.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_charge: bool,
    /// Draw this charge at the centre of an isolated aromatic circle, when present.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub center_charge_in_ring: bool,
    /// A free text label on a wildcard atom, without assigning an element.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    /// Manual scripts on the variable label; empty uses formula inference.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub label_scripts: Vec<ScriptRun>,
    pub carbons: Option<Carbons>,
    pub hydrogens: Option<bool>,
    pub hydrogen_position: HydrogenPosition,
    /// Which glyph of a free text label meets its bonds.
    #[serde(skip_serializing_if = "LabelAttachment::is_auto")]
    pub label_attachment: LabelAttachment,
    pub number: Option<Number>,
    #[serde(skip_serializing_if = "MappingDisplay::is_default")]
    pub mapping: MappingDisplay,
    pub stereo: StereoDisplay,
    #[serde(skip_serializing_if = "MappingDisplay::is_default")]
    pub stereo_group: MappingDisplay,
}
/// Presentation only: the text is always derived from the owner's chemistry,
/// its `map_num` or its stereo group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MappingDisplay {
    pub show: Option<bool>,
    pub offset: Option<Point>,
    pub style: TextStyle,
}
impl Default for MappingDisplay {
    fn default() -> Self {
        Self {
            show: None,
            offset: None,
            style: number_style(),
        }
    }
}
impl MappingDisplay {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        self.style.validate()?;
        validate_offset(self.offset)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StereoDisplay {
    pub show: Option<bool>,
    pub offset: Option<Point>,
    pub style: TextStyle,
}
impl Default for StereoDisplay {
    fn default() -> Self {
        Self {
            show: None,
            offset: None,
            style: stereo_style(),
        }
    }
}
impl AtomDisplay {
    /// Replacing a label also discards formatting tied to its old byte offsets.
    /// A chosen attachment character is reset only when the text changes.
    pub fn set_variable(&mut self, variable: Option<String>) {
        if self.variable != variable
            && matches!(self.label_attachment, LabelAttachment::Character(_))
        {
            self.label_attachment = LabelAttachment::Auto;
        }
        self.variable = variable;
        self.label_scripts.clear();
    }
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.variable.as_ref().is_some_and(|v| {
            v.trim().is_empty() || v.chars().count() > 32 || v.chars().any(char::is_control)
        }) {
            return Err("Atom text labels must contain 1–32 printable characters".into());
        }
        if !self.label_scripts.is_empty() {
            let text = self
                .variable
                .as_deref()
                .ok_or("Atom label scripts require a variable label")?;
            crate::typography::validate_label_scripts(text, &self.label_scripts)?;
        }
        if let LabelAttachment::Character(index) = self.label_attachment
            && index >= 32
        {
            return Err("The label attachment must be one of its 32 characters".into());
        }
        self.stereo.validate()?;
        self.mapping.validate()?;
        self.stereo_group.validate()?;
        if let Some(n) = &self.number {
            if n.text.is_empty()
                || n.text.chars().count() > 32
                || n.text.chars().any(char::is_control)
            {
                return Err("Atom numbers must contain 1–32 printable characters".into());
            }
            n.style.validate()?;
            validate_offset(n.offset)?;
        }
        Ok(())
    }
}
impl StereoDisplay {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        self.style.validate()?;
        validate_offset(self.offset)
    }
}
fn validate_offset(offset: Option<Point>) -> Result<(), String> {
    if offset.is_some_and(|p| {
        !p.x.is_finite() || !p.y.is_finite() || p.x.abs() > 10_000. || p.y.abs() > 10_000.
    }) {
        Err("Invalid atom-indicator position".into())
    } else {
        Ok(())
    }
}
pub fn visible(a: &Atom, doc: &Document) -> bool {
    visible_with_degree(a, doc, || {
        doc.bonds
            .iter()
            .filter(|b| b.a == a.id || b.b == a.id)
            .count()
    })
}

/// Reuse a caller's connectivity index when checking all labels in a drawing.
pub(crate) fn visible_with_degree(
    a: &Atom,
    doc: &Document,
    degree: impl FnOnce() -> usize,
) -> bool {
    if crate::attachments::hidden(a, doc) {
        return false;
    }
    if a.element != "C"
        || a.radical_electrons != 0
        || a.isotope != 0
        || doc.generic.links.iter().any(|s| s.atom == a.id)
    {
        return true;
    }
    let degree = degree();
    degree == 0
        || match a.display.carbons.unwrap_or(doc.atom_labels.carbons) {
            Carbons::Skeletal => false,
            Carbons::Terminal => degree == 1,
            Carbons::Internal => degree > 1,
            Carbons::All => true,
        }
}
pub fn hydrogens(a: &Atom, doc: &Document) -> bool {
    a.display.hydrogens.unwrap_or(doc.atom_labels.hydrogens)
}

/// A user-facing sequence, independent of atom IDs and reaction mapping.
pub fn sequence(seed: &str, count: usize) -> Result<Vec<String>, String> {
    if count > 100_000 {
        return Err("Number at most 100,000 atoms at a time".into());
    }
    let seed = seed.trim();
    if seed.is_empty() || seed.chars().count() > 24 || seed.chars().any(char::is_control) {
        return Err("Start with a number, a letter, or a prefix ending in a number".into());
    }
    let split = seed.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if split < seed.len() {
        let (prefix, digits) = seed
            .split_at_checked(split)
            .ok_or("Invalid number prefix")?;
        let start: u64 = digits.parse().map_err(|_| "Atom number is too large")?;
        return (0..count)
            .map(|i| {
                start
                    .checked_add(i as u64)
                    .map(|n| format!("{prefix}{n}"))
                    .ok_or_else(|| "Atom number is too large".into())
            })
            .collect();
    }
    for alphabet in [
        "abcdefghijklmnopqrstuvwxyz",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "αβγδεζηθικλμνξοπρστυφχψω",
        "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ",
    ] {
        let chars: Vec<_> = alphabet.chars().collect();
        if seed.chars().count() == 1
            && let Some(start) = chars.iter().position(|c| seed.starts_with(*c))
        {
            let end = start
                .checked_add(count)
                .ok_or("Atom number sequence is too large")?;
            return Ok((start..end)
                .map(|mut i| {
                    let mut result = String::new();
                    loop {
                        if let Some(c) = chars.get(i % chars.len()) {
                            result.insert(0, *c);
                        }
                        if i < chars.len() {
                            break;
                        }
                        i = i / chars.len() - 1;
                    }
                    result
                })
                .collect());
        }
    }
    Err("Use 1, atom1, a, A, α or Α as the sequence start".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    Number(u64),
    Mapping(u64),
    AtomStereo(u64),
    BondStereo(u64, u64),
    StereoGroup(u64),
}
impl Owner {
    pub fn selected(self, ids: &[u64]) -> bool {
        match self {
            Self::Number(id) | Self::Mapping(id) | Self::AtomStereo(id) | Self::StereoGroup(id) => {
                ids.contains(&id)
            }
            Self::BondStereo(a, b) => ids.contains(&a) && ids.contains(&b),
        }
    }
    /// Whether the owner is drawn in 2D: not collapsed into a group and not
    /// shown as a 3D model.
    pub fn drawn(self, doc: &Document) -> bool {
        match self {
            Self::Number(id) | Self::Mapping(id) | Self::AtomStereo(id) | Self::StereoGroup(id) => {
                doc.atom_drawn(id)
            }
            Self::BondStereo(a, b) => doc.bond_drawn(a, b),
        }
    }
    pub fn anchor(self, doc: &Document) -> Option<Point> {
        match self {
            Self::Number(id) | Self::Mapping(id) | Self::AtomStereo(id) | Self::StereoGroup(id) => {
                doc.atom(id).map(|a| a.position)
            }
            Self::BondStereo(a, b) => {
                let a = doc.atom(a)?.position;
                let b = doc.atom(b)?.position;
                Some(Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.))
            }
        }
    }
    pub fn set_offset(self, doc: &mut Document, offset: Option<Point>) {
        match self {
            Self::Number(id) => {
                if let Some(n) = doc.atom_mut(id).and_then(|a| a.display.number.as_mut()) {
                    n.offset = offset;
                }
            }
            Self::Mapping(id) => {
                if let Some(a) = doc.atom_mut(id) {
                    a.display.mapping.offset = offset;
                }
            }
            Self::AtomStereo(id) => {
                if let Some(a) = doc.atom_mut(id) {
                    a.display.stereo.offset = offset;
                }
            }
            Self::StereoGroup(id) => {
                if let Some(a) = doc.atom_mut(id) {
                    a.display.stereo_group.offset = offset;
                }
            }
            Self::BondStereo(a, b) => {
                if let Some(bond) = doc
                    .bonds
                    .iter_mut()
                    .find(|e| (e.a == a && e.b == b) || (e.a == b && e.b == a))
                {
                    bond.indicator.offset = offset;
                }
            }
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Indicator {
    pub owner: Owner,
    pub center: Point,
    pub origin: Point,
    pub width: f32,
    pub height: f32,
    pub text: String,
    pub style: TextStyle,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub roman_parentheses: bool,
    /// A thin line from the atom to a long number placed away from it:
    /// start, end and width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leader: Option<(Point, Point, f32)>,
    /// How far a long number's placement can reach, which its own search
    /// decides rather than [`indicator_radii`].
    #[serde(skip)]
    long_reach: Option<f32>,
}
impl Indicator {
    /// How far from its center an atom, bond or text can change where
    /// automatic placement puts this indicator. Candidates keep 3 units from
    /// reserved text (itself padded by 3) and 7 from bonds, and an atom nearer
    /// the candidate than its anchor (1.3 times for stereo groups) counts too;
    /// the anchor lies within the outermost radius of the center.
    pub fn reach(&self) -> f32 {
        if let Some(reach) = self.long_reach {
            return reach;
        }
        let radius = indicator_radii(self.height)[4] + outward_extent(self.width, self.height);
        1.3 * radius + self.width.max(self.height) / 2. + 10.
    }

    pub fn primitives(&self) -> Vec<crate::scene::Primitive> {
        let format =
            owned_indicator_format(self.owner, &self.text, &self.style, self.roman_parentheses);
        let mut x = self.origin.x;
        let leader = self
            .leader
            .map(|(a, b, width)| crate::scene::Primitive::Line(a, b, width));
        leader
            .into_iter()
            .chain(indicator_runs(&self.text, &format).map(|(text, style)| {
                let position = Point::new(x, self.origin.y);
                x += crate::style::styled_text_width(text, self.height, style);
                crate::scene::Primitive::Text {
                    position,
                    text: text.into(),
                    size: self.height,
                    color: style.color.rgb(),
                    style: style.clone(),
                }
            }))
            .collect()
    }
}

fn owned_indicator_format(owner: Owner, text: &str, style: &TextStyle, roman: bool) -> TextFormat {
    if matches!(
        owner,
        Owner::Number(_) | Owner::Mapping(_) | Owner::StereoGroup(_)
    ) {
        TextFormat {
            style: style.clone(),
            ..Default::default()
        }
    } else {
        indicator_format(text, style, roman)
    }
}

pub(crate) fn indicator_runs<'a>(
    text: &'a str,
    format: &'a TextFormat,
) -> impl Iterator<Item = (&'a str, &'a TextStyle)> {
    let mut start = 0;
    let mut remaining = text;
    format
        .spans
        .iter()
        .flat_map(|span| [span.start, span.end])
        .chain(std::iter::once(text.len()))
        .filter_map(move |end| {
            let (run, rest) = remaining.split_at(end - start);
            let style = format.at(start);
            start = end;
            remaining = rest;
            (!run.is_empty()).then_some((run, style))
        })
}

pub(crate) fn indicator_width(text: &str, height: f32, format: &TextFormat) -> f32 {
    indicator_runs(text, format)
        .map(|(text, style)| crate::style::styled_text_width(text, height, style))
        .sum()
}

/// Automatic indicator candidate radii, innermost first. Generic ink bounds
/// reserve the outermost one.
pub(crate) const fn indicator_radii(height: f32) -> [f32; 5] {
    [
        height * 0.85 + 6.,
        height * 1.35 + 6.,
        height * 1.85 + 6.,
        height * 2.5 + 6.,
        height * 3.25 + 6.,
    ]
}

/// How far automatic atom-number text extends outward beyond a one-character
/// label. Short numbers keep their centred placement; longer attached text keeps
/// that near edge and grows away from the atom. Generic ink bounds reserve it.
pub(crate) fn outward_extent(width: f32, height: f32) -> f32 {
    (width - height).max(0.) / 2.
}

/// Left-justify text on the right of its anchor and right-justify it on the
/// left. Near-vertical candidates stay centred above or below the atom.
fn justification(cos: f32) -> f32 {
    if cos > 0.25 {
        1.
    } else if cos < -0.25 {
        -1.
    } else {
        0.
    }
}

/// Indicator visibility rules shared by `indicators` and generic ink bounds.
/// The stereo rules ignore whether a CIP label is present.
pub(crate) fn map_indicator_shown(a: &Atom, doc: &Document) -> bool {
    a.map_num != 0 && a.display.mapping.show.unwrap_or(doc.atom_labels.maps)
}

pub(crate) fn stereo_indicator_shown(a: &Atom, doc: &Document) -> bool {
    a.display.stereo.show.unwrap_or(doc.atom_labels.stereo)
}

/// Enhanced stereo labels: `and1`/`or1` on grouped stereocentres and `abs` on
/// the other stereocentres of a molecule with a group, where ungrouped would
/// otherwise be ambiguous. Only centres with a CIP descriptor are labelled.
pub fn stereo_group_texts(doc: &Document) -> std::collections::HashMap<u64, String> {
    let grouped: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| a.stereo_group.is_some() && a.cip_label.is_some())
        .map(|a| a.id)
        .collect();
    let molecules: std::collections::HashSet<_> = crate::reactions::molecules(doc, &grouped)
        .into_iter()
        .flatten()
        .collect();
    doc.atoms
        .iter()
        .filter(|a| {
            a.cip_label.is_some()
                && molecules.contains(&a.id)
                && a.display
                    .stereo_group
                    .show
                    .unwrap_or(doc.atom_labels.stereo_groups)
        })
        .map(|a| {
            let text = a
                .stereo_group
                .map_or_else(|| "abs".into(), |g| g.to_string());
            (a.id, text)
        })
        .collect()
}

pub(crate) fn bond_indicator_shown(b: &Bond, doc: &Document) -> bool {
    b.indicator.show.unwrap_or(doc.atom_labels.stereo)
}

/// Unknown markers use the owner's normal stereo layout and visibility, while
/// keeping the chemical CIP label available only for actual descriptors.
pub(crate) fn stereo_code<'a>(
    cip: Option<&'a str>,
    undefined: bool,
    doc: &Document,
) -> Option<&'a str> {
    cip.or(
        (undefined && doc.atom_labels.stereo && doc.atom_labels.mark_undefined_stereocentres)
            .then_some(if doc.atom_labels.undefined_xi {
                "Ξ"
            } else {
                "?"
            }),
    )
}

/// The optional drawing convention takes precedence without replacing CIP.
pub fn atom_stereo_code<'a>(atom: &'a Atom, doc: &Document) -> Option<&'a str> {
    let label = doc
        .atom_labels
        .steroid_alpha_beta
        .then_some(atom.steroid_label.as_deref())
        .flatten()
        .or(atom.cip_label.as_deref());
    stereo_code(label, atom.undefined_stereo, doc).map(|code| {
        if code == "Ξ" && atom.undefined_pseudoasymmetric {
            "ξ"
        } else {
            code
        }
    })
}

fn indicator_style(style: &TextStyle, text: &str) -> TextStyle {
    let mut style = style.clone();
    if matches!(text, "?" | "Ξ" | "ξ") {
        style.color = crate::palette::Color::Custom([128; 3]);
    }
    style
}

/// Try outward positions first, then minimize label/bond collisions. Long
/// atom-number text is justified away from the atom. Manual offsets remain
/// exact. The same positions are used by canvas and all exports.
pub fn indicators(doc: &Document) -> Vec<Indicator> {
    if !has_indicator_candidates(doc) {
        return Vec::new();
    }
    let drawn = doc.abbreviation_render_copy();
    layout_indicators(doc, &drawn)
}

/// A cheap check before laying out labels against the full source drawing.
/// Collapsed abbreviations may still hide some candidates.
pub fn has_indicator_candidates(doc: &Document) -> bool {
    indicator_atoms(doc).next().is_some()
}

pub(crate) fn indicators_with_geometry(doc: &Document, drawn: &Document) -> Vec<Indicator> {
    if !has_indicator_candidates(doc) {
        return Vec::new();
    }
    layout_indicators(doc, drawn)
}

// Cheap display candidates, before resolving collapsed-group visibility.
// Both ends of a bond belong to the same molecule, so its first atom suffices.
pub(crate) fn indicator_atoms(doc: &Document) -> impl Iterator<Item = u64> + '_ {
    let atoms = doc
        .atoms
        .iter()
        .filter(|a| {
            a.display.number.is_some()
                || map_indicator_shown(a, doc)
                || (stereo_indicator_shown(a, doc) && atom_stereo_code(a, doc).is_some())
                || a.stereo_group.is_some()
        })
        .map(|a| a.id);
    let bonds = doc
        .bonds
        .iter()
        .filter(|b| {
            bond_indicator_shown(b, doc)
                && stereo_code(b.cip_label.as_deref(), b.undefined_stereo, doc).is_some()
        })
        .map(|b| b.a);
    atoms.chain(bonds)
}

fn layout_indicators(doc: &Document, drawn: &Document) -> Vec<Indicator> {
    let mut atom_stereo = atom_stereo_texts(doc);
    let mut groups = stereo_group_texts(doc);
    let centres: Vec<_> = groups
        .keys()
        .filter_map(|id| Some(doc.atom(*id)?.position))
        .collect();
    let mut labels = Vec::new();
    for a in doc.atoms.iter().filter(|a| doc.atom_visible(a.id)) {
        if let Some(n) = &a.display.number {
            labels.push((
                Owner::Number(a.id),
                n.text.clone(),
                n.offset,
                n.style.clone(),
                false,
            ));
        }
        if map_indicator_shown(a, doc) {
            labels.push((
                Owner::Mapping(a.id),
                a.map_num.to_string(),
                a.display.mapping.offset,
                a.display.mapping.style.clone(),
                false,
            ));
        }
        if stereo_indicator_shown(a, doc)
            && let Some(cip) = atom_stereo_code(a, doc)
        {
            labels.push((
                Owner::AtomStereo(a.id),
                atom_stereo
                    .remove(&a.id)
                    .unwrap_or_else(|| stereo_text(cip, &doc.atom_labels)),
                a.display.stereo.offset,
                indicator_style(&a.display.stereo.style, cip),
                doc.atom_labels.roman_stereo_parentheses,
            ));
        }
        if let Some(text) = groups.remove(&a.id) {
            labels.push((
                Owner::StereoGroup(a.id),
                text,
                a.display.stereo_group.offset,
                a.display.stereo_group.style.clone(),
                false,
            ));
        }
    }
    for b in doc.bonds.iter().filter(|b| doc.bond_visible(b.a, b.b)) {
        if bond_indicator_shown(b, doc)
            && let Some(cip) = stereo_code(b.cip_label.as_deref(), b.undefined_stereo, doc)
        {
            labels.push((
                Owner::BondStereo(b.a, b.b),
                stereo_text(cip, &doc.atom_labels),
                b.indicator.offset,
                indicator_style(&b.indicator.style, cip),
                doc.atom_labels.roman_stereo_parentheses,
            ));
        }
    }
    if labels.is_empty() {
        return vec![];
    }
    let drawn_view = (!std::ptr::eq(doc, drawn)).then(|| crate::scene::label_view(drawn));
    let view = crate::scene::label_view(doc);
    let doc = view.as_ref();
    let drawn = drawn_view.as_deref().unwrap_or(doc);
    let ink = crate::scene::LabelInk::new(drawn);
    // Shift labels go last, around the centre of their molecule in turn, so
    // each takes the next free spot beside its neighbour's. Other indicators
    // keep their order and so their layout.
    let shift_atoms: Vec<_> = labels
        .iter()
        .filter_map(|(owner, text, ..)| match owner {
            Owner::Number(id) if is_shift_label(text) => Some(*id),
            _ => None,
        })
        .collect();
    let positions: std::collections::HashMap<_, _> =
        doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let hulls = molecule_hulls(doc, &positions, &shift_atoms);
    if !shift_atoms.is_empty() {
        // Each label's angle around its molecule's centre, worked out once.
        let angles: std::collections::HashMap<u64, f32> = shift_atoms
            .iter()
            .filter_map(|id| {
                let p = positions.get(id)?;
                let hull = hulls.get(id)?;
                let count = hull.len().max(1) as f32;
                let (x, y) = (
                    hull.iter().map(|q| q.x).sum::<f32>() / count,
                    hull.iter().map(|q| q.y).sum::<f32>() / count,
                );
                Some((*id, (p.y - y).atan2(p.x - x)))
            })
            .collect();
        let order = |owner: &Owner, text: &str| match owner {
            Owner::Number(id) if is_shift_label(text) => angles.get(id).copied(),
            _ => None,
        };
        labels.sort_by(
            |(a, at, ..), (b, bt, ..)| match (order(a, at), order(b, bt)) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (x, y) => x.is_some().cmp(&y.is_some()),
            },
        );
    }
    // The view's own ring centres hold a line end, not an atom or its text.
    let ring_centre = |a: &Atom| a.attachment.is_some() && crate::attachments::hidden(a, doc);
    let mut occupied: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| !ring_centre(a))
        .map(|a| {
            ink.bounds(a)
                .unwrap_or((a.position.offset(-3., -3.), a.position.offset(3., 3.)))
        })
        .collect();
    // Free captions are fixed drawing objects, so automatic text avoids them.
    occupied.extend(
        doc.annotations
            .iter()
            .filter_map(crate::atom_text::text_ink_bounds),
    );
    // Reserve all manual indicators first, including owners later in atom order.
    for (owner, text, offset, style, roman_parentheses) in &labels {
        if let Some(offset) = offset
            && let Some(anchor) = owner.anchor(doc)
        {
            let height = crate::style::DEFAULT.world(style.size_pt);
            let format = owned_indicator_format(*owner, text, style, *roman_parentheses);
            let width = indicator_width(text, height, &format);
            let center = anchor.offset(offset.x, offset.y);
            occupied.push((
                center.offset(-width / 2. - 3., -height / 2. - 3.),
                center.offset(width / 2. + 3., height / 2. + 3.),
            ));
        }
    }
    let segments: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            Some((
                *positions.get(&b.a)?,
                *positions.get(&b.b)?,
                b.order,
                b.display.as_str(),
            ))
        })
        .collect();
    // Atoms hidden in collapsed groups cannot claim a map number.
    let visible: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| doc.atom_visible(a.id) && !ring_centre(a))
        .map(|a| a.position)
        .collect();
    let mut result = Vec::new();
    let mut leaders = Vec::new();
    let mut long = Vec::new();
    for (owner, text, offset, style, roman_parentheses) in labels {
        let Some(anchor) = owner.anchor(doc) else {
            continue;
        };
        let height = crate::style::DEFAULT.world(style.size_pt);
        let format = owned_indicator_format(owner, &text, &style, roman_parentheses);
        let width = indicator_width(&text, height, &format);
        if let Owner::Number(id) = owner
            && is_shift_label(&text)
        {
            let label = LongLabel {
                id,
                anchor,
                size: (width, height),
                // The box this atom reserves, as `occupied` holds it.
                own: doc.atom(id).map(|a| {
                    ink.bounds(a)
                        .unwrap_or((a.position.offset(-3., -3.), a.position.offset(3., 3.)))
                }),
                bond_length: doc.drawing_style.bond_length_world,
                // Rails of double and triple bonds sit one bond spacing from
                // the centre line, plus half a stroke.
                rails: doc.drawing_style.bond_spacing_ratio * doc.drawing_style.bond_length_world
                    + doc.drawing_style.world(doc.drawing_style.bold_width_pt) / 2.
                    + 3.,
                kin: doc
                    .bonds
                    .iter()
                    .filter(|b| b.is_covalent())
                    .filter_map(|b| match (b.a == id, b.b == id) {
                        (true, _) => Some(b.b),
                        (_, true) => Some(b.a),
                        _ => None,
                    })
                    .filter(|other| doc.atom(*other).is_some_and(|a| a.element == "H"))
                    .filter_map(|other| positions.get(&other).copied())
                    .collect(),
                compact: !text.ends_with(" ppm"),
                // A bare value is small enough to sit between the bonds next
                // to its atom, as journals print shifts; a longer label stays
                // outside the molecule.
                hull: hulls
                    .get(&id)
                    .filter(|_| text.ends_with(" ppm"))
                    .cloned()
                    .unwrap_or_else(|| Vec::new().into()),
            };
            long.push((label, owner, text, offset, style, roman_parentheses));
            continue;
        }
        let dl = matches!(owner, Owner::AtomStereo(_))
            && (text.starts_with("D (") || text.starts_with("L ("));
        let group = matches!(owner, Owner::StereoGroup(_));
        let outward = if matches!(owner, Owner::Number(_)) {
            outward_extent(width, height)
        } else {
            0.
        };
        let bounds = |center: Point| {
            (
                center.offset(-width / 2. - 3., -height / 2. - 3.),
                center.offset(width / 2. + 3., height / 2. + 3.),
            )
        };
        let center = if let Some(p) = offset {
            anchor.offset(p.x, p.y)
        } else {
            let neighbors: Vec<_> = match owner {
                Owner::Number(id)
                | Owner::Mapping(id)
                | Owner::AtomStereo(id)
                | Owner::StereoGroup(id) => doc
                    .bonds
                    .iter()
                    .filter_map(|b| {
                        if b.a == id {
                            positions.get(&b.b).copied()
                        } else if b.b == id {
                            positions.get(&b.a).copied()
                        } else {
                            None
                        }
                    })
                    .collect(),
                Owner::BondStereo(a, b) => [positions.get(&a).copied(), positions.get(&b).copied()]
                    .into_iter()
                    .flatten()
                    .collect(),
            };
            // A map number beside an element label reads as a subscript,
            // superscript or coefficient (O 3 → O₃), so stack it above or below.
            // Any map number nearer another atom reads as that atom's, which is
            // worse, so ownership outranks stacking.
            let mapping = match owner {
                Owner::Mapping(id) => Some(doc.atom(id).and_then(|a| ink.ink_bounds(a))),
                _ => None,
            };
            let preferred = crate::editing::open_angle(anchor, &neighbors);
            let mut best = (f32::INFINITY, anchor.offset(0., -height));
            for radius in indicator_radii(height) {
                for i in 0..24 {
                    let angle = preferred + i as f32 * std::f32::consts::TAU / 24.;
                    let center = anchor.offset(
                        radius * angle.cos() + outward * justification(angle.cos()),
                        radius * angle.sin(),
                    );
                    let (lo, hi) = bounds(center);
                    let mut score = radius * 0.08 + i as f32 * 0.001;
                    if let Some(label) = mapping {
                        let stacked = label.is_none_or(|(a, b)| {
                            (hi.y <= a.y || lo.y >= b.y)
                                && center.x - width / 2. < b.x
                                && center.x + width / 2. > a.x
                        });
                        if !stacked {
                            score += 500.;
                        }
                    }
                    let distance2 = |p: &Point| (p.x - center.x).powi(2) + (p.y - center.y).powi(2);
                    if mapping.is_some() || dl {
                        // Extended stereo labels must still read as this atom's.
                        let own = distance2(&anchor);
                        if visible.iter().any(|p| distance2(p) < own) {
                            score += 1000.;
                        }
                    } else if group {
                        // Between two labelled centres a group label reads as
                        // either's, so the others must be 1.3 times as far.
                        let own = distance2(&anchor) * 1.3f32.powi(2);
                        if centres.iter().any(|p| *p != anchor && distance2(p) < own) {
                            score += 1000.;
                        }
                    }
                    for (a, b) in &occupied {
                        let overlap = (hi.x.min(b.x) - lo.x.max(a.x)).max(0.)
                            * (hi.y.min(b.y) - lo.y.max(a.y)).max(0.);
                        score += overlap * 10.;
                    }
                    for &(a, b, order, display) in &segments {
                        // Include space for the secondary line of double bonds.
                        // Wider D/L labels can stay near single bonds: 3 units
                        // for plain lines, 2 for wedges and hashes. Other bonds
                        // retain the 3-unit text margin plus 4 for extra ink.
                        let padding = if dl && order == 1 {
                            match display {
                                "plain" => 3.,
                                "wedge" | "hash" => 2.,
                                _ => 7.,
                            }
                        } else {
                            7.
                        };
                        if segment_hits_rect(
                            a,
                            b,
                            center.offset(-width / 2. - padding, -height / 2. - padding),
                            center.offset(width / 2. + padding, height / 2. + padding),
                        ) {
                            score += 2000.;
                        }
                    }
                    if score < best.0 {
                        best = (score, center);
                    }
                }
            }
            best.1
        };
        occupied.push(bounds(center));
        result.push(Indicator {
            owner,
            center,
            origin: center.offset(-width / 2., -height / 2.),
            width,
            height,
            text,
            style,
            roman_parentheses,
            leader: None,
            long_reach: None,
        });
    }
    // The strokes each bond draws and how far each one's ink reaches beyond
    // its centre line, as the scene draws them, for the long numbers.
    let rails: Vec<Vec<(Point, Point, f32)>> = if long.is_empty() {
        Vec::new()
    } else {
        let faces = crate::scene::projected_bonds::FaceIndex::new(doc);
        let style = &doc.drawing_style;
        doc.bonds
            .iter()
            .filter_map(|b| {
                let (p, q) = (*positions.get(&b.a)?, *positions.get(&b.b)?);
                let bold = matches!(
                    b.display.as_str(),
                    "bold" | "wedge" | "hash" | "hashed" | "hollow_wedge"
                ) || b.secondary_display.as_deref() == Some("bold");
                let ink = if bold {
                    style.world(style.bold_width_pt) / 2.
                } else if b.display == "wavy" && b.order != 2 {
                    style.line_width() * 1.75
                } else {
                    style.line_width() / 2.
                };
                // As the scene draws them: a rail trimmed past its own length
                // is not drawn.
                Some(
                    crate::scene::bond_rails(&faces, b)
                        .iter()
                        .map(|rail| rail.points(p, q))
                        .filter(|(first, last)| {
                            (last.x - first.x) * (q.x - p.x) + (last.y - first.y) * (q.y - p.y) > 0.
                        })
                        .map(|(first, last)| (first, last, ink))
                        .collect(),
                )
            })
            .collect()
    };
    // Long numbers last: first every one that fits beside its atom, those
    // with the least room there first; then the rest wherever the search
    // finds room, with leaders.
    let mut beside_order: Vec<_> = (0..long.len()).collect();
    {
        let obstacles = Obstacles {
            boxes: &occupied,
            bonds: &segments,
            rails: &rails,
            atoms: &visible,
            leaders: &leaders,
        };
        // A dragged label keeps its place, so it needs no count.
        let room: Vec<_> = long
            .iter()
            .map(|(label, _, _, offset, ..)| match offset {
                Some(_) => 0,
                None => label.room(&obstacles, &positions, doc),
            })
            .collect();
        beside_order.sort_by_key(|i| room.get(*i).copied());
    }
    // Place the labels in `order`, beside their atoms only with `beside`,
    // skipping placed ones; returns those that found no box clear of text
    // and with no mark on a bond.
    let place = |order: &[usize],
                 beside: bool,
                 spots: &mut Vec<Option<Spot>>,
                 occupied: &mut Vec<(Point, Point)>,
                 leaders: &mut Vec<(Point, Point)>| {
        let mut stuck = Vec::new();
        for &i in order {
            let (Some(None), Some((label, _, _, offset, ..))) = (spots.get(i), long.get(i)) else {
                continue;
            };
            let obstacles = Obstacles {
                boxes: occupied,
                bonds: &segments,
                rails: &rails,
                atoms: &visible,
                leaders,
            };
            let found = match offset {
                Some(p) => {
                    let center = label.anchor.offset(p.x, p.y);
                    Some((0., (center, label.leader(center, &obstacles))))
                }
                None => label.place(&obstacles, &positions, doc, beside),
            };
            if let Some((cost, (center, leader))) = found {
                if cost >= long_numbers::MARK {
                    stuck.push(i);
                }
                occupied.push(label.bounds(center, 3.));
                leaders.extend(leader);
                if let Some(spot) = spots.get_mut(i) {
                    *spot = Some((center, leader));
                }
            }
        }
        stuck
    };
    let mut spots = vec![None; long.len()];
    place(&beside_order, true, &mut spots, &mut occupied, &mut leaders);
    // The rest in order. A label left without a clear box goes first on the
    // next try, each label at most once and for at most eight tries; the try
    // with the fewest such labels wins.
    let mut order: Vec<_> = (0..long.len()).collect();
    let mut promoted = Vec::new();
    let mut best: Option<(usize, Vec<Option<Spot>>)> = None;
    for _ in 0..8 {
        let mut tried = spots.clone();
        let stuck = place(
            &order,
            false,
            &mut tried,
            &mut occupied.clone(),
            &mut leaders.clone(),
        );
        let next = stuck.iter().copied().find(|i| !promoted.contains(i));
        if best.as_ref().is_none_or(|(least, _)| stuck.len() < *least) {
            best = Some((stuck.len(), tried));
        }
        let Some(i) = next else { break };
        promoted.push(i);
        order.retain(|&j| j != i);
        order.insert(0, i);
    }
    let spots = best.map_or(spots, |(_, tried)| tried);
    for ((label, owner, text, _, style, roman_parentheses), spot) in long.into_iter().zip(spots) {
        let (center, leader) = spot.unwrap_or((label.anchor, None));
        let (width, height) = label.size;
        result.push(Indicator {
            owner,
            center,
            origin: center.offset(-width / 2., -height / 2.),
            width,
            height,
            text,
            style,
            roman_parentheses,
            leader: leader.map(|(a, b)| (a, b, doc.drawing_style.line_width() * 0.5)),
            long_reach: Some(center.distance(label.anchor) + label.reach()),
        });
    }
    result
}

/// The convex hull of each molecule holding one of `ids`, by atom ID: its
/// visible atoms, bonded directly or not. Each molecule is walked once.
fn molecule_hulls(
    doc: &Document,
    positions: &std::collections::HashMap<u64, Point>,
    ids: &[u64],
) -> std::collections::HashMap<u64, std::rc::Rc<[Point]>> {
    let mut hulls = std::collections::HashMap::new();
    if ids.is_empty() {
        return hulls;
    }
    let mut bonded: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
    let ring_links = doc
        .atoms
        .iter()
        .filter(|a| a.attachment.is_some())
        .flat_map(|a| a.centroid.iter().map(|&id| (a.id, id)));
    for (a, b) in doc.bonds.iter().map(|b| (b.a, b.b)).chain(ring_links) {
        bonded.entry(a).or_default().push(b);
        bonded.entry(b).or_default().push(a);
    }
    for &id in ids {
        if hulls.contains_key(&id) {
            continue;
        }
        let mut seen = std::collections::HashSet::from([id]);
        let mut queue = vec![id];
        while let Some(current) = queue.pop() {
            for &other in bonded.get(&current).into_iter().flatten() {
                if seen.insert(other) {
                    queue.push(other);
                }
            }
        }
        let points = seen
            .iter()
            .filter(|id| doc.atom_visible(**id))
            .filter_map(|id| positions.get(id).copied())
            .collect();
        let hull: std::rc::Rc<[Point]> = long_numbers::hull(points).into();
        for member in seen {
            hulls.insert(member, hull.clone());
        }
    }
    hulls
}
pub fn clear_computed(doc: &mut Document) {
    for a in &mut doc.atoms {
        a.cip_label = None;
        a.steroid_label = None;
        a.undefined_stereo = false;
        a.undefined_pseudoasymmetric = false;
    }
    for b in &mut doc.bonds {
        b.cip_label = None;
        b.undefined_stereo = false;
    }
}
/// Refresh derived labels without changing the authored drawing geometry.
pub fn refresh_computed(doc: &mut Document, checked: &Document) {
    copy_computed(doc, checked);
}
/// Copies `checked`'s computed H counts and stereo labels by atom id and bond,
/// without moving anything that depends on their ink.
pub fn copy_computed(doc: &mut Document, checked: &Document) {
    let atoms: std::collections::HashMap<_, _> = checked.atoms.iter().map(|a| (a.id, a)).collect();
    let bonds: std::collections::HashMap<_, _> = checked
        .bonds
        .iter()
        .map(|b| ((b.a.min(b.b), b.a.max(b.b)), b))
        .collect();
    for a in &mut doc.atoms {
        if let Some(source) = atoms.get(&a.id) {
            a.label_h = source.label_h;
            a.cip_label = source.cip_label.clone();
        }
    }
    for b in &mut doc.bonds {
        b.cip_label = bonds
            .get(&(b.a.min(b.b), b.a.max(b.b)))
            .and_then(|s| s.cip_label.clone());
    }
    // Engine documents never carry the optional editor markers.
    refresh::refresh_optional_stereo(doc);
}

/// Slab clipping catches a bond crossing a label between sample points.
pub(crate) fn segment_hits_rect(a: Point, b: Point, lo: Point, hi: Point) -> bool {
    let (mut enter, mut exit) = (0_f32, 1_f32);
    for (start, end, low, high) in [(a.x, b.x, lo.x, hi.x), (a.y, b.y, lo.y, hi.y)] {
        let delta = end - start;
        if delta.abs() < 0.0001 {
            if start < low || start > high {
                return false;
            }
        } else {
            let first = (low - start) / delta;
            let last = (high - start) / delta;
            enter = enter.max(first.min(last));
            exit = exit.min(first.max(last));
            if enter > exit {
                return false;
            }
        }
    }
    true
}

/// Split a condensed display label at its attachment element. This is a layout
/// decision only: a named dummy remains a dummy, with its original label intact.
/// Unknown words and nicknames stay together rather than guessing an attachment.
pub fn condensed_label(text: &str) -> Option<(&str, &str)> {
    let first = text.chars().next()?;
    if !first.is_ascii_uppercase() {
        return None;
    }
    let end = if text.as_bytes().get(1).is_some_and(u8::is_ascii_lowercase) {
        2
    } else {
        1
    };
    let (core, suffix) = text.split_at(end);
    if !crate::editing::ELEMENTS.contains(&core)
        || crate::abbreviations::NICKNAMES.contains(&core)
        || suffix.is_empty()
    {
        return None;
    }
    let mut rest = suffix;
    let catalog = crate::chemistry::abbreviations::presets().unwrap_or_else(|_| Vec::new().into());
    let mut groups = Vec::new();
    let mut item = false;
    while let Some(c) = rest.chars().next() {
        match c {
            '(' | '[' => {
                groups.push(c);
                item = false;
                rest = &rest[c.len_utf8()..];
            }
            ')' | ']' if item => {
                if groups.pop() != Some(if c == ')' { '(' } else { '[' }) {
                    return None;
                }
                rest = &rest[c.len_utf8()..];
            }
            '0'..='9' | '₀'..='₉' if item => rest = &rest[c.len_utf8()..],
            '+' | '-' | '−' | '⁺' | '⁻' if item && groups.is_empty() => {
                return (rest[c.len_utf8()..].chars().all(|v| v.is_ascii_digit()))
                    .then_some((core, suffix));
            }
            'A'..='Z' => {
                let length = crate::editing::ELEMENTS
                    .iter()
                    .copied()
                    .chain(catalog.iter().flat_map(|preset| preset.spellings()))
                    .filter(|token| rest.starts_with(token))
                    .map(str::len)
                    .max()?;
                rest = &rest[length..];
                item = true;
            }
            _ => return None,
        }
    }
    (item && groups.is_empty()).then_some((core, suffix))
}

#[cfg(test)]
mod tests;
