//! Project both ends of a bridge together. Assigning independent donor sites
//! at the two metals can fold whole bridges onto each other.
use super::{Atom, Document, Neighbors, Positions};
use std::f32::consts::PI;

pub(super) fn arrange(
    doc: &Document,
    [a, b]: [&Atom; 2],
    [left, right]: [&[u64]; 2],
    adj: &Neighbors,
) -> Option<Positions> {
    let bond = doc.drawing_style.bond_length_world;
    let center = a.position.lerp(b.position, 0.5);
    let at = |x, y| center.offset(x * bond, y * bond);
    let mut points = Positions::new();
    let shared: Vec<_> = left
        .iter()
        .copied()
        .filter(|id| right.contains(id))
        .collect();
    match (left.len(), right.len(), shared.as_slice()) {
        (4..=5, 4..=5, []) => {
            // The axle may be bonded or held together by the bridges
            // alone. One extra monatomic ligand can sit at either end.
            let (left, top): (Vec<_>, Vec<_>) =
                left.iter().copied().partition(|o| adj.contains_key(o));
            let (right, bottom): (Vec<_>, Vec<_>) =
                right.iter().copied().partition(|o| adj.contains_key(o));
            if left.len() != 4 || right.len() != 4 {
                return None;
            }
            // Put bulkier substituents on the outside of the paddlewheel.
            // Give the outer Rh–O contacts the extra reach so the C–O
            // bonds of all four carboxylates keep their usual proportions.
            let mut bridges = Vec::new();
            for &o in &left {
                let &[(c, order)] = adj.get(&o)?.as_slice() else {
                    return None;
                };
                let branch = adj.get(&c)?;
                if !matches!(branch.len(), 2 | 3)
                    || doc.atom(o)?.element != "O"
                    || doc.atom(c)?.element != "C"
                {
                    return None;
                }
                let &(other, second) = branch.iter().find(|(id, _)| right.contains(id))?;
                if doc.atom(other)?.element != "O"
                    || !matches!((order, second), (1, 2) | (2, 1))
                    || adj.get(&other)?.len() != 1
                {
                    return None;
                }
                let tail = branch.iter().find(|(id, _)| *id != o && *id != other);
                let size = match tail {
                    None => 0,
                    Some(&(id, 1)) if !left.contains(&id) && !right.contains(&id) => {
                        adj.get(&id)?.len()
                    }
                    _ => return None,
                };
                bridges.push((size, o, other, c, tail));
            }
            bridges.sort_by_key(|&(size, ..)| size);
            let bulky = bridges.get(1)?.0 > 1;
            let height = if bulky { 1.96 } else { 1.66 };
            points.insert(a.id, at(0., -height));
            points.insert(b.id, at(0., height));
            for id in top {
                points.insert(id, at(0., -height - 2.));
            }
            for id in bottom {
                points.insert(id, at(0., height + 2.));
            }
            for (i, (_, o, other, c, tail)) in bridges.into_iter().enumerate() {
                let side = if i % 2 == 0 { -1. } else { 1. };
                let (x, spread, apex) = if i < 2 {
                    (1.65, 0.82, 2.18)
                } else if bulky {
                    (5.05, 1.28, 5.75)
                } else {
                    (3.84, 1.04, 4.46)
                };
                if points.insert(o, at(side * x, -spread)).is_some()
                    || points.insert(other, at(side * x, spread)).is_some()
                    || points.insert(c, at(side * apex, 0.)).is_some()
                {
                    return None;
                }
                let Some(&(tail, _)) = tail else { continue };
                let root = apex + 1.;
                points.insert(tail, at(side * root, 0.));
                // A single layer of terminal atoms (e.g. CF₃) can be
                // fanned out inside a wider outer bridge.
                let leaves = adj.get(&tail)?;
                let angles: &[f32] = match leaves.len() {
                    1 => continue,
                    2 => &[60.],
                    3 => &[-60., 60.],
                    4 => &[-90., 0., 90.],
                    _ => return None,
                };
                for (&(id, order), angle) in leaves.iter().filter(|(id, _)| *id != c).zip(angles) {
                    if order != 1
                        || adj.get(&id)?.len() != 1
                        || left.contains(&id)
                        || right.contains(&id)
                    {
                        return None;
                    }
                    let (sin, cos) = angle.to_radians().sin_cos();
                    points.insert(id, at(side * (root + cos), sin));
                }
            }
        }
        (5, 5, &[top, bottom]) | (6, 6, &[top, bottom])
            if doc.bond_between(a.id, b.id).is_none() =>
        {
            // Shared monatomic donors form a diamond between the metals.
            if adj.contains_key(&top) || adj.contains_key(&bottom) {
                return None;
            }
            points.insert(top, at(0., -1.42));
            points.insert(bottom, at(0., 1.42));
            let contacts = crate::scene::pi_contacts(doc);
            for (metal, donors, side) in [(a, left, -1.), (b, right, 1.)] {
                let origin = at(side * 1.5, 0.);
                points.insert(metal.id, origin);
                if donors.len() == 6 {
                    let donated: Vec<_> = contacts
                        .iter()
                        .filter(|p| p.metal == metal.id && p.donors.len() == 2)
                        .flat_map(|p| p.donors.iter().copied())
                        .collect();
                    let angle = if side > 0. { 0. } else { PI };
                    points.extend(super::diene(doc, adj, &donated, origin, angle)?);
                    continue;
                }
                let chain: Vec<_> = donors
                    .iter()
                    .copied()
                    .filter(|&id| id != top && id != bottom)
                    .collect();
                points.extend(super::open_chain(doc, adj, &chain, |out, across| {
                    at(side * (1.5 + out), across)
                })?);
            }
        }
        _ => return None,
    }
    Some(points)
}
