//! Draw a fused or multiply bound ligand without its metal and orient the
//! intact skeleton around its actual donors. A tether between two faces
//! stays part of one ligand. No donor bonds are added to the saved graph.
use super::{Ligand, Positions, branches::Fan, molecular, moved, polar, tripod};
use crate::document::{Atom, Document, Point};
use std::f32::consts::{PI, TAU};

pub(super) fn place(
    doc: &Document,
    original: Option<&Positions>,
    spread_arms: bool,
) -> Option<Positions> {
    let mut metals = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a));
    let metal = metals.next()?;
    if metals.next().is_some() || doc.bonds.iter().any(|b| b.order == 0) {
        return None;
    }
    let mut ligands = super::ligands(doc, metal.id)?;
    if spread_arms && ligands.len() < 2 {
        return None;
    }
    if let [ligand] = ligands.as_slice()
        && ligand.donors.len() == 7
    {
        let mut points = tripod::place(doc, metal, ligand, -PI / 2., original)?;
        points.insert(metal.id, metal.position);
        return Some(points);
    }
    if !(1..=8).contains(&ligands.len()) || !ligands.iter().any(|l| l.donors.len() >= 2) {
        return None;
    }
    if let [ligand] = ligands.as_slice() {
        if !surrounds_metal(doc, metal, ligand) {
            return None;
        }
        let mut points = orient(doc, metal, ligand, &[], -PI / 2., PI, None)?;
        points.insert(metal.id, metal.position);
        return Some(points);
    }
    let mut faces: Vec<Vec<_>> = crate::scene::grouped_cp_rings(doc)
        .map(|f| f.ring.to_vec())
        .collect();
    faces.extend(crate::scene::pi_contacts(doc).into_iter().map(|f| f.donors));
    // Give large rigid systems a wider sector. Put the largest above the
    // metal and keep the remaining ligands in their cyclic order.
    let current: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let reference = original.unwrap_or(&current);
    super::order_ligands(&mut ligands, reference, *reference.get(&metal.id)?, 0.);
    let width = |l: &Ligand| (l.atoms.len() as f32).sqrt().clamp(2., 6.);
    let largest = ligands
        .iter()
        .enumerate()
        .max_by_key(|(_, l)| l.atoms.len())?
        .0;
    ligands.rotate_left(largest);
    let unit = TAU / ligands.iter().map(width).sum::<f32>();
    let mut start = -PI / 2. - unit * width(ligands.first()?) / 2.;
    let mut points = Positions::from([(metal.id, metal.position)]);
    // A retry opens pendant groups or tries the intact ligand in place of a tripod.
    let mut arms = Vec::new();
    if spread_arms {
        arms.extend(ligands.iter().map(|l| Fan::find(doc, l)));
        if arms.iter().all(Vec::is_empty) && !ligands.iter().any(|l| l.donors.len() == 4) {
            return None;
        }
    }
    for (index, ligand) in ligands.iter().enumerate() {
        let half = unit * width(ligand) / 2.;
        let angle = start + half;
        start += 2. * half;
        let part = if ligand.donors.len() == 1 {
            let reach = if ligand.atoms.len() > 5 { 2.6 } else { 2. };
            super::monodentate(
                doc,
                ligand,
                &current,
                metal.position,
                angle,
                reach * doc.drawing_style.bond_length_world,
            )?
        } else if let Some(tripod) = tripod::place(doc, metal, ligand, angle, original) {
            tripod
        } else {
            let fans = arms.get(index).map(Vec::as_slice);
            let mut shape = orient(doc, metal, ligand, &faces, angle, half, fans)?;
            if let Some(old) = original
                && !faces.iter().flatten().any(|id| ligand.atoms.contains(id))
            {
                preserve_order(&mut shape, ligand, old, metal, angle)?;
            }
            shape
        };
        points.extend(part);
    }
    Some(points)
}

