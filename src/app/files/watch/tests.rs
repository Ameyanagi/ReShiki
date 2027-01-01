use super::*;
use crate::app::{files, inline_text, tabs};
use iced::futures::StreamExt;
use reshiki::{document::Point, storage};

fn bytes(symbol: &str) -> Vec<u8> {
    let mut document = Document::default();
    document.add_atom(symbol, Point::default());
    document.file_json().unwrap()
}

fn open_in(app: &mut App, path: PathBuf) -> Target {
    let data = std::fs::read(&path).unwrap();
    let drawing = files::prepare(&path, data).unwrap();
    app.tab.busy = false;
    let _ = app.update(Message::FilePrepared(Some((path, Ok(drawing)))));
    // Discard the initial label task so a reload has to start its own.
    app.tab.label_refresh = Default::default();
    app.tab.labels_dirty = false;
    app.watched_file().unwrap().target.clone()
}

fn opened(dir: &Path) -> (App, Target) {
    let path = dir.join("shared.rsk");
    storage::write_saved(&path, &bytes("O")).unwrap();
    let (mut app, _) = App::new();
    let target = open_in(&mut app, path);
    (app, target)
}

fn notify(app: &mut App, target: &Target) {
    let _ = app.update(Message::Disk(Event::Changed(target.clone())));
}

fn complete(app: &mut App, ticket: Ticket) {
    let result = ticket.load();
    let _ = app.update(Message::Disk(Event::Loaded(ticket, result)));
}

async fn finish_save(app: &mut App, task: Task<Message>) {
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(!app.file_io.saving);
}

#[tokio::test]
async fn rewriting_only_the_view_after_save_keeps_history_and_unsaved_edits() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let before = app.tab.doc.clone();
    app.tab.doc.atoms[0].radical_electrons = 3;
    app.changed(before);
    app.tab.doc.atoms[0].undefined_stereo = true;
    let save = app.update(Message::Save);
    finish_save(&mut app, save).await;
    assert!(!app.error, "{}", app.status);
    let mut written = Document::from_native_file(&std::fs::read(&target.path).unwrap()).unwrap();
    assert!(written.version > app.tab.saved.version);
    assert!(!written.atoms[0].undefined_stereo);
    for dirty in [false, true] {
        if dirty {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("F", Point::new(25., 0.));
            app.changed(before);
        }
        let target = app.watched_file().unwrap().target.clone();
        written.atoms[0].label_h = if dirty { 2 } else { 1 };
        written.atoms[0].cip_label = Some("R".into());
        let changed = written
            .file_json_with_view(Some(View {
                center: Point::new(100., 20.),
                zoom: if dirty { 2. } else { 3. },
            }))
            .unwrap();
        storage::write_saved(&target.path, &changed).unwrap();
        // A save can arrive before the watcher has seen the rewrite.
        assert!(before_save(&target.path, app.save_baseline()).is_ok());
        notify(&mut app, &target);
        let ticket = app.disk_ticket().unwrap();
        let update = ticket.load().unwrap();
        assert!(matches!(update, Reload::SameDrawing(_)));
        let _ = app.update(Message::Disk(Event::Loaded(ticket, Ok(update))));
        assert_eq!(app.tab.file_epoch, target.epoch);
        assert_eq!(app.watched_file().unwrap().target, target);
        assert!(app.disk_ticket().is_none());
        assert!(app.tab.history.can_undo());
        assert_eq!(app.dirty(), dirty);
        assert!(!app.watched_file().unwrap().conflict);
        assert!(before_save(&target.path, app.save_baseline()).is_ok());
    }
}

