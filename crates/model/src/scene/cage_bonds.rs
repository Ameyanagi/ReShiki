//! Projected closed-cage bonds use the visibility of their incident faces.
use super::{FaceIndex, Primitive, bond_segment_with_faces, projected_bonds};
use crate::{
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
const MIN_END_FRAGMENT: f32 = 0.15;
const MIN_MIDDLE_FRAGMENT: f32 = 0.25;

type Edge = (u64, u64);

struct CageEdge {
    cage: usize,
    face: Option<Rc<CageFace>>,
}

/// Every classified edge and its nearest visible face, if any.
#[derive(Default)]
pub(super) struct CageBonds(BTreeMap<Edge, CageEdge>);

fn edge(a: u64, b: u64) -> Edge {
    (a.min(b), a.max(b))
}

impl CageBonds {
    pub(super) fn new(doc: &Document, opacity: &Paint) -> Self {
        let cages = crate::rear_opacity::cage_face_centroids(doc);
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
        for (cage_index, cage) in cages.into_iter().enumerate() {
            let mut facing = BTreeMap::new();
            for face in cage {
                let face = Rc::new(face);
                for (a, b) in closed_edges(&face.atoms) {
                    let nearest = facing.entry(edge(a, b)).or_insert(None::<Rc<CageFace>>);
                    if face.sees_bond(a, b)
                        && nearest
                            .as_ref()
                            .is_none_or(|previous| face.depth > previous.depth)
                    {
                        *nearest = Some(Rc::clone(&face));
                    }
                }
            }
            if facing.keys().all(|edge| plain.contains(edge)) {
                result.0.extend(facing.into_iter().map(|(edge, face)| {
                    (
                        edge,
                        CageEdge {
                            cage: cage_index,
                            face,
                        },
                    )
                }));
            }
        }
        result
    }

    pub(super) fn contains(&self, bond: &Bond) -> bool {
        self.0.contains_key(&edge(bond.a, bond.b))
    }

    pub(super) fn same_cage(&self, a: &Bond, b: &Bond) -> bool {
        self.0
            .get(&edge(a.a, a.b))
            .zip(self.0.get(&edge(b.a, b.b)))
            .is_some_and(|(a, b)| a.cage == b.cage)
    }

    pub(super) fn ink(&self, faces: &FaceIndex<'_>, opacity: &Paint) -> CageInk {
        if self.0.is_empty() {
            return CageInk::default();
        }

        let doc = faces.doc();
        let style = &doc.drawing_style;
        let width = style.line_width();
        let clearance = style.world(style.crossing_clearance_pt);
        let mut seen = Vec::new();
        let mut hidden = Vec::new();
        for (index, bond) in doc.bonds.iter().enumerate() {
            let Some(cage_edge) = self.0.get(&edge(bond.a, bond.b)) else {
                continue;
            };
            let Some((a, b)) = bond_segment_with_faces(faces, bond, Some(opacity)) else {
                continue;
            };
            if a.distance(b) <= 0.001 {
                continue;
            }
            let line = Line {
                a,
                b,
                bond: index,
                cage: cage_edge.cage,
                atoms: Some([bond.a, bond.b]),
            };
            if let Some(face) = &cage_edge.face {
                seen.push(line);
                if bond.order == 2
                    && let Some(inner) = line.inner(face, style.bond_length_world, width, clearance)
                {
                    seen.push(inner);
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
    atoms: Option<[u64; 2]>,
}

impl Line {
    fn inner(self, face: &CageFace, bond_length: f32, width: f32, clearance: f32) -> Option<Self> {
        let minimum = width + clearance;
        let preferred = (INNER_OFFSET * bond_length).max(minimum);
        let fit = |offset| {
            let rail = self.offset_inner(face.center, offset)?;
            let (a, b) = projected_bonds::clip(rail.a, rail.b, &face.points, width * 0.5)?;
            (a.distance(b) >= width).then_some(Self { a, b, ..rail })
        };
        // A narrow face can still fit a parallel inner stroke if there is
        // room for both strokes and the specified clearance between them.
        fit(preferred).or_else(|| (preferred > minimum).then(|| fit(minimum)).flatten())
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
            atoms: None,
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
            if self.cage != line.cage
                || self
                    .atoms
                    .zip(line.atoms)
                    .is_some_and(|(a, b)| a.iter().any(|id| b.contains(id)))
            {
                continue;
            }
            if let Some((from, to)) =
                crate::crossings::line_clearance((self.a, self.b), (line.a, line.b), radius)
            {
                cuts.push((from.max(0.), to.min(1.)));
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
mod tests {
    use super::*;

    #[test]
    fn a_seen_inner_line_masks_a_rear_crossing_and_removes_a_short_end() {
        let from = |ax, ay, bx, by| Line {
            a: Point::new(ax, ay),
            b: Point::new(bx, by),
            bond: 0,
            cage: 0,
            atoms: None,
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
            atoms: Some([1, 2]),
        };
        let width = 1.75;
        let clearance = 3.2;
        assert!(bond.inner(&face, 42., width, clearance).is_none());

        let wider = CageFace {
            points: vec![a, b, Point::new(42., 6.), Point::new(0., 6.)],
            ..face
        };
        let inner = bond.inner(&wider, 42., width, clearance).unwrap();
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
            atoms: None,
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
