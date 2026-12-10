//! Distance-restrained endpoint construction and covalent connectivity.
//!
//! Covalent radii are Pyykkö and Atsumi, Chem. Eur. J. 15, 186 (2009) \[Pyykko2009Radii\],
//! as tabulated by the crate's model Hessian. The TS graph uses a 1.2 cutoff
//! with a separate cutoff for H–H.
//! Staged harmonic distance restraints preserve rigid-motion invariance and
//! use the existing molecular minimizer (Wang and Song, J. Chem. Phys. 144,
//! 214108, 2016 \[Wang2016TRIC\], and Banerjee et al., J. Phys. Chem. 89, 52,
//! 1985 \[Banerjee1985PRFO\]).

use std::{collections::BTreeSet, ops::ControlFlow};

use crate::{
    ANGSTROM_PER_BOHR, Accuracy, EvalError, Options, Potential,
    linalg::{dot, norm, symmetric_eigen},
    model_hessian::covalent_radius,
};

use super::{Endpoint, Minimum, TsError, mapping, minimize_with_options, validate_geometry};

const TS_BOND_FACTOR: f64 = 1.2;
// GFN2-xTB relaxes H₂ to 0.7767 Å. Allow for that geometry and small
// relaxation differences while keeping the cutoff well below a broken bond.
// Metal dihydrogen complexes with H–H distances of 0.80–0.90 Å are borderline.
const H_H_CUTOFF: f64 = 0.82 / ANGSTROM_PER_BOHR;
const H_H_CLEAR_FORMED: f64 = 0.80 / ANGSTROM_PER_BOHR;
const H_H_CLEAR_BROKEN: f64 = 1.0 / ANGSTROM_PER_BOHR;
const RESTRAINT_STIFFNESS: f64 = 0.5; // Eh/bohr², E = k (r - r_target)² / 2.
const STAGES: usize = 5;
const BREAK_DISTANCE: f64 = 3.0 / ANGSTROM_PER_BOHR; // bohr.
const MIN_NUCLEAR_SEPARATION: f64 = 0.1; // bohr.
const LINEAR_TOLERANCE: f64 = 1e-3; // Maximum distance from the best-fit line, bohr.
const TRANSVERSE_SEED: f64 = 0.1; // Relative transverse displacement, bohr.

/// Return bonded pairs in index order. Two atoms bond at or below 1.2 times
/// their covalent-radius sum (0.82 Å for H–H). Reject invalid atomic numbers, a coordinate count
/// other than 3N, and nonfinite coordinates. Empty and single-atom graphs are valid.
pub fn bonds(numbers: &[u8], positions: &[f64]) -> Result<Vec<(usize, usize)>, TsError> {
    validate_input(numbers, positions)?;
    Ok(bonds_prevalidated(numbers, positions))
}

/// [`bonds`], refusing as soon as an atom passes `max_neighbours` bonded
/// neighbours (atoms piled on one another), so the graph never grows past
/// `max_neighbours` per atom.
pub fn bonds_at_most(
    numbers: &[u8],
    positions: &[f64],
    max_neighbours: usize,
) -> Result<Vec<(usize, usize)>, TsError> {
    validate_input(numbers, positions)?;
    let mut neighbours = vec![0usize; numbers.len()];
    let mut result = Vec::new();
    for (a, b) in bonded_pairs(numbers, positions) {
        for atom in [a, b] {
            neighbours[atom] += 1;
            if neighbours[atom] > max_neighbours {
                return Err(TsError::Invalid(format!(
                    "atom {atom} has more than {max_neighbours} bonded neighbours"
                )));
            }
        }
        result.push((a, b));
    }
    Ok(result)
}

/// Whether hydrogen `h` (an index into `numbers`) sits nearer `acceptor`
/// than `donor`, each distance over that pair's covalent radii. Bohr.
pub fn nearer_acceptor(
    numbers: &[u8],
    positions: &[f64],
    [donor, h, acceptor]: [usize; 3],
) -> bool {
    let relative = |atom: usize| {
        distance(positions, h, atom)
            / (covalent_radius(numbers[h]) + covalent_radius(numbers[atom]))
    };
    relative(acceptor) < relative(donor)
}