#[tokio::test]
async fn a_change_after_the_write_survives_the_save_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("F", Point::new(25., 0.));
    app.changed(before);
    let task = app.update(Message::Save);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            // Save can also schedule a label refresh. Interleave the external
            // edit specifically between the write and its Saved message.
            let inner = match &message {
                Message::Tab(_, inner) => inner.as_ref(),
                other => other,
            };
            if let Message::Saved(_, _, Ok(Some(_))) = inner {
                assert!(app.file_io.saving);
                let file = std::fs::read(&target.path).unwrap();
                assert_eq!(Document::from_native_file(&file).unwrap().atoms.len(), 2);
                storage::write_saved(&target.path, &bytes("S")).unwrap();
                notify(&mut app, &target);
                assert!(app.disk_ticket().is_none());
            }
            let _ = app.update(message);
        }
    }
    assert!(!app.file_io.saving);
    let ticket = app.disk_ticket().expect("the queued change survives Save");
    complete(&mut app, ticket);
    assert_eq!(app.tab.doc.atoms[0].element, "S");
    assert!(!app.dirty());
    assert!(app.disk_ticket().is_none());
}

#[tokio::test]
async fn external_edits_block_save_but_an_explicit_save_as_can_replace_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("F", Point::new(25., 0.));
    app.changed(before);
    storage::write_saved(&target.path, &bytes("N")).unwrap();
    let save = app.update(Message::Save);
    finish_save(&mut app, save).await;
    assert!(
        app.error && app.status.contains("Save As"),
        "{}",
        app.status
    );
    assert!(app.dirty());
    assert_eq!(std::fs::read(&target.path).unwrap(), bytes("N"));
    assert!(app.watched_file().unwrap().conflict);
    let replace = app.save_as_path(target.path.clone());
    finish_save(&mut app, replace).await;
    assert!(!app.error, "{}", app.status);
    assert!(!app.dirty());
    let written = Document::from_native_file(&std::fs::read(&target.path).unwrap()).unwrap();
    assert_eq!(written.atoms.len(), 2);
    assert_eq!(written.atoms[1].element, "F");
    assert!(before_save(&target.path, app.save_baseline()).is_ok());
}

#[tokio::test]
async fn a_failed_preflight_and_a_transient_read_error_still_reload_after_undo() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("S", Point::new(30., 0.));
    app.changed(before);
    storage::write_saved(&target.path, &bytes("N")).unwrap();
    let save = app.update(Message::Save);
    finish_save(&mut app, save).await;
    assert!(app.watched_file().unwrap().conflict);
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    let _ = app.update(Message::Disk(Event::Loaded(
        ticket,
        Err("File is busy".into()),
    )));
    assert!(app.watched_file().unwrap().conflict);
    assert!(app.disk_ticket().is_none());
    let _ = app.update(Message::Undo);
    let retry = app.disk_ticket().unwrap();
    complete(&mut app, retry);
    assert_eq!(app.tab.doc.atoms[0].element, "N");
    assert!(!app.watched_file().unwrap().conflict);
    assert!(app.disk_ticket().is_none());
}

#[test]
fn results_and_incompatible_roles_are_reported_together_on_open_and_reload() {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        reactions::{Participant, Reaction},
    };
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let mut doc = Document::from_native_file(include_bytes!(
        "../../../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk"
    ))
    .unwrap();
    let atom = doc.add_atom("C", Point::new(0., 500.));
    let id = doc.next_id();
    doc.arrows.push(Arrow::new(
        id,
        Point::new(80., 500.),
        Point::new(160., 500.),
        Preset::Resonance,
        ArrowStyle::preset(Preset::Resonance),
    ));
    let mut roles = Reaction::new(id);
    roles.reactants.push(Participant {
        atoms: vec![atom],
        coefficient: 1,
    });
    doc.reactions.push(roles);
    let data = doc.file_json().unwrap();
    storage::write_saved(&target.path, &data).unwrap();
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    let warning = "Warning: 1 arrow has incompatible reaction roles";
    assert!(app.status.starts_with("Reloaded "), "{}", app.status);
    assert!(app.status.contains("calculation result"), "{}", app.status);
    assert!(app.status.ends_with(warning), "{}", app.status);
    let prepared = files::prepare(&target.path, data).unwrap();
    let (mut other, _) = App::new();
    let _ = other.update(Message::FilePrepared(Some((target.path, Ok(prepared)))));
    assert_eq!(other.status, app.status.replacen("Reloaded", "Opened", 1));
}

