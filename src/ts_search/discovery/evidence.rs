//! Numerical checks using the production worker and discovery backend.

use super::super::test_fixtures::completion;
use super::*;
#[cfg(test)]
use reshiki_optimize::Potential;
use std::path::PathBuf;
#[cfg(test)]
use std::{sync::mpsc as std_mpsc, thread};

#[test]
fn retried_intermediate_leaves_a_gap_instead_of_a_verified_step() {
    if let Some(report) = retried_intermediate() {
        assert!(matches!(
            report.result.status,
            qcdata::Status::NotConverged { .. }
        ));
    }
}

pub fn retried_intermediate() -> Option<Report> {
    let Some(executable) = std::env::var_os("RESHIKI_XTB_EXECUTABLE")
        .or_else(|| std::env::var_os("RESHIKI_INCHI_HELPER"))
        .map(PathBuf::from)
    else {
        assert!(
            std::env::var_os("CI").is_none(),
            "set RESHIKI_XTB_EXECUTABLE or RESHIKI_INCHI_HELPER to an xTB-enabled ReShiki executable"
        );
        return None;
    };
    let (launch, mut done) = completion();
    let frame = Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: vec![[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]],
        ..(*launch.frame).clone()
    };
    let masses = engine_masses(&frame).unwrap();
    let cancel = Cancel::default();
    let limits = Limits::default();
    let mut open = worker_open(
        &frame,
        super::super::Level {
            method: done.method,
            solvent: None,
        },
        limits,
    );
    let (mut cold, _, _) =
        Worker::start(executable.clone(), open.clone(), limits, cancel.clone()).unwrap();
    let minimum = optimize(
        &mut cold,
        &frame.numbers,
        &bohr(&frame.positions_angstrom),
        &Options {
            level: Level::Tight,
            ..Default::default()
        },
        |_| ControlFlow::Continue(()),
    );
    assert_eq!(minimum.status, Status::Converged);
    let seed = ts::Minimum {
        positions: minimum.positions,
        energy: minimum.energy,
    };
    drop(cold);
    open.scf.max_iterations = Some(1);
    let tx: Arc<Progress> = Arc::new(|_| ControlFlow::Continue(()));
    let mut workers = [
        Worker::start(executable.clone(), open.clone(), limits, cancel.clone())
            .unwrap()
            .0,
    ];
    let scf = trace_scf(&mut workers, &tx);
    scf.enter("irc");
    let mut backend = Native {
        single_arrow: true,
        references: Default::default(),
        workers: &mut workers,
        frame: &frame,
        numbers: &frame.numbers,
        masses: &masses,
        method: done.method,
        images: 5,
        cancel: &cancel,
        tx: &tx,
        free: true,
        minimum_thermo: Vec::new(),
    };
    let test_point = |distance, offset| ts::Minimum {
        positions: vec![0., 0., 0., distance, 0., 0., -1., 5., 0.],
        energy: seed.energy + offset,
    };
    done.report.reactant = test_point(4., 1.);
    done.report.product = test_point(8., 1.);
    done.report.ts = test_point(6., 3.);
    done.report.climbing_image = 1;
    done.report.path = vec![
        done.report.reactant.clone(),
        done.report.ts.clone(),
        seed.clone(),
        test_point(7., 2.),
        done.report.product.clone(),
    ];
    let saddle_energy = done.report.ts.energy;
    let [left, right] = done.report.irc.as_mut().unwrap();
    left.end = done.report.reactant.clone();
    left.reached = ts::Reached::Reactant;
    right.end = seed.clone();
    right.reached = ts::Reached::Other;
    for branch in [left, right] {
        branch.path = vec![branch.end.clone()];
        branch.energies = vec![saddle_energy, branch.end.energy];
    }
    let analysis = Analysis {
        checked: done.checked.map(Arc::new),
        trace: SearchTrace::default(),
        evaluations: Vec::new(),
        seconds: 0.,
    };
    // The initial search is clean. Only the later minimum checks see the worker
    // configured to need an SCF retry. Do not launch follow-up saddle searches.
    let found = discovery::discover(
        &frame.numbers,
        (done.report, analysis),
        &discovery::Options {
            accept_endpoint_conformers: true,
            max_searches: 1,
            max_relaxations: 1,
            ..Default::default()
        },
        &mut backend,
    )
    .unwrap();
    assert!(
        backend.workers[0]
            .evaluations
            .first()
            .is_some_and(|e| e.retry_rung.is_some_and(|rung| rung > 0)),
        "the first intermediate relaxation evaluation must retry"
    );
    assert!(
        found.edges.is_empty(),
        "a retried intermediate became a verified edge"
    );
    assert!(found.error.is_none(), "{:?}", found.error);
    assert!(!found.gaps.is_empty());
    assert!(
        found.diagnostics.iter().any(|reason| {
            reason
                == "candidate relaxation: SCF failure: intermediate minimum used SCF retry settings"
        }),
        "{:?}",
        found.diagnostics
    );
    assert!(backend.minimum_thermo.is_empty());
    assert!(scf.summary().by_stage.is_empty());
    let (display_launch, display_done) = completion();
    let mut displayed = complete(&display_launch, display_done).unwrap();
    apply_discovery_verification(&mut displayed, &found);

    // A fresh session forces the first Hessian request to retry as well.
    backend.workers[0] = Worker::start(executable, open, limits, cancel.clone())
        .unwrap()
        .0;
    assert_eq!(
        discovery::Backend::canonicalize(&mut backend, &seed),
        Err(ts::TsError::Scf(
            "intermediate minimum used SCF retry settings".into()
        ))
    );
    assert!(
        backend.workers[0]
            .evaluations
            .first()
            .is_some_and(|e| e.retry_rung.is_some_and(|rung| rung > 0))
    );
    assert!(backend.minimum_thermo.is_empty());
    Some(displayed)
}

