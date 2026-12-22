//! Exercise the normal app flow with fabricated worker events.
use super::{job::Progress, *};
use crate::app::xtb::{
    palette, results, run,
    tests::{f32s, model},
};
use reshiki::document::Document;
use reshiki::geometry::Point3;
use reshiki::qcdata::{Endpoints, Status, Trajectory, Vibrations};
use reshiki::reactions::ts_plan;
use reshiki::science::Launch;

#[cfg(feature = "test-fixtures")]
mod search_presentation;

fn send(app: &mut App, action: XtbAction) {
    let _ = app.update(Message::Xtb(action));
}

pub(super) fn configure_batch_capture(app: &mut App) {
    app.appearance.energy_unit = Default::default();
    app.xtb.settings.threads = 2;
    app.xtb_set_level(Level::gas(reshiki::qcdata::XtbMethod::Gfn2Xtb));
}

pub(super) fn batch_capture(case: &str, event: &str, index: usize) -> serde_json::Value {
    include_str!("../../../reaction_energy/tests/desktop-batch-capture.txt")
        .lines()
        .filter_map(|line| {
            let (label, json) = line.split_once('\t')?;
            if label != case {
                return None;
            }
            let mut value: serde_json::Value = serde_json::from_str(json).unwrap();
            value.as_object_mut()?.remove(event)
        })
        .nth(index)
        .unwrap_or_else(|| panic!("Missing batch capture {case} {event} {index}"))
}

pub(super) fn assert_batch_status(app: &App, captured: &serde_json::Value) {
    let expected = captured["status"]
        .as_str()
        .unwrap()
        .replace("⌘Z", &crate::app::shortcuts::undo_key());
    if let Some(prefix) = expected.strip_suffix(" · 0.0 s") {
        let (actual, elapsed) = app.status.rsplit_once(" · ").unwrap();
        assert_eq!(actual, prefix);
        assert!(elapsed.strip_suffix(" s").unwrap().parse::<f64>().is_ok());
    } else {
        assert_eq!(app.status, expected);
    }
}

/// Calculate as a user does: the first run of a map stops at its review.
fn calculate(app: &mut App, arrow: u64) {
    send(app, XtbAction::Ts(Action::Calculate(arrow)));
    if app.ts_review_visible() {
        send(
            app,
            XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
        );
    }
}

fn reaction_app(doc: Document, arrow: u64) -> App {
    let (mut app, _) = App::new();
    app.tab.doc = doc;
    app.tab.selected = vec![arrow];
    app.tab.busy = false;
    app
}

fn select(app: &mut App, arrow: u64) {
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![arrow])));
    assert_eq!(app.xtb_selected_reaction(), Some(arrow));
}

fn name_reactant(doc: &mut Document, arrow: u64, name: &str) {
    let atoms = reshiki::reaction_mapping::reaction(doc, arrow)
        .unwrap()
        .reactants[0]
        .atoms
        .clone();
    let identity = reshiki::naming::selected_identity(doc, &atoms)
        .unwrap()
        .smiles;
    reshiki::molecule_names::show(
        doc,
        &atoms,
        name.into(),
        identity,
        Default::default(),
        false,
    )
    .unwrap();
}

fn append_reaction(doc: &mut Document, name: &str) -> u64 {
    let (mut source, arrow) = card::tests::claisen();
    name_reactant(&mut source, arrow, name);
    reshiki::editing::append_preserving_layout(
        doc,
        &source,
        reshiki::document::Point::new(0., 160.),
    );
    doc.reactions.last().unwrap().arrow
}

fn start() -> (App, u64) {
    let (doc, arrow) = card::tests::claisen();
    let mut app = reaction_app(doc, arrow);
    app.tab.xtb.ts_card.reaction_energy = false;
    calculate(&mut app, arrow);
    let plan = ts_plan::plan(&app.tab.doc, arrow).unwrap();
    assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, plan.start_atoms);
    assert!(app.tab.model_job.is_some());
    (app, arrow)
}

fn finish_model(app: &mut App) {
    let order = app.model_atoms();
    let mut positions: Vec<_> = (0..order.len())
        .map(|i| Point3 {
            x: i as f64 * 1.4,
            y: 0.,
            z: 0.,
        })
        .collect();
    let mut parents = vec![];
    for (index, id) in order.iter().enumerate() {
        let hydrogens = match app.tab.doc.atom(*id).unwrap().map_num {
            1 | 4 | 6 => 2,
            2 | 5 => 1,
            3 => 0,
            map => panic!("unexpected Claisen map number {map}"),
        };
        for hydrogen in 0..hydrogens {
            positions.push(Point3 {
                x: positions[index].x,
                y: if hydrogen == 0 { 1. } else { -1. },
                z: 0.,
            });
            parents.push(index);
        }
    }
    assert_eq!(
        parents.len(),
        8,
        "the Claisen model includes every hydrogen"
    );
    let _ = app.finish_model(positions, parents);
    assert!(
        app.tab.xtb.run.as_ref().unwrap().launch.is_some(),
        "{}",
        app.status
    );
    let run = app.tab.xtb.run.as_ref().unwrap();
    let launch = run.launch.as_ref().unwrap();
    if let Some(ts) = &run.ts {
        assert_eq!(launch.frame.numbers.len(), ts.request.plan.atoms);
    }
    assert_eq!(launch.frame.numbers.iter().filter(|&&z| z == 1).count(), 8);
}

#[test]
fn default_calculate_keeps_the_failure_visible_and_delivers_endpoint_energy() {
    let (doc, arrow) = card::tests::claisen();
    let mut app = reaction_app(doc, arrow);
    assert!(app.tab.xtb.ts_card.reaction_energy && app.tab.xtb.ts_card.barrier);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    complete(&mut app);
    rerun_with_failed_barrier(&mut app, arrow);
}

#[tokio::test]
async fn octatriene_profile_uses_independent_endpoints_after_an_unverified_search() {
    use iced::futures::StreamExt;
    use std::path::PathBuf;

    let bytes = include_bytes!("../../../../tests/fixtures/octatriene-energy-profile.rsk");
    let opened = crate::app::files::prepare_contents(
        PathBuf::from("octatriene-energy-profile.rsk"),
        Ok(bytes.to_vec()),
    )
    .await;
    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(opened));
    assert!(!app.error, "{}", app.status);
    let arrow = app.tab.doc.arrows[0].id;
    select(&mut app, arrow);
    configure_batch_capture(&mut app);
    let task = app.update(Message::Xtb(XtbAction::Ts(Action::Calculate(arrow))));
    let mut mapping = iced_runtime::task::into_stream(task).unwrap();
    while !app.ts_review_visible() {
        let action = mapping.next().await.expect("atom mapping opens review");
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    send(
        &mut app,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    finish_octatriene_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let unverified = Arc::make_mut(&mut report);
    unverified.extras.connects = false;
    unverified.result.status = Status::NotConverged {
        reason: "saddle refinement did not converge".into(),
    };
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );

    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    assert!(!answer.presentation.as_ref().unwrap().reliable());
    assert!(app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    let pending_search_energy = answer.search_energies.map(|(_, energy)| energy);
    let search_energy = view::reaction_energy_kcal(answer.result.unwrap()).unwrap();
    let refusal = Some("The transition-state refinement did not converge.");
    assert_eq!(app.xtb_energy_result(arrow, answer.result).1, refusal);

    // Making results lighter replaces the saved search while the batch runs.
    let mut lighter = app.tab.doc.clone();
    let stored = lighter
        .science
        .results
        .iter_mut()
        .find(|stored| Arc::ptr_eq(&stored.result, answer.result.unwrap()))
        .unwrap();
    stored.keep_full = true;
    assert_eq!(reshiki::science::make_lighter(&mut lighter), 1);
    app.xtb_follow_results(&lighter);
    let before = std::mem::replace(&mut app.tab.doc, lighter);
    app.changed(before);

    for index in 0..2 {
        assert_batch_status(&app, &batch_capture("octatriene", "job", index));
        if app.tab.model_job.is_some() {
            finish_octatriene_model(&mut app);
        }
        let positions = app
            .tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .launch
            .as_ref()
            .unwrap()
            .frame
            .positions_angstrom
            .clone();
        app.xtb_test_finish_optimization(&positions, &positions);
        // The synthetic geometry cannot establish the wedge stereochemistry.
        if matches!(
            app.tab.xtb.outcome,
            Some(crate::app::xtb::Outcome::Review(_))
        ) {
            let review = batch_capture("octatriene", "review", 0);
            assert_batch_status(&app, &review);
            assert_eq!(
                app.tab.xtb.energy_state.progress().as_deref(),
                review["progress"].as_str()
            );
            send(&mut app, XtbAction::ApplyAnyway);
        }
    }
    assert!(!app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    let independent_energy = answer.batch.unwrap().totals.energy;
    assert_eq!(independent_energy, 0.);
    assert_ne!(independent_energy, search_energy);
    app.xtb_place_energy_profile(Some(arrow));
    assert_octatriene_profile(&app, independent_energy);
    assert_batch_status(&app, &batch_capture("octatriene", "final", 0));

    let bytes = app.tab.doc.file_json().unwrap();
    let stamp: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    eprintln!("Octatriene: stamped version {}", stamp["version"]);
    assert_eq!(stamp["version"], reshiki::document::INDEPENDENT_ENDPOINTS);
    let opened =
        crate::app::files::prepare_contents(PathBuf::from("octatriene-saved.rsk"), Ok(bytes)).await;
    let (mut reopened, _) = App::new();
    let _ = reopened.update(Message::FilePrepared(opened));
    assert!(!reopened.error, "{}", reopened.status);
    select(&mut reopened, arrow);
    let answer = reopened.xtb_resolve_reaction(&reopened.tab.doc, arrow, None);
    assert_eq!(answer.presentation.unwrap().reason.as_deref(), refusal);
    let reopened_energy = answer
        .batch
        .map(|batch| batch.totals.energy)
        .or(answer.search_energies.map(|(_, energy)| energy));
    assert_eq!(reopened_energy, Some(independent_energy));

    // Remove the existing figure so placement must read the saved result.
    reopened
        .tab
        .doc
        .graphics
        .retain(|graphic| graphic.energy_profile.is_none());
    reopened.xtb_place_energy_profile(Some(arrow));
    assert_octatriene_profile(&reopened, independent_energy);
    assert_eq!(pending_search_energy, None);
}

fn finish_octatriene_model(app: &mut App) {
    let atoms = app.model_atoms();
    let mut positions: Vec<_> = atoms
        .iter()
        .map(|id| {
            let atom = app.tab.doc.atom(*id).unwrap();
            Point3 {
                x: f64::from(atom.position.x) / 15.,
                y: f64::from(atom.position.y) / 15.,
                z: 0.,
            }
        })
        .collect();
    let mut parents = Vec::new();
    for (index, id) in atoms.into_iter().enumerate() {
        for h in 0..app.tab.doc.atom(id).unwrap().explicit_h {
            let point = positions[index];
            positions.push(Point3 {
                z: f64::from(h) + 1.,
                ..point
            });
            parents.push(index);
        }
    }
    let _ = app.finish_model(positions, parents);
}

fn assert_octatriene_profile(app: &App, energy: f64) {
    let profile = app
        .selected_energy_profile()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert_eq!(profile.steps.len(), 1);
    assert!(profile.steps[0].transition.is_none());
    assert_eq!(profile.states.last().unwrap().energy_kcal, energy);
}

#[test]
fn verified_combined_search_keeps_its_path_energy_without_an_endpoint_batch() {
    let (doc, arrow) = card::tests::claisen();
    let mut app = reaction_app(doc, arrow);
    assert!(app.tab.xtb.ts_card.reaction_energy && app.tab.xtb.ts_card.barrier);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    complete(&mut app);

    assert!(!app.tab.xtb.energy_state.in_progress());
    assert!(!app.xtb_running());
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    assert!(answer.presentation.unwrap().reliable());
    assert!(answer.batch.is_none());
    assert_eq!(
        answer.search_energies.map(|(_, energy)| energy),
        view::reaction_energy_kcal(answer.result.unwrap())
    );
    assert!(answer.search_energies.map(|(_, energy)| energy).is_some());
}

#[test]
fn place_uses_the_new_endpoint_energy_after_a_discovered_path_and_a_failed_rerun() {
    let (mut app, arrow, _) = irc_profile::canceled_path_fixture(|_, _| {});
    rerun_with_failed_barrier(&mut app, arrow);
    assert_eq!(
        app.xtb_place_profile_label(arrow),
        "Place endpoint energies"
    );
    app.xtb_place_energy_profile(Some(arrow));
    let profile = app
        .selected_energy_profile()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert_eq!(profile.steps.len(), 1);
    assert!(profile.steps[0].transition.is_none());
    assert_eq!(profile.states.last().unwrap().energy_kcal, 0.);
    let path = app.xtb_path_profile(scheme::PathSource::Single).unwrap();
    assert_eq!(path.steps.len(), 2);
}

fn rerun_with_failed_barrier(app: &mut App, arrow: u64) {
    let previous = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    calculate(app, arrow);
    let serial = app.tab.xtb.run.as_ref().unwrap().serial;
    send(
        app,
        XtbAction::TsEvent(
            serial,
            Event::Done(Err(state::Failure::Other("test TS worker failed".into()))),
        ),
    );
    assert!(app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    let refusal = Some("test TS worker failed");
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    assert_eq!(app.xtb_energy_result(arrow, answer.result).1, refusal);
    assert!(Arc::ptr_eq(answer.result.unwrap(), &previous));
    finish_fallback_endpoints(app);
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    assert_eq!(app.xtb_energy_result(arrow, answer.result).1, refusal);
    assert_eq!(answer.batch.unwrap().totals.energy, 0.);
    assert!(Arc::ptr_eq(answer.result.unwrap(), &previous));
}

fn finish_fallback_endpoints(app: &mut App) {
    for _ in 0..2 {
        if app.tab.model_job.is_some() {
            finish_model(app);
        }
        let positions = app
            .tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .launch
            .as_ref()
            .unwrap()
            .frame
            .positions_angstrom
            .clone();
        app.xtb_test_finish_optimization(&positions, &positions);
    }
}

#[tokio::test]
async fn finer_retry_uses_the_failed_barrier_count_after_endpoint_energy_finishes() {
    let (doc, arrow) = card::tests::claisen();
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let request = &run.ts.as_ref().unwrap().request;
    assert_eq!(request.images, 15);
    assert!(request.endpoint_fallback.is_some());
    send(
        &mut app,
        XtbAction::TsEvent(
            serial,
            Event::Done(Err(state::Failure::Other("test TS worker failed".into()))),
        ),
    );
    assert!(app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    finish_fallback_endpoints(&mut app);
    assert!(!app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    assert!(app.xtb_energy_result(arrow, None).0.is_some());
    assert!(matches!(
        app.tab.xtb.outcome,
        Some(crate::app::xtb::Outcome::Done { .. })
    ));

    assert_eq!(app.xtb_finer_path_images(arrow), Some(21));
    let ui = card::tests::ViewHarness::new().await;
    let retry = ui
        .activate(app.predict_inspector(), "xtb-ts-rerun")
        .expect("Results still offer a finer path");
    let _ = app.update(retry);
    send(
        &mut app,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    let retry = &app
        .tab
        .xtb
        .run
        .as_ref()
        .unwrap()
        .ts
        .as_ref()
        .unwrap()
        .request;
    assert_eq!(retry.images, 21);
}

#[tokio::test]
async fn combined_run_shows_separated_energy_and_failed_barrier_recovery_in_results() {
    let ui = card::tests::ViewHarness::new().await;
    // A failed search, and one that stored an unreliable candidate.
    for stored in [false, true] {
        let (doc, arrow) = card::tests::claisen();
        let mut app = reaction_app(doc, arrow);
        assert!(app.tab.xtb.ts_card.reaction_energy && app.tab.xtb.ts_card.barrier);
        calculate(&mut app, arrow);
        finish_model(&mut app);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        let done = if stored {
            let mut report = example_report(run.launch.as_ref().unwrap());
            let candidate = Arc::get_mut(&mut report).unwrap();
            candidate.extras.connects = false;
            candidate.result.status = Status::NotConverged {
                reason: "saddle refinement did not converge".into(),
            };
            Event::Done(Ok(report))
        } else {
            Event::Done(Err(state::Failure::Other("test TS worker failed".into())))
        };
        send(&mut app, XtbAction::TsEvent(serial, done));
        finish_fallback_endpoints(&mut app);
        assert!(!app.tab.xtb.energy_state.in_progress(), "{}", app.status);

        // Results lead, without Edit setup: the separated-species ΔE, then
        // why the barrier is missing and the ways on.
        assert!(app.xtb_results_mode(), "{stored}");
        let texts = ui.inspect(app.predict_inspector()).texts;
        let has = |wanted: &str| texts.iter().any(|text| text.starts_with(wanted));
        for wanted in [
            "ΔE ",
            "No reliable transition state found.",
            "Try again with a finer path",
            "Show what was found",
        ] {
            assert!(has(wanted), "{stored}: {wanted} missing from {texts:?}");
        }
        assert!(matches!(
            ui.activate(app.predict_inspector(), "xtb-ts-rerun"),
            Some(Message::Xtb(XtbAction::Ts(Action::Retry(id, Retry::FinerPath)))) if id == arrow
        ));
        assert!(matches!(
            ui.activate(app.predict_inspector(), "xtb-ts-card-path"),
            Some(Message::Xtb(XtbAction::Ts(Action::Card(
                card::Action::ShowPath
            ))))
        ));

        // Edit setup stays setup: the outcome is left to Results.
        send(&mut app, XtbAction::Setup(true));
        let setup = ui.inspect(app.predict_inspector()).texts;
        assert!(
            (setup.iter()).all(|text| text != "No reliable transition state found."),
            "{stored}: {setup:?}"
        );
    }
}

#[test]
fn barrier_result_places_the_start_model_under_its_species() {
    let (mut doc, arrow) = card::tests::claisen();
    let product = doc.reactions[0].products[0].atoms[2];
    doc.atom_mut(product).unwrap().position.y = 75.;
    let agent = doc.add_atom("O", reshiki::document::Point::new(50., 100.));
    doc.reactions[0]
        .agents
        .push(reshiki::reactions::Participant {
            atoms: vec![agent],
            coefficient: 1,
        });
    let caption = reshiki::molecule_names::show(
        &mut doc,
        &[agent],
        "water".into(),
        "O".into(),
        Default::default(),
        false,
    )
    .unwrap();
    let reaction = &doc.reactions[0];
    let objects = [vec![arrow], vec![caption]]
        .into_iter()
        .chain(
            reshiki::reactions::Role::ALL
                .into_iter()
                .flat_map(|role| reaction.participants(role))
                .map(|participant| participant.atoms.clone()),
        )
        .collect::<Vec<_>>();
    let bounds = reshiki::scene::selections_bounds(&doc, &objects);
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    assert!(app.tab.doc.models.is_empty());
    let start = app.xtb_live_ts().unwrap().request.plan.start_atoms[0];
    complete(&mut app);

    let doc = &app.tab.doc;
    let (lo, hi) = reshiki::models3d::frame(doc, &doc.models[0]).unwrap();
    let (a, b) = bounds[objects.iter().position(|ids| ids.contains(&start)).unwrap()].unwrap();
    assert!(((lo.x + hi.x - a.x - b.x) / 2.).abs() < 0.01);
    assert!(lo.y >= b.y + doc.drawing_style.bond_length_world - 0.01);
    for (a, b) in bounds.into_iter().map(Option::unwrap) {
        let overlaps = lo.x < b.x && hi.x > a.x && lo.y < b.y && hi.y > a.y;
        assert!(!overlaps, "frame {lo:?}–{hi:?} covers {a:?}–{b:?}");
    }
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models.is_empty());
    assert!(app.tab.doc.science.results.is_empty());
}

#[test]
fn saved_path_model_preview_is_centered_under_the_arrow() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let original = app.tab.doc.clone();
    let atoms = original.reactions[0].reactants[0].atoms.clone();
    let (species_lo, species_hi) = reshiki::scene::selection_bounds(
        &Document {
            models: vec![],
            ..original.clone()
        },
        &atoms,
    )
    .unwrap();
    send(&mut app, XtbAction::Ts(Action::Image(1)));

    let doc = app.display_document();
    let (a, b) = doc
        .arrows
        .iter()
        .find(|item| item.id == arrow)
        .unwrap()
        .bounds();
    let (lo, hi) = reshiki::models3d::frame(doc, &doc.models[0]).unwrap();
    assert!(((lo.x + hi.x - a.x - b.x) / 2.).abs() < 0.01);
    assert!(lo.y >= b.y + doc.drawing_style.bond_length_world - 0.01);
    let (species_model_lo, species_model_hi) =
        reshiki::models3d::frame(doc, &doc.models[1]).unwrap();
    assert!((species_model_lo.y - lo.y).abs() < 0.01);
    assert!(
        ((species_model_lo.x + species_model_hi.x - species_lo.x - species_hi.x) / 2.).abs() < 0.01
    );
    assert_eq!(app.tab.doc, original);
}

fn example_report(launch: &Launch) -> Arc<job::Report> {
    let reactant = (*launch.frame).clone();
    let mut transition = reactant.clone();
    transition.positions_angstrom[0][2] += 0.5;
    let mut product = reactant.clone();
    product.positions_angstrom[0][2] += 1.;
    let mut computed = run::example_computed(-4.95777, 0.9);
    computed.settings.charge = reactant.charge;
    let mut result = computed
        .to_calc_result(&transition, CalcTask::Energy, &run::example_engine(), None)
        .unwrap();
    result.task = CalcTask::TransitionState;
    result.status = Status::Converged;
    result.input_frame = Some(launch.frame.hash());
    result.endpoints = Some(Endpoints {
        reactant: reactant.hash(),
        product: product.hash(),
    });
    result.vibrations = Some(Vibrations {
        frequencies_cm1: vec![-387.],
        ir_intensities_km_mol: vec![12.],
        modes: vec![],
        reduced_masses_amu: vec![],
        masses_amu: vec![],
    });
    result.trajectory = Some(Trajectory {
        rmsd_to_best_angstrom: Vec::new(),
        numbers: reactant.numbers.clone(),
        isotopes: reactant.isotopes.clone(),
        masses_amu: reactant.masses_amu.clone(),
        charge: reactant.charge,
        multiplicity: reactant.multiplicity,
        positions_angstrom: vec![],
        energies_hartree: vec![-5., -4.9, -5.02],
        labels: vec![],
        minimizer_energies_hartree: vec![],
        cluster_sizes: vec![],
    });
    result.run = Some(reshiki::qcdata::RunSummary {
        seconds: 2.,
        scf_iterations: vec![9, 4],
        finished: Some("2026-11-25T12:00:00Z".into()),
        search: None,
        transition_state: None,
    });
    let extras = Extras {
        endpoint_energies_hartree: [-5., -5.02],
        endpoint_thermo: None,
        neb_converged: true,
        candidate: None,
        reached_positions_angstrom: vec![],
        image_positions: [&reactant, &transition, &product]
            .map(|frame| frame.positions_angstrom.clone())
            .to_vec(),
        saddle_converged: true,
        num_imaginary: 1,
        diagnostics: vec![
            ("Method".into(), "IDPP → CI-NEB → P-RFO → IRC".into()),
            ("NEB".into(), "120 iterations · converged".into()),
        ],
        connects: true,
        climbing: 1,
        engine_imaginary: Some(-387.),
        worker_frequencies: vec![-387.],
        irc: None,
        forming: vec![],
        breaking: vec![],
    };
    Arc::new(job::Report {
        discovered: None,
        frames: vec![transition, reactant, product],
        result,
        extras,
        info: Default::default(),
    })
}

fn prepare_higher_order_candidate(report: &mut job::Report) {
    report.result.trajectory.as_mut().unwrap().energies_hartree =
        vec![-5., -4.99, -4.93, -4.96, -5.02];
    let images = &mut report.extras.image_positions;
    images.insert(1, images[0].clone());
    images.insert(3, images[2].clone());
    let positions = job::bohr(&report.frames[0].positions_angstrom);
    report.extras.candidate = Some(reshiki_optimize::ts::SaddleCandidate {
        hessian: vec![0.; positions.len() * positions.len()],
        positions,
    });
    report.extras.connects = false;
    report.extras.num_imaginary = 2;
    report.extras.worker_frequencies = vec![-387., -100.];
    let vibrations = report.result.vibrations.as_mut().unwrap();
    vibrations.frequencies_cm1 = report.extras.worker_frequencies.clone();
    vibrations.ir_intensities_km_mol = vec![12., 3.];
    report.result.status = Status::NotConverged {
        reason: "expected one imaginary frequency below -50 cm-1, found 2".into(),
    };
}

fn complete(app: &mut App) {
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    send(app, XtbAction::TsEvent(serial, Event::Done(Ok(report))));
}

#[test]
fn ts_keeps_start_model_notes_only_on_the_saved_model() {
    let (mut app, _) = start();
    finish_model(&mut app);
    let mut source = app.tab.doc.clone();
    let run = app.tab.xtb.run.as_mut().unwrap();
    assert!(run.generated.as_ref().unwrap().apply(&mut source));
    let mut model = source.models.remove(0);
    let note = "Captured starting geometry";
    model.notes = vec![note.into()];
    let key = run.model.unwrap();
    let staged = reshiki::calculation_model::CalculationModel::new(&app.tab.doc, model, None);
    app.xtb_stage_model(key, staged);
    let _ = app.xtb_launch();
    let run = app.tab.xtb.run.as_ref().unwrap();
    assert_eq!(run.generated.as_ref().unwrap().notes(), [note]);
    assert!(run.model_notes.is_empty());
    complete(&mut app);
    assert_eq!(app.tab.doc.models[0].notes, [note]);
    let Some(super::super::Outcome::Done { notes, .. }) = &app.tab.xtb.outcome else {
        panic!("{}", app.status);
    };
    assert!(notes.is_empty());
    assert!(
        !serde_json::to_string(&app.tab.doc.science)
            .unwrap()
            .contains(note)
    );
}

#[test]
fn transition_state_status_follows_energy_units_and_clears_on_molecule_selection() {
    use crate::appearance::EnergyUnit;

    let (mut app, _) = start();
    finish_model(&mut app);
    complete(&mut app);
    assert_eq!(
        app.status,
        "Transition state · GFN2-xTB · ΔE‡ 26.5 kcal/mol"
    );
    let _ = app.update(Message::Settings(
        crate::app::settings_page::Action::EnergyUnit(EnergyUnit::KjPerMol),
    ));
    assert_eq!(app.status, "Transition state · GFN2-xTB · ΔE‡ 110.9 kJ/mol");
    let atom = app.tab.doc.reactions[0].reactants[0].atoms[0];
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![atom])));
    assert!(!app.status.contains("Transition state"), "{}", app.status);
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn narrow_reaction_card_shows_endpoint_energies_in_the_selected_unit() {
    use crate::appearance::EnergyUnit;

    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let ui = card::tests::ViewHarness::new().await.at_width(330.);
    for (unit, barrier, reaction) in [
        (EnergyUnit::KcalPerMol, "26.5", "−12.6"),
        (EnergyUnit::KjPerMol, "110.9", "−52.5"),
        (EnergyUnit::Ev, "1.15", "−0.54"),
    ] {
        app.appearance.energy_unit = unit;
        let card = ui.inspect(app.xtb_reaction_card(arrow));
        let displayed = |value: &str| {
            card.texts
                .iter()
                .position(|text| text == value)
                .unwrap_or_else(|| panic!("missing {value:?} in {:?}", card.texts))
        };
        // The energies lead; the Setup's level follows them. Its menu draws
        // the method without a text operation, so find the caption.
        let level = displayed("Level");
        let method = crate::app::xtb::state::unbroken("GFN2-xTB Barrier ΔE‡");
        let shown_unit = crate::app::xtb::state::unit(unit.label());
        for value in [&*method, barrier, reaction, &shown_unit] {
            assert!(displayed(value) < level);
        }
        assert!(card.semantics.duplicate_ids.is_empty());
    }
}

#[test]
fn selecting_reactions_switches_the_palette_and_restores_its_path_preview() {
    let (mut app, a) = start();
    finish_model(&mut app);
    complete(&mut app);
    let a_result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    let mut candidate = app.tab.doc.clone();
    let b = append_reaction(&mut candidate, "Second reactant");
    let c = append_reaction(&mut candidate, "Third reactant");
    app.try_replace_document(candidate, vec![a]).unwrap();

    select(&mut app, b);
    assert!(app.xtb_inspector_palette().is_none());
    calculate(&mut app, b);
    finish_model(&mut app);
    complete(&mut app);
    let b_result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(results::View::Log)),
    );

    select(&mut app, a);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &a_result
    ));
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
    send(&mut app, XtbAction::Ts(Action::Image(1)));
    assert!(app.xtb_step_preview().is_some());
    select(&mut app, b);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &b_result
    ));
    assert_eq!(app.tab.xtb.palette.view, results::View::Log);
    assert!(app.xtb_step_preview().is_none());
    select(&mut app, c);
    assert!(app.xtb_inspector_palette().is_none());
    select(&mut app, a);
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
    assert_eq!(app.xtb_step(), Some(1));
    assert!(app.xtb_step_preview().is_some());
}

