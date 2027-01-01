//! Cut only independent substituents at a donor. Moving each whole branch
//! keeps a ring rigid and avoids the folded phenyl fans of the spiro layout.
use super::{Ligand, Positions, arc, heading, moved, polar};
use crate::document::{Document, Point};
use std::collections::{HashMap, HashSet};

struct Branch {
    root: u64,
    atoms: HashSet<u64>,
}

pub(super) fn neighbors(doc: &Document, ligand: &Ligand) -> HashMap<u64, Vec<u64>> {
    let mut links = HashMap::<u64, Vec<u64>>::new();
    for bond in &doc.bonds {
        if ligand.atoms.contains(&bond.a) && ligand.atoms.contains(&bond.b) {
            links.entry(bond.a).or_default().push(bond.b);
            links.entry(bond.b).or_default().push(bond.a);
        }
    }
    links
}

fn branches(links: &HashMap<u64, Vec<u64>>, donor: u64, skip: Option<u64>) -> Option<Vec<Branch>> {
    let mut seen = HashSet::from([donor]);
    let mut groups = Vec::new();
    for &root in links.get(&donor)? {
        if Some(root) == skip {
            continue;
        }
        // Two roots in the same fragment are a ring, not rotatable arms.
        if seen.contains(&root) {
            return None;
        }
        let mut atoms = HashSet::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            if Some(id) == skip {
                return None;
            }
            if seen.insert(id) {
                atoms.insert(id);
                pending.extend(links.get(&id)?.iter().copied());
            }
        }
        groups.push(Branch { root, atoms });
    }
    Some(groups)
}

/// Pendant groups on a terminal donor of a chelate. Only the backbone
/// reaches another donor. The other groups can turn without opening a ring.
pub(super) struct Fan {
    donor: u64,
    back: u64,
    free: Vec<Branch>,
}

impl Fan {
    pub(super) fn find(doc: &Document, ligand: &Ligand) -> Vec<Self> {
        if ligand.donors.len() < 2 {
            return Vec::new();
        }
        let links = neighbors(doc, ligand);
        ligand
            .donors
            .iter()
            .filter_map(|&donor| {
                let mut free = branches(&links, donor, None)?;
                if !(2..=3).contains(&free.len()) {
                    return None;
                }
                let attached = |b: &Branch| ligand.donors.iter().any(|id| b.atoms.contains(id));
                let index = free.iter().position(attached)?;
                let back = free.remove(index).root;
                if free.iter().any(|b| {
                    attached(b)
                        || doc
                            .bond_between(donor, b.root)
                            .is_none_or(|(_, bond)| bond.order != 1)
                }) {
                    return None;
                }
                // The larger arm gets the wider opening beside the backbone.
                free.sort_by_key(|b| b.atoms.len());
                Some(Self { donor, back, free })
            })
            .collect()
    }

    pub(super) fn spread(
        &self,
        shape: &Positions,
        trial: &mut Positions,
        metal: Point,
        length: f32,
    ) -> Option<()> {
        use std::f32::consts::{PI, TAU};
        let center = *shape.get(&self.donor)?;
        let start = heading(center, *shape.get(&self.back)?);
        let turn = (heading(center, metal) - start + PI).rem_euclid(TAU) - PI;
        // Aim one arm 120° away from the backbone, opposite the metal.
        // With two arms split the larger sector, leaving a wider gap by
        // the backbone where its other substituents may project.
        let mid = start + turn / 2. + PI - turn.signum() * 10_f32.to_radians();
        for (i, b) in self.free.iter().enumerate() {
            let (angle, reach) = if self.free.len() == 1 {
                (start - turn.signum() * TAU / 3., length)
            } else {
                (
                    mid + turn.signum() * (i as f32 - 0.5) * 105_f32.to_radians(),
                    if b.atoms.len() >= 4 {
                        1.2 * length
                    } else {
                        length
                    },
                )
            };
            let root = *shape.get(&b.root)?;
            let end = polar(center, reach, angle);
            let by = (angle - heading(center, root)).to_degrees();
            for id in &b.atoms {
                let p = shape.get(id)?.turned(root, by);
                trial.insert(*id, p.offset(end.x - root.x, end.y - root.y));
            }
        }
        Some(())
    }
}