fn validate_input(numbers: &[u8], positions: &[f64]) -> Result<(), TsError> {
    if numbers.iter().any(|z| !(1..=118).contains(z)) {
        return Err(TsError::Invalid("atomic numbers must be in 1..=118".into()));
    }
    if numbers.len().checked_mul(3) != Some(positions.len())
        || !positions.iter().all(|v| v.is_finite())
    {
        return Err(TsError::Invalid(
            "expected three finite coordinates per atom".into(),
        ));
    }
    Ok(())
}

/// Internal graph construction after validating atomic numbers and coordinates.
pub(super) fn bonds_prevalidated(numbers: &[u8], positions: &[f64]) -> Vec<(usize, usize)> {
    bonded_pairs(numbers, positions).collect()
}

/// Bonded pairs in index order, by the rule [`bonds`] documents.
fn bonded_pairs<'a>(
    numbers: &'a [u8],
    positions: &'a [f64],
) -> impl Iterator<Item = (usize, usize)> + 'a {
    let n = numbers.len();
    (0..n)
        .flat_map(move |a| (a + 1..n).map(move |b| (a, b)))
        .filter(move |&(a, b)| {
            let cutoff = if numbers[a] == 1 && numbers[b] == 1 {
                H_H_CUTOFF
            } else {
                TS_BOND_FACTOR * (covalent_radius(numbers[a]) + covalent_radius(numbers[b]))
            };
            distance(positions, a, b) <= cutoff
        })
}

/// Reject colliding nuclei before a potential sees a molecular-search input.
/// The caller has already checked that coordinates are finite and have length 3N.
pub(super) fn validate_nuclei_separation(positions: &[f64]) -> Result<(), TsError> {
    for a in 0..positions.len() / 3 {
        for b in a + 1..positions.len() / 3 {
            if distance(positions, a, b) < MIN_NUCLEAR_SEPARATION {
                return Err(TsError::Invalid(format!(
                    "atoms {a} and {b} are separated by less than 0.1 bohr"
                )));
            }
        }
    }
    Ok(())
}

/// Check that endpoint preparation retains two distinct structures. Only the
/// input mapped bond graphs supply source identity. IRC uses target endpoints.
pub(super) fn validate_prepared_endpoints(
    numbers: &[u8],
    source: [&[f64]; 2],
    target: [&Minimum; 2],
    preserve_identity: bool,
) -> Result<(), TsError> {
    for point in target {
        validate_geometry(numbers, &point.positions)?;
        validate_nuclei_separation(&point.positions)?;
    }
    let seeds = source.map(|positions| BTreeSet::from_iter(bonded_pairs(numbers, positions)));
    let prepared = target.map(|point| BTreeSet::from_iter(bonded_pairs(numbers, &point.positions)));
    if seeds[0] != seeds[1]
        && prepared[0] == prepared[1]
        && let [Some(reactant), Some(product)] = std::array::from_fn(|index| {
            clear_bond_changes(
                ["Reactant", "Product"][index],
                numbers,
                &target[index].positions,
                &seeds[index],
                &prepared[index],
            )
        })
    {
        let moved = match (reactant.is_empty(), product.is_empty()) {
            (false, true) => Some(Endpoint::Reactant),
            (true, false) => Some(Endpoint::Product),
            _ => None,
        };
        return Err(TsError::CollapsedEndpoints {
            detail: format!("{reactant}{product}"),
            moved,
        });
    }
    if preserve_identity {
        for (index, name) in ["reactant", "product"].into_iter().enumerate() {
            if seeds[index] == prepared[index] {
                continue;
            }
            return Err(TsError::Failed(format!(
                "target-method {name} relaxation does not preserve the source reaction endpoint"
            )));
        }
    }
    // Two minima cannot establish a reaction if their difference is within
    // twice the Normal optimizer's maximum per-atom Cartesian step. An equal-
    // atom proper fit also handles rotations and translations of the same end.
    let weights = vec![1.0; numbers.len()];
    let fitted = mapping::superpose(&target[0].positions, &target[1].positions, &weights);
    let rmsd = fitted
        .iter()
        .zip(&target[0].positions)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
        / (numbers.len() as f64).sqrt();
    if rmsd <= 2.0 * 3.0_f64.sqrt() * crate::Level::Normal.criteria().max_step {
        return Err(TsError::CollapsedEndpoints {
            detail: String::new(),
            moved: None,
        });
    }
    Ok(())
}

