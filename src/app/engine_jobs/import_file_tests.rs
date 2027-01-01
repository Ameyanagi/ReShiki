use super::*;
use crate::app::{
    files::Prepared,
    prompt::{Answer, Prompt},
    tabs,
};
use crate::branding::NAME;

fn ready() -> App {
    let (mut app, _) = App::new();
    app.cancel_engine_job();
    app.tab.busy = false;
    app
}

fn open(app: &mut App, name: &str, format: &'static str) -> Key {
    let path = std::path::Path::new("imports").join(name);
    let task = app.update(Message::FilePrepared(Some((
        path,
        Ok(Prepared::Import {
            format,
            contents: String::new(),
            loss: Default::default(),
        }),
    ))));
    assert!(task.units() > 0);
    app.tab.engine_job.as_ref().unwrap().key
}

fn imported(key: Key) -> Message {
    let mut document = Document::default();
    document.add_atom("O", Point::default());
    Message::EngineFinished {
        key,
        result: Box::new(Ok(Response {
            document: Some(document),
            analysis: None,
            output: None,
            engine_version: "test".into(),
            warnings: vec![],
        })),
    }
}

#[test]
fn imported_files_use_source_basenames_until_native_save_as() {
    for (name, format) in [
        ("co2.cif", "cif"),
        ("rutile.vasp", "poscar"),
        ("POSCAR", "poscar"),
        ("CONTCAR", "poscar"),
        ("urea.pdb", "pdb"),
        ("water.xyz", "xyz"),
        ("silicon.extxyz", "xyz"),
        ("日本語.CIF", "cif"),
    ] {
        let mut app = ready();
        let key = open(&mut app, name, format);
        let _ = app.update(imported(key));
        assert_eq!(app.tab.name(), name);
        assert_eq!(app.title(), format!("{name} • — {NAME}"));
        assert!(app.dirty());
        assert_eq!(
            app.drawing_save_target(false),
            (
                None,
                format!(
                    "{}.rsk",
                    std::path::Path::new(name)
                        .file_stem()
                        .unwrap()
                        .to_string_lossy()
                )
            )
        );

        // Cancelling native Save As keeps the source name without binding its path.
        assert!(app.update(Message::Save).units() > 0);
        let snapshot = Box::new(app.tab.doc.clone());
        let _ = app.update(Message::Saved(app.tab.file_epoch, snapshot, Ok(None)));
        assert!(app.tab.path.is_none());
        assert_eq!(app.tab.name(), name);
        assert!(app.dirty());

        assert!(app.update(Message::Save).units() > 0);
        let snapshot = Box::new(app.tab.doc.clone());
        let _ = app.update(Message::Saved(
            app.tab.file_epoch,
            snapshot,
            Ok(Some("converted.rsk".into())),
        ));
        assert_eq!(app.tab.untitled_name, None);
        assert_eq!(app.title(), format!("converted.rsk — {NAME}"));
        assert_eq!(
            app.drawing_save_target(false),
            (Some("converted.rsk".into()), "converted.rsk".into())
        );
        let _ = app.update(Message::New);
        assert_eq!(app.tab.name(), "Untitled");
        assert_eq!(app.title(), format!("Untitled — {NAME}"));
    }
}

