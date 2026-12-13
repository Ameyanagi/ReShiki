//! Non-covalent interaction samples from an electron density grid.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
//! Clean-room implementation from Contreras-García et al. (2011), Eq. 1
//! and the signed density described with Fig. 2, doi:10.1021/ct100641a.
//! Uses ReShiki's existing lattice and Jacobi solver. No external program
//! source, fitted atomic densities or reference output is used.

mod promolecule;

pub use super::super::orbital::derivatives::{Properties, Wavefunction};

pub use promolecule::{fragments, igm, promolecular};

use super::{Field, FieldData, Kind, Lattice};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::models3d::ellipsoids::eigen;
use reshiki_qcdata::{ANGSTROM_PER_BOHR, Frame, Orbitals, esp::worker_count};

/// Sites outside the density cutoff, in vacuum or at the lattice boundary.
/// Keep these well above any RDG isosurface and exclude them from scatter plots.
pub const MASKED_RDG: f32 = 100.;
const GRID_ERROR: &str = "The interaction grid is too large or invalid. Try a larger spacing.";

/// Negative, zero and positive signed density, shared by the surface,
/// the legend and the scatter plot. The ESP convention has opposite poles.
#[derive(Clone, Copy, PartialEq)]
pub struct ContactRamp([[u8; 3]; 3]);

impl ContactRamp {
    pub fn new(palette: &crate::palette::Palette) -> Self {
        use crate::palette::{Hue, Row};
        Self([Hue::Blue, Hue::Green, Hue::Red].map(|h| palette.swatch(h, Row::Strong)))
    }

    pub fn color(self, t: f32) -> [u8; 3] {
        let [negative, mut rgb, positive] = self.0;
        let end = if t < 0.5 { negative } else { positive };
        let amount = (t * 2. - 1.).abs().min(1.);
        for (channel, target) in rgb.iter_mut().zip(end) {
            *channel =
                (f32::from(*channel) * (1. - amount) + f32::from(target) * amount).round() as u8;
        }
        rgb
    }
}

fn check_cancel(canceled: &AtomicBool) -> Result<(), &'static str> {
    if canceled.load(Ordering::Relaxed) {
        Err("Interaction analysis canceled")
    } else {
        Ok(())
    }
}

/// Only explicit core counts establish a valence-only result. Some imports
/// omit this metadata, so the generic label makes no all-electron claim.
pub fn wavefunction_label(orbitals: &Orbitals) -> &'static str {
    if orbitals.core_electrons.iter().any(|&n| n > 0) {
        "Wavefunction density (valence only)"
    } else {
        "Wavefunction density"
    }
}

/// Spin-summed density in electrons/bohr³ on a lattice spaced by `step` Å.
/// This includes only the electrons represented by the occupied orbitals.
pub fn wavefunction(
    frame: &Frame,
    orbitals: &Orbitals,
    step: f32,
    canceled: &AtomicBool,
) -> Result<Field, String> {
    let workers = worker_count(usize::MAX).saturating_sub(1).max(1);
    // Use a dilute contour to size the box, retaining the density tails for NCI.
    let (lattice, values) = super::super::density_volume(
        frame,
        orbitals,
        1e-5,
        step,
        super::MAX_VALUES / 2,
        workers,
        canceled,
    )?
    .ok_or(GRID_ERROR)?;
    Ok(FieldData {
        label: wavefunction_label(orbitals).into(),
        kind: Kind::Density,
        lattice,
        values,
    }
    .try_into()?)
}

/// RDG directly from occupied Gaussian derivatives in atomic units. Spacing
/// affects the position of samples, not the derivative stencil. Match the
/// boundary and cutoff masks of imported grids so the mesh stays enclosed.
pub fn wavefunction_rdg(
    frame: &Frame,
    orbitals: &Orbitals,
    step: f32,
    cutoff: f32,
    canceled: &AtomicBool,
) -> Result<[Arc<Field>; 2], String> {
    check_cancel(canceled)?;
    if !cutoff.is_finite() || cutoff <= 0. {
        return Err("The NCI density cutoff must be finite and positive".into());
    }
    let wave = Wavefunction::new(frame, orbitals)?;
    let lattice = wave
        .lattice(frame, step, super::MAX_VALUES / 2)
        .ok_or(GRID_ERROR)?;
    let workers = worker_count(usize::MAX).saturating_sub(1).max(1);
    let values = wave.map_grid(lattice, workers, canceled, |p| {
        let rho = p.density;
        if rho <= 0. || rho > f64::from(cutoff) {
            return (MASKED_RDG, 0.);
        }
        let (s, signed) = reduced(rho, p.gradient, p.hessian);
        // Deep in the vacuum the ratio can exceed the field representation.
        (s.min(f64::from(MASKED_RDG)) as f32, signed as f32)
    })?;
    let [nx, ny, nz] = lattice.size;
    let (gradient, signed) = values
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            let (x, y, z) = (i % nx, i / nx % ny, i / (nx * ny));
            if x == 0 || x + 1 == nx || y == 0 || y + 1 == ny || z == 0 || z + 1 == nz {
                (MASKED_RDG, 0.)
            } else {
                v
            }
        })
        .unzip();
    pair(
        lattice,
        format!("RDG · {}", wavefunction_label(orbitals)),
        gradient,
        signed,
    )
}