fn clear_bond_changes(
    name: &str,
    numbers: &[u8],
    positions: &[f64],
    seed: &BTreeSet<(usize, usize)>,
    relaxed: &BTreeSet<(usize, usize)>,
) -> Option<String> {
    let mut changes = String::new();
    // A marginal cutoff crossing may still describe the same bond, notably
    // when H₂ stretches on a metal. Leave those cases to the geometry test.
    for (formed, pairs) in [
        (true, relaxed.difference(seed)),
        (false, seed.difference(relaxed)),
    ] {
        let mut changed = Vec::new();
        for &(a, b) in pairs {
            let r = distance(positions, a, b);
            let sum = covalent_radius(numbers[a]) + covalent_radius(numbers[b]);
            let clearly_changed = match (formed, numbers[a] == 1 && numbers[b] == 1) {
                (true, true) => r < H_H_CLEAR_FORMED,
                (false, true) => r > H_H_CLEAR_BROKEN,
                (true, false) => r < 1.1 * sum,
                (false, false) => r > 1.3 * sum,
            };
            if !clearly_changed {
                return None;
            }
            changed.push(format!("{}-{}", a + 1, b + 1));
        }
        if !changed.is_empty() {
            let verb = if formed { "formed" } else { "broke" };
            let noun = if changed.len() == 1 { "bond" } else { "bonds" };
            changes.push_str(&format!(
                ". {name} relaxation {verb} {noun} {}",
                changed.join(", ")
            ));
        }
    }
    Some(changes)
}

/// Build an endpoint with five linearly staged, distance-only restrained
/// minimizations, followed by an unrestrained minimization. Forming pairs have
/// a harmonic target of one covalent-radius sum. Breaking pairs have a
/// one-sided, flat-bottomed lower limit of 3 Å. Each spring is 0.5 Eh/bohr².
///
/// The boolean reports whether the newly present and newly absent bonds match
/// `form` and `break_` exactly. Pair order and duplicates have no effect.
/// A pair requested for both formation and breaking is invalid. Callback step
/// indices count continuously across all six minimizations, whose intermediate
/// energies include the active restraints.
///
/// A geometry within 1e-3 bohr of its best-fit line receives a deterministic
/// 0.1-bohr relative transverse displacement when an actual bond change is requested.
/// Distance restraints on an exactly collinear chain have only axial forces.
/// The bend lets atoms change order without colliding and preserves the geometric
/// center. Input nuclei must be separated by at least 0.1 bohr.
pub fn build_endpoint<P: Potential>(
    potential: &mut P,
    numbers: &[u8],
    start: &[f64],
    form: &[(usize, usize)],
    break_: &[(usize, usize)],
    on_step: impl FnMut(usize, f64) -> ControlFlow<()>,
) -> Result<(Minimum, bool), TsError> {
    validate_geometry(numbers, start)?;
    validate_nuclei_separation(start)?;
    let form = canonical_pairs(form, numbers.len())?;
    let break_ = canonical_pairs(break_, numbers.len())?;
    if !form.is_disjoint(&break_) {
        return Err(TsError::Invalid(
            "a pair cannot be both formed and broken".into(),
        ));
    }
    let initial_graph: BTreeSet<_> = bonds_prevalidated(numbers, start).into_iter().collect();
    let restraints: Vec<Restraint> = form
        .iter()
        .chain(&break_)
        .map(|&(a, b)| {
            let initial = distance(start, a, b);
            let breaking = break_.contains(&(a, b));
            Restraint {
                a,
                b,
                initial,
                target: if breaking {
                    BREAK_DISTANCE
                } else {
                    covalent_radius(numbers[a]) + covalent_radius(numbers[b])
                },
                limit: if breaking {
                    DistanceLimit::Lower
                } else {
                    DistanceLimit::Harmonic
                },
            }
        })
        .collect();
    let mut positions = start.to_vec();
    let changing_atom = form
        .difference(&initial_graph)
        .chain(initial_graph.intersection(&break_))
        .map(|&(a, _)| a)
        .min();
    if let Some(atom) = changing_atom {
        seed_linear_bend(&mut positions, atom)?;
    }
    let endpoint = Restrained::new(potential, &restraints, RESTRAINT_STIFFNESS).relax_and_release(
        numbers,
        positions,
        STAGES,
        &Options::default(),
        on_step,
    )?;
    let final_graph: BTreeSet<_> = bonds(numbers, &endpoint.positions)?.into_iter().collect();
    let correct = final_graph.difference(&initial_graph).eq(&form)
        && initial_graph.difference(&final_graph).eq(&break_);
    Ok((endpoint, correct))
}

