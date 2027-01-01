use super::*;
#[test]
fn library_reload_keeps_all_saved_themes_among_unrelated_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut theme = theme_files::bundled().unwrap().remove(0);
    for index in 0..300 {
        std::fs::write(dir.path().join(format!("notes-{index}.txt")), "notes").unwrap();
        theme.id = format!("saved-{index}");
        theme_files::save(
            &dir.path().join(format!("{}.reshiki-theme", theme.id)),
            &theme,
        )
        .unwrap();
    }
    std::fs::write(dir.path().join("broken.reshiki-theme"), "not JSON").unwrap();
    let mut state = State::default();
    state.load_from(dir.path());
    assert_eq!(state.themes().len(), 300);
    for index in 0..300 {
        assert!(
            state
                .themes()
                .iter()
                .any(|t| t.id == format!("saved-{index}"))
        );
    }
}
#[test]
fn deletion_survives_reload_and_archives_all_copies_of_only_the_selected_theme() {
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let mut theme = theme_files::bundled().unwrap().remove(0);
    theme_files::save(&source.path().join("original.reshiki-theme"), &theme).unwrap();
    theme_files::save(&dir.path().join("manual-name.reshiki-theme"), &theme).unwrap();
    theme.name = "Latest saved name".into();
    theme_files::save(
        &dir.path().join(format!("{}.reshiki-theme", theme.id)),
        &theme,
    )
    .unwrap();
    let mut other = theme.clone();
    other.id = "other".into();
    theme_files::save(&dir.path().join("other.reshiki-theme"), &other).unwrap();
    std::fs::write(dir.path().join("broken.reshiki-theme"), b"not a theme").unwrap();
    let mut state = State::default();
    state.load_from(dir.path());
    assert_eq!(state.themes().len(), 2);
    assert_eq!(
        state.themes().iter().find(|t| t.id == theme.id).unwrap(),
        &theme
    );
    state.archive_from(dir.path(), &theme.id).unwrap();
    let mut reloaded = State::default();
    reloaded.load_from(dir.path());
    assert_eq!(reloaded.themes(), &[other]);
    assert!(source.path().join("original.reshiki-theme").exists());
    assert!(dir.path().join("broken.reshiki-theme").exists());
    let archive = std::fs::read_dir(dir.path().join(".deleted"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(std::fs::read_dir(archive).unwrap().count(), 2);
}
#[test]
fn importing_previews_until_saved_and_stale_dialogs_do_not_change_drawings() {
    let (mut app, _) = App::new();
    let original = app.tab.doc.clone();
    let _ = app.theme_generator_action(super::super::theme_generator::Action::Open);
    let serial = app.theme_library.serial;
    let theme = theme_files::bundled().unwrap().remove(0);
    let _ = app.theme_file_action(Action::Loaded(
        app.tab.file_epoch + 1,
        serial,
        Ok(Some(Box::new(theme.clone()))),
    ));
    assert_eq!(app.tab.doc, original);
    let _ = app.theme_file_action(Action::Loaded(
        app.tab.file_epoch,
        serial,
        Ok(Some(Box::new(theme.clone()))),
    ));
    assert_eq!(app.tab.doc, original);
    assert!(app.theme_library.themes().is_empty());
    let _ = app.theme_generator_action(super::super::theme_generator::Action::Apply);
    let themed = app.tab.doc.clone();
    assert!(themed.custom_theme.is_some());
    assert_eq!(themed.drawing_style, original.drawing_style);
    assert_eq!(themed.canvas_theme, original.canvas_theme);
    assert!(!super::super::same_drawing(&themed, &original));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, themed);
    let _ = app.update(Message::QuickDrawingStyle(
        super::super::document_styles::Choice::Journal(reshiki::document_styles::Preset::Nature),
    ));
    assert!(app.tab.doc.custom_theme.is_some());
    assert_eq!(app.tab.doc.version, 16);
    let _ = app.update(Message::ColorTheme(ColorTheme::Jmol));
    assert!(app.tab.doc.custom_theme.is_none());
}
#[test]
fn exported_theme_bytes_are_the_saved_file() {
    // The browser downloads these bytes instead of calling `save`.
    let theme = theme_files::bundled().unwrap().remove(0);
    let bytes = theme_files::to_bytes(&theme).unwrap();
    assert_eq!(serde_json::from_slice::<ThemeFile>(&bytes).unwrap(), theme);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exported.reshiki-theme");
    theme_files::save(&path, &theme).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn canvas_preference_follows_explicit_choices_not_document_history_or_opening() {
    use reshiki::canvas_theme::CanvasTheme::{Dark, Light};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let original = app.tab.doc.clone();
    let _ = app.update(Message::CanvasTheme(Dark));
    assert_eq!(app.tab.doc.canvas_theme, Dark);
    assert_eq!(app.appearance.canvas_theme, Dark);

    // A view change leaves the empty drawing untouched: New takes it over.
    let original_tab = app.tab.id;
    let _ = app.update(Message::New);
    assert_eq!(
        app.tab.id, original_tab,
        "An unchanged new drawing is reused"
    );
    assert_eq!(app.tab.doc.canvas_theme, Dark);
    assert!(!app.dirty());
    // Closing the last tab also starts with the remembered brightness.
    let _ = app.update(Message::Tabs(super::super::tabs::Action::Close(None)));
    assert_eq!(app.tab.doc.canvas_theme, Dark);
    assert!(!app.dirty());

    // Opening a light drawing keeps its canvas and does not replace the default.
    app.show_opened(original.clone(), Some("light.rsk".into()));
    assert_eq!(app.tab.doc, original);
    assert_eq!(app.appearance.canvas_theme, Dark);
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    app.changed(before);
    let source = app.tab.id;
    let _ = app.update(Message::New);
    assert_ne!(app.tab.id, source);
    assert_eq!(app.tab.doc.canvas_theme, Dark);
    assert!(!app.dirty());
    let _ = app.update(Message::Tabs(super::super::tabs::Action::Select(source)));
    assert_eq!(app.tab.doc.canvas_theme, Light);
    assert_eq!(app.appearance.canvas_theme, Dark);

    let _ = app.update(Message::CanvasTheme(Light));
    assert_eq!(
        app.appearance.canvas_theme, Light,
        "An explicit choice on an already-light file is remembered too"
    );
}

#[test]
fn view_changes_are_not_undo_steps_or_unsaved_changes() {
    use reshiki::canvas_theme::CanvasTheme::{Dark, Light};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    for message in [
        Message::CanvasTheme(Dark),
        Message::Zoom(1.5),
        Message::View(super::super::view_settings::Action::Grid),
        Message::View(super::super::view_settings::Action::Rulers(true)),
        Message::ToggleInspector,
    ] {
        let _ = app.update(message);
        assert!(!app.tab.history.can_undo() && !app.dirty());
    }
    assert!(app.tab.reusable(), "The drawing is still an untouched one");

    // Undo and Redo of an edit leave the canvas as it is now.
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    app.changed(before);
    let _ = app.update(Message::CanvasTheme(Light));
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.atoms.is_empty());
    assert_eq!(app.tab.doc.canvas_theme, Light);
    assert!(app.tab.history.can_redo(), "A view change keeps Redo");
    let _ = app.update(Message::CanvasTheme(Dark));
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.atoms.len(), 1);
    assert_eq!(app.tab.doc.canvas_theme, Dark);

    // The canvas is saved with the file.
    assert_eq!(
        reshiki::document::Document::from_native_file(&app.tab.doc.file_json().unwrap())
            .unwrap()
            .canvas_theme,
        Dark
    );
}

