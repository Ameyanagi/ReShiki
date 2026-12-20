use super::*;
use crate::app::template_library::{Action, Filter};
use iced::advanced::widget::Tree;

#[tokio::test]
#[ignore = "Opt-in template editor and gallery renderer check"]
async fn template_library_controls_reach_the_saved_drawing() {
    use crate::app::{drawing_polish_qa::Ui, template_library::Batch};
    use reshiki::{template_library::Library, templates::Anchor};
    let folder = std::env::var_os("RESHIKI_UI_QA_DIR").map(std::path::PathBuf::from);
    for (width, height, mode) in [
        (1280, 820, crate::appearance::Mode::Light),
        (1024, 640, crate::appearance::Mode::Dark),
    ] {
        let mut ui = Ui::new(iced::Size::new(width as f32, height as f32), false).await;
        let (mut app, _) = App::new();
        app.appearance.mode = mode;
        app.tab.busy = false;
        let _ = app.update(Message::Inspector(InspectorTab::Templates));
        let capture = |ui: &mut Ui, app: &App, name: &str| {
            let path = folder
                .as_ref()
                .map(|p| p.join(format!("templates-{name}-{width}.webp")));
            ui.capture(app, path.as_deref());
        };
        capture(&mut ui, &app, "empty");
        let enabled = |ui: &mut Ui, app: &App, id: &str| {
            let snapshot = ui.semantics(app);
            let node = snapshot.nodes.iter().find(|n| n.id == id).expect(id);
            assert!(
                node.visible_bounds
                    .is_some_and(|b| b.width > 32. && b.height > 15.),
                "{id}"
            );
            node.enabled
        };
        assert!(!enabled(&mut ui, &app, "add-save-template"));
        assert!(enabled(&mut ui, &app, "add-import-library"));
        let doc = reshiki::document::Document::from_native_file(include_bytes!(
            "../../../website/public/examples/benzofuran.rsk"
        ))
        .unwrap();
        layout_snapshots::open(&mut app, doc.clone());
        let (lo, hi) = doc.bounds();
        app.tab.camera.center =
            reshiki::document::Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        app.tab.camera.zoom = 1.7;
        capture(&mut ui, &app, "browse");
        ui.activate(&mut app, "template-category-Aromatics");
        assert_eq!(app.templates.collection, "Aromatics");
        capture(&mut ui, &app, "aromatics");
        ui.activate(&mut app, "template-back");
        assert!(enabled(&mut ui, &app, "add-save-template"));
        ui.activate(&mut app, "add-save-template");
        assert!(!enabled(&mut ui, &app, "template-save"));
        let _ = app.update(Message::Templates(Action::Name("N".repeat(101))));
        assert!(!enabled(&mut ui, &app, "template-save"));
        let _ = app.update(Message::Templates(Action::Name("Benzofuran".into())));
        let _ = app.update(Message::Templates(Action::Category("C".repeat(65))));
        assert!(!enabled(&mut ui, &app, "template-save"));
        let _ = app.update(Message::Templates(Action::Category("Scaffolds".into())));
        assert!(enabled(&mut ui, &app, "template-save"));
        capture(&mut ui, &app, "new");
        ui.activate(&mut app, "template-save");
        assert_eq!(app.templates.library.templates.len(), 1);
        capture(&mut ui, &app, "saved");
        ui.activate(&mut app, "template-browse");
        let id = format!("template-tile-{}", app.templates.library.templates[0].id);
        assert!(enabled(&mut ui, &app, &id));
        capture(&mut ui, &app, "mine");
        ui.activate(&mut app, "template-filter-All");
        ui.activate(&mut app, "template-filter-Mine");
        assert!(enabled(&mut ui, &app, &id));
        let mut library = Library::default();
        library
            .add(
                "Benzene",
                "My templates",
                layout_snapshots::benzene(),
                Anchor::Auto,
            )
            .unwrap();
        library
            .add(
                "Esterification",
                "My templates",
                reshiki::document::Document::from_native_file(include_bytes!(
                    "../../../tests/fixtures/esterification-scheme.rsk"
                ))
                .unwrap(),
                Anchor::Auto,
            )
            .unwrap();
        let _ = app.update(Message::Templates(Action::Imported(Ok(Some(Box::new(
            Batch {
                library,
                drawings: 0..2,
                warnings: vec![],
            },
        ))))));
        let _ = app.update(Message::Templates(Action::Category("Lab examples".into())));
        capture(&mut ui, &app, "import");
        assert_eq!(app.templates.library.templates.len(), 1);
        assert!(enabled(&mut ui, &app, "template-save"));
        ui.activate(&mut app, "template-save");
        assert_eq!(app.templates.library.templates.len(), 3);
        assert!(enabled(&mut ui, &app, &id));
        capture(&mut ui, &app, "added");
        ui.activate(&mut app, &id);
        assert!(app.templates.active);
        assert_eq!(app.tab.doc, doc);
        assert!(!app.tab.history.can_undo());
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check of template search order"]
async fn template_gallery_keeps_exact_matches_ahead_of_partial_matches() {
    use crate::app::drawing_polish_qa::Ui;
    use reshiki::templates::{Anchor, LIBRARY};
    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::Inspector(InspectorTab::Templates));
    app.templates
        .library
        .add(
            "Benzene derivative",
            "My templates",
            layout_snapshots::benzene(),
            Anchor::Auto,
        )
        .unwrap();
    let exact = LIBRARY.iter().find(|t| t.name == "Benzene").unwrap();
    let saved = &app.templates.library.templates[0];
    app.templates.library.favorites = vec![exact.id.clone(), saved.id.clone()];
    let tile = format!("template-tile-{}", exact.id);
    let row = format!("template-tile-{}", saved.id);
    app.templates.query = "benzene".into();
    for filter in [Filter::All, Filter::Favorites] {
        app.templates.filter = filter;
        if let Some(folder) = std::env::var_os("RESHIKI_UI_QA_DIR") {
            let path =
                std::path::PathBuf::from(folder).join(format!("templates-search-{filter:?}.webp"));
            ui.capture(&app, Some(&path));
        }
        let snapshot = ui.semantics(&app);
        let y = |id: &str| {
            snapshot
                .nodes
                .iter()
                .find(|n| n.id == id)
                .expect(id)
                .bounds
                .y
        };
        assert!(y(&tile) < y(&row), "{filter:?} should put Benzene first");
    }
}

#[test]
fn template_navigation_keeps_browse_rows_in_place_after_returning_to_categories() {
    let (mut app, _) = App::new();
    let rows = |app: &App| {
        let controls: Element<'_, Message> =
            app.template_browse_controls(iced::widget::column![]).into();
        Tree::new(controls.as_widget())
            .children
            .iter()
            .map(|row| (row.tag, row.children.len()))
            .collect::<Vec<_>>()
    };
    let initial = rows(&app);
    assert_eq!(initial.len(), 2);
    assert_eq!(initial[1].1, 3, "Actions, empty drawing hint and filters");
    assert!(!app.templates.can_forward());

    let _ = app.update(Message::Templates(Action::Collection("Aromatics".into())));
    assert_eq!(rows(&app), initial);
    let _ = app.update(Message::Templates(Action::Browse));
    assert_eq!(app.templates.collection, "All collections");
    assert!(app.templates.can_forward());
    assert_eq!(rows(&app), initial);
}

#[test]
fn template_search_scope_row_only_appears_with_an_open_category_and_query() {
    let (mut app, _) = App::new();
    for (collection, query, search_rows) in [
        ("All collections", "", 1),
        ("Aromatics", "", 1),
        ("Aromatics", "   ", 1),
        ("Aromatics", "Phe", 2),
        ("All collections", "Phe", 1),
    ] {
        app.templates.collection = collection.into();
        app.templates.query = query.into();
        app.templates.filter = Filter::Favorites;
        let controls: Element<'_, Message> =
            app.template_browse_controls(iced::widget::column![]).into();
        let tree = Tree::new(controls.as_widget());
        assert_eq!(tree.children.len(), 2);
        assert_eq!(tree.children[0].children.len(), search_rows);
        assert_eq!(tree.children[1].children.len(), 3);
    }
}

/// Template thumbnails keep their geometry between frames: a second frame of
/// the same panel builds none and shows the same pixels.
#[tokio::test]
#[ignore = "Opt-in renderer check of template thumbnails"]
async fn template_thumbnails_are_built_once_until_the_panel_changes() {
    use crate::canvas::PREVIEWS_BUILT;
    use iced::advanced::renderer::Headless;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    app.appearance.mode = crate::appearance::Mode::Light;
    let _ = app.update(Message::Inspector(InspectorTab::Templates));
    let _ = app.update(Message::Templates(Action::Collection("Aromatics".into())));
    let directory = tempfile::tempdir().unwrap();
    let mut tree = Tree::empty();
    let mut frame = |app: &App, name: &str| {
        let output = directory.path().join(name);
        PREVIEWS_BUILT.set(0);
        layout_snapshots::pass(
            app,
            &mut renderer,
            &mut tree,
            iced::Size::new(1280., 820.),
            Some(&output),
        );
        (PREVIEWS_BUILT.get(), std::fs::read(output).unwrap())
    };
    let (built, first) = frame(&app, "first.png");
    assert!(built >= 8, "the first frame builds each thumbnail: {built}");
    let (built, second) = frame(&app, "second.png");
    assert_eq!(built, 0, "an unchanged panel rebuilt thumbnails");
    assert!(first == second, "the kept thumbnails changed the frame");
    // Another collection reuses the tiles' widget state for other templates.
    let _ = app.update(Message::Templates(Action::Collection(
        "Carbohydrates".into(),
    )));
    let (built, third) = frame(&app, "third.png");
    assert!(built > 0, "new templates must be drawn");
    assert!(first != third);
    let (built, _) = frame(&app, "fourth.png");
    assert_eq!(built, 0);
}