/// Fit the principal Cartesian axis and leave its invariant linear subspace.
/// For three or more atoms, shift one reacting atom relative to the rest and
/// subtract the mean displacement to preserve the center.
pub(super) fn seed_linear_bend(positions: &mut [f64], changing_atom: usize) -> Result<(), TsError> {
    let atoms = positions.len() / 3;
    if atoms < 3 {
        return Ok(());
    }
    let center: [f64; 3] = std::array::from_fn(|k| {
        positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[k] / atoms as f64)
            .sum()
    });
    let offsets: Vec<[f64; 3]> = positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| std::array::from_fn(|k| p[k] - center[k]))
        .collect();
    let scale = offsets.iter().map(|p| norm(p)).fold(0.0_f64, f64::max);
    if !scale.is_finite() {
        return Err(TsError::Invalid(
            "endpoint coordinates exceed the line-fit range".into(),
        ));
    }
    if scale == 0.0 {
        return Ok(());
    }
    let mut covariance = vec![0.0; 9];
    for point in &offsets {
        let scaled: [f64; 3] = point.map(|v| v / scale);
        for i in 0..3 {
            for j in i..3 {
                covariance[3 * i + j] += scaled[i] * scaled[j];
            }
        }
    }
    for i in 0..3 {
        for j in 0..i {
            covariance[3 * i + j] = covariance[3 * j + i];
        }
    }
    let (_, vectors) = symmetric_eigen(covariance, 3).map_err(TsError::Failed)?;
    let line = &vectors[6..9];
    for point in &offsets {
        let projection = dot(point, line);
        let residual: [f64; 3] = std::array::from_fn(|k| point[k] - projection * line[k]);
        if norm(&residual) > LINEAR_TOLERANCE {
            return Ok(());
        }
    }
    // Choose the Cartesian axis least parallel to the fitted line. Projection
    // makes the result independent of the eigensolver's eigenvector sign.
    let axis = (0..3)
        .min_by(|&a, &b| line[a].abs().total_cmp(&line[b].abs()))
        .unwrap();
    let mut transverse: [f64; 3] =
        std::array::from_fn(|k| f64::from(k == axis) - line[k] * line[axis]);
    let length = norm(&transverse);
    transverse.iter_mut().for_each(|v| *v /= length);
    for (atom, point) in positions.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let displacement =
            TRANSVERSE_SEED * (f64::from(atom == changing_atom) - 1.0 / atoms as f64);
        for k in 0..3 {
            point[k] += displacement * transverse[k];
        }
    }
    Ok(())
}

pub(super) fn canonical_pairs(
    pairs: &[(usize, usize)],
    atoms: usize,
) -> Result<BTreeSet<(usize, usize)>, TsError> {
    pairs
        .iter()
        .map(|&(a, b)| {
            if a >= atoms || b >= atoms || a == b {
                Err(TsError::Invalid(
                    "restrained pairs require two distinct valid atom indices".into(),
                ))
            } else {
                Ok((a.min(b), a.max(b)))
            }
        })
        .collect()
}

pub(super) enum DistanceLimit {
    Harmonic,
    Lower,
    Upper,
}

pub(super) struct Restraint {
    pub(super) a: usize,
    pub(super) b: usize,
    pub(super) initial: f64,
    pub(super) target: f64,
    pub(super) limit: DistanceLimit,
}

