use super::*;
use reshiki::document::{Document, Point};
use reshiki::geometry::{Conformer, Point3};

#[path = "phase4_tests.rs"]
mod phase4;

/// Ethanol, selected, and a separate oxygen; saved, so edits show as unsaved.
fn drawing() -> (App, Vec<u64>, u64) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(36., -21.));
    let c = doc.add_atom("O", Point::new(72., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    let water = doc.add_atom("O", Point::new(200., 80.));
    app.tab.selected = vec![b];
    app.tab.saved = app.tab.doc.clone();
    (app, vec![a, b, c], water)
}

#[test]
fn passive_motion_reuses_the_selected_molecule_only_in_views() {
    let (mut app, _, water) = drawing();
    app.inspector_open = true;
    app.inspector_tab = crate::app::InspectorTab::Properties;
    drop(app.view());
    for message in [
        Message::Canvas(Edit::PointerHover(None)),
        Message::Canvas(Edit::Pan(1., 2.)),
        Message::InspectorScroll(0.5),
    ] {
        let _ = app.update(message);
        MODEL_SELECTIONS.set(0);
        drop(app.view());
        assert_eq!(MODEL_SELECTIONS.get(), 0);
    }
    let _ = app.update(Message::Canvas(Edit::Select(vec![water])));
    assert_eq!(app.selected_model(), Some((vec![water], None)));
    MODEL_SELECTIONS.set(0);
    drop(app.view());
    assert_eq!(MODEL_SELECTIONS.get(), 1);
    app.tab.file_epoch += 1;
    drop(app.view());
    assert_eq!(MODEL_SELECTIONS.get(), 2);
}

#[test]
fn a_view_resolves_the_selected_molecule_once_and_edits_see_live_selection() {
    let (mut app, ethanol, water) = drawing();
    app.inspector_open = true;
    app.inspector_tab = crate::app::InspectorTab::Properties;
    MODEL_SELECTIONS.set(0);
    drop(app.view());
    assert_eq!(MODEL_SELECTIONS.get(), 1);
    assert_eq!(app.selected_model(), Some((ethanol, None)));
    app.tab.selected = vec![water];
    assert_eq!(app.selected_model(), Some((vec![water], None)));
    MODEL_SELECTIONS.set(0);
    drop(app.view());
    assert_eq!(MODEL_SELECTIONS.get(), 1);
    app.tab.selected.clear();
    assert_eq!(app.selected_model(), None);
}

fn generated(app: &App) -> (Key, Arc<Optimized>) {
    let job = app.tab.model_job.as_ref().expect("a generation in flight");
    let n = job.prepared.ids().len();
    let positions = (0..n + 1)
        .map(|i| Point3 {
            x: i as f64 * 1.4,
            y: (i % 2) as f64 * 0.8,
            z: i as f64 * 0.1,
        })
        .collect();
    let optimized = Optimized {
        conformer: Conformer {
            positions,
            original_atom_count: n,
            hydrogen_parents: vec![0],
        },
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: job.force_field,
        diagnostics: vec![],
        approximations: vec![],
        ensemble: vec![],
    };
    (job.key, Arc::new(optimized))
}

fn show(app: &mut App, display: Display) {
    let _ = app.update(Message::Models3d(Action::Show(display)));
}

fn frames(app: &App) -> usize {
    app.tab.history.undo_frames().count()
}

fn displays(doc: &Document) -> Vec<Display> {
    doc.models.iter().map(|m| m.display).collect()
}

fn assert_model_visible(app: &App, atoms: &[u64]) {
    let (lo, hi) = reshiki::scene::selection_bounds(&app.tab.doc, atoms).unwrap();
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    let visible = iced::Rectangle::with_size(paper.size());
    for point in [lo, hi] {
        assert!(
            visible.contains(app.tab.camera.screen(point, paper)),
            "{point:?}"
        );
    }
}

#[test]
fn a_new_3d_display_uses_the_uff_preference_at_start() {
    for display in [Display::ThreeD, Display::Both] {
        let (mut app, _, _) = drawing();
        app.appearance.model_3d_method = Model3dMethod::Uff;
        show(&mut app, display);
        let (key, result) = generated(&app);
        assert_eq!(result.force_field, ForceField::Uff);
        app.appearance.model_3d_method = Model3dMethod::Auto;
        let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
        assert!(app.tab.model_job.is_none());
        assert_eq!(displays(&app.tab.doc), [display]);
        assert_eq!(app.tab.doc.models[0].force_field, models3d::ForceField::Uff);
    }
}

#[test]
fn showing_a_stored_model_reveals_clipped_bounds_and_preserves_fitting_camera() {
    for rulers in [false, true] {
        let (mut app, atoms) = with_model(Display::ThreeD);
        show(&mut app, Display::TwoD);
        app.guides.rulers = rulers;
        app.viewport = iced::Size::new(900., 600.);
        app.tab.camera.zoom = 2.5;
        app.tab.camera.center = Point::new(-200., 0.);
        let before = app.tab.doc.clone();
        let zoom = app.tab.camera.zoom;
        show(&mut app, Display::Both);
        assert_model_visible(&app, &atoms);
        assert!(app.tab.camera.zoom <= zoom);
        assert!(!app.tab.fit_to_view);
        let both = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, both);

        // When the entire result fits, a new display switch causes no pan or
        // zoom. A large paper also checks the pure-pan case at high zoom.
        show(&mut app, Display::TwoD);
        let mut preview = app.tab.doc.clone();
        models3d::set_display(&mut preview, 0, Display::Both);
        let (lo, hi) = reshiki::scene::selection_bounds(&preview, &atoms).unwrap();
        app.viewport = iced::Size::new(2000., 1400.);
        app.tab.camera.zoom = 1.;
        app.tab.camera.center = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        let camera = app.tab.camera;
        show(&mut app, Display::Both);
        assert_eq!(app.tab.camera.center, camera.center);
        assert_eq!(app.tab.camera.zoom, camera.zoom);
        show(&mut app, Display::TwoD);
        app.tab.camera.zoom = 2.5;
        app.tab.camera.center = Point::new(-1000., 0.);
        show(&mut app, Display::ThreeD);
        assert_model_visible(&app, &atoms);
        assert_eq!(app.tab.camera.zoom, 2.5, "Pan without unnecessary zoom-out");
    }
}

#[test]
fn revealing_a_stored_model_keeps_its_rotation_knob_and_frame_clear_of_canvas_edges() {
    use crate::canvas::{
        FRAME_PADDING_PX, HINT_STRIP_HEIGHT_PX, ROTATION_KNOB_RADIUS_PX, ROTATION_STEM_PX,
    };

    for rulers in [false, true] {
        for top in [true, false] {
            let (mut app, atoms) = with_model(Display::ThreeD);
            show(&mut app, Display::TwoD);
            app.guides.rulers = rulers;
            app.viewport = iced::Size::new(900., 600.);
            app.tab.camera.zoom = 1.5;
            let mut preview = app.tab.doc.clone();
            models3d::set_display(&mut preview, 0, Display::ThreeD);
            let (lo, hi) = reshiki::scene::selection_bounds(&preview, &atoms).unwrap();
            let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
            let edge = FRAME_PADDING_PX + ROTATION_KNOB_RADIUS_PX;
            app.tab.camera.center = Point::new(
                (lo.x + hi.x) / 2.,
                if top {
                    lo.y + (paper.height / 2. - edge) / app.tab.camera.zoom
                } else {
                    hi.y - (paper.height / 2. - edge) / app.tab.camera.zoom
                },
            );
            let camera = app.tab.camera;
            let screen_lo = camera.screen(lo, paper);
            let screen_hi = camera.screen(hi, paper);
            let knob = FRAME_PADDING_PX + ROTATION_STEM_PX + ROTATION_KNOB_RADIUS_PX;
            assert!(screen_lo.y - FRAME_PADDING_PX > 0.);
            assert!(screen_hi.y + FRAME_PADDING_PX < paper.height);
            if top {
                assert!(screen_lo.y - knob < 0.);
            } else {
                assert!(screen_hi.y + FRAME_PADDING_PX > paper.height - HINT_STRIP_HEIGHT_PX);
            }

            show(&mut app, Display::ThreeD);
            assert_ne!(app.tab.camera.center, camera.center);
            assert_eq!(app.tab.camera.zoom, camera.zoom, "Only a pan is needed");
            let screen_lo = app.tab.camera.screen(lo, paper);
            let screen_hi = app.tab.camera.screen(hi, paper);
            assert!(screen_lo.y - knob >= 0.);
            assert!(screen_hi.y + FRAME_PADDING_PX <= paper.height - HINT_STRIP_HEIGHT_PX);

            show(&mut app, Display::TwoD);
            app.tab.camera.center = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
            let camera = app.tab.camera;
            show(&mut app, Display::ThreeD);
            assert_eq!(app.tab.camera.center, camera.center);
            assert_eq!(app.tab.camera.zoom, camera.zoom);
        }
    }
}

#[test]
fn generated_model_reveals_its_target_after_selection_changed() {
    let (mut app, atoms, water) = drawing();
    app.viewport = iced::Size::new(900., 600.);
    app.tab.camera.zoom = 2.5;
    show(&mut app, Display::Both);
    let (key, result) = generated(&app);
    app.tab.selected = vec![water];
    app.tab.camera.center = Point::new(5000., 4000.);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(app.tab.selected, [water]);
    assert_model_visible(&app, &atoms);
    assert!(app.tab.camera.zoom <= 2.5);
}

#[test]
fn delayed_generation_feedback_tracks_its_job_and_escape_really_cancels() {
    let (mut app, atoms, water) = drawing();
    let before = app.tab.doc.clone();
    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    let start = app.tab.model_job.as_ref().unwrap().started;
    app.tab.selected = vec![water];
    let generation = app.model_generation().unwrap();
    assert_eq!(generation.atoms, atoms);
    assert!(
        generation
            .elapsed(start + std::time::Duration::from_millis(999))
            .is_none()
    );
    assert_eq!(
        generation
            .elapsed(start + std::time::Duration::from_secs(4))
            .unwrap()
            .as_secs(),
        4
    );

    // Palette Escape closes its own modal first; the following Escape owns the
    // generation, even when another molecule is now selected.
    let _ = app.update(Message::Commands(
        super::super::command_palette::Action::Open,
    ));
    let _ = app.update(Message::Escape);
    assert!(!app.commands.open && app.tab.model_job.is_some());
    let _ = app.update(Message::Escape);
    assert!(app.tab.model_job.is_none());
    assert!(app.model_generation().is_none());
    assert_eq!(app.tab.doc, before);
    assert_eq!(frames(&app), 0);
    assert_eq!(app.status, "3D model canceled · Drawing unchanged");
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(
        app.tab.doc, before,
        "Late results cannot apply after cancellation"
    );
    assert_eq!(frames(&app), 0);
}

#[test]
fn stale_generation_has_no_canvas_feedback_and_escape_preserves_the_edit() {
    let (mut app, _, _) = drawing();
    show(&mut app, Display::Both);
    let before = app.tab.doc.clone();
    app.tab.doc.atoms[0].position.x += 10.;
    app.changed(before);
    let edited = app.tab.doc.clone();
    assert!(app.model_generation().is_none());
    let _ = app.update(Message::Escape);
    assert_eq!(app.tab.doc, edited);
    assert!(app.tab.model_job.is_none());
}

#[test]
fn dragging_the_visible_model_outline_is_one_undo_step() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/models3d/model-frame-methanol.rsk"
    ))
    .unwrap();
    let atoms: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    app.tab.selected = atoms.clone();
    let before = app.tab.doc.clone();
    let count = frames(&app);
    let (lo, hi) = models3d::frame(&before, &before.models[0]).unwrap();
    // Four screen pixels inside the visible outline, which is twelve pixels
    // outside the model frame, at the helper's fixed zoom of one.
    let from = Point::new(lo.x - 8., (lo.y + hi.y) / 2.);
    let edits = crate::canvas::select_drag(
        &before,
        &atoms,
        from,
        from.offset(60., 25.),
        Default::default(),
    );
    assert!(
        edits
            .iter()
            .any(|edit| matches!(edit, Edit::Move(ids, ..) if *ids == atoms))
    );
    for edit in edits {
        app.edit(edit);
    }
    assert_eq!(frames(&app), count + 1);
    assert_eq!(app.tab.selected, atoms);
    assert_ne!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tab.doc.models[0].rotation, before.models[0].rotation);
    let after = app.tab.doc.clone();
    let reopened = Document::from_native_file(&after.file_json().unwrap()).unwrap();
    assert_eq!(reopened.models, after.models);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn each_switch_is_one_undo_step_and_keeps_chemistry() {
    let (mut app, atoms, _) = drawing();
    let original = app.tab.doc.clone();
    show(&mut app, Display::ThreeD);
    assert!(
        app.tab.doc.models.is_empty(),
        "nothing changes before the worker answers"
    );
    assert_eq!(frames(&app), 0);
    let (key, result) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert!(!app.error, "{}", app.status);
    assert_eq!(displays(&app.tab.doc), [Display::ThreeD]);
    assert_eq!(frames(&app), 1);
    assert_eq!(app.tab.doc.version, reshiki::document::MODEL_POLISH);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    assert_eq!(app.tab.doc.bonds, original.bonds);
    let model = &app.tab.doc.models[0];
    assert_eq!(
        model.geometry_sources(),
        atoms.iter().copied().map(Some).collect::<Vec<_>>()
    );
    assert_eq!(
        model.geometry_sources()[model.hydrogens[0].parent as usize],
        Some(atoms[0])
    );
    assert!(app.dirty());

    show(&mut app, Display::TwoD);
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
    assert!(app.tab.model_job.is_none(), "a kept model needs no worker");
    show(&mut app, Display::Both);
    assert_eq!(displays(&app.tab.doc), [Display::Both]);
    show(&mut app, Display::Both);
    assert_eq!(frames(&app), 3, "repeating a display records nothing");

    // Saved, then switched: the tab shows unsaved changes.
    app.tab.saved = app.tab.doc.clone();
    show(&mut app, Display::ThreeD);
    assert!(app.dirty());

    for expected in [
        vec![Display::Both],
        vec![Display::TwoD],
        vec![Display::ThreeD],
        vec![],
    ] {
        let _ = app.update(Message::Undo);
        assert_eq!(displays(&app.tab.doc), expected);
    }
    assert_eq!(app.tab.doc.atoms, original.atoms);
}

