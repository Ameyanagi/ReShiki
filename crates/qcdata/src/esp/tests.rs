use super::{
    integrals::{boys, series},
    *,
};
use crate::{Shell, primitive_norm};
use std::f64::consts::PI;

fn shell(atom: u32, l: u8) -> Shell {
    Shell {
        atom,
        l,
        pure: l >= 2,
        exponents_per_bohr2: vec![0.7],
        coefficients: vec![1.],
    }
}

fn attraction(l: u8, m: u8, a: [f64; 3], b: [f64; 3], point: [f64; 3], i: usize, j: usize) -> f64 {
    let basis = BasisSet {
        shells: vec![shell(0, l), shell(1, m)],
    };
    let xyz = [a, b].map(|p| p.map(|v| v * ANGSTROM_PER_BOHR));
    let (shells, _) = prepare(&basis, &xyz).unwrap();
    shell_pair(&shells[0], &shells[1], |u, v| f64::from(u == i && v == j))
        .iter()
        .map(|pair| pair.value(point))
        .sum()
}

#[test]
fn normalized_ss_at_product_center_matches_closed_form() {
    let distance: f64 = 1.2;
    let expected = 2. * (1.4 / PI).sqrt() * (-0.35 * distance.powi(2)).exp();
    let value = attraction(
        0,
        0,
        [0.; 3],
        [distance, 0., 0.],
        [distance / 2., 0., 0.],
        0,
        0,
    );
    assert!((value - expected).abs() < 1e-14);
}

#[test]
fn boys_at_zero_intermediate_and_asymptotic_arguments() {
    for (t, n, reference) in [
        (0., 6, 1. / 13.),
        (1., 0, 0.746_824_132_812_427),
        (1., 2, 0.100_268_798_145_017_37),
        (50., 0, 0.125_331_413_731_550_02),
        (50., 3, 1.879_971_205_973_250_2e-6),
    ] {
        let value = boys(6, t)[n];
        assert!(
            (value - reference).abs() < 4e-15 * reference,
            "F_{n}({t}) = {value:e}"
        );
    }
}

#[test]
fn tabulated_boys_matches_the_series_between_grid_points() {
    // Up to 40, including points midway between table rows.
    for step in 0..=16_001 {
        let t = step as f64 * 0.0025;
        for n in 0..=6 {
            let (value, reference) = (boys(n, t), series::<7>(n, t));
            for k in 0..=n {
                assert!(
                    (value[k] - reference[k]).abs() <= 1e-14 * reference[k],
                    "F_{k}({t}) from order {n}: {:e} vs {:e}",
                    value[k],
                    reference[k]
                );
            }
        }
    }
}

#[test]
fn attraction_is_symmetric_for_pure_and_cartesian_shells() {
    let (a, b, point) = ([0.1, 0.2, 0.3], [0.4, -0.8, 0.1], [0.5, 0.3, -0.4]);
    for l in 1..=3 {
        for i in 0..shell(0, l).n_functions() {
            let ab = attraction(l, 1, a, b, point, i, 2);
            let ba = attraction(1, l, b, a, point, 2, i);
            assert!((ab - ba).abs() < 1e-14, "l={l}, i={i}");
        }
    }
}

#[test]
fn px_s_is_the_derivative_of_ss_wrt_the_bra_center() {
    let (a, b, point) = ([0.1, 0.2, 0.3], [0.4, -0.8, 0.1], [0.5, 0.3, -0.4]);
    let h = 1e-5;
    let at = |dx| attraction(0, 0, [a[0] + dx, a[1], a[2]], b, point, 0, 0);
    let ratio = primitive_norm(0.7, 1) / (2. * 0.7 * primitive_norm(0.7, 0));
    let derivative = ratio * (at(h) - at(-h)) / (2. * h);
    assert!((attraction(1, 0, a, b, point, 0, 0) - derivative).abs() < 1e-10);
}

