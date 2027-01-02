//! Deterministic TS CLI report checks; these never start an xTB process.

use super::{finish, output::Summary, worker};
use crate::cli::args::Ts;
use crate::qcdata::SolventModel::{Alpb, Gbsa};
use reshiki_optimize::ts::{IrcBranch, IrcReason, Minimum, Reached, TsReport};
use reshiki_xtb_worker::{
    client::Error,
    protocol::{Engine, Method, Units},
};

#[test]
fn trace_requires_an_explicit_value() {
    for value in [
        None,
        Some(""),
        Some("0"),
        Some("false"),
        Some("TRUE"),
        Some(" 1"),
    ] {
        assert!(!super::trace_enabled(value), "{value:?}");
    }
    for value in ["1", "true"] {
        assert!(super::trace_enabled(Some(value)), "{value}");
    }
}

#[test]
fn trace_distinguishes_climbing_image_from_a_higher_endpoint() {
    use reshiki_optimize::ts::Event;

    let mut progress = super::Progress {
        trace: true,
        ..Default::default()
    };
    let mut output = Vec::new();
    for climbing in [None, Some(2)] {
        let _ = progress.show(
            Event::Neb {
                iteration: 0,
                energies: &[5., 1., 3., 2., 0.],
                climbing,
                max_force: 0.,
                finished: false,
            },
            &mut output,
        );
    }
    let output = String::from_utf8(output).unwrap();
    let mut lines = output.lines();
    let pending = lines.next().unwrap();
    assert!(
        pending.contains("band_peak_energy=5.000000000000 climbing_image_energy=pending"),
        "{pending}"
    );
    let climbing = lines.next().unwrap();
    assert!(
        climbing.contains("band_peak_energy=5.000000000000 climbing_image_energy=3.000000000000"),
        "{climbing}"
    );
}

