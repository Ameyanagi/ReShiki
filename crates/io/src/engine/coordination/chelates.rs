//! Put metals inside donor rings and make space beside crowded chelates.
use super::{
    Ligand, Positions, depict, heading, ligand_positions, ligands, molecular, polar, quality, rigid,
};
use crate::document::{Atom, Document, Point};
use std::f32::consts::{PI, TAU};

fn single_metal(doc: &Document) -> Option<&Atom> {
    let mut metals = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a));
    let metal = metals.next()?;
    if metals.next().is_some() || doc.bonds.iter().any(|b| b.order == 0) {
        return None;
    }
    Some(metal)
}

// Lay out the free ring before choosing the metal position. Place each
// single-atom ligand in a separate gap between donor rays inside the rim.
pub(super) fn macrocycle(
    doc: &Document,
    original: Option<&Positions>,
) -> Option<(quality::Quality, Document)> {
    let metal = single_metal(doc)?;
    let mut groups = ligands(doc, metal.id)?;
    if groups.len() > 4
        || !doc
            .bonds
            .iter()
            .all(|b| (b.a != metal.id && b.b != metal.id) || b.order == 1 || b.is_dative())
    {
        return None;
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.donors.len()));
    let (group, rest) = groups.split_first()?;
    let three_donors = match (group.donors.len(), rest.len()) {
        (3, 1..=3) => true,
        (4.., 0..=2) => false,
        _ => return None,
    };
    if rest.iter().any(|g| g.atoms.len() != 1) {
        return None;
    }
    let axial: Vec<_> = rest.iter().flat_map(|g| g.donors.iter().copied()).collect();
    let ligand = rigid::fragment(doc, &group.atoms);
    let mol = molecular::prepare(&ligand).ok()?;
    if !three_donors && let Some(bridge) = bridged(doc, metal, group, &mol, &axial, original) {
        return Some(bridge);
    }
    let ring = mol.state.rings.atoms.iter().find(|ring| {
        ring.len() >= 9
            && group
                .donors
                .iter()
                .all(|d| ring.iter().any(|&i| mol.ids.get(i) == Some(d)))
    })?;
    // An absolute font allowance for axial atom labels avoids multiplying
    // the median length on each cleanup. Empty cavities keep the normal scale.
    let style = &doc.drawing_style;
    let room = if axial.is_empty() {
        0.
    } else {
        style.font_size()
    };
    // Reserve room for the metal, a terminal label and a visible line.
    // In a regular polygon the edge-to-apothem ratio decreases with ring size.
    let ratio = 2. * (PI / ring.len() as f32).tan();
    let space = if three_donors { 3.25 * ratio } else { 1.85 };
    let step = style.bond_length_world.max(space * room);
    if !three_donors
        && let Some(rim) = crown(doc, &ligand, &mol, ring, group, room)
        && let Some(drawing) = surround(doc, metal, group, &axial, original, rim)
        && drawing.0.clear()
    {
        return Some(drawing);
    }

    let rim = Rim {
        shape: ligand_positions(&mol, step, true, None)?,
        // The centroid of three unequally spaced donors lies off centre.
        // Use the entire rim to locate the metal and only donors to define gaps.
        corners: if three_donors {
            ring.iter()
                .map(|&i| mol.ids.get(i).copied())
                .collect::<Option<_>>()?
        } else {
            group.donors.clone()
        },
        radii: if three_donors {
            [2. / 3., 0.75, 0.6, 0.8].map(|fraction| fraction * step / ratio)
        } else {
            REACH.map(|r| r * step)
        },
    };
    surround(doc, metal, group, &axial, original, rim)
}

const REACH: [f32; 4] = [1.65, 1.4, 1.2, 1.95];
struct Rim {
    shape: Positions,
    corners: Vec<u64>,
    radii: [f32; 4],
}

