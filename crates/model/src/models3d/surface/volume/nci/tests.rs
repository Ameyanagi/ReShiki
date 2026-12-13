//! SPDX-License-Identifier: MIT OR Apache-2.0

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

fn frame(numbers: Vec<u8>, positions_angstrom: Vec<[f64; 3]>) -> Frame {
    Frame {
        numbers,
        positions_angstrom,
        charge: 0,
        multiplicity: 1,
        isotopes: Vec::new(),
        masses_amu: Vec::new(),
        drawing_atoms: Vec::new(),
    }
}

#[test]
fn rdg_fields_mask_the_boundary_vacuum_and_dense_core() {
    let canceled = AtomicBool::new(false);
    let density = field(|[x, y, z]| 32. - x * x - y * y - z * z);
    let [gradient, signed] = rdg(&density, 32., &canceled).unwrap();
    assert_eq!(gradient.data().kind, Kind::Gradient);
    assert_eq!(gradient.data().lattice, density.data().lattice);
    assert_eq!(signed.data().lattice, density.data().lattice);
    assert_eq!(gradient.data().values[13], 0.);
    assert_eq!(signed.data().values[13], -32.);
    assert_eq!(gradient.data().values[0], MASKED_RDG);
    for density in [density, field(|_| 0.)] {
        let [gradient, _] = rdg(&density, 30., &canceled).unwrap();
        assert!(gradient.data().values.iter().all(|&v| v == MASKED_RDG));
    }
}

fn helium() -> Orbitals {
    use reshiki_qcdata::{BasisSet, Beta, OrbitalSet, Shell};
    Orbitals {
        basis: Some(BasisSet {
            shells: vec![Shell {
                atom: 0,
                l: 0,
                pure: false,
                exponents_per_bohr2: vec![1.],
                coefficients: vec![1.],
            }],
        }),
        core_electrons: vec![],
        alpha: OrbitalSet {
            energies_hartree: vec![-1.],
            occupations: vec![2.],
            symmetries: vec![],
            rows: vec![0],
            coefficients: vec![1.],
        },
        beta: Beta::Restricted,
    }
}

#[test]
fn one_occupied_gaussian_recovers_two_electrons() {
    let frame = frame(vec![2], vec![[0.; 3]]);
    let mut orbitals = helium();
    let canceled = AtomicBool::new(false);
    let density = wavefunction(&frame, &orbitals, 0.25, &canceled).unwrap();
    assert_eq!(density.data().kind, Kind::Density);
    let electrons = density
        .data()
        .values
        .iter()
        .copied()
        .map(f64::from)
        .sum::<f64>()
        * (0.25 / ANGSTROM_PER_BOHR).powi(3);
    assert!((electrons - 2.).abs() < 1e-5, "{electrons}");
    let center = density.sample([12.; 3]);
    assert!((f64::from(center) - 2. * (2. / std::f64::consts::PI).powf(1.5)).abs() < 1e-6);
    assert_eq!(density.data().label, "Wavefunction density");
    // The same occupied shell represents just the valence pair on a Be
    // center with two explicit core electrons excluded, as in xTB results.
    let be = Frame {
        numbers: vec![4],
        ..frame.clone()
    };
    orbitals.core_electrons = vec![2];
    let valence = wavefunction(&be, &orbitals, 0.25, &canceled).unwrap();
    assert_eq!(valence.data().label, "Wavefunction density (valence only)");
    assert_eq!(valence.data().values, density.data().values);
    let [gradient, _] = rdg(&valence, 0.05, &canceled).unwrap();
    assert!(gradient.data().label.contains("valence only"));
    orbitals.alpha.rows.clear();
    orbitals.alpha.coefficients.clear();
    assert!(wavefunction(&be, &orbitals, 0.25, &canceled).is_err());
}

