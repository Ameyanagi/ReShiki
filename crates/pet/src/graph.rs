//! Fully periodic PET graph, with Cartesian vectors in Å and row lattice vectors.

pub const CUTOFF: f64 = 4.5;

/// Sizes of disconnected groups of sites in the PET interaction graph,
/// largest first. Treat periodic copies as one site. This tests the model's
/// range, not chemical bonding or the dimensionality of the crystal.
/// Only used on final geometries, outside the inference loop.
pub fn component_sizes(positions: &[[f64; 3]], cell: [[f64; 3]; 3]) -> Result<Vec<usize>, String> {
    let mut parent = (0..positions.len()).collect::<Vec<_>>();
    let mut size = vec![1; positions.len()];
    reshiki_periodic_pairs::for_each_pair(positions, cell, CUTOFF, |mut i, mut j, _| {
        while i != parent[i] {
            i = parent[i];
        }
        while j != parent[j] {
            j = parent[j];
        }
        if i != j {
            if size[i] < size[j] {
                std::mem::swap(&mut i, &mut j);
            }
            parent[j] = i;
            size[i] += size[j];
            size[j] = 0;
        }
    })?;
    size.retain(|&n| n != 0);
    size.sort_unstable_by(|a, b| b.cmp(a));
    Ok(size)
}

pub(crate) struct Graph {
    pub offsets: Vec<u32>,
    pub neighbors: Vec<u32>,
    pub reverse: Vec<u32>,
    pub vectors: Vec<[f32; 3]>,
}

impl Graph {
    pub(crate) fn new(positions: &[[f64; 3]], cell: [[f64; 3]; 3]) -> Result<Self, String> {
        let n = positions.len();
        let mut pairs = Vec::new();
        let mut offsets = vec![0u32; n + 1];
        reshiki_periodic_pairs::for_each_pair(positions, cell, CUTOFF, |i, j, v| {
            pairs.push((i as u32, j as u32, v.map(|x| x as f32)));
            offsets[i + 1] += 1;
            offsets[j + 1] += 1;
        })?;

        // Scatter both directions together into contiguous center rows. For
        // self-images, the two increments consume distinct slots in one row.
        for i in 0..n {
            offsets[i + 1] += offsets[i];
        }
        let mut cursor = offsets[..n].to_vec();
        let edges = pairs.len() * 2;
        let mut neighbors = vec![0; edges];
        let mut reverse = vec![0; edges];
        let mut vectors = vec![[0.; 3]; edges];
        for (i, j, v) in pairs {
            let e = cursor[i as usize] as usize;
            cursor[i as usize] += 1;
            let r = cursor[j as usize] as usize;
            cursor[j as usize] += 1;
            neighbors[e] = j;
            neighbors[r] = i;
            reverse[e] = r as u32;
            reverse[r] = e as u32;
            vectors[e] = v;
            vectors[r] = v.map(|x| -x);
        }
        Ok(Self {
            offsets,
            neighbors,
            reverse,
            vectors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_include_periodic_edges_but_never_join_across_the_cutoff() {
        let cell = [[3., 0., 0.], [0., 12., 0.], [0., 0., 24.]];
        let mut sites = [
            [0., 0., 0.],
            [0., 0., 23.],
            [0., 0., 4.5],
            [0., 0., 6.],
            [0., 0., 8.],
        ];
        // The first pair is joined through z. The short x repeat generates
        // multiple images of some edges and self-images.
        assert_eq!(component_sizes(&sites, cell).unwrap(), [3, 2]);
        sites[2][2] = 4.49;
        assert_eq!(component_sizes(&sites, cell).unwrap(), [5]);
    }

    #[test]
    fn triclinic_unwrapped_vectors_and_reverse_indices() {
        // The same two physical sites, before and after independent lattice
        // translations. The third site is isolated across several empty bins.
        let cell = [[12., 0., 0.], [5., 11., 0.], [-2., 1., -17.]];
        let positions = [[0., 0., 0.], [11., 0.5, 0.], [1., 2., 8.]];
        let mut shifted = positions;
        for k in 0..3 {
            shifted[0][k] += 37. * cell[0][k] - 48. * cell[1][k];
            shifted[1][k] += 94. * cell[2][k] + cell[1][k];
        }
        for p in [positions, shifted] {
            let g = Graph::new(&p, cell).unwrap();
            assert_eq!(g.offsets, [0, 1, 2, 2]);
            assert_eq!(g.neighbors, [1, 0]);
            assert_eq!(g.vectors, [[-1., 0.5, 0.], [1., -0.5, 0.]]);
            assert_eq!(g.reverse, [1, 0]);
        }
    }

    #[test]
    fn long_cell_vectors_round_only_after_subtracting_the_positions() {
        let cell = [[12., 0., 0.], [0., 12., 0.], [0., 0., 128.3176264432239]];
        for offset in [0., 256.] {
            let positions = [[0., 0., offset + 126.5348], [0., 0., offset + 0.3812]];
            let graph = Graph::new(&positions, cell).unwrap();
            let z = (0.3812 - 126.5348 + cell[2][2]) as f32;
            assert_eq!(graph.vectors, [[0., 0., z], [0., 0., -z]]);
        }
    }

    #[test]
    fn thin_skew_cell_includes_distant_shifts_and_pairs_self_images() {
        // Only multiples of b - a contribute. The ±36 images are exactly
        // at the cutoff. The origin itself must not appear.
        let cell = [[10., 0., 0.], [10., 0.125, 0.], [0., 0., 10.]];
        let g = Graph::new(&[[0.; 3]], cell).unwrap();
        assert_eq!(g.offsets, [0, 70]);
        assert_eq!(g.neighbors, [0; 70]);
        for (e, &r) in g.reverse.iter().enumerate() {
            assert_ne!(e, r as usize);
            assert_eq!(g.reverse[r as usize], e as u32);
            assert_eq!(g.vectors[r as usize], g.vectors[e].map(|x| -x));
        }
        for i in 1..=35 {
            assert!(g.vectors.contains(&[0., i as f32 / 8., 0.]));
        }
    }

    #[test]
    fn cutoff_applies_before_rounding_and_keeps_each_image() {
        let cell = [[8., 0., 0.], [0., 9., 0.], [0., 0., 9.]];
        let build = |x| Graph::new(&[[0.; 3], [x, 0., 0.]], cell).unwrap();
        let at = build(CUTOFF);
        assert_eq!(at.offsets, [0, 1, 2]);
        assert_eq!(at.vectors[0], [-3.5, 0., 0.]);
        let below = build(CUTOFF - 1e-9);
        assert_eq!(below.offsets, [0, 2, 4]);
        assert_eq!(below.neighbors, [1, 1, 0, 0]);
        for e in 0..2 {
            let r = below.reverse[e] as usize;
            assert!((2..4).contains(&r));
            assert_eq!(below.vectors[r], below.vectors[e].map(|x| -x));
        }
    }

    #[test]
    fn rejects_bad_geometry_and_excessive_image_search() {
        let p = [[0.; 3]];
        assert!(Graph::new(&p, [[1.; 3]; 3]).is_err());
        let cell = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        assert!(Graph::new(&[[f64::NAN; 3]], cell).is_err());
        assert!(Graph::new(&p, cell.map(|row| row.map(|x| x * 1e-3))).is_err());
    }
}
