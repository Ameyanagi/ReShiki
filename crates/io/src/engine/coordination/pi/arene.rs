//! Project a complete conjugated ring and carry each pendant fragment
//! rigidly with its attachment point.
use super::{Neighbors, Positions, heading, moved, polar};
use crate::document::Point;
use std::{collections::HashSet, f32::consts::TAU};

pub(super) fn project(
    donors: &[u64],
    adj: &Neighbors,
    current: &Positions,
    center: Point,
    side: f32,
    bond: f32,
) -> Option<Positions> {
    let mut ring = Vec::new();
    let mut branches = Vec::new();
    let mut carbon = *donors.first()?;
    // Ring connectivity has been checked by the π-contact recognizer.
    let n = donors.len();
    for i in 0..n {
        let neighbors = adj.get(&carbon)?;
        let mut outside = neighbors.iter().filter(|(id, _)| !donors.contains(id));
        if let Some(&(root, order)) = outside.next() {
            if order != 1 || outside.next().is_some() {
                return None;
            }
            let mut atoms = HashSet::new();
            let mut pending = vec![root];
            while let Some(a) = pending.pop() {
                if !atoms.insert(a) {
                    continue;
                }
                // A second attachment would make a fused or bridged ring.
                if donors.contains(&a) {
                    return None;
                }
                for &(b, _) in adj.get(&a)? {
                    if a != root || b != carbon {
                        pending.push(b);
                    }
                }
            }
            branches.push((i, root, atoms));
        }
        let &(next, _) = neighbors
            .iter()
            .find(|(id, _)| donors.contains(id) && Some(id) != ring.last())?;
        ring.push(carbon);
        carbon = next;
    }
    // Keep the edge nearest the metal free of substituents, especially bulky ones.
    let step = TAU / n as f32;
    let radius = 0.5 / (step / 2.).sin();
    // Present an edge to the metal so that the centroid contact does
    // not run through a carbon. Preserve the uncompressed ring edge.
    let dir =
        |i: usize| ((i % n) as f32 * step - (std::f32::consts::FRAC_PI_2 - step / 2.)).sin_cos();
    let shift = (0..n).min_by_key(|shift| {
        branches
            .iter()
            .map(|(i, _, atoms)| {
                let (s, _) = dir(i + shift);
                let cost = if s > 0.25 {
                    0
                } else if s < -0.25 {
                    8
                } else {
                    1
                };
                cost * atoms.len()
            })
            .sum::<usize>()
    })?;
    let mut points = Positions::new();
    let place = |i: usize| {
        let (s, c) = dir(i + shift);
        let p = center.offset(
            radius * c * bond,
            side * (1.11 + 0.68 * radius * (1. + s)) * bond,
        );
        (p, (side * 0.68 * s).atan2(c))
    };
    for (i, &id) in ring.iter().enumerate() {
        points.insert(id, place(i).0);
    }
    for (i, root, atoms) in branches {
        let (p, angle) = place(i);
        let from = *current.get(&root)?;
        let direction = heading(*current.get(ring.get(i)?)?, from);
        points.extend(moved(
            current,
            &atoms,
            from,
            angle - direction,
            polar(p, bond, angle),
        )?);
    }
    Some(points)
}