#[test]
fn a_result_for_a_changed_drawing_is_dropped() {
    let (mut app, atoms, _) = drawing();
    show(&mut app, Display::Both);
    let (key, result) = generated(&app);
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(atoms[0]).unwrap().position = Point::new(-5., 3.);
    app.changed(before);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert!(app.tab.doc.models.is_empty());
    assert!(app.tab.model_job.is_none());

    // A newer request replaces an older one; only the newer result applies.
    show(&mut app, Display::ThreeD);
    let (old, result) = generated(&app);
    show(&mut app, Display::Both);
    let _ = app.update(Message::Models3d(Action::Generated(
        old,
        Ok(result.clone()),
    )));
    assert!(app.tab.doc.models.is_empty());
    let (key, _) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(displays(&app.tab.doc), [Display::Both]);
}

#[test]
fn errors_and_other_selections_leave_the_drawing_alone() {
    let (mut app, atoms, water) = drawing();
    let original = app.tab.doc.clone();
    show(&mut app, Display::ThreeD);
    let (key, _) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Err("no".into()))));
    assert!(app.error);
    assert_eq!(app.status, "Can't build a starting 3D structure: no");
    assert_eq!(app.tab.doc, original);
    let failure = app.tab.model_failure.as_ref().expect("a current failure");
    assert_eq!(failure.epoch, app.tab.file_epoch);
    assert_eq!(failure.revision, app.tab.revision);
    assert_eq!(failure.molecule, atoms);
    assert_eq!(failure.message, app.status);
    assert_eq!(failure.atom, None);

    app.tab.selected = vec![original.atoms[0].id, water];
    show(&mut app, Display::ThreeD);
    assert!(app.error && app.tab.model_job.is_none());
    assert!(app.structure_section().is_none());
    app.tab.selected = vec![water];
    assert!(app.structure_section().is_some());
}

#[test]
fn a_generated_model_frame_selects_its_molecule() {
    let (mut app, atoms, _) = drawing();
    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    let doc = &app.tab.doc;
    assert!(reshiki::models3d::shows_3d(doc, &atoms));
    let (lo, hi) = reshiki::models3d::frame(doc, &doc.models[0]).unwrap();
    let center = reshiki::document::Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
    assert_eq!(reshiki::models3d::frame_hit(doc, center), Some(atoms));
}

#[tokio::test]
#[ignore = "Opt-in real renderer Structure section controls"]
async fn structure_section_buttons_show_the_molecule() -> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::Operation, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let (app, ..) = drawing();
    let size = iced::Size::new(288., 400.);
    for (id, display) in [
        ("structure-show-2D", Display::TwoD),
        ("structure-show-3D", Display::ThreeD),
        ("structure-show-Both", Display::Both),
    ] {
        let section = app.structure_section().ok_or("No Structure section")?;
        let mut ui = iced_runtime::UserInterface::build(
            section,
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut activate = reshiki::accessibility::Activate::<Message>::new(id);
        ui.operate(&renderer, &mut operation::black_box(&mut activate));
        // The shown display's button stays pressable, with its selected
        // look, and changes nothing.
        match activate.finish() {
            operation::Outcome::Some(Message::Models3d(Action::Unchanged))
                if display == Display::TwoD => {}
            operation::Outcome::Some(Message::Models3d(Action::Show(shown))) => {
                assert_eq!(shown, display)
            }
            _ => return Err(format!("{id} did not ask to show the molecule")),
        }
    }
    Ok(())
}

fn with_model(display: Display) -> (App, Vec<u64>) {
    let (mut app, atoms, _) = drawing();
    show(&mut app, display);
    let (key, result) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(displays(&app.tab.doc), [display]);
    (app, atoms)
}

// Outdated-model warnings also run in Lite, which displays saved models
// without starting a generation job.
fn with_saved_model(display: Display) -> (App, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let mut doc = Document::from_json(include_bytes!(
        "../../../tests/fixtures/model-face-handles/glucose-model.rsk"
    ))
    .unwrap();
    let legacy = doc.clone();
    models3d::reconcile(&mut doc, &legacy);
    models3d::set_display(&mut doc, 0, display);
    let atoms = doc.models[0].linked_atoms.clone();
    app.tab.saved = doc.clone();
    app.tab.doc = doc;
    app.tab.selected = vec![atoms[0]];
    (app, atoms)
}

#[test]
fn canvas_checks_only_unchecked_visible_models_and_shares_the_results_with_properties() {
    let (mut app, atoms) = with_saved_model(Display::Both);
    for _ in 0..3 {
        app.tab.selected = atoms.clone();
        app.duplicate_selection();
    }
    let before = app.tab.doc.clone();
    let models = &mut app.tab.doc.models;
    assert_eq!(models.len(), 4);
    models[1].display = Display::TwoD;
    let affected = models[3].linked_atoms.clone();
    app.tab.doc.atom_mut(affected[2]).unwrap().element = "N".into();
    app.changed(before);
    let count = app.tab.model_stale.borrow().comparisons;
    assert!(!app.model_stale(0));
    assert_eq!(app.outdated_models(), [affected.as_slice()]);
    assert!(app.model_stale(3));
    assert_eq!(app.outdated_models(), [affected.as_slice()]);
    let cache = app.tab.model_stale.borrow();
    assert_eq!(cache.comparisons, count + 3);
    assert_eq!(cache.values, [Some(false), None, Some(false), Some(true)]);
}

#[test]
fn outdated_models_are_identified_without_requiring_selection() {
    for display in [Display::ThreeD, Display::Both] {
        let (mut app, atoms) = with_saved_model(display);
        app.tab.selected = atoms.clone();
        app.duplicate_selection();
        app.tab.selected.clear();
        assert_eq!(app.tab.doc.models.len(), 2);
        assert!(app.outdated_models().is_empty());

        let before = app.tab.doc.clone();
        app.tab.doc.atom_mut(atoms[2]).unwrap().element = "N".into();
        app.changed(before);
        let expected = app.tab.doc.models[0].linked_atoms.clone();
        assert_eq!(app.outdated_models(), vec![expected.as_slice()]);
        assert!(
            app.stale_model().is_none(),
            "No selected model is needed for the veil"
        );

        let before = app.tab.doc.clone();
        assert!(models3d::set_display(&mut app.tab.doc, 0, Display::TwoD));
        app.changed(before);
        assert!(
            app.outdated_models().is_empty(),
            "A hidden model has no veil"
        );
        let _ = app.update(Message::Undo);
        assert_eq!(app.outdated_models(), vec![expected.as_slice()]);
        let _ = app.update(Message::Undo);
        assert!(
            app.outdated_models().is_empty(),
            "Undo restores the model's currency"
        );
    }
}

#[tokio::test]
#[ignore = "Opt-in real renderer export outdated-model control"]
async fn export_outdated_show_selects_the_linked_atoms_of_a_shown_stale_model() -> Result<(), String>
{
    use iced::advanced::{renderer::Headless, widget::Operation, widget::operation};

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    for state in ["fresh", "outdated", "hidden"] {
        let (mut app, atoms) = with_model(Display::Both);
        app.tab.selected.clear();
        if state != "fresh" {
            let before = app.tab.doc.clone();
            app.tab.doc.atom_mut(atoms[2]).unwrap().element = "N".into();
            if state == "hidden" {
                models3d::set_display(&mut app.tab.doc, 0, Display::TwoD);
            }
            app.changed(before);
        }
        let mut ui = iced_runtime::UserInterface::build(
            app.export_panel(),
            iced::Size::new(340., 1000.),
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut activate = reshiki::accessibility::Activate::<Message>::new("export-outdated-show");
        ui.operate(&renderer, &mut operation::black_box(&mut activate));
        let selected = match activate.finish() {
            operation::Outcome::Some(Message::Canvas(Edit::Select(ids))) => Some(ids),
            operation::Outcome::Some(_) => return Err(format!("{state}: unexpected Show action")),
            _ => None,
        };
        assert_eq!(selected, (state == "outdated").then_some(atoms), "{state}");
    }
    Ok(())
}

#[test]
fn duplicate_copies_the_model_with_its_molecule() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    app.tab.selected = atoms.clone();
    app.duplicate_selection();
    let [original, copy] = app.tab.doc.models.as_slice() else {
        panic!("Duplicate keeps one model per molecule");
    };
    assert!(
        copy.linked_ids(&app.tab.doc)
            .iter()
            .all(|id| app.tab.selected.contains(id))
    );
    assert_eq!(copy.rotation, original.rotation);
    assert_eq!(copy.display, Display::ThreeD);
}

#[test]
fn a_background_tab_keeps_its_model_and_receives_its_result() {
    let (mut app, _) = with_model(Display::Both);
    let models = app.tab.doc.models.clone();
    let first = app.tab.id;
    let _ = app.update(Message::New);
    assert_ne!(app.tab.id, first);
    app.select_tab(0);
    assert_eq!(app.tab.id, first);
    assert_eq!(app.tab.doc.models, models);

    // A generation started here completes here while another tab is in front.
    let (mut app, _, water) = drawing();
    app.tab.selected = vec![water];
    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    let source = app.tab.id;
    let _ = app.update(Message::New);
    let _ = app.update(Message::Tab(
        source,
        Box::new(Message::Models3d(Action::Generated(key, Ok(result)))),
    ));
    assert!(app.tab.doc.models.is_empty());
    app.select_tab(0);
    assert_eq!(app.tab.id, source);
    assert_eq!(displays(&app.tab.doc), [Display::ThreeD]);
}

#[test]
fn cancelling_and_stale_results_say_so() {
    let (mut app, atoms, _) = drawing();
    show(&mut app, Display::ThreeD);
    assert_eq!(app.pending(&atoms), Some(Display::ThreeD));
    let mut reversed = atoms.clone();
    reversed.reverse();
    assert_eq!(app.pending(&reversed), Some(Display::ThreeD));
    assert_eq!(app.pending(&atoms[..1]), None);
    reversed[0] = app.tab.doc.atoms[3].id;
    assert_eq!(app.pending(&reversed), None);
    show(&mut app, Display::TwoD);
    assert!(app.tab.model_job.is_none());
    assert!(app.status.contains("canceled"), "{}", app.status);

    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(atoms[0]).unwrap().position = Point::new(-5., 3.);
    app.changed(before);
    assert_eq!(
        app.pending(&atoms),
        None,
        "a stale job is not shown as pending"
    );
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert!(app.tab.doc.models.is_empty());
    assert!(app.status.contains("not applied"), "{}", app.status);
}

#[test]
fn a_job_belongs_to_its_molecule() {
    let (mut app, atoms) = with_model(Display::Both);
    let water = app.tab.doc.atoms[3].id;
    app.tab.selected = vec![water];
    show(&mut app, Display::ThreeD);
    assert_eq!(app.pending(&[water]), Some(Display::ThreeD));
    assert_eq!(app.pending(&atoms), None);
    // The worker answers with the key it was started with.
    let (key, result) = generated(&app);

    // Switching the other molecule keeps the generation in flight.
    app.tab.selected = vec![atoms[0]];
    show(&mut app, Display::TwoD);
    assert_eq!(app.pending(&[water]), Some(Display::ThreeD));
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert!(app.tab.model_job.is_none());
    assert_eq!(displays(&app.tab.doc), [Display::TwoD, Display::ThreeD]);
}

#[test]
fn a_result_during_a_modal_edit_is_dropped_and_not_left_pending() {
    let (mut app, atoms, _) = drawing();
    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    let _ = app.update(Message::AtomText(super::super::atom_text::Action::Begin(
        Some(atoms[0]),
    )));
    assert!(app.tab.atom_text.is_some());
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert!(app.tab.model_job.is_none());
    assert!(app.tab.doc.models.is_empty());
    assert!(app.status.contains("not applied"), "{}", app.status);
}

#[test]
fn the_status_names_the_view_undo_restores() {
    let (mut app, ..) = drawing();
    show(&mut app, Display::Both);
    let (key, result) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(app.status, "Shown as 2D and 3D");
    show(&mut app, Display::TwoD);
    assert_eq!(app.status, "Shown as 2D");
    show(&mut app, Display::ThreeD);
    assert_eq!(app.status, "Shown as 3D model");
    show(&mut app, Display::Both);
    assert_eq!(app.status, "Shown as 2D and 3D");
}

fn set(app: &mut App, setting: Setting) {
    let _ = app.update(Message::Models3d(Action::Set(setting)));
}

/// The active style, look, hydrogens, background or display chosen again
/// keeps the drawing and adds no Undo step.
#[test]
fn choosing_what_is_active_again_changes_nothing() {
    let (mut app, _) = with_model(Display::ThreeD);
    let (start, doc, revision) = (frames(&app), app.tab.doc.clone(), app.tab.revision);
    let depth = doc.models[0].depth_fade;
    for setting in [
        Setting::Style(Style::BallStick),
        Setting::Look(Look::Flat),
        Setting::Hydrogens(Hydrogens::All),
        Setting::Labels(Labels::None),
        Setting::Background(Background::None),
        Setting::DepthFade(depth),
    ] {
        set(&mut app, setting);
    }
    show(&mut app, Display::ThreeD);
    let _ = app.update(Message::Models3d(Action::Unchanged));
    assert_eq!(frames(&app), start);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(app.tab.doc, doc);
}

