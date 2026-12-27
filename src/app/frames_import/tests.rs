//! The import sheet for files of several frames: detection, the choice,
//! and the ensemble kept as a conformer result.
use super::*;
use reshiki::qcdata::Task as QcTask;
use std::path::Path;

/// Three water frames; the second is the lowest in energy (CREST style).
const CREST: &str = "3\n -5.06901\nO 0 0 0\nH 0.97 0 0\nH -0.30 0.90 0\n\
                     3\n -5.070176\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n\
                     3\n -5.065176\nO 0 0 0\nH 0.95 0.1 0\nH -0.20 0.95 0.1\n";

fn open(app: &mut App, name: &str, text: &str) {
    let path = PathBuf::from(name);
    let file = detect(&path, text.as_bytes()).expect("a file of several frames");
    let _ = app.file_prepared(Some((path, Ok(Prepared::Frames(Box::new(file))))));
}

fn send(app: &mut App, action: Action) {
    let _ = app.update(Message::FramesImport(action));
}

fn model(app: &App) -> Vec<[f32; 3]> {
    app.tab.doc.models[0].frame_positions()
}

async fn open_calculation(app: &mut App, fixture: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/qc")
        .join(fixture);
    let _ = app.update(Message::FilePrepared(super::super::files::read(path).await));
    assert!(!app.error, "{}", app.status);
}

async fn import_calculation(app: &mut App) {
    use iced::futures::StreamExt;

    let task = app.update(Message::FramesImport(Action::Import));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action
            && matches!(&message, Message::Tab(_, inner) if matches!(inner.as_ref(), Message::FilePrepared(_)))
        {
            let _ = app.update(message);
            assert!(!app.error, "{}", app.status);
            return;
        }
    }
    panic!("missing chosen calculation");
}

#[tokio::test]
async fn selection_reveals_the_picked_row_without_scrolling_on_overlay_or_keep() {
    use iced::advanced::widget::{Id, operation};
    use iced::futures::StreamExt;

    struct Row;
    impl operation::Focusable for Row {
        fn is_focused(&self) -> bool {
            false
        }
        fn focus(&mut self) {
            panic!("revealing the row stole focus")
        }
        fn unfocus(&mut self) {
            panic!("revealing the row removed focus")
        }
    }

    async fn reveals(task: Task<Message>, index: usize) -> bool {
        let id = Id::from(format!("frames-row-{index}"));
        if let Some(mut stream) = iced_runtime::task::into_stream(task) {
            while let Some(action) = stream.next().await {
                if let iced_runtime::Action::Widget(mut operation) = action {
                    operation.focusable(Some(&id), iced::Rectangle::default(), &mut Row);
                    if let operation::Outcome::Chain(mut reveal) = operation.finish() {
                        reveal.focusable(Some(&id), iced::Rectangle::default(), &mut Row);
                        return true;
                    }
                }
            }
        }
        false
    }

    let mut app = App::new().0;
    let path = PathBuf::from("trajectory.xyz");
    let file = detect(&path, CREST.repeat(8).as_bytes()).unwrap();
    let start = app.file_prepared(Some((
        path.clone(),
        Ok(Prepared::Frames(Box::new(file.clone()))),
    )));
    assert!(reveals(start, 23).await);
    let choose = |choice| Action::Choose(choice);
    for (action, row) in [
        (choose(Choice::First), 0),
        (choose(Choice::Last), 23),
        (Action::Move(-1), 22),
        (choose(Choice::Lowest), 1),
        (choose(Choice::Frame(19)), 19),
    ] {
        let task = app.frames_import_action(action);
        assert_eq!(app.frames_import.as_ref().unwrap().index(), row);
        assert!(reveals(task, row).await);
    }
    for action in [Action::Overlay(true), Action::Keep(true)] {
        assert!(!reveals(app.frames_import_action(action), 19).await);
    }
    app.frames_queue.push_back((path, file));
    let _ = app.frames_import_action(Action::Close);
    assert!(reveals(app.frames_import_action(Action::Next), 23).await);
}

#[test]
fn repeated_geometries_share_results_but_keep_their_own_energies() {
    let source = include_bytes!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    let mut file = qcread::read("opt.log", source).unwrap();
    let job = &mut file.jobs[0];
    let mut first = job.result_step().unwrap().clone();
    first.energy_hartree = Some(-383.);
    let mut repeated = first.clone();
    repeated.energy_hartree = None;
    let mut independent = first.clone();
    independent.energy_hartree = Some(-382.);
    let mut other = first.clone();
    other.frame.positions_angstrom[0][0] += 0.1;
    other.energy_hartree = None;
    job.steps = vec![other, first, repeated, independent];

    let rows = JobRows::new(job);
    assert!(rows.has_results);
    assert_eq!(rows.preferred, Some(1));
    assert_eq!(rows.result_rows, [1, 2, 3]);
    assert_eq!(rows.energies, [None, Some(-383.), Some(-383.), Some(-382.)]);
    assert!(rows.complete.is_none());
    assert!(!rows.has_results_at(0));
    assert!(rows.has_results_at(2));
    let labels = job_step_options(&rows);
    assert!(labels[3].label.contains("Results"));
    assert!(!labels[1].label.contains("Results"));

    job.separate_reference = true;
    let separate = JobRows::new(job);
    assert!(separate.has_results);
    assert!(separate.result_rows.is_empty());
    assert_eq!(separate.energies.len(), 3);
}

#[tokio::test]
async fn gaussian_job_rows_choose_the_molecule_and_its_results() {
    use crate::app::xtb::{View, headline, method_line};
    use reshiki::models3d::Display;

    let (mut app, _) = App::new();
    open_calculation(&mut app, "pymatgen/CH2O_CO2.log").await;
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(
        dialog.file.subtitle(),
        "CH2O_CO2.log · Gaussian 09 · 3 jobs"
    );
    assert_eq!(dialog.index(), 2);
    assert!(dialog.add_2d && !dialog.keep && !dialog.include_results);
    let rows = &dialog.file.rows;
    assert_eq!(
        rows.iter()
            .map(|row| row.cells[1].as_str())
            .collect::<Vec<_>>(),
        ["CH₂O", "CO₂", "CO₂"]
    );
    assert_eq!(
        rows[0].cells,
        [
            "1",
            "CH₂O",
            "Frequencies · RB3LYP/6-31G",
            "Normal termination",
            "−114.461136600"
        ]
    );
    assert!(rows[1].cells[2].starts_with("Optimization"));
    assert!(rows[2].cells[2].starts_with("Frequencies"));
    assert_eq!(dialog.preview.as_ref().unwrap().borrow().atoms.len(), 3);

    send(&mut app, Action::Move(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 1);
    assert!(!dialog.include_results);
    send(&mut app, Action::Choose(Choice::Frame(0)));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert_eq!(dialog.preview.as_ref().unwrap().borrow().atoms.len(), 4);
    send(&mut app, Action::IncludeResults(true));
    assert!(app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    let doc = &app.tab.doc;
    assert_eq!(doc.models[0].display, Display::Both);
    assert_eq!(doc.atoms.len(), 2);
    assert_eq!(doc.bonds.len(), 1);
    assert_eq!(doc.models[0].hydrogens.len(), 2);
    assert!(doc.atoms.iter().all(|atom| atom.depth.abs() < 1e-5));
    let [stored] = doc.science.results.as_slice() else {
        panic!("{}", app.status);
    };
    let frame = doc.science.frame(&stored.result.frame).unwrap();
    assert_eq!(frame.numbers.len(), 4);
    assert_eq!(
        model(&app),
        frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|v| v as f32))
            .collect::<Vec<_>>()
    );
    assert_eq!(stored.result.energy_hartree, Some(-114.4611366));
    assert_eq!(
        stored
            .result
            .vibrations
            .as_ref()
            .unwrap()
            .frequencies_cm1
            .len(),
        6
    );
    let views = View::available(&stored.result);
    assert!(views.contains(&View::Vibrations) && views.contains(&View::Orbitals));
    assert_eq!(
        method_line(&stored.result, frame),
        // Copy table and Export keep the electronic state.
        "Gaussian 09 · RB3LYP/6-31G · from CH2O_CO2.log · charge 0 · multiplicity 1"
    );
    // The headline names the program and file too, never just "imported".
    assert_eq!(
        headline(&stored.result, frame),
        "Frequencies · Gaussian 09 · RB3LYP/6-31G · from CH2O_CO2.log · neutral singlet"
    );
    assert!(app.xtb_inspector_palette().is_some());
    assert!(
        app.status
            .starts_with("Job 1 of 3 opened · CH₂O · Frequencies · results at the right"),
        "{}",
        app.status
    );

    // Default import of the final frequencies job retains only its geometry.
    open_calculation(&mut app, "pymatgen/CH2O_CO2.log").await;
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );

    // Explicit opt-in opens the frequencies job with its results and honors Add 2D.
    open_calculation(&mut app, "pymatgen/CH2O_CO2.log").await;
    send(&mut app, Action::IncludeResults(true));
    send(&mut app, Action::Add2d(false));
    import_calculation(&mut app).await;
    assert_eq!(app.tab.doc.models[0].display, Display::ThreeD);
    assert_eq!(app.tab.doc.atoms.len(), 3);
    assert!(app.tab.doc.science.results[0].result.vibrations.is_some());
    assert!(app.xtb_inspector_palette().is_some());
    assert!(
        app.status
            .starts_with("Job 3 of 3 opened · CO₂ · Frequencies · results at the right"),
        "{}",
        app.status
    );

    // Selecting the multi-step optimization job defaults to its final geometry only;
    // opting into results attaches that job's optimization results.
    open_calculation(&mut app, "pymatgen/CH2O_CO2.log").await;
    send(&mut app, Action::Choose(Choice::Frame(1)));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );

    open_calculation(&mut app, "pymatgen/CH2O_CO2.log").await;
    send(&mut app, Action::Choose(Choice::Frame(1)));
    send(&mut app, Action::IncludeResults(true));
    assert!(app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert!(app.xtb_inspector_palette().is_some());
}

