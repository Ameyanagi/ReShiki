//! Coordination shells in the original lattice, independent of display copies.
use super::{Crossing, Model3d, crystal, dot, length, sub, zip3};
use crate::{
    document::Document,
    editing::{BOND_TOLERANCE, ELEMENTS, covalent_radius},
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub atom: u64,
    /// Lattice translation relative to the centre's displayed copy.
    pub image: [i32; 3],
    /// Cartesian Å, including the translation, for the original centre.
    pub position: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Polyhedron {
    pub center: u64,
    /// All coordinated neighbours, including any inside the hull or on an edge.
    pub corners: Vec<Corner>,
    /// Indices into corners, counterclockwise as seen from outside.
    pub faces: Vec<Vec<usize>>,
}

pub fn default_center(element: &str) -> bool {
    ELEMENTS
        .iter()
        .position(|&s| s == element)
        .is_some_and(|i| reshiki_qcdata::is_metal_atomic_number(i as u32 + 1))
}

/// All selectable elements, including nonmetals such as Si. No hull search.
pub fn elements(doc: &Document, model: &Model3d) -> Vec<String> {
    if model.cell.is_none() {
        return vec![];
    }
    let ids = model.ids();
    let mut names: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| ids.contains(&a.id))
        .map(|a| a.element.as_str())
        .filter(|s| ELEMENTS.contains(s))
        .collect();
    names.sort_unstable();
    names.dedup();
    names.into_iter().map(str::to_owned).collect()
}

pub(super) fn cross([x, y, z]: [f32; 3], [a, b, c]: [f32; 3]) -> [f32; 3] {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}

/// One shell per original centre. Translate the whole shell for every
/// displayed centre, even when some corner images are outside the repeat.
/// None selects metals and an explicit list replaces the defaults.
pub fn geometry(doc: &Document, model: &Model3d, centers: Option<&[String]>) -> Vec<Polyhedron> {
    let Some(cell) = &model.cell else {
        return vec![];
    };
    // Bound pair searches by the crystal import limit, and the supporting
    // plane search by the coordination number. Never truncate a shell.
    const MAX_CORNERS: usize = 16;
    if model.atoms.len() > 2_000 || model.generated.is_some() {
        return vec![];
    }
    let ids = model.ids();
    if !crystal::valid(Some(cell), &model.sites, &ids) {
        return vec![];
    }
    let atoms: HashMap<_, _> = doc
        .atoms
        .iter()
        .filter(|a| ids.contains(&a.id))
        .map(|a| (a.id, a.element.as_str()))
        .collect();
    let positions: HashMap<_, _> = model.atoms.iter().map(|a| (a.id, a.xyz)).collect();
    let mut sites = Vec::new();
    let mut salt = false;
    for atom in &model.atoms {
        let Some(&name) = atoms.get(&atom.id) else {
            return vec![];
        };
        let metal = default_center(name);
        let chosen = centers.map_or(metal, |names| names.iter().any(|s| s == name));
        salt |= matches!(
            name,
            "C" | "N" | "O" | "F" | "P" | "S" | "Cl" | "Se" | "Br" | "Te" | "I"
        );
        sites.push((atom, covalent_radius(name) as f32, metal, chosen));
    }
    // Keep explicit bonds (including long contacts) in both directions.
    let mut bonded: HashMap<u64, Vec<(u64, [i32; 3])>> = HashMap::new();
    let inside = doc.bonds.iter().map(|b| (b.a, b.b, [0; 3]));
    let outside = cell
        .crossing
        .iter()
        .map(|b| (b.a, b.b, b.image.map(i32::from)));
    for (a, b, image) in inside.chain(outside) {
        if ids.contains(&a) && ids.contains(&b) {
            bonded.entry(a).or_default().push((b, image));
            bonded.entry(b).or_default().push((a, image.map(|n| -n)));
        }
    }
    // Each reciprocal length converts a radius in Å to a fractional extent.
    // A skew cell may put a nearest neighbour several lattice vectors away.
    let [a, b, c] = cell.vectors;
    let volume = cell.volume();
    let reciprocal = [cross(b, c), cross(c, a), cross(a, b)].map(|n| {
        let axis = n.map(|v| v / volume);
        (axis, length(axis))
    });
    let largest = sites.iter().map(|s| s.1).fold(0., f32::max);
    if reciprocal.iter().any(|&(_, r)| {
        r * (2. * largest + BOND_TOLERANCE as f32) > f32::from(Crossing::MAX_IMAGE_SHIFT)
    }) {
        return vec![];
    }
    let mut out = Vec::new();
    'center: for &(center, radius, metal, chosen) in &sites {
        if !chosen {
            continue;
        }
        let mut corners = Vec::new();
        let mut include = |atom, image: [i32; 3], xyz, cutoff: f32| {
            let position = zip3(xyz, cell.at(image.map(|n| n as f32)), |x, t| x + t);
            let d = length(sub(position, center.xyz));
            if d > 0.4
                && d < cutoff
                && !corners
                    .iter()
                    .any(|c: &Corner| length(sub(c.position, position)) < 1e-4)
            {
                corners.push(Corner {
                    atom,
                    image,
                    position,
                });
            }
            corners.len() <= MAX_CORNERS
        };
        for &(atom, image) in bonded.get(&center.id).into_iter().flatten() {
            if let Some(&p) = positions.get(&atom)
                && !include(atom, image, p, f32::INFINITY)
            {
                continue 'center;
            }
        }
        // Some files only store part of a network. Complete the local shell
        // by the crystal importer's distance rule, excluding metal-metal
        // contacts in oxides and salts. This does not modify the bond graph.
        for &(other, r, other_metal, _) in &sites {
            if salt && metal && other_metal {
                continue;
            }
            let cutoff = radius + r + BOND_TOLERANCE as f32;
            let delta = sub(center.xyz, other.xyz);
            let ranges = reciprocal.map(|(v, h)| {
                let f = dot(v, delta);
                [
                    (f - h * cutoff).ceil() as i32,
                    (f + h * cutoff).floor() as i32,
                ]
            });
            let [[x0, x1], [y0, y1], [z0, z1]] = ranges;
            for x in x0..=x1 {
                for y in y0..=y1 {
                    for z in z0..=z1 {
                        if !include(other.id, [x, y, z], other.xyz, cutoff) {
                            continue 'center;
                        }
                    }
                }
            }
        }
        if corners.len() >= 4 {
            let faces = hull(&corners);
            if faces.len() >= 4 {
                out.push(Polyhedron {
                    center: center.id,
                    corners,
                    faces,
                });
            }
        }
    }
    out
}