#[test]
fn changing_a_fallback_molecule_tab_preserves_the_reaction_path_preview() {
    use super::super::tests::{MOVED, START, event, optimized, water};

    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let (mut molecule, _) = water(super::super::CalcTask::Optimize);
    event(&mut molecule, optimized(&START, &MOVED));
    let mut doc = app.tab.doc.clone();
    reshiki::editing::append_preserving_layout(
        &mut doc,
        &molecule.tab.doc,
        reshiki::document::Point::new(0., 200.),
    );
    let oxygen = doc.atoms.last().unwrap().id;
    app.try_replace_document(doc, vec![arrow]).unwrap();

    send(&mut app, XtbAction::Ts(Action::Image(1)));
    assert!(app.xtb_step_preview().is_some());
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![oxygen])));
    assert_eq!(
        app.xtb_shown().unwrap().stored.result.task,
        CalcTask::Optimize
    );
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(results::View::Summary)),
    );
    assert_eq!(app.tab.xtb.palette.view, results::View::Summary);
    assert!(app.xtb_step_preview().is_none());

    select(&mut app, arrow);
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
    assert_eq!(app.xtb_step(), Some(1));
    assert!(app.xtb_step_preview().is_some());
}

#[test]
fn saved_arrow_with_an_unrelated_attachment_stays_unbound() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let mut doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let other = append_reaction(&mut doc, "Unrelated reactant");
    let result = Arc::make_mut(&mut doc.science.results[0].result);
    result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .arrow = Some(other);
    let mut reopened = reaction_app(doc, other);
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    assert!(matches!(
        reopened.xtb_ts_card_result(other),
        card::ArrowResult::Missing
    ));
    assert!(reopened.xtb_shown().is_none());
    assert!(matches!(
        reopened.xtb_ts_card_result(arrow),
        card::ArrowResult::Missing
    ));
}

#[tokio::test]
#[ignore = "Opt-in desktop capture with a replayed geometry failure"]
async fn capture_invalid_saddle_geometry_failure() {
    let (mut app, _) = start();
    finish_model(&mut app);
    let serial = app.tab.xtb.run.as_ref().unwrap().serial;
    let reason = "Saddle refinement produced an unphysical geometry: atoms 5 and 6 are 0.164 Å apart. Try a finer path with more images.";
    send(
        &mut app,
        XtbAction::TsEvent(
            serial,
            Event::Done(Err(state::Failure::Other(reason.into()))),
        ),
    );
    assert!(app.tab.doc.science.results.is_empty());
    let ui = card::tests::ViewHarness::new().await;
    assert!(app.xtb_results_mode());
    let texts = ui.inspect(app.predict_inspector()).texts;
    // With no endpoint energy the failure card gives the reason directly.
    // Results still offers the finer-path retry above it.
    assert!(texts.iter().any(|line| line == reason), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|line| line == "Try again with a finer path"),
        "{texts:?}"
    );
    assert!(texts.iter().all(|line| line != "Transition state found"));

    if let Some(output) = std::env::var_os("RESHIKI_INVALID_SADDLE_CAPTURE") {
        use crate::app::InspectorTab;
        use crate::appearance::Mode;
        let size = iced::Size::new(1280., 820.);
        let _ = app.update(Message::WindowSize(size));
        let _ = app.show_inspector_tab(InspectorTab::Predict);
        app.xtb.page = super::super::Page::Xtb;
        for (theme, mode) in [("light", Mode::Light), ("dark", Mode::Dark)] {
            app.appearance.mode = mode;
            let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
            let file = std::path::Path::new(&output).join(format!("invalid-saddle-{theme}.png"));
            ui.capture(&app, Some(&file));
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn worker_and_storage_failures_show_before_the_previous_reaction_result() {
    let ui = card::tests::ViewHarness::new().await;
    for storage_failure in [false, true] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        complete(&mut app);
        let previous = Arc::clone(&app.xtb_shown().unwrap().stored.result);
        let mut candidate = app.tab.doc.clone();
        let other = append_reaction(&mut candidate, "Unrelated reactant");
        app.try_replace_document(candidate, vec![arrow]).unwrap();
        app.tab.xtb.ts_card.reaction_energy = false;
        calculate(&mut app, arrow);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        if storage_failure {
            let science = &mut app.tab.doc.science;
            let available = reshiki::science::MAX_SCIENCE_RECORDS
                - science.frames.len()
                - science.attachments.len();
            science
                .results
                .resize(available, science.results[0].clone());
            complete(&mut app);
        } else {
            send(
                &mut app,
                XtbAction::TsEvent(
                    serial,
                    Event::Done(Err(state::Failure::Crashed {
                        summary: "worker stopped".into(),
                        details: None,
                    })),
                ),
            );
        }
        let Some(super::super::Outcome::Failed(failed)) = &app.tab.xtb.outcome else {
            panic!("the attempt should have failed");
        };
        assert_eq!(failed.ts().unwrap().arrow, arrow);
        let (failure, _) = failed.explain(app.xtb_can_retry(failed));
        if storage_failure {
            assert!(failure.contains("would exceed"), "{failure}");
        }
        assert!(Arc::ptr_eq(
            &app.xtb_shown().unwrap().stored.result,
            &previous
        ));
        let title = format!(
            "Results · {}",
            app.xtb_reaction_label(arrow)
                .distinct_title()
                .unwrap_or_else(|| "C₅H₈O".into())
        );
        let palette = ui.inspect(app.xtb_inspector_palette().unwrap()).texts;
        let position = |text: &str| palette.iter().position(|item| item == text).unwrap();
        let earlier = palette
            .iter()
            .position(|text| text.starts_with("Previous result ("))
            .unwrap();
        assert!(position(&title) < position(&failure));
        assert!(position(&failure) < earlier);
        assert!(palette[earlier].contains("Nov 2026"));
        app.xtb.page = super::super::Page::Xtb;
        // Results lead with the failure and its recovery, Setup hidden.
        let shown = ui.inspect(app.predict_inspector()).texts;
        let at = |wanted: &str| shown.iter().position(|text| text == wanted).unwrap();
        assert!(at("Show what was found") < at(&palette[earlier]));
        assert!(at(&failure) < at(&palette[earlier]));
        assert!(!shown.iter().any(|text| text == "Reaction energy ΔE"));
        select(&mut app, other);
        assert!(app.xtb_inspector_palette().is_none());
        assert!(!ui.inspect(app.predict_inspector()).texts.contains(&failure));
        select(&mut app, arrow);
        assert!(Arc::ptr_eq(
            &app.xtb_shown().unwrap().stored.result,
            &previous
        ));
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn deselecting_keeps_the_failed_rerun_on_the_shown_reaction() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    app.tab.xtb.ts_card.reaction_energy = false;
    calculate(&mut app, arrow);
    let serial = app.tab.xtb.run.as_ref().unwrap().serial;
    send(
        &mut app,
        XtbAction::TsEvent(
            serial,
            Event::Done(Err(state::Failure::Crashed {
                summary: "worker stopped".into(),
                details: None,
            })),
        ),
    );

    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
    assert!(app.tab.selected.is_empty());
    assert_eq!(app.xtb_shown().unwrap().arrow, Some(arrow));

    let ui = card::tests::ViewHarness::new().await;
    let palette = ui.inspect(app.xtb_inspector_palette().unwrap()).texts;
    assert!(
        palette
            .iter()
            .any(|text| text == "The calculation stopped unexpectedly. Your drawing is safe.")
    );
    assert!(
        palette
            .iter()
            .any(|text| text.starts_with("Previous result ("))
    );
}

#[test]
fn an_unrelated_molecule_failure_does_not_interrupt_the_shown_ts_vibration() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let data = Arc::get_mut(&mut report).unwrap();
    let modes = &mut data.result.vibrations.as_mut().unwrap().modes;
    *modes = vec![0.; data.frames[0].numbers.len() * 3];
    modes[0] = 1.;
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let mut doc = app.tab.doc.clone();
    let other = doc.add_atom("O", reshiki::document::Point::new(0., 200.));
    app.try_replace_document(doc, vec![arrow]).unwrap();
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(results::View::Vibrations)),
    );
    assert!(app.xtb_vibration_preview().is_some());

    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![other])));
    app.xtb.settings.iterations = "invalid".into();
    send(&mut app, XtbAction::Run);
    assert_eq!(app.xtb_failed().unwrap().atoms, vec![other]);
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));

    assert_eq!(app.xtb_shown().unwrap().arrow, Some(arrow));
    assert!(app.xtb_failed().is_none());
    assert!(app.xtb_vibration_preview().is_some());
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn reopened_legacy_result_is_labelled_not_verified() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let mut doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let result = Arc::make_mut(&mut doc.science.results[0].result);
    result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .context = None;
    let mut reopened = reaction_app(doc, arrow);
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    assert!(reopened.xtb_shown().unwrap().stale);
    let ui = card::tests::ViewHarness::new().await;
    assert!(
        ui.inspect(reopened.xtb_inspector_palette().unwrap())
            .texts
            .iter()
            .any(|text| text.starts_with("Reaction freshness not verified"))
    );
}

fn reopened_reaction_card() -> (App, u64) {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let mut reopened = reaction_app(doc, arrow);
    reopened.inspector_open = true;
    reopened.inspector_tab = crate::app::InspectorTab::Predict;
    reopened.xtb.page = super::super::Page::Xtb;
    assert_eq!(reopened.xtb_reaction_bond_marks().len(), 2);
    (reopened, arrow)
}

#[test]
fn reopened_reaction_hides_saved_bond_changes_without_a_complete_drawn_map() {
    let (mut reopened, arrow) = reopened_reaction_card();
    let product = reopened.tab.doc.reactions[0].products[0].atoms[0];
    reopened.tab.doc.atom_mut(product).unwrap().map_num = 0;
    assert!(review::scheme_plan(&reopened.tab.doc, arrow).is_err());
    assert!(reopened.xtb_reaction_bond_marks().is_empty());
}

#[test]
fn reopened_reaction_hides_saved_bond_changes_after_claisen_map_renumbering() {
    let (mut reopened, arrow) = reopened_reaction_card();
    let doc = &mut reopened.tab.doc;
    let reactants = &doc.reactions[0].reactants[0].atoms;
    let (c1, c2) = (reactants[0], reactants[1]);
    doc.atom_mut(c1).unwrap().map_num = 0;
    doc.atom_mut(c2).unwrap().map_num = 1;
    let search = saved_search(&doc.science.results[0].result).unwrap();
    assert_eq!(
        search.context.as_ref().unwrap().reactant_chemistry,
        endpoint_chemistry(doc, &doc.reactions[0], Role::Reactant),
        "the chemistry fingerprint cannot validate saved atom map numbers"
    );
    assert!(review::scheme_plan(doc, arrow).is_err());
    assert!(reopened.xtb_reaction_bond_marks().is_empty());
}

#[test]
fn reopened_reaction_hides_saved_bond_changes_when_the_map_has_no_changes() {
    let (mut reopened, arrow) = reopened_reaction_card();
    let doc = &mut reopened.tab.doc;
    let reaction = &doc.reactions[0];
    let reactants = reaction.reactants[0].atoms.clone();
    let products = reaction.products[0].atoms.clone();
    let bonds: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|bond| {
            let a = reactants.iter().position(|&id| id == bond.a)?;
            let b = reactants.iter().position(|&id| id == bond.b)?;
            Some((products[a], products[b], bond.order))
        })
        .collect();
    doc.bonds
        .retain(|bond| !products.contains(&bond.a) || !products.contains(&bond.b));
    for (a, b, order) in bonds {
        doc.add_bond(a, b, order, "plain");
    }
    assert!(matches!(
        review::scheme_plan(doc, arrow),
        Err(ts_plan::TsPlanError::NoChange)
    ));
    assert!(reopened.xtb_reaction_bond_marks().is_empty());
}

#[test]
fn reopened_reaction_uses_current_bond_changes_after_valid_map_renumbering() {
    let (mut reopened, arrow) = reopened_reaction_card();
    let expected = reopened.xtb_reaction_bond_marks();
    for atom in &mut reopened.tab.doc.atoms {
        if atom.map_num == 6 {
            atom.map_num = 7;
        }
    }
    assert!(review::scheme_plan(&reopened.tab.doc, arrow).is_ok());
    assert_eq!(reopened.xtb_reaction_bond_marks(), expected);
}

#[test]
fn stale_result_keeps_its_saved_title_and_export_name() {
    let (mut doc, arrow) = card::tests::claisen();
    name_reactant(&mut doc, arrow, "allyl vinyl ether");
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    complete(&mut app);
    let mut doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let saved_title = saved_search(&doc.science.results[0].result)
        .unwrap()
        .context
        .as_ref()
        .unwrap()
        .title
        .clone();
    assert_eq!(saved_title, "allyl vinyl ether → C5H8O");
    name_reactant(&mut doc, arrow, "Renamed reactant");
    let product = doc.reactions[0].products[0].atoms[0];
    doc.atom_mut(product).unwrap().map_num = 0;
    let mut reopened = reaction_app(doc, arrow);
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    let shown = reopened.xtb_shown().unwrap();
    assert!(shown.stale);
    assert_ne!(reopened.xtb_reaction_label(arrow).title(), saved_title);
    assert_eq!(
        reopened.xtb_saved_reaction_title(&shown.stored.result, shown.arrow),
        saved_title
    );
    send(&mut reopened, XtbAction::Ts(Action::Export));
    let output = reopened.qc_output().unwrap();
    assert_eq!(output.main.name, "allyl-vinyl-ether-ts.gjf");
    assert!(output.main.text.contains(&saved_title));
}

#[test]
fn stepper_keeps_stage_times_across_interpolation_and_frequency_events() {
    let (mut app, _) = start();
    let live = app.tab.xtb.run.as_mut().unwrap().ts.as_mut().unwrap();
    let start = live.stage_started;
    let ms = Duration::from_millis;
    let states = |live: &Live, now| {
        live.steps(start + ms(now))
            .map(|(_, state)| state)
            .collect::<Vec<_>>()
    };
    use StepState::{Current, Done, Todo};

    assert_eq!(states(live, 350), [Current(ms(350)), Todo, Todo, Todo]);
    live.request.free_energy = true;
    live.advance(Stage::Endpoints, start + ms(700));
    live.advance(Stage::Idpp, start + ms(800));
    live.advance(Stage::Neb, start + ms(950));
    assert_eq!(
        states(live, 3100),
        [Done(Some(ms(800))), Current(ms(2300)), Todo, Todo, Todo]
    );
    live.advance(Stage::Saddle, start + ms(3100));
    live.advance(Stage::Saddle, start + ms(3700));
    live.advance(Stage::Irc, start + ms(3900));
    live.advance(Stage::Thermochemistry, start + ms(4400));
    assert_eq!(
        states(live, 4700),
        [
            Done(Some(ms(800))),
            Done(Some(ms(2300))),
            Done(Some(ms(800))),
            Done(Some(ms(500))),
            Current(ms(300))
        ]
    );
}

#[test]
fn candidate_retry_times_refinement_and_marks_an_untraced_irc_skipped() {
    let (mut app, _) = start();
    let run = app.tab.xtb.run.as_mut().unwrap();
    let serial = run.serial;
    let mut request = run.ts.as_ref().unwrap().request.clone();
    request.retry = Some(Retry::RefineHighest);
    request.free_energy = true;
    run.ts = Some(Live::new(request));
    let live = run.ts.as_mut().unwrap();
    let start = live.stage_started;
    use StepState::{Current, Done, Skipped, Todo};
    let states = |live: &Live, millis| {
        live.steps(start + Duration::from_millis(millis))
            .map(|(_, state)| state)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        states(live, 50),
        [
            Done(None),
            Done(None),
            Current(Duration::from_millis(50)),
            Todo,
            Todo
        ]
    );
    let _ = app.xtb_ts_event(serial, Event::Progress(Progress::IrcSkipped));
    let live = app.tab.xtb.run.as_mut().unwrap().ts.as_mut().unwrap();
    live.advance(Stage::Thermochemistry, start + Duration::from_millis(70));
    assert_eq!(
        states(live, 100),
        [
            Done(None),
            Done(None),
            Done(Some(Duration::from_millis(70))),
            Skipped,
            Current(Duration::from_millis(30))
        ]
    );
}

fn molecule_summary() -> (App, u64, Arc<CalcResult>) {
    use crate::app::xtb::tests::{START, event, water};
    let (mut app, molecule) = water(state::Task::Energy);
    event(
        &mut app,
        run::Event::Done(Ok(Arc::new(run::Report {
            engine: run::example_engine(),
            computed: run::example_computed(-5.07, 0.1),
            energy: -5.07,
            converged: true,
            positions: START.to_vec(),
            steps: 0,
            optimizers: vec![],
            energies: vec![-5.07],
            path: vec![],
            evaluations: vec![],
        }))),
    );
    assert_eq!(app.tab.xtb.palette.view, results::View::Summary);
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    (app, molecule, result)
}

#[tokio::test]
async fn live_path_keeps_the_title_captured_before_a_rename() {
    let (mut doc, arrow) = card::tests::claisen();
    name_reactant(&mut doc, arrow, "Original sample");
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    send(
        &mut app,
        XtbAction::Ts(Action::Card(card::Action::ShowPath)),
    );
    assert!(app.xtb_palette_live_ts().is_some());

    let before = app.tab.doc.clone();
    let atoms = reshiki::reaction_mapping::reaction(&app.tab.doc, arrow)
        .unwrap()
        .reactants[0]
        .atoms
        .clone();
    reshiki::linked_properties::rename(
        &mut app.tab.doc,
        &atoms,
        "Renamed sample",
        Default::default(),
        false,
    )
    .unwrap();
    app.changed(before);
    assert!(
        app.xtb_reaction_label(arrow)
            .title()
            .contains("Renamed sample")
    );
    let ui = card::tests::ViewHarness::new().await.at_width(330.);
    let texts = ui.inspect(app.xtb_inspector_palette().unwrap()).texts;
    assert!(
        texts
            .iter()
            .any(|text| text == "Results · Original sample → C₅H₈O"),
        "{texts:?}"
    );
}

