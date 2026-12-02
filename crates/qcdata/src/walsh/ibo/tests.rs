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
                    centers.push(
                        t.charges
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .unwrap()
                            .0,
                    );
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
    d.frames[0].channels[0].occupations[0] = 1.5;
    let err = d
        .localize(|_| Some(mol.xyz.clone()), &["O", "H", "H"], || false)
        .unwrap_err();
    assert!(err.to_string().contains("integer spin occupations"));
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
