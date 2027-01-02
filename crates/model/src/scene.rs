use crate::atom_labels::HydrogenIsotopeLabels;
use crate::document::{Atom, Bond, Document, Point};
use crate::style::DEFAULT as STYLE;
use bond_pass::{BondInputs, BondPass, Resolve};
use bond_rails::labelled_side_rail;
pub(crate) use bond_rails::{bond_rails, secondary_rail_width};
use charge_placement::{ChargeLayout, place_automatic_charge};
use depth_field::{DepthField, bond_depth_field_with_faces};
pub(crate) use occlusion::{OcclusionSource, occlusion_ink};
use projected_bonds::FaceIndex;
pub(crate) mod attachment_ink;
mod bond_pass;
mod bond_rails;
mod cage_bonds;
#[cfg(test)]
pub(crate) use cage_bonds::tests::assert_seen_cage_double_rails;
mod cage_crossings;
mod charge_placement;
pub(crate) mod depth_field;
pub(crate) mod graph;
mod group_labels;
pub(crate) mod haptic;
pub use haptic::{
    PiContact, complete_ring_lines, contact_starts, grouped_contacts, grouped_cp_rings, label_view,
    pi_contacts, restyle_ring_contact, ring_contacts, ring_line_atoms,
};
pub(crate) use haptic::{keep_released_rings, painted_rings};
mod model_preview;
pub(crate) use group_labels::clearer_orientation;
pub use model_preview::{
    FigureTarget, ModelScene, PlotLayouts, drag_component, irc_profile_descriptions,
};
mod occlusion;
pub(crate) mod projected_bonds;
mod svg;
pub mod table;
pub use table::annotation_layout as table_annotation_layout;

#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    /// A native table cell's affine content boundary. Children retain their
    /// complete editable geometry; every backend clips this same scene group.
    Clip {
        corners: [Point; 4],
        primitives: Vec<Primitive>,
    },
    /// Drawing-only alpha. Underlying ink stays exact for other backgrounds.
    Opacity {
        alpha: f32,
        primitive: Box<Primitive>,
    },
    Picture(Box<crate::graphics::Graphic>),
    /// A placed MO diagram level's ink: vector export groups it under the
    /// level's orbital, over a transparent box a reader can click; other
    /// backends draw `primitives` alone.
    MoLevel {
        level: Box<crate::graphics::mo_diagram::MoLevel>,
        primitives: Vec<Primitive>,
    },
    /// Text runs ([`Primitive::Text`]) turned `angle` degrees clockwise
    /// about `pivot`.
    Rotated {
        pivot: Point,
        angle: f32,
        primitives: Vec<Primitive>,
    },
    Path {
        commands: Vec<crate::graphics::PathCommand>,
        style: crate::graphics::GraphicStyle,
        filled: bool,
    },
    Line(Point, Point, f32),
    /// Plain bond lines in vector export, for editors that restyle strokes:
    /// butt ends, and corners mitred up to 4 widths (beyond that, bevelled),
    /// in a color the canvas theme maps.
    Polyline {
        points: Vec<Point>,
        closed: bool,
        width: f32,
        color: crate::palette::Color,
    },
    Polygon(Vec<Point>),
    Text {
        position: Point,
        text: String,
        size: f32,
        color: [u8; 3],
        style: crate::typography::TextStyle,
    },
    /// Paper-colored ink spread `radius` around the shapes of `primitives`
    /// (atom labels drawn right after it), covering everything painted before.
    /// Without a background, backends knock that earlier ink out instead, so
    /// whatever lies behind the drawing shows through the halo.
    Halo {
        radius: f32,
        primitives: Vec<Primitive>,
    },
    /// A shaded 3D-model ball: a two-point radial gradient from a circle of
    /// `radius × models3d::FOCAL_RADIUS` at `focal` out to the disc. Colors
    /// are exact; no canvas theme changes them. With a `contact` it fills
    /// only the part of the disc the balls it overlaps leave visible.
    Sphere {
        center: Point,
        radius: f32,
        focal: Point,
        stops: Vec<(f32, [u8; 3])>,
        outline: Option<Outline>,
        contact: Option<Box<Contact>>,
    },
    /// An exact projected displacement ellipsoid. `axes` are orthogonal
    /// semiaxis vectors; `focal` is in its unit-disc coordinates.
    Ellipsoid {
        center: Point,
        axes: [Point; 2],
        focal: Point,
        stops: Vec<(f32, [u8; 3])>,
        outline: Option<Outline>,
        section: Option<EllipsoidSection>,
    },
    /// A shaded 3D-model bond half: `corners` filled with a linear gradient
    /// from `from` to `to`, in exact colors. The outline strokes the two long
    /// sides, corners 0–1 and 3–2.
    ShadedQuad {
        corners: [Point; 4],
        /// The rounded start of a front BallStick or Ellipsoids half,
        /// from corner 3 to corner 0.
        /// Filled with the quad and stroked with the long sides when outlined.
        cap: Vec<Point>,
        from: Point,
        to: Point,
        stops: Vec<(f32, [u8; 3])>,
        outline: Option<Outline>,
    },
    /// A 3D-model Stick half filled with a gradient from `from` to `to`.
    ShadedPolygon {
        points: Vec<Point>,
        from: Point,
        to: Point,
        stops: Vec<(f32, [u8; 3])>,
        /// Strokes the two long sides beneath the fill, so only their outer
        /// half shows. These are the first and last edges of `points`.
        outline: Option<Outline>,
    },
    /// The outer edge of the 3D-model sticks drawn after it: every polygon
    /// stroked as one shape with round joins, so where strokes overlap they
    /// do not darken. The fills drawn over it leave only the outside half.
    Contour {
        polygons: Vec<Vec<Point>>,
        outline: Outline,
    },
    /// A 3D-model wireframe half-bond: a round-capped line in an exact color,
    /// or with `dash` above 0 a dashed one with dashes and gaps that long,
    /// as a crystal's hidden cell edges and bonds leaving the cell are.
    Wire {
        from: Point,
        to: Point,
        width: f32,
        color: [u8; 3],
        dash: f32,
    },
    /// A gradient fill in exact colors: `stops` (offset, color, alpha) run
    /// from `from` to `to`, points in the unit square that `frame` (corner,
    /// x side and y side) maps onto the drawing; a radial one spreads from
    /// `from` out to the circle through `to`. `commands` fill nonzero.
    Gradient {
        commands: Vec<crate::graphics::PathCommand>,
        frame: [Point; 3],
        radial: bool,
        from: [f32; 2],
        to: [f32; 2],
        stops: Vec<(f32, [u8; 3], f32)>,
    },
    /// A soft glow in an exact color: `commands` filled and grown by
    /// `spread`, then blurred with a standard deviation of `blur`, at `alpha`.
    Glow {
        commands: Vec<crate::graphics::PathCommand>,
        color: [u8; 3],
        alpha: f32,
        spread: f32,
        blur: f32,
    },
    /// A 3D model's orbital surface as seen in its view, composited by
    /// depth group from deepest to nearest in exact colours.
    Surface {
        groups: Vec<SurfaceGroup>,
    },
    /// A 3D model's soft background card: a rounded rectangle in exact colors.
    Card {
        lo: Point,
        hi: Point,
        radius: f32,
        fill: [u8; 3],
        outline: Outline,
    },
}
/// An anisotropic ellipsoid's visible principal sections and darker octant.
#[derive(Debug, Clone, PartialEq)]
pub struct EllipsoidSection {
    pub octant: Vec<Point>,
    pub arcs: Vec<Vec<Point>>,
    pub fill: [u8; 3],
    pub color: [u8; 3],
    pub width: f32,
}
/// Where a 3D-model ball meets the balls it overlaps.
#[derive(Debug, Clone, PartialEq)]
pub struct Contact {
    /// The visible part of the ball, outer contours and holes filled
    /// even-odd, drawn in place of the disc. Points on the disc's rim are
    /// joined by its arc.
    pub region: Vec<Vec<Point>>,
    /// The visible runs of the rim, outlined in place of the whole circle.
    pub rim: Vec<Vec<Point>>,
    /// Where it meets balls drawn before it, outlined.
    pub seams: Vec<Vec<Point>>,
}
impl std::hash::Hash for Contact {
    /// Every coordinate's bits, cheaper than its `Debug` text for a cache key.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let point = |p: Point, state: &mut H| {
            p.x.to_bits().hash(state);
            p.y.to_bits().hash(state);
        };
        for line in [&self.region, &self.rim, &self.seams] {
            for run in line {
                run.iter().for_each(|p| point(*p, state));
                u32::MAX.hash(state);
            }
        }
    }
}
/// An exact, translucent stroke around a 3D-model shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outline {
    pub color: [u8; 3],
    pub alpha: f32,
    pub width: f32,
}
/// A surface depth layer, composited as a whole at `alpha`. Opaque fills
/// and their clipped shading tones precede mesh lines and outline runs.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceGroup {
    pub alpha: f32,
    pub fills: Vec<SurfaceFill>,
    pub strokes: Vec<SurfaceStroke>,
}
impl SurfaceGroup {
    /// At most 0.000061 drawing units of adjustment, below the curve fitting
    /// tolerance. Keep the low bits stable when a cached path moves between
    /// regions with different floating-point precision.
    pub(crate) fn align_to_grid(&mut self, origin: Point) {
        let snap = |v: f32| (v * 8192.).round_ties_even() / 8192.;
        self.map_points(|p| Point::new(snap(p.x - origin.x), snap(p.y - origin.y)));
    }

    pub(crate) fn map_points(&mut self, f: impl Fn(Point) -> Point + Copy) {
        let map = |path: &mut [crate::graphics::PathCommand]| {
            for command in path {
                *command = command.map(f);
            }
        };
        for fill in &mut self.fills {
            map(&mut fill.region);
            for (path, _) in &mut fill.tones {
                map(path);
            }
        }
        for stroke in &mut self.strokes {
            map(&mut stroke.paths);
        }
    }
}
/// A surface phase's nonzero-filled region and nested shading tones. Each
/// tone is clipped to `region`, so its fitted curve cannot spill past it.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceFill {
    pub region: Vec<crate::graphics::PathCommand>,
    pub color: [u8; 3],
    pub tones: Vec<(Vec<crate::graphics::PathCommand>, [u8; 3])>,
    /// Orbital lobe sign (`Some(true)` = `+`, `Some(false)` = `−`), or `None`
    /// for non-phase surfaces such as mapped ESP or legacy RSF2 snapshots.
    pub phase: Option<bool>,
}
/// Surface mesh lines or silhouette runs with an exact stroke paint.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceStroke {
    pub paths: Vec<crate::graphics::PathCommand>,
    pub outline: Outline,
    /// Orbital lobe sign for mesh lines (`Some(true)` = `+`, `Some(false)` = `−`),
    /// or `None` for silhouette rims and legacy RSF2 snapshots.
    pub phase: Option<bool>,
}
fn visible(a: &Atom, doc: &Document) -> bool {
    crate::atom_labels::visible(a, doc)
}

/// Whether this atom's label ink trims its bonds: shown under rear opacity,
/// with a visible element label or abbreviation. A charge beside an implicit
/// carbon does not trim bonds.
pub(crate) fn label_trims_bonds(
    atom: &Atom,
    doc: &Document,
    opacity: Option<&crate::rear_opacity::Paint>,
) -> bool {
    label_trims_bonds_with(atom, doc, opacity, || visible(atom, doc))
}

fn bond_label_boxes(
    faces: &FaceIndex<'_>,
    atom: &Atom,
    opacity: Option<&crate::rear_opacity::Paint>,
) -> Vec<(Point, Point)> {
    let doc = faces.doc();
    if label_trims_bonds_with(atom, doc, opacity, || faces.graph().visible(atom)) {
        atom_label_ink_boxes(atom, doc)
    } else {
        vec![]
    }
}

pub(crate) fn measured_side_rail(
    faces: &FaceIndex<'_>,
    bond: &Bond,
    opacity: Option<&crate::rear_opacity::Paint>,
) -> Option<Option<projected_bonds::RailDepth>> {
    labelled_side_rail(faces, bond, |atom| {
        bond_label_boxes(faces, atom, opacity).into()
    })
}

fn label_trims_bonds_with(
    atom: &Atom,
    doc: &Document,
    opacity: Option<&crate::rear_opacity::Paint>,
    shown: impl FnOnce() -> bool,
) -> bool {
    opacity.is_none_or(|paint| paint.atom(atom.id) > 0.)
        && (shown() || doc.abbreviation(atom.id).is_some())
}

/// Label bounds in a document prepared with [`Document::abbreviation_render_copy`].
pub fn atom_label_bounds(a: &Atom, doc: &Document) -> Option<(Point, Point)> {
    text_bounds(&atom_label(a, doc))
}

/// Ink extents for persistent label backgrounds, excluding font line padding.
/// Pass a document prepared with [`Document::abbreviation_render_copy`].
pub fn atom_label_ink_bounds(a: &Atom, doc: &Document) -> Option<(Point, Point)> {
    ink_bounds(&atom_label(a, doc))
}

fn ink_bounds(runs: &[Primitive]) -> Option<(Point, Point)> {
    label_ink_boxes(runs)
        .into_iter()
        .reduce(|(lo, hi), (a, b)| {
            (
                Point::new(lo.x.min(a.x), lo.y.min(a.y)),
                Point::new(hi.x.max(b.x), hi.y.max(b.y)),
            )
        })
}

/// Visible atom-label and owned-indicator ink for a reaction participant.
/// Atom maps, numbers and stereo labels are separate renderer primitives and
/// must be included when spacing a participant beside another molecule.
pub fn participant_label_ink_boxes(doc: &Document, atoms: &[u64]) -> Vec<(Point, Point)> {
    let drawn = doc.abbreviation_render_copy();
    let doc = drawn.as_ref();
    let grouped = haptic::label_view(doc);
    let isotopes = HydrogenIsotopeLabels::new(&grouped);
    let mut ink: Vec<_> = atoms
        .iter()
        .filter_map(|id| grouped.atom(*id))
        .flat_map(|atom| {
            label_ink_boxes(&atom_label_shown(atom, &grouped, &isotopes, || {
                visible(atom, &grouped)
            }))
        })
        .collect();
    ink.extend(participant_indicator_ink_boxes(&grouped, atoms));
    ink
}

/// Owned number, mapping and stereo decoration boxes, separate from the
/// primary atom glyph. Fitted cycle routes keep their passive caches out of
/// source parameterization while still checking their displayed ink.
pub(crate) fn participant_indicator_ink_boxes(
    doc: &Document,
    atoms: &[u64],
) -> Vec<(Point, Point)> {
    let mut ink = vec![];
    for indicator in crate::atom_labels::indicators_with_geometry(doc, doc) {
        if indicator.owner.selected(atoms) && indicator.owner.drawn(doc) {
            ink.extend(label_ink_boxes(&indicator.primitives()));
        }
    }
    ink
}

/// The atom owning a visible label, including its hydrogens, isotope and charge.
/// Keep this separate from geometric nearest-atom searches used for bond growth.
pub fn atom_label_hit(doc: &Document, point: Point, radius: f32) -> Option<u64> {
    atom_label_hit_where(doc, point, radius, |_| true)
}

/// Label picking with candidate filtering before overlapping labels compete.
/// This lets clipped drawing scopes reject hidden ink without masking labels
/// beneath it. The predicate is called only after the conservative reach cull.
pub fn atom_label_hit_where(
    doc: &Document,
    point: Point,
    radius: f32,
    allowed: impl Fn(u64) -> bool,
) -> Option<u64> {
    let drawn = doc.abbreviation_render_copy();
    let grouped = haptic::label_view(&drawn);
    let doc = grouped.as_ref();
    let reach = LabelReach::new(doc);
    let isotopes = HydrogenIsotopeLabels::new(doc);
    let cells = table::Layout::new(doc);
    let mut best: Option<(bool, f32, u64)> = None;
    // The view appends ring centres, which are not atoms of the drawing.
    for atom in doc.atoms.iter().take(drawn.atoms.len()).rev() {
        // Laying out a label is costly, so skip atoms it cannot reach from.
        let limit = reach.of(atom).map_or(f32::INFINITY, |reach| reach + radius);
        if (atom.position.x - point.x).abs() > limit
            || (atom.position.y - point.y).abs() > limit
            || crate::models3d::hides(doc, atom.id)
            || !allowed(atom.id)
            || !cells.contains(atom.id, point)
        {
            continue;
        }
        // Empty corners between a symbol and its stacked H/isotope/charge
        // must not hide a neighboring atom or bond from pointer targeting.
        let runs = atom_label_shown(atom, doc, &isotopes, || visible(atom, doc));
        if !label_ink_boxes(&runs).into_iter().any(|(lo, hi)| {
            point.x >= lo.x - radius
                && point.x <= hi.x + radius
                && point.y >= lo.y - radius
                && point.y <= hi.y + radius
        }) {
            continue;
        }
        let symbol = isotopes.symbol(atom).unwrap_or(&atom.element);
        let core = group_labels::element_glyph_hit(atom, doc, &runs, symbol, point);
        let distance = (atom.position.x - point.x).powi(2) + (atom.position.y - point.y).powi(2);
        if best.is_none_or(|(old_core, old_distance, _)| {
            core && !old_core || core == old_core && distance < old_distance
        }) {
            best = Some((core, distance, atom.id));
        }
    }
    best.map(|(_, _, id)| id)
}

/// Geometric nearest-atom searches also accept a collapsed label's full text
/// box. Cull it with the same conservative glyph/advance reach before laying
/// it out; retain the exact box, margin and reverse group-order hit priority.
pub(crate) fn abbreviation_label_hit(doc: &Document, point: Point, radius: f32) -> Option<u64> {
    abbreviation_label_hit_where(doc, point, radius, |_| true)
}

pub(crate) fn abbreviation_label_hit_where(
    doc: &Document,
    point: Point,
    radius: f32,
    allowed: impl Fn(u64) -> bool,
) -> Option<u64> {
    if doc.abbreviations.is_empty() {
        return None;
    }
    let drawn = doc.abbreviation_render_copy();
    abbreviation_label_hit_prepared_where(&drawn, point, radius, allowed)
}

/// Label picking in an already prepared render view.
pub(crate) fn abbreviation_label_hit_prepared(
    doc: &Document,
    point: Point,
    radius: f32,
) -> Option<u64> {
    abbreviation_label_hit_prepared_where(doc, point, radius, |_| true)
}

fn abbreviation_label_hit_prepared_where(
    doc: &Document,
    point: Point,
    radius: f32,
    allowed: impl Fn(u64) -> bool,
) -> Option<u64> {
    abbreviation_label_hit_prepared_in(doc, point, radius, |id, _, _| allowed(id))
}

pub(crate) fn abbreviation_label_hit_in(
    doc: &Document,
    point: Point,
    radius: f32,
    bounds: impl Fn(u64, Point, Point) -> bool,
) -> Option<u64> {
    if doc.abbreviations.is_empty() {
        return None;
    }
    let drawn = doc.abbreviation_render_copy();
    abbreviation_label_hit_prepared_in(&drawn, point, radius, bounds)
}

fn abbreviation_label_hit_prepared_in(
    doc: &Document,
    point: Point,
    radius: f32,
    bounds: impl Fn(u64, Point, Point) -> bool,
) -> Option<u64> {
    let reach = LabelReach::new(doc);
    let cells = table::Layout::new(doc);
    let atoms: std::collections::HashMap<_, _> =
        doc.atoms.iter().rev().map(|atom| (atom.id, atom)).collect();
    doc.abbreviations.iter().rev().find_map(|group| {
        let atom = *atoms.get(&group.anchor)?;
        let limit = reach.of(atom).map_or(f32::INFINITY, |reach| reach + radius);
        if (atom.position.x - point.x).abs() > limit
            || (atom.position.y - point.y).abs() > limit
            || crate::models3d::hides(doc, group.anchor)
            || !cells.contains(group.anchor, point)
        {
            return None;
        }
        let (lo, hi) = atom_label_bounds(atom, doc)?;
        (point.x >= lo.x - radius
            && point.x <= hi.x + radius
            && point.y >= lo.y - radius
            && point.y <= hi.y + radius)
            .then(|| bounds(group.anchor, lo, hi))
            .filter(|allowed| *allowed)
            .map(|_| group.anchor)
    })
}

/// An upper bound on how far an atom's label ink reaches from the atom.
struct LabelReach {
    /// The largest label font size times its fonts' widest glyph (at least
    /// two ems), or `None` when a label font cannot be bounded.
    em: Option<f32>,
    /// The longest text of each group label, by anchor.
    groups: std::collections::HashMap<u64, usize>,
}

impl LabelReach {
    fn new(doc: &Document) -> Self {
        let styles = || {
            doc.atoms
                .iter()
                .filter_map(|atom| atom.text_style.as_ref())
                .chain(
                    doc.abbreviations
                        .iter()
                        .filter_map(|g| g.label_style.as_ref()),
                )
        };
        let size_pt = styles()
            .map(|style| style.size_pt)
            .fold(doc.drawing_style.font_size_pt, f32::max);
        let families: std::collections::BTreeSet<_> = styles()
            .map(|style| style.family.as_str())
            .chain([doc.drawing_style.font_family.as_str()])
            .collect();
        let glyph = families.into_iter().try_fold(2f32, |em, family| {
            Some(em.max(crate::style::label_glyph_reach(family)?))
        });
        let mut groups = std::collections::HashMap::new();
        for group in &doc.abbreviations {
            let longest: &mut usize = groups.entry(group.anchor).or_default();
            *longest = (*longest)
                .max(group.label.len())
                .max(group.reverse_label.len());
        }
        Self {
            em: glyph.map(|glyph| glyph * STYLE.world(size_pt)),
            groups,
        }
    }

    /// Every glyph the label can draw (its symbol, variable or group text,
    /// hydrogens with their count, isotope, charge and radicals) in a row,
    /// plus three ems for a stacked appendage, raised scripts and the
    /// charge's clearance. Byte lengths count at least every character.
    fn of(&self, atom: &Atom) -> Option<f32> {
        let digits = |n: u32| n.checked_ilog10().map_or(1, |d| d as usize + 1);
        let glyphs = atom.element.len()
            + atom.smarts.as_ref().map_or(0, String::len)
            + atom.display.variable.as_ref().map_or(0, String::len)
            + self.groups.get(&atom.id).copied().unwrap_or_default()
            + 1
            + digits(atom.label_h.max(atom.explicit_h))
            + digits(atom.isotope)
            + 1
            + digits(atom.charge.unsigned_abs())
            + usize::from(atom.radical_electrons);
        self.em.map(|em| em * (glyphs + 3) as f32)
    }
}

