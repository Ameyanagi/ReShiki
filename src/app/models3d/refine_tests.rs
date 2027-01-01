//! Refinement policy and the two-stage generation lifecycle, with worker replies injected.
use super::super::xtb;
use super::*;
use reshiki::document::Point;
use reshiki::geometry::Point3;
use reshiki_xtb_jobs::{Failure as XtbFailure, run};

const START: [[f64; 3]; 4] = [
    [0., 0., 0.],
    [2.3, 0., 0.],
    [-1.15, 1.99, 0.],
    [-1.15, -1.99, 0.],
];
const REFINED: [[f64; 3]; 4] = [
    [0.01, 0.02, 0.03],
    [2.15, 0.04, 0.02],
    [-1.10, 1.84, -0.08],
    [-1.05, -1.88, 0.11],
];

/// A selected CeF3 whose unsupported force-field shape needs a rough start.
pub(in crate::app) fn cerium() -> (App, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let ce = app.tab.doc.add_atom("Ce", Point::default());
    for i in 0..3 {
        let angle = std::f32::consts::TAU * i as f32 / 3.;
        let f = app
            .tab
            .doc
            .add_atom("F", Point::new(42. * angle.cos(), 42. * angle.sin()));
        app.tab.doc.add_bond(ce, f, 1, "plain");
    }
    let atoms: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    app.tab.selected = atoms.clone();
    app.tab.saved = app.tab.doc.clone();
    (app, atoms)
}

fn show(app: &mut App) {
    let _ = app.update(Message::Models3d(Action::Show(Display::Both)));
}

fn generated(app: &mut App, positions: &[[f64; 3]], parents: Vec<usize>, spread: bool) {
    let job = app.tab.model_job.as_ref().expect("a generation");
    let result = Optimized {
        conformer: geometry::Conformer {
            positions: positions
                .iter()
                .map(|&[x, y, z]| Point3 { x, y, z })
                .collect(),
            original_atom_count: job.prepared.ids().len(),
            hydrogen_parents: parents,
        },
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: ForceField::Uff,
        diagnostics: vec![],
        approximations: spread
            .then(|| "Rough start for an xTB refinement: Ce ligands spread out".into())
            .into_iter()
            .collect(),
        ensemble: vec![],
    };
    let _ = app.update(Message::Models3d(Action::Generated(
        job.key,
        Ok(Arc::new(result)),
    )));
}

/// Complete only the geometry worker; refinement remains in flight.
pub(in crate::app) fn finish_cerium_generation(app: &mut App, spread: bool) -> Key {
    let job = app.tab.model_job.as_ref().expect("a rough generation");
    let key = job.key;
    assert!(job.rough.is_some());
    assert!(job.refining.is_none());
    generated(app, &START, vec![], spread);
    let job = app.tab.model_job.as_ref().expect("refinement in flight");
    assert_eq!(job.key, key, "both stages answer the same generation key");
    assert!(job.refining.is_some());
    assert!(
        app.tab.doc.models.is_empty(),
        "the rough start is not applied"
    );
    assert!(!app.error, "{}", app.status);
    key
}

fn start_refinement(app: &mut App) -> Key {
    show(app);
    finish_cerium_generation(app, true)
}

pub(in crate::app) fn report() -> run::Report {
    let mut computed = run::example_computed(-25., 2.);
    computed.method = reshiki_xtb_worker::protocol::Method::Gxtb;
    computed.settings.uhf = 1;
    computed.gradient = Some(vec![[0.; 3]; REFINED.len()]);
    run::Report {
        engine: run::example_engine(),
        computed,
        energy: -25.,
        converged: true,
        positions: REFINED.to_vec(),
        steps: 1,
        optimizers: vec![reshiki_optimize::Method::Internal],
        energies: vec![-24., -25.],
        path: [START.as_flattened(), REFINED.as_flattened()].concat(),
        evaluations: vec![],
    }
}