#[test]
fn failed_neb_writes_the_interrupted_band_and_report() {
    use crate::cli::host::CliError;
    use reshiki_optimize::{Accuracy, EvalError, Potential, ts};
    use std::ops::ControlFlow;

    struct Surface {
        fail: bool,
        evaluations: usize,
    }

    impl Potential for Surface {
        fn evaluate(
            &mut self,
            _: &[f64],
            gradient: &mut [f64],
            _: Accuracy,
        ) -> Result<f64, EvalError> {
            if self.fail {
                return Err(EvalError::Scf("SCF retries exhausted".into()));
            }
            gradient.fill(0.);
            self.evaluations += 1;
            Ok(-1.)
        }

        fn electronic_temperature_k(&self, _: &[f64], _: f64) -> Option<f64> {
            Some(if self.evaluations > 2 { 1000. } else { 300. })
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let mut command = command(directory.path());
    command.solvent = Some((Gbsa, "water"));
    let mut partial = super::output::PartialRun::default();
    partial.numbers = vec![1, 1];
    let search = ts::Search {
        numbers: &[1, 1],
        masses_amu: &[1., 1.],
        reactant: &[0., 0., 0., 0., 0., 1.4],
        product: &[0., 0., 0., 0., 0., 1.8],
        options: &ts::TsOptions {
            images: 5,
            optimize_endpoints: false,
            ..Default::default()
        },
    };
    let error = ts::search(
        &mut [
            Surface {
                fail: false,
                evaluations: 0,
            },
            Surface {
                fail: true,
                evaluations: 0,
            },
        ],
        &search,
        |event| {
            partial.observe(event, true);
            ControlFlow::Continue(())
        },
    )
    .unwrap_err();
    let CliError::Failed(reason) = partial.search_error(&command, error) else {
        panic!("expected a nonzero CLI result");
    };
    partial.write_failure(&command, &reason).unwrap();

    let out = command.out_dir.as_ref().unwrap();
    let report = std::fs::read_to_string(out.join("report.json")).unwrap();
    assert_eq!(
        std::fs::read_to_string(command.json.as_ref().unwrap()).unwrap(),
        report
    );
    let report: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert_eq!(report["status"], "failed");
    assert_eq!(
        report["settings"]["solvent"],
        serde_json::to_value(command.solvent().unwrap()).unwrap()
    );
    assert_eq!(report["stage"], "neb");
    assert_eq!(report["image_index"], 2);
    assert_eq!(report["neb"]["iteration"], 0);
    assert_eq!(
        report["endpoints_relaxed"],
        serde_json::json!([false, false])
    );
    assert_eq!(
        report["failure_reason"],
        "NEB image 2: SCF failure: SCF retries exhausted"
    );
    assert_eq!(
        report["path_energies_eh"],
        serde_json::json!([-1., null, -1., null, -1.])
    );
    assert_eq!(
        report["path_electronic_temperatures_k"],
        serde_json::json!([300., null, 1000., null, 300.])
    );
    for name in ["reactant.xyz", "product.xyz"] {
        assert_eq!(
            std::fs::read_to_string(out.join(name))
                .unwrap()
                .lines()
                .count(),
            4
        );
    }
    let band = std::fs::read_to_string(out.join("path.xyz")).unwrap();
    assert_eq!(band.lines().count(), 20);
    assert!(band.lines().nth(1).unwrap().contains("etemp=300K"));
    assert!(band.lines().nth(9).unwrap().contains("etemp=1000K"));
    assert_eq!(
        band.lines().nth(5),
        Some("image 2 method=gfn2 verification=failed gbsa=water")
    );
    assert!(!out.join("ts.xyz").exists());
}

#[test]
fn collapsed_endpoints_write_both_geometries_and_the_cli_hint() {
    use crate::cli::host::CliError;
    use reshiki_optimize::{Accuracy, EvalError, Potential, ts};
    use std::ops::ControlFlow;

    struct Well;

    impl Potential for Well {
        fn evaluate(
            &mut self,
            positions: &[f64],
            gradient: &mut [f64],
            _: Accuracy,
        ) -> Result<f64, EvalError> {
            // The two atoms remain on the z axis and relax to the same bond length.
            let displacement = positions[5] - positions[2] - 1.2;
            gradient.fill(0.);
            gradient[2] = -displacement;
            gradient[5] = displacement;
            Ok(0.5 * displacement * displacement)
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let mut command = command(directory.path());
    let mut partial = super::output::PartialRun::default();
    partial.numbers = vec![1, 1];
    let error = ts::search(
        &mut [Well],
        &ts::Search {
            numbers: &[1, 1],
            masses_amu: &[1., 1.],
            reactant: &[0., 0., 0., 0., 0., 1.9],
            product: &[0., 0., 0., 0., 0., 1.2],
            options: &ts::TsOptions::default(),
        },
        |event| {
            partial.observe(event, true);
            ControlFlow::Continue(())
        },
    )
    .unwrap_err();
    let CliError::Failed(reason) = partial.search_error(&command, error.clone()) else {
        panic!("expected a nonzero CLI result");
    };
    partial.write_failure(&command, &reason).unwrap();

    let out = command.out_dir.as_ref().unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["stage"], "endpoints");
    assert_eq!(report["failure_reason"], reason);
    assert!(reason.contains("Reactant relaxation formed bond 1-2"));
    assert!(reason.contains("Try --keep-endpoints"));
    assert!(!out.join("path.xyz").exists());
    assert!(out.join("reactant.xyz").is_file());
    assert!(out.join("product.xyz").is_file());

    command.method = Method::Gxtb;
    let CliError::Failed(reason) = partial.search_error(&command, error) else {
        panic!("expected a nonzero CLI result");
    };
    assert!(reason.contains("Try a different starting complex"));
    assert!(!reason.contains("--keep-endpoints"));
}

#[test]
fn force_exception_trace_preserves_both_ratios() {
    use reshiki_optimize::ts::Event;

    let mut progress = super::Progress {
        trace: true,
        ..Default::default()
    };
    let mut output = Vec::new();
    let _ = progress.show(
        Event::SaddleTrial {
            energy: 0.0,
            max_gradient: 0.0,
            rms_gradient: 0.0,
            length: 0.0028,
            ratio: 0.988862,
            energy_ratio: -3.975,
            force_ratio: 0.988862,
            decision: "accept: projected force",
        },
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert!(
        output.contains("energy_ratio=-3.975000 force_ratio=0.988862"),
        "{output}"
    );
}

fn point(energy: f64, distance: f64) -> Minimum {
    Minimum {
        energy,
        positions: vec![0., 0., 0., 0., 0., distance],
    }
}

fn report() -> TsReport {
    let reactant = point(-3., 2.);
    let product = point(-2., 4.);
    let ts = point(-1., 3.);
    TsReport {
        reactant: reactant.clone(),
        product: product.clone(),
        path: vec![reactant.clone(), ts.clone(), product.clone()],
        neb_converged: true,
        climbing_image: 1,
        ts,
        saddle_converged: true,
        saddle_reason: reshiki_optimize::ts::SaddleReason::Stationary,
        saddle_diagnostics: Vec::new(),
        frequencies_cm1: vec![-50.1],
        imaginary: 1,
        hessian: vec![0.25; 36],
        transition_mode: vec![0., 0., -1., 0., 0., 1.],
        irc: Some([
            IrcBranch {
                energies: vec![-1., -1.5, -3.],
                path: vec![point(-1.5, 2.5)],
                reason: IrcReason::Converged,
                path_length: 0.13,
                gradient_calls: 5,
                end: reactant,
                reached: Reached::Reactant,
            },
            IrcBranch {
                energies: vec![-1., -1.5, -2.],
                path: vec![point(-1.5, 3.5)],
                reason: IrcReason::Converged,
                path_length: 0.15,
                gradient_calls: 7,
                end: product,
                reached: Reached::Product,
            },
        ]),
        irc_error: None,
        connects: true,
        evaluations: 12,
        hessians: 2,
    }
}

fn command(directory: &std::path::Path) -> Ts {
    Ts {
        device: reshiki_xtb_worker::protocol::MlipDevice::Auto,
        method: Method::Gfn2,
        refine: None,
        ts: None,
        from: None,
        reactant: Some("r.xyz".into()),
        product: Some("p.xyz".into()),
        form: Vec::new(),
        break_: Vec::new(),
        charge: 0,
        charge_explicit: false,
        uhf: None,
        solvent: None,
        scf: None,
        images: 5,
        workers: 1,
        remap_hydrogens: false,
        keep_endpoints: false,
        out_dir: Some(directory.join("structures")),
        json: Some(directory.join("report.json")),
    }
}

fn summary<'a>(command: &'a Ts) -> Summary<'a> {
    Summary {
        command,
        numbers: &[6, 1],
        masses: &[12.011, 1.008],
        report: report(),
        mlip: None,
        engine: Engine {
            name: "axtb".into(),
            version: "test".into(),
            license: "test".into(),
            source: "test".into(),
            rev: "test".into(),
        },
        uhf: 1,
        worker_check: Ok(worker::HessianAnalysis {
            frequencies_cm1: vec![-50.1],
            hessian: vec![0.5; 36],
        }),
        iterations: 2,
        steps: 3,
        evaluations: 12,
        seconds: 0.,
        moving_hydrogens: Vec::new(),
        reactive_start: None,
        source_report: None,
        scf: Default::default(),
        endpoints_relaxed: [true; 2],
        path_temperatures_k: vec![Some(300.); 3],
    }
}

#[test]
fn scf_retries_in_verification_stages_withhold_the_barrier() {
    for stage in [
        None,
        Some("endpoints"),
        Some("saddle"),
        Some("frequencies"),
        Some("irc"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let command = command(directory.path());
        let mut summary = summary(&command);
        summary.scf.by_stage.insert("neb", 3);
        summary.path_temperatures_k[1] = Some(1000.);
        if let Some(stage) = stage {
            summary.scf.by_stage.insert(stage, 1);
        }
        let (success, table, stderr, json) = finish_report(&summary);
        assert_eq!(success, stage.is_none());
        assert_eq!(json["verified"], stage.is_none());
        assert_eq!(json["stage"], serde_json::json!(stage));
        assert!(json["image_index"].is_null());
        assert_eq!(json["scf_retried_evaluations"]["neb"], 3);
        if stage.is_some() {
            assert!(json["energies"]["ts"].is_null());
            assert_eq!(json["energies"]["candidate"], -1.);
        } else {
            assert_eq!(json["energies"]["ts"], -1.);
        }
        if let Some(stage) = stage {
            let reason = format!("Barrier unverified because {stage} used SCF retry settings");
            assert!(table.contains("Barrier       unavailable"));
            assert!(stderr.contains(&reason));
            assert_eq!(json["barriers"]["reason"], reason);
            assert_eq!(json["scf_retried_evaluations"][stage], 1);
            assert!(json["barriers"]["forward"].is_null());
            assert!(json["barriers"]["reverse"].is_null());
        } else {
            assert!(json["barriers"]["forward"].is_number());
            assert_eq!(
                json["path_electronic_temperatures_k"],
                serde_json::json!([300., 1000., 300.])
            );
            let xyz = std::fs::read_to_string(command.out_dir.as_ref().unwrap().join("path.xyz"))
                .unwrap();
            assert!(xyz.lines().nth(5).unwrap().contains("etemp=1000K"));
        }
    }
}

fn finish_report(summary: &Summary<'_>) -> (bool, String, String, serde_json::Value) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let success = finish(summary, &mut out, &mut err).unwrap();
    let json =
        serde_json::from_slice(&std::fs::read(summary.command.json.as_ref().unwrap()).unwrap())
            .unwrap();
    (
        success,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
        json,
    )
}

#[test]
fn reactive_start_json_preserves_units_and_one_based_pairs() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.reactive_start = Some(reshiki_optimize::ts::ReactiveStart {
        pairs: vec![(0, 1)],
        before_angstrom: vec![4.72],
        after_angstrom: vec![3.05],
        energy_change_kcal: 2.1,
    });
    let (_, _, _, json) = finish_report(&summary);
    assert_eq!(
        json["reactive_start"],
        serde_json::json!({
            "pairs": [[1, 2]],
            "before_angstrom": [4.72],
            "after_angstrom": [3.05],
            "energy_change_kcal": 2.1,
        })
    );
}

#[test]
fn gxtb_report_labels_every_calculation_and_exports_a_verified_saddle() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = command(directory.path());
    command.method = Method::Gxtb;
    let summary = summary(&command);
    let (success, table, _, json) = finish_report(&summary);
    assert!(success);
    assert!(table.starts_with("Transition state · g-xTB"), "{table}");
    assert_eq!(json["verified"], true);
    assert_eq!(json["settings"]["method"], "gxtb");
    assert_eq!(json["energies"]["method"], "gxtb");
    assert_eq!(json["barriers"]["method"], "gxtb");
    assert!(json["barriers"]["forward"].is_number());
    for method in json["methods"].as_object().unwrap().values() {
        assert_eq!(method, "gxtb");
    }
    for branch in ["plus", "minus"] {
        assert_eq!(json["irc"][branch]["method"], "gxtb");
    }
    let dir = command.out_dir.as_ref().unwrap();
    let stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("report.json")).unwrap()).unwrap();
    assert_eq!(stored, json);
    for file in [
        "reactant.xyz",
        "product.xyz",
        "ts.xyz",
        "path.xyz",
        "irc.xyz",
    ] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        assert!(
            text.lines()
                .skip(1)
                .step_by(4)
                .all(|line| line.contains("method=gxtb verification=verified")),
            "{file}: {text}"
        );
        assert!(!text.contains("Barrier"));
    }
    let hessian = std::fs::read_to_string(dir.join("ts.hess")).unwrap();
    assert!(hessian.contains("$hessian\n6\n"), "{hessian}");
    assert!(hessian.contains("5.0000000000E-01"), "{hessian}");
}