#[test]
fn each_model_setting_is_one_undo_step_and_a_slider_drag_is_one() {
    let (mut app, _) = with_model(Display::ThreeD);
    let original = app.tab.doc.models[0].clone();
    let start = frames(&app);
    set(&mut app, Setting::Style(Style::SpaceFilling));
    set(&mut app, Setting::Look(Look::Glossy));
    set(&mut app, Setting::Hydrogens(Hydrogens::Polar));
    set(&mut app, Setting::Labels(Labels::All));
    set(&mut app, Setting::Background(Background::Card));
    set(&mut app, Setting::Background(Background::Card));
    assert_eq!(
        frames(&app),
        start + 5,
        "repeating a choice records nothing"
    );
    // A drag sends many values, then the release.
    for value in [0.4, 0.5, 0.6] {
        set(&mut app, Setting::DepthFade(value));
    }
    let _ = app.update(Message::Models3d(Action::SlideEnd));
    for value in [0.1, 0.0] {
        set(&mut app, Setting::Perspective(value));
    }
    let _ = app.update(Message::Models3d(Action::SlideEnd));
    assert_eq!(frames(&app), start + 7);
    let model = &app.tab.doc.models[0];
    assert_eq!(
        (
            model.style,
            model.look,
            model.show_hydrogens,
            model.labels,
            model.background
        ),
        (
            Style::SpaceFilling,
            Look::Glossy,
            Hydrogens::Polar,
            Labels::All,
            Background::Card
        )
    );
    assert_eq!((model.depth_fade, model.perspective), (0.6, 0.));
    assert_eq!(app.tab.doc.version, reshiki::document::MODEL_POLISH);

    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].perspective, original.perspective);
    assert_eq!(app.tab.doc.models[0].depth_fade, 0.6);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].depth_fade, original.depth_fade);
    for _ in 0..5 {
        let _ = app.update(Message::Undo);
    }
    assert_eq!(app.tab.doc.models[0], original);
}

#[test]
fn a_slider_change_without_release_does_not_join_later_steps() {
    let (mut app, _) = with_model(Display::ThreeD);
    let start = frames(&app);
    // Arrow keys and Ctrl+wheel change a slider without a release.
    set(&mut app, Setting::DepthFade(0.4));
    set(&mut app, Setting::Style(Style::Wireframe));
    set(&mut app, Setting::Perspective(0.5));
    let _ = app.update(Message::Models3d(Action::SlideEnd));
    assert_eq!(frames(&app), start + 3);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].style, Style::Wireframe);

    // Nor does Undo leave a drag to join.
    set(&mut app, Setting::DepthFade(0.2));
    let _ = app.update(Message::Undo);
    set(&mut app, Setting::Perspective(0.1));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].style, Style::Wireframe);
}

#[test]
fn different_sliders_without_release_are_separate_steps() {
    let (mut app, _) = with_model(Display::ThreeD);
    let start = frames(&app);
    let (fade, perspective) = (
        app.tab.doc.models[0].depth_fade,
        app.tab.doc.models[0].perspective,
    );
    // Arrow keys on Depth fade, then on Perspective, with no release between.
    set(&mut app, Setting::DepthFade(0.4));
    set(&mut app, Setting::DepthFade(0.5));
    set(&mut app, Setting::Perspective(0.6));
    set(&mut app, Setting::Perspective(0.7));
    assert_eq!(frames(&app), start + 2);
    let _ = app.update(Message::Undo);
    let model = &app.tab.doc.models[0];
    assert_eq!((model.depth_fade, model.perspective), (0.5, perspective));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].depth_fade, fade);
}

#[test]
fn changing_a_model_keeps_another_generation_in_flight() {
    let (mut app, atoms) = with_model(Display::Both);
    let water = app.tab.doc.atoms[3].id;
    app.tab.selected = vec![water];
    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    app.tab.selected = vec![atoms[0]];
    set(&mut app, Setting::Style(Style::Stick));
    set(&mut app, Setting::DepthFade(0.3));
    assert_eq!(app.pending(&[water]), Some(Display::ThreeD));
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(displays(&app.tab.doc), [Display::Both, Display::ThreeD]);
}

#[test]
fn reset_view_restores_the_opening_view() {
    let (mut app, _) = with_model(Display::Both);
    let opening = app.tab.doc.models[0].rotation;
    let before = app.tab.doc.clone();
    app.tab.doc.models[0].rotation = [0., 1., 0., 0.];
    app.changed(before);
    let start = frames(&app);
    set(&mut app, Setting::ResetView);
    assert_eq!(app.tab.doc.models[0].rotation, opening);
    assert_eq!(frames(&app), start + 1);
}

#[test]
fn turning_and_resizing_a_model_are_one_undo_step_each() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    let water = app.tab.doc.atoms[3].id;
    let model = app.tab.doc.models[0].clone();
    // A generation for another molecule survives both.
    app.tab.selected = vec![water];
    show(&mut app, Display::Both);
    let (key, result) = generated(&app);
    let start = frames(&app);
    let drawn = app.tab.doc.atoms.clone();

    let rotation = reshiki::models3d::turn(model.rotation, 40., -12., false);
    app.edit(Edit::ModelView {
        atoms: atoms.clone(),
        rotation,
    });
    assert_eq!(app.tab.doc.models[0].rotation, rotation);
    let (lo, _) = reshiki::models3d::frame(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    app.edit(Edit::ResizeModels {
        ids: atoms.clone(),
        pivot: lo,
        scale: 2.,
    });
    assert_eq!(app.tab.doc.models[0].size, model.size * 2.);
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(frames(&app), start + 2);
    assert_eq!(app.tab.doc.atoms, drawn, "the drawing stays");

    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    assert_eq!(displays(&app.tab.doc), [Display::ThreeD, Display::Both]);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].size, model.size * 2.);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].size, model.size);
    assert_eq!(app.tab.doc.models[0].rotation, rotation);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0], model);
}

#[test]
fn from_the_3d_view_flattens_the_turned_model_in_one_step() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    let original = app.tab.doc.clone();
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    app.edit(Edit::ModelView {
        atoms: atoms.clone(),
        rotation: [quarter, 0., quarter, 0.],
    });
    let start = frames(&app);
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(!app.error, "{}", app.status);
    assert_eq!(frames(&app), start + 1);
    let doc = &app.tab.doc;
    assert_eq!(displays(doc), [Display::TwoD], "the model is kept");
    assert_eq!(doc.bonds, original.bonds);
    // The conformer runs along x; turned a quarter about y, x becomes depth.
    let model = &doc.models[0];
    let depths: Vec<_> = atoms
        .iter()
        .map(|id| doc.atom(*id).unwrap().depth)
        .collect();
    assert!(depths.windows(2).all(|d| d[1] < d[0]), "{depths:?}");
    assert_ne!(doc.atoms, original.atoms);
    // Far bonds are lighter, as after 3D optimize.
    assert!(
        doc.depth_appearance
            .iter()
            .any(|s| atoms.iter().all(|id| s.atoms.contains(id)))
    );
    assert_eq!(model.rotation, [quarter, 0., quarter, 0.]);
    assert!(
        app.status.starts_with("Shown as 2D from the 3D view"),
        "{}",
        app.status
    );
    let _ = app.update(Message::Undo);
    assert_eq!(displays(&app.tab.doc), [Display::ThreeD]);
    assert_eq!(app.tab.doc.atoms, original.atoms);
}

#[test]
fn imported_haptic_cluster_flattens_through_the_normal_view_action() {
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    let model = &app.tab.doc.models[0];
    let rotation = models3d::turn(model.rotation, 37., -24., false);
    let atoms = model.linked_ids(&app.tab.doc);
    app.edit(Edit::ModelView { atoms, rotation });
    assert_eq!(
        app.tab.doc.models.len(),
        1,
        "turning preserves the imported model"
    );
    app.tab.doc.models[0].size *= 1.4;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
    assert_eq!(app.tab.doc.models[0].layout, Layout::View);
    assert_eq!(app.tab.doc.models[0].rotation, before.models[0].rotation);
    assert_eq!(app.tab.doc.models[0].size, before.models[0].size);
    assert_eq!(
        app.tab.doc.models[0].frame_positions(),
        before.models[0].frame_positions()
    );
    assert_eq!(app.tab.doc.atoms.len(), 28);
    assert_eq!(app.tab.doc.models[0].hydrogens.len(), 30);
    assert_eq!(
        app.tab
            .doc
            .atoms
            .iter()
            .filter(|a| a.element == "H")
            .count(),
        4
    );
    let sources = app.tab.doc.models[0].frame_sources();
    assert_eq!(
        reshiki::science::frame_bonds(&app.tab.doc, &sources).unwrap(),
        reshiki::science::frame_bonds(&before, &before.models[0].frame_sources()).unwrap()
    );
    assert_ne!(app.tab.doc.atoms, before.atoms);
    app.tab.doc.validate().unwrap();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.models, before.models);
}

#[test]
fn normal_2d_conversion_keeps_imported_geometry_calculations_and_native_editing() {
    use reshiki::{qcdata, science};

    for (xyz, fixed_length_pt) in [
        (
            include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz"),
            14.4,
        ),
        (
            include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gfn2.xyz"),
            19.2,
        ),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
        app.tab.doc.drawing_style.set_bond_length(fixed_length_pt);
        let atom = app.tab.doc.models[0].linked_atoms[0];
        app.tab.selected = vec![atom];
        let launch = science::launch(&app.tab.doc, atom, 0, 1).unwrap();
        let result: qcdata::CalcResult = serde_json::from_value(serde_json::json!({
            "frame": launch.frame.hash(), "task": "energy", "settings": {"imported": {}},
            "provenance": {"program": "test", "source": {"imported": {
                "format": "xyz", "file_name": "cluster.xyz", "job": 0
            }}}, "status": "converged", "energy_hartree": -100.0,
        }))
        .unwrap();
        science::attach(&mut app.tab.doc, &launch, vec![], result).unwrap();
        let before = app.tab.doc.clone();
        let start = frames(&app);
        show(&mut app, Display::TwoD);
        assert!(!app.error, "{}", app.status);
        assert_eq!(frames(&app), start + 1);
        assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
        assert_eq!(app.tab.doc.models[0].layout, Layout::Original);
        assert!(app.tab.doc.models[0].drawn.is_some());
        assert_ne!(
            app.tab.doc.atoms, before.atoms,
            "normal 2D converts the imported projection"
        );
        assert_eq!(
            app.tab.doc.models[0].frame_positions(),
            before.models[0].frame_positions()
        );
        assert_eq!(
            science::frame_bonds(&app.tab.doc, &app.tab.doc.models[0].frame_sources()).unwrap(),
            science::frame_bonds(&before, &before.models[0].frame_sources()).unwrap(),
        );
        assert_eq!(app.tab.doc.science.frames, before.science.frames);
        assert_eq!(app.tab.doc.science.results, before.science.results);
        assert_eq!(app.tab.doc.science.attachments.len(), 1);
        assert_eq!(
            app.tab.doc.science.attachments[0].atoms,
            app.tab.doc.models[0].frame_sources()
        );
        assert_eq!(
            app.tab.doc.science.attachments[0].freshness(&app.tab.doc),
            science::Freshness::Current
        );
        app.tab.doc.validate().unwrap();
        let converted = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, converted);

        app.tab.doc = Document::from_native_file(&converted.file_json().unwrap()).unwrap();
        app.tab.path = Some("converted.rsk".into());
        assert_eq!(app.tab.doc.drawing_style, before.drawing_style);
        let doc = &app.tab.doc;
        let frame = &doc.models[0].atoms;
        assert_eq!(frame.len(), 26); // Two Ru, four hydrides and twenty ligand carbons.
        for (index, p) in frame.iter().enumerate() {
            for q in &frame[index + 1..] {
                let a = doc.atom(p.id).unwrap();
                let b = doc.atom(q.id).unwrap();
                let angstrom = (p.xyz[0] - q.xyz[0])
                    .hypot(p.xyz[1] - q.xyz[1])
                    .hypot(p.xyz[2] - q.xyz[2]);
                let length_pt = a.position.distance(b.position).hypot(a.depth - b.depth)
                    * doc.drawing_style.points_per_world();
                let expected_pt = angstrom * fixed_length_pt / 1.54;
                assert!(
                    (length_pt - expected_pt).abs() < 0.001,
                    "{}–{} measures {length_pt} pt including depth, expected {expected_pt}",
                    a.id,
                    b.id
                );
            }
        }
        let diagram = app.tab.doc.atoms.clone();
        show(&mut app, Display::ThreeD);
        show(&mut app, Display::TwoD);
        assert_eq!(
            app.tab.doc.atoms, diagram,
            "save/reopen and toggling keep the native drawing"
        );
        assert_eq!(
            app.tab.doc.models[0].frame_positions(),
            before.models[0].frame_positions()
        );
    }
}

#[test]
fn ordinary_file_projection_uses_the_same_theme_ruler_with_or_without_carbon() {
    for (xyz, distance) in [
        ("2\nC–C reference\nC 0 0 0\nC 1.54 0 0\n", 1.54_f32),
        ("2\nhydrogen chloride\nH 0 0 0\nCl 1.27 0 0\n", 1.27),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.path = Some("original.xyz".into());
        app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
        app.tab.doc.drawing_style.set_bond_length(19.2);
        app.tab.selected = vec![app.tab.doc.atoms[0].id];
        let model = &mut app.tab.doc.models[0];
        model.rotation = models3d::turn(model.rotation, 32., 24., false);
        let before = app.tab.doc.clone();

        for action in [Action::Show(Display::TwoD), Action::Flatten] {
            let _ = app.update(Message::Models3d(action));
            assert!(!app.error, "{}", app.status);
            let doc = &app.tab.doc;
            let [a, b] = doc.atoms.as_slice() else {
                panic!("expected the two imported atoms")
            };
            let in_plane = a.position.distance(b.position);
            let expected = distance * doc.drawing_style.bond_length_world / 1.54;
            assert!(
                in_plane < expected - 0.01,
                "the camera tilt should foreshorten the bond"
            );
            assert!((in_plane.hypot(a.depth - b.depth) - expected).abs() < 0.001);
            assert_eq!(
                doc.models[0].frame_positions(),
                before.models[0].frame_positions()
            );
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, before);
        }
    }
}