#[test]
fn a_search_retains_an_unrelated_result_and_molecule_selection_leaves_the_live_path() {
    let (mut app, molecule, result) = molecule_summary();
    let arrow = append_reaction(&mut app.tab.doc, "Allyl vinyl ether");
    select(&mut app, arrow);
    calculate(&mut app, arrow);
    assert!(app.xtb_live_ts().is_some());
    assert!(app.xtb_palette_live_ts().is_none());
    assert_eq!(app.tab.xtb.palette.view, results::View::Summary);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
    finish_model(&mut app);

    send(
        &mut app,
        XtbAction::Ts(Action::Card(card::Action::ShowPath)),
    );
    assert!(app.xtb_palette_live_ts().is_some());
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
    assert!(app.xtb_shown().is_none());

    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![molecule])));
    assert!(
        app.xtb_live_ts().is_some(),
        "selection keeps the search running"
    );
    assert!(app.xtb_palette_live_ts().is_none());
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(results::View::Log)),
    );
    assert_eq!(app.tab.xtb.palette.view, results::View::Log);
    complete(&mut app);
    assert_eq!(app.tab.xtb.palette.view, results::View::Log);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
    assert!(matches!(
        app.xtb_ts_card_result(arrow),
        card::ArrowResult::Found(_)
    ));
}

#[test]
fn a_search_completion_keeps_an_unrelated_dock_when_the_live_path_was_not_chosen() {
    let (mut app, _, result) = molecule_summary();
    let arrow = append_reaction(&mut app.tab.doc, "Allyl vinyl ether");
    select(&mut app, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    app.tab.xtb.palette.collapsed = true;
    complete(&mut app);
    assert!(app.tab.xtb.palette.collapsed);
    assert_eq!(app.tab.xtb.palette.view, results::View::Summary);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
    assert!(matches!(
        app.xtb_ts_card_result(arrow),
        card::ArrowResult::Found(_)
    ));
}

#[test]
fn starting_a_different_reaction_keeps_the_saved_path_point_in_the_dock() {
    let (mut app, _) = start();
    finish_model(&mut app);
    complete(&mut app);
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    let other = append_reaction(&mut app.tab.doc, "Other reaction");
    send(&mut app, XtbAction::Ts(Action::Image(1)));
    // Its first run stops at the review. Until Run, the selection and the
    // dock stay on the saved result, and Cancel leaves them there.
    let selected = app.tab.selected.clone();
    send(&mut app, XtbAction::Ts(Action::Calculate(other)));
    assert!(app.ts_review_visible());
    for close in [false, true] {
        assert_eq!(app.tab.selected, selected);
        assert!(Arc::ptr_eq(
            &app.xtb_shown().unwrap().stored.result,
            &result
        ));
        if !close {
            send(
                &mut app,
                XtbAction::Ts(Action::ReviewSheet(review::Action::Cancel)),
            );
        }
    }
    calculate(&mut app, other);
    assert_eq!(app.xtb_live_ts().unwrap().request.arrow, other);
    assert!(app.xtb_palette_live_ts().is_none());
    assert_eq!(app.xtb_step(), Some(1));
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
    finish_model(&mut app);
    complete(&mut app);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
}

#[test]
fn a_search_opens_its_live_path_for_a_closed_empty_or_matching_dock() {
    let (mut app, _, _) = molecule_summary();
    send(&mut app, XtbAction::Palette(palette::Action::Close));
    let arrow = append_reaction(&mut app.tab.doc, "Allyl vinyl ether");
    select(&mut app, arrow);
    calculate(&mut app, arrow);
    assert!(app.tab.xtb.palette.open);
    assert!(
        app.xtb_palette_live_ts().is_some(),
        "the closed dock opens live"
    );

    let (mut app, arrow) = start();
    assert!(
        app.xtb_palette_live_ts().is_some(),
        "the empty dock opens live"
    );
    finish_model(&mut app);
    complete(&mut app);
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(results::View::Log)),
    );
    calculate(&mut app, arrow);
    assert!(
        app.xtb_palette_live_ts().is_some(),
        "this reaction's dock opens live"
    );
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
}

#[test]
fn live_path_has_the_full_dock_height_before_the_first_energies() {
    let size = iced::Size::new(1024., 700.);
    let expected = iced::Length::Fixed(palette::path_dock_height(size.height));
    let height = |app: &App| app.xtb_bottom_palette().unwrap().as_widget().size().height;
    for previous in [
        None,
        Some(results::View::Summary),
        Some(results::View::Path),
    ] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        complete(&mut app);
        app.xtb.dock.inspector = false;
        let _ = app.update(Message::WindowSize(size));
        send(
            &mut app,
            XtbAction::Palette(previous.map_or(palette::Action::Close, palette::Action::View)),
        );
        calculate(&mut app, arrow);
        assert!(app.xtb_palette_live_ts().is_some());
        assert_eq!(height(&app), expected, "{previous:?} dock before energies");
        let serial = app.tab.xtb.run.as_ref().unwrap().serial;
        send(
            &mut app,
            XtbAction::TsEvent(
                serial,
                Event::Progress(Progress::Neb {
                    iteration: 1,
                    energies: vec![-5., -4.93, -5.01],
                }),
            ),
        );
        assert_eq!(height(&app), expected, "{previous:?} dock with energies");
    }
}

#[tokio::test]
async fn running_path_shows_one_cancel_in_the_whole_window() {
    use iced::Size;

    for size in [Size::new(1024., 700.), Size::new(1280., 820.)] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        complete(&mut app);
        app.inspector_open = true;
        app.inspector_tab = crate::app::InspectorTab::Predict;
        app.xtb.page = crate::app::xtb::Page::Xtb;
        app.xtb.dock.inspector = false;
        let _ = app.update(Message::WindowSize(size));
        calculate(&mut app, arrow);
        let serial = app.tab.xtb.run.as_ref().unwrap().serial;
        send(
            &mut app,
            XtbAction::TsEvent(serial, Event::Progress(Progress::Stage(Stage::Neb))),
        );
        let ui = card::tests::ViewHarness::new().await.at_size(size);
        let waiting = ui.inspect(app.view());
        assert!(
            waiting
                .texts
                .iter()
                .any(|text| text == "Path appears after the first iteration")
        );
        send(
            &mut app,
            XtbAction::TsEvent(
                serial,
                Event::Progress(Progress::Neb {
                    iteration: 6,
                    energies: vec![-5., -4.97, -4.96, -4.92, -4.94, -4.99, -5.01],
                }),
            ),
        );

        let check_cancel = |app: &App, state: &str, expected: &str| {
            let snapshot = ui.inspect(app.view());
            let cancels: Vec<_> = snapshot
                .semantics
                .nodes
                .iter()
                .filter(|node| node.name == "Cancel" || node.name.starts_with("Cancel "))
                .collect();
            assert_eq!(cancels.len(), 1, "{size:?}, {state}: {cancels:?}");
            let cancel = cancels[0];
            assert_eq!(cancel.id, expected, "{size:?}, {state}");
            assert!(cancel.enabled, "{size:?}, {state}");
            let shown = cancel.visible_bounds.expect("Cancel is visible");
            assert!(
                shown.width + 0.5 >= cancel.bounds.width,
                "{size:?}, {state}"
            );
            assert!(
                shown.height + 0.5 >= cancel.bounds.height,
                "{size:?}, {state}"
            );
            if expected == "xtb-ts-cancel" {
                assert!(
                    snapshot
                        .texts
                        .iter()
                        .any(|text| text == "Finding a path · iteration 6")
                );
                assert!(snapshot.texts.iter().any(|text| text == "Previous run"));
            }
        };
        check_cancel(&app, "expanded", "xtb-path-cancel");
        send(&mut app, XtbAction::Palette(palette::Action::Collapse));
        check_cancel(&app, "collapsed", "xtb-ts-cancel");
        send(&mut app, XtbAction::Palette(palette::Action::Close));
        check_cancel(&app, "hidden", "xtb-ts-cancel");
        let _ = app.update(Message::ToggleInspector);
        check_cancel(&app, "inspector closed", "xtb.status.cancel");

        let _ = app.update(Message::ToggleInspector);
        send(
            &mut app,
            XtbAction::Ts(Action::Card(card::Action::ShowPath)),
        );
        send(&mut app, XtbAction::Palette(palette::Action::Dock));
        assert!(app.xtb.dock.inspector);
        check_cancel(&app, "docked in inspector", "xtb-path-cancel");
        let _ = app.update(Message::ToggleInspector);
        check_cancel(&app, "inspector dock closed", "xtb.status.cancel");
        let _ = app.update(Message::ToggleInspector);
        check_cancel(&app, "inspector dock restored", "xtb-path-cancel");
        send(&mut app, XtbAction::Palette(palette::Action::Close));
        check_cancel(&app, "inspector dock hidden", "xtb-ts-cancel");
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn running_reaction_keeps_molecule_summary_until_show_live_path_is_chosen() {
    let ui = card::tests::ViewHarness::new().await;
    let (mut app, _, result) = molecule_summary();
    let arrow = append_reaction(&mut app.tab.doc, "Allyl vinyl ether");
    select(&mut app, arrow);
    calculate(&mut app, arrow);
    assert!(Arc::ptr_eq(
        &app.xtb_shown().unwrap().stored.result,
        &result
    ));
    assert!(
        ui.inspect(app.xtb_inspector_palette().unwrap())
            .semantics
            .nodes
            .iter()
            .all(|node| node.id != "xtb-ts-path-profile")
    );
    let show_live = ui
        .activate(app.xtb_reaction_card(arrow), "xtb-ts-show-live-path")
        .expect("the stepper offers the live path");
    let _ = app.update(show_live);
    let inspect = |app: &App| {
        let snapshot = ui.inspect(app.xtb_inspector_palette().unwrap());
        assert!(
            snapshot
                .texts
                .iter()
                .any(|text| text.contains("Allyl vinyl ether"))
        );
        assert!(
            snapshot
                .semantics
                .nodes
                .iter()
                .any(|node| node.id == "xtb-results-path" && node.checked == Some(true))
        );
        snapshot
    };
    let snapshot = inspect(&app);
    assert!(
        snapshot
            .texts
            .iter()
            .any(|text| text == "Building both ends")
    );
    assert!(
        snapshot
            .semantics
            .nodes
            .iter()
            .any(|node| { node.id == "xtb-path-cancel" && node.enabled })
    );
    assert!(app.xtb_shown().is_none());
    finish_model(&mut app);
    let serial = app.tab.xtb.run.as_ref().unwrap().serial;
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Progress(Progress::Stage(Stage::Neb))),
    );
    for (iteration, energies) in [(0, vec![-5., -4.93, -5.01]), (1, vec![-5., -4.92, -5.02])] {
        send(
            &mut app,
            XtbAction::TsEvent(
                serial,
                Event::Progress(Progress::Neb {
                    iteration,
                    energies: energies.clone(),
                }),
            ),
        );
        assert_eq!(app.xtb_live_ts().unwrap().energies, energies);
    }
    let snapshot = inspect(&app);
    assert!(
        snapshot
            .texts
            .iter()
            .any(|text| text == "Finding a path · iteration 1")
    );
    assert!(snapshot.semantics.nodes.iter().any(|node| {
        node.id == "xtb-ts-path-profile"
            && node
                .name
                .starts_with("Live reaction path energy profile · 3 images")
            && node.name.contains("ΔE (kcal/mol)")
    }));
    complete(&mut app);
    let snapshot = inspect(&app);
    assert!(
        snapshot
            .semantics
            .nodes
            .iter()
            .any(|node| node.id == "xtb-ts-path-profile" && node.name.contains("TS‡ 26.5"))
    );
    assert_eq!(
        path_energies(&app.xtb_shown().unwrap().stored.result),
        [-5., -4.9, -5.02]
    );
}

#[test]
fn search_progress_and_finish_keep_the_drawing_and_open_a_previewable_path() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    Arc::get_mut(&mut report).unwrap().extras.diagnostics.push((
        "IRC +mode".into(),
        "reactant · downhill trace not converged · 10 points".into(),
    ));
    let reactant = f32s(&run.launch.as_ref().unwrap().frame.positions_angstrom);
    let selected = report.frames[0].positions_angstrom[0].map(|x| x as f32);
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Progress(Progress::Stage(Stage::Neb))),
    );
    send(
        &mut app,
        XtbAction::TsEvent(
            serial,
            Event::Progress(Progress::Neb {
                iteration: 120,
                energies: vec![-5., -4.96, -5.02],
            }),
        ),
    );
    assert_eq!(app.status, "GFN2-xTB · Finding a path · iteration 120");
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
    assert!(app.status.contains("ΔE‡ 26.5 kcal/mol"), "{}", app.status);
    assert!(!app.status.contains("62.8"), "{}", app.status);
    assert_eq!(model(&app.tab.doc), reactant);
    let shown = app.xtb_shown().unwrap();
    assert!(!shown.stale);
    assert_eq!(
        view::irc_path_detail(&shown.stored.result, shown.ts, shown.stale).as_deref(),
        Some("The path stopped after 10 steps on the reactant side.")
    );
    assert_eq!(
        results::View::available(&shown.stored.result),
        [
            results::View::Path,
            results::View::Summary,
            results::View::Vibrations,
            results::View::Log,
        ]
    );
    assert!(shown.method().contains("GFN2-xTB · axtb 0.2.0 · gas phase"));
    assert!(!shown.method().contains("CI-NEB"));
    send(&mut app, XtbAction::Ts(Action::Image(1)));
    assert_eq!(app.xtb_step(), Some(1));
    assert_eq!(model(app.display_document())[0], selected);
    send(&mut app, XtbAction::Palette(palette::Action::UseStep));
    assert_eq!(
        model(&app.tab.doc),
        reactant,
        "TS previews cannot be applied"
    );
    send(&mut app, XtbAction::Palette(palette::Action::StepBack));
    assert_eq!(model(app.display_document()), reactant);

    let file = app.tab.doc.file_json().unwrap();
    let before = app.tab.doc.clone();
    let product = app.tab.doc.reactions[0].products[0].atoms[0];
    app.tab.doc.atom_mut(product).unwrap().map_num = 0;
    app.changed(before);
    assert!(app.xtb_shown().unwrap().stale);
    send(&mut app, XtbAction::Ts(Action::Image(1)));
    assert_eq!(app.xtb_step(), Some(1));
    assert!(app.xtb_step_preview().is_none());

    let (mut reopened, _) = App::new();
    reopened.tab.doc = Document::from_native_file(&file).unwrap();
    reopened.tab.busy = false;
    reopened.tab.selected = vec![arrow];
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    assert_eq!(reopened.tab.xtb.palette.view, results::View::Path);
    let shown = reopened.xtb_shown().unwrap();
    assert!(shown.ts.is_none());
    let presentation = view::presentation(&shown.stored.result, None);
    assert!(presentation.reliable());
    assert_eq!(
        view::irc_path_detail(&shown.stored.result, None, shown.stale).as_deref(),
        Some("The path stopped after 10 steps on the reactant side.")
    );
    let search = saved_search(&shown.stored.result).unwrap();
    assert_eq!(search.arrow, Some(arrow));
    assert!(search.context.is_some());
    assert_eq!(
        search.mapping.formed[0].each_ref().map(|atom| atom.number),
        [1, 6]
    );
    assert!(
        view::search_log(
            &shown.stored.result,
            None,
            crate::appearance::EnergyUnit::default()
        )
        .contains("NEB: 120 iterations · converged")
    );
    assert!(
        view::search_log(
            &shown.stored.result,
            None,
            crate::appearance::EnergyUnit::default()
        )
        .contains("Worker frequencies (cm⁻¹): -387.0")
    );
    send(&mut reopened, XtbAction::Ts(Action::Image(1)));
    assert_eq!(reopened.xtb_step(), Some(1));
    assert!(reopened.xtb_step_preview().is_none());
    send(
        &mut reopened,
        XtbAction::Ts(Action::Retry(arrow, Retry::FinerPath)),
    );
    assert!(
        reopened.ts_review_open(),
        "reruns always require a fresh review"
    );
    assert!(!reopened.xtb_running());
    send(
        &mut reopened,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    assert!(!reopened.ts_review_open());
    assert_eq!(
        reopened
            .tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .ts
            .as_ref()
            .unwrap()
            .request
            .images,
        20
    );
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn failed_irc_reports_failure_and_opens_the_saved_candidate() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let failed = Arc::get_mut(&mut report).unwrap();
    failed.extras.connects = false;
    failed.result.status = Status::NotConverged {
        reason: "IRC failed: endpoint minimization reached its step limit".into(),
    };
    let energy = failed.result.energy_hartree;
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    assert_eq!(app.status, "GFN2-xTB · No reliable transition state found.");

    let ui = card::tests::ViewHarness::new().await;
    let texts = ui.inspect(app.xtb_reaction_card(arrow)).texts;
    assert!(texts.iter().any(|text| {
        text == "The reaction-path check could not finish: the endpoint optimization reached its step limit."
    }));
    assert!(texts.iter().any(|text| text == "Show what was found"));
    // Only the Calculate tick names the barrier; no barrier value is shown.
    assert!(
        texts
            .iter()
            .all(|text| !text.contains("ΔE‡") || text == "Barrier ΔE‡ (transition state)")
    );
    let action = ui
        .activate(app.xtb_reaction_card(arrow), "xtb-ts-card-path")
        .unwrap();
    let _ = app.update(action);
    let shown = app.xtb_shown().unwrap();
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);
    assert_eq!(shown.stored.result.energy_hartree, energy);
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn failure_card_primary_label_and_message_follow_the_reason() {
    let ui = card::tests::ViewHarness::new().await.at_width(330.);
    for (reason, modes, label) in [
        (view::IRC_RETURNS_TO_REACTANT, 1, "Check the atom map"),
        (
            "expected one imaginary frequency below -50 cm-1, found 2",
            2,
            "Refine from the highest point",
        ),
        (
            "IRC reaches the reactant and a different minimum",
            1,
            "Show where it leads",
        ),
        (
            "saddle refinement did not converge",
            1,
            "Try again with a finer path",
        ),
        (
            "IRC failed: endpoint step limit",
            1,
            "Try again with a finer path",
        ),
    ] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        let mut report = example_report(run.launch.as_ref().unwrap());
        let failed = Arc::get_mut(&mut report).unwrap();
        if modes >= 2 {
            prepare_higher_order_candidate(failed);
        }
        if label == "Show where it leads" {
            failed.extras.reached_positions_angstrom = failed.frames[2].positions_angstrom.clone();
        }
        failed.extras.connects = false;
        failed.extras.num_imaginary = modes;
        failed.result.status = Status::NotConverged {
            reason: reason.into(),
        };
        send(
            &mut app,
            XtbAction::TsEvent(serial, Event::Done(Ok(report))),
        );
        let card = || app.xtb_reaction_card(arrow);
        let snapshot = ui.inspect(card());
        assert!(snapshot.texts.iter().any(|text| text == label), "{reason}");
        assert!(
            snapshot
                .texts
                .iter()
                .any(|text| text == "Show what was found"),
            "{reason}"
        );
        let action = ui.activate(card(), "xtb-ts-rerun").unwrap();
        let target = match (label, action) {
            ("Check the atom map", Message::Xtb(XtbAction::Ts(Action::ReviewMap(id))))
            | (
                "Refine from the highest point",
                Message::Xtb(XtbAction::Ts(Action::Retry(id, Retry::RefineHighest))),
            )
            | ("Show where it leads", Message::Xtb(XtbAction::Ts(Action::ShowWhere(id))))
            | (
                "Try again with a finer path",
                Message::Xtb(XtbAction::Ts(Action::Retry(id, Retry::FinerPath))),
            ) => id,
            (_, action) => panic!("{label} dispatched {action:?}"),
        };
        assert_eq!(target, arrow);
        assert!(matches!(
            ui.activate(card(), "xtb-ts-card-path"),
            Some(Message::Xtb(XtbAction::Ts(Action::Card(
                card::Action::ShowPath
            ))))
        ));
    }
}

#[test]
fn show_where_previews_the_reached_geometry_even_after_reopening() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let failed = Arc::get_mut(&mut report).unwrap();
    failed.extras.connects = false;
    failed.result.status = Status::NotConverged {
        reason: "IRC reaches the reactant and a different minimum".into(),
    };
    let mut reached = failed.frames[2].positions_angstrom.clone();
    reached[0][2] += 0.25;
    failed.extras.reached_positions_angstrom = reached.clone();
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    for app in [&mut app, &mut reopened] {
        let original = model(&app.tab.doc);
        send(app, XtbAction::Ts(Action::ShowWhere(arrow)));
        assert_eq!(app.tab.xtb.palette.view, results::View::Path);
        assert!(app.xtb_reached_endpoint_selected());
        assert_eq!(
            model(app.display_document())[0],
            reached[0].map(|x| x as f32)
        );
        assert_eq!(model(&app.tab.doc), original);
        send(app, XtbAction::Palette(palette::Action::StepBack));
        assert_eq!(model(app.display_document()), original);
    }
}

#[test]
fn show_where_without_an_available_endpoint_preserves_the_current_selection() {
    for stale in [false, true] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        let mut report = example_report(run.launch.as_ref().unwrap());
        let failed = Arc::get_mut(&mut report).unwrap();
        if stale {
            failed.extras.reached_positions_angstrom = failed.frames[2].positions_angstrom.clone();
        }
        failed.extras.connects = false;
        failed.result.status = Status::NotConverged {
            reason: "IRC reaches the reactant and a different minimum".into(),
        };
        send(
            &mut app,
            XtbAction::TsEvent(serial, Event::Done(Ok(report))),
        );
        let file = app.tab.doc.file_json().unwrap();
        let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
        for current in [&mut app, &mut reopened] {
            if stale {
                let before = current.tab.doc.clone();
                let product = current.tab.doc.reactions[0].products[0].atoms[0];
                current.tab.doc.atom_mut(product).unwrap().map_num = 0;
                current.changed(before);
            }
            assert!(current.xtb_show_reaction_path(arrow));
            send(current, XtbAction::Ts(Action::Image(1)));
            current.tab.xtb.palette.view = results::View::Log;
            current.tab.xtb.palette.collapsed = true;
            let selected = current.tab.selected.clone();
            let displayed = model(current.display_document());
            let result = Arc::clone(&current.xtb_shown().unwrap().stored.result);
            assert_eq!(view::has_reached_endpoint(&result), stale);
            assert_eq!(current.xtb_shown().unwrap().stale, stale);
            send(current, XtbAction::Ts(Action::ShowWhere(arrow)));
            assert_eq!(current.tab.selected, selected);
            assert_eq!(current.xtb_step(), Some(1));
            assert!(!current.xtb_reached_endpoint_selected());
            assert_eq!(current.tab.xtb.palette.view, results::View::Log);
            assert!(current.tab.xtb.palette.collapsed);
            assert_eq!(model(current.display_document()), displayed);
            assert!(Arc::ptr_eq(
                &current.xtb_shown().unwrap().stored.result,
                &result
            ));
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn unavailable_endpoint_disables_show_where_on_the_card_and_path() {
    let ui = card::tests::ViewHarness::new().await;
    for stale in [false, true] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        let mut report = example_report(run.launch.as_ref().unwrap());
        let failed = Arc::get_mut(&mut report).unwrap();
        if stale {
            failed.extras.reached_positions_angstrom = failed.frames[2].positions_angstrom.clone();
        }
        failed.extras.connects = false;
        failed.result.status = Status::NotConverged {
            reason: "IRC reaches the reactant and a different minimum".into(),
        };
        send(
            &mut app,
            XtbAction::TsEvent(serial, Event::Done(Ok(report))),
        );
        let file = app.tab.doc.file_json().unwrap();
        let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
        for current in [&mut app, &mut reopened] {
            if stale {
                let before = current.tab.doc.clone();
                let product = current.tab.doc.reactions[0].products[0].atoms[0];
                current.tab.doc.atom_mut(product).unwrap().map_num = 0;
                current.changed(before);
            }
            let snapshot = ui.inspect(current.xtb_reaction_card(arrow));
            let command = snapshot
                .semantics
                .nodes
                .iter()
                .find(|node| node.id == "xtb-ts-rerun")
                .unwrap();
            assert_eq!(command.name, "Show where it leads");
            assert!(!command.enabled);
            assert!(
                ui.activate(current.xtb_reaction_card(arrow), "xtb-ts-rerun")
                    .is_none()
            );
            assert!(current.xtb_show_reaction_path(arrow));
            let path = || current.xtb_inspector_palette().expect("open Path palette");
            let snapshot = ui.inspect(path());
            let command = snapshot
                .semantics
                .nodes
                .iter()
                .find(|node| node.id == "xtb-ts-rerun-20")
                .unwrap();
            assert_eq!(command.name, "Show where it leads");
            assert!(!command.enabled);
            assert!(ui.activate(path(), "xtb-ts-rerun-20").is_none());
        }
    }
}

#[test]
fn live_and_reopened_frequency_disagreement_keep_the_specific_reason_and_finer_recovery() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let failed = Arc::get_mut(&mut report).unwrap();
    failed.extras.connects = false;
    failed.extras.worker_frequencies = vec![-387., -100.];
    let vibrations = failed.result.vibrations.as_mut().unwrap();
    vibrations.frequencies_cm1 = failed.extras.worker_frequencies.clone();
    vibrations.ir_intensities_km_mol = vec![12., 3.];
    failed.result.status = Status::NotConverged {
        reason: "engine/worker imaginary frequency counts disagree: engine 1, worker 2".into(),
    };
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    for current in [&mut app, &mut reopened] {
        let card::ArrowResult::Found(result) = current.xtb_ts_card_result(arrow) else {
            panic!("missing result");
        };
        let session = current.tab.xtb.ts_sessions.get(result).map(AsRef::as_ref);
        let presentation = view::presentation(result, session);
        assert_eq!(presentation.refined_kcal, None);
        assert_eq!(presentation.recovery, view::Recovery::FinerPath);
        assert_eq!(
            presentation.reason.as_deref(),
            Some("The two frequency checks disagree (engine 1, worker 2).")
        );
        send(
            current,
            XtbAction::Ts(Action::Retry(arrow, Retry::RefineHighest)),
        );
        send(
            current,
            XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
        );
        assert_eq!(
            current.xtb_live_ts().unwrap().request.retry,
            Some(Retry::FinerPath)
        );
    }
}

