//! Projected π ligands and metal clusters. Explicit donations
//! identify the sites. Never infer missing contacts from proximity.
use super::{Positions, heading, moved, polar};
use crate::document::{Atom, Document, Point};
use std::{collections::HashMap, f32::consts::PI};

mod arene;
mod bridges;
mod clusters;
mod scaffold;

#[cfg(test)]
fn layout(doc: &mut Document) -> bool {
    arrange(doc).is_some_and(|p| super::install(doc, &p))
}

// Covalent connectivity within each ligand, excluding the metals.
type Neighbors = HashMap<u64, Vec<(u64, u8)>>;

pub(super) fn arrange(doc: &Document) -> Option<Positions> {
    let metals: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a))
        .collect();
    if !(1..=8).contains(&metals.len()) {
        return None;
    }
    let mut donors = HashMap::<u64, Vec<u64>>::new();
    let metal = |id| metals.iter().any(|m| m.id == id);
    let mut neighbors = Neighbors::new();
    for b in &doc.bonds {
        // Multiple terminal bonds such as M=O also occupy one site.
        let contact = b.order == 1 || metals.len() > 1 && matches!(b.order, 2 | 3);
        match (metal(b.a), metal(b.b)) {
            // Co-ligands and bridges can use ordinary single bonds.
            // Only complete donations below qualify as a π face.
            (false, true) if b.is_dative() || contact => donors.entry(b.b).or_default().push(b.a),
            (true, false) if contact => donors.entry(b.a).or_default().push(b.b),
            (true, true) if matches!(b.order, 1..=3) => (),
            (false, false) if b.is_covalent() => {
                neighbors.entry(b.a).or_default().push((b.b, b.order));
                neighbors.entry(b.b).or_default().push((b.a, b.order));
            }
            _ => return None,
        }
    }
    if let [metal] = metals.as_slice() {
        return mononuclear(doc, metal, &neighbors);
    }
    if let [a, b] = metals.as_slice()
        && let (Some(left), Some(right)) = (donors.get(&a.id), donors.get(&b.id))
        && let Some(points) = bridges::arrange(doc, [a, b], [left, right], &neighbors)
    {
        return Some(points);
    }
    clusters::arrange(doc, &metals, &donors, &neighbors)
}

