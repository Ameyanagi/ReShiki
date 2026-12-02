use reshiki_qcdata::walsh::*;
use reshiki_qcdata::{BasisSet, Shell};

fn two_levels(index: usize, energies: [f64; 2], coefficients: [f32; 4]) -> OrbitalFrame {
    OrbitalFrame {
        path_index: index,
        coordinate: index as f64,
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
        channels: vec![Spectrum {
            energies_hartree: energies.to_vec(),
            occupations: vec![2., 0.],
            shared_beta: vec![],
            coefficients: coefficients.to_vec(),
        }],
    }
}

#[test]
fn neighboring_overlap_follows_swapped_character_and_aligns_sign() {
    let frames = vec![
        two_levels(2, [-0.3, 0.2], [1., 0., 0., 1.]),
        two_levels(6, [-0.11, -0.09], [0.15, 0.989, -0.989, 0.15]),
        two_levels(9, [-0.4, 0.1], [-0.15, -0.989, 0.989, -0.15]),
    ];
    let mut diagram = WalshDiagram::new(frames);
    let centers = [[0., 0., 0.], [4., 0., 0.]];
    diagram
        .follow(|_| Some(centers.to_vec()), || false)
        .unwrap();
    let track = &diagram.tracks[0];
    assert_eq!(track.levels, [0, 1, 1]);
    assert!(diagram.coefficients(track, 1).unwrap()[0] > 0.9);
    assert!(diagram.coefficients(track, 2).unwrap()[0] > 0.9);
    let crossing = &diagram.crossings[0];
    assert_eq!(crossing.frame_index, 6);
    assert_eq!(crossing.kind, CrossingKind::AvoidedCandidate);
    assert!((crossing.gap_hartree - 0.02).abs() < 1e-10);
}

#[test]
fn ambiguous_rotation_is_flagged_and_light_copy_preserves_track_energies() {
    let t = std::f32::consts::FRAC_1_SQRT_2;
    let mut diagram = WalshDiagram::new(vec![
        two_levels(0, [-1., 1.], [1., 0., 0., 1.]),
        two_levels(1, [-0.01, 0.01], [t, t, -t, t]),
    ]);
    diagram
        .follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert_eq!(diagram.crossings[0].kind, CrossingKind::AvoidedCandidate);
    let light = diagram.light();
    assert_eq!(light.tracks, diagram.tracks);
    for track in &light.tracks {
        assert!(light.coefficients(track, 1).is_none());
        assert!(light.spectrum(track, 1).is_some());
    }
}

#[test]
fn independent_characters_can_touch_without_mixing_or_swapping() {
    let mut d = WalshDiagram::new(vec![
        two_levels(0, [-1., 1.], [1., 0., 0., 1.]),
        two_levels(1, [0., 0.], [1., 0., 0., 1.]),
        two_levels(2, [-1., 1.], [1., 0., 0., 1.]),
    ]);
    d.follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert_eq!(d.tracks[0].levels, vec![0; 3]);
    assert_eq!(d.crossings.len(), 1);
    assert_eq!(d.crossings[0].kind, CrossingKind::Degenerate);
    assert_eq!(d.crossings[0].gap_hartree, 0.);
}

#[test]
fn a_clean_exchange_between_samples_leaves_crossing_type_unresolved() {
    let mut d = WalshDiagram::new(vec![
        two_levels(0, [-1., 1.], [1., 0., 0., 1.]),
        two_levels(1, [-1., 1.], [0., 1., 1., 0.]),
    ]);
    d.follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert_eq!(d.crossings[0].kind, CrossingKind::UnresolvedExchange);
}

#[test]
fn unrestricted_channels_follow_independently_and_shared_spins_sum_occupations() {
    let mut a = two_levels(0, [-1., 1.], [1., 0., 0., 1.]);
    let mut b = two_levels(1, [-1., 1.], [0., -1., 1., 0.]);
    for f in [&mut a, &mut b] {
        f.channels[0].occupations = vec![1., 0.];
        let mut beta = f.channels[0].clone();
        beta.coefficients = vec![1., 0., 0., 1.];
        f.channels.push(beta);
    }
    let mut d = WalshDiagram::new(vec![a, b]);
    d.follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert_eq!(d.tracks[0].levels, [0, 1]);
    assert_eq!(d.tracks[2].levels, [0, 0]);
    assert_eq!(d.point(&d.tracks[2], 1).unwrap().occupation, 1.);
    for f in &mut d.frames {
        f.channels.pop();
        f.channels[0].shared_beta = vec![0.75, 0.25];
    }
    d.follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert_eq!(d.point(&d.tracks[0], 0).unwrap().occupation, 1.75);
    assert_eq!(d.point(&d.tracks[0], 1).unwrap().occupation, 0.25);
}

#[test]
fn report_the_smallest_sampled_gap_in_a_numerically_degenerate_interval() {
    let frames = [0.1, 8e-8, 2e-8, 7e-8, 0.1]
        .into_iter()
        .enumerate()
        .map(|(i, gap)| two_levels(i, [0., gap], [1., 0., 0., 1.]))
        .collect();
    let mut d = WalshDiagram::new(frames);
    d.follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert_eq!(d.crossings.len(), 1);
    assert_eq!(d.crossings[0].frame_index, 2);
    assert_eq!(d.crossings[0].gap_hartree, 2e-8);
}
