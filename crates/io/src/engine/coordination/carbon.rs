//! Coordinated carbon donors need a visible C. Without one, C≡O can look
//! like a direct metal–oxygen bond with a stray minus on the strokes.
//! Nitriles share the same straight axis but keep their usual labels.
use super::{heading, polar};
use crate::document::Document;
use std::collections::{HashMap, HashSet};

struct CarbonDonor {
    terminal_metal: Option<u64>,
    donor: u64,
    end: u64,
    paired: bool,
    substituted: bool,
}

fn groups(doc: &Document) -> Vec<CarbonDonor> {
    if !doc.bonds.iter().any(|b| b.order == 3) || !doc.bonds.iter().any(|b| b.is_dative()) {
        return Vec::new();
    }
    let atoms: HashMap<_, _> = doc.atoms.iter().map(|a| (a.id, a)).collect();
    let mut degree = HashMap::<u64, usize>::new();
    let mut metal = HashMap::<u64, Vec<u64>>::new();
    for b in &doc.bonds {
        *degree.entry(b.a).or_default() += 1;
        *degree.entry(b.b).or_default() += 1;
        if b.is_dative()
            && atoms
                .get(&b.b)
                .is_some_and(|a| crate::joining::coordination_metal(a))
        {
            metal.entry(b.a).or_default().push(b.b);
        }
    }
    doc.bonds
        .iter()
        .filter(|b| b.order == 3)
        .filter_map(|b| {
            let (donor, end) = if metal.contains_key(&b.a)
                && (!metal.contains_key(&b.b) || atoms.get(&b.a)?.element == "C")
            {
                (b.a, b.b)
            } else {
                (b.b, b.a)
            };
            let d = atoms.get(&donor)?;
            let x = atoms.get(&end)?;
            let metals = metal.get(&donor)?;
            if *degree.get(&donor)? != 1 + metals.len() {
                return None;
            }
            let (paired, substituted) = match (
                d.element.as_str(),
                d.charge,
                x.element.as_str(),
                x.charge,
                degree.get(&end),
            ) {
                ("C", -1, "O", 1, Some(1)) => (true, false),
                ("C", -1, "N", 0, Some(1)) => (false, false),
                ("C", -1, "N", 0, Some(2)) if metal.contains_key(&end) => (false, false),
                ("C", -1, "N", 1, Some(2)) => (true, true),
                ("N", 0, "C", 0, Some(2)) => (false, true),
                _ => return None,
            };
            // A bridging CO still needs both C and O labels. Its axis
            // belongs to the entire bridge, never to just one metal.
            let terminal_metal = match metals.as_slice() {
                &[_] if metal.contains_key(&end) => None,
                &[id] => Some(id),
                [_, _] | [_, _, _] if paired => None,
                _ => return None,
            };
            Some(CarbonDonor {
                terminal_metal,
                donor,
                end,
                paired,
                substituted,
            })
        })
        .collect()
}

/// Formal charge pairs (C⁻, O⁺ or N⁺) on metal-bound CO and isocyanides.
pub(crate) fn carbon_donor_charge_pairs(doc: &Document) -> impl Iterator<Item = (u64, u64)> {
    groups(doc)
        .into_iter()
        .filter(|group| group.paired)
        .map(|group| (group.donor, group.end))
}

// A terminal N=C=S or N=C=O can be straightened without moving a branch.
fn terminal_heterocumulenes(doc: &Document) -> Vec<[u64; 3]> {
    if !doc.bonds.iter().any(|b| b.is_dative()) {
        return Vec::new();
    }
    let atoms: HashMap<_, _> = doc.atoms.iter().map(|a| (a.id, a)).collect();
    let mut links = HashMap::<u64, Vec<(u64, u8)>>::new();
    for b in &doc.bonds {
        links.entry(b.a).or_default().push((b.b, b.order));
        links.entry(b.b).or_default().push((b.a, b.order));
    }
    doc.bonds
        .iter()
        .filter(|b| b.is_dative())
        .filter_map(|b| {
            if !crate::joining::coordination_metal(atoms.get(&b.b)?)
                || atoms.get(&b.a)?.element != "N"
                || links.get(&b.a)?.len() != 2
            {
                return None;
            }
            let &(carbon, _) = links.get(&b.a)?.iter().find(|(_, order)| *order == 2)?;
            let &[(x, 2), (y, 2)] = links.get(&carbon)?.as_slice() else {
                return None;
            };
            let end = if x == b.a { y } else { x };
            (atoms.get(&carbon)?.element == "C"
                && matches!(atoms.get(&end)?.element.as_str(), "S" | "O")
                && links.get(&end)?.len() == 1)
                .then_some([b.a, carbon, end])
        })
        .collect()
}