/// Project only a whole ligand. Distinct carbon donors on an aromatic
/// ring or a diene do not make the same number of independent sites.
fn mononuclear(doc: &Document, metal: &Atom, adj: &Neighbors) -> Option<Positions> {
    let bond = doc.drawing_style.bond_length_world;
    let center = metal.position;
    let mut points = Positions::from([(metal.id, center)]);
    let contacts = crate::scene::pi_contacts(doc);
    if contacts.is_empty() {
        return None;
    }
    let current = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let (faces, rest): (Vec<_>, Vec<_>) =
        super::ligands(doc, metal.id)?.into_iter().partition(|l| {
            contacts
                .iter()
                .flat_map(|site| &site.donors)
                .any(|id| l.atoms.contains(id))
        });
    let (mut single, chelates): (Vec<_>, Vec<_>) =
        rest.into_iter().partition(|l| l.donors.len() == 1);
    let angles: &[f32] = match (faces.len(), single.len(), chelates.len()) {
        (1 | 2, 0, 0) | (1, 0, 1) => &[],
        (1, 1, 1) => &[0.],
        (1, 1, 0) => &[90.],
        (1, 2, 0) => &[45., 135.],
        (1, 3, 0) if single.iter().any(|l| l.atoms.len() > 3) => {
            // Leave room on either side of a branched donor.
            single.sort_by_key(|l| l.atoms.len());
            single.swap(1, 2);
            &[10., 90., 170.]
        }
        (1, 3, 0) if faces.first()?.atoms.len() == 2 => &[0., 90., 180.],
        (1, 3, 0) => &[30., 90., 150.],
        _ => return None,
    };
    for (face, side) in faces.iter().zip([-1., 1.]) {
        // Use the renderer’s complete contact groups. A partial ring or
        // another donor on the same ligand needs a different layout.
        let grouped = contacts
            .iter()
            .flat_map(|site| &site.donors)
            .filter(|id| face.atoms.contains(id))
            .count();
        if grouped != face.donors.len() {
            return None;
        }
        let point = |x, y| center.offset(x * bond, side * y * bond);
        let donors = &face.donors;
        if let Some(contact) = contacts.iter().find(|c| {
            c.donors.len() == donors.len() && c.donors.iter().all(|id| donors.contains(id))
        }) {
            points.extend(if contact.cyclic {
                arene::project(donors, adj, &current, center, side, bond)?
            } else {
                open_chain(doc, adj, donors, |out, across| point(across, out))?
            });
        } else {
            points.extend(diene(doc, adj, donors, center, side * PI / 2.)?);
        }
    }
    for (ligand, angle) in single.iter().zip(angles) {
        let radius = bond * if ligand.atoms.len() > 2 { 2.38 } else { 1.95 };
        points.extend(super::monodentate(
            doc,
            ligand,
            &current,
            center,
            angle.to_radians(),
            radius,
        )?);
    }
    if let Some(ligand) = chelates.first() {
        let [a, b] = *ligand.donors.as_slice() else {
            return None;
        };
        // Draw the chelate once. A large pendant arm can fold back
        // towards the metal, so try either orientation before extending
        // the two contacts together. Preserve every internal bond length.
        let shape = super::chelate(doc, metal, ligand, [a, b], PI / 2., PI / 6., 2.35 * bond)?;
        let view = crate::scene::label_view(doc);
        let baseline = super::faults(&view, &points);
        let turns: &[f32] = if single.is_empty() {
            &[0., 30.]
        } else {
            &[30., 15., 45., 0.]
        };
        let mut best = None;
        let mut fewest = usize::MAX;
        for (offset, extra) in [
            (0., 0.),
            (-0.8, 0.),
            (0.8, 0.),
            (0., 0.75),
            (-1.35, 0.75),
            (1.35, 0.75),
            (0., 1.5),
            (-1.35, 1.5),
            (1.35, 1.5),
        ] {
            for &turn in turns {
                for mirror in [false, true] {
                    let mut trial = points.clone();
                    let mut crowded = 0;
                    for (&id, &p) in &shape {
                        let mut p = p.offset(offset * bond, extra * bond);
                        if mirror {
                            p.x = 2. * center.x - p.x
                        }
                        let p = p.turned(center, turn);
                        if p.distance(center) < 1.25 * bond
                            || points.values().any(|q| q.distance(p) < 0.90 * bond)
                        {
                            crowded += 1;
                        }
                        trial.insert(id, p);
                    }
                    for donor in [a, b] {
                        let q = *trial.get(&donor)?;
                        crowded += ligand
                            .atoms
                            .iter()
                            .filter(|&&id| {
                                id != donor
                                    && trial.get(&id).is_some_and(|&p| {
                                        crate::graphics::segment_distance(p, center, q)
                                            < 0.43 * bond
                                    })
                            })
                            .count();
                    }
                    let score = super::faults(&view, &trial) + crowded;
                    if score == baseline {
                        return Some(trial);
                    }
                    if score < fewest {
                        fewest = score;
                        best = Some(trial);
                    }
                }
            }
        }
        return best;
    }
    Some(points)
}

