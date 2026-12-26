//! A run from Run to its finish, with the worker's events written by hand.
use super::run::{self, Event, Report};
use super::*;
use reshiki::science::isotope_masses;

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn native_calculation_availability_follows_the_bundled_engine() {
    let included = reshiki_xtb_worker::INCLUDED || reshiki_xtb_worker::MLIP_INCLUDED;
    assert_eq!(available(), included);
    assert_eq!(unavailable().is_none(), included);
}
use reshiki::document::Point;
use reshiki::geometry::Point3;
use reshiki::models3d::Display;
use std::sync::Arc;

pub(super) const START: [[f64; 3]; 3] = [[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]];
pub(super) const MOVED: [[f64; 3]; 3] = [[0., 0., 0.01], [0.9572, 0., 0.], [-0.2400, 0.9266, 0.]];

pub(super) fn send(app: &mut App, action: Action) {
    let _ = app.update(Message::Xtb(action));
}

pub(super) fn event(app: &mut App, event: Event) {
    app.xtb_answer(event);
}

/// A selected oxygen; Run asks for its 3D model, answered here as water.
/// ReShiki Lite makes no models, so there the drawing already has this one.
pub(super) fn water(task: CalcTask) -> (App, u64) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let o = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![o];
    app.xtb.settings.task = task;
    if crate::branding::LITE {
        save_water_model(&mut app.tab.doc, o);
        send(&mut app, Action::Run);
        assert!(app.tab.model_job.is_none(), "Run uses the saved model");
    } else {
        send(&mut app, Action::Run);
        assert!(app.tab.model_job.is_some(), "Run makes the 3D model first");
        assert!(app.xtb_running());
        let positions = START.map(|[x, y, z]| Point3 { x, y, z }).to_vec();
        let _ = app.finish_model(positions, vec![0, 0]);
    }
    assert_eq!(app.tab.doc.models[0].display, Display::Both);
    assert!(
        app.tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.launch.is_some()),
        "the worker starts once the model exists: {}",
        app.status
    );
    (app, o)
}

/// `START` as the oxygen's saved 3D model, beside its drawing.
fn save_water_model(doc: &mut reshiki::document::Document, oxygen: u64) {
    use reshiki::models3d::{self, ForceField, Hydrogen, Model3d, Placed};
    let [xyz, hydrogens @ ..] = START.map(|position| position.map(|value| value as f32));
    let hydrogens = hydrogens.map(|xyz| Hydrogen {
        parent: oxygen,
        xyz,
    });
    let placed = vec![Placed { id: oxygen, xyz }];
    let model = Model3d::new(doc, placed, hydrogens.to_vec(), ForceField::Mmff94s);
    doc.models.push(model);
    assert!(models3d::set_display(doc, 0, Display::Both));
}

pub(super) fn metal_cluster_drawing() -> App {
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.xtb.settings.task = CalcTask::Optimize;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let _ = app.update(Message::Models3d(super::super::models3d::Action::Show(
        Display::TwoD,
    )));
    assert!(!app.error, "{}", app.status);
    app.tab.doc.models.clear();
    assert_eq!(app.tab.doc.atoms.len(), 28);
    app
}

/// An opened XYZ of an SN2 saddle, Cl···CH₃···Br with the chloride not
/// bonded: its model holds two molecules, and Frequencies runs on all six
/// atoms from the model exactly as opened.
#[test]
fn frequencies_on_an_opened_complex_run_on_its_whole_model() {
    let xyz = include_str!("../../../tests/fixtures/xtb/sn2_saddle_gxtb.xyz");
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    let chlorine = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|a| a.element == "Cl")
        .unwrap()
        .id;
    assert_eq!(
        reshiki::molecule_names::component(&app.tab.doc, chlorine),
        [chlorine],
        "the chloride is a molecule of its own"
    );
    // The user marks the chloride; the run on the methyl bromide's model
    // takes the whole model's charge without typing it.
    app.tab.doc.atom_mut(chlorine).unwrap().charge = -1;
    let opened = app.tab.doc.models[0].frame_positions();
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    app.xtb.settings.task = CalcTask::Frequencies;
    send(&mut app, Action::Run);
    assert!(!app.error, "{}", app.status);
    let run = app.tab.xtb.run.as_ref().expect("a calculation in flight");
    let launch = run.launch.as_ref().expect("the opened model launched");
    assert_eq!(launch.frame.numbers, [6, 35, 1, 1, 1, 17]);
    assert_eq!((launch.frame.charge, launch.frame.multiplicity), (-1, 1));
    assert!(launch.atoms.contains(&Some(chlorine)));
    assert_eq!(app.tab.doc.models[0].frame_positions(), opened);
}

/// An opened water dimer: Conformers on one of its atoms says the model
/// holds two molecules instead of asking for one again and again.
#[test]
fn conformers_on_an_opened_complex_say_it_needs_one_molecule() {
    let xyz = "6\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n\
               O 2.9 0 0\nH 3.86 0 0\nH 2.66 0.93 0\n";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    app.xtb.settings.task = CalcTask::Conformers;
    send(&mut app, Action::Run);
    assert!(app.tab.xtb.run.is_none() && app.tab.model_job.is_none());
    let Some(Outcome::Failed(failed)) = &app.tab.xtb.outcome else {
        panic!("no failure: {}", app.status);
    };
    assert!(
        matches!(&failed.failure, state::Failure::Other(text) if text == "Conformers needs a model of one molecule"),
        "{:?}",
        failed.failure
    );
}

#[test]
fn metadynamics_keeps_the_entire_imported_organometallic_model() {
    // Include a separate solvent molecule in the same XYZ model.
    let complex = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let xyz = format!(
        "59\n\n{}\nO 7 0 0\nH 7.96 0 0\nH 6.76 0.93 0\n",
        complex.lines().skip(2).collect::<Vec<_>>().join("\n")
    );
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", &xyz).unwrap().0;
    let metal = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|a| a.element == "Ru")
        .unwrap()
        .id;
    let opened = app.tab.doc.models[0].frame_positions();
    assert!(
        reshiki::molecule_names::component(&app.tab.doc, metal).len() < app.tab.doc.atoms.len()
    );
    app.tab.selected = vec![metal];
    app.xtb.settings.task = CalcTask::Conformers;
    send(
        &mut app,
        Action::Conformers(conformers::Action::Sampler(
            conformers::Sampler::Metadynamics,
        )),
    );
    send(&mut app, Action::Run);

    assert!(!app.error, "{}", app.status);
    assert!(app.tab.model_job.is_none());
    let run = app.tab.xtb.run.as_ref().expect("metadynamics search");
    assert!(run.generated.is_none());
    let launch = run.launch.as_ref().expect("imported geometry");
    assert_eq!(launch.frame.numbers.len(), 59);
    assert_eq!(launch.frame.numbers.iter().filter(|&&z| z == 44).count(), 2);
    assert!(launch.frame.numbers.contains(&8));
    assert_eq!(
        launch.frame.positions_angstrom,
        opened
            .into_iter()
            .map(|xyz| xyz.map(f64::from))
            .collect::<Vec<_>>()
    );
}

/// A model of one molecule that gained an atom in 2D is regenerated, not
/// refused as a complex.
#[test]
fn conformers_on_a_stale_model_of_one_molecule_regenerates_it() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let carbons: Vec<_> = (0..4)
        .map(|i| doc.add_atom("C", Point::new(i as f32 * 28., 0.)))
        .collect();
    for pair in carbons.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    let placed = carbons
        .iter()
        .enumerate()
        .map(|(i, &id)| Placed {
            id,
            xyz: [i as f32 * 1.5, 0., 0.],
        })
        .collect();
    let model = Model3d::new(doc, placed, vec![], ForceField::default());
    doc.models.push(model);
    reshiki::models3d::require_version(doc);
    let added = doc.add_atom("C", Point::new(112., 0.));
    doc.add_bond(carbons[3], added, 1, "plain");
    app.tab.selected = vec![carbons[0]];
    app.xtb.settings.task = CalcTask::Conformers;
    send(&mut app, Action::Run);
    assert!(
        !matches!(&app.tab.xtb.outcome, Some(Outcome::Failed(_))),
        "{}",
        app.status
    );
    assert!(app.tab.model_job.is_some(), "{}", app.status);
}

#[test]
fn metal_cluster_calculation_targets_the_whole_drawing_and_stages_its_3d_start() {
    let mut app = metal_cluster_drawing();
    let target = app.xtb_target().unwrap();
    let other = app.tab.doc.add_atom("O", Point::new(600., 0.));
    let before = app.tab.doc.clone();
    assert_eq!(app.xtb_target(), Some(target.clone()));
    app.tab.selected = vec![other, target[0]];
    assert_eq!(app.xtb_target(), None, "separate molecules stay separate");
    app.tab.selected = vec![target[0]];

    send(&mut app, Action::Run);
    assert!(!app.error, "{}", app.status);
    assert!(app.tab.model_job.is_none(), "the metal start bypasses MMFF");
    assert_eq!(app.tab.doc, before, "the seed is staged until completion");
    let run = app.tab.xtb.run.as_ref().expect("cluster calculation");
    assert_eq!(run.atoms, target);
    assert!(run.generated.is_some());
    let launch = run.launch.as_ref().expect("xTB input from the 2D drawing");
    assert_eq!(launch.frame.numbers.len(), 56);
    for (number, expected) in [(44, 2), (6, 20), (1, 34)] {
        assert_eq!(
            launch
                .frame
                .numbers
                .iter()
                .filter(|&&z| z == number)
                .count(),
            expected
        );
    }
    assert_eq!((launch.frame.charge, launch.frame.multiplicity), (0, 1));
    assert_eq!(launch.atoms.iter().flatten().count(), 26);
    assert!(!launch.atoms.contains(&Some(other)));
    let start = launch.frame.positions_angstrom.clone();
    let moved: Vec<_> = start.iter().map(|[x, y, z]| [x + 0.1, *y, *z]).collect();
    event(&mut app, optimized(&start, &moved));
    assert!(!app.error, "{}", app.status);
    assert!(
        matches!(app.tab.xtb.outcome, Some(Outcome::Done { .. })),
        "{}",
        app.status
    );
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.models[0].display, Display::Both);
    assert_ne!(app.tab.doc.models[0].offset, Point::default());
    assert!(!app.tab.doc.models[0].is_stale(&app.tab.doc));
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert!(
        app.xtb_geometry_sources(&target)
            .iter()
            .any(|source| source.label == "Start geometry before xTB")
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "result and model are one Undo step");
}

#[test]
fn canceled_metal_cluster_start_keeps_the_original_drawing() {
    let mut app = metal_cluster_drawing();
    let before = app.tab.doc.clone();
    send(&mut app, Action::Run);
    assert!(
        app.tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.launch.is_some())
    );
    send(&mut app, Action::Cancel);
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);
}

#[test]
fn metal_cluster_start_refuses_a_changed_source_without_rebuilding_it() {
    let mut app = metal_cluster_drawing();
    send(&mut app, Action::Run);
    assert!(
        app.tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.generated.is_some())
    );
    let metal = app.tab.doc.atoms[0].id;
    app.tab.doc.atom_mut(metal).unwrap().charge = 1;
    let edited = app.tab.doc.clone();
    let _ = app.xtb_launch();
    assert!(matches!(app.tab.xtb.outcome, Some(Outcome::Failed(_))));
    assert!(app.tab.model_job.is_none());
    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, edited);
}

