use super::super::tests::completion;
use super::*;

#[test]
fn ordinary_single_arrow_keeps_free_energy_and_neb_without_discovery() {
    let (launch, mut done) = completion();
    done.endpoint_thermo = Some(
        endpoint_thermochemistry(&launch.frame, &done.report, &done.masses, |_, _| {
            let mut minimum = completion().1.checked.unwrap();
            minimum.vibrations.as_mut().unwrap().frequencies_cm1 = vec![300.];
            Ok(minimum)
        })
        .unwrap(),
    );
    for branch in done.report.irc.as_mut().unwrap() {
        branch.end.positions[5] += 0.15;
        branch.path = vec![branch.end.clone()];
    }
    let (tx, mut events) = mpsc::unbounded();
    let result = finish_search(
        &launch,
        &request(),
        done,
        ThermoScope::Endpoints,
        &mut [],
        &Cancel::default(),
        &tx,
    )
    .unwrap();
    assert!(
        events.try_recv().is_err(),
        "ordinary IRC started path discovery"
    );
    assert_eq!(result.result.status, qcdata::Status::Converged);
    assert!(result.result.thermo.is_some());
    assert!(
        result
            .extras
            .endpoint_thermo
            .unwrap()
            .iter()
            .all(Option::is_some)
    );
    assert_eq!(result.result.trajectory.unwrap().energies_hartree.len(), 3);
}

#[test]
fn local_changes_follow_observed_endpoints_instead_of_global_edits() {
    let (_, mut done) = completion();
    done.report.reactant.positions = vec![0., 0., 0., 0., 0., 1.4];
    done.report.product.positions = vec![0., 0., 0., 0., 0., 5.];
    let changes = local_changes(&[1, 1], &done.report).unwrap();
    assert!(changes.form.is_empty());
    assert_eq!(changes.break_, [(0, 1)]);
}

#[test]
fn rebound_local_edge_retains_irc_without_relabeling_the_global_neb() {
    let (launch, mut done) = completion();
    done.report.reactant.positions[5] = 2.25;
    let reactant = done.report.reactant.clone();
    done.report.irc.as_mut().unwrap()[0].end = reactant;
    let report = complete_with_thermo(&launch, done, false).unwrap();
    assert_eq!(report.result.status, qcdata::Status::Converged);
    assert!(report.result.trajectory.is_none());
    assert!(report.extras.image_positions.is_empty());
    assert!(
        report
            .extras
            .irc
            .as_ref()
            .unwrap()
            .neb_arc_lengths_sqrt_amu_bohr
            .is_empty()
    );
    assert_eq!(
        report.frames[1].positions_angstrom[1][2],
        2.25 * ANGSTROM_PER_BOHR
    );
}

#[test]
fn minimum_correction_reuses_the_checked_spectrum_and_minimum_frequency_rule() {
    let (launch, mut done) = completion();
    let computed = done.checked.as_mut().unwrap();
    computed.vibrations.as_mut().unwrap().frequencies_cm1 = vec![-25.];
    assert!(
        minimum_thermochemistry(
            &launch.frame,
            &done.report.reactant.positions,
            &done.masses,
            computed,
        )
        .is_none()
    );
    computed.vibrations.as_mut().unwrap().frequencies_cm1 = vec![150.];
    assert!(
        minimum_thermochemistry(
            &launch.frame,
            &done.report.reactant.positions,
            &done.masses,
            computed,
        )
        .is_some_and(f64::is_finite)
    );
}

fn discovery_report(report: &TsReport) -> discovery::Report<()> {
    discovery::Report {
        drawn: Default::default(),
        cancelled: false,
        error: None,
        minima: vec![report.reactant.clone(), report.product.clone()],
        order: vec![0, 1],
        edges: Vec::new(),
        gaps: vec![discovery::Gap {
            reactant: 0,
            product: 1,
            reason: "Both ends of the reaction path lead back to the same structure".into(),
            attempt: Some(0),
        }],
        attempts: Vec::new(),
        diagnostics: Vec::new(),
    }
}

#[test]
fn unresolved_single_step_cannot_keep_the_loose_original_connection_or_barrier() {
    let (launch, done) = completion();
    let found = discovery_report(&done.report);
    let mut report = complete_with_thermo(&launch, done, false).unwrap();
    assert_eq!(report.result.status, qcdata::Status::Converged);
    assert!(report.extras.connects);
    apply_discovery_verification(&mut report, &found);
    assert!(
        matches!(&report.result.status, qcdata::Status::NotConverged { reason }
        if reason.contains("same structure"))
    );
    assert!(!report.extras.connects);
    assert!(report.discovered.is_none());
}

#[test]
fn a_failed_single_step_keeps_its_specific_reason_and_recovery() {
    let (launch, mut done) = completion();
    done.report.connects = false;
    for branch in done.report.irc.as_mut().unwrap() {
        branch.reached = ts::Reached::Reactant;
    }
    let found = discovery_report(&done.report);
    let mut report = complete_with_thermo(&launch, done, false).unwrap();
    let original = report.result.status.clone();
    apply_discovery_verification(&mut report, &found);
    assert!(
        report
            .extras
            .diagnostics
            .iter()
            .all(|(label, _)| label != super::super::super::view::DISCOVERED_PATH)
    );
    assert_eq!(report.result.status, original);
}