#[test]
fn layout_choices_keep_native_edits_without_flattening() {
    for reopen in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read(
            "xyz",
            include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz"),
        )
        .unwrap()
        .0;
        app.tab.selected = vec![app.tab.doc.atoms[0].id];
        show(&mut app, Display::TwoD);
        assert!(app.tab.doc.models[0].drawn.is_some());
        if reopen {
            app.tab.doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
            app.tab.path = Some("converted.rsk".into());
        }
        let methyl = app
            .tab
            .doc
            .atoms
            .iter()
            .find(|atom| {
                atom.element == "C"
                    && app
                        .tab
                        .doc
                        .bonds
                        .iter()
                        .filter(|bond| bond.a == atom.id || bond.b == atom.id)
                        .count()
                        == 1
            })
            .unwrap()
            .id;
        app.tab.selected = vec![methyl];
        let _ = app.update(Message::Canvas(Edit::Move(vec![methyl], 8., -6.)));
        assert!(!app.model_stale(0), "a drawing edit keeps its 3D model");
        let edited = app.tab.doc.clone();
        let expected = edited.atom(methyl).unwrap().position;
        let start = frames(&app);
        let _ = app.update(Message::Models3d(Action::Layout(Layout::View)));
        assert_eq!(app.tab.doc.atoms, edited.atoms);
        let from_view = app.tab.doc.clone();
        let _ = app.update(Message::Models3d(Action::Layout(Layout::Original)));
        assert_eq!(
            app.tab.doc.atom(methyl).unwrap().position,
            expected,
            "choosing layouts without flattening preserves the fresh edit"
        );
        assert_eq!(app.tab.doc.atoms, edited.atoms);
        assert_eq!(app.tab.doc.bonds, edited.bonds);
        assert_eq!(
            app.tab.doc.models[0].frame_positions(),
            edited.models[0].frame_positions()
        );
        assert_eq!(frames(&app), start + 2);
        let original = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, from_view);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, original);
    }
}

#[test]
fn normal_2d_keeps_existing_authored_and_legacy_native_positions() {
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    for legacy in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
        app.tab.selected = vec![app.tab.doc.atoms[0].id];
        if legacy {
            app.tab.path = Some("authored.rsk".into());
        } else {
            show(&mut app, Display::Both);
        }
        app.tab.doc.atoms[0].position.x += 72.;
        let authored = app.tab.doc.atoms.clone();
        if !legacy {
            show(&mut app, Display::ThreeD);
        }
        show(&mut app, Display::TwoD);
        assert_eq!(app.tab.doc.atoms, authored);
    }
}

fn expected_flat_projection(mut expected: Document) -> Document {
    let model = expected.models[0].clone();
    let atoms = model.linked_ids(&expected);
    let centre = reshiki::editing::center(&expected, &atoms);
    models3d::lay_out_flat(&mut expected, &model);
    let projected = reshiki::editing::center(&expected, &atoms);
    expected.translate(&atoms, centre.x - projected.x, centre.y - projected.y);
    expected
}

#[test]
fn explicit_camera_flatten_keeps_projected_hydride_positions() {
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let model = app.tab.doc.models[0].clone();
    let mut expected = app.tab.doc.clone();
    fold_imported_model_hydrogens(&mut expected, 0, &model);
    let expected = expected_flat_projection(expected);
    let _ = app.update(Message::Models3d(Action::Flatten));
    for atom in expected.atoms.iter().filter(|atom| atom.element == "H") {
        let actual = app.tab.doc.atom(atom.id).unwrap();
        assert_eq!(actual.position, atom.position);
        assert_eq!(actual.depth, atom.depth);
    }
}

#[test]
#[ignore = "Opt-in XYZ to normal 2D command export; needs RESHIKI_CLUSTER_INPUT/OUTPUT"]
fn manual_export_imported_cluster_from_normal_2d_action() {
    use crate::app::command_palette::Action as Commands;

    let input = std::env::var("RESHIKI_CLUSTER_INPUT").expect("RESHIKI_CLUSTER_INPUT");
    let output = std::env::var("RESHIKI_CLUSTER_OUTPUT").expect("RESHIKI_CLUSTER_OUTPUT");
    let xyz = std::fs::read_to_string(&input).unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", &xyz).unwrap().0;
    if let Ok(points) = std::env::var("RESHIKI_CLUSTER_BOND_LENGTH_PT") {
        app.tab
            .doc
            .drawing_style
            .set_bond_length(points.parse().unwrap());
    }
    app.tab.path = Some(input.into());
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let original = app.tab.doc.clone();
    let original_positions = original.models[0].frame_positions();
    let start = frames(&app);
    for action in [
        Commands::Open,
        Commands::Query("Show as 2D drawing".into()),
        Commands::Submit,
    ] {
        let _ = app.update(Message::Commands(action));
    }
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
    assert_eq!(app.tab.doc.models[0].layout, Layout::Original);
    assert!(
        app.tab.doc.models[0].drawn.is_some(),
        "normal action must run the converter"
    );
    if models3d::can_draw_coordination_diagram(&original, &original.models[0]) {
        assert_ne!(app.tab.doc.atoms, original.atoms);
    } else {
        // Plain XYZ imports already use this projection at the default scale.
        assert_eq!(app.tab.doc.atoms, expected_flat_projection(original).atoms);
    }
    assert_eq!(app.tab.doc.models[0].frame_positions(), original_positions);
    assert_eq!(frames(&app), start + 1);
    let doc = &app.tab.doc;
    doc.validate().unwrap();
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(format!("{output}/drawing.rsk"), doc.file_json().unwrap()).unwrap();
    for format in ["svg", "png"] {
        let figure = reshiki::export::clipboard_figure_with_drawing(
            doc,
            format,
            reshiki::export::Background::Color([255; 3]),
            300,
            None,
        )
        .unwrap();
        std::fs::write(format!("{output}/drawing.{format}"), figure.bytes).unwrap();
    }
    println!(
        "{output}: normal 2D command · {} drawing atoms · {} retained frame atoms",
        doc.atoms.len(),
        original_positions.len()
    );
}

#[test]
fn flattening_an_imported_carbonyl_keeps_the_frame_through_save_restore_and_history() {
    use reshiki::{qcdata, science};
    let xyz = include_str!("../../../tests/fixtures/xtb/caffeine.xyz");
    for choose_layout in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
        let model = &app.tab.doc.models[0];
        let frame = model.frame_positions();
        let ids = model.linked_ids(&app.tab.doc);
        let rotation = models3d::turn(model.rotation, 35., -25., false);
        app.set_selection(vec![ids[0]]);
        app.edit(Edit::ModelView {
            atoms: ids.clone(),
            rotation,
        });
        if choose_layout {
            let _ = app.update(Message::Models3d(Action::Layout(Layout::View)));
        }
        let launch = science::launch(&app.tab.doc, ids[0], 0, 1).unwrap();
        let result: qcdata::CalcResult = serde_json::from_value(serde_json::json!({
            "frame": launch.frame.hash(), "task": "energy", "settings": {"imported": {}},
            "provenance": {"program": "test", "source": {"imported": {
                "format": "xyz", "file_name": "caffeine.xyz", "job": 0
            }}}, "status": "converged", "energy_hartree": -100.0,
        }))
        .unwrap();
        science::attach(&mut app.tab.doc, &launch, vec![], result).unwrap();
        let original = app.tab.doc.clone();
        assert!(
            original
                .bonds
                .iter()
                .any(|b| b.order == 2 && !b.stereo_authoritative)
        );
        let start = frames(&app);
        let _ = app.update(Message::Models3d(Action::Flatten));
        assert!(!app.error, "{}", app.status);
        assert_eq!(frames(&app), start + 1);
        assert_eq!(
            displays(&app.tab.doc),
            [Display::TwoD],
            "a projection must not delete the imported model"
        );
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .any(|b| b.order == 2 && b.stereo_authoritative && b.stereo.is_none())
        );
        let flat = app.tab.doc.clone();
        assert_eq!(
            flat.science.attachments[0].freshness(&flat),
            science::Freshness::Current
        );
        assert_eq!(flat.models[0].frame_positions(), frame);
        assert_eq!(flat.models[0].layout, Layout::View);
        assert!(flat.models[0].drawn.is_some());
        assert_eq!(flat.models[0].linked_ids(&flat), ids);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, original);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, flat);
        let (mut reopened, _) = App::new();
        reopened.tab.busy = false;
        reopened.tab.doc = Document::from_native_file(&flat.file_json().unwrap()).unwrap();
        reopened.set_selection(vec![ids[0]]);
        let _ = reopened.update(Message::Models3d(Action::Layout(Layout::Original)));
        assert!(!reopened.error, "{}", reopened.status);
        assert_eq!(displays(&reopened.tab.doc), [Display::TwoD]);
        for &id in &ids {
            let from = original.atom(id).unwrap();
            let restored = reopened.tab.doc.atom(id).unwrap();
            assert!(from.position.distance(restored.position) < 1e-3);
        }
        show(&mut reopened, Display::Both);
        let doc = &reopened.tab.doc;
        assert_eq!(displays(doc), [Display::Both]);
        assert_eq!(doc.models[0].frame_positions(), frame);
        assert_eq!(doc.models[0].rotation, rotation);
        assert_eq!(doc.science.results, original.science.results);
        assert_eq!(doc.science.frames, original.science.frames);
        assert_eq!(
            doc.science.attachments[0].freshness(doc),
            science::Freshness::Current
        );
        doc.validate().unwrap();
    }
}

#[test]
fn restoring_a_layout_can_capture_unspecified_stereo_without_losing_an_import() {
    let xyz = include_str!("../../../tests/fixtures/xtb/caffeine.xyz");
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    let frame = app.tab.doc.models[0].frame_positions();
    app.set_selection(vec![app.tab.doc.atoms[0].id]);
    show(&mut app, Display::TwoD);
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
    assert!(app.tab.doc.models[0].drawn.is_some());
    for layout in [Layout::View, Layout::Original] {
        let _ = app.update(Message::Models3d(Action::Layout(layout)));
        assert!(!app.error, "{}", app.status);
        assert_eq!(displays(&app.tab.doc), [Display::TwoD], "{layout:?}");
        assert_eq!(app.tab.doc.models[0].frame_positions(), frame);
    }
}

#[test]
fn a_linear_molecule_keeps_xyz_coordinates_and_pdb_site_labels_when_flattened() {
    let pdb = [
        "HETATM    1  C1  LIG A   1       0.000   0.000   0.000  1.00 10.00           C",
        "HETATM    2  O2  LIG A   1       1.160   0.000   0.000  1.00 10.00           O",
        "HETATM    3  O3  LIG A   1      -1.160   0.000   0.000  1.00 10.00           O",
    ]
    .join("\n");
    let xyz = "3\nCO2\nC 0 0 0\nO 1.16 0 0\nO -1.16 0 0\n";
    for (format, input) in [("xyz", xyz), ("pdb", pdb.as_str())] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read(format, input).unwrap().0;
        let original = app.tab.doc.models[0].clone();
        assert_eq!(
            app.tab.doc.bonds.iter().filter(|b| b.order == 2).count(),
            2,
            "{format}"
        );
        assert_eq!(!original.sites.is_empty(), format == "pdb");
        app.set_selection(vec![app.tab.doc.atoms[0].id]);
        let _ = app.update(Message::Models3d(Action::Flatten));
        assert!(!app.error, "{}", app.status);
        assert_eq!(displays(&app.tab.doc), [Display::TwoD], "{format}");
        assert_eq!(
            app.tab.doc.models[0].frame_positions(),
            original.frame_positions()
        );
        assert_eq!(app.tab.doc.models[0].sites, original.sites);
    }
}

#[test]
fn ordinary_imported_molecule_flatten_keeps_the_prepared_stereo_path() {
    let xyz =
        "5\nchiral carbon\nC 0 0 0\nF 0.8 0.8 0.8\nCl -1 -1 1\nBr -1 1 -1\nH 0.63 -0.63 -0.63\n";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    let atoms = app.tab.doc.models[0].linked_ids(&app.tab.doc);
    app.tab.selected = atoms.clone();
    let model = &mut app.tab.doc.models[0];
    assert!(model.is_file_derived());
    model.rotation = models3d::turn(model.rotation, 31., -19., false);
    let prepared = Prepared::new(&app.tab.doc, &atoms)
        .or_else(|_| Prepared::relaxed(&app.tab.doc, &atoms))
        .unwrap();
    let expected = prepared.flattened(&app.tab.doc.models[0]).unwrap();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(!app.error, "{}", app.status);
    assert_eq!(
        app.tab.doc.atoms.len(),
        5,
        "ordinary explicit H is not folded by cluster policy"
    );
    assert!(app.tab.doc.models[0].hydrogens.is_empty());
    for (atom, expected) in app.tab.doc.atoms.iter().zip(&expected.atoms) {
        assert_eq!(
            (atom.id, atom.position, atom.depth, &atom.stereo),
            (
                expected.id,
                expected.position,
                expected.depth,
                &expected.stereo
            )
        );
    }
    assert_eq!(app.tab.doc.bonds, expected.bonds);
    assert_eq!(
        app.tab.doc.models[0].frame_positions(),
        before.models[0].frame_positions()
    );
    app.tab.doc.validate().unwrap();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn imported_multifragment_and_monoatomic_files_flatten_from_their_retained_frame() {
    for (name, xyz, assembly, charges) in [
        (
            "paired waters",
            "6\ntwo separate water molecules\nO 0 0 0\nH 0.9572 0 0\nH -0.239987 0.926627 0\nO 5 0.5 1.2\nH 5.9572 0.5 1.2\nH 4.760013 1.426627 1.2\n",
            true,
            vec![],
        ),
        (
            "ammonium counterion",
            "6\nammonium and chloride\nN 0 0 0\nH 0.63 0.63 0.63\nH -0.63 -0.63 0.63\nH -0.63 0.63 -0.63\nH 0.63 -0.63 -0.63\nCl 5 0 0\n",
            true,
            vec![(0, 1), (5, -1)],
        ),
        (
            "separate ions",
            "2\nsodium and chloride\nNa 0 0 0\nCl 5 0 0\n",
            true,
            vec![(0, 1), (1, -1)],
        ),
        ("helium atom", "1\nhelium\nHe 3.2 -0.6 0.8\n", false, vec![]),
        (
            "chloride ion",
            "1\nchloride\nCl 3.2 -0.6 0.8\n",
            false,
            vec![(0, -1)],
        ),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
        // XYZ has no formal-charge column; imported sites can be charged in
        // the editor without replacing their retained geometry.
        for (index, charge) in charges {
            app.tab.doc.atoms[index].charge = charge;
        }
        assert_eq!(app.tab.doc.models.len(), 1);
        assert!(app.tab.doc.models[0].is_file_derived());
        let atoms = app.tab.doc.models[0].linked_ids(&app.tab.doc);
        app.tab.selected = atoms.clone();
        let model = &mut app.tab.doc.models[0];
        model.rotation = models3d::turn(model.rotation, 31., -19., false);
        let prepared = Prepared::new(&app.tab.doc, &atoms)
            .or_else(|_| Prepared::relaxed(&app.tab.doc, &atoms));
        let expected = if assembly {
            assert!(
                matches!(prepared, Err(geometry::Error::Selection(_))),
                "{name}"
            );
            None
        } else {
            Some(prepared.unwrap().flattened(&app.tab.doc.models[0]).unwrap())
        };
        let before = app.tab.doc.clone();
        let _ = app.update(Message::Models3d(Action::Flatten));
        assert!(!app.error, "{name}: {}", app.status);
        assert_eq!(app.tab.doc.atoms.len(), before.atoms.len(), "{name}");
        assert_eq!(app.tab.doc.bonds, before.bonds, "{name}");
        assert_eq!(
            app.tab.doc.models[0].frame_positions(),
            before.models[0].frame_positions(),
            "{name}"
        );
        assert_eq!(
            app.tab.doc.models[0].frame_sources(),
            before.models[0].frame_sources(),
            "{name}"
        );
        assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
        assert_eq!(app.tab.doc.models[0].layout, Layout::View);
        for (atom, source) in app.tab.doc.atoms.iter().zip(&before.atoms) {
            assert_eq!(
                (atom.id, &atom.element, atom.charge),
                (source.id, &source.element, source.charge)
            );
            assert!(atom.position.is_finite() && atom.depth.is_finite());
        }
        if let Some(expected) = expected {
            for (atom, expected) in app.tab.doc.atoms.iter().zip(&expected.atoms) {
                assert_eq!(
                    (atom.position, atom.depth, &atom.stereo),
                    (expected.position, expected.depth, &expected.stereo),
                    "{name}"
                );
            }
        }
        app.tab.doc.validate().unwrap();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before, "{name}");
    }
}