/// Duplicate the test molecule with its own attachment to the shared result.
pub(super) fn duplicate_molecule(app: &mut App) -> Vec<u64> {
    let before = app.tab.doc.clone();
    let copied = reshiki::editing::append(&mut app.tab.doc, &before, Point::new(200., 0.));
    app.changed(before);
    let [first, second] = app.tab.doc.science.results.as_slice() else {
        panic!("one result per molecule");
    };
    assert!(Arc::ptr_eq(&first.result, &second.result));
    assert_ne!(first.attachment, second.attachment);
    copied
}

pub(super) fn model(doc: &Document) -> Vec<[f32; 3]> {
    let model = &doc.models[0];
    model
        .atoms
        .iter()
        .map(|a| a.xyz)
        .chain(model.hydrogens.iter().map(|h| h.xyz))
        .collect()
}

pub(super) fn f32s(positions: &[[f64; 3]]) -> Vec<[f32; 3]> {
    positions.iter().map(|p| p.map(|x| x as f32)).collect()
}

pub(super) fn optimized(start: &[[f64; 3]], end: &[[f64; 3]]) -> Event {
    Event::Done(Ok(Arc::new(optimization(start, end))))
}

impl App {
    pub(in crate::app) fn xtb_test_finish_optimization(
        &mut self,
        start: &[[f64; 3]],
        end: &[[f64; 3]],
    ) {
        self.xtb_test_finish(optimization(start, end));
    }

    /// Finish the running single point at `positions`, at its own level.
    #[cfg(feature = "xtb")]
    pub(in crate::app) fn xtb_test_finish_energy(&mut self, positions: &[[f64; 3]]) {
        let mut report = optimization(positions, positions);
        report.steps = 0;
        report.optimizers.clear();
        report.energies = vec![report.energy];
        report.path.clear();
        report.computed.gradient = None;
        self.xtb_test_finish(report);
    }

    /// Finish the running calculation with `report`, in its charge, spin
    /// and solvent.
    fn xtb_test_finish(&mut self, mut report: Report) {
        let config = &self.tab.xtb.run.as_ref().unwrap().config;
        report.computed.settings.charge = config.charge;
        report.computed.settings.uhf = config.unpaired;
        report.computed.settings.solvent = config.solvent.map(|name| reshiki::qcdata::Solvent {
            model: reshiki::qcdata::SolventModel::Alpb,
            name: name.into(),
            state: Default::default(),
            correction: None,
        });
        event(self, Event::Done(Ok(Arc::new(report))));
    }
}

pub(in crate::app) fn optimization(start: &[[f64; 3]], end: &[[f64; 3]]) -> Report {
    // An optimization's last compute carries the gradient.
    let mut computed = run::example_computed(-5.070176, 14.01);
    computed.gradient = Some(vec![[0.; 3]; end.len()]);
    Report {
        engine: run::example_engine(),
        computed,
        energy: -5.070176,
        converged: true,
        positions: end.to_vec(),
        steps: 1,
        optimizers: vec![reshiki_optimize::Method::Internal],
        energies: vec![-5.06, -5.070176],
        path: [start.as_flattened(), end.as_flattened()].concat(),
        evaluations: vec![],
    }
}

pub(super) fn optfreq(start: &[[f64; 3]], end: &[[f64; 3]]) -> Report {
    let mut report = optimization(start, end);
    report.computed.vibrations = Some(
        serde_json::from_value(serde_json::json!({
            "conventions": "axtb",
            "frequencies_cm1": [1590.13, 3468.58, 3480.11],
            "ir_intensities_km_mol": [127.68, 14.05, 5.08],
            "reduced_masses_amu": [1.08, 1.04, 1.07],
            "force_constants_mdyn_per_angstrom": [1.6, 7.4, 7.6],
            "masses_amu": [15.999, 1.008, 1.008],
            "linear": false,
            "point_group": "c2v"
        }))
        .unwrap(),
    );
    report.computed.thermo = Some(qcdata::Thermo {
        temperature_k: 298.15,
        pressure_pa: 101325.,
        zero_point_energy_hartree: 0.019453,
        enthalpy_correction_hartree: 0.023230,
        entropy_hartree_per_k: 0.00007198,
        gibbs_correction_hartree: 0.001769,
        heat_capacity_hartree_per_k: Some(0.0000095),
        frequency_scale: 1.,
        rotor_cutoff_cm1: 50.,
        imaginary_cutoff_cm1: 20.,
        symmetry_number: 2,
        point_group: None,
    });
    report.computed.normal_modes = (0..3)
        .flat_map(|i| (0..9).map(move |j| if j == i { 1. } else { 0. }))
        .collect();
    report
}

#[test]
fn large_optimization_preserves_step_energies_and_final_frame() {
    let (app, _) = water(CalcTask::Optimize);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let mut launch = run.launch.clone().unwrap();
    let n = qcdata::MAX_FRAME_ATOMS;
    let frame = Arc::make_mut(&mut launch.frame);
    frame.numbers = vec![2; n];
    frame.isotopes.clear();
    frame.masses_amu.clear();
    launch.atoms = vec![None; n];
    frame.positions_angstrom = vec![[0.; 3]; n];
    frame.drawing_atoms.clear();
    let mut report = optimization(&frame.positions_angstrom, &frame.positions_angstrom);
    report.steps = qcdata::MAX_TRAJECTORY_ATOMS / n;
    report.path = Vec::new();
    report.energies = vec![report.energy; report.steps + 1];
    let converted = calculation_result::from_report(
        &run.config,
        &launch,
        &report,
        calculation_result::ReportMetadata::default,
    )
    .unwrap();
    converted.result.validate(&converted.frames[0]).unwrap();
    let trajectory = converted.result.trajectory.unwrap();
    assert!(trajectory.positions_angstrom.is_empty());
    assert_eq!(trajectory.energies_hartree, report.energies);
    assert_eq!(converted.frames[0].positions_angstrom, report.positions);
}

#[test]
fn an_optimization_moves_a_preview_then_applies_as_one_undo_step() {
    let (mut app, _) = water(CalcTask::Optimize);
    let before = model(&app.tab.doc);
    assert_eq!(before, f32s(&START));
    event(
        &mut app,
        Event::Steps {
            first: 0,
            energies: vec![-5.06, -5.07],
            positions: MOVED.to_vec(),
        },
    );
    // The canvas shows the step; the document does not change.
    assert_eq!(model(app.display_document()), f32s(&MOVED));
    assert_eq!(model(&app.tab.doc), before);
    assert!(
        app.status
            .starts_with("xTB · H2O · Optimizing · step 1 · ΔE"),
        "{}",
        app.status
    );

    event(&mut app, optimized(&START, &MOVED));
    assert!(!app.xtb_running());
    assert_eq!(model(&app.tab.doc), f32s(&MOVED));
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert_eq!(
        app.tab.doc.science.results[0]
            .result
            .provenance
            .method
            .as_deref(),
        Some("GFN2-xTB · optimizer TRIC")
    );
    assert!(
        app.status
            .starts_with("Applied xTB geometry · E −5.070176 Eh"),
        "{}",
        app.status
    );
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Done { line, notes, .. }) if line == "E −5.070176 Eh · gap 14.01 eV · converged in 1 step" && notes.is_empty()
    ));

    let _ = app.update(Message::Undo);
    assert_eq!(model(&app.tab.doc), before);
    assert!(app.tab.doc.science.results.is_empty());
}

#[test]
fn consecutive_optimization_steps_reuse_the_preview_and_keep_committed_document() {
    let (mut app, _) = water(CalcTask::Optimize);
    let original = app.tab.doc.clone();
    event(
        &mut app,
        Event::Steps {
            first: 0,
            energies: vec![-5.06],
            positions: MOVED.to_vec(),
        },
    );
    let pointer = app
        .tab
        .xtb
        .run
        .as_ref()
        .unwrap()
        .preview
        .as_deref()
        .unwrap() as *const Document;
    event(
        &mut app,
        Event::Steps {
            first: 1,
            energies: vec![-5.07],
            positions: START.to_vec(),
        },
    );
    assert_eq!(
        app.tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .preview
            .as_deref()
            .unwrap() as *const Document,
        pointer,
    );
    assert_eq!(model(app.display_document()), f32s(&START));
    assert_eq!(app.tab.doc, original);
    let _ = app.update(Message::Escape);
    assert!(app.xtb_preview().is_none());
    assert_eq!(app.tab.doc, original);
}

#[test]
fn optfreq_stores_the_vibrations_and_applies_geometry_as_one_undo_step() {
    let (mut app, _) = water(CalcTask::OptFreq);
    event(
        &mut app,
        Event::Steps {
            first: 0,
            energies: vec![-5.06, -5.07],
            positions: MOVED.to_vec(),
        },
    );
    assert!(app.status.starts_with("xTB · H2O · Optimizing · step 1"));
    event(&mut app, Event::Hessian);
    assert!(app.status.starts_with("xTB · H2O · Computing frequencies"));

    event(&mut app, Event::Done(Ok(Arc::new(optfreq(&START, &MOVED)))));
    assert_eq!(model(&app.tab.doc), f32s(&MOVED));
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Done { line, .. }) if line.ends_with("converged in 1 step · lowest 1590 cm⁻¹")
    ));
    let shown = app.xtb_shown().expect("the new result");
    let result = &shown.stored.result;
    assert_eq!(result.task, qcdata::Task::Optimize);
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        panic!("expected xTB settings");
    };
    assert_eq!(settings.convergence, Some(qcdata::Convergence::Tight));
    assert_eq!(result.frame, shown.frame.hash());
    assert_eq!(shown.frame.positions_angstrom, MOVED);
    assert_eq!(result.vibrations.as_ref().unwrap().modes.len(), 27);
    assert!(result.thermo.is_some());
    assert_eq!(
        results::View::available(result),
        [View::Summary, View::Vibrations, View::Steps, View::Log]
    );
    let rows = shown.rows(None);
    let row = |name: &str| {
        rows.iter()
            .find(|(label, _)| label == name)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(row("Frequencies"), Some("lowest 1590 cm⁻¹"));
    assert_eq!(row("ZPVE"), Some("0.019453 Eh (12.21 kcal/mol)"));
    assert_eq!(row("G (298.15 K)"), Some("−5.068407 Eh"));
    assert_eq!(row("Point group"), Some("C₂v"));

    let _ = app.update(Message::Undo);
    assert_eq!(model(&app.tab.doc), f32s(&START));
    assert!(app.tab.doc.science.results.is_empty());
}

#[test]
fn frequencies_store_a_hessian_on_the_starting_geometry() {
    let (mut app, _) = water(CalcTask::Frequencies);
    let report = Report {
        steps: 0,
        optimizers: vec![],
        energies: vec![-5.070176],
        path: vec![],
        ..optfreq(&START, &START)
    };
    event(&mut app, Event::Done(Ok(Arc::new(report))));
    assert_eq!(model(&app.tab.doc), f32s(&START));
    let shown = app.xtb_shown().expect("the new result");
    assert_eq!(shown.stored.result.task, qcdata::Task::Hessian);
    let qcdata::Settings::Xtb(settings) = &shown.stored.result.settings else {
        panic!("expected xTB settings");
    };
    assert_eq!(settings.convergence, None);
    assert_eq!(shown.stored.result.frame, shown.input.hash());
    assert_eq!(
        shown.frame.positions_angstrom,
        shown.input.positions_angstrom
    );
    assert!(shown.stored.result.vibrations.is_some());
    assert!(shown.stored.result.trajectory.is_none());
}

