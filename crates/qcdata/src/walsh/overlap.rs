//! Contracted Gaussian two-center overlaps in canonical xTB AO order.
//! The SCF overlap is a same-geometry metric. Following orbitals needs the bra
//! centered at the old geometry and the ket centered at the new one.
use crate::{ANGSTROM_PER_BOHR, BasisSet, Error, Shell, primitive_norm};
use std::f64::consts::PI;

pub(crate) type Term = ([usize; 3], f64);

/// Normalized real solid harmonics relative to the axial primitive norm:
/// Cartesian x,y,z for p, then m = −l…l for pure d and f.
pub(crate) fn harmonics(l: u8) -> Result<Vec<Vec<Term>>, Error> {
    let term = |x, y, z, c| ([x, y, z], c);
    let d = 3_f64.sqrt();
    let a = (5. / 8_f64).sqrt();
    let b = (3. / 8_f64).sqrt();
    let c = 15_f64.sqrt();
    Ok(match l {
        0 => vec![vec![term(0, 0, 0, 1.)]],
        1 => vec![
            vec![term(1, 0, 0, 1.)],
            vec![term(0, 1, 0, 1.)],
            vec![term(0, 0, 1, 1.)],
        ],
        2 => vec![
            vec![term(1, 1, 0, d)],
            vec![term(0, 1, 1, d)],
            vec![term(0, 0, 2, 1.), term(2, 0, 0, -0.5), term(0, 2, 0, -0.5)],
            vec![term(1, 0, 1, d)],
            vec![term(2, 0, 0, d / 2.), term(0, 2, 0, -d / 2.)],
        ],
        3 => vec![
            vec![term(2, 1, 0, 3. * a), term(0, 3, 0, -a)],
            vec![term(1, 1, 1, c)],
            vec![term(0, 1, 2, 4. * b), term(2, 1, 0, -b), term(0, 3, 0, -b)],
            vec![term(0, 0, 3, 1.), term(2, 0, 1, -1.5), term(0, 2, 1, -1.5)],
            vec![term(1, 0, 2, 4. * b), term(3, 0, 0, -b), term(1, 2, 0, -b)],
            vec![term(2, 0, 1, c / 2.), term(0, 2, 1, -c / 2.)],
            vec![term(3, 0, 0, a), term(1, 2, 0, -3. * a)],
        ],
        _ => {
            return Err(Error::Unsupported(
                "Path orbitals support xTB shells through f".into(),
            ));
        }
    })
}

pub(crate) struct GaussianShell {
    pub center: [f64; 3],
    pub l: usize,
    pub offset: usize,
    pub angular: Vec<Vec<Term>>,
    pub primitives: Vec<(f64, f64)>,
}

fn prepare(basis: &BasisSet, xyz: &[[f64; 3]]) -> Result<(Vec<GaussianShell>, usize), Error> {
    prepare_with(basis, xyz, |s| {
        s.validate(xyz.len())?;
        let angular = harmonics(s.l)?;
        if angular.len() != s.n_functions() {
            return Err(Error::Unsupported(
                "Path orbitals require pure d and f shells".into(),
            ));
        }
        Ok(angular)
    })
}

pub(crate) fn prepare_with(
    basis: &BasisSet,
    xyz: &[[f64; 3]],
    angular: impl Fn(&Shell) -> Result<Vec<Vec<Term>>, Error>,
) -> Result<(Vec<GaussianShell>, usize), Error> {
    let mut offset = 0;
    let mut shells = Vec::new();
    for s in &basis.shells {
        let angular = angular(s)?;
        let norm = crate::contraction_overlap(s).sqrt();
        shells.push(GaussianShell {
            center: xyz[s.atom as usize].map(|v| v / ANGSTROM_PER_BOHR),
            l: usize::from(s.l),
            offset,
            angular,
            primitives: s
                .exponents_per_bohr2
                .iter()
                .zip(&s.coefficients)
                .map(|(&e, &d)| (e, d / norm * primitive_norm(e, s.l)))
                .collect(),
        });
        offset += s.n_functions();
    }
    Ok((shells, offset))
}

/// E[(x-A)^i (x-B)^j] under the normalized Gaussian product.
pub(crate) fn moments(a: f64, b: f64, variance: f64, la: usize, lb: usize) -> [[f64; 4]; 4] {
    let mut t = [[0.; 4]; 4];
    t[0][0] = 1.;
    for j in 0..lb {
        t[0][j + 1] = b * t[0][j]
            + if j > 0 {
                j as f64 * variance * t[0][j - 1]
            } else {
                0.
            };
    }
    for i in 0..la {
        for j in 0..=lb {
            let mut next = a * t[i][j];
            if i > 0 {
                next += i as f64 * variance * t[i - 1][j];
            }
            if j > 0 {
                next += j as f64 * variance * t[i][j - 1];
            }
            t[i + 1][j] = next;
        }
    }
    t
}

