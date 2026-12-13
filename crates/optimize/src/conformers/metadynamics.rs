// SPDX-License-Identifier: MIT OR Apache-2.0
//! Independent implementation of RMSD metadynamics and torsional recombination.
//! Method references: Pracht, Bohle & Grimme, PCCP (2020), doi:10.1039/C9CP06869D,
//! and Pracht et al., JCP (2024), doi:10.1063/5.0197592, Eqs. 15–16.
//! The schedule, Langevin integrator, bridge rotations and geometry screens are
//! ReShiki choices. The bias is used only for proposing starts, never for ranking.

use super::{Automorphisms, Error, MAX_STARTS, Topology, alignment::Centered, validate_positions};
use crate::{
    ANGSTROM_PER_BOHR, Accuracy, EvalError, KCAL_PER_HARTREE, Options, Potential, Status,
    model_hessian::covalent_radius,
    optimize,
    optimizer::internal::geometry::{Vector, cross, dot, length, subtract},
};
use reshiki_qcdata::is_metal_atomic_number;
use std::{array::from_fn, f64::consts::TAU, ops::ControlFlow};

mod geometry;
use geometry::Screen;

#[cfg(test)]
mod tests;

/// A search from one input geometry. Coordinates at the public boundary are in Å.
pub struct Metadynamics {
    numbers: Vec<u8>,
    seed: Vec<Vector>,
    topology: Topology,
    screen: Screen,
}

impl Metadynamics {
    /// Bonds carry frame indices and order. Rotate drawn single bonds and
    /// pendant substituted η5 faces as complete units. Nearby metal contacts and missing bonds in partial
    /// 3D models also participate in connectivity checks and symmetry matching.
    pub fn new(
        numbers: &[u8],
        bonds: &[(usize, usize, u8)],
        seed: &[Vector],
    ) -> Result<Self, Error> {
        let drawn: Vec<_> = bonds.iter().map(|&(a, b, _)| [a, b]).collect();
        let mut topology = Topology::new(numbers.to_vec(), drawn.clone())?;
        validate_positions(&topology, seed)?;
        let (screen, edges) = Screen::new(numbers, bonds, seed, drawn)?;
        if edges.len() != bonds.len() {
            topology = Topology::new(numbers.to_vec(), edges)?;
        }
        topology.preserve_axes(&screen.opposite);
        Ok(Self {
            numbers: numbers.to_vec(),
            seed: seed.to_vec(),
            topology,
            screen,
        })
    }

    /// Connectivity for clustering the relaxed candidates.
    pub fn topology(&self) -> &Topology {
        &self.topology
    }

    /// Apply the same connectivity and stereochemistry screen after relaxation.
    pub fn accepts(&self, positions: &[Vector]) -> bool {
        validate_positions(&self.topology, positions).is_ok() && self.screen.accepts(positions)
    }

