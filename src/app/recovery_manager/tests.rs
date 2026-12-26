use super::*;
use reshiki::{
    document::{Document, Point},
    recovery::{Recovery, Snapshot},
};

fn seeded() -> (tempfile::TempDir, Recovery, App) {
    let directory = tempfile::Builder::new()
        .prefix("reshiki-recovery-manager-test-")
        .tempdir()
        .unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    for (name, element, saved_at) in [("older.rsk", "O", 100), ("newest.rsk", "N", 200)] {
        let mut document = Document::default();
        document.add_atom(element, Point::default());
        let snapshot = Snapshot {
            document,
            source: Some(name.into()),
            saved_at,
            studio3d_json: None,
        };
        std::fs::write(
            directory.path().join(format!("4294967294-{name}.json")),
            serde_json::to_vec(&snapshot).unwrap(),
        )
        .unwrap();
    }
    let (mut app, _) = App::new();
    app.tab.busy = false;
    // App::new disables recovery under cfg(test). Read actual valid files;
    // an empty startup state would not exercise the acceptance requirement.
    app.recovered = store.discover().drafts;
    assert_eq!(app.recovered.len(), 2);
    (directory, store, app)
}

fn act(app: &mut App, action: Action) -> Task<Message> {
    app.update(Message::Recovery(action))
}

#[tokio::test]
async fn feedback_dialog_recovery_moves_the_offer_above_the_drawing() {
    use crate::app::drawing_polish_qa::Ui;
    let (_directory, _store, mut app) = seeded();
    let size = iced::Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let snapshot = ui.semantics(&app);
    let restore = snapshot
        .nodes
        .iter()
        .find(|node| node.id == "recovery-restore")
        .unwrap();
    assert_eq!(restore.name, "Restore");
    assert!(
        restore.bounds.y < size.height / 3.,
        "Recovery belongs above the drawing"
    );
    assert!(
        snapshot
            .nodes
            .iter()
            .any(|node| node.id == "recovery-review")
    );
    let _ = act(&mut app, Action::Show);
    let snapshot = ui.semantics(&app);
    assert!(
        snapshot
            .nodes
            .iter()
            .any(|node| node.id == "recovery-close")
    );
    assert!(
        !snapshot
            .nodes
            .iter()
            .any(|node| node.id == "recovery-cancel")
    );
    let _ = act(&mut app, Action::Close);
    ui.activate(&mut app, "recovery-restore");
    assert!(app.recovery_manager.pending.is_some());
    assert!(app.recovery_manager.dialog.is_none());
}

#[tokio::test]
async fn recovery_offer_reserves_canvas_space_and_dismiss_keeps_files() {
    use crate::app::{drawing_polish_qa::Ui, workspace::layout_snapshots::snapshot};
    use iced::advanced::renderer::Headless;

    let (directory, store, mut app) = seeded();
    let size = iced::Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let mut ui = Ui::new(size, false).await;
    snapshot(
        &mut app,
        &mut renderer,
        size,
        &directory.path().join("offer.png"),
    );
    let offered_height = app.viewport.height;
    ui.activate(&mut app, "recovery-dismiss");
    snapshot(
        &mut app,
        &mut renderer,
        size,
        &directory.path().join("dismissed.png"),
    );
    assert!(app.viewport.height > offered_height);
    assert_eq!(store.discover().drafts.len(), 2);
    assert!(app.recovery_notice().is_none());
}

#[test]
fn canvas_notice_stays_visible_while_drafts_are_offered() {
    let (_directory, _store, mut app) = seeded();
    assert!(app.recovery_notice().is_some());
    let _ = app.update(Message::DismissRecovery);
    assert!(app.recovery_notice().is_none());

    let (_directory, _store, mut app) = seeded();
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("O", Point::default());
    app.changed(before);
    assert!(!app.recovered.is_empty());
    assert!(app.recovery_notice().is_some());
}

#[test]
fn recovery_bin_name_matches_the_platform() {
    #[cfg(windows)]
    assert_eq!(BIN_NAME, "Recycle Bin");
    #[cfg(not(windows))]
    assert_eq!(BIN_NAME, "Trash");
}

