use super::*;
use crate::{
    BasisSet, IrcEndpoint, Shell, Trajectory,
    walsh::{CharacterTrack, OrbitalFrame, Spectrum},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    numbers: Vec<u8>,
    basis: BasisSet,
    forming: Vec<[usize; 2]>,
    start: Vec<[f64; 3]>,
    end: Vec<[f64; 3]>,
    frames: Vec<Sample>,
    tracks: Vec<Vec<u32>>,
}
#[derive(Deserialize)]
struct Sample {
    r: f64,
    energy: f64,
    e: Vec<f64>,
    q: Vec<f64>,
    c: Vec<Vec<f32>>,
}

fn replay(bytes: &[u8]) -> (IrcPath, WalshDiagram) {
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(bytes).unwrap();
    let f: Fixture = serde_json::from_slice(&raw).unwrap();
    let mut positions = Vec::new();
    let mut frames = Vec::new();
    let mut energies = Vec::new();
    let mut distances = Vec::new();
    let samples = f.frames.len();
    for (k, s) in f.frames.into_iter().enumerate() {
        let t = k as f64 / (samples - 1) as f64;
        let xyz = f
            .start
            .iter()
            .zip(&f.end)
            .map(|(a, b)| std::array::from_fn(|i| (1. - t) * a[i] + t * b[i]))
            .collect::<Vec<[f64; 3]>>();
        let distance = f
            .forming
            .iter()
            .map(|&[a, b]| glam::DVec3::from(xyz[a]).distance(xyz[b].into()))
            .sum::<f64>()
            / f.forming.len() as f64;
        assert!((s.r - distance).abs() < 1e-10);
        positions.extend(xyz.into_iter().flatten());
        distances.push(s.r);
        energies.push(s.energy);
        frames.push(OrbitalFrame {
            path_index: k,
            coordinate: s.r,
            basis: Some(f.basis.clone()),
            channels: vec![Spectrum {
                energies_hartree: s.e,
                occupations: s.q,
                coefficients: s.c.into_iter().flatten().collect(),
                shared_beta: vec![],
            }],
        });
    }
    let trajectory = Trajectory {
        masses_amu: f
            .numbers
            .iter()
            .map(|&z| if z == 6 { 12. } else { 1. })
            .collect(),
        numbers: f.numbers,
        isotopes: vec![],
        charge: 0,
        multiplicity: 1,
        positions_angstrom: positions,
        energies_hartree: energies,
        labels: vec![],
        minimizer_energies_hartree: vec![],
        cluster_sizes: vec![],
        rmsd_to_best_angstrom: vec![],
    };
    let ts_index = samples / 2;
    let path = IrcPath {
        arc_lengths_sqrt_amu_bohr: IrcPath::geometric_arc_lengths(&trajectory, ts_index).unwrap(),
        trajectory,
        forming_distances_angstrom: distances,
        neb_arc_lengths_sqrt_amu_bohr: vec![],
        orbitals: Default::default(),
        orbital_geometries: vec![],
        ts_index,
        reached: [IrcEndpoint::Reactant, IrcEndpoint::Product],
        completed: [true; 2],
        relaxed_ends: None,
    };
    let mut diagram = WalshDiagram::new(frames);
    diagram.tracks = f
        .tracks
        .into_iter()
        .map(|levels| CharacterTrack {
            channel: 0,
            levels,
            character: None,
            start_character: None,
            end_character: None,
        })
        .collect();
    diagram.label_scan(&path, || false).unwrap();
    (path, diagram)
}

