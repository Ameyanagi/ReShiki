//! Geometry and bonds shared by arrow profiles and path thumbnails.

use crate::document::Document;
use crate::graphics::EnergyProfileGeometry;
use crate::qcdata::{CalcResult, Frame};
use crate::xtb_data::ts::saved_search;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BondChanges {
    pub forming: Vec<[usize; 2]>,
    pub breaking: Vec<[usize; 2]>,
}

/// Planned changes have already been put in the arrow direction by the
/// search worker. Legacy results fall back to their saved endpoint graphs.
pub fn bond_changes(result: &CalcResult, reactant: &Frame, product: &Frame) -> BondChanges {
    let count = reactant.numbers.len();
    if reactant.numbers != product.numbers {
        return BondChanges::default();
    }
    if let Some(search) = saved_search(result)
        && (!search.forming_bonds.is_empty() || !search.breaking_bonds.is_empty())
    {
        let valid = |pairs: &[[usize; 2]]| {
            pairs
                .iter()
                .copied()
                .filter(|&[a, b]| a < count && b < count && a != b)
                .map(|[a, b]| [a.min(b), a.max(b)])
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        return BondChanges {
            forming: valid(&search.forming_bonds),
            breaking: valid(&search.breaking_bonds),
        };
    }
    endpoint_changes(reactant, product)
}

pub fn endpoint_changes(reactant: &Frame, product: &Frame) -> BondChanges {
    if reactant.numbers != product.numbers {
        return BondChanges::default();
    }
    let (Some(reactant), Some(product)) = (bonds(reactant), bonds(product)) else {
        return BondChanges::default();
    };
    let reactant: BTreeSet<_> = reactant.into_iter().collect();
    let product: BTreeSet<_> = product.into_iter().collect();
    BondChanges {
        forming: product.difference(&reactant).copied().collect(),
        breaking: reactant.difference(&product).copied().collect(),
    }
}

pub fn bonds(frame: &Frame) -> Option<Vec<[usize; 2]>> {
    let positions: Vec<_> = frame
        .positions_angstrom
        .iter()
        .flatten()
        .map(|value| value / reshiki_optimize::ANGSTROM_PER_BOHR)
        .collect();
    reshiki_optimize::ts::bonds(&frame.numbers, &positions)
        .ok()
        .map(|pairs| pairs.into_iter().map(|(a, b)| [a, b]).collect())
}

pub fn stable_bonds(reactant: &[[usize; 2]], product: &[[usize; 2]]) -> Vec<[usize; 2]> {
    reactant
        .iter()
        .chain(product)
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Keep the same view and changing bonds as the Path thumbnails in vector
/// figures. Save the geometry without drawing atom references.
pub(super) fn profile_geometry(
    doc: &Document,
    result: &CalcResult,
) -> Option<([EnergyProfileGeometry; 3], [f32; 4])> {
    let ends = result.endpoints?;
    let [r, ts, p] = [ends.reactant, result.frame, ends.product]
        .map(|hash| doc.science.frame(&hash).map(AsRef::as_ref));
    let (r, ts, p) = (r?, ts?, p?);
    profile_geometry_from_frames(result, r, ts, p)
}

/// The scheme worker retains its own frames until results are stored on the
/// drawing. Use the same model construction for those detached results.
pub fn profile_geometry_from_frames(
    result: &CalcResult,
    r: &Frame,
    ts: &Frame,
    p: &Frame,
) -> Option<([EnergyProfileGeometry; 3], [f32; 4])> {
    if r.numbers != ts.numbers || r.numbers != p.numbers {
        return None;
    }
    let points: Vec<_> = ts
        .positions_angstrom
        .iter()
        .map(|xyz| xyz.map(|n| n as f32))
        .collect();
    let rotation = crate::models3d::initial_rotation(&points);
    let (rb, pb) = (bonds(r)?, bonds(p)?);
    let changes = bond_changes(result, r, p);
    let geometry = |frame: &Frame, bonds, changes: BondChanges| {
        let mut frame = frame.clone();
        frame.drawing_atoms.clear();
        EnergyProfileGeometry {
            frame,
            bonds,
            forming: changes.forming,
            breaking: changes.breaking,
        }
    };
    let tb = stable_bonds(&rb, &pb);
    Some((
        [
            geometry(r, rb, BondChanges::default()),
            geometry(ts, tb, changes),
            geometry(p, pb, BondChanges::default()),
        ],
        rotation,
    ))
}

/// Optimized species from an energy-only run have independent coordinates.
/// Arrange them side by side while retaining their separate bond graphs.
pub fn profile_side(frames: &[&Frame]) -> Option<EnergyProfileGeometry> {
    let mut geometry = EnergyProfileGeometry {
        frame: Frame {
            numbers: vec![],
            positions_angstrom: vec![],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        },
        bonds: vec![],
        forming: vec![],
        breaking: vec![],
    };
    let mut x = 0.;
    for &frame in frames {
        let offset = geometry.frame.numbers.len();
        let positions = &frame.positions_angstrom;
        let [left, right] = positions
            .iter()
            .map(|p| [p[0], p[0]])
            .reduce(|[left, right], [x, _]| [left.min(x), right.max(x)])?;
        geometry.frame.charge = geometry.frame.charge.checked_add(frame.charge)?;
        geometry.frame.multiplicity = geometry
            .frame
            .multiplicity
            .checked_add(frame.multiplicity - 1)?;
        let n = positions.len() as f64;
        let [y, z] = positions
            .iter()
            .fold([0., 0.], |[y, z], p| [y + p[1] / n, z + p[2] / n]);
        geometry.frame.numbers.extend_from_slice(&frame.numbers);
        geometry.frame.positions_angstrom.extend(
            positions
                .iter()
                .map(|p| [p[0] + x - left, p[1] - y, p[2] - z]),
        );
        geometry.bonds.extend(
            bonds(frame)?
                .into_iter()
                .map(|pair| pair.map(|i| i + offset)),
        );
        x += right - left + 2.5;
    }
    geometry.validate().ok()?;
    Some(geometry)
}
