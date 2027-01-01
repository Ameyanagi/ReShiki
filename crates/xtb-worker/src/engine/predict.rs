//! Extrapolate a GFN2 initial guess along a molecular dynamics trajectory.
use axtb_driver::{Calculator, Scf};

#[derive(Default)]
pub(super) struct History {
    frames: std::collections::VecDeque<Frame>,
}

struct Frame {
    positions: Vec<[f64; 3]>,
    charges: Vec<f64>,
    dipoles: Vec<[f64; 3]>,
    quadrupoles: Vec<[f64; 6]>,
}

impl History {
    pub(super) fn record(&mut self, positions: &[[f64; 3]], scf: Scf) {
        if self.frames.len() == 3 {
            self.frames.pop_back();
        }
        self.frames.push_front(Frame {
            positions: positions.to_vec(),
            charges: scf.shell_charges,
            dipoles: scf.atomic_dipoles,
            quadrupoles: scf.atomic_quadrupoles,
        });
    }

    pub(super) fn predict(&mut self, positions: &[[f64; 3]], calculator: &mut Calculator) -> bool {
        let Some(prev) = self.frames.get(1) else {
            return false;
        };
        let last = &self.frames[0];
        let older = self.frames.get(2).unwrap_or(prev);
        let Some((a, b)) = weights(
            positions,
            &last.positions,
            &prev.positions,
            &older.positions,
        ) else {
            self.frames.clear();
            return false;
        };

        // Apply the same affine combination to all moments to preserve total charge.
        let extrapolate = |out: &mut [f64], prev: &[f64], older: &[f64]| {
            for ((u, v), w) in out.iter_mut().zip(prev).zip(older) {
                *u += a * (*u - v) + b * (v - w);
            }
        };
        let mut charges = last.charges.clone();
        let mut dipoles = last.dipoles.clone();
        let mut quadrupoles = last.quadrupoles.clone();
        extrapolate(&mut charges, &prev.charges, &older.charges);
        extrapolate(
            dipoles.as_flattened_mut(),
            prev.dipoles.as_flattened(),
            older.dipoles.as_flattened(),
        );
        extrapolate(
            quadrupoles.as_flattened_mut(),
            prev.quadrupoles.as_flattened(),
            older.quadrupoles.as_flattened(),
        );
        calculator
            .set_moments(charges, dipoles, quadrupoles)
            .is_ok()
    }
}

// Least-squares fit of the new displacement to the last two displacements:
// ΔR(next) ≈ a ΔR(last) + b ΔR(prev). Bound the coefficients by the
// constant-acceleration extrapolation (2, -1) to limit amplification of SCF noise.
fn weights(
    next: &[[f64; 3]],
    last: &[[f64; 3]],
    prev: &[[f64; 3]],
    older: &[[f64; 3]],
) -> Option<(f64, f64)> {
    let (mut xx, mut xy, mut yy, mut dx, mut dy, mut dd) = (0., 0., 0., 0., 0., 0.);
    for (((next, last), prev), older) in next.iter().zip(last).zip(prev).zip(older) {
        let mut step = 0.0_f64;
        let mut prior_step = 0.;
        for k in 0..3 {
            let d = next[k] - last[k];
            let x = last[k] - prev[k];
            let y = prev[k] - older[k];
            prior_step += x * x;
            xy += x * y;
            yy += y * y;
            dx += d * x;
            dy += d * y;
            step += d * d;
        }
        // Avoid extrapolating across a jump larger than 0.3 bohr for any atom.
        if step.max(prior_step) > 0.3 * 0.3 {
            return None;
        }
        dd += step;
        xx += prior_step;
    }
    // A stationary frame or a turn of more than 45° breaks the trend.
    if dx <= 0. || dx * dx < 0.5 * dd * xx {
        return None;
    }
    let det = xx * yy - xy * xy;
    if det <= 1e-4 * xx * yy {
        // Only two frames, or nearly collinear steps.
        return Some(((dx / xx).min(1.), 0.));
    }
    let b = ((dy * xx - dx * xy) / det).clamp(-1., 0.);
    Some((((dx - b * xy) / xx).clamp(0., 2.), b))
}

#[test]
fn fit_tracks_curvature_and_rejects_discontinuities() {
    let older = [[0., 0., 0.]];
    let prev = [[0.1, 0., 0.]];
    let last = [[0.2, 0.02, 0.]];
    let (a, b) = weights(&[[0.3, 0.06, 0.]], &last, &prev, &older).unwrap();
    assert!((a - 2.).abs() < 1e-12 && (b + 1.).abs() < 1e-12);
    assert_eq!(
        weights(&[[0.2, 0., 0.]], &prev, &older, &older),
        Some((1., 0.))
    );
    for next in [last, prev, [[0.2, 0.12, 0.]], [[0.6, 0.02, 0.]]] {
        assert_eq!(weights(&next, &last, &prev, &older), None);
    }
}
