use reshiki_qcdata::{BasisSet, Shell, walsh::*};

fn frame(shells: Vec<Shell>, rows: Vec<f32>, occupations: Vec<f64>) -> OrbitalFrame {
    let n = occupations.len();
    OrbitalFrame {
        path_index: 0,
        coordinate: 0.,
        basis: Some(BasisSet { shells }),
        channels: vec![Spectrum {
            energies_hartree: (0..n).map(|i| i as f64).collect(),
            occupations,
            shared_beta: vec![],
            coefficients: rows,
        }],
    }
}

fn shell(atom: u32, l: u8) -> Shell {
    Shell {
        atom,
        l,
        pure: false,
        exponents_per_bohr2: vec![0.6],
        coefficients: vec![1.],
    }
}

#[test]
fn hydrogen_bond_and_antibond_have_opposite_pair_population_and_track_scores() {
    let first = frame(
        vec![shell(0, 0), shell(1, 0)],
        vec![0.6, 0.6, -1., 1.],
        vec![2., 0.],
    );
    let mut last = first.clone();
    last.path_index = 1;
    last.coordinate = 1.;
    last.channels[0].energies_hartree[1] += 0.4;
    let xyz = vec![[0.; 3], [0.74, 0., 0.]];
    let mut d = WalshDiagram::new(vec![first, last]);
    d.follow(|_| Some(xyz.clone()), || false).unwrap();
    d.characterize(0, |_| Some(xyz.clone()), &["H", "H"], &[[0, 1]], || false)
        .unwrap();
    let bond = d.tracks[0].character.as_ref().unwrap();
    let anti = d.tracks[1].character.as_ref().unwrap();
    let data = serde_json::to_value(&d.tracks[0]).unwrap();
    for key in ["start_character", "character", "end_character"] {
        assert_eq!(data[key]["kind"], "sigma");
        assert_eq!(data[key]["pair"]["atoms"], serde_json::json!([0, 1]));
    }
    assert_eq!(bond.name, "σ H1–H2");
    assert_eq!(anti.name, "σ* H1–H2");
    assert!(bond.pair.unwrap().population > 0.);
    assert!(anti.pair.unwrap().population < 0.);
    assert!((anti.score_hartree - 0.4).abs() < 1e-12);
    assert_eq!(anti.reacting_weight, 1.);
    assert_eq!(d.light().tracks, d.tracks);
}

#[test]
fn ethylene_transverse_p_orbitals_are_pi_and_pi_star_after_rotation() {
    // Synthetic ethylene valence rows with only the carbon p orbitals normal
    // to the molecular plane contributing to the two pi MOs.
    let shells = vec![
        shell(0, 1),
        shell(1, 1),
        shell(2, 0),
        shell(3, 0),
        shell(4, 0),
        shell(5, 0),
    ];
    let n = 10;
    let mut rows = vec![0.; n * n];
    // Bond axis y; p_x on the two carbons lies normal to the yz molecular plane.
    for (i, (a, b)) in [(0.65, 0.65), (1.1, -1.1)].into_iter().enumerate() {
        rows[i * n] = a;
        rows[i * n + 3] = b;
    }
    for (i, ao) in [1, 2, 4, 5, 6, 7, 8, 9].into_iter().enumerate() {
        rows[(i + 2) * n + ao] = 1.;
    }
    let mut d = WalshDiagram::new(vec![frame(
        shells,
        rows,
        vec![2., 0., 2., 0., 0., 0., 0., 0., 0., 0.],
    )]);
    let xyz = vec![
        [0., -0.67, 0.],
        [0., 0.67, 0.],
        [0., -1.2, 0.9],
        [0., -1.2, -0.9],
        [0., 1.2, 0.9],
        [0., 1.2, -0.9],
    ];
    d.follow(|_| Some(xyz.clone()), || false).unwrap();
    d.characterize(
        0,
        |_| Some(xyz.clone()),
        &["C", "C", "H", "H", "H", "H"],
        &[[0, 2]],
        || false,
    )
    .unwrap();
    let pi = d.tracks[0].character.as_ref().unwrap();
    assert_eq!(pi.name, "π C1–C2");
    assert_eq!(d.tracks[1].character.as_ref().unwrap().name, "π* C1–C2");
    assert!((pi.reacting_weight - 0.5).abs() < 1e-10);
}

#[test]
fn one_center_occupied_oxygen_orbital_is_nonbonding() {
    let mut d = WalshDiagram::new(vec![frame(
        vec![shell(0, 0), shell(1, 0)],
        vec![1., 0., 0., 1.],
        vec![2., 0.],
    )]);
    let xyz = vec![[0.; 3], [1., 0., 0.]];
    d.follow(|_| Some(xyz.clone()), || false).unwrap();
    d.characterize(0, |_| Some(xyz.clone()), &["O", "H"], &[], || false)
        .unwrap();
    let lone = d.tracks[0].character.as_ref().unwrap();
    assert_eq!(lone.name, "n O1");
    assert!(lone.pair.is_none());
    assert_eq!(lone.reacting_weight, 0.);
}

#[test]
fn a_track_changes_from_bond_to_an_oxygen_lone_pair_between_endpoints() {
    let a = frame(
        vec![shell(0, 0), shell(1, 0)],
        vec![0.7, 0.7, 1., -1.],
        vec![2., 0.],
    );
    let mut b = a.clone();
    b.path_index = 1;
    b.channels[0].coefficients = vec![0.95, 0.10, -0.10, 0.95];
    let geometry = |i| Some(vec![[0.; 3], [if i == 0 { 1. } else { 3. }, 0., 0.]]);
    let mut d = WalshDiagram::new(vec![a, b]);
    d.follow(geometry, || false).unwrap();
    d.characterize(0, geometry, &["O", "C"], &[[0, 1]], || false)
        .unwrap();
    let t = &d.tracks[0];
    assert_eq!(t.start_character.as_ref().unwrap().kind, OrbitalKind::Sigma);
    assert_eq!(
        t.end_character.as_ref().unwrap().kind,
        OrbitalKind::LonePair
    );
    assert_eq!(t.end_character.as_ref().unwrap().atoms[0].atom, 0);
}
