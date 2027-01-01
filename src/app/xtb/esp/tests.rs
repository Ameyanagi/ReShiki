use super::*;
use crate::app::drawing_polish_qa::Ui;
use crate::app::xtb::{View, orbitals::tests as orbitals, palette};
use crate::app::{atom_text, cube};
use iced::advanced::{renderer::Headless, widget::operation};
use iced::{Rectangle, Size};
use iced_runtime::{Action as RuntimeAction, task::into_stream};
use reshiki::models3d::surface::volume::{EspUnits, esp_labels};
use reshiki::{
    document::{COMPUTED_ESP, Document, Point},
    models3d::{self, surface::volume::Kind},
};

fn summary() -> App {
    let mut app = orbitals::tab_with_orbitals(orbitals::worker_orbitals());
    let _ = app.update(Message::Xtb(super::super::Action::Palette(
        palette::Action::View(View::Summary),
    )));
    app
}

fn stage(app: &mut App) -> u64 {
    let shown = app.xtb_shown().unwrap();
    let task = app.xtb_esp_start(
        shown.stored.row,
        Arc::clone(&shown.stored.result),
        Arc::clone(shown.frame),
        None,
    );
    drop(task);
    app.tab.xtb.esp.as_ref().unwrap().serial
}

fn sample(app: &App) -> Volume {
    let shown = app.xtb_shown().unwrap();
    calculate(
        Path::new("unused"),
        &shown.stored.result,
        shown.frame,
        &Cancel::default(),
        &|_| {},
    )
    .unwrap()
    .0
}

fn completion(volume: Volume) -> Result<Output, String> {
    Ok(Output::Place(Box::new((volume, None))))
}

async fn finish_mesh(app: &mut App, task: Task<Message>) {
    // An identical surface may already be cached, with no build to await.
    if let Some(mut meshes) = into_stream(task) {
        while let Some(action) = meshes.next().await {
            if let RuntimeAction::Output(message @ Message::Cube(cube::Action::Built(..))) = action
            {
                drop(app.update(message));
                break;
            }
        }
    }
}

async fn place_with_mesh(app: &mut App) -> usize {
    let volume = sample(app);
    let serial = stage(app);
    let task = app.update(Action::Done(serial, completion(volume)).into());
    finish_mesh(app, task).await;
    app.xtb_esp_controls_index().expect("a placed ESP")
}

#[tokio::test]
async fn esp_surface_is_visible_above_the_summary_footer_in_both_docks() {
    let size = Size::new(1280., 820.);
    for inspector in [true, false] {
        let mut app = summary();
        let _ = app.update(Message::WindowSize(size));
        app.xtb.dock.inspector = inspector;
        app.xtb_reveal_results_dock();
        let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
        let snapshot = ui.semantics(&app);
        let node = |id| {
            snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("missing {id} with inspector={inspector}"))
        };
        let esp = node("xtb-esp-surface");
        assert!(esp.enabled);
        let visible = esp.visible_bounds.expect("ESP surface is visible");
        assert!(
            (visible.width - esp.bounds.width).abs() < 0.01
                && (visible.height - esp.bounds.height).abs() < 0.01,
            "ESP surface is clipped with inspector={inspector}"
        );
        assert!(
            esp.bounds.y + esp.bounds.height <= node("xtb-copy-methods").bounds.y,
            "ESP surface sits in the Summary footer with inspector={inspector}"
        );
    }
}

#[tokio::test]
async fn a_placed_esp_shows_its_controls_right_under_its_toggle_in_both_docks() {
    let size = Size::new(1280., 820.);
    for inspector in [true, false] {
        let mut app = summary();
        let _ = app.update(Message::WindowSize(size));
        app.xtb.dock.inspector = inspector;
        app.xtb_reveal_results_dock();
        place_with_mesh(&mut app).await;
        let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
        let snapshot = ui.semantics(&app);
        let node = |id: &str| {
            snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("missing {id} with inspector={inspector}"))
        };
        let esp = node("xtb-esp-surface");
        assert_eq!(esp.name, "Remove ESP surface");
        let footer = node("xtb-copy-methods").bounds.y;
        for control in [
            node("xtb-cube.panel.add"),
            node("xtb-cube.esp.range.auto"),
            node("xtb-cube.esp.range.fixed"),
            node("xtb-cube.esp.range.value"),
        ] {
            let bounds = control.bounds;
            assert!(
                bounds.y >= esp.bounds.y + esp.bounds.height
                    && bounds.y + bounds.height <= footer
                    && control
                        .visible_bounds
                        .is_some_and(|visible| (visible.width - bounds.width).abs() < 0.01
                            && (visible.height - bounds.height).abs() < 0.01),
                "{} at {:?} must fit below {:?} and above {footer} with inspector={inspector}",
                control.id,
                control.bounds,
                esp.bounds
            );
        }
        let disclosure = node("xtb-esp-controls").bounds;
        let _ = app.update(Message::Xtb(super::super::Action::Palette(
            palette::Action::EspControls(false),
        )));
        let folded = ui.semantics(&app);
        assert!(!folded.nodes.iter().any(|n| n.id.starts_with("xtb-cube.")));
        let toggle = folded
            .nodes
            .iter()
            .find(|n| n.id == "xtb-esp-controls")
            .unwrap();
        assert_eq!(toggle.bounds.position(), disclosure.position());
    }
}

#[tokio::test]
async fn gfn_ff_summary_disables_esp_with_a_hint() {
    let mut app = summary();
    let last = app.tab.doc.science.results.last_mut().unwrap();
    let result = Arc::make_mut(&mut last.result);
    let Settings::Xtb(settings) = &mut result.settings else {
        panic!("expected xTB settings");
    };
    settings.method = XtbMethod::GfnFf;
    result.orbitals = None;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = Size::new(350., 900.);
    let view = app.xtb_inspector_palette().unwrap();
    let mut ui = iced_runtime::UserInterface::build(view, size, Default::default(), &mut renderer);
    let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    let button = collect
        .snapshot()
        .nodes
        .iter()
        .find(|node| node.id == "xtb-esp-surface")
        .unwrap();
    assert!(!button.enabled);
    assert_eq!(button.value.as_deref(), Some(GFN_FF_HINT));
}