#[tokio::test]
async fn gaussian_optimization_opens_at_the_chosen_step() {
    let (mut app, _) = App::new();
    open_calculation(&mut app, "cclib/g16_dvb_gopt.out").await;
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(
        dialog.file.subtitle(),
        "g16_dvb_gopt.out · Gaussian 16 · 6 steps"
    );
    assert_eq!(dialog.file.layout(), Some(Layout::Line));
    assert_eq!(dialog.choice, Choice::Last);
    assert_eq!(dialog.index(), 5);
    assert!(!dialog.keep && !dialog.include_results && dialog.add_2d);
    let steps = dialog.file.steps();
    let last = &steps[5];
    assert_eq!(eh(dialog.file.rows[0].energies[5], true), "−382.308266602");
    let (input, final_frame) = (steps[0].frame.hash(), last.frame.hash());

    // By default an optimization opens its final complete geometry only,
    // without attaching results or source text.
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], [0.269445, 1.410118, 0.]);
    let doc = &app.tab.doc;
    assert!(doc.science.results.is_empty());
    assert_eq!(doc.science.frames.len(), 1);
    assert_eq!(doc.science.frames[0].hash(), final_frame);
    assert!(doc.annotations.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.starts_with("Last of 6 geometries opened"),
        "{}",
        app.status
    );
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );
    let saved = String::from_utf8(doc.file_json().unwrap()).unwrap();
    for forbidden in [
        "g16_dvb_gopt.out",
        "Gaussian",
        "RB3LYP",
        "SCF Done",
        "Normal termination",
        "provenance",
        "trajectory",
    ] {
        assert!(
            !saved.contains(forbidden),
            "unexpected {forbidden} in {saved}"
        );
    }

    // Explicitly opting into calculation results attaches the optimization science.
    open_calculation(&mut app, "cclib/g16_dvb_gopt.out").await;
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.index(), 5);
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], [0.269445, 1.410118, 0.]);
    let science = &app.tab.doc.science;
    let [stored] = science.results.as_slice() else {
        panic!("{}", app.status);
    };
    assert_eq!(stored.result.input_frame, Some(input));
    assert!(science.frame(&input).is_some());
    assert_eq!(stored.result.frame, final_frame);
    assert_eq!(stored.result.energy_hartree, Some(-382.3082666));
    assert!(stored.result.orbitals.is_some());
    assert!(app.xtb_inspector_palette().is_some());

    // Picking a non-result step opens geometry only; opting into results jumps to the
    // result step, and picking the non-result step again clears the opt-in.
    open_calculation(&mut app, "cclib/g16_dvb_gopt.out").await;
    send(&mut app, Action::Choose(Choice::First));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.index(), 5);
    send(&mut app, Action::Choose(Choice::First));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], [1.205666, 0.676891, 0.]);
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.starts_with("Step 1 of 6 opened"),
        "{}",
        app.status
    );
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );
}

#[tokio::test]
async fn geometry_only_molden_steps_open_without_calculation_results() {
    let (mut app, _) = App::new();
    let molden = b"[Molden Format]\n[GEOMETRIES] XYZ\n\
                   2\nfirst\nH 0 0 0\nH 0 0 0.74\n\
                   2\nlast\nH 0 0 0\nH 0 0 0.75\n";
    for (choice, distance) in [(Choice::First, 0.74), (Choice::Last, 0.75)] {
        let opened =
            super::super::files::prepare_contents("hydrogen.molden".into(), Ok(molden.to_vec()))
                .await;
        let _ = app.update(Message::FilePrepared(opened));
        let dialog = app.frames_import.as_ref().unwrap();
        assert_eq!(dialog.file.steps().len(), 2);
        assert_eq!(dialog.file.result_step_index(), None);
        assert!(!dialog.include_results);
        send(&mut app, Action::IncludeResults(true));
        assert!(!app.frames_import.as_ref().unwrap().include_results);

        send(&mut app, Action::Choose(choice));
        import_calculation(&mut app).await;
        assert_eq!(model(&app), [[0., 0., 0.], [0., 0., distance]]);
        assert!(app.tab.doc.science.results.is_empty());
        assert_eq!(app.tab.doc.science.frames.len(), 1);
        assert!(app.xtb_inspector_palette().is_none());
        assert!(
            app.status.contains("without calculated results"),
            "{}",
            app.status
        );
        assert!(!app.status.contains("Reopen and choose"), "{}", app.status);
    }
}

#[tokio::test]
async fn interrupted_gaussian_optimization_defaults_to_final_geometry_and_opts_into_results() {
    use reshiki::models3d::Display;

    let text = include_str!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    // Use the same cut before the fourth geometry's SCF as the Gaussian reader test.
    let (truncated, _) = text
        .split_once(" SCF Done:  E(RB3LYP) =  -382.308265702")
        .unwrap();
    let (mut app, _) = App::new();
    let path = PathBuf::from("interrupted.log");
    let open = |contents: &str| {
        super::super::files::prepare_contents(path.clone(), Ok(contents.as_bytes().to_vec()))
    };
    let preview_xyz =
        |dialog: &Dialog| dialog.preview.as_ref().unwrap().borrow().models[0].atoms[0].xyz;

    // Single-job interrupted optimization defaults to the final complete geometry only.
    let _ = app.update(Message::FilePrepared(open(truncated).await));
    let dialog = app.frames_import.as_ref().unwrap();
    let steps = dialog.file.steps();
    assert_eq!(steps.len(), 4);
    assert_eq!(dialog.choice, Choice::Last);
    assert_eq!(dialog.index(), 3);
    assert!(!dialog.include_results);
    let result_step = dialog.file.result_step_index();
    assert_eq!(result_step, Some(2));
    assert!(step_comment(&steps[2], result_step == Some(2)).starts_with("Results"));
    assert!(!step_comment(&steps[3], result_step == Some(3)).starts_with("Results"));
    assert!(dialog.results_note().contains("step 3"));
    let bound = steps[2].frame.hash();
    let final_hash = steps[3].frame.hash();
    let evaluated = steps[2].frame.positions_angstrom[0].map(|x| x as f32);
    let unevaluated = steps[3].frame.positions_angstrom[0].map(|x| x as f32);
    assert_ne!(evaluated, unevaluated);
    assert_eq!(preview_xyz(dialog), unevaluated);
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], unevaluated);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(app.tab.doc.science.frames.len(), 1);
    assert_eq!(app.tab.doc.science.frames[0].hash(), final_hash);
    assert!(app.tab.doc.annotations.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.starts_with("Last of 4 geometries opened"),
        "{}",
        app.status
    );
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );

    // Explicitly opting into calculation results selects and previews the earlier
    // geometry that has them, honoring Add 2D structure in both states.
    for (add_2d, display) in [(true, Display::Both), (false, Display::ThreeD)] {
        let _ = app.update(Message::FilePrepared(open(truncated).await));
        send(&mut app, Action::IncludeResults(true));
        let dialog = app.frames_import.as_ref().unwrap();
        assert!(dialog.include_results);
        assert_eq!(dialog.choice, Choice::Frame(2));
        assert_eq!(preview_xyz(dialog), evaluated);
        send(&mut app, Action::IncludeResults(false));
        let dialog = app.frames_import.as_ref().unwrap();
        assert_eq!(dialog.choice, Choice::Last);
        assert_eq!(preview_xyz(dialog), unevaluated);
        send(&mut app, Action::IncludeResults(true));
        // Switching back to the final unevaluated step turns results back off.
        send(&mut app, Action::Choose(Choice::Last));
        let dialog = app.frames_import.as_ref().unwrap();
        assert!(!dialog.include_results);
        assert_eq!(preview_xyz(dialog), unevaluated);
        send(&mut app, Action::IncludeResults(true));
        send(&mut app, Action::Add2d(add_2d));
        import_calculation(&mut app).await;
        assert_eq!(model(&app)[0], evaluated);
        assert_eq!(app.tab.doc.models[0].display, display);
        assert_eq!(app.tab.doc.science.results[0].result.frame, bound);
        assert!(app.xtb_inspector_palette().is_some());
    }

    // Multi-job linked file: every job defaults to geometry only, and job 2
    // (interrupted optimization) opts into results at the earlier evaluated geometry.
    let water = include_str!("../../../tests/fixtures/qc/cclib/g16_water_mp2.log");
    let linked = format!("{water}\n{truncated}");
    let _ = app.update(Message::FilePrepared(open(&linked).await));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.file.job_rows());
    assert_eq!(dialog.index(), 0);
    assert!(!dialog.include_results);
    send(&mut app, Action::Choose(Choice::Frame(1)));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert_eq!(preview_xyz(dialog), unevaluated);
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], unevaluated);
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.xtb_inspector_palette().is_none());

    for (add_2d, display) in [(true, Display::Both), (false, Display::ThreeD)] {
        let _ = app.update(Message::FilePrepared(open(&linked).await));
        send(&mut app, Action::Choose(Choice::Frame(1)));
        send(&mut app, Action::IncludeResults(true));
        let dialog = app.frames_import.as_ref().unwrap();
        assert!(dialog.include_results);
        assert_eq!(preview_xyz(dialog), evaluated);
        send(&mut app, Action::IncludeResults(false));
        assert_eq!(
            preview_xyz(app.frames_import.as_ref().unwrap()),
            unevaluated
        );
        send(&mut app, Action::IncludeResults(true));
        send(&mut app, Action::Add2d(add_2d));
        import_calculation(&mut app).await;
        assert_eq!(model(&app)[0], evaluated);
        assert_eq!(app.tab.doc.models[0].display, display);
        assert_eq!(app.tab.doc.science.results[0].result.frame, bound);
        assert!(app.xtb_inspector_palette().is_some());
    }
}

#[test]
fn only_several_frames_of_one_molecule_ask() {
    assert!(detect(Path::new("w.xyz"), CREST.as_bytes()).is_some());
    let one = CREST.split_inclusive('\n').take(5).collect::<String>();
    assert!(detect(Path::new("w.xyz"), one.as_bytes()).is_none());
    let mixed = format!("{CREST}2\n\nH 0 0 0\nH 0.74 0 0\n");
    assert!(detect(Path::new("w.xyz"), mixed.as_bytes()).is_none());
    // Other formats open as before.
    assert!(detect(Path::new("w.cif"), CREST.as_bytes()).is_none());
}

