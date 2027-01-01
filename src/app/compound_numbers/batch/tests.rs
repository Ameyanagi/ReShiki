use super::*;
use iced::{futures::StreamExt, keyboard::key::Named};
use reshiki::document::{Document, Point};
use std::{fs, path::Path};

fn open() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    send(&mut app, Action::Open(Source::New, "8".into()));
    app
}

fn dialog(app: &App) -> &Dialog {
    app.compound_batch.0.as_ref().unwrap()
}

fn send(app: &mut App, action: Action) {
    let _ = app.compound_batch_action(action);
}

async fn run(app: &mut App, action: Action) {
    let task = app.compound_batch_action(action);
    if let Some(mut stream) = iced_runtime::task::into_stream(task) {
        while let Some(event) = stream.next().await {
            if let iced_runtime::Action::Output(Message::CompoundBatch(done)) = event {
                send(app, done);
            }
        }
    }
}

fn input(folder: &Path) -> PathBuf {
    let path = folder.join("sample.rsk");
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    fs::write(&path, doc.file_json().unwrap()).unwrap();
    path
}

fn choose(app: &mut App, parent: &Path) {
    let ticket = app
        .compound_batch
        .0
        .as_mut()
        .unwrap()
        .begin(Work::Destination);
    send(app, Action::Parent(ticket, Some(parent.to_owned())));
}

#[tokio::test]
async fn default_existing_scope_and_explicit_save_after_choosing_a_folder() {
    let root = tempfile::tempdir().unwrap();
    let path = input(root.path());
    let original = fs::read(&path).unwrap();
    let mut app = open();
    send(&mut app, Action::Drop(path.clone()));
    run(&mut app, Action::Preview).await;
    let plan = dialog(&app).plan.as_ref().unwrap();
    assert_eq!(plan.summary.drawings, 1);
    assert_eq!(plan.summary.added, 0);
    assert!(!dialog(&app).can_save());
    send(&mut app, Action::Back);
    send(&mut app, Action::IncludeUnlabeled(true));
    run(&mut app, Action::Preview).await;
    assert_eq!(dialog(&app).plan.as_ref().unwrap().summary.added, 1);
    assert!(dialog(&app).can_save());
    run(&mut app, Action::Save).await;
    assert!(dialog(&app).saved.is_none());
    choose(&mut app, root.path());
    run(&mut app, Action::Preview).await;
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    run(&mut app, Action::Save).await;
    let output = dialog(&app).saved.as_ref().unwrap().join("sample.rsk");
    let copy = Document::from_json(&fs::read(output).unwrap()).unwrap();
    assert_eq!(copy.compound_numbers[0].text, "8");
    assert_eq!(fs::read(path).unwrap(), original);
    run(&mut app, Action::Save).await;
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    send(&mut app, Action::Close);
    assert!(!app.compound_batch.open());
}

#[tokio::test]
async fn preview_and_save_reach_the_batch_dialog_after_a_tab_change() {
    async fn switch_during(app: &mut App, action: Action) {
        // Go through update so the task gets the originating tab's tag.
        let origin = app.tab.id;
        let task = app.update(Message::CompoundBatch(action));
        assert!(dialog(app).work.is_some());
        // A native file-open event can bring a different drawing forward
        // while the batch dialog is waiting for the worker.
        app.add_tab();
        let front = app.tab.id;
        assert_ne!(origin, front);
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        while let Some(event) = stream.next().await {
            if let iced_runtime::Action::Output(message) = event
                && let Message::Tab(id, inner) = &message
                && matches!(inner.as_ref(), Message::CompoundBatch(_))
            {
                assert_eq!(*id, origin);
                let _ = app.update(message);
                assert_eq!(app.tab.id, front);
                assert!(dialog(app).work.is_none());
                return;
            }
        }
        panic!("Missing batch result");
    }

    let root = tempfile::tempdir().unwrap();
    let path = input(root.path());
    let mut app = open();
    send(&mut app, Action::Drop(path));
    send(&mut app, Action::IncludeUnlabeled(true));
    switch_during(&mut app, Action::Preview).await;
    assert!(dialog(&app).can_save());
    choose(&mut app, root.path());
    switch_during(&mut app, Action::Save).await;
    let output = dialog(&app).saved.as_ref().unwrap().join("sample.rsk");
    let copy = Document::from_json(&fs::read(output).unwrap()).unwrap();
    assert_eq!(copy.compound_numbers[0].text, "8");
    assert_eq!(app.compound_labels.last.as_ref().unwrap().len(), 1);
}