#[test]
fn an_optional_refinement_that_inverts_a_wedge_keeps_the_uff_model() {
    if !xtb::available() {
        return;
    }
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
    show(&mut app);
    let job = app.tab.model_job.as_ref().expect("a generation");
    let key = job.key;
    let ids = job.prepared.ids();
    let mut start: Vec<_> = ids
        .iter()
        .map(|&id| {
            if id == f {
                [0., 1., 0.8]
            } else if id == cl {
                [-1., -0.5, 0.]
            } else if id == br {
                [1., -0.5, 0.]
            } else {
                [0., 0., 0.]
            }
        })
        .collect();
    start.push([0., 0., -1.]);
    let parent = ids.iter().position(|&id| id == c).unwrap();
    generated(&mut app, &start, vec![parent], false);
    let mut result = report();
    result.positions = start.iter().map(|&[x, y, z]| [-x, y, z]).collect();
    refined(&mut app, key, Ok(Arc::new(result)));

    let [model] = app.tab.doc.models.as_slice() else {
        panic!("the UFF model is shown")
    };
    let positions: Vec<_> = model
        .atoms
        .iter()
        .map(|a| a.xyz)
        .chain(model.hydrogens.iter().map(|h| h.xyz))
        .collect();
    assert_eq!(
        positions,
        start
            .iter()
            .map(|xyz| xyz.map(|n| n as f32))
            .collect::<Vec<_>>()
    );
    assert!(
        app.status
            .ends_with(" · xTB refinement changed the stereochemistry; showing the UFF model"),
        "{}",
        app.status
    );
}

#[test]
fn unreadable_stereochemistry_blocks_refinement_only_when_drawn() {
    if !xtb::available() {
        return;
    }
    for wedged in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let kr = doc.add_atom("Kr", Point::default());
        let left = doc.add_atom("F", Point::new(-42., 0.));
        let right = doc.add_atom("F", Point::new(42., 0.));
        doc.add_bond(kr, left, 1, "plain");
        doc.add_bond(kr, right, 1, "plain");
        let mut positions = vec![[0., 0., 0.], [-2., 0., 0.], [2., 0., 0.]];
        if wedged {
            let fe = doc.add_atom("Fe", Point::new(84., 0.));
            let c = doc.add_atom("C", Point::new(126., 0.));
            doc.add_bond(right, fe, 5, "plain");
            doc.add_bond(fe, c, 1, "plain");
            positions.extend([[4., 0., 0.], [6., 0., 0.]]);
            for (element, xyz, display) in [
                ("F", [7., 0., 1.], "wedge"),
                ("Cl", [6.5, -1.5, -0.5], "plain"),
                ("Br", [6.5, 1.5, -0.5], "plain"),
            ] {
                let ligand = doc.add_atom(
                    element,
                    Point::new(xyz[0] as f32 * 21., xyz[1] as f32 * 21.),
                );
                doc.add_bond(c, ligand, 1, display);
                positions.push(xyz);
            }
        }
        assert!(reshiki::chemistry::document::prepare(doc).is_err());
        app.tab.selected = vec![kr];
        show(&mut app);
        let job = app.tab.model_job.as_ref().expect("a rough generation");
        assert!(job.rough.is_some());
        let key = job.key;
        generated(&mut app, &positions, vec![], false);
        refined(
            &mut app,
            key,
            Ok(Arc::new(run::Report {
                positions,
                ..report()
            })),
        );

        if wedged {
            assert!(app.tab.doc.models.is_empty());
            assert!(
                app.status.ends_with("could not check the stereochemistry."),
                "{}",
                app.status
            );
        } else {
            assert_eq!(app.tab.doc.models.len(), 1);
            assert!(
                app.status.contains("Refined with GFN2-xTB"),
                "{}",
                app.status
            );
        }
    }
}