pub fn atom_label_ink_boxes(a: &Atom, doc: &Document) -> Vec<(Point, Point)> {
    label_ink_boxes(&atom_label(a, doc))
}

/// Full-size label glyphs only (element and H), without the smaller charge,
/// H-count or isotope scripts. A dative too short for a full head trims
/// against these: script metrics vary by platform font and must not shrink
/// or erase a contact.
fn dative_trim_boxes(runs: &[Primitive]) -> Vec<(Point, Point)> {
    fn size(run: &Primitive) -> f32 {
        match run {
            Primitive::Text { size, .. } => *size,
            Primitive::Opacity { primitive, .. } => size(primitive),
            _ => 0.,
        }
    }
    let full = runs.iter().map(size).fold(0., f32::max);
    let core: Vec<_> = runs
        .iter()
        .filter(|run| size(run) > full * 0.9)
        .cloned()
        .collect();
    label_ink_boxes(&core)
}

/// Each label glyph's ink box with the corner radius its outline leaves free.
pub(crate) fn atom_label_ink_shapes(a: &Atom, doc: &Document) -> Vec<((Point, Point), f32)> {
    label_ink_shapes(&atom_label(a, doc))
}

fn label_ink_shapes(runs: &[Primitive]) -> Vec<((Point, Point), f32)> {
    runs.iter()
        .flat_map(|run| match run {
            Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } => crate::style::text_ink_shapes(text, *size, style)
                .into_iter()
                .map(|((lo, hi), radius)| {
                    (
                        (position.offset(lo.x, lo.y), position.offset(hi.x, hi.y)),
                        radius,
                    )
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

fn atom_label(a: &Atom, doc: &Document) -> Vec<Primitive> {
    // Grouping can make a donor terminal. For this early rejection only,
    // ignore outgoing dative bonds in terminal mode. The label view below
    // still counts any contacts that are drawn individually.
    let may_show = || {
        crate::atom_labels::visible_with_degree(a, doc, || {
            let terminal = a.display.carbons.unwrap_or(doc.atom_labels.carbons)
                == crate::atom_labels::Carbons::Terminal;
            doc.bonds
                .iter()
                .filter(|b| b.b == a.id || b.a == a.id && !(terminal && b.is_dative()))
                .take(2)
                .count()
        })
    };
    if a.charge == 0 && doc.abbreviation(a.id).is_none() && !may_show() {
        return vec![];
    }
    LabelInk::new(&haptic::label_view(doc)).runs(a)
}

/// Measures many labels of one [`label_view`], finding its rings only once.
pub struct LabelInk<'d> {
    view: &'d Document,
    isotopes: HydrogenIsotopeLabels<'d>,
}

impl<'d> LabelInk<'d> {
    pub fn new(view: &'d Document) -> Self {
        Self {
            view,
            isotopes: HydrogenIsotopeLabels::new(view),
        }
    }

    pub(crate) fn view(&self) -> &'d Document {
        self.view
    }

    fn runs(&self, a: &Atom) -> Vec<Primitive> {
        // The caller's copy of the atom may predate the view.
        let mut shown = std::borrow::Cow::Borrowed(a);
        if a.charge != 0
            && !a.display.center_charge_in_ring
            && self
                .view
                .atom(a.id)
                .is_some_and(|atom| atom.display.center_charge_in_ring)
        {
            shown.to_mut().display.center_charge_in_ring = true;
        }
        let a = shown.as_ref();
        atom_label_shown(a, self.view, &self.isotopes, || visible(a, self.view))
    }

    /// [`atom_label_bounds`]
    pub fn bounds(&self, a: &Atom) -> Option<(Point, Point)> {
        text_bounds(&self.runs(a))
    }

    /// [`atom_label_ink_bounds`]
    pub fn ink_bounds(&self, a: &Atom) -> Option<(Point, Point)> {
        ink_bounds(&self.runs(a))
    }

    /// [`atom_label_ink_boxes`]
    pub fn ink_boxes(&self, a: &Atom) -> Vec<(Point, Point)> {
        label_ink_boxes(&self.runs(a))
    }
}

fn atom_label_shown(
    a: &Atom,
    doc: &Document,
    isotopes: &HydrogenIsotopeLabels,
    shown: impl FnOnce() -> bool,
) -> Vec<Primitive> {
    label_runs(a, doc, ChargeLayout::Automatic, isotopes, shown)
        .into_iter()
        .flat_map(resolve_label_fonts)
        .collect()
}

/// Rendering must use the same fallback face that supplied the ink bounds.
/// Keep the requested family in the document, and split only when glyphs need
/// different faces (for example a custom label mixing Latin and Japanese).
fn resolve_label_fonts(primitive: Primitive) -> Vec<Primitive> {
    let Primitive::Text {
        position,
        text,
        size,
        color,
        style,
    } = primitive
    else {
        return vec![primitive];
    };
    let mut runs = Vec::new();
    let mut x = position.x;
    for c in text.chars() {
        let (family, advance) = crate::style::glyph_metrics(c, &style);
        if let Some(Primitive::Text { text, style, .. }) = runs.last_mut()
            && style.family == family
        {
            text.push(c);
        } else {
            runs.push(Primitive::Text {
                position: Point::new(x, position.y),
                text: c.to_string(),
                size,
                color,
                style: crate::typography::TextStyle {
                    family: family.into(),
                    ..style.clone()
                },
            });
        }
        x += advance * size;
    }
    runs
}

fn atom_label_runs(a: &Atom, doc: &Document) -> Vec<Primitive> {
    atom_label_runs_with_charge_layout(a, doc, ChargeLayout::Automatic)
}

fn atom_label_runs_with_charge_layout(
    a: &Atom,
    doc: &Document,
    charge_layout: ChargeLayout,
) -> Vec<Primitive> {
    label_runs(
        a,
        doc,
        charge_layout,
        &HydrogenIsotopeLabels::new(doc),
        || visible(a, doc),
    )
}

/// `shown`: whether the atom's element label is visible, see [`visible`].
fn label_runs(
    a: &Atom,
    doc: &Document,
    charge_layout: ChargeLayout,
    isotopes: &HydrogenIsotopeLabels,
    shown: impl FnOnce() -> bool,
) -> Vec<Primitive> {
    if !isotopes.atom_visible(a.id) || crate::attachments::hidden(a, doc) {
        return vec![];
    }
    let internal_group = doc.abbreviation(a.id).filter(|group| {
        group.exit.is_none()
            && group.alignment.is_auto()
            && crate::atom_labels::condensed_label(&group.label).is_some()
            && match isotopes.graph() {
                Some(graph) => graph
                    .bonds(a.id)
                    .filter(|(_, bond)| graph.bond_visible(bond.a, bond.b))
                    .count(),
                None => doc
                    .bonds
                    .iter()
                    .filter(|bond| {
                        (bond.a == a.id || bond.b == a.id) && doc.bond_visible(bond.a, bond.b)
                    })
                    .count(),
            } > 1
    });
    if let Some(group) = doc.abbreviation(a.id).filter(|_| internal_group.is_none()) {
        return abbreviation_label_runs(a, doc, isotopes.graph(), group);
    }
    let show_element = internal_group.is_some() || shown();
    if !show_element && a.charge == 0 {
        return vec![];
    }
    let style = internal_group.map_or_else(
        || {
            a.text_style
                .clone()
                .unwrap_or_else(|| doc.drawing_style.text_style())
        },
        |group| group.text_style(doc),
    );
    let text_width = |text: &str, size| crate::style::styled_text_width(text, size, &style);
    let text = |position, content, size| Primitive::Text {
        position,
        text: content,
        size,
        color: style.color.rgb(),
        style: style.clone(),
    };
    let size = STYLE.world(style.size_pt);
    let small = size * 0.7;
    let is_link = doc.generic.links.iter().any(|s| s.atom == a.id);
    let isotope_symbol = isotopes.symbol(a);
    let label = internal_group
        .map(|group| group.label.as_str())
        .or(a.smarts.as_deref())
        .or_else(|| {
            a.display
                .variable
                .as_deref()
                .filter(|_| a.element == "*" || is_link)
        })
        .unwrap_or_else(|| isotope_symbol.unwrap_or(&a.element));
    let scripts = (internal_group.is_none()
        && a.element == "*"
        && a.display.variable.is_some()
        && !doc.generic.owns_label(a.id))
    .then(|| crate::typography::effective_label_runs(&a.display))
    .filter(|runs| {
        !a.display.label_scripts.is_empty()
            || runs
                .iter()
                .any(|(_, script)| *script != crate::typography::Script::Normal)
    });
    // A free text label: its bonds meet the attachment glyph (O in MeO).
    let free_text = internal_group.is_none() && crate::atom_labels::free_text(a, doc);
    let attachment = a.display.label_attachment;
    let condensed = (a.smarts.is_none()
        && (internal_group.is_some() || a.element == "*" || is_link))
        .then(|| crate::atom_labels::condensed_label(label))
        .flatten()
        .filter(|_| !free_text || attachment.is_auto());
    let core_end = condensed.map_or(label.len(), |(core, _)| core.len());
    let layout = scripts
        .as_ref()
        .filter(|_| condensed.is_none() || !a.display.label_scripts.is_empty())
        .map(|scripts| free_label_layout(label, scripts, 0..core_end, &style));
    let normal: String = scripts
        .iter()
        .flatten()
        .filter(|(_, script)| *script == crate::typography::Script::Normal)
        .filter_map(|(range, _)| label.get(range.start..range.end.min(core_end)))
        .collect();
    let source = label;
    let label = condensed.map_or(label, |(core, _)| core);
    let element_width = layout
        .as_ref()
        .map_or_else(|| text_width(label, size), |layout| layout.width);
    let attached = (free_text && condensed.is_none())
        .then(|| crate::atom_labels::attachment_range(a, doc, isotopes.graph(), label))
        .flatten();
    // A generic label meets its single horizontal bond with its near edge.
    let generic_side = (internal_group.is_none() && condensed.is_none())
        .then(|| crate::atom_labels::generic_label_side(a, doc, isotopes.graph()))
        .flatten()
        .or_else(|| {
            (free_text
                && attachment.is_auto()
                && condensed.is_none()
                && attached.is_none()
                && crate::abbreviations::atom_anchor(label, false).is_none()
                && crate::abbreviations::atom_anchor(label, true).is_none())
            .then(|| {
                crate::atom_labels::short_bond_label_side(a, doc, isotopes.graph(), element_width)
            })
            .flatten()
        });
    let centered = match generic_side {
        Some(true) => element_width,
        Some(false) => 0.,
        None => element_width / 2.,
    };
    let anchor_x = attached.map_or(centered, |range| {
        let width = |end: usize| match scripts.as_ref().filter(|_| layout.is_some()) {
            Some(scripts) => free_label_layout(label, scripts, 0..end, &style).width,
            None => text_width(label.get(..end).unwrap_or_default(), size),
        };
        (width(range.start) + width(range.end)) / 2.
    });
    let mut origin = a.position.offset(
        -anchor_x,
        -crate::style::label_vertical_center(
            if layout.is_some() { &normal } else { label },
            size,
            &style,
        ),
    );
    // A short projected X–H bond can disappear under its two labels.
    // Let a terminal H sit toward the outside of the bond. Keep the
    // drawing site, its depth and the attached 3D frame unchanged.
    if a.element == "H"
        && internal_group.is_none()
        && let &[parent] =
            crate::atom_labels::visible_neighbors(a, doc, isotopes.graph()).as_slice()
        && projected_hydrogen(a, parent)
    {
        let style = &doc.drawing_style;
        let length = parent.position.distance(a.position);
        let labels = if isotopes.shown(parent) { 2. } else { 1. };
        let needed = labels * (0.45 * size + style.line_width()) + 5. * style.line_width();
        if length > 0. && length < needed {
            let step = (needed - length).min(size * 0.5) / length;
            origin = origin.offset(
                (a.position.x - parent.position.x) * step,
                (a.position.y - parent.position.y) * step,
            );
        }
    }
    let runs = if show_element {
        if let Some(layout) = layout {
            layout
                .fragments
                .into_iter()
                .map(|run| Primitive::Text {
                    position: origin.offset(run.position.x, run.position.y),
                    text: run.text,
                    size: run.style.size(),
                    color: run.style.color.rgb(),
                    style: run.style,
                })
                .collect()
        } else {
            vec![text(origin, label.to_string(), size)]
        }
    } else {
        vec![]
    };
    let right = origin.x + element_width;
    let mark_y = origin.y;
    let isotope_width = if a.isotope > 0 && isotope_symbol.is_none() {
        text_width(&a.isotope.to_string(), small)
    } else {
        0.0
    };
    let frame = LabelFrame {
        style: &style,
        origin,
        element_width,
        isotope_width,
        size,
        small,
    };
    let mut cursor = LabelCursor {
        runs,
        right,
        mark_y,
    };
    if let Some((core, suffix)) = condensed {
        let layout = scripts
            .as_ref()
            .map(|scripts| free_label_layout(source, scripts, core.len()..source.len(), &style));
        push_condensed_suffix(a, doc, isotopes.graph(), frame, &mut cursor, suffix, layout);
    }
    if internal_group.is_some() {
        return cursor.runs;
    }
    if !is_link {
        push_hydrogens(a, doc, isotopes, frame, &mut cursor, show_element);
    }
    if isotope_symbol.is_none() {
        push_isotope(a, frame, &mut cursor);
    }
    if matches!(charge_layout, ChargeLayout::Omitted) {
        return cursor.runs;
    }
    let suffix_start = cursor.runs.len();
    if !doc.drawing_style.charge_before_radical {
        push_radicals(a, frame, &mut cursor);
    }
    let charge_start = cursor.runs.len();
    if !isotopes.charge_is_centered(a) {
        push_charge(a, frame, &mut cursor);
    }
    let automatic_charge = cursor.runs.len() > charge_start;
    if doc.drawing_style.charge_before_radical {
        push_radicals(a, frame, &mut cursor);
    }
    if matches!(charge_layout, ChargeLayout::Automatic) && show_element && automatic_charge {
        let (core, charge) = cursor.runs.split_at_mut(suffix_start);
        place_automatic_charge(a, doc, isotopes, frame, core, charge);
    }
    cursor.runs
}

/// Source ranges remain unchanged for exchange; only drawn charge glyphs are
/// normalized here. Slicing full-label runs preserves the count exception.
fn free_label_layout(
    label: &str,
    scripts: &[(std::ops::Range<usize>, crate::typography::Script)],
    range: std::ops::Range<usize>,
    style: &crate::typography::TextStyle,
) -> crate::typography::Layout {
    use crate::typography::{Script, TextFormat, TextSpan, TextStyle};
    let style = TextStyle {
        formula: false,
        script: Script::Normal,
        ..style.clone()
    };
    // Formula inference identifies the optional charge separator, even when
    // manual formatting raises a larger span. Other raised spaces are literal.
    let charge_space = crate::typography::label_runs(label)
        .last()
        .filter(|(_, script)| *script == Script::Superscript)
        .and_then(|(source, _)| {
            label
                .get(source.clone())
                .is_some_and(|text| text.starts_with(' '))
                .then_some(source.start)
        });
    let mut drawn = String::new();
    let mut spans = vec![];
    for (source, script) in scripts {
        let start = source.start.max(range.start);
        let end = source.end.min(range.end);
        let Some(content) = (start < end).then(|| label.get(start..end)).flatten() else {
            continue;
        };
        let drawn_start = drawn.len();
        for (offset, c) in content.char_indices() {
            if *script == Script::Superscript {
                match c {
                    ' ' if charge_space == Some(start + offset) => continue,
                    '-' | '⁻' => drawn.push('−'),
                    '⁺' => drawn.push('+'),
                    _ => drawn.push(c),
                }
            } else {
                drawn.push(c);
            }
        }
        if *script != Script::Normal && drawn_start < drawn.len() {
            spans.push(TextSpan {
                start: drawn_start,
                end: drawn.len(),
                style: TextStyle {
                    script: *script,
                    ..style.clone()
                },
            });
        }
    }
    let normal_size = STYLE.world(style.size_pt);
    let mut layout = crate::typography::layout(
        &drawn,
        &TextFormat {
            style,
            spans,
            ..Default::default()
        },
    );
    // layout reserves a superscript top margin; anchor the normal glyphs at
    // the same vertical position as the previous unscripted atom label.
    let normal_y = layout
        .fragments
        .iter()
        .find(|run| run.style.script == Script::Normal)
        .map_or_else(
            || {
                if layout
                    .fragments
                    .iter()
                    .any(|run| run.style.script == Script::Superscript)
                {
                    normal_size * 0.3
                } else {
                    0.
                }
            },
            |run| run.position.y,
        );
    for run in &mut layout.fragments {
        run.position.y -= normal_y;
    }
    layout
}

/// A contracted abbreviation: the whole label is laid out as formula text
/// and anchored on its attachment glyph for the group's alignment.
fn abbreviation_label_runs(
    a: &Atom,
    doc: &Document,
    graph: Option<&graph::Graph<'_>>,
    group: &crate::abbreviations::Abbreviation,
) -> Vec<Primitive> {
    let style = crate::typography::TextStyle {
        formula: true,
        ..group.text_style(doc)
    };
    let content = group.text_in(doc, graph);
    let size = STYLE.world(style.size_pt);
    // A hyphen inside a name (2-Py, Indol-1-yl) is a separator, not a charge.
    let spans = content
        .char_indices()
        .zip(content.chars().skip(1))
        .filter(|&((_, c), next)| c == '-' && next.is_alphanumeric())
        .map(|((start, _), _)| crate::typography::TextSpan {
            start,
            end: start + 1,
            style: crate::typography::TextStyle {
                formula: false,
                ..style.clone()
            },
        })
        .collect();
    let format = crate::typography::TextFormat {
        style: style.clone(),
        spans,
        ..Default::default()
    };
    let layout = crate::typography::layout(content, &format);
    let range = crate::abbreviations::anchor_range(content, group.faces_left_in(doc, graph));
    let before =
        crate::typography::layout(content.get(..range.start).unwrap_or_default(), &format).width;
    let through =
        crate::typography::layout(content.get(..range.end).unwrap_or_default(), &format).width;
    let anchor_x = (before + through) / 2.;
    let origin = a.position.offset(
        if group.exit.is_some() && group.alignment.is_auto()
            || matches!(
                group.alignment,
                crate::abbreviations::LabelAlignment::Center
                    | crate::abbreviations::LabelAlignment::Above
            )
        {
            -layout.width / 2.
        } else {
            -anchor_x
        },
        if group.alignment == crate::abbreviations::LabelAlignment::Above {
            -layout.height - size * 0.35
        } else {
            -crate::style::label_vertical_center(
                content.get(range.clone()).unwrap_or(content),
                size,
                &style,
            )
        },
    );
    layout
        .fragments
        .into_iter()
        .map(|run| Primitive::Text {
            position: origin.offset(run.position.x, run.position.y),
            text: run.text,
            size: run.style.size(),
            color: run.style.color.rgb(),
            style: run.style,
        })
        .collect()
}

/// Read-only placement of an element label, shared by its appendage
/// stages. It borrows the label style, so building it clones nothing.
#[derive(Clone, Copy)]
struct LabelFrame<'s> {
    style: &'s crate::typography::TextStyle,
    origin: Point,
    element_width: f32,
    isotope_width: f32,
    size: f32,
    small: f32,
}
impl LabelFrame<'_> {
    fn text_width(&self, text: &str, size: f32) -> f32 {
        crate::style::styled_text_width(text, size, self.style)
    }
    fn text(&self, position: Point, content: String, size: f32) -> Primitive {
        Primitive::Text {
            position,
            text: content,
            size,
            color: self.style.color.rgb(),
            style: self.style.clone(),
        }
    }
}

/// The runs placed so far, and where the next charge or radical goes.
struct LabelCursor {
    runs: Vec<Primitive>,
    right: f32,
    mark_y: f32,
}

/// The suffix of a condensed label (Me in NMe), inline or stacked.
fn push_condensed_suffix(
    a: &Atom,
    doc: &Document,
    graph: Option<&graph::Graph<'_>>,
    frame: LabelFrame<'_>,
    cursor: &mut LabelCursor,
    suffix: &str,
    layout: Option<crate::typography::Layout>,
) {
    let LabelFrame {
        style,
        origin,
        element_width,
        isotope_width,
        size,
        ..
    } = frame;
    let layout = layout.unwrap_or_else(|| {
        crate::typography::layout(
            suffix,
            &crate::typography::TextFormat {
                style: crate::typography::TextStyle {
                    formula: true,
                    ..style.clone()
                },
                ..Default::default()
            },
        )
    });
    let mut parts: Vec<_> = layout
        .fragments
        .into_iter()
        .map(|run| Primitive::Text {
            position: run.position,
            text: run.text,
            size: run.style.size(),
            color: run.style.color.rgb(),
            style: run.style,
        })
        .collect();
    let side = crate::atom_labels::appendage_position(a, doc, graph);
    place_appendage(
        &cursor.runs,
        &mut parts,
        (origin, element_width),
        (layout.width, isotope_width),
        size,
        side,
    );
    cursor.runs.extend(parts);
    if side == crate::atom_labels::HydrogenPosition::Right {
        cursor.right += layout.width;
    }
}