#[test]
fn missing_or_incomplete_session_candidate_uses_a_finer_path() {
    for missing in ["candidate", "band", "positions", "hessian"] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        let mut report = example_report(run.launch.as_ref().unwrap());
        let failed = Arc::get_mut(&mut report).unwrap();
        prepare_higher_order_candidate(failed);
        match missing {
            "candidate" => failed.extras.candidate = None,
            "band" => failed.extras.image_positions.clear(),
            "positions" => {
                failed.extras.candidate.as_mut().unwrap().positions.pop();
            }
            "hessian" => {
                failed.extras.candidate.as_mut().unwrap().hessian.pop();
            }
            _ => unreachable!(),
        }
        send(
            &mut app,
            XtbAction::TsEvent(serial, Event::Done(Ok(report))),
        );
        let card::ArrowResult::Found(result) = app.xtb_ts_card_result(arrow) else {
            panic!("missing result");
        };
        let session = app.tab.xtb.ts_sessions.get(result).map(AsRef::as_ref);
        assert_eq!(
            view::presentation(result, session).recovery,
            view::Recovery::FinerPath,
            "{missing}"
        );
        assert!(!app.xtb_ts_refinement_available(arrow), "{missing}");
        send(
            &mut app,
            XtbAction::Ts(Action::Retry(arrow, Retry::RefineHighest)),
        );
        send(
            &mut app,
            XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
        );
        assert_eq!(
            app.xtb_live_ts().unwrap().request.retry,
            Some(Retry::FinerPath),
            "{missing}"
        );
        assert!(app.xtb_live_ts().unwrap().energies.is_empty(), "{missing}");
    }
}

#[test]
fn changing_the_model_geometry_makes_the_saved_candidate_unavailable() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    prepare_higher_order_candidate(Arc::get_mut(&mut report).unwrap());
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    assert!(app.xtb_ts_refinement_available(arrow));
    app.tab.doc.models[0].atoms[0].xyz[2] += 0.25;
    assert!(!app.xtb_ts_refinement_available(arrow));
    send(
        &mut app,
        XtbAction::Ts(Action::Retry(arrow, Retry::RefineHighest)),
    );
    send(
        &mut app,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    assert_eq!(
        app.xtb_live_ts().unwrap().request.retry,
        Some(Retry::FinerPath)
    );
}

#[test]
fn refine_highest_resumes_current_band_and_reopened_result_uses_a_finer_path() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let failed = Arc::get_mut(&mut report).unwrap();
    prepare_higher_order_candidate(failed);
    let energies = failed
        .result
        .trajectory
        .as_ref()
        .unwrap()
        .energies_hartree
        .clone();
    let candidate = failed.extras.candidate.clone().unwrap();
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    for (current, expected) in [
        (&app, view::Recovery::RefineHighest),
        (&reopened, view::Recovery::FinerPath),
    ] {
        let card::ArrowResult::Found(result) = current.xtb_ts_card_result(arrow) else {
            panic!("missing saved result");
        };
        let session = current.tab.xtb.ts_sessions.get(result).map(AsRef::as_ref);
        assert_eq!(view::presentation(result, session).recovery, expected);
    }
    for app in [&mut app, &mut reopened] {
        send(
            app,
            XtbAction::Ts(Action::Retry(arrow, Retry::RefineHighest)),
        );
        assert!(app.ts_review_open());
        send(
            app,
            XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
        );
    }
    assert_eq!(app.xtb_live_ts().unwrap().energies, energies);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let Some(job::SearchPath::Saved {
        candidate: resumed, ..
    }) = app.xtb_ts_retry_path(
        &run.ts.as_ref().unwrap().request,
        run.launch.as_ref().unwrap(),
    )
    else {
        panic!("current session should retain its failed candidate");
    };
    assert_eq!(resumed, candidate);
    let run = reopened.tab.xtb.run.as_ref().unwrap();
    assert_eq!(
        run.ts.as_ref().unwrap().request.retry,
        Some(Retry::FinerPath)
    );
    assert!(matches!(
        reopened.xtb_ts_retry_path(
            &run.ts.as_ref().unwrap().request,
            run.launch.as_ref().unwrap()
        ),
        Some(job::SearchPath::Finer(11))
    ));
}

#[test]
fn finer_retry_increases_the_previous_path_density_until_the_cap() {
    assert_eq!(qcdata::finer_ts_images(24), 24);
    for (previous, expected) in [(3, Some(20)), (15, Some(21)), (20, Some(24)), (24, None)] {
        for saved in [false, true] {
            if previous == 3 && !saved {
                continue;
            }
            let (mut app, arrow) = start();
            finish_model(&mut app);
            let run = app.tab.xtb.run.as_mut().unwrap();
            let serial = run.serial;
            run.ts.as_mut().unwrap().request.images = previous;
            let outcome = if saved {
                let mut report = example_report(run.launch.as_ref().unwrap());
                let data = Arc::get_mut(&mut report).unwrap();
                data.result.status = Status::NotConverged {
                    reason: "Saddle refinement did not converge".into(),
                };
                data.result
                    .trajectory
                    .as_mut()
                    .unwrap()
                    .energies_hartree
                    .resize(previous, -5.);
                data.extras.saddle_converged = false;
                Ok(report)
            } else {
                Err(crate::app::xtb::state::Failure::Other(
                    "Search failed".into(),
                ))
            };
            send(&mut app, XtbAction::TsEvent(serial, Event::Done(outcome)));
            if saved {
                let file = app.tab.doc.file_json().unwrap();
                app = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
            }
            let button = view::Recovery::FinerPath.button(
                &app,
                "xtb-ts-rerun",
                Some(arrow),
                true,
                false,
                Action::ShowWhere(arrow),
            );
            assert_eq!(button.is_some(), expected.is_some(), "saved={saved}");
            send(
                &mut app,
                XtbAction::Ts(Action::Retry(arrow, Retry::FinerPath)),
            );
            let Some(expected) = expected else {
                assert!(!app.ts_review_open());
                assert!(!app.xtb_running());
                assert!(app.error);
                assert_eq!(
                    app.status,
                    "This search used the maximum of 24 path points. Check the atom map or endpoints, \
                     or use Recalculate to change the setup."
                );
                continue;
            };
            send(
                &mut app,
                XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
            );
            let run = app.tab.xtb.run.as_ref().unwrap();
            assert_eq!(
                run.ts.as_ref().unwrap().request.images,
                expected,
                "saved={saved}"
            );
        }
    }
}

#[test]
fn finer_retry_prefers_the_failed_search_count_over_an_older_band() {
    for (retry, expected) in [
        (None, 24),
        (Some(Retry::FinerPath), 24),
        (Some(Retry::RefineHighest), 21),
    ] {
        let (mut app, arrow) = start();
        finish_model(&mut app);
        let run = app.tab.xtb.run.as_ref().unwrap();
        let serial = run.serial;
        let mut report = example_report(run.launch.as_ref().unwrap());
        Arc::get_mut(&mut report)
            .unwrap()
            .result
            .trajectory
            .as_mut()
            .unwrap()
            .energies_hartree
            .resize(15, -5.);
        send(
            &mut app,
            XtbAction::TsEvent(serial, Event::Done(Ok(report))),
        );

        calculate(&mut app, arrow);
        let run = app.tab.xtb.run.as_mut().unwrap();
        let serial = run.serial;
        let request = &mut run.ts.as_mut().unwrap().request;
        request.images = 20;
        request.retry = retry;
        let result = Err(crate::app::xtb::state::Failure::Other(
            "Search failed".into(),
        ));
        send(&mut app, XtbAction::TsEvent(serial, Event::Done(result)));
        assert_eq!(
            app.xtb_finer_path_images(arrow),
            Some(expected),
            "{retry:?}"
        );
    }
}

#[test]
fn finer_retry_uses_the_saved_gfn2_band_after_gxtb_refinement() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    complete(&mut app);
    let source = app.tab.doc.science.results.last_mut().unwrap();
    let parent = Arc::make_mut(&mut source.result);
    let band = parent.trajectory.as_mut().unwrap();
    band.energies_hartree.resize(24, -5.);
    let id = parent.transition_state_id().unwrap();
    let mut child = source.clone();
    let refined = Arc::make_mut(&mut child.result);
    refined.trajectory = None;
    let qcdata::Settings::Xtb(settings) = &mut refined.settings else {
        panic!("expected xTB settings");
    };
    settings.method = XtbMethod::GXtb;
    let search = refined
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    search.method = XtbMethod::GXtb;
    search.refined_from = Some(id);
    app.tab.doc.science.results.push(child);

    let card::ArrowResult::Found(shown) = app.xtb_ts_card_result(arrow) else {
        panic!("expected the saved g-xTB result");
    };
    assert_eq!(saved_search(shown).unwrap().refined_from, Some(id));
    assert!(path_energies(shown).is_empty());
    assert_eq!(app.xtb_finer_path_images(arrow), None);
}

#[test]
fn every_rerun_requires_review_even_after_an_earlier_review_was_accepted() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );

    for _ in 0..2 {
        send(
            &mut app,
            XtbAction::Ts(Action::Retry(arrow, Retry::FinerPath)),
        );
        assert!(app.ts_review_open());
        assert!(!app.xtb_running());
        send(
            &mut app,
            XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
        );
        assert!(!app.ts_review_open());
        let request = &app
            .tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .ts
            .as_ref()
            .unwrap()
            .request;
        assert_eq!(request.arrow, arrow);
        assert_eq!(request.images, 20);
        send(&mut app, XtbAction::Cancel);
    }
}

#[test]
fn reopened_endpoint_charge_makes_the_result_stale_and_requires_review() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    assert_eq!(reopened.xtb_shown().unwrap().frame.charge, 0);

    let before = reopened.tab.doc.clone();
    let product = reopened.tab.doc.reactions[0].products[0]
        .atoms
        .iter()
        .copied()
        .find(|&id| reopened.tab.doc.atom(id).unwrap().element == "O")
        .unwrap();
    let atom = reopened.tab.doc.atom_mut(product).unwrap();
    atom.charge = 2;
    atom.no_implicit = true;
    reopened.changed(before);
    assert!(ts_plan::plan_for_review(&reopened.tab.doc, arrow).is_ok());
    assert!(ts_plan::plan(&reopened.tab.doc, arrow).is_err());
    assert!(reopened.xtb_shown().unwrap().stale);

    send(
        &mut reopened,
        XtbAction::Ts(Action::Retry(arrow, Retry::FinerPath)),
    );
    assert!(reopened.ts_review_open());
    assert!(!reopened.xtb_running());
    send(
        &mut reopened,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    assert!(
        reopened.ts_review_open(),
        "the charge imbalance blocks Accept"
    );
    assert!(!reopened.xtb_running());
    send(
        &mut reopened,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Charge(0, "2".into()))),
    );
    send(
        &mut reopened,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    assert!(!reopened.ts_review_open());
    let run = reopened.tab.xtb.run.as_ref().unwrap();
    assert_eq!(run.config.charge, 2, "use the newly reviewed state");
    let request = &run.ts.as_ref().unwrap().request;
    assert_eq!(request.arrow, arrow);
    assert_eq!(request.images, 20);
}

#[test]
fn animate_dispatch_opens_the_imaginary_mode_and_previews_the_saddle_without_applying_it() {
    let (mut app, _) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    let report_data = Arc::get_mut(&mut report).unwrap();
    let axes = report_data.frames[0].numbers.len() * 3;
    let vibrations = report_data.result.vibrations.as_mut().unwrap();
    vibrations.frequencies_cm1.push(1200.);
    vibrations.ir_intensities_km_mol.push(5.);
    vibrations.modes = vec![0.; axes * 2];
    vibrations.modes[0] = 1.;
    vibrations.modes[axes + 1] = 1.;
    let saddle = report_data.frames[0].positions_angstrom.clone();
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    let before = app.tab.doc.clone();
    assert_ne!(
        model(&before),
        saddle
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect::<Vec<_>>()
    );

    for (inspector, action) in [
        (true, XtbAction::Ts(Action::Card(card::Action::Animate))),
        (
            false,
            XtbAction::Vibrations(super::super::vibrations::Action::AnimateImaginary),
        ),
    ] {
        send(&mut app, XtbAction::Ts(Action::Image(2)));
        assert_eq!(app.xtb_step(), Some(2));
        app.tab.xtb.vibrations.mode = 1;
        app.tab.xtb.vibrations.playing = false;
        app.tab.xtb.palette.open = false;
        app.tab.xtb.palette.collapsed = true;
        app.xtb.dock.inspector = inspector;
        app.inspector_open = false;
        app.inspector_tab = crate::app::InspectorTab::Reactions;
        send(&mut app, action);

        assert!(app.tab.xtb.palette.open);
        assert!(!app.tab.xtb.palette.collapsed);
        assert_eq!(app.tab.xtb.palette.view, results::View::Vibrations);
        assert!(Arc::ptr_eq(
            &app.xtb_shown().unwrap().stored.result,
            &result
        ));
        assert_eq!(app.tab.xtb.vibrations.mode, 0);
        assert!(app.tab.xtb.vibrations.playing);
        assert_eq!(app.xtb_step(), None, "Animate ends the path preview");
        if inspector {
            assert!(app.inspector_open);
            assert_eq!(app.inspector_tab, crate::app::InspectorTab::Predict);
            assert_eq!(app.xtb.page, super::super::Page::Xtb);
        }
        assert!(app.xtb_vibration_preview().is_some(), "{}", app.status);
        let equilibrium: Vec<_> = saddle.iter().map(|p| p.map(|x| x as f32)).collect();
        // The saddle plays on the canvas; the drawing itself is kept.
        assert!(std::ptr::eq(
            app.display_document(),
            app.xtb_vibration_preview().unwrap()
        ));
        assert_eq!(model(app.xtb_vibration_preview().unwrap()), equilibrium);
        for _ in 0..2 {
            send(
                &mut app,
                XtbAction::Vibrations(super::super::vibrations::Action::Tick),
            );
        }
        assert_ne!(model(app.xtb_vibration_preview().unwrap()), equilibrium);
        assert_eq!(app.tab.doc, before, "Animate keeps the accepted drawing");

        send(
            &mut app,
            XtbAction::Vibrations(super::super::vibrations::Action::PlaceArrows),
        );
        assert_eq!(app.tab.doc, before, "arrows cannot apply the TS saddle");
        send(
            &mut app,
            XtbAction::Palette(palette::Action::View(results::View::Path)),
        );
        assert!(app.xtb_vibration_preview().is_none());
        assert_eq!(model(app.display_document()), model(&before));
    }
}

#[test]
fn saved_ts_without_modes_uses_the_vibrations_recompute_at_its_saved_input_geometry() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );

    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    let shown = reopened.xtb_shown().unwrap();
    let result = Arc::clone(&shown.stored.result);
    assert!(reopened.xtb_modes(&result).is_none());
    let before = reopened.tab.doc.clone();

    let vibrations = XtbAction::Palette(palette::Action::View(results::View::Vibrations));
    send(&mut reopened, vibrations);
    assert!(reopened.tab.xtb.vibrations.recomputing(&result));

    send(
        &mut reopened,
        XtbAction::Palette(palette::Action::View(results::View::Path)),
    );
    assert!(!reopened.tab.xtb.vibrations.recomputing(&result));
    reopened.tab.xtb.vibrations.mode = 4;
    reopened.tab.xtb.vibrations.playing = false;
    send(
        &mut reopened,
        XtbAction::Ts(Action::Card(card::Action::Animate)),
    );
    assert_eq!(reopened.tab.xtb.palette.view, results::View::Vibrations);
    assert_eq!(reopened.tab.xtb.vibrations.mode, 0);
    assert!(reopened.tab.xtb.vibrations.playing);
    assert!(reopened.tab.xtb.vibrations.recomputing(&result));
    assert_eq!(reopened.tab.doc, before);

    let saddle = reopened
        .xtb_shown()
        .unwrap()
        .frame
        .positions_angstrom
        .clone();
    let mut report = super::super::tests::optfreq(&saddle, &saddle);
    report.computed.vibrations.as_mut().unwrap().frequencies_cm1 = vec![-387.];
    report.computed.normal_modes = vec![0.; saddle.len() * 3];
    report.computed.normal_modes[0] = 1.;
    let epoch = reopened.tab.file_epoch;
    // The first request above was canceled by leaving Vibrations. Animate
    // scheduled the second request, whose completion supplies these modes.
    send(
        &mut reopened,
        XtbAction::Vibrations(super::super::vibrations::Action::Recomputed(
            epoch,
            2,
            Ok(Arc::new(report)),
        )),
    );
    assert!(!reopened.tab.xtb.vibrations.recomputing(&result));
    assert!(reopened.xtb_modes(&result).is_some());
    assert!(reopened.xtb_vibration_preview().is_some());
    let equilibrium = saddle
        .iter()
        .map(|p| p.map(|x| x as f32))
        .collect::<Vec<_>>();
    assert!(std::ptr::eq(
        reopened.display_document(),
        reopened.xtb_vibration_preview().unwrap()
    ));
    assert_eq!(
        model(reopened.xtb_vibration_preview().unwrap()),
        equilibrium
    );
    for _ in 0..2 {
        send(
            &mut reopened,
            XtbAction::Vibrations(super::super::vibrations::Action::Tick),
        );
    }
    assert_ne!(
        model(reopened.xtb_vibration_preview().unwrap()),
        equilibrium
    );
    assert_eq!(
        reopened.tab.doc, before,
        "recomputed animation keeps the drawing"
    );
}

#[test]
fn reopened_ts_animate_does_not_guess_between_arrows_sharing_the_starting_molecule() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = example_report(run.launch.as_ref().unwrap());
    // Earlier files had no originating arrow recorded in the saved result.
    Arc::make_mut(&mut report).result.run = None;
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );

    let other = app.tab.doc.next_id();
    let mut other_arrow = app.tab.doc.arrows[0].clone();
    other_arrow.id = other;
    app.tab.doc.arrows.push(other_arrow);
    let mut reaction = app.tab.doc.reactions[0].clone();
    reaction.arrow = other;
    app.tab.doc.reactions.push(reaction);
    app.tab.doc.validate().unwrap();
    let file = app.tab.doc.file_json().unwrap();
    let shown = app.xtb_shown().unwrap();
    assert_eq!(matching_plans(&app.tab.doc, shown.atoms).count(), 2);
    assert!(unique_matching_plan(&app.tab.doc, shown.atoms).is_none());

    // The in-memory session still knows which arrow owns its result.
    send(&mut app, XtbAction::Ts(Action::Card(card::Action::Animate)));
    assert_eq!(app.tab.xtb.palette.view, results::View::Vibrations);
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(results::View::Path)),
    );
    app.tab.xtb.palette.open = false;
    app.tab.selected = vec![other];
    send(&mut app, XtbAction::Ts(Action::Card(card::Action::Animate)));
    assert!(!app.tab.xtb.palette.open);
    assert_eq!(app.tab.xtb.palette.view, results::View::Path);

    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    reopened.tab.selected = vec![reopened.tab.doc.reactions[0].reactants[0].atoms[0]];
    send(&mut reopened, XtbAction::Palette(palette::Action::Show));
    assert!(reopened.xtb_shown().unwrap().ts.is_none());
    assert!(reopened.xtb_shown().unwrap().arrow.is_none());
    assert!(reopened.xtb_shown().unwrap().stale);
    for candidate in [arrow, other] {
        reopened.tab.selected = vec![candidate];
        assert!(matches!(
            reopened.xtb_ts_card_result(candidate),
            card::ArrowResult::Ambiguous
        ));
        reopened.tab.xtb.palette.open = false;
        send(
            &mut reopened,
            XtbAction::Ts(Action::Card(card::Action::Animate)),
        );
        assert!(!reopened.tab.xtb.palette.open);
        assert_eq!(reopened.tab.xtb.palette.view, results::View::Path);
    }

    let before = reopened.tab.doc.clone();
    reopened
        .tab
        .doc
        .reactions
        .retain(|reaction| reaction.arrow != other);
    reopened.tab.doc.arrows.retain(|arrow| arrow.id != other);
    reopened.changed(before);
    reopened.tab.selected = vec![arrow];
    assert!(matches!(
        reopened.xtb_ts_card_result(arrow),
        card::ArrowResult::Found(_)
    ));
    send(
        &mut reopened,
        XtbAction::Ts(Action::Card(card::Action::Animate)),
    );
    assert!(
        reopened.tab.xtb.palette.open,
        "one matching arrow can show Animate"
    );
    assert_eq!(reopened.tab.xtb.palette.view, results::View::Vibrations);
}

