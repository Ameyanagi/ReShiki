//! Focused deterministic checks: these never start a worker process.

use super::*;
use reshiki_optimize::ts::{IrcBranch, Minimum, Reached};

fn launch() -> Launch {
    Launch {
        frame: Arc::new(Frame {
            // Frame order deliberately differs from the drawing IDs.
            numbers: vec![8, 1, 7, 1, 1],
            positions_angstrom: vec![
                [2.8, 0., 0.],
                [-0.8, 0., 0.],
                [0., 0., 0.],
                [0.8, 0., 0.],
                [0., 0.8, 0.],
            ],
            isotopes: Vec::new(),
            masses_amu: Vec::new(),
            charge: 0,
            multiplicity: 1,
            drawing_atoms: Vec::new(),
        }),
        atoms: vec![Some(90), None, Some(20), None, Some(80)],
        baseline: "test".into(),
    }
}

fn plan(start: Side) -> TsPlan {
    TsPlan {
        start,
        start_atoms: vec![20, 90, 80],
        mapped: vec![1, 2],
        mapped_hydrogens: vec![],
        dihydrogen: None,
        form: vec![(90, 80)],
        break_: vec![(20, 90)],
        hydrogen_moves: vec![(20, 90)],
        shape: (1, 1),
        drawn_charges: (0, 0),
        atoms: 5,
    }
}

#[test]
fn find_transition_state_uses_retries_at_the_selected_level() {
    let level = Level {
        method: qcdata::XtbMethod::GXtb,
        solvent: Some("water"),
    };
    let open = worker_open(&launch().frame, level, Limits::default());
    assert_eq!(open.method, reshiki_xtb_worker::protocol::Method::Gxtb);
    assert_eq!(open.solvent.as_ref().unwrap().name, "water");
    assert!(!open.scf.retries.is_empty());
    let error = failed(ts::TsError::Image {
        index: 2,
        source: Box::new(ts::TsError::Scf("SCF retries exhausted".into())),
    });
    assert!(matches!(error, Failure::Scf(message)
        if message.contains("NEB image 2") && message.contains("Check the endpoint geometries")));
}

#[test]
fn retry_temperatures_in_the_verification_stages_make_desktop_candidates_unverified() {
    for (stage, reliable) in [
        ("neb", true),
        ("endpoints", false),
        ("saddle", false),
        ("frequencies", false),
        ("irc", false),
    ] {
        let (launch, mut done) = completion();
        done.trace.scf.by_stage.insert(stage, 1);
        let report = complete(&launch, done).unwrap();
        assert_eq!(
            super::super::view::presentation(&report.result, None).reliable(),
            reliable
        );
        assert_eq!(report.frames.len(), 3);
        assert_eq!(
            report
                .extras
                .diagnostics
                .iter()
                .any(|(name, _)| name == SCF_VERIFICATION_WARNING),
            !reliable
        );
    }
}

#[test]
fn drawing_ids_map_to_frame_order_and_hydrogen_uses_least_motion() {
    let launch = launch();
    let changes = changes(&launch, &plan(Side::Reactant), &[]).unwrap();
    assert_eq!(changes.form, [(0, 3), (0, 4)]);
    assert_eq!(changes.break_, [(0, 2), (2, 3)]);
    // H at frame index 3 is closest to the acceptor. The drawn H at 4
    // and earlier implicit H at 1 are both farther away.
    assert!(!changes.break_.contains(&(1, 2)));
    assert!(!changes.break_.contains(&(2, 4)));
    let reversed = changes.in_reaction_direction(Side::Product);
    assert_eq!(reversed.form, [(0, 2), (2, 3)]);
    assert_eq!(reversed.break_, [(0, 3), (0, 4)]);
}

#[test]
fn dihydrogen_changes_use_the_ordinary_implicit_hydrogens_on_each_product_site() {
    use reshiki::reactions::ts_plan::{DihydrogenMapping, HydrogenAssignment};

    let mut plan = plan(Side::Product);
    plan.start_atoms = vec![20, 80, 90];
    plan.mapped_hydrogens = vec![80, 100, 101];
    plan.form = vec![(100, 101)];
    plan.break_ = vec![(20, 100), (90, 101)];
    plan.hydrogen_moves.clear();
    plan.shape = (2, 1);
    plan.atoms = 7;
    plan.dihydrogen = Some(DihydrogenMapping {
        assignments: [(20, 100), (90, 101)]
            .into_iter()
            .enumerate()
            .map(|(i, (product_site, product_atom))| HydrogenAssignment {
                reactant_atom: 110 + i as u64,
                product_atom,
                product_site,
                map: 4 + i as u32,
                implicit_product: true,
            })
            .collect(),
        ambiguous: false,
    });
    let mut launch = Launch {
        frame: Arc::new(Frame {
            numbers: vec![1, 1, 7, 1, 6, 1, 1],
            positions_angstrom: vec![
                [-0.9, 0., 0.], // D on N, ineligible.
                [1.5, 1., 0.],  // Implicit H on C.
                [0., 0., 0.],   // N.
                [0., -0.9, 0.], // Explicit H on N, ineligible.
                [1.5, 0., 0.],  // C.
                [0., 0.9, 0.],  // Implicit H on N.
                [1.5, -1., 0.], // Another implicit H on C.
            ],
            isotopes: vec![2, 0, 0, 0, 0, 0, 0],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        }),
        atoms: vec![None, None, Some(20), Some(80), Some(90), None, None],
        baseline: "amine".into(),
    };
    let map = changes(&launch, &plan, &[]).unwrap();
    assert_eq!(map.form, [(1, 5)]);
    assert_eq!(map.break_, [(1, 4), (2, 5)]);
    let forward = map.in_reaction_direction(plan.start);
    assert_eq!(forward.form, [(1, 4), (2, 5)]);
    assert_eq!(forward.break_, [(1, 5)]);

    launch.atoms[5] = Some(81);
    assert!(
        matches!(changes(&launch, &plan, &[]), Err(Failure::Other(reason)) if reason.contains("no available bonded hydrogen"))
    );
}