/// Attached hydrogens with their count, inline or stacked, in their own ink.
fn push_hydrogens(
    a: &Atom,
    doc: &Document,
    isotopes: &HydrogenIsotopeLabels,
    frame: LabelFrame<'_>,
    cursor: &mut LabelCursor,
    show_element: bool,
) {
    let LabelFrame {
        origin,
        element_width,
        isotope_width,
        size,
        small,
        ..
    } = frame;
    let label_h = if a.no_implicit {
        a.explicit_h
    } else {
        a.label_h.max(a.explicit_h)
    };
    if show_element && a.element != "H" && label_h > 0 && crate::atom_labels::hydrogens(a, doc) {
        let count = if label_h > 1 {
            label_h.to_string()
        } else {
            String::new()
        };
        let h_width = frame.text_width("H", size);
        let width = h_width + frame.text_width(&count, small);
        use crate::atom_labels::HydrogenPosition as H;
        let mut position = crate::atom_labels::appendage_position(a, doc, isotopes.graph());
        let mut parts = vec![frame.text(Point::default(), "H".into(), size)];
        if !count.is_empty() {
            parts.push(frame.text(Point::new(h_width, size * 0.40), count, small));
        }
        if let Some(hydrogen_color) = a.display.hydrogen_color {
            for part in &mut parts {
                if let Primitive::Text { color, style, .. } = part {
                    *color = hydrogen_color.rgb();
                    style.color = hydrogen_color;
                }
            }
        }
        let place = |position| {
            let mut parts = parts.clone();
            place_appendage(
                &cursor.runs,
                &mut parts,
                (origin, element_width),
                (width, isotope_width),
                size,
                position,
            );
            parts
        };
        let mut parts = place(position);
        // Keep the bond-based side unless its ink meets a nearby label or
        // charge; a replacement must also stay off unrelated bonds.
        if a.display.hydrogen_position == H::Auto
            && let Some(labels) = nearby_label_ink(a, doc, isotopes, size)
            && !clear_of(&parts, &labels, &[], size)
        {
            let bonds = unrelated_bonds(a, doc);
            let mut reserved = labels;
            reserved.extend(nearby_mark_ink(a, doc, size).unwrap_or_default());
            if let Some((side, placed)) =
                crate::atom_labels::appendage_alternatives(a, doc, isotopes.graph())
                    .into_iter()
                    .filter(|side| *side != position)
                    .map(|side| (side, place(side)))
                    .find(|(_, placed)| clear_of(placed, &reserved, &bonds, size))
            {
                position = side;
                parts = placed;
            }
        }
        if matches!(position, H::Above | H::Below) {
            if let Some(Primitive::Text { position, .. }) = parts.first() {
                cursor.mark_y = position.y;
            }
            cursor.right = origin.x + width;
        }
        cursor.runs.extend(parts);
        if position == H::Right {
            cursor.right += width;
        }
    }
}

thread_local! {
    /// Set while measuring neighboring labels for hydrogen placement, so their
    /// own automatic hydrogens keep the bond-based side instead of recursing.
    static MEASURING_NEARBY_LABELS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Reach of the nearby labels and marks that automatic hydrogens avoid.
fn nearby(a: &Atom, other: &Atom, size: f32) -> bool {
    a.position.distance(other.position) < size * 5.
}

/// Measure other labels or marks, or `None` while already measuring, so
/// neighbors (and marks placed around this label) do not recurse.
fn measuring<T>(measure: impl FnOnce() -> T) -> Option<T> {
    if MEASURING_NEARBY_LABELS.with(|flag| flag.replace(true)) {
        return None;
    }
    let measured = measure();
    MEASURING_NEARBY_LABELS.with(|flag| flag.set(false));
    Some(measured)
}

/// Ink of other atoms' labels and charges near `a` (for example an unbonded
/// metal's 3+).
fn nearby_label_ink(
    a: &Atom,
    doc: &Document,
    isotopes: &HydrogenIsotopeLabels,
    size: f32,
) -> Option<Vec<(Point, Point)>> {
    measuring(|| {
        let others = match isotopes.graph() {
            Some(graph) => graph.near(a.position, size * 5.),
            None => doc.atoms.iter().collect(),
        };
        // Only the nested, automatic runs are independent of the atom
        // asking for space. Keep normal and charge-free runs separate.
        // measuring() stops nested searches before they borrow this cache.
        let mut cache = isotopes.nearby_ink.borrow_mut();
        let mut boxes = Vec::new();
        for other in others
            .into_iter()
            .filter(|other| other.id != a.id && nearby(a, other, size))
            .filter(|other| isotopes.atom_visible(other.id))
        {
            let ink = cache.entry(other.id).or_insert_with(|| {
                label_ink_boxes(&label_runs(
                    other,
                    doc,
                    ChargeLayout::Automatic,
                    isotopes,
                    || isotopes.shown(other),
                ))
            });
            boxes.extend_from_slice(ink);
        }
        boxes
    })
}

/// Extents of the explicit marks on `a` and its nearby atoms.
fn nearby_mark_ink(a: &Atom, doc: &Document, size: f32) -> Option<Vec<(Point, Point)>> {
    measuring(|| {
        doc.atoms
            .iter()
            .filter(|other| !other.marks.is_empty() && nearby(a, other, size))
            .filter(|other| doc.atom_visible(other.id))
            .flat_map(|other| crate::scientific::document_mark_parts(other, doc))
            .filter_map(|part| {
                let pad = part.style.width() * 0.5;
                part.commands
                    .iter()
                    .flat_map(crate::graphics::PathCommand::iter_points)
                    .map(|p| (p, p))
                    .reduce(|(lo, hi), (p, _)| {
                        (
                            Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                            Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                        )
                    })
                    .map(|(lo, hi)| (lo.offset(-pad, -pad), hi.offset(pad, pad)))
            })
            .collect()
    })
}

/// The drawn strokes of visible bonds that do not end at `a`, each with how
/// far its ink reaches beyond the stroke's center line.
fn unrelated_bonds(a: &Atom, doc: &Document) -> Vec<(Point, Point, f32)> {
    let style = &doc.drawing_style;
    let positions: std::collections::HashMap<_, _> = doc
        .atoms
        .iter()
        .map(|atom| (atom.id, atom.position))
        .collect();
    let faces = std::cell::OnceCell::new();
    let faces = || faces.get_or_init(|| FaceIndex::new(doc));
    doc.bonds
        .iter()
        .filter(|b| b.a != a.id && b.b != a.id && doc.bond_visible(b.a, b.b))
        .filter_map(|b| Some((b, *positions.get(&b.a)?, *positions.get(&b.b)?)))
        .flat_map(|(b, p, q)| {
            // Each stroke's start and end offsets along the normal, as
            // `push_bond` and `push_bond_rails` draw them.
            let wavy = b.display == "wavy";
            let strokes = bond_rails(faces(), b);
            let bold = matches!(
                b.display.as_str(),
                "bold" | "wedge" | "hash" | "hashed" | "hollow_wedge"
            ) || b.secondary_display.as_deref() == Some("bold");
            let ink = if bold {
                style.world(style.bold_width_pt) / 2.
            } else if wavy && b.order != 2 {
                // The wave's amplitude.
                style.line_width() * 1.75
            } else {
                style.line_width() / 2.
            };
            strokes.into_iter().filter_map(move |rail| {
                let (first, last) = rail.points(p, q);
                ((last.x - first.x) * (q.x - p.x) + (last.y - first.y) * (q.y - p.y) > 0.)
                    .then_some((first, last, ink))
            })
        })
        .collect()
}

/// Whether ink, padded by a small gap, misses the label boxes and bond strokes.
fn clear_of(
    parts: &[Primitive],
    labels: &[(Point, Point)],
    bonds: &[(Point, Point, f32)],
    size: f32,
) -> bool {
    let gap = size * 0.12;
    label_ink_boxes(parts).into_iter().all(|(lo, hi)| {
        let (lo, hi) = (lo.offset(-gap, -gap), hi.offset(gap, gap));
        labels
            .iter()
            .all(|(a, b)| hi.x <= a.x || lo.x >= b.x || hi.y <= a.y || lo.y >= b.y)
            && !bonds.iter().any(|&(p, q, pad)| {
                let (lo, hi) = (lo.offset(-pad, -pad), hi.offset(pad, pad));
                crate::atom_labels::segment_hits_rect(p, q, lo, hi)
            })
    })
}

/// The mass number, raised before the element symbol.
fn push_isotope(a: &Atom, frame: LabelFrame<'_>, cursor: &mut LabelCursor) {
    let LabelFrame {
        origin,
        size,
        small,
        ..
    } = frame;
    if a.isotope > 0 {
        let isotope = a.isotope.to_string();
        cursor.runs.push(frame.text(
            origin.offset(-frame.text_width(&isotope, small), -size * 0.25),
            isotope,
            small,
        ));
    }
}

/// The printed charge, unless hidden or drawn by an attached charge mark.
fn push_charge(a: &Atom, frame: LabelFrame<'_>, cursor: &mut LabelCursor) {
    let LabelFrame { size, small, .. } = frame;
    if a.charge != 0
        && !a.display.hide_charge
        && !a.marks.iter().any(|m| {
            m.kind.charge()
                && (m.kind != crate::scientific::MarkKind::RadicalIon || a.radical_electrons > 0)
        })
    {
        let amount = if a.charge.unsigned_abs() > 1 {
            a.charge.unsigned_abs().to_string()
        } else {
            String::new()
        };
        let label = format!("{amount}{}", if a.charge > 0 { "+" } else { "−" });
        let width = frame.text_width(&label, small);
        cursor.runs.push(frame.text(
            Point::new(cursor.right, cursor.mark_y - size * 0.25),
            label,
            small,
        ));
        cursor.right += width;
    }
}

/// Unpaired electrons, with a count to distinguish multiple radicals from a lone pair.
fn push_radicals(a: &Atom, frame: LabelFrame<'_>, cursor: &mut LabelCursor) {
    let LabelFrame { size, small, .. } = frame;
    if a.radical_electrons > 0
        && !a.marks.iter().any(|m| {
            m.kind.radical() && (m.kind != crate::scientific::MarkKind::RadicalIon || a.charge != 0)
        })
    {
        let label = if a.radical_electrons == 1 {
            "•".into()
        } else {
            format!("{}•", a.radical_electrons)
        };
        let width = frame.text_width(&label, small);
        cursor.runs.push(frame.text(
            Point::new(cursor.right, cursor.mark_y - size * 0.25),
            label,
            small,
        ));
        cursor.right += width;
    }
}

/// Stack using actual glyph ink, including subscripts, so H₂/Cl₂ clear the core.
/// A stacked appendage shares the core's left edge; its subscript is not centered
/// over the attachment point. Bond clipping consumes these same positioned runs.
fn place_appendage(
    core: &[Primitive],
    parts: &mut [Primitive],
    (origin, core_width): (Point, f32),
    (width, isotope_width): (f32, f32),
    size: f32,
    side: crate::atom_labels::HydrogenPosition,
) {
    use crate::atom_labels::HydrogenPosition as H;
    let ink_y = |runs: &[Primitive]| {
        label_ink_boxes(runs).into_iter().fold(
            (f32::INFINITY, f32::NEG_INFINITY),
            |(top, bottom), (lo, hi)| (top.min(lo.y), bottom.max(hi.y)),
        )
    };
    let x = match side {
        H::Left => origin.x - isotope_width - width,
        H::Above | H::Below => origin.x,
        _ => origin.x + core_width,
    };
    let y = match side {
        H::Above => ink_y(core).0 - ink_y(parts).1 - size * 0.12,
        H::Below => ink_y(core).1 - ink_y(parts).0 + size * 0.12,
        _ => origin.y,
    };
    let y = if y.is_finite() { y } else { origin.y };
    for part in parts {
        if let Primitive::Text { position, .. } = part {
            *position = position.offset(x, y);
        }
    }
}

fn text_bounds(runs: &[Primitive]) -> Option<(Point, Point)> {
    runs.iter()
        .filter_map(|p| match p {
            Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } => Some((
                *position,
                position.offset(crate::style::styled_text_width(text, *size, style), *size),
            )),
            _ => None,
        })
        .reduce(|(lo, hi), (a, b)| {
            (
                Point::new(lo.x.min(a.x), lo.y.min(a.y)),
                Point::new(hi.x.max(b.x), hi.y.max(b.y)),
            )
        })
}

/// Visible text ink from an already rendered scene, without rebuilding its chemistry.
pub fn label_ink_boxes(runs: &[Primitive]) -> Vec<(Point, Point)> {
    fn collect(run: &Primitive, boxes: &mut Vec<(Point, Point)>) {
        match run {
            Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } => boxes.extend(
                crate::style::text_ink_boxes(text, *size, style)
                    .into_iter()
                    .map(|(lo, hi)| (position.offset(lo.x, lo.y), position.offset(hi.x, hi.y))),
            ),
            Primitive::Opacity { alpha, primitive } if *alpha > 0. => collect(primitive, boxes),
            Primitive::MoLevel { primitives, .. } => {
                for run in primitives {
                    collect(run, boxes);
                }
            }
            // The upright box around each turned glyph box.
            Primitive::Rotated {
                pivot,
                angle,
                primitives,
            } => {
                let mut inner = Vec::new();
                for run in primitives {
                    collect(run, &mut inner);
                }
                boxes.extend(inner.into_iter().map(|(lo, hi)| {
                    let corners = [lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)]
                        .map(|p| p.turned(*pivot, *angle));
                    corners[1..]
                        .iter()
                        .fold((corners[0], corners[0]), |(lo, hi), p| {
                            (
                                Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                                Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                            )
                        })
                }));
            }
            _ => {}
        }
    }
    let mut boxes = Vec::new();
    for run in runs {
        collect(run, &mut boxes);
    }
    boxes
}

/// Visible selected extents, including atom labels in the original graph.
pub fn selection_bounds(doc: &Document, ids: &[u64]) -> Option<(Point, Point)> {
    selections_bounds(doc, &[ids.to_vec()]).pop().flatten()
}

/// `selection_bounds` of several disjoint selections, such as the Align menu's
/// units, in one pass over the drawing.
pub fn selections_bounds(doc: &Document, selections: &[Vec<u64>]) -> Vec<Option<(Point, Point)>> {
    selections_bounds_in_axes(doc, selections, None)
}

// A scene pass can measure many disjoint groups, but assigns a visible 3D
// frame to only one owner. Measure shared frames and overlapping links singly.
pub(crate) fn caption_bounds(doc: &Document, groups: &[Vec<u64>]) -> Vec<Option<(Point, Point)>> {
    if groups.is_empty() {
        return Vec::new();
    }
    if groups.len() == 1 {
        return selections_bounds(doc, groups);
    }
    let mut owner = std::collections::HashMap::new();
    let overlap = groups
        .iter()
        .enumerate()
        .any(|(i, ids)| ids.iter().any(|&id| owner.insert(id, i).is_some()));
    let shared = doc.models.iter().any(|model| {
        if model.display == crate::models3d::Display::TwoD {
            return false;
        }
        let mut groups = model
            .linked_ids(doc)
            .into_iter()
            .filter_map(|id| owner.get(&id));
        groups
            .next()
            .is_some_and(|first| groups.any(|group| group != first))
    });
    if overlap || shared {
        groups
            .iter()
            .map(|ids| selection_bounds(doc, ids))
            .collect()
    } else {
        selections_bounds(doc, groups)
    }
}

/// Visible selected ink, with 3D model frames measured separately by the caller.
pub fn selections_ink_bounds(
    doc: &Document,
    selections: &[Vec<u64>],
) -> Vec<Option<(Point, Point)>> {
    selections_bounds_with_indicators(doc, selections, None, true, &[])
}

/// The live drawing's extents in axes turned clockwise about `pivot`.
/// Upright text boxes contribute all four corners; the caller rotates the
/// resulting display frame back, without changing its gesture or document.
pub fn selection_bounds_in_axes(
    doc: &Document,
    ids: &[u64],
    pivot: Point,
    degrees: f32,
) -> Option<(Point, Point)> {
    selections_bounds_in_axes(doc, &[ids.to_vec()], Some((pivot, degrees)))
        .pop()
        .flatten()
}

/// Visible selected drawing extents, including models shown only in 3D but
/// excluding frames shown beside their 2D drawings. Optional axes are turned
/// clockwise about their pivot, as with [`selection_bounds_in_axes`].
pub fn drawing_selection_bounds(
    doc: &Document,
    ids: &[u64],
    axes: Option<(Point, f32)>,
) -> Option<(Point, Point)> {
    drawing_selections_bounds(doc, &[ids.to_vec()], axes)
        .pop()
        .flatten()
}

/// Measure several disjoint drawing selections in a single pass.
pub fn drawing_selections_bounds(
    doc: &Document,
    selections: &[Vec<u64>],
    axes: Option<(Point, f32)>,
) -> Vec<Option<(Point, Point)>> {
    selections_bounds_with_indicators(
        doc,
        selections,
        axes,
        true,
        &[crate::models3d::Display::ThreeD],
    )
}

pub(crate) fn selections_bounds_in_axes(
    doc: &Document,
    selections: &[Vec<u64>],
    axes: Option<(Point, f32)>,
) -> Vec<Option<(Point, Point)>> {
    selections_bounds_with_indicators(
        doc,
        selections,
        axes,
        true,
        &[
            crate::models3d::Display::Both,
            crate::models3d::Display::ThreeD,
        ],
    )
}

pub(crate) fn primary_selections_bounds(
    doc: &Document,
    selections: &[Vec<u64>],
) -> Vec<Option<(Point, Point)>> {
    selections_bounds_with_indicators(
        doc,
        selections,
        None,
        false,
        &[
            crate::models3d::Display::Both,
            crate::models3d::Display::ThreeD,
        ],
    )
}

fn selections_bounds_with_indicators(
    doc: &Document,
    selections: &[Vec<u64>],
    axes: Option<(Point, f32)>,
    indicators: bool,
    model_frames: &[crate::models3d::Display],
) -> Vec<Option<(Point, Point)>> {
    use crate::atom_labels::Owner;
    let drawn = doc.abbreviation_render_copy();
    let doc = drawn.as_ref();
    let owners: std::collections::HashMap<u64, usize> = selections
        .iter()
        .enumerate()
        .flat_map(|(i, ids)| ids.iter().map(move |id| (*id, i)))
        .collect();
    let mut bounds: Vec<Option<(Point, Point)>> = vec![None; selections.len()];
    let axes = axes.map(|(pivot, degrees)| (pivot, (-degrees).to_radians().sin_cos()));
    let mut grow = |id: u64, points: &mut dyn Iterator<Item = Point>| {
        let Some(extent) = owners.get(&id).and_then(|i| bounds.get_mut(*i)) else {
            return;
        };
        let mut add = |p: Point| {
            *extent = Some(match *extent {
                None => (p, p),
                Some((lo, hi)) => (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                ),
            });
        };
        if let Some((pivot, (s, c))) = axes {
            // Every supplied extent may contain upright ink. Its other two
            // corners are essential when measuring in the turned axes.
            let Some((lo, hi)) = points.map(|p| (p, p)).reduce(|(lo, hi), (p, _)| {
                (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            }) else {
                return;
            };
            for p in [lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)] {
                add(Point::new(
                    pivot.x + (p.x - pivot.x) * c - (p.y - pivot.y) * s,
                    pivot.y + (p.x - pivot.x) * s + (p.y - pivot.y) * c,
                ));
            }
        } else {
            for p in points {
                add(p);
            }
        }
    };
    let hidden = crate::models3d::hidden_atom_ids(doc);
    let grouped = haptic::label_view(doc);
    if indicators {
        for label in crate::atom_labels::indicators_with_geometry(&grouped, &grouped) {
            let id = match label.owner {
                Owner::Number(id)
                | Owner::Mapping(id)
                | Owner::AtomStereo(id)
                | Owner::StereoGroup(id) => id,
                Owner::BondStereo(a, b) if owners.get(&a) == owners.get(&b) => a,
                Owner::BondStereo(..) => continue,
            };
            if hidden.contains(&id) {
                continue;
            }
            let corner = label.origin.offset(label.width, label.height);
            grow(id, &mut [label.origin, corner].into_iter());
        }
    }
    // Only selected objects are measured, so one small selection stays cheap.
    for g in doc.graphics.iter().filter(|g| owners.contains_key(&g.id)) {
        if matches!(
            g.kind,
            crate::graphics::GraphicKind::MoDiagram
                | crate::graphics::GraphicKind::EnergyProfile
                | crate::graphics::GraphicKind::PathAnimation
        ) {
            for corner in g.frame_corners() {
                grow(g.id, &mut std::iter::once(corner));
            }
        } else {
            let (lo, hi) = g.bounds_with_text_style(&doc.drawing_style.text_style());
            grow(g.id, &mut [lo, hi].into_iter());
        }
    }
    // A moved repeat label counts with its bracket. Automatic labels keep the
    // measurement older drawings were laid out with.
    for unit in doc
        .generic
        .repeats
        .iter()
        .filter(|u| u.label_offset.is_some())
    {
        if let Some(id) = unit.bracket.filter(|id| owners.contains_key(id))
            && let Some((lo, hi)) = unit.label_box(doc)
        {
            grow(id, &mut [lo, hi].into_iter());
        }
    }
    for model in doc
        .models
        .iter()
        .filter(|m| model_frames.contains(&m.display))
    {
        if let Some(id) = model
            .linked_ids(doc)
            .into_iter()
            .find(|id| owners.contains_key(id))
            && let Some(corners) = crate::models3d::frame_corners(doc, model)
        {
            grow(id, &mut corners.into_iter());
            // The model's panels and their captions count with it.
            for (small, caption) in crate::models3d::panels(doc, model) {
                if let Some(corners) = crate::models3d::frame_corners(doc, &small) {
                    grow(id, &mut corners.into_iter());
                }
                let (lo, hi) = self::bounds(std::slice::from_ref(&caption));
                grow(id, &mut [lo, hi].into_iter());
            }
        }
    }
    // A crystal drawn in 2D and wholly in one selection holds its cell box
    // and axis labels too; split across selections, each part is measured
    // alone.
    for model in doc
        .models
        .iter()
        .filter(|m| m.display != crate::models3d::Display::ThreeD && m.cell.is_some())
    {
        let owner = model.atoms.first().and_then(|a| owners.get(&a.id));
        if let Some(id) = model.atoms.first().map(|a| a.id)
            && owner.is_some()
            && model.atoms.iter().all(|a| owners.get(&a.id) == owner)
        {
            let cells = crate::models3d::flat_cells(std::slice::from_ref(model), doc);
            let ink: Vec<_> = [cells.behind, cells.front, cells.above].concat();
            if !ink.is_empty() {
                let (lo, hi) = self::bounds(&ink);
                grow(id, &mut [lo, hi].into_iter());
            }
        }
    }
    let labels = LabelInk::new(&grouped);
    let graph = graph::Graph::new(&grouped);
    let isotopes = HydrogenIsotopeLabels::indexed(&grouped, &graph);
    for atom in grouped.atoms.iter().filter(|a| {
        owners.contains_key(&a.id) && graph.atom_visible(a.id) && !hidden.contains(&a.id)
    }) {
        grow(atom.id, &mut std::iter::once(atom.position));
        for part in crate::scientific::document_mark_parts(atom, &grouped) {
            grow(
                atom.id,
                &mut part
                    .commands
                    .iter()
                    .flat_map(crate::graphics::PathCommand::iter_points),
            );
        }
        if let Some((lo, hi)) = text_bounds(&atom_label_shown(atom, &grouped, &isotopes, || {
            graph.visible(atom)
        })) {
            grow(atom.id, &mut [lo, hi].into_iter());
        }
        if let Some((lo, hi)) = crate::highlights::atom_bounds(&labels, atom) {
            grow(atom.id, &mut [lo, hi].into_iter());
        }
    }
    let mut highlight_joins = None;
    for bond in &doc.bonds {
        if bond.highlight.is_some()
            && doc.bond_drawn(bond.a, bond.b)
            && owners
                .get(&bond.a)
                .is_some_and(|owner| Some(owner) == owners.get(&bond.b))
            && let Some((lo, hi)) = crate::highlights::bond_bounds(
                doc,
                bond,
                highlight_joins.get_or_insert_with(|| crate::bond_joins::Joins::new(doc)),
            )
        {
            grow(bond.a, &mut [lo, hi].into_iter());
        }
    }
    // A glow or disc reaches past its ring's atoms.
    for fill in doc.ring_fills.iter().filter(|f| {
        matches!(
            f.effect,
            crate::ring_fills::RingEffect::Glow | crate::ring_fills::RingEffect::Disc
        )
    }) {
        let owner = fill.atoms.first().and_then(|id| owners.get(id));
        if owner.is_some()
            && fill.atoms.iter().all(|id| owners.get(id) == owner)
            && let Some(paint) = fill.primitive(doc)
            && let Some(&first) = fill.atoms.first()
        {
            let (lo, hi) = crate::scene::bounds(std::slice::from_ref(&paint));
            grow(first, &mut [lo, hi].into_iter());
        }
    }
    let cells = table::Layout::selected_annotations(doc, |id| owners.contains_key(&id));
    for a in doc
        .annotations
        .iter()
        .filter(|a| owners.contains_key(&a.id))
    {
        if let Some(polygon) = cells.as_ref().and_then(|cells| cells.annotation_polygon(a)) {
            grow(a.id, &mut polygon.into_iter());
        } else {
            grow(a.id, &mut a.corners().into_iter());
        }
    }
    for a in doc.arrows.iter().filter(|a| owners.contains_key(&a.id)) {
        let (lo, hi) = a.bounds();
        grow(a.id, &mut [lo, hi].into_iter());
    }
    bounds
}