#[test]
fn a_rough_refinement_with_a_short_reply_names_the_atom_and_applies_nothing() {
    if !xtb::available() {
        return;
    }
    let (mut app, atoms) = cerium();
    let key = start_refinement(&mut app);
    let mut result = report();
    assert!(result.positions.pop().is_some());
    refined(&mut app, key, Ok(Arc::new(result)));

    assert!(app.tab.doc.models.is_empty());
    assert_eq!(app.model_failure_atom(), atoms.first().copied());
    assert_eq!(
        app.status,
        "Can't build a starting 3D structure for Ce (cerium): g-xTB returned a different number of atoms."
    );
}

#[test]
fn a_drawn_alcohol_hydrogen_must_stay_with_oxygen_during_refinement() {
    if !xtb::available() {
        return;
    }
    let start = [
        [0., -1.4, 0.],
        [0., 0., 0.],
        [0.96, 0., 0.],
        [1.4, 1.9, 0.],
        [2.8, 0., 0.],
        [0., -1.8, 1.],
        [0., -1.8, -1.],
        [-0.92, -1.95, 0.],
        [2.8, -0.95, 0.],
        [3.1, 0.25, 0.9],
        [3.1, 0.25, -0.9],
    ];
    for (hydrogen_x, accepted) in [(1., true), (1.84, false)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let [c, o, h, fe, n] = ["C", "O", "H", "Fe", "N"].map(|element| {
            let [x, y, _] = start[doc.atoms.len()];
            doc.add_atom(element, Point::new(x as f32 * 28., y as f32 * 28.))
        });
        doc.add_bond(c, o, 1, "plain");
        doc.add_bond(o, h, 1, "plain");
        doc.add_bond(o, fe, 5, "plain");
        doc.add_bond(n, fe, 5, "plain");
        app.tab.selected = vec![fe];
        show(&mut app);
        let job = app.tab.model_job.as_ref().expect("a generation");
        let key = job.key;
        assert_eq!(job.prepared.ids(), [c, o, h, fe, n]);
        generated(&mut app, &start, vec![0, 0, 0, 4, 4, 4], false);
        let mut result = report();
        result.positions = start.to_vec();
        result.positions[2][0] = hydrogen_x;
        refined(&mut app, key, Ok(Arc::new(result)));

        let [model] = app.tab.doc.models.as_slice() else {
            panic!("the model should be shown: {}", app.status);
        };
        if accepted {
            assert!(
                app.status.contains("Refined with GFN2-xTB"),
                "{}",
                app.status
            );
            assert_eq!(model.atoms[2].xyz[0], hydrogen_x as f32);
        } else {
            assert!(
                app.status.contains("moved a hydrogen to another atom"),
                "{}",
                app.status
            );
            assert_eq!(model.atoms[2].xyz[0], start[2][0] as f32);
        }
    }
}

const WATER: [[f64; 3]; 3] = [[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]];

fn water() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.selected = vec![app.tab.doc.add_atom("O", Point::default())];
    show(&mut app);
    app
}

fn water_report() -> Arc<run::Report> {
    Arc::new(run::Report {
        positions: WATER.to_vec(),
        steps: 12,
        ..report()
    })
}

#[test]
fn regenerating_a_saved_uff_model_starts_refinement_again() {
    if !xtb::available() {
        return;
    }
    let mut app = water();
    let key = app
        .tab
        .model_job
        .as_ref()
        .expect("generation in flight")
        .key;
    generated(&mut app, &WATER, vec![0, 0], false);
    refined(&mut app, key, Ok(water_report()));
    let [model] = app.tab.doc.models.as_slice() else {
        panic!("one UFF model")
    };
    assert_eq!(model.force_field, models3d::ForceField::Uff);
    let before = app.tab.doc.clone();

    let _ = app.update(Message::Models3d(Action::Regenerate));
    assert_eq!(
        app.tab.model_job.as_ref().unwrap().force_field,
        ForceField::Uff
    );
    generated(&mut app, &WATER, vec![0, 0], false);
    assert!(
        app.tab
            .model_job
            .as_ref()
            .is_some_and(|job| job.refining.is_some())
    );
    assert_eq!(app.tab.doc, before);
}