// A free ligand can be mirrored during redrawing. Preserve the
// order at the metal on cleanup. Count all independent donor
// pairs, so an axial pair contributes no spurious handedness.
pub(super) fn preserve_order(
    shape: &mut Positions,
    ligand: &Ligand,
    old: &Positions,
    metal: &Atom,
    angle: f32,
) -> Option<()> {
    let mut agreement = 0.;
    let center = *old.get(&metal.id)?;
    for (i, a) in ligand.donors.iter().enumerate() {
        for b in ligand.donors.iter().skip(i + 1) {
            let sense = |c: Point, p: Point, q: Point| {
                (p.x - c.x) * (q.y - c.y) - (p.y - c.y) * (q.x - c.x)
            };
            agreement += sense(center, *old.get(a)?, *old.get(b)?)
                * sense(metal.position, *shape.get(a)?, *shape.get(b)?);
        }
    }
    if agreement < 0. {
        let (y, x) = angle.sin_cos();
        for p in shape.values_mut() {
            let d = (p.x - metal.position.x) * y - (p.y - metal.position.y) * x;
            *p = p.offset(-2. * d * y, 2. * d * x);
        }
    }

    Some(())
}

// Leave small open chelates, grouped faces and metal–carbon frameworks
// to their own projections.
fn surrounds_metal(doc: &Document, metal: &Atom, ligand: &Ligand) -> bool {
    (ligand.donors.len() >= 5 || crowded_ring(doc, ligand))
        && doc
            .bonds
            .iter()
            .all(|b| (b.a != metal.id && b.b != metal.id) || b.is_dative())
        && crate::scene::grouped_cp_rings(doc).next().is_none()
        && crate::scene::pi_contacts(doc).is_empty()
}

// A single cycle with separate contacts at each corner and independent
// pendant branches. A grouped face needs no extra room for spokes.
fn crowded_ring(doc: &Document, ligand: &Ligand) -> bool {
    let donors = &ligand.donors;
    (3..=5).contains(&donors.len())
        && donors
            .iter()
            .any(|&id| doc.atom(id).is_some_and(|a| a.element != "C"))
        && doc
            .bonds
            .iter()
            .filter(|b| ligand.atoms.contains(&b.a) && ligand.atoms.contains(&b.b))
            .count()
            == ligand.atoms.len()
        && donors.iter().all(|id| {
            doc.bonds
                .iter()
                .filter(|b| {
                    (b.a == *id && donors.contains(&b.b)) || (b.b == *id && donors.contains(&b.a))
                })
                .count()
                == 2
        })
        && !crate::scene::pi_contacts(doc)
            .iter()
            .any(|face| face.cyclic && face.donors.iter().all(|id| donors.contains(id)))
}

fn ring_scale(doc: &Document, ligand: &Ligand) -> f32 {
    if ligand.atoms.len() + 1 == doc.atoms.len() {
        // An isolated ring surrounds the metal. Its edge is the chord
        // of a circle of radius 1.8 bond lengths.
        2. * 1.8 * (PI / ligand.donors.len() as f32).sin()
    } else {
        // Beside other ligands, open up the rear edge behind the labels.
        1.6
    }
}

// Recover the underlying drawing scale for cleanup, including when the
// ring itself supplies the only covalent bonds in the complex.
pub(crate) fn expanded_ring_bond(doc: &Document) -> Option<f32> {
    if doc.atoms.len() > super::super::coordgen::MAX_ATOMS {
        return None;
    }
    let mut metals = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a));
    let metal = metals.next()?;
    if metals.next().is_some() || metal.stereo.is_some() {
        return None;
    }
    let ligands = super::ligands(doc, metal.id)?;
    if ligands.len() > 8 || doc.bonds.iter().any(|b| b.order == 0) {
        return None;
    }
    let ring = ligands.iter().find(|l| crowded_ring(doc, l))?;
    if ligands.len() == 1 && !surrounds_metal(doc, metal, ring) {
        return None;
    }
    let scale = ring_scale(doc, ring);
    doc.bonds
        .iter()
        .filter(|b| ring.donors.contains(&b.a) && ring.donors.contains(&b.b))
        .filter_map(|b| Some(doc.atom(b.a)?.position.distance(doc.atom(b.b)?.position) / scale))
        .min_by(f32::total_cmp)
}