#[test]
fn a_calculation_change_is_not_a_view_change_and_reload_keeps_the_result_notice() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let full =
        include_bytes!("../../../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk");
    storage::write_saved(&target.path, full).unwrap();
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert!(app.status.contains("Reloaded"), "{}", app.status);
    assert!(app.status.contains("calculation result"), "{}", app.status);
    let mut changed = Document::from_native_file(full).unwrap();
    assert!(changed.science.results[0].keep_full);
    changed.science.results[0].keep_full = false;
    storage::write_saved(&target.path, &changed.file_json().unwrap()).unwrap();
    assert_eq!(
        before_save(&target.path, app.save_baseline()),
        Err(CONFLICT.into())
    );
}

#[test]
fn same_bytes_keep_history_and_a_replacement_uses_the_same_clean_tab() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let old = app.tab.revision;
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert_eq!(app.tab.revision, old);
    assert!(app.disk_ticket().is_none());
    storage::write_saved(&target.path, &bytes("N")).unwrap();
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert_eq!(app.tab.id, target.tab);
    assert_ne!(app.tab.file_epoch, target.epoch);
    assert_eq!(app.tab.path.as_deref(), Some(target.path.as_path()));
    assert_eq!(app.tab.doc.atoms[0].element, "N");
    assert!(!app.dirty());
    assert!(app.status.contains("Reloaded"), "{}", app.status);
    assert!(!app.tab.history.can_undo());
    assert!(!app.tab.labels_dirty);
    assert!(app.tab.label_refresh.pending_key().is_some());
    assert!(before_save(&target.path, app.save_baseline()).is_ok());
}

#[test]
fn out_of_order_reload_and_foreign_tab_cannot_replace_the_front() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    storage::write_saved(&target.path, &bytes("N")).unwrap();
    notify(&mut app, &target);
    let first = app.disk_ticket().unwrap();
    let first_read = first.load();
    storage::write_saved(&target.path, &bytes("F")).unwrap();
    notify(&mut app, &target);
    let _ = app.update(Message::Disk(Event::Loaded(first, first_read)));
    assert_eq!(app.tab.doc.atoms[0].element, "O");
    let second = app.disk_ticket().unwrap();
    let _ = app.tab_action(tabs::Action::New);
    complete(&mut app, second);
    assert!(app.tab.doc.atoms.is_empty());
    let _ = app.tab_action(tabs::Action::Select(target.tab));
    let current = app.disk_ticket().unwrap();
    complete(&mut app, current);
    assert_eq!(app.tab.doc.atoms[0].element, "F");
}

#[test]
fn dirty_drawing_and_pending_save_survive_an_external_write_even_before_notification() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    storage::write_saved(&target.path, &bytes("N")).unwrap();
    assert!(
        before_save(&target.path, app.save_baseline())
            .unwrap_err()
            .contains("Save As")
    );
    assert!(before_save(&dir.path().join("copy.rsk"), app.save_baseline()).is_ok());
    notify(&mut app, &target);
    let earlier = app.disk_ticket().unwrap();
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("S", Point::new(30., 0.));
    app.changed(before);
    complete(&mut app, earlier);
    assert_eq!(app.tab.doc.atoms.len(), 2);
    let fresh = app.disk_ticket().unwrap();
    complete(&mut app, fresh);
    assert!(app.dirty());
    assert!(app.status.contains("Save As"));
    assert!(app.disk_ticket().is_none());
    let _ = app.update(Message::Undo);
    assert!(!app.dirty());
    let after_undo = app.disk_ticket().unwrap();
    app.file_io.saving = true;
    app.file_io.saving_tab = Some(app.tab.id);
    complete(&mut app, after_undo);
    assert_eq!(app.tab.doc.atoms[0].element, "O");
    assert!(app.disk_ticket().is_none());
    app.file_io.saving = false;
    let fresh = app.disk_ticket().unwrap();
    complete(&mut app, fresh);
    assert_eq!(app.tab.doc.atoms[0].element, "N");
}

