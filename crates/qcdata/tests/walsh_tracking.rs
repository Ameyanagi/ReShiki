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
    let mut legacy = serde_json::to_value(&diagram).unwrap();
    for e in legacy["crossings"].as_array_mut().unwrap() {
        e.as_object_mut().unwrap().remove("sample");
        e.as_object_mut().unwrap().remove("tracks");
    }
    let cache: OrbitalCache = serde_json::from_value(legacy).unwrap();
    let restored = cache.get().unwrap();
    assert_eq!(restored.crossings[0].sample, 1);
    assert_eq!(restored.crossings[0].tracks, [0, 1]);
}

#[test]
fn middle_reference_preserves_the_degenerate_basis_and_follows_both_ways() {
    let identity = [1., 0., 0., 1.];
    let rotation = [0.6, 0.8, -0.8, 0.6];
    let mut diagram = WalshDiagram::new(vec![
        two_levels(1, [0., 0.], identity),
        two_levels(3, [0., 0.], rotation),
        two_levels(9, [0., 0.], identity),
    ]);
    let geometry = |i| {
        let x = i as f64 * 0.05;
        Some(vec![[x, 0., 0.], [8. + x, 0., 0.]])
    };
    let mut ordinary = diagram.clone();
    ordinary.follow(geometry, || false).unwrap();
    assert_eq!(ordinary.frames[0].channels[0].coefficients, identity);
    assert!(diagram.follow_from(3, geometry, || false).is_err());
    diagram.follow_from(1, geometry, || false).unwrap();
    assert_eq!(diagram.frames[1].channels[0].coefficients, rotation);
    for frame in &diagram.frames {
        for (&actual, expected) in frame.channels[0].coefficients.iter().zip(rotation) {
            assert!((actual - expected).abs() < 1e-6);
        }
    }
    let overlaps = diagram.step_overlaps(geometry, || false).unwrap();
    for (actual, expected) in diagram.tracks.iter().flat_map(|t| &t.steps).zip(overlaps) {
        assert!((actual - expected).abs() < 1e-6);
    }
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

#[test]
fn rank_jump_retains_both_inverted_track_pairs_at_the_sample() {
    let mut a = two_levels(3, [-1., 0.], [1., 0., 0., 1.]);
    // The three Cartesian p functions constitute an orthonormal AO basis.
    let basis = a.basis.as_mut().unwrap();
    basis.shells.truncate(1);
    basis.shells[0].l = 1;
    let s = &mut a.channels[0];
    s.energies_hartree.push(0.5);
    s.occupations.push(0.);
    s.coefficients = vec![1., 0., 0., 0., 1., 0., 0., 0., 1.];
    let mut b = a.clone();
    b.path_index = 9;
    b.channels[0].energies_hartree = vec![-0.02, 0., 0.04];
    b.channels[0].coefficients = vec![0., 1., 0., 0., 0., 1., 1., 0., 0.];
    let mut d = WalshDiagram::new(vec![a, b]);
    d.follow(|_| Some(vec![[0.; 3]]), || false).unwrap();
    assert_eq!(d.crossings.len(), 2);
    let wire = serde_json::to_value(&d.crossings).unwrap();
    for (partner, gap) in [(1, 0.06), (2, 0.04)] {
        let event = wire
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["tracks"] == serde_json::json!([0, partner]))
            .unwrap();
        assert_eq!(event["sample"], 1);
        assert_eq!(event["frame_index"], 9);
        assert_eq!(event["kind"], "UnresolvedExchange");
        assert!((event["gap_hartree"].as_f64().unwrap() - gap).abs() < 1e-12);
    }
}

#[test]
fn rotating_near_degenerate_pair_keeps_its_basis_and_has_no_encounters() {
    let frames = [0_f32, 0.71, 1.48, -1.77]
        .into_iter()
        .enumerate()
        .map(|(i, angle)| {
            let (s, c) = angle.sin_cos();
            let mut f = two_levels(i, [-0.2, -0.2 + 9e-6], [c, s, -s, c]);
            f.channels[0].occupations.fill(2.);
            f
        })
        .collect();
    let mut d = WalshDiagram::new(frames);
    d.follow(|_| Some(vec![[0.; 3], [8., 0., 0.]]), || false)
        .unwrap();
    assert!(d.crossings.is_empty());
    for (id, track) in d.tracks.iter().enumerate() {
        for k in 0..d.frames.len() {
            assert_eq!(track.levels[k] as usize, id);
            let c = d.coefficients(track, k).unwrap();
            assert!((c[id] - 1.).abs() < 1e-6 && c[1 - id].abs() < 1e-6);
        }
    }
}

#[test]
fn retained_doublet_is_aligned_when_a_third_partner_splits_off() {
    let mut a = two_levels(0, [0., 0.], [1., 0., 0., 1.]);
    let shells = &mut a.basis.as_mut().unwrap().shells;
    shells.truncate(1);
    shells[0].l = 1;
    let s = &mut a.channels[0];
    s.energies_hartree.push(1e-6);
    s.occupations = vec![2.; 3];
    s.coefficients = vec![1., 0., 0., 0., 1., 0., 0., 0., 1.];
    let mut b = a.clone();
    b.path_index = 1;
    let t = std::f32::consts::FRAC_1_SQRT_2;
    b.channels[0].energies_hartree[2] = 0.1;
    b.channels[0].coefficients = vec![t, t, 0., -t, t, 0., 0., 0., 1.];
    let mut d = WalshDiagram::new(vec![a, b]);
    d.follow(|_| Some(vec![[0.; 3]]), || false).unwrap();
    let c = d.coefficients(&d.tracks[0], 1).unwrap();
    assert!((c[0] - 1.).abs() < 1e-5 && c[1].abs() < 1e-5);
}
