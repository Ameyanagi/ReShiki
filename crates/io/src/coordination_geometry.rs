//! Recognize depiction-only wedge/hash bonds at coordination centers.
use crate::document::{Bond, Document};
use std::collections::{HashMap, HashSet};

/// Capture the centers before CDXML import replaces the generated bonds.
/// CDXML drops the assignment, but five or six neighbors (e.g.
/// trigonal bipyramidal P) still rule out tetrahedral wedge perception.
pub(crate) fn frame_bonds(document: &Document) -> impl Fn(&Bond) -> bool + use<> {
    let mut degree = HashMap::<u64, usize>::new();
    for bond in document
        .bonds
        .iter()
        .filter(|b| b.is_covalent() || b.is_dative())
    {
        for id in [bond.a, bond.b] {
            *degree.entry(id).or_default() += 1;
        }
    }
    let centers: HashSet<_> = document
        .atoms
        .iter()
        .filter(|a| match &a.stereo {
            Some(stereo) => stereo.coordination().is_some(),
            None => {
                crate::joining::coordination_metal(a) || matches!(degree.get(&a.id), Some(5 | 6))
            }
        })
        .map(|a| a.id)
        .collect();
    move |bond| {
        bond.order == 1
            && matches!(bond.display.as_str(), "wedge" | "hash")
            && centers.contains(&bond.a)
    }
}