// Coordination diagrams score their own metal–hydride clearances.
fn projected_hydrogen(h: &Atom, parent: &Atom) -> bool {
    h.element == "H"
        && h.isotope == 0
        && h.charge == 0
        && h.depth != parent.depth
        && parent.element != "H"
        && !crate::joining::coordination_metal_element(&parent.element)
}

// A foreshortened bond to a terminal hydrogen has little room between
// the two glyphs. Keep the same margin for paint and picking.
fn bond_margin(a: &Atom, b: &Atom, faces: &FaceIndex<'_>) -> f32 {
    let style = &faces.doc().drawing_style;
    let margin = style.world(style.margin_width_pt);
    let terminal =
        |h: &Atom, parent: &Atom| projected_hydrogen(h, parent) && faces.graph().degree(h.id) == 1;
    if (terminal(a, b) || terminal(b, a))
        && a.position.distance(b.position) < style.font_size() * 1.35
    {
        margin.min(style.line_width())
    } else {
        margin
    }
}

/// Visible backbone span, with the same label ink and margin as bond rendering.
/// Used by drawing-target picking so hidden label-covered extensions cannot
/// create an initial mechanism-arrow attachment. The document and bond must
/// come from the same prepared abbreviation render view.
pub(crate) fn bond_segment(
    doc: &Document,
    bond: &Bond,
    opacity: Option<&crate::rear_opacity::Paint>,
) -> Option<(Point, Point)> {
    bond_segment_with_faces(&FaceIndex::new(doc), bond, opacity)
}

pub(crate) fn bond_segment_with_faces(
    faces: &FaceIndex<'_>,
    bond: &Bond,
    opacity: Option<&crate::rear_opacity::Paint>,
) -> Option<(Point, Point)> {
    let doc = faces.doc();
    if !doc.bond_visible(bond.a, bond.b) {
        return None;
    }
    let (a, b) = doc.atom(bond.a).zip(doc.atom(bond.b))?;
    let margin = bond_margin(a, b, faces);
    let mut a_boxes = bond_label_boxes(faces, a, opacity);
    let mut b_boxes = bond_label_boxes(faces, b, opacity);
    let mut span = trimmed_span(a.position, b.position, &a_boxes, &b_boxes, margin)?;
    if dative_needs_core(bond, &span) {
        let core = |atom: &Atom, boxes: &[_]| {
            if boxes.is_empty() {
                vec![]
            } else {
                dative_trim_boxes(&atom_label(atom, doc))
            }
        };
        a_boxes = core(a, &a_boxes);
        b_boxes = core(b, &b_boxes);
        span = trimmed_span(a.position, b.position, &a_boxes, &b_boxes, margin)?;
    }
    let span = recover_stereo_span(
        span,
        bond,
        a.position,
        b.position,
        [&a_boxes, &b_boxes],
        &doc.drawing_style,
    );
    let span = if span.along <= 0.1 && rounded_connector(bond) {
        let shapes = |atom: &Atom, boxes: &[_]| {
            if boxes.is_empty() {
                vec![]
            } else {
                atom_label_ink_shapes(atom, doc)
            }
        };
        recover_rounded_span(
            span,
            a.position,
            b.position,
            &shapes(a, &a_boxes),
            &shapes(b, &b_boxes),
            margin,
            doc.drawing_style.line_width() * 0.5,
        )
        .0
    } else {
        span
    };
    if span.along.is_nan() {
        return None;
    }
    // A collapsed plain dative still paints, and picks, its head.
    if span.along <= 0.1 && dative_needs_core(bond, &span) {
        let head = dative_head_length(span.along);
        return Some((span.end.offset(-span.ux * head, -span.uy * head), span.end));
    }
    // Keep bond_frame's existence gate.
    if span.along <= 0.1 {
        return None;
    }
    if bond.order == 2 && !bond.projection && crate::bond_joins::centered_plain_double(faces, bond)
    {
        let shapes = |atom: &Atom, boxes: &[_]| {
            if boxes.is_empty() {
                vec![]
            } else {
                atom_label_ink_shapes(atom, doc)
            }
        };
        let a_shapes = shapes(a, &a_boxes);
        let b_shapes = shapes(b, &b_boxes);
        let mut from = f32::INFINITY;
        let mut to = f32::NEG_INFINITY;
        for (first, last) in centered_double_rails(
            a.position,
            b.position,
            [&a_shapes, &b_shapes],
            &doc.drawing_style,
        )
        .into_iter()
        .flatten()
        {
            let along = |p: Point| (p.x - a.position.x) * span.ux + (p.y - a.position.y) * span.uy;
            from = from.min(along(first));
            to = to.max(along(last));
        }
        return (to - from > 0.1).then(|| {
            (
                a.position.offset(span.ux * from, span.uy * from),
                a.position.offset(span.ux * to, span.uy * to),
            )
        });
    }
    Some((span.start, span.end))
}

/// Plain centered rails and their picking envelope share the same label cuts.
fn centered_double_rails(
    a: Point,
    z: Point,
    [a_shapes, z_shapes]: [&[((Point, Point), f32)]; 2],
    style: &crate::style::DrawingStyle,
) -> [Option<(Point, Point)>; 2] {
    let length = a.distance(z);
    let (ux, uy) = ((z.x - a.x) / length, (z.y - a.y) / length);
    let half = style.bond_length_world * style.bond_spacing_ratio * 0.5;
    let margin = style.world(style.margin_width_pt) + style.line_width() * 0.5;
    let trim = |origin: Point, base: Point, dx, dy, shapes: &[((Point, Point), f32)]| {
        let end = rounded_label_end(origin, dx, dy, shapes, length, margin);
        let mut far = (end.x - origin.x) * dx + (end.y - origin.y) * dy;
        for &((lo, hi), _) in shapes {
            // Label picking owns the unpadded boxes, both at the rail and at
            // its backbone projection. Do not paint into those owned corners.
            for point in [origin, base] {
                let guard = label_box_end(point, dx, dy, (lo, hi), length, [0.; 2], None);
                far = far.max((guard.x - point.x) * dx + (guard.y - point.y) * dy);
            }
        }
        origin.offset(dx * far, dy * far)
    };
    [-half, half].map(|offset| {
        let first = trim(a.offset(-uy * offset, ux * offset), a, ux, uy, a_shapes);
        let last = trim(z.offset(-uy * offset, ux * offset), z, -ux, -uy, z_shapes);
        ((last.x - first.x) * ux + (last.y - first.y) * uy > 0.1).then_some((first, last))
    })
}

/// A label-trimmed segment: its ends, unit direction and visible length.
struct TrimmedSpan {
    start: Point,
    end: Point,
    ux: f32,
    uy: f32,
    along: f32,
}

/// Rectangular ink boxes can consume an entire diagonal O–O connector even
/// when the rounded outlines leave a clear span. Retry only that missing span;
/// ordinary visible bonds retain their existing endpoints exactly.
fn recover_rounded_span(
    span: TrimmedSpan,
    a: Point,
    z: Point,
    a_shapes: &[((Point, Point), f32)],
    z_shapes: &[((Point, Point), f32)],
    margin: f32,
    half_width: f32,
) -> (TrimmedSpan, bool) {
    if !span.along.is_finite() || span.along > 0.1 {
        return (span, false);
    }
    let extent = a_shapes
        .iter()
        .chain(z_shapes)
        .map(|&((lo, hi), _)| (hi.x - lo.x).max(hi.y - lo.y))
        .fold(0f32, f32::max);
    if !a_shapes.iter().chain(z_shapes).any(|(_, radius)| *radius > 0.)
        // Font corner radii use sampled outlines. Keep the conservative boxes
        // when a tiny requested gap or thick stroke leaves no safety band.
        || margin < half_width + extent * 0.1
    {
        return (span, false);
    }
    // Mechanism-arrow picking deliberately prioritizes rectangular label ink.
    // Do not expose a connector that exists only in an unpickable ink-box
    // corner. This repair is for missing margin space, not overlapping ink.
    let a_boxes: Vec<_> = a_shapes.iter().map(|&(bounds, _)| bounds).collect();
    let z_boxes: Vec<_> = z_shapes.iter().map(|&(bounds, _)| bounds).collect();
    let Some(unpadded) = trimmed_span(a, z, &a_boxes, &z_boxes, 0.) else {
        return (span, false);
    };
    if unpadded.along <= half_width * 2. + 0.1 {
        return (span, false);
    }
    let length = a.distance(z);
    let mut start = rounded_label_end(a, span.ux, span.uy, a_shapes, length, margin + half_width);
    let mut end = rounded_label_end(z, -span.ux, -span.uy, z_shapes, length, margin + half_width);
    let projection = |point: Point| (point.x - a.x) * span.ux + (point.y - a.y) * span.uy;
    if projection(start) < projection(unpadded.start) {
        start = unpadded.start;
    }
    if projection(end) > projection(unpadded.end) {
        end = unpadded.end;
    }
    let along = (end.x - start.x) * span.ux + (end.y - start.y) * span.uy;
    (
        TrimmedSpan {
            start,
            end,
            along,
            ..span
        },
        true,
    )
}

fn rounded_connector(bond: &Bond) -> bool {
    !bond.projection
        && (bond.order == 1 && bond.display == "plain"
            || bond.is_dative() && bond.display == "solid")
}

fn rounded_label_end(
    origin: Point,
    ux: f32,
    uy: f32,
    shapes: &[((Point, Point), f32)],
    max: f32,
    margin: f32,
) -> Point {
    let along = |point: Point| (point.x - origin.x) * ux + (point.y - origin.y) * uy;
    let mut far = 0f32;
    for &((lo, hi), radius) in shapes {
        if radius <= 0. || !radius.is_finite() {
            let end = label_box_end(origin, ux, uy, (lo, hi), max, [margin; 2], None);
            far = far.max(along(end));
            continue;
        }
        // Padding the conservative glyph outline by the requested margin is
        // the same rounded rectangle with larger bounds and corner radius.
        let low = lo.offset(-margin, -margin);
        let high = hi.offset(margin, margin);
        let radius = (radius + margin).min((high.x - low.x).min(high.y - low.y) * 0.5);
        let inner_low = low.offset(radius, radius);
        let inner_high = high.offset(-radius, -radius);
        for (a, b) in [
            (
                Point::new(low.x, inner_low.y),
                Point::new(high.x, inner_high.y),
            ),
            (
                Point::new(inner_low.x, low.y),
                Point::new(inner_high.x, high.y),
            ),
        ] {
            let end = label_box_end(origin, ux, uy, (a, b), max, [0.; 2], None);
            far = far.max(along(end));
        }
        // Two central rectangles plus four discs exactly cover the rounded
        // rectangle. Intersect the finite ray with each convex piece.
        for x in [inner_low.x, inner_high.x] {
            for y in [inner_low.y, inner_high.y] {
                let (dx, dy) = (f64::from(x - origin.x), f64::from(y - origin.y));
                let projection = dx * f64::from(ux) + dy * f64::from(uy);
                let perpendicular = dx * f64::from(uy) - dy * f64::from(ux);
                let square = f64::from(radius).powi(2) - perpendicular * perpendicular;
                if square >= 0. {
                    let half = square.sqrt();
                    if projection + half >= 0. && projection - half <= f64::from(max) {
                        far = far.max((projection + half).min(f64::from(max)) as f32);
                    }
                }
            }
        }
    }
    origin.offset(ux * far, uy * far)
}

/// Length remaining after clearing both labels. Layout can reuse the
/// measured ink across candidates without building a full paint scene.
/// This precedes any shortened margins used to rescue very short bonds.
pub fn label_free_span(
    doc: &Document,
    a: &Atom,
    b: &Atom,
    start: &[(Point, Point)],
    end: &[(Point, Point)],
) -> f32 {
    let start = if start.is_empty() || label_trims_bonds(a, doc, None) {
        start
    } else {
        &[]
    };
    let end = if end.is_empty() || label_trims_bonds(b, doc, None) {
        end
    } else {
        &[]
    };
    let margin = doc.drawing_style.world(doc.drawing_style.margin_width_pt);
    trimmed_span(a.position, b.position, start, end, margin).map_or(0., |s| s.along.max(0.))
}

/// Shared trimming arithmetic. Each caller keeps its own visible-span test:
/// bond_frame's `<= 0.1` and bond_segment's `> 0.1` differ for NaN.
fn trimmed_span(
    a: Point,
    z: Point,
    a_boxes: &[(Point, Point)],
    z_boxes: &[(Point, Point)],
    margin: f32,
) -> Option<TrimmedSpan> {
    let length = a.distance(z);
    if length < 0.1 {
        return None;
    }
    let ux = (z.x - a.x) / length;
    let uy = (z.y - a.y) / length;
    let start = label_end(a, ux, uy, a_boxes, length, margin);
    let end = label_end(z, -ux, -uy, z_boxes, length, margin);
    let along = (end.x - start.x) * ux + (end.y - start.y) * uy;
    Some(TrimmedSpan {
        start,
        end,
        ux,
        uy,
        along,
    })
}

pub(crate) fn label_end(
    origin: Point,
    ux: f32,
    uy: f32,
    bounds: &[(Point, Point)],
    max: f32,
    margin: f32,
) -> Point {
    label_end_padded(origin, ux, uy, bounds, max, [margin; 2], None)
}

fn label_end_padded(
    origin: Point,
    ux: f32,
    uy: f32,
    bounds: &[(Point, Point)],
    max: f32,
    padding: [f32; 2],
    slab: Option<f32>,
) -> Point {
    bounds
        .iter()
        .map(|&ink| label_box_end(origin, ux, uy, ink, max, padding, slab))
        .max_by(|a, b| {
            let along = |p: &Point| (p.x - origin.x) * ux + (p.y - origin.y) * uy;
            along(a).total_cmp(&along(b))
        })
        .unwrap_or(origin)
}

fn label_box_end(
    origin: Point,
    ux: f32,
    uy: f32,
    (lo, hi): (Point, Point),
    max: f32,
    [pad_x, pad_y]: [f32; 2],
    slab: Option<f32>,
) -> Point {
    let slab = slab.map(|gap| {
        let [x0, x1] = [lo.x, hi.x].map(|x| (x - origin.x) * ux);
        let [y0, y1] = [lo.y, hi.y].map(|y| (y - origin.y) * uy);
        (
            0.,
            1.,
            x0.min(x1) + y0.min(y1) - gap,
            x0.max(x1) + y0.max(y1) + gap,
        )
    });
    // Intersect the whole segment with the padded label box. A label can
    // extend past the bond midpoint, or sit above its attachment position.
    let mut enter: f32 = 0.;
    let mut exit = max.max(0.);
    for (position, direction, low, high) in [
        (origin.x, ux, lo.x - pad_x, hi.x + pad_x),
        (origin.y, uy, lo.y - pad_y, hi.y + pad_y),
    ]
    .into_iter()
    .chain(slab)
    {
        if direction.abs() < 1e-6 {
            if position < low || position > high {
                return origin;
            }
        } else {
            let first = (low - position) / direction;
            let last = (high - position) / direction;
            enter = enter.max(first.min(last));
            exit = exit.min(first.max(last));
            if enter > exit {
                return origin;
            }
        }
    }
    origin.offset(ux * exit, uy * exit)
}

/// Resolve automatic positioning identically for drawing and repeated-click edits.
pub fn effective_double_position(doc: &Document, bond: &Bond) -> crate::bonds::DoublePosition {
    double_position(&FaceIndex::new(doc), bond)
}
pub(crate) fn double_position(faces: &FaceIndex<'_>, bond: &Bond) -> crate::bonds::DoublePosition {
    use crate::bonds::DoublePosition as P;
    match bond.double_position {
        P::Auto => match automatic_double_side(faces, bond) {
            Some(side) if side < 0. => P::Left,
            Some(_) => P::Right,
            // Keep the bold stroke on the atom-to-atom skeleton. Centering
            // unequal strokes offsets the backbone from its attached bonds.
            None if bond.display == "bold" => P::Right,
            None => P::Center,
        },
        position => position,
    }
}
pub(crate) fn automatic_double_side(faces: &FaceIndex<'_>, bond: &Bond) -> Option<f32> {
    if matches!(bond.order, 2 | 7)
        && let Some(side) = faces.automatic_side(bond)
    {
        return Some(side);
    }
    let center = faces.ring_center(bond.a, bond.b);
    let a = faces.atom(bond.a)?.position;
    let b = faces.atom(bond.b)?.position;
    let Some(center) = center else {
        return chain_double_side(faces, bond, a, b);
    };
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let cross = (center.x - (a.x + b.x) * 0.5) * (-dy) + (center.y - (a.y + b.y) * 0.5) * dx;
    Some(if cross >= 0. { 1. } else { -1. })
}

fn chain_double_side(faces: &FaceIndex<'_>, bond: &Bond, a: Point, b: Point) -> Option<f32> {
    if !matches!(bond.order, 2 | 7)
        || bond.display == "bold"
        || faces.doc().drawing_style.center_chain_double_bonds
    {
        return None;
    }
    for (id, other) in [(bond.a, bond.b), (bond.b, bond.a)] {
        let substituted = faces.graph().bonds(id).any(|(_, neighbor)| {
            let next = if neighbor.a == id {
                neighbor.b
            } else {
                neighbor.a
            };
            neighbor.is_covalent()
                && next != other
                && faces.graph().bond_visible(id, next)
                && faces.atom(next).is_some_and(|atom| atom.element != "H")
        });
        if !substituted {
            let atom = faces.atom(id)?;
            // Check terminal labels before searching attached rings, so a
            // carbonyl never walks its acyclic backbone looking for a ring.
            // ChemDraw offsets skeletal =CH2, but centers terminal heteroatoms
            // and explicitly labelled carbons.
            if atom.element != "C"
                || faces.graph().visible(atom)
                || atom.charge != 0
                || faces.doc().abbreviation(id).is_some()
            {
                return None;
            }
        }
    }
    let side =
        |p: Point, origin: Point| (b.x - a.x) * (p.y - origin.y) - (b.y - a.y) * (p.x - origin.x);
    let mut count: i32 = 0;
    let mut ring_side = 0.;
    let mut any_substituted = false;
    for (id, other, origin) in [(bond.a, bond.b, a), (bond.b, bond.a, b)] {
        for (_, neighbor) in faces.graph().bonds(id) {
            let next = if neighbor.a == id {
                neighbor.b
            } else {
                neighbor.a
            };
            if !neighbor.is_covalent() || next == other || !faces.graph().bond_visible(id, next) {
                continue;
            }
            let Some(atom) = faces.atom(next) else {
                continue;
            };
            if atom.element == "H" {
                continue;
            }
            any_substituted = true;
            let cross = side(atom.position, origin);
            if cross.abs() > 0.001 {
                count += if cross > 0. { 1 } else { -1 };
            }
            // A ring attached at either alkene endpoint takes precedence over
            // the substituent count, including an exocyclic double bond.
            let ring = faces.ring_center(id, next).or_else(|| {
                faces.graph().bonds(next).find_map(|(_, edge)| {
                    let adjacent = if edge.a == next { edge.b } else { edge.a };
                    (adjacent != id)
                        .then(|| faces.ring_center(next, adjacent))
                        .flatten()
                })
            });
            if let Some(center) = ring {
                let cross = side(center, origin);
                if cross.abs() > 0.001 {
                    ring_side += cross.signum();
                }
            }
        }
    }
    if !any_substituted {
        return None;
    }
    Some(if ring_side != 0. {
        ring_side.signum()
    } else if count != 0 {
        count.signum() as f32
    } else {
        // ChemDraw's automatic tie is negative relative to B -> E. CDXML
        // preserves that order as a -> b and keeps the downward-positive y.
        -1.
    })
}