fn surround(
    doc: &Document,
    metal: &Atom,
    group: &Ligand,
    axial: &[u64],
    original: Option<&Positions>,
    rim: Rim,
) -> Option<(quality::Quality, Document)> {
    let Rim {
        mut shape,
        corners,
        radii,
    } = rim;
    let mut trial = doc.clone();
    let n = corners.len() as f32;
    let mut center = Point::default();
    for id in &corners {
        let p = *shape.get(id)?;
        center = center.offset(p.x / n, p.y / n);
    }
    let site = trial.atom_mut(metal.id)?;
    site.position = center;
    let mut preferred = -PI / 2.;
    if let Some(old) = original {
        // Keep the first donor ray and the winding about the metal.
        // Prefer the original axial gaps whenever the labels fit.
        let first = group.donors.first()?;
        let axis = heading(center, *shape.get(first)?);
        rigid::preserve_order(&mut shape, group, old, site, axis)?;
        let previous = *old.get(&metal.id)?;
        let turn = (heading(previous, *old.get(first)?) - axis).to_degrees();
        for p in shape.values_mut() {
            *p = p.turned(center, turn);
        }
        if let Some(a) = axial.first() {
            preferred = heading(previous, *old.get(a)?);
        }
    }
    for atom in &mut trial.atoms {
        if let Some(&point) = shape.get(&atom.id) {
            atom.position = point;
        }
    }
    if axial.is_empty() {
        return Some((quality::finish(&mut trial, None), trial));
    }
    let sites = if group.donors.len() == 3 {
        &group.donors
    } else {
        &corners
    };
    let mut rays = sites
        .iter()
        .map(|id| Some(heading(center, *shape.get(id)?)))
        .collect::<Option<Vec<_>>>()?;
    rays.sort_by(f32::total_cmp);
    rays.push(rays.first()? + TAU);
    let mut gaps: Vec<_> = rays
        .array_windows()
        .map(|&[a, b]| (b - a, (a + b) / 2.))
        .collect();
    // Treat equal gaps alike despite rounding. Prefer the widest on import.
    gaps.sort_by_key(|&(width, angle)| {
        let space = -(width.to_degrees().round() as i32);
        let deviation = ((angle - preferred).cos() * -1000.).round() as i32;
        if original.is_some() {
            (deviation, space)
        } else {
            (space, deviation)
        }
    });
    let mut best = None;
    for &(_, angle) in &gaps {
        let mut gap = None;
        let mut directions = vec![angle];
        for &id in axial.iter().skip(1) {
            let target = if let Some(old) = original {
                heading(*old.get(&metal.id)?, *old.get(&id)?)
            } else {
                angle + PI
            };
            let &(_, far) = gaps
                .iter()
                .filter(|(_, dir)| !directions.contains(dir))
                .max_by_key(|(_, dir)| (1000. * (dir - target).cos()).round() as i32)?;
            directions.push(far);
        }
        // Three terminal ligands fill all three gaps. When the input is
        // crowded, choosing each nearest gap can reverse their winding.
        if let (Some(old), &[_, b, c], [_, u, v]) = (original, axial, directions.as_mut_slice()) {
            let origin = *old.get(&metal.id)?;
            let offset = |p| (heading(origin, p) - preferred).rem_euclid(TAU);
            let before = offset(*old.get(&b)?) < offset(*old.get(&c)?);
            if before != ((*u - angle).rem_euclid(TAU) < (*v - angle).rem_euclid(TAU)) {
                std::mem::swap(u, v);
            }
        }
        for radius in radii {
            for (&id, &dir) in axial.iter().zip(&directions) {
                trial.atom_mut(id)?.position = polar(center, radius, dir);
            }
            let score = quality::measure(&trial);
            if score == quality::Quality::default() {
                return Some((score, trial));
            }
            if gap.as_ref().is_none_or(|(q, _)| score < *q) {
                gap = Some((score, trial.clone()));
            }
        }
        // Rotate only the best distance in a gap. Most gaps need no search.
        let (_, mut candidate) = gap?;
        let score = quality::finish(&mut candidate, None);
        if score == quality::Quality::default() || original.is_some() && score.clear() {
            return Some((score, candidate));
        }
        if best.as_ref().is_none_or(|(q, _)| score < *q) {
            best = Some((score, candidate));
        }
    }
    best
}

