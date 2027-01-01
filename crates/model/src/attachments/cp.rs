//! Coordinate-independent recognition of explicit η⁵ Cp / Cp* rings.
//!
//! Recognizes chordless 5-membered carbon cycles whose five carbons each carry
//! an explicit C→metal dative bond to the same coordination metal, with four
//! neutral carbons and one −1 carbon, no exocyclic multiple bonds, and either
//! aromatic (`order == 4`) or Kekulé cyclopentadienyl ring bonding.
use crate::document::{Atom, Document};
use std::collections::{HashMap, HashSet};

/// One recognized η⁵ Cp / Cp* ring bound to a metal by five explicit C→metal dative edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpRing {
    pub metal: u64,
    pub ring: [u64; 5],
    pub dative_bonds: [usize; 5],
    /// Pendant covalent fragments in ring order, attachment atom first.
    /// A chelating phosphine does not pull in the receiving metal.
    pub substituents: [Vec<u64>; 5],
}

/// A single bond out of a Cp carbon may lead to a whole ligand. A path
/// back to the face would make a fused or bridged ring, whose bond orders
/// must not be replaced by a circle when painting the contact.
fn substituents(
    ring: [u64; 5],
    covalent: &HashMap<u64, Vec<(u64, u8)>>,
    contacts: &HashSet<u64>,
    atoms: &HashMap<u64, &Atom>,
) -> Option<([Vec<u64>; 5], Option<u64>)> {
    let mut found: [Vec<_>; 5] = Default::default();
    let mut visited = HashSet::new();
    let mut phosphine_metal = None;
    for (branch, carbon) in found.iter_mut().zip(ring) {
        for &(root, _) in covalent.get(&carbon)? {
            if ring.contains(&root) {
                continue;
            }
            if !branch.is_empty() {
                return None;
            }
            let mut pending = vec![root];
            while let Some(id) = pending.pop() {
                if !visited.insert(id) {
                    continue;
                }
                // A tether to a second coordinated ring does not turn
                // that ring into a substituent of the picked face.
                if contacts.contains(&id) {
                    if ring.contains(&id) || crate::joining::coordination_metal(atoms.get(&id)?) {
                        return None;
                    }
                    continue;
                }
                branch.push(id);
                for &(next, order) in covalent.get(&id)? {
                    if id == root && next == carbon {
                        continue;
                    }
                    // A conventional P–metal single bond can stand in for a
                    // donation in a diphosphine. Confirm both faces below.
                    if id == root
                        && order == 1
                        && atoms.get(&root)?.element == "P"
                        && crate::joining::coordination_metal(atoms.get(&next)?)
                    {
                        if phosphine_metal.replace(next).is_some() {
                            return None;
                        }
                        continue;
                    }
                    pending.push(next);
                }
            }
        }
    }
    Some((found, phosphine_metal))
}