#[test]
fn completion_checks_the_serial_epoch_and_result() {
    let mut app = summary();
    let volume = sample(&app);
    let before = app.tab.doc.clone();
    let serial = stage(&mut app);
    let _ = app.update(Action::Done(serial + 1, completion(volume.clone())).into());
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.xtb.esp.is_some());

    let serial = stage(&mut app);
    app.tab.file_epoch += 1;
    let _ = app.update(Action::Done(serial, completion(volume.clone())).into());
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.xtb.esp.is_none());

    let serial = stage(&mut app);
    let shown = app.xtb_shown().unwrap();
    let index = shown.index;
    app.tab.doc.science.results[index].result = Arc::new((*shown.stored.result).clone());
    let _ = app.update(Action::Done(serial, completion(volume.clone())).into());
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.xtb.esp.is_none());

    let serial = stage(&mut app);
    let tab = app.tab.id;
    let cancel = app.tab.xtb.esp.as_ref().unwrap().cancel.clone();
    app.add_tab();
    assert!(cancel.is_cancelled());
    let _ = app.update(Message::Tab(
        tab,
        Box::new(Action::Done(serial, completion(volume)).into()),
    ));
    app.select_tab(0);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn selection_can_change_until_the_jobs_geometry_is_edited() {
    let mut app = summary();
    let other = app.tab.doc.add_atom("C", Point::new(150., 0.));
    let serial = stage(&mut app);
    let cancel = app.tab.xtb.esp.as_ref().unwrap().cancel.clone();
    app.set_selection(vec![other]);
    assert!(app.xtb_shown().is_none());
    drop(app.xtb_esp_sync());
    assert_eq!(app.tab.xtb.esp.as_ref().unwrap().serial, serial);
    assert!(!cancel.is_cancelled());

    let model = &mut app.tab.doc.models[0];
    let mut positions: Vec<_> = model
        .frame_positions()
        .iter()
        .map(|p| p.map(f64::from))
        .collect();
    positions[0][0] += 0.1;
    assert!(model.set_frame_positions(&positions));
    drop(app.xtb_esp_sync());
    assert!(app.tab.xtb.esp.is_none());
    assert!(cancel.is_cancelled());
    assert_eq!(app.status, "ESP calculation canceled");
}

#[test]
fn completion_during_an_open_edit_is_dropped() {
    let mut app = summary();
    let volume = sample(&app);
    let serial = stage(&mut app);
    let atom = app.tab.selected[0];
    let _ = app.update(Message::AtomText(atom_text::Action::Begin(Some(atom))));
    assert!(!app.xtb_drawing_idle());
    assert!(app.tab.xtb.esp.is_some());

    let before = app.tab.doc.clone();
    let _ = app.update(Action::Done(serial, completion(volume)).into());
    assert!(app.tab.xtb.esp.is_none());
    assert_eq!(app.tab.doc, before);
    assert_eq!(
        app.status,
        "Finish the current edit, then show the ESP surface."
    );
}

#[test]
fn an_imported_result_can_finish_while_the_reaction_view_is_open() {
    let mut app = summary();
    let result = Arc::make_mut(&mut app.tab.doc.science.results.last_mut().unwrap().result);
    result.settings = Settings::Imported { keywords: vec![] };
    result.provenance.source = reshiki::qcdata::Source::Imported {
        format: "log".into(),
        file_name: "water.log".into(),
        file_sha256: None,
        job: 0,
    };
    let volume = sample(&app);
    let serial = stage(&mut app);
    app.tab.xtb.palette.view = View::Reaction;
    assert!(app.xtb_shown().is_none());
    drop(app.xtb_esp_sync());
    let _ = app.update(Action::Done(serial, completion(volume)).into());
    assert_eq!(app.status, "Placed the ESP surface");
    assert!(app.tab.doc.models[0].volume.is_some());
}

#[test]
fn removing_orphaned_esp_from_model_controls_restores_the_imported_placement() {
    let mut app = summary();
    let computed = sample(&app);
    let mut imported = computed.clone();
    imported.computed = None;
    imported.fields.truncate(1);
    imported.placed = imported.placement(0);
    assert!(app.place_volume(0, imported.clone()));
    assert!(app.place_volume(0, computed));
    app.tab.doc.science.results.clear();
    assert!(app.xtb_shown().is_none());

    let _ = app.update(Message::Cube(cube::Action::Edit(
        0,
        cube::Edit::RemoveComputed,
    )));
    assert_eq!(app.tab.doc.models[0].volume.as_ref(), Some(&imported));
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Remove ESP surface");
    assert!(
        app.tab.doc.models[0]
            .volume
            .as_ref()
            .unwrap()
            .computed
            .is_some()
    );
}