fn classes(mol: &molecular::Molecule) -> Option<Vec<u32>> {
    super::ranking::rank_cached(
        &mol.state.graph,
        &mol.state.rings.atoms,
        &mol.state.metadata,
        super::ranking::Options {
            break_ties: false,
            include_maps: false,
            ..Default::default()
        },
        &mol.state.valences,
    )
    .ok()
}

// Choose a start and direction by chemical environment. An unbound
// corner or a fused ring then keeps its place across SMILES spellings.
fn crown_order(
    mol: &molecular::Molecule,
    ring: &[usize],
    donors: &[u64],
    sites: &[usize],
) -> Option<Vec<usize>> {
    let start = ring
        .iter()
        .position(|&i| mol.ids.get(i) == donors.first())?;
    let classes = classes(mol)?;
    let mut order = ring.to_vec();
    order.rotate_left(start);
    let mut best = order.clone();
    let key = |i: &usize| {
        (
            mol.ids.get(*i).is_some_and(|id| !donors.contains(id)),
            mol.state
                .rings
                .atoms
                .iter()
                .filter(|ring| ring.contains(i))
                .count(),
            classes.get(*i).copied(),
        )
    };
    for _ in 0..2 {
        for _ in ring {
            if sites.contains(order.first()?)
                && order.iter().map(key).cmp(best.iter().map(key)).is_gt()
            {
                best.clone_from(&order);
            }
            order.rotate_left(1);
        }
        order.split_first_mut()?.1.reverse();
    }
    Some(best)
}

// Place alternating two- and three-carbon bridges on an inner polygon
// of N, O or other heteroatoms. Keep unbound sites in the polygon so
// they leave an empty coordination site instead of distorting the ring.
fn crown(
    doc: &Document,
    ligand: &Document,
    mol: &molecular::Molecule,
    ring: &[usize],
    group: &Ligand,
    room: f32,
) -> Option<Rim> {
    use depict::geometry::{Coordinates, Point};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, TAU};

    let donors = &group.donors;
    let mut sites = Vec::new();
    for &i in ring {
        let id = *mol.ids.get(i)?;
        match doc.atom(id)?.element.as_str() {
            "C" if !donors.contains(&id) => (),
            "O" | "N" | "S" | "P" | "Se" => sites.push(i),
            _ => return None,
        }
    }
    if !(4..=8).contains(&sites.len()) {
        return None;
    }
    let order = crown_order(mol, ring, donors, &sites)?;
    let mut corners = Vec::new();
    let mut seed = Coordinates::new();
    let edge = depict::Options::default().bond_length;
    let angle = TAU / sites.len() as f64;
    let radius = edge / (angle / 2.).sin();
    // Both bridges span a chord of two bond lengths. A three-carbon bridge
    // has a 60° turn at the middle carbon and equal bends on either side.
    let shoulder = (1. - FRAC_PI_6.cos()).acos();
    for (i, span) in order.chunk_by(|_, b| !sites.contains(b)).enumerate() {
        let (&index, carbons) = span.split_first()?;
        corners.push(*mol.ids.get(index)?);
        let axis = i as f64 * angle;
        let mut p = Point {
            x: radius * axis.cos(),
            y: radius * axis.sin(),
        };
        seed.insert(index, p);
        let offsets: &[f64] = match carbons.len() {
            2 => &[-2. * FRAC_PI_6, 0.],
            3 => &[-shoulder, -FRAC_PI_6, FRAC_PI_6],
            _ => return None,
        };
        for (&carbon, offset) in carbons.iter().zip(offsets) {
            let theta = axis + angle / 2. + FRAC_PI_2 + offset;
            p.x += edge * theta.cos();
            p.y += edge * theta.sin();
            seed.insert(carbon, p);
        }
    }

    extend_faces(&mut seed, &mol.state.rings.atoms, &order, edge)?;
    let space = if sites.len() == 4 { 2.2 } else { 1.85 };
    let step = doc.drawing_style.bond_length_world.max(space * room);
    // Start each independent substituent on the outside bisector.
    // Let the ligand solver orient the rest of the group around this bond.
    let mut links = vec![Vec::new(); mol.ids.len()];
    for bond in &mol.state.graph.bonds {
        links.get_mut(bond.a)?.push(bond.b);
        links.get_mut(bond.b)?.push(bond.a);
    }
    let rim: Vec<_> = ring.iter().copied().cycle().take(ring.len() + 2).collect();
    for &[a, id, b] in rim.array_windows() {
        let ns = links.get(id)?;
        if ns.len() != 3 {
            continue;
        }
        let &side = ns.iter().find(|&&x| x != a && x != b)?;
        if seed.contains_key(&side)
            || mol
                .state
                .rings
                .atoms
                .iter()
                .any(|face| face.contains(&id) && face.contains(&side))
        {
            continue;
        }
        let p = *seed.get(&id)?;
        let a = seed.get(&a)?;
        let b = seed.get(&b)?;
        let (x, y) = (2. * p.x - a.x - b.x, 2. * p.y - a.y - b.y);
        let sign = if sites.contains(&id) { -1. } else { 1. };
        let scale = sign * edge / x.hypot(y);
        seed.insert(
            side,
            Point {
                x: p.x + x * scale,
                y: p.y + y * scale,
            },
        );
    }
    let shape = ligand_positions(mol, step, true, Some(&seed))?;
    for bond in &ligand.bonds {
        let length = shape.get(&bond.a)?.distance(*shape.get(&bond.b)?);
        if !(0.9..=1.1).contains(&(length / step)) {
            return None;
        }
    }
    Some(Rim {
        shape,
        corners,
        radii: REACH.map(|r| r * step),
    })
}

