//! Editable document serialization. Chemistry validation and presentation stay
//! separate; the original Python writer is the differential test reference.
use crate::{
    document::{Document, Point},
    engine::{Request, TextMetrics},
    graphics::PathCommand,
    style::HydrogenIsotopes,
    typography::{TextFormat, TextStyle},
};
use std::collections::{HashMap, HashSet};
#[cfg(test)]
mod bracket_superscript_tests;
mod clipboard;
mod compound_fill;
#[cfg(test)]
mod compound_fill_tests;
#[cfg(test)]
mod cycle_tests;
mod cycles;
#[cfg(test)]
mod effects_tests;
#[cfg(test)]
mod energy_profile_tests;
#[cfg(test)]
mod fill_effects_tests;
mod generic;
mod groups;
mod labels;
mod ligands;
#[cfg(test)]
mod mo_diagram_tests;
#[cfg(test)]
mod model_tests;
mod models;
mod objects;
#[cfg(test)]
mod panel_tests;
mod partial_charges;
#[cfg(test)]
mod path_animation_tests;
#[cfg(test)]
mod piece_tests;
#[cfg(test)]
mod purpose_tests;
#[cfg(test)]
mod reaction_goldens;
#[cfg(test)]
mod reaction_tests;
mod steps;
mod tables;
mod tlc;
mod tree;
#[cfg(test)]
mod turned_text_tests;
pub use clipboard::write as write_clipboard;
pub(crate) use models::model_export_notice;
use tree::{Key, Tree};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid editable drawing: {0}")]
    Invalid(String),
    #[error("{0}")]
    Unsupported(String),
    #[error(transparent)]
    Chemistry(#[from] crate::chemistry::document::Error),
    #[error("Editable drawing exceeds its size or work limit")]
    Limit,
}
type Result<T> = std::result::Result<T, Error>;
fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

/// A plain Fischer cross cannot be transferred as unmarked planar bonds.
pub const FISCHER_EXPORT_ADVICE: &str = "CDXML/CDX cannot preserve Fischer projection stereochemistry. Use Convert to wedge drawing before editable export, or save as native ReShiki (.rsk) to keep the Fischer projection.";

/// Generic advice transported by the engine; the application names its Copy shortcut.
pub const TEXT_LABEL_COPY_ADVICE: &str =
    "Try Copy for an editable copy · Save as .rsk keeps everything";

pub const MO_DIAGRAM_EXPORT_NOTICE: &str = "CDXML/CDX exports MO diagrams as grouped lines and text, without orbital pictures or calculation links. Save a .rsk file to retain the complete diagram.";
const MO_DIAGRAM_TEXT_SIZE_NOTICE: &str =
    "MO diagram label sizes are adjusted to the supported 4–144 pt range.";
pub const ENERGY_PROFILE_EXPORT_NOTICE: &str = "CDXML/CDX exports energy profiles as grouped lines and text, without 3D models or calculation links. Save a .rsk file to retain the complete profile.";
const ENERGY_PROFILE_TEXT_SIZE_NOTICE: &str =
    "Energy profile label sizes are adjusted to the supported 4–144 pt range.";
const ENERGY_PROFILE_DOTS_NOTICE: &str =
    "Dotted energy profile lines are exported as dashes in ChemDraw.";

pub(crate) fn mo_diagram_export_notice(document: &Document) -> Option<String> {
    let mut diagrams = document.graphics.iter().filter(|g| g.mo.is_some());
    let first = diagrams.next()?;
    let adjusted = std::iter::once(first).chain(diagrams).any(|g| {
        g.mo_parts(&document.drawing_style)
            .1
            .iter()
            .any(|a| !(4. ..=144.).contains(&a.format.style.size_pt))
    });
    Some(if adjusted {
        format!("{MO_DIAGRAM_EXPORT_NOTICE} {MO_DIAGRAM_TEXT_SIZE_NOTICE}")
    } else {
        MO_DIAGRAM_EXPORT_NOTICE.into()
    })
}

pub(crate) fn energy_profile_export_notice(document: &Document) -> Option<String> {
    let mut profiles = document
        .graphics
        .iter()
        .filter(|g| g.energy_profile.is_some());
    let first = profiles.next()?;
    let mut adjusted = false;
    let mut dotted = false;
    for graphic in std::iter::once(first).chain(profiles) {
        let (parts, labels) = graphic.energy_profile_parts(&document.drawing_style);
        adjusted |= labels
            .iter()
            .any(|a| !(4. ..=144.).contains(&a.format.style.size_pt));
        dotted |= parts
            .iter()
            .any(|part| part.style.pattern == crate::graphics::LinePattern::Dotted);
    }
    let mut notices = vec![ENERGY_PROFILE_EXPORT_NOTICE];
    notices.extend(adjusted.then_some(ENERGY_PROFILE_TEXT_SIZE_NOTICE));
    notices.extend(dotted.then_some(ENERGY_PROFILE_DOTS_NOTICE));
    Some(notices.join(" "))
}