#[test]
fn interface_preference_remains_independent_of_remembered_canvas() {
    use crate::appearance::Mode;
    use reshiki::canvas_theme::CanvasTheme::{Dark, Light};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::Appearance(Mode::Light));
    let _ = app.update(Message::CanvasTheme(Dark));
    assert_eq!(app.appearance.mode, Mode::Light);
    assert!(!crate::appearance::is_dark(&app.theme()));
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.canvas_theme, Dark);
    assert!(!crate::appearance::is_dark(&app.theme()));
    let _ = app.update(Message::Appearance(Mode::Dark));
    let _ = app.update(Message::CanvasTheme(Light));
    assert!(crate::appearance::is_dark(&app.theme()));
    let _ = app.update(Message::Appearance(Mode::MatchCanvas));
    assert!(!crate::appearance::is_dark(&app.theme()));
    let _ = app.update(Message::CanvasTheme(Dark));
    assert!(crate::appearance::is_dark(&app.theme()));
}

#[tokio::test]
async fn recovering_a_light_draft_preserves_it_without_replacing_dark_preference() {
    use reshiki::canvas_theme::CanvasTheme::{Dark, Light};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::CanvasTheme(Dark));
    let mut recovered = reshiki::document::Document::default();
    let oxygen = recovered.add_atom("O", reshiki::document::Point::default());
    recovered.atom_mut(oxygen).unwrap().label_h = 2;
    let (_directory, draft) =
        super::super::recovery_manager::test_draft(reshiki::recovery::Snapshot {
            document: recovered.clone(),
            source: None,
            saved_at: 1,
            studio3d_json: None,
        });
    app.recovered.push(draft);
    let task = app.restore_recovered();
    super::super::recovery_manager::finish_test_task(&mut app, task).await;
    assert_eq!(app.tab.doc.canvas_theme, Light);
    assert_eq!(app.tab.doc.atoms, recovered.atoms);
    assert_eq!(app.appearance.canvas_theme, Dark);
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.canvas_theme, Dark);
    assert!(!app.dirty());
}