#[test]
fn generated_multifragment_models_keep_the_prepared_selection_rejection() {
    let xyz = "2\ntwo separate oxygens\nO 0 0 0\nO 5 0 0\n";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    let placed = app.tab.doc.models[0].atoms.clone();
    app.tab.doc.models[0] = models3d::Model3d::new(
        &app.tab.doc,
        placed,
        vec![],
        models3d::ForceField::default(),
    );
    models3d::set_display(&mut app.tab.doc, 0, Display::ThreeD);
    assert!(!app.tab.doc.models[0].is_file_derived());
    app.tab.selected = app.tab.doc.models[0].linked_ids(&app.tab.doc);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(app.error);
    assert!(
        app.status
            .contains("Select atoms or a bond in one molecule"),
        "{}",
        app.status
    );
    assert_eq!(app.tab.doc, before);
}

#[test]
fn multinuclear_hydride_models_without_haptic_rings_flatten_directly() {
    let xyz = "6\nmetal hydride core\nRu -1.2 0 0\nRu 1.2 0 0\nH 0 -1.1 0\nH 0 1.1 0\nH 0 0 -1.1\nH 0 0 1.1\n";
    for generated in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
        assert!(app.tab.doc.atoms.iter().all(|a| a.attachment.is_none()));
        if generated {
            let placed = app.tab.doc.models[0].atoms.clone();
            app.tab.doc.models[0] = models3d::Model3d::new(
                &app.tab.doc,
                placed,
                vec![],
                models3d::ForceField::default(),
            );
            assert!(!app.tab.doc.models[0].is_file_derived());
        }
        app.tab.doc.models[0].rotation = [1., 0., 0., 0.];
        models3d::set_display(&mut app.tab.doc, 0, Display::ThreeD);
        let atoms = app.tab.doc.models[0].linked_ids(&app.tab.doc);
        app.tab.selected = atoms;
        let before = app.tab.doc.clone();
        let mut expected = before.clone();
        let model = expected.models[0].clone();
        let atoms = model.linked_ids(&expected);
        let centre = reshiki::editing::center(&expected, &atoms);
        models3d::lay_out_flat(&mut expected, &model);
        let projected = reshiki::editing::center(&expected, &atoms);
        expected.translate(&atoms, centre.x - projected.x, centre.y - projected.y);
        let _ = app.update(Message::Models3d(Action::Flatten));
        assert!(!app.error, "generated={generated}: {}", app.status);
        let hydrogens: Vec<_> = app
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| a.element == "H")
            .collect();
        for atom in hydrogens {
            let projected = expected.atom(atom.id).unwrap();
            assert_eq!(atom.position, projected.position);
            assert_eq!(atom.depth, projected.depth);
        }
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_eq!(
            app.tab.doc.models[0].frame_positions(),
            before.models[0].frame_positions()
        );
        app.tab.doc.validate().unwrap();
    }
}

#[test]
fn duplicated_cluster_flatten_folds_only_selected_model_and_preserves_calculations() {
    use reshiki::{qcdata, science};
    let xyz = include_str!("../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz");
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    app.tab.selected = app.tab.doc.models[0].linked_ids(&app.tab.doc);
    app.duplicate_selection();
    assert_eq!(app.tab.doc.models.len(), 2);
    assert!(!app.error, "{}", app.status);
    let shifted: Vec<_> = app.tab.doc.models[1]
        .frame_positions()
        .into_iter()
        .map(|p| p.map(f64::from))
        .map(|[x, y, z]| [x + 0.25, y, z])
        .collect();
    assert!(app.tab.doc.models[1].set_frame_positions(&shifted));
    for index in 0..2 {
        let atom = app.tab.doc.models[index].linked_atoms[0];
        let launch = science::launch(&app.tab.doc, atom, 0, 1).unwrap();
        assert_eq!(launch.atoms, app.tab.doc.models[index].frame_sources());
        let result: qcdata::CalcResult = serde_json::from_value(serde_json::json!({
            "frame": launch.frame.hash(), "task": "energy", "settings": {"imported": {}},
            "provenance": {"program": "test", "source": {"imported": {
                "format": "xyz", "file_name": "cluster.xyz", "job": index
            }}}, "status": "converged", "energy_hartree": -100.0 - index as f64,
        }))
        .unwrap();
        science::attach(&mut app.tab.doc, &launch, vec![], result).unwrap();
    }
    assert_ne!(
        app.tab.doc.science.attachments[0].frame,
        app.tab.doc.science.attachments[1].frame
    );
    app.tab.selected = app.tab.doc.models[1].linked_ids(&app.tab.doc);
    let before = app.tab.doc.clone();
    let untouched: std::collections::HashSet<_> =
        before.models[0].linked_atoms.iter().copied().collect();
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 2);
    assert_eq!(app.tab.doc.models[0], before.models[0]);
    assert_eq!(app.tab.doc.models[1].atoms.len(), 26);
    assert_eq!(app.tab.doc.models[1].hydrogens.len(), 30);
    assert_eq!(app.tab.doc.atoms.len(), 86);
    let original_atoms: Vec<_> = before
        .atoms
        .iter()
        .filter(|a| untouched.contains(&a.id))
        .collect();
    let remaining_atoms: Vec<_> = app
        .tab
        .doc
        .atoms
        .iter()
        .filter(|a| untouched.contains(&a.id))
        .collect();
    assert_eq!(remaining_atoms, original_atoms);
    let original_bonds: Vec<_> = before
        .bonds
        .iter()
        .filter(|b| untouched.contains(&b.a))
        .collect();
    let remaining_bonds: Vec<_> = app
        .tab
        .doc
        .bonds
        .iter()
        .filter(|b| untouched.contains(&b.a))
        .collect();
    assert_eq!(remaining_bonds, original_bonds);
    assert_eq!(
        app.tab.doc.science.attachments[0],
        before.science.attachments[0]
    );
    assert_eq!(
        app.tab.doc.science.attachments[1].atoms,
        app.tab.doc.models[1].frame_sources()
    );
    for (current, prior) in app
        .tab
        .doc
        .science
        .results
        .iter()
        .zip(&before.science.results)
    {
        assert!(Arc::ptr_eq(&current.result, &prior.result));
    }
    for attachment in &app.tab.doc.science.attachments {
        assert_eq!(
            attachment.freshness(&app.tab.doc),
            science::Freshness::Current
        );
    }
    let selected = app.tab.doc.models[1].linked_atoms[0];
    let launch = science::launch(&app.tab.doc, selected, 0, 1).unwrap();
    assert_eq!(launch.atoms, app.tab.doc.science.attachments[1].atoms);
    assert_eq!(launch.frame.hash(), before.science.attachments[1].frame);
    assert_eq!(
        app.tab.doc.models[1].frame_positions(),
        before.models[1].frame_positions()
    );
    app.tab.doc.validate().unwrap();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
#[ignore = "manual editable import/Flatten/export QA; paths supplied through environment"]
fn manual_export_imported_cluster_from_normal_flatten_action() {
    let input = std::env::var("RESHIKI_CLUSTER_INPUT").expect("RESHIKI_CLUSTER_INPUT");
    let output = std::env::var("RESHIKI_CLUSTER_OUTPUT").expect("RESHIKI_CLUSTER_OUTPUT");
    let xyz = std::fs::read_to_string(input).unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", &xyz).unwrap().0;
    if let Ok(camera) = std::env::var("RESHIKI_CLUSTER_QUATERNION") {
        let values: Vec<f32> = camera.split(',').map(|v| v.parse().unwrap()).collect();
        let rotation: [f32; 4] = values.try_into().expect("four quaternion values");
        let atoms = app.tab.doc.models[0].linked_ids(&app.tab.doc);
        app.edit(Edit::ModelView { atoms, rotation });
        assert!(!app.error, "{}", app.status);
    }
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    doc.validate().unwrap();
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(format!("{output}/drawing.rsk"), doc.file_json().unwrap()).unwrap();
    for format in ["svg", "png", "pdf"] {
        let figure = reshiki::export::clipboard_figure_with_drawing(
            doc,
            format,
            reshiki::export::Background::Color([255; 3]),
            300,
            None,
        )
        .unwrap();
        std::fs::write(format!("{output}/drawing.{format}"), figure.bytes).unwrap();
    }
    println!(
        "{output}: {} drawing atoms, {} model atoms, {} model H",
        doc.atoms.len(),
        doc.models[0].atoms.len(),
        doc.models[0].hydrogens.len()
    );
}

#[test]
fn the_frame_keeps_its_place_through_2d_and_back() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    let frame = |app: &App| reshiki::models3d::frame(&app.tab.doc, &app.tab.doc.models[0]);
    let (lo, _) = frame(&app).unwrap();
    app.edit(Edit::ResizeModels {
        ids: atoms.clone(),
        pivot: lo,
        scale: 1.5,
    });
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    app.edit(Edit::ModelView {
        atoms,
        rotation: [quarter, 0., quarter, 0.],
    });
    let placed = frame(&app).unwrap();
    let near = |app: &App| {
        let (a, b) = frame(app).unwrap();
        [
            a.x - placed.0.x,
            a.y - placed.0.y,
            b.x - placed.1.x,
            b.y - placed.1.y,
        ]
        .iter()
        .all(|d| d.abs() < 1e-3)
    };
    let drawn = app.tab.doc.atoms.clone();
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert_ne!(app.tab.doc.atoms, drawn, "flattened");
    show(&mut app, Display::ThreeD);
    assert!(near(&app), "from the 3D view and back");
    show(&mut app, Display::TwoD);
    assert_eq!(app.tab.doc.atoms, drawn, "the drawing restored");
    show(&mut app, Display::ThreeD);
    assert!(near(&app), "from the original drawing and back");
}

#[test]
fn flattening_keeps_drawn_stereo_and_the_model() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let c = doc.add_atom("C", Point::default());
    let f = doc.add_atom("F", Point::new(0., -36.));
    let cl = doc.add_atom("Cl", Point::new(31., 18.));
    let br = doc.add_atom("Br", Point::new(-31., 18.));
    doc.add_bond(c, f, 1, "wedge");
    doc.add_bond(c, cl, 1, "plain");
    doc.add_bond(c, br, 1, "plain");
    app.tab.selected = vec![c];
    show(&mut app, Display::ThreeD);
    let (key, result) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert!(!app.error, "{}", app.status);
    // A model is dropped when its molecule's perceived stereo changes.
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
}

#[test]
fn the_2d_buttons_follow_the_chosen_layout() {
    let (mut app, atoms) = with_model(Display::Both);
    let original = app.tab.doc.clone();
    assert_eq!(app.tab.doc.models[0].layout, Layout::Original);
    assert!(matches!(
        app.show_as(Display::TwoD),
        Action::Show(Display::TwoD)
    ));
    let start = frames(&app);
    let _ = app.update(Message::Models3d(Action::Layout(Layout::View)));
    assert_eq!(frames(&app), start + 1);
    assert!(matches!(app.show_as(Display::TwoD), Action::Flatten));
    assert!(matches!(
        app.show_as(Display::ThreeD),
        Action::Show(Display::ThreeD)
    ));
    let drawn = app.tab.doc.atoms.clone();
    let _ = app.update(Message::Models3d(app.show_as(Display::TwoD)));
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
    assert_ne!(app.tab.doc.atoms, drawn, "flattened from the view");
    // The choice and the drawn layout are the model's, and saved with it.
    let flat = app.tab.doc.atoms.clone();
    let read = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(read.models, app.tab.doc.models);
    assert_eq!(read.models[0].layout, Layout::View);
    // Without a model, 2D is the drawing whatever the layout.
    app.tab.selected = vec![app.tab.doc.atoms[3].id];
    assert!(matches!(
        app.show_as(Display::TwoD),
        Action::Show(Display::TwoD)
    ));

    // Original drawing brings back the layout as drawn, with its depth.
    app.tab.selected = atoms;
    show(&mut app, Display::ThreeD);
    assert_eq!(app.tab.doc.atoms, flat, "3D keeps the flattened drawing");
    let _ = app.update(Message::Models3d(Action::Layout(Layout::Original)));
    assert_eq!(displays(&app.tab.doc), [Display::ThreeD]);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    assert_eq!(app.tab.doc.bonds, original.bonds);
    assert_eq!(app.tab.doc.depth_appearance, original.depth_appearance);
    assert_eq!(app.tab.doc.models[0].drawn, None);
    assert_eq!(app.status, "Original 2D drawing restored");
    let _ = app.update(Message::Models3d(app.show_as(Display::TwoD)));
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    // So does Show as 2D drawing on a flattened 2D molecule.
    let _ = app.update(Message::Models3d(Action::Flatten));
    assert_ne!(app.tab.doc.atoms, original.atoms);
    show(&mut app, Display::TwoD);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    assert_eq!(app.tab.doc.models[0].layout, Layout::Original);
}

