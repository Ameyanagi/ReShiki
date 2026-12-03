//! Drawing depth at crossings; never changes chemical connectivity.
use crate::{
    document::{Document, Point},
    scene::Primitive,
};
mod cage;
pub(crate) use cage::Cages;
mod depth;
pub use depth::bond_over;
mod ring_strokes;
pub(crate) use ring_strokes::{ring_stroke, ring_stroke_with};
#[derive(Debug, Clone, Copy)]
pub struct Gap {
    origin: Point,
    axis: Point,
    low: f32,
    high: f32,
    /// For a multi-rail bond, the one rail (and offset tolerance) this gap
    /// cuts: its rails pass under the front ink at different places.
    rail: Option<(Rail, f32)>,
    /// Pieces the gap leaves shorter than this (a stroke width) are dropped,
    /// so no dots or stubs remain.
    min: f32,
    #[cfg(test)]
    front: Option<usize>,
}
fn cross(a: Point, b: Point) -> f32 {
    a.x * b.y - a.y * b.x
}
fn delta(a: Point, b: Point) -> Point {
    Point::new(b.x - a.x, b.y - a.y)
}
/// One stroke of a bond as the scene draws it: the part of the bond it
/// covers (distance from the bond's start), its centerline offsets across
/// the bond's scene normal (-uy, ux) at the two ends of that part, its
/// width, and whether it is a crossed double's diagonal.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rail {
    span: (f32, f32),
    offset: (f32, f32),
    width: f32,
    crossed: bool,
}
impl Rail {
    /// The centerline offset at distance `s` from the bond's start.
    fn at(&self, s: f32) -> f32 {
        let length = self.span.1 - self.span.0;
        if length.abs() < 1e-6 {
            return self.offset.0;
        }
        self.offset.0 + (self.offset.1 - self.offset.0) * (s - self.span.0) / length
    }
    /// The centerline of this rail of the bond from `from` along unit `axis`:
    /// its point at distance 0 along the bond and its step per unit distance.
    fn line(&self, from: Point, axis: Point) -> (Point, Point) {
        let (offset, slope) = (self.at(0.), self.at(1.) - self.at(0.));
        (
            from.offset(-axis.y * offset, axis.x * offset),
            Point::new(axis.x - axis.y * slope, axis.y + axis.x * slope),
        )
    }
}
type RailFilter = (Rail, Option<(Rail, f32)>);

pub(crate) struct Rails {
    strokes: Vec<Rail>,
    /// Strokes a gap can cut one at a time. Hashes and hollow wedges draw
    /// their ink across the bond, so every gap cuts all of it.
    separate: bool,
    filters: std::cell::OnceCell<Vec<RailFilter>>,
}
impl Rails {
    /// The band of offsets the strokes' ink covers, each by its own width.
    fn band(&self) -> (f32, f32) {
        self.strokes.iter().fold((0., 0.), |(lo, hi), r| {
            let half = r.width * 0.5;
            (
                lo.min(r.offset.0.min(r.offset.1) - half),
                hi.max(r.offset.0.max(r.offset.1) + half),
            )
        })
    }
    /// The hull edge is the unshifted rail of an asymmetric bond, or
    /// the outward rail of an explicitly centered one.
    fn backbone(&self, outward: f32) -> Option<&Rail> {
        self.strokes
            .iter()
            .find(|rail| rail.offset == (0., 0.))
            .or_else(|| {
                self.strokes.iter().max_by(|a, b| {
                    (outward * (a.offset.0 + a.offset.1))
                        .total_cmp(&(outward * (b.offset.0 + b.offset.1)))
                })
            })
    }

