//! End-to-end searches from XYZ models, including metal contacts absent from the drawing.
//! See docs/benchmarks/organometallic-sampling.md for the worker runs.
#![cfg(not(target_arch = "wasm32"))]

use glam::DVec3 as V;
use reshiki_io::{crystal, qc_input};
use reshiki_model::science;
use reshiki_qcdata::{Frame, XtbMethod};
use reshiki_xtb_jobs::{
    conformers::{Config, Diversity, Effort, Minimizer, Request, RequestError, Sampler},
    run::{Job, worker_method},
};
use reshiki_xtb_worker::{
    client::Cancel,
    protocol::{MlipDevice, MlipOpen},
};
use std::{env, f64::consts::TAU, fmt::Write, path::PathBuf, time::Instant};

#[path = "organometallic_sampling/diruthenium.rs"]
mod diruthenium;

struct Complex {
    name: &'static str,
    xyz: String,
    charge: i32,
    uhf: u32,
}

impl Complex {
    fn new(name: &'static str, atoms: Vec<(&str, V)>, charge: i32) -> Self {
        let mut xyz = format!("{}\n{name}\n", atoms.len());
        for (symbol, p) in atoms {
            writeln!(xyz, "{symbol} {} {} {}", p.x, p.y, p.z).unwrap();
        }
        Self {
            name,
            xyz,
            charge,
            uhf: 0,
        }
    }

    fn request(&self, starts: u32, method: XtbMethod) -> Request {
        let mut config =
            Config::new(starts, Minimizer::Mmff94s, Diversity::Fine, 15., 60, 1).unwrap();
        config.sampler = Sampler::Metadynamics;
        Request {
            config,
            method,
            object: None,
            charge: Some(self.charge),
            uhf: Some(self.uhf),
            keep: None,
        }
    }
}

fn radial(i: usize, n: usize) -> V {
    let (s, c) = (TAU * i as f64 / n as f64).sin_cos();
    V::new(c, s, 0.)
}

