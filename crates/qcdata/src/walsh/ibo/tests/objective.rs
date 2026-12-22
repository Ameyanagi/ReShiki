//! Compare the analytic pair update with the original atomic population objective.
use super::super::dense::Matrix;
use super::{Harmonics, jacobi, objective, rotate};

/// The three coupled π orbitals of g-xTB tropylium (#1729), in Löwdin
/// coordinates after 20 unaccelerated sweeps. Atom order relative to the
/// CLI fixture: 10,13,2,7,9,5,6,8,0,1,11,3,4,12. Each AO row holds its
/// atom index and amplitudes from columns 5, 9 and 14 (all zero-based).
#[test]
fn slow_collective_rotation_converges_in_the_occupied_space() {
    let rows: Vec<(usize, [f64; 3])> =
        serde_json::from_str(include_str!("tropylium-pi.json")).unwrap();
    let atoms: Vec<_> = rows.iter().map(|r| r.0).collect();
    let mut x = Matrix::from_fn(rows.len(), 3, |i, j| rows[i].1[j]);
    let projector = x.mul(&x.transpose());
    jacobi(&mut x, &atoms, 14, &|| false).unwrap();
    // Compare with a long unaccelerated run. The projector includes all
    // AO populations on its diagonal, regardless of which orbital holds them.
    assert!(objective(&x, &atoms, 14) > 0.11960031);
    for (before, after) in projector
        .values()
        .iter()
        .zip(x.mul(&x.transpose()).values())
    {
        assert!((before - after).abs() < 1e-11);
    }
    let gram = x.transpose().mul(&x);
    for i in 0..3 {
        assert!((gram[(i, i)] - 1.).abs() < 1e-11);
        for j in 0..i {
            assert!(gram[(i, j)].abs() < 1e-11);
            let score = |angle| {
                let mut trial = x.clone();
                rotate(&mut trial, i, j, angle);
                objective(&trial, &atoms, 14)
            };
            let slope = (score(1e-5) - score(-1e-5)) / 2e-5;
            assert!(slope.abs() < 1e-6, "{i},{j}: {slope}");
        }
    }
}

struct Random(u64);
impl Random {
    fn signed(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as f64 / u32::MAX as f64 * 2. - 1.
    }
}

#[test]
fn pair_update_matches_dense_angle_scan() {
    let mut random = Random(2207);
    for _ in 0..64 {
        let mut h = Harmonics::default();
        let mut blocks = vec![];
        for _ in 0..4 {
            let (u, v, w, z) = (
                random.signed(),
                random.signed(),
                random.signed(),
                random.signed(),
            );
            let (a, b, c) = (u * u + v * v, w * w + z * z, u * w + v * z);
            h.add(a, b, c);
            blocks.push((a, b, c));
        }
        let score = |theta: f64| {
            let (s, c) = theta.sin_cos();
            blocks
                .iter()
                .map(|&(a, b, x)| {
                    (a * c * c + b * s * s + 2. * x * c * s).powi(4)
                        + (a * s * s + b * c * c - 2. * x * c * s).powi(4)
                })
                .sum::<f64>()
        };
        let (angle, gain) = h.best();
        assert!((score(angle) - score(0.) - gain).abs() < 1e-10);
        let scan = (0..4096)
            .map(|i| score(i as f64 * std::f64::consts::FRAC_PI_2 / 4096.))
            .fold(0., f64::max);
        assert!(score(angle) >= scan - 1e-11);
    }
}

#[test]
fn converged_orbitals_resist_small_random_pair_rotations() {
    let mut random = Random(311);
    let mut x = Matrix::from_fn(8, 5, |i, j| f64::from(u8::from(i == j)));
    // Rotate AO rows to produce a nontrivial orthonormal occupied space.
    for p in 0..8 {
        for q in 0..p {
            let (s, c) = random.signed().sin_cos();
            for j in 0..5 {
                let (a, b) = (x[(q, j)], x[(p, j)]);
                x[(q, j)] = c * a + s * b;
                x[(p, j)] = c * b - s * a;
            }
        }
    }
    let atom = [0, 0, 1, 1, 2, 2, 3, 3];
    jacobi(&mut x, &atom, 4, &|| false).unwrap();
    for _ in 0..5 {
        for j in 1..5 {
            for i in 0..j {
                let score = |theta: f64| {
                    let (s, c) = theta.sin_cos();
                    let mut pops = [[0.; 2]; 4];
                    for (k, &a) in atom.iter().enumerate() {
                        let (u, v) = (x[(k, i)], x[(k, j)]);
                        pops[a][0] += (c * u + s * v).powi(2);
                        pops[a][1] += (c * v - s * u).powi(2);
                    }
                    pops.iter().flatten().map(|u| u.powi(4)).sum::<f64>()
                };
                assert!(score(0.02 * random.signed()) <= score(0.) + 1e-10);
            }
        }
    }
}

#[test]
fn bent_bond_pair_resolves_to_the_same_axial_and_transverse_orbitals() {
    let shells = (0..2)
        .flat_map(|atom| {
            [0, 1].map(move |l| crate::Shell {
                atom,
                l,
                pure: false,
                exponents_per_bohr2: vec![1.],
                coefficients: vec![1.],
            })
        })
        .collect();
    let basis = crate::BasisSet { shells };
    let xyz = [[0., 0., 0.], [1.3, 0., 0.]];
    // On each carbon, the sigma orbital is s and the pi orbital is pz.
    let ao_atom = [0, 0, 0, 0, 1, 1, 1, 1];
    let weight = std::f64::consts::FRAC_1_SQRT_2;
    for angle in [0.2_f64, std::f64::consts::FRAC_PI_4, -0.93] {
        let (s, c) = angle.sin_cos();
        let mut amps = Matrix::from_fn(8, 2, |i, j| {
            let (sigma, pi) = match i % 4 {
                0 => (weight, 0.),
                3 => (0., weight),
                _ => (0., 0.),
            };
            if j == 0 {
                c * sigma + s * pi
            } else {
                c * pi - s * sigma
            }
        });
        super::super::pairs::resolve(&mut amps, &ao_atom, &basis, &xyz);
        for atom in [0, 4] {
            assert!(
                (amps[(atom, 0)].abs() - weight).abs() < 1e-12 && amps[(atom + 3, 0)].abs() < 1e-12
            );
            assert!(
                (amps[(atom + 3, 1)].abs() - weight).abs() < 1e-12 && amps[(atom, 1)].abs() < 1e-12
            );
        }
    }
}
