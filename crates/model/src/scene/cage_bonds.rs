//! Projected closed-cage bonds use the visibility of their incident faces.
use super::{FaceIndex, Primitive, bond_segment_with_faces, projected_bonds};
use crate::{
    bonds::DoublePosition,
    document::{Bond, Document, Point},
    graphics::{GraphicStyle, PathCommand},
    palette::Color,
    polygon::closed_edges,
    rear_opacity::{CageFace, Paint},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

const HIDDEN_WIDTH: f32 = 0.65;
const HIDDEN_INK: Color = Color::Custom([154; 3]);
const INNER_OFFSET: f32 = 0.15;
const INNER_TRIM: f32 = 0.17;
const MIN_INSET_OVERLAP: f32 = 0.60;
const MIN_INSET_SPACING: f32 = 1.25;
const MIN_END_FRAGMENT: f32 = 0.15;
const MIN_MIDDLE_FRAGMENT: f32 = 0.25;

type Edge = (u64, u64);

struct CageEdge {
    cage: usize,
    faces: [Option<Rc<CageFace>>; 2],
}

/// Each classified edge and the adjacent faces that can carry its inset.
#[derive(Default)]
pub(super) struct CageBonds {
    edges: BTreeMap<Edge, CageEdge>,
    outlines: Vec<(Point, Vec<Point>)>,
}

fn edge(a: u64, b: u64) -> Edge {
    (a.min(b), a.max(b))
}

impl CageBonds {
    pub(super) fn new(doc: &Document, opacity: &Paint) -> Self {
        let cages = crate::rear_opacity::projected_cages(doc);
        if cages.is_empty() {
            return Self::default();
        }
        // Explicit ink, stroke and rear-opacity settings belong to the
        // authored drawing. The automatic projection styles plain cages.
        let plain: BTreeSet<_> = doc
            .bonds
            .iter()
            .filter(|b| {
                matches!(b.order, 1 | 2)
                    && b.display == "plain"
                    && b.secondary_display.is_none()
                    && b.color == Color::Ink
                    && opacity.opaque(b)
            })
            .map(|b| edge(b.a, b.b))
            .collect();
        let mut result = Self::default();
        for cage in cages {
            let mut facing = BTreeMap::<_, [Option<Rc<CageFace>>; 2]>::new();
            for face in cage.faces {
                let face = Rc::new(face);
                for (a, b) in closed_edges(&face.atoms) {
                    let sides = facing.entry(edge(a, b)).or_default();
                    if let Some(side) = sides.iter_mut().find(|side| side.is_none()) {
                        *side = Some(Rc::clone(&face));
                    }
                }
            }
            if facing.keys().all(|edge| plain.contains(edge)) {
                let index = result.outlines.len();
                result.outlines.push((cage.center, cage.outline));
                result.edges.extend(
                    facing
                        .into_iter()
                        .map(|(edge, faces)| (edge, CageEdge { cage: index, faces })),
                );
            }
        }
        result
    }

    pub(super) fn contains(&self, bond: &Bond) -> bool {
        self.edges.contains_key(&edge(bond.a, bond.b))
    }

    pub(super) fn same_cage(&self, a: &Bond, b: &Bond) -> bool {
        self.edges
            .get(&edge(a.a, a.b))
            .zip(self.edges.get(&edge(b.a, b.b)))
            .is_some_and(|(a, b)| a.cage == b.cage)
    }

    pub(super) fn ink(&self, faces: &FaceIndex<'_>, opacity: &Paint) -> CageInk {
        if self.edges.is_empty() {
            return CageInk::default();
        }

        let doc = faces.doc();
        let style = &doc.drawing_style;
        let width = style.line_width();
        let spacing = style.bond_length_world * style.bond_spacing_ratio;
        let clearance = style.world(style.crossing_clearance_pt);
        let mut seen = Vec::new();
        let mut hidden = Vec::new();
        for (index, bond) in doc.bonds.iter().enumerate() {
            let Some(cage_edge) = self.edges.get(&edge(bond.a, bond.b)) else {
                continue;
            };
            let Some((a, b)) = bond_segment_with_faces(faces, bond, Some(opacity)) else {
                continue;
            };
            let length = a.distance(b);
            if length <= 0.001 {
                continue;
            }
            let line = Line {
                a,
                b,
                bond: index,
                cage: cage_edge.cage,
            };
            let incident = cage_edge.faces.iter().flatten();
            if incident.clone().any(|face| face.sees_bond(bond.a, bond.b)) {
                if bond.order == 2 && bond.double_position == DoublePosition::Center {
                    let scale = spacing * 0.5 / length;
                    let (dx, dy) = ((a.y - b.y) * scale, (b.x - a.x) * scale);
                    seen.extend([-1., 1.].map(|side| Line {
                        a: a.offset(side * dx, side * dy),
                        b: b.offset(side * dx, side * dy),
                        ..line
                    }));
                    continue;
                }
                seen.push(line);
                if bond.order == 2 {
                    // Left is the negative normal to the stored bond direction,
                    // as in the ordinary bond renderer.
                    let side = match bond.double_position {
                        DoublePosition::Left => -1.,
                        DoublePosition::Right => 1.,
                        DoublePosition::Auto | DoublePosition::Center => 0.,
                    };
                    let best_face = |require_seen| {
                        incident
                            .clone()
                            .filter_map(|face| {
                                let seen = face.sees_bond(bond.a, bond.b);
                                if require_seen && !seen {
                                    return None;
                                }
                                let (inner, room) = line.inner(
                                    face.center,
                                    &face.points,
                                    style.bond_length_world,
                                    width,
                                    clearance,
                                )?;
                                let across = (b.x - a.x) * (inner.a.y - a.y)
                                    - (b.y - a.y) * (inner.a.x - a.x);
                                (side == 0. || side * across > 0.).then_some((seen, room, inner))
                            })
                            .max_by(|(a, room_a, _), (b, room_b, _)| {
                                a.cmp(b).then(room_a.total_cmp(room_b))
                            })
                            .map(|(_, _, inner)| inner)
                    };
                    let inset = if side != 0. {
                        best_face(false).or_else(|| line.sided_rail(faces, bond))
                    } else {
                        best_face(true).or_else(|| best_face(false)).or_else(|| {
                            let (center, outline) = self.outlines.get(cage_edge.cage)?;
                            line.inner(*center, outline, style.bond_length_world, width, clearance)
                                .map(|(inner, _)| inner)
                                .or_else(|| {
                                    line.offset_inner(*center, spacing).filter(|inner| {
                                        length >= 1.5 * spacing
                                            || inner.a.distance(inner.b) >= width
                                    })
                                })
                        })
                    };
                    if let Some(inner) = inset {
                        seen.push(inner);
                    }
                }
            } else if let Some((first, last)) =
                faces.graph().atom(bond.a).zip(faces.graph().atom(bond.b))
            {
                let length = first
                    .position
                    .distance(last.position)
                    .hypot(first.depth - last.depth);
                hidden.push((line, length));
            }
        }

        let hidden_width = width * HIDDEN_WIDTH;
        let radius = clearance + (width + hidden_width) * 0.5;
        let mut cuts = Vec::new();
        let mut rear = Vec::new();
        for (line, length) in hidden {
            line.visible_parts(&seen, radius, length, &mut cuts, &mut rear);
        }
        CageInk { rear, seen, width }
    }
}

#[derive(Default)]
pub(super) struct CageInk {
    rear: Vec<Line>,
    seen: Vec<Line>,
    width: f32,
}

impl CageInk {
    pub(super) fn paint(self) -> (Option<Primitive>, Option<Primitive>) {
        (
            stroke(self.rear.into_iter(), HIDDEN_INK, self.width * HIDDEN_WIDTH),
            stroke(self.seen.into_iter(), Color::Ink, self.width),
        )
    }

    // Rear fragments and seen lines are each accumulated in bond order.
    fn lines_for(lines: &[Line], index: usize) -> impl Iterator<Item = Line> + '_ {
        let first = lines.partition_point(|line| line.bond < index);
        lines
            .iter()
            .skip(first)
            .copied()
            .take_while(move |line| line.bond == index)
    }

    pub(super) fn strokes(&self, index: usize) -> impl Iterator<Item = (Point, Point, f32)> + '_ {
        Self::lines_for(&self.rear, index)
            .map(|line| (line.a, line.b, self.width * HIDDEN_WIDTH))
            .chain(Self::lines_for(&self.seen, index).map(|line| (line.a, line.b, self.width)))
    }

    pub(super) fn bond_parts(&self, index: usize) -> Vec<Primitive> {
        [
            stroke(
                Self::lines_for(&self.rear, index),
                HIDDEN_INK,
                self.width * HIDDEN_WIDTH,
            ),
            stroke(Self::lines_for(&self.seen, index), Color::Ink, self.width),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[derive(Clone, Copy)]
struct Line {
    a: Point,
    b: Point,
    bond: usize,
    cage: usize,
}

impl Line {
    fn sided_rail(self, faces: &FaceIndex<'_>, bond: &Bond) -> Option<Self> {
        let mut rail = super::bond_rails(faces, bond).get(1).copied()?;
        // Keep the ordinary neighbour setbacks from consuming a short rail.
        let limit = self.a.distance(self.b) * (1. - MIN_INSET_OVERLAP);
        let trim = rail.trim.0 + rail.trim.1;
        if trim > limit {
            let scale = limit / trim;
            rail.trim = (rail.trim.0 * scale, rail.trim.1 * scale);
        }
        let (a, b) = rail.points(self.a, self.b);
        Some(Self { a, b, ..self })
    }

    fn inner(
        self,
        center: Point,
        face: &[Point],
        bond_length: f32,
        width: f32,
        clearance: f32,
    ) -> Option<(Self, f32)> {
        let length = self.a.distance(self.b);
        if length <= 0.001 {
            return None;
        }
        let (x, y) = (
            (self.b.x - self.a.x) / length,
            (self.b.y - self.a.y) / length,
        );
        let transverse = |p: Point| (p.y - self.a.y) * x - (p.x - self.a.x) * y;
        let side = transverse(center).signum();
        let room = face
            .iter()
            .map(|p| side * transverse(*p))
            .fold(0., f32::max);
        let margin = width * 0.5;
        let comfortable = width + clearance;
        let preferred = (INNER_OFFSET * bond_length).max(comfortable);
        let fits_bond = |a: Point, b: Point| {
            let along = |p: Point| (p.x - self.a.x) * x + (p.y - self.a.y) * y;
            let overlap = along(b).min(length) - along(a).max(0.);
            overlap + 0.001 >= length * MIN_INSET_OVERLAP && a.distance(b) >= width
        };
        let fit = |spacing| {
            let rail = self.offset_inner(center, spacing)?;
            if let Some((a, b)) = projected_bonds::clip(rail.a, rail.b, face, margin)
                && fits_bond(a, b)
            {
                return Some(Self { a, b, ..rail });
            }

            // Allow a small shift in a sheared face, bounded by this bond.
            let mid = rail.a.lerp(rail.b, 0.5);
            let half_window = length * (0.5 + INNER_TRIM);
            let (a, b) = projected_bonds::clip(
                mid.offset(-x * half_window, -y * half_window),
                mid.offset(x * half_window, y * half_window),
                face,
                margin,
            )?;
            let available = a.distance(b);
            if available < width {
                return None;
            }
            let half = rail.a.distance(rail.b).max(width).min(available) * 0.5;
            let at = ((mid.x - a.x) * x + (mid.y - a.y) * y).clamp(half, available - half);
            let start = a.offset(x * (at - half), y * (at - half));
            let end = a.offset(x * (at + half), y * (at + half));
            fits_bond(start, end).then_some(Self {
                a: start,
                b: end,
                ..rail
            })
        };
        [preferred, comfortable, MIN_INSET_SPACING * width]
            .into_iter()
            .filter(|spacing| spacing + margin <= room)
            .find_map(fit)
            .map(|rail| (rail, room))
    }

    fn offset_inner(self, center: Point, spacing: f32) -> Option<Self> {
        let length = self.a.distance(self.b);
        if length <= 0.001 {
            return None;
        }
        let (x, y) = (
            (self.a.y - self.b.y) / length,
            (self.b.x - self.a.x) / length,
        );
        let mid = self.a.lerp(self.b, 0.5);
        let side = ((center.x - mid.x) * x + (center.y - mid.y) * y).signum();
        let offset = side * spacing;
        Some(Self {
            a: self
                .a
                .lerp(self.b, INNER_TRIM)
                .offset(x * offset, y * offset),
            b: self
                .b
                .lerp(self.a, INNER_TRIM)
                .offset(x * offset, y * offset),
            ..self
        })
    }

    fn visible_parts(
        self,
        seen: &[Self],
        radius: f32,
        bond_length: f32,
        cuts: &mut Vec<(f32, f32)>,
        out: &mut Vec<Self>,
    ) {
        cuts.clear();
        for line in seen {
            if self.cage != line.cage {
                continue;
            }
            if let Some((from, to)) =
                crate::crossings::capsule_clearance((self.a, self.b), (line.a, line.b), radius)
            {
                cuts.push((from, to));
            }
        }
        cuts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let projected_length = self.a.distance(self.b);
        let mut start = 0.;
        for (end, next) in cuts.iter().copied().chain(std::iter::once((1., 1.))) {
            let minimum = if start == 0. && end == 1. {
                0.
            } else if start == 0. || end == 1. {
                MIN_END_FRAGMENT * bond_length
            } else {
                MIN_MIDDLE_FRAGMENT * bond_length
            };
            if end > start && (end - start) * projected_length >= minimum {
                out.push(Self {
                    a: self.a.lerp(self.b, start),
                    b: self.a.lerp(self.b, end),
                    ..self
                });
            }
            start = start.max(next);
        }
    }
}

fn stroke(lines: impl Iterator<Item = Line>, stroke: Color, width: f32) -> Option<Primitive> {
    let commands: Vec<_> = lines
        .flat_map(|line| [PathCommand::Move(line.a), PathCommand::Line(line.b)])
        .collect();
    (!commands.is_empty()).then_some(Primitive::Path {
        commands,
        style: GraphicStyle {
            stroke,
            width_pt: width * crate::style::DEFAULT.points_per_world(),
            ..GraphicStyle::default()
        },
        filled: false,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn cage_double_position_changes_canvas_and_svg_strokes() {
        let mut doc = Document::from_json(include_bytes!(
            "../../../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
        ))
        .unwrap();
        let find = |a, b| {
            doc.bonds
                .iter()
                .position(|bond| bond.order == 2 && (bond.a, bond.b) == (a, b))
                .unwrap()
        };
        let interior = find(4, 5);
        let rim = find(26, 27);
        let opacity = Paint::new(&doc);
        let cage = CageBonds::new(&doc, &opacity);
        for index in [interior, rim] {
            assert_canvas_and_svg_double_positions(&mut doc, &cage, index);
        }
    }

    fn assert_canvas_and_svg_double_positions(doc: &mut Document, cage: &CageBonds, index: usize) {
        let bond = &doc.bonds[index];
        let (a, b) = (
            doc.atom(bond.a).unwrap().position,
            doc.atom(bond.b).unwrap().position,
        );
        let side = |a: Point, b: Point, point: Point| {
            ((b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x)) / a.distance(b)
        };
        let export =
            |doc: &Document| crate::scene::svg_of(doc, crate::scene::vector_primitives(doc), None);
        let mut previous_svg = None;
        for position in [
            DoublePosition::Left,
            DoublePosition::Right,
            DoublePosition::Center,
        ] {
            doc.bonds[index].double_position = position;
            let facing = Paint::new(doc);
            let ink = cage.ink(&FaceIndex::new(doc), &facing);
            let [first, second] = CageInk::lines_for(&ink.seen, index)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap_or_else(|_| panic!("{position:?} must draw two black strokes"));
            let drawing = crate::scene::primitives(doc);
            let svg = export(doc);
            for line in [first, second] {
                let commands = [PathCommand::Move(line.a), PathCommand::Line(line.b)];
                assert!(drawing.iter().any(|part| matches!(part,
                    Primitive::Path { commands: path, style, filled: false }
                    if style.stroke == Color::Ink && path.as_chunks::<2>().0.contains(&commands)
                )));
                assert!(svg.contains(&format!(
                    "M{} {} L{} {}",
                    line.a.x, line.a.y, line.b.x, line.b.y
                )));
            }
            if let Some(previous) = previous_svg {
                assert!(previous != svg, "{position:?} must change the SVG export");
            }
            previous_svg = Some(svg);
            let first = side(a, b, first.a);
            let second = side(a, b, second.a);
            match position {
                DoublePosition::Left => assert!(
                    first.abs() < 0.001 && second < -1.,
                    "bond {index}, Left offset {second}"
                ),
                DoublePosition::Right => assert!(
                    first.abs() < 0.001 && second > 1.,
                    "bond {index}, Right offset {second}"
                ),
                DoublePosition::Center => {
                    assert!(first * second < 0. && (first + second).abs() < 0.001);
                }
                DoublePosition::Auto => unreachable!(),
            }
        }
    }

    pub(crate) fn assert_seen_cage_double_rails(doc: &Document, seen: &BTreeSet<Edge>, pose: u64) {
        let mut view = doc.clone();
        let ids = view.all_ids();
        crate::depth_appearance::set_rear_opacity(&mut view, &ids, 1.).unwrap();
        let opacity = Paint::new(&view);
        let ink = CageBonds::new(&view, &opacity).ink(&FaceIndex::new(&view), &opacity);
        let spacing = view.drawing_style.bond_length_world * view.drawing_style.bond_spacing_ratio;
        for (index, bond) in view.bonds.iter().enumerate() {
            if bond.order == 2 && seen.contains(&edge(bond.a, bond.b)) {
                let rails: Vec<_> = CageInk::lines_for(&ink.seen, index).collect();
                if let [backbone] = rails.as_slice() {
                    let length = backbone.a.distance(backbone.b);
                    assert!(
                        length < 1.5 * spacing && 0.66 * length < view.drawing_style.line_width(),
                        "pose {pose}, double bond {}–{} lost its inset at length {length}",
                        bond.a,
                        bond.b,
                    );
                    continue;
                }
                let [backbone, inset] = rails.as_slice() else {
                    panic!(
                        "pose {pose}, double bond {}–{} has {} rails",
                        bond.a,
                        bond.b,
                        rails.len()
                    );
                };
                let length = backbone.a.distance(backbone.b);
                let along = |p: Point| {
                    ((p.x - backbone.a.x) * (backbone.b.x - backbone.a.x)
                        + (p.y - backbone.a.y) * (backbone.b.y - backbone.a.y))
                        / length
                };
                let (start, end) = (along(inset.a), along(inset.b));
                let overlap = end.min(length) - start.max(0.);
                assert!(
                    overlap + 0.002 >= 0.60 * length
                        && start + 0.002 >= -0.17 * length
                        && end - 0.002 <= 1.17 * length,
                    "pose {pose}, double bond {}–{} spans 0–{length}, inset spans {start}–{end}",
                    bond.a,
                    bond.b,
                );
            }
        }
    }

    #[test]
    fn windows_c60_views_keep_their_double_rails_and_clear_front_ink() {
        use crate::graphics::segment_distance;

        let source = Document::from_json(include_bytes!(
            "../../../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
        ))
        .unwrap();
        // Relative rotations from the three drawings embedded in the Windows
        // exports. Translation has no effect on the renderer geometry.
        for (pose, (x, y, z, doubles)) in [
            (0., 0., 0_f32, 19),
            (19., 38.667, 0., 18),
            (-7.549, 5.975, -18.497, 19),
        ]
        .into_iter()
        .enumerate()
        {
            let mut view = source.clone();
            let ids = view.all_ids();
            crate::projection::tilt(&mut view, &ids, x, true);
            crate::projection::tilt(&mut view, &ids, y, false);
            let (sin, cos) = z.to_radians().sin_cos();
            for atom in &mut view.atoms {
                let (x, y) = (atom.position.x, atom.position.y);
                atom.position = Point::new(x * cos - y * sin, x * sin + y * cos);
            }
            let seen: BTreeSet<_> = crate::rear_opacity::projected_cages(&view)[0]
                .faces
                .iter()
                .flat_map(|face| {
                    closed_edges(&face.atoms)
                        .filter(|(a, b)| face.sees_bond(*a, *b))
                        .map(|(a, b)| edge(a, b))
                })
                .collect();
            assert_eq!(
                view.bonds
                    .iter()
                    .filter(|b| b.order == 2 && seen.contains(&edge(b.a, b.b)))
                    .count(),
                doubles
            );
            assert_seen_cage_double_rails(&view, &seen, pose as u64);

            let clearance = view
                .drawing_style
                .world(view.drawing_style.crossing_clearance_pt);
            for render in [crate::scene::primitives, crate::scene::vector_primitives] {
                let mut front = Vec::new();
                let mut rear = Vec::new();
                for part in render(&view) {
                    let Primitive::Path {
                        commands,
                        style,
                        filled: false,
                    } = part
                    else {
                        continue;
                    };
                    let target = match style.stroke {
                        HIDDEN_INK => &mut rear,
                        Color::Ink => &mut front,
                        _ => continue,
                    };
                    target.extend(commands.as_chunks::<2>().0.iter().filter_map(|commands| {
                        let [PathCommand::Move(a), PathCommand::Line(b)] = commands else {
                            return None;
                        };
                        Some((*a, *b, style.width()))
                    }));
                }
                assert!(!front.is_empty() && !rear.is_empty());
                let side = |a: Point, b: Point, p: Point| {
                    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
                };
                for &(a, b, rear_width) in &rear {
                    for &(c, d, front_width) in &front {
                        let cross = side(a, b, c) * side(a, b, d) < 0.
                            && side(c, d, a) * side(c, d, b) < 0.;
                        let distance = [
                            segment_distance(a, c, d),
                            segment_distance(b, c, d),
                            segment_distance(c, a, b),
                            segment_distance(d, a, b),
                        ]
                        .into_iter()
                        .fold(f32::INFINITY, f32::min);
                        let required = clearance + (rear_width + front_width) * 0.5;
                        assert!(
                            !cross && distance + 0.002 >= required,
                            "pose {pose}: rear {a:?}–{b:?} is {distance} from front {c:?}–{d:?}, need {required}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_rear_stroke_that_misses_the_inner_rail_still_clears_its_cap() {
        let rear = Line {
            a: Point::new(-20., 1.),
            b: Point::new(20., 1.),
            bond: 0,
            cage: 0,
        };
        let front = Line {
            a: Point::new(0., 0.),
            b: Point::new(0., -20.),
            bond: 1,
            ..rear
        };
        let mut parts = Vec::new();
        rear.visible_parts(&[front], 3., 40., &mut Vec::new(), &mut parts);
        assert_eq!(parts.len(), 2);
        let x = 8_f32.sqrt();
        assert!((parts[0].b.x + x).abs() < 0.001);
        assert!((parts[1].a.x - x).abs() < 0.001);
    }

    #[test]
    fn a_seen_inner_line_masks_a_rear_crossing_and_removes_a_short_end() {
        let from = |ax, ay, bx, by| Line {
            a: Point::new(ax, ay),
            b: Point::new(bx, by),
            bond: 0,
            cage: 0,
        };
        let crossing = from(12., -250., 12., 250.);
        let inner = crossing
            .offset_inner(Point::new(120., 0.), INNER_OFFSET * 42.)
            .unwrap();
        assert!((inner.a.x - 18.3).abs() < 0.001);
        assert!((inner.a.y + 165.).abs() < 0.001);
        let hidden = from(0., 0., 100., 0.);
        let radius = crate::style::DEFAULT.world(crate::style::DEFAULT.crossing_clearance_pt) + 2.;
        let mut drawn = Vec::new();
        hidden.visible_parts(
            &[crossing, inner],
            radius,
            100.,
            &mut Vec::new(),
            &mut drawn,
        );
        assert_eq!(drawn.len(), 1);
        assert!((drawn[0].a.x - (18.3 + radius)).abs() < 0.001);
        assert_eq!(drawn[0].b, hidden.b);
    }

    #[test]
    fn a_seen_inner_line_stays_inside_a_shallow_face() {
        let a = Point::new(0., 0.);
        let b = Point::new(42., 0.);
        let face = CageFace {
            atoms: vec![1, 2, 3, 4],
            points: vec![a, b, Point::new(42., 3.), Point::new(0., 3.)],
            center: Point::new(21., 1.5),
            depth: 0.1,
            seen: true,
            rim_bonds: Vec::new(),
        };
        let bond = Line {
            a,
            b,
            bond: 0,
            cage: 0,
        };
        let width = 1.75;
        let clearance = 3.2;
        assert!(
            bond.inner(face.center, &face.points, 42., width, clearance)
                .is_none()
        );

        let wider = CageFace {
            points: vec![a, b, Point::new(42., 6.), Point::new(0., 6.)],
            ..face
        };
        let (inner, _) = bond
            .inner(wider.center, &wider.points, 42., width, clearance)
            .unwrap();
        assert!((inner.a.y - (width + clearance)).abs() < 0.001);
        assert_eq!(inner.a.y, inner.b.y);
    }

    #[test]
    fn rear_fragments_use_the_full_foreshortened_bond_length() {
        let hidden = Line {
            a: Point::new(0., 0.),
            b: Point::new(33., 0.),
            bond: 0,
            cage: 0,
        };
        let seen = [11., 30.].map(|x| Line {
            a: Point::new(x, -2.),
            b: Point::new(x, 2.),
            ..hidden
        });
        let mut drawn = Vec::new();
        hidden.visible_parts(&seen, 1., 100., &mut Vec::new(), &mut drawn);
        // On a 100-unit bond tilted to a 33-unit projection, the 10-unit
        // end and 17-unit middle fragments should both disappear.
        assert!(drawn.is_empty());

        hidden.visible_parts(&seen[1..], 1., 100., &mut Vec::new(), &mut drawn);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].a, hidden.a);
        assert!((drawn[0].b.x - 29.).abs() < 0.001);
    }

    #[test]
    fn projected_ordinary_ring_uses_normal_bond_strokes() {
        let mut doc = Document::default();
        let ids: Vec<_> = (0..6)
            .map(|i| {
                let angle = i as f32 * std::f32::consts::FRAC_PI_3;
                let a = doc.add_atom("C", Point::new(42. * angle.cos(), 28. * angle.sin()));
                doc.atom_mut(a).unwrap().depth = 25. * angle.sin();
                a
            })
            .collect();
        for (i, (a, b)) in closed_edges(&ids).enumerate() {
            doc.add_bond(a, b, if i.is_multiple_of(2) { 2 } else { 1 }, "plain");
        }
        let cage = CageBonds::new(&doc, &Paint::new(&doc));
        assert!(doc.bonds.iter().all(|bond| !cage.contains(bond)));
        assert!(crate::scene::primitives(&doc).iter().all(|primitive| {
            !matches!(primitive, Primitive::Path { style, .. } if style.stroke == HIDDEN_INK)
        }));
    }
}