// A bound hub and one donor on each of three independent arms.
pub(super) struct Tripod {
    hub: u64,
    arms: Vec<(u64, Branch)>,
    links: HashMap<u64, Vec<u64>>,
}
impl Tripod {
    pub(super) fn find(doc: &Document, ligand: &Ligand) -> Option<Self> {
        if ligand.donors.len() != 4 {
            return None;
        }
        let links = neighbors(doc, ligand);
        let (hub, arms) = ligand.donors.iter().find_map(|&id| {
            if links.get(&id)?.len() != 3 {
                return None;
            }
            let arms = branches(&links, id, None)?
                .into_iter()
                .map(|branch| {
                    if doc.bond_between(id, branch.root)?.1.order != 1 {
                        return None;
                    }
                    let &donor = ligand.donors.iter().find(|d| branch.atoms.contains(d))?;
                    Some((donor, branch))
                })
                .collect::<Option<Vec<_>>>()?;
            Some((id, arms))
        })?;
        Some(Self { hub, arms, links })
    }

    // Keep each arm rigid and try each in the rear position. At most
    // one metal contact can pass behind another arm.
    pub(super) fn project(
        self,
        doc: &Document,
        metal: &crate::document::Atom,
        ligand: &Ligand,
        angle: f32,
        half: f32,
        base: &Positions,
    ) -> Option<Positions> {
        let Self {
            hub,
            mut arms,
            links,
        } = self;
        arms.sort_by_key(|(donor, branch)| {
            (
                branch.atoms.len(),
                doc.atom(*donor)
                    .map(|a| (a.element.as_str(), a.charge, a.label_h)),
            )
        });
        let length = doc.drawing_style.bond_length_world;
        let fans = Fan::find(doc, ligand);
        let root = *base.get(&hub)?;
        let mut shape = base.clone();
        // Turn the distal fragment about a single spacer bond if it points
        // away from the hub. Do not change a ring angle or a multiple bond.
        for (donor, branch) in &arms {
            let Some(&[a, b]) = links.get(&branch.root).map(Vec::as_slice) else {
                continue;
            };
            let next = if a == hub { b } else { a };
            if next == *donor || doc.bond_between(branch.root, next)?.1.order != 1 {
                continue;
            }
            let pivot = *shape.get(&branch.root)?;
            let axis = *shape.get(&next)?;
            if super::in_order(pivot, axis, root)
                == super::in_order(pivot, axis, *shape.get(donor)?)
            {
                continue;
            }
            let (s, c) = heading(pivot, axis).sin_cos();
            for id in &branch.atoms {
                let p = shape.get_mut(id)?;
                let d = (p.x - pivot.x) * s - (p.y - pivot.y) * c;
                *p = p.offset(-2. * d * s, 2. * d * c);
            }
        }
        let mut best: Option<((usize, usize, usize), Positions)> = None;
        let (sy, cx) = angle.sin_cos();
        let (s, c) = half.sin_cos();
        for reach in [1.8, 2.5] {
            let center = polar(metal.position, length * reach, angle);
            // Either wing can lie next to the offset rear arm.
            for axes in [
                [60_f32, 125., -125.],
                [60., -125., 125.],
                [45., 135., -135.],
                [45., -135., 135.],
            ] {
                for start in 0..3 {
                    for mask in 0..8 {
                        let mut trial =
                            Positions::from([(hub, center), (metal.id, metal.position)]);
                        let order = arms.iter().cycle().skip(start).zip(axes);
                        for (i, ((donor, branch), axis)) in order.enumerate() {
                            let turn = heading(root, *shape.get(donor)?);
                            let (s, c) = (angle + axis.to_radians()).sin_cos();
                            let flip = if mask & (1 << i) == 0 { 1. } else { -1. };
                            for id in &branch.atoms {
                                let p = shape.get(id)?.turned(root, -turn.to_degrees());
                                let (x, y) = (p.x - root.x, (p.y - root.y) * flip);
                                trial.insert(*id, center.offset(c * x - s * y, s * x + c * y));
                            }
                        }
                        if !fans.is_empty() {
                            let current = trial.clone();
                            for fan in &fans {
                                fan.spread(&current, &mut trial, metal.position, length)?;
                            }
                        }
                        let (covered, crossed, contacts) =
                            super::conflicts(doc, &trial, |e| e.contains(&metal.id));
                        if covered != 0 || crossed != 0 || contacts > 1 {
                            continue;
                        }
                        // On equal clearance prefer a shape inside this ligand's sector.
                        let intrusion = trial
                            .values()
                            .map(|p| {
                                let x = (p.x - metal.position.x) / length;
                                let y = (p.y - metal.position.y) / length;
                                let side = (x * sy - y * cx).abs();
                                let out = x * cx + y * sy;
                                ((side * c - out * s).max(0.) * 100.).round() as usize
                            })
                            .sum();
                        let rank = (contacts, arm_clearance(doc, &trial, length), intrusion);
                        if best.as_ref().is_none_or(|(old, _)| rank < *old) {
                            trial.remove(&metal.id);
                            best = Some((rank, trial));
                        }
                    }
                }
            }
        }
        best.map(|(_, shape)| shape)
    }
}