#[test]
fn analytic_gaussian_is_in_atomic_units_on_and_off_the_grid() {
    let frame = frame(vec![2], vec![[0.; 3]]);
    let orbitals = helium();
    let mut wave = Wavefunction::new(&frame, &orbitals).unwrap();
    let point = [0.8, -0.12, 0.3];
    let p = wave.evaluate(point.map(|v| v * ANGSTROM_PER_BOHR)).unwrap();
    let r2 = point.iter().map(|x| x * x).sum::<f64>();
    let rho = 2. * (2. / std::f64::consts::PI).powf(1.5) * (-2. * r2).exp();
    assert!((p.density - rho).abs() < 1e-13);
    assert!((p.kinetic.unwrap() - 2. * rho * r2).abs() < 1e-13);
    for (i, &x) in point.iter().enumerate() {
        assert!((p.gradient[i] + 4. * x * rho).abs() < 1e-13);
        for (j, &y) in point.iter().enumerate() {
            let expected = rho * (16. * x * y - 4. * f64::from(i == j));
            assert!((p.hessian[i][j] - expected).abs() < 1e-13);
        }
    }
    assert!(wave.evaluate([f64::NAN; 3]).is_none());
    let canceled = AtomicBool::new(false);
    let [rdg, signed] = wavefunction_rdg(&frame, &orbitals, 0.5, 0.05, &canceled).unwrap();
    // x = 1 Å. The two transverse eigenvalues are both negative.
    let x = 1. / ANGSTROM_PER_BOHR;
    let rho = 2. * (2. / std::f64::consts::PI).powf(1.5) * (-2. * x * x).exp();
    let expected = 2. * x / (3. * std::f64::consts::PI.powi(2) * rho).cbrt();
    assert!((f64::from(rdg.sample([8., 6., 6.])) - expected).abs() < 1e-6);
    assert!((f64::from(signed.sample([8., 6., 6.])) + rho).abs() < 1e-9);
    assert_eq!(rdg.sample([6.; 3]), MASKED_RDG);
    assert_eq!(rdg.sample([0.; 3]), MASKED_RDG);
    canceled.store(true, Ordering::Relaxed);
    assert!(wavefunction_rdg(&frame, &orbitals, 0.5, 0.05, &canceled).is_err());
}

#[test]
fn kinetic_uses_both_spin_channels_even_at_an_orbital_node() {
    use reshiki_qcdata::{Beta, primitive_norm};
    let he = frame(vec![2], vec![[0.; 3]]);
    let mut orbitals = helium();
    orbitals.basis.as_mut().unwrap().shells[0].l = 1;
    orbitals.alpha.coefficients = vec![1., 0., 0.];
    orbitals.alpha.occupations = vec![1.];
    let expected = primitive_norm(1., 1).powi(2);
    for beta in [
        Beta::SameOrbitals {
            occupations: vec![1.],
        },
        Beta::Unrestricted(reshiki_qcdata::OrbitalSet {
            coefficients: vec![0., 1., 0.],
            ..orbitals.alpha.clone()
        }),
    ] {
        let shared = matches!(beta, Beta::SameOrbitals { .. });
        orbitals.beta = beta;
        let mut wave = Wavefunction::new(&he, &orbitals).unwrap();
        let p = wave.evaluate([0.; 3]).unwrap();
        assert_eq!(p.density, 0.);
        assert_eq!(p.gradient, [0.; 3]);
        assert!((p.kinetic.unwrap() - expected).abs() < 1e-13);
        assert!((p.hessian[0][0] - expected * if shared { 4. } else { 2. }).abs() < 1e-13);
        assert!((p.hessian[1][1] - expected * if shared { 0. } else { 2. }).abs() < 1e-13);
    }
    let be = frame(vec![4], vec![[0.; 3]]);
    for core in [vec![], vec![2]] {
        orbitals.core_electrons = core;
        let mut wave = Wavefunction::new(&be, &orbitals).unwrap();
        assert!(wave.evaluate([0.; 3]).unwrap().kinetic.is_none());
    }
}

#[test]
fn contracted_cartesian_and_pure_derivatives_match_centered_differences() {
    let frame = frame(vec![2], vec![[0.2, -0.1, 0.]]);
    for l in 2..=reshiki_qcdata::MAX_L {
        for pure in [false, true] {
            let mut orbitals = helium();
            let shell = &mut orbitals.basis.as_mut().unwrap().shells[0];
            shell.l = l;
            shell.pure = pure;
            shell.exponents_per_bohr2 = vec![0.6, 1.4];
            shell.coefficients = vec![0.8, -0.3];
            orbitals.alpha.coefficients = (1..=shell.n_functions())
                .map(|i| (i as f64).sin())
                .collect();
            let mut wave = Wavefunction::new(&frame, &orbitals).unwrap();
            let at = [0.42, -0.37, 0.56];
            let sample = wave.evaluate(at).unwrap();
            let h = 1e-5;
            for axis in 0..3 {
                let mut shifted = |d: f64| {
                    let mut p = at;
                    p[axis] += d * ANGSTROM_PER_BOHR;
                    wave.evaluate(p).unwrap()
                };
                let (lo, hi) = (shifted(-h), shifted(h));
                let gradient = (hi.density - lo.density) / (2. * h);
                assert!((gradient - sample.gradient[axis]).abs() < 1e-8);
                for j in 0..3 {
                    let hessian = (hi.gradient[j] - lo.gradient[j]) / (2. * h);
                    assert!((hessian - sample.hessian[axis][j]).abs() < 1e-8);
                }
            }
        }
    }
}