#[tokio::test]
async fn the_summary_job_places_and_removes_a_serialized_surface_in_one_step_each() {
    let mut app = summary();
    let before = app.tab.doc.clone();
    let key = science::result_key(&app.xtb_shown().unwrap().stored.result);
    let frames = app.tab.history.frames();
    let work = app.update(Action::Toggle.into());
    assert!(app.tab.xtb.esp.is_some(), "{}", app.status);
    assert_eq!(app.tab.doc, before);
    let mut work = into_stream(work).unwrap();
    let mut progress = Vec::new();
    while let Some(action) = work.next().await {
        let RuntimeAction::Output(message) = action else {
            continue;
        };
        let completion = if let Message::Tab(_, inner) = &message {
            match &**inner {
                Message::Xtb(super::super::Action::Esp(Action::Progress(_, stage))) => {
                    progress.push(*stage);
                    false
                }
                Message::Xtb(super::super::Action::Esp(Action::Done(..))) => true,
                _ => false,
            }
        } else {
            false
        };
        let next = app.update(message);
        if completion {
            finish_mesh(&mut app, next).await;
        }
    }
    assert!(progress.contains(&Progress::Density));
    assert!(progress.contains(&Progress::Potential(100)));
    assert!(app.tab.xtb.esp.is_none());
    assert!(!app.error, "{}", app.status);
    assert_eq!(
        app.status,
        "Placed the ESP surface · qualitative (minimal basis)"
    );
    assert_eq!(app.tab.history.frames(), frames + 1);
    assert_eq!(app.tab.doc.version, COMPUTED_ESP);

    let defaults = reshiki_io::esp_scene::Options::default();
    let model = &app.tab.doc.models[0];
    let volume = model.volume.as_ref().unwrap();
    let computed = volume.computed.as_ref().unwrap();
    assert_eq!(computed.result, key);
    assert_eq!(computed.iso, ISO);
    assert_eq!(volume.fields[computed.density].data().kind, Kind::Density);
    assert_eq!(
        volume.fields[computed.potential].data().kind,
        Kind::Potential
    );
    let placed = volume.placed.unwrap();
    assert_eq!(placed.iso, defaults.iso);
    let esp = placed.esp.unwrap();
    assert_eq!(esp.field, computed.potential);
    assert_eq!(esp.limit, Some(defaults.range_eh_per_e));
    assert_eq!(app.xtb_esp_placed(&app.xtb_shown().unwrap()), Some(0));
    assert_eq!(volume.iso_floor(computed.density), Some(ISO / 2.));
    assert_eq!(
        models3d::required_version(&app.tab.doc.models),
        Some(COMPUTED_ESP)
    );

    let bytes = app.tab.doc.file_json().unwrap();
    let reopened = Document::from_native_file(&bytes).unwrap();
    let mut old = reopened.clone();
    old.version = COMPUTED_ESP - 1;
    assert!(
        models3d::validate(&old)
            .unwrap_err()
            .contains("Computed ESP surfaces")
    );
    let mut invalid = reopened.models[0].volume.clone().unwrap();
    invalid.computed.as_mut().unwrap().potential = 2;
    assert!(invalid.validate().is_err());
    let mut invalid = reopened.models[0].volume.clone().unwrap();
    invalid.placed.as_mut().unwrap().esp.as_mut().unwrap().field = 0;
    assert!(invalid.validate().is_err());
    let mut invalid = reopened.models[0].volume.clone().unwrap();
    invalid.computed = None;
    assert!(invalid.validate().is_err());
    let svg = reshiki::scene::svg(&reopened);
    assert!(svg.contains("kcal/mol"));
    assert!(svg.contains("−31.4") && svg.contains("+31.4"));

    let _ = app.update(Message::Cube(cube::Action::Edit(
        0,
        cube::Edit::Iso(ISO / 4.),
    )));
    let volume = app.tab.doc.models[0].volume.clone().unwrap();
    assert_eq!(volume.placed.unwrap().iso, ISO / 2.);
    let frames = app.tab.history.frames();
    let _ = app.update(Action::Toggle.into());
    assert!(app.tab.doc.models[0].volume.is_none());
    assert_eq!(app.tab.history.frames(), frames + 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Remove ESP surface");
    assert_eq!(app.tab.doc.models[0].volume.as_ref(), Some(&volume));
    let _ = app.update(Message::Redo);
    assert!(app.tab.doc.models[0].volume.is_none());
}

fn saved_surface(app: &mut App) -> (Volume, Vec<u8>) {
    use reshiki::models3d::surface::{Fill, volume::Panel};
    let mut volume = sample(app);
    let recipe = volume.computed.as_mut().unwrap();
    recipe.step *= 1.25;
    let shown = app.xtb_shown().unwrap();
    let (fields, mut placed) = recipe
        .sample(
            shown.frame,
            shown.stored.result.orbitals.as_ref().unwrap(),
            Cancel::default().flag(),
            &|_| {},
        )
        .unwrap()
        .unwrap();
    volume.fields = fields.into();
    placed.iso *= 0.8;
    placed.look.fill = Fill::Shaded;
    placed.esp.as_mut().unwrap().limit = Some(0.04);
    volume.placed = Some(placed);
    volume.panels.push(Panel {
        placement: placed,
        snapshot: None,
    });
    assert!(app.place_volume(0, volume.clone()), "{}", app.status);
    (volume, app.tab.doc.file_json().unwrap())
}

fn open(app: &mut App, bytes: &[u8]) -> Task<Message> {
    let reopened = Document::from_native_file(bytes).unwrap();
    app.update(Message::FilePrepared(Some((
        "saved-esp.rsk".into(),
        Ok(crate::app::files::Prepared::Native(
            Box::new(reopened),
            None,
        )),
    ))))
}

async fn finish_rebuild(app: &mut App, task: Task<Message>) {
    let mut stream = into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let RuntimeAction::Output(message) = action {
            let done = matches!(&message, Message::Tab(_, message) if matches!(
                &**message, Message::Xtb(super::super::Action::Esp(Action::Done(..)))
            ));
            let next = app.update(message);
            if done {
                finish_mesh(app, next).await;
            }
        }
    }
}

