//! GFN2-xTB single-point fixtures from the worker at the explicit geometries in the JSON.
use crate::{
    Spin,
    walsh::{IboKind, OrbitalFrame, WalshDiagram},
};
use serde::Deserialize;

#[derive(Clone, Deserialize)]
struct Molecule {
    symbols: Vec<String>,
    xyz: Vec<[f64; 3]>,
    frame: OrbitalFrame,
}
impl Molecule {
    fn fixture(name: &str) -> Self {
        let fixtures: std::collections::BTreeMap<String, Self> =
            serde_json::from_str(include_str!("../../../tests/fixtures/ibo-gfn2.json")).unwrap();
        fixtures[name].clone()
    }
    fn localize(&self) -> WalshDiagram {
        let mut d = WalshDiagram::new(vec![self.frame.clone()]);
        d.localize(
            |_| Some(self.xyz.clone()),
            &self.symbols.iter().map(String::as_str).collect::<Vec<_>>(),
            || false,
        )
        .unwrap();
        d
    }
    fn rotate_occupied(&mut self) {
        let s = &mut self.frame.channels[0];
        let n = s.occupations.len();
        let count = s.occupations.iter().filter(|&&q| q == 2.).count();
        let (sin, cos) = 0.71_f32.sin_cos();
        for i in 1..count {
            for k in 0..n {
                let (a, b) = (s.coefficients[k], s.coefficients[i * n + k]);
                s.coefficients[k] = a * cos + b * sin;
                s.coefficients[i * n + k] = a * sin - b * cos;
            }
        }
    }
}

#[test]
fn water_ethylene_and_benzene_valence_ibos() {
    for (name, n, expected) in [
        ("water", 4, [2, 2, 0, 0]),
        ("ethylene", 6, [0, 5, 1, 0]),
        ("benzene", 15, [0, 12, 0, 3]),
    ] {
        let mol = Molecule::fixture(name);
        let d = mol.localize();
        let mut types = [0; 4];
        let mut centers = vec![];
        for t in &d.ibos {
            assert!((t.charges.iter().sum::<f32>() - 2.).abs() < 2e-6);
            let c = &t.changes[0].character;
            match c.kind {
                IboKind::LonePair => {
                    types[0] += 1;
                    assert_eq!(c.name, "n O1");
                }
                IboKind::Sigma => types[1] += 1,
                IboKind::Pi => {
                    types[2] += 1;
                    assert_eq!(c.name, "π C1=C2");
                }
                IboKind::DelocalizedPi => {
                    types[3] += 1;
                    let (center, _) = t.charges[..6]
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .unwrap();
                    centers.push(center);
                    for (offset, expected) in [1., 4. / 9., 0., 1. / 9., 0., 4. / 9.]
                        .into_iter()
                        .enumerate()
                    {
                        let population = t.charges[(center + offset) % 6];
                        assert!((population - expected).abs() < 1e-4, "{:?}", t.charges);
                    }
                }
                _ => panic!("{name}: {c:?}, {:?}", t.charges),
            }
        }
        assert_eq!(
            types,
            expected,
            "{name}: {:?}",
            d.ibos
                .iter()
                .map(|t| (&t.changes[0], &t.charges))
                .collect::<Vec<_>>()
        );
        if name == "ethylene" {
            assert!(
                d.ibos
                    .iter()
                    .any(|t| t.changes[0].character.name == "σ C1–C2")
            );
        }
        if name == "benzene" {
            centers.sort_unstable();
            assert!(centers == [0, 2, 4] || centers == [1, 3, 5]);
        }
        assert_eq!(d.ibos.len(), n);
        assert!(
            (d.ibos
                .iter()
                .flat_map(|t| &t.charges)
                .map(|&q| f64::from(q))
                .sum::<f64>()
                - 2. * n as f64)
                .abs()
                < 1e-5
        );
    }
}