#[test]
fn the_original_drawing_choice_and_the_2d_atoms_never_disagree() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    let drawn = app.tab.doc.atoms.clone();
    let _ = app.update(Message::Models3d(Action::Layout(Layout::View)));
    let _ = app.update(Message::Models3d(app.show_as(Display::TwoD)));
    let flat = app.tab.doc.atoms.clone();
    assert_ne!(flat, drawn);
    show(&mut app, Display::ThreeD);
    // Choosing Original drawing brings the drawing back in that one step, so
    // Undo returns to From the 3D view with the flattened atoms together.
    let start = frames(&app);
    let _ = app.update(Message::Models3d(Action::Layout(Layout::Original)));
    assert_eq!(frames(&app), start + 1);
    assert_eq!(app.tab.doc.atoms, drawn);
    show(&mut app, Display::TwoD);
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    let model = &app.tab.doc.models[0];
    assert_eq!(
        (model.display, model.layout),
        (Display::ThreeD, Layout::View)
    );
    assert_eq!(app.tab.doc.atoms, flat);
    let _ = app.update(Message::Redo);
    let model = &app.tab.doc.models[0];
    assert_eq!(model.layout, Layout::Original);
    assert_eq!(model.drawn, None);
    assert_eq!(app.tab.doc.atoms, drawn, "Both draws the drawn layout");
    // With nothing flattened, the choice alone is the step.
    app.tab.selected = atoms;
    let _ = app.update(Message::Models3d(Action::Layout(Layout::View)));
    let _ = app.update(Message::Models3d(Action::Layout(Layout::Original)));
    assert_eq!(app.tab.doc.atoms, drawn);
    let start = frames(&app);
    let _ = app.update(Message::Models3d(Action::Layout(Layout::Original)));
    assert_eq!(frames(&app), start, "choosing it again changes nothing");
}

#[test]
fn showing_the_current_display_again_changes_nothing() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    let (lo, _) = reshiki::models3d::frame(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    app.edit(Edit::ResizeModels {
        ids: atoms,
        pivot: lo,
        scale: 2.,
    });
    let resized = app.tab.doc.clone();
    let start = frames(&app);
    show(&mut app, Display::ThreeD);
    let _ = app.update(Message::Models3d(app.show_as(Display::ThreeD)));
    assert_eq!(app.tab.doc, resized, "the resized frame stays");
    assert_eq!(frames(&app), start);
    // Nor does 2D on a drawing that was never flattened, whatever the layout.
    show(&mut app, Display::TwoD);
    let drawn = app.tab.doc.clone();
    show(&mut app, Display::TwoD);
    assert_eq!(app.tab.doc, drawn);
    assert_eq!(frames(&app), start + 1);
}

#[test]
fn resizing_a_captioned_model_keeps_its_name_attached_and_is_one_undo_step() {
    let (mut app, atoms) = with_model(Display::ThreeD);
    let caption = reshiki::molecule_names::show(
        &mut app.tab.doc,
        &atoms,
        "ethanol".into(),
        "CCO".into(),
        Default::default(),
        true,
    )
    .unwrap();
    app.tab.selected = app.tab.doc.expand_groups(&atoms);
    assert!(app.tab.selected.contains(&caption));
    let before = app.tab.doc.clone();
    let previous_frames = frames(&app);
    let (lo, _) = reshiki::models3d::frame(&before, &before.models[0]).unwrap();
    let _ = app.update(Message::Canvas(Edit::ResizeModels {
        ids: app.tab.selected.clone(),
        pivot: lo,
        scale: 1.4,
    }));
    assert_eq!(frames(&app), previous_frames + 1);
    assert!(!app.error, "{}", app.status);
    let resized = app.tab.doc.clone();
    assert_eq!(resized.atoms, before.atoms);
    assert_eq!(resized.bonds, before.bonds);
    assert_eq!(resized.models[0].atoms, before.models[0].atoms);
    assert_eq!(resized.models[0].rotation, before.models[0].rotation);
    assert_eq!(resized.molecule_names, before.molecule_names);
    let name = resized
        .annotations
        .iter()
        .find(|a| a.id == caption)
        .unwrap();
    let (lo, hi) = reshiki::scene::selection_bounds(&resized, &atoms).unwrap();
    assert!((name.position.x + name.size().0 / 2. - (lo.x + hi.x) / 2.).abs() < 1e-3);
    assert!(name.position.y > hi.y);
    let at = name.position;
    let _ = app.update(Message::Canvas(Edit::Move(
        app.tab.selected.clone(),
        60.,
        25.,
    )));
    assert_eq!(app.tab.doc.molecule_names, resized.molecule_names);
    let moved = app
        .tab
        .doc
        .annotations
        .iter()
        .find(|a| a.id == caption)
        .unwrap();
    assert!(
        moved.position.distance(at.offset(60., 25.)) < 1e-3,
        "The caption still follows a later move: {:?}",
        moved.position
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, resized);
    let _ = app.update(Message::Undo);
    assert_eq!(
        app.tab.doc, before,
        "One Undo restores the resized frame and caption together"
    );
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, resized);
}

#[test]
fn the_model_section_shows_only_while_the_model_does() {
    let (mut app, _) = with_model(Display::Both);
    assert!(app.model_section().is_some());
    show(&mut app, Display::TwoD);
    assert!(app.model_section().is_none());
    // Without a selected molecule nothing changes.
    app.tab.selected.clear();
    let start = frames(&app);
    set(&mut app, Setting::Style(Style::Wireframe));
    assert_eq!(frames(&app), start);
    assert_eq!(app.tab.doc.models[0].style, Style::BallStick);
}

#[test]
fn existing_model_queries_track_add_remove_and_keep_unmodeled_generation_controls() {
    let (mut app, atoms) = with_model(Display::Both);
    let water = app.tab.doc.atoms[3].id;
    let stored = app.tab.doc.models.pop().unwrap();
    let history = frames(&app);
    for display in [
        None,
        Some(Display::Both),
        Some(Display::TwoD),
        Some(Display::ThreeD),
        None,
    ] {
        app.tab.doc.models.clear();
        if let Some(display) = display {
            let mut model = stored.clone();
            model.display = display;
            app.tab.doc.models.push(model);
        }
        for selected in [
            vec![],
            atoms.clone(),
            vec![atoms[1]],
            vec![atoms[0], water],
            vec![water],
        ] {
            app.tab.selected = selected;
            let before = app.tab.doc.clone();
            let expected = app
                .selected_model()
                .and_then(|(_, index)| app.tab.doc.models.get(index?));
            assert_eq!(app.selected_existing_model(), expected);
            assert_eq!(
                app.model_section().is_some(),
                expected.is_some_and(|model| model.display != Display::TwoD)
            );
            assert_eq!(app.tab.doc, before);
            assert_eq!(frames(&app), history);
        }
        // Even with no stored model, the selected molecule must still offer
        // Show as 3D/Both. It is not an existing-model query.
        app.tab.selected = vec![water];
        assert_eq!(app.selected_model(), Some((vec![water], None)));
        assert!(app.structure_section().is_some());
        if display.is_none() {
            app.tab.selected = atoms.clone();
            assert_eq!(app.selected_model(), Some((atoms.clone(), None)));
            assert!(app.structure_section().is_some());
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in real renderer 3D model section controls"]
async fn model_section_controls_change_the_model() -> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::Operation, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let (app, _) = with_model(Display::ThreeD);
    for (id, setting) in [
        (
            "model-style-space-filling",
            Setting::Style(Style::SpaceFilling),
        ),
        ("model-look-glossy", Setting::Look(Look::Glossy)),
        ("model-labels-none", Setting::Labels(Labels::None)),
        (
            "model-labels-heteroatoms",
            Setting::Labels(Labels::Heteroatoms),
        ),
        ("model-labels-all", Setting::Labels(Labels::All)),
        (
            "model-hydrogens-Polar",
            Setting::Hydrogens(Hydrogens::Polar),
        ),
        (
            "model-background-card",
            Setting::Background(Background::Card),
        ),
        ("model-reset-view", Setting::ResetView),
    ] {
        let section = app.model_section().ok_or("No 3D model section")?;
        let mut ui = iced_runtime::UserInterface::build(
            section,
            iced::Size::new(288., 600.),
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut activate = reshiki::accessibility::Activate::<Message>::new(id);
        ui.operate(&renderer, &mut operation::black_box(&mut activate));
        match activate.finish() {
            operation::Outcome::Some(Message::Models3d(Action::Set(chosen))) => {
                assert_eq!(chosen, setting)
            }
            _ => return Err(format!("{id} did not change the model")),
        }
    }
    Ok(())
}

#[test]
fn the_morph_starts_from_2d() {
    let (mut app, atoms, _) = drawing();
    app.tab.selected = atoms.clone();
    let _ = app.update(Message::Models3d(app.show_as(Display::ThreeD)));
    let (key, result) = generated(&app);
    let _ = app.update(Message::Models3d(Action::Generated(key, Ok(result))));
    let (id, started) = app.model_morph().expect("2D → 3D morphs");
    assert_eq!(id, atoms[0]);
    app.tab.model_morph = None;
    show(&mut app, Display::Both);
    assert_eq!(app.model_morph(), None, "3D → Both does not");
    show(&mut app, Display::TwoD);
    show(&mut app, Display::Both);
    assert!(app.model_morph().is_some_and(|(_, at)| at > started));
    // Undo or Redo ends it, so an earlier model never plays it.
    let _ = app.update(Message::Undo);
    assert_eq!(app.model_morph(), None);
    show(&mut app, Display::Both);
    assert!(app.model_morph().is_some());
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Redo);
    assert_eq!(app.model_morph(), None);
}

#[test]
fn every_style_flattens_from_the_3d_view() {
    for style in Style::ALL {
        let (mut app, _) = with_model(Display::ThreeD);
        set(&mut app, Setting::Style(style));
        let drawn = app.tab.doc.atoms.clone();
        let _ = app.update(Message::Models3d(Action::Flatten));
        assert!(!app.error, "{style:?}: {}", app.status);
        assert_eq!(displays(&app.tab.doc), [Display::TwoD], "{style:?}");
        assert_ne!(app.tab.doc.atoms, drawn, "{style:?}");
        assert_eq!(app.tab.doc.models[0].style, style);
    }
}

#[test]
fn the_structure_note_names_the_current_style() {
    let (mut app, _) = with_model(Display::ThreeD);
    let note = |app: &App| subtitle(None, app.tab.doc.models.first());
    assert_eq!(
        note(&app),
        "Ball & stick · Chemistry and atom IDs stay the same"
    );
    for (style, label) in [
        (Style::Stick, "Stick"),
        (Style::Wireframe, "Wireframe"),
        (Style::SpaceFilling, "Space-filling"),
        (Style::Ellipsoids, "Ellipsoids"),
    ] {
        set(&mut app, Setting::Style(style));
        assert_eq!(
            note(&app),
            format!("{label} · Chemistry and atom IDs stay the same")
        );
    }
    assert!(app.structure_section().is_some());
}

#[test]
fn a_crystal_opens_in_2d_and_shows_its_ion_charges_in_one_undo_step() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let text = include_str!("../../../tests/fixtures/crystal/nacl.cif");
    let (doc, _) = reshiki::crystal::read("cif", text).unwrap();
    app.tab.doc = doc;
    app.tab.selected = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
    assert!(app.structure_section().is_some());
    assert_eq!(
        subtitle(None, app.tab.doc.models.first()),
        "2D drawing · Chemistry and atom IDs stay the same"
    );
    let start = frames(&app);
    set(&mut app, Setting::Charges(true));
    assert!(app.tab.doc.models[0].charges);
    assert_eq!(frames(&app), start + 1);
    let _ = app.update(Message::Undo);
    assert!(!app.tab.doc.models[0].charges);
}

#[test]
fn a_first_repeat_looks_along_the_clearest_axis_in_one_undo_step() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let text = include_str!("../../../tests/fixtures/crystal/rutile.vasp");
    let (doc, _) = reshiki::crystal::read("poscar", text).unwrap();
    app.tab.doc = doc;
    app.tab.selected = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    let (atoms, rotation) = (app.tab.doc.atoms.clone(), app.tab.doc.models[0].rotation);
    let start = frames(&app);
    set(&mut app, Setting::Repeat([2, 2, 1]));
    assert_eq!(app.tab.doc.models[0].repeat, [2, 2, 1]);
    assert_ne!(app.tab.doc.models[0].rotation, rotation);
    assert_ne!(app.tab.doc.atoms, atoms);
    assert_eq!(frames(&app), start + 1);
    // A later repeat chooses again for the larger block.
    let mut expected = app.tab.doc.clone();
    expected.models[0].repeat = [2, 2, 2];
    let along = models3d::best_along(&expected, &expected.models[0]);
    models3d::look_along(&mut expected, 0, along);
    set(&mut app, Setting::Repeat([2, 2, 2]));
    assert_eq!(app.tab.doc.models[0].rotation, expected.models[0].rotation);
    assert_eq!(app.tab.doc.models[0].along, Some(along));
    assert!(!app.tab.doc.models[0].manual_along);
    let turned = app.tab.doc.models[0].rotation;
    let explicit = if along == models3d::Along::C {
        models3d::Along::A
    } else {
        models3d::Along::C
    };
    set(&mut app, Setting::LookAlong(explicit));
    assert_ne!(app.tab.doc.models[0].rotation, turned);
    assert_eq!(frames(&app), start + 3);
    for _ in 0..3 {
        let _ = app.update(Message::Undo);
    }
    assert_eq!(app.tab.doc.models[0].repeat, [1, 1, 1]);
    assert_eq!(app.tab.doc.models[0].along, None);
    assert!(!app.tab.doc.models[0].manual_along);
    assert_eq!(app.tab.doc.atoms, atoms);
}