pub(super) fn fragment(doc: &Document, atoms: &std::collections::HashSet<u64>) -> Document {
    Document {
        atoms: doc
            .atoms
            .iter()
            .filter(|a| atoms.contains(&a.id))
            .cloned()
            .collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|b| atoms.contains(&b.a) && atoms.contains(&b.b))
            .cloned()
            .collect(),
        ..Document::default()
    }
}

fn orient(
    doc: &Document,
    metal: &Atom,
    ligand: &Ligand,
    faces: &[Vec<u64>],
    angle: f32,
    half: f32,
    fans: Option<&[Fan]>,
) -> Option<Positions> {
    let mut part = fragment(doc, &ligand.atoms);
    // A cleanup scale can exceed the saved preset's dimensions. Prepare
    // the chemical graph first, then use the working scale for geometry.
    let mol = molecular::prepare(&part).ok()?;
    let length = doc.drawing_style.bond_length_world;
    let mut shape = super::ligand_positions(&mol, length, false, None)?;
    part.drawing_style.bond_length_world = length;
    let cage = ligand.atoms.len() + 1 == doc.atoms.len();
    if !cage
        && faces.is_empty()
        && fans.is_none()
        && let Some(arms) = super::branches::Tripod::find(doc, ligand)
        && let Some(tripod) = arms.project(doc, metal, ligand, angle, half, &shape)
    {
        return Some(tripod);
    }
    let fans = fans.unwrap_or_default();
    if crowded_ring(doc, ligand) {
        // Expand only the ring. Translate each attached branch intact.
        let scale = ring_scale(doc, ligand);
        let links = super::branches::neighbors(doc, ligand);
        let mut seen: std::collections::HashSet<_> = ligand.donors.iter().copied().collect();
        let mut center = Point::default();
        for &donor in &ligand.donors {
            let root = *shape.get(&donor)?;
            let weight = scale / ligand.donors.len() as f32;
            center = center.offset(weight * root.x, weight * root.y);
            let mut arm = vec![donor];
            while let Some(id) = arm.pop() {
                let p = shape.get_mut(&id)?;
                *p = p.offset((scale - 1.) * root.x, (scale - 1.) * root.y);
                arm.extend(links.get(&id)?.iter().copied().filter(|&n| seen.insert(n)));
            }
        }
        if cage {
            return moved(&shape, &ligand.atoms, center, 0., metal.position);
        }
    } else if cage || (faces.is_empty() && ligand.donors.len() >= 3) {
        fold(&part, ligand, &mut shape, cage)?;
    }
    let mut sites = Vec::new();
    for donor in &ligand.donors {
        let members = faces
            .iter()
            .find(|face| face.contains(donor))
            .map_or(std::slice::from_ref(donor), Vec::as_slice);
        if members.len() > 1 && members.first()? != donor {
            continue;
        }
        let mut p = Point::default();
        for id in members {
            let q = shape.get(id)?;
            p = p.offset(q.x / members.len() as f32, q.y / members.len() as f32);
        }
        sites.push((p, members));
    }
    let n = sites.len() as f32;
    let middle = sites
        .iter()
        .fold(Point::default(), |p, (q, _)| p.offset(q.x / n, q.y / n));
    let (s, c) = half.min(PI / 2.).sin_cos();
    let mut best = None;
    let mut score = f32::INFINITY;
    // Compare candidate metal positions in the local coordinates of the
    // ligand. Only the final choice needs a rotation of the skeleton.
    let reaches: &[f32] = if cage {
        &[0., 0.4, 0.85, 1.4, 1.95, 2.6]
    } else {
        &[1.95, 2.6, 3.3, 4.1]
    };
    for &reach in reaches {
        for i in 0..24 {
            let direction = i as f32 * PI / 12.;
            let origin = polar(middle, -reach * length, direction);
            let mut candidate = std::borrow::Cow::Borrowed(&shape);
            for fan in fans {
                fan.spread(&shape, candidate.to_mut(), origin, length)?;
            }
            let shape = &candidate;
            let (sin, cos) = direction.sin_cos();
            let mut penalty = 0.;
            for atom in &part.atoms {
                let p = *shape.get(&atom.id)?;
                let (x, y) = ((p.x - origin.x) / length, (p.y - origin.y) / length);
                if !cage {
                    let out = x * cos + y * sin;
                    let side = (y * cos - x * sin).abs();
                    penalty += (0.45 + side * c - out * s).max(0.).powi(2);
                }
                penalty += 100. * (1.35 - x.hypot(y)).max(0.).powi(2);
            }
            for &(end, members) in &sites {
                let distance = origin.distance(end) / length;
                penalty += (distance - 1.95).powi(2) + 60. * (1.65 - distance).max(0.).powi(2);
                for atom in &part.atoms {
                    if members.contains(&atom.id) {
                        continue;
                    }
                    let p = *shape.get(&atom.id)?;
                    let gap = crate::graphics::segment_distance(p, origin, end) / length;
                    let limit = if atom.element == "C" { 0.45 } else { 0.72 };
                    penalty += 80. * (limit - gap).max(0.).powi(2);
                }
                for b in &part.bonds {
                    if members.contains(&b.a) || members.contains(&b.b) {
                        continue;
                    }
                    let (a, b) = (*shape.get(&b.a)?, *shape.get(&b.b)?);
                    if super::in_order(origin, a, end) != super::in_order(origin, b, end)
                        && super::in_order(a, origin, b) != super::in_order(a, end, b)
                    {
                        penalty += 32.;
                    }
                }
            }
            if penalty < score && !fans.is_empty() {
                // Unlike a rigid pose, a moved arm can cross its own
                // backbone. Score those contacts before accepting the pose.
                penalty += 32. * super::faults(&part, shape) as f32;
            }
            if penalty < score {
                best = Some((origin, direction, candidate));
                score = penalty;
            }
        }
    }
    let (from, turn, shape) = best?;
    let rigid = moved(&shape, &ligand.atoms, from, angle - turn, metal.position)?;
    if cage || sites.len() < 2 || sites.len() != ligand.donors.len() {
        return Some(rigid);
    }
    part.drawing_style = doc.drawing_style.clone();
    for atom in &mut part.atoms {
        atom.position = *rigid.get(&atom.id)?;
    }
    part.atoms.push(metal.clone());
    part.bonds.extend(
        doc.bonds
            .iter()
            .filter(|b| {
                (b.a == metal.id && ligand.atoms.contains(&b.b))
                    || (b.b == metal.id && ligand.atoms.contains(&b.a))
            })
            .cloned(),
    );
    let Some(open) = super::relax::place(&part, &part, Some(angle)) else {
        return Some(rigid);
    };
    let mut before = rigid.clone();
    before.insert(metal.id, metal.position);
    if super::faults(&part, &open) >= super::faults(&part, &before) {
        return Some(rigid);
    }
    let mut open = open;
    open.remove(&metal.id);
    Some(open)
}