#[tokio::test]
async fn only_saved_copies_extend_the_last_series_across_batches() {
    let root = tempfile::tempdir().unwrap();
    let path = input(root.path());
    let original = fs::read(&path).unwrap();
    let mut app = open();
    let prior = reshiki::compound_numbers::CompoundSeries::new(42).unwrap();
    app.compound_labels.last = Some(prior.clone());
    send(&mut app, Action::Drop(path.clone()));
    send(&mut app, Action::IncludeUnlabeled(true));
    run(&mut app, Action::Preview).await;
    assert_eq!(app.compound_labels.last.as_ref(), Some(&prior));
    choose(&mut app, root.path());
    fs::write(&path, b"changed since preview").unwrap();
    run(&mut app, Action::Save).await;
    assert!(dialog(&app).error.is_some());
    assert_eq!(app.compound_labels.last.as_ref(), Some(&prior));

    fs::write(&path, original).unwrap();
    run(&mut app, Action::Save).await;
    assert!(dialog(&app).saved.is_some());
    send(&mut app, Action::Close);
    let last = app.compound_labels.last.clone().unwrap();
    assert_eq!(last.len(), 1);

    // A new structure sorts first. The previous match must still get 8.
    let earlier = root.path().join("a.rsk");
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("F", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    fs::write(&earlier, doc.file_json().unwrap()).unwrap();
    send(&mut app, Action::Open(Source::Last(last.len()), "1".into()));
    send(&mut app, Action::Drop(earlier));
    send(&mut app, Action::Drop(path));
    send(&mut app, Action::IncludeUnlabeled(true));
    run(&mut app, Action::Preview).await;
    choose(&mut app, root.path());
    run(&mut app, Action::Save).await;
    let folder = dialog(&app).saved.as_ref().unwrap();
    for (name, label) in [("a.rsk", "9"), ("sample.rsk", "8")] {
        let copy = Document::from_json(&fs::read(folder.join(name)).unwrap()).unwrap();
        assert_eq!(copy.compound_numbers[0].text, label);
    }
    assert_eq!(app.compound_labels.last.as_ref().unwrap().len(), 2);
}

#[tokio::test]
async fn new_input_or_scope_clears_the_previous_decision() {
    let root = tempfile::tempdir().unwrap();
    let path = input(root.path());
    let mut app = open();
    send(&mut app, Action::Drop(path.clone()));
    send(&mut app, Action::IncludeUnlabeled(true));
    run(&mut app, Action::Preview).await;
    choose(&mut app, root.path());
    send(&mut app, Action::Drop(path));
    assert!(dialog(&app).can_save());
    send(&mut app, Action::Drop(root.path().join("another.rsk")));
    assert!(dialog(&app).plan.is_none());
    assert!(dialog(&app).parent.is_none());
    run(&mut app, Action::Preview).await;
    assert_eq!(dialog(&app).plan.as_ref().unwrap().summary.skipped, 1);
    send(&mut app, Action::IncludeUnlabeled(false));
    assert!(dialog(&app).plan.is_none());
    run(&mut app, Action::Save).await;
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn paging_picker_duplicates_and_late_results() {
    let mut app = open();
    let first = app.compound_batch.0.as_mut().unwrap().begin(Work::Picking);
    send(&mut app, Action::Close);
    assert!(first.load(Ordering::Relaxed));
    send(&mut app, Action::Close);
    send(&mut app, Action::Open(Source::New, "2".into()));
    let second = app.compound_batch.0.as_mut().unwrap().begin(Work::Picking);
    send(&mut app, Action::Picked(first, vec!["stale.rsk".into()]));
    assert!(dialog(&app).inputs.is_empty());
    let paths = (0..=PAGE)
        .map(|i| PathBuf::from(format!("{i}.rsk")))
        .collect();
    send(&mut app, Action::Picked(second, paths));
    send(&mut app, Action::Drop("0.rsk".into()));
    assert_eq!(dialog(&app).pages(), 2);
    send(&mut app, Action::Page(usize::MAX));
    assert_eq!(dialog(&app).page, 1);
    send(&mut app, Action::Remove("0.rsk".into()));
    assert_eq!(dialog(&app).page, 0);
    send(&mut app, Action::Preview);
    let ticket = dialog(&app).work.as_ref().unwrap().1.clone();
    send(&mut app, Action::Drop("added.rsk".into()));
    assert!(ticket.load(Ordering::Relaxed));
    send(
        &mut app,
        Action::Previewed(ticket, Err("stale error".into())),
    );
    assert!(dialog(&app).editable());
    assert!(dialog(&app).error.is_none());
    send(&mut app, Action::Clear);
    assert!(dialog(&app).inputs.is_empty());
}

#[test]
fn cancel_during_save_waits_for_the_real_result() {
    let mut app = open();
    let ticket = app.compound_batch.0.as_mut().unwrap().begin(Work::Save);
    send(&mut app, Action::Close);
    assert!(ticket.load(Ordering::Relaxed));
    assert!(!dialog(&app).editable());
    send(&mut app, Action::Drop("ignored.rsk".into()));
    assert!(dialog(&app).inputs.is_empty());
    let folder = PathBuf::from("completed");
    send(&mut app, Action::Saved(ticket, Ok(folder.clone())));
    assert_eq!(dialog(&app).saved.as_ref(), Some(&folder));
}

#[test]
fn modal_shortcuts_never_publish_files() {
    assert!(matches!(
        modal_key(&Key::Named(Named::Escape), Modifiers::empty()),
        Some(Message::CompoundBatch(Action::Close))
    ));
    assert!(modal_key(&Key::Named(Named::Enter), Modifiers::empty()).is_none());
    assert!(matches!(
        modal_key(&Key::Named(Named::Enter), Modifiers::COMMAND),
        Some(Message::CompoundBatch(Action::Preview))
    ));
}

#[tokio::test]
async fn controls_are_visible_and_default_to_existing_labels() {
    use crate::app::drawing_polish_qa::Ui;
    let mut app = open();
    let size = crate::MIN_DESKTOP_SIZE;
    let _ = app.update(Message::WindowSize(size));
    let mut ui = Ui::new(size, false).await;
    let snapshot = ui.semantics(&app);
    let find = |id: &str| snapshot.nodes.iter().find(|n| n.id == id).unwrap();
    for id in [
        "compound-label-source",
        "compound-label-start",
        "compound-batch-files",
        "compound-batch-folders",
        "compound-batch-all",
        "compound-batch-preview",
        "compound-batch-cancel",
    ] {
        let node = find(id);
        let visible = node.visible_bounds.unwrap();
        assert!(
            visible.width + 0.5 >= node.bounds.width && visible.height + 0.5 >= node.bounds.height,
            "{id}"
        );
    }
    assert_eq!(find("compound-batch-all").checked, Some(false));
    assert!(!find("compound-batch-preview").enabled);

    let root = tempfile::tempdir().unwrap();
    let path = input(root.path());
    send(&mut app, Action::Drop(path.clone()));
    send(&mut app, Action::IncludeUnlabeled(true));
    run(&mut app, Action::Preview).await;
    let value = |ui: &mut Ui, app: &App, id: &str| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|n| n.id == id)
            .unwrap()
            .value
            .unwrap()
    };
    let report = value(&mut ui, &app, "compound-batch-back");
    assert!(report.contains(path.file_name().unwrap().to_str().unwrap()));
    assert!(report.contains("+8"));
    choose(&mut app, root.path());
    run(&mut app, Action::Save).await;
    let saved = dialog(&app).saved.as_ref().unwrap();
    assert_eq!(
        value(&mut ui, &app, "compound-batch-open-folder"),
        saved.display().to_string()
    );
}

