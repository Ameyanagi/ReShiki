//! Structure matching for compound labels. No caption, layout or file-local
//! identifier is part of the key. Coordinates supply chemical stereo only.
use crate::{
    bonds::DATIVE,
    chemistry::{self, smiles, stereo_lint},
    document::Document,
    molecule_names,
};
use std::collections::HashSet;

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
    let whole = "Select one complete molecule for automatic matching.";
    let &seed = atoms.first().ok_or(whole)?;
    if illustration(doc, atoms) {
        return Err("Choose a Chemistry or Reference molecule to match labels.".into());
    }
    if atoms.len() > molecule_names::MAX_NAMING_ATOMS {
        return Err(format!(
            "Automatic matching supports up to {} atoms.",
            molecule_names::MAX_NAMING_ATOMS
        ));
    }
    let ids: HashSet<_> = atoms.iter().copied().collect();
    let component = molecule_names::component(doc, seed);
    if ids.len() != atoms.len()
        || component.len() != ids.len()
        || !component.iter().all(|id| ids.contains(id))
    {
        return Err(whole.into());
    }
    // A bond to a ring centre does not join the target atoms in the
    // ordinary bond graph. Never match the coordinated ring as a free ligand.
    if doc.atoms.iter().any(|a| {
        a.centroid.iter().any(|id| ids.contains(id))
            && doc.bonds.iter().any(|b| b.a == a.id || b.b == a.id)
    }) {
        return Err("Use a manual label for ring-centre contacts.".into());
    }
    if crate::generic::touches(doc, atoms) || crate::models3d::crystal::touches(doc, atoms) {
        return Err("Automatic matching requires a specific molecule with assigned bonds.".into());
    }

    // Keep the chemical graph without cloning unrelated pages, 3D models or
    // calculations. Remove reaction maps before perceiving equivalent ligands.
    let mut part = Document {
        version: doc.version,
        atoms: doc
            .atoms
            .iter()
            .filter(|a| ids.contains(&a.id))
            .cloned()
            .collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|b| ids.contains(&b.a))
            .cloned()
            .collect(),
        ..Document::default()
    };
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
    Ok(format!("{IDENTITY_PREFIX}{}", output.text))
}

#[cfg(test)]
mod tests;