#[tokio::test]
async fn reopens_the_surface_and_panel_pictures_before_rebuilding_the_same_fields() {
    let mut app = summary();
    let (original, bytes) = saved_surface(&mut app);
    let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(wire["models"][0]["volume"].get("fields").is_none());
    let mut with_fields = app.tab.doc.current();
    with_fields.models[0].volume.as_mut().unwrap().fields = original.fields.clone();
    let full_bytes = serde_json::to_vec_pretty(&with_fields).unwrap().len();
    assert!(
        bytes.len() * 4 < full_bytes * 3,
        "{} vs {full_bytes}",
        bytes.len()
    );

    let mut reopened = App::new().0;
    let task = open(&mut reopened, &bytes);
    let doc = &reopened.tab.doc;
    let volume = doc.models[0].volume.as_ref().unwrap();
    assert_eq!(volume.computed, original.computed);
    assert!(volume.fields.is_empty());
    assert!(volume.snapshot.is_some());
    assert!(volume.panels[0].snapshot.is_some());
    assert_eq!(volume.placed, original.placed);
    assert_eq!(volume.panels[0].placement, original.panels[0].placement);
    let orbitals = doc.science.results[0].result.orbitals.as_ref().unwrap();
    assert_eq!(orbitals.alpha.rows, [0, 1, 2, 3]);
    assert!(has_complete_rows(orbitals));
    let pictures = reshiki::scene::primitives(doc)
        .into_iter()
        .filter(
            |p| matches!(p, reshiki::scene::Primitive::Surface { groups } if !groups.is_empty()),
        )
        .count();
    assert_eq!(pictures, 2);
    let svg = reshiki::scene::svg(doc);
    assert!(svg.contains("kcal/mol") && svg.contains(">ESP</text>"));
    assert!(!reopened.dirty());
    let saved_before_rebuild = doc.current();
    let mut earlier = doc.clone();
    earlier.models[0].offset.x += 1.;
    assert!(reopened.tab.history.commit(earlier, &reopened.tab.doc));
    let history = reopened.tab.history.frames();
    let revision = reopened.tab.revision;
    finish_rebuild(&mut reopened, task).await;

    let rebuilt = reopened.tab.doc.models[0].volume.as_ref().unwrap();
    let key = reshiki::models3d::surface::draw::key(&reopened.tab.doc, &reopened.tab.doc.models[0])
        .unwrap();
    assert!(reshiki::models3d::surface::draw::registered(key).is_some());
    assert_eq!(rebuilt.fields, original.fields);
    assert_eq!(rebuilt.placed, original.placed);
    assert_eq!(rebuilt.panels[0].placement, original.panels[0].placement);
    assert_eq!(reopened.tab.history.frames(), history);
    assert_eq!(reopened.tab.revision, revision);
    assert!(!reopened.dirty());
    assert_eq!(
        reopened.tab.saved.models[0].volume.as_ref().unwrap().fields,
        original.fields
    );
    let earlier = reopened.tab.history.undo_frames().next().unwrap();
    assert_eq!(
        earlier.models[0].volume.as_ref().unwrap().fields,
        original.fields
    );
    assert_ne!(earlier.models[0].offset, reopened.tab.doc.models[0].offset);
    reopened
        .tab
        .mark_saved(Document::from_native_file(&bytes).unwrap());
    assert!(!reopened.dirty());
    let saved_after_rebuild = reopened.tab.doc.current();
    assert!(
        saved_after_rebuild.models == saved_before_rebuild.models
            && saved_after_rebuild.science == saved_before_rebuild.science,
        "the saved ESP or calculation changed after rebuilding"
    );
}

#[test]
fn mixed_volumes_keep_all_fields_and_placement_indices() {
    let mut app = summary();
    let computed = sample(&app);
    let mut mixed = Volume {
        fields: vec![computed.fields[0].clone()],
        computed: None,
        ..computed.clone()
    };
    mixed.placed = mixed.placement(0);
    mixed.attach(computed).unwrap();
    assert!(app.place_volume(0, mixed.clone()));

    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let volume = reopened.models[0].volume.as_ref().unwrap();
    assert_eq!(volume.fields, mixed.fields);
    assert_eq!(volume.computed, mixed.computed);
    assert_eq!(volume.placed, mixed.placed);
    assert!(
        reopened.science.results[0]
            .result
            .orbitals
            .as_ref()
            .unwrap()
            .alpha
            .rows
            .is_empty()
    );
}

#[cfg(feature = "xtb")]
#[tokio::test]
async fn placing_a_recomputed_esp_keeps_its_rows_through_save_and_rebuild() {
    let app = summary();
    let shown = app.xtb_shown().unwrap();
    let result = shown.stored.result.light(&[]);
    let rows = merge_rows(
        result.orbitals.as_ref().unwrap(),
        shown.stored.result.orbitals.clone().unwrap(),
    )
    .unwrap();
    let volume = sample(&app);
    place_save_and_rebuild(app, result, volume, rows).await;
}

#[cfg(feature = "xtb")]
#[tokio::test]
#[ignore = "Needs the desktop helper in RESHIKI_INCHI_HELPER"]
async fn real_xtb_esp_keeps_its_rows_through_save_and_rebuild() {
    let app = summary();
    let exe = std::env::var_os("RESHIKI_INCHI_HELPER").unwrap();
    let worker = Path::new(&exe);
    let frame = app.xtb_shown().unwrap().frame;
    let cancel = Cancel::default();
    let result = gfn2_levels(worker, frame, &cancel);
    let (volume, rows) = calculate(worker, &result, frame, &cancel, &|_| {}).unwrap();
    place_save_and_rebuild(app, result, volume, rows.unwrap()).await;
}