#[test]
fn occupied_rotations_and_phases_preserve_order_and_oriented_rows() {
    for name in ["water", "ethylene", "benzene"] {
        let mut mol = Molecule::fixture(name);
        let a = mol.localize();
        mol.rotate_occupied();
        let b = mol.localize();
        for (x, y) in a.ibos.iter().zip(b.ibos) {
            assert_eq!(x.changes, y.changes, "{name}");
            for (u, v) in x.coefficients.iter().zip(y.coefficients) {
                assert!(
                    (u - v).abs() < 3e-4,
                    "{name} {}: {u} vs {v}",
                    x.changes[0].character.name
                );
            }
        }
    }
}

#[test]
fn shared_and_separate_open_shells_localize_each_occupied_spin_space() {
    for shared in [true, false] {
        let mut mol = Molecule::fixture("water");
        let s = &mut mol.frame.channels[0];
        s.occupations.iter_mut().for_each(|q| *q *= 0.5);
        let mut beta = s.occupations.clone();
        beta[3] = 0.;
        if shared {
            s.shared_beta = beta;
        } else {
            let mut b = s.clone();
            b.occupations = beta;
            mol.frame.channels.push(b);
        }
        let d = mol.localize();
        assert_eq!(
            d.ibos
                .iter()
                .filter(|t| t.spin == Some(Spin::Alpha))
                .count(),
            4
        );
        assert_eq!(
            d.ibos.iter().filter(|t| t.spin == Some(Spin::Beta)).count(),
            3
        );
        assert!(
            d.ibos
                .iter()
                .all(|t| (t.charges.iter().sum::<f32>() - 1.).abs() < 1e-6)
        );
    }
}

#[test]
fn light_rows_retain_populations_and_labels_and_fractional_occupations_are_explicit() {
    let mol = Molecule::fixture("water");
    let mut d = mol.localize();
    let light: WalshDiagram =
        serde_json::from_value(serde_json::to_value(d.light()).unwrap()).unwrap();
    for (a, b) in d.ibos.iter().zip(light.ibos) {
        assert!(b.coefficients.is_empty());
        assert_eq!(a.charges, b.charges);
        assert_eq!(a.changes, b.changes);
    }
    d.frames[0].path_index = 47;
    d.frames[0].channels[0].occupations[0] = 1.5;
    let err = d
        .localize(|_| Some(mol.xyz.clone()), &["O", "H", "H"], || false)
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "IBOs unavailable: fractional occupations at frame 47"
    );
    assert_eq!(d.ibos.len(), 4); // Failed retries do not publish a partial result.
}

#[test]
fn a_rigid_rotation_preserves_populations_including_the_aromatic_pi_system() {
    let mut mol = Molecule::fixture("benzene");
    let reference = mol.localize();
    let rotate = |v: [f64; 3]| [v[2], v[0], v[1]];
    mol.xyz.iter_mut().for_each(|p| *p = rotate(*p));
    let shells = &mol.frame.basis.as_ref().unwrap().shells;
    let spectrum = &mut mol.frame.channels[0];
    for row in spectrum
        .coefficients
        .chunks_exact_mut(spectrum.occupations.len())
    {
        let mut start = 0;
        for shell in shells {
            if shell.l == 1 {
                row[start..start + 3].rotate_right(1);
            }
            start += shell.n_functions();
        }
    }
    let rotated = mol.localize();
    for (a, b) in reference.ibos.iter().zip(&rotated.ibos) {
        assert_eq!(a.changes, b.changes);
        assert!(
            a.charges
                .iter()
                .zip(&b.charges)
                .all(|(x, y)| (x - y).abs() < 1e-5)
        );
    }
}

