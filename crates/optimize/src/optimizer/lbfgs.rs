//! Limited-memory inverse BFGS in free Cartesian coordinates.
//!
//! Liu & Nocedal 1989 \[Liu1989LBFGS\]. Full references: docs/references/xtb.md.

use std::collections::VecDeque;

use super::coordinates::project;
use crate::linalg::{dot, norm};

struct Pair {
    s: Vec<f64>,
    y: Vec<f64>,
    ys: f64,
    yy: f64,
}

#[derive(Default)]
pub struct Lbfgs {
    pairs: VecDeque<Pair>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) crystal: Option<super::crystal::CrystalMetric>,
}

impl Lbfgs {
    pub fn clear(&mut self) {
        self.pairs.clear();
    }

    pub fn has_history(&self) -> bool {
        !self.pairs.is_empty()
    }

    pub fn update(&mut self, s: Vec<f64>, y: Vec<f64>) {
        let ys = dot(&y, &s);
        let yy = dot(&y, &y);
        if !(ys > 0. && ys.is_finite() && yy > 0. && yy.is_finite()) {
            self.clear();
            return;
        }
        if self.pairs.len() == 20 {
            self.pairs.pop_front();
        }
        self.pairs.push_back(Pair { s, y, ys, yy });
    }

    pub fn direction(&mut self, g: &[f64], rigid: &[Vec<f64>]) -> Option<Vec<f64>> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.crystal.is_some() {
            return self.direction_scaled(g, rigid, 3.);
        }
        self.direction_scaled(g, rigid, 2.)
    }

    /// Use a problem-specific initial inverse stiffness before curvature is available.
    pub fn direction_scaled(
        &mut self,
        g: &[f64],
        rigid: &[Vec<f64>],
        initial: f64,
    ) -> Option<Vec<f64>> {
        let mut q = self.two_loop(g, rigid, initial)?;
        let largest = q
            .as_chunks::<3>()
            .0
            .iter()
            .map(|atom| norm(atom))
            .fold(0., f64::max);
        if largest > 0.3 {
            q.iter_mut().for_each(|v| *v *= 0.3 / largest);
        }
        Some(q)
    }

    /// Simultaneous atomic (Å) and scaled strain coordinates. The caller
    /// enforces separate physical bounds on the two parts of the proposal.
    /// Supply the scale for homogeneous Cartesian bulk strain. Use None for
    /// a separate strain block, e.g. when strain is in a local slab frame.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn cell_direction(
        &mut self,
        gradient: &[f64],
        positions: &[[f64; 3]],
        cell: [[f64; 3]; 3],
        free: &[bool],
        bulk_scale: Option<f64>,
        initial: f64,
    ) -> Option<Vec<f64>> {
        if self.crystal.as_ref().map_or(self.pairs.is_empty(), |m| {
            m.stale(positions.as_flattened(), cell)
        }) {
            self.crystal =
                super::crystal::CrystalMetric::variable(positions, cell, free, bulk_scale);
        }
        self.two_loop(gradient, &[], initial)
    }

    fn two_loop(&mut self, g: &[f64], rigid: &[Vec<f64>], initial: f64) -> Option<Vec<f64>> {
        // Nocedal & Wright, Numerical Optimization (2nd ed.), Algorithm 7.4 [Nocedal2006Numerical].
        let mut q = g.to_vec();
        let mut alphas = Vec::with_capacity(self.pairs.len());
        for pair in self.pairs.iter().rev() {
            let a = dot(&pair.s, &q) / pair.ys;
            alphas.push(a);
            for (v, y) in q.iter_mut().zip(&pair.y) {
                *v -= a * y;
            }
        }
        // H0 = γ P⁻¹. Match the scalar step size on the first iteration,
        // then fit γ from the most recent secant in the same metric.
        let scalar = || self.pairs.back().map_or(initial, |p| p.ys / p.yy);
        #[cfg(not(target_arch = "wasm32"))]
        let gamma = if let Some(metric) = &self.crystal {
            q = metric.solve(&q);
            self.pairs
                .back()
                .map_or(initial * metric.mean_diagonal, |p| {
                    p.ys / dot(&p.y, &metric.solve(&p.y))
                })
        } else {
            scalar()
        };
        #[cfg(target_arch = "wasm32")]
        let gamma = scalar();
        q.iter_mut().for_each(|v| *v *= gamma);
        for (pair, a) in self.pairs.iter().zip(alphas.into_iter().rev()) {
            let b = dot(&pair.y, &q) / pair.ys;
            for (v, s) in q.iter_mut().zip(&pair.s) {
                *v += (a - b) * s;
            }
        }
        q.iter_mut().for_each(|v| *v = -*v);
        project(&mut q, rigid);
        let slope = dot(g, &q);
        if !slope.is_finite() || slope >= 0. {
            self.clear();
            q.iter_mut().zip(g).for_each(|(v, g)| *v = -initial * g);
        }
        let slope = dot(g, &q);
        (slope.is_finite() && slope < 0.).then_some(q)
    }
}
