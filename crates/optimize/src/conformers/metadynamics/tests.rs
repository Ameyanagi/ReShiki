use super::*;

const CHAIN: [Vector; 4] = [
    [-0.6, 1.4, 0.],
    [0., 0., 0.],
    [1.53, 0., 0.],
    [2.13, -1.4, 0.],
];
const BONDS: [(usize, usize, u8); 3] = [(0, 1, 1), (1, 2, 1), (2, 3, 1)];

#[test]
fn gaussian_gradient_matches_finite_differences_after_rigid_alignment() {
    let mut x = CHAIN.to_vec();
    x.push([-1.65, 1.4, 0.]);
    let search = Metadynamics::new(&[6, 6, 6, 6, 1], &BONDS, &x).unwrap();
    let topology = search.topology();
    let identity = topology.automorphisms(1);
    let hills = [Centered::new(topology, &x)];
    let mut gradient = vec![[0.; 3]; x.len()];
    let height = search.add_bias(&identity, &hills, &x, &mut gradient);
    assert!((height * KCAL_PER_HARTREE - 1.6).abs() < 1e-12);
    assert!(gradient.as_flattened().iter().all(|v| v.abs() < 1e-13));
    for point in &mut x {
        let [a, b, c] = *point;
        *point = [c + 3., a - 5., b + 8.];
    }
    assert!((search.add_bias(&identity, &hills, &x, &mut gradient) - height).abs() < 1e-12);
    x[3][0] += 0.65;
    let energy = search.add_bias(&identity, &hills, &x, &mut gradient);
    assert!(energy < height);
    assert_eq!(gradient[4], [0.; 3]);
    for i in 0..x.len() {
        for k in 0..3 {
            let displaced = |h: f64| {
                let mut point = x.clone();
                point[i][k] += h;
                search.add_bias(&identity, &hills, &point, &mut [[0.; 3]; 5])
            };
            let numeric = (displaced(1e-5) - displaced(-1e-5)) / 2e-5;
            assert!((numeric - gradient[i][k]).abs() < 1e-11);
        }
    }
}

#[test]
fn torsion_transfer_keeps_bonds_and_excludes_ring_double_and_metal_axes() {
    let search = Metadynamics::new(&[6; 4], &BONDS, &CHAIN).unwrap();
    assert_eq!(search.screen.rotors.len(), 1);
    let mut donor = CHAIN;
    donor[3] = [2.13, 0., 1.4];
    let mut child = CHAIN;
    search.screen.rotors[0].cross(&mut child, &donor, &mut Random(3));
    for (p, q) in child.into_iter().zip(donor) {
        assert!(length(subtract(p, q)) < 1e-12);
    }
    let mut ring = BONDS.to_vec();
    ring.push((0, 3, 1));
    let mut double = BONDS;
    double[1].2 = 2;
    for (numbers, bonds) in [
        ([6; 4], &ring[..]),
        ([6; 4], &double[..]),
        ([6, 26, 6, 6], &BONDS[..]),
    ] {
        let search = Metadynamics::new(&numbers, bonds, &CHAIN).unwrap();
        assert!(search.screen.rotors.is_empty());
    }
}

#[test]
fn screens_clashes_broken_bonds_and_tetrahedral_inversion() {
    let mut model = [
        [0., 0., 0.],
        [0.8, 0.8, 0.8],
        [-0.8, -0.8, 0.8],
        [-0.8, 0.8, -0.8],
        [0.8, -0.8, -0.8],
    ];
    let bonds = [(0, 1, 1), (0, 2, 1), (0, 3, 1), (0, 4, 1)];
    let search = Metadynamics::new(&[6, 9, 7, 8, 6], &bonds, &model).unwrap();
    assert!(search.accepts(&model));
    model.swap(1, 2);
    assert!(!search.accepts(&model));
    model[1] = model[2];
    assert!(!search.accepts(&model));
    assert!(Metadynamics::new(&[6, 9, 7, 8, 6], &bonds, &model).is_err());
    let search = Metadynamics::new(&[6; 4], &BONDS, &CHAIN).unwrap();
    let mut broken = CHAIN;
    broken[0][1] += 2.;
    assert!(!search.accepts(&broken));
}

#[test]
fn exchanging_the_ends_of_one_octahedral_axis_inverts_handedness() {
    let mut model = [
        [0., 0., 0.],
        [2., 0., 0.],
        [-2., 0., 0.],
        [0., 2., 0.],
        [0., -2., 0.],
        [0., 0., 2.],
        [0., 0., -2.],
    ];
    let search = Metadynamics::new(&[26, 7, 7, 7, 7, 7, 7], &[], &model).unwrap();
    assert!(search.accepts(&model));
    // Three axes × two directions each give 3! × 2³ mappings instead of 6!.
    let mappings = search.topology().automorphisms(128);
    assert_eq!(mappings.perms().len(), 48);
    assert!(!mappings.truncated());
    model.swap(1, 2);
    assert!(!search.accepts(&model));
    model.swap(3, 4);
    assert!(search.accepts(&model));
    model.swap(1, 3);
    assert!(!search.accepts(&model));
}