#[test]
fn chemdraw_and_mol_files_open_unchanged_and_ask_once_how_to_save() {
    for (name, format, label) in [
        ("caffeine.cdxml", "cdxml", "caffeine · CDXML"),
        ("caffeine.CDX", "cdx", "caffeine · CDX"),
        ("aspirin.mol", "mol", "aspirin · MOL"),
    ] {
        let mut app = ready();
        let path = std::path::Path::new("imports").join(name);
        let key = open(&mut app, name, format);
        let _ = app.update(imported(key));
        assert_eq!(app.tab.path.as_ref(), Some(&path));
        assert_eq!(app.title(), format!("{name} — {NAME}"));
        assert_eq!(app.tab.label(), label);
        assert!(!app.dirty() && !app.tab.history.can_undo());

        // The first Save asks; Cancel leaves the question for the next one.
        let _ = app.update(Message::Save);
        assert!(matches!(app.prompt, Some(Prompt::KeepFormat(asked)) if asked == format));
        let _ = app.update(Message::Prompt(Answer::Cancel));
        assert!(app.prompt.is_none() && !app.file_io.saving);
        let _ = app.update(Message::Save);
        assert!(app.update(Message::Prompt(Answer::DontSave)).units() > 0);
        assert!(app.file_io.saving, "Keep as … writes the file in place");
        let snapshot = Box::new(app.tab.doc.clone());
        let _ = app.update(Message::Saved(
            app.tab.file_epoch,
            snapshot,
            Ok(Some(path.clone().into())),
        ));
        assert_eq!(app.tab.path.as_ref(), Some(&path));

        // The answer holds for this file.
        assert!(app.update(Message::Save).units() > 0);
        assert!(app.prompt.is_none() && app.file_io.saving);
    }
}

#[test]
fn the_format_question_is_about_the_file_its_tab_opened_and_enter_saves_as_reshiki() {
    let mut app = ready();
    let loss = reshiki::formats::ChemdrawLoss {
        schemes: 4,
        steps: 12,
        pages: 0,
        unsupported: 0,
    };
    let task = app.update(Message::FilePrepared(Some((
        std::path::Path::new("imports").join("schemes.cdxml"),
        Ok(Prepared::Import {
            format: "cdxml",
            contents: String::new(),
            loss,
        }),
    ))));
    assert!(task.units() > 0);
    let key = app.tab.engine_job.as_ref().unwrap().key;
    let _ = app.update(imported(key));
    let asked = app.tab.id;
    assert_eq!(app.tab.chemdraw_loss, loss);

    // A file opened beside it has its own answer.
    let other = open(&mut app, "caffeine.cdxml", "cdxml");
    let _ = app.update(imported(other));
    assert_eq!(app.tab.chemdraw_loss, Default::default());
    let _ = app.update(Message::Tabs(tabs::Action::Select(asked)));
    assert_eq!(app.tab.chemdraw_loss, loss);

    // Enter takes the default, Save as ReShiki, which leaves the file alone.
    let _ = app.update(Message::Save);
    assert!(matches!(app.prompt, Some(Prompt::KeepFormat("cdxml"))));
    let enter = crate::app::prompt::modal_key(
        &iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter),
        iced::keyboard::Modifiers::empty(),
    )
    .unwrap();
    assert!(app.update(enter).units() > 0);
    assert!(app.prompt.is_none() && app.file_io.saving && !app.tab.keep_format);
}

#[test]
fn a_file_opened_during_the_format_question_cancels_it() {
    let mut app = ready();
    let key = open(&mut app, "aspirin.mol", "mol");
    let _ = app.update(imported(key));
    let asked = app.tab.id;
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::new(80., 0.));
    app.changed(before);
    let _ = app.update(Message::Tabs(tabs::Action::Close(None)));
    let _ = app.update(Message::Save);
    assert!(matches!(app.prompt, Some(Prompt::KeepFormat("mol"))) && app.pending.is_some());

    // Finder opens another file in front: the answer must not save that one.
    let other = open(&mut app, "caffeine.cdxml", "cdxml");
    let _ = app.update(imported(other));
    assert_ne!(app.tab.id, asked);
    assert!(app.prompt.is_none() && app.pending.is_none());
    assert!(!app.tab.keep_format && !app.file_io.saving);
}

#[test]
fn save_as_reshiki_turns_a_chemdraw_file_into_a_drawing() {
    let mut app = ready();
    let key = open(&mut app, "caffeine.cdxml", "cdxml");
    let _ = app.update(imported(key));
    let _ = app.update(Message::Save);
    assert!(app.update(Message::Prompt(Answer::Save)).units() > 0);
    assert!(app.file_io.saving);
    let snapshot = Box::new(app.tab.doc.clone());
    let _ = app.update(Message::Saved(
        app.tab.file_epoch,
        snapshot,
        Ok(Some("caffeine.rsk".into())),
    ));
    assert_eq!(app.tab.label(), "caffeine.rsk");
    assert!(app.update(Message::Save).units() > 0);
    assert!(app.prompt.is_none());
}