#[test]
fn interfragment_gradient_uses_absolute_components() {
    let frame = frame(vec![1, 1], vec![[-1., 0., 0.], [1., 0., 0.]]);
    let canceled = AtomicBool::new(false);
    let [delta, signed] = igm(&frame, &[5, 9], 0.25, &canceled).unwrap();
    // At (0, 0.5, 0) the x derivatives cancel, and the y derivatives add.
    // Each H has ρ = exp(−2r)/π and |∇ρ| = 2ρ in atomic units.
    let rho = (-2. * 1.25_f64.sqrt() / ANGSTROM_PER_BOHR).exp() / std::f64::consts::PI;
    let expected = 4. * rho * (1. - 0.5 / 1.25_f64.sqrt());
    let actual = delta.sample([14., 12., 10.]);
    assert!(
        (f64::from(actual) - expected).abs() < 1e-8,
        "{actual} {expected}"
    );
    assert!(signed.sample([14., 10., 10.]) < 0.);
    assert!(igm(&frame, &[0, 0], 0.25, &canceled).is_err());
    assert!(igm(&frame, &[0], 0.25, &canceled).is_err());
}

#[test]
fn promolecule_rejects_unsupported_elements_invalid_spacing_and_cancellation() {
    let canceled = AtomicBool::new(false);
    let unsupported = frame(vec![88], vec![[0.; 3]]);
    assert!(
        promolecular(&unsupported, 0.1, &canceled)
            .unwrap_err()
            .contains("Rn")
    );
    let he = frame(vec![2], vec![[0.; 3]]);
    assert!(promolecular(&he, 0., &canceled).is_err());
    assert!(promolecular(&he, 0.001, &canceled).is_err());
    assert!(promolecular(&he, 0.1, &AtomicBool::new(true)).is_err());
}

// Two idealized waters with a linear O–H···O contact, built here in Å.
#[test]
fn water_dimer_attraction_fades_on_separation_at_both_resolutions() {
    let canceled = AtomicBool::new(false);
    for step in [0.25, 0.125] {
        for distance in [2.94, 6.] {
            let frame = frame(
                vec![8, 1, 1, 8, 1, 1],
                vec![
                    [0., 0., 0.],
                    [0.96, 0., 0.],
                    [-0.24, 0.93, 0.],
                    [distance, 0., 0.],
                    [distance + 0.59, 0., 0.76],
                    [distance + 0.59, 0., -0.76],
                ],
            );
            let ids = fragments(&frame);
            assert_eq!(ids, [0, 0, 0, 1, 1, 1]);
            let density = promolecular(&frame, step, &canceled).unwrap();
            let [gradient, signed] = rdg(&density, 0.05, &canceled).unwrap();
            let [delta, igm_signed] = igm(&frame, &ids, step, &canceled).unwrap();
            let lattice = density.data().lattice;
            let [nx, ny, _] = lattice.size;
            let mut min_s = f32::INFINITY;
            let mut signed_at_min = 0.;
            for (i, &s) in gradient.data().values.iter().enumerate() {
                if s < min_s && signed.data().values[i] < -0.001 {
                    let [x, y, z] =
                        lattice.point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64));
                    if (1.4..distance - 0.8).contains(&x) && y.hypot(z) < 0.5 {
                        min_s = s;
                        signed_at_min = signed.data().values[i];
                        assert_eq!(igm_signed.data().values[i], signed_at_min);
                    }
                }
            }
            eprintln!(
                "O···O {distance} Å, step {step} Å, contact min RDG {min_s}, sign(λ₂)ρ {signed_at_min}, peak δg inter {}",
                delta.peak()
            );
            if distance < 3. {
                assert!(min_s < 0.5);
                assert!((-0.03..-0.015).contains(&signed_at_min));
                assert!(delta.peak() > 0.005);
            } else {
                assert!(min_s > 0.5);
                assert!(delta.peak() < 0.001);
            }
        }
    }
}

#[test]
fn finite_density_tail_does_not_overflow_the_gradient_field() {
    let density = field(|[x, _, _]| if x > 0. { 0.001 } else { 1e-42 });
    let [gradient, _] = rdg(&density, 0.05, &AtomicBool::new(false)).unwrap();
    assert_eq!(gradient.data().values[13], MASKED_RDG);
}