    /// Each stroke with its gap filter; a single rail needs none.
    fn filters(&self) -> impl Iterator<Item = RailFilter> + '_ {
        self.filters
            .get_or_init(|| {
                let mut nearest = f32::INFINITY;
                for (i, a) in self.strokes.iter().enumerate() {
                    for b in self.strokes.iter().skip(i + 1) {
                        let apart =
                            (a.offset.0 - b.offset.0).abs() + (a.offset.1 - b.offset.1).abs();
                        nearest = nearest.min(apart * 0.5);
                    }
                }
                let filter = self.separate && self.strokes.len() > 1;
                self.strokes
                    .iter()
                    .map(|r| (*r, filter.then_some((*r, nearest * 0.5))))
                    .collect()
            })
            .iter()
            .copied()
    }
}
/// Resolves where the scene puts each bond's rails, lazily: most crossings
/// involve only single bonds.
pub(crate) struct Sides<'d> {
    doc: &'d Document,
    faces: std::cell::OnceCell<crate::scene::projected_bonds::FaceIndex<'d>>,
    circles: std::cell::OnceCell<Vec<crate::aromatic::Circle>>,
}
impl<'d> Sides<'d> {
    pub(crate) fn new(doc: &'d Document) -> Self {
        Self {
            doc,
            faces: Default::default(),
            circles: Default::default(),
        }
    }
    fn faces(&self) -> &crate::scene::projected_bonds::FaceIndex<'d> {
        self.faces
            .get_or_init(|| crate::scene::projected_bonds::FaceIndex::new(self.doc))
    }
    /// Mirrors the scene's rails: a positioned or face-resolved double keeps
    /// its trimmed second rail, in that rail's own width, on one side
    /// (foreshortened within a projected face), a crossed double runs its
    /// strokes diagonally, and an aromatic bond without a ring circle draws
    /// its inner line toward the ring.
    fn rails(&self, bond: &crate::document::Bond, opacity: &crate::rear_opacity::Paint) -> Rails {
        use crate::bonds::DoublePosition::Auto;
        let style = &self.doc.drawing_style;
        let display = bond.base_display();
        let width_of = |display: &str| {
            if ["bold", "wedge", "hollow_wedge", "hashed", "hash"].contains(&display) {
                style.world(style.bold_width_pt)
            } else {
                style.line_width()
            }
        };
        let width = width_of(display);
        let second = bond.secondary_display.as_deref().map_or(width, width_of);
        let length = self
            .faces()
            .atom(bond.a)
            .zip(self.faces().atom(bond.b))
            .map_or(0., |(a, b)| a.position.distance(b.position));
        let rail = |offset: f32, width: f32| Rail {
            span: (0., length),
            offset: (offset, offset),
            width,
            crossed: false,
        };
        let spacing = style.bond_length_world * style.bond_spacing_ratio;
        let strokes = match bond.order {
            2 if display == "wavy" => {
                // The diagonals run between the label-trimmed ends.
                let span = self
                    .doc
                    .atom(bond.a)
                    .zip(crate::scene::bond_segment(self.doc, bond, None))
                    .map_or((0., length), |(a, (start, end))| {
                        (a.position.distance(start), a.position.distance(end))
                    });
                [-spacing / 2., spacing / 2.]
                    .map(|from| Rail {
                        span,
                        offset: (from, -from),
                        width,
                        crossed: true,
                    })
                    .to_vec()
            }
            2 | 7 => {
                let rails = crate::scene::bond_rails(self.faces(), bond);
                let sided = rails.first().is_some_and(|rail| rail.offset.0 == 0.);
                rails
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, r)| {
                        let width = if index == 0 { width } else { second };
                        if sided
                            && index == 1
                            && let Some(rail) =
                                crate::scene::measured_side_rail(self.faces(), bond, Some(opacity))
                        {
                            let width = crate::scene::secondary_rail_width(bond, style);
                            return self.rail_from_points(bond, rail?.points, width);
                        }
                        if bond.double_position == Auto
                            && sided
                            && index == 1
                            && let Some(projected) = self.projected(bond, r.offset.0, r.trim, width)
                        {
                            return projected;
                        }
                        (length - r.trim.0 - r.trim.1 > 0.1).then_some(Rail {
                            span: (r.trim.0, length - r.trim.1),
                            ..rail(r.offset.0, width)
                        })
                    })
                    .collect()
            }
            4 if self
                .circles
                .get_or_init(|| crate::aromatic::circles(self.doc))
                .iter()
                .any(|c| c.contains_bond(bond.a, bond.b)) =>
            {
                vec![rail(0., width)]
            }
            4 => {
                let side = crate::scene::automatic_double_side(self.faces(), bond).unwrap_or(1.);
                vec![rail(0., width), rail(side * spacing, width)]
            }
            3 => vec![rail(-spacing, width), rail(0., width), rail(spacing, width)],
            6 => [-1.5, -0.5, 0.5, 1.5]
                .map(|k| rail(k * spacing, width))
                .to_vec(),
            _ => vec![rail(0., width)],
        };
        Rails {
            strokes,
            separate: !matches!(display, "hash" | "hashed" | "hollow_wedge"),
            filters: Default::default(),
        }
    }
    /// An automatic double bond's inner rail within its projected face:
    /// `None` keeps the 2D rail, `Some(None)` omits it.
    fn projected(
        &self,
        bond: &crate::document::Bond,
        offset: f32,
        trim: (f32, f32),
        width: f32,
    ) -> Option<Option<Rail>> {
        let a = self.faces().atom(bond.a)?.position;
        let b = self.faces().atom(bond.b)?.position;
        let rail = self
            .faces()
            .rail_depth(bond, a, b, offset, trim, width / 2.)?;
        Some(rail.and_then(|rail| self.rail_from_points(bond, rail.points, width)))
    }

    fn rail_from_points(
        &self,
        bond: &crate::document::Bond,
        (first, last): (Point, Point),
        width: f32,
    ) -> Option<Rail> {
        let a = self.faces().atom(bond.a)?.position;
        let b = self.faces().atom(bond.b)?.position;
        let length = a.distance(b).max(0.001);
        let axis = Point::new((b.x - a.x) / length, (b.y - a.y) / length);
        let (first, last) = (delta(a, first), delta(a, last));
        let along = |p: Point| p.x * axis.x + p.y * axis.y;
        Some(Rail {
            span: (along(first), along(last)),
            offset: (cross(axis, first), cross(axis, last)),
            width,
            crossed: false,
        })
    }
}
/// Ink of a straight stroke: the segment `from`→`to`, padded by `ends` along
/// it, covering offsets `band` across its normal (-uy, ux).
#[derive(Clone, Copy)]
struct Stroke {
    from: Point,
    to: Point,
    ends: f32,
    band: (f32, f32),
}
/// Parameter interval along an under rail (`origin` + s·`direction`, see
/// [`Rail::line`]) that lies inside the over stroke's finite ink. Each rail
/// meets the over ink at its own place, and the finite length keeps a shallow
/// cut off ink that is not there.
fn clearance(over: Stroke, (origin, direction): (Point, Point)) -> Option<(f32, f32)> {
    let length = over.from.distance(over.to);
    if length < 0.001 {
        return None;
    }
    let along = Point::new(
        (over.to.x - over.from.x) / length,
        (over.to.y - over.from.y) / length,
    );
    let normal = Point::new(-along.y, along.x);
    let dot = |a: Point, b: Point| a.x * b.x + a.y * b.y;
    // Solve lo <= start + s·rate <= hi for s.
    let range = |start: f32, rate: f32, (lo, hi): (f32, f32)| {
        if rate.abs() < 1e-6 {
            (lo..=hi)
                .contains(&start)
                .then_some((f32::NEG_INFINITY, f32::INFINITY))
        } else {
            let (a, b) = ((lo - start) / rate, (hi - start) / rate);
            Some((a.min(b), a.max(b)))
        }
    };
    let start = delta(over.from, origin);
    let a = range(
        dot(start, along),
        dot(direction, along),
        (-over.ends, length + over.ends),
    )?;
    let b = range(dot(start, normal), dot(direction, normal), over.band)?;
    let (low, high) = (a.0.max(b.0), a.1.min(b.1));
    (low <= high && low.is_finite() && high.is_finite()).then_some((low, high))
}
/// The convex hull of a front bond's drawn rail centerlines. Its occlusion
/// envelope, every point within a radius of it, covers the space between its
/// rails but not where a trimmed or omitted rail is not drawn.
struct Envelope {
    /// Counterclockwise.
    hull: Vec<Point>,
}
impl Envelope {
    fn new(mut points: Vec<Point>) -> Self {
        points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        points.dedup_by(|a, b| a.distance(*b) < 1e-6);
        if points.len() < 3 {
            return Self { hull: points };
        }
        // Monotone chain: the lower hull, then the upper.
        let mut hull: Vec<Point> = vec![];
        for pass in [points.clone(), points.into_iter().rev().collect()] {
            let start = hull.len();
            for p in pass {
                while hull.len() >= start + 2 {
                    let [.., a, b] = hull.as_slice() else { break };
                    if cross(delta(*a, *b), delta(*a, p)) > 0. {
                        break;
                    }
                    hull.pop();
                }
                hull.push(p);
            }
            hull.pop();
        }
        Self { hull }
    }
    fn distance(&self, p: Point) -> f32 {
        let edges = || self.hull.iter().zip(self.hull.iter().cycle().skip(1));
        if self.hull.len() >= 3 && edges().all(|(a, b)| cross(delta(*a, *b), delta(*a, p)) >= 0.) {
            return 0.;
        }
        edges()
            .map(|(a, b)| crate::graphics::segment_distance(p, *a, *b))
            .fold(f32::INFINITY, f32::min)
    }
    /// The interval of `origin + s·axis`, s in `range`, within `radius`,
    /// and its closest approach. Distance to a convex set is convex along a
    /// line, so a ternary search finds the closest point and bisection the
    /// two boundaries.
    fn span(
        &self,
        origin: Point,
        axis: Point,
        (lo, hi): (f32, f32),
        radius: f32,
    ) -> Option<(f32, f32, f32)> {
        let at = |s: f32| self.distance(origin.offset(axis.x * s, axis.y * s));
        let (mut a, mut b) = (lo, hi);
        for _ in 0..48 {
            let (m1, m2) = (a + (b - a) / 3., b - (b - a) / 3.);
            if at(m1) < at(m2) {
                b = m2;
            } else {
                a = m1;
            }
        }
        let best = (a + b) * 0.5;
        if at(best) > radius {
            return None;
        }
        let edge = |mut inside: f32, mut outside: f32| {
            if at(outside) <= radius {
                return outside;
            }
            for _ in 0..24 {
                let middle = (inside + outside) * 0.5;
                if at(middle) <= radius {
                    inside = middle;
                } else {
                    outside = middle;
                }
            }
            inside
        };
        Some((edge(best, lo), edge(best, hi), best))
    }
}
/// The style's crossing clearance around a stroke whose painted ink reaches
/// `ink` past the rail model (round caps, hash bar ends, wave crests). A
/// smaller clearance still clears that ink, up to the 1.1 pt default, so rear
/// ink never paints over front ink and the default keeps its exact cuts.
pub(super) fn crossing_gap(style: &crate::style::DrawingStyle, ink: f32) -> f32 {
    let default = style.world(crate::style::CROSSING_CLEARANCE_PT);
    style
        .world(style.crossing_clearance_pt)
        .max(ink.min(default))
}