#[test]
fn equivalent_rewrite_keeps_unsaved_changes_and_updates_the_save_check() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("F", Point::new(25., 0.));
    app.changed(before);
    // Whitespace across several read buffers changes the file, not the drawing.
    let mut rewritten = bytes("O");
    rewritten.resize(150_000, b' ');
    storage::write_saved(&target.path, &rewritten).unwrap();
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert!(app.dirty());
    assert_eq!(app.tab.doc.atoms.len(), 2);
    assert!(!app.watched_file().unwrap().conflict);
    assert!(before_save(&target.path, app.save_baseline()).is_ok());
    #[cfg(unix)]
    {
        let link = dir.path().join("alias.rsk");
        std::os::unix::fs::symlink(&target.path, &link).unwrap();
        storage::write_saved(&target.path, &bytes("N")).unwrap();
        assert!(before_save(&link, app.save_baseline()).is_err());
    }
}

#[test]
fn incomplete_replacement_and_active_drafts_leave_the_original_intact() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = opened(dir.path());
    std::fs::write(&target.path, b"{").unwrap();
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert!(app.status.contains("Could not reload"));
    assert_eq!(app.tab.doc.atoms[0].element, "O");
    storage::write_saved(&target.path, &bytes("N")).unwrap();
    notify(&mut app, &target);
    let ticket = app.disk_ticket().unwrap();
    let _ = app.update(Message::InlineText(inline_text::Action::Begin(
        None,
        Point::new(-180., 0.),
    )));
    let _ = app.update(Message::InlineText(inline_text::Action::ReplaceText(
        "Keep my draft".into(),
    )));
    complete(&mut app, ticket);
    assert!(app.tab.inline_text.is_some());
    assert_eq!(app.tab.doc.atoms[0].element, "O");
    assert!(app.disk_ticket().is_none());
}

#[tokio::test]
async fn directory_notifications_detect_an_atomic_rename_then_a_second_save() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, mut target) = opened(dir.path());
    for atom in ["N", "F"] {
        let stream = follow(&target);
        tokio::pin!(stream);
        // The first notice arrives only after watcher registration.
        let _ = app.update(stream.next().await.unwrap());
        let baseline = app.disk_ticket().unwrap();
        complete(&mut app, baseline);
        storage::write_saved(&target.path, &bytes(atom)).unwrap();
        let change = tokio::time::timeout(Duration::from_secs(10), stream.next())
            .await
            .expect("a native directory notification")
            .unwrap();
        let _ = app.update(change);
        let ticket = app.disk_ticket().unwrap();
        complete(&mut app, ticket);
        assert_eq!(app.tab.doc.atoms[0].element, atom);
        target = app.watched_file().unwrap().target.clone();
    }
}