#[test]
fn repeated_hydrogen_moves_use_distinct_donor_bonded_hydrogens() {
    let mut plan = plan(Side::Reactant);
    plan.hydrogen_moves.push((20, 90));
    let changes = changes(&launch(), &plan, &[]).unwrap();
    assert!(changes.break_.contains(&(2, 3)));
    assert!(changes.break_.contains(&(1, 2)));
    assert!(!changes.break_.contains(&(2, 4)));
}

#[test]
fn explicit_mapped_hydrogen_is_not_reassigned_to_an_implicit_move() {
    let mut launch = launch();
    launch.atoms[3] = Some(70);
    let mut plan = plan(Side::Reactant);
    // The nearest H (3) already has an explicit mapped move. The inferred
    // move must choose the next-nearest donor H (4), preserving both moves.
    plan.form = vec![(90, 70)];
    plan.break_ = vec![(20, 70)];
    let changes = changes(&launch, &plan, &[]).unwrap();
    assert_eq!(changes.break_, [(2, 3), (2, 4)]);
    assert_eq!(changes.form, [(0, 3), (0, 4)]);
}

#[test]
fn keto_enol_inferred_transfer_skips_the_closest_stationary_mapped_hydrogen() {
    let (doc, arrow) = super::super::card::tests::hydrogen_transfer();
    let plan = reshiki::reactions::ts_plan::plan(&doc, arrow).unwrap();
    let id = |map| doc.atoms.iter().find(|a| a.map_num == map).unwrap().id;
    assert_eq!(plan.mapped_hydrogens, [id(5)]);
    assert_eq!(plan.hydrogen_moves, [(id(2), id(3))]);
    assert!(plan.form.is_empty() && plan.break_.is_empty());

    let launch = Launch {
        frame: Arc::new(Frame {
            numbers: vec![6, 6, 8, 6, 1, 1, 1, 1, 1, 1],
            positions_angstrom: vec![
                [2.3, -1.27, 0.],
                [0., 0., 0.],
                [1.9, 1.14, 0.],
                [1.5, 0., 0.],
                [0.3, 1., 0.], // Stationary mapped H, closest to O.
                [-0.4, -0.9, 0.4],
                [-0.45, 0.03, -0.98], // The closest eligible H.
                [1.82, -2.22, 0.],
                [2.94, -1.19, 0.88],
                [2.94, -1.19, -0.88],
            ],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        }),
        atoms: (1..=5).map(|map| Some(id(map))).chain([None; 5]).collect(),
        baseline: "test".into(),
    };
    let mut unreserved = plan.clone();
    unreserved.mapped_hydrogens.clear();
    assert_eq!(changes(&launch, &unreserved, &[]).unwrap().form, [(2, 4)]);
    let changes = changes(&launch, &plan, &[]).unwrap();
    assert_eq!(changes.form, [(2, 6)]);
    assert_eq!(changes.break_, [(1, 6)]);
}

#[test]
fn missing_atom_or_bonded_hydrogen_is_rejected_before_worker_start() {
    let mut plan = plan(Side::Reactant);
    plan.form.push((999, 20));
    assert!(
        matches!(changes(&launch(), &plan, &[]), Err(Failure::Other(message)) if message.contains("999"))
    );
    plan.form.pop();
    plan.hydrogen_moves = vec![(90, 20)];
    assert!(
        matches!(changes(&launch(), &plan, &[]), Err(Failure::Other(message)) if message.contains("no available bonded hydrogen"))
    );
}

#[test]
fn a_model_whose_bonds_differ_from_the_drawing_is_refused() {
    // N20–H80 is bonded in the model; O90 sits 2.8 Å away.
    assert!(check_drawn_bonds(&launch(), &[(20, 80)]).is_ok());
    for drawn in [&[(20, 80), (20, 90)][..], &[]] {
        assert!(matches!(
            check_drawn_bonds(&launch(), drawn),
            Err(Failure::Other(message)) if message.contains("no longer match the drawing")
        ));
    }
}

#[test]
fn worker_pool_respects_cores_and_inner_images() {
    assert_eq!(worker_count(5, 64), 3);
    assert_eq!(worker_count(15, 64), 4);
    assert_eq!(worker_count(15, 2), 2);
    assert_eq!(worker_count(24, 1), 1);
}

