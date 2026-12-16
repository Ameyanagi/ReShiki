//! Structure matching for compound labels. No caption, layout or file-local
//! identifier is part of the key. Coordinates supply chemical stereo only.
use crate::{
    bonds::DATIVE,
    chemistry::{self, graph::Graph, smiles, stereo_lint},
    document::{Atom, Bond, Document},
    molecule_names,
};
use std::collections::{HashMap, HashSet};

/// Change this prefix when the meaning or serialization of a key changes.
pub const IDENTITY_PREFIX: &str = "v1:";

// A connected molecule has one purpose. Reference structures keep their
// chemistry and captions, whereas illustrations are artwork.
pub(super) fn illustration(doc: &Document, atoms: &[u64]) -> bool {
    atoms
        .first()
        .and_then(|&id| doc.atom(id))
        .is_some_and(|atom| !atom.purpose.is_chemical())
}

/// Opaque, canonical key for one entire connected component. A failure calls
/// for a manual label. Never use a common fallback key for rejected structures.
pub fn identity(doc: &Document, atoms: &[u64]) -> Result<String, String> {
    Matcher::new(doc).key(atoms)
}

struct Molecule<'a> {
    ids: Vec<u64>,
    atoms: Vec<&'a Atom>,
    bonds: Vec<&'a Bond>,
    key: Option<Result<String, String>>,
}

/// Borrow one immutable drawing for one numbering operation. No cached
/// identities survive edits, Undo, opening another file or switching tabs.
pub(super) struct Matcher<'a> {
    doc: &'a Document,
    molecules: Vec<Molecule<'a>>,
    owner: HashMap<u64, usize>,
    contacts: HashSet<u64>,
    crystal: HashSet<u64>,
    generic: bool,
    repeated: HashMap<Graph, String>,
}

impl<'a> Matcher<'a> {
    pub(super) fn new(doc: &'a Document) -> Self {
        let mut owner = HashMap::with_capacity(doc.atoms.len());
        let mut molecules: Vec<_> = molecule_names::components(doc, doc.atoms.iter().map(|a| a.id))
            .into_iter()
            .enumerate()
            .map(|(index, ids)| {
                owner.extend(ids.iter().map(|id| (*id, index)));
                Molecule {
                    atoms: Vec::with_capacity(ids.len()),
                    bonds: Vec::new(),
                    ids,
                    key: None,
                }
            })
            .collect();
        for atom in &doc.atoms {
            if let Some(part) = owner.get(&atom.id).and_then(|&i| molecules.get_mut(i)) {
                part.atoms.push(atom);
            }
        }
        for bond in &doc.bonds {
            if let Some(part) = owner.get(&bond.a).and_then(|&i| molecules.get_mut(i)) {
                part.bonds.push(bond);
            }
        }
        // A bonded centroid does not join the ring in the ordinary graph.
        let contacts = doc
            .atoms
            .iter()
            .filter(|a| {
                !a.centroid.is_empty() && doc.bonds.iter().any(|b| b.a == a.id || b.b == a.id)
            })
            .flat_map(|a| a.centroid.iter().copied())
            .collect();
        Self {
            doc,
            molecules,
            owner,
            contacts,
            crystal: crate::models3d::crystal::analysis_atoms(doc),
            generic: crate::generic::present(doc),
            repeated: HashMap::new(),
        }
    }

    pub(super) fn components(&self, seeds: impl Iterator<Item = u64>) -> Vec<Vec<u64>> {
        let mut selected = HashSet::new();
        seeds
            .filter_map(|id| self.owner.get(&id).copied())
            .filter(|i| selected.insert(*i))
            .filter_map(|i| self.molecules.get(i).map(|part| part.ids.clone()))
            .collect()
    }