#[test]
fn the_lowest_frame_opens_with_the_ensemble_kept() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    open(&mut app, "crest_conformers.xyz", CREST);
    let dialog = app.frames_import.as_ref().expect("the sheet asks");
    // Not sorted by energy: an ordered trajectory, which opens its last frame.
    assert_eq!(dialog.file.layout(), Some(Layout::Line));
    assert_eq!(dialog.choice, Choice::Last);
    assert!(!dialog.keep);
    send(&mut app, Action::Choose(Choice::Lowest));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 1);

    send(&mut app, Action::Keep(true));
    send(&mut app, Action::Import);
    assert!(app.frames_import.is_none());
    assert_eq!(
        model(&app),
        [[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]],
        "the 3D model is the lowest frame: {}",
        app.status
    );
    let stored = &app.tab.doc.science.results;
    assert_eq!(stored.len(), 1, "{}", app.status);
    let result = &stored[0].result;
    assert_eq!(result.task, QcTask::Conformers);
    let path = result.trajectory.as_ref().unwrap();
    assert_eq!(path.energies_hartree, [-5.070176, -5.06901, -5.065176]);
    assert!(matches!(
        &result.provenance.source,
        Source::Imported { file_name, .. } if file_name == "crest_conformers.xyz"
    ));
    assert!(
        app.status
            .contains("Frame 2 of 3 opened · 3 kept as an ensemble"),
        "{}",
        app.status
    );
}

/// A water dimer's frames are kept whole: the ensemble is the complex.
#[test]
fn a_complexs_frames_are_kept_as_an_ensemble() {
    let frame = |energy: &str, x: f32| {
        format!(
            "6\n {energy}\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n\
             O {x} 0 0\nH {} 0 0\nH {} 0.93 0\n",
            x + 0.96,
            x - 0.24
        )
    };
    let dimer = [
        frame("-10.14102", 2.9),
        frame("-10.15230", 2.95),
        frame("-10.13001", 3.),
    ]
    .concat();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    open(&mut app, "dimer.xyz", &dimer);
    send(&mut app, Action::Choose(Choice::Lowest));
    send(&mut app, Action::Keep(true));
    send(&mut app, Action::Import);
    assert!(
        app.status
            .contains("Frame 2 of 3 opened · 3 kept as an ensemble"),
        "{}",
        app.status
    );
    let result = &app.tab.doc.science.results[0].result;
    let path = result.trajectory.as_ref().unwrap();
    assert_eq!(path.numbers, [8, 1, 1, 8, 1, 1]);
    assert_eq!(path.energies_hartree, [-10.1523, -10.14102, -10.13001]);
}

#[test]
fn hydrogens_on_metals_bridges_and_isotopes_stay_explicit() {
    for (xyz, isotope, link_count, folded_count) in [
        ("2\n\nFe 0 0 0\nH 1.6 0 0\n", 0, 1, 0),
        ("3\n\nB -1.2 0 0\nH 0 0 0\nB 1.2 0 0\n", 0, 2, 0),
        ("3\n\nO 0 0 0\nH 0.97 0 0\nH -0.3 0.92 0\n", 2, 1, 1),
    ] {
        let file = qcread::read("hydrogen.xyz", xyz.as_bytes()).unwrap();
        let mut frame = file.jobs[0].steps[0].frame.clone();
        frame.isotopes = vec![0; frame.numbers.len()];
        frame.isotopes[1] = isotope;
        let (mut doc, _) = drawing(&frame).unwrap();
        let hydrogen = doc.atoms[1].id;
        fold_calculation_hydrogens(&mut doc, &frame);
        assert_eq!(doc.atom(hydrogen).unwrap().isotope, u32::from(isotope));
        assert_eq!(
            doc.bonds
                .iter()
                .filter(|b| b.a == hydrogen || b.b == hydrogen)
                .count(),
            link_count
        );
        assert_eq!(doc.models[0].hydrogens.len(), folded_count);
        assert_eq!(doc.models[0].frame_sources()[1], Some(hydrogen));
        doc.validate().unwrap();
    }
}

#[test]
fn haptic_cluster_folds_only_methyl_hydrogens_and_keeps_the_source_frame() {
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let (mut frame, _) = qcread::read_xyz_geometry(xyz).unwrap();
    frame.isotopes = vec![0; frame.numbers.len()];
    frame.isotopes[52] = 2;
    let (mut doc, _) = drawing(&frame).unwrap();
    let sources = doc.models[0].frame_sources();
    let ids: Vec<_> = sources.iter().flatten().copied().collect();
    let baseline = reshiki::science::baseline(&doc, &ids);
    doc.science.frames.push(std::sync::Arc::new(frame.clone()));
    for (id, baseline) in [(1, baseline.clone()), (2, format!("{baseline}/stale"))] {
        doc.science.attachments.push(reshiki::science::Attachment {
            id,
            frame: frame.hash(),
            atoms: sources.clone(),
            baseline,
        });
    }
    fold_calculation_hydrogens(&mut doc, &frame);
    assert_eq!(doc.atoms.len(), 28, "26 real atoms and two haptic anchors");
    assert_eq!(doc.models[0].atoms.len(), 26);
    assert_eq!(doc.models[0].hydrogens.len(), 30);
    assert_eq!(
        doc.science.attachments[0].freshness(&doc),
        reshiki::science::Freshness::Current
    );
    assert_eq!(
        doc.science.attachments[1].freshness(&doc),
        reshiki::science::Freshness::Stale
    );
    assert_eq!(
        doc.science.attachments[0].atoms,
        doc.models[0].frame_sources()
    );
    assert_eq!(doc.science.frames[0].hash(), frame.hash());
    for (index, source) in sources.iter().enumerate().skip(52).take(4) {
        let id = source.unwrap();
        assert_eq!(doc.models[0].frame_sources()[index], Some(id));
        assert_eq!(
            doc.bonds.iter().filter(|b| b.a == id || b.b == id).count(),
            2
        );
    }
    assert_eq!(doc.atom(sources[52].unwrap()).unwrap().isotope, 2);
    assert_eq!(
        doc.atoms.iter().filter(|a| a.attachment.is_some()).count(),
        2
    );
    let launch = reshiki::science::launch(&doc, sources[0].unwrap(), 0, 1).unwrap();
    assert_eq!(launch.frame.numbers, frame.numbers);
    assert_eq!(launch.frame.isotopes, frame.isotopes);
    assert!(
        launch
            .frame
            .positions_angstrom
            .iter()
            .zip(&frame.positions_angstrom)
            .all(|(a, b)| a.map(|x| x as f32) == b.map(|x| x as f32))
    );
    doc.validate().unwrap();
}

#[test]
fn selected_model_hydrogen_folding_preserves_boundary_bonds_and_other_objects() {
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let (frame, _) = qcread::read_xyz_geometry(xyz).unwrap();
    let (mut doc, _) = drawing(&frame).unwrap();
    let source = doc.models[0].frame_sources()[7].unwrap();
    let outside = doc.add_atom("O", reshiki::document::Point::new(500., 0.));
    doc.add_bond(source, outside, 1, "plain");
    let boundary = doc.bonds.last().unwrap().clone();
    let other = doc.atom(outside).unwrap().clone();
    fold_model_hydrogens(&mut doc, 0, &frame);
    assert_eq!(doc.models[0].hydrogens.len(), 30);
    assert_eq!(doc.atom(outside), Some(&other));
    assert_eq!(doc.bonds.last(), Some(&boundary));
    assert!(doc.atom(source).is_some());
    doc.validate().unwrap();
}

#[test]
fn hydrogen_folding_keeps_the_model_mapping_when_a_drawing_references_a_hydrogen() {
    let (frame, _) =
        qcread::read_xyz_geometry("3\nwater\nO 0 0 0\nH 0.97 0 0\nH -0.24 0.93 0\n").unwrap();
    let (original, _) = drawing(&frame).unwrap();
    let oxygen = original.atoms[0].id;
    let hydrogen = original.atoms[1].id;
    let mut with_centroid = original.clone();
    reshiki::attachments::add(
        &mut with_centroid,
        &[oxygen, hydrogen],
        reshiki::attachments::Kind::MultiCenter,
    )
    .unwrap();
    let mut with_bond = original;
    let outside = with_bond.add_atom("Ru", reshiki::document::Point::new(100., 0.));
    with_bond.add_bond(outside, hydrogen, 1, "plain");

    for mut doc in [with_centroid, with_bond] {
        let before = doc.clone();
        fold_calculation_hydrogens(&mut doc, &frame);
        assert_eq!(doc, before);
        doc.validate().unwrap();
    }
}

#[test]
fn ensemble_uses_file_order_with_folded_hydrogens() {
    let text = "3\n -5.100000\nH 0.97 0 0\nO 0 0 0\nH -0.30 0.90 0\n\
                3\n -5.000000\nH 0.96 0 0\nO 0 0 0\nH -0.24 0.93 0\n";
    let file = detect(Path::new("water.xyz"), text.as_bytes()).unwrap();
    let chosen = &file.steps()[1].frame;
    let (mut doc, _) = drawing(chosen).unwrap();
    fold_calculation_hydrogens(&mut doc, chosen);
    let oxygen = doc.atoms[0].id;
    assert_eq!(doc.models[0].frame_sources(), [None, Some(oxygen), None]);

    assert_eq!(ensemble(&mut doc, &file, 1).unwrap(), 2);
    let stored = &doc.science.results[0];
    let attachment = doc.science.attachment(stored.attachment).unwrap();
    let lowest = &file.steps()[0].frame;
    assert_eq!(attachment.atoms, [None, Some(oxygen), None]);
    assert_eq!(attachment.frame, chosen.hash());
    assert_eq!(stored.result.frame, lowest.hash());
    let trajectory = stored.result.trajectory.as_ref().unwrap();
    assert_eq!(trajectory.numbers, [1, 8, 1]);
    assert_eq!(
        &trajectory.positions_angstrom[..9],
        lowest.positions_angstrom.as_flattened()
    );
    let (attachment, frame) = (stored.attachment, stored.result.frame);
    reshiki::science::apply_geometry(&mut doc, attachment, &frame).unwrap();
    assert_eq!(doc.models[0].atoms[0].xyz, [0., 0., 0.]);
    assert_eq!(doc.models[0].hydrogens[0].xyz, [0.97, 0., 0.]);
}

