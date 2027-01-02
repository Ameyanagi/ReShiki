//! Optional piecewise cubic Bessel basis for repeated Orb evaluations.

use crate::ops::bessel_with_deriv;
use crate::weights::OrbWeights;

// Binary spacing keeps the interval index and local coordinate exact in FP32.
// Cover the 6 Å Orb cutoff with 1,536 intervals (192 KiB at 8 channels).
const SCALE: f32 = 256.0;
const INTERVALS: usize = 1536;

pub(super) struct RadialTable {
    // Group by polynomial degree so all eight channels evaluate together.
    coefficients: Vec<[[f32; 8]; 4]>,
}

impl RadialTable {
    pub(super) fn configured(weights: &OrbWeights) -> Option<Self> {
        if std::env::var_os("RESHIKI_ORB_RADIAL").as_deref() != Some("hermite".as_ref()) {
            return None;
        }
        // Limit the phase change per interval for custom checkpoints.
        if weights.bessel_weights.iter().any(|w| w.abs() > 8.0) {
            return None;
        }
        Some(Self::new(
            &weights.bessel_weights,
            weights.config.rbf_prefactor,
        ))
    }

    fn new(weights: &[f32; 8], prefactor: f32) -> Self {
        // Derive the cubic from FP64 endpoint values and slopes before rounding
        // coefficients to FP32. Subtracting already-rounded knots amplifies
        // error in the force by the reciprocal grid spacing.
        let knot = |i: usize| {
            let r = i as f64 / SCALE as f64;
            weights.map(|w| {
                let w = f64::from(w);
                let p = f64::from(prefactor);
                if i == 0 {
                    return (p * w, 0.);
                }
                let (sin, cos) = (r * w).sin_cos();
                (
                    p * sin / r,
                    p * (r * w * cos - sin) / (r * r * SCALE as f64),
                )
            })
        };
        let mut coefficients = Vec::with_capacity(INTERVALS);
        let mut left = knot(0);
        for i in 1..=INTERVALS {
            let right = knot(i);
            let mut row = [[0.; 8]; 4];
            for k in 0..8 {
                let (y, m) = left[k];
                let (z, n) = right[k];
                row[0][k] = y as f32;
                row[1][k] = m as f32;
                row[2][k] = (3. * (z - y) - 2. * m - n) as f32;
                row[3][k] = (2. * (y - z) + m + n) as f32;
            }
            coefficients.push(row);
            left = right;
        }
        Self { coefficients }
    }

    #[inline]
    pub(super) fn evaluate(
        &self,
        r: f32,
        weights: &[f32; 8],
        prefactor: f32,
    ) -> ([f32; 8], [f32; 8]) {
        let x = r * SCALE;
        let i = x as usize;
        let Some([a, b, c, d]) = self.coefficients.get(i) else {
            return bessel_with_deriv(r, weights, prefactor);
        };
        let t = x - i as f32;
        let mut value = [0.; 8];
        let mut derivative = [0.; 8];
        for k in 0..8 {
            value[k] = ((d[k] * t + c[k]) * t + b[k]) * t + a[k];
            derivative[k] = ((3. * d[k] * t + 2. * c[k]) * t + b[k]) * SCALE;
        }
        (value, derivative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hermite_tracks_analytic_values_and_derivatives_across_knots() {
        let weights = [0.5, 1., 1.5, 2., 2.5, 3., 4.2, 8.];
        let p = 0.57735026;
        let table = RadialTable::new(&weights, p);
        for i in 0..INTERVALS {
            for t in [0., 0.211, 0.5, 0.789, 0.99999] {
                let r = ((i as f32 + t) / SCALE).max(0.0001);
                let (value, derivative) = table.evaluate(r, &weights, p);
                for k in 0..8 {
                    let r = f64::from(r);
                    let x = r * f64::from(weights[k]);
                    let (s, c) = x.sin_cos();
                    let expected = f64::from(p) * s / r;
                    let slope = f64::from(p) * (x * c - s) / (r * r);
                    assert!((f64::from(value[k]) - expected).abs() < 6e-7);
                    assert!((f64::from(derivative[k]) - slope).abs() < 4e-6);
                }
            }
        }
        for r in [6., 7.3] {
            assert_eq!(
                table.evaluate(r, &weights, p),
                bessel_with_deriv(r, &weights, p)
            );
        }
    }
}
