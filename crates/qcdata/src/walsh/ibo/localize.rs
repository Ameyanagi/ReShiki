//! Fourth-power intrinsic bond localization in the xTB valence space.
use crate::Error;
use faer::{Mat, Side};

/// Use the actual xTB AO basis (including its polarization shells) as the
/// reference. Both basis projections in Knizia (JCTC 2013, Eq. 1) are then
/// identities, so the depolarized occupied projector equals the occupied
/// projector. The unorthogonalized IAOs are the original AOs. Symmetric
/// orthogonalization gives A = S⁻¹ᐟ² and the IAO amplitudes Aᵀ S C = S¹ᐟ² C.
/// This is a basis-specific valence population analysis. xTB's omitted core
/// electrons have neither coefficient rows nor IAO populations.
pub(super) struct IaoBasis {
    root: Mat<f64>,
    pub inverse_root: Mat<f64>,
}

impl IaoBasis {
    pub fn new(overlap: &[f64], n: usize) -> Result<Self, Error> {
        let metric = Mat::from_fn(n, n, |i, j| overlap[i * n + j]);
        let eigen = metric
            .self_adjoint_eigen(Side::Lower)
            .map_err(|_| Error::Invalid("Could not diagonalize the AO overlap".into()))?;
        let s = eigen.S().column_vector();
        if (0..n).any(|i| !s[i].is_finite() || s[i] <= 1e-9 * s[n - 1]) {
            return Err(Error::Invalid(
                "Linearly dependent xTB reference basis".into(),
            ));
        }
        let u = eigen.U();
        let root = Mat::from_fn(n, n, |i, j| u[(i, j)] * s[j].sqrt()) * u.transpose();
        let inverse_root = Mat::from_fn(n, n, |i, j| u[(i, j)] / s[j].sqrt()) * u.transpose();
        Ok(Self { root, inverse_root })
    }

    pub fn occupied(&self, coefficients: &[f32], rows: &[usize]) -> Result<Mat<f64>, Error> {
        let n = self.root.nrows();
        let ao = Mat::from_fn(n, rows.len(), |i, j| {
            f64::from(coefficients[rows[j] * n + i])
        });
        let amps = &self.root * ao;
        // Remove accumulated f32/overlap roundoff inside the occupied space.
        // The polar factor preserves its span. A large correction would mean
        // the supplied coefficients and metric describe different bases.
        let svd = amps
            .thin_svd()
            .map_err(|_| Error::Invalid("Invalid occupied space".into()))?;
        if (0..rows.len()).any(|i| (svd.S()[i] - 1.).abs() > 0.01) {
            return Err(Error::Invalid(
                "Occupied rows do not fit the AO overlap metric".into(),
            ));
        }
        Ok(svd.U() * svd.V().transpose())
    }
}

/// Diagonalize a fixed atom/shell-weighted operator in the occupied space.
/// This seed is invariant to rotations, sign flips and permutations of the
/// canonical MOs, and preserves sigma/pi symmetry in planar molecules.
/// Complete unresolved eigenspaces using pivoted projections of individual
/// IAOs (atom/AO order breaks otherwise physically undetermined ties).
pub(super) fn seed(occupied: &Mat<f64>, shells: &[crate::Shell]) -> Result<Mat<f64>, Error> {
    let weights: Vec<_> = shells
        .iter()
        .enumerate()
        .flat_map(|(i, shell)| {
            // Golden-angle sampling distinguishes consecutive shells without
            // privileging a laboratory Cartesian axis.
            const GOLDEN_ANGLE: f64 = 2.399_963_229_728_653;
            let weight = ((i + 1) as f64 * GOLDEN_ANGLE).cos();
            std::iter::repeat_n(weight, shell.n_functions())
        })
        .collect();
    let weighted = Mat::from_fn(occupied.nrows(), occupied.ncols(), |i, j| {
        weights[i] * occupied[(i, j)]
    });
    let op = occupied.transpose() * weighted;
    let eig = op
        .self_adjoint_eigen(Side::Lower)
        .map_err(|_| Error::Invalid("Could not seed IBOs".into()))?;
    let mut basis = occupied * eig.U();
    let mut first = 0;
    while first < basis.ncols() {
        let mut end = first + 1;
        while end < basis.ncols() && eig.S()[end] - eig.S()[first] < 1e-7 {
            end += 1;
        }
        if end > first + 1 {
            let block = basis.as_ref().subcols(first, end - first);
            let mut residual = block.transpose().to_owned();
            let mut rotation = Mat::zeros(end - first, end - first);
            for j in 0..rotation.ncols() {
                let mut pivot = 0;
                for i in 1..residual.ncols() {
                    if residual.col(i).squared_norm_l2()
                        > residual.col(pivot).squared_norm_l2() + 1e-8
                    {
                        pivot = i;
                    }
                }
                let norm = residual.col(pivot).norm_l2();
                for i in 0..rotation.nrows() {
                    rotation[(i, j)] = residual[(i, pivot)] / norm;
                }
                let v = rotation.col(j);
                let remaining = &residual - v * (v.transpose() * &residual);
                residual = remaining;
            }
            let resolved = block * rotation;
            basis
                .as_mut()
                .subcols_mut(first, end - first)
                .copy_from(&resolved);
        }
        first = end;
    }
    Ok(basis)
}

