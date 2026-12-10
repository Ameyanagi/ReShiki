//! End-to-end 2D (including `j`/`J` L2X hotkeys) -> 3D centroid/VSEPR seeding
//! -> real OrbMol-v2 & GFN2-xTB optimization tests.
#![cfg(not(target_arch = "wasm32"))]

use reshiki::{
    document::{Document, Point},
    geometry, hotkeys, science,
};
#[cfg(feature = "xtb")]
use std::path::Path;

#[cfg(feature = "xtb")]
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[cfg(feature = "xtb")]
fn angle_deg(a: [f64; 3], c: [f64; 3], b: [f64; 3]) -> f64 {
    let u = [a[0] - c[0], a[1] - c[1], a[2] - c[2]];
    let v = [b[0] - c[0], b[1] - c[1], b[2] - c[2]];
    let nu = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let nv = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    ((u[0] * v[0] + u[1] * v[1] + u[2] * v[2]) / (nu * nv))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}

fn draw_ferrocene() -> (Document, u64) {
    let mut doc = Document::default();
    let fe = doc.add_atom("Fe", Point::default());
    for _ in 0..2 {
        doc = hotkeys::atom_edit(&doc, fe, "j", 42.)
            .expect("j hotkey")
            .expect("Cp ring")
            .0;
    }
    (doc, fe)
}

fn draw_titanocene_cl2() -> (Document, u64, u64, u64) {
    let mut doc = Document::default();
    let ti = doc.add_atom("Ti", Point::default());
    for _ in 0..2 {
        doc = hotkeys::atom_edit(&doc, ti, "j", 42.)
            .expect("j hotkey")
            .expect("Cp ring")
            .0;
    }
    let cl1 = doc.add_atom("Cl", Point::new(-28., 42.));
    let cl2 = doc.add_atom("Cl", Point::new(28., 42.));
    doc.add_bond(ti, cl1, 1, "plain");
    doc.add_bond(ti, cl2, 1, "plain");
    (doc, ti, cl1, cl2)
}

fn draw_cymantrene() -> (Document, u64) {
    let mut doc = Document::default();
    let mn = doc.add_atom("Mn", Point::default());
    for (x, y) in [(-36., 28.), (0., 42.), (36., 28.)] {
        let c = doc.add_atom("C", Point::new(x, y));
        let o = doc.add_atom("O", Point::new(x * 1.9, y * 1.9));
        doc.add_bond(mn, c, 1, "plain");
        doc.add_bond(c, o, 3, "plain");
    }
    doc = hotkeys::atom_edit(&doc, mn, "j", 42.)
        .expect("j hotkey")
        .expect("Cp ring")
        .0;
    (doc, mn)
}

fn draw_bis_benzene_chromium() -> (Document, u64) {
    let mut doc = Document::default();
    let cr = doc.add_atom("Cr", Point::default());
    for _ in 0..2 {
        doc = hotkeys::atom_edit(&doc, cr, "J", 42.)
            .expect("J hotkey")
            .expect("Arene ring")
            .0;
    }
    (doc, cr)
}

#[cfg(feature = "xtb")]
fn draw_pt_cl2_nh3_2(cis: bool) -> (Document, u64, u64, u64) {
    let coords = if cis {
        [(-42., -42.), (42., -42.), (-42., 42.), (42., 42.)]
    } else {
        [(-42., -42.), (42., 42.), (42., -42.), (-42., 42.)]
    };
    let mut doc = Document::default();
    let pt = doc.add_atom("Pt", Point::default());
    let cl1 = doc.add_atom("Cl", Point::new(coords[0].0, coords[0].1));
    let cl2 = doc.add_atom("Cl", Point::new(coords[1].0, coords[1].1));
    let n1 = doc.add_atom("N", Point::new(coords[2].0, coords[2].1));
    let n2 = doc.add_atom("N", Point::new(coords[3].0, coords[3].1));
    for n in [n1, n2] {
        let a = doc.atom_mut(n).unwrap();
        a.explicit_h = 3;
        a.no_implicit = true;
    }
    doc.add_bond(pt, cl1, 1, "plain");
    doc.add_bond(pt, cl2, 1, "plain");
    doc.add_bond(n1, pt, 5, "plain");
    doc.add_bond(n2, pt, 5, "plain");
    (doc, pt, cl1, cl2)
}

