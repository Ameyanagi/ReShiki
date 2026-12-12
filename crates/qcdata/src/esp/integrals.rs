//! McMurchie–Davidson nuclear-attraction integrals for contracted Gaussians.

use std::{f64::consts::PI, sync::OnceLock};

use crate::{
    BasisSet, Error, axial_norm_ratio, canonical_cartesian_order,
    walsh::overlap::{GaussianShell, harmonics, moments, prepare_with},
};

use super::difference;

const L: usize = 3;
const ORDER: usize = 2 * L;
const TERMS: usize = count(ORDER);

pub(super) fn prepare(
    basis: &BasisSet,
    xyz: &[[f64; 3]],
) -> Result<(Vec<GaussianShell>, usize), Error> {
    prepare_with(basis, xyz, |s| {
        if usize::from(s.l) > L {
            return Err(Error::Unsupported(
                "ESP supports Gaussian shells through f".into(),
            ));
        }
        if s.pure || s.l < 2 {
            return harmonics(s.l);
        }
        Ok(canonical_cartesian_order(s.l)
            .into_iter()
            .map(|[x, y, z]| {
                vec![(
                    [x.into(), y.into(), z.into()],
                    axial_norm_ratio(x, y, z).sqrt().recip(),
                )]
            })
            .collect())
    })
}

pub(super) struct Pair {
    center: [f64; 3],
    exponent: f64,
    order: usize,
    terms: Vec<(usize, f64)>,
}

pub(super) fn shell_pair(
    a: &GaussianShell,
    b: &GaussianShell,
    density: impl Fn(usize, usize) -> f64,
) -> Vec<Pair> {
    let mut monomials = Vec::new();
    let mut max_density: f64 = 0.;
    for (i, left) in a.angular.iter().enumerate() {
        for (j, right) in b.angular.iter().enumerate() {
            let d = density(i, j);
            max_density = max_density.max(d.abs());
            if d != 0. {
                for &(x, c) in left {
                    for &(y, e) in right {
                        monomials.push((x, y, d * c * e));
                    }
                }
            }
        }
    }
    if max_density == 0. {
        return Vec::new();
    }
    let delta = difference(b.center, a.center);
    let r2 = delta.iter().map(|d| d * d).sum::<f64>();
    let distance = r2.sqrt();
    let same = a.offset == b.offset;
    let order = a.l + b.l;
    let angular_scale =
        |l: usize, shift: f64, p: f64| (shift + (2. * l as f64 / p).sqrt()).max(1.).powi(l as i32);
    let mut pairs = Vec::new();
    for (i, &(alpha, ca)) in a.primitives.iter().enumerate() {
        for (j, &(beta, cb)) in b
            .primitives
            .iter()
            .enumerate()
            .skip(if same { i } else { 0 })
        {
            let p = alpha + beta;
            let fraction = beta / p;
            let prefactor = ca * cb * (2. * PI / p) * (-alpha * fraction * r2).exp();
            // Diffuse, high-l products can have large polynomial factors even
            // when the primitive normalization makes the prefactor tiny.
            if prefactor == 0.
                || prefactor.abs()
                    * max_density
                    * angular_scale(a.l, fraction * distance, p)
                    * angular_scale(b.l, (alpha / p) * distance, p)
                    < 1e-12
            {
                continue;
            }
            let variance = 0.5 / p;
            let e = delta.map(|d| hermite(fraction * d, -(alpha / p) * d, variance, a.l, b.l));
            let mut weights = [0.; TERMS];
            let prefactor = if same && i != j {
                2. * prefactor
            } else {
                prefactor
            };
            for &(x, y, d) in &monomials {
                let [ex, ey, ez] = std::array::from_fn(|k| &e[k][x[k]][y[k]][..=x[k] + y[k]]);
                for (t, &ex) in ex.iter().enumerate().filter(|&(_, c)| *c != 0.) {
                    let dx = (prefactor * d) * ex;
                    for (u, &ey) in ey.iter().enumerate().filter(|&(_, c)| *c != 0.) {
                        let dxy = dx * ey;
                        for (v, &ez) in ez.iter().enumerate() {
                            weights[index(t, u, v)] += dxy * ez;
                        }
                    }
                }
            }
            let terms: Vec<_> = weights[..count(order)]
                .iter()
                .copied()
                .enumerate()
                .filter(|&(_, w)| w != 0.)
                .collect();
            if let Some(&(last, _)) = terms.last() {
                let order = (0..=order).find(|&n| last < count(n)).unwrap_or(order);
                pairs.push(Pair {
                    center: std::array::from_fn(|k| a.center[k] + fraction * delta[k]),
                    exponent: p,
                    order,
                    terms,
                });
            }
        }
    }
    pairs
}

// E_0 is the Gaussian product moment. The derivative of the t-th Hermite
// polynomial is 2pt times the previous polynomial, so scaled E_t follows
// from differentiating the product's Cartesian polynomial t times.
fn hermite(
    a: f64,
    b: f64,
    variance: f64,
    la: usize,
    lb: usize,
) -> [[[f64; ORDER + 1]; L + 1]; L + 1] {
    let moments = moments(a, b, variance, la, lb);
    let mut e = [[[0.; ORDER + 1]; L + 1]; L + 1];
    for i in 0..=la {
        for j in 0..=lb {
            e[i][j][0] = moments[i][j];
            for t in 1..=i + j {
                let left = if i > 0 {
                    i as f64 * e[i - 1][j][t - 1]
                } else {
                    0.
                };
                let right = if j > 0 {
                    j as f64 * e[i][j - 1][t - 1]
                } else {
                    0.
                };
                e[i][j][t] = (left + right) / t as f64;
            }
        }
    }
    e
}