fn label_excerpt(label: &str) -> String {
    let mut excerpt = String::new();
    let mut count = 0;
    for character in label.chars().filter(|character| {
        !matches!(
            character,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
    }) {
        let character = if character.is_whitespace() || character.is_control() {
            ' '
        } else if matches!(character, '"' | '“' | '”') {
            '\''
        } else {
            character
        };
        if character == ' ' && (excerpt.is_empty() || excerpt.ends_with(' ')) {
            continue;
        }
        if count == 24 {
            excerpt.truncate(excerpt.trim_end().len());
            excerpt.push('…');
            return excerpt;
        }
        excerpt.push(character);
        count += 1;
    }
    excerpt.truncate(excerpt.trim_end().len());
    if excerpt.is_empty() {
        "(empty)".into()
    } else {
        excerpt
    }
}

#[derive(Default)]
pub struct Options<'a> {
    pub text_layout: Option<&'a HashMap<u64, TextMetrics>>,
    pub graphic_paths: Option<&'a HashMap<u64, Vec<PathCommand>>>,
    pub graphic_parts: Option<&'a HashMap<u64, Vec<crate::scientific::Part>>>,
    pub atom_indicators: Option<&'a [crate::atom_labels::Indicator]>,
}
impl<'a> From<&'a Request> for Options<'a> {
    fn from(request: &'a Request) -> Self {
        Self {
            text_layout: request.text_layout.as_ref(),
            graphic_paths: request.graphic_paths.as_ref(),
            graphic_parts: request.graphic_parts.as_ref(),
            atom_indicators: request.atom_indicators.as_deref(),
        }
    }
}

// The bridge first serializes into a JSON Value, promoting f32 to f64.
// Keep that arithmetic at the file boundary without intermediate f32 rounding.
fn real(value: f32) -> f64 {
    f64::from(value)
}
fn default_real(value: f32) -> f64 {
    value.to_string().parse().unwrap_or_else(|_| real(value))
}
fn number(value: f64) -> String {
    format!("{value:?}")
}
fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
#[derive(Clone, Copy, Default)]
struct P {
    x: f64,
    y: f64,
}
impl From<Point> for P {
    fn from(p: Point) -> Self {
        Self {
            x: real(p.x),
            y: real(p.y),
        }
    }
}
impl P {
    fn add(self, x: f64, y: f64) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
        }
    }
    fn lerp(self, b: Self, t: f64) -> Self {
        self.add((b.x - self.x) * t, (b.y - self.y) * t)
    }
    /// This point turned `degrees` clockwise about `pivot`.
    fn turned(self, pivot: Self, degrees: f64) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        let (x, y) = (self.x - pivot.x, self.y - pivot.y);
        pivot.add(x * c - y * s, x * s + y * c)
    }
}

struct Writer<'a> {
    doc: &'a Document,
    original: &'a Document,
    /// The source document's palette, for colors in export options.
    palette: crate::palette::Palette,
    options: Options<'a>,
    tree: Tree,
    fonts: Key,
    colors: Key,
    page: Key,
    fragment: Key,
    font_ids: HashMap<String, usize>,
    color_ids: HashMap<[u8; 3], usize>,
    atom_indices: HashMap<u64, usize>,
    atom_nodes: Vec<Key>,
    bond_nodes: Vec<Key>,
    objects: Vec<(u64, Key)>,
    /// Artwork generated from atoms has no separate drawing object ID.
    atom_artwork: HashMap<Key, u64>,
    next: usize,
    scale: f64,
    shift: P,
    painted_bounds: (P, P),
    work: usize,
    variable_labels: bool,
    /// Each molecule in a fragment of its own even without groups, so a
    /// reaction's participants or catalytic cycle's parts can be named apart.
    split_fragments: bool,
}

/// Serialize a complete drawing without mutating it. MO diagrams and energy
/// profiles travel as grouped lines and text, omitting pictures and calculation links.
/// Reject other unrepresentable appearances and ownership.
/// Mechanism-arrow curves retain their resolved geometry; their optional editor
/// links cannot be represented. Callers display `arrow_anchors::export_notice`.
pub fn write(document: &Document, options: Options<'_>) -> Result<String> {
    write_impl(document, options, false, false)
}

/// Whether editable export omits an explicit reaction step.
pub fn has_unwritten_reactions(document: &Document) -> bool {
    if document.reactions.is_empty() {
        return false;
    }
    let lowered = crate::arrows::lowered(document);
    if lowered.reactions.len() < document.reactions.len() {
        return true;
    }
    // A step needs all its participants as editable fragments, and
    // ChemDraw has no place for a coefficient.
    if document.reactions.iter().any(|reaction| {
        [&reaction.reactants, &reaction.products, &reaction.agents]
            .into_iter()
            .flatten()
            .any(|participant| {
                participant.coefficient > 1
                    || participant
                        .atoms
                        .iter()
                        .any(|&id| crate::models3d::hides(document, id))
            })
    }) {
        return true;
    }
    let fragments = groups::Fragments::of(&lowered);
    document.reactions.iter().any(|reaction| {
        crate::reactions::preview(document, reaction.arrow).map_or(true, |reaction| {
            steps::participant_fragments(&reaction, |atom| fragments.containing(atom)).is_none()
        })
    })
}