#[test]
fn save_as_starts_in_the_native_panel() {
    let mut app = ready();
    let task = app.update(Message::SaveAs);
    assert!(app.prompt.is_none(), "Save as opens one native panel");
    assert!(task.units() > 0);
}

#[test]
fn save_as_keep_format_confirms_when_cdxml_fits() {
    let mut drawing = Document::default();
    drawing.add_atom("O", Point::default());
    let message = crate::app::files::keep_format_text("cdxml", Default::default(), &drawing);
    assert_eq!(message, "This drawing fits in CDXML.");
}

#[tokio::test]
async fn save_as_writes_in_the_chosen_format() {
    use iced::futures::StreamExt;
    let directory = tempfile::tempdir().unwrap();
    for extension in ["rsk", "cdxml", "cdx", "mol"] {
        let mut app = ready();
        let before = app.tab.doc.clone();
        app.tab.doc.add_atom("O", Point::default());
        app.changed(before);
        let _ = app.update(Message::SaveAs);
        assert!(app.prompt.is_none() && app.file_io.saving);
        let path = directory.path().join(format!("water.{extension}"));
        let task = app.update(Message::SaveAsPicked(
            app.tab.id,
            app.tab.file_epoch,
            Ok(Some(path.clone())),
        ));
        assert!(app.prompt.is_none() && app.file_io.saving);
        let mut stream = iced_runtime::task::into_stream(task).expect("the drawing save task");
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        assert_eq!(
            app.tab.path.as_deref(),
            Some(path.as_path()),
            "{}",
            app.status
        );
        assert!(!app.dirty(), "{extension}");
        let bytes = std::fs::read(path).unwrap();
        match extension {
            "rsk" => assert_eq!(Document::from_json(&bytes).unwrap().atoms[0].element, "O"),
            "cdxml" => assert!(String::from_utf8_lossy(&bytes).contains("<CDXML")),
            "cdx" => assert!(bytes.starts_with(b"VjCD0100")),
            "mol" => assert!(String::from_utf8_lossy(&bytes).contains("M  END")),
            _ => unreachable!(),
        }
        // The chosen format is already confirmed for later saves.
        assert!(app.update(Message::Save).units() > 0);
        assert!(app.prompt.is_none());
    }
}

#[test]
fn cancelling_the_native_save_as_keeps_the_document_open() {
    let mut app = ready();
    let original = app.tab.id;
    let _ = app.update(Message::SaveAs);
    assert!(app.file_io.saving);
    let _ = app.update(Message::SaveAsPicked(
        original,
        app.tab.file_epoch,
        Ok(None),
    ));
    assert_eq!(app.tab.id, original);
    assert!(app.tab.path.is_none() && !app.file_io.saving && app.prompt.is_none());
}

#[test]
fn opening_an_open_chemdraw_file_again_shows_its_tab() {
    let mut app = ready();
    let key = open(&mut app, "caffeine.cdxml", "cdxml");
    let _ = app.update(imported(key));
    let first = app.tab.id;
    let _ = app.update(Message::New);
    let _ = app.update(Message::FilePrepared(Some((
        std::path::Path::new("imports").join("caffeine.cdxml"),
        Ok(Prepared::Import {
            format: "cdxml",
            contents: String::new(),
            loss: Default::default(),
        }),
    ))));
    assert_eq!(app.tab.id, first);
    assert_eq!(app.strip().count(), 2);
    assert_eq!(app.status, "caffeine.cdxml is already open");
}

