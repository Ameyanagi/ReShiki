//! Crossing clearance for cubic aromatic circles and partial ring curves.
use super::{Gap, Sides, Stroke, clearance, cross, crossing_gap, delta, depth, overshoot};
use crate::{
    aromatic::Circle,
    document::{Document, Point},
    graphics::{PathCommand, flattened},
    scene::Primitive,
};

#[derive(Clone, Copy)]
struct Mask {
    origin: Point,
    axis: Point,
    length: f32,
    /// Kept band across the axis normal, as rail offsets.
    lo: f32,
    hi: f32,
}
impl Mask {
    fn local(self, p: Point) -> Point {
        let d = delta(self.origin, p);
        Point::new(
            d.x * self.axis.x + d.y * self.axis.y,
            -d.x * self.axis.y + d.y * self.axis.x,
        )
    }
    fn inside(self, p: Point) -> bool {
        let p = self.local(p);
        p.x >= 0. && p.x <= self.length && p.y >= self.lo && p.y <= self.hi
    }
}
fn split([p, a, b, q]: [Point; 4], t: f32) -> ([Point; 4], [Point; 4]) {
    let lerp = |a: Point, b: Point| a.offset((b.x - a.x) * t, (b.y - a.y) * t);
    let (pa, ab, bq) = (lerp(p, a), lerp(a, b), lerp(b, q));
    let (left, right) = (lerp(pa, ab), lerp(ab, bq));
    let center = lerp(left, right);
    ([p, pa, left, center], [center, right, bq, q])
}
fn keep((lo, hi): (f32, f32), out: &mut Vec<(f32, f32)>) {
    if let Some((_, end)) = out.last_mut()
        && *end == lo
    {
        *end = hi;
    } else {
        out.push((lo, hi));
    }
}
fn outside(curve: [Point; 4], mask: Mask, depth: u8, range: (f32, f32), out: &mut Vec<(f32, f32)>) {
    let points = curve.map(|p| mask.local(p));
    // The Bézier curve lies in its control hull. Keep parameter intervals when
    // that hull misses the finite bond mask, preserving smooth vector output.
    if points.iter().all(|p| p.x < 0.)
        || points.iter().all(|p| p.x > mask.length)
        || points.iter().all(|p| p.y < mask.lo)
        || points.iter().all(|p| p.y > mask.hi)
    {
        keep(range, out);
    } else if !curve.iter().all(|p| mask.inside(*p)) {
        let (left, right) = split(curve, 0.5);
        if depth >= 18 {
            if left.last().is_some_and(|p| !mask.inside(*p)) {
                keep(range, out);
            }
        } else {
            let (lo, hi) = range;
            let middle = (lo + hi) * 0.5;
            outside(left, mask, depth + 1, (lo, middle), out);
            outside(right, mask, depth + 1, (middle, hi), out);
        }
    }
}
fn cut_curve(commands: &[PathCommand], mask: Mask) -> Vec<PathCommand> {
    let mut out = Vec::new();
    let mut cursor = None;
    let mut first = None;
    let mut pen = None;
    for command in commands {
        let (a, b, end) = match *command {
            PathCommand::Move(p) => {
                cursor = Some(p);
                first = Some(p);
                continue;
            }
            PathCommand::Cubic(a, b, p) => (a, b, p),
            PathCommand::Line(p) => {
                let Some(start) = cursor else { continue };
                (start, p, p)
            }
            PathCommand::Close => {
                let (Some(start), Some(end)) = (cursor, first) else {
                    continue;
                };
                if start.distance(end) < 0.0001 {
                    continue;
                }
                (start, end, end)
            }
        };
        let Some(start) = cursor.replace(end) else {
            continue;
        };
        let mut pieces = Vec::new();
        let curve = [start, a, b, end];
        outside(curve, mask, 0, (0., 1.), &mut pieces);
        for (lo, hi) in pieces {
            let prefix = if hi == 1. { curve } else { split(curve, hi).0 };
            let [from, a, b, to] = if lo == 0. {
                prefix
            } else {
                split(prefix, lo / hi).1
            };
            if pen != Some(from) {
                out.push(PathCommand::Move(from));
            }
            out.push(PathCommand::Cubic(a, b, to));
            pen = Some(to);
        }
    }
    out
}

