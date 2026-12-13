// SPDX-License-Identifier: MIT OR Apache-2.0
//! Analytic derivatives of ReShiki's real occupied Gaussian orbitals.
//! All derivatives use bohr, even when callers pass a model position in Å.

use super::{
    Lattice,
    density::{Basis, sample_grid},
};
use reshiki_qcdata::{ANGSTROM_PER_BOHR, Frame, Orbitals};
use std::{
    array::from_fn,
    ops::{Add, Div, Mul, Sub},
    sync::atomic::AtomicBool,
};

/// Spin-summed point properties in atomic units.
#[derive(Debug, Clone, Copy)]
pub struct Properties {
    pub density: f64,
    pub gradient: [f64; 3],
    pub hessian: [[f64; 3]; 3],
    /// Positive orbital kinetic energy density in hartree/bohr³. Omitted
    /// when core electrons are excluded or occupations do not account for
    /// all electrons. Matching the electron count does not verify a method.
    pub kinetic: Option<f64>,
}

/// Prepared occupied basis and reusable point workspace.
pub struct Wavefunction<'a> {
    basis: Basis<'a>,
    complete: bool,
    scratch: Vec<Jet>,
}

impl<'a> Wavefunction<'a> {
    pub fn new(frame: &Frame, orbitals: &'a Orbitals) -> Result<Self, String> {
        let basis = Basis::new(frame, orbitals)?;
        if basis.rows.is_empty() {
            return Err("No occupied orbitals for density analysis".into());
        }
        // FCHK and Molden readers omit all-zero core arrays. Also check the
        // occupation sum to catch unreported missing core or valence electrons.
        let complete = orbitals.core_electrons.iter().all(|&n| n == 0)
            && (basis.electrons - frame.electrons() as f64).abs() <= 1e-5;
        Ok(Self {
            scratch: vec![Jet::default(); basis.n_ao],
            basis,
            complete,
        })
    }

    /// Returns None for a non-finite position or derivative.
    pub fn evaluate(&mut self, point_angstrom: [f64; 3]) -> Option<Properties> {
        let point = point_angstrom.map(|v| v / ANGSTROM_PER_BOHR);
        if !point.into_iter().all(f64::is_finite) {
            return None;
        }
        properties(&self.basis, point, &mut self.scratch, self.complete)
    }

    pub(in crate::models3d::surface) fn lattice(
        &self,
        frame: &Frame,
        step: f32,
        max: usize,
    ) -> Option<Lattice> {
        self.basis.lattice(frame, 1e-5, step, max)
    }

    /// Map each point directly to the two output fields. Never allocate
    /// a volume of Hessians or retain per-orbital grids.
    pub(in crate::models3d::surface) fn map_grid(
        &self,
        lattice: Lattice,
        workers: usize,
        canceled: &AtomicBool,
        map: impl Fn(Properties) -> (f32, f32) + Sync,
    ) -> Result<Vec<(f32, f32)>, String> {
        sample_grid(lattice, self.basis.n_ao, workers, canceled, |point, ao| {
            // Non-finite field samples fail validation at construction.
            properties(&self.basis, point, ao, false).map_or((f32::NAN, f32::NAN), &map)
        })
    }
}

// The six independent Cartesian Hessian entries in a fixed order.
const IJ: [(usize, usize); 6] = [(0, 0), (1, 1), (2, 2), (0, 1), (0, 2), (1, 2)];