#[test]
fn reopened_light_and_full_paths_become_stale_after_an_opposite_side_map_edit() {
    let (mut app, arrow) = start();
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    assert!(!app.xtb_shown().unwrap().stale);

    for keep_full in [false, true] {
        reshiki::science::set_keep_full(&mut app.tab.doc, 0, keep_full);
        let file = app.tab.doc.file_json().unwrap();
        let (mut reopened, _) = App::new();
        reopened.tab.doc = Document::from_native_file(&file).unwrap();
        reopened.tab.busy = false;
        reopened.tab.selected = vec![arrow];
        send(&mut reopened, XtbAction::Palette(palette::Action::Show));
        let shown = reopened.xtb_shown().unwrap();
        assert!(
            shown.ts.is_none(),
            "reload has no in-memory reaction session"
        );
        assert_eq!(shown.stored.keep_full, keep_full);
        assert!(!shown.stale, "the unchanged saved reaction is current");

        let before = reopened.tab.doc.clone();
        let product = reopened.tab.doc.reactions[0].products[0].atoms[0];
        assert!(
            !shown.atoms.contains(&Some(product)),
            "edit the opposite side"
        );
        reopened.tab.doc.atom_mut(product).unwrap().map_num = 0;
        reopened.changed(before);
        assert!(
            reopened.xtb_shown().unwrap().stale,
            "the reloaded result must see the changed product (keep_full={keep_full})"
        );
        let card::ArrowResult::Found(result) = reopened.xtb_ts_card_result(arrow) else {
            panic!("the edited map must not orphan the saved result");
        };
        let search = saved_search(result).unwrap();
        assert_eq!(
            search.mapping.formed[0].each_ref().map(|atom| atom.number),
            [1, 6]
        );
        send(
            &mut reopened,
            XtbAction::Ts(Action::Retry(arrow, Retry::FinerPath)),
        );
        assert!(!reopened.xtb_running(), "a stale reaction cannot be rerun");
    }
}

#[test]
fn path_previews_update_imported_interleaved_hydrogens_in_frame_order() {
    let (mut doc, launch) = interleaved_imported_model();
    let original = doc.models[0].clone();
    let mut image = (*launch.frame).clone();
    for (i, xyz) in image.positions_angstrom.iter_mut().enumerate() {
        xyz[2] += (i + 1) as f64 * 0.1;
    }

    preview_image(&mut doc, &launch.atoms, &launch.frame, &image).unwrap();

    let model = &doc.models[0];
    assert_eq!(model.frame_positions(), f32s(&image.positions_angstrom));
    assert_eq!(model.frame_sources(), launch.atoms);
    assert_eq!(model.frame_atom_order, original.frame_atom_order);
    assert_eq!(
        model.hydrogens.iter().map(|h| h.parent).collect::<Vec<_>>(),
        original
            .hydrogens
            .iter()
            .map(|h| h.parent)
            .collect::<Vec<_>>(),
        "intermediate images retain each imported hydrogen's parent"
    );
    assert_eq!(
        model.atoms[0].xyz,
        image.positions_angstrom[1].map(|x| x as f32)
    );
    assert_eq!(
        model.atoms[1].xyz,
        image.positions_angstrom[2].map(|x| x as f32)
    );
    assert_eq!(
        model.hydrogens[0].xyz,
        image.positions_angstrom[0].map(|x| x as f32)
    );
}

fn interleaved_imported_model() -> (Document, Launch) {
    let frame = Frame {
        numbers: vec![1, 8, 6, 1, 1, 1],
        positions_angstrom: vec![
            [-0.96, 0., 0.],
            [0., 0., 0.],
            [1.42, 0., 0.],
            [1.8, 1., 0.],
            [1.8, -0.5, 0.866],
            [1.8, -0.5, -0.866],
        ],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let (mut doc, _) = crate::app::frames_import::drawing(&frame).unwrap();
    crate::app::frames_import::fold_calculation_hydrogens(&mut doc, &frame);
    assert_eq!(doc.models[0].frame_atom_order, [2, 0, 1, 3, 4, 5]);
    assert_eq!(doc.models[0].hydrogens.len(), 4);
    let launch = reshiki::science::launch(&doc, doc.atoms[0].id, 0, 1).unwrap();
    assert_eq!(launch.frame.numbers, frame.numbers);
    assert_eq!(
        launch.atoms,
        [
            None,
            Some(doc.atoms[0].id),
            Some(doc.atoms[1].id),
            None,
            None,
            None
        ]
    );
    (doc, launch)
}

#[test]
fn endpoint_previews_align_imported_sources_elements_positions_and_bonds_in_frame_order() {
    let (mut doc, launch) = interleaved_imported_model();
    let mut image = (*launch.frame).clone();
    image.positions_angstrom[3] = [0., 0.95, 0.];

    for disconnected in [false, true] {
        if disconnected {
            image.positions_angstrom[3] = [100.; 3];
        }
        preview_endpoint_image(&mut doc, &launch.atoms, &launch.frame, &image).unwrap();

        let model = &doc.models[0];
        assert!(model.hydrogens.is_empty());
        assert!(model.frame_atom_order.is_empty());
        assert_eq!(model.frame_sources(), launch.atoms);
        assert_eq!(model.frame_positions(), f32s(&image.positions_angstrom));
        assert_eq!(
            model.points(&doc).unwrap(),
            ["H", "O", "C", "H", "H", "H"]
                .into_iter()
                .zip(f32s(&image.positions_angstrom))
                .collect::<Vec<_>>()
        );
        let geometry = model.generated.as_ref().unwrap();
        assert_eq!(geometry.sources, launch.atoms);
        let expected_bonds: Vec<_> =
            reshiki_optimize::ts::bonds(&image.numbers, &job::bohr(&image.positions_angstrom))
                .unwrap()
                .into_iter()
                .map(|(a, b)| [a, b])
                .collect();
        assert_eq!(geometry.bonds, expected_bonds);
        assert_eq!(geometry.bonds.contains(&[1, 3]), !disconnected);
        assert!(!geometry.bonds.contains(&[2, 3]));
        assert!(!model.is_stale(&doc));
    }
}

#[test]
fn endpoint_previews_perceive_transferred_and_disconnected_hydrogens_without_editing_the_model() {
    let (doc, arrow) = card::tests::hydrogen_transfer();
    let mut app = reaction_app(doc, arrow);
    send(&mut app, XtbAction::Ts(Action::Calculate(arrow)));
    assert!(app.ts_review_visible());
    send(
        &mut app,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    let order = app.model_atoms();
    let index = |map| {
        order
            .iter()
            .position(|id| app.tab.doc.atom(*id).unwrap().map_num == map)
            .unwrap()
    };
    let donor = index(2);
    let acceptor = index(3);
    let other_carbon = index(1);
    let mut positions: Vec<_> = order
        .iter()
        .enumerate()
        .map(|(i, _)| Point3 {
            x: i as f64 * 1.4,
            y: 0.,
            z: 0.,
        })
        .collect();
    let moved = Point3 {
        x: positions[acceptor].x,
        y: 0.9,
        z: 0.,
    };
    positions.extend([
        Point3 {
            x: positions[donor].x,
            y: 1.,
            z: 0.,
        },
        Point3 {
            x: positions[donor].x,
            y: -1.,
            z: 0.,
        },
        Point3 {
            x: positions[other_carbon].x,
            y: 1.,
            z: 0.,
        },
        Point3 {
            x: positions[other_carbon].x,
            y: -1.,
            z: 0.,
        },
        Point3 {
            x: positions[other_carbon].x,
            y: 0.,
            z: 1.,
        },
    ]);
    let _ = app.finish_model(
        positions,
        vec![donor, donor, other_carbon, other_carbon, other_carbon],
    );
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let launch = run.launch.as_ref().unwrap();
    let mut report = example_report(launch);
    let report_data = Arc::get_mut(&mut report).unwrap();
    let mut image = (*launch.frame).clone();
    image.positions_angstrom[order.len()] = [moved.x, moved.y, moved.z];
    report_data.extras.image_positions[2].clone_from(&image.positions_angstrom);
    report_data.extras.reached_positions_angstrom = image.positions_angstrom.clone();
    let mut document = app.tab.doc.clone();
    assert!(run.generated.as_ref().unwrap().apply(&mut document));
    let before = document.models[0].hydrogens[0];
    assert_eq!(before.parent, donor as u64);
    assert!(matches!(
        reshiki::science::move_model(&mut document, &launch.atoms, &image),
        Err(ScienceError::ModelMismatch)
    ));
    preview_image(&mut document, &launch.atoms, &launch.frame, &image).unwrap();
    assert_eq!(
        document.models[0].hydrogens[0].parent, donor as u64,
        "intermediate NEB images keep their original topology"
    );
    let expected_bonds: Vec<_> =
        reshiki_optimize::ts::bonds(&image.numbers, &job::bohr(&image.positions_angstrom))
            .unwrap()
            .into_iter()
            .map(|(a, b)| [a, b])
            .collect();

    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    let accepted_model = app.tab.doc.models[0].clone();
    send(&mut app, XtbAction::Ts(Action::Image(2)));
    let preview = app
        .xtb_step_preview()
        .expect("the NEB image should preview");
    assert_eq!(preview.models[0].hydrogens[0].parent, donor as u64);

    send(&mut app, XtbAction::Ts(Action::ReachedEndpoint));
    let preview = app
        .xtb_step_preview()
        .expect("the reached endpoint should preview");
    assert_eq!(
        preview.models[0].atoms[order.len()].xyz,
        [moved.x as f32, moved.y as f32, moved.z as f32]
    );
    let geometry = preview.models[0].generated.as_ref().unwrap();
    assert_eq!(
        geometry.bonds, expected_bonds,
        "the engine's exact covalent graph"
    );
    assert!(geometry.bonds.contains(&[acceptor, order.len()]));
    assert!(!geometry.bonds.contains(&[donor, order.len()]));
    assert!(
        preview.models[0].hydrogens.is_empty(),
        "no forced H-parent sticks"
    );
    assert!(geometry.sources[order.len()..].iter().all(Option::is_none));

    assert!(!preview.models[0].is_stale(preview));

    let shown = app.xtb_shown().unwrap();
    let mut disconnected = image.clone();
    disconnected.positions_angstrom[order.len()] = [100., 100., 100.];
    let mut preview = app.tab.doc.clone();
    preview_endpoint_image(&mut preview, shown.atoms, shown.input, &disconnected).unwrap();
    let geometry = preview.models[0].generated.as_ref().unwrap();
    assert!(
        geometry
            .bonds
            .iter()
            .all(|pair| !pair.contains(&order.len()))
    );
    assert_eq!(preview.models[0].atoms[order.len()].xyz, [100.; 3]);
    assert_eq!(app.tab.doc.models[0].hydrogens[0], before);
    assert_eq!(app.tab.doc.models[0], accepted_model);
}

#[test]
fn background_ts_completion_preserves_the_foreground_predict_page_and_dock() {
    let (mut app, _) = start();
    finish_model(&mut app);
    let first = app.tab.id;
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    app.add_tab();
    let foreground = app.tab.id;
    app.xtb.page = crate::app::xtb::Page::Nmr;
    app.xtb.dock.inspector = true;
    app.tab.xtb.palette.collapsed = true;
    let finished = Message::Xtb(XtbAction::TsEvent(serial, Event::Done(Ok(report))));
    let _ = app.update(Message::Tab(first, Box::new(finished)));
    assert_eq!(app.tab.id, foreground);
    assert_eq!(app.xtb.page, crate::app::xtb::Page::Nmr);
    assert!(app.tab.xtb.palette.collapsed);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(
        app.in_tab(first, |app| app.tab.doc.science.results.len()),
        Some(1)
    );
}

#[test]
fn cancel_drops_generation_and_a_late_finish_cannot_attach() {
    let (mut app, arrow) = start();
    send(&mut app, XtbAction::Cancel);
    assert!(app.tab.model_job.is_none());
    assert!(!app.xtb_running());
    assert!(app.tab.doc.models.is_empty());
    calculate(&mut app, arrow);
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = example_report(run.launch.as_ref().unwrap());
    assert!(app.tab.doc.models.is_empty());
    send(&mut app, XtbAction::Cancel);
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(report))),
    );
    assert_eq!(app.status, "Calculation canceled");
    assert!(!app.xtb_running());
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.tab.doc.models.is_empty());
}

pub(super) mod irc_profile;
mod path_choice;
mod placed_profile;
mod refine;
pub(in crate::app) use irc_profile::finished as finished_irc;
mod tab_playback;

#[tokio::test]
async fn stale_reaction_result_uses_one_formula_when_both_endpoints_match() {
    let (doc, arrow) = card::tests::claisen();
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    complete(&mut app);
    let mut doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let stored = &doc.science.results[0].result;
    let context = saved_search(stored).unwrap().context.as_ref().unwrap();
    assert_eq!(context.title, "C5H8O → C5H8O");
    let product = doc.reactions[0].products[0].atoms[0];
    doc.atom_mut(product).unwrap().map_num = 0;
    reshiki::atom_labels::refresh::refresh_hydrogens(&Document::default(), &mut doc);
    let mut app = reaction_app(doc, arrow);
    send(&mut app, XtbAction::Palette(palette::Action::Show));
    assert!(app.xtb_shown().unwrap().stale);

    if let Some(directory) = std::env::var_os("RESHIKI_STALE_RESULTS_QA") {
        use crate::appearance::Mode;
        use reshiki::canvas_theme::CanvasTheme;

        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.inspector_open = true;
        app.inspector_tab = crate::app::InspectorTab::Predict;
        app.xtb.page = crate::app::xtb::Page::Xtb;
        for size in [iced::Size::new(1280., 820.), iced::Size::new(1024., 700.)] {
            let _ = app.update(Message::WindowSize(size));
            app.set_viewport(iced::Size::new(
                size.width - 104. - app.inspector_width(),
                size.height - 180.,
            ));
            let _ = app.update(Message::Fit);
            for (theme, mode, paper) in [
                ("light", Mode::Light, CanvasTheme::Light),
                ("dark", Mode::Dark, CanvasTheme::Dark),
            ] {
                app.appearance.mode = mode;
                app.tab.doc.canvas_theme = paper;
                let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
                ui.capture(
                    &app,
                    Some(&directory.join(format!("stale-result-{theme}-{}.png", size.width))),
                );
            }
        }
    }
    let ui = card::tests::ViewHarness::new().await.at_width(330.);
    let texts = ui.inspect(app.xtb_inspector_palette().unwrap()).texts;
    assert!(
        texts.iter().any(|text| text == "Results · C₅H₈O"),
        "{texts:?}"
    );
}

#[tokio::test]
async fn fresh_result_title_uses_a_custom_molecule_name() {
    use crate::app::xtb::{
        CalcTask,
        tests::{MOVED, START, event, optimized, water},
    };

    let (mut app, atom) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let before = app.tab.doc.clone();
    reshiki::linked_properties::rename(
        &mut app.tab.doc,
        &[atom],
        "Sample 2",
        Default::default(),
        false,
    )
    .unwrap();
    app.changed(before);
    assert!(!app.xtb_shown().unwrap().stale);
    let ui = card::tests::ViewHarness::new().await.at_width(330.);
    let texts = ui.inspect(app.xtb_inspector_palette().unwrap()).texts;
    assert!(
        texts.iter().any(|text| text == "Results · Sample 2"),
        "{texts:?}"
    );
}

#[tokio::test]
async fn stale_molecule_result_does_not_take_the_edited_molecule_name() {
    use crate::app::xtb::{
        CalcTask,
        tests::{MOVED, START, event, optimized, water},
    };

    let (mut app, atom) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(atom).unwrap().element = "N".into();
    let identity = reshiki::naming::selected_identity(&app.tab.doc, &[atom])
        .unwrap()
        .smiles;
    reshiki::molecule_names::show(
        &mut app.tab.doc,
        &[atom],
        "Ammonia".into(),
        identity,
        Default::default(),
        false,
    )
    .unwrap();
    app.changed(before);
    assert!(app.xtb_shown().unwrap().stale);
    let ui = card::tests::ViewHarness::new().await.at_width(330.);
    let texts = ui.inspect(app.xtb_inspector_palette().unwrap()).texts;
    assert!(
        texts.iter().any(|text| text == "Results · H₂O"),
        "{texts:?}"
    );
}

/// Cl⁻ + CH₃Br → CH₃Cl + Br⁻, mapped Cl 1, C 2, Br 3.
pub(in crate::app::xtb::ts) fn sn2() -> (Document, u64, [u64; 3]) {
    use reshiki::document::{Arrow, Point};
    use reshiki::reactions::{Participant, Reaction};
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(120., 0.),
        Point::new(200., 0.),
        Default::default(),
        Default::default(),
    ));
    let atom = |doc: &mut Document, element: &str, map: u32, charge: i32, x: f32| {
        let id = doc.add_atom(element, Point::new(x, 0.));
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = map;
        atom.charge = charge;
        id
    };
    let cl = atom(&mut doc, "Cl", 1, -1, 0.);
    let c = atom(&mut doc, "C", 2, 0, 40.);
    let br = atom(&mut doc, "Br", 3, 0, 68.);
    doc.add_bond(c, br, 1, "plain");
    let c2 = atom(&mut doc, "C", 2, 0, 240.);
    let cl2 = atom(&mut doc, "Cl", 1, 0, 268.);
    doc.add_bond(c2, cl2, 1, "plain");
    let br2 = atom(&mut doc, "Br", 3, -1, 320.);
    let mut reaction = Reaction::new(arrow);
    let participant = |atoms: Vec<u64>| Participant {
        atoms,
        coefficient: 1,
    };
    reaction.reactants = vec![participant(vec![cl]), participant(vec![c, br])];
    reaction.products = vec![participant(vec![c2, cl2]), participant(vec![br2])];
    doc.reactions.push(reaction);
    (doc, arrow, [cl, c, br])
}