#[test]
fn separate_imports_keep_their_names_when_completed_in_the_background() {
    let mut app = ready();
    let first = open(&mut app, "co2.cif", "cif");
    let second = open(&mut app, "rutile.vasp", "poscar");
    assert_ne!(first.tab, second.tab);
    let _ = app.update(Message::Tab(first.tab, Box::new(imported(first))));
    let _ = app.update(imported(second));
    assert_eq!(
        app.strip().map(|tab| tab.name()).collect::<Vec<_>>(),
        ["co2.cif", "rutile.vasp"]
    );
    assert!(app.strip().all(|tab| tab.path.is_none() && app.edited(tab)));
    assert_eq!(app.title(), format!("rutile.vasp • — {NAME}"));
    let _ = app.update(Message::Tabs(tabs::Action::Select(first.tab)));
    assert_eq!(app.title(), format!("co2.cif • — {NAME}"));
    let _ = app.update(Message::New);
    assert_eq!(app.title(), format!("Untitled — {NAME}"));
    assert_eq!(
        app.strip().map(|tab| tab.name()).collect::<Vec<_>>(),
        ["co2.cif", "rutile.vasp", "Untitled"]
    );
    assert!(app.tabs.background.iter().all(|tab| tab.edited));
}

#[test]
fn unsuccessful_imports_do_not_install_a_source_name() {
    for outcome in ["cancel", "error", "stale"] {
        let mut app = ready();
        let key = open(&mut app, "co2.cif", "cif");
        match outcome {
            "cancel" => {
                let _ = app.update(Message::CancelEngine(key));
                let _ = app.update(imported(key));
            }
            "error" => {
                let _ = app.update(Message::EngineFinished {
                    key,
                    result: Box::new(Err("Could not parse this structure".into())),
                });
            }
            "stale" => {
                let before = app.tab.doc.clone();
                app.tab.doc.add_atom("N", Point::default());
                app.changed(before);
                let _ = app.update(imported(key));
            }
            _ => unreachable!(),
        }
        assert_eq!(app.tab.name(), "Untitled");
        assert!(app.tab.path.is_none());
        if outcome != "stale" {
            assert!(app.tab.reusable());
        }
    }
}

#[test]
fn imported_files_open_on_the_remembered_canvas() {
    use reshiki::canvas_theme::CanvasTheme;
    for (name, format) in [("caffeine.cdxml", "cdxml"), ("co2.cif", "cif")] {
        let mut app = ready();
        let _ = app.update(Message::CanvasTheme(CanvasTheme::Dark));
        assert!(
            app.status
                .ends_with("Dark canvas · Exports: canvas colors · Copies: transparent"),
            "{}",
            app.status
        );
        // A light drawing in front: the import still takes the remembered canvas.
        let _ = app.update(Message::CanvasTheme(CanvasTheme::Light));
        app.appearance.canvas_theme = CanvasTheme::Dark;
        let key = open(&mut app, name, format);
        let _ = app.update(imported(key));
        assert_eq!(app.tab.doc.canvas_theme, CanvasTheme::Dark, "{name}");
        if format == "cdxml" {
            assert!(!app.dirty(), "an opened ChemDraw file stays unchanged");
        }
    }
}

#[test]
fn a_failed_open_names_its_file_and_leaves_no_untitled_tab() {
    let mut app = ready();
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::default());
    app.changed(before);
    let drawing = app.tab.id;
    let key = open(&mut app, "Bio Instruments.cdx", "cdx");
    assert_ne!(key.tab, drawing);
    assert_eq!(app.strip().count(), 2);
    let _ = app.update(Message::EngineFinished {
        key,
        result: Box::new(Err("Invalid CDX: Unreadable page".into())),
    });
    assert_eq!(app.strip().count(), 1);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(
        app.status,
        "Could not open Bio Instruments.cdx: Invalid CDX: Unreadable page"
    );
    assert!(app.error);

    // An empty tab the user made stays when the file it opens fails.
    let _ = app.update(Message::New);
    let empty = app.tab.id;
    assert_ne!(empty, drawing);
    let key = open(&mut app, "Bio Instruments.cdx", "cdx");
    assert_eq!(key.tab, empty);
    let _ = app.update(Message::EngineFinished {
        key,
        result: Box::new(Err("Invalid CDX: Unreadable page".into())),
    });
    assert_eq!(app.strip().count(), 2);
    assert_eq!(app.tab.id, empty);
}
