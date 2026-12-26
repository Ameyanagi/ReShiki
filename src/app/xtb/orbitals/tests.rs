//! The Orbitals tab on a water energy result, with the worker's orbitals
//! and the meshes written by hand.
use super::super::tests::{START, event, water};
use super::super::{
    Action as XtbAction, CalcTask,
    run::{self, Event, Report},
};
use super::*;
use reshiki::qcdata::{BasisSet, Beta, OrbitalSet, Shell};
use reshiki::scene::Primitive;
use reshiki_xtb_worker::protocol::Method;

fn act(app: &mut App, action: Action) {
    let _ = app.update(action.into());
}

/// Water's levels: four doubly occupied, two empty.
fn levels() -> qcdata::Orbitals {
    serde_json::from_value(serde_json::json!({
        "core_electrons": [2, 0, 0],
        "alpha": {
            "energies_hartree": [-0.7, -0.5, -0.4, -0.3, 0.2, 0.4],
            "occupations": [2., 2., 2., 2., 0., 0.]
        },
        "beta": "restricted"
    }))
    .expect("orbital levels")
}

/// A minimal basis on water (O: s, p; H: s) and all six orbitals, as the
/// worker would send them.
pub(in crate::app::xtb) fn worker_orbitals() -> qcdata::Orbitals {
    let s = |atom, exponent| Shell {
        atom,
        l: 0,
        pure: false,
        exponents_per_bohr2: vec![exponent],
        coefficients: vec![1.],
    };
    let basis = BasisSet {
        shells: vec![
            s(0, 1.2),
            Shell {
                atom: 0,
                l: 1,
                pure: false,
                exponents_per_bohr2: vec![0.9],
                coefficients: vec![1.],
            },
            s(1, 0.6),
            s(2, 0.6),
        ],
    };
    // Six orbitals over six AOs (s, px, py, pz on O; s on each H).
    let mut coefficients = vec![0.; 36];
    for (row, ao) in [(0, 0), (1, 4), (2, 1), (3, 3), (4, 2), (5, 5)] {
        coefficients[row * 6 + ao] = 1.;
    }
    // The LUMO: antibonding over both hydrogens.
    coefficients[4 * 6 + 4] = 0.7;
    coefficients[4 * 6 + 5] = -0.7;
    let levels = levels();
    qcdata::Orbitals {
        basis: Some(basis),
        alpha: OrbitalSet {
            rows: (0..6).collect(),
            coefficients,
            ..levels.alpha
        },
        ..levels
    }
}

fn worker_rows(rows: &[u32]) -> qcdata::Orbitals {
    let mut orbitals = worker_orbitals();
    let coefficients = rows
        .iter()
        .flat_map(|&index| {
            compute::row(&orbitals, qcdata::Spin::Alpha, index as usize)
                .unwrap()
                .1
                .iter()
                .copied()
        })
        .collect();
    orbitals.alpha.rows = rows.to_vec();
    orbitals.alpha.coefficients = coefficients;
    orbitals
}

/// A wider synthetic spectrum puts both range limits within reach.
fn wide_orbitals() -> qcdata::Orbitals {
    let mut orbitals = worker_orbitals();
    orbitals.basis = Some(BasisSet {
        shells: (0..20)
            .map(|i| Shell {
                atom: 0,
                l: 0,
                pure: false,
                exponents_per_bohr2: vec![0.5 + f64::from(i) * 0.1],
                coefficients: vec![1.],
            })
            .collect(),
    });
    orbitals.alpha.energies_hartree = (0..20).map(|i| f64::from(i) * 0.1 - 1.).collect();
    orbitals.alpha.occupations = (0..20).map(|i| if i < 10 { 2. } else { 0. }).collect();
    orbitals.alpha.rows = (0..20).collect();
    orbitals.alpha.coefficients = (0..400)
        .map(|i| if i / 20 == i % 20 { 1. } else { 0. })
        .collect();
    orbitals
}

/// Water with an energy result that keeps only levels, its Orbitals tab
/// open.
fn tab() -> App {
    tab_with_orbitals(levels())
}

pub(in crate::app::xtb) fn tab_with_orbitals(orbitals: qcdata::Orbitals) -> App {
    let (mut app, _) = water(CalcTask::Energy);
    finish_energy(&mut app, Method::Gfn2, -5.070176, orbitals);
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        super::super::palette::Action::View(View::Orbitals),
    )));
    app
}

fn finish_energy(app: &mut App, method: Method, energy: f64, orbitals: qcdata::Orbitals) {
    let mut computed = run::example_computed(energy, 14.01);
    computed.method = method;
    computed.orbitals = Some(orbitals);
    event(
        app,
        Event::Done(Ok(Arc::new(Report {
            engine: run::example_engine(),
            energy: computed.energy,
            computed,
            converged: true,
            positions: START.to_vec(),
            steps: 0,
            optimizers: vec![],
            energies: vec![energy],
            path: vec![],
            evaluations: vec![],
        }))),
    );
}

fn key(app: &App) -> String {
    science::result_key(&app.tab.doc.science.results[0].result)
}

/// The worker's answer, as a build with the engine gets it.
fn computed(app: &mut App) {
    let key = key(app);
    act(app, Action::Computed(key, Ok(Arc::new(worker_orbitals()))));
}

/// The worker's answer and the mesh of every figure on the canvas, built
/// here on the test thread.
fn answer(app: &mut App) {
    computed(app);
    let doc = app.display_document().clone();
    for model in &doc.models {
        let Some(figure) = &model.surface else {
            continue;
        };
        let orbitals = worker_orbitals();
        let (basis, row) = compute::row(
            &orbitals,
            figure.orbital.spin,
            figure.orbital.index as usize,
        )
        .unwrap();
        let points: Vec<[f32; 3]> = model
            .points(&doc)
            .unwrap()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        let meshes = compute::meshes(basis, row, &points, figure.iso);
        let mesh_key = surface::draw::key(&doc, model).unwrap();
        act(app, Action::Built(mesh_key, meshes));
    }
}

fn has_surface(doc: &Document) -> bool {
    reshiki::scene::primitives(doc)
        .iter()
        .any(|p| matches!(p, Primitive::Surface { .. }))
}

#[test]
fn the_tab_previews_the_homo_without_changing_the_drawing() {
    let mut app = tab();
    computed(&mut app);
    let target = app.xtb_orbital_target().expect("an orbital target");
    assert_eq!(target.problem, None);
    let choice = app.xtb_orbital_choice(&target);
    assert_eq!((choice.column, choice.index), (0, 3), "the HOMO first");
    let preview = app.display_document();
    let figure = preview.models[0]
        .surface
        .as_ref()
        .expect("a previewed figure");
    assert_eq!(figure.orbital.index, 3);
    assert!(
        app.tab.doc.models[0].surface.is_none(),
        "a preview is no edit"
    );
    let frames = app.tab.history.frames();

    answer(&mut app);
    assert!(has_surface(app.display_document()), "the mesh is drawn");
    assert!(!has_surface(&app.tab.doc));

    // ↑ (with nothing selected) goes up the diagram, to the LUMO; HOMO
    // comes back.
    app.tab.selected.clear();
    assert!(app.xtb_orbitals_visible(), "visible");
    assert!(
        !app.xtb_orbital_keys(),
        "arrows belong to the drawing first"
    );
    act(&mut app, Action::Homo);
    assert!(
        app.xtb_orbital_keys(),
        "after a choice in the tab they choose orbitals"
    );
    let _ = app.update(Message::Shortcut(crate::app::shortcuts::Action::Nudge(
        0., -1.,
    )));
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(app.xtb_orbital_choice(&target).index, 4);
    assert_eq!(app.status, "LUMO · 5.44 eV");
    act(&mut app, Action::Homo);
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(app.xtb_orbital_choice(&target).index, 3);
    assert_eq!(
        app.tab.history.frames(),
        frames,
        "browsing adds no Undo step"
    );

    // Leaving the tab ends the preview.
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        super::super::palette::Action::View(View::Summary),
    )));
    assert!(app.display_document().models[0].surface.is_none());
}

fn append_copy(app: &mut App) -> Vec<u64> {
    let before = app.tab.doc.clone();
    // Appending a copy gives the second molecule its own attachment but shares the result Arc.
    let copied = reshiki::editing::append(
        &mut app.tab.doc,
        &before,
        reshiki::document::Point::new(200., 0.),
    );
    app.changed(before);
    let [first, second] = app.tab.doc.science.results.as_slice() else {
        panic!("one result per molecule");
    };
    assert!(Arc::ptr_eq(&first.result, &second.result));
    assert_ne!(first.attachment, second.attachment);
    copied
}

#[test]
fn the_orbital_preview_follows_the_selected_molecule() {
    let mut app = tab();
    let copied = append_copy(&mut app);

    answer(&mut app);
    let preview = app.xtb_orbital_preview().expect("first molecule's preview");
    assert!(preview.models[0].surface.is_some());
    assert!(preview.models[1].surface.is_none());
    assert!(has_surface(preview));

    app.tab.selected = copied.clone();
    assert_eq!(app.xtb_shown_entry().map(|(index, _)| index), Some(1));
    assert!(app.xtb_orbital_preview().is_none());

    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(copied)));
    let preview = app
        .xtb_orbital_preview()
        .expect("second molecule's preview");
    assert!(preview.models[0].surface.is_none());
    assert!(preview.models[1].surface.is_some());
}

#[cfg(feature = "xtb")]
#[test]
fn queued_orbitals_do_not_follow_selection_to_a_copy() {
    let mut app = tab();
    let copied = append_copy(&mut app);
    let frames = app.tab.history.frames();
    let pick = Pick::Level(0, 1);
    act(&mut app, Action::Panel(pick, true));
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let queued = app.tab.xtb.orbitals.queued.as_ref().unwrap();
    assert_eq!(queued.panels, [pick]);
    assert!(queued.diagram);

    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(copied)));
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(target.model, Some(1));
    assert!(!app.xtb_pick_queued(&target, pick));
    computed(&mut app);

    assert!(app.tab.xtb.orbitals.queued.is_none());
    assert!(app.tab.doc.models.iter().all(|m| m.panels.is_empty()));
    assert!(app.tab.doc.graphics.is_empty());
    assert_eq!(app.tab.history.frames(), frames);
}

#[cfg(feature = "xtb")]
#[test]
fn a_copy_queues_its_own_panels_and_diagram() {
    let mut app = tab();
    let copied = append_copy(&mut app);
    act(&mut app, Action::Panel(Pick::Level(0, 1), true));
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(copied)));
    act(&mut app, Action::PlaceFrontier);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    computed(&mut app);

    assert!(app.tab.doc.models[0].panels.is_empty());
    let copy = &app.tab.doc.models[1];
    assert_eq!(copy.panels.len(), 2);
    let mo = app.tab.doc.graphics[0].mo.as_ref().unwrap();
    assert!(copy.linked_atoms.contains(&mo.molecule.unwrap()));
}

#[test]
fn place_keeps_the_orbital_in_the_drawing_as_one_undo_step() {
    let mut app = tab();
    let target = app.xtb_orbital_target().unwrap();
    let pick = app.xtb_orbital_pick(&target).unwrap();
    assert!(
        !app.xtb_pick_ready(&target, pick),
        "Place waits for the coefficients"
    );
    answer(&mut app);
    let before = key(&app);
    let frames = app.tab.history.frames();
    act(&mut app, Action::Place);
    assert_eq!(
        app.tab.history.frames(),
        frames + 1,
        "Place is one Undo step"
    );
    let figure = app.tab.doc.models[0].surface.clone().expect("placed");
    assert_eq!(figure.orbital.index, 3);
    assert_eq!(figure.iso, ISO);
    // The stored result keeps that orbital's row, and nothing else.
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .clone()
        .unwrap();
    assert_eq!(stored.alpha.rows, vec![3]);
    assert!(stored.basis.is_some());
    assert_eq!(key(&app), before, "pinning keeps the figure's result key");
    assert!(has_surface(&app.tab.doc));

    // A slider drag changes the figure at once and is one Undo step; a
    // preset is another.
    act(&mut app, Action::Iso(0.08));
    act(&mut app, Action::Iso(0.09));
    assert_eq!(app.tab.doc.models[0].surface.as_ref().unwrap().iso, 0.09);
    act(&mut app, Action::Settle);
    // Presets are steps of their own, even one after another.
    act(&mut app, Action::Preset(0.02));
    act(&mut app, Action::Preset(0.10));
    assert_eq!(app.tab.doc.models[0].surface.as_ref().unwrap().iso, 0.10);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].surface.as_ref().unwrap().iso, 0.02);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].surface.as_ref().unwrap().iso, 0.09);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].surface.as_ref().unwrap().iso, ISO);

    act(&mut app, Action::Look(LookChoice::Mesh));
    let look = app.tab.doc.models[0].surface.as_ref().unwrap().look;
    assert_eq!((look.fill, look.mesh), (Fill::None, true));
    let _ = app.update(Message::Undo);

    // Undo removes the placed orbital and its row.
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models[0].surface.is_none());
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .clone()
        .unwrap();
    assert!(stored.alpha.rows.is_empty());
}