#[test]
fn hotkey_drawn_metallocenes_are_neutral_l2x_and_seed_valid_launch_frames() {
    let (mut fe_doc, fe) = draw_ferrocene();
    assert_eq!(science::drawn_state(&fe_doc, fe), (0, 1));
    assert!(fe_doc.atoms.iter().all(|a| a.charge == 0));
    let model = geometry::coordination_start(&fe_doc, &[fe])
        .unwrap()
        .expect("FeCp2 3D seed");
    fe_doc.models.push(model);
    let launch = science::launch(&fe_doc, fe, 0, 1).unwrap();
    assert_eq!(launch.frame.numbers.len(), 21);
    assert_eq!(
        science::stereo_changes(&fe_doc, &launch.atoms, &launch.frame).unwrap(),
        vec![]
    );

    let (mut ti_doc, ti, _, _) = draw_titanocene_cl2();
    assert_eq!(science::drawn_state(&ti_doc, ti), (0, 1));
    let model = geometry::coordination_start(&ti_doc, &[ti])
        .unwrap()
        .expect("Cp2TiCl2 3D seed");
    ti_doc.models.push(model);
    let launch = science::launch(&ti_doc, ti, 0, 1).unwrap();
    assert_eq!(launch.frame.numbers.len(), 23);

    let (mut mn_doc, mn) = draw_cymantrene();
    assert_eq!(science::drawn_state(&mn_doc, mn), (0, 1));
    let model = geometry::coordination_start(&mn_doc, &[mn])
        .unwrap()
        .expect("CpMn(CO)3 3D seed");
    mn_doc.models.push(model);
    let launch = science::launch(&mn_doc, mn, 0, 1).unwrap();
    assert_eq!(launch.frame.numbers.len(), 17);

    let (mut cr_doc, cr) = draw_bis_benzene_chromium();
    assert_eq!(science::drawn_state(&cr_doc, cr), (0, 1));
    let model = geometry::coordination_start(&cr_doc, &[cr])
        .unwrap()
        .expect("Cr(C6H6)2 3D seed");
    cr_doc.models.push(model);
    let launch = science::launch(&cr_doc, cr, 0, 1).unwrap();
    assert_eq!(launch.frame.numbers.len(), 25);
}