    pub(super) fn key(&mut self, atoms: &[u64]) -> Result<String, String> {
        let whole = "Select one complete molecule for automatic matching.";
        let index = *atoms
            .first()
            .and_then(|id| self.owner.get(id))
            .ok_or(whole)?;
        let part = self.molecules.get_mut(index).ok_or(whole)?;
        // Existing links can arrive out of order or cover only part of a
        // changed component. Check membership even on a cache hit.
        if part.ids != atoms
            && (atoms.len() != part.ids.len()
                || !atoms.iter().all(|id| self.owner.get(id) == Some(&index))
                || atoms.iter().collect::<HashSet<_>>().len() != atoms.len())
        {
            return Err(whole.into());
        }
        if let Some(key) = &part.key {
            return key.clone();
        }
        if part.atoms.first().is_some_and(|a| !a.purpose.is_chemical()) {
            return Err("Choose a Chemistry or Reference molecule to match labels.".into());
        }
        if atoms.len() > molecule_names::MAX_NAMING_ATOMS {
            return Err(format!(
                "Automatic matching supports up to {} atoms.",
                molecule_names::MAX_NAMING_ATOMS
            ));
        }
        if atoms.iter().any(|id| self.contacts.contains(id)) {
            return Err("Use a manual label for ring-centre contacts.".into());
        }
        if self.generic && crate::generic::touches(self.doc, atoms)
            || atoms.iter().any(|id| self.crystal.contains(id))
        {
            return Err(
                "Automatic matching requires a specific molecule with assigned bonds.".into(),
            );
        }
        let drawing = Document {
            version: self.doc.version,
            atoms: part.atoms.iter().copied().cloned().collect(),
            bonds: part.bonds.iter().copied().cloned().collect(),
            ..Document::default()
        };
        let key = canonical(drawing, &mut self.repeated);
        part.key = Some(key.clone());
        key
    }
}