fn crystal() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(
        "poscar",
        include_str!("../../../tests/fixtures/crystal/rutile.vasp"),
    )
    .unwrap()
    .0;
    app.tab.selected = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    app
}

#[test]
fn crystal_repeat_is_shared_by_2d_3d_and_both() {
    let mut app = crystal();
    let geometry = app.tab.doc.models[0].atoms.clone();
    let sites = app.tab.doc.models[0].sites.clone();
    let mut repeat = [1; 3];
    for (display, next) in [
        (Display::TwoD, [2, 1, 1]),
        (Display::ThreeD, [2, 2, 1]),
        (Display::Both, [2, 2, 2]),
        (Display::TwoD, [1, 2, 2]),
    ] {
        show(&mut app, display);
        assert_eq!(app.tab.doc.models[0].repeat, repeat);
        let before = app.tab.doc.clone();
        set(&mut app, Setting::Repeat(next));
        assert_eq!(app.tab.doc.models[0].repeat, next);
        assert_eq!(app.tab.doc.models[0].atoms, geometry);
        assert_eq!(app.tab.doc.models[0].sites, sites);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc.models[0].repeat, next);
        repeat = next;
    }
}

#[test]
fn crystal_copy_opacity_is_shared_and_each_drag_is_one_undo_step() {
    for display in [Display::TwoD, Display::ThreeD, Display::Both] {
        let mut app = crystal();
        show(&mut app, display);
        let before = app.tab.doc.clone();
        let start = frames(&app);
        for opacity in [0.4, 0.3, 0.25] {
            set(&mut app, Setting::CopyOpacity(opacity));
        }
        let _ = app.update(Message::Models3d(Action::SlideEnd));
        assert_eq!(app.tab.doc.models[0].copy_opacity, 0.25);
        assert_eq!(frames(&app), start + 1);
        set(&mut app, Setting::CopyOpacity(2.));
        assert_eq!(app.tab.doc.models[0].copy_opacity, 1.);
        set(&mut app, Setting::CopyOpacity(-1.));
        let _ = app.update(Message::Models3d(Action::SlideEnd));
        assert_eq!(app.tab.doc.models[0].copy_opacity, 0.);
        assert_eq!(frames(&app), start + 2);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc.models[0].copy_opacity, 0.25);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc.models[0].copy_opacity, 0.25);
    }
}

#[test]
fn a_first_repeat_keeps_a_visible_3d_models_rotation() {
    let mut app = crystal();
    show(&mut app, Display::ThreeD);
    let before = app.tab.doc.clone();
    let start = frames(&app);
    set(&mut app, Setting::Repeat([2, 2, 1]));
    assert_eq!(app.tab.doc.models[0].rotation, before.models[0].rotation);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(frames(&app), start + 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn crystal_look_along_uses_the_exact_3d_axis_or_the_shared_2d_tilt() {
    for display in [Display::ThreeD, Display::Both] {
        for along in models3d::Along::ALL {
            let mut app = crystal();
            show(&mut app, display);
            let before = app.tab.doc.clone();
            let cell = before.models[0].cell.as_ref().unwrap();
            set(&mut app, Setting::LookAlong(along));
            if display == Display::ThreeD {
                assert_eq!(app.tab.doc.models[0].rotation, along.rotation(cell));
                assert_eq!(app.tab.doc.atoms, before.atoms);
            } else {
                let mut layout = before.clone();
                models3d::look_along(&mut layout, 0, along);
                assert_eq!(app.tab.doc.atoms, layout.atoms);
                assert_eq!(app.tab.doc.models[0].rotation, layout.models[0].rotation);
                assert_crystal_halves_apart(&app.tab.doc);
            }
            if display == Display::ThreeD && along == models3d::Along::C {
                // Two points separated along c coincide in the view's plane.
                let mut axis = app.tab.doc.models[0].clone();
                axis.atoms[0].xyz = [0.; 3];
                axis.atoms[1].xyz = cell.vectors[2];
                let viewed = models3d::viewed(&app.tab.doc, &axis);
                let delta: [f32; 3] = std::array::from_fn(|k| viewed[1].1[k] - viewed[0].1[k]);
                assert!(delta[0].hypot(delta[1]) < 1e-5, "{delta:?}");
                assert!(delta[2] > 0.);
            }
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, before);
        }
    }
}

fn assert_crystal_halves_apart(doc: &Document) {
    let (left, _) = models3d::frame(doc, &doc.models[0]).unwrap();
    let mut flat = doc.clone();
    flat.models[0].display = Display::TwoD;
    let (_, right) = reshiki::scene::bounds(&reshiki::scene::primitives(&flat));
    assert!(
        left.x > right.x,
        "Frame {left:?} overlaps drawing {right:?}"
    );
}

fn model_spheres(doc: &Document) -> Vec<(Point, f32, f32)> {
    use reshiki::scene::Primitive;

    fn spheres(primitive: &Primitive, alpha: f32, out: &mut Vec<(Point, f32, f32)>) {
        match primitive {
            Primitive::Opacity {
                alpha: opacity,
                primitive,
            } => {
                spheres(primitive, alpha * opacity, out);
            }
            Primitive::Sphere {
                center,
                radius,
                focal,
                ..
            } if focal != center => {
                // The cell's origin marker has its focal point at its centre.
                out.push((*center, *radius, alpha));
            }
            _ => {}
        }
    }

    let mut balls = vec![];
    for part in &models3d::primitives(doc) {
        spheres(part, 1., &mut balls);
    }
    balls
}

#[test]
fn nacl_repeat_in_both_keeps_ball_radii_and_places_the_frame_beside_the_drawing() {
    let mut app = crystal();
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    app.tab.selected = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    app.tab.doc.models[0].style = Style::BallStick;
    app.tab.doc.models[0].perspective = 0.;
    app.tab.doc.models[0].turning = true;
    show(&mut app, Display::Both);
    let before = app.tab.doc.clone();
    let radii = |doc| {
        let mut radii: Vec<_> = model_spheres(doc).iter().map(|(_, r, _)| *r).collect();
        radii.sort_by(f32::total_cmp);
        radii.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        radii
    };
    let original = radii(&before);
    assert_eq!(original.len(), 2);
    assert_crystal_halves_apart(&before);
    set(&mut app, Setting::Repeat([4, 1, 1]));
    assert_crystal_halves_apart(&app.tab.doc);
    assert_eq!(model_spheres(&app.tab.doc).len(), 81);
    let repeated = radii(&app.tab.doc);
    assert_eq!(original.len(), repeated.len());
    for (a, b) in original.iter().zip(repeated) {
        assert!((a - b).abs() < 1e-4, "Ball radius changed: {a} -> {b}");
    }
    // The first repeat's 2D layout and the 3D half use the same rotation.
    let mut layout = before.clone();
    layout.models[0].repeat = [4, 1, 1];
    let along = models3d::best_along(&layout, &layout.models[0]);
    models3d::look_along(&mut layout, 0, along);
    assert_eq!(app.tab.doc.atoms, layout.atoms);
    assert_eq!(app.tab.doc.models[0].rotation, layout.models[0].rotation);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn nacl_3d_repeats_complete_the_cells_without_changing_the_composition_or_saved_atoms() {
    let (mut doc, _) = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap();
    models3d::set_display(&mut doc, 0, Display::ThreeD);
    doc.models[0].style = Style::BallStick;
    doc.models[0].labels = Labels::None;
    // Keep every atom's sphere, including those hidden by contact disc cuts.
    doc.models[0].turning = true;
    let atoms = doc.atoms.clone();
    let geometry = doc.models[0].atoms.clone();
    for (repeat, count, opacity) in [([1; 3], 27, 0.25), ([2; 3], 125, 0.8)] {
        doc.models[0].repeat = repeat;
        doc.models[0].copy_opacity = opacity;
        let saved = doc.file_json().unwrap();
        let before = doc.clone();
        let balls = model_spheres(&doc);
        assert_eq!(balls.len(), count, "{repeat:?}");
        assert_eq!(balls.iter().filter(|(_, _, alpha)| *alpha == 1.).count(), 8);
        assert_eq!(
            balls
                .iter()
                .filter(|(_, _, alpha)| (*alpha - opacity).abs() < 1e-6)
                .count(),
            count - 8,
        );
        let (lo, hi) = models3d::frame(&doc, &doc.models[0]).unwrap();
        for (center, radius, _) in balls {
            assert!(
                center.x - radius >= lo.x - 1e-3
                    && center.y - radius >= lo.y - 1e-3
                    && center.x + radius <= hi.x + 1e-3
                    && center.y + radius <= hi.y + 1e-3,
                "{repeat:?}: {center:?} radius {radius} outside {lo:?} {hi:?}",
            );
        }
        assert_eq!(doc.atoms.len(), 8);
        assert_eq!(doc.models[0].atoms.len(), 8);
        assert_eq!(doc.atoms, atoms);
        assert_eq!(doc.models[0].atoms, geometry);
        assert_eq!(
            models3d::crystal::composition(&doc, &[]).unwrap().formula,
            "Cl4Na4"
        );
        assert_eq!(doc, before);
        assert_eq!(doc.file_json().unwrap(), saved);
    }
}

#[tokio::test]
#[ignore = "Opt-in real renderer crystal repeat and direction controls"]
async fn crystal_controls_offer_the_same_settings_in_every_display() -> Result<(), String> {
    use iced::advanced::{renderer::Headless, widget::Operation, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    for display in [Display::TwoD, Display::ThreeD, Display::Both] {
        let mut app = crystal();
        show(&mut app, display);
        set(&mut app, Setting::Repeat([2, 3, 1]));
        for prefix in ["structure", "model"] {
            if prefix == "model" && display == Display::TwoD {
                assert!(app.model_section().is_none());
                continue;
            }
            let section = || {
                if prefix == "structure" {
                    app.structure_section()
                } else {
                    app.model_section()
                }
            };
            let size = iced::Size::new(288., 1800.);
            let mut ui = iced_runtime::UserInterface::build(
                section().ok_or("No crystal controls")?,
                size,
                Default::default(),
                &mut renderer,
            );
            let mut collect =
                reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
            ui.operate(&renderer, &mut operation::black_box(&mut collect));
            let snapshot = collect.snapshot();
            assert!(snapshot.duplicate_ids.is_empty());
            let mut settings = vec![];
            for (k, axis) in ["a", "b", "c"].into_iter().enumerate() {
                for n in 1..=models3d::MAX_REPEAT {
                    let id = format!("{prefix}-repeat-{axis}-{n}");
                    let node = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
                    assert_eq!(node.checked, Some(app.tab.doc.models[0].repeat[k] == n));
                    let mut repeat = app.tab.doc.models[0].repeat;
                    repeat[k] = n;
                    settings.push((id, Setting::Repeat(repeat)));
                }
            }
            settings.extend(models3d::Along::ALL.map(|along| {
                (
                    format!("{prefix}-look-{}", along.name()),
                    Setting::LookAlong(along),
                )
            }));
            for (id, expected) in settings {
                let mut activate = reshiki::accessibility::Activate::<Message>::new(&id);
                ui.operate(&renderer, &mut operation::black_box(&mut activate));
                match activate.finish() {
                    operation::Outcome::Some(Message::Models3d(Action::Set(setting))) => {
                        assert_eq!(setting, expected);
                    }
                    _ => return Err(format!("{id} did not offer {expected:?}")),
                }
            }
        }
    }
    // Only a charge on the selected crystal should enable its controls.
    let mut app = crystal();
    let other = app.tab.doc.add_atom("K", Point::new(500., 0.));
    app.tab.doc.atom_mut(other).unwrap().charge = 1;
    let site = app.tab.doc.models[0].atoms.last().unwrap().id;
    for charge in [0, -1, 0] {
        app.tab.doc.atom_mut(site).unwrap().charge = charge;
        let size = iced::Size::new(288., 1800.);
        let mut ui = iced_runtime::UserInterface::build(
            app.structure_section().ok_or("No crystal controls")?,
            size,
            Default::default(),
            &mut renderer,
        );
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        assert_eq!(
            collect
                .snapshot()
                .nodes
                .iter()
                .any(|node| node.id == "structure-charges-show"),
            charge != 0
        );
    }
    Ok(())
}

/// NaCl's least ink clearance with a horizontal word space, and the median
/// gap to each label's nearest neighbour in a substantially overlapping row,
/// in spaces.
fn repeated_ion_separation(doc: &Document) -> (f32, f32) {
    use reshiki::scene::Primitive;
    let mut boxes: Vec<(Point, Point, f32)> = vec![];
    let mut black = 0;
    // The black labels paint over pale copies of the editable cell. Keep
    // their actual ink once, without counting the paper halos as labels.
    for p in reshiki::scene::primitives(doc).into_iter().rev() {
        let (text, pale) = match &p {
            Primitive::Opacity { primitive, .. } => (primitive.as_ref(), true),
            primitive => (primitive, false),
        };
        let Primitive::Text {
            text, size, style, ..
        } = text
        else {
            continue;
        };
        if !matches!(text.as_str(), "Na" | "Cl") {
            continue;
        }
        let (lo, hi) = reshiki::scene::label_ink_boxes(std::slice::from_ref(&p))
            .into_iter()
            .reduce(|(lo, hi), (other_lo, other_hi)| {
                (
                    Point::new(lo.x.min(other_lo.x), lo.y.min(other_lo.y)),
                    Point::new(hi.x.max(other_hi.x), hi.y.max(other_hi.y)),
                )
            })
            .unwrap();
        black += usize::from(!pale);
        if pale
            && boxes
                .iter()
                .any(|(l, h, _)| lo.distance(*l) < 1e-3 && hi.distance(*h) < 1e-3)
        {
            continue;
        }
        let space = reshiki::style::styled_text_width(" ", *size, style);
        boxes.push((lo, hi, space));
    }
    assert_eq!(black, doc.atoms.len());
    assert_eq!(
        boxes.len(),
        models3d::shown_sites(doc, &doc.models[0]).len()
    );
    let mut least = f32::INFINITY;
    let mut row_gaps = vec![f32::INFINITY; boxes.len()];
    for (i, (lo, hi, space)) in boxes.iter().enumerate() {
        for (j, (other_lo, other_hi, other_space)) in boxes.iter().enumerate().skip(i + 1) {
            let dx = ((lo.x + hi.x) - (other_lo.x + other_hi.x)).abs() / 2.;
            let dy = ((lo.y + hi.y) - (other_lo.y + other_hi.y)).abs() / 2.;
            let width = (hi.x - lo.x + other_hi.x - other_lo.x) / 2.;
            let height = (hi.y - lo.y + other_hi.y - other_lo.y) / 2.;
            let space = space.max(*other_space);
            least = least.min((dx / (width + space)).max(dy / height));
            // Substantially overlapping rows can read as joined words.
            if dy <= height / 2. {
                let gap = (dx - width) / space;
                row_gaps[i] = row_gaps[i].min(gap);
                row_gaps[j] = row_gaps[j].min(gap);
            }
        }
    }
    row_gaps.sort_by(f32::total_cmp);
    (least, row_gaps[row_gaps.len() / 2])
}

#[test]
fn nacl_repeat_labels_have_word_space_in_the_2d_scene() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    app.tab.selected = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    assert_eq!(displays(&app.tab.doc), [Display::TwoD]);
    let mut clearances = vec![];
    for repeat in [[2, 1, 1], [2, 2, 1], [2, 2, 2]] {
        set(&mut app, Setting::Repeat(repeat));
        let automatic = repeated_ion_separation(&app.tab.doc);
        let mut along_c = app.tab.doc.clone();
        models3d::look_along(&mut along_c, 0, models3d::Along::C);
        let reference = repeated_ion_separation(&along_c);
        clearances.push((repeat, app.tab.doc.models[0].along, automatic, reference));
    }
    assert!(
        clearances
            .iter()
            .all(|(_, _, automatic, reference)| automatic.0 >= 1.
                && automatic.1 + 1e-3 >= reference.1),
        "scene label clearances (repeat, direction, automatic, c): {clearances:?}"
    );
}

#[test]
fn nacl_repeats_choose_a_clear_view_and_keep_an_explicit_direction() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    app.tab.selected = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    let start = frames(&app);
    let version = app.tab.doc.file_version();
    for (i, repeat) in [[2, 1, 1], [2, 2, 1], [2, 2, 2]].into_iter().enumerate() {
        set(&mut app, Setting::Repeat(repeat));
        let model = &app.tab.doc.models[0];
        assert_eq!(model.repeat, repeat);
        assert_eq!(model.along, Some(models3d::best_along(&app.tab.doc, model)));
        assert!(!model.manual_along);
        assert_eq!(frames(&app), start + i + 1);
    }
    let automatic = repeated_ion_separation(&app.tab.doc);
    let mut along_c = app.tab.doc.clone();
    models3d::look_along(&mut along_c, 0, models3d::Along::C);
    let reference = repeated_ion_separation(&along_c);
    assert!(
        automatic.0 >= 1. && automatic.1 + 1e-3 >= reference.1,
        "{automatic:?} < {reference:?}"
    );
    let after = app.tab.doc.clone();
    set(&mut app, Setting::Repeat([2, 2, 2]));
    assert_eq!(app.tab.doc, after);
    assert_eq!(frames(&app), start + 3);

    set(&mut app, Setting::LookAlong(models3d::Along::A));
    let explicit = app.tab.doc.models[0].rotation;
    set(&mut app, Setting::Repeat([3, 2, 2]));
    assert_eq!(app.tab.doc.models[0].rotation, explicit);
    assert_eq!(app.tab.doc.models[0].along, Some(models3d::Along::A));
    assert!(app.tab.doc.models[0].manual_along);
    let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.models, app.tab.doc.models);
    assert_eq!(reopened.file_version(), version);
    let mut legacy = serde_json::to_value(&reopened).unwrap();
    legacy["models"][0].as_object_mut().unwrap().remove("along");
    legacy["models"][0]
        .as_object_mut()
        .unwrap()
        .remove("manual_along");
    let legacy = Document::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert_eq!(legacy.models[0].along, None);
    assert!(!legacy.models[0].manual_along);
    assert_eq!(legacy.file_version(), reopened.file_version());
}