/// How far a front bond's ink reaches past its rails: hash bars end in round
/// caps and single wavy bonds swing past the rail.
pub(super) fn overshoot(style: &crate::style::DrawingStyle, bond: &crate::document::Bond) -> f32 {
    match bond.base_display() {
        "hash" | "hashed" => style.line_width() * 0.5,
        "wavy" if bond.order != 2 => style.line_width() * 1.75,
        _ => 0.,
    }
}

#[cfg(test)]
thread_local! {
    /// Bond pairs the sweep looked at, before any geometry.
    static PAIRS_VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Sorted sweep avoids checking every pair of well-separated molecules.
pub fn gaps(doc: &Document) -> Vec<Vec<Gap>> {
    gaps_with_opacity(doc, &crate::rear_opacity::Paint::new(doc))
}

/// Occlusion: every opaque rear rail loses the part inside a front stroke's
/// envelope (each drawn front rail, padded by both half-widths and the
/// style's crossing clearance). Front and rear follow XYZ depth along the overlap, so one rule
/// covers crossings at any angle, near-parallel overlaps and overlaps beside
/// atoms. Bonds sharing an atom meet there and never cut each other.
fn gaps_with_opacity(doc: &Document, opacity: &crate::rear_opacity::Paint) -> Vec<Vec<Gap>> {
    crossing_plan(doc, opacity, false).0
}

pub(crate) fn scene_crossings(
    doc: &Document,
    opacity: &crate::rear_opacity::Paint,
) -> (Vec<Vec<Gap>>, Vec<Vec<usize>>) {
    crossing_plan(doc, opacity, true)
}

fn crossing_plan(
    doc: &Document,
    opacity: &crate::rear_opacity::Paint,
    paint: bool,
) -> (Vec<Vec<Gap>>, Vec<Vec<usize>>) {
    let mut gaps = vec![vec![]; doc.bonds.len()];
    let sides = Sides::new(doc);
    let style = &doc.drawing_style;
    // The farthest an envelope reaches past a centerline: outer quadruple
    // rails, two bold half-widths and the clearance.
    let pad = style.bond_length_world * style.bond_spacing_ratio * 1.5
        + style.world(style.bold_width_pt)
        + crossing_gap(style, f32::INFINITY)
        + 0.001;
    let graph = sides.faces().graph();
    let mut segments: Vec<_> = doc
        .bonds
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            if !graph.bond_visible(b.a, b.b) {
                return None;
            }
            let (from, to) = graph.ends(i)?;
            Some((i, from, to))
        })
        .collect();
    segments.sort_by(|(_, a, b), (_, c, d)| a.x.min(b.x).total_cmp(&c.x.min(d.x)));
    // A sweep along x over bands of y: a bond meets only the earlier bonds
    // that still reach it along x and lie in the bands it touches. Tall
    // drawings get taller bands, so one bond never spans too many.
    let (top, bottom) = segments
        .iter()
        .flat_map(|(_, a, b)| [a.y, b.y])
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), y| {
            (lo.min(y), hi.max(y))
        });
    let height = (style.bond_length_world + 4. * pad).max((bottom - top) / 4096.);
    let band = |y: f32| ((y - top) / height).floor() as usize;
    // Positions in `segments` of the bonds touching each band.
    let mut active: Vec<Vec<usize>> = vec![vec![]; band(bottom).saturating_add(1)];
    let rails: Vec<std::cell::OnceCell<Rails>> =
        (0..doc.bonds.len()).map(|_| Default::default()).collect();
    let rail = |index: usize| {
        let bond = doc.bonds.get(index)?;
        Some(rails.get(index)?.get_or_init(|| sides.rails(bond, opacity)))
    };
    // The depth of each bond that lies at one depth. Two such bonds at the
    // same depth knock ink out only where their centerlines cross.
    let levels: Vec<_> = doc
        .bonds
        .iter()
        .map(|bond| {
            let (a, b) = (graph.atom(bond.a)?.depth, graph.atom(bond.b)?.depth);
            (a == b).then_some(a)
        })
        .collect();
    let level = |index: usize| levels.get(index).copied().flatten();
    let first_depth = level(0);
    let spatial = first_depth.is_none() || levels.iter().any(|&z| z != first_depth);
    let flat_cages = Cages::default();
    let cages = if spatial {
        sides.faces().cages()
    } else {
        &flat_cages
    };
    let envelopes: Vec<FrontEnvelopes> = (0..doc.bonds.len()).map(|_| Default::default()).collect();
    let front_ink = |front: Segment| {
        Some((
            front,
            rail(front.0)?.strokes.as_slice(),
            envelopes.get(front.0)?,
        ))
    };
    let backbone_envelopes = std::cell::OnceCell::<Vec<FrontEnvelopes>>::new();
    let backbone_ink = |front: Segment| {
        let backbone = rail(front.0)?.backbone(cages.outward(front.0)?)?;
        let envelopes = backbone_envelopes
            .get_or_init(|| (0..doc.bonds.len()).map(|_| Default::default()).collect());
        Some((
            front,
            std::slice::from_ref(backbone),
            envelopes.get(front.0)?,
        ))
    };
    let can_narrow = spatial && style.crossing_clearance_pt > MIN_CROSSING_CLEARANCE_PT;
    let mut fronts = std::collections::HashMap::<usize, Vec<Segment>>::new();
    let mut outline_gaps = std::collections::HashMap::<usize, Vec<Gap>>::new();
    let mut depth_order = (paint && spatial).then(Vec::new);
    let mut budget = 200_000_usize;
    'sweep: for (rank, &(i, a, b)) in segments.iter().enumerate() {
        let (left, low, high) = (a.x.min(b.x), a.y.min(b.y), a.y.max(b.y));
        let mut near = vec![];
        for touching in active
            .iter_mut()
            .take(band(high + 2. * pad).saturating_add(1))
            .skip(band(low - 2. * pad))
        {
            touching.retain(|other| {
                segments
                    .get(*other)
                    .is_some_and(|(_, c, d)| c.x.max(d.x) + 2. * pad >= left)
            });
            near.extend_from_slice(touching);
        }
        // Earlier bonds in sweep order, each once.
        near.sort_unstable();
        near.dedup();
        #[cfg(test)]
        PAIRS_VISITED.with(|count| count.set(count.get() + near.len()));
        for (j, c, d) in near.into_iter().filter_map(|at| segments.get(at).copied()) {
            if low > c.y.max(d.y) + 2. * pad || high < c.y.min(d.y) - 2. * pad {
                continue;
            }
            if budget == 0 {
                break 'sweep;
            }
            budget -= 1;
            let (Some(first), Some(second)) = (doc.bonds.get(i), doc.bonds.get(j)) else {
                continue;
            };
            if [first.a, first.b]
                .iter()
                .any(|id| *id == second.a || *id == second.b)
            {
                continue;
            }
            let (i_outline, j_outline) = cages.outlines(i, j);
            if let Some(order) = &mut depth_order
                && !(i_outline && j_outline)
                && let Some((t, u)) = depth::overlap_parameters(a, b, c, d, pad)
            {
                let i_front =
                    i_outline || !j_outline && depth::bond_over_with(doc, graph, i, t, j, u);
                let (rear, front, along_rear) = if i_front {
                    (j, i, u * c.distance(d))
                } else {
                    (i, j, t * a.distance(b))
                };
                order.push((rear, front, along_rear, i_outline || j_outline));
            }
            if i_outline || j_outline {
                for (rear, front, rear_outline, front_outline) in [
                    ((i, a, b), (j, c, d), i_outline, j_outline),
                    ((j, c, d), (i, a, b), j_outline, i_outline),
                ] {
                    let (Some(under), Some(over)) = (rail(rear.0), front_ink(front)) else {
                        continue;
                    };
                    // Only the outside rail has outline priority. A receding
                    // inner rail must still clear a nearer bond or junction.
                    if !rear_outline
                        && front_outline
                        && let Some(backbone) = backbone_ink(front)
                    {
                        let cuts = occlusion(
                            doc,
                            graph,
                            opacity,
                            (rear, under),
                            backbone,
                            Clearance::Foreground,
                        );
                        if !cuts.is_empty() {
                            outline_gaps.entry(rear.0).or_default().extend(cuts);
                        }
                    }
                    // The outline mask already accounts for a single front
                    // contour rail, and a single rear contour rail is whole.
                    if (rear_outline && under.strokes.len() <= 1)
                        || (!rear_outline && front_outline && over.1.len() <= 1)
                    {
                        continue;
                    }
                    let mut cuts =
                        occlusion(doc, graph, opacity, (rear, under), over, Clearance::Minimum);
                    if rear_outline
                        && let Some(backbone) =
                            cages.outward(rear.0).and_then(|side| under.backbone(side))
                    {
                        cuts.retain(|gap| !cuts_rail(gap, *backbone));
                    }
                    if !cuts.is_empty() {
                        outline_gaps.entry(rear.0).or_default().extend(cuts);
                    }
                }
                continue;
            }
            if level(i).is_some_and(|depth| level(j) == Some(depth))
                && !centerlines_cross(a, b, c, d)
            {
                continue;
            }
            for (rear, front) in [((i, a, b), (j, c, d)), ((j, c, d), (i, a, b))] {
                let (Some(under), Some(over)) = (rail(rear.0), front_ink(front)) else {
                    continue;
                };
                let found = occlusion(doc, graph, opacity, (rear, under), over, Clearance::Padded);
                if !found.is_empty()
                    && let Some(list) = gaps.get_mut(rear.0)
                {
                    if can_narrow && doc.bonds.get(rear.0).is_some_and(solid_projection_bond) {
                        fronts.entry(rear.0).or_default().push(front);
                    }
                    list.extend(found);
                }
            }
        }
        for touching in active
            .iter_mut()
            .take(band(high).saturating_add(1))
            .skip(band(low))
        {
            touching.push(rank);
        }
    }
    // Only revisit pairs that actually made a cut. A healthy rail keeps its
    // padded crossing gaps even when its companion needs the tighter mask.
    let mut intervals = Vec::new();
    for (index, fronts) in fronts {
        if level(index).is_some_and(|z| fronts.iter().all(|front| level(front.0) == Some(z))) {
            continue;
        }
        let Some((gaps, under, (from, to))) = gaps
            .get_mut(index)
            .zip(rail(index))
            .zip(graph.ends(index))
            .map(|((gaps, under), ends)| (gaps, under, ends))
        else {
            continue;
        };
        let Some(bond) = doc.bonds.get(index) else {
            continue;
        };
        let outline = outline_gaps.get(&index).map_or(&[][..], Vec::as_slice);
        let mut padded = gaps.clone();
        padded.extend_from_slice(outline);
        let mut short = under
            .strokes
            .iter()
            .copied()
            .filter(|stroke| {
                let (span, minimum) = if cages.contains(index) {
                    let span = painted_span(&sides, opacity, bond, *stroke);
                    (span, fragment_minimum(*stroke, span))
                } else {
                    (stroke.span, useful_length(*stroke))
                };
                longest_run(*stroke, span, &padded, &mut intervals) + 0.0001 < minimum
            })
            .collect::<Vec<_>>();
        if short.is_empty() {
            continue;
        }
        let mut exact = fronts
            .into_iter()
            .filter_map(front_ink)
            .flat_map(|front| {
                occlusion(
                    doc,
                    graph,
                    opacity,
                    ((index, from, to), under),
                    front,
                    Clearance::Minimum,
                )
            })
            .collect::<Vec<_>>();
        let measured = exact.len();
        exact.extend_from_slice(outline);
        short.retain(|&stroke| {
            if cages.contains(index) {
                let span = painted_span(&sides, opacity, bond, stroke);
                longest_run(stroke, span, &exact, &mut intervals) + 0.0001
                    >= fragment_minimum(stroke, span)
            } else {
                longest_run(stroke, stroke.span, &exact, &mut intervals)
                    > longest_run(stroke, stroke.span, gaps, &mut intervals)
            }
        });
        exact.truncate(measured);
        let needs_exact = |gap: &Gap| short.iter().any(|stroke| cuts_rail(gap, *stroke));
        gaps.retain(|gap| !needs_exact(gap));
        gaps.extend(exact.into_iter().filter(needs_exact));
    }
    // Resolve the ordinary cuts before adding the protected outline's mask.
    // Recovery of another crossing must not reopen a gap beside the rim.
    for (rear, cuts) in outline_gaps {
        if let Some(gaps) = gaps.get_mut(rear) {
            gaps.extend(cuts);
        }
    }
    let paint_order = depth_order.map_or_else(Vec::new, |contacts| {
        let mut edges = Vec::with_capacity(contacts.len());
        let mut visible = Vec::new();
        for (rear, front, at, outline) in contacts {
            edges.push((rear, front));
            if outline
                || gaps.get(rear).is_none_or(|cuts| {
                    cuts.iter()
                        .all(|gap| gap.rail.is_some() || !(gap.low..=gap.high).contains(&at))
                })
            {
                visible.push((rear, front));
            }
        }
        let order = depth::paint_order(doc, graph, cages, &edges, &visible);
        if opacity.has_visibility() {
            let mut ranks = vec![0; doc.bonds.len()];
            for (rank, bonds) in order.iter().enumerate() {
                for &bond in bonds {
                    if let Some(slot) = ranks.get_mut(bond) {
                        *slot = rank;
                    }
                }
            }
            // Faded ink can survive a conventional gap. If those bonds form a
            // cycle, clear the rear ink where whole-bond ordering cannot work.
            for (rear, front) in visible {
                if ranks.get(rear) <= ranks.get(front)
                    || cages.outlines(rear, front) != (false, false)
                {
                    continue;
                }
                if let (Some((a, b)), Some((c, d)), Some(under), Some(list)) = (
                    graph.ends(rear),
                    graph.ends(front),
                    rail(rear),
                    gaps.get_mut(rear),
                ) && let Some(over) = front_ink((front, c, d))
                {
                    list.extend(occlusion(
                        doc,
                        graph,
                        opacity,
                        ((rear, a, b), under),
                        over,
                        Clearance::Foreground,
                    ));
                }
            }
        }
        order
    });
    for (index, cuts) in gaps
        .iter_mut()
        .enumerate()
        .filter(|(index, cuts)| !cuts.is_empty() && cages.contains(*index))
    {
        let (Some(bond), Some(rails), Some(ends)) =
            (doc.bonds.get(index), rail(index), graph.ends(index))
        else {
            continue;
        };
        if solid_projection_bond(bond) {
            discard_stubs(&sides, opacity, bond, rails, ends, cuts, &mut intervals);
        }
    }
    (gaps, paint_order)
}