// Prefer crossings clear of corners and of the space needed for labels.
// Only the tripod and its metal have positions in this trial.
fn arm_clearance(doc: &Document, points: &Positions, length: f32) -> usize {
    let radius = |atom: &crate::document::Atom| if atom.element == "C" { 0.35 } else { 0.65 };
    let mut cost = 0.;
    for (i, a) in doc.atoms.iter().enumerate() {
        let Some(&p) = points.get(&a.id) else {
            continue;
        };
        for b in doc.atoms.iter().skip(i + 1) {
            if let Some(&q) = points.get(&b.id) {
                let shortfall = radius(a) + radius(b) - p.distance(q) / length;
                cost += shortfall.max(0.).powi(2);
            }
        }
        for b in &doc.bonds {
            if b.a == a.id || b.b == a.id {
                continue;
            }
            if let (Some(&x), Some(&y)) = (points.get(&b.a), points.get(&b.b)) {
                let gap = crate::graphics::segment_distance(p, x, y) / length;
                cost += (radius(a) + 0.1 - gap).max(0.).powi(2);
            }
        }
    }
    (cost * 1000.).round() as usize
}

pub(super) fn spread(
    links: &HashMap<u64, Vec<u64>>,
    current: &Positions,
    donor: u64,
    to: Point,
    length: f32,
    angles: &[f32],
    skip: Option<u64>,
) -> Option<Positions> {
    let mut groups = branches(links, donor, skip)?;
    if groups.len() != angles.len() {
        return None;
    }
    if groups.len() == 3 {
        // The bulkiest branch has most room directly away from the metal.
        groups.sort_by_key(|group| group.atoms.len());
        groups.swap(1, 2);
    }
    orient(links, current, donor, to, length, &groups, angles)
}