#[test]
fn ordered_irc_keeps_relaxed_ends_out_of_the_trace_and_neb_scaling() {
    let mut report = ts_report();
    let branches = report.irc.as_mut().unwrap();
    branches[0].path = vec![point(-1.5, 2.75), point(-2., 2.5)];
    branches[0].energies = vec![-1., -1.5, -2., -3.];
    branches[0].reason = ts::IrcReason::LengthCap;
    branches[1].path = vec![point(-1.25, 3.25)];
    branches[1].energies = vec![-1., -1.25, -2.];
    let frame = Frame {
        numbers: vec![1, 1],
        isotopes: vec![1, 2],
        masses_amu: vec![1., 4.],
        positions_angstrom: angstroms(&report.ts.positions),
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let path = ordered_irc(&report, &frame, true).unwrap().unwrap();
    assert_eq!(path.steps(), 4);
    assert_eq!(path.ts_index, 2);
    assert_eq!(path.trajectory.energies_hartree, [-2., -1.5, -1., -1.25]);
    assert_eq!(path.completed, [false, true]);
    assert_eq!(
        path.reached,
        [qcdata::IrcEndpoint::Reactant, qcdata::IrcEndpoint::Product]
    );
    assert_eq!(path.frame(path.ts_index), Some(frame));
    assert_eq!(
        path.relaxed_ends
            .as_ref()
            .unwrap()
            .each_ref()
            .map(|end| end.energy_hartree),
        [-3., -2.]
    );
    for (actual, expected) in path
        .arc_lengths_sqrt_amu_bohr
        .iter()
        .zip([-1., -0.5, 0., 0.5])
    {
        assert!((actual - expected).abs() < 1e-12);
    }
    for (actual, expected) in path
        .neb_arc_lengths_sqrt_amu_bohr
        .iter()
        .zip([-1., 0., 0.5])
    {
        assert!((actual - expected).abs() < 1e-12);
    }

    // Reversing the arbitrary mode sign must not reverse the displayed reaction.
    report.irc.as_mut().unwrap().swap(0, 1);
    assert_eq!(
        ordered_irc(&report, &path.frame(path.ts_index).unwrap(), true).unwrap(),
        Some(path)
    );
}

#[test]
fn ordered_irc_keeps_unknown_end_classes_and_handles_missing_branches() {
    let mut report = ts_report();
    let frame = Frame {
        numbers: vec![1, 1],
        isotopes: vec![],
        masses_amu: vec![1., 4.],
        positions_angstrom: angstroms(&report.ts.positions),
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    for reached in [
        [Reached::Other, Reached::Product],
        [Reached::Product, Reached::Other],
        [Reached::Other, Reached::Reactant],
        [Reached::Reactant, Reached::Other],
    ] {
        for (branch, reached) in report.irc.as_mut().unwrap().iter_mut().zip(reached) {
            branch.reached = reached;
        }
        let path = ordered_irc(&report, &frame, true).unwrap().unwrap();
        assert_ne!(path.reached[0], qcdata::IrcEndpoint::Product);
        assert_ne!(path.reached[1], qcdata::IrcEndpoint::Reactant);
        assert!(path.reached.contains(&qcdata::IrcEndpoint::Other));
    }
    report.irc = None;
    assert_eq!(ordered_irc(&report, &frame, true).unwrap(), None);
}

fn point(energy: f64, distance: f64) -> Minimum {
    Minimum {
        energy,
        positions: vec![0., 0., 0., 0., 0., distance],
    }
}

fn ts_report() -> TsReport {
    let reactant = point(-3., 2.);
    let product = point(-2., 4.);
    TsReport {
        reactant: reactant.clone(),
        product: product.clone(),
        path: vec![reactant.clone(), point(-1.1, 3.), product.clone()],
        neb_converged: true,
        climbing_image: 1,
        ts: point(-1., 3.),
        saddle_converged: true,
        saddle_reason: ts::SaddleReason::Stationary,
        saddle_diagnostics: Vec::new(),
        hessian: vec![0.25; 36],
        frequencies_cm1: vec![-60.],
        imaginary: 1,
        transition_mode: vec![0., 0., -1., 0., 0., 1.],
        irc: Some([
            IrcBranch {
                energies: vec![-1., -3.],
                path: Vec::new(),
                reason: ts::IrcReason::Converged,
                gradient_calls: 0,
                path_length: 0.,
                end: reactant,
                reached: Reached::Reactant,
            },
            IrcBranch {
                energies: vec![-1., -2.],
                path: Vec::new(),
                reason: ts::IrcReason::Converged,
                gradient_calls: 0,
                path_length: 0.,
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

pub(super) fn completion() -> (Launch, Completion) {
    let launch = Launch {
        frame: Arc::new(Frame {
            numbers: vec![3, 17],
            positions_angstrom: vec![[0., 0., 0.], [0., 0., 2.]],
            isotopes: Vec::new(),
            masses_amu: Vec::new(),
            charge: 0,
            multiplicity: 1,
            drawing_atoms: Vec::new(),
        }),
        atoms: vec![Some(20), Some(90)],
        baseline: "test".into(),
    };
    let masses = engine_masses(&launch.frame).unwrap();
    let mut checked = crate::app::xtb::run::example_computed(-1., 1.);
    checked.hessian = vec![0.5; 36];
    checked.vibrations = Some(
        serde_json::from_value(serde_json::json!({
            "conventions": "test",
            "frequencies_cm1": [-55.],
            "ir_intensities_km_mol": [12.],
            "reduced_masses_amu": [1.],
            "force_constants_mdyn_per_angstrom": [1.],
            "masses_amu": masses,
            "linear": true,
        }))
        .unwrap(),
    );
    checked.normal_modes = vec![0.5; 6];
    let done = Completion {
        report: ts_report(),
        checked: Ok(checked),
        endpoint_thermo: None,
        method: qcdata::XtbMethod::Gfn2Xtb,
        solvent: None,
        engine: crate::app::xtb::run::example_engine(),
        changes: Changes {
            form: vec![(0, 1)],
            break_: Vec::new(),
        },
        evaluations: vec![Evaluation {
            energy: -1.,
            scf_iterations: 7,
            seconds: 0.1,
        }],
        masses,
        seconds: 0.25,
        trace: SearchTrace::default(),
    };
    (launch, done)
}

#[test]
fn result_retains_worker_hessian_endpoint_hashes_and_energy_only_band() {
    let (launch, done) = completion();
    let report = complete(&launch, done).unwrap();
    let result = &report.result;
    assert_eq!(result.task, qcdata::Task::TransitionState);
    assert_eq!(result.input_frame, Some(launch.frame.hash()));
    assert_eq!(result.frame, report.frames[0].hash());
    assert_eq!(
        result.endpoints,
        Some(qcdata::Endpoints {
            reactant: report.frames[1].hash(),
            product: report.frames[2].hash(),
        })
    );
    assert_eq!(result.hessian_hartree_per_bohr2, [0.5; 36]);
    let vibrations = result.vibrations.as_ref().unwrap();
    assert_eq!(vibrations.frequencies_cm1, [-55.]);
    assert_eq!(vibrations.ir_intensities_km_mol, [12.]);
    assert_eq!(vibrations.modes, [0.5; 6]);
    assert_eq!(report.extras.worker_frequencies, [-55.]);
    assert_eq!(report.extras.engine_imaginary, Some(-60.));
    assert_eq!(report.extras.image_positions.len(), 3);
    let irc = report.extras.irc.as_ref().unwrap();
    assert_eq!(irc.trajectory.energies_hartree, [-1.]);
    assert_eq!(
        irc.relaxed_ends
            .as_ref()
            .unwrap()
            .each_ref()
            .map(|end| end.energy_hartree),
        [-3., -2.]
    );
    assert!(report.extras.connects);
    assert!(report.extras.saddle_converged);
    assert_eq!(report.extras.num_imaginary, 1);
    assert!(report.extras.candidate.is_none());
    let trajectory = result.trajectory.as_ref().unwrap();
    assert_eq!(trajectory.energies_hartree, [-3., -1.1, -2.]);
    assert_eq!(
        trajectory.frame(1).unwrap().positions_angstrom,
        report.extras.image_positions[1]
    );
    let light = result.light(&[]);
    let light_band = light.trajectory.as_ref().unwrap();
    assert_eq!(light_band.energies_hartree, trajectory.energies_hartree);
    assert!(light_band.positions_angstrom.is_empty());
    assert_eq!(result.provenance.method.as_deref(), Some("GFN2-xTB"));
    assert_eq!(result.status, qcdata::Status::Converged);
    assert!(!result.keep_full);
    assert_eq!(result.run.as_ref().unwrap().scf_iterations, [7]);
    result.validate(&report.frames[0]).unwrap();
}

#[test]
fn search_diagnostics_record_the_algorithm_counts_checks_and_stage_times() {
    let (launch, mut done) = completion();
    done.trace.reactive_start = Some("Li1···Cl2 4.72 → 3.05 Å (+2.1 kcal/mol)".into());
    done.trace.neb_iterations = Some(34);
    done.trace.saddle_steps = Some(7);
    done.trace.times = vec![("CI-NEB".into(), 1.25), ("Worker check".into(), 0.5)];
    done.report.saddle_diagnostics = vec!["candidate recovered after Hessian rebuild".into()];
    let branch = &mut done.report.irc.as_mut().unwrap()[0];
    branch.path = vec![point(-2., 2.5)];
    branch.energies = vec![-1., -2., -3.];
    branch.reason = ts::IrcReason::LengthCap;
    branch.gradient_calls = 7;
    branch.path_length = 2.12654;
    let report = complete(&launch, done).unwrap();
    let value = |label| {
        report
            .extras
            .diagnostics
            .iter()
            .find(|(key, _)| key == label)
            .map(|(_, value)| value.as_str())
            .unwrap()
    };
    assert_eq!(value("Method"), "IDPP → CI-NEB → P-RFO → IRC");
    assert_eq!(value("Images"), "3 · climbing image 2");
    assert_eq!(value("NEB"), "34 iterations · converged");
    assert_eq!(value("Saddle"), "7 steps · converged · stationary");
    assert!(value("Worker check").contains("imaginary modes: engine 1 · worker 1 · agree"));
    assert_eq!(
        value("IRC +mode"),
        "reactant · length cap · accepted steps: 1 · gradient calls: 7 · path length: 2.126540 amu½·bohr"
    );
    assert_eq!(
        value("IRC −mode"),
        "product · converged · accepted steps: 0 · gradient calls: 0 · path length: 0.000000 amu½·bohr"
    );
    assert_eq!(value("Evaluations"), "12");
    assert_eq!(value("Hessians"), "2");
    assert_eq!(
        value("Folded the starting conformer"),
        "Li1···Cl2 4.72 → 3.05 Å (+2.1 kcal/mol)"
    );
    assert_eq!(value("Time · CI-NEB"), "1.25 s");
    assert_eq!(value("Time · Worker check"), "0.50 s");
    assert!(value("Saddle diagnostic 1").contains("Hessian rebuild"));
}

#[test]
fn result_energy_is_the_refined_search_energy_for_every_presentation() {
    let (launch, mut done) = completion();
    done.report.ts.energy = -1.05;
    let report = complete(&launch, done).unwrap();
    assert_eq!(report.result.energy_hartree, Some(-1.05));
    let presentation = super::super::view::presentation(&report.result, None);
    assert!((presentation.refined_kcal.unwrap() - 1.95 * 627.509_474_063).abs() < 1e-8);
}

fn endpoint_computed() -> Computed {
    let (_, done) = completion();
    let mut computed = done.checked.unwrap();
    computed.energy = -999.;
    computed.vibrations.as_mut().unwrap().frequencies_cm1 = vec![300.];
    computed
}

#[test]
fn free_energy_uses_optimized_endpoints_and_reuses_the_existing_ts_analysis() {
    let (launch, mut done) = completion();
    // The band endpoint samples deliberately differ from the optimized minima.
    done.report.path[0].energy = -30.;
    done.report.path.last_mut().unwrap().energy = -20.;
    let mut calls = Vec::new();
    let analysis = endpoint_thermochemistry(
        &launch.frame,
        &done.report,
        &done.masses,
        |positions, masses| {
            calls.push((positions.to_vec(), masses.to_vec()));
            Ok(endpoint_computed())
        },
    )
    .unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0],
        (done.report.reactant.positions.clone(), done.masses.clone())
    );
    assert_eq!(
        calls[1],
        (done.report.product.positions.clone(), done.masses.clone())
    );
    assert!(analysis.corrections.iter().all(|slot| {
        let thermo = slot.as_ref().unwrap();
        thermo.temperature_k == 298.15 && thermo.pressure_pa == 101_325.
    }));
    done.endpoint_thermo = Some(analysis);
    let report = complete(&launch, done).unwrap();
    assert_eq!(report.extras.endpoint_energies_hartree, [-3., -2.]);
    assert!(report.extras.endpoint_thermo.is_some());
    assert_eq!(report.result.energy_hartree, Some(-1.));
    let expected_ts = thermochemistry(
        &report.frames[0],
        &report.frames[0].positions_angstrom,
        &report.frames[0].masses_amu,
        &[-55.],
    );
    assert_eq!(report.result.thermo, Some(expected_ts));
    assert_eq!(report.result.status, qcdata::Status::Converged);
    report.result.validate(&report.frames[0]).unwrap();
}

#[test]
fn scheme_saddle_thermochemistry_uses_the_mandatory_check_without_endpoint_corrections() {
    let (launch, done) = completion();
    assert!(done.endpoint_thermo.is_none());
    let report = complete_with_thermo(&launch, done, true).unwrap();
    assert!(report.extras.endpoint_thermo.is_none());
    assert_eq!(report.extras.endpoint_energies_hartree, [-3., -2.]);
    let expected = thermochemistry(
        &report.frames[0],
        &report.frames[0].positions_angstrom,
        &report.frames[0].masses_amu,
        &[-55.],
    );
    assert_eq!(report.result.thermo, Some(expected));
    assert_eq!(report.result.status, qcdata::Status::Converged);
    // The ordinary electronic-only card keeps its prior behavior.
    let (launch, done) = completion();
    assert!(complete(&launch, done).unwrap().result.thermo.is_none());
}

#[test]
fn endpoint_frequency_failures_retain_electronic_energies_and_do_not_stop_the_other_end() {
    for failed in 0..2 {
        let (launch, mut done) = completion();
        let mut endpoints = [Ok(endpoint_computed()), Ok(endpoint_computed())];
        endpoints[failed] = Err(ts::TsError::Failed("endpoint worker timed out".into()));
        let mut endpoints = endpoints.into_iter();
        let analysis =
            endpoint_thermochemistry(&launch.frame, &done.report, &done.masses, |_, _| {
                endpoints.next().unwrap()
            })
            .unwrap();
        assert!(endpoints.next().is_none());
        assert!(analysis.diagnostics[failed].1.contains("timed out"));
        done.endpoint_thermo = Some(analysis);
        let report = complete(&launch, done).unwrap();
        assert_eq!(report.extras.endpoint_energies_hartree, [-3., -2.]);
        let corrections = report.extras.endpoint_thermo.unwrap();
        assert!(corrections[failed].is_none());
        assert!(corrections[1 - failed].is_some());
        assert!(report.result.thermo.is_some());
        assert_eq!(report.result.status, qcdata::Status::Converged);
    }
}

#[test]
fn endpoint_free_energy_rejects_significant_imaginary_modes_and_propagates_cancellation() {
    let (launch, done) = completion();
    let analysis = endpoint_thermochemistry(&launch.frame, &done.report, &done.masses, |_, _| {
        let mut computed = endpoint_computed();
        computed.vibrations.as_mut().unwrap().frequencies_cm1 = vec![-21.];
        Ok(computed)
    })
    .unwrap();
    assert_eq!(analysis.corrections, [None, None]);
    assert!(
        analysis
            .diagnostics
            .iter()
            .all(|(_, value)| value.contains("imaginary frequency"))
    );
    let mut calls = 0;
    assert!(matches!(
        endpoint_thermochemistry(&launch.frame, &done.report, &done.masses, |_, _| {
            calls += 1;
            Err(ts::TsError::Cancelled)
        }),
        Err(ts::TsError::Cancelled)
    ));
    assert_eq!(calls, 1);
}

#[test]
fn wrong_irc_endpoint_classes_never_present_a_headline_barrier() {
    for reached in [
        [Reached::Reactant; 2],
        [Reached::Product; 2],
        [Reached::Other, Reached::Product],
        [Reached::Other; 2],
    ] {
        let (launch, mut done) = completion();
        done.report.connects = false;
        for (branch, reached) in done.report.irc.as_mut().unwrap().iter_mut().zip(reached) {
            branch.reached = reached;
        }
        let report = complete(&launch, done).unwrap();
        let presentation = super::super::view::presentation(&report.result, None);
        assert!(!presentation.reliable());
        assert!(
            !presentation
                .status_line(crate::appearance::EnergyUnit::KcalPerMol)
                .contains("kcal/mol")
        );
    }
}

#[test]
fn worker_disagreement_keeps_candidate_with_cli_reason() {
    let (launch, mut done) = completion();
    done.checked
        .as_mut()
        .unwrap()
        .vibrations
        .as_mut()
        .unwrap()
        .frequencies_cm1 = vec![-49.9];
    let report = complete(&launch, done).unwrap();
    assert_eq!(
        report.result.status,
        qcdata::Status::NotConverged {
            reason: "engine/worker imaginary frequency counts disagree: engine 1, worker 0".into(),
        }
    );
    assert_eq!(report.result.hessian_hartree_per_bohr2.len(), 36);
}

#[test]
fn failed_endpoint_relaxation_keeps_all_finished_traces_in_the_log() {
    for (index, failed_label) in [(0, "IRC +mode"), (1, "IRC −mode")] {
        let (launch, mut done) = completion();
        let mut traces = done.report.irc_diagnostics();
        let failed = traces[index].as_mut().unwrap();
        failed.reason = ts::IrcReason::LengthCap;
        failed.steps = 2;
        failed.gradient_calls = 9;
        failed.reached = None;
        if index == 0 {
            traces[1] = None;
        }
        done.report.connects = false;
        done.report.irc = None;
        done.report.irc_error = Some(ts::IrcFailure {
            cause: ts::TsError::Failed("endpoint minimization reached its step limit".into()),
            traces,
        });
        let report = complete(&launch, done).unwrap();
        assert_eq!(
            report.result.status,
            qcdata::Status::NotConverged {
                reason: "IRC failed: endpoint minimization reached its step limit".into(),
            }
        );
        assert!(!report.extras.connects);
        let session = super::super::Session {
            extras: report.extras,
            arrow: 1,
            freshness: Default::default(),
        };
        let log = super::super::view::search_log(
            &report.result,
            Some(&session),
            crate::appearance::EnergyUnit::default(),
        );
        assert!(log.contains(&format!("{failed_label}: endpoint relaxation failed · length cap · accepted steps: 2 · gradient calls: 9")), "{log}");
        assert!(
            log.contains("IRC error: endpoint minimization reached its step limit"),
            "{log}"
        );
        if index == 0 {
            assert!(!log.contains("IRC −mode:"));
        } else {
            assert!(
                log.contains(
                    "IRC +mode: reactant · converged · accepted steps: 0 · gradient calls: 0"
                ),
                "{log}"
            );
        }
    }
}

#[test]
fn launch_masses_use_isotope_labels_unless_explicit_masses_are_present() {
    let mut frame = (*launch().frame).clone();
    let natural = engine_masses(&frame).unwrap();
    frame.isotopes = vec![18, 2, 0, 0, 0];
    let labelled = engine_masses(&frame).unwrap();
    assert!((labelled[0] - 17.999_16).abs() < 1e-5);
    assert!((labelled[1] - 2.014_102).abs() < 1e-6);
    assert_eq!(labelled[2..], natural[2..]);
    frame.masses_amu = vec![18., 2., 15., 1., 1.];
    assert_eq!(engine_masses(&frame).unwrap(), frame.masses_amu);
}

#[test]
fn failed_worker_check_keeps_engine_candidate_and_cancellation_discards_it() {
    let (launch, mut done) = completion();
    done.checked = Err(ts::TsError::Failed("worker timed out".into()));
    let report = complete(&launch, done).unwrap();
    let result = &report.result;
    assert_eq!(
        result.status,
        qcdata::Status::NotConverged {
            reason: "worker check failed: worker timed out".into()
        }
    );
    assert_eq!(result.energy_hartree, Some(-1.));
    assert_eq!(result.hessian_hartree_per_bohr2, [0.25; 36]);
    assert_eq!(result.vibrations.as_ref().unwrap().frequencies_cm1, [-60.]);
    assert_eq!(
        result.trajectory.as_ref().unwrap().energies_hartree,
        [-3., -1.1, -2.]
    );
    assert_eq!(
        result.endpoints,
        Some(qcdata::Endpoints {
            reactant: report.frames[1].hash(),
            product: report.frames[2].hash(),
        })
    );
    let irc = report.extras.irc.as_ref().unwrap();
    assert_eq!(irc.trajectory.energies_hartree, [-1.]);
    assert!(report.extras.worker_frequencies.is_empty());
    result.validate(&report.frames[0]).unwrap();

    let (launch, mut done) = completion();
    done.checked = Err(ts::TsError::Cancelled);
    assert!(
        matches!(complete(&launch, done), Err(Failure::Other(message)) if message == "Calculation canceled")
    );
}

#[test]
fn target_method_records_checks_and_fallback_without_relabelling_source_data() {
    use reshiki_xtb_worker::protocol::Method;

    for method in [qcdata::XtbMethod::Gfn2Xtb, qcdata::XtbMethod::GXtb] {
        for failed_check in [false, true] {
            let (launch, mut done) = completion();
            done.method = method;
            done.checked.as_mut().unwrap().method = reshiki_xtb_jobs::run::worker_method(method);
            if failed_check {
                done.checked = Err(ts::TsError::Failed("frequency worker timed out".into()));
            }
            let report = complete(&launch, done).unwrap();
            let qcdata::Settings::Xtb(settings) = &report.result.settings else {
                panic!("xTB settings must be retained");
            };
            assert_eq!(settings.method, method);
            assert_eq!(
                report.result.provenance.method.as_deref(),
                Some(method.label())
            );
            assert!(
                report
                    .extras
                    .diagnostics
                    .iter()
                    .any(|(key, value)| key == "Electronic method" && value == method.label())
            );
            assert_eq!(
                report.result.status == qcdata::Status::Converged,
                !failed_check
            );
            if failed_check {
                assert!(!super::super::view::presentation(&report.result, None).reliable());
            }
        }
    }

    // An unexpected response from another method is a failed independent check;
    // neither its Hessian nor its frequencies become the target result.
    let (launch, mut done) = completion();
    done.method = qcdata::XtbMethod::GXtb;
    assert_eq!(done.checked.as_ref().unwrap().method, Method::Gfn2);
    let report = complete(&launch, done).unwrap();
    assert!(
        matches!(&report.result.status, qcdata::Status::NotConverged { reason }
        if reason.contains("GFN2-xTB for a g-xTB calculation"))
    );
    assert_eq!(report.result.hessian_hartree_per_bohr2, [0.25; 36]);
    assert!(report.extras.worker_frequencies.is_empty());
    assert!(!super::super::view::presentation(&report.result, None).reliable());
}

#[test]
fn method_refinement_keeps_target_endpoints_and_irc_without_inventing_a_neb_band() {
    for failed_check in [false, true] {
        let (launch, mut done) = completion();
        done.method = qcdata::XtbMethod::GXtb;
        done.checked.as_mut().unwrap().method = reshiki_xtb_worker::protocol::Method::Gxtb;
        done.trace.retry = Some(Retry::Gxtb(
            complete(&launch, completion().1)
                .unwrap()
                .result
                .transition_state_id()
                .unwrap(),
        ));
        done.report.neb_converged = false;
        if failed_check {
            done.checked = Err(ts::TsError::Failed("target check failed".into()));
        }
        let report = complete(&launch, done).unwrap();
        assert!(report.result.trajectory.is_none());
        assert!(report.extras.image_positions.is_empty());
        assert!(!report.extras.neb_converged);
        let irc = report.extras.irc.as_ref().unwrap();
        assert!(irc.neb_arc_lengths_sqrt_amu_bohr.is_empty());
        assert_eq!(report.extras.endpoint_energies_hartree, [-3., -2.]);
        assert_eq!(report.result.energy_hartree, Some(-1.));
        assert!(
            report
                .extras
                .diagnostics
                .iter()
                .any(|(key, value)| key == "NEB" && value.starts_with("not run"))
        );
        assert!(
            report
                .extras
                .diagnostics
                .iter()
                .any(|(key, value)| key == "Method" && value.contains("fresh Hessian"))
        );
        assert_eq!(
            report.result.status == qcdata::Status::Converged,
            !failed_check
        );
        if failed_check {
            assert!(!super::super::view::presentation(&report.result, None).reliable());
        }
        report.result.validate(&report.frames[0]).unwrap();
    }
}

#[test]
fn imaginary_cutoff_and_nonconverged_candidate_match_cli_acceptance() {
    let mut report = ts_report();
    report.imaginary = 0;
    assert_eq!(
        failure_reason(&report, &[-50.]),
        Some("expected one imaginary frequency below -50 cm-1, found 0".into())
    );
    report.saddle_converged = false;
    assert_eq!(
        failure_reason(&report, &[-50.]),
        Some("saddle refinement did not converge".into())
    );
    report = ts_report();
    report.connects = false;
    assert_eq!(
        failure_reason(&report, &[-55.]),
        Some("IRC did not connect the reactant and product".into())
    );
}

#[test]
fn irc_failure_names_the_reached_endpoints() {
    let mut report = ts_report();
    report.connects = false;
    for (reached, reason) in [
        (
            [Reached::Reactant; 2],
            "IRC reaches the reactant on both sides",
        ),
        (
            [Reached::Product; 2],
            "IRC reaches the product on both sides",
        ),
        (
            [Reached::Other, Reached::Product],
            "IRC reaches the product and a different minimum",
        ),
        (
            [Reached::Other; 2],
            "IRC reaches neither the reactant nor the product",
        ),
    ] {
        for (branch, reached) in report.irc.as_mut().unwrap().iter_mut().zip(reached) {
            branch.reached = reached;
        }
        assert_eq!(failure_reason(&report, &[-60.]), Some(reason.into()));
    }
}

#[test]
fn live_band_events_throttle_intermediate_samples_and_always_publish_the_final_band() {
    let mut last_band = None;
    let start = Instant::now();
    let mut send_band = |iteration, millis, energies, finished| {
        progress(
            ts::Event::Neb {
                iteration,
                energies,
                max_force: 0.1,
                climbing: None,
                finished,
            },
            &mut last_band,
            || start + Duration::from_millis(millis),
        )
    };
    assert!(matches!(
        send_band(0, 0, &[-5., -4.9, -5.], false),
        Some(Event::Neb { iteration: 0, .. })
    ));
    assert!(send_band(1, 249, &[-5., -4.91, -5.], false).is_none());
    assert!(
        matches!(send_band(2, 250, &[-5., -4.92, -5.], false), Some(Event::Neb {
        iteration: 2, energies
    }) if energies == [-5., -4.92, -5.])
    );
    assert!(matches!(send_band(3, 251, &[-5., -4.93, -5.], true),
        Some(Event::Neb { iteration: 3, energies }) if energies == [-5., -4.93, -5.]));
}

#[test]
fn cancellation_and_dropped_receiver_stop_progress() {
    let cancel = Cancel::default();
    let (tx, rx) = mpsc::unbounded();
    drop(rx);
    assert!(matches!(control(&cancel, &tx), ControlFlow::Break(())));
    assert!(cancel.is_cancelled());
    assert!(send(&tx, &cancel, Event::Stage(Stage::Endpoints)).is_err());
}

/// CH₃NH₂ + F⁻ with both N–H implicit, so either may move: placement aims
/// fluoride at one, and the worker moves that one on the placed complex.
#[test]
fn placement_and_the_worker_move_the_same_hydrogen() {
    use reshiki::document::{Document, Point};
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(30., 0.));
    let f = doc.add_atom("F", Point::new(100., 0.));
    doc.add_bond(n, c, 1, "plain");
    let frame = |numbers: Vec<u8>, positions_angstrom: Vec<[f64; 3]>, charge| {
        Arc::new(Frame {
            numbers,
            positions_angstrom,
            isotopes: vec![],
            masses_amu: vec![],
            charge,
            multiplicity: 1,
            drawing_atoms: vec![],
        })
    };
    let amine = (
        frame(
            vec![7, 1, 6, 1, 1, 1, 1],
            vec![
                [0., 0., 0.],
                [-0.33, 0.94, 0.],
                [1.47, 0., 0.],
                [1.83, 1.03, 0.],
                [1.83, -0.51, 0.89],
                [1.83, -0.51, -0.89],
                [-0.34, -0.48, 0.83],
            ],
            0,
        ),
        vec![Some(n), None, Some(c), None, None, None, None],
    );
    let fluoride = (frame(vec![9], vec![[0.; 3]], -1), vec![Some(f)]);
    let plan = TsPlan {
        start: Side::Reactant,
        start_atoms: vec![n, c, f],
        mapped: vec![],
        mapped_hydrogens: vec![],
        dihydrogen: None,
        form: vec![],
        break_: vec![],
        hydrogen_moves: vec![(n, f)],
        shape: (2, 2),
        drawn_charges: (-1, -1),
        atoms: 8,
    };
    let level = crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: None,
    };
    let complex =
        super::super::encounter::model(&doc, &[amine, fluoride], &plan, level, false).unwrap();
    let placed = complex.encounter.as_ref().unwrap().hydrogen_moves.clone();
    let [donor, hydrogen, acceptor] = placed[0];
    let atoms = complex.frame_sources();
    let numbers = atoms
        .iter()
        .map(
            |id| match id.and_then(|id| doc.atom(id)).map(|a| a.element.as_str()) {
                Some("N") => 7,
                Some("C") => 6,
                Some("F") => 9,
                _ => 1,
            },
        )
        .collect();
    let positions = complex
        .frame_positions()
        .iter()
        .map(|p| p.map(f64::from))
        .collect();
    let launch = Launch {
        frame: frame(numbers, positions, -1),
        atoms,
        baseline: String::new(),
    };
    let changes = changes(&launch, &plan, &placed).unwrap();
    assert_eq!(changes.break_, [pair(donor, hydrogen)]);
    assert_eq!(changes.form, [pair(acceptor, hydrogen)]);
}

/// NH₃ + Cl⁻ with chloride nearest the second N–H: the worker moves the H
/// an encounter complex was placed for, not the nearest; without one it
/// takes the nearest.
#[test]
fn the_worker_moves_the_placed_hydrogen_of_several() {
    let launch = Launch {
        frame: Arc::new(Frame {
            numbers: vec![7, 1, 1, 1, 17],
            positions_angstrom: vec![
                [0., 0., 0.],
                [1.03, 0., 0.],
                [-0.34, 0.94, 0.],
                [-0.34, -0.47, 0.82],
                [-1.2, 3.2, 0.],
            ],
            isotopes: Vec::new(),
            masses_amu: Vec::new(),
            charge: -1,
            multiplicity: 1,
            drawing_atoms: Vec::new(),
        }),
        atoms: vec![Some(1), None, None, None, Some(2)],
        baseline: "test".into(),
    };
    let plan = TsPlan {
        start: Side::Reactant,
        start_atoms: vec![1, 2],
        mapped: vec![],
        mapped_hydrogens: vec![],
        dihydrogen: None,
        form: vec![],
        break_: vec![],
        hydrogen_moves: vec![(1, 2)],
        shape: (2, 2),
        drawn_charges: (-1, -1),
        atoms: 5,
    };
    let placed = changes(&launch, &plan, &[[0, 1, 4]]).unwrap();
    assert_eq!((placed.break_, placed.form), (vec![(0, 1)], vec![(1, 4)]));
    let nearest = changes(&launch, &plan, &[]).unwrap();
    assert_eq!((nearest.break_, nearest.form), (vec![(0, 2)], vec![(2, 4)]));
}
