//! Materialize just the ordinary hydrogens contributed by H₂.
use super::{TsPlanError, prepare, side_drawing, side_molecules};
use crate::{
    chemistry::{document as chemistry, hydrogens, ranking, rings},
    document::{Atom, Document},
    reaction_mapping,
    reactions::Role,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydrogenAssignment {
    pub reactant_atom: u64,
    pub product_atom: u64,
    /// The heavy atom receiving hydrogen, by product drawing ID.
    pub product_site: u64,
    pub map: u32,
    /// True when the product H has an ID only in the calculation copy.
    pub implicit_product: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DihydrogenMapping {
    pub assignments: Vec<HydrogenAssignment>,
    /// Several H₂ molecules can form chemically different pairs of new bonds.
    pub ambiguous: bool,
}

/// Derive the H₂ correspondence after matching the heavy atoms. The returned
/// calculation copy contains all original IDs and retains all existing maps.
pub fn map_dihydrogen(
    doc: &Document,
    arrow: u64,
) -> Result<Option<(Document, DihydrogenMapping)>, TsPlanError> {
    let reaction = reaction_mapping::reaction(doc, arrow).map_err(|_| TsPlanError::NotReaction)?;
    if !reaction.ready() {
        return Err(TsPlanError::NotReaction);
    }
    if reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .any(|p| p.coefficient != 1)
    {
        return Ok(None);
    }
    let reactants = side_molecules(doc, &reaction.reactants)?;
    let donor_pairs: Vec<[u64; 2]> = reactants
        .iter()
        .filter(|atoms| is_dihydrogen(doc, atoms))
        .filter_map(|atoms| atoms.as_slice().try_into().ok())
        .collect();
    if donor_pairs.is_empty() {
        return Ok(None);
    }
    let left = side_drawing(doc, &reactants.into_iter().flatten().collect::<Vec<_>>())?;
    let products = side_molecules(doc, reaction.participants(Role::Product))?;
    let right = side_drawing(doc, &products.into_iter().flatten().collect::<Vec<_>>())?;
    let product_maps: BTreeMap<_, _> = right
        .atoms
        .iter()
        .filter(|atom| atom.map_num != 0)
        .map(|atom| (atom.map_num, atom))
        .collect();
    let mut pending = Vec::new();
    let mut assignments = Vec::new();
    for donor in donor_pairs.iter().flatten().filter_map(|id| doc.atom(*id)) {
        if let Some(product) = product_maps.get(&donor.map_num) {
            let Some(product_site) = terminal_site(&right, product) else {
                return Ok(None);
            };
            assignments.push(HydrogenAssignment {
                reactant_atom: donor.id,
                product_atom: product.id,
                product_site,
                map: donor.map_num,
                implicit_product: false,
            });
        } else {
            pending.push(donor);
        }
    }
    if pending.is_empty() {
        return Ok(Some((
            doc.clone(),
            DihydrogenMapping {
                assignments,
                ambiguous: false,
            },
        )));
    }
    let left_state = prepare(&left)?;
    let right_state = prepare(&right)?;
    let old_h = attached_counts(&left, &left_state)?;
    let new_h = attached_counts(&right, &right_state)?;
    if old_h.len() != new_h.len() || old_h.keys().ne(new_h.keys()) {
        return Ok(None);
    }
    let mut sites = Vec::new();
    for ((_, before), (_, after)) in old_h.values().zip(new_h.values()) {
        if before > after {
            return Ok(None);
        }
    }
    for ((_, before), &(site, after)) in old_h.values().zip(new_h.values()) {
        sites.extend(std::iter::repeat_n(site, after - before));
    }
    if sites.len() != pending.len() {
        return Ok(None);
    }
    let ambiguous = donor_pairs.len() > 1
        && pairing_is_ambiguous(&right_state, &sites, &donor_pairs, &assignments)?;
    let mut used: BTreeSet<_> = left
        .atoms
        .iter()
        .chain(&right.atoms)
        .map(|atom| atom.map_num)
        .collect();
    let mut candidate = doc.clone();
    for (donor, site) in pending.into_iter().zip(sites) {
        let map = if donor.map_num == 0 {
            let map = (1..=reaction_mapping::MAX_MAP)
                .find(|map| !used.contains(map))
                .ok_or_else(|| {
                    TsPlanError::Mismatch("No atom-map number is available for hydrogen".into())
                })?;
            used.insert(map);
            map
        } else {
            donor.map_num
        };
        let existing = right.atoms.iter().find(|atom| {
            atom.map_num == 0
                && terminal_site(&right, atom) == Some(site)
                && candidate
                    .atom(atom.id)
                    .is_some_and(|atom| atom.map_num == 0)
        });
        let (product_atom, implicit_product) = match existing {
            Some(atom) => (atom.id, false),
            None => (materialize(&mut candidate, arrow, site)?, true),
        };
        for id in [donor.id, product_atom] {
            if let Some(atom) = candidate.atom_mut(id) {
                atom.map_num = map;
            }
        }
        assignments.push(HydrogenAssignment {
            reactant_atom: donor.id,
            product_atom,
            product_site: site,
            map,
            implicit_product,
        });
    }
    Ok(Some((
        candidate,
        DihydrogenMapping {
            assignments,
            ambiguous,
        },
    )))
}

pub fn is_dihydrogen(doc: &Document, atoms: &[u64]) -> bool {
    let &[a, b] = atoms else {
        return false;
    };
    [a, b]
        .into_iter()
        .all(|id| doc.atom(id).is_some_and(ordinary_hydrogen))
        && doc
            .bond_between(a, b)
            .is_some_and(|(_, bond)| bond.order == 1)
}

fn ordinary_hydrogen(atom: &Atom) -> bool {
    atom.element == "H"
        && atom.isotope == 0
        && atom.charge == 0
        && atom.radical_electrons == 0
        && atom.explicit_h == 0
}

fn terminal_site(doc: &Document, atom: &Atom) -> Option<u64> {
    if !ordinary_hydrogen(atom) {
        return None;
    }
    let mut bonds = doc
        .bonds
        .iter()
        .filter(|bond| bond.a == atom.id || bond.b == atom.id);
    let bond = bonds.next()?;
    let parent = doc.atom(if bond.a == atom.id { bond.b } else { bond.a })?;
    (bond.order == 1 && bonds.next().is_none() && parent.element != "H").then_some(parent.id)
}

fn attached_counts(
    part: &Document,
    prepared: &chemistry::Molecule,
) -> Result<BTreeMap<u32, (u64, usize)>, TsPlanError> {
    let graph = chemistry::drawing_graph(part)
        .map_err(|error| TsPlanError::Unsupported(error.to_string()))?;
    let hydrogens = super::attached_hydrogens(&graph, prepared, |i| {
        part.atoms.get(i).is_some_and(|atom| atom.map_num != 0)
    });
    let mut counts = BTreeMap::new();
    for (atom, hydrogens) in part.atoms.iter().zip(hydrogens) {
        if atom.element == "H" {
            continue;
        }
        if atom.map_num == 0 {
            return Ok(BTreeMap::new());
        }
        let count = hydrogens
            .into_iter()
            .flatten()
            .filter(|&isotope| isotope == 0)
            .count();
        if counts.insert(atom.map_num, (atom.id, count)).is_some() {
            return Ok(BTreeMap::new());
        }
    }
    Ok(counts)
}

fn pairing_is_ambiguous(
    prepared: &chemistry::Molecule,
    sites: &[u64],
    donors: &[[u64; 2]],
    fixed: &[HydrogenAssignment],
) -> Result<bool, TsPlanError> {
    if sites.windows(2).all(|pair| pair.first() == pair.last()) {
        return Ok(false);
    }
    let ranks = site_ranks(prepared)?;
    let rank = |site| {
        ranks
            .get(&site)
            .copied()
            .ok_or(TsPlanError::UnmappedHydrogen)
    };
    let mut counts = BTreeMap::<_, usize>::new();
    for &site in sites {
        *counts.entry(rank(site)?).or_default() += 1;
    }
    if counts.len() < 2 {
        return Ok(false);
    }
    let fixed: BTreeMap<_, _> = fixed
        .iter()
        .map(|item| (item.reactant_atom, item.product_site))
        .collect();
    let mut open_pairs = 0;
    let mut pinned_partners = BTreeSet::new();
    for [a, b] in donors {
        match (fixed.get(a), fixed.get(b)) {
            (None, None) => open_pairs += 1,
            (Some(&site), None) | (None, Some(&site)) => {
                pinned_partners.insert(rank(site)?);
            }
            (Some(_), Some(_)) => {}
        }
    }
    // Swapping H between two molecules changes the site pairs only when
    // both the swapped sites and their unswapped partners differ in rank.
    if pinned_partners.len() > 1 {
        return Ok(true);
    }
    if open_pairs >= 2 && counts.values().all(|&count| sites.len() - count >= 2) {
        return Ok(true);
    }
    Ok(open_pairs > 0
        && pinned_partners.first().is_some_and(|partner| {
            counts.len() > 2
                || counts
                    .iter()
                    .any(|(class, &count)| class != partner && count > 1)
        }))
}

pub(super) fn site_ranks(
    prepared: &chemistry::Molecule,
) -> Result<BTreeMap<u64, u32>, TsPlanError> {
    let state = &prepared.state;
    // Normalize drawn and undrawn H before comparing site symmetry classes.
    let normalized = hydrogens::remove(&hydrogens::Input {
        graph: state.graph.clone(),
        metadata: state.metadata.clone(),
        directions: state.directions.clone(),
        unknown_atoms: crate::molecule_names::unknown_atom_units(state),
        annotations: Default::default(),
    })
    .map_err(|error| TsPlanError::Unsupported(error.to_string()))?;
    let rings = rings::fast(&normalized.graph).map_err(TsPlanError::Unsupported)?;
    let ranks = ranking::rank(
        &normalized.graph,
        &rings.atoms,
        &normalized.metadata,
        ranking::Options {
            break_ties: false,
            include_maps: false,
            ..Default::default()
        },
    )
    .map_err(TsPlanError::Unsupported)?;
    Ok(normalized
        .kept_atoms
        .iter()
        .zip(ranks)
        .filter_map(|(&index, rank)| Some((*prepared.ids.get(index)?, rank)))
        .collect())
}

fn materialize(doc: &mut Document, arrow: u64, site: u64) -> Result<u64, TsPlanError> {
    let parent = doc.atom_mut(site).ok_or(TsPlanError::UnmappedHydrogen)?;
    // An explicit H label consumes one count. Otherwise the new covalent
    // bond replaces one implicit H in the normal valence calculation.
    parent.explicit_h = parent.explicit_h.saturating_sub(1);
    let position = parent.position.offset(0., 18.);
    let id = doc.add_atom("H", position);
    doc.add_bond(site, id, 1, "plain");
    let participant = doc
        .reactions
        .iter_mut()
        .find(|reaction| reaction.arrow == arrow)
        .and_then(|reaction| {
            reaction
                .products
                .iter_mut()
                .find(|participant| participant.atoms.contains(&site))
        })
        .ok_or(TsPlanError::UnmappedHydrogen)?;
    participant.atoms.push(id);
    Ok(id)
}