pub(super) struct Restrained<'a, P> {
    potential: &'a mut P,
    restraints: &'a [Restraint],
    fraction: f64,
    stiffness: f64,
}

impl<'a, P: Potential> Restrained<'a, P> {
    pub(super) fn new(potential: &'a mut P, restraints: &'a [Restraint], stiffness: f64) -> Self {
        Self {
            potential,
            restraints,
            stiffness,
            fraction: 0.0,
        }
    }

    /// Move each target in equal increments. The final relaxation evaluates
    /// the underlying potential alone, and supplies the reported energy.
    pub(super) fn relax_and_release(
        mut self,
        numbers: &[u8],
        mut positions: Vec<f64>,
        stages: usize,
        options: &Options,
        mut on_step: impl FnMut(usize, f64) -> ControlFlow<()>,
    ) -> Result<Minimum, TsError> {
        let mut offset = 0;
        for stage in 1..=stages {
            self.fraction = stage as f64 / stages as f64;
            let mut last_step = 0;
            positions =
                minimize_with_options(&mut self, numbers, &positions, options, |step, energy| {
                    last_step = step;
                    on_step(offset + step, energy)
                })?
                .positions;
            offset += last_step + 1;
        }
        minimize_with_options(
            self.potential,
            numbers,
            &positions,
            options,
            |step, energy| on_step(offset + step, energy),
        )
    }
}

impl<P: Potential> Potential for Restrained<'_, P> {
    fn evaluate(
        &mut self,
        positions: &[f64],
        gradient: &mut [f64],
        accuracy: Accuracy,
    ) -> Result<f64, EvalError> {
        let mut energy = self.potential.evaluate(positions, gradient, accuracy)?;
        for restraint in self.restraints {
            let r = distance(positions, restraint.a, restraint.b);
            let target = restraint.initial + self.fraction * (restraint.target - restraint.initial);
            let delta = r - target;
            if matches!(restraint.limit, DistanceLimit::Lower) && delta >= 0.0
                || matches!(restraint.limit, DistanceLimit::Upper) && delta <= 0.0
            {
                continue;
            }
            if r == 0.0 {
                return Err(EvalError::Failed(
                    "a distance restraint cannot separate coincident atoms".into(),
                ));
            }
            energy += 0.5 * self.stiffness * delta * delta;
            for k in 0..3 {
                let force = self.stiffness * delta / r
                    * (positions[3 * restraint.a + k] - positions[3 * restraint.b + k]);
                gradient[3 * restraint.a + k] += force;
                gradient[3 * restraint.b + k] -= force;
            }
        }
        Ok(energy)
    }
}