#[test]
fn a_failed_run_leaves_no_orbital_surface_behind() {
    let mut app = tab();
    computed(&mut app);
    assert!(app.display_document().models[0].surface.is_some());
    let _ = app.update(Message::Xtb(XtbAction::Run));
    event(
        &mut app,
        Event::Done(Err(super::super::state::Failure::Scf(
            "not converged".into(),
        ))),
    );
    assert!(app.xtb_failed().is_some());
    assert!(
        app.display_document().models[0].surface.is_none(),
        "the failure card hides the tabs, so no surface may stay on the canvas"
    );
}

#[test]
fn a_changed_molecule_shows_no_orbitals() {
    let mut app = tab();
    let o = app.tab.doc.atoms[0].id;
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(o).unwrap().charge = 1;
    app.changed(before);
    let target = app.xtb_orbital_target().unwrap();
    assert!(
        target
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("Recalculate to show orbitals")),
        "{:?}",
        target.problem
    );
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        super::super::palette::Action::View(View::Orbitals),
    )));
    assert!(app.display_document().models[0].surface.is_none());
}

#[test]
fn levels_follow_the_spin_columns_of_an_open_shell() {
    let open = qcdata::Orbitals {
        beta: Beta::SameOrbitals {
            occupations: vec![1., 1., 1., 0., 0., 0.],
        },
        alpha: OrbitalSet {
            occupations: vec![1., 1., 1., 1., 0., 0.],
            ..levels().alpha
        },
        ..levels()
    };
    let columns = levels::columns(&open);
    assert_eq!(columns[0].homo(), Some(3));
    assert_eq!(columns[1].homo(), Some(2));
}

// Recomputing needs a build with the xTB engine. Builds without it leave
// the test out rather than ignore it: the real-renderer job runs ignored tests.
#[cfg(feature = "xtb")]
#[test]
fn a_reopened_pinned_orbital_is_replaced_once_the_new_level_is_at_hand() {
    let mut app = tab();
    answer(&mut app);
    act(&mut app, Action::Place);
    // As after reopening: only the pinned row is at hand.
    app.tab.xtb.orbitals.computed.clear();
    let frames = app.tab.history.frames();
    act(&mut app, Action::Lumo);
    let pinned = |app: &App| {
        app.tab.doc.models[0]
            .surface
            .as_ref()
            .unwrap()
            .orbital
            .index
    };
    assert_eq!(pinned(&app), 3, "choosing previews; the drawing stays");
    assert_eq!(app.tab.history.frames(), frames);
    // The preview asks for the LUMO's row; Replace on model waits for it.
    let target = app.xtb_orbital_target().unwrap();
    assert!(!app.xtb_pick_ready(&target, Pick::Level(0, 4)));
    assert!(app.tab.xtb.orbitals.computing.is_some(), "{}", app.status);
    act(&mut app, Action::Place);
    assert_eq!(app.tab.history.frames(), frames);
    answer(&mut app);
    act(&mut app, Action::Place);
    assert_eq!(pinned(&app), 4, "Replace on model");
    assert_eq!(app.tab.history.frames(), frames + 1);
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .clone()
        .unwrap();
    assert_eq!(stored.alpha.rows, vec![3, 4]);
}

#[test]
fn the_frontier_figure_places_homo_and_lumo_under_the_molecule() {
    let mut app = tab();
    answer(&mut app);
    let frames = app.tab.history.frames();
    act(&mut app, Action::PlaceFrontier);
    assert_eq!(app.tab.history.frames(), frames + 1, "one Undo step");
    let model = &app.tab.doc.models[0];
    let captions: Vec<_> = model.panels.iter().map(|p| p.caption.as_str()).collect();
    assert_eq!(captions, ["HOMO (−8.16 eV)", "LUMO (5.44 eV)"]);
    assert_eq!(
        model
            .panels
            .iter()
            .map(|p| p.figure.orbital.index)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    // Both rows stay with the result, so the figure reopens unchanged.
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .clone()
        .unwrap();
    assert_eq!(stored.alpha.rows, vec![3, 4]);
    // The captions are drawn, under the model's frame.
    let (_, hi) = reshiki::models3d::frame(&app.tab.doc, model).unwrap();
    let texts: Vec<_> = reshiki::scene::primitives(&app.tab.doc)
        .into_iter()
        .filter_map(|p| match p {
            Primitive::Text { text, position, .. } if text.ends_with("eV)") => Some(position),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(texts.iter().all(|p| p.y > hi.y));
    assert!(texts[0].x < texts[1].x, "side by side");
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(target.panels.len(), 2);
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models[0].panels.is_empty());
}

#[test]
fn placing_an_mo_diagram_selects_it_with_both_frontier_rows_in_one_edit() {
    use reshiki::models3d::Style;

    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::Preset(0.07));
    act(&mut app, Action::Look(LookChoice::Mesh));
    app.tab.doc.models[0].style = Style::Wireframe;
    let before = app.tab.doc.clone();
    let atoms = before.atoms.iter().map(|a| a.id).collect::<Vec<_>>();
    let (lo, hi) = reshiki::scene::selection_bounds(&before, &atoms).unwrap();
    let frames = app.tab.history.frames();
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    assert!(!app.error, "{}", app.status);
    let [graphic] = app.tab.doc.graphics.as_slice() else {
        panic!("one graphic")
    };
    assert_eq!(app.tab.selected, [graphic.id]);
    assert_eq!(
        graphic.origin.x,
        hi.x + before.drawing_style.bond_length_world
    );
    assert_eq!(graphic.origin.y, lo.y);
    let mo = graphic.mo.as_deref().unwrap();
    assert!(mo.linked);
    assert_eq!(mo.result, key(&app));
    assert_eq!(
        (graphic.axis_x.x, graphic.axis_y.y),
        mo.natural_size(&before.drawing_style)
    );
    assert_eq!(
        mo.pictures
            .iter()
            .map(|p| (p.column, p.figure.orbital.index))
            .collect::<Vec<_>>(),
        [(0, 3), (0, 4)]
    );
    assert!(
        mo.pictures
            .iter()
            .all(|p| p.figure.iso == 0.07 && p.figure.look.mesh)
    );
    assert_eq!(
        graphic
            .mo_picture_models(&app.tab.doc)
            .map(|model| model.style)
            .collect::<Vec<_>>(),
        [Style::BallStick; 2]
    );
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .as_ref()
        .unwrap();
    assert_eq!(stored.alpha.rows, [3, 4]);
    assert_eq!(app.tab.history.frames(), frames + 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn mo_diagram_placement_clears_the_model_panels_and_other_ink() {
    use reshiki::document::Point;
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind};

    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::PlaceFrontier);
    let doc = &mut app.tab.doc;
    let atoms = doc.atoms.iter().map(|a| a.id).collect::<Vec<_>>();
    let (lo, hi) = reshiki::scene::selection_bounds(doc, &atoms).unwrap();
    let gap = doc.drawing_style.bond_length_world;
    let start = Point::new(hi.x + gap, lo.y);
    let obstacle = doc.next_id();
    doc.graphics.push(Graphic::dragged(
        obstacle,
        GraphicKind::Rectangle,
        start,
        Point::new(start.x + gap, hi.y + 2. * gap),
        Default::default(),
        BracketSides::Both,
        false,
    ));
    let (_, bottom) = reshiki::scene::selection_bounds(doc, &doc.all_ids()).unwrap();
    app.set_selection(vec![obstacle]);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: true,
        },
    );
    assert_eq!(app.status, "Run a calculation with orbitals first");
    assert_eq!(app.tab.doc.graphics.len(), 1);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    assert_eq!(
        app.tab.doc.graphics[1].origin,
        Point::new(lo.x, bottom.y + gap)
    );
}

#[tokio::test]
async fn placing_an_mo_diagram_reveals_it_beside_compact_properties() {
    use crate::appearance::Mode;
    use reshiki::{canvas_theme::CanvasTheme, document::Point, scene};

    let evidence = std::env::var_os("RESHIKI_MO_PLACEMENT_QA").map(std::path::PathBuf::from);
    let compact = iced::Size::new(1024., 700.);
    for size in [iced::Size::new(1280., 820.), compact] {
        if size != compact && evidence.is_none() {
            continue;
        }
        let mut app = tab();
        computed(&mut app);
        let _ = app.update(Message::WindowSize(size));
        app.inspector_open = false;
        app.inspector_tab = crate::app::InspectorTab::Predict;
        app.xtb.dock.inspector = false;
        app.tab.xtb.palette.collapsed = true;
        app.guides.rulers = false;
        app.tab.fit_to_view = false;
        let height = size.height - 160.;
        let viewport = iced::Size::new(app.canvas_column_width(), height);
        let _ = app.update(Message::Viewport(viewport));
        let (lo, hi) = scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
        app.tab.camera.center = Point::new(hi.x + 320., lo.y + 150.);
        app.tab.camera.zoom = 0.55;
        let before = app.tab.camera;

        act(
            &mut app,
            Action::PlaceDiagram {
                for_selection: false,
            },
        );
        assert!(!app.error, "{}", app.status);
        assert!(app.inspector_open);
        assert_eq!(app.inspector_tab, crate::app::InspectorTab::Properties);
        let [graphic] = app.tab.doc.graphics.as_slice() else {
            panic!("one placed MO diagram");
        };
        assert!(graphic.mo.is_some());
        assert_eq!(app.tab.selected, [graphic.id]);

        if let Some(dir) = &evidence {
            std::fs::create_dir_all(dir).unwrap();
            let actual = iced::Size::new(app.canvas_column_width(), height);
            let _ = app.update(Message::Viewport(actual));
            let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
            for (mode, canvas, theme) in [
                (Mode::Light, CanvasTheme::Light, "light"),
                (Mode::Dark, CanvasTheme::Dark, "dark"),
            ] {
                app.appearance.mode = mode;
                app.tab.doc.canvas_theme = canvas;
                ui.capture(
                    &app,
                    Some(&dir.join(format!("placed-mo-diagram-{theme}-{}.png", size.width))),
                );
            }
        }

        if size == compact {
            assert_eq!(app.viewport, viewport);
            let paper = app.guides.paper(iced::Rectangle::with_size(viewport));
            let width = app.uncovered_paper_width(paper.width);
            let (lo, hi) = scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
            let original_right = before.screen(hi, paper).x;
            assert!(
                original_right > width && original_right <= paper.width,
                "The diagram's right edge must start on the paper behind Properties: {original_right}"
            );
            assert_eq!(app.tab.camera.zoom, before.zoom);
            let visible = iced::Rectangle::with_size(iced::Size::new(width, paper.height));
            for point in [lo, hi] {
                let screen = app.tab.camera.screen(point, paper);
                assert!(
                    visible.contains(screen),
                    "The placed MO diagram must stay outside Properties: {screen:?} vs {visible:?}"
                );
            }
        }
    }
}

#[test]
fn mo_diagram_picture_toggles_from_the_tab_and_canvas_without_editing_the_main_surface() {
    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::Place);
    let main = app.tab.doc.models[0].surface.clone();
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app.tab.selected[0];
    let frames = app.tab.history.frames();
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 3));
    assert_eq!(
        app.tab.doc.graphics[0].mo.as_ref().unwrap().pictures.len(),
        1
    );
    let _ = app.update(Message::Canvas(crate::canvas::Edit::MoLevelClick(id, 0, 2)));
    assert_eq!(
        app.tab.doc.graphics[0].mo.as_ref().unwrap().pictures.len(),
        2
    );
    assert_eq!(app.tab.doc.models[0].surface, main);
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(app.xtb_orbital_choice(&target).index, 2);
    assert_eq!(app.tab.xtb.palette.view, View::Orbitals);
    assert_eq!(app.tab.history.frames(), frames + 2);
    let _ = app.update(Message::Undo);
    assert_eq!(
        app.tab.doc.graphics[0].mo.as_ref().unwrap().pictures.len(),
        1
    );
}

#[test]
fn orbitals_controls_follow_the_selected_matching_mo_diagram() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let before = app.tab.doc.clone();
    let first = before.graphics[0].clone();
    let mut second = first.clone();
    second.id = before.next_id();
    let id = second.id;
    app.tab.doc.graphics.push(second);
    app.changed(before);
    app.set_selection(vec![]);
    assert_eq!(app.xtb_orbital_target().unwrap().diagram, Some(first.id));
    app.set_selection(vec![id]);
    assert_eq!(app.xtb_orbital_target().unwrap().diagram, Some(id));

    let _ = app.update(Message::Canvas(crate::canvas::Edit::MoLevelClick(id, 0, 3)));
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(target.diagram, Some(id));
    assert_eq!(app.xtb_orbital_choice(&target).index, 3);
    assert_eq!(
        app.tab.doc.graphics[1].mo.as_ref().unwrap().pictures.len(),
        1
    );
    act(
        &mut app,
        Action::EditDiagram(target.diagram.unwrap(), DiagramEdit::Remove),
    );
    assert_eq!(app.tab.doc.graphics, [first]);
}

