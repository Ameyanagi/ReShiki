//! Repeated supercells can have many copies of exactly the same input.
//! Work in the model's original Cartesian axes. Never bin a distance,
//! infer a space group or assume a site is equivalent after rotation.
use super::{Input, Readback, neighborhood, pair};
use std::collections::{HashMap, hash_map::Entry};

pub(crate) struct RepeatedSites {
    pub input: Input,
    nodes: Vec<usize>,
    edges: Vec<usize>,
}

impl Input {
    pub(crate) fn repeated_sites(&self) -> Option<RepeatedSites> {
        let n = self.nodes.len();
        // Small cells are cheap. Keep independently batched cells separate.
        if n < 32 || self.spans.len() != 1 {
            return None;
        }
        let mut groups = HashMap::new();
        let mut nodes = Vec::with_capacity(n);
        let mut edges = vec![0; self.edges.len()];
        let mut centers = Vec::new();
        let mut slots = Vec::new();
        let mut offsets = vec![0];
        let mut order = Vec::new();
        for (i, &species) in self.nodes.iter().enumerate() {
            let [_, first, count, _] = self.tokens[i];
            let start = first as usize - n;
            order.clear();
            for e in start..start + count as usize - 1 {
                let [x, y, z, _] = self.edges[e];
                // Signed zeros describe the same displacement. Otherwise
                // require identical FP32 components, including near cutoff.
                let v = [x, y, z].map(|a| if a == 0. { 0 } else { a.to_bits() });
                order.push(((v, self.nodes[self.neighbors[e] as usize]), e));
            }
            order.sort_unstable_by_key(|&(key, _)| key);
            if order.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return None;
            }
            let row: Vec<_> = order.iter().map(|&(key, _)| key).collect();
            let class = match groups.entry((species, row)) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    // Stop early on disordered structures, including MD.
                    if centers.len() == n / 2 {
                        return None;
                    }
                    let class = centers.len();
                    entry.insert(class);
                    centers.push(species);
                    slots.extend(order.iter().map(|&(_, e)| e));
                    offsets.push(slots.len());
                    class
                }
            };
            nodes.push(class);
            for (k, &(_, e)) in order.iter().enumerate() {
                edges[e] = offsets[class] + k;
            }
        }

        // Matching local features alone is insufficient. Each slot must
        // always reach the same neighbor class AND the same reverse slot.
        // This makes the full graph a covering of the smaller graph, so
        // the forward pass and its adjoint both lift one copy at a time.
        let mut reverse = vec![usize::MAX; slots.len()];
        for &pair in &self.pairs {
            let [a, b] = pair.map(|e| edges[e as usize]);
            if a == b
                || (reverse[a] != usize::MAX && reverse[a] != b)
                || (reverse[b] != usize::MAX && reverse[b] != a)
            {
                return None;
            }
            reverse[a] = b;
            reverse[b] = a;
        }
        let m = centers.len();
        let mut tokens = vec![[0; 4]; m];
        let mut scores = 0;
        for (i, range) in offsets.windows(2).enumerate() {
            neighborhood(
                &mut tokens,
                &mut scores,
                i,
                m + range[0],
                range[1] - range[0],
            );
        }
        let mut cutoff = vec![1.; m];
        cutoff.extend(slots.iter().map(|&e| self.cutoff[n + e]));
        let mut pairs = Vec::with_capacity(slots.len() / 2);
        let mut directions = vec![0; slots.len()];
        for (a, b) in reverse.into_iter().enumerate() {
            if a < b {
                pair(&mut pairs, &mut directions, a, b);
            }
        }
        let input = Input {
            nodes: centers,
            edges: slots.iter().map(|&e| self.edges[e]).collect(),
            neighbors: slots
                .iter()
                .map(|&e| nodes[self.neighbors[e] as usize] as u32)
                .collect(),
            pairs,
            directions,
            tokens,
            cutoff,
            scores,
            // Only the original input is used to reduce values to cell totals.
            spans: vec![],
        };
        Some(RepeatedSites {
            input,
            nodes,
            edges,
        })
    }
}

