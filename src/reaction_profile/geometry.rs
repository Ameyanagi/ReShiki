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