type Segment = (usize, Point, Point);

#[derive(Clone, Copy)]
enum Clearance {
    Padded,
    Minimum,
    Foreground,
}

// A little room for the rendered edge at the half-point clearance boundary.
pub(crate) const MIN_CROSSING_CLEARANCE_PT: f32 = 0.501;
type FrontEnvelopes = std::cell::OnceCell<Vec<(Envelope, f32)>>;

fn solid_projection_bond(bond: &crate::document::Bond) -> bool {
    matches!(bond.order, 1 | 2)
        && matches!(bond.base_display(), "plain" | "bold")
        && bond
            .secondary_display
            .as_deref()
            .is_none_or(|style| matches!(style, "plain" | "bold"))
}

fn cuts_rail(gap: &Gap, rail: Rail) -> bool {
    gap.rail.is_none_or(|(target, _)| target == rail)
}

/// A short rail outside a cage may still be the full drawn bond.
fn useful_length(rail: Rail) -> f32 {
    (2. * rail.width).min(rail.span.1 - rail.span.0)
}

fn fragment_minimum(rail: Rail, span: (f32, f32)) -> f32 {
    (rail.width * 2.).max((span.1 - span.0) / 3.)
}

fn longest_run(
    rail: Rail,
    (mut start, end): (f32, f32),
    gaps: &[Gap],
    intervals: &mut Vec<(f32, f32)>,
) -> f32 {
    intervals.clear();
    intervals.extend(
        gaps.iter()
            .filter(|g| cuts_rail(g, rail) && g.high > start && g.low < end)
            .map(|g| (g.low, g.high)),
    );
    intervals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut longest: f32 = 0.;
    for &(low, high) in intervals.iter() {
        longest = longest.max(low - start);
        start = start.max(high);
    }
    longest.max(end - start)
}