/// Primitive pairs with ab·r²/(a+b) above this contribute below e⁻⁵⁰.
pub(super) const UNSCREENED: f64 = 50.;

pub(super) fn matrix(
    left: &BasisSet,
    a: &[[f64; 3]],
    right: &BasisSet,
    b: &[[f64; 3]],
    canceled: &impl Fn() -> bool,
) -> Result<Vec<f64>, Error> {
    screened(left, a, right, b, UNSCREENED, canceled)
}

/// [`matrix`], skipping primitive pairs with ab·r²/(a+b) above `cutoff` as the
/// xTB SCF does, so a same-geometry metric equals the SCF's overlap.
pub(super) fn screened(
    left: &BasisSet,
    a: &[[f64; 3]],
    right: &BasisSet,
    b: &[[f64; 3]],
    cutoff: f64,
    canceled: &impl Fn() -> bool,
) -> Result<Vec<f64>, Error> {
    let (left, n) = prepare(left, a)?;
    let (right, m) = prepare(right, b)?;
    let count = n
        .checked_mul(m)
        .filter(|&k| k <= crate::MAX_COEFFICIENTS)
        .ok_or_else(|| Error::Invalid("Path AO overlap exceeds the coefficient limit".into()))?;
    let mut out = vec![0.; count];
    for bra in &left {
        if canceled() {
            return Err(Error::Invalid("Path orbital analysis canceled".into()));
        }
        for ket in &right {
            let d: [f64; 3] = std::array::from_fn(|k| ket.center[k] - bra.center[k]);
            let r2 = d.iter().map(|x| x * x).sum::<f64>();
            for &(alpha, ca) in &bra.primitives {
                for &(beta, cb) in &ket.primitives {
                    let sum = alpha + beta;
                    let exponent = alpha * beta * r2 / sum;
                    if exponent > cutoff {
                        continue;
                    }
                    let prefactor = ca * cb * (PI / sum).powf(1.5) * (-exponent).exp();
                    let t = d.map(|delta| {
                        moments(
                            beta / sum * delta,
                            -alpha / sum * delta,
                            0.5 / sum,
                            bra.l,
                            ket.l,
                        )
                    });
                    for (i, left) in bra.angular.iter().enumerate() {
                        for (j, right) in ket.angular.iter().enumerate() {
                            let mut angular = 0.;
                            for &(x, c) in left {
                                for &(y, e) in right {
                                    angular += c
                                        * e
                                        * t[0][x[0]][y[0]]
                                        * t[1][x[1]][y[1]]
                                        * t[2][x[2]][y[2]];
                                }
                            }
                            out[(bra.offset + i) * m + ket.offset + j] += prefactor * angular;
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shell;
    #[test]
    fn canonical_s_p_d_f_are_orthonormal_at_one_center() {
        for l in 0..=3 {
            let basis = BasisSet {
                shells: vec![Shell {
                    atom: 0,
                    l,
                    pure: l >= 2,
                    exponents_per_bohr2: vec![0.7, 1.9],
                    coefficients: vec![1.3, -0.2],
                }],
            };
            let xyz = [[0.; 3]];
            let s = matrix(&basis, &xyz, &basis, &xyz, &|| false).unwrap();
            let n = basis.shells[0].n_functions();
            for (i, x) in s.iter().enumerate() {
                assert!(
                    (x - f64::from(i / n == i % n)).abs() < 2e-14,
                    "l={l}, {i}: {x}"
                );
            }
        }
    }
    #[test]
    fn different_centers_give_signed_s_px_overlap_and_exact_s_norm() {
        let shell = |l| BasisSet {
            shells: vec![Shell {
                atom: 0,
                l,
                pure: false,
                exponents_per_bohr2: vec![1.],
                coefficients: vec![1.],
            }],
        };
        let a = [[0.; 3]];
        let b = [[ANGSTROM_PER_BOHR, 0., 0.]];
        let expected = (-0.5_f64).exp();
        assert!(
            (matrix(&shell(0), &a, &shell(0), &b, &|| false).unwrap()[0] - expected).abs() < 1e-13
        );
        let sp = matrix(&shell(0), &a, &shell(1), &b, &|| false).unwrap();
        assert!((sp[0] + expected).abs() < 1e-13);
        assert_eq!(sp[1..], [0., 0.]);
    }
}