fn with_blue(app: &App, degrees: u16) -> reshiki::palette::Hues {
    let mut hues = reshiki::palette::Hues::of(&app.tab.doc);
    hues.set(reshiki::palette::Hue::Blue, degrees);
    hues
}

#[test]
fn edited_hues_become_one_library_theme_that_keeps_its_other_colors() {
    use reshiki::canvas_theme::CanvasTheme::{Dark, Light};
    use reshiki::palette::{Hue, Row};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let original = app.tab.doc.clone();
    assert!(app.save_edited_hues(with_blue(&app, 255)), "nothing edited");
    assert_eq!(app.tab.doc, original);
    assert!(app.theme_library.themes().is_empty());

    assert!(app.save_edited_hues(with_blue(&app, 270)));
    let first = app.theme_library.themes()[0].clone();
    assert_eq!(first.name, "Publication · custom hues");
    assert_eq!(app.tab.doc.custom_theme.as_ref().unwrap().id, first.id);
    assert_eq!(
        app.appearance.default_color_theme,
        Some(ColorThemeDefault::Library {
            id: first.id.clone(),
            name: first.name.clone(),
        })
    );

    // Colors saved since this drawing took its copy stay, and only the pair of
    // the changed hue is generated again.
    let mut newer = first.clone();
    for mode in [Light, Dark] {
        newer.set_swatch(mode, Hue::Red, Row::Strong, Some([150, 40, 60]));
        newer.set_swatch(mode, Hue::Blue, Row::Strong, Some([20, 60, 150]));
    }
    app.theme_library.persist(newer).unwrap();
    assert!(app.save_edited_hues(with_blue(&app, 240)));
    assert_eq!(app.theme_library.themes().len(), 1);
    let second = app.theme_library.themes()[0].clone();
    assert_eq!((&second.id, &second.name), (&first.id, &first.name));
    assert_eq!(second.hues.get(Hue::Blue), 240);
    for mode in [Light, Dark] {
        let swatch = |hue| second.swatch_override(mode, hue, Row::Strong);
        assert_eq!(swatch(Hue::Red), Some([150, 40, 60]));
        assert_eq!(swatch(Hue::Blue), None);
    }

    // After Undo, the hue the user went back to is the one that is saved.
    let _ = app.update(Message::Undo);
    let mut hues = with_blue(&app, 270);
    hues.set(Hue::Red, 10);
    assert!(app.save_edited_hues(hues));
    assert_eq!(app.theme_library.themes()[0].hues, hues);
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
}

#[test]
fn edited_hues_of_an_embedded_theme_do_not_touch_the_library() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let embedded = theme_files::bundled().unwrap().remove(0);
    let mut other = embedded.clone();
    other.id = "other".into();
    app.theme_library.persist(other.clone()).unwrap();
    embedded.clone().apply(&mut app.tab.doc).unwrap();
    assert!(app.save_edited_hues(with_blue(&app, 270)));
    assert_eq!(app.theme_library.themes().len(), 2);
    assert!(app.theme_library.themes().contains(&other));
    let saved = app.tab.doc.custom_theme.as_ref().unwrap();
    assert_ne!(saved.id, embedded.id);
    assert_eq!(saved.name, format!("{} 2", embedded.name));
}

#[test]
fn a_failed_hue_save_changes_nothing() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let original = app.tab.doc.clone();
    app.theme_library.fail_writes = true;
    assert!(!app.save_edited_hues(with_blue(&app, 270)));
    assert!(app.error);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    assert!(app.theme_library.themes().is_empty());
    assert!(app.appearance.default_color_theme.is_none());
    assert!(app.appearance.last_color_theme.is_none());
}

#[test]
fn an_unsaved_draft_follows_hues_saved_from_the_drawing() {
    use super::super::theme_generator::Action as Theme;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    assert!(app.save_edited_hues(with_blue(&app, 270)));
    let _ = app.theme_generator_action(Theme::Open);
    let _ = app.theme_generator_action(Theme::Name("Renamed".into()));
    let _ = app.theme_generator_action(Theme::Back);
    let hues = with_blue(&app, 240);
    assert!(app.save_edited_hues(hues));
    let _ = app.theme_generator_action(Theme::Open);
    let _ = app.theme_generator_action(Theme::Apply);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.theme_library.themes().len(), 1);
    let saved = &app.theme_library.themes()[0];
    assert_eq!((saved.name.as_str(), saved.hues), ("Renamed", hues));
}