#[test]
fn a_successful_refinement_appends_its_note_after_the_uff_fallback_caution() {
    if !xtb::available() {
        return;
    }
    let mut app = water();
    let key = app
        .tab
        .model_job
        .as_ref()
        .expect("generation in flight")
        .key;
    generated(&mut app, &WATER, vec![0, 0], false);
    refined(&mut app, key, Ok(water_report()));

    assert!(app.status.contains(" · UFF used: no MMFF94s parameters for this molecule · Refined with GFN2-xTB · 12 steps, "), "{}", app.status);
    assert!(app.status.ends_with(" s"), "{}", app.status);
}

#[test]
fn a_rough_start_that_was_not_spread_does_not_claim_spreading() {
    if !xtb::available() {
        return;
    }
    let (mut app, _) = cerium();
    show(&mut app);
    let key = finish_cerium_generation(&mut app, false);
    refined(&mut app, key, Ok(Arc::new(report())));

    assert!(app.status.contains("Refined with g-xTB"), "{}", app.status);
    assert!(!app.status.contains("ligands spread out"), "{}", app.status);
}

fn refined(app: &mut App, key: Key, result: Result<Arc<run::Report>, XtbFailure>) {
    let _ = app.update(Message::Models3d(Action::Refined(
        key,
        xtb::RunEvent::Done(result),
    )));
}

pub(super) fn fail_optional_refinement(app: &mut App, key: Key) {
    if xtb::available() {
        let job = app.tab.model_job.as_ref().expect("refinement in flight");
        assert!(job.refining.is_some());
        refined(
            app,
            key,
            Err(XtbFailure::Other("injected refinement failure".into())),
        );
        assert!(
            app.status
                .contains("xTB refinement failed: injected refinement failure")
        );
    }
}

#[test]
fn cerium_generation_admits_a_rough_source_without_recording_a_failure() {
    if !xtb::available() {
        return;
    }
    let (mut app, atoms) = cerium();
    let before = app.tab.doc.clone();
    show(&mut app);
    assert!(!app.error, "{}", app.status);
    assert!(app.tab.model_failure.is_none());
    assert_eq!(app.model_failure_atom(), None);
    let job = app.tab.model_job.as_ref().expect("a rough generation");
    assert!(job.rough.is_some());
    assert!(job.refining.is_none());
    assert!(job.prepared.check_generation().is_ok());
    assert_eq!(
        subtitle(Some(job), None),
        "Building a rough start · then g-xTB"
    );
    assert_eq!(
        app.status,
        "Ce (cerium) needs xTB: building a rough start, then refining with g-xTB…"
    );
    assert_eq!(job.prepared.ids(), atoms);
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.undo_frames().count(), 0);
}

#[test]
fn cerium_generated_reply_starts_refinement_with_the_same_key_and_no_model() {
    if !xtb::available() {
        return;
    }
    let (mut app, atoms) = cerium();
    let before = app.tab.doc.clone();
    let key = start_refinement(&mut app);
    assert!(app.status.starts_with("Refining the 3D start with g-xTB"));
    let _ = app.update(Message::Models3d(Action::Refined(
        key,
        xtb::RunEvent::Steps {
            first: 11,
            energies: vec![-24., -25.],
            positions: START.to_vec(),
        },
    )));
    let note = subtitle(app.tab.model_job.as_ref(), None);
    assert!(note.starts_with("Refining the 3D start with g-xTB · step 12 · "));
    assert!(
        app.status
            .starts_with("Refining the 3D start with g-xTB · step 12 · ")
    );
    assert!(app.status.ends_with(" · Esc cancels"));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, atoms);
    assert!(app.tab.model_failure.is_none());
    assert_eq!(app.tab.history.undo_frames().count(), 0);
}