// Face the open side towards the metal. The centroid line must end
// short of the internal double bond. Mixed single and dative contacts
// keep their individual lines in the same projection.
fn open_chain(
    doc: &Document,
    adj: &Neighbors,
    donors: &[u64],
    at: impl Fn(f32, f32) -> Point,
) -> Option<Positions> {
    let mut path = Vec::new();
    let mut next = *donors
        .iter()
        .filter(|id| {
            adj.get(id)
                .is_some_and(|ns| ns.iter().filter(|(j, _)| donors.contains(j)).count() == 1)
        })
        .min_by_key(|id| doc.atom(**id).map(|a| a.charge))?;
    let mut orders = Vec::new();
    while !path.contains(&next) {
        path.push(next);
        let Some(&(id, order)) = adj
            .get(&next)?
            .iter()
            .find(|(i, _)| donors.contains(i) && !path.contains(i))
        else {
            break;
        };
        orders.push(order);
        next = id;
    }
    // Mixed covalent and dative allyls use this outline without grouping.
    if path.len() != donors.len()
        || !path
            .iter()
            .all(|&id| doc.atom(id).is_some_and(|a| a.element == "C"))
        || (path.len() == 3 && !matches!(orders.as_slice(), [1, 2] | [2, 1]))
    {
        return None;
    }
    let (reach, chord) = match path.len() {
        2 => (1.57, 1.),
        3 => (1.75, 1.6),
        4 => (1.72, 2.5),
        5 => (1.80, 3.0),
        _ => return None,
    };
    // Cut only the donated backbone. All pendant atoms, including aromatic
    // rings, follow their own attachment point as one rigid fragment.
    let links: HashMap<_, Vec<_>> = adj
        .iter()
        .map(|(&id, ns)| {
            (
                id,
                ns.iter()
                    .filter_map(|&(n, _)| {
                        (!(donors.contains(&id) && donors.contains(&n))).then_some(n)
                    })
                    .collect(),
            )
        })
        .collect();
    let current = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let mut positions = Positions::new();
    for (id, (out, y)) in path
        .into_iter()
        .zip(super::arc(donors.len() - 1, 1., chord))
    {
        let x = reach + out;
        let to = at(x, y);
        let branches = links.get(&id)?.len();
        if branches == 0 {
            positions.insert(id, to).is_none().then_some(())?;
            continue;
        }
        let side = y.signum();
        let direction = |t: f32| heading(to, at(x + t.cos(), y + t.sin()));
        let angles = match branches {
            1 => vec![direction(y / chord * 2.4)],
            2 => vec![direction(side * 0.52), direction(side * 2.62)],
            _ => return None,
        };
        for (atom, p) in super::branches::spread(
            &links,
            &current,
            id,
            to,
            doc.drawing_style.bond_length_world,
            &angles,
            None,
        )? {
            positions.insert(atom, p).is_none().then_some(())?;
        }
    }
    Some(positions)
}

/// A whole 1,5-cyclooctadiene coordinated by both C=C bonds.
fn diene(
    doc: &Document,
    adj: &Neighbors,
    donors: &[u64],
    center: Point,
    angle: f32,
) -> Option<Positions> {
    if donors.len() != 4 {
        return None;
    }
    // Walk the diene from a donated double bond.
    let mut path = Vec::new();
    let mut orders = Vec::new();
    let start = *donors.first()?;
    let mut next = start;
    for _ in 0..8 {
        if path.contains(&next) {
            return None;
        }
        let &[(a, ab), (b, bb)] = adj.get(&next)?.as_slice() else {
            return None;
        };
        let take_a = path.last().map_or(matches!(ab, 2 | 4), |&prev| prev != a);
        path.push(next);
        let (id, order) = if take_a { (a, ab) } else { (b, bb) };
        next = id;
        orders.push(order);
    }
    if next != start {
        return None;
    }
    if orders != [2, 1, 1, 1, 2, 1, 1, 1]
        || !path.iter().enumerate().all(|(i, a)| {
            donors.contains(a) == (i % 4 < 2)
                && doc
                    .atom(*a)
                    .is_some_and(|atom| atom.element == "C" && atom.charge == 0)
        })
    {
        return None;
    }
    // A boat leaves the front bridge between the incoming lines to the alkene midpoints.
    let boat = [
        (-1.92, 1.36),
        (-1.1, 1.5),
        (-0.42, 1.05),
        (0.42, 1.05),
        (1.1, 1.5),
        (1.92, 1.36),
        (0.6, 2.48),
        (-0.6, 2.48),
    ];

    let (sin, cos) = angle.sin_cos();
    let bond = doc.drawing_style.bond_length_world;
    Some(
        path.into_iter()
            .zip(boat)
            .map(|(a, (across, out))| {
                (
                    a,
                    center.offset(
                        bond * (cos * out - sin * across),
                        bond * (sin * out + cos * across),
                    ),
                )
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