#[derive(Clone, Copy, Default)]
struct Harmonics {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
}

impl Harmonics {
    // The pair populations after a rotation are m ± (x cos 2θ + y sin 2θ).
    // Their fourth powers sum to const + a cos z + b sin z + c cos 2z
    // + d sin 2z, z = 4θ. All atoms share the same four harmonics.
    fn add(&mut self, left: f64, right: f64, cross: f64) {
        let m = (left + right) * 0.5;
        let x = (left - right) * 0.5;
        let k = (x * x + cross * cross) * 0.5;
        let h = (x * x - cross * cross) * 0.5;
        let t = x * cross;
        self.a += (12. * m * m + 4. * k) * h;
        self.b += (12. * m * m + 4. * k) * t;
        self.c += h * h - t * t;
        self.d += 2. * h * t;
    }

    fn value(self, z: f64) -> f64 {
        let (s, c) = z.sin_cos();
        self.a * c + self.b * s + self.c * (c * c - s * s) + self.d * 2. * s * c
    }

    fn best(self) -> (f64, f64) {
        use std::f64::consts::{PI, TAU};
        const N: usize = 12;
        let step = TAU / N as f64;
        let grid: [f64; N] = std::array::from_fn(|i| self.value(step * i as f64));
        let mut best = (0., grid[0]);
        for i in 0..N {
            if grid[i] <= grid[(i + N - 1) % N] || grid[i] < grid[(i + 1) % N] {
                continue;
            }
            let mut z = i as f64 * step;
            let (mut lo, mut hi) = (z - step, z + step);
            // Safeguarded Newton refinement of each bracketed peak.
            for _ in 0..30 {
                let (s, c) = z.sin_cos();
                let (s2, c2) = (2. * s * c, c * c - s * s);
                let slope = -self.a * s + self.b * c - 2. * self.c * s2 + 2. * self.d * c2;
                let curvature = -self.a * c - self.b * s - 4. * self.c * c2 - 4. * self.d * s2;
                if slope.abs() < 1e-15 {
                    break;
                }
                if slope > 0. {
                    lo = z;
                } else {
                    hi = z;
                }
                let next = z - slope / curvature;
                z = if curvature < 0. && next > lo && next < hi {
                    next
                } else {
                    (lo + hi) * 0.5
                };
            }
            let value = self.value(z);
            if value > best.1 {
                best = ((z + PI).rem_euclid(TAU) - PI, value);
            }
        }
        (best.0 * 0.25, best.1 - grid[0])
    }
}

pub(super) fn jacobi(
    amps: &mut Mat<f64>,
    ao_atom: &[usize],
    atoms: usize,
    canceled: &impl Fn() -> bool,
) -> Result<(), Error> {
    let mut populations = vec![[0.; 3]; atoms];
    for _ in 0..200 {
        let mut gain = 0.;
        for j in 1..amps.ncols() {
            super::super::tracking::stopped(canceled)?;
            for i in 0..j {
                populations.fill([0.; 3]);
                for (k, &a) in ao_atom.iter().enumerate() {
                    let (u, v) = (amps[(k, i)], amps[(k, j)]);
                    populations[a][0] += u * u;
                    populations[a][1] += v * v;
                    populations[a][2] += u * v;
                }
                let mut terms = Harmonics::default();
                for &[u, v, w] in &populations {
                    terms.add(u, v, w);
                }
                let (angle, delta) = terms.best();
                if delta < 1e-14 {
                    continue;
                }
                let (s, c) = angle.sin_cos();
                for k in 0..amps.nrows() {
                    let (u, v) = (amps[(k, i)], amps[(k, j)]);
                    amps[(k, i)] = c * u + s * v;
                    amps[(k, j)] = c * v - s * u;
                }
                gain += delta;
            }
        }
        if gain < 1e-10 {
            return Ok(());
        }
    }
    Err(Error::Invalid(
        "IBO localization did not converge in 200 sweeps".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotated_pair_reaches_the_fourth_power_maximum() {
        let (s, c) = 0.314_f64.sin_cos();
        let mut x = faer::mat![[c, s], [-s, c]];
        jacobi(&mut x, &[0, 1], 2, &|| false).unwrap();
        let value: f64 = (0..2)
            .flat_map(|i| (0..2).map(move |j| (i, j)))
            .map(|ij| x[ij].powi(8))
            .sum();
        assert!((value - 2.).abs() < 1e-11);
    }
    #[test]
    fn reference_iaos_are_metric_orthonormal() {
        let s = faer::mat![[1., 0.3], [0.3, 1.]];
        let a = IaoBasis::new(&[1., 0.3, 0.3, 1.], 2).unwrap();
        assert!(
            (a.inverse_root.transpose() * s * &a.inverse_root - Mat::<f64>::identity(2, 2))
                .norm_l2()
                < 1e-12
        );
    }
}