#[test]
fn a_changed_canonical_gauge_preserves_phase_across_frames_and_light_saves() {
    let mut mol = Molecule::fixture("water");
    let mut d = WalshDiagram::new(vec![mol.frame.clone()]);
    mol.rotate_occupied();
    mol.frame.path_index = 17;
    mol.frame.coordinate = 0.8;
    d.frames.push(mol.frame);
    d.localize(|_| Some(mol.xyz.clone()), &["O", "H", "H"], || false)
        .unwrap();
    let light = d.light();
    for rank in 0..d.ibos.len() {
        assert!(d.ibos[rank].transferred_charge < 1e-5);
        let a = d.ibo_point(rank, 0).unwrap();
        let b = d.ibo_point(rank, 1).unwrap();
        assert_eq!(b.path_index, 17);
        assert!(
            a.coefficients
                .unwrap()
                .iter()
                .zip(b.coefficients.unwrap())
                .all(|(u, v)| (u - v).abs() < 1e-4)
        );
        let saved = light.ibo_point(rank, 1).unwrap();
        assert!(saved.coefficients.is_none());
        assert_eq!(saved.charges, b.charges);
        assert_eq!(saved.character, b.character);
    }
}

mod reactions;

#[test]
fn oriented_d_pi_weight_distinguishes_pi_from_sigma_and_delta() {
    let shell = crate::Shell {
        atom: 0,
        l: 2,
        pure: true,
        exponents_per_bohr2: vec![1.],
        coefficients: vec![1.],
    };
    let basis = crate::BasisSet {
        shells: vec![shell],
    };
    for (direction, expected) in [
        ([0., 0., 1.], [false, true, false, true, false]),
        ([1., 0., 0.], [true, false, false, true, false]),
    ] {
        for (i, is_pi) in expected.into_iter().enumerate() {
            let mut row = [0.; 5];
            row[i] = 1.;
            assert_eq!(
                crate::walsh::character::pi_dominant(&basis, &[[0.; 3], direction], &row, 0, 1),
                is_pi
            );
        }
    }
}

/// Far-separated unit-overlap s orbitals allow a seeded occupied-space test
/// without binding the endpoint diagnostic to a particular chemical reaction.
fn toy_frame(seed: u64, index: usize) -> OrbitalFrame {
    let mut state = seed;
    let n = 8;
    let mut rows = vec![0_f32; n * n];
    for j in 0..n {
        rows[j * n + j] = 1.;
    }
    for _ in 0..2 {
        for j in 1..n {
            for i in 0..j {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let angle = (state >> 32) as f64 / u32::MAX as f64 * std::f64::consts::TAU;
                let (s, c) = angle.sin_cos();
                for a in 0..n {
                    let (u, v) = (f64::from(rows[i * n + a]), f64::from(rows[j * n + a]));
                    rows[i * n + a] = (c * u + s * v) as f32;
                    rows[j * n + a] = (c * v - s * u) as f32;
                }
            }
        }
    }
    OrbitalFrame {
        path_index: index,
        coordinate: index as f64,
        basis: Some(crate::BasisSet {
            shells: (0..n)
                .map(|a| crate::Shell {
                    atom: a as u32,
                    l: 0,
                    pure: false,
                    exponents_per_bohr2: vec![1.],
                    coefficients: vec![1.],
                })
                .collect(),
        }),
        channels: vec![crate::walsh::Spectrum {
            energies_hartree: (0..n).map(|j| j as f64).collect(),
            occupations: vec![2., 2., 2., 2., 0., 0., 0., 0.],
            shared_beta: vec![],
            coefficients: rows,
        }],
    }
}
#[test]
fn a_better_fresh_endpoint_warns_and_keeps_the_continued_tracks() {
    let mut d = WalshDiagram::new(vec![toy_frame(141, 0), toy_frame(241, 17)]);
    d.localize(
        |_| Some((0..8).map(|i| [15. * i as f64, 0., 0.]).collect()),
        &["H"; 8],
        || false,
    )
    .unwrap();
    let warning = d.ibo_warning.as_deref().unwrap();
    assert!(
        warning.contains("frame 17") && warning.contains("path direction"),
        "{warning}"
    );
    assert_eq!(d.ibos.len(), 4);
    super::validate(&d, 8).unwrap();
    let light = d.light();
    assert_eq!(light.ibo_warning, d.ibo_warning);
    assert_eq!(light.ibo_status(), crate::walsh::IboStatus::Complete);
}

