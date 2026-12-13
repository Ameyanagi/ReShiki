//! Local tensor-product Hermite interpolation of the sampled density.

use super::{Grid, MIN_DENSITY, Matrix, Sample, Vector, dot, from_fn};

struct Basis {
    index: [usize; 6],
    // Weights for value, first and second derivative in lattice coordinates.
    weights: [[f64; 3]; 6],
}

impl Basis {
    fn new(p: f64, size: usize, stride: usize) -> Self {
        let cell = (p as usize).min(size - 3);
        let index = from_fn(|i| (cell + i).saturating_sub(2).min(size - 1) * stride);
        let mut weights = [[0.; 3]; 6];
        // Quintic Hermite basis for the value, slope and curvature at each
        // endpoint. Shared nodal derivatives keep even the Hessian continuous
        // across faces, including a saddle exactly on a lattice point.
        let t = p - cell as f64;
        for (center, u, sign) in [(2, t, 1.), (3, 1. - t, -1.)] {
            let v = 1. - u;
            let value = [
                v.powi(3) * (1. + 3. * u + 6. * u * u),
                -30. * u * u * v * v,
                -60. * u * v * (1. - 2. * u),
            ];
            let slope = [
                u * v.powi(3) * (1. + 3. * u),
                v * v * (1. + 2. * u - 15. * u * u),
                -12. * u * v * (3. - 5. * u),
            ];
            let curvature = [
                0.5 * u * u * v.powi(3),
                0.5 * u * v * v * (2. - 5. * u),
                v * (1. - 8. * u + 10. * u * u),
            ];
            let node = cell + center - 2;
            // Five-point centered derivatives, reduced to three at the
            // first/last interior node where only one neighbour remains.
            for (d, orientation) in [1., sign, 1.].into_iter().enumerate() {
                weights[center][d] += orientation * value[d];
                let g = orientation * sign * slope[d];
                let h = orientation * curvature[d];
                if node >= 2 && node + 2 < size {
                    weights[center - 2][d] += (g - h) / 12.;
                    weights[center - 1][d] += (-8. * g + 16. * h) / 12.;
                    weights[center][d] -= 2.5 * h;
                    weights[center + 1][d] += (8. * g + 16. * h) / 12.;
                    weights[center + 2][d] -= (g + h) / 12.;
                } else {
                    weights[center - 1][d] += h - 0.5 * g;
                    weights[center][d] -= 2. * h;
                    weights[center + 1][d] += h + 0.5 * g;
                }
            }
        }
        Self { index, weights }
    }
}

impl Grid<'_> {
    pub(super) fn interpolate(&self, grid: Vector) -> Option<Sample> {
        let size = self.lattice.size;
        if !grid
            .into_iter()
            .zip(size)
            .all(|(t, n)| (1.0..=(n - 2) as f64).contains(&t))
        {
            return None;
        }
        let strides = [1, size[0], size[0] * size[1]];
        let [x, y, z] = from_fn(|i| Basis::new(grid[i], size[i], strides[i]));
        let mut log_density = 0.;
        let mut g = [0.; 3];
        let [mut xx, mut xy, mut xz, mut yy, mut yz, mut zz] = [0.; 6];
        for (k, [w, dw, ddw]) in z.index.into_iter().zip(z.weights) {
            for (j, [v, dv, ddv]) in y.index.into_iter().zip(y.weights) {
                let [mut f, mut df, mut ddf] = [0.; 3];
                for (i, [u, du, ddu]) in x.index.into_iter().zip(x.weights) {
                    let sample = (f64::from(self.values[i + j + k]) + MIN_DENSITY).ln();
                    f += sample * u;
                    df += sample * du;
                    ddf += sample * ddu;
                }
                log_density += f * v * w;
                g[0] += df * v * w;
                g[1] += f * dv * w;
                g[2] += f * v * dw;
                xx += ddf * v * w;
                xy += df * dv * w;
                xz += df * v * dw;
                yy += f * ddv * w;
                yz += f * dv * dw;
                zz += f * v * ddw;
            }
        }
        let density = log_density.exp() - MIN_DENSITY;
        if density < MIN_DENSITY {
            return None;
        }
        // For grid coordinates q = B (r − origin), transform both
        // derivatives back to Å: grad_r = Bᵀ grad_q and H_r = Bᵀ H_q B.
        let h = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]];
        let bt: Matrix = from_fn(|i| self.inverse.map(|row| row[i]));
        let gradient = bt.map(|row| dot(row, g));
        let hessian = bt.map(|row| {
            let column = h.map(|r| dot(row, r));
            bt.map(|r| dot(r, column))
        });
        Some(Sample {
            density,
            kinetic: None,
            gradient,
            hessian,
        })
    }
}