#[cfg(feature = "xtb")]
#[test]
fn place_mo_diagram_command_opens_matching_orbitals_and_places_once_rows_arrive() {
    let mut app = tab();
    app.tab.xtb.palette.view = View::Summary;
    app.tab.xtb.palette.collapsed = true;
    app.tab.xtb.orbitals.computing = None;
    app.set_selection(vec![app.tab.doc.atoms[0].id]);

    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: true,
        },
    );
    assert!(app.xtb_orbitals_visible());
    assert!(app.tab.xtb.orbitals.computing.is_some());
    assert!(app.tab.doc.graphics.is_empty());
    assert_eq!(app.status, "Computing the orbitals to place…");

    computed(&mut app);
    assert_eq!(app.tab.doc.graphics.len(), 1);
    assert_eq!(app.tab.selected, [app.tab.doc.graphics[0].id]);
}

#[cfg(feature = "xtb")]
#[test]
fn ticking_an_orbital_without_its_row_places_it_once_recomputed() {
    let mut app = tab();
    let frames = app.tab.history.frames();
    let target = app.xtb_orbital_target().unwrap();
    let choice = app.xtb_orbital_choice(&target);
    let pick = Pick::Level(0, 1);
    assert!(!app.xtb_pick_ready(&target, pick));
    assert!(app.xtb_pick_recoverable(&target, pick));

    act(&mut app, Action::Panel(pick, true));
    let target = app.xtb_orbital_target().unwrap();
    assert!(app.xtb_pick_queued(&target, pick));
    assert!(app.tab.doc.models[0].panels.is_empty());
    assert_eq!(app.status, "Computing the orbitals to place…");

    computed(&mut app);
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false)]);
    assert_eq!(app.tab.history.frames(), frames + 1);
    assert!(app.tab.xtb.orbitals.queued.is_none());
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(app.xtb_orbital_choice(&target), choice, "the preview stays");

    // Clearing a waiting tick cancels its placement.
    let pick = Pick::Level(0, 3);
    app.tab.xtb.orbitals.computed.clear();
    act(&mut app, Action::Panel(pick, true));
    act(&mut app, Action::Panel(pick, false));
    computed(&mut app);
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false)]);
}

#[test]
fn mo_diagram_places_and_selects_beta_when_alpha_levels_are_missing() {
    let mut partial = worker_orbitals();
    let mut beta = partial.alpha.clone();
    beta.occupations = vec![1., 1., 1., 1., 0., 0.];
    partial.beta = Beta::Unrestricted(beta);
    partial.alpha.energies_hartree.clear();
    partial.alpha.occupations.clear();
    partial.alpha.rows.clear();
    partial.alpha.coefficients.clear();
    let (mut app, _) = water(CalcTask::Energy);
    finish_energy(&mut app, Method::Gfn2, -5.07, partial.clone());
    let key = key(&app);
    act(&mut app, Action::Computed(key, Ok(Arc::new(partial))));
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    assert!(!app.error, "{}", app.status);
    let graphic = &app.tab.doc.graphics[0];
    let id = graphic.id;
    let mo = graphic.mo.as_deref().unwrap();
    assert!(mo.columns[0].energies_ev.is_empty());
    assert_eq!(mo.columns[1].label, "β");
    assert_eq!(mo.pictures.len(), 2);
    assert!(mo.pictures.iter().all(|picture| picture.column == 1));

    let _ = app.update(Message::Canvas(crate::canvas::Edit::MoLevelClick(id, 1, 4)));
    let target = app.xtb_orbital_target().unwrap();
    let choice = app.xtb_orbital_choice(&target);
    assert_eq!((choice.column, choice.index), (0, 4));
    let mo = app.tab.doc.graphics[0].mo.as_deref().unwrap();
    assert_eq!(mo.pictures.len(), 1);
}

/// A level ticked while another's rows compute is not part of that request:
/// its reply places the first, and the second asks again instead of failing.
#[cfg(feature = "xtb")]
#[test]
fn a_level_ticked_mid_request_waits_for_its_own_rows() {
    let mut app = tab();
    computed(&mut app);
    app.tab.xtb.orbitals.computed.clear();
    let frames = app.tab.history.frames();
    let (first, second) = (Pick::Level(0, 1), Pick::Level(0, 3));
    act(&mut app, Action::Panel(first, true));
    let queued = |app: &App| app.tab.xtb.orbitals.queued.clone().unwrap();
    assert_eq!(queued(&app).asked, Some(vec![first]));
    act(&mut app, Action::Panel(second, true));
    assert_eq!(queued(&app).panels, [first, second]);
    assert_eq!(queued(&app).asked, Some(vec![first]));

    let key = key(&app);
    act(
        &mut app,
        Action::Computed(key.clone(), Ok(Arc::new(worker_rows(&[1])))),
    );
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false)]);
    assert_eq!(app.tab.history.frames(), frames + 1);
    assert!(!app.error, "{}", app.status);
    assert_eq!(queued(&app).panels, [second]);
    assert_eq!(
        queued(&app).asked,
        Some(vec![second]),
        "a follow-up request"
    );
    assert!(app.tab.xtb.orbitals.computing.is_some());

    act(
        &mut app,
        Action::Computed(key, Ok(Arc::new(worker_rows(&[3])))),
    );
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false), (3, false)]);
    assert_eq!(app.tab.history.frames(), frames + 2);
    assert!(app.tab.xtb.orbitals.queued.is_none());
}

#[cfg(feature = "xtb")]
#[test]
fn an_empty_mo_diagram_waits_for_multiple_requested_rows_and_pins_each_on_arrival() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app.tab.selected[0];
    act(
        &mut app,
        Action::EditDiagram(id, DiagramEdit::RemovePictures),
    );
    app.tab.xtb.orbitals.computed.clear();
    let frames = app.tab.history.frames();
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 1));
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 2));
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 0));
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 0));
    assert_eq!(app.tab.history.frames(), frames);
    assert_eq!(app.tab.xtb.orbitals.pending_pictures.len(), 2);
    assert!(app.tab.xtb.orbitals.computing.is_some());
    let key = key(&app);
    act(
        &mut app,
        Action::Computed(key.clone(), Ok(Arc::new(worker_rows(&[1])))),
    );
    let mo = app.tab.doc.graphics[0].mo.as_ref().unwrap();
    assert_eq!(
        mo.pictures
            .iter()
            .map(|p| p.figure.orbital.index)
            .collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(app.tab.history.frames(), frames + 1);
    assert_eq!(app.tab.xtb.orbitals.pending_pictures.len(), 1);
    assert_eq!(
        app.tab.xtb.orbitals.pending_pictures[0]
            .picture
            .figure
            .orbital
            .index,
        2
    );
    assert_eq!(
        app.tab
            .xtb
            .orbitals
            .computing
            .as_ref()
            .map(|c| c.key.as_str()),
        Some(key.as_str()),
        "a partial reply starts a follow-up request for the remaining picture"
    );
    act(
        &mut app,
        Action::Computed(key, Ok(Arc::new(worker_rows(&[2])))),
    );
    let mo = app.tab.doc.graphics[0].mo.as_ref().unwrap();
    assert_eq!(
        mo.pictures
            .iter()
            .map(|p| p.figure.orbital.index)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(app.tab.history.frames(), frames + 2);
    assert!(app.tab.xtb.orbitals.pending_pictures.is_empty());
    assert_eq!(
        app.tab.doc.science.results[0]
            .result
            .orbitals
            .as_ref()
            .unwrap()
            .alpha
            .rows,
        [1, 2, 3, 4]
    );
}

fn tab_with_mo_diagram() -> App {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    app
}

fn rerun_diagram(app: &mut App) -> qcdata::Orbitals {
    let atom = app.tab.doc.atoms[0].id;
    app.set_selection(vec![atom]);
    app.xtb.settings.method = qcdata::XtbMethod::GXtb;
    let _ = app.update(Message::Xtb(XtbAction::Run));
    let mut new_levels = levels();
    new_levels.alpha.energies_hartree[4] += 0.05;
    finish_energy(app, Method::Gxtb, -5.07, new_levels.clone());
    assert!(!app.error, "{}", app.status);
    new_levels
}

fn reply_with_rerun_rows(app: &mut App, key: String, levels: &qcdata::Orbitals, rows: &[u32]) {
    let mut reply = worker_rows(rows);
    reply
        .alpha
        .energies_hartree
        .clone_from(&levels.alpha.energies_hartree);
    act(app, Action::Computed(key, Ok(Arc::new(reply))));
}

fn rerun_rows(doc: &Document) -> &[u32] {
    &doc.science
        .results
        .last()
        .unwrap()
        .result
        .orbitals
        .as_ref()
        .unwrap()
        .alpha
        .rows
}

#[test]
fn rerunning_relinks_only_linked_mo_diagrams_in_the_calculation_edit() {
    let mut app = tab_with_mo_diagram();
    let before_copy = app.tab.doc.clone();
    let mut unlinked = before_copy.graphics[0].clone();
    unlinked.id = before_copy.next_id();
    unlinked.mo.as_mut().unwrap().linked = false;
    app.tab.doc.graphics.push(unlinked.clone());
    app.changed(before_copy);
    let before = app.tab.doc.clone();
    let frames = app.tab.history.frames();
    let old_key = key(&app);
    let new_levels = rerun_diagram(&mut app);
    let linked = app.tab.doc.graphics[0].mo.as_ref().unwrap();
    assert_ne!(linked.result, old_key);
    assert_eq!(
        linked.result,
        science::result_key(&app.tab.doc.science.results.last().unwrap().result)
    );
    assert_eq!(linked.columns, levels::columns(&new_levels));
    assert!(
        linked
            .pictures
            .iter()
            .all(|p| p.figure.orbital.result == linked.result && p.figure.snapshot.is_none())
    );
    assert_eq!(app.tab.doc.graphics[1], unlinked);
    assert_eq!(app.tab.history.frames(), frames + 1);
    let after = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[cfg(not(feature = "desktop-lite"))]
#[tokio::test]
async fn saving_relinked_pictures_keeps_cached_rows_and_preserves_history() {
    use iced::futures::StreamExt;
    use reshiki::github::{RepoKey, workcopy};

    let mut app = tab_with_mo_diagram();
    let new_levels = rerun_diagram(&mut app);
    let relinked = app.tab.doc.clone();
    let diagram = relinked.graphics[0].mo.as_ref().unwrap();
    let key = diagram.result.clone();
    assert_eq!(
        relinked.orbital_pins()[&key],
        [(Spin::Alpha, 3), (Spin::Alpha, 4)]
    );
    let _ = app.update(Message::Undo);
    reply_with_rerun_rows(&mut app, key.clone(), &new_levels, &[0, 3, 4]);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, relinked);

    let id = relinked.graphics[0].id;
    act(&mut app, Action::EditDiagram(id, DiagramEdit::Below(3)));
    let edited = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, relinked);
    app.tab.mark_saved(relinked.clone());
    let revision = app.tab.revision;
    let undo: Vec<_> = app.tab.history.undo_frames().cloned().collect();
    let redo: Vec<_> = app.tab.history.redo_frames().cloned().collect();
    assert!(!undo.is_empty());
    assert_eq!(redo, [edited]);
    assert!(!app.dirty());

    // Further replies must leave the clean drawing and its redo step intact.
    reply_with_rerun_rows(&mut app, key, &new_levels, &[1, 3, 4]);
    assert_eq!(app.tab.doc, relinked);
    assert!(rerun_rows(&app.tab.doc).is_empty());
    assert_eq!(app.tab.revision, revision);
    assert!(app.tab.history.undo_frames().eq(&undo));
    assert!(app.tab.history.redo_frames().eq(&redo));
    assert!(!app.dirty());

    let dir = tempfile::tempdir().unwrap();
    let repo = RepoKey {
        owner: "octo".into(),
        repo: "lab".into(),
    };
    let path = workcopy::working_path(dir.path(), &repo, "diagram.rsk");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    app.github.root = Some(dir.path().into());
    app.tab.path = Some(path.clone());
    let task = app.save_drawing(None);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let Some(iced_runtime::Action::Output(message @ Message::Saved(..))) = stream.next().await
    else {
        panic!("missing native save result");
    };
    let completion = app.update(message);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc, relinked);
    assert_eq!(app.tab.saved, relinked);
    assert_eq!(app.tab.revision, revision);
    assert!(app.tab.history.undo_frames().eq(&undo));
    assert!(app.tab.history.redo_frames().eq(&redo));
    assert!(!app.dirty());

    let bytes = std::fs::read(path).unwrap();
    let reopened = Document::from_json(&bytes).unwrap();
    assert_eq!(rerun_rows(&reopened), [3, 4]);
    let (stored_index, _) = reopened.orbital_pins_by_result().next().unwrap();
    for (index, orbital) in reopened.orbital_pins_by_result() {
        assert_eq!(index, stored_index);
        assert!(
            stored_row(
                &reopened.science.results[index],
                orbital.spin,
                orbital.index as usize
            )
            .is_some()
        );
    }

    let mut stream = iced_runtime::task::into_stream(completion).unwrap();
    while stream.next().await.is_some() {}
    let versions = workcopy::snapshots(dir.path(), &repo, "diagram.rsk").unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(std::fs::read(&versions[0].path).unwrap(), bytes);
}

