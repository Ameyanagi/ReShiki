//! Sparse initial inverse Hessian for a periodic L-BFGS step.
//!
//! Packwood et al. (2016) \[Packwood2016Contacts\] use an exponential
//! graph Laplacian. Inspired by Mones et al. (2018) \[Mones2018Preconditioners\],
//! here each edge has a larger stiffness along the bond.
//! This is a search metric only. Energy, forces and convergence still come
//! from the original model.

use crate::{ANGSTROM_PER_BOHR, linalg::dot};
use reshiki_periodic_pairs::{dual_basis, for_each_pair};

const SHIFT: f64 = 0.1;
const DIRECTIONAL: f64 = 0.9;

enum Coordinates {
    Fixed,
    SeparateStrain,
    Bulk(f64),
}

struct Bond {
    i: usize,
    j: usize,
    unit: [f64; 3],
    scaled_length: f64,
    transverse: f64,
    axial: f64,
}

/// Positive definite on the free Cartesian coordinates, including disconnected
/// components. Stored once per relaxation, independent of the MLIP neighbor list.
pub(super) struct CrystalMetric {
    reference: Vec<f64>,
    cell: [[f64; 3]; 3],
    rebuild_distance_sq: f64,
    bonds: Vec<Bond>,
    inverse_diagonal: Vec<f64>,
    pub mean_diagonal: f64,
    strain_floor: Option<f64>,
}

impl CrystalMetric {
    pub fn new(positions: &[f64], cell: [[f64; 3]; 3], free: &[usize]) -> Option<Self> {
        // Fixed-cell optimization packs only the free components, in bohr.
        let mut index = vec![free.len(); positions.len() / 3];
        for (site, xyz) in free.as_chunks::<3>().0.iter().enumerate() {
            index[xyz[0] / 3] = 3 * site;
        }
        Self::build(
            positions.as_chunks::<3>().0,
            cell,
            &index,
            free.len(),
            Coordinates::Fixed,
        )
    }

    pub fn variable(
        positions: &[[f64; 3]],
        cell: [[f64; 3]; 3],
        free: &[bool],
        bulk_scale: Option<f64>,
    ) -> Option<Self> {
        // Cell relaxation keeps zero force slots for frozen sites, in Å.
        let n = 3 * positions.len();
        let index: Vec<_> = free
            .iter()
            .enumerate()
            .map(|(i, &mobile)| if mobile { 3 * i } else { n })
            .collect();
        let mode = bulk_scale.map_or(Coordinates::SeparateStrain, Coordinates::Bulk);
        Self::build(positions, cell, &index, n, mode)
    }