#[test]
fn automatic_output_report_can_also_be_the_json_destination() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = command(directory.path());
    command.json = Some(command.out_dir.as_ref().unwrap().join("report.json"));
    super::output::check_destinations(&command).unwrap();
    assert!(finish_report(&summary(&command)).0);
    let files: Vec<_> = std::fs::read_dir(command.out_dir.as_ref().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files.len(), 8);
}

/// The IRC as the app's Path tab keeps it, with the level and bond changes
/// `path-orbitals` reads: from the endpoints' bonds without --form or --break.
#[test]
fn out_dir_keeps_the_app_irc_path_for_path_orbitals() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = command(directory.path());
    assert!(finish_report(&summary(&command)).0);
    let dir = command.out_dir.clone().unwrap();
    let stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("irc-path.json")).unwrap()).unwrap();
    let frame = reshiki_io::qcdata::Frame {
        numbers: vec![6, 1],
        positions_angstrom: Vec::new(),
        isotopes: Vec::new(),
        masses_amu: vec![12.011, 1.008],
        charge: 0,
        multiplicity: 2,
        drawing_atoms: Vec::new(),
    };
    // The app's has_neb_band: a search whose band runs from reactant to product.
    let path = crate::path_orbitals::irc::ordered_irc(&report(), &frame, true)
        .unwrap()
        .unwrap();
    assert_eq!(stored["schema_version"], 1);
    assert_eq!(stored["verified"], true);
    assert_eq!(stored["path"], serde_json::json!(path));
    // The compact copy rounds to f32; the sidecar restores the path exactly.
    let text = std::fs::read(dir.join("irc-path.json")).unwrap();
    assert_eq!(
        crate::path_orbitals::irc::Sidecar::read(&text)
            .unwrap()
            .path,
        path
    );
    assert_eq!(
        stored["settings"],
        serde_json::json!({"method": "gfn2_xtb", "threads": 1})
    );
    // The C–H bond (2 bohr) is gone in the product (4 bohr).
    assert_eq!(stored["form"], serde_json::json!([]));
    assert_eq!(stored["break"], serde_json::json!([[1, 2]]));

    // Explicit bond changes are kept as given.
    let directory = tempfile::tempdir().unwrap();
    command = self::command(directory.path());
    command.product = None;
    command.form = vec![(1, 2)];
    assert!(finish_report(&summary(&command)).0);
    let stored: serde_json::Value = serde_json::from_slice(
        &std::fs::read(command.out_dir.unwrap().join("irc-path.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(stored["form"], serde_json::json!([[1, 2]]));
    assert_eq!(stored["break"], serde_json::json!([]));
}

#[test]
fn unverified_gxtb_candidates_never_report_or_export_a_barrier() {
    for failure in ["saddle", "imaginary", "worker", "irc"] {
        let directory = tempfile::tempdir().unwrap();
        let mut command = command(directory.path());
        command.refine = Some(Method::Gxtb);
        command.ts = Some("ts.xyz".into());
        let mut summary = summary(&command);
        match failure {
            "saddle" => summary.report.saddle_converged = false,
            "imaginary" => summary.report.imaginary = 2,
            "worker" => summary.worker_check = Err("SCF failed".into()),
            "irc" => summary.report.connects = false,
            _ => unreachable!(),
        }
        let (success, table, stderr, json) = finish_report(&summary);
        assert!(!success, "{failure}");
        assert!(!stderr.contains("--images"), "{stderr}");
        let barrier = table
            .lines()
            .find(|line| line.starts_with("Barrier"))
            .unwrap();
        assert_eq!(
            barrier,
            "Barrier       unavailable · g-xTB candidate is unverified"
        );
        assert_eq!(json["barriers"]["method"], "gxtb");
        assert_eq!(json["barriers"]["verified"], false);
        assert!(json["barriers"]["forward"].is_null());
        assert!(json["barriers"]["reverse"].is_null());
        assert_eq!(json["operation"], "refine");
        assert_eq!(json["neb"]["performed"], false);
        for file in [
            "reactant.xyz",
            "product.xyz",
            "candidate.xyz",
            "path.xyz",
            "candidate-irc.xyz",
        ] {
            let text =
                std::fs::read_to_string(command.out_dir.as_ref().unwrap().join(file)).unwrap();
            assert!(
                text.contains("method=gxtb verification=unverified-candidate"),
                "{failure}/{file}"
            );
            assert!(!text.contains("Barrier"));
        }
    }
}

#[test]
fn saddle_failure_precedes_scf_retry_context() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.report.saddle_converged = false;
    summary.report.saddle_reason = reshiki_optimize::ts::SaddleReason::EnergyCeiling;
    summary.report.irc = None;
    summary.report.connects = false;
    summary.scf.by_stage.insert("frequencies", 1);
    let (success, table, stderr, json) = finish_report(&summary);
    assert!(!success);
    assert_eq!(
        stderr.lines().next(),
        Some(
            "reshiki: saddle refinement did not converge (energy ceiling exhausted) · try a finer band with --images 11"
        )
    );
    assert!(stderr.contains("Barrier unverified because frequencies used SCF retry settings"));
    assert!(table.contains("Barrier       unavailable · GFN2-xTB candidate is unverified"));
    assert_eq!(json["stage"], "saddle");
}

#[test]
fn disconnected_irc_precedes_scf_retry_context() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.report.connects = false;
    summary.scf.by_stage.insert("frequencies", 1);
    let (success, _, stderr, json) = finish_report(&summary);
    assert!(!success);
    assert_eq!(
        stderr.lines().next(),
        Some("reshiki: IRC did not connect the reactant and product")
    );
    assert_eq!(json["stage"], "irc");
}

