//! Atom-ordered 2D coordinates from COSMolKit's Rust port of CoordGen.
//! The detached graph is only a layout input. ReShiki keeps the original
//! chemistry, stereo, atom IDs and bond display, including dative arrows.
use super::native_import::chain_layout::Layout;
use crate::chemistry::{
    layout_refinement,
    stereo::{Point3, perception::State},
};
use cosmolkit_depict::{Compute2DCoordinatesParams, Coordinate2DBackend, compute_2d_coordinates};
use cosmolkit_model::{
    Atom, AtomId, AtomSpec, Bond, BondId, BondOrder, BondSpec, BondStereo, Element,
    MoleculeProperties, TopologyBlock,
};
use std::collections::HashSet;

const MACROCYCLE: usize = 12;
/// The minimizer runs synchronously on the web. Large cyclic peptides
/// can take seconds even after the ring search has a good shape.
pub(super) const MAX_ATOMS: usize = 128;

mod symmetry;

struct Porphyrin {
    axis: (usize, usize),
    atoms: HashSet<usize>,
}

/// Four pyrrolic nitrogens alternate with groups of three carbons around
/// the inner ring of a porphyrin.
/// The aza bridges in phthalocyanine distinguish it from this pattern.
fn porphyrin(state: &State, ring: &[usize]) -> Option<Porphyrin> {
    if ring.len() != 16 {
        return None;
    }
    let first = ring.iter().take(4).position(|&i| {
        state
            .graph
            .atoms
            .get(i)
            .is_some_and(|a| a.atomic_number == 7)
    })?;
    let mut atoms: HashSet<_> = ring.iter().copied().collect();
    for (k, &i) in ring.iter().enumerate() {
        let number = state.graph.atoms.get(i)?.atomic_number;
        if k % 4 == first {
            if number != 7 {
                return None;
            }
            let pyrrole = state
                .rings
                .atoms
                .iter()
                .find(|r| r.len() == 5 && r.contains(&i))?;
            atoms.extend(pyrrole);
        } else if number != 6 {
            return None;
        }
    }
    Some(Porphyrin {
        axis: (*ring.get(first)?, *ring.get(first + 8)?),
        atoms,
    })
}

fn automatic(state: &State, ring: &[usize]) -> bool {
    if ring.len() < MACROCYCLE {
        return false;
    }
    let Some(core) = porphyrin(state, ring) else {
        return true;
    };
    // Straightening pendant rings can tilt the core again. Keep the Native
    // template for substituted porphyrins, but let CoordGen align porphine.
    let hydrogen = |i: usize| {
        state
            .graph
            .atoms
            .get(i)
            .is_some_and(|a| a.atomic_number == 1)
    };
    state.graph.bonds.iter().all(|bond| {
        core.atoms.contains(&bond.a) == core.atoms.contains(&bond.b)
            || hydrogen(bond.a)
            || hydrogen(bond.b)
    })
}

pub(super) fn use_automatically(state: &State) -> bool {
    state.rings.atoms.iter().any(|ring| automatic(state, ring))
}

/// A fresh import can contain a mixture. Generate the macrocycles separately
/// so counterions and unrelated molecules retain the native layout.
pub(super) fn on_import(
    state: &State,
    native: impl FnOnce(&[bool]) -> Result<Layout, crate::chemistry::depict::Error>,
) -> Result<Layout, crate::chemistry::depict::Error> {
    if !crate::chemistry::document::refine() {
        return native(&[]);
    }
    let selected: HashSet<_> = state
        .rings
        .atoms
        .iter()
        .filter(|ring| automatic(state, ring))
        .filter_map(|ring| ring.first().copied())
        .collect();
    if selected.is_empty() {
        return native(&[]);
    }
    let Some(components) = layout_refinement::molecule_components(state) else {
        return native(&[]);
    };
    // Packing places isolated atoms from scratch, including counterions.
    let molecules = components.iter().filter(|atoms| atoms.len() > 1).count();
    let mut candidates = Vec::new();
    for atoms in components {
        if atoms.iter().any(|i| selected.contains(i))
            && let Some(points) = generate(state, &atoms, 1.5)
        {
            if atoms.len() == state.graph.atoms.len() {
                return Ok(Layout {
                    positions: points,
                    warnings: Vec::new(),
                });
            }
            candidates.push((atoms, points));
        }
    }
    if candidates.is_empty() {
        return native(&[]);
    }
    let mut layout = if candidates.len() == molecules {
        Layout {
            positions: vec![Point3::default(); state.graph.atoms.len()],
            warnings: Vec::new(),
        }
    } else {
        // A stretched or crowded native trial of a molecule we will replace
        // must not veto a good template for one we keep (e.g. a substituted porphyrin).
        let mut placed = vec![false; state.graph.atoms.len()];
        for (atoms, _) in &candidates {
            for &atom in atoms {
                if let Some(slot) = placed.get_mut(atom) {
                    *slot = true;
                }
            }
        }
        native(&placed)?
    };
    for (atoms, points) in candidates {
        for (atom, point) in atoms.into_iter().zip(points) {
            if let Some(position) = layout.positions.get_mut(atom) {
                *position = point;
            }
        }
    }
    Ok(layout)
}