#[tokio::test]
async fn reordered_json_keys_with_only_a_view_change_keep_history_and_allow_save() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = opened(dir.path());
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("C", Point::new(25., 0.));
    app.changed(before);
    let save = app.update(Message::Save);
    finish_save(&mut app, save).await;
    assert!(
        !app.error && !app.dirty() && app.tab.history.can_undo(),
        "{}",
        app.status
    );

    let target = app.watched_file().unwrap().target.clone();
    let original = std::fs::read(&target.path).unwrap();
    let original_text = std::str::from_utf8(&original).unwrap();
    assert!(original_text.find("\"version\"").unwrap() < original_text.find("\"atoms\"").unwrap());
    let mut value: serde_json::Value = serde_json::from_slice(&original).unwrap();

    for dirty in [false, true] {
        if dirty {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("F", Point::new(50., 0.));
            app.changed(before);
        }
        value.as_object_mut().unwrap().insert(
            "view".into(),
            serde_json::to_value(View {
                center: Point::new(42., -10.),
                zoom: if dirty { 3.5 } else { 2.5 },
            })
            .unwrap(),
        );
        let reordered = serde_json::to_vec(&value).unwrap();
        let text = std::str::from_utf8(&reordered).unwrap();
        assert!(text.find("\"atoms\"").unwrap() < text.find("\"version\"").unwrap());
        storage::write_saved(&target.path, &reordered).unwrap();

        // Preflight and watcher reload must both treat the rewrite as unchanged.
        assert!(before_save(&target.path, app.save_baseline()).is_ok());
        notify(&mut app, &target);
        let ticket = app.disk_ticket().unwrap();
        let update = ticket.load().unwrap();
        assert!(matches!(update, Reload::SameDrawing(_)));
        let _ = app.update(Message::Disk(Event::Loaded(ticket, Ok(update))));
        assert_eq!(app.watched_file().unwrap().target, target);
        assert!(app.tab.history.can_undo() && app.dirty() == dirty);
        assert!(!app.watched_file().unwrap().conflict);
        assert!(before_save(&target.path, app.save_baseline()).is_ok());
    }

    let save = app.update(Message::Save);
    finish_save(&mut app, save).await;
    assert!(
        !app.error && !app.dirty() && app.tab.history.can_undo(),
        "{}",
        app.status
    );
    let written = Document::from_native_file(&std::fs::read(&target.path).unwrap()).unwrap();
    assert_eq!(written.atoms.len(), 3);
    assert_eq!(written.atoms[2].element, "F");
}

#[cfg(unix)]
async fn next_changed<S: Stream<Item = Message> + Unpin>(
    stream: &mut S,
    target: &Target,
    what: &str,
) -> Message {
    let message = tokio::time::timeout(Duration::from_secs(10), stream.next())
        .await
        .expect(what)
        .unwrap();
    assert!(matches!(
        message,
        Message::Disk(Event::Changed(ref seen)) if seen == target
    ));
    message
}

#[cfg(unix)]
async fn assert_retargeted_symlink(
    opened_path: PathBuf,
    link: &Path,
    retarget_to: &Path,
    new_file: &Path,
) {
    let (mut app, _) = App::new();
    let target = open_in(&mut app, opened_path);
    let stream = follow(&target);
    tokio::pin!(stream);
    // The first notice arrives only after watcher registration.
    let initial = next_changed(&mut stream, &target, "initial registration check").await;
    let _ = app.update(initial);
    let baseline = app.disk_ticket().unwrap();
    complete(&mut app, baseline);

    // Atomically retarget the symlink and verify the replacement reloads.
    let replacement = link.with_extension("next");
    std::os::unix::fs::symlink(retarget_to, &replacement).unwrap();
    std::fs::rename(&replacement, link).unwrap();
    let retargeted = next_changed(&mut stream, &target, "retargeting notifies the watcher").await;
    let _ = app.update(retargeted);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert_eq!(app.tab.doc.atoms[0].element, "N");

    // A later edit to the new target must arrive on the same subscription.
    storage::write_saved(new_file, &bytes("F")).unwrap();
    let _ = next_changed(
        &mut stream,
        &target,
        "editing the new target notifies the same subscription",
    )
    .await;
    // Reloading N started a new file epoch; deliver the notice for the active target.
    let current = app.watched_file().unwrap().target.clone();
    assert_eq!(current.tab, target.tab);
    assert_eq!(current.path, target.path);
    assert_ne!(current.epoch, target.epoch);
    notify(&mut app, &current);
    let ticket = app.disk_ticket().unwrap();
    complete(&mut app, ticket);
    assert_eq!(app.tab.doc.atoms[0].element, "F");
}

