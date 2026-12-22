//! Fourth-power Pipek–Mezey localization on Löwdin populations of the xTB valence basis.
use super::dense::{Eigen, Matrix};
use crate::Error;

/// Use the actual xTB AO basis (including its polarization shells) as the
/// reference. Both basis projections in Knizia (JCTC 2013, Eq. 1) are then
/// identities, so the depolarized occupied projector equals the occupied
/// projector. The unorthogonalized IAOs are the original AOs. Symmetric
/// orthogonalization gives A = S⁻¹ᐟ² and the IAO amplitudes Aᵀ S C = S¹ᐟ² C.
/// This is a basis-specific valence population analysis. xTB's omitted core
/// electrons have neither coefficient rows nor IAO populations.
pub(super) struct IaoBasis {
    root: Matrix,
    pub inverse_root: Matrix,
}

impl IaoBasis {
    pub fn new(overlap: &[f64], n: usize) -> Result<Self, Error> {
        let metric = Matrix::from_fn(n, n, |i, j| overlap[i * n + j]);
        let eigen = Eigen::symmetric(metric)?;
        if eigen.values[0] <= 1e-9 * eigen.values[n - 1] {
            return Err(Error::Invalid(
                "Linearly dependent xTB reference basis".into(),
            ));
        }
        let root = eigen.recompose(f64::sqrt);
        let inverse_root = eigen.recompose(|x| 1. / x.sqrt());
        Ok(Self { root, inverse_root })
    }

    pub fn occupied(&self, coefficients: &[f32], rows: &[usize]) -> Result<Matrix, Error> {
        let n = self.root.nrows();
        let ao = Matrix::from_fn(n, rows.len(), |i, j| {
            f64::from(coefficients[rows[j] * n + i])
        });
        let amps = self.root.mul(&ao);
        // Remove accumulated f32/overlap roundoff inside the occupied space.
        // The polar factor preserves its span. A large correction would mean
        // the supplied coefficients and metric describe different bases.
        let gram = Eigen::symmetric(amps.transpose().mul(&amps))?;
        if gram
            .values
            .iter()
            .any(|&v| !(0.99_f64.powi(2)..=1.01_f64.powi(2)).contains(&v))
        {
            return Err(Error::Invalid(
                "Occupied rows do not fit the AO overlap metric".into(),
            ));
        }
        Ok(amps.mul(&gram.recompose(|x| 1. / x.sqrt())))
    }
}

