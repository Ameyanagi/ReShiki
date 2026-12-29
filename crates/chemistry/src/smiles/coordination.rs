//! Coordination tags in bond insertion order. Editable drawings retain the
//! ordered ligand IDs; a change of bond order must transform the permutation.
use super::{Graph, Metadata, chirality};
use crate::stereo::{allene, perception::State};

#[derive(Clone, Copy, Debug)]
pub enum Configuration {
    SquarePlanar = 6,
    TrigonalBipyramidal = 7,
    Octahedral = 8,
}

impl Configuration {
    pub fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            6 => Some(Self::SquarePlanar),
            7 => Some(Self::TrigonalBipyramidal),
            8 => Some(Self::Octahedral),
            _ => None,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::SquarePlanar => "SP",
            Self::TrigonalBipyramidal => "TB",
            Self::Octahedral => "OH",
        }
    }

    pub(super) fn degree(self) -> usize {
        match self {
            Self::SquarePlanar => 4,
            Self::TrigonalBipyramidal => 5,
            Self::Octahedral => 6,
        }
    }

    fn valid(self, degree: usize, permutation: u32) -> bool {
        let max = match self {
            Self::SquarePlanar => 3,
            Self::TrigonalBipyramidal => 20,
            Self::Octahedral => 30,
        };
        degree == self.degree() && (1..=max).contains(&permutation)
    }

    pub fn parse(winding: &str, degree: usize) -> Option<(Self, u32)> {
        let (symbol, number) = winding.split_at_checked(2)?;
        let class = match symbol {
            "SP" => Self::SquarePlanar,
            "TB" => Self::TrigonalBipyramidal,
            "OH" => Self::Octahedral,
            _ => return None,
        };
        let permutation = number.parse().ok()?;
        (class.valid(degree, permutation) && number == permutation.to_string())
            .then_some((class, permutation))
    }

    /// Each entry is the old ligand index of a ligand in the new order.
    pub fn reorder(self, permutation: u32, indices: &[usize]) -> Option<u32> {
        if !self.valid(indices.len(), permutation) {
            return None;
        }
        let original = [0, 1, 2, 3, 4, 5];
        chirality::output_permutation(
            self as u8,
            permutation,
            indices,
            original.get(..indices.len())?,
            false,
        )
        .ok()
    }
}

pub(super) fn centers(graph: &Graph, metadata: &Metadata) -> Vec<(usize, Configuration, usize)> {
    let mut centers = metadata
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, meta)| Configuration::from_tag(meta.chiral_tag).map(|class| (i, class)))
        .peekable();
    if centers.peek().is_none() {
        return Vec::new();
    }
    let mut degree = vec![0; graph.atoms.len()];
    for bond in &graph.bonds {
        for id in [bond.a, bond.b] {
            if let Some(count) = degree.get_mut(id) {
                *count += 1;
            }
        }
    }
    centers
        .map(|(i, class)| (i, class, degree.get(i).copied().unwrap_or(0)))
        .collect()
}

/// Only complete, specified coordination spheres have an unambiguous editable
/// representation. The drawing's enhanced groups support tetrahedra only.
pub(super) fn unsupported(state: &State) -> Vec<(usize, Configuration)> {
    centers(&state.graph, &state.metadata)
        .into_iter()
        .filter_map(|(i, class, degree)| {
            let permutation = state
                .metadata
                .atoms
                .get(i)
                .and_then(|a| a.chiral_permutation)
                .unwrap_or(0);
            (!class.valid(degree, permutation)
                || state
                    .graph
                    .atoms
                    .get(i)
                    .is_none_or(|a| a.explicit_hydrogens != 0)
                || state
                    .valences
                    .get(i)
                    .is_none_or(|v| v.implicit_hydrogens != 0))
            .then_some((i, class))
        })
        .collect()
}

pub fn drawing_stereo_supported(state: &State) -> bool {
    state.metadata.atoms.iter().enumerate().all(|(i, a)| {
        matches!(a.chiral_tag, 6..=8)
            || allene::supported(&state.graph, i, a.chiral_tag, a.chiral_permutation)
    }) && unsupported(state).is_empty()
        && !state
            .metadata
            .groups
            .iter()
            .flat_map(|g| &g.atoms)
            .any(|&i| {
                state
                    .metadata
                    .atoms
                    .get(i)
                    .is_some_and(|a| matches!(a.chiral_tag, 6..=8))
            })
}