/// Transfer a validated drawing even when its chemical assignment is pending.
/// Preserve explicit input; do not manufacture charges or molecular properties.
pub(crate) fn write_preserving(document: &Document, options: Options<'_>) -> Result<String> {
    write_impl(document, options, true, false)
}

pub(crate) fn check_editable_appearance(document: &Document) -> Result<()> {
    check_visible_appearance(models::drawing(document)?.as_ref())
}

fn check_visible_appearance(document: &Document) -> Result<()> {
    if !crate::fischer::marked_centers(document).is_empty() {
        return Err(invalid(FISCHER_EXPORT_ADVICE));
    }
    if crate::rear_opacity::present(document) {
        return Err(invalid(
            "CDXML/CDX cannot preserve rear opacity. Use native ReShiki for editable appearance or SVG, PDF or PNG for the figure. Set rear opacity to 100% for editable CDXML/CDX.",
        ));
    }
    Ok(())
}

fn write_impl(
    document: &Document,
    options: Options<'_>,
    preserve_drawing: bool,
    variable_labels: bool,
) -> Result<String> {
    let visible = models::drawing(document)?;
    write_visible(
        document,
        &visible,
        options,
        preserve_drawing,
        variable_labels,
    )
}

fn write_visible(
    source: &Document,
    document: &Document,
    options: Options<'_>,
    preserve_drawing: bool,
    variable_labels: bool,
) -> Result<String> {
    check_visible_appearance(document)?;
    let original = document;
    let depth_painted = crate::depth_appearance::materialize(document);
    let document = depth_painted.as_ref();
    let resolved = crate::canvas_theme::resolved_exchange_document(document);
    let document = resolved.as_ref();
    // A catalytic cycle travels as the arrows and text it draws.
    let (cycles, mut written_cycles) = crate::cycles::materialized(document);
    // Preserve the drawn arrows and labels, but never bind a cycle part to
    // another object that has reused a hidden source atom's ID.
    written_cycles.retain(|m| !models::has_hidden_cycle_part(source, &m.graphic));
    let document = cycles.as_ref();
    // Lab equipment travels as a group of plain curves per piece.
    let pieces = crate::equipment::placed::materialized(document);
    let document = pieces.as_ref();
    // A path animation travels as a picture of its still frame.
    let stills = path_animation_pictures(document)?;
    let document = stills.as_ref();
    // Arrow looks without a ChemDraw form travel as grouped shapes.
    let lowered = crate::arrows::lowered(document);
    let document = lowered.as_ref();
    let shape_paths: HashMap<u64, Vec<PathCommand>>;
    let options = if matches!(lowered, std::borrow::Cow::Owned(_))
        || matches!(cycles, std::borrow::Cow::Owned(_))
        || matches!(pieces, std::borrow::Cow::Owned(_))
    {
        let mut paths = options.graphic_paths.cloned().unwrap_or_default();
        for g in &document.graphics {
            paths.entry(g.id).or_insert_with(|| g.commands());
        }
        shape_paths = paths;
        Options {
            graphic_paths: Some(&shape_paths),
            ..options
        }
    } else {
        options
    };
    document.validate().map_err(invalid)?;
    let hidden = ligands::hidden_charges(document);
    if document
        .atoms
        .iter()
        .any(|a| a.charge != 0 && a.display.hide_charge && !hidden.contains(&a.id))
    {
        return Err(invalid(
            "CDXML cannot yet preserve hidden charge labels. Show charges before editable export, or use ReShiki (.rsk), SVG, PNG or PDF. The chemical charges are retained.",
        ));
    }
    let haworth = crate::haworth::interchange::export_bonds(document).map_err(invalid)?;
    // ChemDraw 26 discards native fills and MultiAttachment definitions inside
    // Fragment labels. Unused residue attachments have no outside bond to pair
    // with a connection point. Expand these groups for editable exchange;
    // native documents and figure output retain their compact labels.
    let needs_expansion = |g: &crate::abbreviations::Abbreviation| {
        g.exit.is_some_and(|exit| {
            [g.anchor, exit].into_iter().any(|attachment| {
                !document.bonds.iter().any(|bond| {
                    bond.a == attachment && !g.members.contains(&bond.b)
                        || bond.b == attachment && !g.members.contains(&bond.a)
                })
            })
        }) || g.members
            .iter()
            .any(|id| document.atom(*id).is_some_and(|a| a.attachment.is_some()))
            || document
                .ring_fills
                .iter()
                .any(|fill| fill.atoms.iter().all(|id| g.members.contains(id)))
            // An anchor's paint is distinct from an explicit contracted label
            // highlight. Promoting it to the wrapper would paint previously
            // clear internal atoms/bonds when ChemDraw expands the label.
            || g.highlight.is_none()
                && document
                    .atom(g.anchor)
                    .is_some_and(|atom| atom.display.highlight.is_some())
    };
    let mut expanded;
    let document = if document.abbreviations.iter().any(needs_expansion) {
        expanded = document.clone();
        expanded.abbreviations.retain(|g| !needs_expansion(g));
        &expanded
    } else {
        document
    };
    if document.bonds.iter().any(|b| b.ring_arc) {
        return Err(Error::Unsupported(
            "CDXML/CDX cannot keep inner ring curves yet · Save as .rsk or export SVG/PDF to keep this appearance".into(),
        ));
    }
    if !variable_labels {
        let mut labels = document.atoms.iter().filter_map(|atom| {
            atom.display
                .variable
                .as_deref()
                .filter(|_| !document.generic.owns_label(atom.id))
        });
        if let Some(label) = labels.next() {
            let remaining = labels.count();
            let more = if remaining == 0 {
                String::new()
            } else {
                format!(" and {remaining} more")
            };
            return Err(Error::Unsupported(format!(
                "CDXML/CDX cannot keep text label “{}”{more} yet · {TEXT_LABEL_COPY_ADVICE}",
                label_excerpt(label)
            )));
        }
    }
    let interchange = crate::attachments::interchange_graph(document).map_err(invalid)?;
    let (graph, rings, stereocentres) = match crate::chemistry::document::prepare(&interchange) {
        Ok(molecule) => {
            let stereocentres = molecule
                .state
                .metadata
                .atoms
                .iter()
                .map(|atom| matches!(atom.chiral_tag, 1 | 2 | 5))
                .collect::<Vec<_>>();
            (
                molecule.state.graph,
                molecule.state.rings.atoms,
                stereocentres,
            )
        }
        Err(
            crate::chemistry::document::Error::Sanitization(_)
            | crate::chemistry::document::Error::DistanceBonds,
        ) if preserve_drawing => {
            let graph = crate::chemistry::document::drawing_graph(&interchange)?;
            let rings = crate::chemistry::rings::perceive(&graph, Default::default())
                .map_err(|e| invalid(e.to_string()))?
                .atoms;
            let stereocentres = document
                .atoms
                .iter()
                .map(|atom| atom.stereo.is_some())
                .collect();
            (graph, rings, stereocentres)
        }
        Err(crate::chemistry::document::Error::Sanitization(ref err))
            if err.stage == crate::chemistry::sanitize::Stage::Kekulize
                && crate::attachments::has_odd_haptic_aromatic_ring(document) =>
        {
            let graph = crate::chemistry::document::drawing_graph(&interchange)?;
            let rings = crate::chemistry::rings::perceive(&graph, Default::default())
                .map_err(|e| invalid(e.to_string()))?
                .atoms;
            let stereocentres = document
                .atoms
                .iter()
                .map(|atom| atom.stereo.is_some())
                .collect();
            (graph, rings, stereocentres)
        }
        Err(error) => return Err(error.into()),
    };
    let frame_bond = crate::coordination_geometry::frame_bonds(document);
    if document.bonds.iter().enumerate().any(|(i, bond)| {
        // A chemically aromatic bold edge cannot specify a tetrahedral center.
        // Other projected styles still require a verified interchange mapping.
        let aromatic_bold = matches!(bond.display.as_str(), "bold" | "wedge")
            && graph.bonds.get(i).is_some_and(|b| b.aromatic)
            && [bond.a, bond.b]
                .iter()
                .all(|id| document.atom(*id).is_some_and(|a| a.stereo.is_none()));
        // Bold double bonds have an ordinary two-rail CDXML representation;
        // unlike a bold single bond, it cannot imply tetrahedral stereo.
        let bold_double = bond.order == 2 && bond.display == "bold";
        // Dative B/E records donor→metal. Covalent frame wedges narrow at
        // the coordination center and show depth without specifying a tetrahedron.
        let coordination_projection = bond.order == 5 || frame_bond(bond);
        bond.projection
            && bond.display != "plain"
            && !haworth.contains(&i)
            && !aromatic_bold
            && !bold_double
            && !coordination_projection
    }) {
        return Err(invalid(
            "CDXML cannot yet preserve non-stereochemical front-bond emphasis or projected wedge styles. Restore plain bond appearance before editable export, or use ReShiki (.rsk), SVG, PNG or PDF to retain the appearance.",
        ));
    }
    let mut w = Writer::new(
        document,
        original,
        source,
        options,
        crate::palette::Palette::of(original),
    )?;
    w.variable_labels = variable_labels;
    w.split_fragments =
        !written_cycles.is_empty() || document.graphics.iter().any(|g| g.table.is_some());
    let contacts = crate::scene::grouped_contacts(document);
    w.atoms(&graph, &stereocentres, frame_bond, &contacts)?;
    w.bonds()?;
    w.circles(&rings)?;
    w.labels()?;
    let cell_sizes = w.annotations()?;
    w.marks()?;
    w.hidden_charges(&hidden)?;
    w.arrows()?;
    // Resolve complete roles before testing for an exported fragment per
    // participant. Pruning hidden atoms first could invent a smaller reaction.
    let reactions = w.preview_steps(source);
    // Each participant needs a fragment of its own for a step to name it.
    let fragments = if reactions.is_empty() {
        groups::Fragments::default()
    } else {
        groups::Fragments::of(document)
    };
    w.split_fragments |= steps::needs_fragments(&reactions, &fragments);
    let plusses = reactions
        .iter()
        .flat_map(|r| r.plusses.iter().copied())
        .collect();
    let middle = w.graphics(&plusses)?;
    w.textbox_backgrounds(middle, &cell_sizes)?;
    w.generic_units()?;
    let arrow_nodes: std::collections::HashSet<_> = document
        .arrows
        .iter()
        .filter_map(|a| {
            w.objects
                .iter()
                .find(|(id, _)| *id == a.id)
                .map(|(_, n)| *n)
        })
        .collect();
    for key in w.tree.descendants(w.page)? {
        if matches!(
            w.tree.node(key)?.tag,
            "fragment" | "n" | "b" | "t" | "arrow"
        ) || arrow_nodes.contains(&key)
        {
            w.tree.set(key, "Z", middle.to_string())?;
        }
    }
    // The canvas draws each annotation's background box and then its glyphs
    // in document order, over the whole middle layer but below the
    // foreground graphics, which `graphics()` lifts by the caption band. In
    // that band, lift the captions `caption_band` enumerates — the boxed
    // ones and the plain captions the scene paints over an earlier box —
    // each above its own background box (written at the matching offset in
    // textbox_backgrounds) and below whatever comes next. Plain captions
    // before every boxed one keep `middle`, already below the band.
    let band = objects::caption_band(document);
    if !band.is_empty() {
        // One indexed scan of the exported nodes replaces rescanning every
        // object per caption: a large drawing with one early background
        // would otherwise compare its whole node list once per band entry.
        // Documents without a painted background keep the zero-cost path,
        // and the sweep charges the work budget like the other passes'.
        let ids: HashSet<u64> = band
            .iter()
            .filter_map(|(index, _, _)| document.annotations.get(*index))
            .map(|a| a.id)
            .collect();
        let mut nodes_by_annotation: HashMap<u64, Vec<Key>> = HashMap::new();
        let scanned = w.objects.len();
        w.spend(scanned)?;
        for &(id, node) in &w.objects {
            // A background shares its caption's owner but keeps its own Z.
            if ids.contains(&id) && w.tree.node(node)?.tag == "t" {
                nodes_by_annotation.entry(id).or_default().push(node);
            }
        }
        for (index, _, text_offset) in &band {
            let Some(annotation) = document.annotations.get(*index) else {
                continue;
            };
            let Some(nodes) = nodes_by_annotation.get(&annotation.id) else {
                continue;
            };
            let z = (middle + 1 + text_offset).to_string();
            for &node in nodes {
                w.tree.set(node, "Z", z.clone())?;
            }
        }
    }
    let model_cells = w.model_views(source, middle)?;
    w.crossings(middle, &contacts)?;
    w.groups()?;
    w.abbreviations()?;
    w.orbitals_behind_labels()?;
    // Abbreviations move bonds into nested fragments. Native areas must be
    // created beside their final bond owners.
    w.ring_fills()?;
    w.property_captions()?;
    w.purposes()?;
    for (&node, atom) in w.atom_nodes.iter().zip(&document.atoms) {
        use crate::document::MapOrigin;
        if atom.map_num == 0 {
            continue;
        }
        let origin = match atom.map_origin {
            MapOrigin::User => "user",
            MapOrigin::Imported => "imported",
            // Unmarked CDXML maps import as pins, so preserve automatic maps
            // explicitly to keep them eligible for remapping after export.
            MapOrigin::Automatic => "automatic",
            MapOrigin::Unspecified => continue,
        };
        w.tree.set(node, crate::exchange::MAP_ORIGIN, origin)?;
    }
    if !document.ring_fills.is_empty() || !objects::caption_band(document).is_empty() {
        // Editable readers need a distinct stacking ordinal for every object.
        // Equal Z values on atoms/bonds can make an opaque fill cover them.
        // Each textbox background sits directly beneath its own caption,
        // so every Z must stay distinct and deterministic to keep the
        // box-then-text order.
        let mut layers = Vec::new();
        for key in w.tree.descendants(w.page)? {
            if let Some(z) = w.tree.get(key, "Z")? {
                layers.push((
                    z.parse::<usize>()
                        .map_err(|_| invalid("Invalid stacking order"))?,
                    key,
                ));
            }
        }
        layers.sort_by_key(|(z, _)| *z);
        for (rank, (_, key)) in layers.into_iter().enumerate() {
            w.tree.set(key, "Z", (rank + 1).to_string())?;
        }
        // Renumbering split the contacts of each painted centroid line.
        // Restore the line's own layer so it still groups on reopening.
        for bonds in contacts {
            let Some((&first, rest)) = bonds.split_first() else {
                continue;
            };
            let node = *w.bond_nodes.get(first).ok_or(Error::Limit)?;
            if let Some(z) = w.z(node)? {
                for &index in rest {
                    let node = *w.bond_nodes.get(index).ok_or(Error::Limit)?;
                    w.tree.set(node, "Z", z.to_string())?;
                }
            }
        }
    }
    let payload = w.cycles(&written_cycles)?;
    w.tables(model_cells)?;
    w.reaction_schemes(reactions, &fragments)?;
    if source
        .models
        .iter()
        .any(|m| m.display != crate::models3d::Display::TwoD)
    {
        for key in w.tree.descendants(w.page)? {
            if w.z(key)?.is_some_and(|z| z > i16::MAX as usize) {
                return Err(Error::Limit);
            }
        }
    }
    let (_, hi) = w.painted_bounds;
    let right = (hi.x * w.scale + w.shift.x + 30.).ceil().max(612.);
    let bottom = (hi.y * w.scale + w.shift.y + 30.).ceil().max(792.);
    if right > 612. || bottom > 792. {
        let bounds = format!("0 0 {} {}", number(right), number(bottom));
        w.tree.set(w.page, "BoundingBox", bounds.clone())?;
        w.tree.set(0, "BoundingBox", bounds)?;
        w.tree.set(w.page, "DrawingSpace", "Pages")?;
        w.tree
            .set(w.page, "WidthPages", (right / 612.).ceil().to_string())?;
        w.tree
            .set(w.page, "HeightPages", (bottom / 792.).ceil().to_string())?;
    }
    let xml = w.tree.serialize()?;
    Ok(
        match payload.as_ref().and_then(crate::exchange::cycles::encode) {
            Some(encoded) => crate::exchange::cycles::seal_cdxml(xml, &encoded),
            None => xml,
        },
    )
}