#[test]
fn editable_clipboard_snapshot_copies_cached_rows_for_the_selected_diagram() {
    let mut app = tab_with_mo_diagram();
    let levels = rerun_diagram(&mut app);
    let graphic = &app.tab.doc.graphics[0];
    let id = graphic.id;
    let key = graphic.mo.as_ref().unwrap().result.clone();
    reply_with_rerun_rows(&mut app, key, &levels, &[0, 3, 4]);

    app.set_selection(vec![id]);
    assert!(app.native_copy_snapshot().science.results.is_empty());

    let mut selected: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    selected.push(id);
    app.set_selection(selected);
    let snapshot = app.native_copy_snapshot();
    let copied = Document::from_json(&snapshot.file_json().unwrap()).unwrap();
    let mut pasted = Document::default();
    reshiki::editing::append(&mut pasted, &copied, Default::default());
    assert_eq!(rerun_rows(&pasted), [3, 4]);
    assert!(rerun_rows(&app.tab.doc).is_empty());
}

#[test]
fn exporting_an_unrelated_selection_skips_orbitals_but_a_diagram_keeps_its_source_rows() {
    let mut app = tab_with_mo_diagram();
    let levels = rerun_diagram(&mut app);
    let graphic = app.tab.doc.graphics[0].id;
    let key = app.tab.doc.graphics[0].mo.as_ref().unwrap().result.clone();
    reply_with_rerun_rows(&mut app, key, &levels, &[3, 4]);
    let orbitals = &app.tab.xtb.orbitals;
    let doc = &app.tab.doc;
    let partial = orbitals.export_snapshot(doc.clone(), Some(&[doc.atoms[0].id]));
    assert!(rerun_rows(&partial).is_empty());
    assert!(Arc::ptr_eq(
        &partial.science.results.last().unwrap().result,
        &doc.science.results.last().unwrap().result,
    ));
    let diagram = orbitals.export_snapshot(doc.clone(), Some(&[graphic]));
    assert_eq!(rerun_rows(&diagram), [3, 4]);
    assert!(rerun_rows(doc).is_empty());
}

#[test]
fn save_snapshot_requires_a_current_attachment_and_matching_geometry() {
    let mut app = tab_with_mo_diagram();
    let levels = rerun_diagram(&mut app);
    let key = app.tab.doc.graphics[0].mo.as_ref().unwrap().result.clone();
    reply_with_rerun_rows(&mut app, key, &levels, &[3, 4]);
    let orbitals = &app.tab.xtb.orbitals;
    let ready = app.tab.doc.clone();
    let enriched = orbitals.save_snapshot(ready.clone());
    assert_eq!(rerun_rows(&enriched), [3, 4]);

    let mut stale = ready.clone();
    stale.atoms[0].charge += 1;
    assert_eq!(orbitals.save_snapshot(stale.clone()), stale);

    let mut moved = ready;
    moved.models[0].atoms[0].xyz[2] += 0.01;
    assert_eq!(orbitals.save_snapshot(moved.clone()), moved);

    let mut stored = enriched;
    stored.atoms[0].charge += 1;
    assert_eq!(orbitals.save_snapshot(stored.clone()), stored);
}

#[test]
fn save_snapshot_keeps_pictures_on_the_result_that_already_has_their_rows() {
    let mut app = tab_with_mo_diagram();
    let stored = app.tab.doc.science.results[0].clone();
    app.tab.doc.science.results.push(Stored {
        result: Arc::new(stored.result.light(&[])),
        ..stored
    });
    assert!(rerun_rows(&app.tab.doc).is_empty());
    let snapshot = app.tab.xtb.orbitals.save_snapshot(app.tab.doc.clone());
    assert_eq!(snapshot, app.tab.doc);
}

#[test]
fn a_stale_rerun_keeps_the_linked_mo_diagram_and_its_snapshots() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let small = app.tab.doc.graphics[0]
        .mo_picture_models(&app.tab.doc)
        .next()
        .unwrap();
    let view = surface::draw::view_signature(&app.tab.doc, &small);
    let shapes =
        surface::snapshot::encode(&Primitive::Surface { groups: vec![] }, Default::default())
            .unwrap();
    let before = app.tab.doc.clone();
    app.tab.doc.graphics[0].mo.as_mut().unwrap().pictures[0]
        .figure
        .snapshot = Some(surface::Snapshot {
        esp_limit: None,
        phase_colors: None,
        view,
        shapes,
        reach: 1.,
    });
    app.changed(before);
    let diagram = app.tab.doc.graphics[0].clone();
    let old_key = key(&app);
    let atom = app.tab.doc.atoms[0].id;
    app.set_selection(vec![atom]);
    app.xtb.settings.method = qcdata::XtbMethod::GXtb;
    let _ = app.update(Message::Xtb(XtbAction::Run));
    assert!(app.xtb_running());

    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(atom).unwrap().charge = 1;
    app.changed(before);
    let mut new_levels = levels();
    new_levels.alpha.energies_hartree[4] += 0.05;
    finish_energy(&mut app, Method::Gxtb, -5.07, new_levels);

    assert!(!app.error, "{}", app.status);
    let stored = app.tab.doc.science.results.last().unwrap();
    assert_ne!(science::result_key(&stored.result), old_key);
    assert_eq!(
        app.tab
            .doc
            .science
            .attachment(stored.attachment)
            .unwrap()
            .freshness(&app.tab.doc),
        science::Freshness::Stale,
        "the rerun result is retained as stale"
    );
    assert_eq!(app.tab.doc.graphics[0], diagram);
}

#[test]
fn adding_an_mo_picture_extends_either_range_and_resizes_in_one_undo_step() {
    use reshiki::document::Point;

    for (index, edit, range) in [
        (1, DiagramEdit::Below(8), (8, 2)),
        (18, DiagramEdit::Above(8), (2, 8)),
    ] {
        let orbitals = wide_orbitals();
        let mut app = tab_with_orbitals(orbitals.clone());
        let key = key(&app);
        act(&mut app, Action::Computed(key, Ok(Arc::new(orbitals))));
        act(
            &mut app,
            Action::PlaceDiagram {
                for_selection: false,
            },
        );
        let id = app.tab.selected[0];
        let before = app.tab.doc.clone();
        app.tab.doc.graphics[0].axis_x = Point::new(200., 80.);
        app.tab.doc.graphics[0].axis_y = Point::new(-50., 130.);
        app.changed(before);
        let before = app.tab.doc.clone();
        let frames = app.tab.history.frames();
        act(&mut app, Action::EditDiagram(id, edit));
        let stepped = app.tab.doc.graphics[0].clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);

        act(&mut app, Action::ToggleDiagramPicture(id, 0, index));
        assert!(!app.error, "{}", app.status);
        let g = &app.tab.doc.graphics[0];
        let mo = g.mo.as_ref().unwrap();
        assert_eq!((mo.below, mo.above), range);
        assert!(super::diagram::has_picture(mo, 0, index));
        assert_eq!(app.tab.history.frames(), frames + 1);
        assert_eq!(g.origin, stepped.origin);
        let (w, h) = mo.natural_size(&app.tab.doc.drawing_style);
        let (step_w, step_h) = stepped
            .mo
            .as_ref()
            .unwrap()
            .natural_size(&app.tab.doc.drawing_style);
        for (actual, expected) in [
            (g.axis_x.x / w, stepped.axis_x.x / step_w),
            (g.axis_x.y / w, stepped.axis_x.y / step_w),
            (g.axis_y.x / h, stepped.axis_y.x / step_h),
            (g.axis_y.y / h, stepped.axis_y.y / step_h),
        ] {
            assert!(
                (actual - expected).abs() < 1e-5,
                "picture addition keeps the same axis scale as the range stepper"
            );
        }
        let _ = app.update(Message::Undo);
        assert_eq!(
            app.tab.doc, before,
            "one Undo removes the picture and range edit"
        );
    }
}

#[test]
fn an_mo_picture_beyond_either_range_limit_does_not_change_the_drawing() {
    let orbitals = wide_orbitals();
    let mut app = tab_with_orbitals(orbitals.clone());
    let key = key(&app);
    act(&mut app, Action::Computed(key, Ok(Arc::new(orbitals))));
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app.tab.selected[0];
    let before = app.tab.doc.clone();
    let frames = app.tab.history.frames();
    for index in [0, 19] {
        act(&mut app, Action::ToggleDiagramPicture(id, 0, index));
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.history.frames(), frames);
        assert!(app.tab.xtb.orbitals.pending_pictures.is_empty());
        assert_eq!(app.status, "This orbital is out of the diagram's range");
        assert!(app.status.chars().count() <= 60);
    }
}

#[test]
fn an_mo_picture_requires_its_spin_level_in_the_resolved_result() {
    for column in 0..=1 {
        // Every occupied row, as the tab asks for them to localize.
        let mut orbitals = worker_rows(&[0, 1, 2, 3, 4]);
        orbitals.alpha.occupations = vec![1., 1., 1., 1., 0., 0.];
        orbitals.beta = Beta::Unrestricted(orbitals.alpha.clone());
        let mut app = tab_with_orbitals(orbitals.clone());
        let result_key = key(&app);
        act(
            &mut app,
            Action::Computed(result_key.clone(), Ok(Arc::new(orbitals))),
        );
        act(
            &mut app,
            Action::PlaceDiagram {
                for_selection: false,
            },
        );
        let id = app.tab.selected[0];
        // A native diagram can retain more levels than its referenced result.
        // Keep the opposite spin's level so that the gate must check this spin.
        let result = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
        let orbitals = result.orbitals.as_mut().unwrap();
        let set = match (&mut orbitals.beta, column) {
            (Beta::Unrestricted(beta), 1) => beta,
            _ => &mut orbitals.alpha,
        };
        set.energies_hartree.pop();
        set.occupations.pop();
        assert_eq!(key(&app), result_key);
        assert!(
            app.tab.doc.graphics[0]
                .mo
                .as_ref()
                .unwrap()
                .range_for_picture(column, 5)
                .is_some()
        );
        let before = app.tab.doc.clone();
        let frames = app.tab.history.frames();

        act(&mut app, Action::ToggleDiagramPicture(id, column, 5));

        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.history.frames(), frames);
        assert!(app.tab.xtb.orbitals.pending_pictures.is_empty());
        assert!(app.tab.xtb.orbitals.computing.is_none());
        assert!(!app.error);
        assert_eq!(app.status, "This orbital is not in the result");
        assert!(app.status.chars().count() <= 60);
    }
}

#[cfg(feature = "xtb")]
#[test]
fn a_pending_mo_picture_retires_when_its_result_loses_the_requested_spin_level() {
    for column in 0..=1 {
        let mut orbitals = worker_rows(&[3, 4]);
        orbitals.alpha.occupations = vec![1., 1., 1., 1., 0., 0.];
        orbitals.beta = Beta::Unrestricted(orbitals.alpha.clone());
        let mut app = tab_with_orbitals(orbitals.clone());
        let result_key = key(&app);
        act(
            &mut app,
            Action::Computed(result_key.clone(), Ok(Arc::new(orbitals.clone()))),
        );
        act(
            &mut app,
            Action::PlaceDiagram {
                for_selection: false,
            },
        );
        let id = app.tab.selected[0];
        act(&mut app, Action::ToggleDiagramPicture(id, column, 5));
        assert_eq!(app.tab.xtb.orbitals.pending_pictures.len(), 1);
        assert!(app.tab.xtb.orbitals.computing.is_some());

        // The result identity and model geometry remain valid, but the resolved
        // spectrum no longer holds the row when its worker reply arrives.
        let result = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
        for spectrum in [result.orbitals.as_mut().unwrap(), &mut orbitals] {
            let set = match (&mut spectrum.beta, column) {
                (Beta::Unrestricted(beta), 1) => beta,
                _ => &mut spectrum.alpha,
            };
            set.energies_hartree.pop();
            set.occupations.pop();
        }
        assert_eq!(key(&app), result_key);
        let before = app.tab.doc.clone();
        let frames = app.tab.history.frames();

        act(
            &mut app,
            Action::Computed(result_key, Ok(Arc::new(orbitals))),
        );

        assert_eq!(app.tab.doc, before, "the late row is not pinned or placed");
        assert_eq!(app.tab.history.frames(), frames);
        assert!(app.tab.xtb.orbitals.pending_pictures.is_empty());
        assert!(app.tab.xtb.orbitals.computing.is_none());
        assert!(!app.error);
        assert_eq!(app.status, "This orbital is not in the result");
        assert!(app.status.chars().count() <= 60);
    }
}