#[test]
fn cartesian_d_orbital_matches_its_pure_combination() {
    let frame = Frame {
        numbers: vec![2],
        positions_angstrom: vec![[0.1, -0.2, 0.3]],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let canceled = AtomicBool::new(false);
    let points = [[0.7, -0.2, 0.9], [-2., 1.5, 0.8], [3., 2., -4.]];
    let values = |pure, coefficients| {
        let orbitals = Orbitals {
            basis: Some(BasisSet {
                shells: vec![Shell {
                    pure,
                    ..shell(0, 2)
                }],
            }),
            core_electrons: vec![],
            alpha: OrbitalSet {
                energies_hartree: vec![-1.],
                occupations: vec![2.],
                symmetries: vec![],
                rows: vec![0],
                coefficients,
            },
            beta: Beta::Restricted,
        };
        Potential::new(&frame, &orbitals, &canceled)
            .unwrap()
            .values(&points, 1, &canceled, &|_| {})
            .unwrap()
    };
    // The normalized xy component is identical in both bases. The pure m=0
    // component is zz − (xx + yy)/2 in normalized Cartesian functions.
    let pure = values(true, vec![0.8, 0., 0.6, 0., 0.]);
    let cartesian = values(false, vec![-0.3, 0.8, 0., -0.3, 0., 0.6]);
    for (a, b) in cartesian.into_iter().zip(pure) {
        assert!((a - b).abs() < 1e-13, "Cartesian {a:e}, pure {b:e}");
    }
}

#[test]
fn occupied_rows_follow_spin_and_sparse_storage() {
    let mut frame = Frame {
        numbers: vec![3],
        positions_angstrom: vec![[0.; 3]],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 2,
        drawing_atoms: vec![],
    };
    let mut orbitals = Orbitals {
        basis: Some(BasisSet {
            shells: vec![shell(0, 0), shell(0, 0)],
        }),
        core_electrons: vec![2],
        alpha: OrbitalSet {
            energies_hartree: vec![-1., 0., 1.],
            occupations: vec![0.75, 0., 0.],
            symmetries: vec![],
            rows: vec![0, 2],
            coefficients: vec![1., 0., 0., 1.],
        },
        beta: Beta::SameOrbitals {
            occupations: vec![0.25, 0., 0.],
        },
    };
    assert_eq!(
        Occupied::new(&frame, &orbitals).unwrap().rows,
        vec![(1., &[1., 0.][..])]
    );
    assert_eq!(
        occupied_rows(&orbitals).collect::<Vec<_>>(),
        [(Spin::Alpha, 0)]
    );
    let mut beta = orbitals.alpha.clone();
    beta.occupations = vec![0., 0., 0.25];
    orbitals.beta = Beta::Unrestricted(beta);
    assert_eq!(
        occupied_rows(&orbitals).collect::<Vec<_>>(),
        [(Spin::Alpha, 0), (Spin::Beta, 2)]
    );
    assert_eq!(
        Occupied::new(&frame, &orbitals).unwrap().rows,
        vec![(0.75, &[1., 0.][..]), (0.25, &[0., 1.][..])]
    );
    let potential = Potential::new(&frame, &orbitals, &AtomicBool::new(false)).unwrap();
    assert_eq!(potential.nuclei[0].1, 1.);
    orbitals.beta = Beta::SameOrbitals {
        occupations: vec![0., 0.25, 0.],
    };
    assert_eq!(
        occupied_rows(&orbitals).collect::<Vec<_>>(),
        [(Spin::Alpha, 0), (Spin::Alpha, 1)]
    );
    assert!(
        Occupied::new(&frame, &orbitals)
            .err()
            .unwrap()
            .to_string()
            .contains("every occupied orbital")
    );
    frame.multiplicity = 1;
    frame.charge = -1;
    orbitals.beta = Beta::Restricted;
    orbitals.alpha.occupations[0] = 2.;
    assert_eq!(
        Occupied::new(&frame, &orbitals).unwrap().rows,
        vec![(2., &[1., 0.][..])]
    );
    assert!(
        potential
            .values(&[[1.; 3]], 2, &AtomicBool::new(true), &|_| {})
            .is_err()
    );
}

/// Neutral CeF₃ from xTB (#1705): 85 electrons, an odd 55-electron Ce core and
/// a closed shell of 24 valence electrons, so restricted orbitals and a singlet.
#[test]
fn an_odd_core_valence_closed_shell_gives_a_density() {
    let mut frame = Frame {
        numbers: vec![58, 9, 9, 9],
        positions_angstrom: vec![
            [0., 0., 0.],
            [2.15, 0., 0.],
            [-1.075, 1.862, 0.],
            [-1.075, -1.862, 0.],
        ],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    // Three functions per atom and twelve doubly occupied rows.
    let n = 12;
    let set = |occupation: f64| OrbitalSet {
        energies_hartree: (0..n).map(|i| i as f64 * 0.1 - 1.).collect(),
        occupations: vec![occupation; n],
        symmetries: vec![],
        rows: (0..n as u32).collect(),
        coefficients: (0..n * n)
            .map(|k| if k % (n + 1) == 0 { 1. } else { 0. })
            .collect(),
    };
    let mut orbitals = Orbitals {
        basis: Some(BasisSet {
            shells: (0..n as u32).map(|i| shell(i / 3, 0)).collect(),
        }),
        core_electrons: vec![55, 2, 2, 2],
        alpha: set(2.),
        beta: Beta::Restricted,
    };
    // The frame alone counts all 85 electrons, which a singlet cannot hold.
    assert!(frame.validate().is_err());
    let occupied = Occupied::new(&frame, &orbitals).unwrap();
    let electrons: f64 = occupied.rows.iter().map(|(q, _)| q).sum();
    assert_eq!(electrons, 24.);
    let potential = Potential::new(&frame, &orbitals, &AtomicBool::new(false)).unwrap();
    assert_eq!(potential.nuclei[0].1, 3., "Ce's valence charge");

    // A Molden import keeps the all-electron doublet with both spin channels.
    frame.multiplicity = 2;
    orbitals.alpha = set(1.);
    orbitals.beta = Beta::Unrestricted(set(1.));
    assert_eq!(Occupied::new(&frame, &orbitals).unwrap().rows.len(), 24);

    // All-electron orbitals keep the all-electron spin rule.
    frame.multiplicity = 1;
    orbitals.alpha = set(2.);
    orbitals.beta = Beta::Restricted;
    orbitals.core_electrons.clear();
    let error = Occupied::new(&frame, &orbitals).err().unwrap().to_string();
    assert!(error.contains("spin multiplicity disagree"), "{error}");
}

#[test]
fn diffuse_d_pair_keeps_its_coulomb_integral() {
    let exponent = 1e-8;
    let basis = BasisSet {
        shells: vec![Shell {
            exponents_per_bohr2: vec![exponent],
            ..shell(0, 2)
        }],
    };
    let (shells, _) = prepare(&basis, &[[0.; 3]]).unwrap();
    let pairs = shell_pair(&shells[0], &shells[0], |i, j| f64::from(i == 1 && j == 1));
    let value: f64 = pairs.iter().map(|pair| pair.value([0.; 3])).sum();
    let expected = (2. * exponent / PI).sqrt() * 16. / 15.;
    assert!((value - expected).abs() < 1e-16);
}
