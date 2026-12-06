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
    let mut request = request();
    request.free_energy = true;
    let result = finish_search(
        &launch,
        &request,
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
            .as_ref()
            .unwrap()
            .iter()
            .all(Option::is_some)
    );
    assert_eq!(
        result
            .result
            .trajectory
            .as_ref()
            .unwrap()
            .energies_hartree
            .len(),
        3
    );
    let delta_g = result.result.energy_hartree.unwrap()
        + result
            .result
            .thermo
            .as_ref()
            .unwrap()
            .gibbs_correction_hartree
        - result.extras.endpoint_energies_hartree[0]
        - result.extras.endpoint_thermo.as_ref().unwrap()[0]
            .as_ref()
            .unwrap()
            .gibbs_correction_hartree;
    assert!(delta_g.is_finite() && delta_g > 0.);
    let session = super::super::super::Session {
        arrow: request.arrow,
        freshness: Default::default(),
        extras: result.extras,
    };
    assert!(super::super::super::view::presentation(&result.result, Some(&session)).reliable());
}

fn tetrahedral_enantiomers() -> [ts::Minimum; 2] {
    let a = ts::Minimum {
        positions: bohr(&[
            [0., 0., 0.],
            [0.78, 0.78, 0.78],
            [-1.02, -1.02, 1.02],
            [-1.12, 1.12, -1.12],
            [1.18, -1.18, -1.18],
        ]),
        energy: -5.,
    };
    let mut b = a.clone();
    for xyz in b.positions.as_chunks_mut::<3>().0 {
        xyz[0] *= -1.;
    }
    [a, b]
}

