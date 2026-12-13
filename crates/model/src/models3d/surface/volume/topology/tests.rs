use super::super::FieldData;
use super::*;

fn field(lattice: Lattice, f: impl Fn(Vector) -> f64) -> Field {
    let [nx, ny, nz] = lattice.size;
    let values = (0..nx * ny * nz)
        .map(|i| {
            let p = [i % nx, i / nx % ny, i / (nx * ny)].map(|v| v as f64);
            f(lattice.point(p)) as f32
        })
        .collect();
    FieldData {
        label: "Analytic".into(),
        kind: Kind::Density,
        lattice,
        values,
    }
    .try_into()
    .unwrap()
}

const SKEW: Lattice = Lattice {
    size: [17, 13, 11],
    axes: [[0.25, 0., 0.], [0.125, 0.25, 0.], [0., 0.125, -0.25]],
    origin: [-2.75, -2.125, 1.25],
};

#[test]
fn off_grid_quadratics_on_a_left_handed_skew_grid() {
    let center = [0.0625, -0.125, 0.09375];
    for (kind, a, b, c) in [
        (CriticalKind::Bond, 1., -2., -3.),
        (CriticalKind::Ring, 1., -2., 3.),
        (CriticalKind::Cage, 1., 2., 3.),
    ] {
        let grid = field(SKEW, |p| {
            let [x, y, z] = from_fn(|i| p[i] - center[i]);
            128. + a * (x + y).powi(2) + b * (x - y).powi(2) + c * z * z
        });
        let points = analyze(&grid).unwrap();
        assert_eq!(points.len(), 1);
        let point = &points[0];
        assert_eq!(point.kind, kind);
        assert!(distance(point.position, center) < 2e-6);
        assert!((point.density - 128.).abs() < 3e-6);
        let laplacian = (4. * (a + b) + 2. * c) * ANGSTROM_PER_BOHR.powi(2);
        assert!((point.laplacian - laplacian).abs() < 1e-4);
        assert!(point.energy.is_none(), "Density alone cannot determine G");
        if kind == CriticalKind::Bond {
            // The transverse curvatures are −8 and −6 in Cartesian Å.
            assert!((point.ellipticity.unwrap() - 1. / 3.).abs() < 1e-4);
        } else {
            assert!(point.ellipticity.is_none());
        }
        assert!(point.path.is_empty(), "The grid contains no maxima");
    }
}

#[test]
fn symmetric_gaussian_pair_has_one_path_through_the_shared_node() {
    let errors = [1, 2].map(|scale| {
        let lattice = Lattice {
            size: SKEW.size.map(|n| 1 + scale * (n - 1)),
            axes: SKEW.axes.map(|v| v.map(|x| x / scale as f64)),
            ..SKEW
        };
        let pair = field(lattice, |[x, y, z]| {
            [-1.25, 1.25]
                .into_iter()
                .map(|a| (-((x - a).powi(2) + y * y + z * z)).exp())
                .sum()
        });
        let points = analyze(&pair).unwrap();
        assert_eq!(points.len(), 1);
        let point = &points[0];
        assert_eq!(point.kind, CriticalKind::Bond);
        assert!(norm(point.position) < 1e-6);
        let rho = 2. * (-1.25_f64.powi(2)).exp();
        assert!((point.density - rho).abs() < 1e-7);
        let laplacian = (4. * 1.25_f64.powi(2) - 6.) * rho * ANGSTROM_PER_BOHR.powi(2);

        assert!(point.path.contains(&point.position));

        let first = point.path.first().unwrap()[0];
        let last = point.path.last().unwrap()[0];
        assert!((first - last).abs() > 2.45);
        assert!((first + last).abs() < 1e-5);
        let deviation = point
            .path
            .iter()
            .map(|[_, y, z]| y.hypot(*z))
            .fold(0., f64::max);
        [(point.laplacian - laplacian).abs(), deviation]
    });
    let [coarse, fine] = errors;
    assert!(coarse[0] < 0.005 && coarse[1] < 0.005, "{errors:?}");
    assert!(
        fine[0] < coarse[0] && fine[1] < coarse[1] && fine[1] < 0.0005,
        "{errors:?}"
    );
}

#[test]
fn uphill_paths_follow_curvature_and_end_at_the_two_maxima() {
    let lattice = Lattice {
        size: [25, 17, 17],
        origin: [-1.5, -1., -1.],
        axes: [[0.125, 0., 0.], [0., 0.125, 0.], [0., 0., 0.125]],
    };
    let density = |[x, y, z]: Vector| 16. - (x * x - 1.).powi(2) - (y - x * x / 2.).powi(2) - z * z;
    let points = analyze(&field(lattice, density)).unwrap();
    assert_eq!(points.len(), 1);
    let path = &points[0].path;
    for endpoint in [path.first().unwrap(), path.last().unwrap()] {
        assert!((endpoint[0].abs() - 1.).abs() < 0.0005);
        assert!((endpoint[1] - 0.5).abs() < 0.0005);
    }
    // A straight segment from the saddle to either maximum would have y=0.25.
    assert!(
        path.iter()
            .any(|[x, y, _]| (x.abs() - 0.5).abs() < 0.02 && *y < 0.1)
    );
    let saddle = path.iter().position(|p| *p == points[0].position).unwrap();
    for (i, segment) in path.windows(2).enumerate() {
        let change = density(segment[1]) - density(segment[0]);
        assert!(if i < saddle {
            change <= 1e-10
        } else {
            change >= -1e-10
        });
    }
}