#[test]
#[ignore = "requires RESHIKI_XTB_EXECUTABLE pointing to an xTB-enabled ReShiki worker; about 35 seconds"]
fn manual_captured_claisen_retains_the_unexpected_conformer_and_searches_its_gap() {
    let executable = PathBuf::from(
        std::env::var_os("RESHIKI_XTB_EXECUTABLE")
            .expect("set RESHIKI_XTB_EXECUTABLE to an xTB-enabled ReShiki executable"),
    );
    let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/crates/qcdata/tests/fixtures/claisen-irc.json"
    )))
    .unwrap();
    let band: qcdata::Trajectory = serde_json::from_value(fixture["neb"].clone()).unwrap();
    band.validate().unwrap();
    let frame = band.frame(0).unwrap();
    let width = 3 * band.numbers.len();
    let mut path: Vec<_> = band
        .positions_angstrom
        .chunks_exact(width)
        .zip(&band.energies_hartree)
        .map(|(positions, &energy)| ts::Minimum {
            positions: positions.iter().map(|x| x / ANGSTROM_PER_BOHR).collect(),
            energy,
        })
        .collect();
    let cancel = Cancel::default();
    let watchdog_cancel = cancel.clone();
    let (stop_watchdog, stopped) = std_mpsc::channel::<()>();
    let watchdog = thread::spawn(move || {
        if matches!(
            stopped.recv_timeout(Duration::from_secs(180)),
            Err(std_mpsc::RecvTimeoutError::Timeout)
        ) {
            watchdog_cancel.cancel();
        }
    });
    let limits = Limits {
        compute: Duration::from_secs(30),
        ..Limits::default()
    };
    let (worker, engine, _) = Worker::start(
        executable,
        Open {
            numbers: band.numbers.clone(),
            positions: frame.positions_angstrom.clone(),
            units: Units::Angstrom,
            charge: band.charge,
            uhf: Some(band.multiplicity - 1),
            method: reshiki_xtb_worker::protocol::Method::Gfn2,
            conventions: Conventions::Axtb,
            solvent: None,
            scf: Default::default(),
            gfnff: None,
            threads: 1,
            heap_bytes: limits.heap_bytes,
            mlip: None,
        },
        limits,
        cancel.clone(),
    )
    .unwrap();
    let mut workers = vec![worker];
    let started = Instant::now();
    for point in &mut path {
        point.energy = workers[0]
            .evaluate(
                &point.positions,
                &mut vec![0.; width],
                reshiki_optimize::Accuracy::Normal,
            )
            .unwrap();
    }
    let options = ts::TsOptions {
        images: path.len(),
        optimize_endpoints: false,
        preserve_endpoint_identity: true,
        ..ts::TsOptions::default()
    };
    let search = ts::Search {
        numbers: &band.numbers,
        masses_amu: &band.masses_amu,
        reactant: &path[0].positions,
        product: &path[path.len() - 1].positions,
        options: &options,
    };
    let tx: Arc<Progress> = Arc::new(|_| ControlFlow::Continue(()));
    let initial = ts::refine_from_band(&mut workers[0], &search, &path, true, |_| {
        control(&cancel, &tx)
    })
    .unwrap();
    let checked = workers[0]
        .checked_hessian(&initial.ts.positions, &band.masses_amu)
        .and_then(|computed| {
            checked_method(computed, qcdata::XtbMethod::Gfn2Xtb)
                .map_err(|error| reshiki_optimize::EvalError::Failed(error.to_string()))
        })
        .unwrap();
    assert!(initial.saddle_converged && initial.connects);
    assert_eq!(initial.imaginary, 1);
    assert_eq!(
        imaginary_count(&checked.vibrations.as_ref().unwrap().frequencies_cm1),
        1
    );
    let mut initial_residuals = Vec::new();
    for (label, minimum) in [
        ("requested reactant", &initial.reactant),
        ("requested product", &initial.product),
        ("IRC +mode end", &initial.irc.as_ref().unwrap()[0].end),
        ("IRC -mode end", &initial.irc.as_ref().unwrap()[1].end),
    ] {
        let spectrum = workers[0]
            .checked_hessian(&minimum.positions, &band.masses_amu)
            .unwrap();
        let mut gradient = vec![0.; width];
        workers[0]
            .evaluate(
                &minimum.positions,
                &mut gradient,
                reshiki_optimize::Accuracy::Normal,
            )
            .unwrap();
        let residual =
            discovery::minimum_residual_rmsd(&band.numbers, minimum, &gradient, &spectrum.hessian)
                .unwrap();
        let measurement = serde_json::json!({
            "label": label,
            "energy_hartree": minimum.energy,
            "gradient_norm": gradient.iter().map(|value| value * value).sum::<f64>().sqrt(),
            "newton_residual_rmsd_bohr": residual,
        });
        eprintln!("initial minimum residual: {measurement}");
        initial_residuals.push(measurement);
    }
    let analysis = Analysis {
        checked: Ok(Arc::new(checked)),
        trace: SearchTrace::default(),
        evaluations: Vec::new(),
        seconds: started.elapsed().as_secs_f64(),
    };
    let mut backend = Native {
        single_arrow: false,
        references: Default::default(),
        workers: &mut workers,
        frame: &frame,
        numbers: &band.numbers,
        masses: &band.masses_amu,
        method: qcdata::XtbMethod::Gfn2Xtb,
        images: path.len(),
        cancel: &cancel,
        tx: &tx,
        free: false,
        minimum_thermo: Vec::new(),
    };
    let found = discovery::discover(
        &band.numbers,
        (initial, analysis),
        &discovery::Options {
            max_searches: 2,
            ..discovery::Options::default()
        },
        &mut backend,
    )
    .unwrap();
    assert!(
        found.complete(),
        "{:?}; {:?}",
        found.gaps,
        found.diagnostics
    );
    assert!(!found.cancelled && found.error.is_none());
    assert_eq!(found.order, [0, 2, 1]);
    assert_eq!(found.minima.len(), 3);
    assert_eq!(found.edges.len(), 2);
    assert_eq!(found.attempts.len(), 2);

    let mut minima = Vec::new();
    for (id, minimum) in found.minima.iter().enumerate() {
        let checked = backend.workers[0]
            .checked_hessian(&minimum.positions, &band.masses_amu)
            .unwrap();
        let checked = checked_method(checked, qcdata::XtbMethod::Gfn2Xtb).unwrap();
        let frequencies = &checked.vibrations.as_ref().unwrap().frequencies_cm1;
        assert!(frequencies.iter().all(|&frequency| frequency > 0.));
        minima.push(serde_json::json!({
            "id": id,
            "energy_hartree": minimum.energy,
            "positions_bohr": minimum.positions,
            "frequencies_cm1": frequencies,
            "mapped_bonds": ts::bonds(&band.numbers, &minimum.positions).unwrap(),
        }));
    }
    let mut edges = Vec::new();
    for edge in &found.edges {
        let attempt = &found.attempts[edge.attempt];
        let report = &attempt.report;
        let checked = attempt.verification.checked.as_ref().unwrap();
        let frequencies = &checked.vibrations.as_ref().unwrap().frequencies_cm1;
        assert!(report.saddle_converged && report.connects);
        assert_eq!(report.imaginary, 1);
        assert_eq!(imaginary_count(frequencies), 1);
        assert!(report.irc.as_ref().unwrap().iter().all(|b| b.completed()));
        edges.push(serde_json::json!({
            "reactant": edge.reactant,
            "product": edge.product,
            "saddle_energy_hartree": report.ts.energy,
            "positions_bohr": report.ts.positions,
            "worker_frequencies_cm1": frequencies,
            "forward_barrier_kcal_mol": report.forward_barrier_kcal(),
            "reverse_barrier_kcal_mol": report.reverse_barrier_kcal(),
        }));
    }
    assert_eq!(minima[0]["mapped_bonds"], minima[2]["mapped_bonds"]);
    assert_ne!(minima[2]["mapped_bonds"], minima[1]["mapped_bonds"]);
    let evidence = serde_json::json!({
        "fixture": "crates/qcdata/tests/fixtures/claisen-irc.json",
        "method": "GFN2-xTB",
        "conventions": "axtb",
        "engine": engine,
        "numbers": band.numbers,
        "masses_amu": band.masses_amu,
        "route": found.order,
        "complete": found.complete(),
        "initial_minimum_residuals": initial_residuals,
        "minima": minima,
        "edges": edges,
        "elapsed_seconds": started.elapsed().as_secs_f64(),
    });
    let json = serde_json::to_string_pretty(&evidence).unwrap();
    println!("{json}");
    if let Some(destination) = std::env::var_os("RESHIKI_DISCOVERY_EVIDENCE") {
        std::fs::write(destination, json).unwrap();
    }
    drop(stop_watchdog);
    watchdog.join().unwrap();
}