#[test]
fn stereo_distinguishes_a_rotamer_when_both_endpoint_graphs_are_the_same() {
    let (launch, mut done) = completion();
    let template = Frame {
        numbers: vec![6, 9, 17, 35, 53],
        ..(*launch.frame).clone()
    };
    let [a, b] = tetrahedral_enantiomers();
    done.report.reactant = a.clone();
    done.report.product = b.clone();
    done.report.connects = false;
    for (branch, end) in done.report.irc.as_mut().unwrap().iter_mut().zip([a, b]) {
        branch.end = end;
        branch.end.positions[4] += 0.2;
        branch.reached = ts::Reached::Other;
        branch.path = vec![branch.end.clone()];
    }
    assert!(!follows_single_irc(&template, &mut done.report));
    assert!(done.report.connects);
    assert_eq!(
        done.report.irc.unwrap().map(|b| b.reached),
        [ts::Reached::Reactant, ts::Reached::Product]
    );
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
        solvent: None,
        arrow: 1,
        free_energy: false,
        drawings: Default::default(),
        endpoint_fallback: None,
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
        display_title: None,
        plan: TsPlan {
            start: Side::Reactant,
            start_atoms: vec![20, 90],
            mapped: Vec::new(),
            mapped_hydrogens: Vec::new(),
            dihydrogen: None,
            form: Vec::new(),
            break_: Vec::new(),
            hydrogen_moves: Vec::new(),
            shape: (1, 1),
            drawn_charges: (0, 0),
            atoms: 2,
        },
        images: 5,
        placed_hydrogens: Vec::new(),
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
        single_arrow: false,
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
    fn drawn_species(&self, minimum: &ts::Minimum) -> Option<usize> {
        self.references.identify(self.frame, minimum)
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
            "1 verified step · No further step found within the search limit",
        ),
    ] {
        let (launch, done) = completion();
        let frame = Frame {
            numbers: vec![1, 1, 1],
            ..(*launch.frame).clone()
        };
        let point = |x, y, energy| ts::Minimum {
            positions: vec![0., 0., 0., x, 0., 0., y, 0., 0.],
            energy,
        };
        let mut initial = done.report.clone();
        initial.reactant = point(1.4, 8., -3.);
        initial.product = point(6.6, 8., -2.);
        initial.ts = point(3., 8., -1.);
        initial.path = vec![
            initial.reactant.clone(),
            initial.ts.clone(),
            initial.product.clone(),
        ];
        let branches = initial.irc.as_mut().unwrap();
        branches[0].end = initial.reactant.clone();
        branches[1].end = point(4., 8., -2.5);
        branches[1].reached = ts::Reached::Other;
        for branch in branches {
            branch.path = vec![branch.end.clone()];
        }
        initial.connects = false;
        assert!(follows_single_irc(&frame, &mut initial));
        let mut engine = TestEngine {
            report: initial.clone(),
            frame: &frame,
            references: Default::default(),
        };
        let found = discovery::discover(
            &frame.numbers,
            (initial, ()),
            &discovery::Options {
                accept_endpoint_conformers: true,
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
fn an_irc_end_follows_its_measured_geometry_and_labels_a_species_from_another_arrow() {
    use crate::app::xtb::ts::scheme::{
        plan::Plan,
        run::{Drawings, References},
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
    let drawings = Drawings::new(&doc);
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
    let drawn = backend.references.identity(found.drawn[&2]).unwrap();
    assert_eq!(drawn.atoms, [a, b]);
    assert_eq!(
        found.attempts[1].report.reactant.positions,
        observed.positions
    );
}

#[test]
fn one_stereo_unassigned_drawing_keeps_both_measured_enantiomers_and_their_connection() {
    use crate::app::xtb::ts::scheme::run::{Drawings, References};
    use reshiki::document::{Document, Point};

    let mut doc = Document::default();
    let carbon = doc.add_atom("C", Point::default());
    for (symbol, x, y) in [
        ("F", 42., 0.),
        ("Cl", 0., 42.),
        ("Br", -42., 0.),
        ("I", 0., -42.),
    ] {
        let atom = doc.add_atom(symbol, Point::new(x, y));
        doc.add_bond(carbon, atom, 1, "plain");
    }
    let drawings = Drawings::new(&doc);
    let (launch, done) = completion();
    let frame = Frame {
        numbers: vec![6, 9, 17, 35, 53],
        ..(*launch.frame).clone()
    };
    let [first, mirror] = tetrahedral_enantiomers();
    let refs = References::new(&drawings);
    let label = refs.identify(&frame, &first).unwrap();
    assert_eq!(refs.identify(&frame, &mirror), Some(label));

    for first_is_reactant in [false, true] {
        let mut initial = done.report.clone();
        initial.reactant = first.clone();
        initial.product = mirror.clone();
        if !first_is_reactant {
            initial.reactant.positions[3] += 20.; // Dissociate F from the reactant.
        }
        initial.product.positions[12] += 20.; // Dissociate I from the product.
        initial.ts = ts::Minimum {
            energy: -4.,
            ..first.clone()
        };
        initial.path = vec![
            initial.reactant.clone(),
            initial.ts.clone(),
            initial.product.clone(),
        ];
        for (branch, end) in initial
            .irc
            .as_mut()
            .unwrap()
            .iter_mut()
            .zip([&first, &mirror])
        {
            branch.end = end.clone();
            branch.path = vec![end.clone()];
            branch.reached = ts::Reached::Other;
        }
        assert!(follows_single_irc(&frame, &mut initial));
        let mut engine = TestEngine {
            report: initial.clone(),
            frame: &frame,
            references: References::new(&drawings),
        };
        let found = discovery::discover(
            &frame.numbers,
            (initial, ()),
            &discovery::Options {
                accept_endpoint_conformers: true,
                max_searches: 1,
                ..Default::default()
            },
            &mut engine,
        )
        .unwrap();
        let (a, b) = if first_is_reactant { (0, 2) } else { (2, 3) };
        assert_eq!(found.minima.len(), b + 1);
        assert_eq!(found.minima[a], first);
        assert_eq!(found.minima[b], mirror);
        assert_eq!(found.drawn.get(&b), Some(&label));
        if !first_is_reactant {
            assert_eq!(found.drawn.get(&a), Some(&label));
        }
        assert_eq!(found.edges.len(), 1);
        let edge = &found.edges[0];
        assert!([(a, b), (b, a)].contains(&(edge.reactant, edge.product)));
    }
}