#[cfg(feature = "xtb")]
#[test]
fn real_e2e_2d_to_3d_metallocenes_and_cis_trans_pt_optimize_with_orbmol_v2() {
    use reshiki_xtb_jobs::run::{Job, run};
    use reshiki_xtb_worker::{
        client::Cancel,
        protocol::{Conventions, Method, MlipDevice, MlipOpen},
    };

    let Ok(weights) = std::env::var("RESHIKI_MLIP_TEST_WEIGHTS") else {
        eprintln!("Skipping real OrbMol-v2 e2e test (set RESHIKI_MLIP_TEST_WEIGHTS to run)");
        return;
    };
    assert!(Path::new(&weights).is_file(), "Missing weights: {weights}");
    let exe = Path::new(env!("CARGO_BIN_EXE_reshiki"));

    let run_opt = |launch: &science::Launch, name: &str| {
        let job = Job {
            optimize: true,
            frequencies: false,
            masses: None,
            isotope_labels: vec![],
            numbers: launch.frame.numbers.clone(),
            positions: launch.frame.positions_angstrom.clone(),
            charge: launch.frame.charge,
            uhf: launch.frame.multiplicity.saturating_sub(1),
            method: Method::Mlip,
            conventions: Conventions::Axtb,
            scf: Default::default(),
            solvent: None,
            threads: 4,
            fixed: vec![],
            tight: false,
            topology: None,
            mlip: Some(MlipOpen {
                weights_path: weights.clone(),
                model_id: "orbmol-v2-fp16".into(),
                model_name: "OrbMol-v2".into(),
                weights_sha256: None,
                device: MlipDevice::Auto,
                low_memory: false,
                electronic_properties: None,
                cell_ang: None,
            }),
            max_steps: Some(120),
            properties: None,
            thermo: Default::default(),
        };
        let t0 = std::time::Instant::now();
        let report = run(exe, job, &Cancel::default(), |_| {})
            .unwrap_or_else(|e| panic!("{name} optimization failed: {e}"));
        eprintln!(
            "[OrbMol-v2] {name}: converged={} steps={} evals={} time={:.2}s E={:.6} Eh",
            report.converged,
            report.steps,
            report.evaluations.len(),
            t0.elapsed().as_secs_f64(),
            report.energy
        );
        assert!(report.converged, "{name} did not converge");
        report
    };

    // 1. Ferrocene from `Fe` + `j` + `j`
    let (mut fe_doc, fe) = draw_ferrocene();
    fe_doc.models.push(
        geometry::coordination_start(&fe_doc, &[fe])
            .unwrap()
            .unwrap(),
    );
    let launch = science::launch(&fe_doc, fe, 0, 1).unwrap();
    let rep = run_opt(&launch, "Fe(Cp)2 (from j hotkey)");
    let fe_idx = launch.atoms.iter().position(|&a| a == Some(fe)).unwrap();
    let fe_pos = rep.positions[fe_idx];
    let fe_c: Vec<f64> = launch
        .frame
        .numbers
        .iter()
        .enumerate()
        .filter(|&(_, &z)| z == 6)
        .map(|(i, _)| dist(fe_pos, rep.positions[i]))
        .collect();
    let avg_fe_c = fe_c.iter().sum::<f64>() / fe_c.len() as f64;
    eprintln!("  Fe(Cp)2 avg Fe-C = {avg_fe_c:.4} Å");
    assert!((1.98..=2.12).contains(&avg_fe_c), "Fe–C {avg_fe_c}");

    // 2. Titanocene dichloride from `TiCl2` + `j` + `j`
    let (mut ti_doc, ti, cl1, cl2) = draw_titanocene_cl2();
    ti_doc.models.push(
        geometry::coordination_start(&ti_doc, &[ti])
            .unwrap()
            .unwrap(),
    );
    let launch = science::launch(&ti_doc, ti, 0, 1).unwrap();
    let rep = run_opt(&launch, "Cp2TiCl2 (from j hotkey)");
    let ti_i = launch.atoms.iter().position(|&a| a == Some(ti)).unwrap();
    let cl1_i = launch.atoms.iter().position(|&a| a == Some(cl1)).unwrap();
    let cl2_i = launch.atoms.iter().position(|&a| a == Some(cl2)).unwrap();
    let ti_cl = 0.5
        * (dist(rep.positions[ti_i], rep.positions[cl1_i])
            + dist(rep.positions[ti_i], rep.positions[cl2_i]));
    let cl_ti_cl = angle_deg(
        rep.positions[cl1_i],
        rep.positions[ti_i],
        rep.positions[cl2_i],
    );
    eprintln!("  Cp2TiCl2 avg Ti-Cl = {ti_cl:.4} Å, Cl-Ti-Cl = {cl_ti_cl:.1}°");
    assert!((2.22..=2.50).contains(&ti_cl), "Ti–Cl {ti_cl}");
    assert!((85.0..=105.0).contains(&cl_ti_cl), "Cl–Ti–Cl {cl_ti_cl}");

    // 3. Cymantrene CpMn(CO)3 from `Mn(CO)3` + `j`
    let (mut mn_doc, mn) = draw_cymantrene();
    mn_doc.models.push(
        geometry::coordination_start(&mn_doc, &[mn])
            .unwrap()
            .unwrap(),
    );
    let launch = science::launch(&mn_doc, mn, 0, 1).unwrap();
    let _ = run_opt(&launch, "CpMn(CO)3 (from j hotkey)");

    // 4. Bis(benzene)chromium Cr(η6-C6H6)2 from `Cr` + `J` + `J`
    let (mut cr_doc, cr) = draw_bis_benzene_chromium();
    cr_doc.models.push(
        geometry::coordination_start(&cr_doc, &[cr])
            .unwrap()
            .unwrap(),
    );
    let launch = science::launch(&cr_doc, cr, 0, 1).unwrap();
    let _ = run_opt(&launch, "Cr(C6H6)2 (from J hotkey)");

    // 5. cis- vs trans-PtCl2(NH3)2 from vsepr_start
    for (label, cis) in [("cis-PtCl2(NH3)2", true), ("trans-PtCl2(NH3)2", false)] {
        let (mut pt_doc, pt, cl1, cl2) = draw_pt_cl2_nh3_2(cis);
        pt_doc
            .models
            .push(geometry::vsepr_start(&pt_doc, &[pt]).unwrap().unwrap());
        let launch = science::launch(&pt_doc, pt, 0, 1).unwrap();
        let rep = run_opt(&launch, label);
        let pt_i = launch.atoms.iter().position(|&a| a == Some(pt)).unwrap();
        let cl1_i = launch.atoms.iter().position(|&a| a == Some(cl1)).unwrap();
        let cl2_i = launch.atoms.iter().position(|&a| a == Some(cl2)).unwrap();
        let ang = angle_deg(
            rep.positions[cl1_i],
            rep.positions[pt_i],
            rep.positions[cl2_i],
        );
        eprintln!("  {label} Cl-Pt-Cl = {ang:.1}°");
        if cis {
            assert!((82.0..=102.0).contains(&ang), "{label} angle {ang}");
        } else {
            assert!(ang > 170.0, "{label} angle {ang}");
        }
    }
}