#[tokio::test]
async fn review_lists_real_drafts_and_restores_only_checked_drawings() {
    let (_directory, store, mut app) = seeded();
    assert_eq!(title(&app.recovered[0]), "newest.rsk");
    let _ = act(&mut app, Action::Show);
    assert!(app.recovery_manager.selected.is_empty());
    let selected = app.recovered[1].path.clone();
    let _ = act(&mut app, Action::Toggle(selected.clone()));
    let task = act(&mut app, Action::RestoreSelected);
    finish_test_task(&mut app, task).await;
    assert_eq!(app.strip().count(), 1);
    assert_eq!(app.tab.doc.atoms[0].element, "O");
    assert_eq!(app.recovered.len(), 1);
    assert_eq!(title(&app.recovered[0]), "newest.rsk");
    assert!(!app.recovery_manager.open());
    assert!(
        selected.exists(),
        "Original stays until the restored tab is durably autosaved"
    );
    assert_eq!(store.candidates().len(), 2);
}

#[tokio::test]
async fn the_restore_receipt_survives_label_refresh_and_edits_until_dismiss_or_tab_switch() {
    use iced::futures::StreamExt;

    for switch_tab in [false, true] {
        let (_directory, _store, mut app) = seeded();
        let task = app.update(Message::Restore);
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        let message = loop {
            if let iced_runtime::Action::Output(message) = stream.next().await.unwrap() {
                break message;
            }
        };
        let updates = app.update(message);
        assert!(app.recovery_manager.restored.is_some());
        let mut updates = iced_runtime::task::into_stream(updates).unwrap();
        let mut refreshed = false;
        while let Some(action) = updates.next().await {
            if let iced_runtime::Action::Output(message) = action {
                if matches!(&message, Message::Tab(_, inner) if matches!(**inner, Message::LabelsReady(..)))
                {
                    refreshed = true;
                }
                let _ = app.update(message);
            }
        }
        assert!(refreshed);
        assert!(app.recovered.is_empty());
        assert!(app.recovery_notice().is_some());

        if switch_tab {
            app.select_tab(0);
            app.select_tab(1);
        } else {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("Cl", Point::new(70., 0.));
            app.changed(before);
            assert!(app.recovery_notice().is_some());
            let _ = act(&mut app, Action::DismissReceipt);
        }

        assert!(app.recovery_notice().is_none());
    }
}

#[tokio::test]
async fn closing_the_recovery_receipt_keeps_newer_drafts_and_pending_discovery() {
    use crate::app::drawing_polish_qa::Ui;

    let (_directory, _store, mut app) = seeded();
    let task = app.update(Message::Restore);
    finish_test_task(&mut app, task).await;
    assert!(app.recovery_manager.restored.is_some());

    let size = iced::Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let discovery = 42;
    app.recovery_manager.newer = 1;
    app.recovery_manager.discovery = Some(discovery);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    ui.activate(&mut app, "recovery-receipt-dismiss");
    assert!(app.recovery_manager.restored.is_none());
    assert_eq!(
        app.recovery_manager.newer, 1,
        "Closing the receipt must leave the newer draft notice visible"
    );
    assert!(app.recovery_notice().is_some());
    assert!(!app.recovery_manager.dismissed);
    assert_eq!(app.recovery_manager.discovery, Some(discovery));

    let (_incoming_directory, incoming, _app) = seeded();
    let _ = act(&mut app, Action::Discovered(discovery, Ok(find(&incoming))));
    assert_eq!(app.recovered.len(), 2);
}