#[test]
fn frequencies_reject_a_target_above_the_hessian_limit() {
    let (mut app, _) = App::new();
    let settings = Settings {
        task: CalcTask::Frequencies,
        ..Settings::default()
    };
    let _ = app.xtb_begin(Request {
        atoms: (1..=qcdata::MAX_HESSIAN_ATOMS as u64 + 1).collect(),
        config: settings.config((0, 0), false, vec![]).unwrap(),
        spin_typed: false,
        keep_full: false,
        start: None,
        search: None,
        ts: None,
        reaction: None,
    });
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Failed(failed)) if matches!(failed.failure, state::Failure::TooMany { count, limit } if limit == qcdata::MAX_HESSIAN_ATOMS && count == limit + 1)
    ));
    assert!(!app.xtb_running());
}

#[test]
fn an_energy_keeps_the_result_and_the_model() {
    let (mut app, _) = water(CalcTask::Energy);
    event(
        &mut app,
        Event::Done(Ok(Arc::new(Report {
            engine: run::example_engine(),
            computed: run::example_computed(-5.070176, 0.05),
            energy: -5.070176,
            converged: true,
            positions: START.to_vec(),
            steps: 0,
            optimizers: vec![],
            energies: vec![-5.070176],
            path: vec![],
            evaluations: vec![],
        }))),
    );
    assert_eq!(model(&app.tab.doc), f32s(&START));
    let stored = &app.tab.doc.science.results[0].result;
    assert_eq!(stored.task, qcdata::Task::Energy);
    assert_eq!(stored.energy_hartree, Some(-5.070176));
    assert_eq!(app.status, "xTB · E −5.070176 Eh · gap 0.05 eV");
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Done { notes, .. }) if notes == &[state::NEAR_DEGENERATE.to_owned()]
    ));
}

#[test]
fn an_energy_stores_the_worker_charges_bond_orders_and_orbital_levels() {
    let (mut app, _) = water(CalcTask::Energy);
    let mut computed = run::example_computed(-5.070176, 14.01);
    computed.conventions = qcdata::XtbConventions::Xtb68;
    computed.engine_conventions = "xtb".into();
    computed.settings.scf.accuracy = Some(0.5);
    computed.settings.scf.electronic_temperature_k = Some(500.);
    computed.settings.scf.max_iterations = Some(400);
    computed.charges = Some(qcdata::AtomicCharges {
        scheme: qcdata::ChargeScheme::Mulliken,
        values: vec![-0.56, 0.28, 0.28],
    });
    computed.dipole_e_bohr = Some([0., 0., 0.85]);
    computed.bond_orders = Some(vec![
        qcdata::BondOrder {
            a: 0,
            b: 1,
            order: 0.92,
        },
        qcdata::BondOrder {
            a: 0,
            b: 2,
            order: 0.92,
        },
    ]);
    computed.orbitals = Some(
        serde_json::from_value(serde_json::json!({
            "core_electrons": [2, 0, 0],
            "alpha": {
                "energies_hartree": [-0.7, -0.5, -0.4, -0.3, 0.2, 0.4],
                "occupations": [2., 2., 2., 2., 0., 0.]
            },
            "beta": "restricted"
        }))
        .expect("orbital levels"),
    );
    let report = Arc::new(Report {
        engine: run::example_engine(),
        energy: computed.energy,
        computed,
        converged: true,
        positions: START.to_vec(),
        steps: 0,
        optimizers: vec![],
        energies: vec![-5.070176],
        path: vec![],
        evaluations: vec![],
    });
    event(&mut app, Event::Done(Ok(report.clone())));

    let stored = &app.tab.doc.science.results[0].result;
    assert_eq!(stored.charges, report.computed.charges.as_slice());
    assert_eq!(stored.dipole_e_bohr, report.computed.dipole_e_bohr);
    assert_eq!(
        Some(&stored.bond_orders),
        report.computed.bond_orders.as_ref()
    );
    assert_eq!(stored.orbitals, report.computed.orbitals);
    let qcdata::Settings::Xtb(settings) = &stored.settings else {
        panic!("expected xTB settings");
    };
    assert_eq!(settings.conventions, qcdata::XtbConventions::Xtb68);
    assert_eq!(settings.accuracy, Some(0.5));
    assert_eq!(settings.electronic_temperature_k, Some(500.));
    assert_eq!(settings.max_iterations, Some(400));
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Done { notes, .. }) if !notes.iter().any(|note| note.contains("in its core"))
    ));
    let frame = app.tab.doc.science.frame(&stored.frame).unwrap();
    assert!(!results::method_line(stored, frame).contains("valence"));
}

/// Neutral CeF₃ as drawn has 85 electrons, a doublet. GFN2 keeps Ce's 4f
/// electron in its core, so its closed valence shell (uhf 0) is stored on the
/// doublet frame, and the run warns about the valence count.
#[cfg(feature = "xtb")]
#[test]
fn an_odd_core_energy_stores_the_doublet_and_warns() {
    use crate::app::models3d::{self, refine_tests};
    if !available() {
        return;
    }
    let (mut app, _) = refine_tests::cerium();
    app.xtb.settings.task = CalcTask::Energy;
    send(&mut app, Action::Run);
    let key = refine_tests::finish_cerium_generation(&mut app, true);
    let _ = app.update(Message::Models3d(models3d::Action::Refined(
        key,
        Event::Done(Ok(Arc::new(refine_tests::report()))),
    )));
    let run = app.tab.xtb.run.as_ref().expect("a calculation in flight");
    let launch = run.launch.clone().expect("the refined model launched");
    assert_eq!(run.config.method, qcdata::XtbMethod::Gfn2Xtb);
    assert_eq!(
        (launch.frame.numbers.as_slice(), launch.frame.multiplicity),
        ([58, 9, 9, 9].as_slice(), 2)
    );
    assert_eq!(
        app.xtb_job().unwrap().uhf,
        1,
        "the card's all-electron spin goes to the worker"
    );

    finish_cerium(&mut app);
    let stored = &app
        .tab
        .doc
        .science
        .results
        .first()
        .unwrap_or_else(|| panic!("stored: {}", app.status))
        .result;
    let frame = app.tab.doc.science.frame(&stored.frame).unwrap();
    assert_eq!(frame.multiplicity, 2);
    assert!(
        results::method_line(stored, frame)
            .contains("multiplicity 2 · 0 unpaired valence electrons (xTB)"),
        "{}",
        results::method_line(stored, frame)
    );
    // The valence warning replaces the all-electron spin note.
    assert_eq!(spin_notes(&app), [CERIUM_WARNING]);
}

#[cfg(feature = "xtb")]
const CERIUM_WARNING: &str =
    "GFN2-xTB keeps Ce's 4f electron in its core: calculated as 0 unpaired valence electrons.";

/// Answers the launched CeF₃ run with GFN2-xTB's restricted orbitals over
/// Ce's odd 55-electron core.
#[cfg(feature = "xtb")]
fn finish_cerium(app: &mut App) {
    let launch = app
        .tab
        .xtb
        .run
        .as_ref()
        .and_then(|run| run.launch.clone())
        .expect("the model launched");
    let mut computed = run::example_computed(-30.2, 4.1);
    let occupied = [2.; 12];
    computed.orbitals = Some(
        serde_json::from_value(serde_json::json!({
            "core_electrons": [55, 2, 2, 2],
            "alpha": {
                "energies_hartree": (0..14).map(|i| -0.8 + 0.06 * f64::from(i)).collect::<Vec<_>>(),
                "occupations": occupied.iter().chain(&[0., 0.]).collect::<Vec<_>>()
            },
            "beta": "restricted"
        }))
        .expect("orbital levels"),
    );
    event(
        app,
        Event::Done(Ok(Arc::new(Report {
            engine: run::example_engine(),
            energy: computed.energy,
            computed,
            converged: true,
            positions: launch.frame.positions_angstrom.clone(),
            steps: 0,
            optimizers: vec![],
            energies: vec![-30.2],
            path: vec![],
            evaluations: vec![],
        }))),
    );
}

/// The finished run's notes about unpaired electrons.
#[cfg(feature = "xtb")]
fn spin_notes(app: &App) -> Vec<&str> {
    let Some(Outcome::Done { notes, .. }) = &app.tab.xtb.outcome else {
        panic!("a finished run: {}", app.status);
    };
    notes
        .iter()
        .map(String::as_str)
        .filter(|note| note.contains("unpaired"))
        .collect()
}

/// An opened XYZ with its first atom selected and Energy chosen.
#[cfg(feature = "xtb")]
fn opened(xyz: &str) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    app.xtb.settings.task = CalcTask::Energy;
    app
}