#[test]
fn picking_moves_and_frames_without_energies_cannot_be_kept() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let plain = CREST
        .replace(" -5.06901", "first")
        .replace(" -5.070176", "second")
        .replace(" -5.065176", "third");
    open(&mut app, "md.xyz", &plain);
    let dialog = app.frames_import.as_ref().unwrap();
    // Without energies the last frame of a trajectory opens.
    assert_eq!(dialog.choice, Choice::Last);
    send(&mut app, Action::Choose(Choice::Lowest));
    send(&mut app, Action::Keep(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!((dialog.choice, dialog.keep), (Choice::Last, false));

    send(&mut app, Action::Move(-1));
    assert_eq!(app.frames_import.as_ref().unwrap().index(), 1);
    send(&mut app, Action::Move(-5));
    assert_eq!(app.frames_import.as_ref().unwrap().index(), 0);
    send(&mut app, Action::Import);
    assert_eq!(model(&app)[1], [0.97, 0., 0.]);
    assert!(app.tab.doc.science.results.is_empty());

    open(&mut app, "md.xyz", &plain);
    send(&mut app, Action::Close);
    assert!(app.frames_import.is_none());
}

#[test]
fn records_split_on_their_delimiters() {
    let text = "a\nM  END\n$$$$\n\nb\nM  END\n$$$$\nc\nM  END\n";
    let record = |i| crate::app::import::sd_records(text).nth(i);
    assert_eq!(record(0), Some("a\nM  END\n$$$$\n"));
    assert_eq!(record(1), Some("\nb\nM  END\n$$$$\n"));
    assert_eq!(record(2), Some("c\nM  END\n"));
    assert_eq!(record(3), None);
    let text = "α\r\nM  END\r\n$$$$ note\r\nβ\r\nM  END\r\n$$$$\r\n \r\n";
    let records: Vec<_> = crate::app::import::sd_records(text).collect();
    assert_eq!(
        records,
        ["α\r\nM  END\r\n$$$$ note\r\n", "β\r\nM  END\r\n$$$$\r\n"]
    );
    assert_eq!(records[0].as_ptr(), text.as_ptr());
}

#[test]
fn a_3d_sdf_ensemble_uses_the_theme_scale_and_keeps_physical_coordinates() {
    let record = |index: usize, z: f64, energy: f64| {
        let atoms = [
            ("C", [0., 0., 0.]),
            ("C", [1.54, 0., z]),
            ("H", [-0.36, 1.03, 0.]),
            ("H", [-0.36, -0.51, 0.89]),
            ("H", [-0.36, -0.51, -0.89]),
            ("H", [1.90, -1.03, 0.]),
            ("H", [1.90, 0.51, 0.89]),
            ("H", [1.90, 0.51, -0.89]),
        ]
        .into_iter()
        .map(|(element, [x, y, z])| {
            format!("{x:10.4}{y:10.4}{z:10.4} {element:<3} 0  0  0  0  0  0  0  0  0  0  0  0\n")
        })
        .collect::<String>();
        let bonds = [(1, 2), (1, 3), (1, 4), (1, 5), (2, 6), (2, 7), (2, 8)]
            .into_iter()
            .map(|(a, b)| format!("{a:3}{b:3}  1  0\n"))
            .collect::<String>();
        format!(
            "ethane conformer {index}\n{:<20}3D\n\n  8  7  0  0  0  0  0  0  0  0999 V2000\n\
             {atoms}{bonds}M  END\n> <ENERGY_HARTREE>\n{energy}\n\n$$$$\n",
            "  ReShiki"
        )
    };
    let conformers = record(1, 0., -2.) + &record(2, 0.1, -1.);
    let (mut app, _) = App::new();
    app.tab.busy = false;
    open(&mut app, "ethane.sdf", &conformers);
    send(&mut app, Action::Choose(Choice::Lowest));
    send(&mut app, Action::Keep(true));
    send(&mut app, Action::Import);
    assert!(!app.error, "{}", app.status);
    assert!(app.frames_import.is_none());
    assert_eq!(&model(&app)[..2], &[[0., 0., 0.], [1.54, 0., 0.]]);
    let doc = &app.tab.doc;
    let [a, b] = [&doc.atoms[0], &doc.atoms[1]];
    let projected = a.position.distance(b.position).hypot(a.depth - b.depth);
    assert!((projected - doc.drawing_style.bond_length_world).abs() < 1e-4);
    let result = &doc.science.results[0].result;
    assert_eq!(result.task, QcTask::Conformers);
    let trajectory = result.trajectory.as_ref().unwrap();
    assert_eq!(trajectory.energies_hartree, [-2., -1.]);
    assert_eq!(
        &trajectory.positions_angstrom[..6],
        &[0., 0., 0., 1.54, 0., 0.]
    );
}

#[test]
fn an_sd_file_asks_only_for_3d_records_of_one_molecule() {
    let ethanol = include_str!("../../../tests/fixtures/ethanol.mol");
    let flat = format!("{ethanol}$$$$\n{ethanol}$$$$\n");
    assert!(detect(Path::new("two.sdf"), flat.as_bytes()).is_none());

    let water = |title: &str, z: f64, energy: f64| {
        format!(
            "{title}\n{:<20}3D\n\n  3  2  0  0  0  0  0  0  0  0999 V2000\n\
             \x20   0.0000    0.0000    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0\n\
             \x20   0.9600    0.0000 {z:>9.4} H   0  0  0  0  0  0  0  0  0  0  0  0\n\
             \x20  -0.2400    0.9300    0.0000 H   0  0  0  0  0  0  0  0  0  0  0  0\n\
             \x20 1  2  1  0\n  1  3  1  0\nM  END\n> <ENERGY_HARTREE>\n{energy}\n\n$$$$\n",
            "  ReShiki"
        )
    };
    // Titles as ReShiki's own SDF export numbers them.
    let conformers =
        water("water conformer 1", 0.1, -5.06) + &water("water conformer 2", -0.1, -5.07);
    let file = detect(Path::new("w.sdf"), conformers.as_bytes()).expect("conformers ask");
    // ReShiki's own SDF export carries the energies back.
    assert_eq!(file.energies(), Some([-5.06, -5.07].as_slice()));
    let (mut app, _) = App::new();
    open(&mut app, "w.sdf", &conformers);
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.file.layout(), Some(Layout::Levels));
    assert_eq!(dialog.choice, Choice::Lowest);
    assert!(!dialog.keep);
    send(&mut app, Action::Keep(true));
    assert!(app.frames_import.as_ref().unwrap().keep);

    let library = water("water", 0.1, -5.06) + &water("deuterated?", -0.1, -5.07);
    assert!(detect(Path::new("w.sdf"), library.as_bytes()).is_none());
    let numbered = water("compound 101", 0.1, -5.06) + &water("compound 102", -0.1, -5.07);
    assert!(detect(Path::new("w.sdf"), numbered.as_bytes()).is_none());
    // A record of another calculated state is not a conformer of the first.
    let cation = water("water conformer 2", -0.1, -5.07).replace(
        "\n\n$$$$",
        "\n\n> <TOTAL_CHARGE>\n1\n\n> <MULTIPLICITY>\n2\n\n$$$$",
    );
    let states = water("water conformer 1", 0.1, -5.06) + &cation;
    assert!(detect(Path::new("w.sdf"), states.as_bytes()).is_none());
}

#[test]
fn files_that_are_not_one_molecules_frames_open_as_before() {
    // A frame number is not an energy, and a cell keeps the crystal path.
    let numbered = CREST
        .replace(" -5.06901", "1")
        .replace(" -5.070176", "2")
        .replace(" -5.065176", "3");
    let file = detect(Path::new("md.xyz"), numbered.as_bytes()).unwrap();
    assert!(file.energies().is_none());
    let exponents = CREST
        .replace(" -5.06901", "1.00e0")
        .replace(" -5.070176", "2.00e0")
        .replace(" -5.065176", "3.00e0");
    let file = detect(Path::new("md.xyz"), exponents.as_bytes()).unwrap();
    assert!(file.energies().is_none());
    let periodic = CREST.replace(
        " -5.06901",
        "Lattice=\"10 0 0 0 10 0 0 0 10\" pbc=\"T T T\"",
    );
    assert!(detect(Path::new("cell.extxyz"), periodic.as_bytes()).is_none());
    // Different charges are different species, not frames of one.
    let ions = CREST.replace(" -5.06901", "charge=1 multiplicity=2");
    assert!(detect(Path::new("ions.extxyz"), ions.as_bytes()).is_none());
    // `.sd` keeps its own route.
    assert!(detect(Path::new("w.sd"), CREST.as_bytes()).is_none());
}

#[test]
fn the_sheets_keys_leave_return_to_the_focused_control() {
    use iced::keyboard::{Key, Modifiers, key::Named};
    let enter = Key::Named(Named::Enter);
    assert!(modal_key(&enter, Modifiers::empty()).is_none());
    assert!(matches!(
        modal_key(&enter, Modifiers::COMMAND),
        Some(Message::FramesImport(Action::Import))
    ));
    assert!(matches!(
        modal_key(&Key::Named(Named::Escape), Modifiers::empty()),
        Some(Message::FramesImport(Action::Close))
    ));
}