    /// Generate up to `starts` geometries, including the seed. Progress counts
    /// attempted starts, including rejected geometries. All returned structures
    /// still need unbiased optimization with the selected potential.
    pub fn sample(
        &self,
        potential: &mut dyn Potential,
        masses_amu: &[f64],
        starts: u32,
        seed: i32,
        mut progress: impl FnMut(usize),
    ) -> Result<Vec<Vec<Vector>>, EvalError> {
        if !(1..=MAX_STARTS).contains(&starts) {
            return Err(EvalError::Failed(format!(
                "Expected 1 to {MAX_STARTS} starts"
            )));
        }
        if masses_amu.len() != self.numbers.len()
            || masses_amu.iter().any(|&m| !m.is_finite() || m <= 0.)
        {
            return Err(EvalError::Failed(
                "Expected a positive mass for every atom".into(),
            ));
        }
        if starts == 1 || self.numbers.len() == 1 {
            progress(1);
            return Ok(vec![self.seed.clone()]);
        }
        // Reduce the initial force before assigning velocities to an imported
        // or newly built model. The full minimizations happen after sampling.
        let input: Vec<_> = self
            .seed
            .as_flattened()
            .iter()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect();
        let initial = optimize(
            potential,
            &self.numbers,
            &input,
            &Options {
                max_steps: 24,
                ..Options::default()
            },
            |_| ControlFlow::Continue(()),
        );
        match initial.status {
            Status::Converged | Status::MaxSteps => {}
            Status::Cancelled => return Err(EvalError::Cancelled),
            Status::ScfFailure(message) => return Err(EvalError::Scf(message)),
            Status::Failed(message) => return Err(EvalError::Failed(message)),
        }
        let to_angstrom = |x: &[f64]| -> Vec<Vector> {
            x.as_chunks::<3>()
                .0
                .iter()
                .map(|p| p.map(|v| v * ANGSTROM_PER_BOHR))
                .collect()
        };
        let first = to_angstrom(&initial.positions);
        if !self.accepts(&first) {
            return Err(EvalError::Failed(
                "Initial relaxation changed connectivity, coordination or stereochemistry".into(),
            ));
        }
        let mut pool = vec![first];
        progress(1);

        // BAOAB Langevin splitting in atomic units. Hydrogen mass scaling
        // damps fast stretches. This trajectory is for exploration only.
        const DT: f64 = 0.75 / 0.024_188_843_266;
        const KT: f64 = 450. * 0.001_987_204_258_640_83 / KCAL_PER_HARTREE;
        let decay = (-0.75_f64 / 50.).exp();
        let noise = (1. - decay * decay).sqrt();
        let masses: Vec<_> = masses_amu
            .iter()
            .map(|m| m.max(3.) * 1_822.888_486)
            .collect();
        let mut rng = Random(seed as u32 as u64);
        let mut x = initial.positions.clone();
        let mut g = initial.gradient.clone();
        let mut velocity: Vec<_> = (0..x.len())
            .map(|i| rng.normal() * (KT / masses[i / 3]).sqrt())
            .collect();
        const HISTORY: usize = 24;
        let mut unbiased = Vec::new();
        let mut hills = vec![Centered::new(&self.topology, x.as_chunks::<3>().0)];
        // A fixed atom correspondence makes the bias smooth as atoms move.
        // Symmetry permutations are used later for clustering and deduplication.
        let identity = self.topology.automorphisms(1);
        let total = starts as usize;
        // In a short search, ordinary side chains can otherwise consume
        // every proposal before either bulky Cp ligand turns even once.
        // Always leave at least one step for dynamics.
        let faces = self.screen.rotors.iter().filter(|r| r.is_face()).count();
        let children = if self.screen.rotors.is_empty() {
            0
        } else {
            ((total - 1) / 3).max(faces.min((total - 1) / 2))
        };
        for done in 2..=total - children {
            for step in 1..=40 {
                for i in 0..x.len() {
                    let m = masses[i / 3];
                    velocity[i] -= 0.5 * DT * g[i] / m;
                    x[i] += 0.5 * DT * velocity[i];
                    velocity[i] = decay * velocity[i] + noise * (KT / m).sqrt() * rng.normal();
                    x[i] += 0.5 * DT * velocity[i];
                }
                let energy = potential.evaluate(&x, &mut g, Accuracy::Normal)?;
                if !energy.is_finite() || g.iter().any(|v| !v.is_finite()) {
                    return Err(EvalError::Failed(
                        "Non-finite metadynamics energy or gradient".into(),
                    ));
                }
                if step == 40 && hills.len() == HISTORY {
                    unbiased.clone_from(&g);
                }
                self.add_bias(
                    &identity,
                    &hills,
                    x.as_chunks::<3>().0,
                    g.as_chunks_mut::<3>().0,
                );
                for i in 0..x.len() {
                    velocity[i] -= 0.5 * DT * g[i] / masses[i / 3];
                }
            }
            let snapshot = to_angstrom(&x);
            if self.accepts(&snapshot) {
                pool.push(snapshot);
                if hills.len() == HISTORY {
                    hills.remove(0);
                    // The outgoing half kick used the previous history. The
                    // next one must omit the expired hill. The new hill has
                    // zero derivative here, at its own centre.
                    g.clone_from(&unbiased);
                    self.add_bias(
                        &identity,
                        &hills,
                        x.as_chunks::<3>().0,
                        g.as_chunks_mut::<3>().0,
                    );
                }
                hills.push(Centered::new(&self.topology, x.as_chunks::<3>().0));
            } else {
                // Do not continue a dissociating trajectory.
                x.clone_from(&initial.positions);
                g.clone_from(&initial.gradient);
                self.add_bias(
                    &identity,
                    &hills,
                    x.as_chunks::<3>().0,
                    g.as_chunks_mut::<3>().0,
                );
                for (i, v) in velocity.iter_mut().enumerate() {
                    *v = rng.normal() * (KT / masses[i / 3]).sqrt();
                }
            }
            progress(done);
        }
        let parents = pool.len();
        // Visit each axis once per sweep, starting with collective turns.
        let mut remaining = Vec::new();
        let mut collective = Vec::new();
        for done in total - children + 1..=total {
            let a = rng.index(parents);
            let b = (a + 1 + rng.index((parents - 1).max(1))) % parents;
            let mut child = pool[a].clone();
            if remaining.is_empty() && collective.is_empty() {
                (collective, remaining) = self.screen.rotors.iter().partition(|r| r.is_face());
            }
            let choices = if collective.is_empty() {
                &mut remaining
            } else {
                &mut collective
            };
            let rotor = choices.swap_remove(rng.index(choices.len()));
            rotor.cross(&mut child, &pool[b], &mut rng);
            if self.accepts(&child) {
                pool.push(child);
            }
            progress(done);
        }
        Ok(pool)
    }

    // At the optimal rotation and translation their first derivatives vanish.
    // Differentiate squared RMSD directly, including at an exact fit.
    fn add_bias(
        &self,
        identity: &Automorphisms,
        hills: &[Centered],
        x: &[Vector],
        gradient: &mut [Vector],
    ) -> f64 {
        let current = Centered::new(&self.topology, x);
        let active = self.topology.heavy_atoms();
        let count = if active.is_empty() {
            x.len()
        } else {
            active.len()
        } as f64;
        let alpha = 0.5 * (ANGSTROM_PER_BOHR / 0.35).powi(2);
        let mut bias = 0.;
        for hill in hills {
            let (offsets, rmsd) = current.residuals(hill, identity);
            let height = 0.4 * count / KCAL_PER_HARTREE * (-alpha * rmsd * rmsd).exp();
            bias += height;
            for (j, offset) in offsets.into_iter().enumerate() {
                let i = if active.is_empty() { j } else { active[j] };
                for (grad, delta) in gradient[i].iter_mut().zip(offset) {
                    *grad -= 2. * alpha * height / count * delta;
                }
            }
        }
        bias
    }
}

// SplitMix64 and Box–Muller. Use a fixed stream independent of job scheduling.
struct Random(u64);
impl Random {
    fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (((z ^ (z >> 31)) >> 12) as f64 + 0.5) / (1u64 << 52) as f64
    }
    fn index(&mut self, n: usize) -> usize {
        (self.uniform() * n as f64) as usize
    }
    fn normal(&mut self) -> f64 {
        (-2. * self.uniform().ln()).sqrt() * (TAU * self.uniform()).cos()
    }
}