// Work outwards, one fused ring at a time. The shared edge has opposite
// winding in the two faces, even far from the centre of the macrocycle.
fn extend_faces(
    seed: &mut depict::geometry::Coordinates,
    faces: &[Vec<usize>],
    ring: &[usize],
    edge: f64,
) -> Option<()> {
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::f64::consts::TAU;
    let mut queue = VecDeque::from([(ring, 1.)]);
    let mut done = HashSet::new();
    while let Some((parent, winding)) = queue.pop_front() {
        let mut sides = HashMap::new();
        for (&a, &b) in parent.iter().zip(parent.iter().cycle().skip(1)) {
            sides.insert((a, b), -winding);
            sides.insert((b, a), winding);
        }
        for (i, face) in faces.iter().enumerate() {
            if done.contains(&i)
                || face.len() == ring.len() && face.iter().all(|v| ring.contains(v))
            {
                continue;
            }
            let Some((first, sign)) = face
                .iter()
                .zip(face.iter().cycle().skip(1))
                .enumerate()
                .find_map(|(j, (&a, &b))| Some((j, *sides.get(&(a, b))?)))
            else {
                continue;
            };
            done.insert(i);
            queue.push_back((face.as_slice(), sign));
            if !(5..=7).contains(&face.len()) {
                return None;
            }
            let mut walk = face.iter().cycle().skip(first).take(face.len());
            let a = *seed.get(walk.next()?)?;
            let mut b = *seed.get(walk.next()?)?;
            let turn = TAU / face.len() as f64 * sign;
            let (s, c) = turn.sin_cos();
            let (mut x, mut y) = (b.x - a.x, b.y - a.y);
            for &id in walk {
                (x, y) = (x * c - y * s, x * s + y * c);
                b.x += x;
                b.y += y;
                if let Some(old) = seed.insert(id, b)
                    && (old.x - b.x).hypot(old.y - b.y) > 0.05 * edge
                {
                    return None;
                }
            }
        }
    }
    Some(())
}