#[cfg(feature = "xtb")]
async fn place_save_and_rebuild(
    mut app: App,
    missing_rows: CalcResult,
    volume: Volume,
    rows: Orbitals,
) {
    let index = app.xtb_shown().unwrap().index;
    app.tab.doc.science.results[index].result = Arc::new(missing_rows);
    let before = app.tab.doc.clone();
    let serial = stage(&mut app);
    let steps = app.tab.history.frames();
    let original = volume.fields.clone();
    let outcome = Ok(Output::Place(Box::new((volume, Some(rows)))));
    drop(app.update(Action::Done(serial, outcome).into()));
    assert!(has_complete_rows(
        app.tab.doc.science.results[index]
            .result
            .orbitals
            .as_ref()
            .unwrap()
    ));
    assert_eq!(app.tab.history.frames(), steps + 1);
    let bytes = app.tab.doc.file_json().unwrap();
    drop(app.update(Message::Undo));
    assert_eq!(app.tab.doc, before);

    let mut reopened = App::new().0;
    let task = open(&mut reopened, &bytes);
    assert!(
        reopened.tab.doc.models[0]
            .volume
            .as_ref()
            .unwrap()
            .needs_esp_fields()
    );
    finish_rebuild(&mut reopened, task).await;
    assert_eq!(
        reopened.tab.doc.models[0].volume.as_ref().unwrap().fields,
        original
    );
}

#[tokio::test]
async fn clipboard_keeps_the_calculation_and_rebuilds_the_pasted_esp() {
    let mut source = summary();
    let (volume, _) = saved_surface(&mut source);
    let copied = source.native_copy_snapshot();
    // The copy transport filters calculation data again before serializing.
    let copied = Document {
        science: science::for_figures(&copied),
        ..copied
    }
    .current();
    assert!(copied.models[0].volume.as_ref().unwrap().needs_esp_fields());
    assert_eq!(copied.science.results.len(), 1);

    let mut destination = App::new().0;
    let atom = destination.tab.doc.add_atom("Ne", Point::default());
    let text = format!(
        "{}{}",
        reshiki::editing::CLIPBOARD_PREFIX,
        serde_json::to_string(&copied).unwrap()
    );
    let task = destination.update(Message::Pasted(Some(text)));
    assert!(!destination.error, "{}", destination.status);
    let model = &destination.tab.doc.models[0];
    assert!(!model.linked_atoms.contains(&atom));
    assert!(model.volume.as_ref().unwrap().needs_esp_fields());
    finish_rebuild(&mut destination, task).await;
    assert_eq!(
        destination.tab.doc.models[0]
            .volume
            .as_ref()
            .unwrap()
            .fields,
        volume.fields
    );
}

#[test]
fn saving_keeps_the_grids_if_the_result_cannot_rebuild_them() {
    let mut app = summary();
    let (original, _) = saved_surface(&mut app);
    let doc = app.tab.doc.clone();
    let mut missing = doc.clone();
    missing.science.results.clear();
    let mut light = doc.clone();
    let stored = &mut light.science.results[0].result;
    *stored = Arc::new(stored.light(&[]));
    let mut other_frame = doc;
    let geometry = &mut other_frame.models[0].volume.as_mut().unwrap().geometry;
    Arc::make_mut(geometry).positions_angstrom[0][0] += 0.00001;

    for unrebuildable in [missing, light, other_frame] {
        let bytes = unrebuildable.file_json().unwrap();
        let reopened = Document::from_native_file(&bytes).unwrap();
        let volume = reopened.models[0].volume.as_ref().unwrap();
        assert_eq!(volume.fields, original.fields);
        assert!(reopened.science.esp_result(volume).is_err());
    }
}

#[test]
fn missing_results_or_rows_keep_the_picture_and_explain_why_it_cannot_rebuild() {
    let mut app = summary();
    let (original, bytes) = saved_surface(&mut app);
    let saved = Document::from_native_file(&bytes).unwrap();
    for (results, expected) in [
        (
            false,
            "The ESP can't be rebuilt because its calculation is gone.",
        ),
        (
            true,
            "The ESP can't be rebuilt because occupied orbitals are missing.",
        ),
    ] {
        let mut doc = saved.clone();
        if results {
            let stored = &mut doc.science.results[0].result;
            *stored = Arc::new(stored.light(&[]));
        } else {
            doc.science.results.clear();
        }
        let mut reopened = App::new().0;
        drop(open(&mut reopened, &doc.file_json().unwrap()));
        let volume = reopened.tab.doc.models[0].volume.as_ref().unwrap();
        assert!(volume.snapshot.is_some());
        assert!(volume.fields.is_empty());
        assert!(reopened.tab.xtb.esp.is_none());
        assert_eq!(
            reopened.tab.doc.science.esp_result(volume).unwrap_err(),
            expected,
        );
        assert!(reopened.xtb_esp_rebuild_controls(0).is_some());
        let picture = reshiki::scene::svg(&reopened.tab.doc);
        assert!(picture.contains("kcal/mol"));

        // Only the first model has grids. Its range can change without
        // invalidating the saved inline and panel pictures on the second.
        let saved = reopened.tab.doc.models[0].clone();
        reopened.tab.doc.models.push(saved.clone());
        reopened.tab.doc.models[0].volume = Some(original.clone());
        reopened.set_selection(saved.linked_ids(&reopened.tab.doc));
        for limit in [Some(0.07), None] {
            drop(reopened.update(Message::Cube(cube::Action::Edit(
                0,
                cube::Edit::Scale(limit),
            ))));
            let doc = &reopened.tab.doc;
            assert_eq!(cube::computed_limit(doc), limit);
            assert_eq!(doc.models[1].volume, saved.volume);
        }
        reopened.tab.doc.models.remove(0);
        assert_eq!(reshiki::scene::svg(&reopened.tab.doc), picture);
    }
}