#[test]
fn a_disconnected_counterion_may_move_without_leaving_the_complex() {
    let mut model = [[0., 0., 0.], [1.5, 0., 0.], [-3.5, 0., 0.]];
    let search = Metadynamics::new(&[6, 6, 17], &[(0, 1, 1)], &model).unwrap();
    model[2] = [5., 0., 0.];
    assert!(search.accepts(&model));
    model[2] = [12., 0., 0.];
    assert!(!search.accepts(&model));
}

fn diruthenium() -> (Vec<u8>, Vec<Vector>) {
    let xyz = include_str!("../../../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    xyz.lines()
        .skip(2)
        .map(|line| {
            let mut fields = line.split_whitespace();
            let number = match fields.next().unwrap() {
                "Ru" => 44,
                "C" => 6,
                "H" => 1,
                _ => unreachable!(),
            };
            (number, from_fn(|_| fields.next().unwrap().parse().unwrap()))
        })
        .unzip()
}

#[test]
fn diruthenium_model_retains_both_contacts_of_each_bridging_hydride() {
    let (numbers, mut model) = diruthenium();
    let search = Metadynamics::new(&numbers, &[], &model).unwrap();
    assert!(search.accepts(&model));
    let h = model.len() - 1;
    for z in [-1., 1.] {
        model[h][2] = z;
        assert!(!search.accepts(&model));
    }
}

// Pair springs are invariant to rigid motion and exactly at equilibrium at the
// input, making a convenient reference independent of a particular worker.
struct Springs<'a> {
    reference: &'a [Vector],
    calls: usize,
    cancel_at: Option<usize>,
}

impl Potential for Springs<'_> {
    fn evaluate(&mut self, x: &[f64], gradient: &mut [f64], _: Accuracy) -> Result<f64, EvalError> {
        self.calls += 1;
        if Some(self.calls) == self.cancel_at {
            return Err(EvalError::Cancelled);
        }
        gradient.fill(0.);
        let x = x.as_chunks::<3>().0;
        let gradient = gradient.as_chunks_mut::<3>().0;
        let mut energy = 0.;
        for i in 0..x.len() {
            for j in i + 1..x.len() {
                let delta = subtract(x[i], x[j]);
                let r = length(delta);
                let dr =
                    r - length(subtract(self.reference[i], self.reference[j])) / ANGSTROM_PER_BOHR;
                energy += 0.05 * dr * dr;
                for (k, d) in delta.into_iter().enumerate() {
                    let force = 0.1 * dr * d / r;
                    gradient[i][k] += force;
                    gradient[j][k] -= force;
                }
            }
        }
        Ok(energy)
    }
}

#[test]
fn dynamics_is_reproducible_and_uses_the_potential_for_every_step() {
    let search = Metadynamics::new(&[6; 4], &BONDS, &CHAIN).unwrap();
    let sample = |seed| {
        let mut p = Springs {
            reference: &CHAIN,
            calls: 0,
            cancel_at: None,
        };
        let mut progress = vec![];
        let pool = search
            .sample(&mut p, &[12.; 4], 7, seed, |done| progress.push(done))
            .unwrap();
        assert_eq!(progress, (1..=7).collect::<Vec<_>>());
        assert_eq!(p.calls, 1 + 4 * 40);
        assert!(pool.len() >= 5);
        assert!(pool.iter().all(|x| search.accepts(x)));
        pool
    };
    let pool = sample(42);
    assert_eq!(pool, sample(42));
    assert_ne!(pool[1], sample(43)[1]);
    let mut p = Springs {
        reference: &CHAIN,
        calls: 0,
        cancel_at: Some(4),
    };
    assert_eq!(
        search.sample(&mut p, &[12.; 4], 4, 42, |_| {}),
        Err(EvalError::Cancelled)
    );
    assert_eq!(p.calls, 4);
    assert!(search.sample(&mut p, &[0.; 4], 4, 42, |_| {}).is_err());
}

#[test]
fn five_coordinate_hydride_keeps_its_site_even_at_equal_bond_lengths() {
    for mut model in [
        [
            [0.; 3],
            [0., 0., 1.55],
            [0., 0., -1.81],
            [1.8, 0., 0.],
            [-0.9, 1.559, 0.],
            [-0.9, -1.559, 0.],
        ],
        [
            [0.; 3],
            [0., 0., 1.55],
            [-1.8, 0., 0.],
            [1.8, 0., 0.],
            [0., 1.8, 0.],
            [0., -1.8, 0.],
        ],
    ] {
        let search = Metadynamics::new(&[27, 1, 6, 6, 6, 6], &[], &model).unwrap();
        assert!(search.accepts(&model));
        model[1] = [1.55, 0., 0.];
        model[3] = [0., 0., 1.8];
        assert!(!search.accepts(&model));
    }
}

