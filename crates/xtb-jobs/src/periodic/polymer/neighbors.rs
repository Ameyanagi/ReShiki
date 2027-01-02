//! Fractional cell bins. Bounds use reciprocal lengths, so skew cells and
//! multiple images of one atom inside the cutoff are handled alike.

use super::{Failure, Mat3};
use glam::{DMat3, DVec3, IVec3};

pub(super) struct Cell {
    pub matrix: DMat3,
    pub inv: DMat3,
    reciprocal_lengths: DVec3,
}

impl Cell {
    pub fn new(rows: Mat3) -> Result<Self, Failure> {
        // glam stores the three supplied lattice vectors as columns.
        let matrix = DMat3::from_cols_array_2d(&rows);
        if !matrix.is_finite() || matrix.determinant().abs() < 1e-8 {
            return Err(Failure::Other(
                "Polymer FF requires a nonsingular periodic cell".into(),
            ));
        }
        let inv = matrix.inverse();
        let reciprocal_lengths = DVec3::from_array(
            inv.transpose()
                .to_cols_array_2d()
                .map(|r| DVec3::from_array(r).length()),
        );
        if !reciprocal_lengths.is_finite() || reciprocal_lengths.max_element() > 1. / 4. {
            return Err(Failure::Other("Polymer FF requires at least 4 Å between opposite cell faces. Use a larger supercell.".into()));
        }
        Ok(Self {
            matrix,
            inv,
            reciprocal_lengths,
        })
    }

    pub fn pairs(
        &self,
        positions: &[DVec3],
        radius: f64,
        mut emit: impl FnMut(usize, usize, IVec3, f64),
    ) {
        let reach = self.reciprocal_lengths * radius;
        // Limit empty bins for sparse cells. Each axis needs only the bins
        // overlapping [s_i - reach, s_i + reach] on the infinite lattice.
        let count = (2.0 / reach)
            .floor()
            .clamp(
                DVec3::ONE,
                DVec3::splat((positions.len() as f64).cbrt().ceil() * 2.),
            )
            .as_ivec3();
        let index = |bin: IVec3| ((bin.x * count.y + bin.y) * count.z + bin.z) as usize;
        let mut bins = vec![Vec::new(); (count.x * count.y * count.z) as usize];
        let mut images = Vec::with_capacity(positions.len());
        for (i, &p) in positions.iter().enumerate() {
            let s = self.inv * p;
            let image = s.floor();
            let wrapped = s - image;
            let bin = (wrapped * count.as_dvec3())
                .as_ivec3()
                .min(count - IVec3::ONE);
            bins[index(bin)].push(i);
            images.push((wrapped, image.as_ivec3(), self.matrix * wrapped));
        }
        for (i, &(s, si, origin)) in images.iter().enumerate() {
            let lo = ((s - reach) * count.as_dvec3()).floor().as_ivec3();
            let hi = ((s + reach) * count.as_dvec3()).floor().as_ivec3();
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let bin = IVec3::new(x, y, z);
                        let wrapped = bin.rem_euclid(count);
                        let image = (bin - wrapped) / count;
                        let center = origin - self.matrix * image.as_dvec3();
                        for &j in &bins[index(wrapped)] {
                            if j < i || (i == j && image.to_array() <= [0; 3]) {
                                continue;
                            }
                            let r2 = images[j].2.distance_squared(center);
                            if r2 < radius * radius {
                                emit(i, j, si + image - images[j].1, r2);
                            }
                        }
                    }
                }
            }
        }
    }
}
