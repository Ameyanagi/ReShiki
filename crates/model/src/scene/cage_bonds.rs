//! Projected closed-cage bonds use the visibility of their incident faces.
use super::{BondScene, Primitive, bond_segment_with_faces, projected_bonds};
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
const MIN_FRAGMENT: f32 = 0.10;

type Edge = (u64, u64);

/// Every classified edge and its nearest visible face, if any.
#[derive(Default)]
pub(super) struct CageBonds(BTreeMap<Edge, Option<Rc<CageFace>>>);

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
        for cage in cages {
            let mut facing = BTreeMap::new();
            for face in cage {
                let face = Rc::new(face);
                for (a, b) in closed_edges(&face.atoms) {
                    let nearest = facing.entry(edge(a, b)).or_insert(None::<Rc<CageFace>>);
                    if face.depth > 0.
                        && nearest
                            .as_ref()
                            .is_none_or(|previous| face.depth > previous.depth)
                    {
                        *nearest = Some(Rc::clone(&face));
                    }
                }
            }
            if facing.keys().all(|edge| plain.contains(edge)) {
                result.0.extend(facing);
            }
        }
        result
    }

    pub(super) fn contains(&self, bond: &Bond) -> bool {
        self.0.contains_key(&edge(bond.a, bond.b))
    }

    pub(super) fn ink(&self, scene: BondScene<'_, '_>) -> CageInk {
        if self.0.is_empty() {
            return CageInk::default();
        }

        let width = scene.style.line_width();
        let mut seen = Vec::new();
        let mut hidden = Vec::new();
        for (index, bond) in scene.doc.bonds.iter().enumerate() {
            let Some(face) = self.0.get(&edge(bond.a, bond.b)) else {
                continue;
            };
            let Some((a, b)) = bond_segment_with_faces(scene.faces, bond, Some(scene.opacity))
            else {
                continue;
            };
            if a.distance(b) <= 0.001 {
                continue;
            }
            let line = Line {
                a,
                b,
                bond: index,
                atoms: Some([bond.a, bond.b]),
            };
            if let Some(face) = face {
                seen.push(line);
                if bond.order == 2
                    && let Some(inner) = line.inner(face, scene.style.bond_length_world, width)
                {
                    seen.push(inner);
                }
            } else {
                hidden.push(line);
            }
        }

        let hidden_width = width * HIDDEN_WIDTH;
        let clearance = scene.style.world(scene.style.crossing_clearance_pt);
        let radius = clearance + (width + hidden_width) * 0.5;
        let mut cuts = Vec::new();
        let mut rear = Vec::new();
        for line in hidden {
            line.visible_parts(&seen, radius, &mut cuts, &mut rear);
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

    pub(super) fn bond_parts(&self, index: usize) -> Vec<Primitive> {
        let for_bond = |line: &Line| line.bond == index;
        [
            stroke(
                self.rear.iter().copied().filter(for_bond),
                HIDDEN_INK,
                self.width * HIDDEN_WIDTH,
            ),
            stroke(
                self.seen.iter().copied().filter(for_bond),
                Color::Ink,
                self.width,
            ),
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
    atoms: Option<[u64; 2]>,
}

impl Line {
    fn inner(self, face: &CageFace, bond_length: f32, width: f32) -> Option<Self> {
        let preferred = self.offset_inner(face.center, bond_length)?;
        let clip = |a, b| {
            projected_bonds::clip(a, b, &face.points, width * 0.5)
                .filter(|(a, b)| a.distance(*b) >= width)
        };
        let (a, b) = clip(preferred.a, preferred.b).unwrap_or_else(|| {
            // An edge-on face may have less room than the specified offset.
            // Keep the rail parallel and move it toward the face interior.
            let a = self.a.lerp(self.b, INNER_TRIM).lerp(face.center, 0.5);
            let b = self.b.lerp(self.a, INNER_TRIM).lerp(face.center, 0.5);
            clip(a, b).unwrap_or((a, b))
        });
        Some(Self { a, b, ..preferred })
    }

    fn offset_inner(self, center: Point, bond_length: f32) -> Option<Self> {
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
        let offset = side * INNER_OFFSET * bond_length;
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
        cuts: &mut Vec<(f32, f32)>,
        out: &mut Vec<Self>,
    ) {
        cuts.clear();
        for line in seen {
            if self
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
        let mut start = 0.;
        for (end, next) in cuts.iter().copied().chain(std::iter::once((1., 1.))) {
            if end - start >= MIN_FRAGMENT {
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
            atoms: None,
        };
        let crossing = from(12., -250., 12., 250.);
        let inner = crossing.offset_inner(Point::new(120., 0.), 42.).unwrap();
        assert!((inner.a.x - 18.3).abs() < 0.001);
        assert!((inner.a.y + 165.).abs() < 0.001);
        let hidden = from(0., 0., 100., 0.);
        let radius = crate::style::DEFAULT.world(crate::style::DEFAULT.crossing_clearance_pt) + 2.;
        let mut drawn = Vec::new();
        hidden.visible_parts(&[crossing, inner], radius, &mut Vec::new(), &mut drawn);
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
        };
        let bond = Line {
            a,
            b,
            bond: 0,
            atoms: Some([1, 2]),
        };
        let inner = bond.inner(&face, 42., 1.75).unwrap();
        assert!((0. ..=3.).contains(&inner.a.y));
        assert_eq!(inner.a.y, inner.b.y);
        assert!(inner.a.x > a.x && inner.b.x < b.x);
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