#[test]
fn canceled_and_stale_rebuilds_leave_the_picture_in_place() {
    let mut app = summary();
    let (original, bytes) = saved_surface(&mut app);
    let late = || Ok(Output::Rebuild(original.fields.clone().try_into().unwrap()));
    let mut reopened = App::new().0;
    drop(open(&mut reopened, &bytes));
    let active = reopened.tab.xtb.esp.as_ref().unwrap();
    let serial = active.serial;
    let cancel = active.cancel.clone();
    drop(reopened.update(Action::Cancel.into()));
    assert!(cancel.is_cancelled());
    drop(reopened.update(Action::Done(serial, late()).into()));
    assert!(reopened.tab.xtb.esp.is_none());
    let volume = reopened.tab.doc.models[0].volume.as_ref().unwrap();
    assert!(volume.needs_esp_fields());
    assert_eq!(
        reopened.esp_rebuild_note(0, volume),
        Some("ESP rebuild canceled.")
    );
    drop(reopened.update(Action::Rebuild(0).into()));
    let retry = reopened.tab.xtb.esp.as_ref().unwrap().serial;
    assert_ne!(retry, serial);
    drop(reopened.update(Action::Done(retry, Err("test rebuild failure".into())).into()));
    let volume = reopened.tab.doc.models[0].volume.as_ref().unwrap();
    assert!(
        reopened
            .esp_rebuild_note(0, volume)
            .unwrap()
            .contains("test rebuild failure")
    );
    drop(reopened.update(Action::Rebuild(0).into()));
    assert!(reopened.tab.xtb.esp.is_some());

    let mut reopened = App::new().0;
    drop(open(&mut reopened, &bytes));
    let active = reopened.tab.xtb.esp.as_ref().unwrap();
    let serial = active.serial;
    let cancel = active.cancel.clone();
    reopened.tab.doc.models[0]
        .volume
        .as_mut()
        .unwrap()
        .computed
        .as_mut()
        .unwrap()
        .step *= 1.25;
    drop(reopened.update(Action::Done(serial, late()).into()));
    assert!(cancel.is_cancelled());
    assert_ne!(reopened.tab.xtb.esp.as_ref().unwrap().serial, serial);
    assert!(
        reopened.tab.doc.models[0]
            .volume
            .as_ref()
            .unwrap()
            .needs_esp_fields()
    );
}

#[test]
fn legends_use_the_field_units_and_cancel_stops_a_job() {
    assert_eq!(
        esp_labels(0.049, EspUnits::KcalPerMol),
        ["−30.7", "0", "+30.7 kcal/mol"]
    );
    assert_eq!(
        esp_labels(
            reshiki_io::esp_scene::Options::default().range_eh_per_e,
            EspUnits::KcalPerMol,
        ),
        ["−31.4", "0", "+31.4 kcal/mol"]
    );
    assert_eq!(
        esp_labels(0.049, EspUnits::Atomic),
        ["−0.049", "0", "+0.049 a.u."]
    );

    let mut app = summary();
    stage(&mut app);
    let cancel = app.tab.xtb.esp.as_ref().unwrap().cancel.clone();
    let _ = app.update(Action::Cancel.into());
    assert!(cancel.is_cancelled());
    let shown = app.xtb_shown().unwrap();
    let error = calculate(
        Path::new("unused"),
        &shown.stored.result,
        shown.frame,
        &cancel,
        &|_| {
            panic!("a canceled job made progress");
        },
    )
    .unwrap_err();
    assert_eq!(error, "ESP calculation canceled");
}

#[test]
fn cancellation_during_potential_sampling_stops_the_job() {
    let app = summary();
    let shown = app.xtb_shown().unwrap();
    let cancel = Cancel::default();
    let error = calculate(
        Path::new("unused"),
        &shown.stored.result,
        shown.frame,
        &cancel,
        &|progress| {
            if matches!(progress, Progress::Potential(1..=99)) {
                cancel.cancel();
            }
        },
    )
    .unwrap_err();
    assert!(cancel.is_cancelled());
    assert!(error.contains("ESP calculation canceled"), "{error}");
}

#[test]
fn an_unwinding_worker_reports_a_completion() {
    let (tx, mut rx) = mpsc::unbounded();
    let reply = Reply { serial: 42, tx };
    assert!(
        std::thread::spawn(move || {
            let _reply = reply;
            panic!("test worker panic");
        })
        .join()
        .is_err()
    );
    assert!(matches!(rx.try_recv(), Ok(Action::Done(42, Err(_)))));
}

#[cfg(feature = "xtb")]
fn gfn2_levels(worker: &Path, frame: &Frame, cancel: &Cancel) -> CalcResult {
    use reshiki_xtb_worker::{
        client::{Limits, Session},
        protocol::{Compute, Method, Open, OrbitalOutput, Units},
    };
    let limits = Limits::default();
    let (mut session, hello) = Session::start(worker, limits, cancel).unwrap();
    session
        .open(
            &Open {
                numbers: frame.numbers.clone(),
                positions: frame.positions_angstrom.clone(),
                units: Units::Angstrom,
                charge: 0,
                uhf: Some(0),
                method: Method::Gfn2,
                conventions: Default::default(),
                solvent: None,
                scf: Default::default(),
                gfnff: None,
                mlip: None,
                threads: 1,
                heap_bytes: limits.heap_bytes,
            },
            cancel,
        )
        .unwrap();
    let computed = session
        .compute(
            &Compute {
                orbitals: OrbitalOutput::Levels,
                ..Compute::default()
            },
            cancel,
        )
        .unwrap();
    session.close(cancel).unwrap();
    computed
        .to_calc_result(
            frame,
            reshiki::qcdata::Task::Energy,
            hello.engine.as_ref().unwrap(),
            None,
        )
        .unwrap()
}