/// Diagonalize a fixed atom/shell-weighted operator in the occupied space.
/// This seed is invariant to rotations, sign flips and permutations of the
/// canonical MOs, and preserves sigma/pi symmetry in planar molecules.
/// Complete unresolved eigenspaces using pivoted projections of individual
/// IAOs (atom/AO order breaks otherwise physically undetermined ties).
pub(super) fn seed(occupied: &Matrix, shells: &[crate::Shell]) -> Result<Matrix, Error> {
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
    let weighted = Matrix::from_fn(occupied.nrows(), occupied.ncols(), |i, j| {
        weights[i] * occupied[(i, j)]
    });
    let eig = Eigen::symmetric(occupied.transpose().mul(&weighted))?;
    let mut basis = occupied.mul(&eig.vectors);
    let mut first = 0;
    while first < basis.ncols() {
        let mut end = first + 1;
        while end < basis.ncols() && eig.values[end] - eig.values[first] < 1e-7 {
            end += 1;
        }
        if end > first + 1 {
            let size = end - first;
            let block = Matrix::from_fn(basis.nrows(), size, |i, j| basis[(i, first + j)]);
            let mut residual = block.transpose();
            let mut rotation = Matrix::from_fn(size, size, |_, _| 0.);
            for j in 0..size {
                let norm2 = |i| residual.col(i).iter().map(|x| x * x).sum::<f64>();
                let mut pivot = 0;
                for i in 1..residual.ncols() {
                    if norm2(i) > norm2(pivot) + 1e-8 {
                        pivot = i;
                    }
                }
                let norm = norm2(pivot).sqrt();
                for i in 0..size {
                    rotation[(i, j)] = residual[(i, pivot)] / norm;
                }
                let v = rotation.col(j);
                for k in 0..residual.ncols() {
                    let dot: f64 = v.iter().zip(residual.col(k)).map(|(x, y)| x * y).sum();
                    for i in 0..size {
                        residual[(i, k)] -= v[i] * dot;
                    }
                }
            }
            let resolved = block.mul(&rotation);
            for j in 0..size {
                for i in 0..basis.nrows() {
                    basis[(i, first + j)] = resolved[(i, j)];
                }
            }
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

pub(super) fn objective(amps: &Matrix, ao_atom: &[usize], atoms: usize) -> f64 {
    let mut populations = vec![0_f64; atoms];
    (0..amps.ncols())
        .map(|j| {
            populations.fill(0.);
            for (&a, &v) in ao_atom.iter().zip(amps.col(j)) {
                populations[a] += v * v;
            }
            populations.iter().map(|p| p.powi(4)).sum::<f64>()
        })
        .sum()
}

fn rotate(amps: &mut Matrix, i: usize, j: usize, angle: f64) {
    let (s, c) = angle.sin_cos();
    for k in 0..amps.nrows() {
        let (u, v) = (amps[(k, i)], amps[(k, j)]);
        amps[(k, i)] = c * u + s * v;
        amps[(k, j)] = c * v - s * u;
    }
}

pub(super) fn jacobi(
    amps: &mut Matrix,
    ao_atom: &[usize],
    atoms: usize,
    canceled: &impl Fn() -> bool,
) -> Result<(), Error> {
    const MAX_SWEEPS: usize = 200;
    let mut populations = vec![[0.; 3]; atoms];
    let mut rotations = Vec::new();
    for sweep in 1..=MAX_SWEEPS {
        // Allow ordinary Jacobi to settle first. Leave several sweeps between
        // extrapolations to relax the directions with high curvature.
        let extrapolate = (20..MAX_SWEEPS).contains(&sweep) && sweep.is_multiple_of(5);
        rotations.clear();
        let mut gain = 0.;
        let mut max_slope = 0_f64;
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
                // dF/dθ at zero for this pair, before taking its step.
                max_slope = max_slope.max(4. * (terms.b + 2. * terms.d).abs());
                let (angle, delta) = terms.best();
                if delta < 1e-14 {
                    continue;
                }
                rotate(amps, i, j, angle);
                if extrapolate {
                    rotations.push((i, j, angle));
                }
                gain += delta;
            }
        }
        // A small gain alone can hide a flat direction. Keep the slope
        // threshold above the residual from skipping gains below 1e-14.
        if gain < 1e-10 && max_slope < 1e-6 {
            return Ok(());
        }
        // Nearly equivalent localizations can leave a slow collective rotation
        // even after each pair optimum changes very little. Replay this sweep's
        // angles at increasing scale, staying in the same orthonormal space.
        // Only accept uphill steps. The next ordinary sweep checks convergence.
        if extrapolate {
            let mut score = objective(amps, ao_atom, atoms);
            for power in 0..10 {
                super::super::tracking::stopped(canceled)?;
                let mut trial = amps.clone();
                for &(i, j, angle) in &rotations {
                    rotate(&mut trial, i, j, angle * f64::from(1 << power));
                }
                let next = objective(&trial, ao_atom, atoms);
                if next <= score {
                    break;
                }
                *amps = trial;
                score = next;
            }
        }
    }
    Err(Error::Invalid(format!(
        "IBO localization did not converge in {MAX_SWEEPS} sweeps"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotated_pair_reaches_the_fourth_power_maximum() {
        let (s, c) = 0.314_f64.sin_cos();
        let mut x = Matrix::from_fn(2, 2, |i, j| [[c, s], [-s, c]][i][j]);
        jacobi(&mut x, &[0, 1], 2, &|| false).unwrap();
        let value: f64 = (0..2)
            .flat_map(|i| (0..2).map(move |j| (i, j)))
            .map(|ij| x[ij].powi(8))
            .sum();
        assert!((value - 2.).abs() < 1e-11);
    }
    #[test]
    fn reference_iaos_are_metric_orthonormal() {
        let metric = [1., 0.3, 0.3, 1.];
        let s = Matrix::from_fn(2, 2, |i, j| metric[i * 2 + j]);
        let a = IaoBasis::new(&metric, 2).unwrap();
        let gram = a.inverse_root.transpose().mul(&s).mul(&a.inverse_root);
        for j in 0..2 {
            for i in 0..2 {
                assert!((gram[(i, j)] - f64::from(u8::from(i == j))).abs() < 1e-12);
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/objective.rs"]
mod objective_tests;