#[cfg(test)]
thread_local! {
    static RING_SEARCH_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Centre of the smallest ring through this edge. A fusion double prefers the
/// richer of the smallest rings on either side.
fn find_ring_center(faces: &FaceIndex<'_>, from: u64, to: u64) -> Option<Point> {
    use std::collections::{HashMap, VecDeque};
    // A terminal endpoint has no alternate path. Carbonyl bonds are queried
    // repeatedly while crowded hydrogen labels avoid nearby bond strokes;
    // walking the whole peptide from the carbon end cannot find a ring.
    if faces.graph().degree(from) < 2 || faces.graph().degree(to) < 2 {
        return None;
    }
    let a = faces.atom(from)?.position;
    let b = faces.atom(to)?.position;
    let cross = |p: Point| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let search = |side: Option<f32>| {
        let mut previous = HashMap::from([(from, from)]);
        let mut queue = VecDeque::from([(from, 0)]);
        while let Some((id, depth)) = queue.pop_front() {
            #[cfg(test)]
            RING_SEARCH_VISITS.with(|count| count.set(count.get() + 1));
            // The opposite-ring search must not walk long acyclic substituents.
            if side.is_some() && depth + 1 >= projected_bonds::MAX_RING {
                continue;
            }
            for (_, b) in faces.graph().bonds(id) {
                if (b.a == from && b.b == to) || (b.a == to && b.b == from) {
                    continue;
                }
                let next = if b.a == id {
                    b.b
                } else if b.b == id {
                    b.a
                } else {
                    continue;
                };
                if previous.contains_key(&next) {
                    continue;
                }
                if next != to
                    && side.is_some_and(|side| {
                        faces
                            .atom(next)
                            .is_none_or(|a| cross(a.position) * side < -0.001)
                    })
                {
                    continue;
                }
                previous.insert(next, id);
                if next == to {
                    let mut path = vec![to];
                    let mut current = to;
                    while current != from {
                        current = *previous.get(&current)?;
                        path.push(current);
                    }
                    return Some(path);
                }
                queue.push_back((next, depth + 1));
            }
        }
        None
    };
    let center = |path: &[u64]| {
        let points: Vec<_> = path
            .iter()
            .filter_map(|id| faces.atom(*id).map(|a| a.position))
            .collect();
        Point::new(
            points.iter().map(|p| p.x).sum::<f32>() / points.len() as f32,
            points.iter().map(|p| p.y).sum::<f32>() / points.len() as f32,
        )
    };
    let path = search(None)?;
    let first = center(&path);
    // Only a fusion double needs the second search. Preserve the old BFS tie
    // order, particularly for two six-membered naphthalene faces.
    if faces.graph().degree(from) < 3
        || faces.graph().degree(to) < 3
        || !faces
            .graph()
            .bonds(from)
            .any(|(_, b)| (b.a == to || b.b == to) && b.order == 2)
    {
        return Some(first);
    }
    let opposite = search(Some(-cross(first).signum()));
    let Some(opposite) = opposite else {
        return Some(first);
    };
    let rank = |path: &[u64]| {
        let doubles = path
            .iter()
            .zip(path.iter().skip(1))
            .filter(|&(from, to)| {
                faces
                    .graph()
                    .bonds(*from)
                    .any(|(_, b)| (b.a == *to || b.b == *to) && matches!(b.order, 2 | 4))
            })
            .count();
        (doubles, path.len() == 6, std::cmp::Reverse(path.len()))
    };
    Some(if rank(&opposite) > rank(&path) {
        center(&opposite)
    } else {
        first
    })
}

/// Drawing primitives with colors in canonical light-canvas bytes; renderers
/// apply the canvas conversion once.
pub fn primitives(doc: &Document) -> Vec<Primitive> {
    if doc.graphics.iter().any(|g| g.table.is_some()) {
        return table::primitives_with_lines(doc, false);
    }
    let flat = crate::models3d::drawn(doc);
    let opacity = crate::rear_opacity::Paint::new(&flat);
    primitives_with_opacity(doc, &flat, &opacity)
}
#[cfg(feature = "canvas-metrics")]
thread_local! {
    /// Complete scene builds, including builds of a retained subdocument.
    pub static SCENE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// [`primitives`] for SVG, PDF and EMF: opaque plain bonds are stroked
/// [`Primitive::Polyline`]s with the same ink, so an editor that changes the
/// stroke width changes every bond, not only the lines drawn as strokes.
pub fn vector_primitives(doc: &Document) -> Vec<Primitive> {
    if doc.graphics.iter().any(|g| g.table.is_some()) {
        return table::primitives_with_lines(doc, true);
    }
    let flat = crate::models3d::drawn(doc);
    let opacity = crate::rear_opacity::Paint::new(&flat);
    primitives_with_tables(
        doc,
        doc,
        &flat,
        &opacity,
        SceneGraphics::default(),
        Resolve::Scene,
        true,
    )
}

/// Paint the selected picture, using the source drawing only for linked plot data.
pub fn selection_primitives(doc: &Document, source: &Document, lines: bool) -> Vec<Primitive> {
    let mut part = doc.clone();
    for graphic in &mut part.graphics {
        if let Some(mo) = &mut graphic.mo {
            // Selection detaches the native copy. Restore this reference on
            // the render-only copy so its orbital pictures can use the model.
            mo.molecule = source
                .graphics
                .iter()
                .find(|original| original.id == graphic.id)
                .and_then(|original| original.mo.as_deref())
                .and_then(|original| original.molecule);
        }
    }
    if part.graphics.iter().any(|graphic| graphic.table.is_some()) {
        return table::primitives_with_options(source, &part, lines, SceneGraphics::default());
    }
    let flat = crate::models3d::drawn(&part);
    let opacity = crate::rear_opacity::Paint::new(&flat);
    primitives_with_tables(
        source,
        &part,
        &flat,
        &opacity,
        SceneGraphics::default(),
        Resolve::Scene,
        lines,
    )
}
/// Drawing primitives using shared rear-opacity paint. `flat` must be
/// [`crate::models3d::drawn`] of this same raw, unmaterialized document, and
/// `opacity` its `rear_opacity::Paint::new`: atoms shown as 3D models are not
/// painted in 2D.
pub fn primitives_with_opacity(
    raw: &Document,
    flat: &Document,
    opacity: &crate::rear_opacity::Paint,
) -> Vec<Primitive> {
    primitives_with_profile_view(raw, flat, opacity, None)
}

/// The still scene with one molecular picture left to the animation overlay.
pub fn primitives_without_profile_picture(raw: &Document, id: u64, state: usize) -> Vec<Primitive> {
    let flat = crate::models3d::drawn(raw);
    let opacity = crate::rear_opacity::Paint::new(&flat);
    primitives_with_profile_view(raw, &flat, &opacity, Some((id, state)))
}

fn primitives_with_profile_view(
    raw: &Document,
    flat: &Document,
    opacity: &crate::rear_opacity::Paint,
    hidden_picture: Option<(u64, usize)>,
) -> Vec<Primitive> {
    if raw.graphics.iter().any(|g| g.table.is_some()) {
        return table::primitives_with_options(
            raw,
            raw,
            false,
            SceneGraphics {
                hidden_picture,
                ..Default::default()
            },
        );
    }
    primitives_with_tables(
        raw,
        raw,
        flat,
        opacity,
        SceneGraphics {
            hidden_picture,
            ..Default::default()
        },
        Resolve::Scene,
        false,
    )
}

fn primitives_in_cell(
    source: &Document,
    doc: &Document,
    backdrop: crate::canvas_theme::FillBackdrop<'_>,
    lines: bool,
    options: SceneGraphics<'_>,
) -> Vec<Primitive> {
    let flat = crate::models3d::drawn(doc);
    let opacity = crate::rear_opacity::Paint::new(&flat);
    primitives_with_tables(
        source,
        doc,
        &flat,
        &opacity,
        options,
        Resolve::SceneOn(backdrop),
        lines,
    )
}

#[derive(Clone, Copy, Default)]
struct SceneGraphics<'a> {
    plots: Option<&'a PlotLayouts>,
    table_ranges: Option<&'a std::cell::RefCell<table::PaintRanges>>,
    tables: Option<&'a std::collections::HashMap<u64, Vec<Primitive>>>,
    hidden_picture: Option<(u64, usize)>,
    figure: Option<(&'a [u64], &'a std::cell::RefCell<Vec<Primitive>>)>,
    shaded: Option<usize>,
    model_range: Option<&'a std::cell::Cell<(usize, usize)>>,
    model_view: Option<(u64, &'a std::cell::Cell<(usize, usize)>)>,
}

impl SceneGraphics<'_> {
    // Record an object's paint at its usual position within the moving band.
    fn paint(self, id: u64, out: &mut Vec<Primitive>, draw: impl FnOnce(&mut Vec<Primitive>)) {
        if let Some((_, moving)) = self.figure.filter(|(ids, _)| ids.contains(&id)) {
            draw(&mut moving.borrow_mut());
        } else {
            let start = out.len();
            draw(out);
            if let Some(ranges) = self.table_ranges
                && self.tables.is_some_and(|tables| tables.contains_key(&id))
            {
                ranges.borrow_mut().insert(id, start..out.len());
            }
        }
    }
}

fn shading_count<'a>(graphics: impl Iterator<Item = &'a crate::graphics::Graphic>) -> usize {
    graphics
        .map(|g| match g.kind {
            crate::graphics::GraphicKind::Orbital(_) => g
                .parts()
                .iter()
                .filter(|part| part.style.effects.shaded)
                .count(),
            _ => usize::from(g.style.effects.shaded),
        })
        .sum()
}

fn primitives_with_tables(
    source: &Document,
    raw: &Document,
    flat: &Document,
    opacity: &crate::rear_opacity::Paint,
    options: SceneGraphics<'_>,
    resolve: Resolve<'_>,
    lines: bool,
) -> Vec<Primitive> {
    #[cfg(feature = "canvas-metrics")]
    SCENE_BUILDS.update(|n| n + 1);
    let cell_text = matches!(&resolve, Resolve::SceneOn(_));
    let (grouped, contacts) = haptic::drawing(flat);
    let flat = grouped.as_ref();
    let inputs = BondInputs::prepare(flat, opacity, resolve);
    let doc = inputs.doc();
    let style = &doc.drawing_style;
    let mut out = vec![];
    let mut graphics: Vec<_> = doc.graphics.iter().collect();
    graphics.sort_by_key(|g| g.layer);
    // All shadings of the drawing share one band budget.
    let shaded = options
        .shaded
        .unwrap_or_else(|| shading_count(graphics.iter().copied()));
    let mut halos = orbital_halos(doc, &graphics, &inputs.labels().runs, opacity);
    let cells = crate::models3d::flat_cells(&raw.models, doc);
    for id in cells.haloed {
        if !halos.contains(id) {
            halos.atoms.push((id, None));
        }
    }
    push_underlays(&mut out, doc, source, &graphics, shaded, opacity, options);
    out.extend(cells.behind);
    let cage = cage_bonds::CageBonds::new(flat, opacity);
    let pass = BondPass::new(&inputs);
    let cage_ink = cage.ink(&pass.faces, opacity);
    let rings = push_ring_strokes(&mut out, doc, opacity, &cage, &cage_ink, &contacts);
    let doc = pass.doc;
    let scene = BondScene {
        lines,
        ..pass.scene(style, &rings, opacity)
    };
    for cage_crossings::Layer {
        bonds,
        junctions,
        rear,
        front,
    } in cage_crossings::layers(doc, &cage, cage_ink, &pass.joins, &rings.crossing_gaps)
    {
        out.extend(rear);
        let bond_paint_start = out.len();
        let mut joined = Joined::default();
        for (bond_index, b) in bonds
            .into_iter()
            .filter_map(|index| doc.bonds.get(index).map(|bond| (index, bond)))
            .filter(|(_, bond)| !cage.contains(bond) && pass.graph().bond_visible(bond.a, bond.b))
        {
            push_bond(scene, &mut out, &mut joined, bond_index, b, None);
        }
        push_junctions(
            &mut out,
            &mut joined,
            junctions,
            &rings.crossing_gaps,
            doc,
            opacity,
        );
        push_joined_outlines(&mut out, joined);
        if opacity.has_visibility() {
            paint_rear_before_front(&mut out, bond_paint_start);
        }
        out.extend(front);
    }
    out.extend(cells.front);
    let runs = &pass.labels.runs;
    push_atom_labels(&mut out, doc, runs, opacity, &halos);
    push_label_halo(&mut out, doc, runs, opacity, &halos.above(None));
    out.extend(cells.above);
    let model_start = out.len();
    crate::models3d::push_models(raw, &mut out, |model, start, end| {
        if let Some((id, range)) = options.model_view
            && model.contains(id)
        {
            range.set((start, end));
        }
    });
    if let Some(range) = options.model_range {
        range.set((model_start, out.len()));
    }
    push_arrows_and_annotations(&mut out, doc, cell_text, options);
    let held: std::collections::HashMap<_, _> = doc
        .graphics
        .iter()
        .filter(|g| g.layer >= 0 && g.text.is_some())
        .filter_map(|g| {
            Some((
                g.text?,
                doc.annotations.iter().find(|a| Some(a.id) == g.text)?,
            ))
        })
        .collect();
    for graphic in graphics.iter().filter(|g| g.layer >= 0) {
        options.paint(graphic.id, &mut out, |out| {
            out.extend(table_graphic_primitive(
                graphic, doc, source, shaded, options,
            ));
        });
        if let Some(text) = graphic.text.and_then(|t| held.get(&t)) {
            options.paint(text.id, &mut out, |out| {
                out.extend(textbox_background(doc, text, cell_text));
                push_annotation(out, text, cell_text)
            });
        }
        if halos.front.contains(&graphic.id) {
            push_label_halo(&mut out, doc, runs, opacity, &halos.above(Some(graphic.id)));
        }
    }
    out
}

fn table_graphic_primitive(
    g: &&crate::graphics::Graphic,
    doc: &Document,
    source: &Document,
    shaded: usize,
    options: SceneGraphics<'_>,
) -> Vec<Primitive> {
    options
        .tables
        .and_then(|tables| tables.get(&g.id))
        .cloned()
        .unwrap_or_else(|| {
            let hidden = options.hidden_picture.filter(|&(id, _)| id == g.id);
            graphic_primitive(
                g,
                doc,
                source,
                shaded,
                hidden.map(|(_, state)| state),
                options.plots,
            )
        })
}

/// Orbitals keep complete lobes. The labels they reach are drawn above the
/// topmost one reaching each, readable inside a paper-colored halo.
fn push_label_halo(
    out: &mut Vec<Primitive>,
    doc: &Document,
    runs: &std::collections::HashMap<u64, Vec<Primitive>>,
    opacity: &crate::rear_opacity::Paint,
    haloed: &[u64],
) {
    let haloed: Vec<_> = haloed.iter().filter_map(|id| doc.atom(*id)).collect();
    let labels: Vec<_> = haloed
        .iter()
        .flat_map(|a| atom_label_parts(doc, runs, opacity, a))
        .collect();
    if labels.is_empty() {
        return;
    }
    // A glyph-shaped halo leaves wide counters (the middle of an O) open;
    // also cover the middle of every glyph's ink box.
    let middles = haloed
        .iter()
        .filter_map(|a| runs.get(&a.id))
        .flat_map(|runs| label_ink_boxes(runs))
        .map(|(lo, hi)| {
            let inset = (hi.x - lo.x).min(hi.y - lo.y) * 0.25;
            let (lo, hi) = (lo.offset(inset, inset), hi.offset(-inset, -inset));
            Primitive::Polygon(vec![lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)])
        });
    out.push(Primitive::Halo {
        radius: crate::scientific::label_halo_radius(),
        primitives: labels.iter().cloned().chain(middles).collect(),
    });
    out.extend(labels);
}

/// Visible labels the orbitals reach; empty without orbitals.
fn orbital_halos(
    doc: &Document,
    graphics: &[&crate::graphics::Graphic],
    labels: &std::collections::HashMap<u64, Vec<Primitive>>,
    opacity: &crate::rear_opacity::Paint,
) -> crate::scientific::OrbitalHalos {
    crate::scientific::orbital_halos(doc, graphics.iter().copied(), |atom| {
        if doc.atom_visible(atom.id) && opacity.atom(atom.id) > 0. {
            labels
                .get(&atom.id)
                .map(|runs| label_ink_boxes(runs))
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    })
}

/// Projection tip orientation is independent of dative donor→acceptor
/// direction. Normalize only a detached render copy, after collecting the
/// chemical labels from the original graph (reversing a dative graph would
/// otherwise change donor hydrogen counts).
fn projection_render_copy(doc: &Document) -> std::borrow::Cow<'_, Document> {
    if doc.bonds.iter().any(|b| b.narrowed_at_acceptor()) {
        let mut painted = doc.clone();
        for bond in &mut painted.bonds {
            if bond.narrowed_at_acceptor() {
                // Unlike Bond::base_display, render normalization strips repeated suffixes.
                bond.display = bond.display.trim_end_matches("_end").into();
                bond.reverse();
            }
        }
        std::borrow::Cow::Owned(painted)
    } else {
        std::borrow::Cow::Borrowed(doc)
    }
}

fn paint_rear_before_front(out: &mut Vec<Primitive>, start: usize) {
    // Every opaque front shape covers its faded base, including differently
    // colored secondary rails; preserve order within each paint pass.
    let (rear, front): (Vec<_>, Vec<_>) = out
        .drain(start..)
        .partition(|part| matches!(part, Primitive::Opacity { .. }));
    out.extend(rear);
    out.extend(front);
}