#[test]
fn unverified_refinement_exports_only_a_named_candidate() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.report.saddle_converged = false;
    summary.report.saddle_reason = reshiki_optimize::ts::SaddleReason::EnergyCeiling;
    summary.report.irc = None;
    summary.report.connects = false;
    let (success, table, _, json) = finish_report(&summary);
    assert!(!success);
    let dir = command.out_dir.as_ref().unwrap();
    assert!(!dir.join("ts.xyz").exists());
    assert!(!dir.join("ts.hess").exists());
    assert!(!dir.join("irc.xyz").exists());
    let candidate = std::fs::read_to_string(dir.join("candidate.xyz")).unwrap();
    assert!(candidate.contains("Unverified candidate"));
    let hessian = std::fs::read_to_string(dir.join("candidate.hess")).unwrap();
    assert!(hessian.contains("5.0000000000E-01"), "{hessian}");
    assert!(
        table.starts_with("Unverified candidate · GFN2-xTB"),
        "{table}"
    );
    assert!(json["energies"]["ts"].is_null());
    assert_eq!(json["energies"]["candidate"], -1.);
    assert!(json["structures"]["ts"].is_null());
    assert_eq!(
        json["structures"]["candidate"],
        serde_json::json!(summary.report.ts.positions)
    );
}

#[test]
fn invalid_saddle_keeps_the_highest_interior_band_image_without_frequencies() {
    use super::{CliError, output::PartialRun};
    use reshiki_optimize::ts::{Event, Stage, TsError};

    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let positions = (2..=6)
        .map(|distance| point(0., f64::from(distance)).positions)
        .collect::<Vec<_>>();
    let mut partial = PartialRun::default();
    partial.numbers = vec![6, 1];
    partial.observe(
        Event::Band {
            iteration: 3,
            positions: &positions,
            energies: &[0.04, 0., 0.03, 0., -0.05],
            electronic_temperatures_k: &[None; 5],
        },
        true,
    );
    partial.observe(Event::Stage(Stage::Saddle), true);
    let error = TsError::InvalidSaddle("atoms 5 and 6 are 0.164 Å apart".into());
    let CliError::Failed(reason) = partial.search_error(&command, error) else {
        panic!("expected a saved failure");
    };
    partial.write_failure(&command, &reason).unwrap();
    let dir = command.out_dir.as_ref().unwrap();
    let text = std::fs::read_to_string(dir.join("candidate.xyz")).unwrap();
    assert!(text.contains("Highest interior NEB image 3"));
    assert!(text.contains("verification=path-seed"));
    assert!(dir.join("path.xyz").exists());
    assert!(!dir.join("ts.xyz").exists());
    assert!(!dir.join("ts.hess").exists());
    assert!(!dir.join("candidate.hess").exists());
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("report.json")).unwrap()).unwrap();
    assert_eq!(json["stage"], "saddle");
    assert_eq!(json["failure_reason"], reason);
    assert_eq!(json["verified"], false);
    assert_eq!(json["candidate"]["image"], 3);
    assert_eq!(json["candidate"]["energy_eh"], 0.03);
    assert!(json["frequencies_cm1"].is_null());

    let mut json_only = self::command(directory.path());
    json_only.out_dir = None;
    json_only.json = Some(directory.path().join("only.json"));
    partial.write_failure(&json_only, &reason).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(json_only.json.unwrap()).unwrap()).unwrap();
    assert_eq!(json["candidate"]["numbers"], serde_json::json!([6, 1]));
    assert_eq!(
        json["candidate"]["positions_bohr"],
        serde_json::json!(positions[2])
    );
}

#[test]
fn failed_saddle_hides_the_barrier_and_suggests_a_finer_band() {
    for (method, label, images, converged, worker_failed, hint) in [
        (Method::Gfn2, "GFN2-xTB", 15, true, false, Some(21)),
        (Method::Gxtb, "g-xTB", 15, true, false, Some(21)),
        (Method::Gfn2, "GFN2-xTB", 22, true, false, Some(24)),
        (Method::Gfn2, "GFN2-xTB", 24, true, false, None),
        (Method::Gfn2, "GFN2-xTB", 15, false, false, None),
        (Method::Gfn2, "GFN2-xTB", 15, true, true, None),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let mut command = command(directory.path());
        command.method = method;
        command.images = images;
        let mut summary = summary(&command);
        summary.report.neb_converged = converged;
        summary.report.saddle_converged = false;
        summary.report.saddle_reason = reshiki_optimize::ts::SaddleReason::HessianBudgetExhausted;
        summary.report.irc = None;
        summary.report.connects = false;
        if worker_failed {
            summary.worker_check = Err("SCF failed".into());
        }

        let (success, table, stderr, json) = finish_report(&summary);
        assert!(!success);
        assert!(
            table.contains(&format!(
                "Barrier       unavailable · {label} candidate is unverified"
            )),
            "{table}"
        );
        assert_eq!(json["barriers"]["verified"], false);
        assert!(json["barriers"]["forward"].is_null());
        assert!(json["barriers"]["reverse"].is_null());
        let mut reason = if worker_failed {
            "worker check failed: SCF failed".to_owned()
        } else {
            "saddle refinement did not converge (recovery Hessian budget exhausted)".to_owned()
        };
        if let Some(finer) = hint {
            use std::fmt::Write as _;
            write!(reason, " · try a finer band with --images {finer}").unwrap();
        }
        assert_eq!(json["failure_reason"], reason);
        assert_eq!(json["barriers"]["reason"], reason);
        assert_eq!(stderr, format!("reshiki: {reason}\n"));
    }
}

