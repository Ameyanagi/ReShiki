//! Crossing and rim rules for closed, spatial, trivalent components.
use crate::{
    document::Document,
    polygon::{closed_edges, convex_hull},
    scene::graph::Graph,
};
use std::collections::HashSet;

const MIN_DEPTH_RATIO: f32 = 0.18;

#[derive(Default)]
pub(crate) struct Cages {
    bonds: Vec<Option<CageBond>>,
}

#[derive(Clone, Copy)]
struct CageBond {
    component: u64,
    outward: Option<f32>,
}

impl Cages {
    pub(crate) fn new(doc: &Document, graph: &Graph<'_>) -> Self {
        let mut result = Self::default();
        let mut visited = HashSet::new();
        let depth_threshold = doc.drawing_style.bond_length_world * MIN_DEPTH_RATIO;
        for seed in &doc.atoms {
            if graph.degree(seed.id) < 3 || !graph.atom_visible(seed.id) || !visited.insert(seed.id)
            {
                continue;
            }
            let mut pending = vec![seed.id];
            let mut points = Vec::new();
            let mut bonds = Vec::new();
            let mut closed = true;
            let (mut near, mut far) = (seed.depth, seed.depth);
            while let Some(id) = pending.pop() {
                let Some(atom) = graph.atom(id) else {
                    continue;
                };
                points.push((atom.position, id));
                near = near.max(atom.depth);
                far = far.min(atom.depth);
                let mut degree = 0;
                for (index, bond) in graph.bonds(id) {
                    let other = if bond.a == id { bond.b } else { bond.a };
                    if other == id
                        || !bond.is_covalent()
                        || !graph.bond_visible(id, other)
                        || graph.atom(other).is_none_or(|a| !a.centroid.is_empty())
                    {
                        continue;
                    }
                    degree += 1;
                    if id < other {
                        bonds.push(index);
                    }
                    if visited.insert(other) {
                        pending.push(other);
                    }
                }
                closed &= degree == 3 && atom.centroid.is_empty();
            }
            if !closed || points.len() < 4 || near - far < depth_threshold {
                continue;
            }
            let hull = convex_hull(&mut points);
            if hull.len() < 3 {
                continue;
            }
            result.bonds.resize(doc.bonds.len(), None);
            let epsilon = doc.drawing_style.bond_length_world.max(1.) * 0.0001;
            for index in bonds {
                if let Some(slot) = result.bonds.get_mut(index)
                    && let Some((a, b)) = graph.ends(index)
                {
                    let outward = closed_edges(&hull).find_map(|((p, _), (q, _))| {
                        let on_edge = crate::graphics::segment_distance(a, p, q) <= epsilon
                            && crate::graphics::segment_distance(b, p, q) <= epsilon;
                        let parallel = (q.x - p.x) * (b.x - a.x) + (q.y - p.y) * (b.y - a.y);
                        on_edge.then_some(-parallel.signum())
                    });
                    *slot = Some(CageBond {
                        component: seed.id,
                        outward,
                    });
                }
            }
        }
        result
    }

    /// An outline is in front of the interior of its own projected cage.
    /// Separate molecules keep their explicit layer and depth ordering.
    pub(super) fn outlines(&self, a: usize, b: usize) -> (bool, bool) {
        self.bond(a)
            .zip(self.bond(b))
            .filter(|(a, b)| a.component == b.component)
            .map_or((false, false), |(a, b)| {
                (a.outward.is_some(), b.outward.is_some())
            })
    }

    pub(super) fn outline_component(&self, bond: usize) -> Option<u64> {
        self.bond(bond)
            .filter(|bond| bond.outward.is_some())
            .map(|bond| bond.component)
    }

    pub(super) fn outward(&self, index: usize) -> Option<f32> {
        self.bond(index)?.outward
    }

    pub(crate) fn contains(&self, index: usize) -> bool {
        self.bond(index).is_some()
    }

    fn bond(&self, index: usize) -> Option<CageBond> {
        self.bonds.get(index).copied().flatten()
    }
}