/// The card's spin for the opened model: (charge, unpaired), the note, and
/// whether its electron check lets Run start.
#[cfg(feature = "xtb")]
fn card_spin(app: &App) -> ((i32, u32), Option<String>, bool) {
    let (drawn, typed, note) = app.xtb_card_charge(app.tab.selected.first().copied());
    let config = app.xtb.settings.config(drawn, typed, vec![]).unwrap();
    let numbers = super::view::model_numbers(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    let protons = numbers.iter().map(|&z| u32::from(z)).sum();
    let ready = state::electrons(protons, config.charge, config.unpaired).is_ok();
    ((config.charge, config.unpaired), note, ready)
}

/// An opened odd-electron model runs in one click: a blank Unpaired follows
/// the model's electron count and says so; a typed value is kept.
#[test]
#[cfg(feature = "xtb")]
fn an_opened_odd_electron_model_runs_as_a_doublet_with_a_note() {
    const NO2: &str = "3\nNO2\nN 0 0 0\nO 1.19 0 0\nO -0.47 1.09 0\n";
    let note = reshiki::calculation_model::refine::spin_note(1);
    let mut app = opened(NO2);
    assert_eq!(card_spin(&app), ((0, 1), Some(note.clone()), true));
    send(&mut app, Action::Run);
    assert!(!app.error, "{}", app.status);
    let run = app.tab.xtb.run.as_ref().expect("a calculation in flight");
    let launch = run.launch.as_ref().expect("the opened model launched");
    assert_eq!((launch.frame.charge, launch.frame.multiplicity), (0, 2));
    assert!(run.model_notes.contains(&note), "{:?}", run.model_notes);

    let mut typed = opened(NO2);
    send(&mut typed, Action::Unpaired("0".into()));
    assert_eq!(card_spin(&typed), ((0, 0), None, false));
    // A typed charge with Unpaired blank: the cation is a singlet.
    let mut cation = opened(NO2);
    send(&mut cation, Action::Charge("1".into()));
    assert_eq!(card_spin(&cation), ((1, 0), None, true));
}

#[test]
#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
fn omat_doublet_needs_explicit_selection_and_catalog_digest() {
    let entry = reshiki_mlip::find_catalog("orb-v3-conservative-20-omat").unwrap();
    let weights = tempfile::NamedTempFile::new().unwrap();
    let mut app = opened("3\nNO2\nN 0 0 0\nO 1.19 0 0\nO -0.47 1.09 0\n");
    let mut model = crate::appearance::MlipLocalModel {
        id: entry.id.into(),
        name: entry.short_label.into(),
        path: weights.path().to_string_lossy().into_owned(),
        from_catalog: false,
        sha256: None,
        charge_spin_aware: false,
        compact_fp16: false,
        file_bytes: 0,
    };
    assert!(model.state_error((0, 1), true).is_some());
    model.sha256 = Some("0".repeat(64));
    assert!(model.state_error((0, 1), true).is_some());
    model.sha256 = Some(entry.sha256.into());
    assert!(model.domain_label().contains("spin-independent"));
    assert_eq!(model.state_error((0, 0), false), None);
    assert_eq!(model.state_error((0, 1), true), None);
    assert!(model.state_error((0, 1), false).is_some());
    for state in [(1, 0), (-1, 1), (0, 2), (0, 3)] {
        assert!(model.state_error(state, true).is_some());
    }

    app.appearance.mlip.models = vec![model];
    app.appearance.mlip.default_model = Some(entry.id.into());
    send(&mut app, Action::Method(qcdata::XtbMethod::Mlip));
    assert!(app.xtb_setup().blocked.unwrap().contains("explicitly"));
    send(&mut app, Action::MlipModel(Some(entry.id.into())));
    assert_eq!(app.xtb_setup().blocked, None);
    send(&mut app, Action::Unpaired("3".into()));
    assert!(app.xtb_setup().blocked.unwrap().contains("Orb-v3 OMat"));
    send(&mut app, Action::Unpaired(String::new()));
    send(&mut app, Action::Charge("1".into()));
    assert!(app.xtb_setup().blocked.unwrap().contains("Orb-v3 OMat"));
    send(&mut app, Action::Charge(String::new()));
    send(&mut app, Action::Run);
    let run = app.tab.xtb.run.as_ref().unwrap();
    assert_eq!(run.config.mlip_model.as_deref(), Some(entry.id));
    assert_eq!(run.launch.as_ref().unwrap().frame.multiplicity, 2);
}

/// An opened CeF₃ runs in one click as a doublet; GFN2-xTB's valence warning
/// takes the place of the spin note on the result.
#[test]
#[cfg(feature = "xtb")]
fn an_opened_odd_core_model_runs_in_one_click_and_warns() {
    const CEF3: &str = "4\nCeF3\nCe 0 0 0\nF 2.15 0 0\nF -1.075 1.862 0\nF -1.075 -1.862 0\n";
    if !available() {
        return;
    }
    let mut app = opened(CEF3);
    let note = reshiki::calculation_model::refine::spin_note(1);
    assert_eq!(card_spin(&app), ((0, 1), Some(note.clone()), true));
    send(&mut app, Action::Run);
    let run = app.tab.xtb.run.as_ref().expect("a calculation in flight");
    let launch = run.launch.as_ref().expect("the opened model launched");
    assert_eq!(run.config.method, qcdata::XtbMethod::Gfn2Xtb);
    assert_eq!(
        (launch.frame.numbers.as_slice(), launch.frame.multiplicity),
        ([58, 9, 9, 9].as_slice(), 2)
    );
    assert!(run.model_notes.contains(&note), "{:?}", run.model_notes);
    finish_cerium(&mut app);
    assert_eq!(spin_notes(&app), [CERIUM_WARNING]);
}

#[test]
fn cancel_stops_the_preview_and_ignores_late_replies() {
    let (mut app, _) = water(CalcTask::Optimize);
    let serial = app.tab.xtb.run.as_ref().map(|run| run.serial).unwrap();
    event(
        &mut app,
        Event::Steps {
            first: 0,
            energies: vec![-5.06],
            positions: MOVED.to_vec(),
        },
    );
    let _ = app.update(Message::Escape);
    assert!(!app.xtb_running());
    assert_eq!(app.status, "Calculation canceled");
    assert_eq!(model(app.display_document()), f32s(&START));
    send(&mut app, Action::Event(serial, optimized(&START, &MOVED)));
    assert!(app.tab.xtb.outcome.is_none());
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(model(&app.tab.doc), f32s(&START));
}

#[test]
fn a_molecule_edited_during_the_run_keeps_the_result_stale_and_unapplied() {
    let (mut app, o) = water(CalcTask::Optimize);
    let before = app.tab.doc.clone();
    let carbon = app.tab.doc.add_atom("C", Point::new(40., 0.));
    app.tab.doc.add_bond(o, carbon, 1, "plain");
    app.changed(before);
    event(
        &mut app,
        Event::Steps {
            first: 0,
            energies: vec![-5.06],
            positions: MOVED.to_vec(),
        },
    );
    assert!(app.xtb_preview().is_none(), "an edit ends the preview");
    event(&mut app, optimized(&START, &MOVED));
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert_eq!(model(&app.tab.doc), f32s(&START));
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Done { notes, .. }) if notes[0].starts_with("The molecule changed during the calculation")
    ));
}

#[test]
fn a_worker_failure_applies_nothing() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("250 iterations".into()))),
    );
    assert!(app.error);
    assert_eq!(
        app.status,
        "xTB calculation failed: The SCF did not converge."
    );
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(model(&app.tab.doc), f32s(&START));
}

#[test]
fn a_starting_model_failure_keeps_its_reason_in_the_calculate_card() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let oxygen = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![oxygen];
    send(&mut app, Action::Run);
    let key = app.tab.model_job.as_ref().expect("a model in flight").key;

    let _ = app.update(Message::Models3d(crate::app::models3d::Action::Generated(
        key,
        Err("conformer embedding failed".into()),
    )));

    assert!(!app.xtb_running());
    assert!(app.tab.doc.models.is_empty());
    assert!(app.tab.doc.science.results.is_empty());
    let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
        panic!("the Calculate card should retain the model failure");
    };
    assert_eq!(
        failed.explain(app.xtb_can_retry(failed)).0,
        "xTB not started · Can't build a starting 3D structure: conformer embedding failed"
    );
}

#[test]
fn a_uff_starting_model_note_stays_in_the_finished_calculate_card() {
    use reshiki::geometry::{Conformer, ForceField, Optimized};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let oxygen = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![oxygen];
    send(&mut app, Action::Run);
    let key = app.tab.model_job.as_ref().expect("a model in flight").key;
    let generated = Optimized {
        conformer: Conformer {
            positions: START.map(|[x, y, z]| Point3 { x, y, z }).to_vec(),
            original_atom_count: 1,
            hydrogen_parents: vec![0, 0],
        },
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: ForceField::Uff,
        diagnostics: vec![],
        approximations: vec![],
        ensemble: vec![],
    };
    let _ = app.update(Message::Models3d(crate::app::models3d::Action::Generated(
        key,
        Ok(Arc::new(generated)),
    )));
    #[cfg(feature = "xtb")]
    if app.tab.model_job.is_some() {
        let _ = app.update(Message::Models3d(crate::app::models3d::Action::Refined(
            key,
            RunEvent::Done(Err(state::Failure::Other("test refinement failure".into()))),
        )));
    }
    assert!(
        app.tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.launch.is_some()),
        "xTB starts from the retained starting model: {}",
        app.status
    );

    event(&mut app, optimized(&START, &MOVED));

    let Some(Outcome::Done { notes, .. }) = app.xtb_outcome() else {
        panic!("the Calculate card should show the finished calculation");
    };
    assert!(
        notes.iter().any(|note| note.contains("UFF")),
        "the UFF starting-model explanation survives xTB completion: {notes:?}"
    );
    #[cfg(not(feature = "xtb"))]
    assert!(
        notes
            .iter()
            .any(|note| { note == "UFF used: no MMFF94s parameters for this molecule" })
    );
    // A later calculation on the same model keeps the build's notes.
    send(&mut app, Action::Run);
    assert!(
        app.tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.model_notes.iter().any(|note| note.contains("UFF"))),
        "a calculation that reuses the model lists its notes"
    );
}

#[test]
fn an_scf_failure_retains_the_request_for_retry() {
    let (mut app, o) = water(CalcTask::Optimize);
    send(&mut app, Action::Cancel);
    app.xtb.settings.temperature = "450".into();
    app.xtb.settings.threads = 2;
    send(&mut app, Action::Run);
    let config = app
        .tab
        .xtb
        .run
        .as_ref()
        .expect("run started")
        .config
        .clone();
    app.xtb.settings.task = CalcTask::Energy;

    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("250 iterations".into()))),
    );
    assert!(!app.xtb_running());
    let Some(Outcome::Failed(failed)) = &app.tab.xtb.outcome else {
        panic!("expected an SCF failure");
    };
    let Some(request) = &failed.request else {
        panic!("the failure keeps its request");
    };
    assert!(
        matches!(failed.failure.reason(), state::Failure::Scf(message) if message == "250 iterations")
    );
    assert_eq!(request.atoms, [o]);
    assert_eq!(request.config, config);
    assert!(!request.keep_full);
}

/// CHFClBr with F wedged, its model matching the wedge (as in the science tests).
pub(super) fn halocarbon() -> (App, u64, Vec<[f64; 3]>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let c = doc.add_atom("C", Point::default());
    let f = doc.add_atom("F", Point::new(0., -28.));
    let cl = doc.add_atom("Cl", Point::new(-28., 14.));
    let br = doc.add_atom("Br", Point::new(28., 14.));
    doc.add_bond(c, f, 1, "wedge");
    doc.add_bond(c, cl, 1, "plain");
    doc.add_bond(c, br, 1, "plain");
    app.tab.selected = vec![c];
    send(&mut app, Action::Run);
    let order = app.model_atoms();
    let at = |id: u64| match id {
        id if id == f => [0., 1., 0.8],
        id if id == cl => [-1., -0.5, 0.],
        id if id == br => [1., -0.5, 0.],
        _ => [0., 0., 0.],
    };
    let mut start: Vec<[f64; 3]> = order.iter().map(|id| at(*id)).collect();
    start.push([0., 0., -1.]);
    let parent = order.iter().position(|id| *id == c).unwrap();
    let points = start.iter().map(|&[x, y, z]| Point3 { x, y, z }).collect();
    let _ = app.finish_model(points, vec![parent]);
    (app, c, start)
}

#[test]
fn drawing_focus_keeps_stereo_review_and_saved_results_reachable() {
    use crate::app::{InspectorTab, settings_page};
    let (mut app, _, start) = halocarbon();
    let mirrored: Vec<[f64; 3]> = start.iter().map(|&[x, y, z]| [-x, y, z]).collect();
    event(&mut app, optimized(&start, &mirrored));
    assert!(matches!(app.tab.xtb.outcome, Some(Outcome::Review(_))));
    assert!(!app.xtb_running() && app.tab.doc.science.results.is_empty());
    app.inspector_tab = InspectorTab::Predict;
    let _ = app.update(Message::Settings(settings_page::Action::DrawingFocus(true)));
    assert!(app.show_predict_tab());
    assert_eq!(app.inspector_tab, InspectorTab::Predict);
    send(&mut app, Action::ApplyAnyway);
    assert_eq!(app.tab.doc.science.results.len(), 1);

    let mut saved = reopen_result(&app.tab.doc.file_json().unwrap());
    saved.appearance.drawing_focus = true;
    saved.xtb.page = Page::Nmr;
    assert!(saved.show_predict_tab());
    let _ = saved.update(Message::Inspector(InspectorTab::Predict));
    assert!(saved.xtb.page == Page::Xtb);
    assert!(!saved.tab.nmr.is_pending());
    saved.add_tab();
    assert!(!saved.show_predict_tab());
    assert_eq!(saved.inspector_tab, InspectorTab::Properties);
}

