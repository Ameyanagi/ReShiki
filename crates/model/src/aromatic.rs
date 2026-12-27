//! Aromatic bond order is retained in the graph; circles follow its closed rings.
use crate::{
    document::{Document, Point},
    graphics::{Graphic, GraphicKind, GraphicStyle},
};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

pub struct Circle {
    pub atoms: Vec<u64>,
    pub center: Point,
    pub radius: f32,
    pub color: crate::palette::Color,
    pub width_pt: f32,
    pub projected_axes: Option<[Point; 2]>,
}
impl Circle {
    pub fn graphic(&self) -> Graphic {
        let mut graphic = Graphic::dragged(
            0,
            GraphicKind::Ellipse,
            self.center.offset(-self.radius, -self.radius),
            self.center.offset(self.radius, self.radius),
            GraphicStyle {
                stroke: self.color,
                width_pt: self.width_pt,
                ..Default::default()
            },
            Default::default(),
            false,
        );
        if let Some([u, v]) = self.projected_axes {
            graphic.origin = self
                .center
                .offset(-self.radius * (u.x + v.x), -self.radius * (u.y + v.y));
            graphic.axis_x = Point::new(2. * self.radius * u.x, 2. * self.radius * u.y);
            graphic.axis_y = Point::new(2. * self.radius * v.x, 2. * self.radius * v.y);
        }
        graphic
    }
    pub fn contains_bond(&self, a: u64, b: u64) -> bool {
        self.atoms
            .iter()
            .zip(self.atoms.iter().cycle().skip(1))
            .any(|(x, y)| (*x == a && *y == b) || (*x == b && *y == a))
    }
}

pub fn circles(doc: &Document) -> Vec<Circle> {
    ring_circles(doc, true)
}

/// A complete selected, charged ring with its own drawn aromatic circle.
pub fn charge_circle(doc: &Document, selection: &[u64]) -> Option<Circle> {
    if selection.len() < 3 {
        return None;
    }
    let mut rings = isolated_circles(doc).into_iter().filter(|ring| {
        ring.atoms.iter().all(|id| selection.contains(id))
            && ring
                .atoms
                .iter()
                .filter_map(|id| doc.atom(*id))
                .map(|atom| atom.charge)
                .sum::<i32>()
                != 0
    });
    let ring = rings.next()?;
    rings.next().is_none().then_some(ring)
}

pub fn toggle_center_charge(doc: &mut Document, selection: &[u64]) -> Result<bool, String> {
    let ring = charge_circle(doc, selection)
        .ok_or("Select one charged, non-fused ring with an aromatic circle")?;
    let center = !ring.atoms.iter().all(|id| {
        doc.atom(*id)
            .is_some_and(|atom| atom.display.center_charge_in_ring)
    });
    for atom in &mut doc.atoms {
        if ring.atoms.contains(&atom.id) {
            atom.display.center_charge_in_ring = center;
        }
    }
    Ok(center)
}

/// Aromatic circles sharing no atom with any other visible ring.
fn isolated_circles(doc: &Document) -> Vec<Circle> {
    let mut rings = circles(doc);
    let mut memberships = HashMap::<u64, usize>::new();
    let atoms = doc.atoms.iter().map(|atom| atom.id).collect::<Vec<_>>();
    for ring in crate::ring_fills::selected_cycles(doc, &atoms) {
        for id in ring {
            *memberships.entry(id).or_default() += 1;
        }
    }
    rings.retain(|ring| {
        ring.atoms.iter().all(|id| memberships.get(id) == Some(&1))
            && !doc
                .bonds
                .iter()
                .any(|bond| bond.ring_arc && ring.contains_bond(bond.a, bond.b))
    });
    rings
}

pub(crate) fn centered_charges(doc: &Document) -> Vec<(Circle, i32)> {
    if !doc
        .atoms
        .iter()
        .any(|atom| atom.display.center_charge_in_ring)
    {
        return Vec::new();
    }
    isolated_circles(doc)
        .into_iter()
        .filter_map(|ring| {
            let charge = ring
                .atoms
                .iter()
                .filter_map(|id| doc.atom(*id))
                .filter(|atom| atom.display.center_charge_in_ring)
                .map(|atom| atom.charge)
                .sum::<i32>();
            (charge != 0).then_some((ring, charge))
        })
        .collect()
}