#[test]
fn empty_occupied_space_is_a_completed_calculation_in_full_and_light_saves() {
    use crate::walsh::IboStatus;
    let mol = Molecule::fixture("water");
    let mut d = WalshDiagram::new(vec![mol.frame]);
    assert_eq!(d.ibo_status(), IboStatus::NotRun);
    d.ibo_warning = Some("IBOs unavailable".into());
    assert_eq!(d.ibo_status(), IboStatus::Unavailable);
    d.frames[0].channels[0].occupations.fill(0.);
    d.localize(|_| Some(mol.xyz.clone()), &["O", "H", "H"], || false)
        .unwrap();
    for saved in [d.light(), d] {
        let restored: WalshDiagram =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(restored.ibos.is_empty());
        assert_eq!(restored.ibo_status(), IboStatus::Complete);
        assert!(restored.curly_arrow(0).is_none());
        super::validate(&restored, 3).unwrap();
    }
}

#[test]
fn an_axial_lone_pair_next_to_a_sigma_bond_does_not_get_a_pi_label() {
    use super::{dense::Matrix, localize::IaoBasis};
    use crate::walsh::overlap;

    // Use the ethylene geometry and basis, with two synthetic occupied
    // orbitals. The first two carbons lie on the x axis; each has s, px, py, pz.
    let mut mol = Molecule::fixture("ethylene");
    let basis = mol.frame.basis.as_ref().unwrap();
    let n = mol.frame.channels[0].occupations.len();
    let s = overlap::matrix(basis, &mol.xyz, basis, &mol.xyz, &|| false).unwrap();
    let iao = IaoBasis::new(&s, n).unwrap();
    for (tail, expected) in [(0.04_f64, "n C2"), (0.12, "σ C1–C2")] {
        // A σ bond spans the two s orbitals. The second orbital is axial on
        // C2 and has a transverse tail on C1. At 12% both qualify for the
        // same two-center group, but C2 still has zero local π weight.
        let occupied = Matrix::from_fn(n, 2, |ao, orbital| match (ao, orbital) {
            (0 | 4, 0) => std::f64::consts::FRAC_1_SQRT_2,
            (5, 1) => (1. - tail).sqrt(),
            (2, 1) => tail.sqrt(),
            _ => 0.,
        });
        let rows = iao.inverse_root.mul(&occupied);
        let channel = &mut mol.frame.channels[0];
        channel.occupations.fill(0.);
        channel.occupations[..2].fill(2.);
        for (dest, &value) in channel.coefficients[..2 * n].iter_mut().zip(rows.values()) {
            *dest = value as f32;
        }
        let d = mol.localize();
        let mut tracks: Vec<_> = d.ibos.iter().collect();
        tracks.sort_by(|a, b| a.charges[1].total_cmp(&b.charges[1]));
        assert_eq!(tracks[0].changes[0].character.name, "σ C1–C2");
        assert_eq!(tracks[1].changes[0].character.name, expected);
    }
}

impl Molecule {
    fn localize_geometry(&self) -> super::Localized {
        let symbols: Vec<_> = self.symbols.iter().map(String::as_str).collect();
        // The fixtures' SCF ran at the default accuracy with axtb conventions.
        super::localize_geometry(self.frame.clone(), &self.xyz, &symbols, 25.).unwrap()
    }
}