/// One connected component, in increasing source atom order. A single atom
/// needs no layout. CoordGen has no work budget, so leave oversized inputs
/// with the bounded native solver.
pub(super) fn generate(state: &State, indices: &[usize], length: f64) -> Option<Vec<Point3>> {
    if !(2..=MAX_ATOMS).contains(&indices.len()) {
        return None;
    }
    let mut atoms = Vec::with_capacity(indices.len());
    for &index in indices {
        let atom = state.graph.atoms.get(index)?;
        let element = Element::from_atomic_number(atom.atomic_number)?;
        atoms.push(Atom::from_spec(
            AtomId::new(atoms.len()),
            AtomSpec::new(element).with_formal_charge(atom.charge),
        ));
    }
    let local = |index| indices.binary_search(&index).ok().map(AtomId::new);
    let mut bonds = Vec::new();
    for (bond, meta) in state.graph.bonds.iter().zip(&state.metadata.bonds) {
        let Some(a) = local(bond.a) else { continue };
        let b = local(bond.b)?;
        // CoordGen lays out aromatic and coordination bonds as single edges.
        // No conversion is written back to the molecule.
        let order = match bond.order {
            0 => BondOrder::Zero,
            1 | 4 | 5 => BondOrder::Single,
            2 => BondOrder::Double,
            3 => BondOrder::Triple,
            _ => return None,
        };
        let mut spec = BondSpec::new(a, b, order);
        if order == BondOrder::Double && matches!(meta.stereo, 2..=5) {
            let [left, right] = meta.stereo_atoms.as_slice() else {
                return None;
            };
            spec = spec
                .with_stereo(BondStereo::from_rdkit_code(meta.stereo.into())?)
                .with_stereo_atoms(local(*left)?, local(*right)?);
        }
        bonds.push(Bond::from_spec(BondId::new(bonds.len()), spec));
    }
    let topology = TopologyBlock::try_from_parts(atoms, bonds, vec![], vec![]).ok()?;
    let params = Compute2DCoordinatesParams {
        backend: Coordinate2DBackend::CoordGen,
        ..Default::default()
    };
    let conformer =
        compute_2d_coordinates(&topology, &MoleculeProperties::default(), &params).ok()?;
    let points = conformer.coordinates();
    // CoordGen's default unit is one bond. Rings with an odd number of atoms
    // can have slightly different edge lengths. Normalize the median, as in Clean up.
    let mut lengths = Vec::with_capacity(topology.bonds.len());
    for bond in &topology.bonds {
        let a = points.get(bond.begin().index())?;
        let b = points.get(bond.end().index())?;
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let distance = dx.hypot(dy);
        if !distance.is_finite() || distance < 1e-6 {
            return None;
        }
        lengths.push(distance);
        // Reject a layout whose visible E/Z geometry contradicts the input.
        if let [left, right] = bond.stereo_atom_references() {
            let side = |p: &[f64; 2]| dx * (p[1] - a[1]) - dy * (p[0] - a[0]);
            let product = side(points.get(left.index())?) * side(points.get(right.index())?);
            if product.abs() < 1e-8
                || (product > 0.) != matches!(bond.stereo(), BondStereo::Z | BondStereo::Cis)
            {
                return None;
            }
        }
    }
    let scale = length / crate::chemistry::cleanup::median(&mut lengths)?;
    let positions: Vec<_> = points
        .iter()
        .map(|&[x, y]| Point3 {
            x: x * scale,
            y: y * scale,
            z: 0.,
        })
        .collect();
    Some(symmetry::refined(state, indices, &positions, length).unwrap_or(positions))
}
