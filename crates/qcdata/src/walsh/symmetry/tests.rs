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
        product_projection_angstrom: None,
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
            steps: vec![],
            character: None,
            start_character: None,
            end_character: None,
        })
        .collect();
    diagram.label_scan(&path, &f.forming, || false).unwrap();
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
    let promoted = d.scan_verdict(Configuration::Photoexcited);
    assert!(matches!(promoted, Verdict::Allowed { .. }));
    assert_eq!(
        promoted.text(Configuration::Photoexcited),
        "Symmetry-allowed (qualitative promotion) · no reacting orbital changes occupation order"
    );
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
        matches!(v,Verdict::Allowed{smallest_gap_ev,distance_angstrom,all_occupied_stay_occupied:true} if (smallest_gap_ev-2.887).abs()<0.001&&(distance_angstrom-2.545).abs()<0.001),
        "{v:?}"
    );
    let photo = d.scan_verdict(Configuration::Photoexcited);
    assert!(
        matches!(
            photo,
            Verdict::Forbidden {
                occupied_track: 17,
                virtual_track: 18,
                occupations: [1, 0],
                ..
            }
        ),
        "{photo:?}"
    );
    // Isolate the independent inversion of the photohole and a doubly occupied track.
    let mut hole_only = d.clone();
    hole_only.symmetry.as_mut().unwrap().forming_weights[18] = 0.;
    let hole = hole_only.scan_verdict(Configuration::Photoexcited);
    assert!(
        matches!(
            hole,
            Verdict::Forbidden {
                occupied_track: 15,
                virtual_track: 16,
                occupations: [2, 1],
                ..
            }
        ),
        "{hole:?}"
    );
    let saved = d.symmetry.clone();
    let polls = std::cell::Cell::new(0);
    assert!(
        d.label_scan(&p, &[[0, 5], [3, 4]], || {
            polls.set(polls.get() + 1);
            polls.get() > 100
        })
        .is_err()
    );
    assert_eq!(d.symmetry, saved);
    // Preserve resolved spectator labels while mixing every reacting track.
    let sym = d.symmetry.as_mut().unwrap();
    for (labels, weight) in sym
        .expectations
        .chunks_exact_mut(sym.samples * sym.mirrors.len())
        .zip(&sym.forming_weights)
    {
        if *weight >= 0.10 {
            labels.fill(0.);
        }
    }
    assert!(
        matches!(d.scan_verdict(Configuration::Thermal), Verdict::Unknown{reason} if reason.contains("resolved mirror label"))
    );
    // One asymmetric intermediate is enough to remove the endpoint plane.
    let i = 3 * p.trajectory.numbers.len() * 5;
    p.trajectory.positions_angstrom[i] += 0.01;
    d.label_scan(&p, &[[0, 5], [3, 4]], || false).unwrap();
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

#[test]
fn spectators_can_move_a_thermal_exchange_above_the_homo_lumo_gap() {
    let frames = [3.6, 3.0, 2.0, 1.5]
        .into_iter()
        .enumerate()
        .map(|(path_index, coordinate)| OrbitalFrame {
            path_index,
            coordinate,
            basis: None,
            channels: vec![Spectrum {
                energies_hartree: vec![-0.4, -0.2, -0.1, 0.],
                occupations: vec![2., 0., 0., 0.],
                shared_beta: vec![],
                coefficients: vec![],
            }],
        })
        .collect();
    let mut diagram = WalshDiagram::new(frames);
    // Between 3 and 2 Å the spectator at rank 0 holds the HOMO, and the
    // spectator at rank 2 sits between the two reacting tracks on both sides.
    let levels = [
        [0, 1, 3, 3], // reacting, initially occupied
        [1, 0, 0, 1], // spectator
        [2, 2, 2, 2], // spectator
        [3, 3, 1, 0], // reacting, initially empty
    ];
    diagram.tracks = levels
        .into_iter()
        .map(|levels| CharacterTrack {
            channel: 0,
            levels: levels.to_vec(),
            steps: vec![],
            character: None,
            start_character: None,
            end_character: None,
        })
        .collect();
    diagram.symmetry = Some(ScanSymmetry {
        mirrors: vec![Mirror {
            normal: [1., 0., 0.],
            permutation: vec![0],
        }],
        expectations: [[1.; 4], [1.; 4], [1.; 4], [-1.; 4]].concat(),
        forming_weights: vec![1., 0., 0., 1.],
        samples: 4,
        unavailable: None,
    });
    assert_eq!(
        diagram.scan_verdict(Configuration::Thermal),
        Verdict::Forbidden {
            occupied_track: 0,
            virtual_track: 3,
            occupations: [2, 0],
            distance_angstrom: 2.5,
            occupied_label: "S".into(),
            virtual_label: "A".into(),
            product_character: None,
        }
    );

    // The same intermediate exchange can recross before the product.
    for t in &mut diagram.tracks {
        t.levels[3] = t.levels[0];
    }
    assert!(matches!(
        diagram.scan_verdict(Configuration::Thermal),
        Verdict::Allowed { .. }
    ));
}