fn from_command(dir: &std::path::Path) -> Ts {
    let mut command = command(dir);
    command.reactant = None;
    command.product = None;
    command.refine = Some(Method::Gxtb);
    command.from = Some(dir.join("structures"));
    command.out_dir = Some(dir.join("refined"));
    command.json = None;
    command
}

#[test]
fn connected_early_stopped_traces_explain_the_separate_endpoint_relaxation() {
    for (reasons, steps, traced) in [
        (
            [IrcReason::LengthCap, IrcReason::Converged],
            [1, 1],
            "The path stopped after 1 step on the reactant side.",
        ),
        (
            [IrcReason::Converged, IrcReason::StepSizeExhausted],
            [1, 2],
            "The path stopped after 2 steps on the product side.",
        ),
        (
            [IrcReason::StepBudget, IrcReason::LengthCap],
            [1, 2],
            "The path was followed for 1 step on the reactant side and 2 steps on the product side.",
        ),
        (
            [IrcReason::LengthCap; 2],
            [1, 1],
            "The path was followed for 1 step in each direction.",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let command = command(directory.path());
        let mut summary = summary(&command);
        for ((branch, reason), steps) in summary
            .report
            .irc
            .as_mut()
            .unwrap()
            .iter_mut()
            .zip(reasons)
            .zip(steps)
        {
            branch.reason = reason;
            branch.path = vec![branch.path[0].clone(); steps];
        }
        let (success, table, stderr, json) = finish_report(&summary);
        assert!(success, "{table}\n{stderr}");
        assert!(stderr.is_empty(), "{stderr}");
        let expected = format!(
            "IRC           connects reactant and product · {traced} Both ends were then relaxed to the nearest minimum."
        );
        assert_eq!(
            table.lines().find(|line| line.starts_with("IRC ")),
            Some(expected.as_str())
        );
        assert_eq!(json["connects"], true);
        assert_eq!(json["verified"], true);
        for ((mode, reason), steps) in ["plus", "minus"].into_iter().zip(reasons).zip(steps) {
            assert_eq!(
                json["irc"][mode]["completed"],
                reason == IrcReason::Converged
            );
            assert_eq!(json["irc"][mode]["stop_reason"], reason.to_string());
            assert_eq!(json["irc"][mode]["steps"], steps);
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let (success, table, _, _) = finish_report(&summary(&command));
    assert!(success);
    assert_eq!(
        table.lines().find(|line| line.starts_with("IRC ")),
        Some("IRC           connects reactant and product")
    );
}

#[test]
fn disconnected_early_stopped_traces_also_explain_the_endpoint_relaxation() {
    use Reached::{Other, Product, Reactant};

    for (endpoints, direction) in [
        ([Reactant, Reactant], "negative"),
        ([Product, Product], "positive"),
        ([Other, Other], "negative"),
        ([Other, Reactant], "positive"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let command = command(directory.path());
        let mut summary = summary(&command);
        summary.report.connects = false;
        let branches = summary.report.irc.as_mut().unwrap();
        branches[0].reason = IrcReason::LengthCap;
        for (branch, endpoint) in branches.iter_mut().zip(endpoints) {
            branch.reached = endpoint;
        }
        let (success, table, stderr, json) = finish_report(&summary);
        assert!(!success, "{table}");
        assert!(stderr.contains("IRC did not connect the reactant and product"));
        let irc = table.lines().find(|line| line.starts_with("IRC ")).unwrap();
        assert!(irc.starts_with("IRC           +mode reaches "), "{irc}");
        assert!(
            irc.ends_with(&format!(
                "The path stopped after 1 step in the {direction} direction. Both ends were then relaxed to the nearest minimum."
            )),
            "{irc}"
        );
        assert_eq!(json["connects"], false);
        assert_eq!(json["irc"]["plus"]["completed"], false);
        assert_eq!(json["irc"]["minus"]["completed"], true);
    }
}

#[test]
fn from_requires_verified_gfn2_provenance_and_preserves_the_source() {
    let directory = tempfile::tempdir().unwrap();
    let original = command(directory.path());
    let mut original_summary = summary(&original);
    // A short trace can still connect after relaxation: completed is diagnostic.
    original_summary.report.irc.as_mut().unwrap()[0].reason = IrcReason::LengthCap;
    let (_, table, _, original_json) = finish_report(&original_summary);
    assert_eq!(
        table.lines().find(|line| line.starts_with("IRC ")),
        Some(
            "IRC           connects reactant and product · The path stopped after 1 step on the reactant side. Both ends were then relaxed to the nearest minimum."
        )
    );
    for (mode, reason, calls, length, converged) in [
        ("plus", "length cap", 5, 0.13, false),
        ("minus", "converged", 7, 0.15, true),
    ] {
        let branch = &original_json["irc"][mode];
        assert_eq!(branch["completed"], converged);
        assert_eq!(branch["stop_reason"], reason);
        assert_eq!(branch["gradient_calls"], calls);
        assert_eq!(branch["path_length_sqrt_amu_bohr"], length);
        assert_eq!(branch["steps"], 1);
    }
    let dir = original.out_dir.as_ref().unwrap();
    let source_ts = std::fs::read(dir.join("ts.xyz")).unwrap();
    let mut refine = from_command(directory.path());
    let source = super::source::load(&mut refine)
        .unwrap()
        .unwrap()
        .report
        .unwrap();
    assert_eq!(source, original_json);
    assert_eq!(refine.charge, original.charge);
    assert_eq!(refine.uhf, Some(1));
    assert!(refine.ts.is_none());
    super::output::check_destinations(&refine).unwrap();

    let mut refined = summary(&refine);
    refined.source_report = Some(&source);
    refined.report.saddle_converged = false;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert!(!finish(&refined, &mut out, &mut err).unwrap());
    let table = String::from_utf8(out).unwrap();
    assert!(table.starts_with("Retained GFN2-xTB · forward"), "{table}");
    assert!(
        table.lines().next().unwrap().ends_with("IRC connects reactant and product · The path stopped after 1 step on the reactant side. Both ends were then relaxed to the nearest minimum."),
        "{table}"
    );
    assert!(table.contains("Barrier       unavailable"), "{table}");
    assert_eq!(std::fs::read(dir.join("ts.xyz")).unwrap(), source_ts);
    let retained: serde_json::Value = serde_json::from_slice(
        &std::fs::read(refine.out_dir.as_ref().unwrap().join("report.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(retained["source_result"], original_json);
    let mut older = original_json;
    for mode in ["plus", "minus"] {
        older["irc"][mode].as_object_mut().unwrap().remove("steps");
    }
    let mut old_line = Vec::new();
    super::output::write_retained(&older, &refine, &mut old_line).unwrap();
    assert_eq!(
        String::from_utf8(old_line).unwrap().trim_end(),
        table.lines().next().unwrap()
    );

    let mut clobber = from_command(directory.path());
    clobber.out_dir = Some(dir.clone());
    assert!(
        super::output::check_destinations(&clobber)
            .unwrap_err()
            .contains("already exists")
    );
}

#[test]
fn solvent_is_reported_inherited_by_refinement_and_must_agree() {
    let directory = tempfile::tempdir().unwrap();
    let mut original = command(directory.path());
    original.solvent = Some((Alpb, "water"));
    let (_, table, _, json) = finish_report(&summary(&original));
    assert!(
        table.starts_with("Transition state · GFN2-xTB · water · "),
        "{table}"
    );
    assert_eq!(
        json["settings"]["solvent"],
        serde_json::json!({"model": "alpb", "name": "water", "state": "gsolv"})
    );
    let mut retained = Vec::new();
    super::output::write_retained(&json, &original, &mut retained).unwrap();
    let retained = String::from_utf8(retained).unwrap();
    assert!(
        retained.starts_with("Retained GFN2-xTB · water · forward"),
        "{retained}"
    );
    // path-orbitals computes the path's orbitals in the solvent the app stores.
    let sidecar = |dir: &std::path::Path| {
        crate::path_orbitals::irc::Sidecar::read(&std::fs::read(dir.join("irc-path.json")).unwrap())
            .unwrap()
            .settings
            .solvent
    };
    assert_eq!(
        sidecar(original.out_dir.as_ref().unwrap()),
        Some(reshiki_xtb_jobs::method::alpb(
            crate::qcdata::XtbMethod::Gfn2Xtb,
            "water"
        ))
    );
    let mut refine = from_command(directory.path());
    super::source::load(&mut refine).unwrap();
    assert_eq!(refine.solvent, Some((Alpb, "water")));
    refine.json = Some(directory.path().join("refined.json"));
    finish_report(&summary(&refine));
    assert_eq!(
        sidecar(refine.out_dir.as_ref().unwrap()),
        Some(reshiki_xtb_jobs::method::alpb(
            crate::qcdata::XtbMethod::GXtb,
            "water"
        ))
    );
    // The g-xTB refinement adds the GFN2-xTB solvation energy, as the app does.
    assert_eq!(
        refine.solvent().unwrap().correction,
        Some(crate::qcdata::SolventCorrection::Gfn2)
    );
    let mut other = from_command(directory.path());
    other.solvent = Some((Alpb, "methanol"));
    let error = super::source::load(&mut other).err().unwrap();
    assert_eq!(
        error,
        "--alpb disagrees with the verified source report, which ran in water"
    );
    other.solvent = Some((Gbsa, "water"));
    let error = super::source::load(&mut other).err().unwrap();
    assert!(
        error.contains("--gbsa disagrees") && error.contains("ALPB water"),
        "{error}"
    );

    let directory = tempfile::tempdir().unwrap();
    finish_report(&summary(&command(directory.path())));
    let mut solvated = from_command(directory.path());
    solvated.solvent = Some((Alpb, "water"));
    let error = super::source::load(&mut solvated).err().unwrap();
    assert!(error.ends_with("ran in the gas phase"), "{error}");
}

#[test]
fn gbsa_survives_reports_path_orbitals_and_refinement_without_changing_models() {
    let directory = tempfile::tempdir().unwrap();
    let mut original = command(directory.path());
    original.solvent = Some((Gbsa, "DMSO"));
    let (_, table, _, json) = finish_report(&summary(&original));
    assert!(
        table.starts_with("Transition state · GFN2-xTB · GBSA DMSO · "),
        "{table}"
    );
    assert_eq!(
        json["settings"]["solvent"],
        serde_json::json!({"model": "gbsa", "name": "dmso", "state": "gsolv"})
    );
    let mut wrong = from_command(directory.path());
    wrong.solvent = Some((Alpb, "DMSO"));
    let error = super::source::load(&mut wrong).err().unwrap();
    assert!(
        error.contains("--alpb disagrees") && error.contains("GBSA DMSO"),
        "{error}"
    );
    let mut refine = from_command(directory.path());
    let saved = super::source::load(&mut refine)
        .unwrap()
        .unwrap()
        .report
        .unwrap();
    assert_eq!(refine.solvent, original.solvent);
    refine.json = Some(directory.path().join("refine.json"));
    let mut refined = summary(&refine);
    refined.source_report = Some(&saved);
    let (_, table, _, json) = finish_report(&refined);
    assert!(
        table.contains("Retained GFN2-xTB · GBSA DMSO · "),
        "{table}"
    );
    assert!(table.contains("g-xTB · GBSA DMSO · "), "{table}");
    assert_eq!(
        json["settings"]["solvent"],
        serde_json::json!({"model": "gbsa", "name": "dmso", "state": "gsolv", "correction": "gfn2"})
    );
    for cmd in [&original, &refine] {
        let dir = cmd.out_dir.as_ref().unwrap();
        let xyz = std::fs::read_to_string(dir.join("ts.xyz")).unwrap();
        assert!(xyz.lines().nth(1).unwrap().contains("gbsa=dmso"));
        let file = dir.join("irc-path.json");
        let sidecar =
            crate::path_orbitals::irc::Sidecar::read(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(sidecar.settings.solvent, cmd.solvent());
    }
}

#[test]
fn from_rejects_legacy_unverified_mixed_method_and_modified_geometry_sources() {
    for failure in [
        "legacy",
        "gxtb",
        "worker",
        "irc",
        "mixed-method",
        "energy-method",
        "barrier-method",
        "structure-method",
        "branch-method",
        "barrier-energy",
        "missing-null-proof",
        "gbsa-correction",
        "gbsa-state",
        "unlisted-solvent",
        "missing-solvent",
        "scalar-report",
        "geometry",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let command = command(directory.path());
        let (_, _, _, mut json) = finish_report(&summary(&command));
        let dir = command.out_dir.as_ref().unwrap();
        match failure {
            "legacy" => {
                json.as_object_mut().unwrap().remove("schema_version");
            }
            "gxtb" => json["settings"]["method"] = "gxtb".into(),
            "worker" => json["worker_imaginary_count"] = 0.into(),
            "irc" => json["irc"]["minus"]["reached"] = "Reactant".into(),
            "mixed-method" => json["methods"]["irc"] = "gxtb".into(),
            "energy-method" => json["energies"]["method"] = "gxtb".into(),
            "barrier-method" => json["barriers"]["method"] = "gxtb".into(),
            "structure-method" => json["structures"]["method"] = "gxtb".into(),
            "branch-method" => json["irc"]["plus"]["method"] = "gxtb".into(),
            "barrier-energy" => json["barriers"]["forward"] = 1234.into(),
            "missing-null-proof" => {
                json.as_object_mut().unwrap().remove("failure_reason");
            }
            "gbsa-correction" => {
                json["settings"]["solvent"] = serde_json::json!({"model": "gbsa", "name": "water", "state": "gsolv", "correction": "gfn2"})
            }
            "gbsa-state" => {
                json["settings"]["solvent"] =
                    serde_json::json!({"model": "gbsa", "name": "water", "state": "reference"})
            }
            "unlisted-solvent" => {
                json["settings"]["solvent"] =
                    serde_json::json!({"model": "alpb", "name": "octanol", "state": "gsolv"})
            }
            "missing-solvent" => {
                json["settings"].as_object_mut().unwrap().remove("solvent");
            }
            "scalar-report" => json = "not a report".into(),
            "geometry" => {
                std::fs::write(dir.join("ts.xyz"), "2\nmodified\nC 0 0 0\nH 0 0 9\n").unwrap()
            }
            _ => unreachable!(),
        }
        std::fs::write(dir.join("report.json"), json.to_string()).unwrap();
        let error = super::source::load(&mut from_command(directory.path()))
            .err()
            .unwrap();
        assert!(error.contains("--ts TS.xyz"), "{failure}: {error}");
    }
    let directory = tempfile::tempdir().unwrap();
    let error = super::source::load(&mut from_command(directory.path()))
        .err()
        .unwrap();
    assert!(error.contains("reactant.xyz"), "{error}");
}

#[test]
fn legacy_directory_without_a_report_is_only_a_geometry_seed() {
    let directory = tempfile::tempdir().unwrap();
    let original = command(directory.path());
    finish_report(&summary(&original));
    let dir = original.out_dir.as_ref().unwrap();
    std::fs::remove_file(dir.join("report.json")).unwrap();
    let mut refine = from_command(directory.path());
    refine.charge = -1;
    refine.charge_explicit = true;
    refine.uhf = Some(2);
    assert!(
        super::source::load(&mut refine)
            .unwrap()
            .unwrap()
            .report
            .is_none()
    );
    assert_eq!(refine.charge, -1);
    assert_eq!(refine.uhf, Some(2));
    assert!(refine.ts.is_none());
    let mut refined = summary(&refine);
    // The worker's spin for the explicit charge and --uhf.
    refined.uhf = 2;
    refined.report.saddle_converged = false;
    refined.write_files().unwrap();
    let json: serde_json::Value = serde_json::from_slice(
        &std::fs::read(refine.out_dir.as_ref().unwrap().join("report.json")).unwrap(),
    )
    .unwrap();
    assert!(json["source_result"].is_null());
    assert_eq!(json["source_seed"]["geometry_only"], true);
    assert!(json["source_seed"]["method"].is_null());
    assert!(json["barriers"]["forward"].is_null());
}

#[test]
fn verified_source_charge_and_spin_cannot_be_changed() {
    let directory = tempfile::tempdir().unwrap();
    let original = command(directory.path());
    finish_report(&summary(&original));
    for (charge, uhf) in [(1, None), (0, Some(2))] {
        let mut refine = from_command(directory.path());
        refine.charge = charge;
        refine.charge_explicit = true;
        refine.uhf = uhf;
        let error = super::source::load(&mut refine).err().unwrap();
        assert!(error.contains("disagrees"), "{error}");
    }
}

#[test]
fn from_keeps_admitted_geometries_when_the_source_directory_is_replaced() {
    for verified in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let original = command(directory.path());
        let (_, _, _, report) = finish_report(&summary(&original));
        let dir = original.out_dir.as_ref().unwrap();
        if !verified {
            std::fs::remove_file(dir.join("report.json")).unwrap();
        }
        let loaded = super::source::load(&mut from_command(directory.path()))
            .unwrap()
            .unwrap();
        std::fs::rename(dir, directory.path().join("admitted")).unwrap();
        let mut replacement = command(directory.path());
        replacement.json = None;
        let mut replacement = summary(&replacement);
        for geometry in [
            &mut replacement.report.reactant,
            &mut replacement.report.product,
            &mut replacement.report.ts,
        ] {
            geometry.positions[5] += 10.;
        }
        replacement.write_files().unwrap();

        assert_eq!(loaded.report, verified.then_some(report.clone()));
        for (name, geometry) in ["reactant", "product", "ts"]
            .into_iter()
            .zip(&loaded.geometries)
        {
            assert_eq!(geometry.numbers, [6, 1]);
            let expected: Vec<f64> =
                serde_json::from_value(report["structures"][name].clone()).unwrap();
            assert!(
                super::bohr(geometry)
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-8)
            );
            let replacement = super::geometry::endpoint(&dir.join(format!("{name}.xyz"))).unwrap();
            assert_ne!(geometry.positions, replacement.positions);
        }
    }
}

#[test]
fn from_rejects_oversized_and_non_regular_reports() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path().join("structures");
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("report.json");
    let limit = reshiki_agent::ops::budget::Budgets::default().max_text_bytes;
    std::fs::File::create(&path)
        .unwrap()
        .set_len(limit as u64 + 1)
        .unwrap();
    let error = super::source::load(&mut from_command(directory.path()))
        .err()
        .unwrap();
    assert!(
        error.contains(&format!("input exceeds {limit} bytes")),
        "{error}"
    );
    assert!(error.contains("--ts TS.xyz"), "{error}");

    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let error = super::source::load(&mut from_command(directory.path()))
        .err()
        .unwrap();
    assert!(error.contains("not a regular file"), "{error}");
    assert!(error.contains("--ts TS.xyz"), "{error}");
}

pub(in crate::cli) fn worker_failure_keeps_characterized_candidate_and_files() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.worker_check = Err("SCF failed during the final Hessian".into());
    let (success, table, stderr, json) = finish_report(&summary);
    assert!(!success);
    let reason = "worker check failed: SCF failed during the final Hessian";
    assert!(
        table.starts_with("Unverified candidate · GFN2-xTB"),
        "{table}"
    );
    assert!(
        table
            .lines()
            .find(|line| line.starts_with("Imaginary"))
            .unwrap()
            .contains(reason),
        "{table}"
    );
    assert_eq!(stderr, format!("reshiki: {reason}\n"));
    assert!(json["energies"]["ts"].is_null());
    assert_eq!(json["energies"]["candidate"], -1.);
    assert_eq!(json["frequencies_cm1"], serde_json::json!([-50.1]));
    assert_eq!(json["imaginary_count"], 1);
    assert!(json["worker_frequencies_cm1"].is_null());
    assert!(json["worker_imaginary_count"].is_null());
    assert_eq!(json["worker_check_error"], reason);
    assert_eq!(json["failure_reason"], reason);
    assert_eq!(json["hessian_source"], "engine");
    assert_eq!(json["irc"]["plus"]["completed"], true);
    for name in [
        "reactant.xyz",
        "product.xyz",
        "candidate.xyz",
        "path.xyz",
        "candidate-irc.xyz",
    ] {
        let path = command.out_dir.as_ref().unwrap().join(name);
        assert!(
            !std::fs::read(&path).unwrap().is_empty(),
            "{}",
            path.display()
        );
    }
    let dir = command.out_dir.as_ref().unwrap();
    assert!(!dir.join("ts.hess").exists());
    assert!(!dir.join("ts.xyz").exists());
    assert!(!dir.join("irc.xyz").exists());
    let hessian = std::fs::read_to_string(dir.join("candidate.hess")).unwrap();
    assert!(hessian.contains("2.5000000000E-01"), "{hessian}");
}

#[test]
fn ceiling_reason_and_optional_probe_failure_reach_cli_report() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.report.saddle_converged = false;
    summary.report.saddle_reason = reshiki_optimize::ts::SaddleReason::EnergyCeiling;
    let diagnostic = "left midpoint recovery probe: SCF failure: iteration limit";
    summary.report.saddle_diagnostics.push(diagnostic.into());
    summary.report.irc = None;
    summary.report.connects = false;

    let (success, table, stderr, json) = finish_report(&summary);
    assert!(!success);
    assert!(table.contains("energy ceiling exhausted"));
    assert_eq!(json.get("reactive_start"), Some(&serde_json::Value::Null));
    assert!(stderr.contains("energy ceiling exhausted") && stderr.contains(diagnostic));
    assert_eq!(json["saddle"]["reason"], "energy ceiling exhausted");
    assert_eq!(
        json["saddle"]["diagnostics"],
        serde_json::json!([diagnostic])
    );
    assert_eq!(
        json["failure_reason"],
        "saddle refinement did not converge (energy ceiling exhausted) · try a finer band with --images 11"
    );
}

pub(in crate::cli) fn worker_count_disagreement_fails_with_diagnostics() {
    let directory = tempfile::tempdir().unwrap();
    let command = command(directory.path());
    let mut summary = summary(&command);
    summary.worker_check.as_mut().unwrap().frequencies_cm1 = vec![-49.9];
    let (success, table, stderr, json) = finish_report(&summary);
    assert!(!success);
    let reason = "engine/worker imaginary frequency counts disagree: engine 1, worker 0";
    assert!(table.contains(reason), "{table}");
    assert_eq!(stderr, format!("reshiki: {reason}\n"));
    assert_eq!(json["worker_frequencies_cm1"], serde_json::json!([-49.9]));
    assert_eq!(json["worker_imaginary_count"], 0);
    assert_eq!(json["worker_check_error"], reason);
    assert_eq!(json["failure_reason"], reason);
    assert_eq!(json["hessian_source"], "worker");
    assert_eq!(json["connects"], true);

    let directory = tempfile::tempdir().unwrap();
    let command = self::command(directory.path());
    let summary = self::summary(&command);
    let (success, _, stderr, json) = finish_report(&summary);
    assert!(success);
    assert!(stderr.is_empty());
    assert_eq!(json["worker_imaginary_count"], 1);
    assert!(json["worker_check_error"].is_null());
    assert!(json["failure_reason"].is_null());
}

#[test]
fn irc_relaxation_failure_preserves_candidate_and_trace_diagnostics() {
    for (failed_mode, index) in [("+mode", 0), ("-mode", 1)] {
        let directory = tempfile::tempdir().unwrap();
        let command = command(directory.path());
        let mut summary = summary(&command);
        let mut traces = summary.report.irc_diagnostics();
        let failed = traces[index].as_mut().unwrap();
        failed.reason = IrcReason::LengthCap;
        failed.reached = None;
        if index == 0 {
            traces[1] = None;
        }
        let message = format!("{failed_mode} relaxation reached its step limit");
        summary.report.connects = false;
        summary.report.irc = None;
        summary.report.irc_error = Some(reshiki_optimize::ts::IrcFailure {
            cause: reshiki_optimize::ts::TsError::Failed(message.clone()),
            traces,
        });
        let (success, table, stderr, json) = finish_report(&summary);
        assert!(!success);
        assert!(table.contains(&format!("failed: {message}")), "{table}");
        assert!(!table.contains("skipped"), "{table}");
        assert_eq!(stderr, format!("reshiki: IRC failed: {message}\n"));
        assert_eq!(json["irc_error"], message);
        assert_eq!(json["failure_reason"], format!("IRC failed: {message}"));
        assert!(json["energies"]["ts"].is_null());
        assert_eq!(json["energies"]["candidate"], -1.);
        assert_eq!(json["frequencies_cm1"], serde_json::json!([-50.1]));
        for (side, trace) in ["plus", "minus"].into_iter().zip(traces) {
            let branch = &json["irc"][side];
            if let Some(trace) = trace {
                assert_eq!(branch["stop_reason"], trace.reason.to_string());
                assert_eq!(branch["gradient_calls"], trace.gradient_calls);
                assert_eq!(branch["steps"], trace.steps);
                assert_eq!(branch["completed"], trace.reason == IrcReason::Converged);
                assert_eq!(branch["reached"].is_null(), trace.reached.is_none());
            } else {
                assert!(branch.is_null());
            }
        }
        assert!(!command.out_dir.as_ref().unwrap().join("irc.xyz").exists());
    }
}

pub(in crate::cli) fn worker_hessian_uses_engine_masses_and_explicit_symmetry() {
    let positions = [0., 0., 0., 0., 0., 3.];
    let masses: Vec<_> = [3_u8, 17]
        .iter()
        .map(|&z| crate::chemistry::ELEMENTS[usize::from(z)].average_mass_amu())
        .collect();
    let (requests, incoming) = std::sync::mpsc::channel();
    let (outgoing, results) = std::sync::mpsc::channel();
    let mut worker = worker::Worker::with_transport(requests, results);
    let request = std::thread::scope(|scope| {
        let capture = scope.spawn(move || {
            let request = incoming.recv().unwrap();
            outgoing
                .send(Err(Error::Unsupported(
                    "captured final Hessian request".into(),
                )))
                .unwrap();
            request
        });
        assert!(worker.check_hessian(&positions, &masses).is_err());
        capture.join().unwrap()
    });
    assert_eq!(request.positions.unwrap(), [[0., 0., 0.], [0., 0., 3.]]);
    assert!(matches!(request.units, Units::Bohr));
    let hessian = request.hessian.unwrap();
    assert_eq!(hessian.masses_amu, Some(masses));
    assert_eq!(hessian.thermo.symmetry_number, Some(1));
}