#[tokio::test]
async fn editing_after_restore_keeps_canvas_bounds_and_state() {
    use crate::app::workspace::layout_snapshots::{canvas_bounds, pass};
    use iced::advanced::{
        Layout, layout,
        renderer::Headless,
        widget::{Tree, tree::State},
    };
    use iced::keyboard::Modifiers;

    fn canvas_state(tree: &mut Tree) -> Option<&mut crate::canvas::State> {
        if let State::Some(state) = &mut tree.state
            && let Some(canvas) = state.downcast_mut::<crate::canvas::State>()
        {
            return Some(canvas);
        }
        tree.children.iter_mut().find_map(canvas_state)
    }

    let (_directory, _store, mut app) = seeded();
    let size = iced::Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::default(),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut tree = Tree::empty();
    let mut layout = |app: &mut App, tree: &mut Tree| {
        for message in pass(app, &mut renderer, tree, size, None) {
            let _ = app.update(message);
        }
        let mut view = app.view();
        let node = view
            .as_widget_mut()
            .layout(tree, &renderer, &layout::Limits::new(size, size));
        canvas_bounds(Layout::new(&node), app.viewport).expect("drawing canvas")
    };
    layout(&mut app, &mut tree);
    let marker = Modifiers::SHIFT;
    *canvas_state(&mut tree).unwrap().modifiers_for_test() = marker;

    let task = app.update(Message::Restore);
    finish_test_task(&mut app, task).await;
    let canvas = layout(&mut app, &mut tree);
    assert!(app.recovery_manager.restored.is_some());
    assert_eq!(
        *canvas_state(&mut tree).unwrap().modifiers_for_test(),
        marker
    );
    let bounds = app.viewport;
    let camera = app.tab.camera;

    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("Cl", Point::new(70., 0.));
    app.changed(before);
    assert_eq!(layout(&mut app, &mut tree), canvas);
    assert!(app.recovery_manager.restored.is_some());
    assert_eq!(app.tab.camera.center, camera.center);
    assert_eq!(app.tab.camera.zoom, camera.zoom);
    assert_eq!(
        *canvas_state(&mut tree).unwrap().modifiers_for_test(),
        marker
    );

    app.file_opened(std::path::Path::new("Drawing.rsk"));
    assert_eq!(layout(&mut app, &mut tree), canvas);
    assert!(app.file_feedback_view().is_some());
    assert_eq!(
        *canvas_state(&mut tree).unwrap().modifiers_for_test(),
        marker
    );

    let _ = act(&mut app, Action::DismissReceipt);
    layout(&mut app, &mut tree);
    assert!(app.viewport.height > bounds.height);
    assert_eq!(
        *canvas_state(&mut tree).unwrap().modifiers_for_test(),
        marker
    );
}

#[test]
fn dismiss_and_cancel_keep_valid_draft_files() {
    let (_directory, store, mut app) = seeded();
    let _ = act(&mut app, Action::Discard);
    assert_eq!(
        store.candidates().len(),
        2,
        "Opening confirmation changes no files"
    );
    let _ = act(&mut app, Action::Close);
    assert_eq!(store.candidates().len(), 2);
    let _ = app.update(Message::DismissRecovery);
    assert!(app.recovered.is_empty());
    assert_eq!(store.candidates().len(), 2, "Dismiss affects memory only");
}

#[tokio::test]
async fn confirmed_discard_removes_real_files_and_a_fresh_scan_is_empty() {
    use iced::futures::StreamExt;
    let (_directory, store, mut app) = seeded();
    let paths: Vec<_> = app
        .recovered
        .iter()
        .map(|candidate| candidate.path.clone())
        .collect();
    let _ = act(&mut app, Action::Discard);
    let task = act(&mut app, Action::ConfirmDiscard);
    assert_eq!(
        app.recovered.len(),
        2,
        "Keep offers until durable completion"
    );
    assert!(app.recovery_manager.pending.is_some());
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let mut completions = 0;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            assert!(
                matches!(message, Message::Recovery(Action::Finished(..))),
                "Completion is app-owned, not tied to a tab"
            );
            let _ = app.update(message);
            completions += 1;
        }
    }
    assert_eq!(completions, 1);
    assert!(!app.error, "{}", app.status);
    assert!(app.recovered.is_empty());
    assert!(!app.recovery_manager.open());
    assert!(paths.iter().all(|path| !path.exists()));
    assert!(store.candidates().is_empty());
    assert_eq!(
        app.status,
        format!("Moved 2 recovery drafts to the {BIN_NAME}")
    );
}

