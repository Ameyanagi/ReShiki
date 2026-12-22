use super::*;
use reshiki::document::{Arrow, Point};
use reshiki::reactions::Role;

/// A drawing with one recorded step: C → O across arrow 4.
fn app_with_step() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(300., 0.));
    app.tab.doc.arrows.push(Arrow::new(
        4,
        Point::new(100., 0.),
        Point::new(240., 0.),
        Default::default(),
        Default::default(),
    ));
    app.tab.selected = vec![a];
    let _ = app.update(Message::Reaction(Action::Assign(Role::Reactant)));
    app.tab.selected = vec![b];
    let _ = app.update(Message::Reaction(Action::Assign(Role::Product)));
    app
}

/// Start a read, then deliver what the worker would return.
fn read(app: &mut App) -> Snapshot {
    let _ = app.update(Message::Reaction(Action::ReadNotebook));
    let at = app.notebook_snapshot();
    assert_eq!(app.tab.reactions.notebook.reading, Some(at));
    at
}

fn finish(app: &mut App, at: Snapshot, doc: &reshiki::document::Document) {
    let book = Arc::new(reshiki::notebook::extract(doc));
    let _ = app.update(Message::Reaction(Action::NotebookRead(at, Ok(book))));
}

#[test]
fn notebook_results_reach_their_tab_while_a_dialog_is_open() {
    use crate::app::results::{Modal, Owner, admitted, async_result};
    let mut app = app_with_step();
    let result = Message::Reaction(Action::NotebookRead(read(&mut app), Err("Stopped".into())));
    assert_eq!(async_result(&result), Some(Owner::Document));
    for modal in [
        Modal::AtomText,
        Modal::Preview,
        Modal::Optimization,
        Modal::UpdatesDialog,
    ] {
        assert!(admitted(modal, &result));
        assert!(!admitted(modal, &Message::Reaction(Action::ReadNotebook)));
    }
}

#[test]
fn preview_selects_a_step_without_editing_the_drawing() {
    let mut app = app_with_step();
    let doc = app.tab.doc.clone();
    let (revision, undo) = (app.tab.revision, app.tab.history.can_undo());
    let at = read(&mut app);
    finish(&mut app, at, &doc);
    let book = app.current_notebook().expect("current notebook").clone();
    assert_eq!(book.steps.len(), 1);
    assert!(app.status.contains("1 step"), "{}", app.status);
    app.tab.selected.clear();
    let _ = app.update(Message::Reaction(Action::SelectStep(0)));
    assert_eq!(app.tab.selected, book.steps[0].drawing_ids());
    assert!(app.tab.selected.contains(&4));
    let _ = app.update(Message::Reaction(Action::SelectStep(9)));
    assert_eq!(app.tab.selected, book.steps[0].drawing_ids());
    assert_eq!(app.tab.doc, doc);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(app.tab.history.can_undo(), undo);
}

#[test]
fn reads_overtaken_by_an_edit_or_a_newer_read_are_dropped() {
    let mut app = app_with_step();
    let doc = app.tab.doc.clone();
    let at = read(&mut app);
    app.tab.selected = vec![4];
    let _ = app.update(Message::Reaction(Action::Unlink));
    finish(&mut app, at, &doc);
    assert!(app.tab.reactions.notebook.shown.is_none());
    assert!(app.tab.reactions.notebook.reading.is_none());

    let doc = app.tab.doc.clone();
    let first = read(&mut app);
    app.tab.reactions.notebook.reading = Some(Snapshot {
        revision: first.revision + 1,
        ..first
    });
    finish(&mut app, first, &doc);
    assert!(app.tab.reactions.notebook.shown.is_none());
}

