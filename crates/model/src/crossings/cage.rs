//! Crossing and rim rules for closed, spatial, trivalent components.
use super::{
    Gap, MIN_CROSSING_CLEARANCE_PT, Rail, Rails, Segment, Sides, cross, cuts_rail, delta, depth,
};
use crate::{
    document::{Document, Point},
    polygon::{closed_edges, convex_hull},
    rear_opacity::Paint,
    scene::graph::Graph,
};
use std::collections::HashSet;

/// A projected crossing should separate the strokes clearly in both XY and Z.
const MIN_ANGLE_SINE: f32 = 0.42261827; // sin(25°)
const MIN_DEPTH_RATIO: f32 = 0.18;

#[derive(Default)]
pub(crate) struct Cages {
    bonds: Vec<Option<CageBond>>,
}

#[derive(Clone, Copy)]
struct CageBond {
    component: u64,
    rim: bool,
}

impl Cages {
    pub(super) fn new(doc: &Document, graph: &Graph<'_>) -> Self {
        let mut result = Self::default();
        let mut visited = HashSet::new();
        let depth_threshold = doc.drawing_style.bond_length_world * MIN_DEPTH_RATIO;
        for seed in &doc.atoms {
            if graph.degree(seed.id) < 3 || !graph.atom_visible(seed.id) || !visited.insert(seed.id)
            {
                continue;
            }
            let mut pending = vec![seed.id];
            let mut points = Vec::new();
            let mut bonds = Vec::new();
            let mut closed = true;
            let (mut near, mut far) = (seed.depth, seed.depth);
            while let Some(id) = pending.pop() {
                let Some(atom) = graph.atom(id) else {
                    continue;
                };
                points.push((atom.position, id));
                near = near.max(atom.depth);
                far = far.min(atom.depth);
                let mut degree = 0;
                for (index, bond) in graph.bonds(id) {
                    let other = if bond.a == id { bond.b } else { bond.a };
                    if other == id
                        || !bond.is_covalent()
                        || !graph.bond_visible(id, other)
                        || graph.atom(other).is_none_or(|a| !a.centroid.is_empty())
                    {
                        continue;
                    }
                    degree += 1;
                    if id < other {
                        bonds.push(index);
                    }
                    if visited.insert(other) {
                        pending.push(other);
                    }
                }
                closed &= degree == 3 && atom.centroid.is_empty();
            }
            if !closed || points.len() < 4 || near - far < depth_threshold {
                continue;
            }
            let hull = convex_hull(&mut points);
            if hull.len() < 3 {
                continue;
            }
            result.bonds.resize(doc.bonds.len(), None);
            let epsilon = doc.drawing_style.bond_length_world.max(1.) * 0.0001;
            for index in bonds {
                if let Some(slot) = result.bonds.get_mut(index)
                    && let Some((a, b)) = graph.ends(index)
                {
                    let rim = closed_edges(&hull).any(|((p, _), (q, _))| {
                        crate::graphics::segment_distance(a, p, q) <= epsilon
                            && crate::graphics::segment_distance(b, p, q) <= epsilon
                    });
                    *slot = Some(CageBond {
                        component: seed.id,
                        rim,
                    });
                }
            }
        }
        result
    }

    pub(super) fn together(&self, a: usize, b: usize) -> bool {
        self.bond(a)
            .zip(self.bond(b))
            .is_some_and(|(a, b)| a.component == b.component)
    }

    pub(crate) fn on_rim(&self, bond: usize) -> bool {
        self.bond(bond).is_some_and(|bond| bond.rim)
    }

    fn bond(&self, index: usize) -> Option<CageBond> {
        self.bonds.get(index).copied().flatten()
    }
}