#[test]
fn rejects_invalid_density_and_omits_vacuum_peaks_and_degenerate_ridges() {
    assert!(analyze(&field(SKEW, |_| -1.)).is_err());
    assert!(
        analyze(&field(
            Lattice {
                size: [3; 3],
                ..SKEW
            },
            |_| 1.
        ))
        .is_err()
    );
    let mut data = field(SKEW, |_| 1.).data().clone();
    data.kind = Kind::Potential;
    assert!(analyze(&data.try_into().unwrap()).is_err());
    for grid in [
        field(SKEW, |_| 0.),
        field(SKEW, |_| 1.),
        field(SKEW, |[x, y, z]| 32. - x * x - y * y - z * z),
        field(SKEW, |[x, y, z]| 32. + (x - y).powi(2) - z * z),
    ] {
        assert!(analyze(&grid).unwrap().is_empty());
    }
}

#[test]
fn eight_gaussians_resolve_twelve_bonds_six_rings_and_one_cage() {
    // A separable sum of eight Gaussian peaks at the vertices of a cube.
    // Each factor has two maxima and a central minimum. All 27 stationary
    // points lie between grid samples, including the 8 excluded maxima.
    let lattice = Lattice {
        size: [24; 3],
        origin: [-2.3; 3],
        axes: [[0.2, 0., 0.], [0., 0.2, 0.], [0., 0., 0.2]],
    };
    let cube = field(lattice, |p| {
        p.into_iter()
            .map(|x| (-(x - 1.).powi(2)).exp() + (-(x + 1.).powi(2)).exp())
            .product()
    });
    let points = analyze(&cube).unwrap();
    let counts = [CriticalKind::Bond, CriticalKind::Ring, CriticalKind::Cage]
        .map(|kind| points.iter().filter(|point| point.kind == kind).count());
    assert_eq!(counts, [12, 6, 1]);
    assert_eq!(
        points.iter().filter(|point| !point.path.is_empty()).count(),
        12
    );
}

#[test]
fn canceled_analysis_has_no_partial_graph() {
    let grid = field(SKEW, |_| 1.);
    assert_eq!(
        analyze_with_cancel(&grid, &AtomicBool::new(true)).unwrap_err(),
        "QTAIM analysis canceled"
    );
}

#[test]
#[ignore = "Promolecular grid resolution study"]
fn promolecular_topology_at_both_inspector_resolutions() {
    // Idealized water dimer, planar benzene and eclipsed ferrocene.
    // These counts check convergence for the neutral Slater model only.
    use super::super::nci::promolecular;
    use reshiki_qcdata::Frame;
    let canceled = AtomicBool::new(false);
    let mut benzene = vec![];
    let mut ferrocene = vec![(26, [0.; 3])];
    for (atoms, height, n, radius) in [
        (&mut benzene, 0., 6, 1.397),
        (&mut ferrocene, 1.66, 5, 1.216431),
    ] {
        for i in 0..n {
            let (s, c) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).sin_cos();
            for (z, r) in [(6, radius), (1, radius + 1.08)] {
                atoms.push((z, [r * c, r * s, height]));
                if height > 0. {
                    atoms.push((z, [r * c, r * s, -height]));
                }
            }
        }
    }
    let water = vec![
        (8, [0., 0., 0.]),
        (1, [0.96, 0., 0.]),
        (1, [-0.24, 0.93, 0.]),
        (8, [2.94, 0., 0.]),
        (1, [3.53, 0., 0.76]),
        (1, [3.53, 0., -0.76]),
    ];
    for step in [0.125, 0.08] {
        for (name, atoms, expected) in [
            ("water", &water, [5, 0, 0]),
            ("benzene", &benzene, [12, 1, 0]),
            ("ferrocene", &ferrocene, [30, 12, 2]),
        ] {
            let (numbers, positions_angstrom) = atoms.iter().copied().unzip();
            let frame = Frame {
                numbers,
                positions_angstrom,
                charge: 0,
                multiplicity: 1,
                isotopes: vec![],
                masses_amu: vec![],
                drawing_atoms: vec![],
            };
            let grid = promolecular(&frame, step, &canceled).unwrap();
            let points = analyze(&grid).unwrap();
            let counts = [CriticalKind::Bond, CriticalKind::Ring, CriticalKind::Cage]
                .map(|kind| points.iter().filter(|p| p.kind == kind).count());
            let paths = points.iter().filter(|p| !p.path.is_empty()).count();
            assert_eq!(counts, expected, "{name} {step}");
            assert_eq!(paths, expected[0], "{name} {step}");
            for p in points.iter().filter(|p| p.kind == CriticalKind::Bond) {
                for endpoint in [p.path.first().unwrap(), p.path.last().unwrap()] {
                    assert!(
                        atoms.iter().any(|(_, a)| distance(*a, *endpoint) < 0.05),
                        "{name} {step} endpoint {endpoint:?}"
                    );
                }
            }
            if name == "water" {
                let contact = points
                    .iter()
                    .find(|p| (1.7..1.8).contains(&p.position[0]))
                    .unwrap();
                assert!((contact.density - 0.02366).abs() < 0.0001);
                assert!((contact.laplacian - 0.097).abs() < 0.003);
            }
        }
    }
}

