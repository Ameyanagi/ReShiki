//! End-to-end integration test for MLIP (OrbMol-v2) inside the out-of-process
//! worker, including harmonic frequencies/thermochemistry and hybrid GFN2-xTB
//! single-point electronic properties (orbitals, bond orders, dipole, Mulliken
//! charges) while strictly preserving the MLIP energy.

#![cfg(all(feature = "engine", feature = "mlip"))]

use std::path::Path;

use reshiki_qcdata::{ChargeScheme, Frame, Task, XtbMethod};
use reshiki_xtb_worker::client::{Cancel, Limits, Session};
use reshiki_xtb_worker::protocol::{
    Compute, Conventions, HessianRequest, Method, MlipDevice, MlipOpen, Open, OrbitalOutput, Units,
};

fn weights_path() -> Option<String> {
    if let Ok(env_path) = std::env::var("RESHIKI_MLIP_TEST_WEIGHTS")
        && Path::new(&env_path).is_file()
    {
        return Some(env_path);
    }
    None
}

#[test]
fn worker_mlip_and_hybrid_xtb_electronic_properties() {
    let Some(path) = weights_path() else {
        eprintln!("skipping e2e worker test: local OrbMol-v2 weights not found");
        return;
    };
    let exe = Path::new(env!("CARGO_BIN_EXE_reshiki-xtb-worker"));
    let cancel = Cancel::default();
    let limits = Limits::default();

    let numbers = vec![8u8, 1, 1];
    let positions = vec![[0.0, 0.0, 0.0], [0.757, 0.586, 0.0], [-0.757, 0.586, 0.0]];
    let frame = Frame {
        numbers: numbers.clone(),
        positions_angstrom: positions.clone(),
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };

    // 1. Pure OrbMol-v2 single point + Hessian + frequencies
    let (mut s_pure, hello) = Session::start(exe, limits, &cancel).expect("start pure worker");
    assert!(hello.methods.contains(&Method::Mlip));
    let engine = hello.engine.expect("engine metadata");
    let open_pure = Open {
        numbers: numbers.clone(),
        positions: positions.clone(),
        units: Units::Angstrom,
        charge: 0,
        uhf: Some(0),
        method: Method::Mlip,
        conventions: Conventions::Axtb,
        solvent: None,
        scf: Default::default(),
        gfnff: None,
        mlip: Some(MlipOpen {
            weights_path: path.clone(),
            model_id: "orbmol-v2-fp16".into(),
            model_name: "OrbMol-v2".into(),
            weights_sha256: None,
            device: MlipDevice::Auto,
            low_memory: false,
            electronic_properties: None,
            cell_ang: None,
        }),
        threads: 2,
        heap_bytes: limits.heap_bytes,
    };
    s_pure.open(&open_pure, &cancel).expect("open pure mlip");
    let pure_comp = s_pure
        .compute(
            &Compute {
                gradient: true,
                hessian: Some(HessianRequest::default()),
                ..Compute::default()
            },
            &cancel,
        )
        .expect("compute pure mlip hessian");
    let _ = s_pure.close(&cancel);

    let pure_result = pure_comp
        .to_calc_result(&frame, Task::Hessian, &engine, None)
        .expect("validate pure CalcResult");
    let pure_vib = pure_result.vibrations.as_ref().unwrap();
    assert_eq!(pure_vib.frequencies_cm1.len(), 3);
    assert_eq!(pure_vib.ir_intensities_km_mol.len(), 3);
    assert!(
        pure_vib
            .ir_intensities_km_mol
            .iter()
            .all(|&v| v.is_finite() && v > 1.0),
        "expected positive finite water IR intensities, got {:?}",
        pure_vib.ir_intensities_km_mol
    );
    assert_eq!(pure_comp.dipole_derivatives.len(), 27);
    assert!(pure_comp.dipole_e_bohr.is_some());
    assert!(pure_result.thermo.is_some());
    assert!(pure_result.orbitals.is_none());
    assert!(pure_result.bond_orders.is_empty());

    // 2. Hybrid OrbMol-v2 + GFN2-xTB single-point electronic properties
    let (mut s_hyb, _) = Session::start(exe, limits, &cancel).expect("start hybrid worker");
    let open_hyb = Open {
        mlip: Some(MlipOpen {
            weights_path: path,
            model_id: "orbmol-v2-fp16".into(),
            model_name: "OrbMol-v2".into(),
            weights_sha256: None,
            device: MlipDevice::Auto,
            low_memory: false,
            electronic_properties: Some(XtbMethod::Gfn2Xtb),
            cell_ang: None,
        }),
        ..open_pure
    };
    let opened = s_hyb.open(&open_hyb, &cancel).expect("open hybrid mlip");
    assert!(opened.basis_functions.is_some_and(|n| n > 0));

    let hyb_comp = s_hyb
        .compute(
            &Compute {
                gradient: true,
                bond_orders: true,
                orbitals: OrbitalOutput::All,
                ..Compute::default()
            },
            &cancel,
        )
        .expect("compute hybrid mlip");
    let _ = s_hyb.close(&cancel);

    // MLIP energy AND gradient MUST be strictly preserved (NOT overwritten by GFN2-xTB SP!)
    assert!(
        (hyb_comp.energy - pure_comp.energy).abs() < 1e-12,
        "hybrid energy {} differed from pure MLIP energy {}",
        hyb_comp.energy,
        pure_comp.energy
    );
    let pure_g = pure_comp.gradient.as_ref().expect("pure gradient");
    let hyb_g = hyb_comp.gradient.as_ref().expect("hybrid gradient");
    let max_dg = pure_g
        .iter()
        .zip(hyb_g)
        .flat_map(|(a, b)| [0, 1, 2].map(|k| (a[k] - b[k]).abs()))
        .fold(0.0_f64, f64::max);
    assert!(
        max_dg < 1e-12,
        "hybrid gradient differed from pure MLIP gradient by {max_dg}"
    );
    assert!(hyb_comp.energy_terms.contains_key("xtb_sp.energy"));

    let hyb_result = hyb_comp
        .to_calc_result(&frame, Task::Gradient, &engine, None)
        .expect("validate hybrid CalcResult");
    assert!(
        hyb_result.orbitals.is_some(),
        "orbitals populated via GFN2-xTB"
    );
    assert!(
        !hyb_result.bond_orders.is_empty(),
        "Wiberg bond orders populated"
    );
    assert!(hyb_result.dipole_e_bohr.is_some(), "dipole populated");
    assert_eq!(
        hyb_result.charges.first().map(|c| &c.scheme),
        Some(&ChargeScheme::Mulliken),
        "Mulliken charges from hybrid GFN2-xTB SP should be first for ESP & UI display"
    );
    assert!(
        hyb_result
            .charges
            .iter()
            .any(|c| c.scheme == ChargeScheme::Other("orb_latent".into())),
        "OrbMol latent charges preserved alongside Mulliken"
    );
}