/// The gradient is in atomic units. Only the inertia of the Hessian is used.
fn reduced(rho: f64, gradient: [f64; 3], hessian: [[f64; 3]; 3]) -> (f64, f64) {
    let norm = gradient.iter().map(|x| x * x).sum::<f64>().sqrt();
    let scale = 1. / (2. * (3. * std::f64::consts::PI.powi(2)).cbrt());
    let (mut values, _) = eigen(hessian);
    values.sort_unstable_by(f64::total_cmp);
    let signed = if values[1] == 0. {
        0.
    } else {
        rho.copysign(values[1])
    };
    (scale * norm / (rho * rho.cbrt()), signed)
}

/// Paired RDG and sign(λ₂)ρ fields, in the same order and on the same
/// lattice as the density. The upper cutoff is in electrons/bohr³.
pub fn rdg(density: &Field, cutoff: f32, canceled: &AtomicBool) -> Result<[Arc<Field>; 2], String> {
    if !cutoff.is_finite() || cutoff <= 0. {
        return Err("The NCI density cutoff must be finite and positive".into());
    }
    check_cancel(canceled)?;
    let data = density.data();
    let mut gradient = vec![MASKED_RDG; data.values.len()];
    let mut signed = vec![0.; data.values.len()];
    for sample in samples(density)? {
        check_cancel(canceled)?;
        if data.values[sample.index] <= cutoff {
            gradient[sample.index] = sample.rdg.min(f64::from(MASKED_RDG)) as f32;
            signed[sample.index] = sample.signed_density as f32;
        }
    }
    pair(
        data.lattice,
        format!("RDG · {}", data.label),
        gradient,
        signed,
    )
}

fn pair(
    lattice: Lattice,
    label: String,
    gradient: Vec<f32>,
    signed: Vec<f32>,
) -> Result<[Arc<Field>; 2], String> {
    let field = |kind, label, values| {
        Field::try_from(FieldData {
            kind,
            label,
            lattice,
            values,
        })
        .map(Arc::new)
    };
    Ok([
        field(Kind::Gradient, label, gradient)?,
        field(Kind::Scalar, "sign(λ₂)ρ".into(), signed)?,
    ])
}

#[derive(Debug, Clone, Copy)]
pub struct Sample {
    /// Index in the input field (first axis fastest).
    pub index: usize,
    /// Dimensionless reduced density gradient.
    pub rdg: f64,
    /// Density in electrons/bohr³ times the sign of the middle Hessian eigenvalue.
    pub signed_density: f64,
}

/// Stream the interior samples of an electron density in electrons/bohr³.
/// Central differences require one voxel on each side. Vacuum has undefined
/// RDG and is omitted, so it cannot create a spurious low-gradient region.
/// The result approximates derivatives at the resolution of the input grid.
pub fn samples(field: &Field) -> Result<impl Iterator<Item = Sample> + '_, &'static str> {
    let data = field.data();
    if data.kind != Kind::Density || data.values.iter().any(|&v| v < 0.) {
        return Err("NCI needs a nonnegative electron density field");
    }
    let [nx, ny, nz] = data.lattice.size;
    if nx.min(ny).min(nz) < 3 {
        return Err("NCI needs at least three samples along each axis");
    }
    let (_, inverse) = data.lattice.interchange().ok_or("Invalid density grid")?;
    let strides = [1, nx, nx * ny];
    let indices = (1..nz - 1).flat_map(move |z| {
        (1..ny - 1).flat_map(move |y| {
            let row = nx * (y + ny * z);
            row + 1..row + nx - 1
        })
    });
    Ok(indices.filter_map(move |index| {
        let at = |i: usize| f64::from(data.values[i]);
        let rho = at(index);
        if rho == 0. {
            return None;
        }
        let d = strides.map(|h| (at(index + h) - at(index - h)) / 2.);
        let gradient = std::array::from_fn::<_, 3, _>(|k| {
            d[0] * inverse[0][k] + d[1] * inverse[1][k] + d[2] * inverse[2][k]
        });
        // The grid Hessian is A H Aᵀ for voxel vectors A. Congruence
        // preserves the counts of positive, negative and zero eigenvalues,
        // hence the sign of the middle one, even for a skew lattice.
        let [xx, yy, zz] = strides.map(|h| at(index + h) - 2. * rho + at(index - h));
        let mixed = |a, b| {
            (at(index + a + b) - at(index + a - b) - at(index - a + b) + at(index - a - b)) / 4.
        };
        let xy = mixed(1, nx);
        let xz = mixed(1, nx * ny);
        let yz = mixed(nx, nx * ny);
        let (rdg, signed_density) = reduced(
            rho,
            gradient.map(|v| v * ANGSTROM_PER_BOHR),
            [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]],
        );
        Some(Sample {
            index,
            rdg,
            signed_density,
        })
    }))
}

#[cfg(test)]
mod tests;