#[tokio::test]
async fn the_import_sheet_keeps_both_button_labels_visible_with_an_energy_plot() {
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::widget::{Id, Operation, operation};

    #[derive(Default)]
    struct Sheet(Option<(f32, f32)>);
    impl Operation for Sheet {
        fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
            visit(self);
        }

        fn scrollable(
            &mut self,
            id: Option<&Id>,
            bounds: iced::Rectangle,
            content: iced::Rectangle,
            _: iced::Vector,
            _: &mut dyn operation::Scrollable,
        ) {
            if id == Some(&Id::new("frames-import-body")) {
                self.0 = Some((bounds.height, content.height));
            }
        }
    }

    // Force an extra line even on platforms with narrower UI fonts.
    let long_name = format!("{}frames.xyz", "conformer search ".repeat(8));
    for (width, height, name) in [
        (1024., 680., "frames.xyz"),
        (960., 600., "frames.xyz"),
        (960., 600., long_name.as_str()),
        (1280., 800., "frames.xyz"),
    ] {
        let size = iced::Size::new(width, height);
        let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let _ = app.update(Message::WindowSize(size));
        open(&mut app, name, &CREST.repeat(6));
        let mut sheet = Sheet::default();
        ui.operate(&app, &mut sheet);
        let (viewport, content) = sheet.0.expect("import sheet");
        assert!(
            content <= viewport,
            "{size:?} charge and spin warning below the fold: {content} > {viewport}",
        );
        let snapshot = ui.semantics(&app);
        for id in ["frames-cancel", "frames-import"] {
            let action = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
            assert!(
                action.enabled
                    && action.bounds.width >= 48.
                    && action.bounds.height >= 26.
                    && action.bounds.is_within(&iced::Rectangle::with_size(size)),
                "{size:?} {id}: {:?}",
                action.bounds
            );
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn import_button_fits_and_can_be_clicked_in_the_audit_windows() {
    use iced::advanced::{Layout as WidgetLayout, clipboard, layout, widget::Tree};
    use iced::widget::{Space, button};
    use iced::{Event, Rectangle, Size};

    for window in [Size::new(1440., 900.), Size::new(1280., 800.)] {
        // The modal caps the panel to its configured size and pads both the panel and window.
        let size = Size::new(
            SHEET_WIDTH.min(window.width - 48.) - 48.,
            SHEET_HEIGHT.min(window.height - 48.) - 48.,
        );
        let body = Space::new().width(Length::Fill).height(1000.);
        let footer = row![
            Space::new().width(Length::Fill),
            button(Space::new().width(60.).height(20.))
                .on_press(Message::FramesImport(Action::Close)),
            button(Space::new().width(60.).height(20.))
                .on_press(Message::FramesImport(Action::Import)),
        ]
        .spacing(10);
        let mut view = sheet_content::<()>(body.into(), footer.into());
        let mut tree = Tree::new(view.as_widget());
        let node =
            view.as_widget_mut()
                .layout(&mut tree, &(), &layout::Limits::new(Size::ZERO, size));
        let layout = WidgetLayout::new(&node);
        let column = layout.children().next().unwrap();
        let footer = column.children().nth(1).unwrap();
        let import = footer.children().nth(2).unwrap().bounds();
        assert!(
            import.width >= 60. && import.height >= 20.,
            "{window:?}: {import:?}"
        );
        assert!(
            Rectangle::with_size(size).contains(import.center()),
            "{window:?}: {import:?}"
        );
        assert!(
            import.x + import.width <= size.width && import.y + import.height <= size.height,
            "{window:?}: {import:?}"
        );
        let mut ui = iced_runtime::UserInterface::build(
            view,
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut (),
        );
        let mut messages = Vec::new();
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(import.center()),
            &mut (),
            &mut clipboard::Null,
            &mut messages,
        );
        assert!(
            matches!(messages.as_slice(), [Message::FramesImport(Action::Import)]),
            "{window:?}"
        );
    }
}

#[test]
fn reshikis_own_xyz_export_reopens_with_energies_charge_and_spin() {
    // As Export XYZ… writes a water cation's conformers.
    let frame = |rank: usize, e: f64, y: f64| {
        format!(
            "3\nwater conformer {rank} · ΔE 0.00 kcal/mol · 50.0 % · cluster 2 · charge=1 mult=2 · E = {e:.10} Eh\n\
             O 0 0 0\nH 0.97 0 0\nH -0.30 {y} 0\n"
        )
    };
    let text = frame(1, -5.0, 0.90) + &frame(2, -4.99, 0.95);
    let file = detect(Path::new("water conformers.xyz"), text.as_bytes()).unwrap();
    assert_eq!(file.energies(), Some([-5.0, -4.99].as_slice()));
    let first = &file.steps()[0].frame;
    assert_eq!((first.charge, first.multiplicity), (1, 2));
    let dialog = Dialog::new("water conformers.xyz".into(), file);
    assert!(dialog.keep);
}

#[test]
fn a_sorted_file_is_an_ensemble_with_a_turnable_preview_and_the_lowest_overlaid() {
    // CREST writes conformers lowest first.
    let sorted = "3\n -5.070176\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n\
                  3\n -5.06901\nO 0 0 0\nH 0.97 0 0\nH -0.30 0.90 0\n\
                  3\n -5.065176\nO 0 0 0\nH 0.95 0.1 0\nH -0.20 0.95 0.1\n";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    open(&mut app, "crest_conformers.xyz", sorted);
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.file.layout(), Some(Layout::Levels));
    assert_eq!((dialog.choice, dialog.index()), (Choice::Lowest, 0));
    assert!(dialog.keep);
    let preview = |app: &App| {
        app.frames_import
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .borrow()
            .clone()
    };
    assert!(preview(&app).models[0].overlay.is_empty());

    // Picking frame 3 with the overlay shows the lowest behind it.
    send(&mut app, Action::Overlay(true));
    send(&mut app, Action::Choose(Choice::Frame(2)));
    let shown = preview(&app);
    assert_eq!(shown.models[0].overlay.len(), 1);
    let turned = shown.models[0].rotation;
    {
        use canvas::Program;
        let canvas = FramePreview(
            app.frames_import
                .as_ref()
                .unwrap()
                .preview
                .as_ref()
                .unwrap(),
        );
        let mut state = Default::default();
        let bounds = iced::Rectangle::new(iced::Point::new(10., 10.), iced::Size::new(100., 100.));
        let cursor = mouse::Cursor::Available(iced::Point::new(30., 30.));
        let mut update =
            |event| canvas.update(&mut state, &iced::Event::Mouse(event), bounds, cursor);
        update(mouse::Event::ButtonPressed(mouse::Button::Left)).unwrap();
        for x in [42., 60.] {
            let action = update(mouse::Event::CursorMoved {
                position: iced::Point::new(x, 30.),
            })
            .unwrap();
            let (message, redraw, status) = action.into_inner();
            assert!(
                message.is_none(),
                "a drag should not rebuild the import sheet"
            );
            assert_eq!(redraw, iced::window::RedrawRequest::NextFrame);
            assert_eq!(status, iced::event::Status::Captured);
        }
        update(mouse::Event::ButtonReleased(mouse::Button::Left));
        assert!(
            update(mouse::Event::CursorMoved {
                position: iced::Point::new(64., 30.)
            })
            .is_none()
        );
    }
    let expected = reshiki::models3d::turn(
        reshiki::models3d::turn(turned, 12., 0., false),
        18.,
        0.,
        false,
    );
    assert_eq!(preview(&app).models[0].rotation, expected);
    assert_ne!(expected, turned);
    // The turn stays when another frame is picked.
    let after = preview(&app).models[0].rotation;
    send(&mut app, Action::Move(-1));
    assert_eq!(preview(&app).models[0].rotation, after);

    send(&mut app, Action::Import);
    use crate::app::xtb::{Action as XtbAction, palette::Action as PaletteAction};
    let _ = app.update(Message::Xtb(XtbAction::Palette(PaletteAction::Show)));
    let _ = app.update(Message::Xtb(XtbAction::Palette(PaletteAction::Step(1))));
    assert!(app.status.contains("Conformer 2 of 3"), "{}", app.status);
    let _ = app.update(Message::Xtb(XtbAction::Palette(PaletteAction::StepBack)));
    assert_eq!(app.status, "Showing the 3D model");
}

#[test]
fn files_opened_together_ask_in_turn() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    for name in ["a.xyz", "b.xyz", "c.xyz"] {
        open(&mut app, name, CREST);
    }
    let path = |app: &App| app.frames_import.as_ref().map(|d| d.path.clone());
    assert_eq!(path(&app), Some(PathBuf::from("a.xyz")));
    // Each answer asks about the next file once it is done (the runtime
    // sends Next after the chosen frame has opened).
    send(&mut app, Action::Close);
    assert!(app.frames_import.is_none());
    // A second click landing before Next leaves the waiting files alone.
    send(&mut app, Action::Import);
    send(&mut app, Action::Next);
    assert_eq!(path(&app), Some(PathBuf::from("b.xyz")));
    send(&mut app, Action::Import);
    assert_eq!(model(&app).len(), 3, "b opened");
    // c, opened while b's sheet was up, waits its turn too.
    send(&mut app, Action::Next);
    assert_eq!(path(&app), Some(PathBuf::from("c.xyz")));
    send(&mut app, Action::Close);
    send(&mut app, Action::Next);
    assert!(app.frames_import.is_none());
}

#[test]
fn each_step_previews_with_its_own_cell() {
    let (mut app, _) = App::new();
    let mut file = qcread::read("cells.xyz", CREST.as_bytes()).unwrap();
    // A calculation whose second step carries a periodic cell, as a
    // Gaussian log with Tv vectors does.
    file.format = Format::GaussianLog;
    file.jobs[0].steps[1].cell = Some([[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]]);
    let _ = app.ask_frames_import(
        "cells.log".into(),
        File::calculation("cells.log".into(), file),
    );
    let cell = |app: &App| {
        let dialog = app.frames_import.as_ref().unwrap();
        dialog.preview.as_ref().unwrap().borrow().models[0]
            .cell
            .is_some()
    };
    send(&mut app, Action::Choose(Choice::Frame(0)));
    assert!(!cell(&app));
    send(&mut app, Action::Choose(Choice::Frame(1)));
    assert!(cell(&app));
}

#[tokio::test]
async fn final_geometry_only_open_retains_charge_spin_and_cell_without_result_or_source_text() {
    let text = include_str!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    let mut file = qcread::read("g16_dvb_gopt.out", text.as_bytes()).unwrap();
    for step in &mut file.jobs[0].steps {
        step.frame.charge = 1;
        step.frame.multiplicity = 2;
    }
    let last = file.jobs[0].steps.last().unwrap().frame.clone();
    let (mut app, _) = App::new();
    let _ = app.ask_frames_import(
        "g16_dvb_gopt.out".into(),
        File::calculation("g16_dvb_gopt.out".into(), file),
    );
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.choice, Choice::Last);
    assert!(!dialog.include_results);
    import_calculation(&mut app).await;
    let doc = &app.tab.doc;
    assert!(doc.science.results.is_empty());
    assert!(doc.annotations.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    let [frame] = doc.science.frames.as_slice() else {
        panic!("expected one kept frame: {:?}", doc.science);
    };
    assert_eq!(**frame, last);
    assert_eq!((frame.charge, frame.multiplicity), (1, 2));
    let saved = String::from_utf8(doc.file_json().unwrap()).unwrap();
    for forbidden in [
        "g16_dvb_gopt.out",
        "Gaussian",
        "RB3LYP",
        "SCF Done",
        "Normal termination",
        "provenance",
        "trajectory",
    ] {
        assert!(
            !saved.contains(forbidden),
            "unexpected {forbidden} in {saved}"
        );
    }

    // A periodic optimization retains the final step's unit cell on default open.
    let mut periodic = qcread::read("cells.xyz", CREST.as_bytes()).unwrap();
    periodic.format = Format::GaussianLog;
    periodic.jobs[0].kind = qcread::JobKind::Optimization;
    let cell = [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]];
    periodic.jobs[0].steps.last_mut().unwrap().cell = Some(cell);
    let (mut app, _) = App::new();
    let _ = app.ask_frames_import(
        "periodic.log".into(),
        File::calculation("periodic.log".into(), periodic),
    );
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.tab.doc.annotations.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert_eq!(
        app.tab.doc.models[0].cell.as_ref().unwrap().vectors,
        [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]]
    );
}