fn orient(
    links: &HashMap<u64, Vec<u64>>,
    current: &Positions,
    donor: u64,
    to: Point,
    length: f32,
    groups: &[Branch],
    angles: &[f32],
) -> Option<Positions> {
    let mut positions = Positions::from([(donor, to)]);
    for (group, &angle) in groups.iter().zip(angles) {
        let root = *current.get(&group.root)?;
        let mut direction = heading(*current.get(&donor)?, root);
        let mut next = links.get(&group.root)?.iter().filter(|&&id| id != donor);
        if let (Some(a), Some(b), None) = (next.next(), next.next(), next.next()) {
            let mid = current.get(a)?.lerp(*current.get(b)?, 0.5);
            if mid.distance(root) > 0.1 * length {
                direction = heading(root, mid);
            }
        }
        let reach = if group.atoms.len() >= 5 {
            1.15 * length
        } else {
            length
        };
        let target = polar(to, reach, angle);
        positions.extend(moved(
            current,
            &group.atoms,
            root,
            angle - direction,
            target,
        )?);
    }
    Some(positions)
}

pub(super) fn fan(
    doc: &Document,
    ligand: &Ligand,
    current: &Positions,
    angle: f32,
    to: Point,
    compact: bool,
) -> Option<Positions> {
    let [donor] = *ligand.donors.as_slice() else {
        return None;
    };
    if !matches!(doc.atom(donor)?.element.as_str(), "P" | "As" | "N" | "Si") {
        return None;
    }
    let links = neighbors(doc, ligand);
    if links.get(&donor)?.len() != 3
        || links.get(&donor)?.iter().any(|&id| {
            doc.bond_between(id, donor)
                .is_none_or(|(_, b)| b.order != 1)
        })
    {
        return None;
    }
    let mut groups = branches(&links, donor, None)?;
    groups.sort_by_key(|group| group.atoms.len());
    let [a, b, main] = groups.as_slice() else {
        return None;
    };
    let (mut gap, length) = if compact {
        (67_f32, 1.22)
    } else if ligand.atoms.len() >= 10 {
        (78., 1.)
    } else {
        (90., 1.)
    };
    let mut middle = angle;
    let mut slot = 1;
    // Give the largest arm the middle slot unless its ortho substituent
    // would cover a flanking ring. Both neighbours must belong to one ring.
    if main.atoms.len() > b.atoms.len() {
        let dominant = main.atoms.len() >= 12 && main.atoms.len() > a.atoms.len() + b.atoms.len();
        let mut ortho = links.get(&main.root)?.iter().filter(|&&n| n != donor);
        if let (Some(&u), Some(&v), None) = (ortho.next(), ortho.next(), ortho.next())
            && (dominant || a.atoms.len() >= 5)
            && matches!(
                (links.get(&u)?.len(), links.get(&v)?.len()),
                (3, 2) | (2, 3)
            )
            && branches(&links, main.root, Some(donor)).is_none()
        {
            let clockwise = super::in_order(
                *current.get(&main.root)?,
                *current.get(&u)?,
                *current.get(&v)?,
            );
            let left = clockwise == (links.get(&u)?.len() == 3);
            if compact {
                // Keep the angles fixed and move the substituted arm to
                // an outer slot without mirroring its ring.
                slot = if left { 0 } else { 2 };
            } else {
                gap = 117.;
                middle += if left { 30_f32 } else { -30_f32 }.to_radians();
            }
        } else if dominant && !compact {
            gap = 102.;
        }
    }
    groups.swap(slot, 2);
    let gap = gap.to_radians();
    let bond = doc.drawing_style.bond_length_world;
    let place = |length, gap, middle| {
        orient(
            &links,
            current,
            donor,
            to,
            length * bond,
            &groups,
            &[angle - gap, middle, angle + gap],
        )
    };
    let restore = |points: &mut Positions, tilt| {
        let mut has_ortho = false;
        for group in &groups {
            has_ortho |= restore_ortho_bonds(doc, &links, points, donor, group.root, tilt)?;
        }
        Some(has_ortho)
    };
    let shape = place(length, gap, middle)?;
    let mut restored = shape.clone();
    let has_ortho = restore(&mut restored, 0.)?;
    if !has_ortho || super::turns::cost(doc, &restored) == 0 {
        return Some(restored);
    }
    // Two facing tips can cross once straightened. If each arm has room
    // to open, spread the roots and tip the substituents away from the
    // donor. Keep the original bends if the arms still interfere.
    if !compact {
        for (opening, tilt) in [(100_f32, 0.), (116., 22.)] {
            let mut wider = place(1.25, opening.to_radians(), angle)?;
            restore(&mut wider, tilt)?;
            if super::turns::cost(doc, &wider) == 0 {
                return Some(wider);
            }
        }
    }
    Some(shape)
}