#[test]
fn long_trajectory_rolls_the_bias_without_extra_potential_calls() {
    let search = Metadynamics::new(&[6; 4], &BONDS, &CHAIN).unwrap();
    let mut p = Springs {
        reference: &CHAIN,
        calls: 0,
        cancel_at: None,
    };
    let pool = search.sample(&mut p, &[12.; 4], 43, 42, |_| {}).unwrap();
    assert_eq!(p.calls, 1 + 28 * 40);
    assert!(pool.len() > 24 + 14);
    assert!(pool.iter().all(|x| search.accepts(x)));
}

#[test]
fn torsion_budget_covers_each_flexible_ligand_axis_before_repeating() {
    // Heavy-atom model of a linear Ag(I) complex with one hexylamine ligand.
    let mut model = vec![[-3.58, 2.22, 0.], [-1.79, 1.11, 0.]];
    model.extend((0..7).map(|i| [1.28 * f64::from(i), 0.82 * f64::from(i % 2), 0.]));
    let bonds: Vec<_> = (0..8).map(|i| (i, i + 1, 1)).collect();
    let search = Metadynamics::new(&[7, 47, 7, 6, 6, 6, 6, 6, 6], &bonds, &model).unwrap();
    assert_eq!(search.screen.rotors.len(), 5);
    for seed in 0..16 {
        let mut p = Springs {
            reference: &model,
            calls: 0,
            cancel_at: None,
        };
        let pool = search
            .sample(
                &mut p,
                &[14., 108., 14., 12., 12., 12., 12., 12., 12.],
                16,
                seed,
                |_| {},
            )
            .unwrap();
        assert_eq!(p.calls, 1 + 10 * 40);
        assert_eq!(pool.len(), 16);
        // The fixed end identifies the parent. The first atom displaced
        // beyond each axis distinguishes its rotation from the other four.
        let (parents, children) = pool.split_at(11);
        let mut moved = children
            .iter()
            .map(|child| {
                let parent = parents.iter().find(|x| x[0] == child[0]).unwrap();
                parent
                    .iter()
                    .zip(child)
                    .position(|(&a, &b)| length(subtract(a, b)) > 1e-6)
                    .unwrap()
            })
            .collect::<Vec<_>>();
        moved.sort_unstable();
        assert_eq!(moved, [4, 5, 6, 7, 8], "seed {seed}");
    }
}

#[test]
fn substituted_cp_turns_as_one_face_or_only_at_the_ethyl_arm() {
    let (mut numbers, mut model) = diruthenium();
    // Present all five Ru–C, ring and Cp–methyl bonds as possible single
    // bonds. Ring edges, metal contacts and hydrogen-only ends cannot turn.
    let mut bonds = Vec::new();
    for i in 0..5 {
        bonds.extend([
            (0, 2 + i, 1),
            (2 + i, 2 + (i + 1) % 5, 1),
            (2 + i, 7 + i, 1),
        ]);
    }
    let methyl = Metadynamics::new(&numbers, &bonds, &model).unwrap();
    assert!(methyl.screen.rotors.is_empty());

    // Replace one terminal H with a united-atom methyl group.
    numbers[14] = 6;
    let arm = subtract(model[14], model[7]);
    model[14] = from_fn(|i| model[7][i] + 1.53 * arm[i] / length(arm));
    bonds.push((7, 14, 1));
    let ethyl = Metadynamics::new(&numbers, &bonds, &model).unwrap();
    assert_eq!(ethyl.screen.rotors.len(), 2);
    // With just three starts, retain a dynamics step and give the
    // collective move priority over the pendant single bond.
    let mut springs = Springs {
        reference: &model,
        calls: 0,
        cancel_at: None,
    };
    let trials = ethyl
        .sample(&mut springs, &vec![100.; model.len()], 3, 42, |_| {})
        .unwrap();
    assert_eq!(springs.calls, 41);
    assert!(
        trials
            .iter()
            .any(|trial| length(subtract(trial[2], model[2])) > 1.)
    );
    let mut face = model.clone();
    ethyl.screen.rotors[0].cross(&mut face, &model, &mut Random(3));
    assert!(ethyl.accepts(&face));
    assert_eq!(face[..2], model[..2]);
    assert_eq!(face[27..], model[27..]);
    assert!(length(subtract(face[2], model[2])) > 1.);
    for i in 2..27 {
        for j in 2..i {
            assert!(
                (length(subtract(face[i], face[j])) - length(subtract(model[i], model[j]))).abs()
                    < 1e-10
            );
        }
    }
    // An extra contact to the other metal tethers the face.
    let mut tethered = bonds.clone();
    tethered.push((14, 1, 1));
    assert!(
        Metadynamics::new(&numbers, &tethered, &model)
            .unwrap()
            .screen
            .rotors
            .is_empty()
    );
    let mut child = model.clone();
    ethyl.screen.rotors[1].cross(&mut child, &model, &mut Random(3));
    assert!(ethyl.accepts(&child));
    assert!(length(subtract(child[14], model[14])) > 2.);
    assert_eq!(child[..7], model[..7]);
    assert_eq!(child[15..], model[15..]);
}