/// Answer one species' 3D model, if it asked for one, and its optimization.
fn optimize_species(app: &mut App) {
    answer_species_model(app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let launch = run.launch.as_ref().expect("the species starts");
    let positions = launch.frame.positions_angstrom.clone();
    app.xtb_test_finish_optimization(&positions, &positions);
}

/// Answer one species' Opt+Freq, `lower` hartree below the usual energy,
/// with thermochemistry the reaction energy accepts.
fn optfreq_species(app: &mut App, lower: f64) {
    answer_species_model(app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let positions = run
        .launch
        .as_ref()
        .expect("the species starts")
        .frame
        .positions_angstrom
        .clone();
    let mut report = crate::app::xtb::tests::optfreq(&positions, &positions);
    report.energy -= lower;
    report.computed.energy -= lower;
    report.computed.settings.charge = run.config.charge;
    report.computed.settings.uhf = run.config.unpaired;
    report.computed.vibrations = Some(
        serde_json::from_value(serde_json::json!({
            "conventions": "axtb",
            "frequencies_cm1": [],
            "ir_intensities_km_mol": [],
            "reduced_masses_amu": [],
            "force_constants_mdyn_per_angstrom": [],
            "masses_amu": vec![1.; positions.len()],
            "linear": false,
            "point_group": "c1"
        }))
        .unwrap(),
    );
    report.computed.normal_modes.clear();
    let thermo = report.computed.thermo.as_mut().unwrap();
    thermo.point_group = Some("c1".into());
    thermo.symmetry_number = 1;
    crate::app::xtb::tests::event(app, crate::app::xtb::run::Event::Done(Ok(Arc::new(report))));
}

/// Answer a species' 3D model, if it asked for one.
fn answer_species_model(app: &mut App) {
    if app.tab.model_job.is_some() {
        let order = app.model_atoms();
        let elements: Vec<_> = order
            .iter()
            .map(|id| app.tab.doc.atom(*id).unwrap().element.clone())
            .collect();
        let carbon = elements.iter().position(|e| e == "C");
        // Carbon's tetrahedral directions: halogens first, then hydrogens.
        let direction = |k: usize, length: f64| {
            let turn = (k as f64 - 1.) * std::f64::consts::TAU / 3.;
            if k == 0 {
                Point3 {
                    x: length,
                    y: 0.,
                    z: 0.,
                }
            } else {
                Point3 {
                    x: -length / 3.,
                    y: 0.943 * length * turn.cos(),
                    z: 0.943 * length * turn.sin(),
                }
            }
        };
        let on_carbon = |id: u64| {
            carbon
                .and_then(|c| order.get(c))
                .is_some_and(|&c| app.tab.doc.bond_between(c, id).is_some())
        };
        let mut halogens = 0;
        let mut positions: Vec<_> = order
            .iter()
            .map(|&id| {
                if on_carbon(id) {
                    halogens += 1;
                    direction(halogens - 1, 1.9)
                } else {
                    Point3 {
                        x: if carbon.is_some() && app.tab.doc.atom(id).unwrap().element != "C" {
                            -6.
                        } else {
                            0.
                        },
                        y: 0.,
                        z: 0.,
                    }
                }
            })
            .collect();
        let mut parents = vec![];
        if let Some(carbon) = carbon {
            for k in halogens..4 {
                positions.push(direction(k, 1.09));
                parents.push(carbon);
            }
        }
        let start: Vec<_> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
        let _ = app.finish_model(positions, parents);
        // A radical's start is refined with xTB first.
        if let Some(job) = &app.tab.model_job {
            let key = job.key;
            let mut report = crate::app::models3d::refine_tests::report();
            report.computed.gradient = Some(vec![[0.; 3]; start.len()]);
            report.path = [start.as_flattened(), start.as_flattened()].concat();
            report.positions = start;
            let _ = app.update(Message::Models3d(crate::app::models3d::Action::Refined(
                key,
                crate::app::xtb::run::Event::Done(Ok(Arc::new(report))),
            )));
        }
    }
}

fn complex_models(app: &App, [cl, c, br]: [u64; 3]) -> usize {
    let models = &app.tab.doc.models;
    assert!(
        models.iter().all(|m| m.contains(cl) == m.contains(c)
            || !models.iter().any(|m| m.contains(cl) && m.contains(c))),
        "a reactant has one model"
    );
    models
        .iter()
        .filter(|m| m.contains(cl) && m.contains(c) && m.contains(br))
        .count()
}

/// An SN2 2→2 search run to completion: the reactant energies, then the
/// search from the staged encounter complex. Also returns the drawing from
/// before the result.
fn two_to_two_search() -> (App, u64, [u64; 3], Document) {
    let (doc, arrow, reactants) = sn2();
    let mut app = reaction_app(doc, arrow);
    send(&mut app, XtbAction::Ts(Action::Calculate(arrow)));
    let dialog = app
        .tab
        .xtb
        .ts_review
        .as_ref()
        .expect("a first run is reviewed");
    assert_eq!(dialog.encounter_line(), Some(review::ENCOUNTER_LINE));
    send(
        &mut app,
        XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
    );
    for _ in 0..4 {
        assert!(app.tab.xtb.energy_state.in_progress(), "{}", app.status);
        optimize_species(&mut app);
    }
    let run = app.tab.xtb.run.as_ref().expect("the search starts");
    assert!(run.ts.is_some(), "{}", app.status);
    assert!(run.generated.is_some(), "the complex is staged");
    let launch = run.launch.as_ref().unwrap();
    assert_eq!(launch.frame.numbers.len(), 6);
    assert_eq!(launch.frame.charge, -1);
    assert_eq!(
        complex_models(&app, reactants),
        0,
        "staged until the result"
    );
    let before = app.tab.doc.clone();
    complete(&mut app);
    (app, arrow, reactants, before)
}

/// 2→2: the separated species are optimized first; the search then starts
/// from their encounter complex, which joins the drawing with the result in
/// one Undo step and is reused by the next run.
#[test]
fn a_two_to_two_search_adds_its_encounter_complex_once() {
    let (mut app, arrow, reactants @ [cl, c, br], before) = two_to_two_search();
    assert_eq!(complex_models(&app, reactants), 1, "{}", app.status);
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    assert!(
        app.xtb_energy_levels(&app.tab.doc, arrow, Some(&search))
            .0
            .is_some(),
        "the separated-species energies belong to this search"
    );
    let after = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one Undo step");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);

    calculate(&mut app, arrow);
    let run = app.tab.xtb.run.as_ref().expect("the search starts again");
    assert!(run.ts.is_some(), "the energies are reused: {}", app.status);
    assert!(run.generated.is_none(), "the complex is reused");
    let launch = run.launch.as_ref().unwrap();
    assert!(
        [cl, c, br]
            .iter()
            .all(|id| launch.atoms.contains(&Some(*id)))
    );
    complete(&mut app);
    assert_eq!(complex_models(&app, reactants), 1);
}

/// Right after a 2→2 search, the results panel above the card gives the
/// card's reaction energy from the separated species and names them, not
/// the encounter complexes' difference at the path's ends.
#[test]
fn the_results_panel_gives_a_two_to_two_reaction_energy_as_the_card_does() {
    let (app, arrow, ..) = two_to_two_search();
    let (shown, level) = app
        .tab
        .xtb
        .palette
        .reaction_energy
        .expect("the panel offers the reaction energy");
    assert_eq!(shown, arrow);
    assert!(
        level
            .and_then(|level| app.xtb_reaction_energy_for_dock(arrow, level))
            .is_none(),
        "no species summary is shown yet"
    );
    let card = app
        .xtb_resolve_reaction(&app.tab.doc, arrow, None)
        .batch
        .expect("the card reads the separated species")
        .totals;
    let (_, energy, gibbs, label) = app
        .xtb_palette_path_reaction(arrow)
        .expect("the panel shows the search");
    assert!(
        (energy - card.energy).abs() < 1e-9,
        "{energy} vs {}",
        card.energy
    );
    assert_eq!(gibbs, card.gibbs);
    assert!(label.ends_with(" · separated species"), "{label}");
}

/// A verified g-xTB refinement of a 2→2 search with no g-xTB species: the
/// card gives its reaction energy from the optimized complex, and the
/// results panel names it the same way.
#[test]
fn the_results_panel_names_a_complex_reaction_energy_as_the_card_does() {
    let (mut app, arrow, ..) = two_to_two_search();
    let (_, refined) = refine_with_gxtb(&mut app, arrow);
    assert!(
        app.xtb_separated_reaction(arrow).is_none(),
        "no g-xTB species"
    );
    assert_eq!(
        app.xtb_ts_reference(&refined, Some(arrow)),
        Some(view::OPTIMIZED_COMPLEX),
        "the card's reference"
    );
    let (shown, _, _, label) = app
        .xtb_palette_path_reaction(arrow)
        .expect("the panel shows the refinement");
    assert!(Arc::ptr_eq(&shown.stored.result, &refined));
    assert!(
        label.ends_with(&format!(" · {}", view::OPTIMIZED_COMPLEX)),
        "{label}"
    );
}

/// A g-xTB refinement moves the hydrogen its parent search moved, even
/// when another hydrogen on the donor is nearer the acceptor.
#[test]
fn a_refinement_moves_its_parents_hydrogen() {
    let (mut app, arrow, ..) = two_to_two_search();
    let science = &app.tab.doc.science;
    let frame = science
        .frame(&science.results.last().unwrap().result.frame)
        .unwrap()
        .clone();
    let index = |number| frame.numbers.iter().position(|&n| n == number).unwrap();
    let (cl, c) = (index(17), index(6));
    let distance = |h: usize| {
        let [a, b] = [frame.positions_angstrom[h], frame.positions_angstrom[cl]];
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>()
    };
    let mut hydrogens: Vec<_> = (0..frame.numbers.len())
        .filter(|&i| frame.numbers[i] == 1)
        .collect();
    hydrogens.sort_by(|&a, &b| distance(a).total_cmp(&distance(b)));
    let far = *hydrogens.last().unwrap();
    assert_ne!(far, hydrogens[0], "the placed hydrogen is not the nearest");
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let result = Arc::make_mut(&mut stored.result);
    let search = result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    search.breaking_bonds.push([c, far]);
    search.forming_bonds.push([far, cl]);
    let source = Arc::clone(&stored.result);
    send(&mut app, XtbAction::Ts(Action::RefineGxtb(arrow, source)));
    let run = app.tab.xtb.run.as_ref().expect("the refinement starts");
    assert_eq!(
        run.ts.as_ref().unwrap().request.placed_hydrogens,
        [[c, far, cl]],
        "{}",
        app.status
    );
}

/// After a 2→2 run, the encounter complex in the drawing does not block the
/// next one: in water each reactant is optimized again from its own model,
/// and the search builds a new complex at that level. A run after an edit
/// leaves the complex stale builds a new one too.
#[test]
fn a_rerun_rebuilds_the_encounter_complex() {
    for edit in [false, true] {
        let (mut app, arrow, reactants @ [_, c, _], _) = two_to_two_search();
        if edit {
            // ¹³C on both sides keeps the reaction balanced.
            for atom in &mut app.tab.doc.atoms {
                if atom.map_num == 2 {
                    atom.isotope = 13;
                }
            }
            let complex = app.tab.doc.models.iter().find(|m| m.contains(c)).unwrap();
            assert!(complex.is_stale(&app.tab.doc));
        } else {
            app.xtb_set_level(crate::app::xtb::level::Level {
                method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
                solvent: Some("water"),
            });
        }
        calculate(&mut app, arrow);
        let mut species = 0;
        while app.tab.xtb.energy_state.in_progress() && species < 4 {
            optimize_species(&mut app);
            species += 1;
        }
        // After the edit only the two ¹³C species run again, the reactant
        // one from its own new model.
        assert_eq!(species, if edit { 2 } else { 4 }, "{}", app.status);
        let run = app.tab.xtb.run.as_ref().expect("the search starts");
        assert!(run.ts.is_some(), "edit {edit}: {}", app.status);
        assert!(run.generated.is_some(), "a new complex");
        complete(&mut app);
        assert_eq!(complex_models(&app, reactants), 1, "edit {edit}");
    }
}

/// Cl⁻ + CH₂Br₂ → CH₂BrCl + Br⁻, the leaving bromine mapped 3: either
/// C–Br is a site, and swapping the two bromines' maps picks the other.
fn dibromomethane() -> (Document, u64, [u64; 4]) {
    use reshiki::document::{Arrow, Point};
    use reshiki::reactions::{Participant, Reaction};
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(120., 0.),
        Point::new(200., 0.),
        Default::default(),
        Default::default(),
    ));
    let atom = |doc: &mut Document, element: &str, map: u32, charge: i32, x: f32, y: f32| {
        let id = doc.add_atom(element, Point::new(x, y));
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = map;
        atom.charge = charge;
        id
    };
    let cl = atom(&mut doc, "Cl", 1, -1, 0., 0.);
    let c = atom(&mut doc, "C", 2, 0, 40., 0.);
    let br = atom(&mut doc, "Br", 3, 0, 68., 0.);
    let other = atom(&mut doc, "Br", 4, 0, 40., 28.);
    doc.add_bond(c, br, 1, "plain");
    doc.add_bond(c, other, 1, "plain");
    let c2 = atom(&mut doc, "C", 2, 0, 240., 0.);
    let cl2 = atom(&mut doc, "Cl", 1, 0, 268., 0.);
    let other2 = atom(&mut doc, "Br", 4, 0, 240., 28.);
    doc.add_bond(c2, cl2, 1, "plain");
    doc.add_bond(c2, other2, 1, "plain");
    let br2 = atom(&mut doc, "Br", 3, -1, 320., 0.);
    let mut reaction = Reaction::new(arrow);
    let participant = |atoms: Vec<u64>| Participant {
        atoms,
        coefficient: 1,
    };
    reaction.reactants = vec![participant(vec![cl]), participant(vec![c, br, other])];
    reaction.products = vec![participant(vec![c2, cl2, other2]), participant(vec![br2])];
    doc.reactions.push(reaction);
    (doc, arrow, [cl, c, br, other])
}

/// Run every species the batch asks for, then report whether the search
/// built a new complex.
fn search_builds_a_complex(app: &mut App, arrow: u64) -> bool {
    calculate(app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(app);
    }
    let run = app.tab.xtb.run.as_ref().expect("the search starts");
    assert!(run.ts.is_some(), "{}", app.status);
    run.generated.is_some()
}

/// A complex is reused only for the bonds it was placed for. Re-mapping
/// CH₂Br₂ so the other bromine leaves keeps every element and map label of
/// the route, but not its atoms: a new complex replaces the old one.
#[test]
fn a_complex_for_the_other_c_br_site_is_not_reused() {
    let (doc, arrow, [cl, c, br, other]) = dibromomethane();
    let mut app = reaction_app(doc, arrow);
    assert!(search_builds_a_complex(&mut app, arrow));
    complete(&mut app);
    assert!(
        !search_builds_a_complex(&mut app, arrow),
        "same site: reused"
    );
    send(&mut app, XtbAction::Cancel);
    // The reactant's bromines swap maps: the one mapped 3 now leaves.
    for (id, map) in [(br, 4), (other, 3)] {
        app.tab.doc.atom_mut(id).unwrap().map_num = map;
    }
    assert!(search_builds_a_complex(&mut app, arrow), "the other site");
    complete(&mut app);
    let complexes = app.tab.doc.models.iter().filter(|m| m.encounter.is_some());
    assert_eq!(complexes.count(), 1);
    assert!(
        app.tab
            .doc
            .models
            .iter()
            .any(|m| m.contains(cl) && m.contains(c))
    );
}

/// The complex is reused after save and reopen: its route and level are
/// saved with it.
#[test]
fn a_reopened_complex_is_reused() {
    let (app, arrow, ..) = two_to_two_search();
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    assert!(!search_builds_a_complex(&mut reopened, arrow));
}

/// A complex placed from water geometries is not reused for the gas phase.
#[test]
fn a_gas_run_after_water_builds_its_own_complex() {
    let (mut app, arrow, reactants, _) = two_to_two_search();
    let level = |solvent| crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent,
    };
    app.xtb_set_level(level(Some("water")));
    assert!(search_builds_a_complex(&mut app, arrow), "water");
    complete(&mut app);
    app.xtb_set_level(level(None));
    assert!(search_builds_a_complex(&mut app, arrow), "gas again");
    complete(&mut app);
    assert_eq!(complex_models(&app, reactants), 1);
}

/// Reaction energy run alone, with no search to follow, applies each
/// reactant's geometry: the complex gives way to the reactants' own models.
#[test]
fn a_reaction_energy_run_alone_applies_its_species_models() {
    let (mut app, arrow, reactants @ [cl, c, _], _) = two_to_two_search();
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    });
    app.tab.xtb.ts_card.barrier = false;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(&mut app);
    }
    assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
    assert_eq!(complex_models(&app, reactants), 0, "{}", app.status);
    let models = &app.tab.doc.models;
    assert!(models.iter().any(|m| m.contains(cl) && !m.contains(c)));
    assert!(models.iter().any(|m| m.contains(c) && !m.contains(cl)));
}

/// A whole-model optimization of the complex in water retags it, so a
/// later gas-phase search does not reuse water coordinates.
#[test]
fn optimizing_the_complex_at_another_level_retags_it() {
    let (mut app, arrow, [cl, ..], _) = two_to_two_search();
    let level = |solvent| crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent,
    };
    app.xtb_set_level(level(Some("water")));
    app.xtb.settings.task = crate::app::xtb::state::Task::Optimize;
    app.tab.selected = vec![cl];
    send(&mut app, XtbAction::Run);
    let positions = app
        .tab
        .xtb
        .run
        .as_ref()
        .and_then(|run| run.launch.as_ref())
        .expect("the whole complex runs")
        .frame
        .positions_angstrom
        .clone();
    assert_eq!(positions.len(), 6);
    app.xtb_test_finish_optimization(&positions, &positions);
    if matches!(
        app.tab.xtb.outcome,
        Some(crate::app::xtb::Outcome::Review(_))
    ) {
        send(&mut app, XtbAction::ApplyAnyway);
    }
    let complex = app
        .tab
        .doc
        .models
        .iter()
        .find_map(|m| m.encounter.as_ref())
        .unwrap();
    assert_eq!(complex.solvent.as_deref(), Some("water"), "{}", app.status);
    app.xtb_set_level(level(None));
    assert!(
        search_builds_a_complex(&mut app, arrow),
        "gas: a new complex"
    );
}

/// A 2→2 search starts at the level its species were accepted at, even when
/// the drawing's level changes while they run, as it can while one waits
/// for geometry review.
#[test]
fn a_two_to_two_search_keeps_its_accepted_level() {
    let (doc, arrow, _) = sn2();
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    optimize_species(&mut app);
    send(&mut app, XtbAction::Solvent(Some("water")));
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(&mut app);
    }
    let run = app.tab.xtb.run.as_ref().expect(&app.status);
    assert!(run.ts.is_some(), "{}", app.status);
    assert_eq!(run.config.solvent, None, "the accepted gas phase");
}

/// "Use this geometry" tags the complex with the level of the coordinates
/// it commits: a water optimization's own step with water, its step 0 (the
/// gas optimization's result it started from, not a methanol single point
/// at those same coordinates, nor another molecule's methanol optimization
/// that ended there) with gas, and a gas step with gas.
#[test]
fn using_a_step_retags_the_complex_with_that_steps_level() {
    let (mut app, _, [cl, ..], _) = two_to_two_search();
    app.xtb.settings.task = crate::app::xtb::state::Task::Optimize;
    app.tab.selected = vec![cl];
    let optimize = |app: &mut App, solvent| {
        app.xtb_set_level(crate::app::xtb::level::Level {
            method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
            solvent,
        });
        send(app, XtbAction::Run);
        let start = app.tab.xtb.run.as_ref().unwrap().launch.as_ref().unwrap();
        let start = start.frame.positions_angstrom.clone();
        let end: Vec<_> = start.iter().map(|&[x, y, z]| [x + 0.05, y, z]).collect();
        app.xtb_test_finish_optimization(&start, &end);
        if matches!(
            app.tab.xtb.outcome,
            Some(crate::app::xtb::Outcome::Review(_))
        ) {
            send(app, XtbAction::ApplyAnyway);
        }
        Arc::clone(&app.tab.doc.science.results.last().unwrap().result)
    };
    let gas = optimize(&mut app, None);
    app.xtb.settings.task = crate::app::xtb::state::Task::Energy;
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("methanol"),
    });
    send(&mut app, XtbAction::Run);
    let at = app.tab.xtb.run.as_ref().unwrap().launch.as_ref().unwrap();
    let at = at.frame.positions_angstrom.clone();
    app.xtb_test_finish_energy(&at);
    let point = &app.tab.doc.science.results.last().unwrap().result;
    assert_eq!(point.task, reshiki::qcdata::Task::Energy, "{}", app.status);
    // Another molecule's methanol optimization that ended at the same
    // coordinates, as one started from a copy of them can.
    let science = &app.tab.doc.science;
    let atoms = |stored: &reshiki::science::Stored| {
        science
            .attachment(stored.attachment)
            .map(|link| link.atoms.clone())
    };
    let complex = science
        .results
        .iter()
        .find(|stored| Arc::ptr_eq(&stored.result, &gas))
        .and_then(atoms);
    let mut other = science
        .results
        .iter()
        .find(|stored| atoms(stored).is_some_and(|other| Some(other) != complex))
        .unwrap()
        .clone();
    let mut copy = (*gas).clone();
    let reshiki::qcdata::Settings::Xtb(settings) = &mut copy.settings else {
        unreachable!()
    };
    settings.solvent = Some(reshiki::qcdata::Solvent {
        model: reshiki::qcdata::SolventModel::Alpb,
        name: "methanol".into(),
        state: Default::default(),
        correction: None,
    });
    other.result = Arc::new(copy);
    app.tab.doc.science.results.push(other);
    app.xtb.settings.task = crate::app::xtb::state::Task::Optimize;
    let water = optimize(&mut app, Some("water"));
    let solvent = |app: &App| {
        app.tab
            .doc
            .models
            .iter()
            .find_map(|m| m.encounter.as_ref())
            .unwrap()
            .solvent
            .clone()
    };
    assert_eq!(solvent(&app).as_deref(), Some("water"), "{}", app.status);
    let mut use_step = |result: &Arc<_>, step| {
        app.xtb_show_result(result);
        send(&mut app, XtbAction::Palette(palette::Action::Step(step)));
        send(&mut app, XtbAction::Palette(palette::Action::UseStep));
        solvent(&app)
    };
    assert_eq!(
        use_step(&water, 0),
        None,
        "the gas result water started from"
    );
    assert_eq!(use_step(&water, 1).as_deref(), Some("water"));
    assert_eq!(use_step(&gas, 1), None);
}

/// Step 0 of the complex's first whole optimization is its placement, which
/// no other stored optimization produced, even when the optimization barely
/// moved it: its level is unknown, so the complex forgets its route instead
/// of keeping the water tag on gas coordinates. The next water search then
/// optimizes each reactant in a model of its own and builds a fresh complex.
#[test]
fn step_zero_of_a_first_optimization_forgets_the_complex_route() {
    for shift in [0.05, 0.0005] {
        let (mut app, arrow, [cl, ..], _) = two_to_two_search();
        let water = crate::app::xtb::level::Level {
            method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
            solvent: Some("water"),
        };
        app.xtb.settings.task = crate::app::xtb::state::Task::Optimize;
        app.tab.selected = vec![cl];
        app.xtb_set_level(water);
        send(&mut app, XtbAction::Run);
        let start = app.tab.xtb.run.as_ref().unwrap().launch.as_ref().unwrap();
        let start = start.frame.positions_angstrom.clone();
        let end: Vec<_> = start.iter().map(|&[x, y, z]| [x + shift, y, z]).collect();
        app.xtb_test_finish_optimization(&start, &end);
        if matches!(
            app.tab.xtb.outcome,
            Some(crate::app::xtb::Outcome::Review(_))
        ) {
            send(&mut app, XtbAction::ApplyAnyway);
        }
        let optimized = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
        let complex = |app: &App| {
            app.tab
                .doc
                .models
                .iter()
                .find_map(|m| m.encounter.clone())
                .expect("the complex stays marked")
        };
        assert_eq!(complex(&app).solvent.as_deref(), Some("water"));
        app.xtb_show_result(&optimized);
        send(&mut app, XtbAction::Palette(palette::Action::Step(0)));
        send(&mut app, XtbAction::Palette(palette::Action::UseStep));
        assert!(app.status.contains("step 0"), "{shift}: {}", app.status);
        assert!(
            complex(&app).form.is_empty(),
            "{shift}: {:?}",
            complex(&app)
        );
        calculate(&mut app, arrow);
        for _ in 0..4 {
            assert!(
                app.tab.xtb.energy_state.in_progress(),
                "{shift}: {}",
                app.status
            );
            optimize_species(&mut app);
        }
        let run = app.tab.xtb.run.as_ref().expect("the search starts");
        assert!(run.ts.is_some(), "{shift}: {}", app.status);
        assert!(
            run.generated.is_some(),
            "{shift}: a fresh complex is staged"
        );
    }
}

/// Cancelling a re-run partway leaves the drawing's complex in place: the
/// reactants' new geometries stay with their results.
#[test]
fn a_cancelled_rerun_keeps_the_complex() {
    let (mut app, arrow, reactants, _) = two_to_two_search();
    let models = app.tab.doc.models.clone();
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    });
    calculate(&mut app, arrow);
    for _ in 0..2 {
        optimize_species(&mut app);
        assert_eq!(app.tab.doc.models, models, "{}", app.status);
    }
    send(&mut app, XtbAction::Cancel);
    assert_eq!(app.tab.doc.models, models);
    assert_eq!(complex_models(&app, reactants), 1);
}

/// A reactant that failed during a re-run and is then run again on its own
/// keeps its new geometry with its result: no search follows it, so the
/// drawing's complex stays.
#[test]
fn a_retried_species_keeps_the_complex() {
    let (mut app, arrow, reactants, _) = two_to_two_search();
    let models = app.tab.doc.models.clone();
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    });
    calculate(&mut app, arrow);
    assert!(app.tab.xtb.energy_state.in_progress(), "{}", app.status);
    answer_species_model(&mut app);
    assert!(app.tab.xtb.run.as_ref().unwrap().launch.is_some());
    app.xtb_fail(crate::app::xtb::state::Failure::Other("crashed".into()));
    assert!(!app.tab.xtb.energy_state.in_progress());
    assert!(
        matches!(
            app.tab.xtb.outcome,
            Some(crate::app::xtb::Outcome::Failed(_))
        ),
        "{}",
        app.status
    );
    send(&mut app, XtbAction::RunAgain);
    assert!(app.tab.xtb.run.is_some(), "{}", app.status);
    optimize_species(&mut app);
    assert!(app.tab.xtb.run.is_none(), "{}", app.status);
    assert_eq!(app.tab.doc.models, models, "{}", app.status);
    assert_eq!(complex_models(&app, reactants), 1);
}

/// A 2→2 barrier is measured from the encounter complex, and says so; the
/// reactant energies that ran with the search do not make it "previous".
/// A 2→2 barrier leads from the separated species; the one from the
/// encounter complex follows as a note. The reactant energies that ran with
/// the search do not make it "previous".
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_two_to_two_barrier_leads_from_the_separated_species() {
    let (app, arrow, ..) = two_to_two_search();
    let ui = card::tests::ViewHarness::new().await;
    let texts = ui.inspect(app.xtb_reaction_card(arrow)).texts;
    let barrier = texts
        .iter()
        .position(|text| text.ends_with("Barrier ΔE‡"))
        .unwrap_or_else(|| panic!("{texts:?}"));
    assert!(!texts[barrier].contains("Previous"), "{texts:?}");
    let after = &texts[barrier..];
    let reference = after
        .iter()
        .position(|text| text == "separated species")
        .unwrap_or_else(|| panic!("{texts:?}"));
    let note = after
        .iter()
        .position(|text| text.starts_with("From the encounter complex: ΔE‡ "))
        .unwrap_or_else(|| panic!("{texts:?}"));
    assert!(reference < note, "{texts:?}");
}

/// Saved and reopened, a 2→2 barrier still leads from the separated
/// species, though their energies are no longer in memory.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_reopened_two_to_two_barrier_leads_from_the_separated_species() {
    let (app, arrow, ..) = two_to_two_search();
    let file = app.tab.doc.file_json().unwrap();
    let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    let ui = card::tests::ViewHarness::new().await;
    let texts = ui.inspect(reopened.xtb_reaction_card(arrow)).texts;
    assert!(
        texts.iter().any(|text| text == "separated species"),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text.starts_with("From the encounter complex: ΔE‡ ")),
        "{texts:?}"
    );
}

/// A 2→2 search saves its separated reference, so a reopened drawing
/// measures the same barrier.
#[test]
fn a_two_to_two_search_saves_its_separated_reference() {
    let (app, arrow, ..) = two_to_two_search();
    let barrier = |app: &App| {
        let search = &app.tab.doc.science.results.last().unwrap().result;
        app.xtb_separated_barrier(&app.tab.doc, arrow, search)
    };
    let file = app.tab.doc.file_json().unwrap();
    let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    assert!(barrier(&app).is_some());
    assert_eq!(barrier(&reopened), barrier(&app));
}

/// A reopened 2→2 card keeps its reaction energy from the separated
/// species, the same reference as its barrier and the placed profile,
/// instead of falling back to the encounter complexes' path ends.
#[test]
fn a_reopened_two_to_two_card_keeps_its_separated_reaction_energy() {
    let (app, arrow, ..) = two_to_two_search();
    let reaction = |app: &App| {
        app.xtb_resolve_reaction(&app.tab.doc, arrow, None)
            .batch
            .map(|batch| (batch.totals.energy, batch.totals.gibbs))
    };
    let file = app.tab.doc.file_json().unwrap();
    let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    assert!(reaction(&app).is_some());
    assert_eq!(reaction(&reopened), reaction(&app));
}