#[test]
fn refined_cerium_positions_are_applied_in_one_undo_step_with_the_method_and_start() {
    if !xtb::available() {
        return;
    }
    let (mut app, atoms) = cerium();
    let before = app.tab.doc.clone();
    let key = start_refinement(&mut app);
    refined(&mut app, key, Ok(Arc::new(report())));
    assert!(app.tab.model_job.is_none());
    assert!(app.tab.model_failure.is_none());
    assert!(!app.error, "{}", app.status);
    assert!(app.status.contains("Refined with g-xTB"), "{}", app.status);
    assert!(
        app.status.contains("start: Ce ligands spread out"),
        "{}",
        app.status
    );
    let [model] = app.tab.doc.models.as_slice() else {
        panic!("one refined model");
    };
    assert_eq!(model.display, Display::Both);
    assert_eq!(
        model.atoms.iter().map(|atom| atom.xyz).collect::<Vec<_>>(),
        REFINED.map(|xyz| xyz.map(|value| value as f32))
    );
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn failed_cerium_refinement_records_the_named_atom_without_applying_the_rough_start() {
    if !xtb::available() {
        return;
    }
    let (mut app, atoms) = cerium();
    let before = app.tab.doc.clone();
    let key = start_refinement(&mut app);
    refined(
        &mut app,
        key,
        Err(XtbFailure::Other("injected refinement failure".into())),
    );
    assert!(app.tab.model_job.is_none());
    assert!(app.error);
    assert_eq!(app.model_failure_atom(), Some(atoms[0]));
    let failure = app.tab.model_failure.as_ref().expect("a current failure");
    assert_eq!(failure.molecule, atoms);
    assert_eq!(failure.message, app.status);
    assert_eq!(
        app.status,
        "Can't build a starting 3D structure for Ce (cerium): g-xTB stopped: injected refinement failure."
    );
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.undo_frames().count(), 0);
}

#[test]
fn canceling_refinement_discards_the_job_and_ignores_a_late_result() {
    if !xtb::available() {
        return;
    }
    let (mut app, atoms) = cerium();
    let before = app.tab.doc.clone();
    let key = start_refinement(&mut app);
    let _ = app.update(Message::Escape);
    assert!(app.tab.model_job.is_none());
    assert!(!app.error, "{}", app.status);
    assert!(app.tab.model_failure.is_none());
    assert_eq!(app.status, "3D model canceled · Drawing unchanged");
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.undo_frames().count(), 0);
    refined(&mut app, key, Ok(Arc::new(report())));
    assert_eq!(
        app.tab.doc, before,
        "a late result cannot apply after cancellation"
    );
    assert_eq!(app.tab.history.undo_frames().count(), 0);
}

#[test]
fn unconverged_and_rejected_optional_reports_save_the_desktop_build_notes() {
    let positions = [[0.01, -0.02, 0.03], [0.97, 0., 0.], [-0.23, 0.94, 0.]];
    for (positions, note) in [
        (
            positions.as_slice(),
            "Refined with GFN2-xTB · stopped after 3 steps, not converged",
        ),
        (
            &positions[..2],
            "xTB refinement returned a different number of atoms; showing the UFF model",
        ),
    ] {
        let mut app = water();
        let key = app.tab.model_job.as_ref().unwrap().key;
        generated(&mut app, &WATER, vec![0, 0], false);
        let mut result = report();
        result.positions = positions.to_vec();
        result.steps = 3;
        result.converged = false;
        refined(&mut app, key, Ok(Arc::new(result)));
        assert_eq!(
            app.tab.doc.models[0].notes,
            ["UFF used: no MMFF94s parameters for this molecule", note]
        );
    }
}

