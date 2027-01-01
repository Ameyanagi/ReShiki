//! Three-donor ligands with two equivalent arms. Find the middle donor
//! from the two covalent paths to the other donors, never the SMILES order.
use super::{Ligand, Positions, branches};
use crate::document::{Document, Point};
use std::collections::HashMap;

type Links = HashMap<u64, Vec<u64>>;

/// Walk a single six-membered ring, given two successive vertices.
fn hexagon(links: &Links, a: u64, b: u64) -> Option<[u64; 6]> {
    let mut path = vec![a, b];
    let (mut previous, mut current) = (a, b);
    while path.len() < 6 {
        let mut next = links.get(&current)?.iter().copied().filter(|&id| {
            id != previous && !path.contains(&id) && links.get(&id).is_some_and(|ns| ns.len() == 2)
        });
        let id = if path.len() == 5 {
            *links
                .get(&current)?
                .iter()
                .find(|&&id| id != previous && links.get(&id).is_some_and(|n| n.contains(&a)))?
        } else {
            next.next()?
        };
        path.push(id);
        (previous, current) = (current, id);
    }
    path.try_into().ok()
}

pub(super) fn place(
    doc: &Document,
    ligand: &Ligand,
    current: &Positions,
    center: Point,
    angle: f32,
) -> Option<Positions> {
    let links = branches::neighbors(doc, ligand);
    let length = doc.drawing_style.bond_length_world;
    let (sin, cos) = angle.sin_cos();
    let at = |side: f32, out: f32| {
        center.offset(
            (out * cos - side * sin) * length,
            (out * sin + side * cos) * length,
        )
    };
    let (middle, arms) = ligand.donors.iter().find_map(|&n| {
        if !matches!(doc.atom(n)?.element.as_str(), "N" | "C") || links.get(&n)?.len() != 2 {
            return None;
        }
        let arms = links
            .get(&n)?
            .iter()
            .map(|&a| {
                if doc.atom(a)?.element != "C" {
                    return None;
                }
                links.get(&a)?.iter().filter(|&&id| id != n).find_map(|&b| {
                    if !matches!(doc.atom(b)?.element.as_str(), "C" | "N") {
                        return None;
                    }
                    let &end = links
                        .get(&b)?
                        .iter()
                        .find(|&&id| id != n && ligand.donors.contains(&id))?;
                    Some([a, b, end])
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let [first @ [_, _, l], second @ [_, _, r]] = arms.as_slice() else {
            return None;
        };
        (l != r).then_some((n, [*first, *second]))
    })?;
    let mut shape = Positions::new();
    let [[left, _, _], [right, _, _]] = arms;
    let terpyridine = arms
        .iter()
        .all(|&[_, _, id]| doc.atom(id).is_some_and(|a| a.element == "N"));
    let ring = links.get(&right)?.len() == 3;
    if doc.atom(middle)?.element == "C" && (!ring || terpyridine) {
        return None;
    }
    let h = 3_f32.sqrt() / 2.;
    let reach = if terpyridine { 2.14 } else { 1.8 };
    let unsaturated = |id| {
        doc.bonds
            .iter()
            .any(|b| matches!(b.order, 2 | 4) && (b.a == id || b.b == id))
    };
    if ring {
        // Terpyridines, pyridyl PNP and aryl PCP pincers share a rigid ring.
        let central = hexagon(&links, middle, right)?;
        if central.last() != Some(&left) || !central.into_iter().all(unsaturated) {
            return None;
        }
        for (id, (x, y)) in
            central
                .into_iter()
                .zip([(0., 0.), (h, 0.5), (h, 1.5), (0., 2.), (-h, 1.5), (-h, 0.5)])
        {
            shape.insert(id, at(x, reach + y));
        }
    } else {
        shape.insert(middle, at(0., 1.72));
    }
    if terpyridine {
        // The two inter-ring bonds point along the carbon bisectors.
        if !ring || ligand.atoms.len() != 18 || !ligand.atoms.iter().copied().all(unsaturated) {
            return None;
        }
        for ([_, b, n], sign) in arms.into_iter().zip([-1., 1.]) {
            let ring = hexagon(&links, n, b)?;
            for (id, (x, y)) in ring.into_iter().zip([
                (2., -1.),
                (2., 0.),
                (3., 0.5),
                (4., 0.),
                (4., -1.),
                (3., -1.5),
            ]) {
                shape.insert(id, at(sign * x * h, reach + y));
            }
        }
    } else {
        // Keep the two phosphines and their substituents outside the
        // central ring and clear of the remaining metal contacts.
        let (fan, scale) = if ring {
            ([52_f32, 146.], 1.2)
        } else {
            ([62., 141.], 1.)
        };
        for ([a, b, p], sign) in arms.into_iter().zip([-1., 1.]) {
            if doc.atom(p)?.element != "P"
                || links.get(&b)?.len() != 2
                || doc.bond_between(a, b)?.1.order != 1
                || doc.bond_between(b, p)?.1.order != 1
            {
                return None;
            }
            let donor = if ring {
                shape.insert(b, at(sign * 1.96, 1.68));
                at(sign * 2.55, 0.7)
            } else {
                if links.get(&a)?.len() != 2 || doc.bond_between(middle, a)?.1.order != 1 {
                    return None;
                }
                shape.insert(a, at(sign * 1.09, 2.04));
                shape.insert(b, at(sign * 2., 1.36));
                at(sign * 2.05, 0.18)
            };
            let angles = fan.map(|degrees| angle + sign * degrees.to_radians());
            shape.extend(branches::spread(
                &links,
                current,
                p,
                donor,
                scale * length,
                &angles,
                Some(b),
            )?);
        }
    }
    (shape.len() == ligand.atoms.len()).then_some(shape)
}