pub(crate) fn charge_is_centered(doc: &Document, atom: &crate::document::Atom) -> bool {
    atom.charge != 0
        && if atom.display.center_charge_in_ring {
            centered_charges(doc)
                .iter()
                .any(|(ring, _)| ring.atoms.contains(&atom.id))
        } else {
            atom.element == "C"
                && atom.charge == -1
                && crate::scene::haptic::centers_charge(doc, atom.id)
        }
}

pub(crate) fn ring_circles(doc: &Document, aromatic_only: bool) -> Vec<Circle> {
    let eligible = |b: &&crate::document::Bond| {
        (if aromatic_only {
            b.order == 4
        } else {
            matches!(b.order, 1 | 2 | 4)
        }) && doc.bond_visible(b.a, b.b)
    };
    let mut neighbors: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for b in doc.bonds.iter().filter(eligible) {
        neighbors.entry(b.a).or_default().push(b.b);
        neighbors.entry(b.b).or_default().push(b.a);
    }
    for n in neighbors.values_mut() {
        n.sort_unstable();
    }
    let mut seen = BTreeSet::new();
    let mut result = vec![];
    let mut budget = 200_000_usize;
    for b in doc.bonds.iter().filter(eligible) {
        if budget == 0 {
            break;
        }
        let mut previous = HashMap::from([(b.a, b.a)]);
        let mut queue = VecDeque::from([(b.a, 0)]);
        let mut found = false;
        while let Some((id, depth)) = queue.pop_front() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            if depth >= 24 {
                continue;
            }
            for next in neighbors.get(&id).into_iter().flatten().copied() {
                if (id == b.a && next == b.b)
                    || (id == b.b && next == b.a)
                    || previous.contains_key(&next)
                {
                    continue;
                }
                previous.insert(next, id);
                if next == b.b {
                    found = true;
                    break;
                }
                queue.push_back((next, depth + 1));
            }
            if found {
                break;
            }
        }
        if !found {
            continue;
        }
        let mut atoms = vec![b.b];
        let mut id = b.b;
        while id != b.a {
            let Some(parent) = previous.get(&id).copied() else {
                break;
            };
            id = parent;
            atoms.push(id);
        }
        // A wedge reversal must not rotate the ellipse's drawing basis or
        // change a partial curve's traversal. Use one stable cycle ordering.
        if let Some((first, _)) = atoms.iter().enumerate().min_by_key(|(_, id)| *id) {
            atoms.rotate_left(first);
            if atoms.get(1).zip(atoms.last()).is_some_and(|(a, b)| a > b)
                && let Some(tail) = atoms.get_mut(1..)
            {
                tail.reverse();
            }
        }
        let key: BTreeSet<_> = atoms.iter().copied().collect();
        if !seen.insert(key) {
            continue;
        }
        let points: Option<Vec<_>> = atoms
            .iter()
            .map(|id| doc.atom(*id).map(|a| a.position))
            .collect();
        let Some(points) = points.filter(|p| p.len() >= 3) else {
            continue;
        };
        let center = Point::new(
            points.iter().map(|p| p.x).sum::<f32>() / points.len() as f32,
            points.iter().map(|p| p.y).sum::<f32>() / points.len() as f32,
        );
        let projected = ring_plane(doc, &atoms);
        let projected_axes = projected.as_ref().map(|(_, axes)| *axes);
        let planar_points = projected
            .as_ref()
            .map(|(points, _)| points.as_slice())
            .unwrap_or(&points);
        let planar_center = if projected.is_some() {
            Point::default()
        } else {
            center
        };
        let mut clearance = f32::INFINITY;
        let mut length = 0.;
        for (a, z) in planar_points
            .iter()
            .zip(planar_points.iter().cycle().skip(1))
        {
            let l = a.distance(*z);
            if l < 0.1 {
                clearance = 0.;
                break;
            }
            let t = (((planar_center.x - a.x) * (z.x - a.x)
                + (planar_center.y - a.y) * (z.y - a.y))
                / (l * l))
                .clamp(0., 1.);
            clearance = clearance.min(
                planar_center.distance(Point::new(a.x + t * (z.x - a.x), a.y + t * (z.y - a.y))),
            );
            length += l;
        }
        let radius =
            clearance - length / points.len() as f32 * doc.drawing_style.bond_spacing_ratio;
        if radius.is_finite() && radius > doc.drawing_style.line_width() * 2. {
            result.push(Circle {
                atoms,
                center,
                radius,
                color: b.color,
                width_pt: doc.drawing_style.line_width_pt,
                projected_axes,
            });
        }
    }
    result
}