#[test]
fn a_spectator_crossing_does_not_forbid_the_thermal_configuration() {
    let (path, mut diagram) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    let weights = &diagram.symmetry.as_ref().unwrap().forming_weights;
    assert!(weights[11] > 0.8 && weights[12] > 0.8);
    assert!(weights[7] < 0.1 && weights[14] < 0.1);
    // Keep the measured spectra, mirrors and crossing. Move the proposed forming
    // pairs onto the H sites: the same frontier π tracks are now spectators.
    diagram
        .label_scan(&path, &[[4, 5], [6, 7], [8, 9], [10, 11]], || false)
        .unwrap();
    let weights = &diagram.symmetry.as_ref().unwrap().forming_weights;
    assert!(weights[11] < 0.1 && weights[12] < 0.1);
    assert!(matches!(
        diagram.scan_verdict(Configuration::Thermal),
        Verdict::Allowed {
            all_occupied_stay_occupied: false,
            ..
        }
    ));
    // Older full and light caches retain their labels. Their missing weights
    // cannot support a selection rule before the path orbitals are recomputed.
    diagram.symmetry.as_mut().unwrap().forming_weights.clear();
    assert!(
        matches!(diagram.scan_verdict(Configuration::Thermal), Verdict::Unknown { reason } if reason.contains("Recompute"))
    );
}

#[test]
fn forming_population_rotates_with_the_bond_and_counts_a_shared_atom_once() {
    let xyz = [[0., 0., 0.], [1., 1., 0.], [-1., -1., 0.]];
    let basis = BasisSet {
        shells: [(0, 1), (1, 0), (2, 0)]
            .map(|(atom, l)| Shell {
                atom,
                l,
                pure: false,
                exponents_per_bohr2: vec![1.],
                coefficients: vec![1.],
            })
            .to_vec(),
    };
    let approach = ao::Approach::new(&basis, &xyz, &[[0, 1], [0, 2]]).unwrap();
    // Identity metric isolates angular projection and an isotropic s-only center.
    for (c, expected) in [
        ([1., 1., 0., 0., 0.], 1.),
        ([1., -1., 0., 0., 0.], 0.),
        ([0., 0., 0., 1., 0.], 1.),
    ] {
        let sc = c.map(f64::from);
        let norm = sc.iter().map(|x| x * x).sum();
        assert!((approach.population(&c, &sc, norm) - expected).abs() < 1e-6);
    }
}