#[test]
fn failed_durable_deletion_retains_offers_and_accepts_a_retry() {
    let (_directory, store, mut app) = seeded();
    let _ = act(&mut app, Action::Discard);
    let _ = act(&mut app, Action::ConfirmDiscard);
    let serial = app.recovery_manager.pending.unwrap();
    let _ = act(
        &mut app,
        Action::Finished(
            serial,
            Outcome {
                errors: vec!["IndexedDB transaction aborted".into()],
                ..Outcome::default()
            },
        ),
    );
    assert_eq!(app.recovered.len(), 2);
    assert_eq!(store.candidates().len(), 2);
    assert!(app.error && app.status.contains("Try again"));
    assert!(app.recovery_manager.open());
    assert!(app.recovery_manager.pending.is_none());
    let _ = act(&mut app, Action::Discard);
    let _ = act(&mut app, Action::ConfirmDiscard);
    assert!(app.recovery_manager.pending.is_some());
    assert_ne!(app.recovery_manager.pending, Some(serial));
}

#[tokio::test]
async fn restore_all_remains_available_and_modal_blocks_drawing_commands() {
    let (_directory, _store, mut app) = seeded();
    let _ = act(&mut app, Action::Show);
    let _ = app.update(Message::New);
    assert_eq!(app.strip().count(), 1);
    let task = act(&mut app, Action::RestoreAll);
    finish_test_task(&mut app, task).await;
    assert_eq!(app.strip().count(), 2);
    assert!(app.recovered.is_empty());
    assert_eq!(app.tab.doc.atoms[0].element, "N");
    assert!(!app.recovery_manager.open());
}

#[test]
fn a_recovery_dialog_keeps_background_update_receipts_and_save_questions_working() {
    let (_directory, _store, mut app) = seeded();
    let _ = act(&mut app, Action::Show);
    app.updates.channel = reshiki::updates::Channel::Stable;
    let _ = app.update(Message::Updates(crate::app::updates::Action::Checked(
        0,
        Ok(reshiki::updates::Release {
            version: "999.0.0".into(),
        }),
    )));
    assert_eq!(app.updates.available(), !crate::branding::LITE);
    app.prompt = Some(crate::app::prompt::Prompt::Save("Untitled".into()));
    let _ = app.update(Message::Prompt(crate::app::prompt::Answer::Cancel));
    assert!(app.prompt.is_none());
    assert!(
        app.recovery_manager.open(),
        "Cancelling close leaves draft review open"
    );
}

#[test]
fn drafts_from_a_newer_version_show_the_banner_until_dismissed() {
    let (directory, store, mut app) = seeded();
    let mut newer = serde_json::to_value(&app.recovered[0].load().unwrap().snapshot).unwrap();
    newer["document"]["version"] = (reshiki::document::VERSION + 1).into();
    std::fs::write(
        directory.path().join("4294967294-newer.json"),
        serde_json::to_vec(&newer).unwrap(),
    )
    .unwrap();
    let scan = store.scan();
    assert_eq!((scan.candidates.len(), scan.newer), (2, 1));
    app.recovered.clear();
    assert!(!app.recovery_banner_shown());
    app.recovery_manager = State::found(scan.newer);
    assert!(app.recovery_banner_shown());
    assert!(app.recovery_notice().is_some());
    let _ = app.update(Message::DismissRecovery);
    assert!(!app.recovery_banner_shown());
    assert!(directory.path().join("4294967294-newer.json").exists());
}

#[test]
fn titles_dates_and_ages_are_bounded_and_do_not_expose_source_directories() {
    let (_directory, _store, mut app) = seeded();
    app.recovered[0].source = Some("/synthetic-account/private/aspirin.rsk".into());
    assert_eq!(title(&app.recovered[0]), "aspirin.rsk");
    assert_eq!(date(0), "1970-01-01 00:00 UTC");
    assert_eq!(date(u64::MAX), "Unknown date");
    assert_eq!(age(100, 99), "just now");
    assert_eq!(age(0, 86400 * 4), "4 d ago");
}