#[cfg(test)]
mod looks_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod textbox_background_tests;

impl<'a> Writer<'a> {
    fn spend(&mut self, n: usize) -> Result<()> {
        self.work = self.work.checked_sub(n).ok_or(Error::Limit)?;
        Ok(())
    }
    fn id(&mut self) -> Result<String> {
        let id = self.next;
        self.next = self.next.checked_add(1).ok_or(Error::Limit)?;
        Ok(id.to_string())
    }
    fn new(
        doc: &'a Document,
        original: &'a Document,
        source: &Document,
        options: Options<'a>,
        palette: crate::palette::Palette,
    ) -> Result<Self> {
        let style = &doc.drawing_style;
        // Both JACS / ACS defaults use the decimal dimensions in the shared
        // style file. Preserve stored precision for custom styles.
        let style_real = if style.is_default() || style.is_legacy_default() {
            default_real
        } else {
            real
        };
        let scale = style_real(style.bond_length_pt) / style_real(style.bond_length_world);
        let mut points: Vec<P> = doc
            .atoms
            .iter()
            .map(|a| a.position.into())
            .chain(doc.annotations.iter().map(|a| a.position.into()))
            .collect();
        for a in &doc.arrows {
            points.extend([P::from(a.start), P::from(a.end)]);
            if let Some(c) = a.control {
                points.push(c.into());
            }
            points.extend(
                a.nodes
                    .iter()
                    .flat_map(|node| [node.point, node.controls[0], node.controls[1]])
                    .map(P::from),
            );
            if let Some([a, b]) = a.cubic {
                points.extend([P::from(a), P::from(b)]);
            }
        }
        for g in &doc.graphics {
            if g.kind == crate::graphics::GraphicKind::Picture {
                let o = P::from(g.origin);
                let x = P::from(g.axis_x);
                let y = P::from(g.axis_y);
                points.extend([
                    o,
                    o.add(x.x, x.y),
                    o.add(y.x, y.y),
                    o.add(x.x + y.x, x.y + y.y),
                ]);
            } else if let Some(path) = options.graphic_paths.and_then(|paths| paths.get(&g.id)) {
                points.extend(path.iter().flat_map(PathCommand::points).map(P::from));
            }
        }
        if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return Err(invalid("Non-finite drawing coordinate"));
        }
        let mut shift = P {
            x: 30.
                - points
                    .iter()
                    .map(|p| p.x * scale)
                    .reduce(f64::min)
                    .unwrap_or(0.),
            y: 30.
                - points
                    .iter()
                    .map(|p| p.y * scale)
                    .reduce(f64::min)
                    .unwrap_or(0.),
        };
        let (lo, hi) = crate::scene::bounds(&crate::scene::primitives(source));
        let painted_bounds = (P::from(lo), P::from(hi));
        for (coordinate, translation) in [
            (painted_bounds.0.x, &mut shift.x),
            (painted_bounds.0.y, &mut shift.y),
        ] {
            let edge = coordinate * scale + *translation;
            if edge < 0. {
                *translation += 30. - edge;
            }
        }
        let mut tree = Tree::new();
        for (key, value) in [
            ("BondLength", style.bond_length_pt),
            ("LabelSize", style.font_size_pt),
            ("CaptionSize", style.font_size_pt),
        ] {
            tree.set(0, key, number(style_real(value)))?;
        }
        for (key, value) in [
            ("LabelFont", "3"),
            ("CaptionFont", "3"),
            ("LabelFace", "0"),
            ("CaptionFace", "0"),
        ] {
            tree.set(0, key, value)?;
        }
        for (key, value) in [
            ("LineWidth", style.line_width_pt),
            ("BoldWidth", style.bold_width_pt),
            ("MarginWidth", style.margin_width_pt),
            ("HashSpacing", style.hash_spacing_pt),
        ] {
            tree.set(0, key, number(style_real(value)))?;
        }
        tree.set(
            0,
            "BondSpacing",
            // Keep the shortest decimal percentage. Widening the f32 ratio
            // first produces 11.9999997 for 12%; ChemDraw truncates that to
            // 11.9% when it stores the value in its binary format.
            number(default_real(style.bond_spacing_ratio * 100.)),
        )?;
        tree.set(0, "ChainAngle", "120")?;
        for (attribute, value, default) in [
            (
                "ReShikiTwoWedgeStereocentres",
                style.two_wedge_stereocentres,
                false,
            ),
            (
                "ReShikiRingFusionHydrogens",
                style.ring_fusion_hydrogens,
                true,
            ),
            (
                "ReShikiWavyUnknownAlkenes",
                style.wavy_unknown_alkenes,
                false,
            ),
        ] {
            if value != default {
                tree.set(0, attribute, if value { "yes" } else { "no" })?;
            }
        }
        if style.crossing_clearance_pt != crate::style::LEGACY_CROSSING_CLEARANCE_PT {
            tree.set(
                0,
                "ReShikiCrossingClearance",
                number(style_real(style.crossing_clearance_pt)),
            )?;
        }
        match style.hydrogen_isotopes {
            HydrogenIsotopes::Auto => {}
            HydrogenIsotopes::Letters => tree.set(0, "ReShikiHydrogenIsotopes", "letters")?,
            HydrogenIsotopes::MassNumbers => {
                tree.set(0, "ReShikiHydrogenIsotopes", "mass_numbers")?;
            }
        }
        let fonts = tree.add(Some(0), "fonttable", [])?;
        let colors = tree.add(Some(0), "colortable", [])?;
        let page = tree.add(
            Some(0),
            "page",
            [("id", "1".into()), ("BoundingBox", "0 0 612 792".into())],
        )?;
        let fragment = tree.add(Some(page), "fragment", [("id", "2".into())])?;
        let mut w = Self {
            doc,
            original,
            palette,
            options,
            tree,
            fonts,
            colors,
            page,
            fragment,
            font_ids: HashMap::new(),
            color_ids: HashMap::new(),
            atom_indices: doc
                .atoms
                .iter()
                .enumerate()
                .map(|(i, a)| (a.id, i))
                .collect(),
            atom_nodes: Vec::new(),
            bond_nodes: Vec::new(),
            objects: Vec::new(),
            atom_artwork: HashMap::new(),
            next: doc.atoms.len() + 3,
            scale,
            shift,
            painted_bounds,
            work: 50_000_000,
            variable_labels: false,
            split_fragments: false,
        };
        w.font(&style.font_family)?;
        // ChemDraw requires the first two explicit entries to remain white and
        // black, even when the drawing uses a dark page. Bypass theme mapping.
        w.raw_color([255; 3])?;
        w.raw_color([0; 3])?;
        Ok(w)
    }
    fn position(&self, p: impl Into<P>) -> String {
        let p = p.into();
        format!(
            "{:.6} {:.6}",
            p.x * self.scale + self.shift.x,
            p.y * self.scale + self.shift.y
        )
    }
    fn font(&mut self, name: &str) -> Result<String> {
        if let Some(id) = self.font_ids.get(name) {
            return Ok(id.to_string());
        }
        let id = self.font_ids.len() + 3;
        self.tree.add(
            Some(self.fonts),
            "font",
            [
                ("id", id.to_string()),
                ("charset", "utf-8".into()),
                ("name", name.into()),
            ],
        )?;
        self.font_ids.insert(name.into(), id);
        Ok(id.to_string())
    }
    /// Colors written as they appear on the canvas.
    fn color(&mut self, color: crate::palette::Color) -> Result<String> {
        self.raw_color(self.palette.rgb(color))
    }
    fn raw_color(&mut self, rgb: [u8; 3]) -> Result<String> {
        if let Some(id) = self.color_ids.get(&rgb) {
            return Ok(id.to_string());
        }
        let id = self.color_ids.len() + 2;
        let attrs = ["r", "g", "b"]
            .into_iter()
            .zip(rgb)
            .map(|(axis, c)| {
                // ChemDraw truncates decimal components when recovering the
                // 8-bit color. Nearest-decimal formatting can fall below the
                // channel boundary (129/255 -> 0.50588235 -> 128). Choose the
                // next 8-place decimal above it using integer arithmetic.
                // The bias is <= 1e-8 and still rounds to the exact original
                // 16-bit CDX channel. Preserve the black/white endpoints.
                let component = match c {
                    0 => "0.00000000".into(),
                    255 => "1.00000000".into(),
                    c => format!("0.{:08}", u64::from(c) * 100_000_000 / 255 + 1),
                };
                (axis, component)
            })
            .collect::<Vec<_>>();
        self.tree.add(Some(self.colors), "color", attrs)?;
        self.color_ids.insert(rgb, id);
        Ok(id.to_string())
    }
    fn atom(&self, id: u64) -> Result<&crate::document::Atom> {
        self.atom_indices
            .get(&id)
            .and_then(|i| self.doc.atoms.get(*i))
            .ok_or_else(|| invalid("Missing drawing atom"))
    }
    fn atom_xml(&self, id: u64) -> Result<String> {
        self.atom_indices
            .get(&id)
            .map(|i| (i + 3).to_string())
            .ok_or_else(|| invalid("Missing drawing atom ID"))
    }
    /// Orbitals keep complete lobes. A front orbital reaching an atom label
    /// goes just behind the molecule, so every reader (and a re-import, where
    /// the curves become plain paths) draws the labels over it. No halo shapes
    /// are written; they would become stray editable objects.
    fn orbitals_behind_labels(&mut self) -> Result<()> {
        let halos = crate::scientific::orbital_label_halos(self.doc);
        for id in halos.front {
            let Some(orbital) = self
                .objects
                .iter()
                .find(|(object, _)| *object == id)
                .map(|(_, key)| *key)
            else {
                continue;
            };
            let mut molecule = None;
            let keys = self.tree.descendants(self.page)?;
            for &key in &keys {
                if self.tree.node(key)?.tag == "fragment"
                    && let Some(z) = self.z(key)?
                {
                    molecule = Some(molecule.map_or(z, |m: usize| m.min(z)));
                }
            }
            let Some(molecule) = molecule else {
                return Ok(());
            };
            let lowered = self.tree.descendants(orbital)?;
            for key in keys {
                if let Some(z) = self.z(key)? {
                    let z = if lowered.contains(&key) {
                        molecule
                    } else if z >= molecule {
                        z + 1
                    } else {
                        continue;
                    };
                    self.tree.set(key, "Z", z.to_string())?;
                }
            }
        }
        Ok(())
    }
    fn z(&self, key: Key) -> Result<Option<usize>> {
        self.tree
            .get(key, "Z")?
            .map(|z| {
                z.parse::<usize>()
                    .map_err(|_| invalid("Invalid stacking order"))
            })
            .transpose()
    }
    /// Mark each atom of a Reference or Illustration molecule, and each such
    /// arrow, with its purpose, so ReShiki reads it back.
    fn purposes(&mut self) -> Result<()> {
        let mut marked: Vec<_> = self
            .atom_nodes
            .iter()
            .zip(&self.doc.atoms)
            .filter(|(_, atom)| !atom.purpose.is_chemistry())
            .map(|(n, atom)| (*n, atom.purpose))
            .collect();
        // A retrosynthesis arrow also has a superseded legacy graphic.
        for arrow in self.doc.arrows.iter().filter(|a| !a.purpose.is_chemistry()) {
            marked.extend(
                self.objects
                    .iter()
                    .filter(|(id, _)| *id == arrow.id)
                    .map(|(_, n)| (*n, arrow.purpose)),
            );
        }
        for (key, purpose) in marked {
            self.tree
                .set(key, crate::exchange::PURPOSE, purpose.label())?;
        }
        Ok(())
    }
    fn atom_node(&self, id: u64) -> Result<Key> {
        self.atom_indices
            .get(&id)
            .and_then(|i| self.atom_nodes.get(*i))
            .copied()
            .ok_or_else(|| invalid("Missing atom object"))
    }
}