/// Return the visible curve and any gaps needed in bonds behind it. Ring
/// outlines themselves are excluded; the circle inherits its ring's depth.
pub(crate) fn ring_stroke(
    doc: &Document,
    ring: &Circle,
    stroke: Primitive,
    opacity: &crate::rear_opacity::Paint,
) -> (Primitive, Vec<(usize, Gap)>) {
    ring_stroke_with(doc, ring, stroke, opacity, &Sides::new(doc))
}

/// [`ring_stroke`] sharing one rail lookup across a scene's ring strokes.
pub(crate) fn ring_stroke_with(
    doc: &Document,
    ring: &Circle,
    mut stroke: Primitive,
    opacity: &crate::rear_opacity::Paint,
    sides: &Sides<'_>,
) -> (Primitive, Vec<(usize, Gap)>) {
    let Primitive::Path {
        commands,
        style,
        filled: false,
    } = &mut stroke
    else {
        return (stroke, Vec::new());
    };
    let paths = flattened(commands);
    let bounds = commands.iter().flat_map(PathCommand::iter_points).fold(
        None::<(Point, Point)>,
        |bounds, p| {
            Some(match bounds {
                None => (p, p),
                Some((lo, hi)) => (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                ),
            })
        },
    );
    let Some((lo, hi)) = bounds else {
        return (stroke, Vec::new());
    };
    // The scene's shared index: ring bonds come from their atoms' bonds, and
    // bond ends resolve without scanning all atoms for every ring/bond pair.
    debug_assert!(std::ptr::eq(doc, sides.doc));
    let graph = sides.faces().graph();
    let ring_bonds = || {
        ring.atoms
            .iter()
            .flat_map(|id| graph.bonds(*id))
            .filter(|(_, b)| ring.contains_bond(b.a, b.b))
    };
    let rank = ring_bonds()
        .map(|(i, b)| (b.z_order, i))
        .max()
        .unwrap_or_default();
    let mut gaps = Vec::new();
    let atoms: Option<Vec<_>> = ring.atoms.iter().map(|id| graph.atom(*id)).collect();
    let plane = atoms.and_then(|atoms| {
        depth::Plane::fit(&atoms).or_else(|| depth::Plane::least_squares(&atoms))
    });
    let projected = ring_bonds().any(|(_, b)| b.projection);
    // Reject distant segments before checking ring membership and
    // abbreviation visibility.
    for (index, bond) in doc.bonds.iter().enumerate() {
        let Some((a, b)) = graph.ends(index) else {
            continue;
        };
        if a.x.min(b.x) > hi.x || a.x.max(b.x) < lo.x || a.y.min(b.y) > hi.y || a.y.max(b.y) < lo.y
        {
            continue;
        }
        if ring.contains_bond(bond.a, bond.b) || !graph.bond_visible(bond.a, bond.b) {
            continue;
        }
        let length = a.distance(b);
        if length < 0.1 {
            continue;
        }
        let ab = delta(a, b);
        let mut hits = Vec::new();
        for edge in paths.iter().flat_map(|path| path.windows(2)) {
            let [c, d] = edge else { continue };
            let cd = delta(*c, *d);
            let determinant = cross(ab, cd);
            if determinant.abs() < 0.00001 {
                continue;
            }
            let ac = delta(a, *c);
            let t = cross(ac, cd) / determinant;
            let u = cross(ac, ab) / determinant;
            if (0.04..0.96).contains(&t) && (0.0..=1.0).contains(&u) {
                let sine = determinant.abs() / (length * c.distance(*d)).max(0.0001);
                hits.push((t, sine));
            }
        }
        if hits.is_empty() {
            continue;
        }
        let axis = Point::new(ab.x / length, ab.y / length);
        // A front double bond's side rail must clear the curve too.
        let rails = sides.rails(bond, opacity);
        let (lo, hi) = rails.band();
        // The cut curve's round caps reach back half its width.
        let curve_half = doc.drawing_style.world(style.width_pt) * 0.5;
        let gap = crossing_gap(
            &doc.drawing_style,
            curve_half + overshoot(&doc.drawing_style, bond),
        );
        let (lo, hi) = (lo - gap, hi + gap);
        let layer = depth::layer(graph, bond, &ring.atoms, projected);
        let front = |t: f32| {
            if layer == rank.0
                && let Some((plane, z)) = plane.as_ref().zip(depth::at(graph, bond, t))
            {
                let dz = z - plane.at(a.offset(ab.x * t, ab.y * t));
                if dz.abs() > 0.001 {
                    return dz > 0.;
                }
            }
            (layer, index) > rank
        };
        hits.retain(|(t, _)| {
            if front(*t) {
                opacity.bond(bond, *t) >= 1.
            } else {
                opacity.owned_at(doc, &ring.atoms, a.offset(ab.x * *t, ab.y * *t)) >= 1.
            }
        });
        if hits.is_empty() {
            continue;
        }
        if hits.iter().all(|(t, _)| front(*t)) {
            *commands = cut_curve(
                commands,
                Mask {
                    origin: a,
                    axis,
                    length,
                    lo,
                    hi,
                },
            );
        } else {
            for (t, sine) in hits.iter().copied().filter(|(t, _)| front(*t)) {
                // A single bond can pass in front of the far side and
                // behind the near side. Cut only this foreground crossing.
                let half = hi.max(-lo);
                let reach = (half + doc.drawing_style.world(style.width_pt)) / sine.max(0.15);
                let low = (t * length - reach).max(0.);
                let high = (t * length + reach).min(length);
                *commands = cut_curve(
                    commands,
                    Mask {
                        origin: a.offset(axis.x * low, axis.y * low),
                        axis,
                        length: high - low,
                        lo,
                        hi,
                    },
                );
            }
            // Clear the curve for every rail of the bond where it lies
            // behind. Each flattened piece of the curve clears only its own
            // finite ink, so a cut never reaches a crossing in front.
            for edge in paths.iter().flat_map(|path| path.windows(2)) {
                let [c, d] = edge else { continue };
                for (line, rail) in rails.filters() {
                    // The cut rail's round caps and corners reach back half its width.
                    let half = doc.drawing_style.world(style.width_pt) * 0.5
                        + crossing_gap(&doc.drawing_style, line.width * 0.5);
                    let curve = Stroke {
                        from: *c,
                        to: *d,
                        ends: half,
                        band: (-half, half),
                    };
                    let Some((low, high)) = clearance(curve, line.line(a, axis)) else {
                        continue;
                    };
                    let t = ((low + high) * 0.5 / length).clamp(0., 1.);
                    if high < 0. || low > length || front(t) {
                        continue;
                    }
                    // Stop the cut where the bond comes in front of the ring.
                    let in_front = |s: f32| front((s / length).clamp(0., 1.));
                    let clip = |mut inside: f32, mut outside: f32| {
                        if !in_front(outside) {
                            return outside;
                        }
                        for _ in 0..12 {
                            let middle = (inside + outside) * 0.5;
                            if in_front(middle) {
                                outside = middle;
                            } else {
                                inside = middle;
                            }
                        }
                        inside
                    };
                    let middle = t * length;
                    let (low, high) = (clip(middle, low), clip(middle, high));
                    if opacity.owned_at(doc, &ring.atoms, a.offset(ab.x * t, ab.y * t)) >= 1. {
                        gaps.push((
                            index,
                            Gap {
                                origin: a,
                                axis,
                                low,
                                high,
                                rail,
                                min: line.width,
                                #[cfg(test)]
                                front: None,
                            },
                        ));
                    }
                }
            }
        }
    }
    (stroke, gaps)
}