/// A supporting plane defines one face, even if four or more neighbours
/// share it. Only extreme points on the plane are vertices of that face.
fn hull(corners: &[Corner]) -> Vec<Vec<usize>> {
    const EPS: f32 = 1e-4;
    let mut faces = Vec::new();
    let mut seen = HashSet::new();
    for (i, a) in corners.iter().enumerate() {
        for (j, b) in corners.iter().enumerate().skip(i + 1) {
            let u = sub(b.position, a.position);
            'plane: for c in corners.iter().skip(j + 1) {
                let n = cross(u, sub(c.position, a.position));
                let size = length(n);
                if size < EPS {
                    continue;
                }
                let normal = n.map(|v| v / size);
                let mut side = 0.;
                let mut mask = 0_u32;
                for (index, point) in corners.iter().enumerate() {
                    let d = dot(normal, sub(point.position, a.position));
                    if d.abs() <= EPS {
                        mask |= 1 << index;
                    } else if d * side < 0. {
                        continue 'plane;
                    } else {
                        side = d.signum();
                    }
                }
                if side == 0. || mask.count_ones() < 3 || !seen.insert(mask) {
                    continue;
                }
                // Build the lower and upper monotone chains in an outward
                // basis. Removing flat turns skips neighbours along an edge.
                let outward = normal.map(|x| -side * x);
                let v = cross(outward, u);
                let mut points: Vec<_> = corners
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| mask & (1 << index) != 0)
                    .map(|(index, corner)| (index, sub(corner.position, a.position)))
                    .collect();
                points.sort_by(|&(_, l), &(_, r)| {
                    dot(l, u)
                        .total_cmp(&dot(r, u))
                        .then_with(|| dot(l, v).total_cmp(&dot(r, v)))
                });
                let mut polygon = Vec::new();
                let mut chain = Vec::new();
                for _ in 0..2 {
                    for &(index, p) in &points {
                        while let [.., (_, o), (_, q)] = *chain.as_slice()
                            && dot(outward, cross(sub(q, o), sub(p, o))) <= EPS
                        {
                            chain.pop();
                        }
                        chain.push((index, p));
                    }
                    chain.pop();
                    polygon.extend(chain.drain(..).map(|(index, _)| index));
                    points.reverse();
                }
                if polygon.len() >= 3 {
                    faces.push(polygon);
                }
            }
        }
    }
    faces
}

#[cfg(test)]
mod tests;
