//! A persistent MLIP worker accepts repeated opens, reusing its loaded model, and
//! produces the same results as a freshly started worker.

#![cfg(feature = "mlip")]

use std::path::Path;

use reshiki_xtb_worker::client::{Cancel, Error, Limits, Session};
use reshiki_xtb_worker::protocol::{
    Compute, Conventions, ErrorKind, Method, MlipDevice, MlipOpen, Open, Units,
};

fn weights_path() -> Option<String> {
    std::env::var("RESHIKI_MLIP_TEST_WEIGHTS")
        .ok()
        .filter(|path| Path::new(path).is_file())
}

fn open(path: &str, numbers: Vec<u8>, positions: Vec<[f64; 3]>, limits: Limits) -> Open {
    Open {
        numbers,
        positions,
        units: Units::Angstrom,
        charge: 0,
        uhf: Some(0),
        method: Method::Mlip,
        conventions: Conventions::Axtb,
        solvent: None,
        scf: Default::default(),
        gfnff: None,
        mlip: Some(MlipOpen {
            weights_path: path.into(),
            model_id: "orbmol-v2-fp16".into(),
            model_name: "OrbMol-v2".into(),
            weights_sha256: None,
            device: MlipDevice::Cpu,
            low_memory: false,
            electronic_properties: None,
            cell_ang: None,
        }),
        threads: 2,
        heap_bytes: limits.heap_bytes,
    }
}

fn gradient(session: &mut Session, cancel: &Cancel) -> (f64, Vec<[f64; 3]>) {
    let computed = session
        .compute(
            &Compute {
                gradient: true,
                ..Compute::default()
            },
            cancel,
        )
        .expect("compute gradient");
    (computed.energy, computed.gradient.expect("gradient rows"))
}

#[test]
fn mlip_worker_reopens_molecules_with_identical_results() {
    let Some(path) = weights_path() else {
        eprintln!("skipping MLIP re-open test: RESHIKI_MLIP_TEST_WEIGHTS is not set");
        return;
    };
    let exe = Path::new(env!("CARGO_BIN_EXE_reshiki-xtb-worker"));
    let cancel = Cancel::default();
    let limits = Limits::default();
    let water = open(
        &path,
        vec![8, 1, 1],
        vec![[0.0, 0.0, 0.0], [0.757, 0.586, 0.0], [-0.757, 0.586, 0.0]],
        limits,
    );
    let methane = open(
        &path,
        vec![6, 1, 1, 1, 1],
        vec![
            [0.0, 0.0, 0.0],
            [0.629, 0.629, 0.629],
            [-0.629, -0.629, 0.629],
            [-0.629, 0.629, -0.629],
            [0.629, -0.629, -0.629],
        ],
        limits,
    );

    let (mut fresh, _) = Session::start(exe, limits, &cancel).expect("start worker");
    fresh.open(&methane, &cancel).expect("open methane");
    let methane_fresh = gradient(&mut fresh, &cancel);
    let _ = fresh.close(&cancel);

    let (mut warm, _) = Session::start(exe, limits, &cancel).expect("start worker");
    warm.open(&water, &cancel).expect("open water");
    let water_first = gradient(&mut warm, &cancel);
    let opened = warm.open(&methane, &cancel).expect("re-open methane");
    assert_eq!(opened.atoms, 5);
    assert_eq!(gradient(&mut warm, &cancel), methane_fresh);
    warm.open(&water, &cancel).expect("re-open water");
    assert_eq!(gradient(&mut warm, &cancel), water_first);

    // Only ML Potential sessions may follow an ML Potential open.
    let xtb = Open {
        method: Method::Gfn2,
        mlip: None,
        ..water.clone()
    };
    match warm.open(&xtb, &cancel) {
        Err(Error::Engine { kind, message }) => {
            assert_eq!(kind, ErrorKind::State);
            assert!(message.contains("once per worker"), "{message}");
        }
        other => panic!("expected a state error for xTB after MLIP, got {other:?}"),
    }
    let _ = warm.close(&cancel);
}