#[test]
fn ferrocene_drawn_with_j_hotkey_builds_3d_centroid_model_and_cancels_cleanly() {
    if !xtb::available() {
        return;
    }
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let fe = app.tab.doc.add_atom("Fe", Point::default());
    for _ in 0..2 {
        app.tab.doc = reshiki::hotkeys::atom_edit(&app.tab.doc, fe, "j", 42.)
            .expect("j hotkey")
            .expect("Cp added")
            .0;
    }
    assert_eq!(reshiki::science::drawn_state(&app.tab.doc, fe), (0, 1));
    app.tab.selected = vec![fe];
    app.tab.saved = app.tab.doc.clone();

    show(&mut app);
    assert!(!app.error, "{}", app.status);
    assert!(
        app.tab.seeded_model_job.is_some(),
        "centroid complex starts seeded refinement: {}",
        app.status
    );
    let job = app.tab.seeded_model_job.as_ref().expect("seeded job");
    let key = job.key;
    assert_eq!(app.pending(&[fe]), Some(Display::Both));

    // Esc cancels cleanly.
    let _ = app.update(Message::Escape);
    assert!(app.tab.seeded_model_job.is_none());
    assert_eq!(app.status, "3D model canceled · Drawing unchanged");

    // Re-trigger and inject a converged refinement report.
    show(&mut app);
    let job = app.tab.seeded_model_job.as_ref().expect("seeded job");
    let key2 = job.key;
    assert_ne!(key, key2);
    let seeded_positions = {
        let model = reshiki::geometry::coordination_start(&app.tab.doc, &[fe])
            .unwrap()
            .unwrap();
        model
            .atoms
            .iter()
            .map(|a| a.xyz.map(f64::from))
            .chain(model.hydrogens.iter().map(|h| h.xyz.map(f64::from)))
            .collect::<Vec<_>>()
    };
    let mut rep = report();
    rep.positions = seeded_positions;
    rep.computed.method = reshiki_xtb_worker::protocol::Method::Gfn2;
    rep.computed.settings.uhf = 0;
    let _ = app.update(Message::Models3d(Action::SeededRefined(
        key2,
        xtb::RunEvent::Done(Ok(Arc::new(rep))),
    )));
    assert!(app.tab.seeded_model_job.is_none());
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.models[0].atoms.len(), 11);
    assert_eq!(app.tab.doc.models[0].hydrogens.len(), 10);
}

#[test]
fn choose_refiner_uses_compatible_default_mlip_and_respects_charge_spin_and_fblock() {
    use crate::appearance::MlipLocalModel;
    use reshiki::qcdata::Frame;

    let tmp = tempfile::NamedTempFile::new().expect("temp weights");
    let path = tmp.path().to_string_lossy().into_owned();

    let make_frame = |numbers: Vec<u8>, charge: i32, multiplicity: u32| Frame {
        positions_angstrom: vec![[0.; 3]; numbers.len()],
        numbers,
        isotopes: vec![],
        masses_amu: vec![],
        charge,
        multiplicity,
        drawing_atoms: vec![],
    };

    let (mut app, _) = App::new();
    use reshiki::qcdata::XtbMethod;
    // Without MLIP weights installed, defaults to GFN2-xTB / g-xTB.
    let ferrocene = make_frame(vec![26, 6, 6, 1], 0, 1);
    assert_eq!(
        super::refine::choose_refiner(&app, &ferrocene).0,
        XtbMethod::Gfn2Xtb
    );

    // Install conservative OrbMol-v2 as ★ default.
    app.appearance.mlip.models.push(MlipLocalModel {
        id: "orbmol-v2-fp16".into(),
        name: "OrbMol-v2".into(),
        path: path.clone(),
        file_bytes: 1024,
        sha256: None,
        charge_spin_aware: true,
        compact_fp16: true,
        from_catalog: true,
    });
    app.appearance.mlip.default_model = Some("orbmol-v2-fp16".into());

    // Neutral closed-shell AND charged open-shell ferrocenium both use OrbMol-v2!
    let (m, open, label) = super::refine::choose_refiner(&app, &ferrocene);
    assert_eq!(m, XtbMethod::Mlip);
    assert!(open.is_some());
    assert_eq!(label, "OrbMol-v2");

    let ferrocenium = make_frame(vec![26, 6, 6, 1], 1, 2);
    assert_eq!(
        super::refine::choose_refiner(&app, &ferrocenium).0,
        XtbMethod::Mlip
    );

    // Lanthanides/actinides still route to g-xTB!
    let cef3 = make_frame(vec![58, 9, 9, 9], 0, 2);
    assert_eq!(
        super::refine::choose_refiner(&app, &cef3).0,
        XtbMethod::GXtb
    );

    // Direct (non-conservative) models are skipped for geometry refinement.
    app.appearance.mlip.models.clear();
    app.appearance.mlip.models.push(MlipLocalModel {
        id: "orbmol-v1-direct".into(),
        name: "OrbMol-v1 Direct".into(),
        path: path.clone(),
        file_bytes: 1024,
        sha256: None,
        charge_spin_aware: false,
        compact_fp16: true,
        from_catalog: true,
    });
    app.appearance.mlip.default_model = Some("orbmol-v1-direct".into());
    assert_eq!(
        super::refine::choose_refiner(&app, &ferrocene).0,
        XtbMethod::Gfn2Xtb
    );

    // Neutral-only Orb-v3 is used for neutral closed-shell, skipped for charged/open-shell.
    app.appearance.mlip.models.clear();
    app.appearance.mlip.models.push(MlipLocalModel {
        id: "orb-v3-conservative-omol".into(),
        name: "Orb-v3".into(),
        path,
        file_bytes: 1024,
        sha256: None,
        charge_spin_aware: false,
        compact_fp16: true,
        from_catalog: true,
    });
    app.appearance.mlip.default_model = Some("orb-v3-conservative-omol".into());
    assert_eq!(
        super::refine::choose_refiner(&app, &ferrocene).0,
        XtbMethod::Mlip
    );
    assert_eq!(
        super::refine::choose_refiner(&app, &ferrocenium).0,
        XtbMethod::Gfn2Xtb
    );
}