/// A scalar and its first two derivatives. The existing solid harmonic
/// recurrence runs on these values, without divisions by x, y or z at nodes.
#[derive(Clone, Copy, Default)]
struct Jet {
    value: f64,
    grad: [f64; 3],
    hess: [f64; 6],
}
impl From<f64> for Jet {
    fn from(value: f64) -> Self {
        Self {
            value,
            ..Self::default()
        }
    }
}
// from_fn visits exactly the indices of the same-sized input arrays.
#[allow(clippy::indexing_slicing)]
impl Add for Jet {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self {
            value: self.value + b.value,
            grad: from_fn(|i| self.grad[i] + b.grad[i]),
            hess: from_fn(|i| self.hess[i] + b.hess[i]),
        }
    }
}
#[allow(clippy::indexing_slicing)]
impl Sub for Jet {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self {
            value: self.value - b.value,
            grad: from_fn(|i| self.grad[i] - b.grad[i]),
            hess: from_fn(|i| self.hess[i] - b.hess[i]),
        }
    }
}
impl Mul<Jet> for f64 {
    type Output = Jet;
    fn mul(self, b: Jet) -> Jet {
        Jet {
            value: self * b.value,
            grad: b.grad.map(|v| self * v),
            hess: b.hess.map(|v| self * v),
        }
    }
}
impl Div<f64> for Jet {
    type Output = Self;
    fn div(self, b: f64) -> Self {
        Self {
            value: self.value / b,
            grad: self.grad.map(|v| v / b),
            hess: self.hess.map(|v| v / b),
        }
    }
}
// Product rule for each derivative. IJ enumerates valid Cartesian axes.
#[allow(clippy::suspicious_arithmetic_impl, clippy::indexing_slicing)]
impl Mul for Jet {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self {
            value: self.value * b.value,
            grad: from_fn(|i| self.value * b.grad[i] + self.grad[i] * b.value),
            hess: from_fn(|k| {
                let (i, j) = IJ[k];
                self.value * b.hess[k]
                    + self.hess[k] * b.value
                    + self.grad[i] * b.grad[j]
                    + self.grad[j] * b.grad[i]
            }),
        }
    }
}

// All indices below are the three spatial coordinates or the six entries in IJ.
#[allow(clippy::indexing_slicing)]
fn properties(
    basis: &Basis<'_>,
    point: [f64; 3],
    ao: &mut [Jet],
    complete: bool,
) -> Option<Properties> {
    let mut remaining = &mut *ao;
    for (shell, angular) in &basis.shells {
        let (block, rest) = remaining.split_at_mut(angular.len());
        remaining = rest;
        let d: [f64; 3] = from_fn(|i| point[i] - shell.centre[i]);
        let r2 = d.iter().map(|x| x * x).sum::<f64>();
        // Differentiate each contraction with respect to r², then apply
        // ∂ᵢ R = 2xᵢR′ and ∂ᵢⱼ R = 2δᵢⱼR′ + 4xᵢxⱼR″.
        let (mut value, mut first, mut second) = (0., 0., 0.);
        for &(a, w) in &shell.primitives {
            let t = w * (-a * r2).exp();
            value += t;
            first -= 2. * a * t;
            second += 4. * a * a * t;
        }
        let radial = Jet {
            value,
            grad: d.map(|x| x * first),
            hess: IJ.map(|(i, j)| d[i] * d[j] * second + if i == j { first } else { 0. }),
        };
        let [x, y, z] = from_fn(|i| Jet {
            value: d[i],
            grad: from_fn(|j| f64::from(i == j)),
            ..Jet::default()
        });
        let radius = Jet {
            value: r2,
            grad: d.map(|x| 2. * x),
            hess: [2., 2., 2., 0., 0., 0.],
        };
        for (a, out) in angular.iter().zip(block) {
            *out = radial * a.at(x, y, z, radius);
        }
    }
    let mut rho = Jet::default();
    let mut kinetic = 0.;
    for &(occupation, row) in &basis.rows {
        let psi = row
            .iter()
            .zip(ao.iter())
            .fold(Jet::default(), |sum, (&c, &a)| sum + c * a);
        rho = rho + occupation * (psi * psi);
        if complete {
            kinetic += 0.5 * occupation * psi.grad.iter().map(|v| v * v).sum::<f64>();
        }
    }
    let [xx, yy, zz, xy, xz, yz] = rho.hess;
    (rho.value.is_finite()
        && kinetic.is_finite()
        && rho.grad.into_iter().chain(rho.hess).all(f64::is_finite))
    .then_some(Properties {
        density: rho.value,
        gradient: rho.grad,
        hessian: [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]],
        kinetic: complete.then_some(kinetic),
    })
}