#[test]
fn two_ethylenes_cross_while_the_promoted_configuration_is_preserved() {
    let (path, d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    let thermal = d.scan_verdict(Configuration::Thermal);
    assert!(
        matches!(thermal,Verdict::Forbidden{occupied_track:11,virtual_track:12,distance_angstrom,..} if (distance_angstrom-2.271).abs()<0.005),
        "{thermal:?}"
    );
    assert!(matches!(
        d.scan_verdict(Configuration::Photoexcited),
        Verdict::Allowed { .. }
    ));
    for k in 0..30 {
        for track in [11, 12] {
            assert_eq!(
                d.scan_occupation(Configuration::Photoexcited, track, k),
                Some(1.)
            );
        }
        assert_eq!(
            (0..24)
                .map(|t| d
                    .scan_occupation(Configuration::Photoexcited, t, k)
                    .unwrap())
                .sum::<f64>(),
            24.
        );
    }
    assert!(d.scan_occupation(Configuration::Thermal, 11, 19).unwrap() > 0.1);
    path.orbitals.publish(std::sync::Arc::new(d));
    for stored in [path.light(), path] {
        let loaded: IrcPath =
            serde_json::from_slice(&serde_json::to_vec(&stored).unwrap()).unwrap();
        loaded.validate().unwrap();
        assert_eq!(loaded.orbital_coordinates(), stored.orbital_coordinates());
        assert_eq!(
            loaded
                .orbitals
                .get()
                .unwrap()
                .scan_verdict(Configuration::Thermal)
                .text(Configuration::Thermal),
            thermal.text(Configuration::Thermal)
        );
    }
}

#[test]
fn diels_alder_keeps_the_occupied_space_and_reports_the_smallest_gap() {
    let (mut p, mut d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-butadiene-ethylene.json.zlib"
    ));
    assert_eq!(d.symmetry.as_ref().unwrap().mirrors.len(), 1);
    let v = d.scan_verdict(Configuration::Thermal);
    assert!(
        matches!(v,Verdict::Allowed{smallest_gap_ev,distance_angstrom} if (smallest_gap_ev-2.887).abs()<0.001&&(distance_angstrom-2.545).abs()<0.001),
        "{v:?}"
    );
    let saved = d.symmetry.clone();
    let polls = std::cell::Cell::new(0);
    assert!(
        d.label_scan(&p, || {
            polls.set(polls.get() + 1);
            polls.get() > 100
        })
        .is_err()
    );
    assert_eq!(d.symmetry, saved);
    d.symmetry.as_mut().unwrap().expectations.fill(0.);
    assert!(
        matches!(d.scan_verdict(Configuration::Thermal), Verdict::Unknown{reason} if reason.contains("resolved mirror label"))
    );
    // One asymmetric intermediate is enough to remove the endpoint plane.
    let i = 3 * p.trajectory.numbers.len() * 5;
    p.trajectory.positions_angstrom[i] += 0.01;
    d.label_scan(&p, || false).unwrap();
    assert!(
        matches!(d.scan_verdict(Configuration::Thermal),Verdict::Unknown{reason} if reason.contains("mirror"))
    );
    assert!(d.symmetry.unwrap().expectations.is_empty());
}

#[test]
fn oblique_mirror_exchanges_atoms_and_transforms_p_and_pure_d() {
    let n = 2f64.sqrt().recip();
    let xyz = [[1., 1., 0.], [-1., -1., 0.], [0., 0., 0.]];
    let m = Mirror::fit([n, n, 0.], &[1, 1, 6], &[], &xyz, 1e-9).unwrap();
    assert_eq!(m.permutation, [1, 0, 2]);
    assert!(Mirror::fit([n, n, 0.], &[1, 1, 6], &[1, 2, 0], &xyz, 1e-9).is_none());
    let b = BasisSet {
        shells: [(0, 0), (1, 0), (2, 1), (2, 2)]
            .map(|(atom, l)| Shell {
                atom,
                l,
                pure: l == 2,
                exponents_per_bohr2: vec![0.3],
                coefficients: vec![1.],
            })
            .to_vec(),
    };
    let s = overlap::matrix(&b, &xyz, &b, &xyz, &|| false).unwrap();
    let map = ao::shell_map(&b, &m).unwrap();
    let parity = |entries: &[(usize, f32)]| {
        let mut c = vec![0.; 10];
        for &(i, v) in entries {
            c[i] = v;
        }
        let sc: Vec<f64> = s
            .chunks(10)
            .map(|row| row.iter().zip(&c).map(|(s, &a)| s * f64::from(a)).sum())
            .collect();
        let norm = sc.iter().zip(&c).map(|(s, &a)| s * f64::from(a)).sum();
        Parity::from_expectation(ao::expectation(&c, &sc, norm, &map))
    };
    assert_eq!(parity(&[(0, 1.), (1, 1.)]), Parity::Symmetric);
    assert_eq!(parity(&[(0, 1.), (1, -1.)]), Parity::Antisymmetric);
    assert_eq!(parity(&[(2, 1.), (3, 1.)]), Parity::Antisymmetric);
    assert_eq!(parity(&[(5, 1.)]), Parity::Symmetric); // xy stays xy
    assert_eq!(parity(&[(9, 1.)]), Parity::Antisymmetric); // x²−y² changes sign
    assert!(matches!(parity(&[(2,1.)]),Parity::Mixed(x) if x.abs()<1e-6));
}
