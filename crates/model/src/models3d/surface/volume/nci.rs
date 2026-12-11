//! Non-covalent interaction samples from an electron density grid.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
//! Clean-room implementation from Contreras-García et al. (2011), Eq. 1
//! and the signed density described with Fig. 2, doi:10.1021/ct100641a.
//! Uses ReShiki's existing lattice and Jacobi solver. No external program
//! source, fitted atomic densities or reference output is used.

use super::{Field, Kind};
use crate::models3d::ellipsoids::eigen;
use reshiki_qcdata::ANGSTROM_PER_BOHR;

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
    let scale = ANGSTROM_PER_BOHR / (2. * (3. * std::f64::consts::PI.powi(2)).cbrt());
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
        let norm = gradient.iter().map(|x| x * x).sum::<f64>().sqrt();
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
        let (mut values, _) = eigen([[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]]);
        values.sort_unstable_by(f64::total_cmp);
        let middle = values[1];
        Some(Sample {
            index,
            rdg: scale * norm / (rho * rho.cbrt()),
            signed_density: if middle == 0. {
                0.
            } else {
                rho.copysign(middle)
            },
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{FieldData, Lattice};
    use super::*;

    // Analytic quadratics on a skew grid. Coordinates and coefficients
    // are chosen here so every sampled density is exactly representable.
    fn field(f: impl Fn([f64; 3]) -> f64) -> Field {
        let lattice = Lattice {
            size: [3; 3],
            origin: [-1.5, -1., -2.],
            axes: [[1., 0., 0.], [0.5, 1., 0.], [0., 0., 2.]],
        };
        let values = (0..27)
            .map(|i| {
                let p = [i % 3, i / 3 % 3, i / 9].map(f64::from);
                f(lattice.point(p)) as f32
            })
            .collect();
        FieldData {
            label: "Synthetic".into(),
            kind: Kind::Density,
            lattice,
            values,
        }
        .try_into()
        .unwrap()
    }

    #[test]
    fn skew_axes_and_mixed_curvature() {
        for sign in [-1., 1.] {
            // xy block has eigenvalues -1 and 3, zz is -2, before sign.
            // Dropping the xy derivative reverses the middle sign.
            let grid = field(|[x, y, z]| {
                32. + 3. * x + 4. * y + sign * (x * x / 2. + y * y / 2. + 2. * x * y - z * z)
            });
            let points: Vec<_> = samples(&grid).unwrap().collect();
            assert_eq!(points.len(), 1);
            let point = points[0];
            assert_eq!(point.index, 13);
            assert_eq!(point.signed_density, -sign * 32.);
            let expected = 5. * ANGSTROM_PER_BOHR
                / (2. * (3. * std::f64::consts::PI.powi(2) * 32_f64.powi(4)).cbrt());
            assert!((point.rdg - expected).abs() < 1e-14);
        }
    }

    #[test]
    fn two_overlapping_gaussians_have_an_attractive_saddle() {
        let pair = field(|[x, y, z]| {
            [-1.5, 1.5]
                .into_iter()
                .map(|a| (-((x - a).powi(2) + y * y + z * z)).exp())
                .sum()
        });
        let saddle = samples(&pair).unwrap().next().unwrap();
        assert_eq!(saddle.rdg, 0.);
        assert!((saddle.signed_density + 2. * (-2.25_f64).exp()).abs() < 1e-7);
    }

    #[test]
    fn vacuum_is_not_a_stationary_point() {
        assert_eq!(samples(&field(|_| 0.)).unwrap().count(), 0);
        let flat = samples(&field(|_| 0.01)).unwrap().next().unwrap();
        assert_eq!((flat.rdg, flat.signed_density), (0., 0.));
        assert!(samples(&field(|_| -1.)).is_err());
    }
}