#[test]
fn a_stereo_change_waits_for_apply_anyway_or_discard() {
    let (mut app, _, start) = halocarbon();
    let mirrored: Vec<[f64; 3]> = start.iter().map(|&[x, y, z]| [-x, y, z]).collect();
    event(&mut app, optimized(&start, &mirrored));
    let Some(Outcome::Review(review)) = &app.tab.xtb.outcome else {
        panic!("expected the stereo warning: {}", app.status);
    };
    assert!(
        review.reasons[0].starts_with("Optimization changed the configuration at C"),
        "{:?}",
        review.reasons
    );
    assert!(app.status.ends_with("· nothing applied"), "{}", app.status);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(model(&app.tab.doc), f32s(&start));

    send(&mut app, Action::Discard);
    assert!(app.tab.xtb.outcome.is_none());
    assert_eq!(model(&app.tab.doc), f32s(&start));

    // Again, applied this time: one undo step.
    send(&mut app, Action::Run);
    event(&mut app, optimized(&start, &mirrored));
    send(&mut app, Action::ApplyAnyway);
    assert_eq!(model(&app.tab.doc), f32s(&mirrored));
    assert_eq!(app.tab.doc.science.results.len(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(model(&app.tab.doc), f32s(&start));
    assert!(app.tab.doc.science.results.is_empty());
}

#[test]
fn a_model_moved_during_the_run_is_not_overwritten() {
    let (mut app, _) = water(CalcTask::Optimize);
    // Another conformer (no chemical change), as Undo of a regeneration would bring.
    let before = app.tab.doc.clone();
    app.tab.doc.models[0].hydrogens[0].xyz = [0.5, 0.5, 0.5];
    app.changed(before);
    let moved = model(&app.tab.doc);
    event(&mut app, optimized(&START, &MOVED));
    assert_eq!(model(&app.tab.doc), moved);
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert!(matches!(
        &app.tab.xtb.outcome,
        Some(Outcome::Done { notes, .. }) if notes[0].starts_with("The 3D model changed during the calculation")
    ));
}

#[test]
fn choosing_2d_while_the_model_is_made_stops_the_run() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let o = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![o];
    send(&mut app, Action::Run);
    assert!(app.tab.model_job.is_some());
    let _ = app.update(Message::Models3d(crate::app::models3d::Action::Show(
        Display::TwoD,
    )));
    assert!(app.tab.model_job.is_none());
    assert!(!app.xtb_running());
    let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
        panic!("the Calculate card should explain the canceled model");
    };
    assert_eq!(
        failed.explain(app.xtb_can_retry(failed)).0,
        "xTB not started · 3D model canceled"
    );
}

#[test]
fn canceling_the_calculate_card_while_waiting_also_drops_its_model_job() {
    for cancel in [Message::Xtb(Action::Cancel), Message::Escape] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let oxygen = app.tab.doc.add_atom("O", Point::default());
        app.tab.selected = vec![oxygen];
        send(&mut app, Action::Run);
        assert!(app.tab.model_job.is_some());

        let _ = app.update(cancel);

        assert!(app.tab.model_job.is_none());
        assert!(!app.xtb_running());
        assert!(app.xtb_outcome().is_none());
        assert_eq!(app.status, "Calculation canceled");
    }
}

#[test]
fn escape_clears_the_keyboard_mark_before_canceling_a_calculation() {
    let (mut app, oxygen) = water(CalcTask::Optimize);
    app.sync_keyboard_drawing();
    assert!(app.keyboard_drawing_active());
    app.tab.keyboard_drawing.mark(oxygen);

    let _ = app.update(Message::Escape);
    assert!(app.tab.keyboard_drawing.marked().is_none());
    assert!(app.xtb_running());

    let _ = app.update(Message::Escape);
    assert!(!app.xtb_running());
}

#[cfg(feature = "xtb")]
#[test]
fn dropping_a_refinement_for_a_changed_drawing_stops_the_waiting_run() {
    use crate::app::models3d::{self, refine_tests};
    if !available() {
        return;
    }
    let (mut app, _) = refine_tests::cerium();
    send(&mut app, Action::Run);
    let key = refine_tests::finish_cerium_generation(&mut app, true);
    assert!(
        app.tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.launch.is_none())
    );
    app.tab.revision += 1;

    let _ = app.update(Message::Models3d(models3d::Action::Refined(
        key,
        Event::Done(Ok(Arc::new(refine_tests::report()))),
    )));

    assert!(!app.xtb_running());
    assert!(app.tab.doc.models.is_empty());
    let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
        panic!("the Calculate card should explain why the run stopped");
    };
    assert_eq!(failed.explain(false).0, "xTB not started · Drawing changed");
}

#[test]
fn dropping_a_generation_for_an_open_edit_stops_the_waiting_run() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let oxygen = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![oxygen];
    send(&mut app, Action::Run);
    let _ = app.update(Message::AtomText(crate::app::atom_text::Action::Begin(
        Some(oxygen),
    )));
    assert!(app.tab.drawing_edit_active());

    let _ = app.finish_model(
        START.map(|[x, y, z]| Point3 { x, y, z }).to_vec(),
        vec![0, 0],
    );

    assert!(!app.xtb_running());
    assert!(app.tab.drawing_edit_active());
    assert!(app.tab.doc.models.is_empty());
    let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
        panic!("the Calculate card should explain why the run stopped");
    };
    assert_eq!(
        failed.explain(false).0,
        "xTB not started · Finish the current edit, then run again"
    );
}

/// Water drawn in 2D, whose run waits for a model under a provider the page
/// has since replaced.
fn waiting_under_a_replaced_provider() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let oxygen = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![oxygen];
    send(&mut app, Action::Run);
    assert!(app.tab.model_job.is_some());
    app.tab.xtb.run.as_mut().unwrap().provider += 1;
    app
}

fn finish_water(app: &mut App) {
    let _ = app.finish_model(
        START.map(|[x, y, z]| Point3 { x, y, z }).to_vec(),
        vec![0, 0],
    );
}

fn assert_provider_stopped_the_run(app: &App) {
    assert!(!app.xtb_running());
    assert!(app.tab.model_job.is_none());
    assert!(app.tab.doc.models.is_empty());
    let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
        panic!("the Calculate card should explain why the run stopped");
    };
    assert_eq!(
        failed.explain(false).0,
        "xTB not started · The page changed its xTB provider"
    );
}

#[test]
fn replacing_the_provider_while_the_model_is_made_stops_the_run() {
    let mut app = waiting_under_a_replaced_provider();
    finish_water(&mut app);
    assert_provider_stopped_the_run(&app);
}

#[test]
fn replacing_the_provider_stops_a_run_waiting_in_a_background_tab() {
    let mut app = waiting_under_a_replaced_provider();
    let behind = app.tab.id;
    app.add_tab();
    app.in_tab(behind, finish_water);
    assert!(app.xtb_outcome().is_none());
    app.in_tab(behind, |app| assert_provider_stopped_the_run(app));
}

#[test]
fn replacing_the_provider_drops_a_result_already_queued() {
    let (mut app, _) = water(CalcTask::OptFreq);
    let before = app.tab.doc.clone();
    app.tab.xtb.run.as_mut().unwrap().provider += 1;

    event(&mut app, Event::Done(Ok(Arc::new(optfreq(&START, &MOVED)))));

    assert!(!app.xtb_running());
    assert_eq!(app.tab.doc, before);
    let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
        panic!("the Calculate card should explain why the result was dropped");
    };
    assert_eq!(
        failed.explain(false).0,
        "Result not applied · The page changed its xTB provider"
    );
}

#[test]
fn replacing_the_provider_keeps_a_model_no_run_waits_for() {
    let mut app = waiting_under_a_replaced_provider();
    app.tab.xtb.run.as_mut().unwrap().model = None;
    finish_water(&mut app);
    assert_eq!(app.tab.doc.models.len(), 1);
}

#[cfg(feature = "xtb")]
#[test]
fn a_waiting_cef3_run_inherits_the_refined_spin_when_unpaired_is_blank() {
    use crate::app::models3d::{self, refine_tests};
    if !available() {
        return;
    }
    let note = "Odd electron count: calculated with 1 unpaired electron";
    for (charge, typed, expected, expected_notes) in [
        ("", "", 1, &[note][..]),
        ("", "3", 3, &[][..]),
        ("1", "", 0, &[][..]),
    ] {
        let (mut app, atoms) = refine_tests::cerium();
        send(&mut app, Action::Method(qcdata::XtbMethod::GXtb));
        if charge.is_empty() && typed.is_empty() {
            let water = app.tab.doc.add_atom("O", Point::new(200., 0.));
            app.tab.selected = vec![water];
            send(&mut app, Action::Unpaired("0".into()));
            app.tab.selected = atoms;
        } else {
            send(&mut app, Action::Charge(charge.into()));
            send(&mut app, Action::Unpaired(typed.into()));
        }
        send(&mut app, Action::Run);
        let key = refine_tests::finish_cerium_generation(&mut app, true);

        let _ = app.update(Message::Models3d(models3d::Action::Refined(
            key,
            Event::Done(Ok(Arc::new(refine_tests::report()))),
        )));

        let run = app.tab.xtb.run.as_ref().expect("a calculation in flight");
        let launch = run.launch.as_ref().expect("the refined model launched");
        assert_eq!(launch.frame.multiplicity, expected + 1);
        assert_eq!(job(&run.config, &launch.frame, vec![]).uhf, expected);
        let spin_notes: Vec<_> = run
            .model_notes
            .iter()
            .map(String::as_str)
            .filter(|line| line.starts_with("Odd electron count"))
            .collect();
        assert_eq!(spin_notes, expected_notes);
    }
}