#[test]
fn an_mo_picture_requires_a_current_attachment_and_matching_model_geometry() {
    for stale_attachment in [false, true] {
        let mut app = tab();
        computed(&mut app);
        act(
            &mut app,
            Action::PlaceDiagram {
                for_selection: false,
            },
        );
        let id = app.tab.selected[0];
        let before = app.tab.doc.clone();
        if stale_attachment {
            app.tab.doc.atoms[0].charge = 1;
        } else {
            app.tab.doc.models[0].atoms[0].xyz[2] += 0.01;
        }
        app.changed(before);
        let small = app.tab.doc.graphics[0]
            .mo_picture_models(&app.tab.doc)
            .next()
            .unwrap();
        assert!(!surface::draw::figure_ready(&app.tab.doc, &small));
        app.tab.xtb.orbitals.computed.clear();
        let before = app.tab.doc.clone();
        let frames = app.tab.history.frames();
        act(&mut app, Action::ToggleDiagramPicture(id, 0, 1));
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.history.frames(), frames);
        assert!(app.tab.xtb.orbitals.pending_pictures.is_empty());
        assert_eq!(app.status, "The orbital no longer matches this molecule");
        assert!(app.status.chars().count() <= 60);
    }
}

#[test]
fn adding_an_mo_picture_uses_the_renderers_geometry_tolerance() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app.tab.selected[0];
    let before = app.tab.doc.clone();
    app.tab.doc.models[0].atoms[0].xyz[2] += 0.0005;
    app.changed(before);
    let small = app.tab.doc.graphics[0]
        .mo_picture_models(&app.tab.doc)
        .next()
        .unwrap();
    assert!(surface::draw::figure_ready(&app.tab.doc, &small));
    let frames = app.tab.history.frames();
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 1));
    assert!(!app.error, "{}", app.status);
    assert!(super::diagram::has_picture(
        app.tab.doc.graphics[0].mo.as_ref().unwrap(),
        0,
        1
    ));
    assert_eq!(app.tab.history.frames(), frames + 1);
}

#[cfg(feature = "xtb")]
#[test]
fn a_pending_mo_picture_retires_when_its_source_geometry_changes() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app.tab.selected[0];
    app.tab.xtb.orbitals.computed.clear();
    act(&mut app, Action::ToggleDiagramPicture(id, 0, 1));
    assert_eq!(app.tab.xtb.orbitals.pending_pictures.len(), 1);
    assert!(app.tab.xtb.orbitals.computing.is_some());

    let before = app.tab.doc.clone();
    app.tab.doc.models[0].atoms[0].xyz[2] += 0.01;
    app.changed(before);
    let stored = &app.tab.doc.science.results[0];
    assert_eq!(
        app.tab
            .doc
            .science
            .attachment(stored.attachment)
            .unwrap()
            .freshness(&app.tab.doc),
        science::Freshness::Current,
        "the attachment still matches; only the accepted model geometry changed"
    );
    let small = app.tab.doc.graphics[0]
        .mo_picture_models(&app.tab.doc)
        .next()
        .unwrap();
    assert!(!surface::draw::figure_ready(&app.tab.doc, &small));
    let before = app.tab.doc.clone();
    let frames = app.tab.history.frames();
    computed(&mut app);
    assert_eq!(app.tab.doc, before, "the late row is not pinned or placed");
    assert_eq!(app.tab.history.frames(), frames);
    assert!(app.tab.xtb.orbitals.pending_pictures.is_empty());
    assert_eq!(app.status, "The orbital no longer matches this molecule");
    assert!(app.status.chars().count() <= 60);
}

#[test]
fn restyling_an_old_diagram_is_one_edit_and_preserves_its_affine_scale() {
    use reshiki::{document::Point, graphics::MoLayout};

    let mut app = tab();
    app.tab.doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.rsk"
    ))
    .unwrap();
    let g = &mut app.tab.doc.graphics[0];
    g.axis_x = Point::new(g.axis_x.x, 25.);
    g.axis_y = Point::new(-38., g.axis_y.y);
    let id = g.id;
    let before = app.tab.doc.clone();
    let style = &before.drawing_style;
    let old = &before.graphics[0];
    let (w, h) = old.mo.as_ref().unwrap().natural_size(style);
    let frames = app.tab.history.frames();
    act(
        &mut app,
        Action::EditDiagram(id, DiagramEdit::Restyle(MoLayout::Aligned)),
    );
    let restyled = &app.tab.doc.graphics[0];
    let mo = restyled.mo.as_ref().unwrap();
    assert_eq!(mo.layout, MoLayout::Aligned);
    let (new_w, new_h) = mo.natural_size(style);
    assert_eq!(restyled.origin, old.origin);
    assert_eq!(
        restyled.axis_x,
        Point::new(old.axis_x.x * (new_w / w), old.axis_x.y * (new_w / w))
    );
    assert_eq!(
        restyled.axis_y,
        Point::new(old.axis_y.x * (new_h / h), old.axis_y.y * (new_h / h))
    );
    assert_eq!(app.tab.history.frames(), frames + 1);
    let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.graphics[0], *restyled);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn mo_diagram_range_and_unlink_are_undoable_and_keep_the_frame_scale() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app.tab.selected[0];
    let before = app.tab.doc.clone();
    let frame = &before.graphics[0];
    let (w, h) = frame
        .mo
        .as_ref()
        .unwrap()
        .natural_size(&before.drawing_style);
    let frames = app.tab.history.frames();
    act(&mut app, Action::EditDiagram(id, DiagramEdit::Below(0)));
    act(&mut app, Action::EditDiagram(id, DiagramEdit::Above(8)));
    act(&mut app, Action::EditDiagram(id, DiagramEdit::Unlink));
    let g = &app.tab.doc.graphics[0];
    let mo = g.mo.as_ref().unwrap();
    assert_eq!((mo.below, mo.above, mo.linked), (0, 8, false));
    let (new_w, new_h) = mo.natural_size(&before.drawing_style);
    assert_eq!(g.origin, frame.origin);
    assert_eq!(
        (g.axis_x.x / new_w, g.axis_y.y / new_h),
        (frame.axis_x.x / w, frame.axis_y.y / h)
    );
    assert_eq!(app.tab.history.frames(), frames + 3);
    for _ in 0..3 {
        let _ = app.update(Message::Undo);
    }
    assert_eq!(app.tab.doc, before);
}

#[test]
fn native_clipboard_paste_remaps_the_molecule_and_delete_removes_the_mo_diagram() {
    for cross_theme in [false, true] {
        native_mo_paste_and_delete(cross_theme);
    }
}

fn native_mo_paste_and_delete(cross_theme: bool) {
    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::Preset(0.061_234_5));
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let g = &app.tab.doc.graphics[0];
    let small = g.mo_picture_models(&app.tab.doc).next().unwrap();
    let view = surface::draw::view_signature(&app.tab.doc, &small);
    let shapes =
        surface::snapshot::encode(&Primitive::Surface { groups: vec![] }, Default::default())
            .unwrap();
    app.tab.doc.graphics[0].mo.as_mut().unwrap().pictures[0]
        .figure
        .snapshot = Some(surface::Snapshot {
        esp_limit: None,
        phase_colors: None,
        view,
        shapes,
        reach: 1.,
    });
    let doc = &app.tab.doc;
    let part = reshiki::clipboard::selection_or_drawing(doc, &doc.all_ids());
    let part = Document::from_json(&part.file_json().unwrap()).unwrap();
    let original = doc.graphics[0].mo.as_ref().unwrap();
    let original_atom = original.molecule;
    let pictures = original.pictures.clone();
    if cross_theme {
        app.tab.doc.canvas_theme = app.tab.doc.canvas_theme.toggled();
    }
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(reshiki::clipboard::PasteOutcome::native(part)),
    );
    assert!(!app.error, "{}", app.status);
    let pasted = &app.tab.doc.graphics[1];
    let id = pasted.id;
    let mo = pasted.mo.as_ref().unwrap();
    assert_eq!(mo.pictures[1], pictures[1]);
    assert_eq!(mo.pictures[0].figure.orbital, pictures[0].figure.orbital);
    let saved = mo.pictures[0].figure.snapshot.as_ref().unwrap();
    let source = pictures[0].figure.snapshot.as_ref().unwrap();
    assert_eq!(saved.shapes, source.shapes);
    let small = pasted.mo_picture_models(&app.tab.doc).next().unwrap();
    assert_eq!(
        saved.view == surface::draw::view_signature(&app.tab.doc, &small),
        !cross_theme,
        "cross_theme = {cross_theme}"
    );
    assert_ne!(mo.molecule, original_atom);
    assert!(app.tab.selected.contains(&mo.molecule.unwrap()));
    assert!(app.tab.selected.contains(&id));
    app.set_selection(vec![id]);
    let _ = app.update(Message::Delete);
    assert_eq!(app.tab.doc.graphics.len(), 1);
    assert_eq!(app.tab.doc.models.len(), 2);
}

#[test]
fn localized_orbitals_list_place_and_keep_every_occupied_row() {
    let mut app = tab();
    computed(&mut app);
    let key = key(&app);
    let _ = app.xtb_orbitals_sync();
    assert_eq!(
        app.tab.xtb.orbitals.localizing.as_deref(),
        Some(key.as_str())
    );
    let basis = worker_orbitals().basis.unwrap();
    act(
        &mut app,
        Action::Localizing(key.clone(), super::localized::water_for_test(basis)),
    );
    assert_eq!(app.tab.xtb.orbitals.localizing, None);
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(app.xtb_ibo_label(&key, 2).as_deref(), Some("σ O1–H2"));
    // The two oxygen lone pairs are numbered apart.
    assert_eq!(app.xtb_ibo_label(&key, 1).as_deref(), Some("n O1 (2)"));
    // Each occupied canonical level reads as its localized parts.
    let column = &target.columns[0];
    assert!(app.xtb_makeup(&target, column, 3).is_some());
    assert!(
        app.xtb_makeup(&target, column, 4).is_none(),
        "virtual levels have no makeup"
    );

    // Two clicks from the tab: Localized, then an orbital.
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::ChooseIbo(0));
    let shown = app.display_document().models[0]
        .surface
        .clone()
        .expect("a preview");
    assert!(shown.orbital.localized);
    assert_eq!(
        (shown.orbital.index, shown.orbital.result.as_str()),
        (0, key.as_str())
    );
    assert!(
        app.tab.doc.models[0].surface.is_none(),
        "previews leave the drawing alone"
    );
    act(&mut app, Action::HoverIbo(0, true));
    assert!(!app.xtb_ibo_highlight().is_empty());
    // Entering the next row before leaving this one keeps the next row's rings.
    act(&mut app, Action::HoverIbo(1, true));
    act(&mut app, Action::HoverIbo(0, false));
    assert_eq!(app.tab.xtb.orbitals.hover, Some(1));

    // Place keeps every occupied row, which a reopened file localizes again.
    let frames = app.tab.history.frames();
    act(&mut app, Action::Place);
    assert_eq!(app.tab.history.frames(), frames + 1);
    let placed = app.tab.doc.models[0].surface.clone().unwrap();
    assert!(placed.orbital.localized);
    assert_eq!(
        app.tab.doc.file_version(),
        reshiki::document::LOCALIZED_ORBITALS
    );
    let stored = app.tab.doc.science.results[0].result.clone();
    let kept = stored.orbitals.as_ref().unwrap();
    assert_eq!(kept.alpha.rows, [0, 1, 2, 3]);
    let (_, row) = app.xtb_ibo_row(&key, 0).unwrap();
    assert_eq!(row, [0., 0., 0., 1., 0., 0.]);

    // Choosing a canonical level previews it; Replace on model pins it.
    act(&mut app, Action::Homo);
    assert_eq!(app.tab.doc.models[0].surface.as_ref(), Some(&placed));
    let shown = app.display_document().models[0].surface.clone().unwrap();
    assert!(!shown.orbital.localized);
    act(&mut app, Action::Place);
    let placed = app.tab.doc.models[0].surface.clone().unwrap();
    assert!(!placed.orbital.localized);
    assert_eq!(placed.orbital.index, 3);
}

#[test]
fn localized_mode_hides_the_canonical_mo_diagram_toggle() {
    let mut app = tab();
    computed(&mut app);
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let basis = worker_orbitals().basis.unwrap();
    let ibos = super::localized::water_for_test(basis);
    let key = key(&app);
    act(&mut app, Action::Localizing(key, ibos));
    let target = app.xtb_orbital_target().unwrap();
    let choice = app.xtb_orbital_choice(&target);
    assert!(app.xtb_diagram_toggle(&target, &choice).is_some());

    // The diagram holds canonical levels, not the localized orbital on screen.
    act(&mut app, Action::Localized(true));
    let target = app.xtb_orbital_target().unwrap();
    assert_eq!(app.xtb_diagram_toggle(&target, &choice), None);
}

#[test]
fn a_result_kept_without_its_occupied_rows_says_why_it_cannot_localize() {
    // A light save kept only the placed canonical orbital's row.
    let mut app = tab_with_orbitals(worker_rows(&[3]));
    let key = key(&app);
    let _ = app.xtb_orbitals_sync();
    let state = &app.tab.xtb.orbitals;
    if super::super::available() {
        assert!(state.computing.is_some(), "the engine recomputes the rows");
        assert!(app.xtb_ibos(&key).is_none());
    } else {
        assert!(state.computing.is_none());
        assert_eq!(state.localizing, None);
        assert!(
            matches!(app.xtb_ibos(&key), Some(Err(e)) if e == super::localized::ROWS_MISSING),
            "without the engine the list says why and what to do"
        );
    }
}