#[test]
fn empty_jobs_and_steps_and_option_isolation_are_handled_cleanly() {
    // Empty step list does not panic on creation or navigation.
    let mut empty = qcread::read("empty.xyz", CREST.as_bytes()).unwrap();
    empty.format = Format::GaussianLog;
    empty.jobs[0].kind = qcread::JobKind::Optimization;
    empty.jobs[0].steps.clear();
    let (mut app, _) = App::new();
    let _ = app.ask_frames_import(
        "empty.log".into(),
        File::calculation("empty.log".into(), empty),
    );
    send(&mut app, Action::Move(1));
    send(&mut app, Action::Move(-1));
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.preview.is_none());
    assert!(!dialog.include_results);
    assert!(!dialog.file.has_row(dialog.index()));

    // Multi-job file with an empty job skips it and keeps IncludeResults off when no results exist.
    let mut multi = qcread::read("multi.xyz", CREST.as_bytes()).unwrap();
    multi.format = Format::GaussianLog;
    let mut populated = multi.jobs[0].clone();
    populated.index = 1;
    populated.kind = qcread::JobKind::Optimization;
    multi.jobs[0].steps.clear();
    multi.jobs.push(populated);
    let (mut app, _) = App::new();
    let _ = app.ask_frames_import(
        "multi.log".into(),
        File::calculation("multi.log".into(), multi),
    );
    assert_eq!(app.frames_import.as_ref().unwrap().index(), 1);
    send(&mut app, Action::Choose(Choice::Frame(0)));
    assert_eq!(app.frames_import.as_ref().unwrap().index(), 1);
    send(&mut app, Action::Move(-1));
    assert_eq!(app.frames_import.as_ref().unwrap().index(), 1);
    send(&mut app, Action::IncludeResults(true));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    // Keep (XYZ ensemble) is ignored on calculation outputs.
    send(&mut app, Action::Keep(true));
    assert!(!app.frames_import.as_ref().unwrap().keep);

    // IncludeResults is ignored on XYZ/SDF files and never interferes with Keep.
    let (mut app, _) = App::new();
    open(&mut app, "crest_conformers.xyz", CREST);
    send(&mut app, Action::IncludeResults(true));
    send(&mut app, Action::ChooseStep(0));
    send(&mut app, Action::MoveStep(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert!(!dialog.keep);
    assert_eq!(dialog.choice, Choice::Last);
    send(&mut app, Action::Keep(true));
    send(&mut app, Action::IncludeResults(false));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.keep);
    assert!(!dialog.include_results);
}

#[tokio::test]
async fn molden_separate_reference_uses_trajectory_geometries_and_opts_into_reference_results() {
    let raw = include_str!("../../../tests/fixtures/qc/cclib/molden5.7_water_mp2.molden");
    let molden = format!(
        "{raw}\n[GEOCONV]\nenergy\n-74.9\n-75.0\nmax-force\n0.2\n0.01\n\
         [GEOMETRIES] XYZ\n\
         3\nfirst\nO 0 0 0\nH 1.1 0 0\nH -0.272880 0.951649 0\n\
         3\nfinal\nO 0 0 0\nH 1.0 0 0\nH -0.272880 0.951649 0\n"
    );
    let path = PathBuf::from("water_opt.molden");
    let open_molden =
        || super::super::files::prepare_contents(path.clone(), Ok(molden.as_bytes().to_vec()));
    let preview_h =
        |dialog: &Dialog| dialog.preview.as_ref().unwrap().borrow().models[0].frame_positions()[1];

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(open_molden().await));
    let dialog = app.frames_import.as_ref().unwrap();
    let job = &dialog.file.file.jobs[0];
    assert!(job.separate_reference);
    assert_eq!(job.steps.len(), 3);
    assert_eq!(job.geometries().len(), 2);
    assert_eq!(dialog.file.steps().len(), 2);
    assert_eq!(dialog.file.count(), 2);
    assert!(
        dialog.file.subtitle().ends_with(" · 2 steps"),
        "{}",
        dialog.file.subtitle()
    );
    assert_eq!(dialog.file.energies(), Some([-74.9, -75.0].as_slice()));
    assert_eq!(dialog.file.layout(), Some(Layout::Line));
    assert_eq!(dialog.file.result_step_index(), None);
    assert!(dialog.file.job_has_results(0));
    assert_eq!(dialog.choice, Choice::Last);
    assert_eq!(dialog.index(), 1);
    assert!(!dialog.include_results);
    assert!(!dialog.showing_separate_reference());
    assert!(dialog.results_note().contains("separate reference"));
    let first_hash = job.geometries()[0].frame.hash();
    let final_hash = job.geometries()[1].frame.hash();
    let ref_hash = job.result_step().unwrap().frame.hash();
    assert_ne!(final_hash, ref_hash);
    assert_eq!(preview_h(dialog), [1.0, 0., 0.]);

    // Default open yields the actual final optimization geometry, not the separate [Atoms] reference.
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[1], [1.0, 0., 0.]);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(app.tab.doc.science.frames[0].hash(), final_hash);
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.starts_with("Last of 2 geometries opened"),
        "{}",
        app.status
    );
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );

    // Step selection operates on job.geometries().
    let _ = app.update(Message::FilePrepared(open_molden().await));
    send(&mut app, Action::Choose(Choice::First));
    assert_eq!(
        preview_h(app.frames_import.as_ref().unwrap()),
        [1.1, 0., 0.]
    );
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[1], [1.1, 0., 0.]);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(app.tab.doc.science.frames[0].hash(), first_hash);
    assert!(
        app.status.starts_with("Step 1 of 2 opened"),
        "{}",
        app.status
    );

    // Opting into results previews and opens the separate [Atoms] reference;
    // turning results off returns preview to the actual final geometry.
    let _ = app.update(Message::FilePrepared(open_molden().await));
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert!(dialog.showing_separate_reference());
    assert_eq!(preview_h(dialog), [0.99, 0., 0.]);
    assert!(dialog.results_note().contains("separate reference"));

    send(&mut app, Action::IncludeResults(false));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert!(!dialog.showing_separate_reference());
    assert_eq!(preview_h(dialog), [1.0, 0., 0.]);

    // Re-enabling results then choosing Last also returns to the actual final geometry.
    send(&mut app, Action::IncludeResults(true));
    assert_eq!(
        preview_h(app.frames_import.as_ref().unwrap()),
        [0.99, 0., 0.]
    );
    send(&mut app, Action::Choose(Choice::Last));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert_eq!(preview_h(dialog), [1.0, 0., 0.]);

    send(&mut app, Action::IncludeResults(true));
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[1], [0.99, 0., 0.]);
    let [stored] = app.tab.doc.science.results.as_slice() else {
        panic!("{}", app.status);
    };
    assert_eq!(stored.result.frame, ref_hash);
    assert!(stored.result.orbitals.is_some());
    assert!(app.xtb_inspector_palette().is_some());
}

#[tokio::test]
async fn linked_multi_job_chooses_earlier_optimization_step_while_keeping_job_selection() {
    let water = include_str!("../../../tests/fixtures/qc/cclib/g16_water_mp2.log");
    let dvb = include_str!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    let (truncated, _) = dvb
        .split_once(" SCF Done:  E(RB3LYP) =  -382.308265702")
        .unwrap();
    let linked = format!("{water}\n{truncated}");
    let path = PathBuf::from("linked_interrupted.log");
    let open_linked =
        || super::super::files::prepare_contents(path.clone(), Ok(linked.as_bytes().to_vec()));
    let preview_atom0 =
        |dialog: &Dialog| dialog.preview.as_ref().unwrap().borrow().models[0].frame_positions()[0];

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(open_linked().await));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.file.job_rows());
    assert_eq!(dialog.index(), 0);
    assert!(!dialog.include_results);
    let geoms = dialog.file.file.jobs[1].geometries();
    assert_eq!(geoms.len(), 4);
    let step_xyz: Vec<[f32; 3]> = geoms
        .iter()
        .map(|s| s.frame.positions_angstrom[0].map(|x| x as f32))
        .collect();
    let step1_hash = geoms[0].frame.hash();

    // Select job 2 (interrupted optimization) and pick earlier step 1.
    send(&mut app, Action::Choose(Choice::Frame(1)));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 1);
    assert!(!dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(3));
    assert_eq!(preview_atom0(dialog), step_xyz[3]);

    send(&mut app, Action::ChooseStep(0));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 1);
    assert!(!dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(0));
    assert_eq!(preview_atom0(dialog), step_xyz[0]);
    assert!(
        dialog.results_note().contains("step 1 of 4"),
        "{}",
        dialog.results_note()
    );
    assert!(
        dialog.results_note().contains("step 3 of 4"),
        "{}",
        dialog.results_note()
    );

    // Stepping forward, toggling results on, and stepping off results keeps preview in sync.
    send(&mut app, Action::MoveStep(1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.active_job_step(), Some(1));
    assert_eq!(preview_atom0(dialog), step_xyz[1]);

    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(2));
    assert_eq!(preview_atom0(dialog), step_xyz[2]);

    send(&mut app, Action::MoveStep(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(1));
    assert_eq!(preview_atom0(dialog), step_xyz[1]);

    // Import job 2 step 1 geometry-only.
    send(&mut app, Action::ChooseStep(0));
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], step_xyz[0]);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(app.tab.doc.science.frames[0].hash(), step1_hash);
    assert!(app.xtb_inspector_palette().is_none());
    assert!(app.status.contains("Job 2 of 2"), "{}", app.status);
    assert!(app.status.contains("Step 1 of 4 opened"), "{}", app.status);
    assert!(
        app.status.contains("without calculated results"),
        "{}",
        app.status
    );

    // Job selection stays intact and resets step selection when changing jobs.
    let _ = app.update(Message::FilePrepared(open_linked().await));
    send(&mut app, Action::Choose(Choice::Frame(1)));
    send(&mut app, Action::ChooseStep(0));
    send(&mut app, Action::Move(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 0);
    assert!(!dialog.include_results);
    assert_eq!(dialog.job_step_choice, None);
    assert_eq!(dialog.preview.as_ref().unwrap().borrow().atoms.len(), 3);

    send(&mut app, Action::Move(1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 1);
    assert!(!dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(3));
    assert_eq!(preview_atom0(dialog), step_xyz[3]);

    send(&mut app, Action::Choose(Choice::Frame(0)));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::IncludeResults(true));
    import_calculation(&mut app).await;
    assert_eq!(model(&app).len(), 3);
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert!(app.xtb_inspector_palette().is_some());
}