#[cfg(feature = "xtb")]
#[test]
fn a_waiting_uf6_run_uses_its_own_charge_and_keeps_typed_spin() {
    use crate::app::models3d::{self, refine_tests};
    if !available() {
        return;
    }
    let positions = [
        [0., 0., 0.],
        [2., 0., 0.],
        [-2., 0., 0.],
        [0., 2., 0.],
        [0., -2., 0.],
        [0., 0., 2.],
        [0., 0., -2.],
    ];
    for unpaired in ["", "0"] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let u = app.tab.doc.add_atom("U", Point::default());
        for i in 0..6 {
            let angle = std::f32::consts::TAU * i as f32 / 6.;
            let f = app
                .tab
                .doc
                .add_atom("F", Point::new(42. * angle.cos(), 42. * angle.sin()));
            app.tab.doc.add_bond(u, f, 1, "plain");
        }
        app.tab.selected = vec![u];
        send(&mut app, Action::Method(qcdata::XtbMethod::GXtb));
        send(&mut app, Action::Charge("1".into()));
        send(&mut app, Action::Unpaired(unpaired.into()));
        send(&mut app, Action::Run);
        let key = app.tab.model_job.as_ref().expect("a generation").key;
        let _ = app.finish_model(
            positions.map(|[x, y, z]| Point3 { x, y, z }).to_vec(),
            vec![],
        );
        assert!(app.tab.model_job.as_ref().is_some_and(|job| job.key == key));
        send(&mut app, Action::Unpaired(String::new()));

        let _ = app.update(Message::Models3d(models3d::Action::Refined(
            key,
            Event::Done(Ok(Arc::new(Report {
                positions: positions.to_vec(),
                ..refine_tests::report()
            }))),
        )));

        if unpaired.is_empty() {
            let run = app.tab.xtb.run.as_ref().expect("the calculation launched");
            let frame = &run.launch.as_ref().unwrap().frame;
            assert_eq!((frame.charge, frame.multiplicity), (1, 2));
            assert_eq!(run.config.unpaired, 1);
            assert!(
                run.model_notes
                    .iter()
                    .any(|note| note == "Odd electron count: calculated with 1 unpaired electron")
            );
        } else {
            let Some(Outcome::Failed(failed)) = app.xtb_outcome() else {
                panic!("the typed 0 disagrees with the charged molecule's electron count");
            };
            assert_eq!(failed.request.as_ref().unwrap().config.unpaired, 0);
            assert!(
                app.status
                    .to_lowercase()
                    .contains("electron count and spin multiplicity disagree"),
                "{}",
                app.status
            );
        }
    }
}

#[cfg(feature = "xtb")]
#[test]
fn refinement_updates_the_calculate_card_without_overwriting_a_later_status() {
    use crate::app::models3d::{self, refine_tests};
    if !available() {
        return;
    }
    let (mut app, _) = refine_tests::cerium();
    send(&mut app, Action::Run);
    let key = refine_tests::finish_cerium_generation(&mut app, true);
    let status = |app: &App| app.tab.xtb.run.as_ref().unwrap().status();
    let send = |app: &mut App, event| {
        let _ = app.update(Message::Models3d(models3d::Action::Refined(key, event)));
    };
    assert!(status(&app).starts_with("xTB · Refining the 3D start with g-xTB · step 0 · "));
    app.status = "Save failed".into();
    app.error = true;

    send(&mut app, Event::Tick);
    send(
        &mut app,
        Event::Steps {
            first: 12,
            energies: vec![-25.],
            positions: vec![],
        },
    );

    assert_eq!(app.status, "Save failed");
    assert!(app.error);
    assert!(status(&app).starts_with("xTB · Refining the 3D start with g-xTB · step 12 · "));
}

#[test]
fn progress_keeps_menus_open() {
    let (mut app, _) = water(CalcTask::Optimize);
    app.tabs.menu = true;
    event(&mut app, Event::Tick);
    assert!(app.tabs.menu);
    assert!(
        app.status.starts_with("xTB · H2O · Starting xTB"),
        "{}",
        app.status
    );
}

#[test]
fn optimize_with_gfn2_shows_the_card_and_runs() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let o = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![o];
    app.xtb.settings.method = qcdata::XtbMethod::GfnFf;
    app.xtb.settings.task = CalcTask::Energy;
    send(&mut app, Action::Entry(Entry::OptimizeGfn2));
    if !available() {
        // Builds without xTB hide the entry; a stray message changes nothing.
        assert_eq!(app.xtb.settings.method, qcdata::XtbMethod::GfnFf);
        assert!(!app.xtb_running());
        return;
    }
    // The drawing's level changes; the default for new drawings does not.
    assert_eq!(app.xtb_level().method, qcdata::XtbMethod::Gfn2Xtb);
    assert_eq!(app.xtb.settings.method, qcdata::XtbMethod::GfnFf);
    assert_eq!(app.xtb.settings.task, CalcTask::Optimize);
    assert_eq!(app.xtb.page, Page::Xtb);
    assert!(app.inspector_open);
    assert_eq!(app.inspector_tab, crate::app::InspectorTab::Predict);
    let run = app.tab.xtb.run.as_ref().expect("the entry starts a run");
    assert_eq!(
        (run.config.task, run.config.method),
        (CalcTask::Optimize, qcdata::XtbMethod::Gfn2Xtb)
    );
}

#[test]
fn orbitals_entry_requires_an_orbital_method_but_plain_energy_keeps_the_method() {
    use qcdata::XtbMethod::{GXtb, Gfn2Xtb, GfnFf};
    if !available() {
        return;
    }
    for (entry, method, expected) in [
        (Entry::Orbitals, GfnFf, Gfn2Xtb),
        (Entry::Orbitals, GXtb, GXtb),
        (Entry::Task(CalcTask::Energy), GfnFf, GfnFf),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let o = app.tab.doc.add_atom("O", Point::default());
        app.tab.selected = vec![o];
        app.xtb.settings.task = CalcTask::Optimize;
        app.xtb.settings.method = method;
        send(&mut app, Action::Entry(entry));
        assert_eq!(app.xtb.settings.task, CalcTask::Energy);
        assert_eq!(app.xtb_level().method, expected);
        let run = app.tab.xtb.run.as_ref().expect("the entry starts a run");
        assert_eq!(
            (run.config.task, run.config.method),
            (CalcTask::Energy, expected)
        );
    }
}

#[test]
fn rerun_repeats_the_cards_last_calculation() {
    let (mut app, _) = water(CalcTask::Energy);
    send(&mut app, Action::Cancel);
    app.xtb.page = Page::Nmr;
    send(&mut app, Action::Entry(Entry::Rerun));
    if !available() {
        assert_eq!(app.xtb.page, Page::Nmr);
        assert!(!app.xtb_running());
        return;
    }
    assert_eq!(app.xtb.page, Page::Xtb);
    let run = app.tab.xtb.run.as_ref().expect("⌘R starts a run");
    assert_eq!(run.config.task, CalcTask::Energy);
}

#[test]
fn retry_runs_the_failed_request_at_1000_k() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf(
            "SCF did not converge in 250 iterations".into(),
        ))),
    );
    assert!(
        app.tab.xtb.palette.open,
        "the error card shows in the palette"
    );
    // The card changing meanwhile does not change what is retried.
    app.xtb.settings.task = CalcTask::Energy;
    send(&mut app, Action::Retry);
    let run = app.tab.xtb.run.as_ref().expect("Retry starts a run");
    assert_eq!(run.config.task, CalcTask::Optimize);
    assert_eq!(run.config.temperature_k, Some(state::RETRY_TEMPERATURE_K));
    assert!(app.tab.xtb.outcome.is_none());
}

#[test]
fn scf_retry_can_raise_the_limit_or_use_closed_shell_force_field() {
    for retry in [ScfRetry::Iterations, ScfRetry::ForceField] {
        let (mut app, _) = water(CalcTask::Optimize);
        let drawing_level = level::Level {
            method: qcdata::XtbMethod::Gfn2Xtb,
            solvent: Some("water"),
        };
        app.xtb_set_level(drawing_level);
        app.xtb.settings.iterations = "120".into();
        event(
            &mut app,
            Event::Done(Err(state::Failure::Scf("not converged".into()))),
        );
        send(&mut app, Action::RetryScf(retry));
        let run = app
            .tab
            .xtb
            .run
            .as_ref()
            .expect("one action starts the retry");
        assert_eq!(run.config.task, CalcTask::Optimize);
        match retry {
            ScfRetry::Iterations => {
                assert_eq!(run.config.max_iterations, Some(500));
                event(&mut app, optimized(&START, &MOVED));
            }
            ScfRetry::ForceField => {
                assert_eq!(run.config.method, qcdata::XtbMethod::GfnFf);
                assert!(run.config.solvent.is_none() && run.config.max_iterations.is_none());
                let mut answer = optimized(&START, &MOVED);
                let Event::Done(Ok(report)) = &mut answer else {
                    unreachable!()
                };
                let computed = &mut Arc::get_mut(report).unwrap().computed;
                computed.method = reshiki_xtb_jobs::run::worker_method(qcdata::XtbMethod::GfnFf);
                computed.settings.gfnff = Some(reshiki_xtb_worker::protocol::GfnFfSettings {
                    reference_positions_bohr: START
                        .iter()
                        .map(|xyz| xyz.map(|v| v / qcdata::ANGSTROM_PER_BOHR))
                        .collect(),
                    fragment_charges: vec![0],
                });
                event(&mut app, answer);
                let shown = app.xtb_shown().expect("the retry opens its own result");
                assert!(shown.method().contains("GFN-FF"));
            }
        }
        assert_eq!(app.xtb.settings.iterations, "120");
        assert_eq!(app.xtb_level(), drawing_level);
        send(&mut app, Action::Run);
        let next = app
            .tab
            .xtb
            .run
            .as_ref()
            .expect("another calculation starts");
        assert_eq!(next.config.max_iterations, Some(120));
        assert_eq!(next.config.method, drawing_level.method);
        assert_eq!(next.config.solvent, drawing_level.solvent());
    }
}

#[test]
fn an_edit_during_the_run_retires_retry() {
    let (mut app, _) = water(CalcTask::Energy);
    app.tab.doc.add_atom("C", Point::new(40., 0.));
    app.tab.revision += 1;
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("not converged".into()))),
    );
    let Some(Outcome::Failed(failed)) = &app.tab.xtb.outcome else {
        panic!("a failure");
    };
    assert!(
        !app.xtb_can_retry(failed),
        "the run calculated the drawing before the edit"
    );
}

#[test]
fn an_edit_after_a_failure_retires_retry() {
    let (mut app, _) = water(CalcTask::Energy);
    event(
        &mut app,
        Event::Done(Err(state::Failure::Scf("not converged".into()))),
    );
    let failed = |app: &App| match &app.tab.xtb.outcome {
        Some(Outcome::Failed(failed)) => app.xtb_can_retry(failed),
        _ => false,
    };
    assert!(failed(&app));
    let c = app.tab.doc.add_atom("C", Point::new(40., 0.));
    app.tab.revision += 1;
    assert!(!failed(&app), "Retry would calculate another drawing");
    send(&mut app, Action::Retry);
    assert!(!app.xtb_running());
    assert!(app.tab.doc.atom(c).is_some());
}

#[test]
fn a_crash_offers_run_again_and_details_without_the_structure() {
    let (mut app, _) = water(CalcTask::Energy);
    event(
        &mut app,
        Event::Done(Err(state::Failure::Crashed {
            summary: "xTB worker exited with signal: 11".into(),
            details: Some("xTB worker exited with signal: 11: worker stderr".into()),
        })),
    );
    assert_eq!(
        app.status,
        "xTB calculation failed: The calculation stopped unexpectedly. Your drawing is safe."
    );
    let Some(Outcome::Failed(failed)) = &app.tab.xtb.outcome else {
        panic!("a failure");
    };
    let details = failed.details();
    assert!(
        details.contains("GFN2-xTB · Energy · charge 0"),
        "{details}"
    );
    assert!(
        details.contains("solvent none · conventions axtb"),
        "{details}"
    );
    assert!(details.contains("H2O, 3 atoms"), "{details}");
    assert!(details.contains("signal: 11"), "{details}");
    assert!(!details.contains("worker stderr"), "{details}");
    assert!(!details.contains("0.96"), "no coordinates: {details}");
    send(&mut app, Action::RunAgain);
    assert!(app.xtb_running());
}