#[test]
fn fatal_discovery_error_is_retained_without_additional_minima() {
    let (launch, done) = completion();
    let mut found = discovery_report(&done.report);
    found.error = Some(ts::TsError::Failed("native session disconnected".into()));
    let mut report = complete_with_thermo(&launch, done, false).unwrap();
    apply_discovery_verification(&mut report, &found);
    assert!(
        matches!(&report.result.status, qcdata::Status::NotConverged { reason }
        if reason.contains("native session disconnected"))
    );
    assert!(
        report
            .extras
            .diagnostics
            .iter()
            .any(|(_, text)| text.contains("native session disconnected"))
    );
    assert!(!report.extras.connects);
    assert!(report.discovered.is_none());
}

fn request() -> crate::app::xtb::ts::Request {
    crate::app::xtb::ts::Request {
        method: qcdata::XtbMethod::Gfn2Xtb,
        arrow: 1,
        free_energy: false,
        drawings: Default::default(),
        bonds: crate::app::xtb::ts::card::BondChanges(qcdata::TransitionStateMapping {
            formed: Vec::new(),
            broken: Vec::new(),
            hydrogen_moves: Vec::new(),
            automatic: true,
        }),
        context: qcdata::TransitionStateContext {
            reactant_chemistry: "reactant".into(),
            product_chemistry: "product".into(),
            title: "Single step".into(),
            reactant: "Reactant".into(),
            endpoint_complex: Some(false),
        },
        plan: TsPlan {
            start: Side::Reactant,
            start_atoms: vec![20, 90],
            mapped: Vec::new(),
            mapped_hydrogens: Vec::new(),
            form: Vec::new(),
            break_: Vec::new(),
            hydrogen_moves: Vec::new(),
            shape: (1, 1),
            drawn_charges: (0, 0),
            atoms: 2,
        },
        images: 5,
        retry: None,
    }
}

#[test]
fn exact_single_step_uses_the_planners_corrected_irc_and_worker_acceptance() {
    let (launch, mut done) = completion();
    done.report.connects = false;
    for branch in done.report.irc.as_mut().unwrap() {
        branch.reached = ts::Reached::Other;
        branch.path = vec![ts::Minimum {
            energy: -1.5,
            positions: branch.end.positions.clone(),
        }];
    }
    let (tx, _rx) = mpsc::unbounded();
    let report = complete_scheme(
        &launch,
        &request(),
        done,
        ThermoScope::SaddleOnly,
        &mut [],
        &Cancel::default(),
        &tx,
    )
    .unwrap();
    assert_eq!(report.result.status, qcdata::Status::Converged);
    assert!(report.extras.connects);
    assert!(report.discovered.is_none());
    assert!(report.result.trajectory.is_some());
    assert_eq!(
        report.extras.irc.as_ref().unwrap().reached,
        [qcdata::IrcEndpoint::Reactant, qcdata::IrcEndpoint::Product]
    );
}

#[test]
fn canonicalization_checks_cancellation_before_any_worker_evaluation() {
    let (launch, done) = completion();
    let cancel = Cancel::default();
    cancel.cancel();
    let (tx, _rx) = mpsc::unbounded();
    let mut backend = Native {
        references: Default::default(),
        workers: &mut [],
        frame: &launch.frame,
        numbers: &launch.frame.numbers,
        masses: &done.masses,
        method: done.method,
        images: 5,
        cancel: &cancel,
        tx: &tx,
        free: false,
        minimum_thermo: Vec::new(),
    };
    assert_eq!(
        discovery::Backend::canonicalize(&mut backend, &done.report.reactant),
        Err(ts::TsError::Cancelled)
    );
}

struct TestEngine<'a> {
    report: TsReport,
    frame: &'a Frame,
    references: crate::app::xtb::ts::scheme::run::References<'a>,
}
impl discovery::Backend for TestEngine<'_> {
    type Verification = ();
    fn drawn_count(&self) -> usize {
        self.references.count(self.frame)
    }
    fn drawn_reference(
        &mut self,
        index: usize,
    ) -> Result<Option<discovery::DrawnReference>, ts::TsError> {
        self.references.minimum(
            index,
            self.frame,
            qcdata::XtbMethod::Gfn2Xtb,
            &Cancel::default(),
        )
    }

    fn relax(&mut self, seed: &ts::Minimum) -> Result<Option<ts::Minimum>, ts::TsError> {
        Ok(Some(seed.clone()))
    }
    fn canonicalize(&mut self, seed: &ts::Minimum) -> Result<Option<ts::Minimum>, ts::TsError> {
        Ok(Some(seed.clone()))
    }
    fn search(
        &mut self,
        left: &ts::Minimum,
        right: &ts::Minimum,
    ) -> Result<(TsReport, ()), ts::TsError> {
        let mut report = self.report.clone();
        report.reactant = left.clone();
        report.product = right.clone();
        for (branch, end) in report.irc.as_mut().unwrap().iter_mut().zip([left, right]) {
            branch.end = end.clone();
            branch.path = vec![end.clone()];
        }
        Ok((report, ()))
    }
}