#[test]
fn edits_offer_refresh_and_replacement_forgets_the_notebook() {
    let mut app = app_with_step();
    let doc = app.tab.doc.clone();
    let at = read(&mut app);
    finish(&mut app, at, &doc);
    app.tab.selected = vec![4];
    let _ = app.update(Message::Reaction(Action::Unlink));
    // Stale: kept for Refresh, but neither selectable nor saved.
    assert!(app.tab.reactions.notebook.shown.is_some());
    assert!(app.current_notebook().is_none());
    app.tab.selected.clear();
    let _ = app.update(Message::Reaction(Action::SelectStep(0)));
    assert!(app.tab.selected.is_empty());

    let doc = app.tab.doc.clone();
    let at = read(&mut app);
    finish(&mut app, at, &doc);
    assert!(app.current_notebook().is_some());

    app.tab.file_epoch += 1_000;
    assert!(app.current_notebook().is_none());
}

#[test]
fn targets_drawing_matches_identical_paths_and_allows_distinct_names() {
    assert!(targets_drawing(
        Path::new("scheme.rsk"),
        Path::new("scheme.rsk")
    ));
    assert!(!targets_drawing(
        Path::new("scheme.rsk"),
        Path::new("scheme notebook.json")
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn write_notebook_refuses_drawing_path_and_preserves_ordinary_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let drawing = dir.path().join("scheme.rsk");
    let original = b"original drawing bytes";
    std::fs::write(&drawing, original).unwrap();

    let app = app_with_step();
    let book = reshiki::notebook::extract(&app.tab.doc);

    let error = write_notebook(&book, Some(&drawing), &drawing).unwrap_err();
    assert_eq!(error, OVERWRITE_DRAWING);
    assert_eq!(std::fs::read(&drawing).unwrap(), original);

    let output = dir.path().join("scheme notebook.json");
    write_notebook(&book, Some(&drawing), &output).unwrap();
    assert_eq!(std::fs::read(&drawing).unwrap(), original);
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(saved["steps"].as_array().map(Vec::len), Some(1));

    // Overwriting an unrelated existing JSON file or saving from an unsaved tab works.
    let existing = dir.path().join("other.json");
    std::fs::write(&existing, b"stale").unwrap();
    write_notebook(&book, Some(&drawing), &existing).unwrap();
    assert_eq!(std::fs::read(&drawing).unwrap(), original);
    assert_ne!(std::fs::read(&existing).unwrap(), b"stale");

    let unsaved = dir.path().join("unsaved notebook.json");
    write_notebook(&book, None, &unsaved).unwrap();
    assert!(unsaved.exists());
}

#[cfg(unix)]
#[test]
fn write_notebook_refuses_symlinks_to_drawing_and_allows_other_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let alias_parent = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();

    let drawing = dir.path().join("scheme.rsk");
    let original = b"original drawing bytes";
    std::fs::write(&drawing, original).unwrap();

    let direct_link = dir.path().join("link.json");
    symlink("scheme.rsk", &direct_link).unwrap();

    let chained_link = sub.join("chained.json");
    symlink("../link.json", &chained_link).unwrap();

    let alias_dir = alias_parent.path().join("alias");
    symlink(dir.path(), &alias_dir).unwrap();
    let through_dir = alias_dir.join("scheme.rsk");

    let source_link = dir.path().join("opened-via-link.rsk");
    symlink("scheme.rsk", &source_link).unwrap();

    let app = app_with_step();
    let book = reshiki::notebook::extract(&app.tab.doc);

    for (source, target) in [
        (&drawing, &direct_link),
        (&drawing, &chained_link),
        (&drawing, &through_dir),
        (&source_link, &drawing),
        (&source_link, &direct_link),
    ] {
        let error = write_notebook(&book, Some(source), target).unwrap_err();
        assert_eq!(
            error,
            OVERWRITE_DRAWING,
            "expected refusal for source={} target={}",
            source.display(),
            target.display()
        );
        assert_eq!(std::fs::read(&drawing).unwrap(), original);
    }

    // Even when the drawing file was removed after opening, a dangling symlink to it is refused.
    let missing = dir.path().join("removed.rsk");
    let dangling = dir.path().join("dangling.json");
    symlink("removed.rsk", &dangling).unwrap();
    assert_eq!(
        write_notebook(&book, Some(&missing), &dangling).unwrap_err(),
        OVERWRITE_DRAWING
    );
    assert!(!missing.exists());

    // A symlink pointing to an ordinary non-drawing file still works.
    let other = dir.path().join("other.json");
    std::fs::write(&other, b"old").unwrap();
    let other_link = dir.path().join("other-link.json");
    symlink("other.json", &other_link).unwrap();
    write_notebook(&book, Some(&drawing), &other_link).unwrap();
    assert!(other_link.is_symlink());
    assert_eq!(std::fs::read(&drawing).unwrap(), original);
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&other).unwrap()).unwrap();
    assert_eq!(saved["steps"].as_array().map(Vec::len), Some(1));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn notebook_panel_shows_summary_and_unassigned_once_with_accessible_controls() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation, operation},
    };
    use iced_runtime::{UserInterface, user_interface::Cache};

    #[derive(Default)]
    struct Texts(Vec<(iced::Rectangle, String)>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: iced::Rectangle, value: &str) {
            self.0.push((bounds, value.into()));
        }
    }

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("tiny-skia headless renderer");

    let mut app = app_with_step();
    app.tab.doc.arrows.push(Arrow::new(
        99,
        Point::new(400., 0.),
        Point::new(540., 0.),
        Default::default(),
        Default::default(),
    ));

    let size = iced::Size::new(228., 1200.);
    let inspect = |app: &App, renderer: &mut iced::Renderer, activate: &[&str]| {
        let mut ui = UserInterface::build(app.notebook_section(), size, Cache::new(), renderer);
        let mut collect = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot().clone();
        assert!(
            snapshot.duplicate_ids.is_empty(),
            "{:?}",
            snapshot.duplicate_ids
        );
        let mut texts = Texts::default();
        ui.operate(renderer, &mut operation::black_box(&mut texts));
        let messages: Vec<Option<Message>> = activate
            .iter()
            .map(|&id| {
                let mut op = reshiki::accessibility::Activate::<Message>::new(id);
                ui.operate(renderer, &mut operation::black_box(&mut op));
                op.message().cloned()
            })
            .collect();
        (snapshot, texts.0, messages)
    };

    // Before reading: Preview is enabled and Save JSON is disabled.
    {
        let (snapshot, _, messages) = inspect(&app, &mut renderer, &["notebook.read"]);
        let read_btn = snapshot
            .nodes
            .iter()
            .find(|node| node.id == "notebook.read")
            .expect("notebook.read");
        assert!(read_btn.enabled);
        assert!(matches!(
            messages[0],
            Some(Message::Reaction(Action::ReadNotebook))
        ));
        let save_btn = snapshot
            .nodes
            .iter()
            .find(|node| node.id == "notebook.save")
            .expect("notebook.save");
        assert!(!save_btn.enabled);
    }

    let doc = app.tab.doc.clone();
    let at = read(&mut app);
    finish(&mut app, at, &doc);
    assert_eq!(
        app.status,
        "Reaction notebook · 1 step · 1 ready · 0 partial · 1 unassigned arrow"
    );

    // After reading: summary, ready/partial, and unassigned arrow with ID appear once.
    {
        let (snapshot, texts, messages) =
            inspect(&app, &mut renderer, &["notebook.save", "notebook.step.0"]);
        for (id, expected) in [
            ("notebook.read", "Refresh notebook"),
            ("notebook.save", "Save reaction notebook as JSON"),
            ("notebook.step.0", "Step 1 · Ready"),
        ] {
            let node = snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("Missing {id}"));
            assert!(node.enabled, "Disabled {id}");
            assert!(
                node.name.contains(expected),
                "Unexpected name for {id}: {:?}",
                node.name
            );
        }

        assert!(matches!(
            messages[0],
            Some(Message::Reaction(Action::SaveNotebook))
        ));
        assert!(matches!(
            messages[1],
            Some(Message::Reaction(Action::SelectStep(0)))
        ));

        for (bounds, content) in &texts {
            assert!(
                bounds.x >= 0. && bounds.x + bounds.width <= size.width + 0.01,
                "Clipped text in narrow panel: {content:?} ({bounds:?})"
            );
        }
        let joined = texts
            .iter()
            .map(|(_, content)| content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            joined.matches("1 step · 1 ready · 0 partial").count(),
            1,
            "{joined}"
        );
        assert_eq!(joined.matches("ready").count(), 1, "{joined}");
        assert_eq!(joined.matches("partial").count(), 1, "{joined}");
        assert_eq!(
            joined.matches("1 unassigned arrow (#99)").count(),
            1,
            "{joined}"
        );
        assert_eq!(joined.matches("#99").count(), 1, "{joined}");
        assert!(!joined.contains("without roles"), "{joined}");
    }

    // After an edit: Refresh stays enabled, Save JSON disables, and stale notice appears.
    app.tab.selected = vec![4];
    let _ = app.update(Message::Reaction(Action::Unlink));
    {
        let (snapshot, texts, _) = inspect(&app, &mut renderer, &[]);
        let save_btn = snapshot
            .nodes
            .iter()
            .find(|node| node.id == "notebook.save")
            .expect("notebook.save");
        assert!(!save_btn.enabled);
        let joined = texts
            .iter()
            .map(|(_, content)| content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("The drawing changed. Refresh to read its steps again."),
            "{joined}"
        );
    }
}

