//! Projected 2D layouts for η⁵ Cp and Cp* complexes.
//!
//! Arranges 1- or 2-ring sandwiches, bent metallocenes, and half-sandwich piano
//! stools. Substituents can also chelate a second metal across the two faces.
//! Only atom positions change; all bonds, charges, and IDs stay intact.
use super::{Ligand, Positions, branches, heading, moved, polar};
use crate::document::{Document, Point};
use std::{
    collections::HashSet,
    f32::consts::{PI, TAU},
};

/// Foreshortening ratio (>= 0.55 so `aromatic::ring_circles` draws a visible ellipse).
const RING_COMPRESSION: f32 = 0.60;

/// Project the five ring positions and the direction of each radial substituent.
pub(super) fn projected_ring(center: Point, angle: f32, bond: f32) -> [(Point, f32); 5] {
    let radius = bond / (2. * (PI / 5.).sin());
    let (sin, cos) = angle.sin_cos();
    std::array::from_fn(|i| {
        let (across, along) = (i as f32 * TAU / 5.).sin_cos();
        let dx = -across * sin + RING_COMPRESSION * along * cos;
        let dy = across * cos + RING_COMPRESSION * along * sin;
        (center.offset(radius * dx, radius * dy), dy.atan2(dx))
    })
}

pub(super) fn substituent_slots(
    subs: &[Vec<u64>; 5],
    preferred: usize,
    right: usize,
) -> Option<[usize; 5]> {
    // Test both directions around the pentagon at each cyclic shift.
    [1, 4]
        .into_iter()
        .flat_map(|step| (0..5).map(move |shift| [0, 1, 2, 3, 4].map(|i| (shift + step * i) % 5)))
        .min_by_key(|slots| {
            subs.iter()
                .zip(slots)
                .filter(|(branch, _)| !branch.is_empty())
                .map(|(_, &slot)| match slot {
                    2 | 3 => 100,
                    s if s == preferred => 1,
                    s if s == 5 - right => 2,
                    _ => 4,
                })
                .sum::<i32>()
        })
}