    fn build(
        sites: &[[f64; 3]],
        cell: [[f64; 3]; 3],
        index: &[usize],
        n: usize,
        mode: Coordinates,
    ) -> Option<Self> {
        // Use a broader first shell with independent strain coordinates.
        let (cutoff, directional, decay, bulk_scale) = match mode {
            Coordinates::Fixed => (4.5 / ANGSTROM_PER_BOHR, DIRECTIONAL, 4., None),
            Coordinates::SeparateStrain => (4.5, 0.85, 3., None),
            Coordinates::Bulk(scale) => (4.5, DIRECTIONAL, 4., Some(scale)),
        };
        // Set the interaction range by the most isolated site's first shell.
        // Skip the metric for sparse inputs without a neighbor within 4.5 Å,
        // rather than extending the stencil across a vacuum region.
        let mut nearest = vec![f64::INFINITY; sites.len()];
        for_each_pair(sites, cell, cutoff, |i, j, v| {
            let r2 = dot(&v, &v);
            nearest[i] = nearest[i].min(r2);
            nearest[j] = nearest[j].min(r2);
        })
        .ok()?;
        if nearest.iter().any(|&r| !r.is_finite() || r <= 0.) {
            return None;
        }
        let r0 = nearest.into_iter().fold(0., f64::max).sqrt();

        // A fixed site maps to a shared zero vector after all active coordinates.
        // A free–fixed bond still contributes its full diagonal stiffness.
        let mut diagonal = vec![SHIFT; n];
        let mut strain_diagonal = [0.; 9];
        let mut endpoint_weights = 0.;
        let anchor = if bulk_scale.is_some() { n + 9 } else { n };
        let mut bonds = Vec::new();
        for_each_pair(sites, cell, (2. * r0).next_up(), |i, j, v| {
            let mobile = |site: usize| {
                if index[site] == n {
                    anchor
                } else {
                    index[site]
                }
            };
            let (i, j) = (mobile(i), mobile(j));
            if i == j && bulk_scale.is_none() {
                // Self-images and frozen pairs only respond to cell strain.
                return;
            }
            let r = dot(&v, &v).sqrt();
            let unit = v.map(|x| x / r);
            let weight = (decay * (1. - r / r0)).exp();
            // K = w [(1 − η) I + 3 η u uᵀ] has trace 3w and a nonzero
            // transverse stiffness even for a collinear neighborhood.
            let transverse = weight * (1. - directional);
            let axial = weight * 3. * directional;
            // The Jacobi preconditioner counts both ends even for a self-image.
            // This gives the same scaling in a primitive cell and in its repeats.
            for start in [i, j] {
                if start < n {
                    for k in 0..3 {
                        diagonal[start + k] += transverse + axial * unit[k] * unit[k];
                    }
                }
            }
            let scaled_length = bulk_scale.map_or(0., |scale| r / scale);
            if bulk_scale.is_some() {
                endpoint_weights += 2. * weight;
                for a in 0..3 {
                    for b in 0..3 {
                        // Derivative of sym(q) v / scale with respect to q_ab.
                        let mut e = [0.; 3];
                        e[b] += 0.5 * scaled_length * unit[a];
                        e[a] += 0.5 * scaled_length * unit[b];
                        strain_diagonal[3 * a + b] +=
                            transverse * dot(&e, &e) + axial * dot(&unit, &e).powi(2);
                    }
                }
            }
            bonds.push(Bond {
                i,
                j,
                unit,
                scaled_length,
                transverse,
                axial,
            });
        })
        .ok()?;
        if bonds.is_empty() {
            return None;
        }
        let mean_diagonal = if bulk_scale.is_some() {
            SHIFT + endpoint_weights / sites.len() as f64
        } else {
            let active = index.iter().filter(|&&i| i < n).count() * 3;
            (diagonal.iter().sum::<f64>() - SHIFT * (n - active) as f64) / active as f64
        };
        let strain_floor = bulk_scale.map(|_| 0.2 * mean_diagonal);
        if let Some(floor) = strain_floor {
            diagonal.extend(strain_diagonal.map(|x| x + floor));
        }
        Some(Self {
            reference: sites.as_flattened().to_vec(),
            cell,
            rebuild_distance_sq: 0.25 * r0 * r0,
            bonds,
            inverse_diagonal: diagonal.into_iter().map(f64::recip).collect(),
            mean_diagonal,
            strain_floor,
        })
    }

    pub fn stale(&self, positions: &[f64], cell: [[f64; 3]; 3]) -> bool {
        // Compare displacements in the current lattice. A distant periodic
        // image follows the same local motion as its central representative.
        let changing = cell != self.cell;
        let mut strain = [[0.; 3]; 3];
        if changing {
            // Transpose of A₀⁻¹(A − A₀), with lattice vectors stored as rows.
            let dual = dual_basis(self.cell).expect("metric has a nonsingular cell");
            for (k, row) in strain.iter_mut().enumerate() {
                for (a, x) in row.iter_mut().enumerate() {
                    for i in 0..3 {
                        *x += dual[i][a] * (cell[i][k] - self.cell[i][k]);
                    }
                }
            }
            // The Frobenius norm bounds relative bond deformation. At the
            // 2r₀ cutoff, 1/4 corresponds to the same r₀/2 rebuild distance.
            if dot(strain.as_flattened(), strain.as_flattened()) > 0.25 * 0.25 {
                return true;
            }
        }
        positions
            .as_chunks::<3>()
            .0
            .iter()
            .zip(self.reference.as_chunks::<3>().0)
            .any(|(x, old)| {
                let mut d: [f64; 3] = std::array::from_fn(|k| x[k] - old[k]);
                if changing {
                    for (v, row) in d.iter_mut().zip(&strain) {
                        *v -= dot(row, old);
                    }
                }
                dot(&d, &d) > self.rebuild_distance_sq
            })
    }

    fn apply(&self, step: &[f64], result: &mut [f64]) {
        for (out, &x) in result.iter_mut().zip(step) {
            *out = SHIFT * x;
        }
        let n = self.reference.len();
        let mut strain = [[0.; 3]; 3];
        let mut stress = [[0.; 3]; 3];
        if let Some(floor) = self.strain_floor {
            for a in 0..3 {
                for b in 0..3 {
                    let ab = n + 3 * a + b;
                    strain[a][b] = 0.5 * (step[ab] + step[n + 3 * b + a]);
                    result[ab] = floor * step[ab];
                }
            }
        }
        for &Bond {
            i,
            j,
            unit,
            scaled_length,
            transverse,
            axial,
        } in &self.bonds
        {
            // B maps an atom/strain step to the displacement of this
            // image bond. Apply Bᵀ K B without forming the dense Hessian.
            let mut d: [f64; 3] = std::array::from_fn(|k| step[j + k] - step[i + k]);
            if self.strain_floor.is_some() {
                for k in 0..3 {
                    d[k] += scaled_length * dot(&strain[k], &unit);
                }
            }
            let along = axial * dot(&d, &unit);
            for k in 0..3 {
                let f = transverse * d[k] + along * unit[k];
                if i != j {
                    result[i + k] -= f;
                    result[j + k] += f;
                }
                if self.strain_floor.is_some() {
                    for l in 0..3 {
                        stress[l][k] += scaled_length * unit[l] * f;
                    }
                }
            }
        }
        if self.strain_floor.is_some() {
            for a in 0..3 {
                for b in 0..3 {
                    result[n + 3 * a + b] += 0.5 * (stress[a][b] + stress[b][a]);
                }
            }
        }
    }