/// A genuine transverse crossing of the bond centre lines, with enough
/// retained depth to tell the two strokes apart.
pub(super) fn intersection(
    doc: &Document,
    graph: &Graph<'_>,
    (i, a, b): Segment,
    (j, c, d): Segment,
) -> Option<(f32, f32, f32)> {
    let (ab, cd, ac) = (delta(a, b), delta(c, d), delta(a, c));
    let determinant = cross(ab, cd);
    if determinant.abs() < 0.001
        || determinant.abs() < MIN_ANGLE_SINE * a.distance(b) * c.distance(d)
    {
        return None;
    }
    let (t, u) = (cross(ac, cd) / determinant, cross(ac, ab) / determinant);
    if !(0. ..=1.).contains(&t) || !(0. ..=1.).contains(&u) {
        return None;
    }
    let dz = depth::at(graph, doc.bonds.get(i)?, t)? - depth::at(graph, doc.bonds.get(j)?, u)?;
    let separation = dz.abs();
    (separation >= doc.drawing_style.bond_length_world * MIN_DEPTH_RATIO)
        .then_some((t, u, separation))
}

/// Keep the perpendicular front-ink band and clearance fixed at a crossing.
/// Multiple rails contribute one band, so rear ink cannot appear between them.
pub(super) fn cut_at_crossing(
    sides: &Sides<'_>,
    opacity: &Paint,
    ((rear, from, to), under): (Segment, &Rails),
    ((front, over_from, over_to), over): (Segment, &Rails),
    gaps: &mut Vec<Gap>,
) {
    if over.strokes.is_empty() {
        return;
    }
    let length = from.distance(to);
    let front_length = over_from.distance(over_to);
    let axis = Point::new((to.x - from.x) / length, (to.y - from.y) / length);
    let along = Point::new(
        (over_to.x - over_from.x) / front_length,
        (over_to.y - over_from.y) / front_length,
    );
    let (front_lo, front_hi) = over.band();
    let doc = sides.doc;
    let (Some(rear_bond), Some(front_bond)) = (doc.bonds.get(rear), doc.bonds.get(front)) else {
        return;
    };
    let clearance = doc.drawing_style.world(MIN_CROSSING_CLEARANCE_PT)
        + super::overshoot(&doc.drawing_style, front_bond);
    let earlier = gaps.len();
    for (rail, filter) in under.filters() {
        let Some(span) = sides.painted_span(rear_bond, opacity, rail) else {
            continue;
        };
        let (origin, direction) = rail.line(from, axis);
        let speed = cross(along, direction);
        if speed.abs() < MIN_ANGLE_SINE {
            continue;
        }
        let offset = cross(along, delta(over_from, origin));
        // The rear stroke itself needs room beyond the front ink's clearance.
        let pad = clearance + rail.width * 0.5;
        let a = (front_lo - pad - offset) / speed;
        let b = (front_hi + pad - offset) / speed;
        let (low, high) = (a.min(b), a.max(b));
        if high <= span.0 || low >= span.1 {
            continue;
        }
        gaps.push(Gap {
            origin: from,
            axis,
            low,
            high,
            rail: filter,
            min: 2. * rail.width,
            #[cfg(test)]
            front: Some(front),
        });
        if !fits(rail, span, gaps) {
            // A bond crossing either clears the front ink on its rails or
            // retains the complete overlap for depth shading.
            gaps.truncate(earlier);
            return;
        }
    }
}