#[tokio::test]
async fn multi_job_step_controls_are_accessible_only_for_multi_step_jobs() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Operation, operation},
    };
    use iced::widget::Space;
    use iced::{Rectangle, Size};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::{Collect, SetValue};

    let water = include_str!("../../../tests/fixtures/qc/cclib/g16_water_mp2.log");
    let dvb = include_str!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    let (truncated, _) = dvb
        .split_once(" SCF Done:  E(RB3LYP) =  -382.308265702")
        .unwrap();
    let linked = format!("{water}\n{truncated}");
    let opened = super::super::files::prepare_contents(
        PathBuf::from("linked_interrupted.log"),
        Ok(linked.into_bytes()),
    )
    .await;

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(opened));

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = Size::new(1280., 800.);
    let collect_nodes = |app: &App, renderer: &mut iced::Renderer| {
        let base = Space::new().width(Length::Fill).height(Length::Fill).into();
        let mut ui =
            UserInterface::build(app.with_frames_import(base), size, Cache::new(), renderer);
        let mut collect = Collect::new(Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        collect.snapshot().clone()
    };

    // Job 1 is single-step: job rows exist, step selector stays hidden.
    let single = collect_nodes(&app, &mut renderer);
    assert!(
        single.duplicate_ids.is_empty(),
        "{:?}",
        single.duplicate_ids
    );
    assert!(single.nodes.iter().any(|n| n.id == "frames-row-0"));
    assert!(single.nodes.iter().any(|n| n.id == "frames-row-1"));
    assert!(!single.nodes.iter().any(|n| n.id == "frames-job-step"));

    // Job 2 has 4 geometries: job rows stay visible and compact step controls appear.
    send(&mut app, Action::Choose(Choice::Frame(1)));
    let multi = collect_nodes(&app, &mut renderer);
    assert!(multi.duplicate_ids.is_empty(), "{:?}", multi.duplicate_ids);
    for id in [
        "frames-row-0",
        "frames-row-1",
        "frames-job-step",
        "frames-job-step-first",
        "frames-job-step-prev",
        "frames-job-step-next",
        "frames-job-step-last",
    ] {
        let node = multi.nodes.iter().find(|n| n.id == id).expect(id);
        assert!(node.visible_bounds.is_some(), "{id} should be visible");
    }
    let step_picker = multi
        .nodes
        .iter()
        .find(|n| n.id == "frames-job-step")
        .unwrap();
    assert!(
        step_picker
            .value
            .as_deref()
            .is_some_and(|v| v.starts_with("Step 4 of 4")),
        "{:?}",
        step_picker.value
    );
    assert!(
        !multi
            .nodes
            .iter()
            .find(|n| n.id == "frames-job-step-next")
            .unwrap()
            .enabled
    );
    assert!(
        multi
            .nodes
            .iter()
            .find(|n| n.id == "frames-job-step-prev")
            .unwrap()
            .enabled
    );

    // Setting the accessible step picker selects step 1 of job 2.
    let step1_label =
        job_step_options(&app.frames_import.as_ref().unwrap().file.rows[1])[0].to_string();
    let action = {
        let base = Space::new().width(Length::Fill).height(Length::Fill).into();
        let mut ui = UserInterface::build(
            app.with_frames_import(base),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut set = SetValue::<Message>::new("frames-job-step", step1_label);
        ui.operate(&renderer, &mut operation::black_box(&mut set));
        let operation::Outcome::Some(action) = set.finish() else {
            panic!("expected step selection message");
        };
        action
    };
    let _ = app.update(action);
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.index(), 1);
    assert_eq!(dialog.active_job_step(), Some(0));
    assert!(!dialog.include_results);
}

#[tokio::test]
async fn single_step_calculation_outputs_default_to_geometry_only_and_opt_into_results() {
    use crate::app::xtb::View;
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::widget::Space;
    use iced::{Rectangle, Size};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::Collect;

    let (mut app, _) = App::new();
    for (fixture, modes, has_orbitals) in [
        ("cclib/orca60_dvb_ir.out", 54, true),
        ("cclib/g16_water_mp2.log", 0, false),
        ("cclib/g09_dvb_ir.fchk", 0, true),
        ("cclib/molden5.7_dvb_ir.molden", 54, true),
    ] {
        open_calculation(&mut app, fixture).await;
        let dialog = app.frames_import.as_ref().expect(fixture);
        assert!(!dialog.file.job_rows(), "{fixture}");
        assert_eq!(dialog.file.count(), 1, "{fixture}");
        assert!(
            dialog.file.subtitle().ends_with(" · 1 step"),
            "{fixture}: {}",
            dialog.file.subtitle()
        );
        assert!(
            app.status.contains("has calculation results"),
            "{fixture}: {}",
            app.status
        );
        assert!(
            !app.status.contains("several steps"),
            "{fixture}: {}",
            app.status
        );
        assert!(dialog.file.layout().is_none(), "{fixture}");
        assert!(
            dialog.add_2d && !dialog.keep && !dialog.include_results,
            "{fixture}"
        );
        assert!(dialog.results_note().contains("geometry only"), "{fixture}");
        let expected_hash = dialog.file.steps()[0].frame.hash();
        let expected_xyz: Vec<[f32; 3]> = dialog.file.steps()[0]
            .frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|v| v as f32))
            .collect();
        assert_eq!(
            dialog.preview.as_ref().unwrap().borrow().models[0].frame_positions(),
            expected_xyz,
            "{fixture}"
        );

        // Default import retains only the final geometry.
        import_calculation(&mut app).await;
        let doc = &app.tab.doc;
        assert_eq!(model(&app), expected_xyz, "{fixture}");
        assert!(doc.science.results.is_empty(), "{fixture}");
        assert_eq!(doc.science.frames.len(), 1, "{fixture}");
        assert_eq!(doc.science.frames[0].hash(), expected_hash, "{fixture}");
        assert!(app.xtb_inspector_palette().is_none(), "{fixture}");
        assert!(
            app.status.contains("without calculated results"),
            "{fixture}: {}",
            app.status
        );
        let saved = String::from_utf8(doc.file_json().unwrap()).unwrap();
        assert!(!saved.contains("provenance"), "{fixture}: {saved}");
        assert!(!saved.contains("trajectory"), "{fixture}: {saved}");

        // Explicit opt-in keeps frequencies, orbitals and results accessible.
        open_calculation(&mut app, fixture).await;
        send(&mut app, Action::IncludeResults(true));
        let dialog = app.frames_import.as_ref().unwrap();
        assert!(dialog.include_results, "{fixture}");
        assert_eq!(
            dialog.results_note(),
            "Opens the geometry with its calculation results.",
            "{fixture}"
        );
        send(&mut app, Action::IncludeResults(false));
        assert!(
            !app.frames_import.as_ref().unwrap().include_results,
            "{fixture}"
        );
        send(&mut app, Action::IncludeResults(true));
        import_calculation(&mut app).await;
        let [stored] = app.tab.doc.science.results.as_slice() else {
            panic!("{fixture}: {}", app.status);
        };
        assert_eq!(stored.result.frame, expected_hash, "{fixture}");
        assert_eq!(
            stored
                .result
                .vibrations
                .as_ref()
                .map_or(0, |v| v.frequencies_cm1.len()),
            modes,
            "{fixture}"
        );
        let views = View::available(&stored.result);
        assert_eq!(views.contains(&View::Vibrations), modes > 0, "{fixture}");
        assert_eq!(views.contains(&View::Orbitals), has_orbitals, "{fixture}");
        assert!(app.xtb_inspector_palette().is_some(), "{fixture}");
    }

    // Single-step UI fits cleanly, omits multi-step controls and bounds inline warnings.
    open_calculation(&mut app, "cclib/orca60_dvb_ir.out").await;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = Size::new(1280., 800.);
    let base = Space::new().width(Length::Fill).height(Length::Fill).into();
    let mut ui = UserInterface::build(
        app.with_frames_import(base),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut collect = Collect::new(Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    let snapshot = collect.snapshot().clone();
    assert!(
        snapshot.duplicate_ids.is_empty(),
        "{:?}",
        snapshot.duplicate_ids
    );
    for id in [
        "frames-row-0",
        "frames-add-2d",
        "frames-include-results",
        "frames-cancel",
        "frames-import",
    ] {
        let node = snapshot.nodes.iter().find(|n| n.id == id).expect(id);
        assert!(node.visible_bounds.is_some(), "{id} should be visible");
    }
    for hidden in [
        "frames-first",
        "frames-last",
        "frames-lowest-energy",
        "frames-overlay-lowest",
        "frames-job-step",
    ] {
        assert!(
            !snapshot.nodes.iter().any(|n| n.id == hidden),
            "{hidden} should stay hidden on a single-step output"
        );
    }

    assert_eq!(
        sheet_warnings(&["w1".into(), "w2".into(), "w3".into()]),
        ["w1", "w2", "w3"]
    );
    assert_eq!(
        sheet_warnings(&["w1".into(), "w2".into(), "w3".into(), "w4".into()]),
        ["w1", "w2", "w3", "And 1 more warning."]
    );
    assert_eq!(
        sheet_warnings(&[
            "w1".into(),
            "w2".into(),
            "w3".into(),
            "w4".into(),
            "w5".into()
        ]),
        ["w1", "w2", "w3", "And 2 more warnings."]
    );
}

#[tokio::test]
async fn single_step_molden_separate_reference_and_job_transitions_stay_in_sync() {
    let raw = include_str!("../../../tests/fixtures/qc/cclib/molden5.7_water_mp2.molden");
    let molden = format!(
        "{raw}\n[GEOCONV]\nenergy\n-75.0\nmax-force\n0.01\n\
         [GEOMETRIES] XYZ\n\
         3\nfinal\nO 0 0 0\nH 1.0 0 0\nH -0.272880 0.951649 0\n"
    );
    let path = PathBuf::from("single_sep.molden");
    let open_molden =
        || super::super::files::prepare_contents(path.clone(), Ok(molden.as_bytes().to_vec()));
    let preview_h =
        |dialog: &Dialog| dialog.preview.as_ref().unwrap().borrow().models[0].frame_positions()[1];

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(open_molden().await));
    let dialog = app.frames_import.as_ref().unwrap();
    let job = &dialog.file.file.jobs[0];
    assert!(job.separate_reference);
    assert_eq!(dialog.file.count(), 1);
    assert!(!dialog.include_results);
    assert!(!dialog.showing_separate_reference());
    assert_eq!(preview_h(dialog), [1.0, 0., 0.]);
    assert!(dialog.results_note().contains("separate reference"));
    let geom_hash = job.geometries()[0].frame.hash();
    let ref_hash = job.result_step().unwrap().frame.hash();
    assert_ne!(geom_hash, ref_hash);

    // Opting in shows the separate reference; picking row 0 or opting out returns to geometry.
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results && dialog.showing_separate_reference());
    assert_eq!(preview_h(dialog), [0.99, 0., 0.]);

    send(&mut app, Action::Choose(Choice::Frame(0)));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results && !dialog.showing_separate_reference());
    assert_eq!(preview_h(dialog), [1.0, 0., 0.]);

    send(&mut app, Action::IncludeResults(true));
    assert_eq!(
        preview_h(app.frames_import.as_ref().unwrap()),
        [0.99, 0., 0.]
    );
    send(&mut app, Action::IncludeResults(false));
    assert_eq!(
        preview_h(app.frames_import.as_ref().unwrap()),
        [1.0, 0., 0.]
    );

    // Default import opens the geometry only; opt-in opens the separate reference with orbitals.
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[1], [1.0, 0., 0.]);
    assert!(app.tab.doc.science.results.is_empty());
    assert_eq!(app.tab.doc.science.frames[0].hash(), geom_hash);

    let _ = app.update(Message::FilePrepared(open_molden().await));
    send(&mut app, Action::IncludeResults(true));
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[1], [0.99, 0., 0.]);
    let [stored] = app.tab.doc.science.results.as_slice() else {
        panic!("{}", app.status);
    };
    assert_eq!(stored.result.frame, ref_hash);
    assert!(stored.result.orbitals.is_some());
    assert!(app.xtb_inspector_palette().is_some());

    // Switching jobs in a multi-job file resets IncludeResults back to off.
    open_calculation(&mut app, "pymatgen/CH2O_CO2.log").await;
    send(&mut app, Action::IncludeResults(true));
    assert!(app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::Move(-1));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::IncludeResults(true));
    assert!(app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::Choose(Choice::Frame(0)));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
}