#[test]
fn seeded_frame_uses_new_seed_even_when_old_or_stale_model_exists() {
    use reshiki::geometry::coordination_start;

    // Build ferrocene with the `j` hotkey, generate an initial seed, mutate its
    // coordinates (and test both current and stale existing models), and verify
    // `seeded_frame` extracts the NEW seed's coordinates rather than the old one.
    let (mut app, _) = App::new();
    let fe = app.tab.doc.add_atom("Fe", Point::default());
    for _ in 0..2 {
        app.tab.doc = reshiki::hotkeys::atom_edit(&app.tab.doc, fe, "j", 42.)
            .expect("j hotkey")
            .expect("Cp added")
            .0;
    }

    let atoms: Vec<u64> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    let fresh_seed = coordination_start(&app.tab.doc, &atoms)
        .expect("coordination_start succeeds")
        .expect("ferrocene produces a seed");

    // 1. Existing CURRENT model with shifted coordinates.
    let mut old_current = fresh_seed.clone();
    for atom in &mut old_current.atoms {
        atom.xyz[0] += 50.0;
    }
    let mut doc_with_current = app.tab.doc.clone();
    doc_with_current.models.push(old_current);
    let frame = super::refine::seeded_frame(&doc_with_current, &fresh_seed)
        .expect("seeded_frame must succeed with existing current model");
    assert!(
        (frame.positions_angstrom[0][0] - f64::from(fresh_seed.atoms[0].xyz[0])).abs() < 1e-4,
        "seeded_frame picked the old model instead of the new seed"
    );

    // 2. Existing STALE model (changed baseline/atom set) must not cause launch to fail.
    let mut old_stale = fresh_seed.clone();
    old_stale.atoms.pop();
    let mut doc_with_stale = app.tab.doc.clone();
    doc_with_stale.models.push(old_stale);
    let frame_stale = super::refine::seeded_frame(&doc_with_stale, &fresh_seed)
        .expect("seeded_frame must succeed even when an older model is stale");
    assert_eq!(
        frame_stale.numbers.len(),
        fresh_seed.atoms.len() + fresh_seed.hydrogens.len()
    );
    assert!(
        (frame_stale.positions_angstrom[0][0] - f64::from(fresh_seed.atoms[0].xyz[0])).abs() < 1e-4
    );
}