/// One centre atom with `ligands` drawn around it, selected.
fn star(centre: &str, ligand: &str, ligands: usize, order: u8) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let centre = doc.add_atom(centre, Point::default());
    for i in 0..ligands {
        let turn = std::f32::consts::TAU * i as f32 / ligands as f32;
        let atom = doc.add_atom(ligand, Point::new(42. * turn.cos(), 42. * turn.sin()));
        doc.add_bond(centre, atom, order, "plain");
    }
    app.tab.selected = vec![centre];
    app
}

/// Answer the generation in flight in `field`, as the worker does.
fn answer(app: &mut App, field: ForceField) {
    let job = app.tab.model_job.as_ref().expect("a generation in flight");
    let n = job.prepared.ids().len();
    let optimized = Optimized {
        conformer: Conformer {
            positions: (0..n)
                .map(|i| Point3 {
                    x: i as f64 * 1.4,
                    y: (i % 2) as f64 * 0.8,
                    z: i as f64 * 0.1,
                })
                .collect(),
            original_atom_count: n,
            hydrogen_parents: vec![],
        },
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: field,
        diagnostics: vec![],
        ensemble: vec![],
        approximations: vec![],
    };
    let key = job.key;
    let _ = app.update(Message::Models3d(Action::Generated(
        key,
        Ok(Arc::new(optimized)),
    )));
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    super::refine_tests::fail_optional_refinement(app, key);
}

#[test]
fn a_molecule_strict_checks_refuse_gets_an_approximate_model_with_the_reason() {
    // Strict checks refuse uranium; the 3D view used to stop there.
    let mut app = star("U", "F", 6, 1);
    show(&mut app, Display::ThreeD);
    assert!(!app.error, "{}", app.status);
    let job = app.tab.model_job.as_ref().expect("an approximate model");
    assert_eq!(job.prepared.mode(), reshiki::geometry::Mode::Relaxed);
    answer(&mut app, ForceField::Uff);
    assert!(!app.error);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert!(app.status.starts_with(
        "Shown as 3D model · Approximate UFF model · MMFF has no parameters for U (uranium)"
    ));
}

#[test]
fn an_unsupported_cerium_shape_rings_the_atom_and_keeps_the_selection() {
    #[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
    if super::super::xtb::available() {
        return;
    }
    let mut app = star("Ce", "F", 3, 1);
    let cerium = app.tab.doc.atoms[0].id;
    let atoms: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    app.tab.selected = atoms.clone();
    let original = app.tab.doc.clone();
    show(&mut app, Display::ThreeD);
    assert!(app.tab.model_job.is_none());
    assert!(app.error);
    assert_eq!(
        app.status,
        "Can't build a starting 3D structure for Ce (cerium). The force field gives cerium with 3 bonds the wrong shape."
    );
    // The selection stays on the molecule, so Structure keeps its next step.
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.model_failure_atom(), Some(cerium));
    assert_eq!(app.tab.doc, original);
    assert_eq!(frames(&app), 0);
    let failure = app.tab.model_failure.as_ref().expect("a current failure");
    assert_eq!(failure.epoch, app.tab.file_epoch);
    assert_eq!(failure.revision, app.tab.revision);
    assert_eq!(failure.molecule, atoms);
    assert_eq!(failure.message, app.status);
    assert_eq!(failure.atom, Some(cerium));
}

#[test]
fn a_propyl_radical_builds_from_propane_and_removes_only_its_extra_hydrogen() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let atoms: Vec<_> = (0..3)
        .map(|i| app.tab.doc.add_atom("C", Point::new(i as f32 * 36., 0.)))
        .collect();
    for pair in atoms.windows(2) {
        app.tab.doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    app.tab.doc.atom_mut(atoms[0]).unwrap().radical_electrons = 1;
    app.tab.selected = vec![atoms[0]];
    let original = app.tab.doc.clone();
    show(&mut app, Display::ThreeD);
    assert!(!app.error, "{}", app.status);
    let job = app.tab.model_job.as_ref().expect("a strict radical model");
    assert_eq!(job.prepared.mode(), reshiki::geometry::Mode::Strict);
    assert_eq!(job.prepared.ids(), atoms);
    let radical = job.prepared.radicals();
    assert_eq!((radical[0].atom, radical[0].electrons), (atoms[0], 1));
    assert_eq!(
        subtitle(Some(job), None),
        "Generating the conformer · closed-shell parent, then MMFF94s"
    );
    assert_eq!(
        app.status,
        "C1 is a radical · Building the 3D start from its closed-shell parent…"
    );

    let key = job.key;
    let parents = [0, 0, 0, 1, 1, 2, 2, 2];
    let optimized = Optimized {
        conformer: Conformer {
            // Carbons 1.5 Å apart; each hydrogen 1.1 Å from its own carbon.
            positions: (0..atoms.len())
                .map(|i| Point3 {
                    x: i as f64 * 1.5,
                    y: 0.,
                    z: 0.,
                })
                .chain(parents.iter().enumerate().map(|(k, &parent)| {
                    let turn = k as f64 * 2.1;
                    Point3 {
                        x: parent as f64 * 1.5,
                        y: 1.1 * turn.cos(),
                        z: 1.1 * turn.sin(),
                    }
                }))
                .collect(),
            original_atom_count: atoms.len(),
            hydrogen_parents: parents.to_vec(),
        },
        ensemble: vec![],
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: job.force_field,
        diagnostics: vec![],
        approximations: vec![],
    };
    let _ = app.update(Message::Models3d(Action::Generated(
        key,
        Ok(Arc::new(optimized)),
    )));
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    super::refine_tests::fail_optional_refinement(&mut app, key);
    assert!(
        app.status.contains("its closed-shell parent"),
        "{}",
        app.status
    );
    let model = (app.tab.file_epoch, app.tab.model_serial);
    // A name for another file's model never lands here.
    let _ = app.update(Message::Models3d(Action::ParentNamed(
        (model.0 + 1, model.1),
        "butane".into(),
    )));
    assert!(
        app.status.contains("its closed-shell parent"),
        "{}",
        app.status
    );
    let _ = app.update(Message::Models3d(Action::ParentNamed(
        model,
        "propane".into(),
    )));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    assert_eq!(app.tab.doc.bonds, original.bonds);
    assert_eq!(app.tab.doc.models.len(), 1);
    let model = &app.tab.doc.models[0];
    assert_eq!(model.hydrogens.len(), 7);
    // Generated models store hydrogen parents as model atom indices.
    for (index, expected) in [2, 2, 3].into_iter().enumerate() {
        assert_eq!(
            model
                .hydrogens
                .iter()
                .filter(|h| h.parent == index as u64)
                .count(),
            expected,
            "Hydrogens on carbon {index}"
        );
    }
    assert!(app.status.contains("propane"), "{}", app.status);
    assert!(app.status.contains("radical"), "{}", app.status);
    assert_eq!(frames(&app), 1);
}

#[test]
fn a_model_built_in_uff_because_mmff_has_no_types_says_so() {
    let mut app = star("O", "O", 1, 2);
    show(&mut app, Display::ThreeD);
    let job = app.tab.model_job.as_ref().expect("a strict model");
    assert_eq!(job.prepared.mode(), reshiki::geometry::Mode::Strict);
    answer(&mut app, ForceField::Uff);
    assert_eq!(app.tab.doc.models[0].force_field, models3d::ForceField::Uff);
    assert!(
        app.status
            .starts_with("Shown as 3D model · UFF used: no MMFF94s parameters for this molecule")
    );
}

/// A partial bond drawn from C to the unbonded Cl of an opened SN2 saddle
/// XYZ, as the bond tool draws it, keeps the file's 3D model and coordinates.
#[test]
fn a_partial_bond_on_an_opened_xyz_keeps_its_model() {
    use crate::app::{Edit, Tool};
    use reshiki::bonds::BondPreset;
    let xyz = "6\nSN2 saddle\n\
        C -0.0001528355 -0.0000124957 -0.5017472903\n\
        Br -0.0002717584 -0.0000221615 1.9004405168\n\
        H 1.0762178742 -0.0000123123 -0.5529368680\n\
        H -0.5383344415 0.9321499047 -0.5530132307\n\
        H -0.5383344450 -0.9321745357 -0.5530209539\n\
        Cl -0.0000345446 -0.0000028860 -2.8908651094\n";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    app.tab.selected = vec![app.tab.doc.atoms[0].id];
    let _ = app.update(Message::Models3d(Action::Show(Display::Both)));
    assert!(!app.error, "{}", app.status);
    app.tab.selected.clear();
    let model = app.tab.doc.models[0].clone();
    let at = |element: &str| {
        let atom = app
            .tab
            .doc
            .atoms
            .iter()
            .find(|a| a.element == element)
            .unwrap();
        (atom.id, atom.position)
    };
    let ((c, from), (cl, to)) = (at("C"), at("Cl"));
    app.tool = Tool::StyledBond(BondPreset::DoubleDashed);
    app.edit(Edit::Bond(from, to, Some(c), Some(cl)));
    assert!(
        app.tab
            .doc
            .bonds
            .iter()
            .any(|b| [b.a, b.b] == [c, cl] && b.order == 7),
        "the partial C···Cl bond is drawn"
    );
    assert_eq!(app.tab.doc.models.len(), 1, "the 3D model stays");
    assert_eq!(
        app.tab.doc.models[0].atoms, model.atoms,
        "at the file's coordinates"
    );
    assert_eq!(app.tab.doc.models[0].display, Display::Both);
    // The 3D view draws the partial bond as two dashed halves, not a stick.
    let dashed = |doc: &reshiki::document::Document| {
        reshiki::models3d::primitives(doc)
            .iter()
            .filter(|p| matches!(p, reshiki::scene::Primitive::Wire { dash, .. } if *dash > 0.))
            .count()
    };
    assert_eq!(
        dashed(&app.tab.doc),
        2,
        "the partial C···Cl bond is dashed in 3D"
    );
}