#[test]
fn each_occupied_mo_is_a_unit_mix_of_the_geometry_ibos() {
    for (name, occupied) in [("water", 4), ("ethylene", 6), ("benzene", 15)] {
        let l = Molecule::fixture(name).localize_geometry();
        assert_eq!(l.orbitals.len(), occupied);
        let mos: Vec<_> = l.makeup.iter().map(|m| m.mo).collect();
        assert_eq!(mos, (0..occupied).collect::<Vec<_>>(), "{name}");
        for m in &l.makeup {
            assert!(
                (m.weights.iter().sum::<f64>() - 1.).abs() < 1e-4,
                "{name} {}",
                m.mo
            );
        }
    }
    // Water: two lone pairs on O, then the two O–H σ bonds.
    let water = Molecule::fixture("water").localize_geometry();
    let kinds: Vec<_> = water.orbitals.iter().map(|o| o.character.kind).collect();
    assert_eq!(
        kinds,
        [
            IboKind::LonePair,
            IboKind::LonePair,
            IboKind::Sigma,
            IboKind::Sigma
        ]
    );
    // Ethylene's HOMO is the C=C π bond; benzene's two HOMOs (e1g) are the π set.
    let pi = |l: &super::Localized, mo: usize, kind| {
        let m = &l.makeup[mo];
        (l.orbitals.iter().zip(&m.weights))
            .filter(|(o, _)| o.character.kind == kind)
            .map(|(_, w)| w)
            .sum::<f64>()
    };
    let ethylene = Molecule::fixture("ethylene").localize_geometry();
    assert!(pi(&ethylene, 5, IboKind::Pi) > 0.99);
    assert!(pi(&ethylene, 4, IboKind::Pi) < 0.01);
    let benzene = Molecule::fixture("benzene").localize_geometry();
    for mo in [13, 14] {
        assert!(pi(&benzene, mo, IboKind::DelocalizedPi) > 0.99, "{mo}");
    }
}

#[test]
fn open_shell_mos_mix_only_ibos_of_their_spin() {
    let mut mol = Molecule::fixture("water");
    let s = &mut mol.frame.channels[0];
    s.occupations.iter_mut().for_each(|q| *q *= 0.5);
    s.shared_beta = s.occupations.clone();
    s.shared_beta[3] = 0.;
    let l = mol.localize_geometry();
    let count = |spin| l.makeup.iter().filter(|m| m.spin == Some(spin)).count();
    assert_eq!((count(Spin::Alpha), count(Spin::Beta)), (4, 3));
    for m in &l.makeup {
        for (o, w) in l.orbitals.iter().zip(&m.weights) {
            assert!(o.spin == m.spin || *w == 0.);
        }
        assert!((m.weights.iter().sum::<f64>() - 1.).abs() < 1e-4);
    }
    assert!(l.orbitals.iter().all(|o| o.occupation == 1.));
}

#[test]
fn a_result_keeping_only_its_occupied_rows_localizes_as_the_full_one() {
    let mol = Molecule::fixture("water");
    let s = &mol.frame.channels[0];
    let n = s.occupations.len();
    let frame = crate::Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: mol.xyz.clone(),
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let symbols = ["O", "H", "H"];
    // The four occupied rows and the LUMO, as a saved file keeps them.
    let kept = |rows: Vec<u32>| crate::Orbitals {
        basis: mol.frame.basis.clone(),
        core_electrons: vec![2, 0, 0],
        alpha: crate::OrbitalSet {
            energies_hartree: s.energies_hartree.clone(),
            occupations: s.occupations.clone(),
            symmetries: vec![],
            coefficients: (rows.iter())
                .flat_map(|&r| &s.coefficients[r as usize * n..(r as usize + 1) * n])
                .map(|&c| f64::from(c))
                .collect(),
            rows,
        },
        beta: crate::Beta::Restricted,
    };
    let l = super::localize_orbitals(&frame, &kept(vec![0, 1, 2, 3, 4]), &symbols, 25.).unwrap();
    let full = mol.localize_geometry();
    assert_eq!(l, full);
    let err = super::localize_orbitals(&frame, &kept(vec![0, 1, 3, 4]), &symbols, 25.);
    assert_eq!(
        err.unwrap_err().to_string(),
        "Localizing needs every occupied orbital"
    );
}