pub(in crate::engine) fn label_carbon_donors(doc: &mut Document) {
    // Without a vertex a methylene between two metals, or a carbide
    // inside a cage, would look like one or more direct metal bonds.
    let metals: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a))
        .map(|a| a.id)
        .collect();
    if metals.is_empty() {
        return;
    }
    if metals.len() > 1 {
        let mut contacts = HashMap::<u64, usize>::new();
        let mut substituted = HashSet::new();
        for b in &doc.bonds {
            for (a, n) in [(b.a, b.b), (b.b, b.a)] {
                if metals.contains(&n) {
                    *contacts.entry(a).or_default() += 1;
                } else {
                    substituted.insert(a);
                }
            }
        }
        for atom in &mut doc.atoms {
            if atom.element == "C"
                && contacts.get(&atom.id).is_some_and(|&n| n >= 2)
                && !substituted.contains(&atom.id)
            {
                atom.display.carbons = Some(crate::atom_labels::Carbons::All);
            }
        }
    }
    // Consecutive double bonds share an axis. Without the internal C
    // labels a whole cumulene can look like a single double bond.
    // A third contact already gives the atom a visible vertex.
    let mut links = HashMap::<u64, (usize, usize)>::new();
    for b in &doc.bonds {
        for id in [b.a, b.b] {
            let (total, doubles) = links.entry(id).or_default();
            *total += 1;
            *doubles += usize::from(b.order == 2);
        }
    }
    links.retain(|_, counts| *counts == (2, 2));
    if !links.is_empty() {
        for id in crate::molecule_names::components(doc, metals)
            .into_iter()
            .flatten()
        {
            if links.contains_key(&id)
                && let Some(atom) = doc.atom_mut(id)
                && atom.element == "C"
            {
                atom.display.carbons = Some(crate::atom_labels::Carbons::All);
            }
        }
    }
    for group in groups(doc) {
        if let Some(c) = doc.atom_mut(group.donor)
            && c.element == "C"
        {
            c.display.carbons = Some(crate::atom_labels::Carbons::All);
            c.display.hide_charge = group.paired;
        }
        // CO and isocyanides have paired formal charges. A cyanide
        // ligand, the metal and any counterions must still be visible.
        if group.paired
            && let Some(o) = doc.atom_mut(group.end)
        {
            o.display.hide_charge = true;
        }
    }
}

/// Keep sp axes straight. A terminal heterocumulene may be bent at the
/// nitrogen, so keep its N–C direction rather than extending the metal ray.
pub(super) fn align(doc: &mut Document) {
    for [donor, carbon, end] in terminal_heterocumulenes(doc) {
        let (Some(n), Some(c)) = (doc.atom(donor), doc.atom(carbon)) else {
            continue;
        };
        let point = polar(
            c.position,
            doc.drawing_style.bond_length_world,
            heading(n.position, c.position),
        );
        if let Some(tip) = doc.atom_mut(end) {
            tip.position = point;
        }
    }
    let length = 0.8 * doc.drawing_style.bond_length_world + doc.drawing_style.font_size();
    for group in groups(doc) {
        let Some(metal) = group.terminal_metal else {
            continue;
        };
        let (Some(m), Some(donor)) = (doc.atom(metal), doc.atom(group.donor)) else {
            continue;
        };
        let angle = heading(m.position, donor.position);
        let reach = if donor.element == "N" {
            doc.drawing_style.bond_length_world
        } else {
            length
        };
        let point = polar(donor.position, reach, angle);
        if group.substituted {
            // Carry the substituent along the M–C≡N or M–N≡C axis. Extending a
            // crowded metal contact must not stretch the triple bond.
            // A tether to another coordination site fixes the arm in place.
            let Some(ligand) = super::ligands(doc, metal)
                .and_then(|ligands| ligands.into_iter().find(|l| l.donors == [group.donor]))
            else {
                continue;
            };
            if doc
                .atoms
                .iter()
                .any(|a| ligand.atoms.contains(&a.id) && crate::joining::coordination_metal(a))
            {
                continue;
            }
            let Some(end) = doc.atom(group.end).map(|a| a.position) else {
                continue;
            };
            let Some(r) = doc
                .bonds
                .iter()
                .find(|b| b.order == 1 && (b.a == group.end || b.b == group.end))
                .and_then(|b| doc.atom(if b.a == group.end { b.b } else { b.a }))
            else {
                continue;
            };
            let turn = (angle - heading(end, r.position)).to_degrees();
            for a in &mut doc.atoms {
                if a.id != group.donor && ligand.atoms.contains(&a.id) {
                    a.position = a
                        .position
                        .turned(end, turn)
                        .offset(point.x - end.x, point.y - end.y);
                }
            }
            continue;
        }
        if let Some(end) = doc.atom_mut(group.end) {
            end.position = point;
        }
    }
}
