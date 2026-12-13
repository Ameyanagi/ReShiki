//! Critical points and bond paths of a nonperiodic electron density grid.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
//! Clean-room Rust based on Katan et al., https://arxiv.org/abs/physics/0205082
//! §§1–2.2 (density derivatives, Newton search and Hessian signature) and
//! Bader, doi:10.1021/jp981794v (bond paths). The cell screening, Hermite
//! interpolation and path integration here are our own numerical choices.
//!
//! Interpolate f = ln(ρ + ε) to suppress ringing near steep nuclear cusps.
//! ε is the vacuum cutoff so even a grid containing zeros has finite f.
//! The gradient has the same direction and zeros as ∇ρ. At a critical
//! point H(ρ) = (ρ + ε) H(f), preserving the signature and eigendirections.

use super::{Field, Kind, Lattice, nci::Wavefunction};
use crate::models3d::ellipsoids::eigen;
use reshiki_qcdata::{ANGSTROM_PER_BOHR, Frame, Orbitals};
use std::array::from_fn;
use std::sync::atomic::{AtomicBool, Ordering};

mod interpolation;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CriticalKind {
    /// (3, −1)
    Bond,
    /// (3, +1)
    Ring,
    /// (3, +3)
    Cage,
}

/// Local orbital and virial energy densities, in Hartree/bohr³.
/// V and H estimate local quantities via the virial relation (doi:10.1021/jp5048562).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnergyDensity {
    /// Positive kinetic energy density from occupied orbital gradients.
    pub g: f64,
    /// Potential energy density from 2G + V = ∇²ρ / 4 in atomic units.
    pub v: f64,
    /// Total energy density G + V.
    pub h: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CriticalPoint {
    pub kind: CriticalKind,
    /// Cartesian coordinates in Å.
    pub position: [f64; 3],
    /// Electrons/bohr³.
    pub density: f64,
    /// Electrons/bohr⁵.
    pub laplacian: f64,
    /// λ₁/λ₂ − 1 for the two negative eigenvalues λ₁ ≤ λ₂ at a bond point.
    pub ellipticity: Option<f64>,
    /// Requires occupied orbital derivatives and a complete electron count.
    pub energy: Option<EnergyDensity>,
    /// Cartesian polyline in Å through the saddle. Empty unless both
    /// ascending branches reach distinct, resolved density maxima.
    pub path: Vec<[f64; 3]>,
}

type Vector = [f64; 3];
type Matrix = [Vector; 3];

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: Vector) -> f64 {
    dot(a, a).sqrt()
}

fn distance(a: Vector, b: Vector) -> f64 {
    norm(from_fn(|i| a[i] - b[i]))
}

struct Grid<'a> {
    lattice: Lattice,
    values: &'a [f32],
    wave: Option<Wavefunction<'a>>,
    canceled: &'a AtomicBool,
    inverse: Matrix,
    /// Smallest perpendicular separation of adjacent lattice planes (Å).
    spacing: f64,
}

struct Sample {
    density: f64,
    kinetic: Option<f64>,
    // Derivatives of the transformed density f in Cartesian Å.
    gradient: Vector,
    hessian: Matrix,
}

struct Root {
    grid: Vector,
    density: f64,
    kinetic: Option<f64>,
    curvature: Vector,
    directions: Matrix,
}

// Exclude the near-vacuum tail in electrons/bohr³.
const MIN_DENSITY: f64 = 1e-8;

/// Estimate interior bond, ring and cage points. The outer sample on each
/// face supplies the derivative stencil. Densities below 10⁻⁸ e/bohr³,
/// degenerate and nonconverged roots are excluded. Coarse grids can create
/// or erase features, especially multiple roots within a voxel. Verify
/// convergence of both the graph and Laplacians against a finer grid.
/// No periodic copies, nuclear assignments or bond orders are inferred.
pub fn analyze(field: &Field) -> Result<Vec<CriticalPoint>, &'static str> {
    analyze_with_cancel(field, &AtomicBool::new(false))
}

/// Same analysis as [`analyze`], with cancellation between rows and paths.
pub fn analyze_with_cancel(
    field: &Field,
    canceled: &AtomicBool,
) -> Result<Vec<CriticalPoint>, &'static str> {
    search(field, None, canceled)
}