/// A 2→2 file written by `ts --rsk`, opened fresh: the card's reaction ΔE
/// is the separated species', not the complexes', and Place draws the same
/// profile the command line linked. Runs the built command line.
#[test]
fn a_command_line_two_to_two_opens_as_the_desktop_saves_it() {
    let Some(executable) = std::env::var_os("RESHIKI_NAMING_HELPER") else {
        return;
    };
    let arrow = 19;
    let mut saved = sn2_with_linked_profile(&executable);
    let linked = saved
        .graphics
        .iter()
        .position(|graphic| graphic.energy_profile.is_some())
        .unwrap();
    let linked = saved.graphics.remove(linked).energy_profile.unwrap();

    let alone = |atoms: &[u64]| {
        saved
            .science
            .results
            .iter()
            .find_map(|stored| {
                let link = saved.science.attachment(stored.attachment)?;
                let mut drawn: Vec<u64> = link.atoms.iter().flatten().copied().collect();
                drawn.sort_unstable();
                (stored.result.task == reshiki::qcdata::Task::Optimize && drawn == atoms)
                    .then_some(stored.result.energy_hartree?)
            })
            .unwrap()
    };
    let separated =
        (alone(&[13, 14, 15, 16, 17]) + alone(&[18]) - alone(&[1]) - alone(&[2, 3, 4, 5, 6]))
            * reshiki::qcdata::KCAL_PER_HARTREE;
    let mut app = reaction_app(saved, arrow);
    let energy = app
        .xtb_resolve_reaction(&app.tab.doc, arrow, None)
        .batch
        .map(|batch| batch.totals.energy)
        .unwrap();
    assert!((energy - separated).abs() < 1e-6, "{energy} vs {separated}");

    app.xtb_place_energy_profile(Some(arrow));
    let placed = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|graphic| graphic.energy_profile.as_deref())
        .expect("a profile is placed");
    assert_eq!(placed.states.len(), linked.states.len());
    for (placed, linked) in placed.states.iter().zip(&linked.states) {
        assert_eq!(placed.kind, linked.kind);
        assert!((placed.energy_kcal - linked.energy_kcal).abs() < 1e-6);
        assert_eq!(placed.geometry.is_some(), linked.geometry.is_some());
    }
    assert_eq!(placed.states.len(), 3, "reactant, TS and product");
}

/// `ts --rsk` on the SN2 arrow with the built command line `executable`.
fn sn2_cli(executable: &std::ffi::OsStr, input: &[u8], flags: &[&str]) -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let (source, output) = (
        directory.path().join("in.rsk"),
        directory.path().join("out.rsk"),
    );
    std::fs::write(&source, input).unwrap();
    let process = std::process::Command::new(executable)
        .args(["--cli", "ts", "--rsk"])
        .arg(&source)
        .args(["--method", "gfn2", "--arrow", "19", "--accept-proposed"])
        .args(flags)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        process.status.success(),
        "{}",
        String::from_utf8_lossy(&process.stderr)
    );
    std::fs::read(output).unwrap()
}

/// The SN2 search, then again with a profile linked to its arrow.
fn sn2_with_linked_profile(executable: &std::ffi::OsStr) -> Document {
    let sn2: &[u8] = include_bytes!(
        "../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    );
    let ethane: &[u8] = include_bytes!(
        "../../../../tests/fixtures/transition-state-endpoints/ethane-linked-profile.rsk"
    );
    let first = Document::from_native_file(&sn2_cli(executable, sn2, &[])).unwrap();
    let reaction = reshiki::reactions::preview(&first, 19).unwrap();
    let mut graphic =
        serde_json::from_slice::<serde_json::Value>(ethane).unwrap()["graphics"][0].clone();
    graphic["id"] = first.next_id().into();
    graphic["energy_profile"]["source"] = 19.into();
    graphic["energy_profile"]["source_key"] =
        reshiki::reaction_profile::source_key(&first, &reaction).into();
    let mut input =
        serde_json::from_slice::<serde_json::Value>(&first.file_json().unwrap()).unwrap();
    input["graphics"].as_array_mut().unwrap().push(graphic);
    let input = serde_json::to_vec(&input).unwrap();
    Document::from_native_file(&sn2_cli(executable, &input, &[])).unwrap()
}

/// The linked SN2 profile with its saddle set as the energy zero, then the
/// search again in water from the command line: the file keeps the zero on
/// the saddle and holds the profile the desktop places from the same
/// calculations.
#[test]
fn a_command_line_solvent_rerun_keeps_a_manual_saddle_zero() {
    let Some(executable) = std::env::var_os("RESHIKI_NAMING_HELPER") else {
        return;
    };
    let arrow = 19;
    let mut gas = sn2_with_linked_profile(&executable);
    let figure = gas
        .graphics
        .iter_mut()
        .find_map(|graphic| graphic.energy_profile.as_deref_mut())
        .unwrap();
    assert_eq!(figure.states.len(), 3);
    assert!(figure.set_zero(1));
    let mut water = Document::from_native_file(&sn2_cli(
        &executable,
        &gas.file_json().unwrap(),
        &["--solvent", "water"],
    ))
    .unwrap();
    let linked = water
        .graphics
        .iter()
        .position(|graphic| graphic.energy_profile.is_some())
        .unwrap();
    let linked = water.graphics.remove(linked).energy_profile.unwrap();
    assert_eq!(
        linked.reference.as_ref().and_then(|zero| zero.state),
        Some(1),
        "the saddle stays the zero"
    );

    let mut app = reaction_app(water, arrow);
    app.xtb_place_energy_profile(Some(arrow));
    let placed = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|graphic| graphic.energy_profile.as_deref())
        .expect("a profile is placed");
    assert_eq!(placed.states.len(), 3, "reactant, TS and product");
    assert_eq!(placed.states.len(), linked.states.len());
    let saddle = placed.states[1].energy_kcal;
    for (placed, linked) in placed.states.iter().zip(&linked.states) {
        assert_eq!(placed.kind, linked.kind);
        assert!(
            (placed.energy_kcal - saddle - linked.energy_kcal).abs() < 1e-6,
            "{} vs {}",
            placed.energy_kcal - saddle,
            linked.energy_kcal
        );
    }
}

/// A saddle at another level than the card shows, as after Refine with
/// g-xTB, is measured from the separated species at its own level.
#[test]
fn a_saddle_reads_the_separated_species_at_its_own_level() {
    let (mut app, arrow, ..) = two_to_two_search();
    let gas = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    let water = crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    };
    app.xtb_set_level(water);
    calculate(&mut app, arrow);
    for _ in 0..4 {
        optimize_species(&mut app);
    }
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: None,
    });
    // The same saddle in water, with no reference saved yet.
    let mut saddle = (*gas).clone();
    let reshiki::qcdata::Settings::Xtb(settings) = &mut saddle.settings else {
        unreachable!()
    };
    settings.solvent = Some(reshiki::qcdata::Solvent {
        model: reshiki::qcdata::SolventModel::Alpb,
        name: "water".into(),
        state: Default::default(),
        correction: None,
    });
    let run = saddle.run.as_mut().unwrap();
    run.transition_state
        .as_mut()
        .unwrap()
        .separated_reactants_hartree = None;
    assert!(
        app.xtb_separated_barrier(&app.tab.doc, arrow, &saddle)
            .is_some(),
        "{}",
        app.status
    );
}

/// A build that reads up to an older version refuses a file with a 2→2
/// search's separated-reactant reference by its version number.
#[test]
fn a_separated_reference_saves_above_every_older_version() {
    let (app, ..) = two_to_two_search();
    let bytes = app.tab.doc.file_json().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["version"], reshiki::document::SEPARATED_REACTANTS);
    let reopened = Document::from_json(&bytes).unwrap();
    let separated = |doc: &Document| {
        doc.science.results.iter().find_map(|stored| {
            stored
                .result
                .run
                .as_ref()?
                .transition_state
                .as_ref()?
                .separated_reactants_hartree
        })
    };
    assert!(separated(&reopened).is_some());
    assert_eq!(separated(&reopened), separated(&app.tab.doc));
}

/// A profile placed before a 2→2 re-run follows the new search from the
/// separated species, in the search's Undo step.
#[test]
fn a_placed_profile_follows_a_two_to_two_rerun() {
    let (mut app, arrow, ..) = two_to_two_search();
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    calculate(&mut app, arrow);
    let running = app.tab.doc.clone();
    complete(&mut app);
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    let profile = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.energy_profile.as_deref())
        .unwrap();
    let separated =
        (search.energy_hartree.unwrap() + 2. * 5.070176) * reshiki::qcdata::KCAL_PER_HARTREE;
    assert!(
        (profile.states[1].energy_kcal - separated).abs() < 1e-6,
        "{}",
        profile.method
    );
    assert!(profile.method.contains("from the separated species"));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, running, "one Undo step");
}

/// The placed profile of a 2→2 search plots the barrier from the separated
/// species and names the encounter-complex barrier beside the method.
#[test]
fn a_two_to_two_profile_reads_from_the_separated_species() {
    let (mut app, arrow, ..) = two_to_two_search();
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = app.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    use reshiki::graphics::EnergyProfileStateKind::{Product, Reactant, TransitionState};
    let kinds: Vec<_> = profile.states.iter().map(|state| state.kind).collect();
    assert_eq!(kinds, [Reactant, TransitionState, Product]);
    let separated =
        (search.energy_hartree.unwrap() + 2. * 5.070176) * reshiki::qcdata::KCAL_PER_HARTREE;
    assert!((profile.states[1].energy_kcal - separated).abs() < 1e-6);
    assert!(
        profile.method.ends_with("from the separated species"),
        "{}",
        profile.method
    );
    // The encounter-complex barrier follows the profile's unit.
    let mut graphic = app.tab.doc.graphics.last().unwrap().clone();
    graphic.energy_profile.as_mut().unwrap().unit = reshiki::graphics::EnergyUnit::KjPerMol;
    let (_, labels, _) = graphic.energy_profile_scene(&reshiki::style::DEFAULT, &app.tab.doc);
    let caption = labels
        .iter()
        .find(|label| label.text.contains("encounter-complex barrier"))
        .unwrap();
    let complex = profile.encounter_barrier_kcal.unwrap();
    let kj = format!("{:.1} kJ/mol", complex * 4.184).replace('-', "−");
    assert!(
        caption
            .text
            .ends_with(&format!("encounter-complex barrier {kj}")),
        "{}",
        caption.text
    );
}

/// Saved and reopened, a 2→2 profile still plots the barrier from the
/// separated species, from the reference saved with the search.
#[test]
fn a_reopened_two_to_two_profile_reads_from_the_separated_species() {
    let (app, arrow, ..) = two_to_two_search();
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    let separated = app
        .xtb_separated_barrier(&app.tab.doc, arrow, &search)
        .unwrap()
        .0;
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    send(
        &mut reopened,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = reopened.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    assert!(
        profile.method.ends_with("from the separated species"),
        "{}",
        profile.method
    );
    assert!((profile.states[1].energy_kcal - separated).abs() < 1e-6);
    assert!(profile.encounter_barrier_kcal.is_some());
}

/// A reaction energy run alone in water after a gas 2→2 search does not
/// lend its label and product energy to the gas saddle: the placed profile
/// keeps the saddle's own level, and its saddle and product both come from
/// the gas species.
#[test]
fn a_profile_keeps_the_saddles_level_after_species_at_another() {
    let (mut app, arrow, ..) = two_to_two_search();
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    let separated = app
        .xtb_separated_barrier(&app.tab.doc, arrow, &search)
        .unwrap()
        .0;
    let gas = app.xtb_resolve_reaction(&app.tab.doc, arrow, None).batch;
    let gas = gas.expect("the gas species").totals.energy;
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    });
    app.tab.xtb.ts_card.barrier = false;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(&mut app);
    }
    assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    assert!(answer.batch.is_some(), "the water species are shown");
    let (_, endpoint) = answer.search_energies.unwrap();
    assert!((endpoint - gas).abs() > 1e-3, "the path's product differs");
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = app.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    assert!(!profile.method.contains("water"), "{}", profile.method);
    assert!(profile.method.ends_with("from the separated species"));
    assert!(profile.encounter_barrier_kcal.is_some());
    assert!((profile.states[1].energy_kcal - separated).abs() < 1e-6);
    assert!((profile.states[2].energy_kcal - gas).abs() < 1e-6);
}

/// Applied after review, a 2→2 search links its separated species and
/// saves their reference, as when it is stored directly.
#[test]
fn an_applied_two_to_two_search_links_its_separated_species() {
    let (doc, arrow, [cl, ..]) = sn2();
    let mut app = reaction_app(doc, arrow);
    assert!(search_builds_a_complex(&mut app, arrow));
    let _ = app.update(Message::AtomText(crate::app::atom_text::Action::Begin(
        Some(cl),
    )));
    complete(&mut app);
    assert!(
        matches!(
            app.tab.xtb.outcome,
            Some(crate::app::xtb::Outcome::Review(_))
        ),
        "{}",
        app.status
    );
    app.tab.atom_text = None;
    send(&mut app, XtbAction::ApplyAnyway);
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    assert!(
        saved_search(&search)
            .unwrap()
            .separated_reactants_hartree
            .is_some(),
        "{}",
        app.status
    );
    assert!(
        app.xtb_energy_levels(&app.tab.doc, arrow, Some(&search))
            .0
            .is_some(),
        "the separated-species energies belong to this search"
    );
}

/// The SN2 species with halide anions, or with neutral doublet halogens.
fn sn2_species(app: &App, ions: bool) -> Vec<energy::Species> {
    let reaction = &app.tab.doc.reactions[0];
    let sides = [(&reaction.reactants, false), (&reaction.products, true)];
    sides
        .into_iter()
        .flat_map(|(side, product)| side.iter().map(move |p| (p, product)))
        .map(|(participant, product)| {
            let halogen = participant.atoms.len() == 1;
            energy::Species {
                atoms: participant.atoms.clone(),
                coefficient: u32::from(participant.coefficient),
                product,
                charge: if halogen && ions { -1 } else { 0 },
                multiplicity: if halogen && !ions { 2 } else { 1 },
            }
        })
        .collect()
}

/// Answer one species' optimization, `lower` hartree below the usual energy.
fn optimize_species_lower(app: &mut App, lower: f64) {
    answer_species_model(app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let launch = run.launch.as_ref().expect("the species starts");
    let positions = launch.frame.positions_angstrom.clone();
    let mut report = crate::app::xtb::tests::optimization(&positions, &positions);
    report.energy -= lower;
    report.computed.energy -= lower;
    report.computed.settings.charge = run.config.charge;
    report.computed.settings.uhf = run.config.unpaired;
    crate::app::xtb::tests::event(app, crate::app::xtb::run::Event::Done(Ok(Arc::new(report))));
}

/// After an anionic 2→2 search, species run alone as neutral doublets at the
/// same level are another electronic state: the card's reaction energy and
/// diagram read the anions' product, as the placed profile does.
#[test]
fn the_card_diagram_keeps_the_saddles_electronic_state() {
    let (mut app, arrow, ..) = two_to_two_search();
    let batch = sn2_species(&app, false);
    let _ = app.xtb_reaction_energy_begin(arrow, batch, state::Task::Optimize, None);
    // Only the doublet halogens run; the methyl halides are reused. The
    // bromine atom lies lower, so this batch has its own ΔE.
    let mut runs = 0;
    while app.tab.xtb.energy_state.in_progress() {
        answer_species_model(&mut app);
        let launch = app.tab.xtb.run.as_ref().unwrap().launch.as_ref().unwrap();
        let bromine = launch.frame.numbers == [35];
        optimize_species_lower(&mut app, if bromine { 0.01 } else { 0. });
        runs += 1;
    }
    assert_eq!(runs, 2, "{}", app.status);
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    let barrier = answer
        .presentation
        .as_ref()
        .and_then(|view| view.refined_kcal);
    let (plotted, product) = card::diagram(&answer, barrier);
    let readout = answer.batch.as_ref().map(|batch| batch.totals.energy);
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = app.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    let placed: Vec<_> = profile.states.iter().map(|s| s.energy_kcal).collect();
    assert_eq!(placed.len(), 3, "{}", profile.method);
    let card = [plotted.unwrap_or(f64::NAN), product.unwrap_or(f64::NAN)];
    assert!(
        (card[0] - placed[1]).abs() < 1e-6 && (card[1] - placed[2]).abs() < 1e-6,
        "card {card:?}, profile {placed:?}"
    );
    let readout = readout.unwrap_or(f64::NAN);
    assert!(
        (readout - placed[2]).abs() < 1e-6,
        "Reaction ΔE {readout}, profile {placed:?}"
    );
}

/// Products in another electronic state with the same totals, CH₃Cl⁻ and
/// Br· doublets beside the SN2 anions' reactants, are not the search's
/// species: their ΔE is not saved with it.
#[test]
fn products_in_another_state_are_not_saved_with_the_search() {
    let (mut app, arrow, ..) = two_to_two_search();
    let saved = |app: &App| {
        let file = app.tab.doc.file_json().unwrap();
        let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
        reopened
            .xtb_resolve_reaction(&reopened.tab.doc, arrow, None)
            .batch
            .map(|batch| batch.totals.energy)
    };
    let before = saved(&app).unwrap();
    let mut batch = sn2_species(&app, true);
    for species in batch.iter_mut().filter(|species| species.product) {
        species.charge = if species.atoms.len() == 1 { 0 } else { -1 };
        species.multiplicity = 2;
    }
    let _ = app.xtb_reaction_energy_begin(arrow, batch, state::Task::Optimize, None);
    let mut runs = 0;
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species_lower(&mut app, 0.01);
        runs += 1;
    }
    assert_eq!(runs, 2, "only the products run: {}", app.status);
    let after = saved(&app).unwrap();
    assert!((after - before).abs() < 1e-6, "saved ΔE {before} → {after}");
}

/// After the bromide SN2 search, both Br relabelled I and the iodide species
/// calculated at the same level: the stale saddle's saved bromides never
/// stand in for them, on the card or in a placed profile.
#[test]
fn a_stale_reference_never_replaces_a_relabelled_reactions_species() {
    let (mut app, arrow, [.., br], _) = two_to_two_search();
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    let product = app.tab.doc.reactions[0].products[1].atoms[0];
    for atom in [br, product] {
        app.tab.doc.atom_mut(atom).unwrap().element = "I".into();
    }
    assert!(app.xtb_ts_result_stale(&search));
    app.tab.xtb.ts_card.barrier = false;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(&mut app);
    }
    assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
    let iodine = |frames: &[Vec<Arc<reshiki::qcdata::Frame>>; 2]| {
        frames
            .iter()
            .flatten()
            .any(|frame| frame.numbers.contains(&53))
    };
    let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
    assert!(
        answer
            .batch
            .as_ref()
            .is_some_and(|batch| iodine(&batch.frames))
    );
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = app.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    let product = profile.states.last().unwrap().geometry.as_ref().unwrap();
    assert!(product.frame.numbers.contains(&53), "{}", profile.method);
}

/// A placed 2→2 profile shows the saddle's geometry at its TS, placed live
/// or after reopening.
#[test]
fn a_placed_two_to_two_profile_shows_the_saddle() {
    let (mut app, arrow, ..) = two_to_two_search();
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    for app in [&mut app, &mut reopened] {
        send(app, XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))));
        let profile = app.tab.doc.graphics.last().unwrap();
        let profile = profile.energy_profile.as_ref().unwrap();
        let geometry: Vec<_> = profile
            .states
            .iter()
            .map(|s| s.geometry.is_some())
            .collect();
        assert_eq!(geometry, [true; 3], "{}", profile.method);
    }
}

/// Reusing both reactants and recalculating only a product at the same
/// level changes the reaction energy; the search saves it, so the reopened
/// card shows the same ΔE.
#[test]
fn a_product_only_change_is_saved_with_the_search() {
    let (mut app, arrow, ..) = two_to_two_search();
    let reaction = |app: &App| {
        app.xtb_resolve_reaction(&app.tab.doc, arrow, None)
            .batch
            .map(|batch| batch.totals.energy)
    };
    let before = reaction(&app).unwrap();
    let atom = app.tab.doc.reactions[0].products[0].atoms[0];
    let science = &mut app.tab.doc.science;
    let product: Vec<_> = science
        .results
        .iter()
        .filter(|stored| {
            saved_search(&stored.result).is_none()
                && science
                    .attachment(stored.attachment)
                    .is_some_and(|link| link.atoms.contains(&Some(atom)))
        })
        .map(|stored| Arc::clone(&stored.result))
        .collect();
    assert!(!product.is_empty());
    science.results.retain(|stored| {
        !product
            .iter()
            .any(|result| Arc::ptr_eq(result, &stored.result))
    });
    app.tab.xtb.ts_card.barrier = false;
    calculate(&mut app, arrow);
    let mut runs = 0;
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species_lower(&mut app, 0.01);
        runs += 1;
    }
    assert_eq!(runs, 1, "only the product runs: {}", app.status);
    let live = reaction(&app).unwrap();
    assert!((live - before).abs() > 1., "{before} → {live}");
    let file = app.tab.doc.file_json().unwrap();
    let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    let saved = reaction(&reopened).unwrap();
    assert!((saved - live).abs() < 1e-6, "live {live}, reopened {saved}");
}

/// Placed after reopening, with no species in memory, a 2→2 profile takes
/// the reaction energy saved with the search, as the card does.
#[test]
fn a_profile_placed_after_reopening_matches_the_card() {
    let (app, arrow, ..) = two_to_two_search();
    let file = app.tab.doc.file_json().unwrap();
    let mut reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    let answer = reopened.xtb_resolve_reaction(&reopened.tab.doc, arrow, None);
    let card = answer.batch.unwrap().totals.energy;
    send(
        &mut reopened,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = reopened.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    let product = profile.states.last().unwrap().energy_kcal;
    assert!(
        (product - card).abs() < 1e-6,
        "card {card}, profile {product}"
    );
}

/// A reopened SN2 search saved with no separated reference, as an older
/// build saves it: a species-only batch with neutral doublet halogens is in
/// another electronic state than the anionic saddle and is not its
/// reference; the halide anions are, and stay so after neutral ones again.
#[test]
fn species_in_another_electronic_state_are_not_the_saddles_reference() {
    let (app, arrow, ..) = two_to_two_search();
    let file = app.tab.doc.file_json().unwrap();
    let mut app = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let mut search = (*stored.result).clone();
    let run = search.run.as_mut().unwrap();
    run.transition_state
        .as_mut()
        .unwrap()
        .separated_reactants_hartree = None;
    stored.result = Arc::new(search);
    let search = Arc::clone(&stored.result);
    select(&mut app, arrow);
    for (ions, reference) in [(false, false), (true, true), (false, true)] {
        let batch = sn2_species(&app, ions);
        let _ = app.xtb_reaction_energy_begin(arrow, batch, state::Task::Optimize, None);
        while app.tab.xtb.energy_state.in_progress() {
            optimize_species(&mut app);
        }
        assert_eq!(
            app.xtb_separated_barrier(&app.tab.doc, arrow, &search)
                .is_some(),
            reference,
            "ions {ions}: {}",
            app.status
        );
    }
}

/// After an electronic 2→2 search, a same-level Opt+Freq species batch whose
/// tighter optimization lowers every species is the placed profile's one
/// zero: the saddle and the product are both measured from it. The search
/// saves that reference, so a reopened card gives the same barrier; and
/// the profile's update is part of the last species' Undo step.
#[test]
fn a_later_reference_is_saved_and_undone_with_its_last_species() {
    let (mut app, arrow, ..) = two_to_two_search();
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let placed = |app: &App| {
        let profile = app.tab.doc.graphics.last().unwrap();
        let profile = profile.energy_profile.as_ref().unwrap();
        profile
            .states
            .iter()
            .map(|s| s.energy_kcal)
            .collect::<Vec<_>>()
    };
    let before = placed(&app);
    app.tab.xtb.ts_card.barrier = false;
    app.tab.xtb.ts_card.free_energy = true;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optfreq_species(&mut app, 0.005);
    }
    let after = placed(&app);
    assert!((after[1] - before[1]).abs() > 1., "{before:?} → {after:?}");
    let file = app.tab.doc.file_json().unwrap();
    let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    let results = &reopened.tab.doc.science.results;
    let search = results
        .iter()
        .rev()
        .map(|stored| &stored.result)
        .find(|result| saved_search(result).is_some())
        .unwrap();
    let card = reopened
        .xtb_separated_barrier(&reopened.tab.doc, arrow, search)
        .unwrap()
        .0;
    assert!(
        (card - after[1]).abs() < 1e-6,
        "card {card}, profile {after:?}"
    );
    let saved = reopened
        .xtb_resolve_reaction(&reopened.tab.doc, arrow, None)
        .batch
        .unwrap()
        .totals
        .energy;
    assert!(
        (saved - after[2]).abs() < 1e-6,
        "saved ΔE {saved}, profile {after:?}"
    );
    let results = app.tab.doc.science.results.len();
    let latest = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.science.results.len(), results - 1);
    assert_eq!(placed(&app), before, "{}", app.status);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, latest, "Redo restores the saved reference");
}