// Bring donors closer by turning whole fragments about single bonds.
// Cages hinge between pairs of donors. In an open ligand a terminal
// donor can face outwards behind a branch. Reflect that branch while
// leaving unbranched zigzags extended so their terminal rays stay apart.
fn fold(part: &Document, ligand: &Ligand, shape: &mut Positions, cage: bool) -> Option<()> {
    let links = super::branches::neighbors(part, ligand);
    let mut hinges = Vec::new();
    for b in part.bonds.iter().filter(|b| b.order == 1) {
        let mut side = std::collections::HashSet::new();
        let mut stack = vec![b.b];
        while let Some(id) = stack.pop() {
            if id == b.a {
                side.clear();
                break;
            }
            if side.insert(id) {
                stack.extend(links.get(&id)?.iter().filter(|&&n| id != b.b || n != b.a));
            }
        }
        let count = ligand.donors.iter().filter(|n| side.contains(n)).count();
        let balance = count.min(ligand.donors.len() - count);
        let terminal = !cage && balance == 1 && ligand.donors.iter().any(|&id| {
            id != b.a
                && id != b.b
                && side.contains(&id) == (count == 1)
                && matches!(links.get(&id).map(Vec::as_slice), Some(&[n])
                    if (n == b.a || n == b.b) && links.get(&n).is_some_and(|group| group.len() >= 3))
        });
        if (cage && balance >= 2) || terminal {
            hinges.push((balance, b, side));
        }
    }
    if hinges.is_empty() {
        return (!cage).then_some(());
    }
    hinges.sort_by_key(|(balance, _, _)| std::cmp::Reverse(*balance));
    let spread = |points: &Positions| {
        let donors = ligand.donors.iter().filter_map(|id| points.get(id));
        let n = ligand.donors.len() as f32;
        let center = donors
            .clone()
            .fold(Point::default(), |p, q| p.offset(q.x / n, q.y / n));
        donors.map(|p| p.distance(center).powi(2)).sum::<f32>()
    };
    let mut best = spread(shape);
    for (_, b, side) in hinges.iter().take(8) {
        let pivot = *shape.get(&b.a)?;
        let root = *shape.get(&b.b)?;
        let axis = super::heading(pivot, root).to_degrees();
        // Preserve the angles at donors and linear sites. At an internal C–C
        // hinge share the bend equally between its two ends.
        let fixed = !cage
            || [b.a, b.b].into_iter().any(|id| {
                ligand.donors.contains(&id)
                    || part
                        .bonds
                        .iter()
                        .any(|e| e.order == 3 && (e.a == id || e.b == id))
            });
        let limit = if cage {
            0
        } else {
            super::turns::cost(part, shape)
        };
        let mut choice = None;
        for (flip, turn) in [
            (true, 0.),
            (false, 7.5),
            (false, -7.5),
            (true, 7.5),
            (true, -7.5),
        ] {
            if fixed && turn != 0. {
                continue;
            }
            let mut trial = shape.clone();
            for (id, p) in &mut trial {
                if !side.contains(id) {
                    *p = p.turned(pivot, -turn);
                    continue;
                }
                let mut local = p.turned(pivot, -axis);
                if flip {
                    local.y = 2. * pivot.y - local.y;
                }
                *p = local.turned(pivot, axis).turned(root, turn);
            }
            let rank = spread(&trial);
            if rank < best && super::turns::cost(part, &trial) <= limit {
                best = rank;
                choice = Some(trial);
            }
        }
        if let Some(candidate) = choice {
            *shape = candidate;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::{Positions, place};
    use crate::engine::{LocalEngine, Request};

    #[tokio::test]
    async fn cleanup_keeps_the_donor_order_of_a_tridentate_ligand() -> anyhow::Result<()> {
        let doc = LocalEngine::in_process()
            .request(Request::import_smiles("[Co]12(<-NCCN->1CCO->2)(Cl)Br"))
            .await
            .map_err(anyhow::Error::msg)?
            .document
            .unwrap();
        let metal = doc.atoms.iter().find(|a| a.element == "Co").unwrap();
        let donors: Vec<_> = doc
            .bonds
            .iter()
            .filter(|b| b.is_dative())
            .map(|b| b.a)
            .collect();
        assert_eq!(donors.len(), 3);
        let mut original: Positions = place(&doc, None, false).unwrap();
        for _ in 0..2 {
            let points = place(&doc, Some(&original), false).unwrap();
            for (i, a) in donors.iter().enumerate() {
                for b in donors.iter().skip(i + 1) {
                    let order =
                        |map: &Positions| super::super::in_order(map[&metal.id], map[a], map[b]);
                    assert_eq!(order(&original), order(&points));
                }
            }
            for point in original.values_mut() {
                point.x = 2. * metal.position.x - point.x;
            }
        }
        Ok(())
    }
}