fn graphic_primitive(
    g: &&crate::graphics::Graphic,
    doc: &Document,
    source: &Document,
    shaded: usize,
    hide_picture: Option<usize>,
    plots: Option<&PlotLayouts>,
) -> Vec<Primitive> {
    if g.path_animation.is_some() {
        return crate::graphics::path_animation::still_primitives(
            g,
            source,
            hide_picture.is_some(),
        );
    }
    let diagram = if let Some(mo) = &g.mo {
        Some(if let Some(plots) = plots {
            crate::graphics::mo_diagram::CachedLayout::draw(
                &mut plots.mo.borrow_mut(),
                mo,
                g,
                &doc.drawing_style,
                source,
            )
        } else {
            mo.draw(g, &doc.drawing_style, source)
        })
    } else if let Some(profile) = &g.energy_profile {
        Some(if let Some(plots) = plots {
            crate::graphics::energy_profile::CachedLayout::draw(
                &mut plots.profiles.borrow_mut(),
                profile,
                g,
                &doc.drawing_style,
                source,
                hide_picture,
            )
        } else {
            match hide_picture {
                Some(state) => {
                    g.energy_profile_scene_without_picture(&doc.drawing_style, source, state)
                }
                None => g.energy_profile_scene(&doc.drawing_style, source),
            }
        })
    } else if g.kind == crate::graphics::GraphicKind::TlcPlate {
        Some((g.parts(), g.tlc_labels(), vec![]))
    } else {
        None
    };
    if let Some((parts, labels, pictures)) = diagram {
        let mut out: Vec<_> = parts
            .into_iter()
            .map(|p| Primitive::Path {
                commands: p.commands,
                style: p.style,
                filled: p.filled,
            })
            .collect();
        for label in labels {
            push_annotation(&mut out, &label, false);
        }
        out.extend(pictures);
        return out
            .into_iter()
            .map(|p| see_through(p, g.style.effects.opacity))
            .collect();
    }
    if g.cycle.is_some() {
        return cycle_primitives(g, doc);
    }
    if g.kind == crate::graphics::GraphicKind::Piece {
        return crate::equipment::placed::painted(g, doc);
    }
    if g.kind == crate::graphics::GraphicKind::Picture {
        vec![Primitive::Picture(Box::new((*g).clone()))]
    } else {
        use crate::{graphics::GraphicStyle, palette::Color};
        let flat = |commands, rgb| Primitive::Path {
            commands,
            style: GraphicStyle {
                stroke: Color::Custom(rgb),
                fill: Some(Color::Custom(rgb)),
                width_pt: 0.,
                ..Default::default()
            },
            filled: true,
        };
        let mut parts: Vec<_> = g
            .shadow_commands()
            .map(|commands| flat(commands, crate::graphics::SHADOW_RGB))
            .into_iter()
            .collect();
        let bands = g.shading_bands(shaded);
        // The color the shape shows: on the dark canvas custom colors arrive
        // pre-flipped, while Ink shades from black as on the light canvas.
        let shade = match g.style.fill.unwrap_or(g.style.stroke) {
            Color::Custom(rgb) => doc.canvas_theme.color(rgb),
            color => color.rgb(),
        };
        let shading = |bands: &[(Vec<Point>, f32)]| -> Vec<Primitive> {
            bands
                .iter()
                .filter_map(|(band, t)| {
                    use crate::graphics::PathCommand::{Close, Line, Move};
                    let (first, rest) = band.split_first()?;
                    let commands = std::iter::once(Move(*first))
                        .chain(rest.iter().map(|p| Line(*p)))
                        .chain([Close])
                        .collect();
                    // Light on either canvas, so a shaded ball still reads as a ball:
                    // the canvas flips every color, so flip the shade first.
                    let rgb = crate::graphics::shade(shade, *t);
                    Some(flat(commands, doc.canvas_theme.color(rgb)))
                })
                .collect()
        };
        parts.extend(shading(&bands));
        let effects = g.style.effects;
        let gradient = g.gradient_area().zip(effects.gradient.zip(g.style.fill));
        if let Some(((commands, frame), (gradient, fill))) = gradient.clone() {
            parts.push(see_through(
                gradient_primitive(commands, frame, gradient, fill, doc),
                effects.opacity,
            ));
        }
        // ChemDraw paints a shadowed outline's inside with paper.
        // A see-through outline stays clear inside.
        let paper = !parts.is_empty()
            && bands.is_empty()
            && gradient.is_none()
            && effects.opacity.is_none()
            && g.style.fill.is_none();
        // A see-through fill fades only the fill; without one, the lines fade.
        let fades_fill = g.style.fill.is_some() && g.closed_shape();
        let text_style = &doc.drawing_style.text_style();
        // Border titles break the outline, never the fill or what is behind.
        let breaks = g.outline_breaks(text_style);
        let orbital = match g.kind {
            crate::graphics::GraphicKind::Orbital(kind) => Some(matches!(
                kind,
                crate::scientific::OrbitalKind::S | crate::scientific::OrbitalKind::Sigma
            )),
            _ => None,
        };
        for (i, p) in g.parts().into_iter().enumerate() {
            // A shaded orbital phase shades each of its lobes, then outlines
            // it; a lobe too detailed for the band budget keeps a flat fill.
            let lobe = orbital
                .filter(|_| p.filled && p.style.effects.shaded)
                .map(|oval| crate::graphics::lobe_shading(&p.commands, oval, shaded))
                .unwrap_or_default();
            if !lobe.is_empty() {
                parts.extend(shading(&lobe));
                parts.push(Primitive::Path {
                    commands: p.commands,
                    style: GraphicStyle {
                        fill: None,
                        ..p.style
                    },
                    filled: false,
                });
                continue;
            }
            let mut style = p.style;
            if i == 0 && paper {
                style.fill = Some(Color::Custom([255; 3]));
            }
            let filled = if i == 0 && (!bands.is_empty() || gradient.is_some()) {
                false
            } else {
                p.filled || i == 0 && paper
            };
            let path = |style, filled| Primitive::Path {
                commands: p.commands.clone(),
                style,
                filled,
            };
            if i == 0 && !breaks.is_empty() {
                let fade = effects.opacity;
                if filled {
                    let mut fill = style.clone();
                    fill.width_pt = 0.;
                    let body = path(fill, true);
                    parts.push(see_through(body, fade.filter(|_| fades_fill)));
                }
                style.fill = None;
                let outline = Primitive::Path {
                    commands: crate::graphics::panel::broken_outline(&p.commands, &breaks),
                    style,
                    filled: false,
                };
                parts.push(see_through(outline, fade.filter(|_| !fades_fill)));
                continue;
            }
            match effects.opacity {
                Some(alpha) if i == 0 && filled && fades_fill => {
                    let mut fill = style.clone();
                    fill.width_pt = 0.;
                    parts.push(see_through(path(fill, true), Some(alpha)));
                    parts.push(path(style, false));
                }
                Some(alpha) if !fades_fill => {
                    parts.push(see_through(path(style, filled), Some(alpha)))
                }
                _ => parts.push(path(style, filled)),
            }
        }
        // A border title reads on the panel's fill as the canvas shows it and
        // on the page around it.
        let canvas = doc.canvas_theme;
        let paper = canvas.background();
        let backing = g.backing(|c| canvas.color(c.rgb()), paper).unwrap_or(paper);
        let on_band = g
            .panel
            .as_ref()
            .is_some_and(|p| p.place == crate::graphics::TitlePlace::Bar);
        parts.extend(
            g.panel_parts(text_style)
                .into_iter()
                .map(|p| Primitive::Path {
                    commands: p.commands,
                    style: p.style,
                    filled: p.filled,
                }),
        );
        // A title on a band reads against the band as the canvas shows it;
        // the renderer then converts the chosen ink back for that canvas.
        let band_ink = || {
            let band = canvas.color(g.style.stroke.rgb());
            let ink = if crate::color_contrast::luminance(band) > 0.45 {
                [0; 3]
            } else {
                [255; 3]
            };
            canvas.color(ink)
        };
        let title = if on_band {
            band_ink()
        } else {
            // Each end of a gradient fill is a surface of its own.
            let mut surfaces = vec![backing, paper];
            if let (Some(gradient), Some(fill)) = (g.style.effects.gradient, g.style.fill) {
                surfaces.extend([gradient.from, fill].map(|c| canvas.color(c.rgb())));
            }
            canvas.color(crate::graphics::panel::border_title_rgb(
                canvas.color(g.style.stroke.rgb()),
                &surfaces,
            ))
        };
        let superscript = g
            .superscript_label(text_style)
            .into_iter()
            .map(|l| (l.style.color.rgb(), l));
        let titles = g.panel_titles(text_style).into_iter().map(|l| (title, l));
        for (color, label) in superscript.chain(titles) {
            parts.push(Primitive::Text {
                position: label.position,
                text: label.text.into(),
                size: label.size,
                color,
                style: label.style,
            });
        }
        parts
    }
}
/// The SVG ID prefix of a drawing's gradient fills, unlike a 3D model's.
pub const GRADIENT_ID: &str = "reshiki-gradient-";
/// How far a glow reaches beyond its shape: the spread and three standard
/// deviations of blur, past which it is invisible.
pub(crate) fn glow_reach(spread: f32, blur: f32) -> f32 {
    spread + 3. * blur
}
/// `commands` glowing in `color` as the canvas shows it.
pub(crate) fn glow_primitive(
    commands: Vec<crate::graphics::PathCommand>,
    color: crate::palette::Color,
    spread: f32,
    blur: f32,
    doc: &Document,
) -> Primitive {
    Primitive::Glow {
        commands,
        color: doc.canvas_theme.color(color.rgb()),
        alpha: GLOW_ALPHA,
        spread,
        blur,
    }
}
/// A glow's strength at its middle, as the plan's soft glow tiles show.
const GLOW_ALPHA: f32 = 0.9;
/// `primitive` at `opacity`, or as it is when opaque.
fn see_through(primitive: Primitive, opacity: Option<f32>) -> Primitive {
    match (opacity, primitive) {
        // Each stroke fades on its own, so overlaps composite as before.
        (Some(_), Primitive::MoLevel { level, primitives }) => Primitive::MoLevel {
            level,
            primitives: (primitives.into_iter())
                .map(|p| see_through(p, opacity))
                .collect(),
        },
        (Some(alpha), primitive) => Primitive::Opacity {
            alpha,
            primitive: Box::new(primitive),
        },
        (None, primitive) => primitive,
    }
}
/// `commands` filled with `gradient` from its start color into `fill`, in
/// the colors the canvas shows them.
pub(crate) fn gradient_primitive(
    commands: Vec<crate::graphics::PathCommand>,
    frame: [Point; 3],
    gradient: crate::graphics::Gradient,
    fill: crate::palette::Color,
    doc: &Document,
) -> Primitive {
    let shown = |c: crate::palette::Color| doc.canvas_theme.color(c.rgb());
    let (from, to) = gradient.ends();
    Primitive::Gradient {
        commands,
        frame,
        radial: gradient.kind == crate::graphics::GradientKind::Radial,
        from,
        to,
        stops: vec![(0., shown(gradient.from), 1.), (1., shown(fill), 1.)],
    }
}
/// The paper a gradient made while drawing starts from: the canvas's, or the
/// other canvas's for an object on a card of the other canvas, in the
/// renderer's canonical bytes.
pub(crate) fn drawn_paper(doc: &Document, id: u64) -> crate::palette::Color {
    let canvas = doc.canvas_theme;
    if doc.on_other_canvas.contains(&id) {
        crate::palette::Color::Custom(canvas.color(canvas.toggled().background()))
    } else {
        crate::graphics::Gradient::PAPER
    }
}
/// A cycle draws only its derived arrows and labels.
fn cycle_primitives(g: &crate::graphics::Graphic, doc: &Document) -> Vec<Primitive> {
    let drawn = crate::cycles::drawn(doc, g);
    let opacity = g.style.effects.opacity;
    let mut out: Vec<Primitive> = drawn
        .arrows
        .iter()
        .flat_map(|a| a.paths())
        .map(|p| Primitive::Path {
            commands: p.commands,
            style: p.style,
            filled: p.filled,
        })
        .collect();
    for (origin, text, format) in drawn.labels {
        for fragment in crate::typography::layout(&text, &format).fragments {
            out.push(Primitive::Text {
                position: origin.offset(fragment.position.x, fragment.position.y),
                text: fragment.text,
                size: fragment.style.size(),
                color: fragment.style.color.rgb(),
                style: fragment.style,
            });
        }
    }
    out.into_iter().map(|p| see_through(p, opacity)).collect()
}
fn push_underlays(
    out: &mut Vec<Primitive>,
    doc: &Document,
    source: &Document,
    graphics: &[&crate::graphics::Graphic],
    shaded: usize,
    opacity: &crate::rear_opacity::Paint,
    options: SceneGraphics<'_>,
) {
    for graphic in graphics.iter().filter(|g| g.layer < 0) {
        options.paint(graphic.id, out, |out| {
            out.extend(table_graphic_primitive(
                graphic, doc, source, shaded, options,
            ));
        });
    }
    for fill in &doc.ring_fills {
        out.extend(opacity.owned_parts(
            doc,
            &fill.atoms,
            fill.primitive(doc).into_iter().collect(),
        ));
    }
    out.extend(crate::highlights::primitives_with_opacity(doc, opacity));
}
/// Aromatic circles and ring arcs, with the crossing gaps they add.
struct RingStrokes {
    arcs: crate::ring_arcs::Arcs,
    circles: Vec<crate::aromatic::Circle>,
    crossing_gaps: Vec<Vec<crate::crossings::Gap>>,
}
impl RingStrokes {
    /// Occlusion uses stored ring geometry without ring ink or crossing gaps,
    /// unlike the scene/picking stage in push_ring_strokes.
    fn without_gaps(doc: &Document) -> Self {
        Self {
            arcs: crate::ring_arcs::render(doc),
            circles: crate::aromatic::circles(doc),
            crossing_gaps: vec![vec![]; doc.bonds.len()],
        }
    }
}
fn push_ring_strokes(
    out: &mut Vec<Primitive>,
    doc: &Document,
    opacity: &crate::rear_opacity::Paint,
    cage: &cage_bonds::CageBonds,
    cage_ink: &cage_bonds::CageInk,
    contacts: &haptic::Contacts,
) -> RingStrokes {
    // Ring knockouts decide crossings with a Paint of the canonical document
    // they cut: its RGB colors can split one ring arc into several pieces, so
    // near the visibility budget only that Paint falls back to opaque. The
    // raw-document Paint still fades ring ink and bond gaps. Built once, for
    // the first ring stroke.
    let ring_paint = std::cell::OnceCell::new();
    let ring_opacity = || ring_paint.get_or_init(|| crate::rear_opacity::Paint::new(doc));
    let arcs = crate::ring_arcs::render_with_opacity(doc, ring_opacity);
    // A partial curve replaces the ring's circle, not its aromatic membership.
    // Retain every ring here so its other edges do not gain fallback dashes.
    let circles = crate::aromatic::circles(doc);
    let mut crossing_gaps = cage_crossings::gaps(doc, opacity, cage, cage_ink);
    let sides = crate::crossings::Sides::new(doc);
    for circle in circles.iter().filter(|c| !arcs.intersects(c)) {
        for part in circle.graphic().parts() {
            let stroke = Primitive::Path {
                commands: part.commands,
                style: part.style,
                filled: part.filled,
            };
            let (stroke, gaps) =
                crate::crossings::ring_stroke_with(doc, circle, stroke, ring_opacity(), &sides);
            out.extend(opacity.owned_parts(doc, &circle.atoms, vec![stroke]));
            for (index, gap) in gaps {
                if let Some(gaps) = crossing_gaps.get_mut(index) {
                    gaps.push(gap);
                }
            }
        }
    }
    for (circle, charge) in crate::aromatic::centered_charges(doc) {
        let style = circle
            .atoms
            .iter()
            .filter_map(|id| doc.atom(*id))
            .find(|atom| atom.charge != 0 && atom.display.center_charge_in_ring)
            .and_then(|atom| atom.text_style.clone())
            .unwrap_or_else(|| doc.drawing_style.text_style());
        let size = STYLE.world(style.size_pt) * 0.7;
        let amount = if charge.unsigned_abs() > 1 {
            charge.unsigned_abs().to_string()
        } else {
            String::new()
        };
        let text = format!("{amount}{}", if charge > 0 { "+" } else { "−" });
        let boxes = crate::style::text_ink_boxes(&text, size, &style);
        let left = boxes
            .iter()
            .map(|(lo, _)| lo.x)
            .fold(f32::INFINITY, f32::min);
        let right = boxes
            .iter()
            .map(|(_, hi)| hi.x)
            .fold(f32::NEG_INFINITY, f32::max);
        let shift = circle
            .atoms
            .iter()
            .find_map(|id| contacts.get(id))
            .map_or_else(Point::default, |&contact| {
                haptic::charge_offset(&circle, contact)
            });
        let position = circle.center.offset(
            shift.x - (left + right) * 0.5,
            shift.y - crate::style::label_vertical_center(&text, size, &style),
        );
        let sign = Primitive::Text {
            position,
            text,
            size,
            color: style.color.rgb(),
            style,
        };
        out.extend(opacity.owned_parts(doc, &circle.atoms, vec![sign]));
    }
    for (primitive, ids) in arcs.primitives.iter().zip(&arcs.owners) {
        out.extend(opacity.owned_parts(doc, ids, vec![primitive.clone()]));
    }
    for (index, gap) in &arcs.crossings {
        if let Some(gaps) = crossing_gaps.get_mut(*index) {
            gaps.push(*gap);
        }
    }
    RingStrokes {
        arcs,
        circles,
        crossing_gaps,
    }
}
/// Label runs per atom and the ink boxes that trim its bonds.
struct AtomLabels {
    runs: std::collections::HashMap<u64, Vec<Primitive>>,
    bounds: std::collections::HashMap<u64, Vec<(Point, Point)>>,
}
fn collect_atom_labels(doc: &Document, opacity: &crate::rear_opacity::Paint) -> AtomLabels {
    let graph = graph::Graph::new(doc);
    let isotopes = HydrogenIsotopeLabels::indexed(doc, &graph);
    let labels: std::collections::HashMap<_, _> = doc
        .atoms
        .iter()
        .map(|a| {
            (
                a.id,
                atom_label_shown(a, doc, &isotopes, || graph.visible(a)),
            )
        })
        .collect();
    let label_bounds: std::collections::HashMap<_, _> = labels
        .iter()
        .map(|(id, runs)| {
            // A charge beside an implicit carbon must not shorten its bonds.
            let bounds = graph
                .atom(*id)
                .filter(|a| label_trims_bonds_with(a, doc, Some(opacity), || graph.visible(a)))
                .map(|_| label_ink_boxes(runs))
                .unwrap_or_default();
            (*id, bounds)
        })
        .collect();
    AtomLabels {
        runs: labels,
        bounds: label_bounds,
    }
}
fn push_junctions(
    out: &mut Vec<Primitive>,
    joined: &mut Joined,
    junctions: Vec<crate::bond_joins::Junction>,
    crossing_gaps: &[Vec<crate::crossings::Gap>],
    doc: &Document,
    opacity: &crate::rear_opacity::Paint,
) {
    for junction in junctions {
        use crate::graphics::PathCommand;
        let mut batches: std::collections::BTreeMap<u32, Vec<PathCommand>> = Default::default();
        for (bond_index, points) in junction.parts {
            let gaps = crossing_gaps
                .get(bond_index)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let outline = Primitive::Polygon(points);
            let parts = if let Some(bond) = doc.bonds.get(bond_index) {
                let rounded_cut =
                    !gaps.is_empty() && matches!(bond.display.as_str(), "plain" | "solid");
                let cut = crate::crossings::cut_bond(outline, gaps, rounded_cut);
                opacity.bond_parts(doc, bond, cut, rounded_cut)
            } else {
                crate::crossings::cut(vec![outline], gaps)
            };
            for part in parts {
                let (alpha, part) = take_opacity(part);
                if let Primitive::Polygon(points) = &part
                    && let Some(first) = points.first()
                {
                    let commands = batches.entry(alpha.to_bits()).or_default();
                    commands.push(PathCommand::Move(*first));
                    commands.extend(points.iter().skip(1).copied().map(PathCommand::Line));
                    commands.push(PathCommand::Close);
                } else if let Primitive::Path {
                    commands,
                    filled: true,
                    ..
                } = part
                {
                    batches.entry(alpha.to_bits()).or_default().extend(commands);
                }
            }
        }
        for (alpha, commands) in batches {
            let alpha = f32::from_bits(alpha);
            if junction.underlay && alpha < 1. {
                continue;
            }
            if junction.underlay {
                out.push(Primitive::Path {
                    commands,
                    style: crate::graphics::GraphicStyle {
                        stroke: junction.color,
                        fill: Some(junction.color),
                        width_pt: 0.,
                        ..Default::default()
                    },
                    filled: true,
                });
            } else {
                joined
                    .fills
                    .entry((junction.color, alpha.to_bits()))
                    .or_default()
                    .extend(commands);
            }
        }
    }
}
/// Joined bond outlines, filled together: separate antialiased polygons
/// leave translucent seams even where their corners agree exactly.
#[derive(Default)]
struct Joined {
    /// Path commands by color and opacity bits.
    fills:
        std::collections::BTreeMap<(crate::palette::Color, u32), Vec<crate::graphics::PathCommand>>,
    /// Vector export's plain bond lines by color and width bits, each with
    /// whether its ends continue into another line.
    lines: std::collections::BTreeMap<(crate::palette::Color, u32), Vec<BondLine>>,
}
fn push_joined_outlines(out: &mut Vec<Primitive>, joined: Joined) {
    out.extend(
        joined
            .fills
            .into_iter()
            .flat_map(|((color, alpha), commands)| {
                crate::rear_opacity::with_opacity(
                    vec![Primitive::Path {
                        commands,
                        style: crate::graphics::GraphicStyle {
                            stroke: color,
                            fill: Some(color),
                            width_pt: 0.,
                            ..Default::default()
                        },
                        filled: true,
                    }],
                    f32::from_bits(alpha),
                )
            }),
    );
    for ((color, width), lines) in joined.lines {
        out.extend(
            bond_runs(lines)
                .into_iter()
                .map(|(points, closed)| Primitive::Polyline {
                    points,
                    closed,
                    width: f32::from_bits(width),
                    color,
                }),
        );
    }
}
/// A plain bond line in vector export, with whether each end continues
/// into another line.
type BondLine = ([Point; 2], [bool; 2]);
/// Bond lines joined where two continuing ends meet, each run with whether
/// it closes on itself.
fn bond_runs(lines: Vec<BondLine>) -> Vec<(Vec<Point>, bool)> {
    // Adding zero makes -0 and +0 one key.
    let key = |p: Point| ((p.x + 0.).to_bits(), (p.y + 0.).to_bits());
    let mut meeting: std::collections::HashMap<_, Vec<usize>> = Default::default();
    for (index, (points, continues)) in lines.iter().enumerate() {
        for (point, _) in points.iter().zip(continues).filter(|(_, c)| **c) {
            meeting.entry(key(*point)).or_default().push(index);
        }
    }
    // The line `from` continues into through `point`, when exactly two
    // continuing lines meet there and `from` is one of them.
    let partner = |point: Point, from: usize| match *meeting.get(&key(point))?.as_slice() {
        [a, b] if a == from => Some(b),
        [a, b] if b == from => Some(a),
        _ => None,
    };
    let mut remaining: std::collections::BTreeMap<_, _> = lines
        .into_iter()
        .map(|(points, _)| points)
        .enumerate()
        .collect();
    let mut runs = vec![];
    while let Some((first, [a, b])) = remaining.pop_first() {
        let mut run = std::collections::VecDeque::from([a, b]);
        for forward in [true, false] {
            let (mut from, mut end) = (first, if forward { b } else { a });
            while let Some(next) = partner(end, from)
                && let Some([p, q]) = remaining.remove(&next)
            {
                end = if key(p) == key(end) { q } else { p };
                if forward {
                    run.push_back(end);
                } else {
                    run.push_front(end);
                }
                from = next;
            }
        }
        // A ring joins where it started only through a continuing end.
        let closed = run.len() > 3
            && run.front() == run.back()
            && run.front().is_some_and(|p| partner(*p, first).is_some());
        if closed {
            run.pop_back();
        }
        runs.push((run.into(), closed));
    }
    runs
}
fn push_atom_labels(
    out: &mut Vec<Primitive>,
    doc: &Document,
    labels: &std::collections::HashMap<u64, Vec<Primitive>>,
    opacity: &crate::rear_opacity::Paint,
    haloed: &crate::scientific::OrbitalHalos,
) {
    for a in doc.atoms.iter().filter(|a| !haloed.contains(a.id)) {
        out.extend(atom_label_parts(doc, labels, opacity, a));
    }
    for indicator in crate::atom_labels::indicators_with_geometry(doc, doc) {
        use crate::atom_labels::Owner;
        let alpha = match indicator.owner {
            Owner::Number(id)
            | Owner::Mapping(id)
            | Owner::AtomStereo(id)
            | Owner::StereoGroup(id) => opacity.atom(id),
            Owner::BondStereo(a, b) => doc
                .bonds
                .iter()
                .find(|bond| (bond.a == a && bond.b == b) || (bond.a == b && bond.b == a))
                .map_or(1., |bond| opacity.bond(bond, 0.5)),
        };
        out.extend(crate::rear_opacity::with_opacity(
            indicator.primitives(),
            alpha,
        ));
    }
}
/// A visible atom's label runs and attached marks under its rear opacity.
fn atom_label_parts(
    doc: &Document,
    labels: &std::collections::HashMap<u64, Vec<Primitive>>,
    opacity: &crate::rear_opacity::Paint,
    a: &Atom,
) -> Vec<Primitive> {
    if !doc.atom_visible(a.id) {
        return Vec::new();
    }
    let mut parts: Vec<_> = labels.get(&a.id).into_iter().flatten().cloned().collect();
    parts.extend(
        crate::scientific::document_mark_parts(a, doc)
            .into_iter()
            .map(|p| Primitive::Path {
                commands: p.commands,
                style: p.style,
                filled: p.filled,
            }),
    );
    opacity.atom_parts(a.id, parts)
}