/// A new cut must leave two stroke widths of ink in every remaining piece.
/// Overlapping gaps count only once against the one-third budget.
fn fits(rail: Rail, (start, end): (f32, f32), gaps: &[Gap]) -> bool {
    let mut intervals: Vec<_> = gaps
        .iter()
        .filter(|g| cuts_rail(g, rail) && g.high > start && g.low < end)
        .map(|g| (g.low.max(start), g.high.min(end)))
        .collect();
    intervals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut cursor = start;
    let mut removed = 0.;
    let minimum = 2. * rail.width;
    for (low, high) in intervals {
        // A cut must also leave the real stroke connected to both ends.
        // Trimming all the way to an atom can strand its separately drawn junction.
        if (cursor == start || low > cursor) && low - cursor < minimum {
            return false;
        }
        removed += (high - cursor.max(low)).max(0.);
        cursor = cursor.max(high);
    }
    end - cursor >= minimum && removed <= (end - start) / 3.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_requires_intersection_angle_and_depth() {
        let mut doc = Document::default();
        let a = doc.add_atom("C", Point::new(-40., 0.));
        let b = doc.add_atom("C", Point::new(40., 0.));
        let c = doc.add_atom("C", Point::new(-40., -4.));
        let d = doc.add_atom("C", Point::new(40., 4.));
        doc.add_bond(a, b, 1, "plain");
        doc.add_bond(c, d, 1, "plain");
        let intersects = |doc: &Document| {
            let graph = Graph::new(doc);
            let (a, b) = graph.ends(0).unwrap();
            let (c, d) = graph.ends(1).unwrap();
            intersection(doc, &graph, (0, a, b), (1, c, d)).is_some()
        };
        for id in [c, d] {
            doc.atom_mut(id).unwrap().depth = 20.;
        }
        assert!(!intersects(&doc), "shallow crossing");
        for (id, y) in [(c, -40.), (d, 40.)] {
            let atom = doc.atom_mut(id).unwrap();
            atom.position = Point::new(0., y);
            atom.depth = 3.;
        }
        assert!(!intersects(&doc), "near the same depth");
        for id in [c, d] {
            doc.atom_mut(id).unwrap().depth = 20.;
        }
        assert!(intersects(&doc), "clear transverse crossing");
        for id in [c, d] {
            doc.atom_mut(id).unwrap().position.x = 41.;
        }
        assert!(!intersects(&doc), "only the extensions intersect");
    }

    #[test]
    fn cuts_keep_a_fixed_perpendicular_width_and_refuse_stubs() {
        let mut doc = Document::default();
        let a = doc.add_atom("C", Point::new(-34., 0.));
        let b = doc.add_atom("C", Point::new(34., 0.));
        let c = doc.add_atom("C", Point::new(0., -40.));
        let d = doc.add_atom("C", Point::new(0., 40.));
        doc.add_bond(a, b, 1, "plain");
        doc.add_bond(c, d, 1, "plain");
        let cut = |doc: &Document, gaps: &mut Vec<_>| {
            let sides = Sides::new(doc);
            let opacity = Paint::new(doc);
            let data = |index| {
                let (a, b) = sides.faces().graph().ends(index).unwrap();
                ((index, a, b), sides.rails(&doc.bonds[index], &opacity))
            };
            let (rear, under) = data(0);
            let (front, over) = data(1);
            cut_at_crossing(&sides, &opacity, (rear, &under), (front, &over), gaps);
        };
        let mut gaps = Vec::new();
        cut(&doc, &mut gaps);
        assert_eq!(gaps.len(), 1);
        let normal_width = gaps[0].high - gaps[0].low;
        for (id, x) in [(c, -40.), (d, 40.)] {
            doc.atom_mut(id).unwrap().position.x = x;
        }
        gaps.clear();
        cut(&doc, &mut gaps);
        assert_eq!(gaps.len(), 1);
        let projected = (gaps[0].high - gaps[0].low) * std::f32::consts::FRAC_1_SQRT_2;
        assert!((projected - normal_width).abs() < 0.001);

        gaps.clear();
        let near_end = -34. + normal_width / 2. + doc.drawing_style.line_width();
        for id in [c, d] {
            doc.atom_mut(id).unwrap().position.x = near_end;
        }
        cut(&doc, &mut gaps);
        assert!(gaps.is_empty(), "a narrow leftover would look like a stub");
        for id in [c, d] {
            doc.atom_mut(id).unwrap().position.x = -34. + doc.drawing_style.line_width();
        }
        cut(&doc, &mut gaps);
        assert!(gaps.is_empty(), "a gap must not detach the atom junction");
        for (id, x) in [(a, -normal_width), (b, normal_width), (c, 0.), (d, 0.)] {
            doc.atom_mut(id).unwrap().position.x = x;
        }
        cut(&doc, &mut gaps);
        assert!(
            gaps.is_empty(),
            "the cut would exceed one third of the bond"
        );

        for (id, x) in [(a, -4. * normal_width), (b, 4. * normal_width)] {
            doc.atom_mut(id).unwrap().position.x = x;
        }
        for x in [-2. * normal_width, 0., 2. * normal_width] {
            for id in [c, d] {
                doc.atom_mut(id).unwrap().position.x = x;
            }
            cut(&doc, &mut gaps);
        }
        assert_eq!(gaps.len(), 2, "the cuts share one budget per rail");
    }
}