fn panel_orbitals(doc: &Document) -> Vec<(u32, bool)> {
    (doc.models[0].panels.iter())
        .map(|p| (p.figure.orbital.index, p.figure.orbital.localized))
        .collect()
}

#[test]
fn arbitrary_orbitals_accumulate_as_canvas_panels_through_undo_and_reopening() {
    let mut app = tab();
    computed(&mut app);
    let frames = app.tab.history.frames();
    // Ticking a row places it at once, whatever is previewed: HOMO−2, HOMO.
    act(&mut app, Action::Panel(Pick::Level(0, 1), true));
    act(&mut app, Action::Panel(Pick::Level(0, 3), true));
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false), (3, false)]);
    assert_eq!(app.tab.history.frames(), frames + 2);
    // Ticking a placed one again changes nothing; LUMO+1 is one more step.
    act(&mut app, Action::Panel(Pick::Level(0, 3), true));
    assert_eq!(app.tab.history.frames(), frames + 2);
    act(&mut app, Action::Panel(Pick::Level(0, 5), true));
    assert_eq!(app.tab.history.frames(), frames + 3);
    let model = &app.tab.doc.models[0];
    let captions: Vec<_> = model.panels.iter().map(|p| p.caption.as_str()).collect();
    assert_eq!(captions.len(), 3);
    for (caption, name) in captions
        .iter()
        .zip(["HOMO−2 (", "HOMO (−8.16 eV)", "LUMO+1 ("])
    {
        assert!(caption.starts_with(name), "{caption}");
    }
    assert!(
        model.surface.is_none(),
        "panels leave the model's own orbital alone"
    );
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .clone()
        .unwrap();
    assert_eq!(stored.alpha.rows, [1, 3, 5]);
    // All three are drawn, captioned, under the molecule.
    let (_, hi) = reshiki::models3d::frame(&app.tab.doc, model).unwrap();
    let texts: Vec<_> = reshiki::scene::primitives(&app.tab.doc)
        .into_iter()
        .filter_map(|p| match p {
            Primitive::Text { text, position, .. } if text.ends_with("eV)") => Some(position),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 3);
    assert!(texts.iter().all(|p| p.y > hi.y));
    // Clearing HOMO's tick removes that panel alone.
    act(&mut app, Action::Panel(Pick::Level(0, 3), false));
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false), (5, false)]);
    let _ = app.update(Message::Undo);
    assert_eq!(panel_orbitals(&app.tab.doc).len(), 3);
    let _ = app.update(Message::Undo);
    assert_eq!(panel_orbitals(&app.tab.doc), [(1, false), (3, false)]);
    let _ = app.update(Message::Redo);
    assert_eq!(panel_orbitals(&app.tab.doc).len(), 3);
    // Properties removes one panel; the others stay.
    act(&mut app, Action::RemovePanels(0, Some(0)));
    assert_eq!(panel_orbitals(&app.tab.doc), [(3, false), (5, false)]);

    let saved = app.tab.xtb.orbitals.save_snapshot(app.tab.doc.clone());
    let reopened = Document::from_json(&saved.file_json().unwrap()).unwrap();
    assert_eq!(panel_orbitals(&reopened), [(3, false), (5, false)]);
    let captions = |doc: &Document| {
        (doc.models[0].panels.iter())
            .map(|p| p.caption.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(captions(&reopened), captions(&app.tab.doc));
    for panel in &reopened.models[0].panels {
        let orbital = &panel.figure.orbital;
        let row = stored_row(
            &reopened.science.results[0],
            orbital.spin,
            orbital.index as usize,
        );
        assert!(row.is_some(), "the reopened file keeps each panel's row");
    }

    act(&mut app, Action::RemovePanels(0, None));
    assert!(app.tab.doc.models[0].panels.is_empty());
    let _ = app.update(Message::Undo);
    assert_eq!(panel_orbitals(&app.tab.doc).len(), 2);
}

#[tokio::test]
async fn ticked_rows_are_exactly_the_orbitals_on_the_canvas() {
    let size = iced::Size::new(1280., 820.);
    let mut app = tab();
    computed(&mut app);
    let _ = app.update(Message::WindowSize(size));
    app.xtb.dock.inspector = true;
    app.xtb_reveal_results_dock();
    act(&mut app, Action::Panel(Pick::Level(0, 1), true));
    // Previewing the LUMO ticks nothing.
    act(&mut app, Action::Lumo);
    let mut ui =
        crate::app::drawing_polish_qa::Ui::with_backend(size, false, Some("tiny-skia")).await;
    let snapshot = ui.semantics(&app);
    let ticks: Vec<_> = (snapshot.nodes.iter())
        .filter(|n| n.id.starts_with("xtb-orbital-tick-"))
        .collect();
    assert!(ticks.len() > 2);
    let ticked: Vec<_> = (ticks.iter())
        .filter(|n| n.checked == Some(true))
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(ticked, ["xtb-orbital-tick-0-1"]);
}

#[test]
fn previewing_another_orbital_never_edits_the_pinned_orbital_or_the_panels() {
    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::Place);
    act(&mut app, Action::PlaceFrontier);
    assert_eq!(panel_orbitals(&app.tab.doc), [(3, false), (4, false)]);
    let drawing = app.tab.doc.clone();
    let frames = app.tab.history.frames();
    act(&mut app, Action::Choose(0, 1));
    act(&mut app, Action::Step(1));
    act(&mut app, Action::Lumo);
    assert_eq!(app.tab.doc, drawing, "browsing edits nothing");
    assert_eq!(app.tab.history.frames(), frames);
    // The model previews the LUMO in place of the pinned HOMO.
    let shown = app.display_document().models[0].surface.clone().unwrap();
    assert_eq!(shown.orbital.index, 4);
    // Replace on model is explicit, and leaves the panels alone.
    act(&mut app, Action::Place);
    assert_eq!(app.tab.history.frames(), frames + 1);
    let pinned = app.tab.doc.models[0].surface.clone().unwrap();
    assert_eq!(pinned.orbital.index, 4);
    assert_eq!(panel_orbitals(&app.tab.doc), [(3, false), (4, false)]);
    act(&mut app, Action::Remove);
    assert!(app.tab.doc.models[0].surface.is_none());
    assert_eq!(panel_orbitals(&app.tab.doc), [(3, false), (4, false)]);
}

#[test]
fn localized_and_canonical_orbitals_share_the_canvas_panels() {
    let mut app = tab();
    computed(&mut app);
    let key = key(&app);
    let basis = worker_orbitals().basis.unwrap();
    act(
        &mut app,
        Action::Localizing(key, super::localized::water_for_test(basis)),
    );
    act(&mut app, Action::Localized(true));
    let frames = app.tab.history.frames();
    for rank in [2, 0, 3] {
        act(&mut app, Action::Panel(Pick::Ibo(rank), true));
    }
    act(&mut app, Action::Localized(false));
    act(&mut app, Action::Panel(Pick::Level(0, 3), true));
    assert_eq!(
        panel_orbitals(&app.tab.doc),
        [(2, true), (0, true), (3, true), (3, false)]
    );
    assert_eq!(app.tab.history.frames(), frames + 4, "one step per tick");
    // Clearing a localized tick removes that panel; Undo and Redo follow.
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::Panel(Pick::Ibo(0), false));
    assert_eq!(
        panel_orbitals(&app.tab.doc),
        [(2, true), (3, true), (3, false)]
    );
    let _ = app.update(Message::Undo);
    assert_eq!(panel_orbitals(&app.tab.doc).len(), 4);
    let _ = app.update(Message::Redo);
    assert_eq!(panel_orbitals(&app.tab.doc).len(), 3);
    let _ = app.update(Message::Undo);
    let captions: Vec<_> = (app.tab.doc.models[0].panels.iter())
        .map(|p| p.caption.as_str())
        .collect();
    assert_eq!(
        captions,
        ["σ O1–H2", "n O1 (1)", "σ O1–H3", "HOMO (−8.16 eV)"]
    );
    // Localized panels keep every occupied row, which reopening localizes.
    let stored = app.tab.doc.science.results[0]
        .result
        .orbitals
        .clone()
        .unwrap();
    assert_eq!(stored.alpha.rows, [0, 1, 2, 3]);
    assert!(app.tab.doc.models[0].surface.is_none());
}

#[test]
fn open_shell_spin_columns_place_their_own_levels() {
    let orbitals = worker_orbitals();
    let open = qcdata::Orbitals {
        beta: Beta::SameOrbitals {
            occupations: vec![1., 1., 1., 0., 0., 0.],
        },
        alpha: OrbitalSet {
            occupations: vec![1., 1., 1., 1., 0., 0.],
            ..orbitals.alpha.clone()
        },
        ..orbitals
    };
    let mut app = tab_with_orbitals(open);
    act(&mut app, Action::Column(1));
    act(&mut app, Action::Homo);
    act(&mut app, Action::Panel(Pick::Level(1, 2), true));
    act(&mut app, Action::Column(0));
    act(&mut app, Action::Homo);
    act(&mut app, Action::Panel(Pick::Level(0, 3), true));
    let captions: Vec<_> = (app.tab.doc.models[0].panels.iter())
        .map(|p| p.caption.clone())
        .collect();
    assert_eq!(captions.len(), 2, "{}", app.status);
    assert!(captions[0].starts_with("β HOMO ("), "{captions:?}");
    assert!(captions[1].starts_with("α HOMO ("), "{captions:?}");
    assert_eq!(panel_orbitals(&app.tab.doc), [(2, false), (3, false)]);
}

#[test]
fn a_figure_placed_from_the_inspector_leads_back_to_its_result_tab() {
    let mut app = tab();
    computed(&mut app);
    app.xtb.dock.inspector = true;
    app.xtb_reveal_results_dock();
    assert!(app.xtb_view_visible(View::Orbitals));
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    assert_eq!(app.inspector_tab, crate::app::InspectorTab::Properties);
    assert!(app.xtb_back_to_results().is_some());
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        super::super::palette::Action::BackToResults,
    )));
    assert_eq!(app.inspector_tab, crate::app::InspectorTab::Predict);
    assert!(app.xtb_view_visible(View::Orbitals));
    // Another selection leaves the way back behind.
    app.set_selection(vec![]);
    assert!(app.xtb_back_to_results().is_none());
}

/// Drag frame times of a placed canonical HOMO and a placed localized orbital,
/// each with its mesh built. Run in release with `--ignored --nocapture`.
#[tokio::test]
#[ignore = "Placed orbital drag timing on a headless renderer"]
async fn manual_placed_ibo_drag() {
    for localized in [false, true] {
        let mut app = tab();
        computed(&mut app);
        let key = key(&app);
        if localized {
            let basis = worker_orbitals().basis.unwrap();
            let ibos = super::localized::water_for_test(basis);
            act(&mut app, Action::Localizing(key.clone(), ibos));
            act(&mut app, Action::Localized(true));
            act(&mut app, Action::ChooseIbo(0));
        }
        act(&mut app, Action::Place);
        let doc = app.tab.doc.clone();
        let model = &doc.models[0];
        let figure = model.surface.as_ref().unwrap();
        assert_eq!(figure.orbital.localized, localized);
        let orbitals = worker_orbitals();
        let ibo = app.xtb_ibo_row(&key, 0);
        let (basis, row) = match &ibo {
            Some((basis, row)) if localized => (basis, row.as_slice()),
            _ => compute::row(&orbitals, figure.orbital.spin, 3).unwrap(),
        };
        let points: Vec<[f32; 3]> = model
            .points(&doc)
            .unwrap()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        let meshes = compute::meshes(basis, row, &points, figure.iso);
        act(
            &mut app,
            Action::Built(surface::draw::key(&doc, model).unwrap(), meshes),
        );
        assert!(has_surface(&app.tab.doc));
        let name = if localized {
            "placed_ibo"
        } else {
            "placed_homo"
        };
        crate::canvas::performance::time_model_drag(&app.tab.doc, name).await;
    }
}

/// Add's orbital figures are ready by the Orbitals tab's own tests: once the
/// HOMO and LUMO are placed, or the molecule changes, they cannot act.
#[test]
fn add_offers_orbital_figures_only_while_they_can_be_placed() {
    let mut app = tab();
    computed(&mut app);
    let offered = |app: &App, id: &str| {
        (app.xtb_calculated_figures().into_iter())
            .find(|(figure, ..)| *figure == id)
            .map(|(_, _, message)| message.is_some())
    };
    assert_eq!(offered(&app, "add-calc-frontier"), Some(true));
    assert_eq!(offered(&app, "add-calc-mo-diagram"), Some(true));
    act(&mut app, Action::PlaceFrontier);
    assert_eq!(offered(&app, "add-calc-frontier"), Some(false));

    let before = app.tab.doc.clone();
    let atom = app.tab.doc.atoms[0].id;
    app.tab.doc.atom_mut(atom).unwrap().charge += 1;
    app.changed(before);
    assert!(app.xtb_shown().unwrap().stale);
    assert_eq!(offered(&app, "add-calc-mo-diagram"), Some(false));
    assert_eq!(offered(&app, "add-calc-frontier"), Some(false));
}