// A stretched regular ring retains an affine image of its inner circle.
// Fit only regular polygons under an affine transform; arbitrary distorted
// rings keep the conservative clearance calculation below.
fn stretched_plane(atoms: &[&crate::document::Atom]) -> Option<(Vec<Point>, [Point; 2])> {
    if atoms.len() < 4 {
        return None;
    }
    let n = atoms.len() as f32;
    let center = [
        atoms.iter().map(|a| a.position.x).sum::<f32>() / n,
        atoms.iter().map(|a| a.position.y).sum::<f32>() / n,
        atoms.iter().map(|a| a.depth).sum::<f32>() / n,
    ];
    let [cx, cy, cz] = center;
    let points: Vec<_> = atoms
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / n).sin_cos();
            (
                [a.position.x - cx, a.position.y - cy, a.depth - cz],
                sin,
                cos,
            )
        })
        .collect();
    let mut u = [0.; 3];
    let mut v = [0.; 3];
    for (p, sin, cos) in &points {
        for ((u, v), value) in u.iter_mut().zip(&mut v).zip(p) {
            *u += value * cos * 2. / n;
            *v += value * sin * 2. / n;
        }
    }
    let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let ru = dot(u, u).sqrt();
    let rv = dot(v, v).sqrt();
    let radius = (ru + rv) / 2.;
    if !radius.is_finite()
        || ru < 0.01
        || rv < 0.01
        || ((ru - rv).abs() < radius * 0.0001 && dot(u, v).abs() < ru * rv * 0.0001)
    {
        return None;
    }
    if points.iter().any(|(p, sin, cos)| {
        p.iter()
            .zip(u)
            .zip(v)
            .any(|((p, u), v)| (p - u * cos - v * sin).abs() > radius * 0.006)
    }) {
        return None;
    }
    let [ux, uy, _] = u;
    let [vx, vy, _] = v;
    Some((
        points
            .iter()
            .map(|(_, sin, cos)| Point::new(radius * cos, radius * sin))
            .collect(),
        [
            Point::new(ux / radius, uy / radius),
            Point::new(vx / radius, vy / radius),
        ],
    ))
}

// A rigidly tilted planar ring retains its unprojected circle as an ellipse.
pub(crate) fn ring_plane(doc: &Document, ids: &[u64]) -> Option<(Vec<Point>, [Point; 2])> {
    let atoms: Option<Vec<_>> = ids.iter().map(|id| doc.atom(*id)).collect();
    let atoms = atoms?;
    if let Some(plane) = stretched_plane(&atoms) {
        return Some(plane);
    }
    if !atoms.iter().any(|a| a.depth.abs() > 0.001) {
        return None;
    }
    let n = atoms.len() as f32;
    let center = [
        atoms.iter().map(|a| a.position.x).sum::<f32>() / n,
        atoms.iter().map(|a| a.position.y).sum::<f32>() / n,
        atoms.iter().map(|a| a.depth).sum::<f32>() / n,
    ];
    let [cx, cy, cz] = center;
    let points: Vec<_> = atoms
        .iter()
        .map(|a| [a.position.x - cx, a.position.y - cy, a.depth - cz])
        .collect();
    let dot = |[x, y, z]: [f32; 3], [a, b, c]: [f32; 3]| x * a + y * b + z * c;
    let cross =
        |[x, y, z]: [f32; 3], [a, b, c]: [f32; 3]| [y * c - z * b, z * a - x * c, x * b - y * a];
    let unit = |v: [f32; 3]| {
        let length = dot(v, v).sqrt();
        (length > 0.001).then(|| v.map(|n| n / length))
    };
    let u = unit(*points.first()?)?;
    let normal = points.iter().find_map(|v| unit(cross(u, *v)))?;
    if points.iter().any(|v| dot(*v, normal).abs() > 0.01) {
        return None;
    }
    let v = cross(normal, u);
    let projected = points
        .iter()
        .map(|p| Point::new(dot(*p, u), dot(*p, v)))
        .collect();
    let [ux, uy, _] = u;
    let [vx, vy, _] = v;
    Some((projected, [Point::new(ux, uy), Point::new(vx, vy)]))
}
#[cfg(test)]
mod charge_tests;
#[cfg(test)]
mod projection_tests;