// The provisional layout can shorten or turn a terminal bond to clear
// the metal. Once the ring faces outwards, restore the trigonal corner
// before reserving space for this arm and its neighbours. Report even
// an unchanged tip, since a new fan angle can crowd it on cleanup.
fn restore_ortho_bonds(
    doc: &Document,
    links: &HashMap<u64, Vec<u64>>,
    shape: &mut Positions,
    donor: u64,
    root: u64,
    tilt: f32,
) -> Option<bool> {
    // An open branch may carry alkene stereochemistry. Require both
    // neighbours of the attachment carbon to reconnect through the ring.
    let unsaturated = |id, adjacent: &[u64]| {
        adjacent.len() == 3
            && adjacent.iter().any(|&n| {
                doc.bond_between(id, n)
                    .is_some_and(|(_, b)| matches!(b.order, 2 | 4))
            })
    };
    let ring = links.get(&root)?;
    if !unsaturated(root, ring) || branches(links, root, Some(donor)).is_some() {
        return Some(false);
    }
    let mut found = false;
    let length = doc.drawing_style.bond_length_world;
    for &ortho in ring.iter().filter(|&&id| id != donor) {
        let neighbors = links.get(&ortho)?;
        if !unsaturated(ortho, neighbors) {
            continue;
        }
        for &arm in neighbors.iter().filter(|&&id| id != root) {
            if links.get(&arm)?.len() == 1 && doc.bond_between(ortho, arm)?.1.order == 1 {
                found = true;
                let next = neighbors.iter().find(|&&id| id != root && id != arm)?;
                let p = *shape.get(&ortho)?;
                let along = |q| polar(p, length, heading(p, q));
                let mid = along(*shape.get(&root)?).lerp(along(*shape.get(next)?), 0.5);
                if mid.distance(p) > 0.1 * length {
                    let tip = polar(p, length, heading(mid, p));
                    let sign = if super::in_order(p, tip, *shape.get(&root)?) {
                        -1.
                    } else {
                        1.
                    };
                    let tip = tip.turned(p, sign * tilt);
                    if tip.distance(*shape.get(&arm)?) > 0.01 * length {
                        shape.insert(arm, tip);
                    }
                }
            }
        }
    }
    Some(found)
}