/// Recognize all explicit η⁵ Cp / Cp* rings in `doc`, independent of coordinates.
pub fn recognize(doc: &Document) -> Vec<CpRing> {
    let atoms: HashMap<u64, &Atom> = doc.atoms.iter().map(|a| (a.id, a)).collect();
    let mut metal_donors: HashMap<u64, HashMap<u64, usize>> = HashMap::new();
    let mut covalent: HashMap<u64, Vec<(u64, u8)>> = HashMap::new();
    let mut contacts: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a))
        .map(|a| a.id)
        .collect();

    for (idx, bond) in doc.bonds.iter().enumerate() {
        if bond.is_covalent() {
            covalent
                .entry(bond.a)
                .or_default()
                .push((bond.b, bond.order));
            covalent
                .entry(bond.b)
                .or_default()
                .push((bond.a, bond.order));
        } else if bond.is_dative()
            && let (Some(d), Some(m)) = (atoms.get(&bond.a), atoms.get(&bond.b))
            && d.element == "C"
            && crate::joining::coordination_metal(m)
            && d.centroid.is_empty()
            && m.centroid.is_empty()
            && d.attachment.is_none()
            && m.attachment.is_none()
        {
            contacts.insert(d.id);
            metal_donors
                .entry(m.id)
                .or_default()
                .entry(d.id)
                .or_insert(idx);
        }
    }

    let mut metals: Vec<u64> = metal_donors.keys().copied().collect();
    metals.sort_unstable();
    let mut rings = Vec::new();
    let mut diphosphines = HashMap::<(u64, u64), Vec<CpRing>>::new();
    for metal in metals {
        let Some(donors) = metal_donors.get(&metal).filter(|d| d.len() >= 5) else {
            continue;
        };
        let mut ids: Vec<u64> = donors.keys().copied().collect();
        ids.sort_unstable();
        let mut seen = HashSet::new();
        for start in ids {
            if !seen.insert(start) {
                continue;
            }
            let (mut comp, mut stack) = (vec![start], vec![start]);
            while let Some(curr) = stack.pop() {
                for &(next, order) in covalent.get(&curr).into_iter().flatten() {
                    if matches!(order, 1 | 2 | 4) && donors.contains_key(&next) && seen.insert(next)
                    {
                        comp.push(next);
                        stack.push(next);
                    }
                }
            }
            if comp.len() != 5 {
                continue;
            }
            let set: HashSet<u64> = comp.iter().copied().collect();
            let mut adj: HashMap<u64, [u64; 2]> = HashMap::with_capacity(5);
            let mut edges: HashMap<(u64, u64), u8> = HashMap::with_capacity(5);
            let mut minus_count = 0usize;
            let mut valid = true;
            for &id in &comp {
                let Some(atom) = atoms.get(&id) else {
                    valid = false;
                    break;
                };
                match atom.charge {
                    0 => {}
                    -1 => minus_count += 1,
                    _ => {
                        valid = false;
                        break;
                    }
                }
                let mut inside = Vec::with_capacity(2);
                for &(other, order) in covalent.get(&id).into_iter().flatten() {
                    if set.contains(&other) {
                        if !matches!(order, 1 | 2 | 4) {
                            valid = false;
                            break;
                        }
                        inside.push(other);
                        edges.insert((id.min(other), id.max(other)), order);
                    } else if order != 1 {
                        valid = false;
                        break;
                    }
                }
                inside.sort_unstable();
                let (Some(&n0), Some(&n1)) = (inside.first(), inside.get(1)) else {
                    valid = false;
                    break;
                };
                if !valid || inside.len() != 2 || n0 == n1 {
                    valid = false;
                    break;
                }
                adj.insert(id, [n0, n1]);
            }
            if !valid || minus_count != 1 {
                continue;
            }
            let Some(min_id) = comp.iter().copied().min() else {
                continue;
            };
            let Some(&[mut curr, _]) = adj.get(&min_id) else {
                continue;
            };
            let (mut prev, mut ring) = (min_id, [min_id, 0, 0, 0, 0]);
            for i in 1..5 {
                if let Some(slot) = ring.get_mut(i) {
                    *slot = curr;
                }
                let Some(&[n0, n1]) = adj.get(&curr) else {
                    valid = false;
                    break;
                };
                (prev, curr) = (curr, if n0 == prev { n1 } else { n0 });
            }
            if !valid || curr != min_id || ring.iter().copied().collect::<HashSet<_>>().len() != 5 {
                continue;
            }
            let [v0, v1, v2, v3, v4] = ring;
            let pairs = [(v0, v1), (v1, v2), (v2, v3), (v3, v4), (v4, v0)];
            let orders: Option<Vec<u8>> = pairs
                .iter()
                .map(|&(a, b)| edges.get(&(a.min(b), a.max(b))).copied())
                .collect();
            let Some(orders) = orders else {
                continue;
            };
            let aromatic = orders.iter().all(|&o| o == 4);
            let kekule = !aromatic
                && orders.iter().filter(|&&o| o == 2).count() == 2
                && orders.iter().filter(|&&o| o == 1).count() == 3
                && ring.iter().enumerate().all(|(i, id)| {
                    let doubles = usize::from(orders.get((i + 4) % 5) == Some(&2))
                        + usize::from(orders.get(i) == Some(&2));
                    let q = atoms.get(id).map_or(0, |a| a.charge);
                    doubles <= 1 && ((doubles == 0 && q == -1) || (doubles == 1 && q == 0))
                });
            if (aromatic || kekule)
                && let (Some(&ba), Some(&bb), Some(&bc), Some(&bd), Some(&be)) = (
                    donors.get(&v0),
                    donors.get(&v1),
                    donors.get(&v2),
                    donors.get(&v3),
                    donors.get(&v4),
                )
                && let Some((substituents, acceptor)) =
                    substituents(ring, &covalent, &contacts, &atoms)
            {
                let face = CpRing {
                    metal,
                    ring,
                    dative_bonds: [ba, bb, bc, bd, be],
                    substituents,
                };
                if let Some(other) = acceptor {
                    if other != metal {
                        diphosphines.entry((metal, other)).or_default().push(face);
                    }
                } else {
                    rings.push(face);
                }
            }
        }
    }
    for faces in diphosphines.into_values().filter(|faces| faces.len() == 2) {
        rings.extend(faces);
    }
    rings.sort_unstable_by_key(|cp| (cp.metal, cp.ring));
    rings
}