/// Lay out one complete η⁵ Cp / Cp* component.
pub(super) fn arrange(doc: &Document) -> Option<Positions> {
    let bond = doc.drawing_style.bond_length_world;
    if !bond.is_finite() || bond <= 1. {
        return None;
    }
    let cps = crate::attachments::cp::recognize(doc);
    let metal = cps.first()?.metal;
    if cps.len() > 2 || cps.iter().any(|cp| cp.metal != metal) {
        return None;
    }
    let mut others = doc
        .atoms
        .iter()
        .filter(|a| a.id != metal && crate::joining::coordination_metal(a));
    let second = others.next().map(|a| a.id);
    if others.next().is_some() {
        return None;
    }

    // Separate each face with its full covalent substituents from the other
    // ligands. No shared atoms, interlocked faces, or extra donor contacts.
    let mut faces = HashSet::new();
    for cp in &cps {
        if !cp
            .ring
            .iter()
            .chain(cp.substituents.iter().flatten())
            .all(|&id| faces.insert(id))
        {
            return None;
        }
    }
    let mut bridges = Vec::new();
    if let Some(other) = second {
        for cp in &cps {
            // Each face must carry one substituent whose root donates to
            // the second metal. This puts the two donors on the same side.
            let mut roots = cp.substituents.iter().filter_map(|s| s.first());
            let &root = roots.next()?;
            let (index, edge) = doc.bond_between(root, other)?;
            if roots.next().is_some() || !(edge.order == 1 || (edge.is_dative() && edge.a == root))
            {
                return None;
            }
            bridges.push((root, index));
        }
    }
    let mut rest = Document::default();
    let site = second.unwrap_or(metal);
    for (i, b) in doc.bonds.iter().enumerate() {
        if cps.iter().any(|cp| cp.dative_bonds.contains(&i))
            || bridges.iter().any(|&(_, index)| index == i)
        {
            continue;
        }
        if b.order == 0 || (second.is_some() && (b.a == metal || b.b == metal)) {
            return None;
        }
        match (faces.contains(&b.a), faces.contains(&b.b)) {
            (true, true) if b.is_covalent() => (),
            (false, false) => rest.bonds.push(b.clone()),
            _ => return None,
        }
    }
    rest.atoms = doc
        .atoms
        .iter()
        .filter(|a| !faces.contains(&a.id) && (a.id != metal || site == metal))
        .cloned()
        .collect();
    let mut ligands = if rest.bonds.is_empty() {
        Vec::new()
    } else {
        super::ligands(&rest, site)?
    };
    let legs = if second.is_some() { 0 } else { ligands.len() };
    let chelate = ligands.iter().any(|l| l.donors.len() == 2);
    let (cp_deg, reaches, lig_deg): (&[f32], (f32, f32), &[f32]) = match (cps.len(), legs) {
        (2, 0) => (&[-90., 90.], (1.45, 1.62), &[]),
        (2, 1) => (&[-120., 120.], (1.62, 2.12), &[0.]),
        (2, 2) => (&[-120., 120.], (1.62, 2.12), &[-38., 38.]),
        (2, 3) => (&[-120., 120.], (1.62, 2.12), &[-50., 0., 50.]),
        (1, 0) => (&[-90.], (1.45, 1.62), &[]),
        (1, 1) => (&[-90.], (1.45, 1.62), &[90.]),
        // Leave a wider sector for two donors or a bulky ligand fan.
        (1, 2) if chelate => (&[-90.], (1.45, 1.62), &[60., 160.]),
        (1, 3) if chelate || ligands.iter().any(|l| l.atoms.len() >= 10) => {
            (&[-90.], (1.45, 1.62), &[15., 90., 165.])
        }
        (1, 4) if chelate => (&[-90.], (1.45, 1.62), &[60., -15., 135., 180.]),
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
    let mut placed = Positions::with_capacity(doc.atoms.len());
    placed.insert(metal, center);
    let current: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();

    for (cp, &deg) in cps.iter().zip(cp_deg) {
        let subs = &cp.substituents;
        let angle = deg.to_radians();
        // Spread bulky groups on opposite sides, unless they converge
        // on the same metal. On a bent sandwich use the outermost vertex.
        let bulky = subs.iter().any(|branch| branch.len() > 1);
        let right = if angle < 0. || (bulky && second.is_none()) {
            1usize
        } else {
            4
        };
        let preferred = if bulky && !ligands.is_empty() && second.is_none() {
            0
        } else {
            right
        };
        let slots = substituent_slots(subs, preferred, right)?;
        let inner = subs
            .iter()
            .zip(slots)
            .any(|(branch, slot)| !branch.is_empty() && matches!(slot, 2 | 3));
        let ring_center = polar(
            center,
            if inner { reaches.1 } else { reaches.0 } * bond,
            angle,
        );
        let vertices = projected_ring(ring_center, angle, bond);
        for ((carbon, branch), slot) in cp.ring.into_iter().zip(subs).zip(slots) {
            let &(pos, direction) = vertices.get(slot)?;
            placed.insert(carbon, pos);
            let Some(&root) = branch.first() else {
                continue;
            };
            let to = polar(pos, bond, direction);
            if branch.len() == 1 {
                placed.insert(root, to);
                continue;
            }
            let ligand = Ligand {
                atoms: branch.iter().copied().collect(),
                donors: vec![root],
            };
            let from = *current.get(&root)?;
            let chelated = second.is_some();
            // A coordinated phosphine fans its arms opposite the
            // Cp–P and P–metal bonds. A free one has a wider fan.
            let (axis, gap) = if chelated {
                (
                    (direction + angle.signum() * 3. * PI / 4.) / 2.,
                    40_f32.to_radians(),
                )
            } else {
                (direction, PI / 3.)
            };
            if matches!(doc.atom(root)?.element.as_str(), "P" | "As")
                && let Some(fan) = branches::spread(
                    &branches::neighbors(doc, &ligand),
                    &current,
                    root,
                    to,
                    bond,
                    &[axis - gap, axis + gap],
                    None,
                )
            {
                placed.extend(fan);
                continue;
            }
            let original = if chelated {
                branch_axis(doc, root, &ligand.atoms)?
            } else {
                heading(*current.get(&carbon)?, from)
            };
            placed.extend(moved(&current, &ligand.atoms, from, axis - original, to)?);
        }
    }

    if second.is_some() || !ligands.is_empty() {
        let (origin, angles) = if let Some(other) = second {
            // The donors occupy adjacent sites on the left of a square.
            // Derive its size from their separation instead of stretching
            // either Cp–donor bond or distorting the ligand.
            let [(a, _), (b, _)] = *bridges.as_slice() else {
                return None;
            };
            let (top, bottom) = (*placed.get(&a)?, *placed.get(&b)?);
            let point = top.lerp(bottom, 0.5).offset(top.distance(bottom) / 2., 0.);
            placed.insert(other, point);
            // Fill the open side with the actual remaining donors. A
            // bidentate ligand straddles the axis as a single unit.
            let angles = match ligands.as_slice() {
                [pair] if pair.donors.len() == 2 => vec![0.],
                [_, _] if !chelate => vec![-PI / 4., PI / 4.],
                [_, _, _] if !chelate => vec![-PI / 4., 0., PI / 4.],
                _ => return None,
            };
            (point, angles)
        } else {
            (center, lig_deg.iter().map(|d| d.to_radians()).collect())
        };
        let mut reach = if rest.bonds.iter().any(|b| b.is_dative()) {
            (1.15 * bond + doc.drawing_style.font_size()).max(1.55 * bond)
        } else {
            1.45 * bond
        };
        if let Some(step) = angles
            .windows(2)
            .filter_map(|w| Some((w.get(1)? - w.first()?).abs()))
            .reduce(f32::min)
        {
            reach = reach.max((1.15 * bond) / (2. * (step / 2.).sin()));
        }
        ligands.sort_by_key(|l| {
            (
                std::cmp::Reverse((l.donors.len(), l.atoms.len())),
                l.donors.first().copied(),
            )
        });
        let count = angles.len();
        // On a stool with an odd number of legs, the last site is the
        // middle one. Reserve it for the largest ligand.
        if count >= 3 && count % 2 == 1 && ligands.first().is_some_and(|l| l.atoms.len() > 2) {
            ligands.rotate_left(1);
        }
        for (k, ligand) in ligands.into_iter().enumerate() {
            let idx = if k % 2 == 0 { k / 2 } else { count - 1 - k / 2 };
            let angle = *angles.get(idx)?;
            match *ligand.donors.as_slice() {
                [donor] => {
                    // A collapsed provisional metal may point into an
                    // aromatic ring. Align from the ligand's own bonds
                    // before translating the site to the projected metal.
                    let from = *current.get(&donor)?;
                    let pivot = branch_axis(doc, donor, &ligand.atoms)
                        .map_or(origin, |axis| polar(from, -bond, axis));
                    let arm = super::monodentate(doc, &ligand, &current, pivot, angle, reach)?;
                    placed.extend(arm.into_iter().map(|(id, point)| {
                        (id, point.offset(origin.x - pivot.x, origin.y - pivot.y))
                    }));
                }
                [a, b] => {
                    let mut acceptor = doc.atom(site)?.clone();
                    acceptor.position = origin;
                    placed.extend(super::chelate(
                        doc,
                        &acceptor,
                        &ligand,
                        [a, b],
                        angle,
                        PI / 4.,
                        1.5 * reach,
                    )?);
                }
                _ => return None,
            }
        }
    }
    Some(placed)
}

/// Point a terminal ligand away from its metal using the bisector of
/// the donor's internal bonds. This also keeps a pyridyl N on the axis.
pub(super) fn branch_axis(doc: &Document, root: u64, atoms: &HashSet<u64>) -> Option<f32> {
    let origin = doc.atom(root)?.position;
    let mut v = Point::default();
    for b in &doc.bonds {
        let other = if b.a == root {
            b.b
        } else if b.b == root {
            b.a
        } else {
            continue;
        };
        if atoms.contains(&other) {
            let p = doc.atom(other)?.position;
            v = v.offset(p.x - origin.x, p.y - origin.y);
        }
    }
    (v.distance(Point::default()) > 0.1 * doc.drawing_style.bond_length_world)
        .then(|| v.y.atan2(v.x))
}
