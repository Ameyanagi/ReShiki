//! Position new branches without moving any retained drawing atom.

use super::super::structure::{Bond3, add3, cross3, dot3, len3, sub3};
use super::{Camera3d, Structure};
use reshiki::document::{Bond, Document, Point};
use reshiki::models3d::Drawn;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub(super) struct Site {
    pub offset: Point,
    pub xyz: [f32; 3],
}

/// Carry the editable layout across a detached send, even if the model
/// currently shows a flattened projection. Offsets use the source page's
/// bond length so a destination with a different style keeps its proportions.
pub(super) fn drawing_sites(
    doc: &Document,
    sites: impl Iterator<Item = (u64, [f32; 3])>,
    saved: Option<&Drawn>,
) -> HashMap<u64, Site> {
    let positions: HashMap<_, _> = sites.collect();
    let mut drawing = HashMap::with_capacity(positions.len());
    let mut lo = Point::new(f32::MAX, f32::MAX);
    let mut hi = Point::new(f32::MIN, f32::MIN);
    let mut capture = |id, p: Point| {
        if let Some(&xyz) = positions.get(&id) {
            lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
            drawing.insert(id, Site { offset: p, xyz });
        }
    };
    if let Some(drawing) = saved {
        for &(id, p, ..) in &drawing.atoms {
            capture(id, p);
        }
    } else {
        for a in &doc.atoms {
            capture(a.id, a.position);
        }
    }
    let length = doc.drawing_style.bond_length_world;
    for site in drawing.values_mut() {
        let center = lo.lerp(hi, 0.5);
        let p = site.offset;
        site.offset = Point::new((p.x - center.x) / length, (p.y - center.y) / length);
    }
    drawing
}