const fn count(n: usize) -> usize {
    (n + 1) * (n + 2) * (n + 3) / 6
}

const fn index(t: usize, u: usize, v: usize) -> usize {
    let n = t + u + v;
    n * (n + 1) * (n + 2) / 6 + t * (2 * n + 3 - t) / 2 + u
}

// Each recurrence raises the first nonzero axis from its two predecessors.
const RECURRENCE: [(usize, usize, usize, f64); TERMS] = {
    let mut table = [(0, 0, 0, 0.); TERMS];
    let mut t = 0;
    while t <= ORDER {
        let mut u = 0;
        while t + u <= ORDER {
            let mut v = 0;
            while t + u + v <= ORDER {
                let (axis, n) = if t > 0 {
                    (0, t)
                } else if u > 0 {
                    (1, u)
                } else {
                    (2, v)
                };
                if n > 0 {
                    let [a, b, c] = [t, u, v];
                    let [x, y, z] = [
                        (axis == 0) as usize,
                        (axis == 1) as usize,
                        (axis == 2) as usize,
                    ];
                    let first = index(a - x, b - y, c - z);
                    let second = if n > 1 {
                        index(a - 2 * x, b - 2 * y, c - 2 * z)
                    } else {
                        0
                    };
                    table[index(t, u, v)] = (axis, first, second, (n - 1) as f64);
                }
                v += 1;
            }
            u += 1;
        }
        t += 1;
    }
    table
};

impl Pair {
    pub(super) fn value(&self, point: [f64; 3]) -> f64 {
        let pc = difference(self.center, point);
        let [x, y, z] = pc;
        let f = boys(self.order, self.exponent * (x * x + y * y + z * z));
        let mut r = [0.; TERMS];
        r[0] = f[self.order];
        let variance = 0.5 / self.exponent;
        // R scaled by (2p)^(-t-u-v) / (-2p)^n. Descending degree keeps
        // the lower-degree entries from the preceding Boys order available.
        for degree in 1..=self.order {
            for i in (1..count(degree)).rev() {
                let (axis, first, second, factor) = RECURRENCE[i];
                r[i] = -pc[axis] * r[first] - (factor * variance) * r[second];
            }
            r[0] = f[self.order - degree];
        }
        self.terms.iter().map(|&(i, w)| w * r[i]).sum()
    }
}

/// Table rows every `STEP` in T below `ASYMPTOTIC`, each holding F_0 to F_{ORDER+6}.
const STEP: f64 = 0.05;
const ASYMPTOTIC: f64 = 40.;
const WIDTH: usize = ORDER + 7;

/// F_0(T) to F_n(T), the rest zero. Below 40 a 7-term Taylor step from the
/// nearest table row (|ΔT| ≤ 0.025, remainder under 2e-15 relative) replaces
/// the series, which needs up to a hundred terms there.
pub(super) fn boys(n: usize, t: f64) -> [f64; ORDER + 1] {
    static TABLE: OnceLock<Vec<[f64; WIDTH]>> = OnceLock::new();
    // The last row is 39.95: at 40 the series gives way to the asymptotic
    // form, which is too rough for the table's high orders.
    if !(0. ..ASYMPTOTIC - STEP / 2.).contains(&t) {
        return series(n, t);
    }
    let table = TABLE.get_or_init(|| {
        (0..(ASYMPTOTIC / STEP) as usize)
            .map(|i| series(WIDTH - 1, i as f64 * STEP))
            .collect()
    });
    let row = (t / STEP).round() as usize;
    let delta = row as f64 * STEP - t;
    let mut f = [0.; ORDER + 1];
    // F_n(T) = Σ_k F_{n+k}(T_i) (T_i − T)^k / k!, by Horner.
    f[n] = (0..7).rev().fold(0., |sum, k| {
        table[row][n + k] + sum * delta / (k + 1) as f64
    });
    let exp = (-t).exp();
    for k in (0..n).rev() {
        f[k] = (2. * t * f[k + 1] + exp) / (2 * k + 1) as f64;
    }
    f
}

/// F_0(T) to F_n(T) of N orders by the series (or the asymptotic form from 40),
/// then downward recursion.
pub(super) fn series<const N: usize>(n: usize, t: f64) -> [f64; N] {
    let mut f = [0.; N];
    if !t.is_finite() {
        return f;
    }
    let exp = (-t).exp();
    let odd = (2 * n + 1) as f64;
    f[n] = if t >= 40. {
        (1..=n).fold(0.5 * (PI / t).sqrt(), |f, k| {
            f * ((2 * k - 1) as f64 / (2. * t))
        })
    } else {
        // Positive series for exp(T)·F_n(T), seeded at the highest order.
        let (mut term, mut sum, mut divisor) = (1. / odd, 1. / odd, odd);
        loop {
            divisor += 2.;
            term *= (2. * t) / divisor;
            sum += term;
            if term <= sum * f64::EPSILON {
                break;
            }
        }
        sum * exp
    };
    for k in (0..n).rev() {
        f[k] = (2. * t * f[k + 1] + exp) / (2 * k + 1) as f64;
    }
    f
}