#[tokio::test]
async fn discovery_is_deferred_app_owned_and_does_not_change_the_open_drawing() {
    let (_directory, store, mut app) = seeded();
    app.recovered.clear();
    app.tab.doc.add_atom("S", Point::default());
    let before = app.tab.doc.clone();
    let task = app.discover_recovery(Some(store));
    assert!(
        app.recovered.is_empty(),
        "Startup schedules discovery without reading drafts inline"
    );
    finish_test_task(&mut app, task).await;
    assert_eq!(app.recovered.len(), 2);
    assert_eq!(app.tab.doc, before);
    assert!(app.recovery_banner_shown());
}

#[tokio::test]
async fn dismiss_during_discovery_or_restore_ignores_delayed_receipts() {
    let (_directory, store, mut app) = seeded();
    app.recovered.clear();
    let discovery = app.discover_recovery(Some(store));
    let _ = app.update(Message::DismissRecovery);
    finish_test_task(&mut app, discovery).await;
    assert!(app.recovered.is_empty());

    let (_directory, store, mut app) = seeded();
    let task = app.restore_recovered();
    assert!(
        app.tab.doc.atoms.is_empty(),
        "Hydration is deferred until the task runs"
    );
    let _ = app.update(Message::DismissRecovery);
    finish_test_task(&mut app, task).await;
    assert!(app.tab.doc.atoms.is_empty());
    assert_eq!(store.candidates().len(), 2);
}

#[tokio::test]
async fn unreadable_studio_drafts_stay_in_review_instead_of_opening_empty_drawings() {
    let (directory, store, mut app) = seeded();
    let bad = write_draft(
        directory.path(),
        "studio",
        &untitled(Document::default(), Some("not json")),
    );
    let original = std::fs::read(&bad).unwrap();
    app.recovered = store.discover().drafts;
    let _ = act(&mut app, Action::Show);
    let _ = act(&mut app, Action::Toggle(bad.clone()));
    let task = act(&mut app, Action::RestoreSelected);
    finish_test_task(&mut app, task).await;
    assert!(app.error && app.status.contains("Studio"), "{}", app.status);
    assert!(app.recovery_manager.open());
    assert_eq!(app.recovered.len(), 3);
    assert_eq!(app.strip().count(), 1);
    assert!(app.tab.untitled_name.is_none());
    assert_eq!(std::fs::read(&bad).unwrap(), original);

    // Restore one drawing alongside the unreadable draft. Only the latter
    // should still be checked for a retry.
    let drawing = app
        .recovered
        .iter()
        .find(|d| d.path != bad)
        .unwrap()
        .path
        .clone();
    let _ = act(&mut app, Action::Toggle(drawing));
    let task = act(&mut app, Action::RestoreSelected);
    finish_test_task(&mut app, task).await;
    assert_eq!(app.recovered.len(), 2);
    assert_eq!(app.recovery_manager.selected, BTreeSet::from([bad.clone()]));
    assert!(
        app.error && app.status.contains("Recovered 1 draft"),
        "{}",
        app.status
    );
    let _ = act(&mut app, Action::Toggle(bad.clone()));
    assert!(app.recovery_manager.selected.is_empty());

    let task = act(&mut app, Action::RestoreAll);
    finish_test_task(&mut app, task).await;
    assert_eq!(app.recovered.len(), 1);
    assert_eq!(app.recovered[0].path, bad);
    assert_eq!(app.strip().count(), 2);
    assert_eq!(std::fs::read(bad).unwrap(), original);
}