/// Plan against one 2D layout at a time. A saved drawing can face in the
/// opposite direction from the current projection. Unplaced atoms must not
/// influence the choice of a free direction, even on a subsequent Redo.
pub(super) fn attached_positions(
    doc: &Document,
    saved: Option<&Drawn>,
    structure: &Structure,
    bonds: &[Bond3],
    ids: &[Option<u64>],
    projection: Camera3d,
    scale: f32,
) -> HashMap<u64, Point> {
    let id = |i: usize| ids.get(i).copied().flatten();
    let mut fixed = HashSet::new();
    let mut added = HashSet::new();
    for (i, atom) in structure.atoms.iter().enumerate() {
        if atom.source.is_some() {
            fixed.insert(i);
        } else if let Some(id) = id(i) {
            added.insert(id);
        }
    }
    if added.is_empty() {
        return HashMap::new();
    }
    let mut paper = Document {
        atoms: doc
            .atoms
            .iter()
            .filter(|a| !added.contains(&a.id))
            .cloned()
            .collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|b| !added.contains(&b.a) && !added.contains(&b.b))
            .cloned()
            .collect(),
        drawing_style: doc.drawing_style.clone(),
        ..Document::default()
    };
    if let Some(saved) = saved {
        let original: HashMap<_, _> = saved.atoms.iter().map(|(id, p, ..)| (*id, *p)).collect();
        for atom in &mut paper.atoms {
            if let Some(&p) = original.get(&atom.id) {
                atom.position = p;
            }
        }
    }

    let length = paper.drawing_style.bond_length_world;
    let graph = structure.adjacency();
    let neighbors = |i: usize| graph.get(i).into_iter().flatten().copied();
    let mut result = HashMap::new();
    for bond in bonds {
        let [Some(a), Some(b)] = [bond.a, bond.b].map(|i| structure.atoms.get(i)) else {
            continue;
        };
        let (anchor, first, parent, child) = match (a.source, b.source) {
            (Some(_), None) => (bond.a, bond.b, a, b),
            (None, Some(_)) => (bond.b, bond.a, b, a),
            _ => continue,
        };
        if fixed.contains(&first) || id(first).is_none() {
            continue;
        }
        let Some(start) = id(anchor).and_then(|id| paper.atom(id)).map(|a| a.position) else {
            continue;
        };
        let scaffold = neighbors(anchor)
            .filter_map(|i| paper.atom(id(i)?))
            .map(|a| a.position)
            .collect::<Vec<_>>();
        let branches = neighbors(anchor)
            .filter(|&i| id(i).is_some() && !fixed.contains(&i))
            .collect::<Vec<_>>();
        let mut placed = Vec::new();
        // Lay out terminal arms together. Keep the regular spacing in an
        // open drawing, then try a tighter spread if a label would collide.
        if let [base] = scaffold.as_slice()
            && matches!(branches.len(), 2 | 3)
            && branches
                .iter()
                .all(|&i| neighbors(i).all(|j| j == anchor || id(j).is_none()))
        {
            let direction = (start.y - base.y).atan2(start.x - base.x);
            let step = 360. / (branches.len() + 1) as f32;
            let mut best = -1.;
            for (narrow, turn) in [
                (0., 0.),
                (0., 15.),
                (0., -15.),
                (15., 0.),
                (15., 15.),
                (15., -15.),
                (30., 0.),
                (30., 15.),
                (30., -15.),
            ] {
                let candidate = branches
                    .iter()
                    .enumerate()
                    .map(|(arm, &i)| {
                        let offset = arm as f32 - (branches.len() - 1) as f32 / 2.;
                        let a = direction + (offset * (step - narrow) + turn).to_radians();
                        (i, start.offset(length * a.cos(), length * a.sin()))
                    })
                    .collect::<Vec<_>>();
                let clearance = candidate
                    .iter()
                    .flat_map(|(_, p)| paper.atoms.iter().map(move |a| p.distance(a.position)))
                    .fold(length, f32::min);
                if clearance > best {
                    placed = candidate;
                    best = clearance;
                }
                if best >= 0.9 * length {
                    break;
                }
            }
        } else {
            let mut group = Vec::new();
            let mut pending = vec![first];
            fixed.insert(first);
            while let Some(i) = pending.pop() {
                group.push(i);
                pending.extend(neighbors(i).filter(|&j| fixed.insert(j)));
            }
            // Two arms of the same ring meet at the retained site. Face
            // the ring toward the page with its bisector pointing outward.
            let u = sub3(child.xyz, parent.xyz);
            let other = neighbors(anchor)
                .find(|&i| i != first && group.contains(&i))
                .and_then(|i| structure.atoms.get(i));
            if let ([base], Some(other)) = (scaffold.as_slice(), other) {
                let v = sub3(other.xyz, parent.xyz);
                let forward = add3(u, v);
                let side = cross3(cross3(u, v), forward);
                if len3(side) > 1e-5 {
                    let size = 2. * f64::from(length) / (len3(u) + len3(v));
                    let (sin, cos) = (start.y - base.y).atan2(start.x - base.x).sin_cos();
                    for &i in &group {
                        let Some(site) = structure.atoms.get(i) else {
                            continue;
                        };
                        let delta = sub3(site.xyz, parent.xyz);
                        let x = (size * dot3(delta, forward) / len3(forward)) as f32;
                        let y = (size * dot3(delta, side) / len3(side)) as f32;
                        placed.push((i, start.offset(cos * x - sin * y, sin * x + cos * y)));
                    }
                }
            }
            if placed.is_empty() {
                let to = reshiki::editing::bond_extension_at_length(
                    &paper,
                    start,
                    id(anchor),
                    bond.order,
                    length,
                );
                let [x, y, _] = projection.rotate_vec(u);
                let angle = (to.y - start.y).atan2(to.x - start.x) - (-y as f32).atan2(x as f32);
                let (sin, cos) = angle.sin_cos();
                for i in group {
                    let Some(site) = structure.atoms.get(i) else {
                        continue;
                    };
                    let [x, y, _] = projection.rotate_vec(sub3(site.xyz, child.xyz));
                    let (dx, dy) = (x as f32 * scale, -y as f32 * scale);
                    placed.push((i, to.offset(cos * dx - sin * dy, sin * dx + cos * dy)));
                }
            }
        }
        for (i, position) in placed {
            fixed.insert(i);
            let Some(mut atom) = id(i).and_then(|id| doc.atom(id)).cloned() else {
                continue;
            };
            result.insert(atom.id, position);
            atom.position = position;
            paper.atoms.push(atom);
        }
        if let (Some(a), Some(b)) = (id(anchor), id(first)) {
            paper.bonds.push(Bond::plain(a, b, bond.order, "plain"));
        }
    }
    result
}