/// A short acyclic backbone between two phosphines. Fit its ordinary
/// single bonds to the chord and fan both donors' pendants outwards.
pub(super) fn diphosphine(
    doc: &Document,
    ligand: &Ligand,
    donors: [u64; 2],
    center: Point,
    angle: f32,
    radius: f32,
) -> Option<Positions> {
    let [a, b] = donors;
    if donors
        .iter()
        .any(|&id| doc.atom(id).is_none_or(|a| a.element != "P"))
    {
        return None;
    }
    let links = neighbors(doc, ligand);
    let chain = links.get(&a)?.iter().find_map(|&first| {
        let mut path = vec![a];
        let mut next = first;
        while next != b {
            if path.len() > 4 || path.contains(&next) || doc.atom(next)?.element != "C" {
                return None;
            }
            let &[x, y] = links.get(&next)?.as_slice() else {
                return None;
            };
            let last = *path.last()?;
            path.push(next);
            next = if x == last { y } else { x };
        }
        path.push(b);
        (path.len() >= 3 && path.windows(2).all(|pair| {
            matches!(*pair, [x, y] if doc.bond_between(x, y).is_some_and(|(_, b)| b.order == 1))
        })).then_some(path)
    })?;
    let length = doc.drawing_style.bond_length_world;
    let segments = chain.len() - 1;
    let width = length
        * match segments {
            2 => 1.72,
            3 => 2.58,
            4 => 2.86,
            _ => 3.1,
        };
    let reach = (radius * radius - width * width / 4.)
        .max(0.)
        .sqrt()
        .max(1.3 * length);
    let (sin, cos) = angle.sin_cos();
    let mut result: Positions = chain
        .iter()
        .copied()
        .zip(arc(segments, length, width))
        .map(|(id, (out, side))| {
            (
                id,
                center.offset(
                    (reach + out) * cos - side * sin,
                    (reach + out) * sin + side * cos,
                ),
            )
        })
        .collect();
    let current = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    for (id, sign, skip) in [(a, -1., *chain.get(1)?), (b, 1., *chain.get(segments - 1)?)] {
        let inner = match segments {
            2 => 21_f32,
            3 => 11.,
            4 => 16.,
            _ => 25.,
        };
        let angles = [
            angle + sign * inner.to_radians(),
            angle + sign * (inner + 81.).to_radians(),
        ];
        result.extend(spread(
            &links,
            &current,
            id,
            *result.get(&id)?,
            length,
            &angles,
            Some(skip),
        )?);
    }
    (result.len() == ligand.atoms.len()).then_some(result)
}

/// On a biaryl diphosphine, the two bulky P substituents belong on the
/// outside of each aryl unit, not between the P–metal contacts.
pub(super) fn biaryl(
    doc: &Document,
    ligand: &Ligand,
    donors: [u64; 2],
    points: &Positions,
    angle: f32,
) -> Option<Positions> {
    if donors
        .iter()
        .any(|&id| doc.atom(id).is_none_or(|a| a.element != "P"))
    {
        return None;
    }
    let links = neighbors(doc, ligand);
    let [p, q] = donors;
    // The central single bond must link the two aryl halves. Each of its
    // ends is one ring edge away from a P-bound carbon.
    let ortho = |donor, end| {
        let roots = links.get(&donor)?;
        links
            .get(&end)?
            .iter()
            .copied()
            .find(|id| roots.contains(id))
    };
    let (first, left, right, last) = doc
        .bonds
        .iter()
        .filter(|b| b.order == 1)
        .flat_map(|b| [(b.a, b.b), (b.b, b.a)])
        .find_map(|(left, right)| Some((ortho(p, left)?, left, right, ortho(q, right)?)))?;
    for id in [first, left, right, last] {
        if doc.atom(id)?.element != "C"
            || links.get(&id)?.len() != 3
            || !doc
                .bonds
                .iter()
                .any(|b| matches!(b.order, 2 | 4) && (b.a == id || b.b == id))
        {
            return None;
        }
    }
    let mut halves = links.clone();
    halves.get_mut(&left)?.retain(|&id| id != right);
    halves.get_mut(&right)?.retain(|&id| id != left);
    let mut result = Positions::new();
    let length = doc.drawing_style.bond_length_world;
    let (sin, cos) = angle.sin_cos();
    for (id, skip, sign) in [(p, first, -1.), (q, last, 1.)] {
        let mut pending = vec![skip];
        let mut seen = HashSet::from([id]);
        while let Some(next) = pending.pop() {
            if seen.insert(next) {
                if result.contains_key(&next) || donors.contains(&next) {
                    return None;
                }
                let shift = 0.14 * length * sign;
                result.insert(
                    next,
                    points.get(&next)?.offset(
                        0.23 * length * cos - shift * sin,
                        0.23 * length * sin + shift * cos,
                    ),
                );
                pending.extend(halves.get(&next)?);
            }
        }
        let target = points
            .get(&id)?
            .offset(-sign * 0.87 * length * sin, sign * 0.87 * length * cos);
        let angles = [
            angle + sign * 63_f32.to_radians(),
            angle + sign * 138_f32.to_radians(),
        ];
        result.extend(spread(
            &links,
            points,
            id,
            target,
            length * 1.1,
            &angles,
            Some(skip),
        )?);
    }
    (result.len() == ligand.atoms.len()).then_some(result)
}