#[tokio::test]
async fn changed_draft_is_retained_and_never_restored_or_discarded() {
    let (_directory, store, mut app) = seeded();
    let path = app.recovered[0].path.clone();
    let mut candidate = app.recovered[0].load().unwrap();
    candidate.snapshot.document.add_atom("S", Point::default());
    std::fs::write(&path, serde_json::to_vec(&candidate.snapshot).unwrap()).unwrap();
    let _ = act(&mut app, Action::Show);
    let _ = act(&mut app, Action::Toggle(path.clone()));
    let task = act(&mut app, Action::RestoreSelected);
    finish_test_task(&mut app, task).await;
    assert!(app.tab.doc.atoms.is_empty());
    assert_eq!(app.recovered.len(), 2);
    assert!(app.error && app.status.contains("changed"));
    assert!(app.recovery_manager.open());
    let _ = act(&mut app, Action::Discard);
    let task = act(&mut app, Action::ConfirmDiscard);
    finish_test_task(&mut app, task).await;
    assert!(path.exists());
    assert_eq!(
        app.recovered.len(),
        1,
        "Unchanged draft was discarded, changed one kept"
    );
    assert_eq!(store.candidates().len(), 1);
    assert!(app.error && app.status.contains("changed"));
}

#[tokio::test]
async fn delayed_restore_keeps_edits_made_in_the_front_tab() {
    let (_directory, _store, mut app) = seeded();
    let selected = app.recovered[1].path.clone();
    let task = app.restore_recovered_selection(|draft| draft.path == selected);
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("S", Point::default());
    app.changed(before);
    finish_test_task(&mut app, task).await;
    assert_eq!(app.strip().count(), 2);
    let elements: Vec<_> = app
        .strip()
        .map(|tab| tab.doc.atoms[0].element.as_str())
        .collect();
    assert_eq!(elements, ["S", "O"]);
}

#[tokio::test]
async fn hydration_completion_starts_tagged_document_jobs_without_a_timer_tick() {
    use iced::futures::StreamExt;
    let (_directory, store, mut app) = seeded();
    app.tab.recovery = Some(Recovery::in_directory(store.session.parent().unwrap()).unwrap());
    let path = app.recovered[1].path.clone();
    let task = app.restore_recovered_selection(|draft| draft.path == path);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let mut followup = None;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            assert!(matches!(message, Message::Recovery(Action::Loaded(..))));
            followup = Some(app.update(message));
        }
    }
    assert!(
        app.tab.autosave.pending(),
        "The restored draft starts durable autosave immediately"
    );
    assert!(
        app.tab.label_refresh.pending_key().is_some(),
        "Label refresh starts without another input"
    );
    assert_eq!(
        app.tab.keyboard_drawing.target(),
        reshiki::keyboard_drawing::Target::Atom(app.tab.doc.atoms[0].id),
        "Keyboard targeting is reconciled immediately"
    );
    let id = app.tab.id;
    let mut stream = iced_runtime::task::into_stream(followup.unwrap()).unwrap();
    let mut saved = false;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(Message::Tab(owner, message)) = action {
            assert_eq!(owner, id);
            if matches!(*message, Message::Autosaved(..)) {
                let _ = app.update(Message::Tab(owner, message));
                saved = true;
            }
        }
    }
    assert!(saved);
    assert!(
        !path.exists(),
        "The original retires only after the replacement autosave completes"
    );
}

#[tokio::test]
async fn restore_all_keeps_changes_after_hydration_and_after_autosave_preparation() {
    use iced::futures::StreamExt;
    for before_install in [true, false] {
        let (_directory, store, mut app) = seeded();
        let root = store.session.parent().unwrap();
        app.tab.recovery = Some(Recovery::in_directory(root).unwrap());
        app.tabs.recovery_root = Some(root.into());
        let changed_path = app.recovered[0].path.clone();
        let unchanged_path = app.recovered[1].path.clone();
        let mut changed = app.recovered[0].load().unwrap().snapshot;
        changed.document.add_atom("S", Point::default());
        changed.saved_at += 100;
        let bytes = serde_json::to_vec(&changed).unwrap();
        let task = app.restore_recovered();
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        let mut receipt = None;
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                assert!(matches!(message, Message::Recovery(Action::Loaded(..))));
                receipt = Some(message);
            }
        }
        if before_install {
            std::fs::write(&changed_path, &bytes).unwrap();
        }
        let autosaves = app.update(receipt.unwrap());
        if !before_install {
            std::fs::write(&changed_path, &bytes).unwrap();
        }
        finish_test_task(&mut app, autosaves).await;
        assert_eq!(app.strip().count(), 2);
        assert_eq!(
            app.tab.doc.atoms.len(),
            1,
            "The tab keeps the offered snapshot"
        );
        assert_eq!(std::fs::read(&changed_path).unwrap(), bytes);
        assert!(!unchanged_path.exists(), "Unchanged originals still retire");
        assert!(
            app.strip()
                .all(|tab| tab.recovery.as_ref().unwrap().session.exists())
        );
        assert_eq!(app.recovered.len(), 1);
        assert_eq!(app.recovered[0].path, changed_path);
        assert_eq!(
            app.recovered[0].load().unwrap().snapshot.document,
            changed.document
        );
    }
}