// Move an intact chelate clear of its neighbours. A projected face has
// one centroid line, so only consider two individually visible contacts.
pub(super) fn slide(doc: &Document) -> Option<Document> {
    let metal = single_metal(doc)?;
    let groups = ligands(doc, metal.id)?;
    if groups.len() < 2 {
        return None;
    }
    let view = crate::scene::label_view(doc);
    let mut movable = Vec::new();
    for group in &groups {
        let [a, b] = *group.donors.as_slice() else {
            continue;
        };
        if ![a, b].iter().all(|&id| {
            view.bond_between(id, metal.id)
                .is_some_and(|(_, b)| b.is_dative() || b.order == 1)
        }) {
            continue;
        }
        // Include square-planar (90°) chelates while excluding pairs
        // that span the metal. At equal lengths this cutoff is about 118°.
        let a = doc.atom(a)?.position;
        let b = doc.atom(b)?.position;
        let mid = a.lerp(b, 0.5);
        if mid.distance(metal.position) > a.distance(b) * 0.3 {
            movable.push((group, heading(metal.position, mid)));
        }
    }
    // Try the shortest displacement on each ligand before taking a longer step.
    movable.sort_by_key(|(group, _)| group.atoms.len());
    for step in 1..=5 {
        for &(group, axis) in &movable {
            let distance = doc.drawing_style.bond_length_world * 0.5 * step as f32;
            let mut trial = doc.clone();
            for atom in &mut trial.atoms {
                if group.atoms.contains(&atom.id) {
                    atom.position = polar(atom.position, distance, axis);
                }
            }
            // Turning the drawing cannot remove a crossing or uncover a vertex.
            let points = trial.atoms.iter().map(|a| (a.id, a.position)).collect();
            if super::faults(&view, &points) == 0 && quality::finish(&mut trial, None).clear() {
                return Some(trial);
            }
        }
    }
    None
}

// A cross-bridged chelate has two donor junctions and three independent
// paths. No single ring in the cycle basis describes the entire skeleton.
fn paths_between_donors(
    mol: &molecular::Molecule,
    group: &Ligand,
) -> Option<([Vec<usize>; 3], bool)> {
    let rings = &mol.state.rings;
    if mol.state.graph.bonds.len() != mol.ids.len() + 1 {
        return None;
    }
    let mut links = vec![Vec::new(); mol.ids.len()];
    for ring in &rings.atoms {
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if !links.get(a)?.contains(&b) {
                links.get_mut(a)?.push(b);
                links.get_mut(b)?.push(a);
            }
        }
    }
    for b in &mol.state.graph.bonds {
        if b.order != 1 && links.get(b.a)?.contains(&b.b) {
            return None;
        }
    }
    let mut nodes: Vec<_> = links
        .iter()
        .enumerate()
        .filter(|(_, ns)| ns.len() > 2)
        .map(|(i, _)| i)
        .collect();
    let ranks = classes(mol)?;
    nodes.sort_by_key(|&j| ranks.get(j));
    let &[left, right] = nodes.as_slice() else {
        return None;
    };
    let bound = |i: usize| mol.ids.get(i).is_some_and(|v| group.donors.contains(v));
    if !bound(left) || !bound(right) {
        return None;
    }
    let mut paths = Vec::new();
    for &first in links.get(left)? {
        let mut path = vec![left];
        let mut i = first;
        while i != right {
            let &[a, b] = links.get(i)?.as_slice() else {
                return None;
            };
            let next = if path.last() == Some(&a) { b } else { a };
            path.push(i);
            i = next;
        }
        path.push(right);
        paths.push(path);
    }
    let internal = |p: &Vec<usize>| p.iter().filter(|&&i| bound(i)).count() - 2;
    // Resolve equivalent bridge choices by the chemistry of their paths.
    paths.sort_by_key(|p| {
        (
            p.len(),
            std::cmp::Reverse(internal(p)),
            p.iter().map(|&j| ranks.get(j)).collect::<Vec<_>>(),
        )
    });
    let paths: [Vec<_>; 3] = paths.try_into().ok()?;
    let [middle, upper, lower] = &paths;
    if !(4..=5).contains(&middle.len())
        || lower.len() > 15
        || internal(lower) == 0
        || paths.iter().map(internal).sum::<usize>() + 2 != group.donors.len()
    {
        return None;
    }
    let across = internal(upper) > 0;
    // An upper donor can cross the middle bond of an odd-length bridge.
    // An even-length bridge has an atom in the middle, so face it towards
    // the metal and keep the entire upper path outside.
    if across != (middle.len() == 4) || across && (internal(middle) > 0 || internal(upper) != 1) {
        return None;
    }
    Some((paths, across))
}