fn carbonyls(atoms: &mut Vec<(&'static str, V)>, center: V, distance: f64, axes: &[V]) {
    for axis in axes {
        atoms.push(("C", center + *axis * distance));
        atoms.push(("O", center + *axis * (distance + 1.15)));
    }
}

// Extended, staggered n-alkyl chains with tetrahedral C-H directions.
fn alkyl(atoms: &mut Vec<(&'static str, V)>, distance: f64, axis: V, length: usize) {
    let bend = axis / 3. + V::Z.cross(axis) * 8.0_f64.sqrt() / 3.;
    let mut carbon = axis * distance;
    for i in 0..length {
        atoms.push(("C", carbon));
        let (incoming, outgoing) = if i % 2 == 0 {
            (axis, bend)
        } else {
            (bend, axis)
        };
        for sign in [-1., 1.] {
            let direction = (incoming - outgoing) * 0.5 + sign * (2.0_f64 / 3.).sqrt() * V::Z;
            atoms.push(("H", carbon + 1.09 * direction));
        }
        if i + 1 == length {
            atoms.push(("H", carbon + outgoing * 1.09));
        }
        carbon += 1.53 * outgoing;
    }
}

fn complexes() -> Vec<Complex> {
    let (x, y, z) = (V::X, V::Y, V::Z);
    let tetra = [x + y + z, x - y - z, -x + y - z, -x - y + z].map(V::normalize);
    let equatorial = [radial(0, 3), radial(1, 3), radial(2, 3)];
    let mut cases = Vec::new();
    for (name, metal, charge, distance, axes) in [
        ("Ni(CO)4", "Ni", 0, 1.83, &tetra[..]),
        ("[Co(CO)4]-", "Co", -1, 1.77, &tetra),
        (
            "Fe(CO)5",
            "Fe",
            0,
            1.81,
            &[equatorial[0], equatorial[1], equatorial[2], z, -z],
        ),
        ("Cr(CO)6", "Cr", 0, 1.91, &[x, -x, y, -y, z, -z]),
        ("[Mn(CO)6]+", "Mn", 1, 1.90, &[x, -x, y, -y, z, -z]),
    ] {
        let mut atoms = vec![(metal, V::ZERO)];
        carbonyls(&mut atoms, V::ZERO, distance, axes);
        cases.push(Complex::new(name, atoms, charge));
    }
    let mut atoms = vec![("Co", V::ZERO), ("H", 1.50 * z)];
    carbonyls(&mut atoms, V::ZERO, 1.80, &equatorial);
    carbonyls(&mut atoms, V::ZERO, 1.80, &[-z]);
    cases.push(Complex::new("HCo(CO)4", atoms, 0));

    let mut atoms = vec![("Mn", -1.45 * z), ("Mn", 1.45 * z)];
    carbonyls(&mut atoms, -1.45 * z, 1.86, &[x, -x, y, -y, -z]);
    let (u, v) = ((x + y).normalize(), (x - y).normalize());
    carbonyls(&mut atoms, 1.45 * z, 1.86, &[u, -u, v, -v, z]);
    cases.push(Complex::new("Mn2(CO)10", atoms, 0));

    for (name, metal, n, radius, height) in [
        ("CpMn(CO)3", "Mn", 5, 1.21, 1.77),
        ("(C6H6)Cr(CO)3", "Cr", 6, 1.40, 1.72),
        ("[CpFe(CO)ClBr]-", "Fe", 5, 1.21, 1.72),
        ("(C6H6)Ru(CO)ClBr", "Ru", 6, 1.40, 1.72),
    ] {
        let mut atoms = vec![(metal, V::ZERO)];
        for i in 0..n {
            let axis = radial(i, n);
            atoms.push(("C", height * z + radius * axis));
            atoms.push(("H", height * z + (radius + 1.08) * axis));
        }
        let legs = equatorial.map(|a| (a - 0.75 * z).normalize());
        if matches!(metal, "Fe" | "Ru") {
            carbonyls(&mut atoms, V::ZERO, 1.85, &[legs[0]]);
            atoms.push(("Cl", 2.35 * legs[1]));
            atoms.push(("Br", 2.48 * legs[2]));
        } else {
            carbonyls(&mut atoms, V::ZERO, 1.85, &legs);
        }
        cases.push(Complex::new(
            name,
            atoms,
            if metal == "Fe" { -1 } else { 0 },
        ));
    }
    let ferrocene = include_str!("../../../tests/fixtures/xtb/ferrocene.xyz");
    for (name, charge, uhf) in [("ferrocene", 0, 0), ("ferrocenium", 1, 1)] {
        cases.push(Complex {
            name,
            xyz: ferrocene.into(),
            charge,
            uhf,
        });
    }

    for (name, chlorine, co) in [("cis-Rh", y, -x), ("trans-Rh", -x, y)] {
        let mut atoms = vec![("Rh", V::ZERO), ("Cl", 2.35 * x), ("Cl", 2.35 * chlorine)];
        carbonyls(&mut atoms, V::ZERO, 1.84, &[co, -y]);
        cases.push(Complex::new(name, atoms, -1));
    }
    // Zeise's anion, with the coordinated C=C perpendicular to the PtCl3 plane.
    let mut atoms = vec![
        ("Pt", V::ZERO),
        ("Cl", -2.34 * x),
        ("Cl", 2.30 * y),
        ("Cl", -2.30 * y),
    ];
    for sign in [-1., 1.] {
        atoms.push(("C", 2.03 * x + sign * 0.69 * z));
        for side in [-1., 1.] {
            atoms.push(("H", 2.13 * x + sign * 1.23 * z + side * 0.93 * y));
        }
    }
    cases.push(Complex::new("[PtCl3(C2H4)]-", atoms, -1));
    // The two N donors of ethylenediamine close a five-membered chelate.
    for (name, metal) in [("PdMe2(en)", "Pd"), ("Cr(CO)4(en)", "Cr")] {
        let mut atoms = vec![(metal, V::ZERO)];
        for sign in [-1., 1.] {
            let nitrogen = 1.53 * x + sign * 1.41 * y;
            let carbon = 2.85 * x + sign * 0.76 * y;
            atoms.push(("N", nitrogen));
            atoms.push(("C", carbon));
            for side in [-1., 1.] {
                atoms.push(("H", nitrogen - 0.1 * x + sign * 0.58 * y + side * 0.83 * z));
                atoms.push(("H", carbon + 0.52 * x + sign * 0.36 * y + side * 0.89 * z));
            }
        }
        if metal == "Pd" {
            for axis in [-u, -v] {
                alkyl(&mut atoms, 2.04, axis, 1);
            }
        } else {
            carbonyls(&mut atoms, V::ZERO, 1.91, &[-u, -v, z, -z]);
        }
        cases.push(Complex::new(name, atoms, 0));
    }
    for (name, length) in [("Me2Zn", 1), ("Bu2Zn", 4)] {
        let mut atoms = vec![("Zn", V::ZERO)];
        for axis in [x, -x] {
            alkyl(&mut atoms, 1.95, axis, length);
        }
        cases.push(Complex::new(name, atoms, 0));
    }
    let mut atoms = vec![("Mg", V::ZERO), ("Br", -2.38 * x)];
    alkyl(&mut atoms, 2.10, x, 4);
    cases.push(Complex::new("BuMgBr", atoms, 0));
    cases.push(Complex {
        name: "Cp*2Ru2H4",
        xyz: include_str!(
            "../../../tests/fixtures/xtb/diruthenium_tetrahydride_asymmetric_seed.xyz"
        )
        .into(),
        charge: 0,
        uhf: 0,
    });
    cases.push(Complex {
        name: "Cp*2Ru2H4-2bridge",
        xyz: include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gfn2.xyz").into(),
        charge: 0,
        uhf: 0,
    });
    cases.extend(diruthenium::variants());
    cases
}

// Explicit contact windows for the atom pairs in this panel, independent of
// the inferred drawing, the optimizer's topology and the sampling screen.
fn inspect(seed: &Frame, frame: &Frame) -> Result<(), String> {
    frame.validate().unwrap();
    assert_eq!(frame.numbers, seed.numbers);
    for (i, &a) in seed.numbers.iter().enumerate() {
        for (j, &b) in seed.numbers.iter().enumerate().take(i) {
            let distance = |f: &Frame| {
                V::from(f.positions_angstrom[i]).distance(V::from(f.positions_angstrom[j]))
            };
            let before = distance(seed);
            let after = distance(frame);
            let metal = |n| matches!(n, 12 | 24..=30 | 44..=46 | 78);
            let cutoff = match (metal(a), metal(b)) {
                (true, true) => 3.30,
                (true, false) | (false, true) => match if metal(a) { b } else { a } {
                    1 => 2.00,
                    17 | 35 => 2.70,
                    _ => 2.53,
                },
                (false, false) if a == 1 || b == 1 => 1.28,
                _ => 1.76,
            };
            if after < 0.70
                || (before < cutoff) != (after < cutoff)
                || (before < cutoff && after < before * 0.75)
            {
                return Err(format!(
                    "pair {}–{} changed from {before:.3} to {after:.3} Å",
                    j + 1,
                    i + 1
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn metal_xyz_models_keep_the_complete_complex() {
    let cases = complexes();
    for case in &cases {
        let (doc, _) = crystal::read("xyz", &case.xyz).unwrap();
        let seed = qc_input::parse_xyz(&case.xyz).unwrap();
        let (atom, ids) = case.request(3, XtbMethod::Gfn2Xtb).component(&doc).unwrap();
        let launch = science::launch_model(&doc, atom, case.charge, case.uhf + 1).unwrap();
        assert_eq!(ids, doc.models[0].linked_atoms, "{}", case.name);
        inspect(&seed, &launch.frame).unwrap();
        let bonds = science::frame_bonds(&doc, &launch.atoms).unwrap();
        let sampler = reshiki_optimize::conformers::Metadynamics::new(
            &seed.numbers,
            &bonds,
            &launch.frame.positions_angstrom,
        )
        .unwrap_or_else(|e| panic!("{}: {e:?}", case.name));
        assert!(sampler.accepts(&seed.positions_angstrom), "{}", case.name);
        if case.name.contains("(CO)ClBr") {
            // The CO leg is in the xz plane. Reflect only the two halides,
            // preserving the arene, atom order and each metal–ligand distance.
            let mut other = seed.clone();
            other.charge = case.charge;
            for p in other.positions_angstrom.iter_mut().rev().take(2) {
                p[1] = -p[1];
            }
            inspect(&seed, &other).unwrap();
            assert!(
                !sampler.accepts(&other.positions_angstrom),
                "{} inverted",
                case.name
            );
            // A rotation of the cap about its normal must remain accessible.
            let mut rotated = seed.positions_angstrom.clone();
            let end = rotated.len() - 4;
            for p in &mut rotated[1..end] {
                *p = [-p[1], p[0], p[2]];
            }
            assert!(sampler.accepts(&rotated), "{} cap rotation", case.name);
        }
        if case.name == "cis-Rh" {
            // The swap keeps all metal–donor distances and every attached CO.
            let trans = cases.iter().find(|case| case.name == "trans-Rh").unwrap();
            let mut other = qc_input::parse_xyz(&trans.xyz).unwrap();
            other.charge = trans.charge;
            inspect(&seed, &other).unwrap();
            assert!(!sampler.accepts(&other.positions_angstrom));
        }
        if case.name.ends_with("Ru2H4") {
            let mut lost_bridge = seed.positions_angstrom.clone();
            lost_bridge.last_mut().unwrap()[2] += 1.3;
            assert!(
                !sampler.accepts(&lost_bridge),
                "{} lost a bridge",
                case.name
            );
        }
        if case.name == "Cp*2Ru2H4" {
            let two_bridges = qc_input::parse_xyz(include_str!(
                "../../../tests/fixtures/xtb/diruthenium_tetrahydride_gfn2.xyz"
            ))
            .unwrap();
            assert!(!sampler.accepts(&two_bridges.positions_angstrom));
            let four_bridges = qc_input::parse_xyz(include_str!(
                "../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz"
            ))
            .unwrap();
            assert!(sampler.accepts(&four_bridges.positions_angstrom));
        }
        let mut dissociated = seed.positions_angstrom.clone();
        dissociated[0][0] += 10.;
        assert!(
            !sampler.accepts(&dissociated),
            "{} lost its metal",
            case.name
        );
    }
}

#[test]
#[ignore = "requires RESHIKI_SEARCH_TEST_WORKER pointing to an xTB-enabled ReShiki binary"]
fn organometallic_metadynamics() {
    let worker = PathBuf::from(env::var_os("RESHIKI_SEARCH_TEST_WORKER").unwrap());
    let starts = env::var("RESHIKI_SEARCH_STARTS").map_or(4, |s| s.parse().unwrap());
    let method = match env::var("RESHIKI_SEARCH_METHOD").as_deref() {
        Ok("orbmol") => XtbMethod::Mlip,
        Ok("gxtb") => XtbMethod::GXtb,
        Ok("gfnff") => XtbMethod::GfnFf,
        Ok("gfn2") | Err(_) => XtbMethod::Gfn2Xtb,
        Ok(other) => panic!("unknown method {other}"),
    };
    let effort = match env::var("RESHIKI_SEARCH_EFFORT").as_deref() {
        Ok("quick") | Err(_) => Effort::Quick,
        Ok("standard") => Effort::Standard,
        Ok("thorough") => Effort::Thorough,
        Ok(other) => panic!("unknown effort {other}"),
    };
    let mut failures = vec![];
    let mut count = 0;
    let mut excluded = 0;
    for case in complexes() {
        if env::var("RESHIKI_SEARCH_CASES").is_ok_and(|s| !s.split(',').any(|n| n == case.name)) {
            continue;
        }
        count += 1;
        let (doc, _) = crystal::read("xyz", &case.xyz).unwrap();
        let seed = qc_input::parse_xyz(&case.xyz).unwrap();
        let started = Instant::now();
        let mut request = case.request(starts, method);
        request.config.effort = effort;
        let found = request.run(
            doc,
            Some(worker.clone()),
            &Cancel::default(),
            |frame, uhf, method| Job {
                optimize: true,
                frequencies: false,
                masses: None,
                isotope_labels: vec![],
                numbers: frame.numbers.clone(),
                positions: frame.positions_angstrom.clone(),
                charge: frame.charge,
                uhf,
                method: worker_method(method),
                conventions: Default::default(),
                scf: Default::default(),
                solvent: None,
                threads: 2,
                fixed: vec![],
                tight: false,
                topology: None,
                max_steps: None,
                properties: None,
                thermo: Default::default(),
                mlip: (method == XtbMethod::Mlip).then(|| MlipOpen {
                    weights_path: env::var("RESHIKI_MLIP_TEST_WEIGHTS").unwrap(),
                    model_id: "orbmol-v2-fp16".into(),
                    model_name: "OrbMol-v2".into(),
                    weights_sha256: None,
                    cell_ang: None,
                    device: if env::var_os("RESHIKI_SEARCH_GPU").is_some() {
                        MlipDevice::Gpu
                    } else {
                        MlipDevice::Cpu
                    },
                    low_memory: false,
                    electronic_properties: None,
                }),
            },
        );
        let name = case.name;
        let seconds = started.elapsed().as_secs_f64();
        match found {
            // GFN2 can change coordination during relaxation of the four-bridge
            // diruthenium seeds. A rejected seed is safer than ranking a new isomer.
            Err(RequestError::Calculation(err))
                if method == XtbMethod::Gfn2Xtb
                    && name.ends_with("Ru2H4")
                    && err.to_string().contains(
                        "Initial relaxation changed connectivity, coordination or stereochemistry",
                    ) =>
            {
                excluded += 1;
                eprintln!("{name} {seconds:.2}s excluded: {err}");
            }
            Err(err) => {
                eprintln!("{name} {seconds:.2}s {err:?}");
                failures.push(format!("{name}: {err:?}"));
            }
            Ok(found) => {
                let path = &found.path;
                let report = found.report("");
                eprintln!(
                    "{name} {seconds:.2}s minimized {}/{} kept {} E {:.8} notes {:?}",
                    report["starts"],
                    starts,
                    path.steps(),
                    path.energies_hartree[0],
                    found.notes
                );
                path.validate().unwrap();
                assert_eq!(report["reranked"], 0);
                assert!(path.minimizer_energies_hartree.is_empty());
                assert!(found.method.contains("metadynamics"));
                assert_eq!(
                    (path.charge, path.multiplicity),
                    (case.charge, case.uhf + 1)
                );
                assert!(path.energies_hartree.is_sorted_by(|a, b| a <= b));
                let spread = (path.energies_hartree[path.steps() - 1] - path.energies_hartree[0])
                    * reshiki_qcdata::KCAL_PER_HARTREE;
                assert!(spread <= 15.0);
                for i in 0..path.steps() {
                    let frame = path.frame(i).unwrap();
                    if frame.numbers.starts_with(&[44, 44]) {
                        diruthenium::distances(&frame);
                    }
                    if frame.numbers[0] == 45 {
                        // The two chloride ligands must remain cis or trans as supplied.
                        let positions = &frame.positions_angstrom;
                        let axis =
                            |j: usize| (V::from(positions[j]) - V::from(positions[0])).normalize();
                        let cosine = axis(1).dot(axis(2));
                        assert!(
                            if name == "cis-Rh" {
                                cosine.abs() < 0.35
                            } else {
                                cosine < -0.90
                            },
                            "{name}: Cl–Rh–Cl cosine {cosine}"
                        );
                    }
                    if let Err(error) = inspect(&seed, &frame) {
                        failures.push(format!("{name} #{}: {error}", i + 1));
                    }
                }
            }
        }
    }
    assert!(count > 0);
    eprintln!("{method:?}: {count} cases, {excluded} geometry exclusions");
    assert!(
        failures.is_empty(),
        "{} failures across {count} cases: {failures:#?}",
        failures.len()
    );
}