pub(super) fn distance(x: &[f64], a: usize, b: usize) -> f64 {
    (x[3 * a] - x[3 * b])
        .hypot(x[3 * a + 1] - x[3 * b + 1])
        .hypot(x[3 * a + 2] - x[3 * b + 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RadialDoubleWell;

    impl Potential for RadialDoubleWell {
        fn evaluate(
            &mut self,
            positions: &[f64],
            gradient: &mut [f64],
            _accuracy: Accuracy,
        ) -> Result<f64, EvalError> {
            let r = distance(positions, 0, 1);
            let q = (r - 1.2) * (r - 6.0);
            let derivative = 0.004 * q * (2.0 * r - 7.2);
            for k in 0..3 {
                let value = derivative * (positions[k] - positions[3 + k]) / r;
                gradient[k] = value;
                gradient[3 + k] = -value;
            }
            Ok(0.002 * q * q)
        }
    }

    struct Zero;

    impl Potential for Zero {
        fn evaluate(
            &mut self,
            _positions: &[f64],
            gradient: &mut [f64],
            _accuracy: Accuracy,
        ) -> Result<f64, EvalError> {
            gradient.fill(0.0);
            Ok(0.0)
        }
    }

    #[test]
    fn graph_uses_the_ts_cutoff_and_sorted_pairs() {
        assert_eq!(bonds(&[], &[]).unwrap(), []);
        assert_eq!(bonds(&[1], &[0.0; 3]).unwrap(), []);
        let cutoff = H_H_CUTOFF;
        for (r, expected) in [(cutoff, vec![(0, 1)]), (cutoff + 1e-8, vec![])] {
            assert_eq!(
                bonds(&[1, 1], &[0.0, 0.0, 0.0, r, 0.0, 0.0]).unwrap(),
                expected
            );
        }
        assert_eq!(
            bonds(&[1, 1, 1], &[0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0]).unwrap(),
            [(0, 1), (0, 2), (1, 2)]
        );
    }

    #[test]
    fn endpoint_restraints_change_the_unrestrained_bond_graph() {
        for forming in [false, true] {
            let start = [0.0, 0.0, 0.0, if forming { 6.0 } else { 1.2 }, 0.0, 0.0];
            let (form, break_) = if forming {
                (&[(1, 0), (0, 1)][..], &[][..])
            } else {
                (&[][..], &[(0, 1)][..])
            };
            let mut steps = Vec::new();
            let (minimum, correct) = build_endpoint(
                &mut RadialDoubleWell,
                &[1, 1],
                &start,
                form,
                break_,
                |step, _| {
                    steps.push(step);
                    ControlFlow::Continue(())
                },
            )
            .unwrap();
            assert!(correct, "forming={forming}");
            assert_eq!(
                bonds(&[1, 1], &minimum.positions).unwrap().len(),
                usize::from(forming)
            );
            assert!(minimum.energy < 1e-8, "energy={}", minimum.energy);
            assert!(steps.len() > STAGES);
            assert!(steps.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }

    #[test]
    fn breaking_restraint_is_one_sided_and_has_the_correct_gradient() {
        let restraint = [Restraint {
            a: 0,
            b: 1,
            initial: 2.0,
            target: 4.0,
            limit: DistanceLimit::Lower,
        }];
        let mut potential = Zero;
        let mut restrained = Restrained {
            potential: &mut potential,
            restraints: &restraint,
            fraction: 0.5,
            stiffness: RESTRAINT_STIFFNESS,
        };
        for r in [2.0, 4.0] {
            let mut x = [0.0, 0.0, 0.0, r, 0.4, -0.2];
            let mut gradient = [0.0; 6];
            let energy = restrained
                .evaluate(&x, &mut gradient, Accuracy::Normal)
                .unwrap();
            for k in 0..6 {
                x[k] += 1e-5;
                let plus = restrained
                    .evaluate(&x, &mut [0.0; 6], Accuracy::Normal)
                    .unwrap();
                x[k] -= 2e-5;
                let minus = restrained
                    .evaluate(&x, &mut [0.0; 6], Accuracy::Normal)
                    .unwrap();
                x[k] += 1e-5;
                assert!((gradient[k] - (plus - minus) / 2e-5).abs() < 1e-10);
            }
            if r > 3.0 {
                assert_eq!(energy, 0.0);
                assert_eq!(gradient, [0.0; 6]);
            }
        }
    }

    #[test]
    fn upper_restraint_leaves_close_contacts_free_and_has_the_correct_gradient() {
        let restraints = [Restraint {
            a: 0,
            b: 1,
            initial: 6.0,
            target: 4.0,
            limit: DistanceLimit::Upper,
        }];
        let mut potential = Zero;
        let mut restrained = Restrained {
            potential: &mut potential,
            restraints: &restraints,
            fraction: 0.5,
            stiffness: 0.02,
        };
        for r in [4.0, 6.0] {
            let mut x = [0.0, 0.0, 0.0, r, 0.4, -0.2];
            let mut gradient = [0.0; 6];
            let energy = restrained
                .evaluate(&x, &mut gradient, Accuracy::Normal)
                .unwrap();
            for k in 0..6 {
                x[k] += 1e-5;
                let plus = restrained
                    .evaluate(&x, &mut [0.0; 6], Accuracy::Normal)
                    .unwrap();
                x[k] -= 2e-5;
                let minus = restrained
                    .evaluate(&x, &mut [0.0; 6], Accuracy::Normal)
                    .unwrap();
                x[k] += 1e-5;
                assert!((gradient[k] - (plus - minus) / 2e-5).abs() < 1e-10);
            }
            if r < 5.0 {
                assert_eq!(energy, 0.0);
                assert_eq!(gradient, [0.0; 6]);
            }
        }
    }

    #[test]
    fn endpoint_rejects_conflicting_pairs_and_honors_cancellation() {
        let x = [0.0, 0.0, 0.0, 1.2, 0.0, 0.0];
        for (form, break_) in [
            (&[(0, 0)][..], &[][..]),
            (&[][..], &[(0, 2)][..]),
            (&[(0, 1)][..], &[(1, 0)][..]),
        ] {
            assert!(matches!(
                build_endpoint(&mut Zero, &[1, 1], &x, form, break_, |_, _| {
                    ControlFlow::Continue(())
                }),
                Err(TsError::Invalid(_))
            ));
        }
        assert!(matches!(
            build_endpoint(&mut Zero, &[1, 1], &x, &[], &[(0, 1)], |_, _| {
                ControlFlow::Break(())
            }),
            Err(TsError::Cancelled)
        ));
    }

    #[test]
    fn forming_an_existing_bond_is_no_graph_change() {
        let x = [0., 0., 0., 1.2, 0., 0.];
        let (_, changed) = build_endpoint(&mut Zero, &[1, 1], &x, &[(0, 1)], &[], |_, _| {
            ControlFlow::Continue(())
        })
        .unwrap();
        assert!(!changed);
    }

    /// Rotation-invariant analytic HCN/HNC wells. The zero-energy minima have
    /// r_CN = 2.2, r_HC + r_HN = 6.2, and |r_HC - r_HN| = 2.2 bohr, so only
    /// the two linear atom orders minimize every term. A short-range core
    /// prevents a minimizer step from exchanging atoms through a collision.
    struct LinearIsomers;

    impl Potential for LinearIsomers {
        fn evaluate(
            &mut self,
            positions: &[f64],
            gradient: &mut [f64],
            _accuracy: Accuracy,
        ) -> Result<f64, EvalError> {
            let hc = distance(positions, 0, 1);
            let hn = distance(positions, 0, 2);
            let cn = distance(positions, 1, 2);
            let sum = hc + hn - 6.2;
            let difference = hc - hn;
            let order = difference * difference - 2.2_f64.powi(2);
            let mut energy = 0.005 * sum * sum + 0.0005 * order * order + 0.05 * (cn - 2.2).powi(2);
            let order_derivative = 0.002 * difference * order;
            gradient.fill(0.0);
            for (a, b, r, mut derivative) in [
                (0, 1, hc, 0.01 * sum + order_derivative),
                (0, 2, hn, 0.01 * sum - order_derivative),
                (1, 2, cn, 0.1 * (cn - 2.2)),
            ] {
                if r == 0.0 {
                    return Err(EvalError::Failed("coincident analytic nuclei".into()));
                }
                if r < 1.2 {
                    let core = 1.2 / r - 1.0;
                    energy += 0.1 * core.powi(4);
                    derivative -= 0.48 * core.powi(3) / (r * r);
                }
                for k in 0..3 {
                    let value = derivative * (positions[3 * a + k] - positions[3 * b + k]) / r;
                    gradient[3 * a + k] += value;
                    gradient[3 * b + k] -= value;
                }
            }
            Ok(energy)
        }
    }

    #[test]
    fn linear_hcn_reaches_unrestrained_hnc_graph() {
        // A rigid translation leaves the potential unchanged. Away from the
        // origin it also keeps roundoff-sized transverse motions from seeding a bend.
        for offset in [0.0, 10_000.0] {
            let start = [
                -2.0, offset, offset, 0.0, offset, offset, 2.2, offset, offset,
            ];
            let (endpoint, changed) = build_endpoint(
                &mut LinearIsomers,
                &[1, 6, 7],
                &start,
                &[(0, 2)],
                &[(0, 1)],
                |_, _| ControlFlow::Continue(()),
            )
            .unwrap();
            assert!(changed, "endpoint={:?}", endpoint.positions);
            // Check the physical minimum after all restraints have been removed.
            assert_eq!(
                bonds(&[1, 6, 7], &endpoint.positions).unwrap(),
                [(0, 2), (1, 2)]
            );
            assert!(distance(&endpoint.positions, 0, 2) < 2.1);
            assert!(distance(&endpoint.positions, 0, 1) > 4.0);
            assert!((distance(&endpoint.positions, 1, 2) - 2.2).abs() < 0.02);
            assert!(endpoint.energy < 1e-5, "energy={}", endpoint.energy);
        }
    }

    #[test]
    fn endpoint_rejects_coincident_nuclei_before_potential_evaluation() {
        struct MustNotEvaluate;
        impl Potential for MustNotEvaluate {
            fn evaluate(
                &mut self,
                _positions: &[f64],
                _gradient: &mut [f64],
                _accuracy: Accuracy,
            ) -> Result<f64, EvalError> {
                panic!("invalid nuclei must be rejected before the potential is called");
            }
        }
        for separation in [0.0, 0.099_999] {
            assert!(matches!(
                build_endpoint(
                    &mut MustNotEvaluate,
                    &[1, 1],
                    &[0.0, 0.0, 0.0, separation, 0.0, 0.0],
                    &[],
                    &[],
                    |_, _| ControlFlow::Continue(()),
                ),
                Err(TsError::Invalid(_))
            ));
        }
    }

    #[test]
    fn bonds_recognizes_optimized_dihydrogen() {
        let at = |angstrom| [0.0, 0.0, 0.0, angstrom / ANGSTROM_PER_BOHR, 0.0, 0.0];
        assert_eq!(bonds(&[1, 1], &at(0.7767)).unwrap(), [(0, 1)]);
        assert!(bonds(&[1, 1], &at(0.85)).unwrap().is_empty());
        for a in 1..=118 {
            for b in a..=118 {
                if [a, b] == [1, 1] {
                    continue;
                }
                let cutoff = TS_BOND_FACTOR * (covalent_radius(a) + covalent_radius(b));
                let near = |scale| at(cutoff * scale * ANGSTROM_PER_BOHR);
                assert_eq!(bonds(&[a, b], &near(0.999)).unwrap(), [(0, 1)]);
                assert!(bonds(&[a, b], &near(1.001)).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn bonds_rejects_wrong_coordinate_count() {
        for positions in [&[0.0; 3][..], &[0.0; 7][..]] {
            assert!(matches!(
                bonds(&[1, 1], positions),
                Err(TsError::Invalid(_))
            ));
        }
    }

    #[test]
    fn bonds_rejects_invalid_atomic_numbers() {
        for number in [0, 119, 255] {
            assert!(matches!(
                bonds(&[number, 1], &[0.0; 6]),
                Err(TsError::Invalid(_))
            ));
        }
    }

    #[test]
    fn bonds_rejects_nonfinite_coordinates() {
        for coordinate in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(matches!(
                bonds(&[1, 1], &[0.0, 0.0, 0.0, coordinate, 0.0, 0.0]),
                Err(TsError::Invalid(_))
            ));
        }
    }

    #[test]
    fn transverse_seed_uses_the_best_line_and_preserves_the_center() {
        for (middle_bend, seeded) in [(1.2e-3, true), (3e-3, false)] {
            let direction = 3.0_f64.sqrt().recip();
            let transverse = 2.0_f64.sqrt().recip();
            let mut positions: Vec<f64> = [-2.0, 0.0, 2.0]
                .into_iter()
                .enumerate()
                .flat_map(|(atom, along)| {
                    let bend = if atom == 1 { middle_bend } else { 0.0 };
                    [
                        10.0 + along * direction + bend * transverse,
                        -4.0 + along * direction - bend * transverse,
                        7.0 + along * direction,
                    ]
                })
                .collect();
            let original = positions.clone();
            seed_linear_bend(&mut positions, 0).unwrap();
            assert_eq!(positions != original, seeded);
            let mut repeated = original.clone();
            seed_linear_bend(&mut repeated, 0).unwrap();
            assert_eq!(positions, repeated);
            for k in 0..3 {
                let before: f64 = original.as_chunks::<3>().0.iter().map(|p| p[k]).sum();
                let after: f64 = positions.as_chunks::<3>().0.iter().map(|p| p[k]).sum();
                assert!((before - after).abs() < 1e-13);
            }
        }
    }
}