fn push_arrows_and_annotations(
    out: &mut Vec<Primitive>,
    doc: &Document,
    cell_text: bool,
    options: SceneGraphics<'_>,
) {
    for unit in &doc.generic.repeats {
        if let Some(position) = unit.label_position(doc) {
            let style = doc.drawing_style.text_style();
            out.push(Primitive::Text {
                position,
                text: unit.label.clone(),
                size: style.size(),
                color: style.color.rgb(),
                style,
            });
        }
    }
    for a in &doc.arrows {
        options.paint(a.id, out, |out| {
            for mut p in a.paths() {
                // A gradient body fills exactly as a gradient shape does.
                if let Some(gradient) = &mut p.style.effects.gradient {
                    gradient.from = drawn_paper(doc, a.id);
                    let shape = crate::arrows::shape(a.id, p.commands, &p.style, p.filled);
                    out.extend(graphic_primitive(&&shape, doc, doc, 1, None, None));
                } else {
                    out.push(Primitive::Path {
                        commands: p.commands,
                        style: p.style,
                        filled: p.filled,
                    });
                }
            }
        });
    }
    // Text in a shape in front of the drawing is drawn right after its shape.
    let front: std::collections::HashSet<_> = doc
        .graphics
        .iter()
        .filter(|g| g.layer >= 0)
        .filter_map(|g| g.text)
        .collect();
    for a in doc.annotations.iter().filter(|a| !front.contains(&a.id)) {
        options.paint(a.id, out, |out| {
            out.extend(textbox_background(doc, a, cell_text));
            push_annotation(out, a, cell_text);
        });
    }
}
pub(crate) fn push_annotation(
    out: &mut Vec<Primitive>,
    a: &crate::document::Annotation,
    cell_text: bool,
) {
    let layout = if cell_text {
        crate::typography::cell_layout(&a.text, &a.format)
    } else {
        crate::typography::layout(&a.text, &a.format)
    };
    let runs: Vec<_> = layout
        .fragments
        .into_iter()
        .map(|fragment| Primitive::Text {
            position: a.position.offset(fragment.position.x, fragment.position.y),
            text: fragment.text,
            size: fragment.style.size(),
            color: fragment.style.color.rgb(),
            style: fragment.style,
        })
        .collect();
    if a.angle == 0. || runs.is_empty() {
        out.extend(runs);
    } else {
        out.push(Primitive::Rotated {
            pivot: a.position.offset(layout.width / 2., layout.height / 2.),
            angle: a.angle,
            primitives: runs,
        });
    }
}
/// The background box of an annotation, painted before its text runs so the
/// box lies beneath the glyphs. Empty without a background, which is every
/// annotation saved before the field existed.
///
/// The box is the text's minimal bounding box — the layout box `size()` and
/// `corners()` report, grown by the background's padding on every side —
/// turned with the annotation about the centre the runs turn about. It is
/// drawn exactly like a rectangle carrying the same [`GraphicStyle`](crate::graphics::GraphicStyle),
/// so its stroke, fill, `Color::Paper`, the canvas theme, shading, shadows,
/// gradients, opacity and rounded corner all resolve the way they do for a
/// drawn rectangle.
fn textbox_background(
    doc: &Document,
    a: &crate::document::Annotation,
    cell_text: bool,
) -> Vec<Primitive> {
    let Some(background) = a.background.clone() else {
        return vec![];
    };
    if background.is_plain() {
        // A transparent box with no effects and no line of its own paints
        // nothing, and an empty outline would draw a hairline on the canvas.
        return vec![];
    }
    // Grow the same layout the runs use, so the box fits the text exactly
    // however it is formatted or wrapped.
    let layout = if cell_text {
        crate::typography::cell_layout(&a.text, &a.format)
    } else {
        crate::typography::layout(&a.text, &a.format)
    };
    // The padding is stored in points like every other length; the bounds
    // live in world units, the space `size()` and the layout share.
    let pad = STYLE.world(background.padding_pt);
    let (w, h) = (layout.width + 2. * pad, layout.height + 2. * pad);
    if !(w.is_finite() && h.is_finite()) || w <= 0. || h <= 0. {
        return vec![];
    }
    let pivot = a.position.offset(layout.width / 2., layout.height / 2.);
    let origin = a.position.offset(-pad, -pad).turned(pivot, a.angle);
    let axis_x = Point::new(w, 0.).turned(Point::default(), a.angle);
    let axis_y = Point::new(0., h).turned(Point::default(), a.angle);
    let mut style = background.style;
    if let Some(gradient) = &mut style.effects.gradient
        && gradient.from == crate::palette::Color::Paper
    {
        // A paper gradient start follows the canvas the text sits on, as a
        // gradient arrow body's does.
        gradient.from = drawn_paper(doc, a.id);
    }
    let shape = crate::graphics::Graphic {
        depth: [0.; 3],
        arc: None,
        picture: None,
        piece: None,
        icon: None,
        tlc: None,
        mo: None,
        energy_profile: None,
        ir: None,
        uv: None,
        orbital_path: None,
        path_animation: None,
        id: a.id,
        // A stored corner radius rounds the box like a rounded rectangle;
        // a plain rectangle keeps its square corners.
        kind: if style.corner_pt.is_some() {
            crate::graphics::GraphicKind::RoundedRectangle
        } else {
            crate::graphics::GraphicKind::Rectangle
        },
        origin,
        axis_x,
        axis_y,
        style,
        sides: Default::default(),
        superscript: None,
        phase: Default::default(),
        phase_flipped: false,
        layer: -1,
        path: vec![],
        node_types: vec![],
        heads: None,
        panel: None,
        leader: None,
        cycle: None,
        table: None,
        text: None,
    };
    graphic_primitive(&&shape, doc, doc, 1, None, None)
}
/// Read-only state shared by every bond of the bond pass.
#[derive(Clone, Copy)]
struct BondScene<'a, 'd> {
    doc: &'a Document,
    style: &'a crate::style::DrawingStyle,
    arcs: &'a crate::ring_arcs::Arcs,
    circles: &'a [crate::aromatic::Circle],
    label_bounds: &'a std::collections::HashMap<u64, Vec<(Point, Point)>>,
    label_runs: &'a std::collections::HashMap<u64, Vec<Primitive>>,
    joins: &'a crate::bond_joins::Joins<'d>,
    faces: &'a FaceIndex<'d>,
    crossing_gaps: &'a [Vec<crate::crossings::Gap>],
    opacity: &'a crate::rear_opacity::Paint,
    /// Vector export: opaque plain bonds become [`Primitive::Polyline`]s.
    lines: bool,
}
/// A drawable bond's end atoms, label-trimmed ends, direction and normal.
#[derive(Clone, Copy)]
struct BondFrame<'a> {
    a: &'a Atom,
    z: &'a Atom,
    start: Point,
    end: Point,
    ux: f32,
    uy: f32,
    nx: f32,
    ny: f32,
    rounded: bool,
    collapsed: bool,
    /// Trimmed against full-size glyphs only (see `dative_needs_core`).
    core: bool,
    /// A plain dative's arrowhead length; its tip is `end`.
    head: Option<f32>,
}
fn connector_shapes(scene: BondScene<'_, '_>, id: u64) -> Vec<((Point, Point), f32)> {
    if scene.label_bounds.get(&id).is_none_or(Vec::is_empty) {
        return vec![];
    }
    scene
        .label_runs
        .get(&id)
        .map(|runs| label_ink_shapes(runs))
        .unwrap_or_default()
}

/// The label ink that trims a bond at atom `id`: all of it, or only the
/// full-size glyphs for a `core` dative.
fn trim_boxes<'a>(
    scene: BondScene<'a, '_>,
    id: u64,
    core: bool,
) -> std::borrow::Cow<'a, [(Point, Point)]> {
    let bounds = scene
        .label_bounds
        .get(&id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    match scene.label_runs.get(&id) {
        Some(runs) if core && !bounds.is_empty() => dative_trim_boxes(runs).into(),
        _ => bounds.into(),
    }
}

/// A plain dative whose label-trimmed span cannot hold a full head ignores
/// the endpoint scripts instead, so its arrow never shrinks or vanishes (#246).
fn dative_needs_core(b: &Bond, span: &TrimmedSpan) -> bool {
    b.is_dative() && b.display == "plain" && span.along < DATIVE_HEAD_LENGTH
}

/// A wedge, hash or bold bond whose label-trimmed span is shorter than twice
/// the bold width trims to the labels' ink instead of the full margin (#1287),
/// when that gives a longer span at least as long as the bold width. Shorter
/// spans cannot read as a taper and could swing the wide end into a label.
/// The bond-axis slab captures the exact end-segment envelope at ink-box
/// corners, with extra padding for the clearance gap. Check the whole outline
/// as well, since a widening flank can still cross the narrow end's label.
fn recover_stereo_span(
    span: TrimmedSpan,
    b: &Bond,
    a: Point,
    z: Point,
    [a_boxes, z_boxes]: [&[(Point, Point)]; 2],
    style: &crate::style::DrawingStyle,
) -> TrimmedSpan {
    let display = b.base_display();
    let bold_width = style.world(style.bold_width_pt);
    if span.along < 2. * bold_width
        && !matches!(b.order, 2 | 7)
        && matches!(
            display,
            "wedge" | "hollow_wedge" | "hash" | "hashed" | "bold"
        )
    {
        let TrimmedSpan { ux, uy, .. } = span;
        let half_line = style.line_width() * 0.5;
        let overhang = if matches!(display, "hollow_wedge" | "hash" | "hashed") {
            half_line
        } else {
            0.
        };
        let gap = half_line + overhang;
        let half_bold = bold_width * 0.5;
        let narrow = ([gap; 2], half_line);
        let wide = (
            [gap + uy.abs() * half_bold, gap + ux.abs() * half_bold],
            half_bold,
        );
        let [(a_pad, a_half), (z_pad, z_half)] = if matches!(display, "bold" | "hashed") {
            [wide; 2]
        } else if b.narrowed_at_acceptor() {
            [wide, narrow]
        } else {
            [narrow, wide]
        };
        let length = a.distance(z);
        let start = label_end_padded(a, ux, uy, a_boxes, length, a_pad, Some(gap));
        let end = label_end_padded(z, -ux, -uy, z_boxes, length, z_pad, Some(gap));
        let along = (end.x - start.x) * ux + (end.y - start.y) * uy;
        if along > span.along && along >= bold_width {
            let offset = |p: Point, half| p.offset(-uy * half, ux * half);
            let first = offset(start, a_half);
            let outline = [
                first,
                offset(end, z_half),
                offset(end, -z_half),
                offset(start, -a_half),
                first,
            ];
            if a_boxes.iter().chain(z_boxes).any(|&(lo, hi)| {
                let lo = lo.offset(-overhang, -overhang);
                let hi = hi.offset(overhang, overhang);
                outline
                    .iter()
                    .zip(outline.iter().skip(1))
                    .any(|(&p, &q)| crate::atom_labels::segment_hits_rect(p, q, lo, hi))
            }) {
                return span;
            }
            return TrimmedSpan {
                start,
                end,
                along,
                ..span
            };
        }
    }
    span
}

fn bond_frame<'a>(scene: BondScene<'a, '_>, b: &Bond) -> Option<BondFrame<'a>> {
    let BondScene { faces, style, .. } = scene;
    let (Some(a), Some(z)) = (faces.atom(b.a), faces.atom(b.b)) else {
        return None;
    };
    let margin = bond_margin(a, z, faces);
    let mut a_boxes = trim_boxes(scene, a.id, false);
    let mut z_boxes = trim_boxes(scene, z.id, false);
    let mut span = trimmed_span(a.position, z.position, &a_boxes, &z_boxes, margin)?;
    let core = dative_needs_core(b, &span);
    if core {
        a_boxes = trim_boxes(scene, a.id, true);
        z_boxes = trim_boxes(scene, z.id, true);
        span = trimmed_span(a.position, z.position, &a_boxes, &z_boxes, margin)?;
    }
    let span = recover_stereo_span(span, b, a.position, z.position, [&a_boxes, &z_boxes], style);
    let (span, rounded) = if span.along <= 0.1 && rounded_connector(b) {
        recover_rounded_span(
            span,
            a.position,
            z.position,
            &connector_shapes(scene, a.id),
            &connector_shapes(scene, z.id),
            margin,
            style.line_width() * 0.5,
        )
    } else {
        (span, false)
    };
    // A plain dative always keeps at least its head.
    let head = (b.is_dative() && b.display == "plain").then(|| dative_head_length(span.along));
    // Unlike bond_segment, rendering retains a NaN visible span.
    let collapsed = span.along <= 0.1 && head.is_none();
    // A sided double may still have room on its offset ray.
    if collapsed && !bond_rails::can_draw_sided_rail(b) {
        return None;
    }
    let TrimmedSpan {
        start, end, ux, uy, ..
    } = span;
    let nx = -uy;
    let ny = ux;
    Some(BondFrame {
        a,
        z,
        start,
        end,
        ux,
        uy,
        nx,
        ny,
        rounded,
        collapsed,
        core,
        head,
    })
}

/// A rail carries its own depth (projected face or plain atom-to-atom
/// DepthField::Bond) only when the pass needs depth; every other piece paints
/// with bond_depth_field.
struct BondPiece {
    primitive: Primitive,
    depth: Option<projected_bonds::RailDepth>,
    flat_cut: bool,
}
impl BondPiece {
    /// A non-rail piece, painted with the bond's own depth.
    fn plain(primitive: Primitive) -> Self {
        Self {
            primitive,
            depth: None,
            flat_cut: false,
        }
    }
}

fn push_bond(
    scene: BondScene<'_, '_>,
    out: &mut Vec<Primitive>,
    joined: &mut Joined,
    bond_index: usize,
    b: &Bond,
    ink_sources: Option<&mut Vec<(DepthField, Vec<Primitive>)>>,
) {
    let BondScene { style, joins, .. } = scene;
    let Some(mut frame) = bond_frame(scene, b) else {
        return;
    };
    let tip = frame.end;
    // A dative's rail ends inside its head, so the round cap never pokes
    // past the tip; a span shorter than that paints the head alone.
    let mut rail = true;
    if let Some(head) = frame.head {
        let inside = head * 0.6;
        frame.end = tip.offset(-frame.ux * inside, -frame.uy * inside);
        rail = (tip.x - frame.start.x) * frame.ux + (tip.y - frame.start.y) * frame.uy > inside;
    }
    let BondFrame {
        start,
        end,
        ux,
        uy,
        nx,
        ny,
        ..
    } = frame;
    let bond_start = out.len();
    let depth = ink_sources.is_some() || scene.opacity.has_visibility();
    let mut pieces = Vec::new();
    if rail {
        match b.display.as_str() {
            "plain" | "solid" if !matches!(b.order, 2 | 7) && stroked(scene, b) => {
                pieces.extend(
                    stroked_outline(scene, b, start, end)
                        .into_iter()
                        .map(BondPiece::plain),
                );
            }
            "plain" | "solid" | "bold" | "wedge"
                if !matches!(b.order, 2 | 7) && joins.needed(b) =>
            {
                pieces.push(BondPiece::plain(Primitive::Polygon(
                    joins.polygon(b, start, end),
                )));
            }
            "hollow_wedge" => push_hollow_wedge(scene, &mut pieces, b, start, end),
            "hash" | "hashed" => push_hashed_wedge(scene, &mut pieces, b, frame),
            "wavy" if b.order == 2 => {
                let half = style.bond_length_world * style.bond_spacing_ratio / 2.0;
                for sign in [-1.0, 1.0] {
                    pieces.push(BondPiece::plain(Primitive::Line(
                        start.offset(nx * half * sign, ny * half * sign),
                        end.offset(-nx * half * sign, -ny * half * sign),
                        style.line_width(),
                    )));
                }
            }
            "wavy" => {
                pieces.push(BondPiece::plain(Primitive::Path {
                    commands: crate::bonds::wavy_path(
                        start,
                        end,
                        style.bond_length_world / 4.,
                        style.line_width() * 1.25,
                    ),
                    style: crate::graphics::GraphicStyle {
                        width_pt: style.line_width_pt,
                        ..Default::default()
                    },
                    filled: false,
                }));
            }
            _ => push_bond_rails(scene, &mut pieces, b, frame, depth),
        }
    }
    if let Some(length) = frame.head {
        head(&mut pieces, tip, ux, uy, length);
    }
    finish_bond_paint(scene, out, b, bond_index, pieces, ink_sources);
    collect_joined_outlines(scene, out, joined, bond_start, b);
    recolor_bond(out, bond_start, b);
}