#[test]
fn a_relaxed_path_keeps_the_scan_labels_and_fades_where_its_geometry_breaks_them() {
    let (path, d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    let mirrors = d.path_mirrors(&path, &[[0, 1], [2, 3]], 0.05);
    assert!(mirrors.len() >= 2, "{mirrors:?}");
    let labels = d
        .label_path(&path, &mirrors, &[[0, 1], [2, 3]], || false)
        .unwrap();
    let scan = d.symmetry.as_ref().unwrap();
    for (m, mirror) in mirrors.iter().enumerate() {
        let s = scan
            .mirrors
            .iter()
            .position(|other| other.permutation == mirror.permutation)
            .unwrap();
        for k in 0..30 {
            for track in [11, 12] {
                let exact = scan.parities(track, k).unwrap().nth(s).unwrap().symbol();
                assert_eq!(labels.symbol(track, k, m), Some(exact), "{track} {k}");
            }
        }
    }
    // In the middle of the path the frontier orbitals mix across symmetries, as on
    // a path that leaves the mirror.
    let mut mixed = d.clone();
    mix_frontier(&mut mixed, 10..20);
    let broken = mixed
        .label_path(&path, &mirrors, &[[0, 1], [2, 3]], || false)
        .unwrap();
    let faded = |k: usize| {
        (0..mirrors.len()).any(|m| {
            [11, 12]
                .iter()
                .any(|&t| broken.symbol(t, k, m) == Some('?'))
        })
    };
    assert!((10..20).all(faded), "the mixed frames lose their labels");
    assert!(
        !(0..10).chain(20..30).any(faded),
        "the symmetric frames keep theirs"
    );
    // A forming carbon moved off the planes, with the orbitals unchanged, loses its
    // parity there: the reflected AOs no longer land on its partner's.
    let mut moved_path = path.clone();
    let width = 3 * moved_path.trajectory.numbers.len();
    for k in 10..20 {
        moved_path.trajectory.positions_angstrom[k * width] += 0.5;
        moved_path.trajectory.positions_angstrom[k * width + 1] += 0.4;
    }
    let drifted = d
        .label_path(&moved_path, &mirrors, &[[0, 1], [2, 3]], || false)
        .unwrap();
    let lost = |k: usize| {
        (0..mirrors.len()).any(|m| {
            [11, 12]
                .iter()
                .any(|&t| drifted.symbol(t, k, m) == Some('?'))
        })
    };
    assert!((10..20).any(lost), "the moved frames lose their labels");
    assert!(!(0..10).any(lost));
    // The fit follows the geometry: a moved atom tilts the refitted plane, which
    // stays a unit normal.
    let mut moved = path.orbital_frame(15).unwrap().positions_angstrom;
    moved[0][0] += 0.5;
    let refit = mirrors[0].refit(&moved);
    assert!((glam::DVec3::from(refit.normal).length() - 1.).abs() < 1e-12);
    assert_ne!(
        refit.normal,
        mirrors[0]
            .refit(&path.orbital_frame(15).unwrap().positions_angstrom)
            .normal
    );
    // A plane that fixes every forming atom is not a reacting mirror.
    assert!(
        mirrors
            .iter()
            .all(|m| [0, 1, 2, 3].iter().any(|&a| m.permutation[a] != a))
    );
}

/// HOMO := (HOMO + LUMO)/√2 in `frames`: an orbital of no single symmetry.
fn mix_frontier(d: &mut WalshDiagram, frames: std::ops::Range<usize>) {
    for k in frames {
        let s = &mut d.frames[k].channels[0];
        let n = s.energies_hartree.len();
        let homo = s.occupations.iter().filter(|&&q| q > 1.).count() - 1;
        let (head, tail) = s.coefficients.split_at_mut((homo + 1) * n);
        for (a, b) in head[homo * n..].iter_mut().zip(&tail[..n]) {
            *a = (*a + *b) * std::f32::consts::FRAC_1_SQRT_2;
        }
    }
}

const BOHR: f64 = 0.529_177_210_903;

fn s_shell(atom: u32, exponent: f64) -> crate::Shell {
    crate::Shell {
        atom,
        l: 0,
        pure: false,
        exponents_per_bohr2: vec![exponent],
        coefficients: vec![1.],
    }
}

#[test]
fn an_atom_the_mirror_fixes_loses_parity_off_the_plane() {
    // An s Gaussian (1 bohr⁻²) 0.5 bohr off a plane through the centroid: its
    // reflection sits 1 bohr away, overlap e^(−1/2) = 0.607, although σ fixes the atom.
    let x = 0.5 * BOHR;
    let xyz = [[x, 0., 0.], [-x / 2., 1., 0.], [-x / 2., -1., 0.]];
    let basis = BasisSet {
        shells: vec![s_shell(0, 1.)],
    };
    let plane = Mirror {
        normal: [1., 0., 0.],
        permutation: vec![0, 1, 2],
    };
    let orbital: &[f32] = &[1.];
    let r = path::Reflection::new(&basis, &xyz, &plane, &[orbital], &|| false).unwrap();
    assert!((r.value(&[orbital], 0, 0) - (-0.5_f64).exp()).abs() < 1e-4);
    // On the plane it keeps its parity.
    let on = [[0., 0., 0.], [0., 1., 0.], [0., -1., 0.]];
    let r = path::Reflection::new(&basis, &on, &plane, &[orbital], &|| false).unwrap();
    assert!((r.value(&[orbital], 0, 0) - 1.).abs() < 1e-6);
}

#[test]
fn the_refitted_plane_follows_every_exchanged_pair_together() {
    // Pairs separated by (∓0.3, 1, 0): the plane is ⊥ y, whatever the old normal x.
    let xyz = [[0., 0., 0.], [0.3, 1., 0.], [0., 0., 1.], [-0.3, 1., 1.]];
    let mirror = Mirror {
        normal: [1., 0., 0.],
        permutation: vec![1, 0, 3, 2],
    };
    let n = mirror.refit(&xyz).normal;
    assert!(n[1].abs() > 0.99, "{n:?}");
}

#[test]
fn a_reacting_mirror_maps_the_forming_bonds_onto_themselves() {
    let forming = [[0, 1], [2, 3]];
    let mirror = |permutation: Vec<usize>| Mirror {
        normal: [1., 0., 0.],
        permutation,
    };
    assert!(mirror(vec![2, 3, 0, 1]).exchanges_forming_bonds(&forming));
    assert!(mirror(vec![1, 0, 3, 2]).exchanges_forming_bonds(&forming));
    // Swapping only 0 and 2 sends bond 0–1 to 2–1: not a forming bond.
    assert!(!mirror(vec![2, 1, 0, 3]).exchanges_forming_bonds(&forming));
    // Fixing every forming atom cannot tell their orbitals apart.
    assert!(!mirror(vec![0, 1, 2, 3]).exchanges_forming_bonds(&forming));
}

#[test]
fn a_mixed_degenerate_pair_is_labelled_after_diagonalizing_the_mirror() {
    // Two s Gaussians exchanged by the plane, far apart: S = χ1 + χ2, A = χ1 − χ2.
    // A solver may return the degenerate pair as (S ± A)/√2, that is χ1 and χ2.
    let xyz = [[-3., 0., 0.], [3., 0., 0.]];
    let basis = BasisSet {
        shells: vec![s_shell(0, 1.), s_shell(1, 1.)],
    };
    let plane = Mirror {
        normal: [1., 0., 0.],
        permutation: vec![1, 0],
    };
    let (one, two): (&[f32], &[f32]) = (&[1., 0.], &[0., 1.]);
    let orbitals = [one, two];
    let r = path::Reflection::new(&basis, &xyz, &plane, &orbitals, &|| false).unwrap();
    assert!(
        r.value(&orbitals, 0, 0).abs() < 1e-6,
        "mixed: no parity alone"
    );
    let matrix: Vec<Vec<f64>> = (0..2)
        .map(|a| (0..2).map(|b| r.value(&orbitals, a, b)).collect())
        .collect();
    let values: Vec<Vec<f64>> = path::block_values(&[matrix], &[vec![Some(0.9)], vec![None]])
        .unwrap()
        .into_iter()
        .map(|(labels, _)| labels)
        .collect();
    assert!(
        (values[0][0] - 1.).abs() < 1e-6,
        "keeps the sign it had: {values:?}"
    );
    assert!((values[1][0] + 1.).abs() < 1e-6, "{values:?}");
}

#[test]
fn an_equal_mixture_of_sa_and_as_keeps_one_label_per_state() {
    // Four s Gaussians at (±3, ±2): SA is symmetric in x and antisymmetric in y, AS
    // the reverse. A degenerate pair returned as (SA ± AS)/√2 must come back as SA
    // and AS, never as SS and AA, which no state of the pair carries.
    let xyz = [[3., 2., 0.], [-3., 2., 0.], [3., -2., 0.], [-3., -2., 0.]];
    let basis = BasisSet {
        shells: (0..4).map(|a| s_shell(a, 1.)).collect(),
    };
    let planes = [
        Mirror {
            normal: [1., 0., 0.],
            permutation: vec![1, 0, 3, 2],
        },
        Mirror {
            normal: [0., 1., 0.],
            permutation: vec![2, 3, 0, 1],
        },
    ];
    let sa = [1_f32, 1., -1., -1.];
    let r#as = [1_f32, -1., 1., -1.];
    let mixed = |sign: f32| -> Vec<f32> {
        sa.iter()
            .zip(&r#as)
            .map(|(a, b)| (a + sign * b) / 2.)
            .collect()
    };
    let (plus, minus) = (mixed(1.), mixed(-1.));
    let orbitals: [&[f32]; 2] = [&plus, &minus];
    let matrices: Vec<Vec<Vec<f64>>> = planes
        .iter()
        .map(|plane| {
            let r = path::Reflection::new(&basis, &xyz, plane, &orbitals, &|| false).unwrap();
            (0..2)
                .map(|a| (0..2).map(|b| r.value(&orbitals, a, b)).collect())
                .collect()
        })
        .collect();
    let values: Vec<Vec<f64>> = path::block_values(&matrices, &[vec![None; 2], vec![None; 2]])
        .unwrap()
        .into_iter()
        .map(|(labels, _)| labels)
        .collect();
    for state in &values {
        assert!((state[0] * state[1] + 1.).abs() < 1e-6, "{values:?}");
    }
}

/// A scan fixture's frames and orbitals read as a relaxed path: path labels and the
/// path verdict, the saddle in the middle.
fn path_verdicts(bytes: &[u8], forming: &[[usize; 2]]) -> [Verdict; 2] {
    let (path, mut d) = replay(bytes);
    d.symmetry = None;
    let mirrors = d.path_mirrors(&path, forming, 0.25);
    let labels = d.label_path(&path, &mirrors, forming, || false).unwrap();
    let all: Vec<usize> = (0..mirrors.len()).collect();
    let saddle = d.frames.len() / 2;
    [Configuration::Thermal, Configuration::Photoexcited]
        .map(|config| d.path_verdict(&labels, &all, saddle, config).verdict)
}

#[test]
fn a_relaxed_path_reads_the_woodward_hoffmann_rules() {
    let [thermal, light] = path_verdicts(
        include_bytes!("../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"),
        &[[0, 1], [2, 3]],
    );
    assert!(
        matches!(thermal, Verdict::Forbidden { .. }),
        "[2+2] thermal: {thermal:?}"
    );
    assert!(
        matches!(light, Verdict::Allowed { .. }),
        "[2+2] light: {light:?}"
    );
    let [thermal, light] = path_verdicts(
        include_bytes!("../../../tests/fixtures/wh-butadiene-ethylene.json.zlib"),
        &[[0, 5], [3, 4]],
    );
    assert!(
        matches!(thermal, Verdict::Allowed { .. }),
        "[4+2] thermal: {thermal:?}"
    );
    assert!(
        matches!(light, Verdict::Forbidden { .. }),
        "[4+2] light: {light:?}"
    );
}

#[test]
fn the_real_diels_alder_irc_is_allowed() {
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(include_bytes!(
        "../../../tests/fixtures/wh-diels-alder-irc.json.zlib"
    ))
    .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let d: WalshDiagram = serde_json::from_value(v["diagram"].clone()).unwrap();
    let path: IrcPath = serde_json::from_value(v["path"].clone()).unwrap();
    // The fixture is CLI output, whose trace starts and ends on the relaxed minima;
    // the app keeps those out of the trace. Read the path as the app stores it.
    let last = path.steps() - 1;
    let frames = d.frames.into_iter();
    let mut d = WalshDiagram::new(
        frames
            .filter(|f| f.path_index != 0 && f.path_index != last)
            .collect(),
    );
    d.follow(|k| Some(path.frame(k)?.positions_angstrom), || false)
        .unwrap();
    let forming = [[0, 5], [3, 4]];
    let mirrors = d.path_mirrors(&path, &forming, 0.25);
    let labels = d.label_path(&path, &mirrors, &forming, || false).unwrap();
    let saddle = d
        .frames
        .iter()
        .position(|f| f.path_index == path.ts_index)
        .unwrap();
    let all: Vec<usize> = (0..mirrors.len()).collect();
    let PathVerdict {
        verdict: thermal,
        range,
        ..
    } = d.path_verdict(&labels, &all, saddle, Configuration::Thermal);
    assert!(matches!(thermal, Verdict::Allowed { .. }), "{thermal:?}");
    assert!(
        range.contains(&saddle) && range.end() > range.start(),
        "{range:?}"
    );
    let light = d
        .path_verdict(&labels, &all, saddle, Configuration::Photoexcited)
        .verdict;
    assert!(matches!(light, Verdict::Forbidden { .. }), "{light:?}");
}

#[test]
fn a_saddle_that_loses_its_mirror_gives_no_verdict() {
    let (path, mut d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    d.symmetry = None;
    let saddle = d.frames.len() / 2;
    mix_frontier(&mut d, saddle..saddle + 1);
    let forming = [[0, 1], [2, 3]];
    let mirrors = d.path_mirrors(&path, &forming, 0.25);
    let labels = d.label_path(&path, &mirrors, &forming, || false).unwrap();
    let all: Vec<usize> = (0..mirrors.len()).collect();
    let verdict = d
        .path_verdict(&labels, &all, saddle, Configuration::Thermal)
        .verdict;
    assert_eq!(
        verdict,
        Verdict::Unknown {
            reason: "Symmetry is lost at the saddle".into()
        }
    );
}

/// The [2+2] scan fixture read as a relaxed path, after `edit`, with its path verdict.
fn edited_path_verdict(edit: impl FnOnce(&mut WalshDiagram)) -> Verdict {
    edited_path_verdict_in(Configuration::Thermal, edit)
}

fn edited_path_verdict_in(config: Configuration, edit: impl FnOnce(&mut WalshDiagram)) -> Verdict {
    let (path, mut d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    d.symmetry = None;
    edit(&mut d);
    let forming = [[0, 1], [2, 3]];
    let mirrors = d.path_mirrors(&path, &forming, 0.25);
    let labels = d.label_path(&path, &mirrors, &forming, || false).unwrap();
    let all: Vec<usize> = (0..mirrors.len()).collect();
    d.path_verdict(&labels, &all, d.frames.len() / 2, config)
        .verdict
}

#[test]
fn a_verdict_needs_symmetry_on_both_sides_of_the_saddle() {
    let verdict = edited_path_verdict(|d| {
        let saddle = d.frames.len() / 2;
        mix_frontier(d, saddle - 1..saddle);
        mix_frontier(d, saddle + 1..saddle + 2);
    });
    assert_eq!(
        verdict,
        Verdict::Unknown {
            reason: "Symmetry holds only at the saddle".into()
        }
    );
}

#[test]
fn a_reacting_line_that_breaks_gives_no_verdict() {
    // The frontier pair exchanges across a step neither line carries over.
    let verdict = edited_path_verdict(|d| {
        let n = d.frames.len();
        for track in &mut d.tracks {
            track.steps = vec![1.; n];
        }
        for t in [11, 12] {
            let k = (1..n)
                .find(|&k| {
                    d.tracks[11].levels[k - 1] < d.tracks[12].levels[k - 1]
                        && d.tracks[11].levels[k] > d.tracks[12].levels[k]
                        || d.tracks[11].levels[k - 1] > d.tracks[12].levels[k - 1]
                            && d.tracks[11].levels[k] < d.tracks[12].levels[k]
                })
                .unwrap();
            d.tracks[t].steps[k] = 0.4;
        }
    });
    assert_eq!(
        verdict,
        Verdict::Unknown {
            reason: "The reacting orbitals exchange where their symmetry cannot be read".into()
        }
    );
}

#[test]
fn a_degenerate_block_takes_part_as_a_whole() {
    // At the saddle the frontier pair is made degenerate and mixed half and half: each
    // mixture still counts as reacting, as the pure pair did between them.
    let (path, d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    let forming = [[0, 1], [2, 3]];
    let mirrors = d.path_mirrors(&path, &forming, 0.25);
    let k = d.frames.len() / 2;
    let pure = d.label_path(&path, &mirrors, &forming, || false).unwrap();
    let [wa, wb] = [11, 12].map(|t| pure.forming(t, k).unwrap());
    let mut mixed = d.clone();
    let [a, b] = [11, 12].map(|t| mixed.tracks[t].levels[k] as usize);
    let s = &mut mixed.frames[k].channels[0];
    let n = s.energies_hartree.len();
    let mean = (s.energies_hartree[a] + s.energies_hartree[b]) / 2.;
    s.energies_hartree[a] = mean;
    s.energies_hartree[b] = mean;
    for i in 0..n {
        let (x, y) = (s.coefficients[a * n + i], s.coefficients[b * n + i]);
        s.coefficients[a * n + i] = (x + y) * std::f32::consts::FRAC_1_SQRT_2;
        s.coefficients[b * n + i] = (x - y) * std::f32::consts::FRAC_1_SQRT_2;
    }
    let labels = mixed
        .label_path(&path, &mirrors, &forming, || false)
        .unwrap();
    let mut measured = [11, 12].map(|t| labels.forming(t, k).unwrap());
    let mut expected = [wa, wb];
    measured.sort_by(f32::total_cmp);
    expected.sort_by(f32::total_cmp);
    for (m, e) in measured.iter().zip(expected) {
        assert!((m - e).abs() < 1e-3, "{measured:?} vs {expected:?}");
    }
}

/// The [2+2] path's frontier pair (tracks 11 and 12) and the first sample after
/// they exchange energy order.
fn frontier_exchange(d: &WalshDiagram) -> usize {
    let (a, b) = (&d.tracks[11], &d.tracks[12]);
    (1..d.frames.len())
        .find(|&k| (a.levels[k - 1] < b.levels[k - 1]) != (a.levels[k] < b.levels[k]))
        .unwrap()
}

/// Make the frontier pair degenerate at `k` and rotate its rows by `angle`.
fn rotate_frontier(d: &mut WalshDiagram, k: usize, angle: f32) {
    let [a, b] = [11, 12].map(|t| d.tracks[t].levels[k] as usize);
    let s = &mut d.frames[k].channels[0];
    let n = s.energies_hartree.len();
    let mean = (s.energies_hartree[a] + s.energies_hartree[b]) / 2.;
    s.energies_hartree[a] = mean;
    s.energies_hartree[b] = mean;
    let (sin, cos) = angle.to_radians().sin_cos();
    for i in 0..n {
        let (x, y) = (s.coefficients[a * n + i], s.coefficients[b * n + i]);
        s.coefficients[a * n + i] = cos * x + sin * y;
        s.coefficients[b * n + i] = -sin * x + cos * y;
    }
}

#[test]
fn the_stretch_ends_where_a_label_changes() {
    // A degenerate pair rotating from 44° to 46° keeps raw-row overlaps near 1, yet
    // its labels swap: the stretch must stop before the swap.
    let (path, mut d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    d.symmetry = None;
    let saddle = d.frames.len() / 2;
    rotate_frontier(&mut d, saddle + 1, 44.);
    rotate_frontier(&mut d, saddle + 2, 46.);
    let forming = [[0, 1], [2, 3]];
    let mirrors = d.path_mirrors(&path, &forming, 0.25);
    let labels = d.label_path(&path, &mirrors, &forming, || false).unwrap();
    let all: Vec<usize> = (0..mirrors.len()).collect();
    let range = d
        .path_verdict(&labels, &all, saddle, Configuration::Thermal)
        .range;
    assert!(*range.end() <= saddle + 1, "{range:?}");
}

#[test]
fn a_mixed_sample_cannot_hide_an_exchange() {
    let verdict = edited_path_verdict(|d| {
        let k = frontier_exchange(d);
        mix_frontier(d, k..k + 1);
    });
    assert!(matches!(verdict, Verdict::Unknown { .. }), "{verdict:?}");
}

#[test]
fn tied_ends_give_no_verdict_whatever_the_row_order() {
    // The frontier pair tied at the product end: which is filled there is a coin toss.
    for swap in [false, true] {
        let verdict = edited_path_verdict(|d| {
            let last = d.frames.len() - 1;
            let [a, b] = [11, 12].map(|t| d.tracks[t].levels[last] as usize);
            let s = &mut d.frames[last].channels[0];
            let mean = (s.energies_hartree[a] + s.energies_hartree[b]) / 2.;
            s.energies_hartree[a] = mean;
            s.energies_hartree[b] = mean;
            if swap {
                d.tracks[11].levels[last] = b as u32;
                d.tracks[12].levels[last] = a as u32;
            }
        });
        assert!(
            matches!(verdict, Verdict::Unknown { .. }),
            "swap {swap}: {verdict:?}"
        );
    }
}

#[test]
fn which_orbitals_react_does_not_depend_on_a_degenerate_rotation() {
    // Two same-label orbitals made degenerate at the saddle, one reacting and one not:
    // rotated half and half, the block still takes part as a whole.
    let (path, d) = replay(include_bytes!(
        "../../../tests/fixtures/wh-ethylene-ethylene.json.zlib"
    ));
    let forming = [[0, 1], [2, 3]];
    let mirrors = d.path_mirrors(&path, &forming, 0.25);
    let k = d.frames.len() / 2;
    let pure = d.label_path(&path, &mirrors, &forming, || false).unwrap();
    let symbol = |t: usize| pure.symbol(t, k, 0);
    let (a, b) = (0..d.tracks.len())
        .flat_map(|a| (0..d.tracks.len()).map(move |b| (a, b)))
        .find(|&(a, b)| {
            a != b
                && symbol(a) == symbol(b)
                && symbol(a) != Some('?')
                && pure.symbol(a, k, 1) == pure.symbol(b, k, 1)
                && pure.forming(a, k).unwrap() >= 0.1
                && pure.forming(b, k).unwrap() < 0.05
        })
        .expect("a reacting orbital and a spectator of the same symmetry");
    let degenerate = |angle: f32| {
        let mut e = d.clone();
        let [la, lb] = [a, b].map(|t| e.tracks[t].levels[k] as usize);
        let s = &mut e.frames[k].channels[0];
        let n = s.energies_hartree.len();
        let mean = (s.energies_hartree[la] + s.energies_hartree[lb]) / 2.;
        s.energies_hartree[la] = mean;
        s.energies_hartree[lb] = mean;
        let (sin, cos) = angle.to_radians().sin_cos();
        for i in 0..n {
            let (x, y) = (s.coefficients[la * n + i], s.coefficients[lb * n + i]);
            s.coefficients[la * n + i] = cos * x + sin * y;
            s.coefficients[lb * n + i] = -sin * x + cos * y;
        }
        let labels = e.label_path(&path, &mirrors, &forming, || false).unwrap();
        let mut reacting = e.reacting(&labels, k);
        reacting.retain(|t| [a, b].contains(t));
        reacting
    };
    assert_eq!(degenerate(0.), degenerate(45.));
}

#[test]
fn an_exchange_on_a_broken_unreadable_step_gives_no_verdict() {
    // The frontier pair swaps on a step neither line carries over, into a sample
    // whose labels cannot be read: nothing past the stretch may hide it.
    let verdict = edited_path_verdict(|d| {
        let k = frontier_exchange(d);
        for t in [11, 12] {
            d.tracks[t].steps = vec![1.; d.frames.len()];
            d.tracks[t].steps[k] = 0.4;
        }
        mix_frontier(d, k..k + 1);
    });
    assert!(matches!(verdict, Verdict::Unknown { .. }), "{verdict:?}");
}

#[test]
fn light_checks_ties_between_its_own_fillings() {
    // HOMO−1 (two electrons under light) and HOMO (one) tied at the reactant end:
    // which holds the single electron is a coin toss, whatever the row order.
    for swap in [false, true] {
        let verdict = edited_path_verdict_in(Configuration::Photoexcited, |d| {
            let last = 0;
            let homo = d.frames[last].channels[0]
                .occupations
                .iter()
                .filter(|&&q| q > 1.)
                .count()
                - 1;
            let [ta, tb] = [homo - 1, homo].map(|level| {
                d.tracks
                    .iter()
                    .position(|t| t.levels[last] as usize == level)
                    .unwrap()
            });
            let s = &mut d.frames[last].channels[0];
            let mean = (s.energies_hartree[homo - 1] + s.energies_hartree[homo]) / 2.;
            s.energies_hartree[homo - 1] = mean;
            s.energies_hartree[homo] = mean;
            if swap {
                d.tracks[ta].levels[last] = homo as u32;
                d.tracks[tb].levels[last] = (homo - 1) as u32;
            }
        });
        assert!(
            matches!(verdict, Verdict::Unknown { .. }),
            "swap {swap}: {verdict:?}"
        );
    }
}