#[test]
fn single_arrow_follows_an_unexpected_irc_end_and_reports_a_limited_search() {
    for (limit, expected) in [
        (2, "Found an intermediate · path has 2 steps"),
        (
            1,
            "1 verified step · unresolved gap: No further step found within the search limit",
        ),
    ] {
        let (launch, mut done) = completion();
        let mut intermediate = done.report.product.clone();
        intermediate.positions[5] =
            (done.report.reactant.positions[5] + done.report.product.positions[5]) / 2.;
        intermediate.energy -= 0.01;
        let branches = done.report.irc.as_mut().unwrap();
        branches[1].end = intermediate;
        branches[1].reached = ts::Reached::Other;
        for branch in branches {
            branch.path = vec![branch.end.clone()];
        }
        done.report.connects = false;
        assert!(super::super::follows_irc(&done.report));
        let mut engine = TestEngine {
            report: done.report.clone(),
            frame: &launch.frame,
            references: Default::default(),
        };
        let found = discovery::discover(
            &launch.frame.numbers,
            (done.report.clone(), ()),
            &discovery::Options {
                max_searches: limit,
                ..Default::default()
            },
            &mut engine,
        )
        .unwrap();
        assert_eq!(found.order, [0, 2, 1]);
        assert_eq!(found.edges.len(), limit);
        let mut report = complete(&launch, done).unwrap();
        apply_discovery_verification(&mut report, &found);
        let session = super::super::super::Session {
            arrow: 1,
            freshness: Default::default(),
            extras: report.extras,
        };
        let view = super::super::super::view::presentation(&report.result, Some(&session));
        assert!(
            view.status_line(reshiki::graphics::EnergyUnit::KcalPerMol)
                .contains(expected),
            "{:?}",
            view
        );
        assert!(!view.reliable());
    }
}

#[test]
fn an_irc_end_reuses_the_optimized_species_from_another_drawn_arrow() {
    use crate::app::xtb::ts::scheme::{
        plan::Plan,
        run::{Drawings, References, SpeciesValue},
    };
    use reshiki::{document::Point, reactions::Participant};
    let (mut doc, plan) = Plan::example();
    let a = doc.add_atom("Cl", Point::new(0., 300.));
    let b = doc.add_atom("Cl", Point::new(32., 300.));
    doc.add_bond(a, b, 1, "plain");
    doc.reactions
        .iter_mut()
        .find(|r| r.arrow == plan.arrows[1])
        .unwrap()
        .products
        .push(Participant {
            atoms: vec![a, b],
            coefficient: 1,
        });
    let (launch, done) = completion();
    let mut initial = done.report.clone();
    let mut observed = initial.product.clone();
    observed.positions[5] = 3.;
    observed.energy = -2.1;
    let branches = initial.irc.as_mut().unwrap();
    branches[1].end = observed.clone();
    branches[1].reached = ts::Reached::Other;
    for branch in branches {
        branch.path = vec![branch.end.clone()];
    }
    initial.connects = false;
    let target = Frame {
        numbers: vec![17, 17],
        ..(*launch.frame).clone()
    };
    let known = Arc::new(Frame {
        positions_angstrom: vec![[4., 0., 0.], [4., 0., 3. * ANGSTROM_PER_BOHR]],
        ..target.clone()
    });
    let cached = SpeciesValue {
        species: 0,
        method: done.method,
        frame: known.clone(),
        result: Arc::new(
            crate::app::xtb::run::example_computed(observed.energy, 0.)
                .to_calc_result(&known, qcdata::Task::Optimize, &done.engine, None)
                .unwrap(),
        ),
        launch: Some(Launch {
            frame: known.clone(),
            atoms: vec![Some(a), Some(b)],
            baseline: reshiki::science::baseline(&doc, &[a, b]),
        }),
    };
    let drawings = Drawings::new(Arc::new(doc), vec![cached]);
    let mut backend = TestEngine {
        report: initial.clone(),
        frame: &target,
        references: References::new(&drawings),
    };
    let found = discovery::discover(
        &target.numbers,
        (initial, ()),
        &discovery::Options::default(),
        &mut backend,
    )
    .unwrap();
    assert!(found.complete(), "{:?}", found.gaps);
    assert_eq!(found.order, [0, 2, 1]);
    assert_eq!(found.minima.len(), 3);
    let drawn = backend
        .references
        .identity(found.drawn[&2], &target)
        .unwrap();
    assert_eq!(drawn.atoms, [a, b]);
    assert_eq!(
        found.attempts[1].report.reactant.positions,
        bohr(&known.positions_angstrom)
    );
}