/// Reject short pieces of actual rear ink, after every crossing has been
/// applied. A completely hidden rail must not keep its small junction caps.
fn discard_stubs(
    sides: &Sides<'_>,
    opacity: &crate::rear_opacity::Paint,
    bond: &crate::document::Bond,
    rails: &Rails,
    (from, to): (Point, Point),
    gaps: &mut Vec<Gap>,
    intervals: &mut Vec<(f32, f32)>,
) {
    let length = from.distance(to);
    if length < 0.001 {
        return;
    }
    let axis = Point::new((to.x - from.x) / length, (to.y - from.y) / length);
    let mut hidden = Vec::new();
    for (rail, filter) in rails.filters() {
        let span = painted_span(sides, opacity, bond, rail);
        let minimum = fragment_minimum(rail, span);
        let mut cut = false;
        for gap in gaps.iter_mut().filter(|gap| cuts_rail(gap, rail)) {
            if gap.low < span.1 && gap.high > span.0 {
                gap.min = gap.min.max(minimum);
                cut = true;
            }
        }
        if cut && longest_run(rail, span, gaps, intervals) + 0.0001 < minimum {
            hidden.push(Gap {
                origin: from,
                axis,
                low: f32::NEG_INFINITY,
                high: f32::INFINITY,
                rail: filter,
                min: minimum,
                #[cfg(test)]
                front: None,
            });
        }
    }
    if hidden.len() == rails.strokes.len()
        && let Some(gap) = hidden.first_mut()
    {
        gap.rail = None;
        hidden.truncate(1);
    }
    gaps.extend(hidden);
}