#[cfg(feature = "xtb")]
#[test]
#[ignore = "Needs the desktop helper in RESHIKI_INCHI_HELPER and computes a full caffeine ESP"]
fn caffeine_from_real_xtb_levels() {
    let exe = std::env::var_os("RESHIKI_INCHI_HELPER").unwrap();
    let worker = Path::new(&exe);
    let xyz = include_str!("../../../../tests/fixtures/xtb/caffeine.xyz");
    let frame = Arc::new(reshiki::qc_input::parse_xyz(xyz).unwrap());
    let cancel = Cancel::default();
    let mut result = gfn2_levels(worker, &frame, &cancel);
    assert!(result.orbitals.as_ref().unwrap().alpha.rows.is_empty());
    let start = std::time::Instant::now();
    let (volume, orbitals) = calculate(worker, &result, &frame, &cancel, &|_| {}).unwrap();
    let orbitals = orbitals.unwrap();
    assert!(has_complete_rows(&orbitals));
    volume.validate().unwrap();
    let rows = occupied_rows(&orbitals).count();
    let aos: usize = orbitals
        .basis
        .as_ref()
        .unwrap()
        .shells
        .iter()
        .map(reshiki::qcdata::Shell::n_functions)
        .sum();
    result.orbitals = Some(orbitals);
    eprintln!(
        "{} atoms, density {:?}, ESP {:?}, {rows} rows × {aos} AOs, {} added result bytes, time {:.2?}",
        frame.numbers.len(),
        volume.fields[0].data().lattice.size,
        volume.fields[1].data().lattice.size,
        result.heavy_bytes(),
        start.elapsed()
    );
}

/// A first computed ESP starts on the headless Fixed scale (±0.05 E_h/e =
/// ±31.4 kcal/mol); Auto and Fixed edits apply to every computed ESP in one
/// Undo step, Undo and Redo keep each legend and the inspector in agreement,
/// and newly placed surfaces inherit the shared Auto or Fixed scale (or
/// restart at the headless default when none remain).
#[tokio::test]
async fn a_fixed_esp_scale_is_one_undoable_edit_over_every_computed_surface() {
    const KCAL: f32 = reshiki::qcdata::KCAL_PER_HARTREE as f32;
    let defaults = reshiki_io::esp_scene::Options::default();
    let default_limit = defaults.range_eh_per_e;
    let size = Size::new(1280., 820.);
    let edit = |app: &mut App, index, edit| {
        let _ = app.update(Message::Cube(cube::Action::Edit(index, edit)));
    };
    let mut app = summary();
    let _ = app.update(Message::WindowSize(size));
    app.xtb.dock.inspector = true;
    app.xtb_reveal_results_dock();
    let index = place_with_mesh(&mut app).await;
    // A second molecule's computed ESP on the same canvas.
    let other = app.tab.doc.models[index].clone();
    app.tab.doc.models.push(other);
    let surfaces = [index, app.tab.doc.models.len() - 1];
    let limits = |app: &App| {
        surfaces.map(|i| {
            let model = &app.tab.doc.models[i];
            let own = model
                .volume
                .as_ref()
                .unwrap()
                .placed
                .unwrap()
                .esp
                .unwrap()
                .limit;
            (own, models3d::surface::draw::esp_limit(&app.tab.doc, model))
        })
    };
    let initial = [(Some(default_limit), Some(default_limit)); 2];
    assert_eq!(limits(&app), initial);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let inspector = |ui: &mut Ui, app: &App| {
        let snapshot = ui.semantics(app);
        let node = |id: &str| snapshot.nodes.iter().find(|node| node.id == id).cloned();
        let fixed = node("xtb-cube.esp.range.fixed").unwrap().checked;
        (
            fixed,
            node("xtb-cube.esp.range.value").and_then(|node| node.value),
        )
    };
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("31.4".into())));

    // Switching to Auto edits every computed ESP in one Undo step.
    edit(&mut app, index, cube::Edit::Scale(None));
    let auto = limits(&app);
    assert!(
        auto.iter()
            .all(|(own, shown)| own.is_none() && shown.is_some())
    );
    assert_eq!(inspector(&mut ui, &app), (Some(false), None));

    let _ = app.update(Message::Undo);
    assert_eq!(limits(&app), initial);
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("31.4".into())));
    let _ = app.update(Message::Redo);
    assert_eq!(limits(&app), auto);
    assert_eq!(inspector(&mut ui, &app), (Some(false), None));

    // A newly computed surface joins the Auto scale the others share.
    let _ = app.update(Action::Toggle.into());
    assert!(app.tab.doc.models[index].volume.is_none());
    assert_eq!(place_with_mesh(&mut app).await, index);
    assert_eq!(limits(&app), auto);
    assert_eq!(inspector(&mut ui, &app), (Some(false), None));

    // Switching back to Fixed edits every computed ESP in one Undo step.
    edit(&mut app, index, cube::Edit::Scale(Some(50. / KCAL)));
    let fixed = [(Some(50. / KCAL), Some(50. / KCAL)); 2];
    assert_eq!(limits(&app), fixed);
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("50".into())));

    let _ = app.update(Message::Undo);
    assert_eq!(limits(&app), auto);
    assert_eq!(inspector(&mut ui, &app), (Some(false), None));
    let _ = app.update(Message::Redo);
    assert_eq!(limits(&app), fixed);
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("50".into())));

    // Typing applies to both as it goes, in one Undo step, and keeps its
    // text only while the document holds what it typed.
    for typed in ["3", "35."] {
        let _ = app.update(Message::Cube(cube::Action::RangeText(index, typed.into())));
    }
    assert_eq!(limits(&app), [(Some(35. / KCAL), Some(35. / KCAL)); 2]);
    assert_eq!(inspector(&mut ui, &app).1.as_deref(), Some("35."));
    let _ = app.update(Message::Undo);
    assert_eq!(limits(&app), fixed);
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("50".into())));

    // A newly computed surface joins the Fixed scale the others share.
    let _ = app.update(Action::Toggle.into());
    assert!(app.tab.doc.models[index].volume.is_none());
    assert_eq!(place_with_mesh(&mut app).await, index);
    assert_eq!(limits(&app), fixed);

    edit(&mut app, index, cube::Edit::Scale(None));
    assert_eq!(limits(&app), auto);
    assert_eq!(inspector(&mut ui, &app), (Some(false), None));

    // Fixed while Fixed keeps a typed range as it is: no edit, no Undo step.
    edit(&mut app, index, cube::Edit::Scale(Some(50. / KCAL)));
    let _ = app.update(Message::Cube(cube::Action::RangeText(index, "53.3".into())));
    let (typed, revision) = (limits(&app), app.tab.revision);
    ui.activate(&mut app, "xtb-cube.esp.range.fixed");
    assert_eq!((limits(&app), app.tab.revision), (typed, revision));

    // A placed ESP panel follows the shared scale, captioned for its colours.
    edit(&mut app, index, cube::Edit::Panel);
    edit(&mut app, index, cube::Edit::Scale(Some(25. / KCAL)));
    let model = &app.tab.doc.models[index];
    let panel = &model.volume.as_ref().unwrap().panels[0];
    assert_eq!(panel.placement.esp.unwrap().limit, Some(25. / KCAL));
    let captions: Vec<_> = models3d::panels(&app.tab.doc, model)
        .into_iter()
        .filter_map(|(_, caption)| match caption {
            reshiki::scene::Primitive::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(captions, ["ESP"]);

    // Unfinished range text stays with its own drawing's tab.
    let _ = app.update(Message::Cube(cube::Action::RangeText(index, "4x".into())));
    let doc = app.tab.doc.clone();
    app.add_tab();
    app.tab.doc = doc;
    assert!(app.tab.xtb.esp_range_draft.is_none());
    let first = app.tabs.background[0].id;
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(first)));
    let draft = app.tab.xtb.esp_range_draft.as_ref();
    assert_eq!(draft.map(|(text, _)| text.as_str()), Some("4x"));
    // Clicking already-selected Fixed preserves unfinished draft text.
    ui.activate(&mut app, "xtb-cube.esp.range.fixed");
    let draft = app.tab.xtb.esp_range_draft.as_ref();
    assert_eq!(draft.map(|(text, _)| text.as_str()), Some("4x"));
    // Even after removing inline ESP, a remaining placed panel still carries
    // the shared Fixed scale for computed_limit.
    app.tab.doc.models[index].volume.as_mut().unwrap().placed = None;
    assert_eq!(cube::computed_limit(&app.tab.doc), Some(25. / KCAL));

    // Once no redrawable computed ESP remains, a newly placed surface starts
    // on the headless default Fixed range and iso again.
    app.tab.doc.models.truncate(index + 1);
    app.xtb_esp_remove(index);
    assert!(app.tab.doc.models[index].volume.is_none());
    assert!(app.tab.xtb.esp_range_draft.is_none());
    assert_eq!(place_with_mesh(&mut app).await, index);
    edit(&mut app, index, cube::Edit::Hide);
    assert!(
        app.tab.doc.models[index]
            .volume
            .as_ref()
            .unwrap()
            .placed
            .is_none()
    );
    edit(&mut app, index, cube::Edit::Field(0));
    let placed = app.tab.doc.models[index]
        .volume
        .as_ref()
        .unwrap()
        .placed
        .unwrap();
    assert_eq!(placed.iso, defaults.iso);
    assert_eq!(placed.esp.unwrap().limit, Some(default_limit));
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("31.4".into())));

    // An unfinished entry for the same Fixed range must not shadow the next map.
    let _ = app.update(Message::Cube(cube::Action::RangeText(index, "4x".into())));
    assert!(app.tab.xtb.esp_range_draft.is_some());
    app.xtb_esp_remove(index);
    assert!(app.tab.xtb.esp_range_draft.is_none());
    assert_eq!(place_with_mesh(&mut app).await, index);
    assert_eq!(inspector(&mut ui, &app), (Some(true), Some("31.4".into())));
}