/// Each placed path animation as a picture of its still frame: exactly the
/// box the canvas draws it in, so the picture keeps its aspect and turn, and
/// transparent without a card.
fn path_animation_pictures(doc: &Document) -> Result<std::borrow::Cow<'_, Document>> {
    /// Pixels on the picture's longer side.
    const SIDE: f32 = 1600.;
    if !doc.graphics.iter().any(|g| g.path_animation.is_some()) {
        return Ok(std::borrow::Cow::Borrowed(doc));
    }
    let mut out = doc.clone();
    for g in out.graphics.iter_mut() {
        let Some(animation) = g.path_animation.take() else {
            continue;
        };
        let (lo, hi) = g.frame_box();
        let ink = crate::graphics::path_animation::frame_primitives(
            g,
            &animation,
            &animation.still_geometry,
            animation.rotation,
            animation.surface.as_ref(),
            false,
            doc,
        );
        let svg = crate::scene::svg_part_on(&ink, lo, hi, doc.canvas_theme, None);
        let tree = crate::export::parse_svg(svg).map_err(invalid)?;
        let scale = SIDE / (hi.x - lo.x).max(hi.y - lo.y).max(1e-3);
        let size = |v: f32| ((v * scale).round() as u32).max(1);
        let mut pixels = resvg::tiny_skia::Pixmap::new(size(hi.x - lo.x), size(hi.y - lo.y))
            .ok_or_else(|| invalid("Could not draw the path animation picture"))?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixels.as_mut(),
        );
        let png = pixels.encode_png().map_err(|e| invalid(e.to_string()))?;
        g.picture = Some(crate::pictures::Picture::import(&png).map_err(invalid)?);
        g.kind = crate::graphics::GraphicKind::Picture;
        // The canvas draws the model upright in the frame's box, even for a
        // turned frame: the picture takes that box, so no rotation applies twice.
        g.origin = lo;
        g.axis_x = Point::new(hi.x - lo.x, 0.);
        g.axis_y = Point::new(0., hi.y - lo.y);
    }
    Ok(std::borrow::Cow::Owned(out))
}