#[tokio::test]
async fn linked_duplicate_final_geometry_steps_back_from_results_without_sticking() {
    let water = include_str!("../../../tests/fixtures/qc/cclib/g16_water_mp2.log");
    let dvb = include_str!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    let linked = format!("{water}\n{dvb}");
    let path = PathBuf::from("linked_duplicate_final.log");
    let open_linked =
        || super::super::files::prepare_contents(path.clone(), Ok(linked.as_bytes().to_vec()));
    let preview_atom0 =
        |dialog: &Dialog| dialog.preview.as_ref().unwrap().borrow().models[0].frame_positions()[0];

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(open_linked().await));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.file.job_rows());
    assert_eq!(dialog.index(), 1);
    assert!(!dialog.include_results);
    let geoms = dialog.file.file.jobs[1].geometries();
    assert_eq!(geoms.len(), 6);
    assert_eq!(
        geoms[4].frame.hash(),
        geoms[5].frame.hash(),
        "Gaussian reprints the converged geometry at steps 5 and 6"
    );
    let step_xyz: Vec<[f32; 3]> = geoms
        .iter()
        .map(|s| s.frame.positions_angstrom[0].map(|x| x as f32))
        .collect();
    assert_ne!(step_xyz[3], step_xyz[4]);
    assert_eq!(dialog.active_job_step(), Some(5));

    // With results enabled at step 6, pressing Previous reaches step 5 (still with results),
    // and successive presses reach steps 4, 3, 2, 1 instead of sticking on step 6.
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(5));

    send(&mut app, Action::MoveStep(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(4));
    assert!(
        dialog.results_note().contains("step 5 of 6"),
        "{}",
        dialog.results_note()
    );
    assert_eq!(preview_atom0(dialog), step_xyz[4]);

    send(&mut app, Action::MoveStep(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(!dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(3));
    assert_eq!(preview_atom0(dialog), step_xyz[3]);

    for expected in [2, 1, 0] {
        send(&mut app, Action::MoveStep(-1));
        let dialog = app.frames_import.as_ref().unwrap();
        assert!(!dialog.include_results);
        assert_eq!(dialog.active_job_step(), Some(expected));
        assert_eq!(preview_atom0(dialog), step_xyz[expected]);
    }

    // Opting into results at step 5 keeps explicit index 4 and steps cleanly to 6 and back.
    send(&mut app, Action::ChooseStep(4));
    send(&mut app, Action::IncludeResults(true));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(4));
    send(&mut app, Action::MoveStep(1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(5));
    send(&mut app, Action::MoveStep(-1));
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.include_results);
    assert_eq!(dialog.active_job_step(), Some(4));

    // Importing step 5 with results attaches the optimization science.
    import_calculation(&mut app).await;
    assert_eq!(app.tab.doc.science.results.len(), 1);
    assert!(app.xtb_inspector_palette().is_some());

    // Reaching step 4 via two Previous presses from results opens step 4 geometry-only.
    let _ = app.update(Message::FilePrepared(open_linked().await));
    send(&mut app, Action::IncludeResults(true));
    send(&mut app, Action::MoveStep(-1));
    send(&mut app, Action::MoveStep(-1));
    assert_eq!(
        app.frames_import.as_ref().unwrap().active_job_step(),
        Some(3)
    );
    import_calculation(&mut app).await;
    assert_eq!(model(&app)[0], step_xyz[3]);
    assert!(app.tab.doc.science.results.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
    assert!(app.status.contains("Step 4 of 6 opened"), "{}", app.status);
}

#[tokio::test]
async fn qchem_output_chooser_handles_single_frame_steps_and_jobs() {
    let mol =
        |charge: i32, mult: u32| format!("$molecule\n{charge} {mult}\nO 0 0 0\nH 0 0 1\n$end\n");
    let table = |z: f64| {
        format!(
            "Standard Nuclear Orientation (Angstroms)\n\
             I Atom X Y Z\n---\n1 O 0 0 0\n2 H 0 0 {z}\n---\n"
        )
    };
    let open = |name: &str, text: String| {
        super::super::files::prepare_contents(PathBuf::from(name), Ok(text.into_bytes()))
    };

    let check_geometry = |app: &App, z: f32, charge, multiplicity| {
        let frame = &app.tab.doc.science.frames[0];
        assert_eq!((frame.charge, frame.multiplicity), (charge, multiplicity));
        assert_eq!(model(app), [[0., 0., 0.], [0., 0., z]]);
        assert_eq!(app.tab.doc.atoms.len(), 2);
        assert!(app.tab.doc.science.results.is_empty());
        assert!(app.xtb_inspector_palette().is_none());
    };

    // Single-frame Q-Chem output skips the chooser and opens geometry only.
    let (mut app, _) = App::new();
    let single = format!("{}{}", mol(-1, 1), table(0.96));
    let _ = app.update(Message::FilePrepared(open("single.out", single).await));
    assert!(!app.error && app.frames_import.is_none(), "{}", app.status);
    check_geometry(&app, 0.96, -1, 1);

    // Multi-step single-job Q-Chem output reaches the chooser with no attachable results.
    let steps = format!("{}{}{}", mol(-1, 1), table(0.99), table(0.92));
    let _ = app.update(Message::FilePrepared(open("steps.out", steps).await));
    assert!(!app.error, "{}", app.status);
    let dialog = app.frames_import.as_ref().unwrap();
    assert_eq!(dialog.file.file.format, Format::QchemOutput);
    assert!(!dialog.file.job_rows() && dialog.file.steps().len() == 2);
    assert!(!dialog.include_results && !dialog.file.job_has_results(0));
    assert!(dialog.file.file.warnings.is_empty());
    send(&mut app, Action::IncludeResults(true));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::Choose(Choice::First));
    import_calculation(&mut app).await;
    check_geometry(&app, 0.99, -1, 1);

    // Multi-job Q-Chem output lets the user choose a step of job 2 or switch to job 1.
    let jobs = format!(
        "{}{}@@@\n{}{}{}",
        mol(-1, 1),
        table(0.96),
        mol(0, 2),
        table(1.01),
        table(0.98)
    );
    let _ = app.update(Message::FilePrepared(open("jobs.out", jobs.clone()).await));
    assert!(!app.error, "{}", app.status);
    let dialog = app.frames_import.as_ref().unwrap();
    assert!(dialog.file.job_rows() && dialog.file.count() == 2 && dialog.index() == 1);
    assert_eq!(dialog.active_job_step(), Some(1));
    assert!(!dialog.file.job_has_results(0) && !dialog.file.job_has_results(1));
    send(&mut app, Action::IncludeResults(true));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    send(&mut app, Action::ChooseStep(0));
    import_calculation(&mut app).await;
    check_geometry(&app, 1.01, 0, 2);

    let _ = app.update(Message::FilePrepared(open("jobs.out", jobs).await));
    send(&mut app, Action::Choose(Choice::Frame(0)));
    send(&mut app, Action::IncludeResults(true));
    assert!(!app.frames_import.as_ref().unwrap().include_results);
    import_calculation(&mut app).await;
    check_geometry(&app, 0.96, -1, 1);
}