#[test]
fn default_model_3d_method_controls_uff_skip_and_forced_refinement() {
    use crate::appearance::Model3dMethod;
    use reshiki::qcdata::XtbMethod;

    let ethane = || {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("C", Point::default());
        let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
        app.tab.doc.add_bond(a, b, 1, "plain");
        app.tab.selected = vec![a, b];
        app.tab.saved = app.tab.doc.clone();
        app
    };
    let finish_ethane = |app: &mut App, field: ForceField| {
        let job = app.tab.model_job.as_ref().expect("a generation");
        let result = Optimized {
            conformer: geometry::Conformer {
                positions: vec![
                    Point3 {
                        x: 0.,
                        y: 0.,
                        z: 0.,
                    },
                    Point3 {
                        x: 1.54,
                        y: 0.,
                        z: 0.,
                    },
                    Point3 {
                        x: -0.36,
                        y: 1.03,
                        z: 0.,
                    },
                    Point3 {
                        x: -0.36,
                        y: -0.51,
                        z: 0.89,
                    },
                    Point3 {
                        x: -0.36,
                        y: -0.51,
                        z: -0.89,
                    },
                    Point3 {
                        x: 1.90,
                        y: -1.03,
                        z: 0.,
                    },
                    Point3 {
                        x: 1.90,
                        y: 0.51,
                        z: -0.89,
                    },
                    Point3 {
                        x: 1.90,
                        y: 0.51,
                        z: 0.89,
                    },
                ],
                original_atom_count: 2,
                hydrogen_parents: vec![0, 0, 0, 1, 1, 1],
            },
            initial_energy: 1.,
            energy: 0.5,
            gradient: None,
            converged: true,
            iterations: 5,
            force_field: field,
            diagnostics: vec![],
            approximations: vec![],
            ensemble: vec![],
        };
        let _ = app.update(Message::Models3d(Action::Generated(
            job.key,
            Ok(Arc::new(result)),
        )));
    };

    // 1. Model3dMethod::Uff starts with UFF and applies directly without forcing refinement.
    let mut app = ethane();
    app.appearance.model_3d_method = Model3dMethod::Uff;
    show(&mut app);
    assert_eq!(
        app.tab.model_job.as_ref().unwrap().force_field,
        ForceField::Uff
    );
    finish_ethane(&mut app, ForceField::Uff);
    assert!(app.tab.model_job.is_none());
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(
        app.tab.doc.models[0].force_field,
        reshiki::models3d::ForceField::Uff
    );

    // 2. Model3dMethod::Gfn2Xtb / GXtb / GfnFf force refinement on an ordinary MMFF molecule.
    for (pref, expected) in [
        (Model3dMethod::GfnFf, XtbMethod::GfnFf),
        (Model3dMethod::Gfn2Xtb, XtbMethod::Gfn2Xtb),
        (Model3dMethod::GXtb, XtbMethod::GXtb),
    ] {
        let mut app = ethane();
        app.appearance.model_3d_method = pref;
        show(&mut app);
        finish_ethane(&mut app, ForceField::Mmff94s);
        let job = app
            .tab
            .model_job
            .as_ref()
            .expect("forced refinement should be in flight");
        let refining = job.refining.as_ref().expect("refining state");
        assert!(app.tab.doc.models.is_empty());
        assert_eq!(
            super::refine::choose_refiner(&app, refining.frame()).0,
            expected,
            "{pref:?}"
        );
    }

    // 3. Heavy elements (> Rn or lanthanides) automatically fall back to g-xTB even under GFN-FF / GFN2-xTB.
    let mut app = ethane();
    let ce_frame = reshiki::qcdata::Frame {
        numbers: vec![58, 9, 9, 9],
        positions_angstrom: START.to_vec(),
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 2,
        drawing_atoms: vec![None; 4],
    };
    for pref in [
        Model3dMethod::Auto,
        Model3dMethod::GfnFf,
        Model3dMethod::Gfn2Xtb,
        Model3dMethod::GXtb,
        Model3dMethod::Mlip,
    ] {
        app.appearance.model_3d_method = pref;
        assert_eq!(
            super::refine::choose_refiner(&app, &ce_frame).0,
            XtbMethod::GXtb,
            "{pref:?} on CeF3"
        );
    }
}