#[tokio::test]
async fn dismiss_keeps_a_delayed_preserved_source_receipt_from_reviving_the_banner() {
    let (_directory, store, mut app) = seeded();
    app.tab.recovery = Some(Recovery::in_directory(store.session.parent().unwrap()).unwrap());
    let candidate = app.recovered[0].load().unwrap();
    let path = candidate.path.clone();
    let mut changed = candidate.snapshot.clone();
    changed.document.add_atom("S", Point::default());
    let bytes = serde_json::to_vec(&changed).unwrap();
    let original = candidate.source();
    app.restore_drawing_candidate(
        candidate.snapshot.document,
        candidate.snapshot.source.as_deref(),
        original,
    );
    let autosaves = app.start_autosave();
    std::fs::write(&path, &bytes).unwrap();
    let _ = app.update(Message::DismissRecovery);
    finish_test_task(&mut app, autosaves).await;
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(app.recovered.is_empty());
    assert!(!app.recovery_banner_shown());
}

fn write_draft(directory: &std::path::Path, name: &str, snapshot: &Snapshot) -> PathBuf {
    let path = directory.join(format!("4294967294-{name}.json"));
    std::fs::write(&path, serde_json::to_vec(snapshot).unwrap()).unwrap();
    path
}

fn untitled(document: Document, studio3d_json: Option<&str>) -> Snapshot {
    Snapshot {
        document,
        source: None,
        saved_at: 300,
        studio3d_json: studio3d_json.map(Into::into),
    }
}