#[test]
fn a_reopened_file_shows_the_properties_and_recalculates_with_the_stored_settings() {
    let (mut app, o) = water(CalcTask::Energy);
    let mut computed: reshiki_xtb_worker::protocol::Computed =
        serde_json::from_value(serde_json::json!({
            "method": "gxtb",
            "conventions": "xtb-6.8",
            "engine_conventions": "gxtb",
            "numerics": "f64",
            "settings": {
                "charge": 0, "uhf": 0, "threads": 1,
                "solvent": { "model": "alpb", "name": "water", "correction": "gfn2" },
                "scf": { "accuracy": 0.5, "electronic_temperature_k": 1000.0, "max_iterations": 400 }
            },
            "energy": -5.2,
            "energy_terms": {},
            "charges": { "scheme": "mulliken", "values": [-0.56, 0.28, 0.28] },
            "dipole_e_bohr": [0.0, 0.0, 0.85],
            "bond_orders": [{ "a": 0, "b": 1, "order": 0.92 }, { "a": 1, "b": 2, "order": 0.2104 }],
            "homo_lumo_gap_ev": 13.6,
            "near_degenerate": false,
            "arrays": [],
            "seconds": 0.003
        }))
        .expect("worker response");
    computed.orbitals = Some(
        serde_json::from_value(serde_json::json!({
            "core_electrons": [2, 0, 0],
            "alpha": {
                "energies_hartree": [-0.7, -0.5, -0.4, -0.3, 0.2, 0.4],
                "occupations": [2., 2., 2., 2., 0., 0.]
            },
            "beta": "restricted"
        }))
        .expect("orbital levels"),
    );
    event(
        &mut app,
        Event::Done(Ok(Arc::new(Report {
            engine: run::example_engine(),
            energy: computed.energy,
            computed,
            converged: true,
            positions: START.to_vec(),
            steps: 0,
            optimizers: vec![],
            energies: vec![-5.2],
            path: vec![],
            evaluations: vec![],
        }))),
    );
    let bytes = app.tab.doc.file_json().expect("save");

    let mut reopened = reopen_result(&bytes);
    let result = reopened.tab.doc.science.results[0].result.clone();
    let shown = reopened.xtb_shown().expect("the palette shows the result");
    assert!(shown.info.is_none());
    let rows = shown.rows(None);
    let row = |name: &str| {
        rows.iter()
            .find(|(label, _)| *label == name)
            .map(|(_, value)| value.clone())
    };
    // (0.2 + 0.3) Eh from the stored levels, not the session's 13.6 eV.
    assert_eq!(row("HOMO–LUMO gap").as_deref(), Some("13.61 eV"));
    assert_eq!(row("Dipole").as_deref(), Some("2.16 D"));
    assert!(row("Charges").is_some_and(|c| c.starts_with("O −0.560")));
    // A weak 0.21 order survives saving, as the Summary showed it.
    assert_eq!(
        results::bond_orders(&result, shown.frame)[1],
        ("H2–H3".to_owned(), "0.21".to_owned())
    );
    assert_eq!(results::levels(&result).len(), 5);
    assert!(shown.method().starts_with(
        "g-xTB · axtb 0.2.0 · water (ALPB, GFN2-xTB correction) · xtb 6.8 compatible · 1000 K · charge 0 · multiplicity 1 · "
    ));
    // A saved GBSA result says GBSA, and the log keeps the SCF settings.
    let mut gbsa = (*result).clone();
    if let reshiki::qcdata::Settings::Xtb(settings) = &mut gbsa.settings {
        settings.solvent.as_mut().expect("water").model = reshiki::qcdata::SolventModel::Gbsa;
        settings.accuracy = Some(0.3);
        settings.max_iterations = Some(500);
    }
    let method = results::method_line(&gbsa, shown.frame);
    assert!(
        method.contains("water (GBSA, GFN2-xTB correction)"),
        "{method}"
    );
    let log = results::log(&gbsa, shown.frame, None, &method);
    assert!(
        log.contains("SCF accuracy 0.3 · max 500 SCF iterations"),
        "{log}"
    );

    // Recalculate runs the stored method and settings, not the card's.
    let _ = reopened.update(Message::Xtb(Action::Palette(palette::Action::Recalculate)));
    let run = reopened
        .tab
        .xtb
        .run
        .as_ref()
        .expect("Recalculate starts a run");
    let config = &run.config;
    assert_eq!(
        (config.method, config.solvent, config.xtb68),
        (qcdata::XtbMethod::GXtb, Some("water"), true)
    );
    assert_eq!(
        (config.accuracy, config.temperature_k, config.max_iterations),
        (Some(0.5), Some(1000.), Some(400))
    );
    assert_eq!(run.atoms, [o]);
}

fn reopen_result(bytes: &[u8]) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::from_native_file(bytes).expect("reopen");
    app.tab
        .xtb
        .palette
        .show(&app.tab.doc.science.results[0].result);
    app
}

fn saved_optimization() -> (Vec<u8>, [u64; 2]) {
    let (mut app, carbon, start) = halocarbon();
    send(&mut app, Action::Cancel);
    let fixed = [carbon, app.tab.doc.atoms[2].id];
    app.tab.selected = fixed.into_iter().rev().collect();
    send(&mut app, Action::Task(CalcTask::Optimize));
    send(&mut app, Action::Threads(3));
    send(&mut app, Action::Tight(true));
    send(&mut app, Action::HoldFixed(true));
    send(&mut app, Action::Run);
    app.tab.xtb.run.as_mut().expect("started").started -= std::time::Duration::from_secs(1);

    let mut end = start.clone();
    end.last_mut().unwrap()[2] -= 0.01;
    let mut computed = run::example_computed(-5.2, 13.6);
    computed.settings.threads = 3;
    computed.gradient = Some(vec![[0.; 3]; end.len()]);
    event(
        &mut app,
        Event::Done(Ok(Arc::new(Report {
            engine: run::example_engine(),
            computed,
            energy: -5.2,
            converged: true,
            positions: end.clone(),
            steps: 1,
            optimizers: vec![reshiki_optimize::Method::Internal],
            energies: vec![-5.06, -5.2],
            path: [start.as_flattened(), end.as_flattened()].concat(),
            evaluations: [(-5.06, 9), (-5.1, 5), (-5.2, 6)]
                .map(|(energy, scf_iterations)| Evaluation {
                    energy,
                    scf_iterations,
                    seconds: 0.01,
                })
                .to_vec(),
        }))),
    );
    assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
    (app.tab.doc.file_json().expect("save"), fixed)
}

#[test]
fn a_reopened_optimization_keeps_its_run_summary_and_recalculate_settings() {
    let (bytes, fixed) = saved_optimization();
    let mut reopened = reopen_result(&bytes);
    let shown = reopened.xtb_shown().expect("the palette shows the result");
    assert!(shown.info.is_none());
    let result = &shown.stored.result;
    assert_eq!(
        result.provenance.method.as_deref(),
        Some("GFN2-xTB · optimizer TRIC")
    );
    assert_eq!(
        results::headline(result, shown.frame),
        "Converged in 1 step · GFN2\u{2011}xTB · gas phase · neutral singlet"
    );
    let run = result.run.as_ref().expect("saved run summary");
    assert!(run.seconds >= 1.);
    assert!(shown.rows(None).contains(&(
        "Run time".into(),
        format!("{:.1} s · 3 SCF calculations", run.seconds),
    )));
    let finished = run.finished.as_ref().expect("finish time");
    let local = chrono::DateTime::parse_from_rfc3339(finished)
        .expect("RFC 3339 finish time")
        .with_timezone(&chrono::Local);
    let method = shown.method();
    assert_eq!(
        method,
        format!(
            "GFN2-xTB · axtb 0.2.0 · gas phase · charge 0 · multiplicity 1 · {}",
            local.format("%-d %b %Y %H:%M")
        )
    );
    let table = results::tsv(&method, &shown.rows(None));
    assert!(table.starts_with(&format!("# {method}\nQuantity\tValue\n")));
    assert!(!table.contains(" · optimizer "));
    let log = results::log(result, shown.frame, shown.info, &method);
    assert!(log.contains("task optimize · 3 threads · tight convergence · 2 atoms held fixed"));
    let mut table = log
        .lines()
        .skip_while(|line| *line != " calc    SCF iterations");
    assert_eq!(table.next(), Some(" calc    SCF iterations"));
    for row in ["1 9", "2 5", "3 6"] {
        assert!(
            table
                .next()
                .unwrap()
                .split_whitespace()
                .eq(row.split_whitespace()),
            "{log}"
        );
    }
    assert_eq!(
        table.next().unwrap(),
        format!("run time {:.1} s", run.seconds)
    );

    reopened.xtb.settings.threads = 7;
    send(&mut reopened, Action::Palette(palette::Action::Recalculate));
    let config = &reopened
        .tab
        .xtb
        .run
        .as_ref()
        .expect("Recalculate starts a run")
        .config;
    assert_eq!(config.threads, 3);
    assert!(config.tight);
    assert_eq!(config.fixed.len(), fixed.len());
    assert!(fixed.iter().all(|id| config.fixed.contains(id)));
}

#[test]
fn a_reopened_legacy_optimization_recalculates_with_defaults() {
    let (bytes, _) = saved_optimization();
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).expect("saved document");
    let result = json["science"]["results"][0]["result"]
        .as_object_mut()
        .unwrap();
    assert!(result.remove("run").is_some());
    result["provenance"]["method"] = "GFN2-xTB".into();
    let settings = result["settings"]["xtb"].as_object_mut().unwrap();
    for key in ["threads", "convergence", "fixed_atoms"] {
        assert!(settings.remove(key).is_some());
    }
    let mut reopened = reopen_result(&serde_json::to_vec(&json).unwrap());
    let shown = reopened.xtb_shown().expect("the palette shows the result");
    let result = &shown.stored.result;
    assert_eq!(result.provenance.method.as_deref(), Some("GFN2-xTB"));
    assert_eq!(
        results::headline(result, shown.frame),
        "Converged in 1 step · GFN2\u{2011}xTB · gas phase · neutral singlet"
    );
    let method = shown.method();
    assert_eq!(
        method,
        "GFN2-xTB · axtb 0.2.0 · gas phase · charge 0 · multiplicity 1"
    );
    let table = results::tsv(&method, &shown.rows(None));
    assert!(table.starts_with(&format!("# {method}\nQuantity\tValue\n")));
    assert!(!table.contains(" · optimizer "));
    let log = results::log(result, shown.frame, shown.info, &method);
    assert!(log.lines().any(|line| line == "task optimize"));
    assert!(log.contains("SCF details were not saved with this result; recalculate to see them."));

    reopened.xtb.settings.threads = 7;
    send(&mut reopened, Action::Palette(palette::Action::Recalculate));
    let config = &reopened
        .tab
        .xtb
        .run
        .as_ref()
        .expect("Recalculate starts a run")
        .config;
    assert_eq!(config.threads, 7);
    assert!(!config.tight);
    assert!(config.fixed.is_empty());
}

