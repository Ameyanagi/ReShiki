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

pub(crate) fn refine(state: &State, points: &mut [Point3], style: &DrawingStyle) -> Option<()> {
    if !state.graph.bonds.iter().any(|b| b.order == 5) {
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
            || !matches!(state.directions.get(i)?, Direction::None);
        bonds.get_mut(part)?.push((a, end, b.order, marked));
    }
    let mut changed = false;
    for (ids, edges) in parts.iter().zip(bonds) {
        if ids.len() > super::coordgen::MAX_ATOMS
            || !edges.iter().any(|edge| edge.2 == 5)
            || ids.iter().any(|&i| {
                state
                    .metadata
                    .atoms
                    .get(i)
                    .is_some_and(|m| m.chiral_tag != 0 || m.chiral_permutation.is_some())
            })
            || edges.iter().any(|edge| edge.3)
        {
            continue;
        }
        let mut doc = Document {
            drawing_style: style.clone(),
            ..Document::default()
        };
        for &i in ids {
            let atom = state.graph.atoms.get(i)?;
            let p = points.get(i)?;
            let position = Point::new(
                (p.x * WORLD_PER_DEPICT_UNIT) as f32,
                (-p.y * WORLD_PER_DEPICT_UNIT) as f32,
            );
            let id = doc.add_atom(
                ELEMENTS.get(usize::from(atom.atomic_number))?.symbol,
                position,
            );
            let a = doc.atom_mut(id)?;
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
            .map(|(a, b, order, _)| Bond::plain(a, b, order, "plain"))
            .collect();
        if super::coordination::layout(&mut doc) {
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