#[test]
fn blank_drafts_are_only_those_with_nothing_drawn() {
    use reshiki::document::Annotation;
    let is_blank = |snapshot: &Snapshot| test_draft(snapshot.clone()).1.blank;
    assert!(is_blank(&untitled(Document::default(), None)));
    assert!(is_blank(&untitled(
        Document::default(),
        Some(
            r#"{"format":"reshiki.studio3d.v1","structure":{"atoms":[],"cell":null,"bonds":[],"constraints":[]}}"#
        )
    )));
    assert!(
        !is_blank(&untitled(
            Document::default(),
            Some(
                r#"{"format":"reshiki.studio3d.v1","structure":{"atoms":[],"cell":{"vectors":[[5,0,0],[0,5,0],[0,0,5]]}}}"#
            )
        )),
        "An atomless custom periodic lattice is authored content and must be kept"
    );
    assert!(
        !is_blank(&untitled(
            Document::default(),
            Some(r#"{"format":"reshiki.studio3d.v2","structure":{"atoms":[]}}"#)
        )),
        "An unrecognized or newer Studio 3D document version must be kept"
    );
    let mut note = Document::default();
    note.annotations.push(Annotation {
        background: None,
        id: 1,
        position: Point::default(),
        text: "Yield 82%".into(),
        format: Default::default(),
        angle: 0.,
    });
    assert!(!is_blank(&untitled(note, None)), "Text alone is content");
    let mut atom = Document::default();
    atom.add_atom("C", Point::default());
    assert!(!is_blank(&untitled(atom, None)));
    assert!(!is_blank(&untitled(
        Document::default(),
        Some(r#"{"structure":{"atoms":[{"element":"Fe"}]}}"#)
    )));
    assert!(
        !is_blank(&untitled(Document::default(), Some("not json"))),
        "An unreadable 3D draft is kept for review"
    );
}

#[tokio::test]
async fn discovery_counts_studio_sites_and_rechecks_studio_only_edits_before_discard() {
    let mut snapshot = untitled(
        Document::default(),
        Some(
            r#"{"format":"reshiki.studio3d.v1","structure":{"atoms":[{"element":"H"},{"element":"O"}]}}"#,
        ),
    );
    let (_directory, draft) = test_draft(snapshot.clone());
    assert_eq!(draft.atoms, 2);
    assert!(!draft.blank);
    let path = draft.path.clone();
    snapshot.studio3d_json = Some(snapshot.studio3d_json.unwrap().replace("O", "N"));
    let changed = serde_json::to_vec(&snapshot).unwrap();
    std::fs::write(&path, &changed).unwrap();
    let outcome = discard(vec![draft]).await;
    assert!(outcome.removed.is_empty());
    assert!(outcome.errors[0].contains("changed"));
    assert_eq!(std::fs::read(path).unwrap(), changed);
}

#[tokio::test]
async fn startup_prunes_blank_untitled_drafts_and_keeps_every_drawing() {
    use iced::futures::StreamExt;
    let (directory, store, mut app) = seeded();
    let empty = write_draft(
        directory.path(),
        "empty",
        &untitled(Document::default(), None),
    );
    let empty_3d = write_draft(
        directory.path(),
        "empty-3d",
        &untitled(
            Document::default(),
            Some(
                r#"{"format":"reshiki.studio3d.v1","structure":{"atoms":[],"cell":null,"bonds":[],"constraints":[]}}"#,
            ),
        ),
    );
    let crystal = write_draft(
        directory.path(),
        "crystal",
        &untitled(
            Document::default(),
            Some(r#"{"structure":{"atoms":[{"element":"Na"},{"element":"Cl"}]}}"#),
        ),
    );
    let cleared_file = write_draft(
        directory.path(),
        "cleared",
        &Snapshot {
            source: Some("cleared.rsk".into()),
            ..untitled(Document::default(), None)
        },
    );
    assert_eq!(store.discover().drafts.len(), 6);

    app.recovered.clear();
    let task = app.discover_recovery(Some(store));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let mut prune = Task::none();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            assert!(matches!(message, Message::Recovery(Action::Discovered(..))));
            prune = app.update(message);
        }
    }
    let offered: BTreeSet<_> = app.recovered.iter().map(|d| d.path.clone()).collect();
    assert_eq!(
        offered.len(),
        4,
        "Two drawings, a 3D crystal and a cleared file"
    );
    assert!(offered.contains(&crystal) && offered.contains(&cleared_file));
    assert!(!offered.contains(&empty) && !offered.contains(&empty_3d));
    assert!(empty.exists(), "Offers are settled before any file moves");
    finish_test_task(&mut app, prune).await;
    assert!(
        !empty.exists() && !empty_3d.exists(),
        "Blank drafts are pruned"
    );
    assert!(crystal.exists() && cleared_file.exists());
    assert!(app.recovered.iter().all(|draft| draft.path.exists()));
    assert!(!app.error, "{}", app.status);
}

#[cfg(feature = "desktop-lite")]
#[tokio::test]
async fn desktop_lite_restores_drawings_and_keeps_studio_drafts_for_full_reshiki() {
    let (directory, store, mut app) = seeded();
    let studio = directory.path().join("4294967294-cell.json");
    let snapshot = untitled(
        Document::default(),
        Some(r#"{"format":"reshiki.studio3d.v1","structure":{"atoms":[{}]}}"#),
    );
    std::fs::write(&studio, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    app.recovered = store.discover().drafts;
    assert_eq!(app.recovered.len(), 3);
    let _ = act(&mut app, Action::Show);
    let task = act(&mut app, Action::RestoreAll);
    finish_test_task(&mut app, task).await;
    assert_eq!(app.strip().count(), 2);
    assert_eq!(app.recovered.len(), 1);
    assert_eq!(app.recovered[0].path, studio);
    assert!(
        app.status
            .contains("Full ReShiki restores 3D Studio drafts")
    );
    assert!(studio.exists());
}