/// After an electronic 2→2 search, a same-level Opt+Freq species batch whose
/// tighter optimization lowers every species is the placed profile's one
/// zero: the saddle and the product are both measured from it.
#[test]
fn a_later_species_batch_is_the_profiles_one_zero() {
    let (mut app, arrow, ..) = two_to_two_search();
    let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    app.tab.xtb.ts_card.barrier = false;
    app.tab.xtb.ts_card.free_energy = true;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optfreq_species(&mut app, 0.005);
    }
    assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let profile = app.tab.doc.graphics.last().unwrap();
    let profile = profile.energy_profile.as_ref().unwrap();
    let reactants = 2. * (-5.070176 - 0.005);
    let barrier = (search.energy_hartree.unwrap() - reactants) * reshiki::qcdata::KCAL_PER_HARTREE;
    let energies: Vec<_> = profile.states.iter().map(|s| s.energy_kcal).collect();
    assert!((energies[1] - barrier).abs() < 1e-6, "{energies:?}");
    // Every species moved alike: no reaction energy.
    assert!(energies[2].abs() < 1e-6, "{energies:?}");
}

/// A gas 2→2 profile placed first keeps its saddle when the species alone
/// then run in water: the water species are not the saddle's reference, and
/// the profile ends as one placed after them.
#[test]
fn a_placed_profile_keeps_its_saddle_through_later_species_at_another_level() {
    let (mut app, arrow, ..) = two_to_two_search();
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    let placed = |app: &App| {
        let profile = app.tab.doc.graphics.last().unwrap();
        let profile = profile.energy_profile.as_ref().unwrap();
        let energies: Vec<_> = profile.states.iter().map(|s| s.energy_kcal).collect();
        (
            profile.method.clone(),
            energies,
            profile.encounter_barrier_kcal,
        )
    };
    let before = placed(&app);
    app.xtb_set_level(crate::app::xtb::level::Level {
        method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    });
    app.tab.xtb.ts_card.barrier = false;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(&mut app);
    }
    assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
    let after = placed(&app);
    assert_eq!(after.0, before.0, "the saddle's level");
    assert_eq!(after.1[1], before.1[1], "the saddle");
    assert_eq!(after.2, before.2);
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    assert_eq!(placed(&app), after, "as placed after the species");
}

/// A free-energy 2→2 search whose saved reference lacks a Gibbs energy
/// takes both energies from a later species batch with one, and keeps them
/// through an electronic rerun of the same species.
#[test]
fn an_incomplete_saved_reference_takes_both_energies_from_later_species() {
    let (mut app, arrow, ..) = two_to_two_search();
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let mut search = (*stored.result).clone();
    let run = search
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    run.free_energy = true;
    run.separated_reactants_hartree = Some((-10.2, None));
    stored.result = Arc::new(search);
    let search = Arc::clone(&stored.result);
    app.tab.xtb.ts_card.barrier = false;
    app.tab.xtb.ts_card.free_energy = true;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optfreq_species(&mut app, 0.005);
    }
    let (energy, gibbs) = app
        .xtb_separated_reactants(&app.tab.doc, arrow, &search)
        .unwrap();
    let expected = 2. * (-5.070176 - 0.005);
    assert!((energy - expected).abs() < 1e-9, "{energy}");
    let gibbs = gibbs.expect("the species' Gibbs energy");
    assert!((gibbs - (expected + 2. * 0.001769)).abs() < 1e-9, "{gibbs}");
    app.tab.xtb.ts_card.free_energy = false;
    calculate(&mut app, arrow);
    while app.tab.xtb.energy_state.in_progress() {
        optimize_species(&mut app);
    }
    assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
    let (_, kept) = app
        .xtb_separated_reactants(&app.tab.doc, arrow, &search)
        .unwrap();
    assert_eq!(kept, Some(gibbs), "{}", app.status);
}

/// A 2→2 search whose bromides are relabelled iodides is stale: an iodide
/// species batch at the same level and in the same states is not saved as
/// its reference, and the card keeps the barriers from the bromide species,
/// in its main row and in the linked GFN2-xTB / g-xTB row, also after
/// reopen.
#[test]
fn a_stale_search_keeps_its_saved_reference() {
    for refine in [false, true] {
        let (mut app, arrow, [.., br], _) = two_to_two_search();
        let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
        let saved = saved_search(&search).unwrap().separated_reactants_hartree;
        assert!(saved.is_some());
        if refine {
            refine_with_gxtb(&mut app, arrow);
        }
        // The barriers the card shows: its main row and the linked pair's.
        let shown = |app: &App| {
            let answer = app.xtb_resolve_reaction(&app.tab.doc, arrow, None);
            (answer.separated, answer.linked_separated)
        };
        let bromide = shown(&app);
        if refine {
            assert!(bromide.1.is_some_and(|[gfn2, _]| gfn2.is_some()));
        } else {
            assert!(bromide.0.is_some() && bromide.1.is_none());
        }
        let product = app.tab.doc.reactions[0].products[1].atoms[0];
        for atom in [br, product] {
            app.tab.doc.atom_mut(atom).unwrap().element = "I".into();
        }
        assert!(app.xtb_ts_result_stale(&search));
        app.xtb_set_level(crate::app::xtb::level::Level {
            method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
            solvent: None,
        });
        app.tab.xtb.ts_card.barrier = false;
        app.tab.xtb.ts_card.free_energy = true;
        calculate(&mut app, arrow);
        while app.tab.xtb.energy_state.in_progress() {
            optfreq_species(&mut app, 0.005);
        }
        assert!(app.tab.xtb.run.is_none(), "species only: {}", app.status);
        assert_eq!(shown(&app), bromide, "refine {refine}: {}", app.status);
        let file = app.tab.doc.file_json().unwrap();
        let reopened = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
        assert_eq!(shown(&reopened), bromide, "refine {refine}, reopened");
        let mut unmapped = reopened.tab.doc.clone();
        for atom in &mut unmapped.atoms {
            atom.map_num = 0;
        }
        assert_eq!(
            shown(&reaction_app(unmapped, arrow)),
            bromide,
            "maps removed"
        );
        let reference = reopened
            .tab
            .doc
            .science
            .results
            .iter()
            .filter_map(|stored| saved_search(&stored.result))
            .find(|saved| saved.method == reshiki::qcdata::XtbMethod::Gfn2Xtb)
            .unwrap()
            .separated_reactants_hartree;
        assert_eq!(reference, saved);
    }
}

/// The SN2 product bromide drawn as a neutral atom and set to −1 with no
/// unpaired electron in the review sheet:
/// the search runs balanced and saves its separated reference, stored
/// directly or applied after review.
#[test]
fn a_reviewed_charge_keeps_the_separated_reference() {
    for apply in [false, true] {
        let (mut doc, arrow, [cl, ..]) = sn2();
        let bromide = doc.reactions[0].products[1].atoms[0];
        let atom = doc.atom_mut(bromide).unwrap();
        atom.charge = 0;
        atom.radical_electrons = 1;
        let mut app = reaction_app(doc, arrow);
        send(&mut app, XtbAction::Ts(Action::Calculate(arrow)));
        assert!(app.ts_review_visible());
        // The sheet lists the reactants, then the products.
        for action in [
            review::Action::Charge(3, "-1".into()),
            review::Action::Unpaired(3, "0".into()),
        ] {
            send(&mut app, XtbAction::Ts(Action::ReviewSheet(action)));
        }
        send(
            &mut app,
            XtbAction::Ts(Action::ReviewSheet(review::Action::Accept)),
        );
        while app.tab.xtb.energy_state.in_progress() {
            optimize_species(&mut app);
        }
        assert!(
            app.tab.xtb.run.as_ref().is_some_and(|run| run.ts.is_some()),
            "{}",
            app.status
        );
        if apply {
            let _ = app.update(Message::AtomText(crate::app::atom_text::Action::Begin(
                Some(cl),
            )));
        }
        complete(&mut app);
        if apply {
            assert!(matches!(
                app.tab.xtb.outcome,
                Some(crate::app::xtb::Outcome::Review(_))
            ));
            app.tab.atom_text = None;
            send(&mut app, XtbAction::ApplyAnyway);
        }
        let search = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
        assert!(
            saved_search(&search)
                .unwrap()
                .separated_reactants_hartree
                .is_some(),
            "apply {apply}: {}",
            app.status
        );
    }
}

/// Refine `arrow`'s GFN2-xTB 2→2 search with g-xTB: a verified g-xTB
/// saddle, as in the plain refinement test. Returns the GFN2-xTB search
/// and its refinement.
fn refine_with_gxtb(app: &mut App, arrow: u64) -> (Arc<CalcResult>, Arc<CalcResult>) {
    let source = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    send(
        app,
        XtbAction::Ts(Action::RefineGxtb(arrow, source.clone())),
    );
    let run = app.tab.xtb.run.as_ref().expect("the refinement starts");
    assert_eq!(run.config.method, reshiki::qcdata::XtbMethod::GXtb);
    let serial = run.serial;
    // A verified g-xTB saddle, as in the plain refinement test.
    let mut report = irc_profile::connected_report(run.launch.as_ref().unwrap());
    let reshiki::qcdata::Settings::Xtb(settings) = &mut report.result.settings else {
        unreachable!()
    };
    settings.method = reshiki::qcdata::XtbMethod::GXtb;
    report.result.provenance.method = Some(settings.method.label().into());
    report.result.energy_hartree = Some(-6.9);
    report.result.trajectory = None;
    report.extras.endpoint_energies_hartree = [-7., -7.01];
    report.extras.image_positions.clear();
    let irc = report.extras.irc.as_mut().unwrap();
    irc.trajectory.energies_hartree = vec![-7.0, -6.9, -7.01];
    irc.neb_arc_lengths_sqrt_amu_bohr.clear();
    for (end, energy) in irc
        .relaxed_ends
        .as_mut()
        .unwrap()
        .iter_mut()
        .zip([-7., -7.01])
    {
        end.energy_hartree = energy;
    }
    send(
        app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );
    let refined = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    (source, refined)
}

/// Refine with g-xTB after a GFN2-xTB 2→2 search, with no g-xTB species:
/// the GFN2-xTB barrier is measured from the separated species and the
/// g-xTB one from the encounter complex, and the card names each.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_two_to_two_refinement_names_each_barriers_reference() {
    let (mut app, arrow, ..) = two_to_two_search();
    let (source, refined) = refine_with_gxtb(&mut app, arrow);
    assert_eq!(
        saved_search(&refined).unwrap().method,
        reshiki::qcdata::XtbMethod::GXtb
    );
    assert!(
        app.xtb_separated_barrier(&app.tab.doc, arrow, &source)
            .is_some()
    );
    assert!(
        app.xtb_separated_barrier(&app.tab.doc, arrow, &refined)
            .is_none()
    );
    let ui = card::tests::ViewHarness::new().await;
    let texts = ui.inspect(app.xtb_reaction_card(arrow)).texts;
    assert!(
        texts.iter().any(|text| text == "separated species"),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == "from the encounter complex"),
        "{texts:?}"
    );
}

/// A free-energy 2→2 search whose complex frequencies failed still gives
/// ΔG‡ from the separated species; the complex's note gives ΔE‡ alone.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_failed_complex_frequency_keeps_the_separated_gibbs_barrier() {
    let (mut app, arrow, ..) = two_to_two_search();
    let thermo = crate::app::xtb::tests::optfreq(&[[0.; 3]], &[[0.; 3]])
        .computed
        .thermo
        .unwrap();
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let mut search = (*stored.result).clone();
    search.thermo = Some(thermo.clone());
    let run = search
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    run.free_energy = true;
    run.endpoint_thermo = Some([None, Some(thermo)]);
    let (energy, _) = run.separated_reactants_hartree.unwrap();
    run.separated_reactants_hartree = Some((energy, Some(energy + 0.01)));
    stored.result = Arc::new(search);
    let ui = card::tests::ViewHarness::new().await;
    let texts = ui.inspect(app.xtb_reaction_card(arrow)).texts;
    assert!(
        texts
            .iter()
            .any(|text| text.contains("ΔG‡ ") && !text.starts_with("From")),
        "{texts:?}"
    );
    let note = texts
        .iter()
        .find(|text| text.starts_with("From the encounter complex: ΔE‡ "))
        .unwrap_or_else(|| panic!("{texts:?}"));
    assert!(!note.contains("ΔG‡"), "{note}");
}

fn finish_prepared_model(app: &mut App) {
    let Some(job) = &app.tab.model_job else {
        return;
    };
    let state = &job.prepared.molecule().state;
    let mut positions: Vec<_> = (0..state.graph.atoms.len())
        .map(|index| Point3 {
            x: 1.5 * index as f64,
            y: 0.,
            z: 0.,
        })
        .collect();
    let mut parents = vec![];
    for (i, (atom, valence)) in state.graph.atoms.iter().zip(&state.valences).enumerate() {
        for j in 0..(u32::from(atom.explicit_hydrogens) + valence.implicit_hydrogens) {
            positions.push(Point3 {
                x: positions[i].x,
                y: (j as f64 * 2.).cos(),
                z: (j as f64 * 2.).sin(),
            });
            parents.push(i);
        }
    }
    let _ = app.finish_model(positions, parents);
}

#[test]
fn outgoing_alias_of_drawn_transition_state_finds_live_saved_failed_and_legacy_ts() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
    );
    for assigned in [true, false] {
        let mut doc = Document::from_json(bytes).unwrap();
        let [incoming, outgoing] = [doc.arrows[0].id, doc.arrows[1].id];
        doc.reactions.clear();
        for atom in &mut doc.atoms {
            atom.map_num = 0;
            atom.map_origin = Default::default();
        }
        if assigned {
            let previews = reshiki::reactions::Previews::new(&doc);
            doc.reactions = [incoming, outgoing]
                .map(|id| previews.raw(id).unwrap())
                .to_vec();
        }
        let before_reactions = doc.reactions.clone();
        let source = reshiki::reactions::review::with_roles(&doc, incoming).unwrap();
        let proposal =
            reshiki::reaction_mapping::propose(&source, incoming, Default::default()).unwrap();
        let mut mapped = proposal.apply(&source, true).unwrap();
        mapped.reactions = before_reactions;

        let mut app = reaction_app(mapped, outgoing);
        app.tab.xtb.ts_card.reaction_energy = false;
        app.inspector_open = true;
        app.inspector_tab = crate::app::InspectorTab::Predict;
        app.xtb.page = crate::app::xtb::Page::Xtb;
        assert_eq!(app.xtb_selected_reaction(), Some(incoming));
        assert!(
            !app.xtb_reaction_bond_marks().is_empty(),
            "assigned {assigned}"
        );

        // Live TS search launched from the outgoing alias runs on canonical incoming.
        calculate(&mut app, outgoing);
        finish_prepared_model(&mut app);
        let live = app.xtb_live_ts().expect(&app.status);
        assert_eq!(live.request.arrow, incoming);
        let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![outgoing])));
        assert_eq!(app.xtb_selected_reaction(), Some(incoming));
        // Selecting an arrow on the canvas switches to Properties (sync_arrows);
        // returning to Predict shows the live canonical search card for the outgoing alias.
        assert_eq!(app.inspector_tab, crate::app::InspectorTab::Properties);
        assert!(!app.xtb_reaction_card_shows_live_search());
        let _ = app.update(Message::Inspector(crate::app::InspectorTab::Predict));
        assert!(app.xtb_reaction_card_shows_live_search());
        assert!(app.xtb_show_reaction_path(outgoing));
        assert!(app.xtb_palette_live_ts().is_some());

        // Saved TS result resolves identically via incoming and outgoing aliases.
        complete(&mut app);
        let card::ArrowResult::Found(by_incoming) = app.xtb_ts_card_result(incoming) else {
            panic!("saved TS missing on incoming (assigned {assigned})");
        };
        let card::ArrowResult::Found(by_outgoing) = app.xtb_ts_card_result(outgoing) else {
            panic!("saved TS missing on outgoing (assigned {assigned})");
        };
        assert!(Arc::ptr_eq(by_incoming, by_outgoing));
        assert!(Arc::ptr_eq(
            app.xtb_ts_card_display_result(outgoing).found().unwrap(),
            by_incoming
        ));
        assert!(Arc::ptr_eq(
            app.xtb_resolve_reaction(&app.tab.doc, outgoing, None)
                .result
                .unwrap(),
            by_incoming
        ));
        assert!(app.xtb_arrow_places_path_profile(outgoing));
        assert!(app.xtb_show_reaction_path(outgoing));

        // Placing an energy profile via the outgoing alias links to incoming and never duplicates.
        app.xtb_place_energy_profile(Some(outgoing));
        let placed = app.tab.doc.graphics.len();
        assert_eq!(
            app.tab
                .doc
                .graphics
                .last()
                .unwrap()
                .energy_profile
                .as_deref()
                .unwrap()
                .source,
            Some(incoming)
        );
        app.tab.selected = vec![outgoing];
        app.xtb_place_energy_profile(None);
        assert_eq!(app.tab.doc.graphics.len(), placed);

        // Legacy saved TS without run metadata still resolves to canonical incoming.
        {
            let mut legacy_doc = app.tab.doc.clone();
            let stored = legacy_doc.science.results.last_mut().unwrap();
            let attachment = stored.attachment;
            let mut stripped = (*stored.result).clone();
            stripped.run = None;
            stored.result = Arc::new(stripped);
            let link = legacy_doc.science.attachment(attachment).unwrap();
            assert_eq!(
                unique_matching_plan(&legacy_doc, &link.atoms).map(|(arrow, _)| arrow),
                Some(incoming)
            );
            let legacy_app = reaction_app(legacy_doc, outgoing);
            assert!(matches!(
                legacy_app.xtb_ts_card_result(outgoing),
                card::ArrowResult::Found(_)
            ));
        }

        // Failed TS search and recovery resolve via the outgoing alias.
        calculate(&mut app, outgoing);
        finish_prepared_model(&mut app);
        let serial = app.tab.xtb.run.as_ref().unwrap().serial;
        send(
            &mut app,
            XtbAction::TsEvent(
                serial,
                Event::Done(Err(state::Failure::Other("simulated failure".into()))),
            ),
        );
        assert_eq!(
            app.xtb_ts_failure(outgoing)
                .and_then(|failed| failed.ts())
                .map(|ts| ts.arrow),
            Some(incoming)
        );
        assert!(app.xtb_reaction_recovery(outgoing).is_some());

        // Breaking the TS bracket stops aliasing the outgoing arrow.
        app.tab.doc.graphics[0].sides = reshiki::graphics::BracketSides::Left;
        app.tab.revision += 1;
        app.tab.selected = vec![outgoing];
        assert_eq!(app.xtb_selected_reaction(), Some(outgoing));
        assert!(matches!(
            app.xtb_ts_card_result(outgoing),
            card::ArrowResult::Missing
        ));
    }

    // Ordinary arrows keep their own arrow ID without TS bracket resolution.
    let (doc, arrow) = card::tests::claisen();
    assert!(!review::has_transition_state_bracket(&doc));
    let app = reaction_app(doc, arrow);
    assert_eq!(app.xtb_selected_reaction(), Some(arrow));
}

#[test]
fn outgoing_saved_gfn2_search_on_duplicate_outer_ts_arrows_resolves_and_refines() {
    use reshiki::xtb_data::ts::refinement_source;
    use reshiki::{reaction_profile::saved_arrow_search, reactions::review as rr};

    let mut doc = Document::from_native_file(include_bytes!(
        "../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
    ))
    .unwrap();
    let [incoming, outgoing] = [doc.arrows[0].id, doc.arrows[1].id];
    let mut duplicate = doc.reactions[0].clone();
    duplicate.arrow = outgoing;
    doc.reactions.push(duplicate);
    let (mut doc, _) = rr::accept(rr::review(&doc, incoming, Default::default())).unwrap();
    let other = append_reaction(&mut doc, "other");

    let mut app = reaction_app(doc, outgoing);
    app.tab.xtb.ts_card.reaction_energy = false;
    calculate(&mut app, outgoing);
    finish_prepared_model(&mut app);
    complete(&mut app);

    let saved = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
    let run = saved.run.as_mut().unwrap();
    run.transition_state.as_mut().unwrap().arrow = Some(outgoing);
    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let mut app = reaction_app(reopened, outgoing);
    let source = app.tab.doc.science.results[0].result.clone();
    let id = source.transition_state_id().unwrap();
    let meta = saved_search(&source).unwrap();
    assert_eq!(meta.arrow, Some(outgoing));
    assert_eq!(meta.method, XtbMethod::Gfn2Xtb);
    let same = |r: &Arc<CalcResult>| Arc::ptr_eq(r, &source);
    let doc = &app.tab.doc;
    for arrow in [incoming, outgoing] {
        assert!(same(app.xtb_ts_card_result(arrow).found().unwrap()));
        assert!(same(app.xtb_ts_card_display_result(arrow).found().unwrap()));
        assert!(same(&app.xtb_ts_source(arrow, id).unwrap().result));
        assert!(same(&refinement_source(doc, arrow, id).unwrap().result));
        assert!(matches!(saved_arrow_search(doc, arrow), Some((r, false)) if same(r)));
    }
    assert!(matches!(
        app.xtb_ts_card_result(other),
        card::ArrowResult::Missing
    ));
    assert!(app.xtb_ts_source(other, id).is_none());
    assert!(saved_arrow_search(doc, other).is_none());

    let refine = XtbAction::Ts(Action::RefineGxtb(outgoing, source.clone()));
    send(&mut app, refine);
    let run = app.tab.xtb.run.as_ref().expect("g-xTB refinement starts");
    assert_eq!(run.ts.as_ref().unwrap().request.arrow, incoming);
    let serial = run.serial;
    let mut report = Arc::unwrap_or_clone(example_report(run.launch.as_ref().unwrap()));
    let reshiki::qcdata::Settings::Xtb(s) = &mut report.result.settings else {
        unreachable!()
    };
    s.method = XtbMethod::GXtb;
    report.result.provenance.method = Some(XtbMethod::GXtb.label().into());
    report.result.trajectory = None;
    report.extras.image_positions.clear();
    (report.extras.saddle_converged, report.extras.connects) = (false, false);
    report.result.status = Status::NotConverged {
        reason: "saddle refinement did not converge".into(),
    };
    let done = XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report))));
    send(&mut app, done);

    let failed = saved_search(&app.tab.doc.science.results.last().unwrap().result).unwrap();
    assert_eq!(failed.arrow, Some(incoming));
    assert_eq!(failed.refined_from, Some(id));
    for arrow in [incoming, outgoing] {
        assert!(same(app.xtb_ts_card_display_result(arrow).found().unwrap()));
        assert!(matches!(saved_arrow_search(&app.tab.doc, arrow), Some((r, false)) if same(r)));
    }
    assert!(saved_arrow_search(&app.tab.doc, other).is_none());
}