#[test]
fn a_selected_notebook_step_stays_current_as_its_participants_are_edited() {
    let mut app = app_with_step();
    let a = app.tab.doc.add_atom("N", Point::new(0., 100.));
    let b = app.tab.doc.add_atom("O", Point::new(300., 100.));
    let second = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        second,
        Point::new(100., 100.),
        Point::new(240., 100.),
        Default::default(),
        Default::default(),
    ));
    reshiki::reactions::assign(&mut app.tab.doc, second, &[a], Role::Reactant).unwrap();
    reshiki::reactions::assign(&mut app.tab.doc, second, &[b], Role::Product).unwrap();
    let doc = app.tab.doc.clone();
    let _ = app.update(Message::Reaction(Action::Choose(4)));
    app.tab.reactions.color_after_maps = Some(4);
    app.tab.reactions.preview = Some((app.tab.revision, doc.reactions[0].clone()));
    let at = read(&mut app);
    finish(&mut app, at, &doc);
    let index = app
        .current_notebook()
        .unwrap()
        .steps
        .iter()
        .position(|s| s.id == second)
        .unwrap();
    let _ = app.update(Message::Reaction(Action::SelectStep(index)));
    assert!(app.tab.reactions.color_after_maps.is_none());
    assert!(app.reaction_preview().is_none());
    app.set_selection(vec![a]);
    assert_eq!(app.reaction_arrow(), Some(second));
    assert_eq!(app.tab.doc, doc);
}

#[test]
fn a_read_delivered_to_a_background_tab_does_not_change_the_front_tab() {
    use crate::app::tabs;
    let mut app = app_with_step();
    let at = read(&mut app);
    let book = Arc::new(reshiki::notebook::extract(&app.tab.doc));
    let _ = app.update(Message::Tabs(tabs::Action::New));
    let front = app.tab.id;
    assert_ne!(front, at.tab);
    let _ = app.update(Message::Tab(
        at.tab,
        Box::new(Message::Reaction(Action::NotebookRead(at, Ok(book)))),
    ));
    assert_eq!(app.tab.id, front);
    assert!(app.current_notebook().is_none());
    assert_eq!(
        app.in_tab(at.tab, |app| app.current_notebook().is_some()),
        Some(true)
    );
}