#[test]
fn panel_labels_and_mo_diagram_rotation_toggle_with_undo() {
    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::PlaceFrontier);
    assert!(app.tab.doc.models[0].show_panel_labels);
    act(&mut app, Action::PanelLabels(0, false));
    assert!(!app.tab.doc.models[0].show_panel_labels);
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models[0].show_panel_labels);

    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app
        .tab
        .doc
        .graphics
        .iter()
        .find(|g| g.mo.is_some())
        .unwrap()
        .id;
    let turned = [0.70710677, 0.70710677, 0., 0.];
    let _ = app.update(Message::Canvas(crate::canvas::Edit::MoDiagramView(
        id,
        Some(turned),
    )));
    assert_eq!(
        app.tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == id)
            .and_then(|g| g.mo.as_deref())
            .and_then(|m| m.rotation),
        Some(turned)
    );
    let _ = app.update(Message::Canvas(crate::canvas::Edit::MoDiagramView(
        id, None,
    )));
    assert_eq!(
        app.tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == id)
            .and_then(|g| g.mo.as_deref())
            .and_then(|m| m.rotation),
        None
    );
    let _ = app.update(Message::Undo);
    assert_eq!(
        app.tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == id)
            .and_then(|g| g.mo.as_deref())
            .and_then(|m| m.rotation),
        Some(turned)
    );
}

#[tokio::test]
async fn orbital_phase_colors_follow_theme_and_support_per_orbital_overrides() {
    use crate::appearance::Mode;
    use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
    use reshiki::document::Point;
    use reshiki::models3d::surface::draw::resolved_figure_colors;
    use reshiki::palette::{Color as Paint, Hue, Palette, Row};

    let mut app = tab();
    answer(&mut app);
    act(&mut app, Action::Place);
    assert!(app.tab.doc.models[0].surface.is_some());
    assert!(has_surface(&app.tab.doc));

    // Switching the document color theme changes the orbital's resolved phase colors.
    let pub_colors = resolved_figure_colors(
        &app.tab.doc,
        app.tab.doc.models[0].surface.as_ref().unwrap().look,
        CanvasTheme::Light,
    );
    app.tab.doc.color_theme = ColorTheme::Vesta;
    let vesta_colors = resolved_figure_colors(
        &app.tab.doc,
        app.tab.doc.models[0].surface.as_ref().unwrap().look,
        CanvasTheme::Light,
    );
    assert_ne!(vesta_colors, pub_colors);
    assert_eq!(
        vesta_colors,
        ColorTheme::Vesta.orbital_phases(CanvasTheme::Light)
    );

    // Per-orbital override via Orbitals -> Appearance supports Undo/Redo and Reset.
    act(&mut app, Action::Appearance(true));
    act(&mut app, Action::EditPhase(Some(0)));
    let green = Paint::Palette(Hue::Green, Row::Strong);
    act(&mut app, Action::PhaseColor(0, green));
    let look = app.tab.doc.models[0].surface.as_ref().unwrap().look;
    assert_eq!(
        look.phase_colors,
        Some([green, Paint::Custom(vesta_colors[1])])
    );
    assert_eq!(
        resolved_figure_colors(&app.tab.doc, look, CanvasTheme::Light)[0],
        Palette::of(&app.tab.doc).rgb(green)
    );

    let _ = app.update(Message::Undo);
    assert_eq!(
        app.tab.doc.models[0]
            .surface
            .as_ref()
            .unwrap()
            .look
            .phase_colors,
        None
    );
    let _ = app.update(Message::Redo);
    assert!(
        app.tab.doc.models[0]
            .surface
            .as_ref()
            .unwrap()
            .look
            .phase_colors
            .is_some()
    );

    let evidence = std::env::var_os("RESHIKI_ORBITAL_PHASE_THEME_QA").map(std::path::PathBuf::from);
    if let Some(dir) = &evidence {
        std::fs::create_dir_all(dir).unwrap();
        let size = iced::Size::new(1280., 820.);
        let _ = app.update(Message::WindowSize(size));
        app.inspector_open = true;
        app.xtb.dock.inspector = true;
        app.tab.xtb.palette.collapsed = false;
        app.guides.rulers = false;
        app.tab.fit_to_view = false;
        app.tab.doc.models[0].display = reshiki::models3d::Display::ThreeD;
        app.appearance.mode = Mode::Dark;
        app.tab.doc.canvas_theme = CanvasTheme::Dark;
        let (lo, hi) =
            reshiki::models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
        app.tab.camera.center = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        app.tab.camera.zoom = 2.0;
        let viewport = iced::Size::new(app.canvas_column_width(), size.height - 120.);
        let _ = app.update(Message::Viewport(viewport));

        let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
        // 1. Orbitals Appearance in bottom dock with per-orbital phase color picker open (Green + / Cyan −).
        app.inspector_open = false;
        app.xtb.dock.inspector = false;
        app.tab.xtb.palette.collapsed = false;
        let viewport = iced::Size::new(app.canvas_column_width(), size.height - 340.);
        let _ = app.update(Message::Viewport(viewport));
        ui.capture(&app, Some(&dir.join("orbitals-custom-phase.png")));

        // 2. Reset to VESTA theme orbital phase colors (Yellow + / Cyan −).
        act(&mut app, Action::ResetPhaseColors);
        ui.capture(&app, Some(&dir.join("orbitals-vesta-theme.png")));

        // 3. Theme Editor showing Light and Dark orbital phase controls.
        let _ = app.update(Message::ThemeGenerator(
            crate::app::theme_generator::Action::Open,
        ));
        let _ = app.update(Message::ThemeGenerator(
            crate::app::theme_generator::Action::OrbitalPhase(
                CanvasTheme::Dark,
                0,
                "#F5D656".into(),
            ),
        ));
        let _ = app.update(Message::ThemeGenerator(
            crate::app::theme_generator::Action::OrbitalPhase(
                CanvasTheme::Dark,
                1,
                "#60C4E0".into(),
            ),
        ));
        ui.capture(&app, Some(&dir.join("theme-editor-orbital-phases.png")));
    } else {
        act(&mut app, Action::ResetPhaseColors);
    }

    assert_eq!(
        app.tab.doc.models[0]
            .surface
            .as_ref()
            .unwrap()
            .look
            .phase_colors,
        None
    );
}

#[test]
fn orbital_panel_labels_stay_readable_in_dark_mode_and_recolor() {
    use reshiki::canvas_theme::CanvasTheme;
    use reshiki::palette::{Color as Paint, Hue, Palette, Row};
    use reshiki::scene::{Primitive, primitives, svg};

    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::PlaceFrontier);
    app.tab.doc.canvas_theme = CanvasTheme::Dark;

    let caption_screen_colors = |doc: &reshiki::document::Document| -> Vec<[u8; 3]> {
        primitives(doc)
            .into_iter()
            .filter_map(|p| match p {
                Primitive::Text { text, color, .. } if text.ends_with("eV)") => {
                    Some(doc.canvas_theme.color(color))
                }
                _ => None,
            })
            .collect()
    };

    // Default Ink on Dark canvas renders light ([231; 3]) — never double-flipped to dark [24; 3].
    let dark_defaults = caption_screen_colors(&app.tab.doc);
    assert_eq!(dark_defaults, vec![[231, 231, 231], [231, 231, 231]]);
    let dark_svg = svg(&app.tab.doc);
    assert!(dark_svg.contains("rgb(231,231,231)"), "{dark_svg}");

    // Default Ink on Light canvas stays dark charcoal ([24; 3]).
    app.tab.doc.canvas_theme = CanvasTheme::Light;
    assert_eq!(
        caption_screen_colors(&app.tab.doc),
        vec![[24, 24, 24], [24, 24, 24]]
    );
    app.tab.doc.canvas_theme = CanvasTheme::Dark;

    // Properties / Orbitals panel label color picker updates with Undo/Redo and persists in JSON.
    let blue = Paint::Palette(Hue::Blue, Row::Strong);
    act(&mut app, Action::PanelLabelColor(0, blue));
    assert_eq!(app.tab.doc.models[0].panel_label_color, blue);
    let expected_blue = Palette::of(&app.tab.doc).rgb(blue);
    assert_eq!(
        caption_screen_colors(&app.tab.doc),
        vec![expected_blue, expected_blue]
    );
    let reopened =
        reshiki::document::Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.models[0].panel_label_color, blue);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models[0].panel_label_color, Paint::Ink);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.models[0].panel_label_color, blue);

    // Selecting the 3D model and picking a custom color in the Style toolbar recolors
    // the orbital panel captions without mutating hidden 2D atom/bond colors in ThreeD mode.
    app.tab.doc.models[0].display = reshiki::models3d::Display::ThreeD;
    let ids = app.tab.doc.models[0].linked_ids(&app.tab.doc);
    app.set_selection(ids);
    assert_eq!(app.current_selection_color(), Some(blue));
    let gold = Paint::Custom([255, 220, 60]);
    app.apply_selection_color(gold);
    assert_eq!(app.tab.doc.models[0].panel_label_color, gold);
    assert_eq!(app.current_selection_color(), Some(gold));
    assert_eq!(caption_screen_colors(&app.tab.doc), vec![[255, 220, 60]; 2]);
    assert!(
        app.tab.doc.bonds.iter().all(|b| b.color == Paint::Ink),
        "recoloring a 3D model's orbital labels should not paint hidden 2D bonds"
    );

    // Selecting the 3D model view in Both mode recolors only panel_label_color, leaving 2D alone.
    app.tab.doc.models[0].display = reshiki::models3d::Display::Both;
    let first_atom = app.tab.doc.models[0].linked_ids(&app.tab.doc)[0];
    assert!(app.select_model_view(first_atom));
    assert_eq!(app.current_selection_color(), Some(gold));
    let coral = Paint::Custom([240, 120, 100]);
    app.apply_selection_color(coral);
    assert_eq!(app.tab.doc.models[0].panel_label_color, coral);
    assert!(
        app.tab.doc.bonds.iter().all(|b| b.color == Paint::Ink),
        "recoloring a selected 3D model view should leave 2D bonds unchanged"
    );

    // Selecting only a 2D atom in Both mode must neither report nor recolor the 3D panel captions.
    app.set_selection(vec![first_atom]);
    assert_eq!(app.selected_model_view(), None);
    assert_ne!(app.current_selection_color(), Some(coral));
    let violet = Paint::Custom([160, 80, 220]);
    app.apply_selection_color(violet);
    assert_eq!(
        app.tab.doc.models[0].panel_label_color, coral,
        "recoloring a 2D atom in Both mode must not change separate 3D panel captions"
    );
}

#[test]
fn mo_diagram_label_color_customizes_independently_and_undoes() {
    use crate::app::typography::ColorScope;
    use reshiki::canvas_theme::CanvasTheme;
    use reshiki::palette::{Color as Paint, Hue, Palette, Row};
    use reshiki::scene::{Primitive, primitives};

    let mut app = tab();
    computed(&mut app);
    app.tab.doc.canvas_theme = CanvasTheme::Dark;
    act(
        &mut app,
        Action::PlaceDiagram {
            for_selection: false,
        },
    );
    let id = app
        .tab
        .doc
        .graphics
        .iter()
        .find(|g| g.mo.is_some())
        .unwrap()
        .id;
    app.set_selection(vec![id]);

    let diagram_text_colors = |doc: &reshiki::document::Document| -> Vec<[u8; 3]> {
        fn collect(prims: &[Primitive], theme: CanvasTheme, out: &mut Vec<[u8; 3]>) {
            for p in prims {
                match p {
                    Primitive::Text { color, .. } => out.push(theme.color(*color)),
                    Primitive::MoLevel { primitives, .. } => collect(primitives, theme, out),
                    Primitive::Opacity { primitive, .. } => {
                        collect(std::slice::from_ref(primitive.as_ref()), theme, out)
                    }
                    Primitive::Rotated { primitives, .. } => collect(primitives, theme, out),
                    _ => {}
                }
            }
        }
        // Render only the MO diagram graphic (excluding the water molecule's atom labels).
        let mut only_diagram = doc.clone();
        only_diagram.atoms.clear();
        only_diagram.bonds.clear();
        only_diagram.models.clear();
        only_diagram.graphics.retain(|g| g.id == id);
        let mut out = vec![];
        collect(
            &primitives(&only_diagram),
            only_diagram.canvas_theme,
            &mut out,
        );
        out
    };

    // Default MO diagram labels render pure white on a Dark canvas.
    let initial = diagram_text_colors(&app.tab.doc);
    assert!(!initial.is_empty());
    assert!(initial.iter().all(|&rgb| rgb == [255, 255, 255]));

    // Properties Label color swatch edits only mo.label_color while keeping stroke Ink.
    let teal = Paint::Palette(Hue::Teal, Row::Strong);
    act(
        &mut app,
        Action::EditDiagram(id, DiagramEdit::LabelColor(teal)),
    );
    let graphic = app.tab.doc.graphics.iter().find(|g| g.id == id).unwrap();
    assert_eq!(graphic.style.stroke, Paint::Ink);
    assert_eq!(graphic.mo.as_deref().unwrap().label_color, Some(teal));
    let expected_teal = Palette::of(&app.tab.doc).rgb(teal);
    assert!(
        diagram_text_colors(&app.tab.doc)
            .iter()
            .all(|&rgb| rgb == expected_teal)
    );

    // Persists across save/reopen and supports Undo.
    let reopened =
        reshiki::document::Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(
        reopened
            .graphics
            .iter()
            .find(|g| g.id == id)
            .unwrap()
            .mo
            .as_deref()
            .unwrap()
            .label_color,
        Some(teal)
    );
    let _ = app.update(Message::Undo);
    assert_eq!(
        app.tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == id)
            .unwrap()
            .mo
            .as_deref()
            .unwrap()
            .label_color,
        None
    );

    // ColorScope::Text recolors only MO labels; ColorScope::All recolors stroke and clears override.
    let amber = Paint::Custom([255, 200, 70]);
    app.tab.color_scope = ColorScope::Text;
    app.apply_selection_color(amber);
    assert_eq!(app.current_selection_color(), Some(amber));
    let graphic = app.tab.doc.graphics.iter().find(|g| g.id == id).unwrap();
    assert_eq!(graphic.style.stroke, Paint::Ink);
    assert_eq!(graphic.mo.as_deref().unwrap().label_color, Some(amber));
    assert!(
        diagram_text_colors(&app.tab.doc)
            .iter()
            .all(|&rgb| rgb == [255, 200, 70])
    );

    let sky = Paint::Custom([110, 190, 255]);
    app.tab.color_scope = ColorScope::All;
    app.apply_selection_color(sky);
    let graphic = app.tab.doc.graphics.iter().find(|g| g.id == id).unwrap();
    assert_eq!(graphic.style.stroke, sky);
    assert_eq!(graphic.mo.as_deref().unwrap().label_color, None);
    assert_eq!(app.current_selection_color(), Some(sky));
}