impl RepeatedSites {
    pub fn expand<'a>(&self, mut result: Readback<'a>) -> Readback<'a> {
        // Every original edge contributes once to the original endpoints
        // and virial, even if its endpoints share a representative.
        result.node = self
            .nodes
            .iter()
            .map(|&i| result.node[i])
            .collect::<Vec<_>>()
            .into();
        result.edge = self
            .edges
            .iter()
            .map(|&e| result.edge[e])
            .collect::<Vec<_>>()
            .into();
        if !result.vector_grad.is_empty() {
            let mut vectors = Vec::with_capacity(4 * self.edges.len());
            for &e in &self.edges {
                vectors.extend_from_slice(&result.vector_grad[4 * e..4 * e + 4]);
            }
            result.vector_grad = vectors.into();
            result.log_cutoff_grad = self
                .edges
                .iter()
                .map(|&e| result.log_cutoff_grad[e])
                .collect::<Vec<_>>()
                .into();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use crate::{Device, Frame, Input, Model, input::Composition};

    const CELL: [[f64; 3]; 3] = [[70., 4., 0.], [0., 12., 0.], [0., 0., 12.]];

    fn chain() -> ([u8; 32], [[f64; 3]; 32]) {
        // A tilted binary chain. Same-species neighbors are in the
        // cutoff taper. Shuffle the cells and unwrap one of the atoms.
        let mut numbers = [0; 32];
        let mut positions = [[0.; 3]; 32];
        for i in 0..32 {
            let j = (i * 11) % 32;
            let cell = (j / 2) as f64;
            let center = [4.375 * cell, 0.25 * cell, 0.];
            let offset = if j % 2 == 0 {
                [0.; 3]
            } else {
                [1.5, 0.625, 0.25]
            };
            numbers[i] = if j % 2 == 0 { 79 } else { 46 };
            positions[i] = std::array::from_fn(|k| center[k] + offset[k]);
        }
        positions[5][1] -= 12.;
        (numbers, positions)
    }

    #[test]
    fn reuse_requires_matching_species_displacements_and_reverse_neighbors() {
        let composition = Composition {
            species: std::array::from_fn(|i| i as i32),
            baseline: [0.; 89],
            scale: 1.,
        };
        let (mut numbers, mut positions) = chain();
        let make = |numbers: &[u8], positions: &[[f64; 3]]| {
            Input::new(
                &[Frame {
                    numbers,
                    positions,
                    cell: CELL,
                }],
                &composition,
            )
            .unwrap()
        };
        let data = make(&numbers, &positions);
        let reduced = data.repeated_sites().unwrap();
        assert_eq!(reduced.input.nodes.len(), 2);
        assert_eq!(reduced.input.edges.len() * 16, data.edges.len());
        numbers[16] = 14;
        assert!(make(&numbers, &positions).repeated_sites().is_none());
        numbers[16] = 79;
        positions[0][0] += 1e-5;
        assert!(make(&numbers, &positions).repeated_sites().is_none());
    }

    #[test]
    fn identical_first_shells_cannot_hide_distinct_next_shells() {
        let composition = Composition {
            species: std::array::from_fn(|i| i as i32),
            baseline: [0.; 89],
            scale: 1.,
        };
        // A-B-C and A-B-D. A sees the same B, but B has different neighbors.
        let numbers = [79, 46, 14, 79, 46, 32].repeat(6);
        let positions: Vec<_> = (0..numbers.len())
            .map(|i| [(i % 3) as f64 * 3., (i / 3) as f64 * 10., 0.])
            .collect();
        let frame = Frame {
            numbers: &numbers,
            positions: &positions,
            cell: [[15., 0., 0.], [0., 120., 0.], [0., 0., 12.]],
        };
        let input = Input::new(&[frame], &composition).unwrap();
        assert!(input.repeated_sites().is_none());
    }

    #[test]
    #[ignore = "requires RESHIKI_PET_MODEL"]
    fn lifting_reproduces_every_force_and_stress_component() {
        let (numbers, positions) = chain();
        let frame = Frame {
            numbers: &numbers,
            positions: &positions,
            cell: CELL,
        };
        for device in [
            Device::Cpu,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Device::Metal,
        ] {
            let mut model =
                Model::load(std::env::var_os("RESHIKI_PET_MODEL").unwrap(), device).unwrap();
            let energy = model.energies(&[frame]).unwrap()[0];
            let reduced = model.evaluate(frame).unwrap();
            assert_eq!(model.scheduled_sites(), 2);
            model.set_site_reuse(false);
            let full = model.evaluate(frame).unwrap();
            assert_eq!(model.scheduled_sites(), 32);
            assert_eq!(reduced.forces_ev_per_ang.len(), numbers.len());
            for e in [energy, reduced.energy_ev] {
                assert!((full.energy_ev - e).abs() / (numbers.len() as f64) < 1e-5);
            }
            for (a, b) in full
                .forces_ev_per_ang
                .iter()
                .flatten()
                .zip(reduced.forces_ev_per_ang.iter().flatten())
            {
                assert!((a - b).abs() < 1e-4, "{a} vs {b}");
            }
            for (a, b) in full
                .stress_gpa
                .iter()
                .flatten()
                .zip(reduced.stress_gpa.iter().flatten())
            {
                assert!((a - b).abs() < 0.003, "{a} vs {b}");
            }
        }
    }
}