/// Use the lattice from [super::nci::wavefunction] for candidate screening,
/// then refine positions and trace paths on the occupied orbitals. Sampling
/// still limits which points can be found. Explicitly excluded electrons
/// and incomplete electron counts suppress the energy density estimates.
pub fn analyze_wavefunction(
    field: &Field,
    frame: &Frame,
    orbitals: &Orbitals,
    canceled: &AtomicBool,
) -> Result<Vec<CriticalPoint>, String> {
    let wave = Wavefunction::new(frame, orbitals)?;
    search(field, Some(wave), canceled).map_err(String::from)
}

fn search(
    field: &Field,
    wave: Option<Wavefunction<'_>>,
    canceled: &AtomicBool,
) -> Result<Vec<CriticalPoint>, &'static str> {
    let check_cancel = || {
        if canceled.load(Ordering::Relaxed) {
            Err("QTAIM analysis canceled")
        } else {
            Ok(())
        }
    };
    check_cancel()?;
    let data = field.data();
    if data.kind != Kind::Density || data.values.iter().any(|&v| v < 0.) {
        return Err("QTAIM needs a nonnegative electron density field");
    }
    let lattice = data.lattice;
    let [nx, ny, nz] = lattice.size;
    if nx.min(ny).min(nz) < 4 {
        return Err("QTAIM needs at least four samples along each axis");
    }
    let (_, inverse) = lattice.interchange().ok_or("Invalid density grid")?;
    let spacing = 1. / inverse.map(norm).into_iter().fold(0., f64::max);
    let mut grid = Grid {
        wave,
        canceled,
        lattice,
        values: &data.values,
        inverse,
        spacing,
    };

    let mut roots: Vec<Root> = Vec::new();
    let mut candidates = 0;
    let plane = nx * ny;
    let corners = [
        0,
        1,
        nx,
        nx + 1,
        plane,
        plane + 1,
        plane + nx,
        plane + nx + 1,
    ];
    for z in 1..nz - 2 {
        for y in 1..ny - 2 {
            check_cancel()?;
            for x in 1..nx - 2 {
                let base = x + nx * y + plane * z;
                // Bracket zero in each gradient component. Two adjacent
                // sampled extrema (e.g. a saddle near a hydrogen maximum)
                // can disappear in centered differences. Keep strict local
                // turns in the one-sided slopes too, but skip flat axes.
                let brackets = |stride: usize| {
                    let mut low = f32::INFINITY;
                    let mut high = f32::NEG_INFINITY;
                    for corner in corners {
                        let index = base + corner;
                        let left = grid.values[index - stride];
                        let center = grid.values[index];
                        let right = grid.values[index + stride];
                        if center < left.min(right) || center > left.max(right) {
                            return true;
                        }
                        let d = right - left;
                        low = low.min(d);
                        high = high.max(d);
                    }
                    low <= 0. && high >= 0. && low < high
                };
                if !brackets(1)
                    || !brackets(nx)
                    || !brackets(plane)
                    || corners
                        .iter()
                        .all(|&c| f64::from(grid.values[base + c]) < MIN_DENSITY)
                {
                    continue;
                }
                // Bound work on noisy or oscillating input without returning
                // a misleading partial molecular graph.
                candidates += 1;
                if candidates > 32768 || roots.len() >= 4096 {
                    return Err(
                        "Too many QTAIM candidates. Check the density grid or select a smaller region",
                    );
                }
                let seed = [x, y, z].map(|i| i as f64 + 0.5);
                if let Some(root) = grid.refine(seed)
                    && !roots.iter().any(|r| distance(r.grid, root.grid) < 1e-4)
                {
                    roots.push(root);
                }
            }
        }
    }

    let mut points = Vec::with_capacity(roots.len());
    for root in roots {
        check_cancel()?;
        let mut positive = root.curvature.iter().enumerate().filter(|(_, k)| **k > 0.);
        let Some((axis, _)) = positive.next() else {
            continue;
        };
        let kind = match positive.count() {
            0 => CriticalKind::Bond,
            1 => CriticalKind::Ring,
            _ => CriticalKind::Cage,
        };
        let position = lattice.point(root.grid);
        let mut path = Vec::new();
        if kind == CriticalKind::Bond
            && let Some(mut a) = grid.ascend(&root, root.directions[axis], -1.)
            && let Some(b) = grid.ascend(&root, root.directions[axis], 1.)
            && let Some((&start, &end)) = a.last().zip(b.last())
            && distance(start, end) > spacing * 0.5
        {
            a.reverse();
            a.push(position);
            a.extend(b);
            path = a;
        }
        let laplacian = root.curvature.iter().sum::<f64>() * ANGSTROM_PER_BOHR.powi(2);
        let ellipticity = (kind == CriticalKind::Bond).then(|| {
            let mut curvatures = root.curvature;
            curvatures.sort_by(f64::total_cmp);
            curvatures[0] / curvatures[1] - 1.
        });
        let energy = root.kinetic.map(|g| {
            let v = laplacian * 0.25 - 2. * g;
            EnergyDensity { g, v, h: g + v }
        });
        points.push(CriticalPoint {
            kind,
            position,
            density: root.density,
            laplacian,
            ellipticity,
            energy,
            path,
        });
    }
    check_cancel()?;
    Ok(points)
}