fn bridged(
    doc: &Document,
    metal: &Atom,
    group: &Ligand,
    mol: &molecular::Molecule,
    axial: &[u64],
    original: Option<&Positions>,
) -> Option<(quality::Quality, Document)> {
    let ([middle, upper, lower], across) = paths_between_donors(mol, group)?;
    let left = *mol.ids.get(*middle.first()?)?;
    let right = *mol.ids.get(*middle.last()?)?;
    // Use equal bond lengths on the two outside arcs. A short bridge
    // inside the top arc needs an inset at both ends to clear the spokes.
    let width = 0.8 * (middle.len() - 1) as f32;
    let height = if across { -0.18 } else { -1.95 };
    let edge = depict::Options::default().bond_length;
    let mut seed = depict::geometry::Coordinates::new();
    for (path, sign) in [
        (&upper, -1.),
        (&lower, 1.),
        (&middle, if across { -1. } else { 1. }),
    ] {
        let (skip, inset) = if !across && path == &middle {
            (1, 0.9)
        } else {
            (0, 0.)
        };
        let arc = super::arc(path.len() - 1 - 2 * skip, 1., width - 2. * inset);
        for (&i, (y, x)) in path.iter().skip(skip).zip(arc) {
            seed.insert(
                i,
                depict::geometry::Point {
                    x: f64::from(x) * edge,
                    y: -f64::from(height + sign * y) * edge,
                },
            );
        }
    }
    let step = doc
        .drawing_style
        .bond_length_world
        .max(2.25 * doc.drawing_style.font_size());
    let mut shape = ligand_positions(mol, step, true, Some(&seed))?;
    let mut trial = doc.clone();
    let site = trial.atom_mut(metal.id)?;
    let mid = shape.get(&left)?.lerp(*shape.get(&right)?, 0.5);
    let core = mid.offset(0., -height * step);
    site.position = core;
    // The two axial labels share the lower arc when a bridge covers the top.
    // Read the axial order along the old junction axis. Both a rotation
    // and a reflection of the entire drawing preserve this projection.
    let reverse = if let (Some(old), Some(first)) = (original, axial.first()) {
        let a = old.get(&left)?;
        let b = old.get(&right)?;
        let p = old.get(first)?;
        let q = old.get(axial.get(1).unwrap_or(&metal.id))?;
        (p.x - q.x) * (b.x - a.x) + (p.y - q.y) * (b.y - a.y) < 0.
    } else {
        false
    };
    for (j, &id) in axial.iter().enumerate() {
        let angle = if axial.len() == 1 && !across {
            PI / 2.
        } else if (j == 0) != reverse {
            PI / 4.
        } else {
            3. * PI / 4.
        };
        shape.insert(
            id,
            polar(core, if across { 1.26 * step } else { 1.10 * step }, angle),
        );
    }
    if let Some(old) = original {
        rigid::preserve_order(&mut shape, group, old, site, PI / 2.)?;
    }
    shape.insert(metal.id, core);
    let bridge = if across {
        let &[_, a, b, _] = middle.as_slice() else {
            return None;
        };
        let donor = upper
            .iter()
            .filter_map(|&i| mol.ids.get(i))
            .find(|&&v| v != left && v != right && group.donors.contains(&v))?;
        Some([metal.id, *donor, *mol.ids.get(a)?, *mol.ids.get(b)?])
    } else {
        None
    };
    for a in &mut trial.atoms {
        a.position = *shape.get(&a.id)?;
    }
    let score = quality::finish(&mut trial, bridge);
    score.readable().then_some((score, trial))
}