fn canonical(mut part: Document, repeated: &mut HashMap<Graph, String>) -> Result<String, String> {
    crate::atom_labels::clear_computed(&mut part);
    for a in &mut part.atoms {
        if a.element == "*" || a.display.variable.is_some() || a.singlet || a.stereo_group.is_some()
        {
            return Err(
                "Use a manual label for unspecified atoms, singlets or enhanced stereo.".into(),
            );
        }
        a.map_num = 0;
        a.map_origin = Default::default();
    }
    if part.bonds.len() > 4 * molecule_names::MAX_NAMING_ATOMS
        || part.bonds.iter().any(|b| !matches!(b.order, 1..=6))
    {
        return Err("This bonding pattern needs a manual label.".into());
    }
    // Graphs use dense local indices and directed edges. A hash hit
    // still compares the entire typed graph. Do not bypass any drawing
    // stereo, including E/Z that is implicit in the positions alone.
    let plain = part.atoms.iter().all(|a| a.stereo.is_none())
        && part
            .bonds
            .iter()
            .all(|b| !b.projection && !b.specifies_stereo());
    let input = plain
        .then(|| chemistry::document::drawing_graph(&part))
        .transpose()
        .map_err(|e| e.to_string())?;
    if let Some(key) = input.as_ref().and_then(|graph| repeated.get(graph)) {
        return Ok(key.clone());
    }
    let mut state = chemistry::document::prepare(&part)
        .map_err(|e| e.to_string())?
        .state;
    if molecule_names::has_unknown_wavy_bond(&part)
        || part
            .bonds
            .iter()
            .any(|b| b.stereo.as_deref() == Some("any"))
        || molecule_names::unknown_atom_units(&state).contains(&true)
        || state
            .metadata
            .bonds
            .iter()
            .any(|m| m.unknown_stereo || m.stereo == 1)
    {
        return Err("Use a manual label for explicitly unknown stereochemistry.".into());
    }
    // The reader only interprets its own finite set of bond tags. Refuse
    // imported or stale markings that would disappear during preparation.
    if part.bonds.iter().zip(&state.metadata.bonds).any(|(b, m)| {
        b.stereo.as_deref().is_some_and(|tag| {
            b.order != 2
                || !matches!(tag, "e" | "z" | "cis" | "trans")
                || !matches!(m.stereo, 2..=5)
        })
    }) {
        return Err("Use a manual label for unsupported bond stereochemistry.".into());
    }
    // A misplaced or conflicting wedge can leave the same perceived
    // stereo as an unmarked drawing. Plain unspecified units remain valid.
    if part.bonds.iter().any(stereo_lint::stereobond)
        && let Some(note) = stereo_lint::check(&part, false)
            .into_iter()
            .find(|n| n.kind != stereo_lint::Kind::Undefined)
    {
        return Err(format!(
            "Check stereochemistry before matching. {}",
            note.message
        ));
    }
    // Sanitization can turn an overvalent ordinary bond into a directed
    // dative or redistribute charges. Do not silently equate these drawings.
    if part
        .bonds
        .iter()
        .zip(&state.graph.bonds)
        .any(|(b, s)| (b.order == DATIVE) != (s.order == DATIVE))
        || part
            .atoms
            .iter()
            .zip(&state.graph.atoms)
            .any(|(a, s)| a.charge != i32::from(s.charge))
    {
        return Err("Check charges and coordination bonds before automatic matching.".into());
    }

    // An unmarked double bond can use its neighbors' coordinates for
    // stereochemistry. Decide before removing any explicit hydrogens.
    let reusable = input.filter(|_| !state.graph.bonds.iter().any(|b| b.order == 2));
    if state
        .graph
        .atoms
        .iter()
        .any(|a| a.atomic_number == 1 && a.isotope == 0)
    {
        // Only ordinary H can become a count on its parent. Retain isotopic
        // vertices and use the importer's stereo-aware permutation of ligands.
        for b in &state.graph.bonds {
            for atom in [b.a, b.b] {
                let a = state
                    .graph
                    .atoms
                    .get(atom)
                    .ok_or("Missing hydrogen bond endpoint.")?;
                if a.atomic_number == 1
                    && a.isotope == 0
                    && (b.order != 1 || a.charge != 0 || a.radical_electrons != 0)
                {
                    return Err("Use a manual label for nonstandard hydrogen bonding.".into());
                }
            }
        }
        let input = smiles::Prepared {
            dummy_labels: vec![None; state.graph.atoms.len()],
            state,
        };
        let (projected, _) = molecule_names::name_import_projection(&input)?;
        state = projected.state;
    }

    // The writer can pick a dative edge as an E/Z carrier, but its
    // arrow cannot also encode the slash direction of a single bond.
    let mut alkene_ends = HashSet::new();
    for (bond, meta) in state.graph.bonds.iter().zip(&state.metadata.bonds) {
        if matches!(meta.stereo, 2..=5) {
            alkene_ends.extend([bond.a, bond.b]);
        }
    }
    let mut encoded = molecule_names::encode_axis_markers(&state)
        .map_err(|_| "This stereochemistry needs a manual label.")?;
    // Private markers distinguish radical electron counts even if a valence
    // deficit is ambiguous in SMILES. Axis map values end in 4 or 8.
    for (atom, meta) in encoded.graph.atoms.iter().zip(&mut encoded.metadata.atoms) {
        if atom.radical_electrons != 0 {
            meta.map_number += 10 * i32::from(atom.radical_electrons);
            meta.map_present = true;
        }
    }
    // Canonical ranking treats coordination edges as undirected. Give
    // symmetric atoms a stable donor count above the axis/radical digits.
    for b in encoded.graph.bonds.iter().filter(|b| b.order == DATIVE) {
        if alkene_ends.contains(&b.a) || alkene_ends.contains(&b.b) {
            return Err("Use a manual label for coordinated double-bond stereo.".into());
        }
        let donor = encoded
            .metadata
            .atoms
            .get_mut(b.a)
            .ok_or("Missing donor.")?;
        donor.map_number += 100;
        donor.map_present = true;
    }
    let output = smiles::write::write(
        &encoded,
        smiles::write::Options {
            symbols: smiles::symbols::Options {
                all_hydrogens: true,
                all_bonds: true,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let key = format!("{IDENTITY_PREFIX}{}", output.text);
    if let Some(graph) = reusable {
        repeated.insert(graph, key.clone());
    }
    Ok(key)
}

#[cfg(test)]
mod tests;