impl Grid<'_> {
    fn sample(&mut self, grid: Vector) -> Option<Sample> {
        if self.canceled.load(Ordering::Relaxed) {
            return None;
        }
        let Some(wave) = &mut self.wave else {
            return self.interpolate(grid);
        };
        let value = wave.evaluate(self.lattice.point(grid))?;
        if value.density < MIN_DENSITY {
            return None;
        }
        // Convert derivatives per bohr to Cartesian Å and differentiate
        // ln(ρ + ε), matching the interpolant used for density-only grids.
        let rho = value.density + MIN_DENSITY;
        let gradient = value.gradient.map(|d| d / (rho * ANGSTROM_PER_BOHR));
        let hessian = from_fn(|i| {
            from_fn(|j| {
                value.hessian[i][j] / (rho * ANGSTROM_PER_BOHR.powi(2)) - gradient[i] * gradient[j]
            })
        });
        Some(Sample {
            density: value.density,
            kinetic: value.kinetic,
            gradient,
            hessian,
        })
    }

    fn refine(&mut self, seed: Vector) -> Option<Root> {
        let mut grid = seed;
        for _ in 0..20 {
            let sample = self.sample(grid)?;
            let (curvature, directions) = eigen(sample.hessian);
            // A curvature below the f32 sample precision across one grid
            // step cannot reliably distinguish a saddle from a flat ridge.
            let noise = 8. * f64::from(f32::EPSILON) / self.spacing.powi(2);
            if curvature.iter().any(|k| !k.is_finite() || k.abs() <= noise) {
                return None;
            }
            let mut step = [0.; 3];
            for (k, v) in curvature.into_iter().zip(directions) {
                let t = -dot(sample.gradient, v) / k;
                step = from_fn(|i| step[i] + v[i] * t);
            }
            let delta = self.inverse.map(|axis| dot(axis, step));
            let length = norm(delta);
            if length < 1e-7 {
                return Some(Root {
                    grid,
                    density: sample.density,
                    kinetic: sample.kinetic,
                    curvature: curvature.map(|k| (sample.density + MIN_DENSITY) * k),
                    directions,
                });
            }
            grid = from_fn(|i| grid[i] + delta[i] / length.max(1.));
            if distance(seed, grid) > 1.5 {
                return None;
            }
        }
        None
    }

    // Integrate the unit Cartesian gradient with a midpoint step. Reduce
    // the step on tight bends. Only a converged (-,-,-) point can finish
    // a branch; clipping to a grid face would invent a path endpoint.
    fn ascend(&mut self, root: &Root, axis: Vector, sign: f64) -> Option<Vec<Vector>> {
        let step = 0.2 * self.spacing;
        let inverse = self.inverse;
        let advance = |grid: Vector, v: Vector, length: f64| {
            let t = length / norm(v);
            from_fn(|i| grid[i] + dot(inverse[i], v) * t)
        };
        let mut grid = advance(root.grid, axis, sign * step);
        let mut sample = self.sample(grid)?;
        if sample.density <= root.density {
            return None;
        }
        let mut path = Vec::new();
        for _ in 0..2048 {
            let position = self.lattice.point(grid);
            path.push(position);
            let mut length = step;
            loop {
                let trial = self.sample(advance(grid, sample.gradient, 0.5 * length));
                if let Some(mid) = trial
                    && dot(sample.gradient, mid.gradient) > 0.
                {
                    let next = advance(grid, mid.gradient, length);
                    if let Some(s) = self.sample(next)
                        && s.density > sample.density
                    {
                        grid = next;
                        sample = s;
                        break;
                    }
                }
                if length == step
                    && let Some(end) = self.refine(grid)
                    && end.curvature.iter().all(|&k| k < 0.)
                    && end.density >= sample.density
                    && distance(self.lattice.point(end.grid), position) <= 2. * step
                {
                    path.push(self.lattice.point(end.grid));
                    return Some(path);
                }
                length *= 0.5;
                if length < step / 64. {
                    return None;
                }
            }
        }
        None
    }
}