/// Orient an N-heterocyclic carbene along its ring bisector. Its two
/// N-substituents can then extend in opposite directions across the axis.
pub(super) fn carbene(
    doc: &Document,
    ligand: &Ligand,
    current: &Positions,
    donor: u64,
    angle: f32,
    to: Point,
) -> Option<Positions> {
    if doc.atom(donor)?.element != "C" || ligand.atoms.len() < 5 {
        return None;
    }
    let mut links = neighbors(doc, ligand);
    let &[a, b] = links.get(&donor)?.as_slice() else {
        return None;
    };
    if [a, b]
        .iter()
        .any(|&id| doc.atom(id).is_none_or(|a| a.element != "N"))
    {
        return None;
    }
    let backbone = links
        .get(&a)?
        .iter()
        .filter(|&&id| id != donor)
        .find_map(|&x| {
            let &y = links
                .get(&b)?
                .iter()
                .find(|&&y| y != donor && links.get(&x).is_some_and(|ids| ids.contains(&y)))?;
            Some((x, y))
        })?;
    let from = *current.get(&donor)?;
    let middle = current.get(&a)?.lerp(*current.get(&b)?, 0.5);
    let mut shape = moved(
        current,
        &ligand.atoms,
        from,
        angle - heading(from, middle),
        to,
    )?;
    let length = doc.drawing_style.bond_length_world;
    for (n, other) in [(a, backbone.0), (b, backbone.1)] {
        let origin = *shape.get(&n)?;
        let sign = if super::in_order(to, polar(to, length, angle), origin) {
            1.
        } else {
            -1.
        };
        let attached = links.get_mut(&n)?;
        attached.retain(|&id| id != other && id != donor);
        let &[root] = attached.as_slice() else {
            return None;
        };
        if doc.bond_between(n, root)?.1.order != 1 {
            return None;
        }
        let direction = angle + sign * std::f32::consts::FRAC_PI_2;
        let size = if ligand.atoms.len() > 45 { 1.18 } else { 1. };
        let branch = spread(
            &links,
            current,
            n,
            origin,
            size * length,
            &[direction],
            None,
        )?;
        if branch.contains_key(&donor) || branch.contains_key(&other) {
            return None;
        }
        shape.extend(branch);
        restore_ortho_bonds(doc, &links, &mut shape, n, root, 0.)?;
        for &ortho in links.get(&root)?.iter().filter(|&&id| id != n) {
            for &arm in links.get(&ortho)?.iter().filter(|&&id| id != root) {
                let ends = links.get(&arm)?;
                // A diarylmethyl group can fold over the metal. Fan its
                // two independent branches to that side instead.
                if doc.atom(arm)?.element != "C"
                    || ends.len() != 3
                    || !ends.iter().all(|&id| {
                        links.get(&id).is_some_and(|ids| ids.len() == 3)
                            && doc.bond_between(arm, id).is_some_and(|(_, b)| b.order == 1)
                    })
                {
                    continue;
                }
                let p = *shape.get(&ortho)?;
                let side = if super::in_order(origin, *shape.get(&root)?, p) {
                    1.
                } else {
                    -1.
                };
                let target = polar(
                    p,
                    1.15 * length,
                    direction + side * std::f32::consts::FRAC_PI_2,
                );
                let angles = [30_f32, 120.].map(|deg| direction + side * deg.to_radians());
                if let Some(fan) =
                    spread(&links, current, arm, target, length, &angles, Some(ortho))
                {
                    shape.extend(fan);
                }
            }
        }
    }
    Some(shape)
}
