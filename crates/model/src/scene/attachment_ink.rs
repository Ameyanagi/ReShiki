//! New mechanism-arrow targets use the same opacity/crossing/rail clipping as
//! the bond scene. Persistent links deliberately do not use this hit-test gate.
use super::*;
use crate::polygon::signed_area;
use std::{cell::OnceCell, rc::Rc};

pub(crate) struct AttachmentInk<'a> {
    doc: &'a Document,
    drawn: crate::abbreviations::Drawn<'a>,
    cells: super::table::Layout,
    active: bool,
    opacity: OnceCell<Rc<crate::rear_opacity::Paint>>,
    bonds: OnceCell<Vec<Vec<Primitive>>>,
    grouped: OnceCell<std::collections::HashMap<usize, Point>>,
    incidents: OnceCell<std::collections::HashMap<u64, Vec<(usize, f32)>>>,
}
impl<'a> AttachmentInk<'a> {
    pub(crate) fn new(doc: &'a Document) -> Self {
        Self {
            doc,
            drawn: doc.abbreviation_render_copy(),
            cells: super::table::Layout::new(doc),
            active: crate::rear_opacity::present(doc),
            opacity: OnceCell::new(),
            bonds: OnceCell::new(),
            grouped: OnceCell::new(),
            incidents: OnceCell::new(),
        }
    }
    pub(crate) fn with_paint(doc: &'a Document, paint: Rc<crate::rear_opacity::Paint>) -> Self {
        Self {
            opacity: OnceCell::from(paint),
            ..Self::new(doc)
        }
    }
    pub(crate) fn drawn(&self) -> &Document {
        &self.drawn
    }
    pub(crate) fn cell_contains(&self, id: u64, p: Point) -> bool {
        self.cells.contains(id, p)
    }
    fn opacity(&self) -> Option<&crate::rear_opacity::Paint> {
        self.active.then(|| {
            self.opacity
                .get_or_init(|| Rc::new(crate::rear_opacity::Paint::new(self.doc)))
                .as_ref()
        })
    }
    pub(crate) fn atom(&self, id: u64) -> bool {
        self.doc.atom(id).is_some_and(|atom| self.vertex(atom))
    }
    fn vertex(&self, atom: &Atom) -> bool {
        if !self.doc.atom_drawn(atom.id) {
            return false;
        }
        if self.opacity().is_none_or(|paint| paint.atom(atom.id) > 0.) {
            return true;
        }
        if atom.element != "C" || self.doc.abbreviation(atom.id).is_some() {
            return false;
        }
        // Implicit carbon vertices have no label glyph. Surviving incident
        // stroke ink, including projected rails/rim caps, still supplies a
        // real vertex target. An entirely hidden vertex supplies no new hit.
        let incidents = self.incidents.get_or_init(|| {
            let mut map: std::collections::HashMap<u64, Vec<(usize, f32)>> = Default::default();
            for (index, bond) in self.doc.bonds.iter().enumerate() {
                map.entry(bond.a).or_default().push((index, 0.));
                map.entry(bond.b).or_default().push((index, 1.));
            }
            map
        });
        let bonds = incidents
            .get(&atom.id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if crate::atom_labels::visible_with_degree(atom, self.doc, || bonds.len()) {
            return false;
        }
        bonds.iter().any(|&(index, t)| self.bond(index, t))
    }
    pub(crate) fn mark(&self, id: u64) -> bool {
        self.doc.atom_drawn(id) && self.opacity().is_none_or(|paint| paint.atom(id) > 0.)
    }
    pub(crate) fn segment(&self, index: usize, faces: &FaceIndex<'_>) -> Option<(Point, Point)> {
        bond_segment_with_faces(faces, faces.doc().bonds.get(index)?, self.opacity())
    }
    pub(crate) fn side_rail(
        &self,
        index: usize,
        faces: &FaceIndex<'_>,
    ) -> Option<Option<projected_bonds::RailDepth>> {
        measured_side_rail(faces, faces.doc().bonds.get(index)?, self.opacity())
    }
    pub(crate) fn label_hit(&self, p: Point, radius: f32) -> Option<u64> {
        let grouped = haptic::label_view(&self.drawn);
        let isotopes = HydrogenIsotopeLabels::new(&grouped);
        self.doc
            .atoms
            .iter()
            .rev()
            .filter(|a| self.doc.atom_drawn(a.id) && self.cells.contains(a.id, p))
            .find_map(|a| {
                let shown = grouped.atom(a.id).unwrap_or(a);
                (label_ink_boxes(&atom_label_shown(shown, &grouped, &isotopes, || {
                    visible(shown, &grouped)
                }))
                .into_iter()
                .any(|(lo, hi)| {
                    p.x >= lo.x - radius
                        && p.x <= hi.x + radius
                        && p.y >= lo.y - radius
                        && p.y <= hi.y + radius
                }) && self.mark(a.id))
                .then_some(a.id)
            })
    }
    pub(crate) fn nearest_atom(&self, p: Point, radius: f32) -> Option<u64> {
        self.doc
            .atoms
            .iter()
            .filter(|a| {
                a.position.distance(p) < radius
                    && self.cells.contains(a.id, p)
                    && self.cells.contains(a.id, a.position)
                    && self.vertex(a)
            })
            .min_by(|a, b| a.position.distance(p).total_cmp(&b.position.distance(p)))
            .map(|a| a.id)
            .or_else(|| {
                abbreviation_label_hit_prepared(&self.drawn, p, radius).filter(|id| self.atom(*id))
            })
    }
    pub(crate) fn bond(&self, index: usize, fraction: f32) -> bool {
        let Some(bond) = self.doc.bonds.get(index) else {
            return false;
        };
        if !self.doc.bond_drawn(bond.a, bond.b)
            || !fraction.is_finite()
            || !(0.0..=1.).contains(&fraction)
        {
            return false;
        }
        // A grouped contact has no line of its own to hold an arrow end.
        let grouped = self.grouped.get_or_init(|| contact_starts(&self.drawn));
        if grouped.contains_key(&index) {
            return false;
        }
        // Keep the original fully opaque picker behavior. When opacity is
        // active, require surviving bond ink at this longitudinal fraction,
        // rather than classifying only the backbone's Z or midpoint alpha.
        let Some(opacity) = self.opacity() else {
            return true;
        };
        if !opacity.has_visibility() {
            return true;
        }
        let Some(drawn) = self.drawn.bonds.get(index) else {
            return false;
        };
        let Some((a, b)) = self.drawn.atom(drawn.a).zip(self.drawn.atom(drawn.b)) else {
            return false;
        };
        let axis = Point::new(b.position.x - a.position.x, b.position.y - a.position.y);
        let length = axis.x.hypot(axis.y);
        if length < 0.00001 {
            return false;
        }
        let unit = Point::new(axis.x / length, axis.y / length);
        let at = length * fraction;
        self.bonds
            .get_or_init(|| rendered_bond_parts(&self.drawn, opacity))
            .get(index)
            .is_some_and(|parts| {
                parts
                    .iter()
                    .any(|part| intersects_fraction(part, a.position, unit, at))
            })
    }
}

pub(super) fn rendered_bond_parts(
    doc: &Document,
    opacity: &crate::rear_opacity::Paint,
) -> Vec<Vec<Primitive>> {
    // The scene's detached color/style preparation and molecular bond pass,
    // including the drawn dative projection geometry. Ring strokes provide
    // crossing gaps; their own ink is not attributed to an arbitrary bond.
    // Unrelated labels, pictures and arrows cannot make a hidden chemical bond
    // eligible. The one-time result is shared by all candidate bonds of this
    // pointer/commit query.
    let inputs = BondInputs::from_drawn(doc, opacity, Resolve::Scene);
    let cage = cage_bonds::CageBonds::new(doc, opacity);
    let pass = BondPass::new(&inputs);
    let cage_ink = cage.ink(&pass.faces, opacity);
    let rings = push_ring_strokes(
        &mut Vec::new(),
        inputs.doc(),
        opacity,
        &cage,
        &cage_ink,
        &Default::default(),
    );
    let doc = pass.doc;
    let scene = pass.scene(&doc.drawing_style, &rings, opacity);
    doc.bonds
        .iter()
        .enumerate()
        .map(|(index, bond)| {
            if cage.contains(bond) {
                let gaps = rings
                    .crossing_gaps
                    .get(index)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                return cage_crossings::bond_parts(&cage_ink, index, gaps);
            }
            let mut parts = Vec::new();
            let mut joined = Default::default();
            if doc.bond_drawn(bond.a, bond.b) {
                push_bond(scene, &mut parts, &mut joined, index, bond, None);
                push_joined_outlines(&mut parts, joined);
            }
            parts
        })
        .collect()
}

fn intersects_fraction(part: &Primitive, origin: Point, axis: Point, at: f32) -> bool {
    let project = |p: Point| (p.x - origin.x) * axis.x + (p.y - origin.y) * axis.y;
    let range = |points: &[Point], half: f32| {
        let lo = points
            .iter()
            .copied()
            .map(project)
            .fold(f32::INFINITY, f32::min);
        let hi = points
            .iter()
            .copied()
            .map(project)
            .fold(f32::NEG_INFINITY, f32::max);
        lo - half <= at && at <= hi + half
    };
    match part {
        // Table clips group multiple objects after the per-bond scene pass.
        // They cannot establish one bond's surviving ink; recursing would
        // also mistake clipped-off children for visible attachment targets.
        Primitive::Clip { .. } => false,
        Primitive::Opacity { alpha, primitive } => {
            *alpha > 0. && intersects_fraction(primitive, origin, axis, at)
        }
        Primitive::MoLevel { primitives, .. } => primitives
            .iter()
            .any(|p| intersects_fraction(p, origin, axis, at)),
        Primitive::Line(a, b, width) => *width > 0. && range(&[*a, *b], *width * 0.5),
        Primitive::Polygon(points) => signed_area(points).abs() > 1e-10 && range(points, 0.),
        Primitive::Path {
            commands,
            style,
            filled,
        } => {
            // Existing scene geometry uses the same bounded 32-sample cubic
            // flattening for pointer tests. This is an ink eligibility test,
            // not a new per-pixel visibility certificate.
            crate::graphics::flattened(commands).iter().any(|path| {
                (*filled
                    && style.fill.is_some()
                    && signed_area(path).abs() > 1e-10
                    && range(path, 0.))
                    || (style.width() > 0.
                        && path.windows(2).any(|line| range(line, style.width() * 0.5)))
            })
        }
        Primitive::Gradient { commands, .. } => crate::graphics::flattened(commands)
            .iter()
            .any(|path| signed_area(path).abs() > 1e-10 && range(path, 0.)),
        Primitive::Picture(_)
        | Primitive::Polyline { .. }
        | Primitive::Text { .. }
        | Primitive::Rotated { .. }
        | Primitive::Halo { .. }
        | Primitive::Sphere { .. }
        | Primitive::Ellipsoid { .. }
        | Primitive::ShadedQuad { .. }
        | Primitive::ShadedPolygon { .. }
        | Primitive::Contour { .. }
        | Primitive::Wire { .. }
        | Primitive::Card { .. }
        | Primitive::Surface { .. }
        | Primitive::Glow { .. } => false,
    }
}

#[cfg(test)]
mod tests;
