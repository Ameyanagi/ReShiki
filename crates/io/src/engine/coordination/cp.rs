//! Projected 2D layouts for mononuclear η⁵ Cp and Cp* complexes.
//!
//! Arranges 1- or 2-ring sandwiches, bent metallocenes, and half-sandwich piano
//! stools with terminal ligands recognized by [`crate::attachments::cp::recognize`].
//! Only atom positions change; all bonds, charges, and IDs stay intact.
use crate::document::{Document, Point};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::{PI, TAU},
};

/// Foreshortening ratio (>= 0.55 so `aromatic::ring_circles` draws a visible ellipse).
const RING_COMPRESSION: f32 = 0.60;

/// Lay out one complete single-metal η⁵ Cp / Cp* component.
pub(super) fn layout(doc: &mut Document) -> bool {
    let Some(positions) = arrange(doc) else {
        return false;
    };
    if positions.len() != doc.atoms.len() || !positions.values().all(|p| p.is_finite()) {
        return false;
    }
    for atom in &mut doc.atoms {
        if let Some(&position) = positions.get(&atom.id) {
            atom.position = position;
        }
    }
    true
}

fn arrange(doc: &Document) -> Option<super::Positions> {
    let bond = doc.drawing_style.bond_length_world;
    if !bond.is_finite() || bond <= 1. {
        return None;
    }
    let mut metals = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a));
    let metal = metals.next()?;
    let cps = crate::attachments::cp::recognize(doc);
    if metals.next().is_some()
        || !matches!(cps.len(), 1 | 2)
        || cps.iter().any(|cp| cp.metal != metal.id)
    {
        return None;
    }

    let haptic: HashSet<usize> = cps.iter().flat_map(|cp| cp.dative_bonds).collect();
    let mut adj: HashMap<u64, Vec<(u64, u8)>> = HashMap::new();
    for b in &doc.bonds {
        if (b.a == metal.id || b.b == metal.id) && b.order == 0 {
            return None;
        }
        adj.entry(b.a).or_default().push((b.b, b.order));
        adj.entry(b.b).or_default().push((b.a, b.order));
    }

    // 0 or 1 terminal single-atom substituent per Cp carbon.
    let mut claimed: HashSet<u64> = cps
        .iter()
        .flat_map(|cp| cp.ring)
        .chain([metal.id])
        .collect();
    let mut ring_subs: Vec<[Option<u64>; 5]> = Vec::with_capacity(cps.len());
    for cp in &cps {
        let mut subs = [None; 5];
        for (slot, &c) in subs.iter_mut().zip(&cp.ring) {
            let exo: Vec<u64> = adj
                .get(&c)
                .into_iter()
                .flatten()
                .filter_map(|&(id, _)| (id != metal.id && !cp.ring.contains(&id)).then_some(id))
                .collect();
            if exo.len() > 1 {
                return None;
            }
            if let Some(&sub) = exo.first() {
                if !claimed.insert(sub) || adj.get(&sub).is_none_or(|n| n.len() != 1) {
                    return None;
                }
                *slot = Some(sub);
            }
        }
        ring_subs.push(subs);
    }

    // Terminal non-Cp ligands: 1-atom (Cl, H, Me, NH3) or linear 2-atom (CO, CN-, NO).
    let mut ligands: Vec<(u64, Option<u64>, bool)> = Vec::new();
    for (idx, b) in doc.bonds.iter().enumerate() {
        if haptic.contains(&idx) {
            continue;
        }
        let donor = if b.a == metal.id {
            b.b
        } else if b.b == metal.id {
            b.a
        } else {
            continue;
        };
        if !claimed.insert(donor) {
            return None;
        }
        let rest: Vec<(u64, u8)> = adj
            .get(&donor)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&(id, _)| id != metal.id)
            .collect();
        let tail = match rest.as_slice() {
            [] => None,
            &[(o, ord)]
                if matches!(ord, 2 | 3)
                    && claimed.insert(o)
                    && adj.get(&o).is_some_and(|n| n.len() == 1) =>
            {
                Some(o)
            }
            _ => return None,
        };
        ligands.push((donor, tail, b.is_dative()));
    }
    if claimed.len() != doc.atoms.len() {
        return None;
    }

    let (cp_deg, reaches, lig_deg): (&[f32], (f32, f32), &[f32]) = match (cps.len(), ligands.len())
    {
        (2, 0) => (&[-90., 90.], (1.45, 1.62), &[]),
        (2, 1) => (&[-120., 120.], (1.62, 2.12), &[0.]),
        (2, 2) => (&[-120., 120.], (1.62, 2.12), &[-38., 38.]),
        (2, 3) => (&[-120., 120.], (1.62, 2.12), &[-50., 0., 50.]),
        (1, 0) => (&[-90.], (1.45, 1.62), &[]),
        (1, 1) => (&[-90.], (1.45, 1.62), &[90.]),
        (1, 2) => (&[-90.], (1.45, 1.62), &[45., 135.]),
        (1, 3) => (&[-90.], (1.45, 1.62), &[35., 90., 145.]),
        (1, 4) => (&[-90.], (1.45, 1.62), &[22.5, 67.5, 112.5, 157.5]),
        (1, 5) => (&[-90.], (1.45, 1.62), &[18., 54., 90., 126., 162.]),
        _ => return None,
    };

    let n = doc.atoms.len() as f32;
    let center = Point::new(
        doc.atoms.iter().map(|a| a.position.x).sum::<f32>() / n,
        doc.atoms.iter().map(|a| a.position.y).sum::<f32>() / n,
    );
    let mut placed = super::Positions::with_capacity(doc.atoms.len());
    placed.insert(metal.id, center);

    let radius = bond / (2. * (PI / 5.).sin());
    for ((cp, subs), &deg) in cps.iter().zip(&ring_subs).zip(cp_deg) {
        let angle = deg.to_radians();
        let right = if -angle.sin() >= 0. { 1usize } else { 4 };
        let (mut best, mut shift, mut rev) = (i32::MAX, 0usize, false);
        for r in [false, true] {
            for s in 0..5usize {
                let score: i32 = (0..5)
                    .filter(|&i| subs.get(i).and_then(|x| *x).is_some())
                    .map(|i| match if r { (5 + s - i) % 5 } else { (i + s) % 5 } {
                        2 | 3 => 100,
                        slot if slot == right => 1,
                        slot if slot == 5 - right => 2,
                        _ => 4,
                    })
                    .sum();
                if score < best {
                    (best, shift, rev) = (score, s, r);
                }
            }
        }
        let inner = (0..5).any(|i| {
            subs.get(i).and_then(|x| *x).is_some()
                && matches!(
                    if rev {
                        (5 + shift - i) % 5
                    } else {
                        (i + shift) % 5
                    },
                    2 | 3
                )
        });
        let ring_center = super::polar(
            center,
            if inner { reaches.1 } else { reaches.0 } * bond,
            angle,
        );
        let (n_hat, t_hat) = (
            Point::new(angle.cos(), angle.sin()),
            Point::new(-angle.sin(), angle.cos()),
        );
        for i in 0..5 {
            let slot = if rev {
                (5 + shift - i) % 5
            } else {
                (i + shift) % 5
            };
            let (sin_a, cos_a) = (slot as f32 * TAU / 5.).sin_cos();
            let dx = sin_a * t_hat.x + RING_COMPRESSION * cos_a * n_hat.x;
            let dy = sin_a * t_hat.y + RING_COMPRESSION * cos_a * n_hat.y;
            let pos = Point::new(ring_center.x + radius * dx, ring_center.y + radius * dy);
            placed.insert(*cp.ring.get(i)?, pos);
            if let Some(sub) = subs.get(i).and_then(|x| *x) {
                placed.insert(sub, super::polar(pos, bond, dy.atan2(dx)));
            }
        }
    }

    if !ligands.is_empty() {
        let angles: Vec<f32> = lig_deg.iter().map(|d| d.to_radians()).collect();
        let mut reach = if ligands.iter().any(|l| l.2) {
            (1.15 * bond + doc.drawing_style.font_size()).max(1.55 * bond)
        } else {
            1.45 * bond
        };
        if let Some(step) = angles
            .windows(2)
            .filter_map(|w| Some((w.get(1)? - w.first()?).abs()))
            .reduce(f32::min)
            .filter(|&s| s.is_finite() && s > 0.05)
        {
            reach = reach.max((1.15 * bond) / (2. * (step / 2.).sin()));
        }
        ligands.sort_unstable_by_key(|&(donor, tail, _)| (tail.is_none(), donor));
        let count = angles.len();
        for (k, (donor, tail, _)) in ligands.into_iter().enumerate() {
            let idx = if k % 2 == 0 { k / 2 } else { count - 1 - k / 2 };
            let angle = *angles.get(idx)?;
            placed.insert(donor, super::polar(center, reach, angle));
            if let Some(other) = tail {
                placed.insert(other, super::polar(center, reach + bond, angle));
            }
        }
    }
    Some(placed)
}