#[tokio::test]
async fn orbital_panel_labels_render_visible_pixels_on_dark_canvas_and_custom_color() {
    use crate::appearance::Mode;
    use reshiki::{
        canvas_theme::CanvasTheme,
        document::Point,
        palette::{Color as Paint, Hue, Row},
        scene::{Primitive, bounds, primitives},
    };

    let mut app = tab();
    computed(&mut app);
    act(&mut app, Action::PlaceFrontier);
    let size = iced::Size::new(1280., 820.);
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.inspector_tab = crate::app::InspectorTab::Properties;
    app.xtb.dock.inspector = false;
    app.tab.xtb.palette.collapsed = true;
    app.guides.rulers = false;
    app.tab.fit_to_view = false;
    let ids = app.tab.doc.models[0].linked_ids(&app.tab.doc);
    app.set_selection(ids);
    app.tab.doc.models[0].display = reshiki::models3d::Display::ThreeD;
    let _ = app.update(Message::InspectorAction(
        crate::app::inspector::Action::ModelControls(true),
    ));
    app.appearance.mode = Mode::Dark;
    app.tab.doc.canvas_theme = CanvasTheme::Dark;

    let (model_lo, model_hi) =
        reshiki::models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    app.tab.camera.center = Point::new(
        (model_lo.x + model_hi.x) / 2.,
        (model_lo.y + model_hi.y) / 2.,
    );
    app.tab.camera.zoom = 2.0;
    let viewport = iced::Size::new(app.canvas_column_width(), size.height - 160.);
    let _ = app.update(Message::Viewport(viewport));

    let caption_boxes: Vec<(Point, Point)> = primitives(&app.tab.doc)
        .into_iter()
        .filter(|p| matches!(p, Primitive::Text { text, .. } if text.ends_with("eV)")))
        .map(|p| bounds(std::slice::from_ref(&p)))
        .collect();
    assert_eq!(caption_boxes.len(), 2);

    let evidence = std::env::var_os("RESHIKI_MO_LABEL_DARK_MODE_QA").map(std::path::PathBuf::from);
    if let Some(dir) = &evidence {
        std::fs::create_dir_all(dir).unwrap();
    }

    let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
    let canvas_rect = ui.canvas_bounds(&app);
    assert!(
        canvas_rect.width > 400. && canvas_rect.height > 400.,
        "unexpected drawing canvas rect: {canvas_rect:?}"
    );
    let _ = app.update(Message::Viewport(canvas_rect.size()));
    let screen_caption_boxes: Vec<(u32, u32, u32, u32)> = caption_boxes
        .iter()
        .map(|&(lo, hi)| {
            let s_lo = app.tab.camera.screen(lo, canvas_rect)
                + iced::Vector::new(canvas_rect.x, canvas_rect.y);
            let s_hi = app.tab.camera.screen(hi, canvas_rect)
                + iced::Vector::new(canvas_rect.x, canvas_rect.y);
            let min_x = s_lo.x.min(s_hi.x).floor() - 4.;
            let max_x = s_lo.x.max(s_hi.x).ceil() + 4.;
            let min_y = s_lo.y.min(s_hi.y).floor() - 4.;
            let max_y = s_lo.y.max(s_hi.y).ceil() + 4.;
            let x0 = min_x.clamp(canvas_rect.x, canvas_rect.x + canvas_rect.width) as u32;
            let x1 = max_x.clamp(canvas_rect.x, canvas_rect.x + canvas_rect.width) as u32;
            let y0 = min_y.clamp(canvas_rect.y, canvas_rect.y + canvas_rect.height) as u32;
            let y1 = max_y.clamp(canvas_rect.y, canvas_rect.y + canvas_rect.height) as u32;
            assert!(
                x1 > x0 && y1 > y0,
                "projected caption box must lie inside canvas {canvas_rect:?}, got ({x0}..{x1}, {y0}..{y1})"
            );
            (x0, y0, x1.min(size.width as u32), y1.min(size.height as u32))
        })
        .collect();

    let capture_dark = ui.capture_rgba(
        &app,
        evidence
            .as_ref()
            .map(|dir| dir.join("dark-default.png"))
            .as_deref(),
    );
    let image = image::RgbaImage::from_raw(size.width as u32, size.height as u32, capture_dark)
        .expect("screenshot");
    let pixels_in_box = |img: &image::RgbaImage,
                         (x0, y0, x1, y1): (u32, u32, u32, u32),
                         pred: fn([u8; 4]) -> bool|
     -> usize {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| pred(img.get_pixel(x, y).0))
            .count()
    };
    let is_light_gray = |[r, g, b, _]: [u8; 4]| {
        r > 180 && g > 180 && b > 180 && r.abs_diff(g) < 20 && g.abs_diff(b) < 20
    };
    let is_gold = |[r, g, b, _]: [u8; 4]| r > 200 && g > 160 && b < 110;
    let dark_white_counts: Vec<usize> = screen_caption_boxes
        .iter()
        .enumerate()
        .map(|(index, &rect)| {
            let dark_white_ink = pixels_in_box(&image, rect, is_light_gray);
            assert!(
                dark_white_ink >= 20,
                "Dark mode orbital panel caption #{index} at {rect:?} must render bright light-gray pixels, found {dark_white_ink}"
            );
            assert_eq!(
                pixels_in_box(&image, rect, is_gold),
                0,
                "Default dark mode caption #{index} should not contain gold pixels"
            );
            dark_white_ink
        })
        .collect();

    // Recolor captions to warm gold and verify warm yellow pixels render inside each caption box
    // and replace the bright light-gray caption ink (isolating caption glyphs from any selection frame).
    let gold = Paint::Custom([255, 210, 60]);
    act(&mut app, Action::PanelLabelColor(0, gold));
    let capture_gold = ui.capture_rgba(
        &app,
        evidence
            .as_ref()
            .map(|dir| dir.join("dark-custom-color.png"))
            .as_deref(),
    );
    let gold_img = image::RgbaImage::from_raw(size.width as u32, size.height as u32, capture_gold)
        .expect("screenshot");
    for (index, (&rect, &before_white)) in screen_caption_boxes
        .iter()
        .zip(&dark_white_counts)
        .enumerate()
    {
        let gold_pixels = pixels_in_box(&gold_img, rect, is_gold);
        assert!(
            gold_pixels >= 20,
            "Custom gold MO panel caption #{index} at {rect:?} must render visible gold pixels on Dark canvas, found {gold_pixels}"
        );
        let after_white = pixels_in_box(&gold_img, rect, is_light_gray);
        assert!(
            before_white >= after_white + 20,
            "Recoloring caption #{index} at {rect:?} to gold should reduce light-gray caption ink by at least 20 pixels (before={before_white}, after={after_white})"
        );
    }

    // Also capture Light mode and an MO diagram with custom label color when evidence is requested.
    if let Some(dir) = &evidence {
        act(&mut app, Action::PanelLabelColor(0, Paint::Ink));
        app.appearance.mode = Mode::Light;
        app.tab.doc.canvas_theme = CanvasTheme::Light;
        ui.capture(&app, Some(&dir.join("light-default.png")));

        app.appearance.mode = Mode::Dark;
        app.tab.doc.canvas_theme = CanvasTheme::Dark;
        act(
            &mut app,
            Action::PlaceDiagram {
                for_selection: false,
            },
        );
        let id = app
            .tab
            .doc
            .graphics
            .iter()
            .find(|g| g.mo.is_some())
            .unwrap()
            .id;
        act(
            &mut app,
            Action::EditDiagram(
                id,
                DiagramEdit::LabelColor(Paint::Palette(Hue::Teal, Row::Strong)),
            ),
        );
        let (d_lo, d_hi) = reshiki::scene::selection_bounds(&app.tab.doc, &[id]).unwrap();
        app.tab.camera.center = Point::new((d_lo.x + d_hi.x) / 2., (d_lo.y + d_hi.y) / 2.);
        app.tab.camera.zoom = 1.0;
        ui.capture(&app, Some(&dir.join("dark-mo-diagram-custom-label.png")));
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop-lite"))]
#[tokio::test]
async fn desktop_lite_partial_orbitals_preview_saved_rows_and_explain_missing_levels() {
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::widget::{Id, Operation};

    let ui_texts = |ui: &mut Ui, app: &App| {
        struct Texts(Vec<String>);
        impl Operation for Texts {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn text(&mut self, _: Option<&Id>, _: iced::Rectangle, text: &str) {
                self.0.push(text.into());
            }
        }
        let mut texts = Texts(Vec::new());
        ui.operate(app, &mut texts);
        texts.0
    };
    let enabled = |ui: &mut Ui, app: &App, id: &str| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .enabled
    };

    let size = iced::Size::new(1280., 820.);
    let mut app = tab_with_orbitals(worker_rows(&[3, 4]));
    let _ = app.update(Message::WindowSize(size));
    app.xtb.dock.inspector = true;
    app.xtb_reveal_results_dock();
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;

    // 1. Saved HOMO (3) previews with a mesh, Pin to model enabled, and no missing-level note.
    let doc = app.display_document().clone();
    let model = &doc.models[0];
    let figure = model.surface.as_ref().expect("previewed HOMO");
    assert_eq!(figure.orbital.index, 3);
    let (basis, row) = stored_row(&app.tab.doc.science.results[0], figure.orbital.spin, 3).unwrap();
    let meshes = compute::meshes(basis, row, &model.frame_positions(), figure.iso);
    act(
        &mut app,
        Action::Built(surface::draw::key(&doc, model).unwrap(), meshes),
    );
    assert!(has_surface(app.display_document()));

    ui.activate(&mut app, "xtb-orbital-appearance");
    assert!(
        !ui_texts(&mut ui, &app)
            .iter()
            .any(|t| t.contains("is not saved in this file"))
    );
    assert!(enabled(&mut ui, &app, "xtb-orbital-place"));

    // 2. Absent HOMO−1 (2) shows the notice above Pin to model without disabling the tab.
    let before = app.tab.doc.clone();
    let frames = app.tab.history.frames();
    ui.activate(&mut app, "xtb-orbital-0-2");
    assert_eq!(app.xtb_orbital_target().unwrap().problem, None);
    let texts = ui_texts(&mut ui, &app);
    let notice = texts
        .iter()
        .position(|t| t.starts_with("HOMO\u{2212}1 is not saved"))
        .unwrap_or_else(|| panic!("expected missing-level notice, got: {texts:?}"));
    let pin = texts
        .iter()
        .position(|t| t == "Pin to model")
        .expect("Pin to model label");
    assert!(notice < pin, "notice should appear before Pin to model");
    assert!(!enabled(&mut ui, &app, "xtb-orbital-place"));
    assert!(enabled(&mut ui, &app, "xtb-orbital-0-4"));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.frames(), frames);

    // 3. Saved LUMO (4) clears the notice and restores normal controls.
    ui.activate(&mut app, "xtb-orbital-0-4");
    assert_eq!(
        app.display_document().models[0]
            .surface
            .as_ref()
            .expect("previewed LUMO")
            .orbital
            .index,
        4
    );
    assert!(
        !ui_texts(&mut ui, &app)
            .iter()
            .any(|t| t.contains("is not saved in this file"))
    );
    assert!(enabled(&mut ui, &app, "xtb-orbital-place"));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.frames(), frames);
}
