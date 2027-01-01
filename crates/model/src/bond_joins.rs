//! Shared, bounded corners for normal, bold and tapered bond outlines.
use crate::document::{Bond, Document, Point};
use crate::scene::projected_bonds::FaceIndex;
#[cfg(test)]
mod double_tests;
#[cfg(test)]
thread_local! {
    static CONSTRUCTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
pub(crate) fn construction_count() -> usize {
    CONSTRUCTIONS.with(std::cell::Cell::get)
}

fn eligible(faces: &FaceIndex<'_>, b: &Bond) -> bool {
    (b.order == 1
        || b.is_dative() && b.display == "solid"
        || (b.order == 4 && b.projection || b.is_projected_dative())
        || matches!(b.order, 2 | 7)
            && match crate::scene::double_position(faces, b) {
                crate::bonds::DoublePosition::Auto => false,
                crate::bonds::DoublePosition::Left | crate::bonds::DoublePosition::Right => true,
                crate::bonds::DoublePosition::Center => false,
            })
        && matches!(
            b.display.as_str(),
            "plain" | "solid" | "bold" | "wedge" | "hollow_wedge"
        )
}
fn other(b: &Bond, id: u64) -> u64 {
    if b.a == id { b.b } else { b.a }
}
pub(crate) fn centered_plain_double(faces: &FaceIndex<'_>, bond: &Bond) -> bool {
    bond.order == 2
        && bond.display == "plain"
        && bond
            .secondary_display
            .as_deref()
            .is_none_or(|d| d == "plain")
        && !bond.ring_arc
        && crate::scene::double_position(faces, bond) == crate::bonds::DoublePosition::Center
}
struct Site {
    position: Point,
    visible: bool,
    terminal: bool,
}

/// Per-scene graph facts. Rebuilt from a borrowed document, so no persistent
/// invalidation or stale geometry is involved when atoms or bonds change.
pub struct Joins<'a> {
    doc: &'a Document,
    atoms: std::collections::HashMap<u64, Site>,
    incident: std::collections::HashMap<u64, Vec<(usize, &'a Bond)>>,
    eligible: std::collections::HashSet<(u64, u64)>,
    centered: std::collections::HashSet<(u64, u64)>,
}
impl<'a> Joins<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Self::with_faces(doc, &FaceIndex::new(doc))
    }
    pub(crate) fn with_faces(doc: &'a Document, faces: &FaceIndex<'_>) -> Self {
        #[cfg(test)]
        CONSTRUCTIONS.with(|count| count.set(count.get() + 1));
        let atoms = doc
            .atoms
            .iter()
            .map(|a| {
                let degree = faces.graph().degree(a.id);
                (
                    a.id,
                    Site {
                        position: a.position,
                        visible: crate::atom_labels::visible_with_degree(a, doc, || degree),
                        terminal: degree == 1,
                    },
                )
            })
            .collect();
        let mut incident: std::collections::HashMap<u64, Vec<(usize, &'a Bond)>> =
            Default::default();
        let mut eligible_bonds = std::collections::HashSet::new();
        let mut centered = std::collections::HashSet::new();
        for (index, bond) in doc.bonds.iter().enumerate() {
            // Centered rails can meet existing outlines, but are not themselves
            // skeleton edges for other bonds' corners (including cumulenes).
            if centered_plain_double(faces, bond) {
                centered.insert((bond.a, bond.b));
            }
            if eligible(faces, bond) {
                eligible_bonds.insert((bond.a, bond.b));
                if faces.graph().bond_visible(bond.a, bond.b) {
                    for id in [bond.a, bond.b] {
                        incident.entry(id).or_default().push((index, bond));
                    }
                }
            }
        }
        Self {
            doc,
            atoms,
            incident,
            eligible: eligible_bonds,
            centered,
        }
    }
    fn neighbors(&self, bond: &Bond, id: u64) -> impl Iterator<Item = &'a Bond> {
        self.incident
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(move |(_, b)| (!std::ptr::eq(*b, bond)).then_some(*b))
    }
    pub fn needed(&self, b: &Bond) -> bool {
        self.eligible.contains(&(b.a, b.b))
            && (!matches!(b.display.as_str(), "plain" | "solid")
                || [b.a, b.b]
                    .iter()
                    .any(|id| self.neighbors(b, *id).next().is_some()))
    }
    pub(crate) fn centered(&self, b: &Bond) -> bool {
        self.centered.contains(&(b.a, b.b))
    }
}
#[cfg(test)]
pub fn needed(doc: &Document, b: &Bond) -> bool {
    Joins::new(doc).needed(b)
}
fn half_width(doc: &Document, b: &Bond) -> f32 {
    doc.drawing_style.world(
        if b.display == "bold" || matches!(b.display.as_str(), "wedge" | "hollow_wedge") {
            doc.drawing_style.bold_width_pt
        } else {
            doc.drawing_style.line_width_pt
        },
    ) / 2.
}
fn end_width(doc: &Document, b: &Bond, id: u64) -> f32 {
    if matches!(b.display.as_str(), "wedge" | "hollow_wedge") && id == b.a {
        doc.drawing_style.line_width() / 2.
    } else {
        half_width(doc, b)
    }
}
fn cross(a: Point, b: Point) -> f32 {
    a.x * b.y - a.y * b.x
}
fn subtract(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}
impl Joins<'_> {
    /// Existing shared miter sector owned by an atom's junction. A renderer
    /// can retain this corner without adding paint outside the bond outline.
    pub(crate) fn corner(&self, b: &Bond, id: u64) -> Option<Vec<Point>> {
        let point = self.doc.atom(id)?.position;
        let opposite = self.doc.atom(other(b, id))?.position;
        let [left, right] = self.cap(b, id, point, opposite);
        (cross(subtract(left, point), subtract(right, point)).abs() > 1e-10)
            .then_some(vec![left, right, point])
    }
    fn cap(&self, b: &Bond, id: u64, point: Point, opposite: Point) -> [Point; 2] {
        let doc = self.doc;
        let length = point.distance(opposite).max(0.001);
        let u = Point::new(
            (opposite.x - point.x) / length,
            (opposite.y - point.y) / length,
        );
        let width = end_width(doc, b, id);
        let far_width = end_width(doc, b, other(b, id));
        let corner = |side: f32| {
            let start = point.offset(-u.y * width * side, u.x * width * side);
            if self
                .atoms
                .get(&id)
                .is_none_or(|site| site.position.distance(point) > 0.001 || site.visible)
            {
                return start;
            }
            // Each edge meets its angular neighbour, including three-way junctions.
            let adjacent = self
                .neighbors(b, id)
                .filter_map(|adj| {
                    let end = self.atoms.get(&other(adj, id))?.position;
                    let v = subtract(end, point);
                    let angle = (side * cross(u, v).atan2(u.x * v.x + u.y * v.y))
                        .rem_euclid(std::f32::consts::TAU);
                    (v.distance(Point::default()) > 0.001 && angle > 0.001)
                        .then_some((adj, end, angle))
                })
                .min_by(|a, b| a.2.total_cmp(&b.2));
            let Some((adj, end, _)) = adjacent else {
                return start;
            };
            let adjacent_length = point.distance(end).max(0.001);
            let v = Point::new(
                (end.x - point.x) / adjacent_length,
                (end.y - point.y) / adjacent_length,
            );
            let w = end_width(doc, adj, id);
            let far_w = end_width(doc, adj, other(adj, id));
            let a = point.offset(v.y * w * side, -v.x * w * side);
            let direction = subtract(
                opposite.offset(-u.y * far_width * side, u.x * far_width * side),
                start,
            );
            let adjacent_direction =
                subtract(end.offset(v.y * far_w * side, -v.x * far_w * side), a);
            let denominator = cross(direction, adjacent_direction);
            if denominator.abs() < 0.001 {
                return start;
            }
            let t = cross(subtract(a, start), adjacent_direction) / denominator;
            let intersection = start.offset(direction.x * t, direction.y * t);
            let offset = subtract(intersection, point);
            let limit = (4. * width.max(w)).min(0.45 * length.min(adjacent_length));
            let scale = (limit / offset.distance(Point::default()).max(0.001)).min(1.);
            point.offset(offset.x * scale, offset.y * scale)
        };
        [corner(1.), corner(-1.)]
    }
    fn centered_caps(
        &self,
        b: &Bond,
        start: Point,
        end: Point,
        offset: f32,
    ) -> [Option<[Point; 2]>; 2] {
        if !self.centered(b) {
            return [None, None];
        }
        [
            self.centered_cap(b, b.a, start, end, offset)
                .map(|(cap, _)| cap),
            self.centered_cap(b, b.b, end, start, -offset)
                .map(|(cap, _)| cap),
        ]
    }
    /// A centered rail as a round-capped line: each end that meets a
    /// neighbour stops on the neighbour's center line, where its cap stays
    /// inside the neighbour's stroke, so the ink is the outline's.
    pub(crate) fn centered_line(
        &self,
        b: &Bond,
        start: Point,
        end: Point,
        offset: f32,
    ) -> Option<(Point, Point)> {
        if !self.centered(b) {
            return None;
        }
        let first = self.centered_cap(b, b.a, start, end, offset);
        let last = self.centered_cap(b, b.b, end, start, -offset);
        (first.is_some() || last.is_some()).then(|| {
            (
                first.map_or(start, |(_, at)| at),
                last.map_or(end, |(_, at)| at),
            )
        })
    }
    pub(crate) fn centered_polygon(
        &self,
        b: &Bond,
        start: Point,
        end: Point,
        offset: f32,
    ) -> Option<Vec<Point>> {
        match self.centered_caps(b, start, end, offset) {
            [Some([al, ar]), Some([bl, br])] => Some(vec![al, br, bl, ar]),
            [None, None] => None,
            caps => {
                // Retain the existing round end in one silhouette, so rear
                // opacity never paints overlapping pieces of the same rail.
                let mut points =
                    crate::rear_opacity::capsule(start, end, self.doc.drawing_style.line_width());
                if let Some(cap) = caps[0] {
                    points.truncate(points.len() / 2);
                    points.extend(cap);
                } else if let Some(cap) = caps[1] {
                    points.drain(..points.len() / 2);
                    points.extend(cap);
                }
                // Match the winding of the other joined bond outlines.
                points.reverse();
                Some(points)
            }
        }
    }
    fn centered_cap(
        &self,
        b: &Bond,
        id: u64,
        point: Point,
        opposite: Point,
        offset: f32,
    ) -> Option<([Point; 2], Point)> {
        let length = point.distance(opposite).max(0.001);
        let u = Point::new(
            (opposite.x - point.x) / length,
            (opposite.y - point.y) / length,
        );
        let origin = point.offset(u.y * offset, -u.x * offset);
        if self
            .atoms
            .get(&id)
            .is_none_or(|site| site.position.distance(origin) > 0.001 || site.visible)
        {
            return None;
        }
        // Both rail edges meet the same neighbour on the rail's side.
        let side = offset.signum();
        let (adj, end, _) = self
            .neighbors(b, id)
            .filter_map(|adj| {
                let end = self.atoms.get(&other(adj, id))?.position;
                let v = subtract(end, origin);
                let angle = (side * cross(u, v).atan2(u.x * v.x + u.y * v.y))
                    .rem_euclid(std::f32::consts::TAU);
                (v.distance(Point::default()) > 0.001
                    && angle > 0.001
                    && angle < std::f32::consts::PI - 0.001)
                    .then_some((adj, end, angle))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        if !matches!(adj.display.as_str(), "plain" | "solid") {
            return None;
        }
        let adjacent_length = origin.distance(end).max(0.001);
        let v = Point::new(
            (end.x - origin.x) / adjacent_length,
            (end.y - origin.y) / adjacent_length,
        );
        let width = self.doc.drawing_style.line_width() / 2.;
        // Extend across the unchanged neighbour up to its far edge.
        let edge_side = -side;
        let a = origin.offset(v.y * width * edge_side, -v.x * width * edge_side);
        let adjacent_direction = subtract(
            end.offset(v.y * width * edge_side, -v.x * width * edge_side),
            a,
        );
        let limit = (offset.abs() + 4. * width).min(0.45 * length.min(adjacent_length));
        let corner = |side: f32| {
            let start = point.offset(-u.y * width * side, u.x * width * side);
            let direction = subtract(
                opposite.offset(-u.y * width * side, u.x * width * side),
                start,
            );
            let denominator = cross(direction, adjacent_direction);
            if denominator.abs() < 0.001 {
                return None;
            }
            let t = cross(subtract(a, start), adjacent_direction) / denominator;
            let intersection = start.offset(direction.x * t, direction.y * t);
            // Reject distant intersections without moving a rail edge sideways.
            (intersection.distance(point) <= limit).then_some(intersection)
        };
        let cap = [corner(1.)?, corner(-1.)?];
        // Where the rail's center line crosses the neighbour's.
        let t = cross(subtract(origin, point), v) / cross(u, v);
        Some((cap, point.offset(u.x * t, u.y * t)))
    }
    /// Whether another bond meeting `b` at atom `id` has another color.
    pub(crate) fn mixed(&self, b: &Bond, id: u64) -> bool {
        self.neighbors(b, id).any(|adj| adj.color != b.color)
    }
    /// The bond whose outline continues `b`'s through unlabelled atom `id`
    /// around their outer corner, a gap of at least a half turn that butt
    /// ends leave open, so their lines join there with a mitre. A corner
    /// whose mitre `cap` shortens (very sharp, or on short bonds) has none.
    pub(crate) fn across_open_side(&self, b: &Bond, id: u64) -> Option<&Bond> {
        let atom = self.atoms.get(&id)?;
        let point = atom.position;
        let u = subtract(self.atoms.get(&other(b, id))?.position, point);
        let mut gaps = [(f32::INFINITY, None), (f32::INFINITY, None)];
        for adj in self.neighbors(b, id) {
            let Some(end) = self.atoms.get(&other(adj, id)) else {
                continue;
            };
            let v = subtract(end.position, point);
            let turn = cross(u, v).atan2(u.x * v.x + u.y * v.y);
            for (gap, side) in gaps.iter_mut().zip([1., -1.]) {
                let angle = (side * turn).rem_euclid(std::f32::consts::TAU);
                if angle > 0.001 && angle < gap.0 {
                    *gap = (angle, Some(adj));
                }
            }
        }
        let (gap, adj) = gaps.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        let adj = adj.filter(|_| !atom.visible && gap > std::f32::consts::PI - 0.001)?;
        // The mitre tip's distance from the atom, and cap's limit on it.
        let width = half_width(self.doc, b);
        let tip = width / ((std::f32::consts::TAU - gap) / 2.).sin();
        let adjacent = point.distance(self.atoms.get(&other(adj, id))?.position);
        (tip <= (4. * width).min(0.45 * u.distance(Point::default()).min(adjacent))).then_some(adj)
    }
    pub fn polygon(&self, b: &Bond, start: Point, end: Point) -> Vec<Point> {
        let [al, ar] = self.cap(b, b.a, start, end);
        let [bl, br] = self.cap(b, b.b, end, start);
        let mut points = vec![al, br];
        let cap = |id, at: Point, corner: Point, points: &mut Vec<Point>| {
            let Some(site) = self.atoms.get(&id) else {
                return;
            };
            if site.visible || site.position.distance(at) >= 0.001 {
                return;
            }
            if site.terminal && matches!(b.display.as_str(), "plain" | "solid") {
                // Keep a free end round when the other end needs a mitre.
                // Walk clockwise from the existing corner. As in a clipped
                // round stroke, keep one silhouette so opacity never doubles.
                const STEPS: usize = 16;
                let (sin, cos) = (std::f64::consts::PI / STEPS as f64).sin_cos();
                let (mut x, mut y) = (f64::from(corner.x - at.x), f64::from(corner.y - at.y));
                points.reserve(STEPS + 1);
                for _ in 1..STEPS {
                    (x, y) = (x * cos + y * sin, y * cos - x * sin);
                    points.push(at.offset(x as f32, y as f32));
                }
            } else if b.display != "hollow_wedge" && self.neighbors(b, id).take(2).count() == 2 {
                // A three-way cap passes through the atom between the shared
                // corners so a colored branch keeps its root.
                points.push(at);
            }
        };
        cap(b.b, end, br, &mut points);
        points.extend([bl, ar]);
        cap(b.a, start, ar, &mut points);
        points
    }
}
#[cfg(test)]
fn cap(doc: &Document, b: &Bond, id: u64, point: Point, opposite: Point) -> [Point; 2] {
    Joins::new(doc).cap(b, id, point, opposite)
}
#[cfg(test)]
pub fn polygon(doc: &Document, b: &Bond, start: Point, end: Point) -> Vec<Point> {
    Joins::new(doc).polygon(b, start, end)
}

pub struct Junction {
    pub color: crate::palette::Color,
    pub parts: Vec<(usize, Vec<Point>)>,
    pub underlay: bool,
}

/// Mixed-color sectors share exact edges but are antialiased separately.
/// Paint their union underneath the color paths to close transparent seams.
/// Keep the concave boundaries: a convex hull would fill the notch between
/// the thin ring edge and the substituent at a thick/thin/branch junction.
impl Joins<'_> {
    pub fn junctions(&self) -> Vec<Junction> {
        let doc = self.doc;
        let mut result = Vec::new();
        let collapsed = crate::abbreviations::Membership::new(doc);
        for atom in &doc.atoms {
            if !collapsed.atom_visible(atom.id)
                || self.atoms.get(&atom.id).is_none_or(|site| site.visible)
            {
                continue;
            }
            let incident = self
                .incident
                .get(&atom.id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let Some((_, first)) = incident.first() else {
                continue;
            };
            let underlay = incident.iter().any(|(_, b)| b.color != first.color);
            if incident.len() < 3
                || !underlay && incident.iter().all(|(_, b)| b.display != "hollow_wedge")
            {
                continue;
            }
            let mut parts = Vec::new();
            for (index, bond) in incident {
                let end_id = other(bond, atom.id);
                let Some(end) = self.atoms.get(&end_id) else {
                    continue;
                };
                let length = atom.position.distance(end.position);
                if length < 0.001 {
                    continue;
                }
                let [left, right] = self.cap(bond, atom.id, atom.position, end.position);
                if !underlay || bond.display == "hollow_wedge" {
                    // A hollow wedge keeps its open interior; only its root joins
                    // the shared atom, not a filled segment along its length.
                    let mut triangle = vec![left, right, atom.position];
                    if cross(subtract(right, left), subtract(atom.position, left)) > 0. {
                        triangle.reverse();
                    }
                    parts.push((*index, triangle));
                    continue;
                }
                let width = end_width(doc, bond, atom.id);
                let u = Point::new(
                    (end.position.x - atom.position.x) / length,
                    (end.position.y - atom.position.y) / length,
                );
                let along =
                    |p: Point| (p.x - atom.position.x) * u.x + (p.y - atom.position.y) * u.y;
                // Extend beyond both miter corners to avoid self-intersecting
                // short strips, while staying in the bond's near half.
                let reach = (2. * half_width(doc, bond))
                    .max(along(left).max(along(right)) + width)
                    .min(length * 0.5);
                let far_width = width + (end_width(doc, bond, end_id) - width) * reach / length;
                let far = atom.position.offset(u.x * reach, u.y * reach);
                parts.push((
                    *index,
                    vec![
                        left,
                        far.offset(-u.y * far_width, u.x * far_width),
                        far.offset(u.y * far_width, -u.x * far_width),
                        right,
                        atom.position,
                    ],
                ));
            }
            result.push(Junction {
                color: incident
                    .iter()
                    .map(|(_, b)| b.color)
                    .min()
                    .unwrap_or(first.color),
                parts,
                underlay,
            });
        }
        result
    }
}
#[cfg(test)]
mod tests;