/// Collect occlusion ink, cut crossing gaps and apply rear opacity to the
/// bond's pieces, appending them to `out` in order.
fn finish_bond_paint(
    scene: BondScene<'_, '_>,
    out: &mut Vec<Primitive>,
    b: &Bond,
    bond_index: usize,
    pieces: Vec<BondPiece>,
    ink_sources: Option<&mut Vec<(DepthField, Vec<Primitive>)>>,
) {
    if let Some(sources) = ink_sources {
        for piece in &pieces {
            let field = piece
                .depth
                .as_ref()
                .map(|r| r.field)
                .unwrap_or_else(|| bond_depth_field_with_faces(scene.faces, b));
            sources.push((field, vec![piece.primitive.clone()]));
        }
    }
    let gaps = scene
        .crossing_gaps
        .get(bond_index)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let has_visibility = scene.opacity.has_visibility();
    if gaps.is_empty() && !has_visibility {
        out.extend(pieces.into_iter().map(|piece| piece.primitive));
        return;
    }
    let round_cuts = !gaps.is_empty() && matches!(b.display.as_str(), "plain" | "solid");
    for BondPiece {
        primitive,
        depth,
        flat_cut,
    } in pieces
    {
        let rounded_cut = round_cuts && !flat_cut;
        let cut = crate::crossings::cut_bond(primitive, gaps, rounded_cut);
        if !has_visibility {
            out.extend(cut);
        } else if let Some(rail) = depth {
            out.extend(
                scene
                    .opacity
                    .rail_parts(scene.doc, b, &rail, cut, rounded_cut),
            );
        } else {
            out.extend(scene.opacity.bond_parts(scene.doc, b, cut, rounded_cut));
        }
    }
}
fn push_hollow_wedge(
    scene: BondScene<'_, '_>,
    pieces: &mut Vec<BondPiece>,
    b: &Bond,
    start: Point,
    end: Point,
) {
    let BondScene { style, joins, .. } = scene;
    use crate::graphics::PathCommand;
    let points = joins.polygon(b, start, end);
    if let Some(first) = points.first() {
        let mut commands = vec![PathCommand::Move(*first)];
        commands.extend(points.iter().skip(1).copied().map(PathCommand::Line));
        commands.push(PathCommand::Close);
        pieces.push(BondPiece::plain(Primitive::Path {
            commands,
            style: crate::graphics::GraphicStyle {
                width_pt: style.line_width_pt,
                ..Default::default()
            },
            filled: false,
        }));
    }
}
fn push_hashed_wedge(
    scene: BondScene<'_, '_>,
    pieces: &mut Vec<BondPiece>,
    b: &Bond,
    frame: BondFrame<'_>,
) {
    let BondScene { style, .. } = scene;
    let BondFrame {
        a,
        z,
        start,
        end,
        nx,
        ny,
        ..
    } = frame;
    let length = start.distance(end);
    let trimmed = start != a.position || end != z.position;
    let spacing = style.world(style.hash_spacing_pt);
    // Label trimming must leave enough bars to read as a bond, all the way
    // to the label edge. Unlabelled bonds retain their existing spacing.
    let count = if trimmed {
        (length / spacing).ceil().max(3.0)
    } else {
        (length / spacing).floor().max(1.0)
    } as u32;
    for i in 1..=count {
        let t = if trimmed {
            i as f32 / count as f32
        } else {
            (i as f32 * spacing / length).min(1.0)
        };
        let p = Point::new(
            start.x + (end.x - start.x) * t,
            start.y + (end.y - start.y) * t,
        );
        let t = if b.display == "hashed" { 1.0 } else { t };
        let half = (style.line_width()
            + t * (style.world(style.bold_width_pt) - style.line_width()))
            / 2.0;
        pieces.push(BondPiece::plain(Primitive::Line(
            p.offset(nx * half, ny * half),
            p.offset(-nx * half, -ny * half),
            style.line_width(),
        )));
    }
}
fn push_bond_rails(
    scene: BondScene<'_, '_>,
    pieces: &mut Vec<BondPiece>,
    b: &Bond,
    frame: BondFrame<'_>,
    depth: bool,
) {
    let BondScene {
        style,
        arcs,
        circles,
        joins,
        faces,
        ..
    } = scene;
    let BondFrame {
        a,
        z,
        start,
        end,
        ux,
        uy,
        nx,
        ny,
        rounded,
        collapsed,
        core,
        ..
    } = frame;
    // Centered doubles meet upright labels on two distinct rays. Starting
    // from the clipped backbone would retain its empty box-corner gap even
    // where a rail can reach the rounded glyph with the requested margin.
    let centered = joins.centered(b) && !b.projection;
    let a_shapes = (rounded || centered).then(|| connector_shapes(scene, a.id));
    let z_shapes = (rounded || centered).then(|| connector_shapes(scene, z.id));
    let centered_rails = centered.then(|| {
        centered_double_rails(
            a.position,
            z.position,
            [
                a_shapes.as_deref().unwrap_or_default(),
                z_shapes.as_deref().unwrap_or_default(),
            ],
            style,
        )
    });
    let spacing = style.bond_length_world * style.bond_spacing_ratio;
    let inward = if b.order == 4 {
        automatic_double_side(faces, b).unwrap_or(1.)
    } else {
        1.
    };
    use crate::bonds::DoublePosition;
    let order = if arcs.contains(b.a, b.b) { 1 } else { b.order };
    // Arcs and aromatic dashes draw their extra rails elsewhere.
    let rails = if order == b.order && order != 4 {
        bond_rails(faces, b)
    } else {
        vec![bond_rails::BondRail {
            offset: (0., 0.),
            trim: (0., 0.),
        }]
    };
    let mut side_rail = if order == b.order {
        labelled_side_rail(faces, b, |atom| trim_boxes(scene, atom.id, core))
    } else {
        None
    };
    for (index, rail) in rails.iter().enumerate() {
        let offset = rail.offset.0;
        let trim = rail.trim;
        let display = if index == 1 {
            b.secondary_display.as_deref().unwrap_or(&b.display)
        } else {
            &b.display
        };
        let own_span = index == 1 && side_rail.is_some();
        if collapsed && !own_span {
            continue;
        }
        let resolved_rail = if own_span {
            side_rail.take()
        } else if matches!(order, 2 | 7)
            && b.double_position == DoublePosition::Auto
            && offset != 0.
        {
            faces.rail_depth(
                b,
                start,
                end,
                offset,
                trim,
                style.world(if display == "bold" {
                    style.bold_width_pt
                } else {
                    style.line_width_pt
                }) / 2.,
            )
        } else {
            None
        };
        let (first, last) = if let Some(rails) = &centered_rails {
            match rails.get(index).copied().flatten() {
                Some(points) => points,
                None => continue,
            }
        } else {
            match resolved_rail.as_ref() {
                Some(Some(rail)) => rail.points,
                Some(None) => continue,
                None => rail.points(start, end),
            }
        };
        let available = (last.x - first.x) * ux + (last.y - first.y) * uy;
        if available <= 0.1 {
            continue;
        }
        let first = if centered || own_span {
            first
        } else if rounded {
            rounded_label_end(
                first,
                ux,
                uy,
                a_shapes.as_deref().unwrap_or_default(),
                available,
                style.world(style.margin_width_pt) + style.line_width() * 0.5,
            )
        } else {
            label_end(
                first,
                ux,
                uy,
                &trim_boxes(scene, a.id, core),
                available,
                style.world(style.margin_width_pt),
            )
        };
        let last = if centered || own_span {
            last
        } else if rounded {
            rounded_label_end(
                last,
                -ux,
                -uy,
                z_shapes.as_deref().unwrap_or_default(),
                available,
                style.world(style.margin_width_pt) + style.line_width() * 0.5,
            )
        } else {
            label_end(
                last,
                -ux,
                -uy,
                &trim_boxes(scene, z.id, core),
                available,
                style.world(style.margin_width_pt),
            )
        };
        if (last.x - first.x) * ux + (last.y - first.y) * uy <= 0.1 {
            continue;
        }
        let depth = depth.then(|| match resolved_rail {
            Some(Some(mut rail)) => {
                rail.points = (first, last);
                rail
            }
            _ => projected_bonds::RailDepth {
                points: (first, last),
                field: DepthField::Bond {
                    a: a.position,
                    b: z.position,
                    wa: a.depth,
                    wb: z.depth,
                },
                support: vec![],
            },
        });
        if index == 0 && offset == 0. && stroked(scene, b) {
            pieces.extend(
                stroked_outline(scene, b, first, last)
                    .into_iter()
                    .map(BondPiece::plain),
            );
            continue;
        }
        let primitive = if let Some(points) = joins.centered_polygon(b, first, last, offset) {
            match joins
                .centered_line(b, first, last, offset)
                .filter(|_| scene.lines && scene.opacity.opaque(b))
            {
                Some((first, last)) => Primitive::Line(first, last, style.line_width()),
                None => Primitive::Polygon(points),
            }
        } else if index == 0 && offset == 0. && joins.needed(b) {
            Primitive::Polygon(joins.polygon(b, first, last))
        } else if display == "bold" {
            // An explicitly centered bold rail still needs flat
            // ends; round caps protrude beyond the junction.
            let half = style.world(style.bold_width_pt) / 2.;
            Primitive::Polygon(vec![
                first.offset(nx * half, ny * half),
                last.offset(nx * half, ny * half),
                last.offset(-nx * half, -ny * half),
                first.offset(-nx * half, -ny * half),
            ])
        } else if matches!(display, "dashed" | "dotted") {
            Primitive::Path {
                commands: vec![
                    crate::graphics::PathCommand::Move(first),
                    crate::graphics::PathCommand::Line(last),
                ],
                style: crate::graphics::GraphicStyle {
                    width_pt: style.line_width_pt,
                    pattern: if display == "dotted" {
                        crate::graphics::LinePattern::Dotted
                    } else {
                        crate::graphics::LinePattern::Dashed
                    },
                    ..Default::default()
                },
                filled: false,
            }
        } else {
            Primitive::Line(
                first,
                last,
                if display == "bold" {
                    style.world(style.bold_width_pt)
                } else {
                    style.line_width()
                },
            )
        };
        pieces.push(BondPiece {
            primitive,
            depth,
            flat_cut: false,
        });
    }
    if b.order == 4
        && !arcs.contains(b.a, b.b)
        && !circles.iter().any(|c| c.contains_bond(b.a, b.b))
    {
        for i in 0..5 {
            let t = i as f32 / 5.0;
            let v = (i as f32 + 0.5) / 5.0;
            pieces.push(BondPiece::plain(Primitive::Line(
                Point::new(
                    start.x + (end.x - start.x) * t + nx * spacing * inward,
                    start.y + (end.y - start.y) * t + ny * spacing * inward,
                ),
                Point::new(
                    start.x + (end.x - start.x) * v + nx * spacing * inward,
                    start.y + (end.y - start.y) * v + ny * spacing * inward,
                ),
                style.line_width(),
            )));
        }
    }
}
/// Whether vector export strokes this bond's joined outline: an opaque,
/// constant-width plain line. Translucent ones stay filled, as overlapping
/// strokes would darken where they meet.
fn stroked(scene: BondScene<'_, '_>, b: &Bond) -> bool {
    scene.lines
        && matches!(b.display.as_str(), "plain" | "solid")
        && !b.is_projected_dative()
        && scene.joins.needed(b)
        && scene.opacity.opaque(b)
}
/// Whether `b`'s line continues through atom `id` into another bond's line
/// of the same color, around a mitred outer corner.
fn continues(scene: BondScene<'_, '_>, b: &Bond, id: u64) -> bool {
    stroked(scene, b)
        && !scene.joins.mixed(b, id)
        && scene
            .joins
            .across_open_side(b, id)
            .is_some_and(|other| other.color == b.color && stroked(scene, other))
}
/// Keep the plain line editable. Fill the round tip at a free end or
/// the part of a mitre left open where the line cannot continue into
/// its neighbour (a wedge or a shortened corner). Where another color
/// meets, the line starts past the corner and the corner stays filled.
fn stroked_outline(
    scene: BondScene<'_, '_>,
    b: &Bond,
    first: Point,
    last: Point,
) -> Vec<Primitive> {
    let mut parts = vec![];
    let mut ends = [first, last];
    let outline = scene.joins.polygon(b, first, last);
    let overlap = scene.style.line_width() / 4.;
    for (end, (id, at, toward)) in ends
        .iter_mut()
        .zip([(b.a, first, last), (b.b, last, first)])
    {
        let joined = scene.doc.atom(id).is_some_and(|a| a.position == at);
        if joined && continues(scene, b, id) {
            continue;
        }
        let length = at.distance(toward).max(0.001);
        let along = |t: f32| at.lerp(toward, t / length);
        let depth = |p: &Point| {
            ((p.x - at.x) * (toward.x - at.x) + (p.y - at.y) * (toward.y - at.y)) / length
        };
        let corners = outline.iter().map(depth).filter(|d| *d < length / 2.);
        // Where another color meets, the line starts past the corner, which
        // stays filled in this color, so neither color covers the other.
        // Otherwise only the outline behind the butt end is filled. Either
        // fill reaches a little into the line, so no hairline seam shows.
        let reach = if joined && scene.joins.mixed(b, id) {
            let reach = corners.fold(0., f32::max);
            *end = along(reach);
            reach
        } else if corners.fold(0., f32::min) < -0.001 {
            0.
        } else {
            continue;
        } + overlap;
        let mut corner = vec![];
        for (p, q) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            let (dp, dq) = (depth(p) - reach, depth(q) - reach);
            if dp < 0. {
                corner.push(*p);
            }
            if (dp < 0.) != (dq < 0.) {
                corner.push(p.lerp(*q, dp / (dp - dq)));
            }
        }
        parts.push(Primitive::Polygon(corner));
    }
    // Pulled back from both ends, a very short bond may be all corners.
    let [start, end] = ends;
    if (end.x - start.x) * (last.x - first.x) + (end.y - start.y) * (last.y - first.y) > 0.001 {
        parts.push(Primitive::Polyline {
            points: vec![start, end],
            closed: false,
            width: scene.style.line_width(),
            color: b.color,
        });
    }
    parts
}
fn collect_joined_outlines(
    scene: BondScene<'_, '_>,
    out: &mut Vec<Primitive>,
    joined: &mut Joined,
    bond_start: usize,
    b: &Bond,
) {
    let BondScene { joins, .. } = scene;
    if (joins.needed(b) || joins.centered(b)) && b.display != "hollow_wedge" {
        use crate::graphics::PathCommand;
        let mut secondary = Vec::new();
        for primitive in out.drain(bond_start..) {
            let (alpha, mut primitive) = take_opacity(primitive);
            if let Primitive::Polygon(points) = primitive {
                if let Some(first) = points.first() {
                    let commands = joined.fills.entry((b.color, alpha.to_bits())).or_default();
                    commands.push(PathCommand::Move(*first));
                    commands.extend(points.iter().skip(1).copied().map(PathCommand::Line));
                    commands.push(PathCommand::Close);
                }
            } else if let Primitive::Path {
                commands,
                style,
                filled: true,
            } = &mut primitive
                && style.width_pt == 0.
            {
                // Cap contours and adjoining outlines share one fill.
                joined
                    .fills
                    .entry((b.color, alpha.to_bits()))
                    .or_default()
                    .append(commands);
            } else if let Primitive::Polyline { points, width, .. } = &primitive
                && let &[first, last] = points.as_slice()
            {
                let continues = [first, last].map(|end| {
                    [b.a, b.b].into_iter().any(|id| {
                        scene.doc.atom(id).is_some_and(|a| a.position == end)
                            && continues(scene, b, id)
                    })
                });
                joined
                    .lines
                    .entry((b.color, width.to_bits()))
                    .or_default()
                    .push(([first, last], continues));
            } else {
                secondary.extend(crate::rear_opacity::with_opacity(vec![primitive], alpha));
            }
        }
        out.extend(secondary);
    }
}
fn recolor_bond(out: &mut [Primitive], bond_start: usize, b: &Bond) {
    if b.color.rgb() != [0, 0, 0] {
        for primitive in out.iter_mut().skip(bond_start) {
            use crate::graphics::{GraphicStyle, PathCommand};
            match primitive {
                Primitive::Opacity { primitive, .. } => {
                    recolor_bond(std::slice::from_mut(primitive.as_mut()), 0, b)
                }
                Primitive::Path { style, .. } => {
                    style.stroke = b.color;
                    if style.fill.is_some() {
                        style.fill = Some(b.color);
                    }
                }
                Primitive::Line(a, z, width) => {
                    *primitive = Primitive::Path {
                        commands: vec![PathCommand::Move(*a), PathCommand::Line(*z)],
                        style: GraphicStyle {
                            stroke: b.color,
                            width_pt: *width * STYLE.points_per_world(),
                            ..Default::default()
                        },
                        filled: false,
                    };
                }
                Primitive::Polygon(points) => {
                    let Some(first) = points.first() else {
                        continue;
                    };
                    let mut commands = vec![PathCommand::Move(*first)];
                    commands.extend(points.iter().skip(1).map(|p| PathCommand::Line(*p)));
                    commands.push(PathCommand::Close);
                    *primitive = Primitive::Path {
                        commands,
                        style: GraphicStyle {
                            stroke: b.color,
                            fill: Some(b.color),
                            width_pt: 0.0,
                            ..Default::default()
                        },
                        filled: true,
                    };
                }
                _ => {}
            }
        }
    }
}
fn take_opacity(primitive: Primitive) -> (f32, Primitive) {
    match primitive {
        Primitive::Opacity { alpha, primitive } => (alpha, *primitive),
        primitive => (1., primitive),
    }
}
/// Full dative arrowhead extents in world units: length along the bond and
/// half width across it. Generic ink bounds reserve the same wings.
pub(crate) const DATIVE_HEAD_LENGTH: f32 = 10.;
pub(crate) const DATIVE_HEAD_HALF_WIDTH: f32 = 3.5;

/// A dative head never exceeds 0.45 of the visible span, so a short contact
/// keeps a readable shaft; a collapsed span still gets a visible head.
pub(crate) fn dative_head_length(span: f32) -> f32 {
    (span * 0.45).clamp(DATIVE_HEAD_LENGTH * 0.4, DATIVE_HEAD_LENGTH)
}

fn head(pieces: &mut Vec<BondPiece>, tip: Point, ux: f32, uy: f32, length: f32) {
    let half = length * DATIVE_HEAD_HALF_WIDTH / DATIVE_HEAD_LENGTH;
    let base = tip.offset(-ux * length, -uy * length);
    pieces.push(BondPiece {
        flat_cut: true,
        ..BondPiece::plain(Primitive::Polygon(vec![
            tip,
            base.offset(-uy * half, ux * half),
            base.offset(uy * half, -ux * half),
        ]))
    });
}
/// The corners of a [`Primitive::Polyline`]'s ink: its butt ends and the
/// tips of the mitres within the limit, where the bond outlines had theirs.
fn polyline_outline(points: &[Point], closed: bool, width: f32) -> Vec<Point> {
    let half = width / 2.;
    let normal = |a: Point, b: Point| {
        let length = a.distance(b).max(0.001);
        Point::new((a.y - b.y) / length, (b.x - a.x) / length)
    };
    let segments = if closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    let next = points.iter().cycle().skip(1);
    let after = points.iter().cycle().skip(2);
    let mut out = vec![];
    for (i, ((&a, &b), &c)) in points
        .iter()
        .zip(next)
        .zip(after)
        .take(segments)
        .enumerate()
    {
        let n = normal(a, b);
        for p in [a, b] {
            out.extend([
                p.offset(n.x * half, n.y * half),
                p.offset(-n.x * half, -n.y * half),
            ]);
        }
        if i + 1 < segments || closed {
            let m = normal(b, c);
            // Mitre length over width is sqrt(2 / (1 + n·m)); the limit is 4.
            let along = 1. + n.x * m.x + n.y * m.y;
            if along >= 1. / 8. {
                let tip = Point::new((n.x + m.x) * half / along, (n.y + m.y) * half / along);
                out.extend([b.offset(tip.x, tip.y), b.offset(-tip.x, -tip.y)]);
            }
        }
    }
    out
}
// Accumulate the extents while visiting the ink. Keeping every point
// temporarily is especially costly for projected surfaces and plots.
#[derive(Default)]
struct InkBounds(Option<(Point, Point)>);

impl InkBounds {
    fn extend<P: std::borrow::Borrow<Point>>(&mut self, points: impl IntoIterator<Item = P>) {
        for point in points {
            let p = *point.borrow();
            let (lo, hi) = self.0.get_or_insert((p, p));
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
    }

    fn add_path(&mut self, commands: &[crate::graphics::PathCommand], radius: f32) {
        for p in commands
            .iter()
            .flat_map(crate::graphics::PathCommand::iter_points)
        {
            self.extend([p.offset(-radius, -radius), p.offset(radius, radius)]);
        }
    }

    fn padded(self) -> (Point, Point) {
        let Some((lo, hi)) = self.0 else {
            return (Point::default(), Point::new(100., 100.));
        };
        let pad = STYLE.world(4.);
        (lo.offset(-pad, -pad), hi.offset(pad, pad))
    }
}

pub(crate) fn path_bounds(
    commands: &[crate::graphics::PathCommand],
    radius: f32,
) -> (Point, Point) {
    let mut points = InkBounds::default();
    points.add_path(commands, radius);
    points.padded()
}

pub fn bounds(drawing: &[Primitive]) -> (Point, Point) {
    let mut points = InkBounds::default();
    for p in drawing {
        match p {
            Primitive::Clip { corners, .. } => points.extend(corners),
            Primitive::Opacity { alpha, primitive } => {
                if *alpha > 0. {
                    let (lo, hi) = bounds(std::slice::from_ref(primitive.as_ref()));
                    let pad = STYLE.world(4.);
                    points.extend([lo.offset(pad, pad), hi.offset(-pad, -pad)]);
                }
            }
            Primitive::Picture(g) => {
                let (lo, hi) = g.bounds();
                points.extend([lo, hi]);
            }
            Primitive::MoLevel { primitives, .. } => {
                let (lo, hi) = bounds(primitives);
                let pad = STYLE.world(4.);
                points.extend([lo.offset(pad, pad), hi.offset(-pad, -pad)]);
            }
            Primitive::Rotated {
                pivot,
                angle,
                primitives,
            } => {
                let (lo, hi) = bounds(primitives);
                let pad = STYLE.world(4.);
                let (lo, hi) = (lo.offset(pad, pad), hi.offset(-pad, -pad));
                points.extend(
                    [lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)]
                        .map(|p| p.turned(*pivot, *angle)),
                );
            }
            Primitive::Path {
                commands, style, ..
            } => {
                points.add_path(commands, style.width() * 0.5);
            }
            Primitive::Line(a, b, _) => points.extend([*a, *b]),
            Primitive::Polyline {
                points: line,
                closed,
                width,
                ..
            } => points.extend(polyline_outline(line, *closed, *width)),
            Primitive::Polygon(p) => points.extend(p),
            // The haloed labels follow it; the margin covers the halo.
            Primitive::Halo { .. } => {}
            Primitive::Sphere {
                center,
                radius,
                outline,
                contact,
                ..
            } => {
                let r = radius + outline.map_or(0., |o| o.width / 2.);
                points.extend([center.offset(-r, -r), center.offset(r, r)]);
                // Under perspective a ball's outline reaches a little past
                // its disc.
                if let Some(contact) = contact {
                    let r = outline.map_or(0., |o| o.width / 2.);
                    for p in contact.region.iter().flatten() {
                        points.extend([p.offset(-r, -r), p.offset(r, r)]);
                    }
                }
            }
            Primitive::ShadedQuad { corners, cap, .. } => {
                points.extend(corners);
                points.extend(cap);
            }
            Primitive::Ellipsoid {
                center,
                axes,
                outline,
                section,
                ..
            } => {
                let pad = outline
                    .map_or(0., |o| o.width / 2.)
                    .max(section.as_ref().map_or(0., |s| s.width / 2.));
                let x = axes[0].x.hypot(axes[1].x) + pad;
                let y = axes[0].y.hypot(axes[1].y) + pad;
                points.extend([center.offset(-x, -y), center.offset(x, y)]);
            }
            Primitive::ShadedPolygon { points: p, .. } => points.extend(p),
            Primitive::Contour { polygons, outline } => {
                let r = outline.width / 2.;
                for p in polygons.iter().flatten() {
                    points.extend([p.offset(-r, -r), p.offset(r, r)]);
                }
            }
            Primitive::Wire {
                from, to, width, ..
            } => {
                let r = width / 2.;
                for p in [from, to] {
                    points.extend([p.offset(-r, -r), p.offset(r, r)]);
                }
            }
            Primitive::Surface { groups } => {
                for group in groups {
                    for fill in &group.fills {
                        points.extend(
                            fill.region
                                .iter()
                                .chain(fill.tones.iter().flat_map(|(commands, _)| commands))
                                .flat_map(crate::graphics::PathCommand::iter_points),
                        );
                    }
                    for stroke in &group.strokes {
                        let r = stroke.outline.width / 2.;
                        for p in stroke
                            .paths
                            .iter()
                            .flat_map(crate::graphics::PathCommand::iter_points)
                        {
                            points.extend([p.offset(-r, -r), p.offset(r, r)]);
                        }
                    }
                }
            }
            Primitive::Card {
                lo, hi, outline, ..
            } => {
                let r = outline.width / 2.;
                points.extend([lo.offset(-r, -r), hi.offset(r, r)]);
            }
            Primitive::Gradient { commands, .. } => points.extend(
                commands
                    .iter()
                    .flat_map(crate::graphics::PathCommand::iter_points),
            ),
            Primitive::Glow {
                commands,
                spread,
                blur,
                ..
            } => {
                points.add_path(commands, glow_reach(*spread, *blur));
            }
            Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } => {
                points.extend([
                    *position,
                    position.offset(
                        crate::style::styled_text_width(text, *size, style),
                        *size * 1.1,
                    ),
                ]);
            }
        }
    }
    points.padded()
}
/// The themed drawing with a transparent surround, for compositing and geometry checks.
pub fn svg(doc: &Document) -> String {
    svg_of(doc, primitives(doc), None)
}
/// [`svg_on`] from the [`primitives`] of `doc` when they are already made.
pub fn svg_of(doc: &Document, drawing: Vec<Primitive>, paper: Option<[u8; 3]>) -> String {
    svg::render_svg(doc, drawing, paper, None)
}
/// Center this scene, with its usual margins, inside a fixed physical frame.
/// The two dimensions are positive point sizes.
pub fn svg_in_frame(
    doc: &Document,
    drawing: Vec<Primitive>,
    paper: Option<[u8; 3]>,
    frame_pt: [f32; 2],
) -> String {
    svg::render_svg(doc, drawing, paper, Some(frame_pt))
}
/// Part of a scene alone over `lo..hi`, for rasterizing it the way figure
/// export does: the canvas paints 3D models this way.
pub fn svg_part(drawing: &[Primitive], lo: Point, hi: Point) -> String {
    svg::render_part(drawing.to_vec(), lo, hi)
}
/// Canvas image tiles use the same clip, fonts and theme as figure export.
/// `paper` supplies halo ink without painting an opaque tile background.
pub fn svg_part_on(
    drawing: &[Primitive],
    lo: Point,
    hi: Point,
    theme: crate::canvas_theme::CanvasTheme,
    paper: Option<[u8; 3]>,
) -> String {
    svg::render_part_on(drawing.to_vec(), lo, hi, theme, paper)
}
/// Like [`svg_part_on`], preserving exact floating-point coordinates for
/// surface paths when rasterizing canvas tiles.
pub fn svg_raster_part_on(
    drawing: &[Primitive],
    lo: Point,
    hi: Point,
    theme: crate::canvas_theme::CanvasTheme,
    paper: Option<[u8; 3]>,
) -> String {
    svg::render_raster_part_on(drawing.to_vec(), lo, hi, theme, paper)
}
/// A figure carries the canvas background when exported or copied.
pub fn svg_with_background(doc: &Document) -> String {
    svg_of(doc, primitives(doc), Some(doc.canvas_theme.background()))
}
/// The drawing on `paper`, or with a transparent surround for `None`.
pub fn svg_on(doc: &Document, paper: Option<[u8; 3]>) -> String {
    svg_of(doc, primitives(doc), paper)
}
/// `svg` with its IDs, and the references to them in its markup, prefixed so
/// pictures inlined in one HTML page never take each other's gradients, clips
/// or masks. Callers inlining copies pass a `prefix` per picture
/// ([`valid_id_prefix`]); without one it is a hash of the content. Text stays
/// as written.
///
/// Only for SVG produced by ReShiki: it rewrites ` id="…"`, `url(#…)` and
/// `href="#…"` in tags, and does not read `<style>` rules, quoted `url('#…')`
/// or CDATA, which ReShiki never writes.
pub fn inline_ids(svg: &str, prefix: Option<&str>) -> String {
    if !svg.contains(" id=\"") {
        return svg.to_owned();
    }
    let prefix = match prefix {
        Some(prefix) => format!("{prefix}-"),
        None => {
            let hash = svg.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            format!("r{:012x}-", hash >> 16)
        }
    };
    let mut out = String::with_capacity(svg.len() + svg.len() / 16);
    let mut rest = svg;
    // Text runs between tags pass through; only tags carry IDs and references.
    while let Some(open) = rest.find('<') {
        let (text, tag) = rest.split_at(open);
        out.push_str(text);
        // The tag ends at the first `>` outside a quoted attribute value.
        let mut quote = None;
        let end = tag
            .char_indices()
            .find(|&(_, c)| match quote {
                Some(q) if c == q => {
                    quote = None;
                    false
                }
                Some(_) => false,
                None if c == '"' || c == '\'' => {
                    quote = Some(c);
                    false
                }
                None => c == '>',
            })
            .map_or(tag.len(), |(i, _)| i + 1);
        let (tag, after) = tag.split_at(end);
        out.push_str(
            &tag.replace(" id=\"", &format!(" id=\"{prefix}"))
                .replace("url(#", &format!("url(#{prefix}"))
                .replace("href=\"#", &format!("href=\"#{prefix}")),
        );
        rest = after;
    }
    out.push_str(rest);
    out
}

/// An [`inline_ids`] prefix: a letter, then letters, digits, `-` or `_`.
pub fn valid_id_prefix(prefix: &str) -> bool {
    prefix.len() <= 64
        && prefix.starts_with(|c: char| c.is_ascii_alphabetic())
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod cage_crossing_tests;
#[cfg(test)]
mod charge_placement_tests;
#[cfg(test)]
mod double_bond_tests;
#[cfg(test)]
mod hydrogen_isotope_tests;
#[cfg(test)]
mod label_attachment_tests;
#[cfg(test)]
mod label_parity_tests;
#[cfg(test)]
pub(crate) mod performance;
#[cfg(test)]
mod primitives_parity_tests;
#[cfg(test)]
mod radical_label_tests;
#[cfg(test)]
mod round_label_trim_tests;
#[cfg(test)]
mod stroked_bond_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod textbox_background_tests;