#[test]
fn adjacent_saddle_and_maximum_survive_centered_difference_cancellation() {
    // Along x, d ln(ρ)/dx = 0.06 x(1−x). The sampled density turns at
    // x=0 and x=1, but the centered slopes at both nodes are negative.
    let lattice = Lattice {
        size: [8, 7, 7],
        origin: [-3.; 3],
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    };
    let grid = field(lattice, |[x, y, z]| {
        (0.06 * x * x * (0.5 - x / 3.) - 0.1 * (y * y + z * z)).exp()
    });
    let points = analyze(&grid).unwrap();
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].kind, CriticalKind::Bond);
    assert!(norm(points[0].position) < 1e-5);
}

#[test]
fn orbital_refinement_recovers_off_grid_saddle_and_local_virial_energies() {
    use reshiki_qcdata::{BasisSet, Beta, OrbitalSet, Shell};

    // One normalized Gaussian per spin at x = ±1 bohr. At their midpoint,
    // the density Hessian in atomic units is ρ diag(12, −4, −4) and each
    // orbital has |∇ψ|² = 4 ψ². Offset all three grid axes from the saddle.
    let mut frame = Frame {
        numbers: vec![1, 1],
        positions_angstrom: vec![[-ANGSTROM_PER_BOHR, 0., 0.], [ANGSTROM_PER_BOHR, 0., 0.]],
        charge: 0,
        multiplicity: 1,
        isotopes: vec![],
        masses_amu: vec![],
        drawing_atoms: vec![],
    };
    let occupied = |coefficients| OrbitalSet {
        energies_hartree: vec![-1.],
        occupations: vec![1.],
        symmetries: vec![],
        rows: vec![0],
        coefficients,
    };
    let mut orbitals = Orbitals {
        basis: Some(BasisSet {
            shells: (0..2)
                .map(|atom| Shell {
                    atom,
                    l: 0,
                    pure: false,
                    exponents_per_bohr2: vec![1.],
                    coefficients: vec![1.],
                })
                .collect(),
        }),
        core_electrons: vec![],
        alpha: occupied(vec![1., 0.]),
        beta: Beta::Unrestricted(occupied(vec![0., 1.])),
    };
    let lattice = Lattice {
        size: [25, 17, 17],
        origin: [-1.461, -1.024, -0.948],
        axes: [[0.125, 0., 0.], [0., 0.125, 0.], [0., 0., 0.125]],
    };
    let scale = (2. / std::f64::consts::PI).powf(1.5);
    let grid = field(lattice, |p| {
        frame
            .positions_angstrom
            .iter()
            .map(|&center| {
                let r = distance(p, center) / ANGSTROM_PER_BOHR;
                scale * (-2. * r * r).exp()
            })
            .sum()
    });
    let canceled = AtomicBool::new(false);
    let points = analyze_wavefunction(&grid, &frame, &orbitals, &canceled).unwrap();
    assert_eq!(points.len(), 1);
    let cp = &points[0];
    assert_eq!(cp.kind, CriticalKind::Bond);
    assert!(norm(cp.position) < 1e-7);
    assert!(cp.ellipticity.unwrap() < 1e-7);
    assert!(cp.path.contains(&cp.position));
    let rho = 2. * scale * (-2_f64).exp();
    assert!((cp.density - rho).abs() < 1e-7);
    assert!((cp.laplacian - 4. * rho).abs() < 1e-7);
    let energy = cp.energy.unwrap();
    assert!((energy.g - 2. * rho).abs() < 1e-7);
    assert!((energy.v + 3. * rho).abs() < 1e-7);
    assert!((energy.h + rho).abs() < 1e-7);

    // Same numerical orbitals, now representing only the valence electrons
    // of a lithium pair. Preserve the graph without assigning energies.
    frame.numbers = vec![3, 3];
    orbitals.core_electrons = vec![2, 2];
    let valence = analyze_wavefunction(&grid, &frame, &orbitals, &canceled).unwrap();
    assert_eq!(valence.len(), 1);
    assert_eq!(valence[0].kind, CriticalKind::Bond);
    assert!(valence[0].energy.is_none());
}
