//! Small dense matrices in column-major order so an orbital's AO amplitudes
//! are contiguous. The overlap and seed operators are real symmetric.
use crate::Error;
use std::ops::{Index, IndexMut};

#[derive(Clone)]
pub(in crate::walsh) struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<f64>,
}

impl Matrix {
    pub fn from_fn(rows: usize, cols: usize, f: impl Fn(usize, usize) -> f64) -> Self {
        let mut data = Vec::with_capacity(rows * cols);
        for j in 0..cols {
            data.extend((0..rows).map(|i| f(i, j)));
        }
        Self { rows, cols, data }
    }

    pub fn nrows(&self) -> usize {
        self.rows
    }

    pub fn ncols(&self) -> usize {
        self.cols
    }

    pub fn col(&self, j: usize) -> &[f64] {
        &self.data[j * self.rows..(j + 1) * self.rows]
    }

    pub fn values(&self) -> &[f64] {
        &self.data
    }

    pub fn transpose(&self) -> Self {
        Self::from_fn(self.cols, self.rows, |i, j| self[(j, i)])
    }

    pub fn mul(&self, rhs: &Self) -> Self {
        assert_eq!(self.cols, rhs.rows);
        let mut out = Self::from_fn(self.rows, rhs.cols, |_, _| 0.);
        for (j, dst) in out.data.chunks_mut(self.rows).enumerate() {
            for (k, &weight) in rhs.col(j).iter().enumerate() {
                for (v, &x) in dst.iter_mut().zip(self.col(k)) {
                    *v += weight * x;
                }
            }
        }
        out
    }
}

impl Index<(usize, usize)> for Matrix {
    type Output = f64;
    fn index(&self, (i, j): (usize, usize)) -> &f64 {
        &self.data[j * self.rows + i]
    }
}

impl IndexMut<(usize, usize)> for Matrix {
    fn index_mut(&mut self, (i, j): (usize, usize)) -> &mut f64 {
        &mut self.data[j * self.rows + i]
    }
}

pub(in crate::walsh) struct Eigen {
    pub values: Vec<f64>,
    pub vectors: Matrix,
}

impl Eigen {
    /// Cyclic Jacobi diagonalization. Accumulate orthogonal column rotations,
    /// then order eigenpairs by increasing eigenvalue for reproducible seeds.
    pub fn symmetric(mut a: Matrix) -> Result<Self, Error> {
        let n = a.rows;
        if n == 0 || a.cols != n || a.data.iter().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("Invalid symmetric orbital matrix".into()));
        }
        let mut u = Matrix::from_fn(n, n, |i, j| f64::from(u8::from(i == j)));
        let scale = a.data.iter().fold(0_f64, |s, x| s.max(x.abs()));
        let tolerance = 8. * f64::EPSILON * scale;
        for _ in 0..64 {
            let mut converged = true;
            for q in 1..n {
                for p in 0..q {
                    let cross = a[(p, q)];
                    if cross.abs() <= tolerance {
                        continue;
                    }
                    converged = false;
                    let tau = (a[(q, q)] - a[(p, p)]) / (2. * cross);
                    let t = tau.signum() / (tau.abs() + tau.hypot(1.));
                    let c = 1. / t.hypot(1.);
                    let s = c * t;
                    a[(p, p)] -= t * cross;
                    a[(q, q)] += t * cross;
                    a[(p, q)] = 0.;
                    a[(q, p)] = 0.;
                    for i in 0..n {
                        if i != p && i != q {
                            let (x, y) = (a[(i, p)], a[(i, q)]);
                            let (left, right) = (c * x - s * y, s * x + c * y);
                            a[(i, p)] = left;
                            a[(p, i)] = left;
                            a[(i, q)] = right;
                            a[(q, i)] = right;
                        }
                        let (x, y) = (u[(i, p)], u[(i, q)]);
                        u[(i, p)] = c * x - s * y;
                        u[(i, q)] = s * x + c * y;
                    }
                }
            }
            if converged {
                let mut order: Vec<_> = (0..n).collect();
                order.sort_by(|&i, &j| a[(i, i)].total_cmp(&a[(j, j)]));
                return Ok(Self {
                    values: order.iter().map(|&i| a[(i, i)]).collect(),
                    vectors: Matrix::from_fn(n, n, |i, j| u[(i, order[j])]),
                });
            }
        }
        Err(Error::Invalid(
            "Orbital eigensolver did not converge".into(),
        ))
    }

    /// Apply a scalar function to the spectrum: U f(Λ) Uᵀ.
    pub fn recompose(&self, f: impl Fn(f64) -> f64) -> Matrix {
        let weights: Vec<_> = self.values.iter().copied().map(f).collect();
        let u = &self.vectors;
        Matrix::from_fn(u.rows, u.cols, |i, j| u[(i, j)] * weights[j]).mul(&u.transpose())
    }
}