fn painted_span(
    sides: &Sides<'_>,
    opacity: &crate::rear_opacity::Paint,
    bond: &crate::document::Bond,
    rail: Rail,
) -> (f32, f32) {
    if bond.order == 1 {
        crate::scene::bond_segment_with_faces(sides.faces(), bond, Some(opacity))
            .and_then(|points| sides.rail_from_points(bond, points, rail.width))
            .map_or((0., 0.), |stroke| stroke.span)
    } else {
        rail.span
    }
}

/// Counts foreshortened or occluded bonds, then indistinct double rails, in
/// one projection of a molecule. Smaller pairs are more legible.
pub fn projection_defects(doc: &Document) -> (usize, usize) {
    let opacity = crate::rear_opacity::Paint::new(doc);
    let gaps = gaps_with_opacity(doc, &opacity);
    let sides = Sides::new(doc);
    let mut intervals = Vec::new();
    let mut defects = (0, 0);
    for (bond, gaps) in doc.bonds.iter().zip(gaps) {
        if !solid_projection_bond(bond) {
            continue;
        }
        let rails = sides.rails(bond, &opacity);
        let visible = |rail: Rail, intervals: &mut Vec<_>| {
            // The single rail keeps its original identity for matching gaps.
            // Only the portion outside the atom labels contributes to its score.
            let span = painted_span(&sides, &opacity, bond, rail);
            longest_run(rail, span, &gaps, intervals) >= 2. * rail.width
        };
        let readable = rails.strokes.iter().any(|&r| visible(r, &mut intervals));
        defects.0 += usize::from(!readable);
        if bond.order == 2 {
            let distinct = match rails.strokes.as_slice() {
                [main, inner] => {
                    let middle = (inner.span.0 + inner.span.1) * 0.5;
                    let width = (main.width + inner.width) * 0.5;
                    (main.at(middle) - inner.at(middle)).abs() >= width
                        && visible(*main, &mut intervals)
                        && visible(*inner, &mut intervals)
                }
                _ => false,
            };
            defects.1 += usize::from(!distinct);
        }
    }
    defects
}