#[tokio::test]
async fn a_numbering_source_can_be_changed_without_selecting_files_again() {
    let root = tempfile::tempdir().unwrap();
    let file = input(root.path());
    let mut app = open();
    app.tab.doc = Document::from_json(&fs::read(&file).unwrap()).unwrap();
    let atoms = app.tab.doc.all_ids();
    let mut source = reshiki::compound_numbers::CompoundSeries::new(13).unwrap();
    source
        .apply(&mut app.tab.doc, SeriesScope::All, TextFormat::default())
        .unwrap();
    let selected = Source::Drawing(app.tab.id, app.tab.file_epoch, "This drawing".into());
    send(&mut app, Action::Drop(file.clone()));
    send(&mut app, Action::IncludeUnlabeled(true));
    send(&mut app, Action::Source(selected));
    run(&mut app, Action::Preview).await;
    assert!(dialog(&app).plan.as_ref().unwrap().details[0].contains("+13"));
    choose(&mut app, root.path());
    send(&mut app, Action::Back);
    send(&mut app, Action::Source(Source::New));
    send(&mut app, Action::Start("0".into()));
    run(&mut app, Action::Preview).await;
    assert!(dialog(&app).error.is_some());
    assert!(dialog(&app).parent.is_none());
    send(&mut app, Action::Start("6".into()));
    run(&mut app, Action::Preview).await;
    assert!(dialog(&app).plan.as_ref().unwrap().details[0].contains("+6"));
    assert!(dialog(&app).inputs.contains(&file));
    assert_eq!(
        reshiki::compound_numbers::label(&app.tab.doc, &atoms)
            .unwrap()
            .text,
        "13"
    );
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}
