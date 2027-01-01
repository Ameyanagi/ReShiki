//! Translate only the coordinates of complete, unconstrained metal complexes.
//! The chemistry state stays authoritative for stereo, H counts and bond order.
use crate::{
    chemistry::{
        ELEMENTS,
        document::WORLD_PER_DEPICT_UNIT,
        kekulize::Direction,
        layout_refinement::molecule_components,
        stereo::{Point3, perception::State},
    },
    document::{Bond, Document, Point},
    style::DrawingStyle,
};

pub(crate) fn is_metal(state: &State, index: usize) -> bool {
    state
        .graph
        .atoms
        .get(index)
        .and_then(|atom| ELEMENTS.get(usize::from(atom.atomic_number)))
        .is_some_and(|e| crate::joining::coordination_metal_element(e.symbol))
}

pub(crate) fn refine(
    state: &State,
    points: &mut [Point3],
    style: &DrawingStyle,
    existing: Option<(&Document, &[u64])>,
) -> Option<()> {
    if !(0..state.graph.atoms.len()).any(|i| is_metal(state, i)) {
        return None;
    }
    let parts = molecule_components(state)?;
    // Keep the cost linear for salts and mixtures. The layout solver only
    // works on small complexes, never an unbounded structure or polymer.
    let mut local = vec![(0, 0); points.len()];
    let mut bonds = vec![Vec::new(); parts.len()];
    for (part, ids) in parts.iter().enumerate() {
        for (index, &i) in ids.iter().enumerate() {
            *local.get_mut(i)? = (part, index as u64 + 1);
        }
    }
    for (i, b) in state.graph.bonds.iter().enumerate() {
        let &(part, a) = local.get(b.a)?;
        let &(_, end) = local.get(b.b)?;
        let marked = state.metadata.bonds.get(i)?.stereo != 0
            || match state.directions.get(i)? {
                Direction::None => false,
                // Reading a drawing can generate up/down neighbours even
                // for Ru=C without an E/Z assignment. Any assigned double
                // bond still excludes the component via its stereo above.
                Direction::Up | Direction::Down => existing.is_none(),
                // Cleanup regenerates tetrahedral ligand wedges from the tag,
                // then verifies both identity and the new visual reading.
                // An import can instead restore the source bond display.
                Direction::Wedge | Direction::Hash => {
                    existing.is_none()
                        || !matches!(state.metadata.atoms.get(b.a)?.chiral_tag, 1 | 2)
                }
                _ => true,
            };
        bonds.get_mut(part)?.push((a, end, b.order, marked));
    }
    let mut changed = false;
    for (ids, edges) in parts.iter().zip(bonds) {
        if ids.len() > super::coordgen::MAX_ATOMS
            || edges.is_empty()
            || !ids.iter().any(|&i| is_metal(state, i))
            || edges.iter().any(|edge| edge.3)
        {
            continue;
        }
        let mut preserve_axes = false;
        let mut unsupported = false;
        for &i in ids {
            let meta = state.metadata.atoms.get(i)?;
            match meta.chiral_tag {
                0 if meta.chiral_permutation.is_none() => {}
                // Tetrahedral SMILES windings are authoritative. Wedges are
                // generated from them only *after* the fresh layout.
                1 | 2 if !is_metal(state, i) => {}
                6..=8 if is_metal(state, i) => preserve_axes = true,
                _ => unsupported = true,
            }
        }
        if unsupported {
            continue;
        }
        let mut doc = Document {
            drawing_style: style.clone(),
            ..Document::default()
        };
        if let Some((source, _)) = existing {
            doc.atom_labels.clone_from(&source.atom_labels);
        }
        let position = |p: &Point3| {
            Point::new(
                (p.x * WORLD_PER_DEPICT_UNIT) as f32,
                (-p.y * WORLD_PER_DEPICT_UNIT) as f32,
            )
        };
        let original = state.conformer.as_ref().filter(|c| !c.is_3d);
        let mut reference = std::collections::HashMap::new();
        for &i in ids {
            let atom = state.graph.atoms.get(i)?;
            let id = doc.add_atom(
                ELEMENTS.get(usize::from(atom.atomic_number))?.symbol,
                position(points.get(i)?),
            );
            if let Some(previous) = original {
                reference.insert(id, position(previous.positions.get(i)?));
            }
            let a = doc.atom_mut(id)?;
            if let Some((source, atom_ids)) = existing {
                a.display
                    .clone_from(&source.atom(*atom_ids.get(i)?)?.display);
            }
            a.charge = i32::from(atom.charge);
            a.aromatic = atom.aromatic;
            a.radical_electrons = atom.radical_electrons;
            a.isotope = u32::from(atom.isotope);
            a.explicit_h = u32::from(atom.explicit_hydrogens);
            a.no_implicit = atom.no_implicit;
            a.label_h = a.explicit_h + state.valences.get(i)?.implicit_hydrogens;
        }
        doc.bonds = edges
            .into_iter()
            .map(|(a, b, order, _)| {
                // These are provisional coordinates, never stereo input.
                // A folded chelate must not impose E/Z on its own redraw.
                let mut bond = Bond::plain(a, b, order, "plain");
                bond.stereo_authoritative = order == 2;
                bond
            })
            .collect();
        // Explicit radical carbons carry both a C and a spin label. At
        // ordinary spacing these can hide the C–N strokes of a carbene.
        // Use an absolute label clearance so cleanup never compounds it.
        let clearance = 1.85 * style.font_size();
        if clearance > style.bond_length_world
            && let Some(center) = doc.bonds.iter().filter(|b| b.is_dative()).find_map(|b| {
                let (a, metal) = (doc.atom(b.a)?, doc.atom(b.b)?);
                (a.element == "C"
                    && a.radical_electrons != 0
                    && crate::joining::coordination_metal(metal))
                .then_some(metal.position)
            })
        {
            let scale = clearance / style.bond_length_world;
            for atom in &mut doc.atoms {
                atom.position = center.lerp(atom.position, scale);
            }
            doc.drawing_style.bond_length_world = clearance;
        }
        // A two-atom fragment such as Cl–Au can lose almost the entire
        // stroke to its labels. It only needs more space on the same axis.
        let refined = if preserve_axes || ids.len() == 2 {
            super::coordination::extend_rays(&mut doc)
        } else {
            // Measure the same labels that the reader will see. Cleanup
            // keeps any explicit choices made since the initial import.
            if existing.is_none() {
                super::native_import::coordination_labels(&mut doc);
            }
            super::coordination::layout(&mut doc, original.map(|_| &reference))
        };
        if refined {
            for (&i, a) in ids.iter().zip(&doc.atoms) {
                let p = points.get_mut(i)?;
                p.x = f64::from(a.position.x) / WORLD_PER_DEPICT_UNIT;
                p.y = -f64::from(a.position.y) / WORLD_PER_DEPICT_UNIT;
            }
            changed = true;
        }
    }
    changed.then_some(())
}