/// Gaps in bond `rear` (index, from, to) where it lies behind `front`'s ink.
fn occlusion(
    doc: &Document,
    graph: &crate::scene::graph::Graph<'_>,
    opacity: &crate::rear_opacity::Paint,
    ((rear, from, to), under): (Segment, &Rails),
    ((front, over_from, over_to), over, envelopes): (Segment, &[Rail], &FrontEnvelopes),
    clearance: Clearance,
) -> Vec<Gap> {
    let (Some(rear_bond), Some(front_bond)) = (doc.bonds.get(rear), doc.bonds.get(front)) else {
        return vec![];
    };
    // Opacity-managed under-ink already carries its exact visibility
    // interval. A conventional knockout would erase its faint base or make
    // the transparent case wider than the physical occlusion.
    let (length, front_length) = (from.distance(to), over_from.distance(over_to));
    let foreground = matches!(clearance, Clearance::Foreground);
    if length < 0.001 || front_length < 0.001 || !foreground && opacity.manages_bond(rear_bond) {
        return vec![];
    }
    let axis = Point::new((to.x - from.x) / length, (to.y - from.y) / length);
    let ink = overshoot(&doc.drawing_style, front_bond);
    let crossing_gap = match clearance {
        Clearance::Padded => crossing_gap(&doc.drawing_style, ink),
        Clearance::Minimum | Clearance::Foreground => {
            ink.max(doc.drawing_style.world(MIN_CROSSING_CLEARANCE_PT))
        }
    };
    let along = Point::new(
        (over_to.x - over_from.x) / front_length,
        (over_to.y - over_from.y) / front_length,
    );
    let front_t = |p: Point| {
        let d = delta(over_from, p);
        ((d.x * along.x + d.y * along.y) / front_length).clamp(0., 1.)
    };
    let ends = |stroke: &Rail| {
        [stroke.span.0, stroke.span.1].map(|u| {
            let offset = stroke.at(u);
            over_from.offset(
                along.x * u - along.y * offset,
                along.y * u + along.x * offset,
            )
        })
    };
    // Keep the combined front hull at either clearance. Rear ink never
    // appears between the rails of a front double bond.
    let envelopes = envelopes.get_or_init(|| {
        let thinnest = over.iter().map(|r| r.width).fold(f32::INFINITY, f32::min);
        let mut envelopes = vec![(
            Envelope::new(over.iter().flat_map(ends).collect()),
            thinnest,
        )];
        envelopes.extend(
            over.iter()
                .filter(|r| r.width > thinnest)
                .map(|r| (Envelope::new(ends(r).to_vec()), r.width)),
        );
        envelopes
    });
    let mut spans = vec![];
    for (rail, filter) in under.filters() {
        // The rail's centerline, linear in the distance `s` along the bond.
        let (origin, direction) = rail.line(from, axis);
        let point = |s: f32| origin.offset(direction.x * s, direction.y * s);
        // Whether the front ink covers the rear rail at `s`: it is in front
        // by XYZ depth there, and opaque there, since transparent ink cannot
        // knock out the ink beneath it.
        let behind = |s: f32| {
            let (t, front_t) = ((s / length).clamp(0., 1.), front_t(point(s)));
            depth::bond_over_with(doc, graph, front, front_t, rear, t)
                && opacity.bond(front_bond, front_t) >= 1.
        };
        let range = (rail.span.0 - rail.width, rail.span.1 + rail.width);
        for (envelope, width) in envelopes {
            let radius = (width + rail.width) * 0.5 + crossing_gap;
            let Some((low, high, _)) = envelope.span(point(0.), direction, range, radius) else {
                continue;
            };
            if foreground {
                spans.push((low, high, filter, rail.width));
                continue;
            }
            // Depth is linear in s between the points where either bond's
            // parameter clamps to an end, so the hidden set within each piece is
            // an interval touching a piece end: check those ends, then bisect.
            // A front bond faded where it passes behind other ink changes
            // opacity in between, so sample it more finely.
            let rate = direction.x * along.x + direction.y * along.y;
            let base = delta(over_from, point(0.));
            let base = base.x * along.x + base.y * along.y;
            let mut stops = vec![low, high, 0., length];
            if rate.abs() > 1e-6 {
                stops.extend([-base / rate, (front_length - base) / rate]);
            }
            if opacity.manages_bond(front_bond) {
                stops.extend((1..16).map(|i| low + (high - low) * i as f32 / 16.));
            }
            stops.retain(|s| (low..=high).contains(s));
            stops.sort_by(f32::total_cmp);
            stops.dedup();
            // Flat drawings, layered or not, order bonds without XYZ depth; there
            // only real crossings knock out ink, not bonds that merely pass close.
            let flat = stops.iter().all(|s| {
                let t = (s / length).clamp(0., 1.);
                let z = depth::at(graph, rear_bond, t);
                let front_z = depth::at(graph, front_bond, front_t(point(*s)));
                z.zip(front_z)
                    .is_none_or(|(z, front_z)| (z - front_z).abs() <= 0.001)
            });
            if flat && !centerlines_cross(from, to, over_from, over_to) {
                continue;
            }
            let boundary = |hidden: f32, shown: f32| {
                let (mut hidden, mut shown) = (hidden, shown);
                for _ in 0..16 {
                    let middle = (hidden + shown) * 0.5;
                    if behind(middle) {
                        hidden = middle;
                    } else {
                        shown = middle;
                    }
                }
                shown
            };
            // Pieces shorter than a painted stroke are dropped. Hashes and hollow
            // wedges draw thin strokes across a bold-width envelope.
            let min = if under.separate {
                rail.width
            } else {
                doc.drawing_style.line_width().min(rail.width)
            };
            let mut run: Option<f32> = None;
            let mut previous = low;
            for stop in stops {
                match (run, behind(stop)) {
                    (None, true) => {
                        run = Some(if stop == low {
                            low
                        } else {
                            boundary(stop, previous)
                        })
                    }
                    (Some(start), false) => {
                        spans.push((start, boundary(previous, stop), filter, min));
                        run = None;
                    }
                    _ => {}
                }
                previous = stop;
            }
            if let Some(start) = run {
                spans.push((start, high, filter, min));
            }
        }
    }
    spans
        .into_iter()
        .map(|(low, high, rail, min)| Gap {
            origin: from,
            axis,
            low,
            high,
            rail,
            min,
            #[cfg(test)]
            front: Some(front),
        })
        .collect()
}
fn centerlines_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (ab, cd, ac) = (delta(a, b), delta(c, d), delta(a, c));
    let determinant = cross(ab, cd);
    if determinant.abs() < 0.001 {
        return false;
    }
    let (t, u) = (cross(ac, cd) / determinant, cross(ac, ab) / determinant);
    (-0.0001..=1.0001).contains(&t) && (-0.0001..=1.0001).contains(&u)
}
fn projection(p: Point, g: Gap) -> f32 {
    (p.x - g.origin.x) * g.axis.x + (p.y - g.origin.y) * g.axis.y
}
fn intersection(a: Point, b: Point, pa: f32, pb: f32, bound: f32) -> Point {
    let t = if (pb - pa).abs() > 0.00001 {
        (bound - pa) / (pb - pa)
    } else {
        0.
    };
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}
fn path_half(
    commands: &[crate::graphics::PathCommand],
    g: Gap,
    bound: f32,
    below: bool,
) -> Vec<crate::graphics::PathCommand> {
    use crate::graphics::PathCommand::{self, Cubic, Line, Move};
    let inside = |p| {
        if below {
            projection(p, g) <= bound
        } else {
            projection(p, g) >= bound
        }
    };
    let lerp = |a: Point, b: Point, t: f32| a.offset((b.x - a.x) * t, (b.y - a.y) * t);
    let mut out = vec![];
    let mut cursor = None;
    let mut pen = None;
    let mut subpath_start = None;
    for command in commands {
        // A closed outline has a real final edge. Clip it like every other
        // segment, otherwise hollow wedges lose their narrow cap at crossings.
        let closing_edge;
        let command = if matches!(command, PathCommand::Close) {
            let Some(start) = subpath_start else {
                continue;
            };
            closing_edge = Line(start);
            &closing_edge
        } else {
            command
        };
        let end = match command {
            Move(p) => {
                subpath_start = Some(*p);
                cursor = Some(*p);
                pen = None;
                continue;
            }
            Line(p) | Cubic(_, _, p) => *p,
            PathCommand::Close => continue,
        };
        let Some(start) = cursor.replace(end) else {
            continue;
        };
        let mut from = start;
        let clipped = match (inside(start), inside(end)) {
            (false, false) => {
                pen = None;
                continue;
            }
            (true, true) => command.clone(),
            (keep_start, _) => {
                // Bond curves advance linearly along their axis; split the cubic
                // itself so a crossing gap does not introduce polygonal edges.
                let pa = projection(start, g);
                let pb = projection(end, g);
                let t = ((bound - pa) / (pb - pa)).clamp(0., 1.);
                match command {
                    Cubic(a, b, _) => {
                        let a0 = lerp(start, *a, t);
                        let a1 = lerp(*a, *b, t);
                        let a2 = lerp(*b, end, t);
                        let b0 = lerp(a0, a1, t);
                        let b1 = lerp(a1, a2, t);
                        let cut = lerp(b0, b1, t);
                        if keep_start {
                            Cubic(a0, b0, cut)
                        } else {
                            from = cut;
                            Cubic(b1, a2, end)
                        }
                    }
                    _ => {
                        let cut = lerp(start, end, t);
                        if keep_start {
                            Line(cut)
                        } else {
                            from = cut;
                            Line(end)
                        }
                    }
                }
            }
        };
        if pen != Some(from) {
            out.push(Move(from));
        }
        pen = match clipped {
            Line(p) | Cubic(_, _, p) => Some(p),
            _ => None,
        };
        out.push(clipped);
    }
    out
}
fn half(primitive: &Primitive, g: Gap, bound: f32, below: bool) -> Option<Primitive> {
    let inside = |value: f32| {
        if below {
            value <= bound
        } else {
            value >= bound
        }
    };
    let segment = |a: Point, b: Point| {
        let pa = projection(a, g);
        let pb = projection(b, g);
        match (inside(pa), inside(pb)) {
            (true, true) => Some((a, b)),
            (false, false) => None,
            (true, false) => Some((a, intersection(a, b, pa, pb, bound))),
            (false, true) => Some((intersection(a, b, pa, pb, bound), b)),
        }
    };
    match primitive {
        Primitive::Path {
            commands,
            style,
            filled: false,
        } => {
            let commands = path_half(commands, g, bound, below);
            (!commands.is_empty()).then(|| Primitive::Path {
                commands,
                style: style.clone(),
                filled: false,
            })
        }
        Primitive::Line(a, b, width) => segment(*a, *b).map(|(a, b)| Primitive::Line(a, b, *width)),
        // Bond lines are cut before they join, one segment each.
        Primitive::Polyline {
            points,
            closed: false,
            width,
            color,
        } => match points.as_slice() {
            &[a, b] => segment(a, b).map(|(a, b)| Primitive::Polyline {
                points: vec![a, b],
                closed: false,
                width: *width,
                color: *color,
            }),
            _ => Some(primitive.clone()),
        },
        Primitive::Polygon(points) => {
            let mut clipped = vec![];
            for (a, b) in points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .take(points.len())
            {
                let pa = projection(*a, g);
                let pb = projection(*b, g);
                if inside(pa) {
                    clipped.push(*a);
                }
                if inside(pa) != inside(pb) {
                    clipped.push(intersection(*a, *b, pa, pb, bound));
                }
            }
            (clipped.len() >= 3).then_some(Primitive::Polygon(clipped))
        }
        _ => Some(primitive.clone()),
    }
}
/// Whether a bond piece lies on the rail a gap cuts.
fn on_rail(primitive: &Primitive, gap: &Gap) -> bool {
    let Some((rail, tolerance)) = gap.rail else {
        return true;
    };
    let off = |p: &Point| cross(gap.axis, delta(gap.origin, *p)) - rail.at(projection(*p, *gap));
    // Crossed diagonals lean opposite ways, and cuts and label trimming keep
    // that, even for a short piece near where they cross.
    if let (true, Primitive::Line(a, b, _)) = (rail.crossed, primitive) {
        let rise = cross(gap.axis, delta(*a, *b)) * (projection(*b, *gap) - projection(*a, *gap));
        return rise * (rail.offset.1 - rail.offset.0) > 0.;
    }
    let points: Vec<Point> = match primitive {
        Primitive::Line(a, b, _) => vec![*a, *b],
        Primitive::Polygon(points) | Primitive::Polyline { points, .. } => points.clone(),
        Primitive::Path { commands, .. } => commands
            .iter()
            .flat_map(crate::graphics::PathCommand::iter_points)
            .collect(),
        _ => return true,
    };
    if points.is_empty() {
        return true;
    }
    (points.iter().map(off).sum::<f32>() / points.len() as f32).abs() <= tolerance
}
/// Extent of a bond piece along a gap's axis.
fn span(primitive: &Primitive, gap: &Gap) -> f32 {
    let points: Vec<Point> = match primitive {
        Primitive::Line(a, b, _) => vec![*a, *b],
        Primitive::Polygon(points) | Primitive::Polyline { points, .. } => points.clone(),
        Primitive::Path { commands, .. } => commands
            .iter()
            .flat_map(crate::graphics::PathCommand::iter_points)
            .collect(),
        _ => return f32::INFINITY,
    };
    let (lo, hi) = points
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
            let s = projection(*p, *gap);
            (lo.min(s), hi.max(s))
        });
    hi - lo
}
/// Trim real geometry, leaving transparent gaps in vector and raster exports.
pub fn cut(mut primitives: Vec<Primitive>, gaps: &[Gap]) -> Vec<Primitive> {
    for gap in gaps {
        primitives = primitives
            .iter()
            .flat_map(|p| {
                let halves = if matches!(
                    p,
                    Primitive::Line(..)
                        | Primitive::Polyline { .. }
                        | Primitive::Polygon(_)
                        | Primitive::Path { filled: false, .. }
                ) && on_rail(p, gap)
                {
                    // Drop pieces the gap cuts down to less than a stroke
                    // width, so no dots or stubs remain.
                    let whole = span(p, gap);
                    [half(p, *gap, gap.low, true), half(p, *gap, gap.high, false)].map(|piece| {
                        piece.filter(|piece| {
                            let length = span(piece, gap);
                            length >= gap.min || length >= whole - 0.0001
                        })
                    })
                } else {
                    [Some(p.clone()), None]
                };
                halves.into_iter().flatten()
            })
            .collect();
    }
    primitives
}
#[cfg(test)]
mod tests;