/// A drawing whose 3D model has `positions` (heavy atoms in drawing order,
/// then hydrogens bound to `parents`), with `element` written over the
/// drawn atom `swap` afterwards: the geometry worker types only organic
/// elements, so uranium and cerium models are made this way.
fn evidence_file(
    heavy: &[(&str, i32)],
    bonds: &[(usize, usize, u8)],
    positions: &[[f64; 3]],
    hydrogens: &[(usize, [f64; 3])],
    swap: Option<(usize, &str)>,
) -> Vec<u8> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let ids: Vec<u64> = heavy
        .iter()
        .enumerate()
        .map(|(i, (element, charge))| {
            let id = app
                .tab
                .doc
                .add_atom(element, Point::new(i as f32 * 25., (i % 2) as f32 * 14.));
            if let Some(atom) = app.tab.doc.atoms.iter_mut().find(|a| a.id == id) {
                atom.charge = *charge;
            }
            id
        })
        .collect();
    for &(a, b, order) in bonds {
        app.tab.doc.add_bond(ids[a], ids[b], order, "plain");
    }
    app.tab.selected = vec![ids[0]];
    send(&mut app, Action::Run);
    let order = app.model_atoms();
    let mut points: Vec<[f64; 3]> = order
        .iter()
        .map(|id| positions[ids.iter().position(|i| i == id).expect("heavy atom")])
        .collect();
    let parents = hydrogens
        .iter()
        .map(|&(parent, xyz)| {
            points.push(xyz);
            order
                .iter()
                .position(|id| *id == ids[parent])
                .expect("parent")
        })
        .collect();
    let points = points.iter().map(|&[x, y, z]| Point3 { x, y, z }).collect();
    let _ = app.finish_model(points, parents);
    send(&mut app, Action::Cancel);
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    if let Some((index, element)) = swap {
        let id = ids[index];
        if let Some(atom) = app.tab.doc.atoms.iter_mut().find(|a| a.id == id) {
            atom.element = element.into();
        }
        let model = &mut app.tab.doc.models[0];
        if let Some(generated) = &mut model.generated {
            let slot = generated.sources.iter().position(|s| *s == Some(id));
            generated.elements[slot.expect("swapped atom")] = element.into();
        }
        // Without a fingerprint the model is not stale after the swap.
        model.fingerprint = None;
    }
    app.tab.doc.file_json().expect("file")
}

/// A zigzag alkane with `carbons` carbons and its hydrogens.
fn alkane_file(carbons: usize) -> Vec<u8> {
    let heavy = vec![("C", 0); carbons];
    let bonds: Vec<_> = (1..carbons).map(|i| (i - 1, i, 1)).collect();
    let positions: Vec<[f64; 3]> = (0..carbons)
        .map(|i| [i as f64 * 1.27, (i % 2) as f64 * 0.87, 0.])
        .collect();
    let mut hydrogens = vec![];
    for (i, c) in positions.iter().enumerate() {
        let ends = i == 0 || i + 1 == carbons;
        let up = if i % 2 == 0 { -1. } else { 1. };
        hydrogens.push((i, [c[0], c[1] + up * 0.5, 0.9]));
        hydrogens.push((i, [c[0], c[1] + up * 0.5, -0.9]));
        if ends {
            let out = if i == 0 { -1. } else { 1. };
            hydrogens.push((i, [c[0] + out * 1.0, c[1] - up * 0.3, 0.]));
        }
    }
    evidence_file(&heavy, &bonds, &positions, &hydrogens, None)
}

#[test]
#[ignore = "writes the U1c real-app evidence files; set RESHIKI_XTB_EVIDENCE_DIR"]
fn manual_write_evidence_files() {
    let dir = std::path::PathBuf::from(std::env::var("RESHIKI_XTB_EVIDENCE_DIR").expect("dir"));
    let linear = [[-1.78, 0., 0.], [0., 0., 0.], [1.78, 0., 0.]];
    let files = [
        (
            "uranyl.rsk",
            evidence_file(
                &[("O", 0), ("S", 2), ("O", 0)],
                &[(0, 1, 2), (1, 2, 2)],
                &linear,
                &[],
                Some((1, "U")),
            ),
        ),
        (
            "ceria.rsk",
            evidence_file(
                &[("O", 0), ("S", 0), ("O", 0)],
                &[(0, 1, 2), (1, 2, 2)],
                &[[-1.85, 0., 0.], [0., 0., 0.], [1.2, 1.4, 0.]],
                &[],
                Some((1, "Ce")),
            ),
        ),
        (
            "dioxygen.rsk",
            evidence_file(
                &[("O", 0), ("O", 0)],
                &[(0, 1, 2)],
                &[[0., 0., 0.], [1.21, 0., 0.]],
                &[],
                None,
            ),
        ),
        ("c170.rsk", alkane_file(170)),
        ("c100.rsk", alkane_file(100)),
    ];
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).expect("written");
    }
}

#[test]
fn isotope_labels_give_explicit_analysis_masses() {
    let mut frame = Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: START.to_vec(),
        isotopes: vec![0, 2, 0],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let masses = isotope_masses(&frame).expect("a labelled atom");
    assert!((masses[1] - 2.014101778).abs() < 1e-9, "deuterium");
    assert!((masses[0] - 15.999).abs() < 0.01 && (masses[2] - 1.008).abs() < 0.001);
    frame.masses_amu = masses;
    let settings = Settings {
        task: CalcTask::OptFreq,
        ..Settings::default()
    };
    let config = settings.config((0, 0), false, vec![]).unwrap();
    let job = job(&config, &frame, vec![]);
    assert_eq!(job.isotope_labels, [8000, 1002, 1000]);
    assert_eq!(job.masses.as_deref(), Some(frame.masses_amu.as_slice()));
    assert!(
        isotope_masses(&Frame {
            isotopes: vec![],
            ..frame
        })
        .is_none()
    );
}

#[test]
fn history_names_xtb_results_and_the_restored_model() {
    for (task, what) in [
        (CalcTask::Optimize, "geometry optimization"),
        (CalcTask::OptFreq, "optimization + frequencies"),
        (CalcTask::Energy, "energy"),
        (CalcTask::Frequencies, "frequencies"),
    ] {
        let (mut app, _) = water(task);
        let end = if task.optimizes() { &MOVED } else { &START };
        let mut report = if task.frequencies() {
            optfreq(&START, end)
        } else {
            optimization(&START, end)
        };
        if !task.optimizes() {
            report.steps = 0;
            report.path.clear();
            report.energies = vec![report.energy];
        }
        event(&mut app, Event::Done(Ok(Arc::new(report))));
        assert!(matches!(app.tab.xtb.outcome, Some(Outcome::Done { .. })));
        let result = app.tab.doc.science.results[0].result.clone();

        let _ = app.update(Message::Undo);
        assert_eq!(
            app.status,
            format!("Undid xTB {what} · 3D model back to the MMFF94s force-field model")
        );
        assert!(app.tab.doc.science.results.is_empty());

        let _ = app.update(Message::Redo);
        let source = if task.optimizes() {
            "GFN2-xTB optimized geometry"
        } else {
            "MMFF94s force-field model"
        };
        assert_eq!(
            app.status,
            format!("Redid xTB {what} · 3D model is the {source}")
        );
        assert!(Arc::ptr_eq(&result, &app.tab.doc.science.results[0].result));
    }

    let (mut app, _) = App::xtb_searched_water();
    let _ = app.update(Message::Undo);
    assert_eq!(
        app.status,
        "Undid xTB conformer search · 3D model back to the MMFF94s force-field model"
    );
    let _ = app.update(Message::Redo);
    assert_eq!(
        app.status,
        "Redid xTB conformer search · 3D model is the GFN2-xTB conformer 1"
    );
}

#[test]
fn history_names_attached_geometry_changes_and_leaves_view_edits_generic() {
    let (mut app, _) = water(CalcTask::Optimize);
    event(&mut app, optimized(&START, &MOVED));
    let result = app.tab.doc.science.results[0].result.clone();
    send(&mut app, Action::Palette(palette::Action::Step(0)));
    send(&mut app, Action::Palette(palette::Action::UseStep));
    assert_eq!(model(&app.tab.doc), f32s(&START));

    let _ = app.update(Message::Undo);
    assert_eq!(
        app.status,
        "Undid the 3D model change · now the GFN2-xTB optimized geometry"
    );
    assert_eq!(model(&app.tab.doc), f32s(&MOVED));
    let _ = app.update(Message::Redo);
    assert_eq!(
        app.status,
        "Redid the 3D model change · now the GFN2-xTB step 0"
    );
    assert!(Arc::ptr_eq(&result, &app.tab.doc.science.results[0].result));

    let before = app.tab.doc.clone();
    app.tab.doc.models[0].rotation = [0., 1., 0., 0.];
    app.changed(before);
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "History restored");
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "History restored");
}

#[test]
fn history_describes_pasting_a_calculation_as_a_drawing_edit() {
    let (mut source, _) = water(CalcTask::Optimize);
    event(&mut source, optimized(&START, &MOVED));

    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    app.tab.busy = false;
    assert!(app.append_pasted(&source.tab.doc));
    assert_eq!(app.tab.doc.science.results.len(), 1);

    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.atoms.is_empty());
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(app.status, "History restored");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert_eq!(app.status, "History restored");
}

#[test]
fn history_omits_the_model_clause_when_the_result_has_no_model() {
    let (mut app, _) = water(CalcTask::Energy);
    app.tab.doc.models.clear();
    event(&mut app, optimized(&START, &START));
    assert!(matches!(app.tab.xtb.outcome, Some(Outcome::Done { .. })));

    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undid xTB energy");
    let _ = app.update(Message::Redo);
    assert_eq!(app.status, "Redid xTB energy");
}

#[test]
fn mlip_electronic_toggle_stays_in_sync_between_predict_and_settings() {
    let (mut app, _) = App::new();
    assert!(app.appearance.mlip.electronic_properties);

    // Unchecking the Predict checkbox updates the shared preference directly.
    send(&mut app, Action::MlipElectronic(false));
    assert!(!app.appearance.mlip.electronic_properties);

    // Settings updates the exact same preference.
    let _ = app.update(Message::Settings(crate::app::settings_page::Action::Mlip(
        crate::app::mlip::Action::ElectronicProperties(true),
    )));
    assert!(app.appearance.mlip.electronic_properties);
}

/// Before the 3D model adds hydrogens, Setup counts the drawn heavy atoms,
/// so ethanol never reads "3 atoms" beside its 9-atom result.
#[test]
fn setup_counts_drawn_heavy_atoms_before_the_model() {
    let (mut app, _) = App::new();
    let [c1, c2, o] = [("C", 0.), ("C", 30.), ("O", 60.)]
        .map(|(element, x)| app.tab.doc.add_atom(element, Point::new(x, 0.)));
    app.tab.doc.add_bond(c1, c2, 1, "plain");
    app.tab.doc.add_bond(c2, o, 1, "plain");
    let setup = app.xtb_setup();
    assert_eq!(
        app.xtb_setup_subtitle(&setup),
        "GFN2\u{2011}xTB · 3 heavy atoms"
    );
}
