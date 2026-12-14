//! Cartesian Wilson rows and an iterative minimum-norm SHAKE correction.

use super::{Status, coordinates::project, internal::primitive::Local};
use crate::linalg::{dot, norm};

/// A fixed internal coordinate in bohr or radians, with zero-based atom indices.
/// A–B–C angles are centered at B. The signed A–B–C–D dihedral is zero when
/// the outer bonds are on the same side of B–C.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InternalConstraint {
    Bond {
        a: usize,
        b: usize,
        target_bohr: f64,
    },
    Angle {
        a: usize,
        b: usize,
        c: usize,
        target_rad: f64,
    },
    Dihedral {
        a: usize,
        b: usize,
        c: usize,
        d: usize,
        target_rad: f64,
    },
}

const TOLERANCE: f64 = 1e-9;

#[derive(Debug)]
pub(super) struct ProjectionError;

impl From<ProjectionError> for Status {
    fn from(_: ProjectionError) -> Self {
        Self::Failed(
            "could not satisfy internal constraints (singular or incompatible coordinates)".into(),
        )
    }
}

pub(super) struct Constraints(Vec<(Local, f64)>);

impl Constraints {
    pub fn new(
        constraints: &[InternalConstraint],
        atom_count: usize,
    ) -> Result<Self, &'static str> {
        constraints
            .iter()
            .map(|constraint| {
                let (local, target, atoms): (_, _, &[_]) = match *constraint {
                    InternalConstraint::Bond { a, b, target_bohr }
                        if target_bohr.is_finite() && target_bohr > 0. =>
                    {
                        (Local::Stretch(a, b), target_bohr, &[a, b])
                    }
                    InternalConstraint::Angle {
                        a,
                        b,
                        c,
                        target_rad,
                    } if target_rad > 0. && target_rad < std::f64::consts::PI => {
                        (Local::Bend(a, b, c), target_rad, &[a, b, c])
                    }
                    InternalConstraint::Dihedral {
                        a,
                        b,
                        c,
                        d,
                        target_rad,
                    } if target_rad.is_finite() => (
                        Local::Torsion(a, b, c, d),
                        target_rad % std::f64::consts::TAU,
                        &[a, b, c, d],
                    ),
                    _ => return Err("invalid internal constraint target"),
                };
                for (i, atom) in atoms.iter().enumerate() {
                    if *atom >= atom_count || atoms[..i].contains(atom) {
                        return Err("invalid internal constraint atom indices");
                    }
                }
                Ok((local, target))
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    pub fn extend_basis(
        &self,
        positions: &[f64],
        free: &[usize],
        basis: &mut Vec<Vec<f64>>,
    ) -> Result<(), ProjectionError> {
        let mut full = Vec::new();
        for (local, _) in &self.0 {
            let (mut row, length) = free_row(local, positions, free, &mut full)?;
            if let Some(length) = orthogonalize(&mut row, length, basis) {
                row.iter_mut().for_each(|x| *x /= length);
                basis.push(row);
            }
        }
        Ok(())
    }

    pub fn shake(&self, positions: &mut [f64], free: &[usize]) -> Result<(), ProjectionError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut full = Vec::new();
        for iteration in 0..=20 {
            let residuals = self
                .0
                .iter()
                .map(|(local, target)| {
                    let value = local.value(positions).ok_or(ProjectionError)?;
                    Ok(local.difference(value, *target))
                })
                .collect::<Result<Vec<_>, ProjectionError>>()?;
            if residuals.iter().all(|r| r.abs() < TOLERANCE) {
                return Ok(());
            }
            if iteration == 20 {
                break;
            }

            // Factor B by row orthogonalization. Forward substitution gives the
            // coefficients of the same minimum-norm correction as -Bᵀ(BBᵀ)⁻¹Δq
            // without squaring the condition number of B.
            let mut basis = Vec::new();
            let mut correction = vec![0.; free.len()];
            for ((local, _), residual) in self.0.iter().zip(residuals) {
                let (mut row, length) = free_row(local, positions, free, &mut full)?;
                let remaining = -residual - dot(&row, &correction);
                if let Some(length) = orthogonalize(&mut row, length, &basis) {
                    for (axis, dx) in row.iter_mut().zip(&mut correction) {
                        *axis /= length;
                        *dx += *axis * (remaining / length);
                    }
                    basis.push(row);
                }
            }
            if correction.iter().all(|x| *x == 0.) {
                break;
            }
            for (&i, dx) in free.iter().zip(correction) {
                positions[i] += dx;
            }
        }
        Err(ProjectionError)
    }
}

fn free_row(
    local: &Local,
    positions: &[f64],
    free: &[usize],
    full: &mut Vec<f64>,
) -> Result<(Vec<f64>, f64), ProjectionError> {
    full.resize(positions.len(), 0.);
    local.write_row(positions, full).ok_or(ProjectionError)?;
    let row: Vec<_> = free.iter().map(|&i| full[i]).collect();
    let length = norm(&row);
    Ok((row, length))
}

fn orthogonalize(row: &mut [f64], original_length: f64, basis: &[Vec<f64>]) -> Option<f64> {
    project(row, basis);
    project(row, basis);
    let length = norm(row);
    (length > 1e-10 * original_length).then_some(length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Accuracy, EvalError, Method, Options, Potential, optimize};
    use std::ops::ControlFlow;

    struct Harmonic(Vec<f64>);

    impl Potential for Harmonic {
        fn evaluate(&mut self, x: &[f64], g: &mut [f64], _: Accuracy) -> Result<f64, EvalError> {
            for ((gradient, position), target) in g.iter_mut().zip(x).zip(&self.0) {
                *gradient = position - target;
            }
            Ok(0.5 * dot(g, g))
        }
    }

    #[test]
    fn constrained_coordinates_preserve_targets_without_pinning_defining_atoms() {
        // The external harmonic surface requires one fixed reference atom. All
        // defining atoms rotate and translate around that reference independently.
        let start = [
            0., 2., 0., 0., 0., 0., 2., 0., 0., 2., -2., 0.03, 0., 0., 5.,
        ];
        let target: Vec<_> = start
            .as_chunks::<3>()
            .0
            .iter()
            .take(4)
            .flat_map(|xyz| [-xyz[1] + 1., xyz[0] - 1., xyz[2] + 1.])
            .chain([0., 0., 5.])
            .collect();
        let locals = [
            Local::Stretch(0, 1),
            Local::Bend(0, 1, 2),
            Local::Torsion(0, 1, 2, 3),
        ];
        let values = locals.each_ref().map(|local| local.value(&start).unwrap());
        let constraints = [
            InternalConstraint::Bond {
                a: 0,
                b: 1,
                target_bohr: values[0],
            },
            InternalConstraint::Angle {
                a: 0,
                b: 1,
                c: 2,
                target_rad: values[1],
            },
            InternalConstraint::Dihedral {
                a: 0,
                b: 1,
                c: 2,
                d: 3,
                target_rad: values[2],
            },
        ];
        let options = Options {
            fixed_atoms: vec![4],
            internal_constraints: constraints.to_vec(),
            ..Options::default()
        };
        let outcome = optimize(
            &mut Harmonic(target.clone()),
            &[6; 5],
            &start,
            &options,
            |step| {
                for (local, expected) in locals.iter().zip(values) {
                    let error = local.difference(local.value(step.positions).unwrap(), expected);
                    assert!(error.abs() < TOLERANCE);
                }
                assert_eq!(&step.positions[12..], &start[12..]);
                ControlFlow::Continue(())
            },
        );
        assert_eq!(outcome.status, Status::Converged);
        assert_eq!(outcome.method, Method::Lbfgs);
        assert!(outcome.steps > 0);
        for (position, expected) in outcome.positions.iter().zip(target) {
            assert!((position - expected).abs() < 5e-4);
        }
    }

    #[test]
    fn initial_shake_crosses_torsion_branch_cut_with_fixed_atom_and_redundant_row() {
        let mut x = [0., 2., 0., 0., 0., 0., 2., 0., 0., 2., -2., 0.03];
        let local = Local::Torsion(0, 1, 2, 3);
        let target = -local.value(&x).unwrap();
        let twist = InternalConstraint::Dihedral {
            a: 0,
            b: 1,
            c: 2,
            d: 3,
            target_rad: target,
        };
        let constraints = Constraints::new(&[twist, twist], 4).unwrap();
        constraints
            .shake(&mut x, &(3..12).collect::<Vec<_>>())
            .unwrap();
        assert!(local.difference(local.value(&x).unwrap(), target).abs() < TOLERANCE);
        assert_eq!(&x[..3], &[0., 2., 0.]);
    }
}