    /// Apply P⁻¹ by diagonally preconditioned conjugate gradients. A relative
    /// residual of 1e-4 suffices for a direction, and the fixed iteration limit
    /// keeps work per step linear in the number of bonds.
    pub fn solve(&self, rhs: &[f64]) -> Vec<f64> {
        let n = self.inverse_diagonal.len();
        let (rhs, strain) = rhs.split_at(n);
        let mut x = vec![0.; n];
        let mut residual = rhs.to_vec();
        let mut z: Vec<_> = rhs
            .iter()
            .zip(&self.inverse_diagonal)
            .map(|(a, b)| a * b)
            .collect();
        let mut rz = dot(&residual, &z);
        let threshold = rz * 1e-8;
        let mut direction = z.clone();
        direction.extend([0.; 3]); // zero displacement of fixed sites
        let mut product = vec![0.; n + 3];
        for _ in 0..72 {
            if rz <= threshold {
                break;
            }
            self.apply(&direction, &mut product);
            let alpha = rz / dot(&direction[..n], &product[..n]);
            for k in 0..n {
                x[k] += alpha * direction[k];
                residual[k] -= alpha * product[k];
                z[k] = residual[k] * self.inverse_diagonal[k];
            }
            let next = dot(&residual, &z);
            let beta = next / rz;
            for k in 0..n {
                direction[k] = z[k] + beta * direction[k];
            }
            rz = next;
        }
        // Any extra coordinates use a separate isotropic block (e.g. a
        // slab's in-plane strain lives in a different basis).
        x.extend(strain.iter().map(|f| f / self.mean_diagonal));
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_site_stiffness_includes_both_images_and_ignores_wrapping() {
        let cell = [[8., 0., 0.], [0., 18., 0.], [0., 0., 18.]];
        for x in [4., -4., 28.] {
            let points = [0., 0., 0., x, 0., 0.];
            let m = CrystalMetric::new(&points, cell, &[3, 4, 5]).unwrap();
            assert_eq!(m.bonds.len(), 2);
            let step = m.solve(&[1., 1., 0.]);
            let parallel = SHIFT + 2. * (1. + 2. * DIRECTIONAL);
            let transverse = SHIFT + 2. * (1. - DIRECTIONAL);
            assert!((step[0] - 1. / parallel).abs() < 1e-12);
            assert!((step[1] - 1. / transverse).abs() < 1e-12);
            assert_eq!(step[2], 0.);
            assert!(!m.stale(&[0., 0., 0., x, 1.9, 0.], cell));
            assert!(m.stale(&[0., 0., 0., x, 2.1, 0.], cell));
        }
    }

    #[test]
    fn inverse_is_a_descent_metric_on_a_skew_crystal_with_fixed_atoms() {
        let cell = [[10., 0., 0.], [-2.5, 9., 0.], [0., 3., 11.]];
        let positions = [0., 0., 0., 3., 1., -1., 0., 4., 2., 1., 2., 5.];
        let m = CrystalMetric::new(&positions, cell, &[0, 1, 2, 6, 7, 8, 9, 10, 11]).unwrap();
        let rhs = [-1., 3., 0.3, -0.5, 1., 0., -0.9, 0.7, 1.1];
        let mut x = m.solve(&rhs);
        assert!(dot(&x, &rhs) > 0.);
        x.extend([0.; 3]);
        let mut actual = [0.; 12];
        m.apply(&x, &mut actual);
        for (a, b) in actual.iter().zip(&rhs) {
            assert!((a - b).abs() < 1e-3);
        }
    }

    #[test]
    fn bulk_strain_and_atomic_response_are_invariant_under_repetition() {
        let cell = [[3.1, 0., 0.], [0.2, 3., 0.], [0.1, 0.3, 3.2]];
        for basis in [vec![[0.; 3]], vec![[0.; 3], [1.26, 0.91, 1.22]]] {
            let response = |copies: [usize; 3]| {
                let mut sites = vec![];
                let mut free = vec![];
                let mut rhs = vec![];
                for i in 0..copies[0] {
                    for j in 0..copies[1] {
                        for k in 0..copies[2] {
                            for (site, r) in basis.iter().enumerate() {
                                sites.push(std::array::from_fn(|a| {
                                    r[a] + i as f64 * cell[0][a]
                                        + j as f64 * cell[1][a]
                                        + k as f64 * cell[2][a]
                                }));
                                free.push(site != 0);
                                rhs.extend(if site == 0 { [0.; 3] } else { [0.4, -0.2, 0.1] });
                            }
                        }
                    }
                }
                let lattice = std::array::from_fn(|i| cell[i].map(|v| v * copies[i] as f64));
                let scale = 2. * (sites.len() as f64).sqrt();
                let metric = CrystalMetric::variable(&sites, lattice, &free, Some(scale)).unwrap();
                // At fixed stress the cell gradient is proportional to V / scale.
                rhs.extend([1., 0.2, 0., 0.2, -0.4, 0.1, 0., 0.1, 0.3].map(|v| v * scale));
                let mut step = metric.solve(&rhs);
                assert!(dot(&rhs, &step) > 0.);
                let (atoms, strain) = step.split_at_mut(3 * sites.len());
                for block in atoms.chunks_exact(3 * basis.len()) {
                    assert_eq!(&block[..3], &[0.; 3]);
                    for (x, y) in block.iter().zip(atoms.iter()) {
                        assert!((x - y).abs() < 1e-8);
                    }
                }
                let mut result = atoms[..3 * basis.len()].to_vec();
                result.extend(strain.iter().map(|x| x / scale));
                result
            };
            let primitive = response([1, 1, 1]);
            for copies in [[2, 1, 1], [2, 2, 2]] {
                for (x, y) in primitive.iter().zip(response(copies)) {
                    assert!((x - y).abs() < 1e-8, "{copies:?}: {x} vs {y}");
                }
            }
        }
    }

    #[test]
    fn rebuild_tracks_local_motion_independently_of_image_and_cell_length() {
        // In a long cell or a distant image, affine motion alone can exceed
        // half the nearest distance even at a few percent strain.
        let deform = |[x, y, z]: [f64; 3]| [1.05 * x + 0.02 * y, y, z];
        for copies in [1., 12.] {
            let cell = [[3. * copies, 0., 0.], [1., 4., 0.], [0., -1., 5.]];
            for image in [0., -10.] {
                let sites = [[0.; 3], [1.4 + image * cell[0][0], 0.1, 0.]];
                let metric = CrystalMetric::variable(&sites, cell, &[true; 2], Some(3.)).unwrap();
                let mut moved = sites.map(deform);
                assert!(!metric.stale(moved.as_flattened(), cell.map(deform)));
                moved[1][1] += 0.8;
                assert!(metric.stale(moved.as_flattened(), cell.map(deform)));
                let stretch = |v: [f64; 3]| v.map(|x| 1.3 * x);
                assert!(metric.stale(sites.map(stretch).as_flattened(), cell.map(stretch)));
            }
        }
    }

    #[test]
    fn bulk_mixed_block_is_the_adjoint_of_bond_stretch() {
        let cell = [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]];
        let sites = [[0.; 3], [1.5, 2., 0.]];
        let metric = CrystalMetric::variable(&sites, cell, &[false, true], Some(2.)).unwrap();
        assert_eq!(metric.bonds.len(), 1);
        let mut atom = [0.; 18];
        atom[3] = 1.;
        let mut shear = [0.; 18];
        shear[7] = 1.;
        let mut product = [0.; 18];
        metric.apply(&shear, &mut product);
        // sym(q) v / 2 = (0.5, 0.375, 0). The fixed site has no atomic row.
        let mixed = 0.5 * (1. - DIRECTIONAL) + 3. * DIRECTIONAL * 0.6 * 0.6;
        assert!((dot(&product, &atom) - mixed).abs() < 1e-12);
        assert_eq!(product[0], 0.);
        metric.apply(&atom, &mut product);
        assert!((dot(&product, &shear) - mixed).abs() < 1e-12);
        assert_eq!(product[7], product[9]);
    }

    #[test]
    fn no_artificial_spring_to_self_or_across_empty_space() {
        let sites = [0., 0., 0., 20., 0., 0.];
        for pitch in [5., 40.] {
            let cell = [[40., 0., 0.], [0., pitch, 0.], [0., 0., 40.]];
            assert!(CrystalMetric::new(&sites, cell, &[0, 1, 2, 3, 4, 5]).is_none());
        }
    }
}