/// The inspector's Summary keeps its numbers in one right-aligned block and
/// its prose under a hairline, and opens Surfaces with the ESP controls only
/// below both, so the controls never split the table.
#[tokio::test]
async fn inspector_summary_opens_surfaces_below_its_whole_table() {
    use iced::advanced::widget::{Id, Operation};
    #[derive(Default)]
    struct Texts(Vec<(String, Rectangle)>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
            self.0.push((text.to_owned(), bounds));
        }
    }
    let size = Size::new(1280., 852.);
    let mut app = summary();
    let _ = app.update(Message::WindowSize(size));
    app.xtb.dock.inspector = true;
    app.xtb_reveal_results_dock();
    let volume = sample(&app);
    let serial = stage(&mut app);
    let _ = app.update(Action::Done(serial, completion(volume)).into());
    assert!(app.xtb_esp_controls_index().is_some(), "{}", app.status);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut ui =
        iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
    let mut texts = Texts::default();
    ui.operate(&renderer, &mut operation::black_box(&mut texts));
    let at = |label: &str| {
        texts
            .0
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label} in {:?}", texts.0))
            .1
    };
    let (energy, molecule, surfaces) = (at("Energy"), at("Molecule"), at("Surfaces"));
    assert!(energy.y < molecule.y && molecule.y < surfaces.y);
    // The numbers end on one edge, and the prose starts on another.
    let value = |label: Rectangle| {
        texts
            .0
            .iter()
            .filter(|(_, b)| (b.y - label.y).abs() < 0.5 && b.x > label.x + label.width)
            .map(|(_, b)| *b)
            .next()
            .unwrap()
    };
    let numbers: Vec<_> = ["Energy", "Gap"].map(|l| value(at(l))).into();
    assert!((numbers[0].x + numbers[0].width - numbers[1].x - numbers[1].width).abs() < 0.5);
    let snapshot = {
        let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        collect.snapshot().clone()
    };
    for control in snapshot
        .nodes
        .iter()
        .filter(|n| n.id.starts_with("xtb-cube."))
    {
        assert!(
            control.bounds.y > molecule.y,
            "{} under the table",
            control.id
        );
    }
}