#[cfg(unix)]
#[tokio::test]
async fn retargeted_file_and_folder_symlinks_follow_replacement_and_later_edits() {
    let dir = tempfile::tempdir().unwrap();
    let (links, project, old, new) = (
        dir.path().join("links"),
        dir.path().join("project"),
        dir.path().join("old"),
        dir.path().join("new"),
    );
    for folder in [&links, &project, &old, &new] {
        std::fs::create_dir_all(folder).unwrap();
    }

    // Linked file: absolute target retargeted to a relative target.
    let old_file = old.join("first.rsk");
    let new_file = new.join("second.rsk");
    storage::write_saved(&old_file, &bytes("O")).unwrap();
    storage::write_saved(&new_file, &bytes("N")).unwrap();
    let alias = links.join("alias.rsk");
    std::os::unix::fs::symlink(&old_file, &alias).unwrap();
    assert_retargeted_symlink(
        alias.clone(),
        &alias,
        Path::new("../new/second.rsk"),
        &new_file,
    )
    .await;

    // Linked folder: relative target retargeted to an absolute target.
    let old_drawing = old.join("drawing.rsk");
    let new_drawing = new.join("drawing.rsk");
    storage::write_saved(&old_drawing, &bytes("O")).unwrap();
    storage::write_saved(&new_drawing, &bytes("N")).unwrap();
    let current = project.join("current");
    std::os::unix::fs::symlink(Path::new("../old"), &current).unwrap();
    assert_retargeted_symlink(current.join("drawing.rsk"), &current, &new, &new_drawing).await;
}

#[tokio::test]
async fn watcher_registration_failure_warns_only_the_affected_tab_and_retries() {
    let dir = tempfile::tempdir().unwrap();
    let watched = dir.path().join("watched");
    std::fs::create_dir_all(&watched).unwrap();
    let (mut app, target) = opened(&watched);
    let other = dir.path().join("other.rsk");
    storage::write_saved(&other, &bytes("C")).unwrap();
    assert_ne!(open_in(&mut app, other).tab, target.tab);

    // Removing the watched folder makes watcher registration fail cleanly.
    std::fs::remove_dir_all(&watched).unwrap();
    let stream = follow(&target);
    tokio::pin!(stream);
    let interrupted = tokio::time::timeout(Duration::from_secs(10), stream.next())
        .await
        .expect("registration failure reports interruption")
        .unwrap();
    assert!(matches!(
        interrupted,
        Message::Disk(Event::Interrupted(ref seen)) if *seen == target
    ));

    // Warn only on the affected tab, never on another active tab.
    let warning = "File watch interrupted · Retrying automatically";
    let _ = app.update(interrupted.clone());
    assert!(!app.error && app.status != warning, "{}", app.status);
    let _ = app.tab_action(tabs::Action::Select(target.tab));
    let _ = app.update(interrupted);
    assert!(app.error && app.status == warning, "{}", app.status);

    // Completing the failed read while the folder is gone must keep the retry warning.
    let failed = app.disk_ticket().unwrap();
    let missing = failed.load();
    assert!(missing.is_err());
    let _ = app.update(Message::Disk(Event::Loaded(failed, missing)));
    assert!(app.error && app.status == warning, "{}", app.status);
    assert!(app.disk_ticket().is_none());

    // Restoring the folder with identical bytes lets automatic retry clear the warning.
    std::fs::create_dir_all(&watched).unwrap();
    storage::write_saved(&target.path, &bytes("O")).unwrap();
    let resumed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match stream.next().await.unwrap() {
                Message::Disk(Event::Interrupted(seen)) => assert_eq!(seen, target),
                other => break other,
            }
        }
    })
    .await
    .expect("watcher retries and resumes automatically");
    assert!(matches!(
        resumed,
        Message::Disk(Event::Changed(ref seen)) if *seen == target
    ));
    let _ = app.update(resumed);
    assert!(
        !app.error && app.status == "File watch resumed",
        "{}",
        app.status
    );
    let ticket = app.disk_ticket().unwrap();
    let unchanged = ticket.load().unwrap();
    assert!(matches!(unchanged, Reload::SameDrawing(_)));
    let _ = app.update(Message::Disk(Event::Loaded(ticket, Ok(unchanged))));
    assert!(
        !app.error && app.status == "File watch resumed",
        "{}",
        app.status
    );
    assert_eq!(app.watched_file().unwrap().target, target);
    assert_eq!(app.tab.doc.atoms[0].element, "O");
}
