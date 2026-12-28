use super::super::{
    Message,
    document_styles::{Action, Choice},
};
use super::*;
use reshiki::document_styles::Preset;

fn named(name: &str) -> DrawingStyle {
    let mut style = Preset::Nature.style();
    style.name = name.into();
    style
}

fn names(state: &State) -> Vec<&str> {
    state.styles().map(|style| style.name.as_str()).collect()
}

fn files(dir: &Path) -> usize {
    storage::read_dir(dir)
        .unwrap()
        .iter()
        .filter(|path| path.is_file())
        .count()
}

/// An app that keeps its styles in `dir`.
fn app(dir: &Path) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.style_library = State::load_from(dir.into(), &app.appearance);
    app
}

fn send(app: &mut App, action: Action) {
    let _ = app.update(Message::DrawingStyle(action));
}

fn choose_default(app: &mut App, name: &str) {
    let _ = app.update(Message::Settings(
        super::super::settings_page::Action::DefaultJournalPreset(Some(
            JournalPresetDefault::Custom(name.into()),
        )),
    ));
}

#[test]
fn styles_have_their_own_files_through_save_replace_rename_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("styles");
    let mut app = app(&root);
    let mut lab = named("Lab / 研究室");
    app.save_style(lab.clone()).unwrap();
    app.save_style(named("Lab  研究室")).unwrap();
    assert_eq!(files(&root), 2, "Names with the same file name stay apart");
    lab.font_size_pt = 13.;
    app.save_style(lab.clone()).unwrap();
    assert_eq!(files(&root), 2);
    assert_eq!(
        State::load_from(root.clone(), &Settings::default()).get(&lab.name),
        Some(&lab)
    );

    assert!(app.rename_style(&lab.name, "Lab  研究室").is_err());
    assert!(app.rename_style(&lab.name, &"x".repeat(200)).is_err());
    assert_eq!(app.style_library.get(&lab.name), Some(&lab));
    app.rename_style(&lab.name, "Thesis").unwrap();
    lab.name = "Thesis".into();
    assert_eq!(
        State::load_from(root.clone(), &Settings::default()).get("Thesis"),
        Some(&lab)
    );
    app.delete_style("Thesis").unwrap();
    assert_eq!(
        names(&State::load_from(root.clone(), &Settings::default())),
        ["Lab  研究室"]
    );
    let archive = storage::read_dir(&root.join(".deleted")).unwrap();
    assert_eq!(files(&archive[0]), 1, "A deleted style can be recovered");
}

#[test]
fn unreadable_and_repeated_files_are_kept_and_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("style-lab.reshiki-style");
    std::fs::write(&broken, "a newer format").unwrap();
    for file in ["a", "b"] {
        let path = dir.path().join(format!("{file}.reshiki-style"));
        document_styles::save(&path, &named("Shared")).unwrap();
    }
    let mut app = app(dir.path());
    assert_eq!(app.style_library.unreadable, 1);
    assert_eq!(names(&app.style_library), ["Shared", "Shared (b)"]);
    app.save_style(named("Lab")).unwrap();
    assert_eq!(std::fs::read(&broken).unwrap(), b"a newer format");
    assert_eq!(files(dir.path()), 4);
}

#[test]
fn a_repeated_name_stays_the_default_after_the_other_file_goes() {
    for delete in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut other = named("Shared");
        other.font_size_pt = 13.;
        let copied = dir.path().join("b.reshiki-style");
        document_styles::save(&dir.path().join("a.reshiki-style"), &named("Shared")).unwrap();
        document_styles::save(&copied, &other).unwrap();
        let bytes = std::fs::read(&copied).unwrap();
        let mut app = app(dir.path());
        choose_default(&mut app, "Shared (b)");
        if delete {
            app.delete_style("Shared").unwrap();
        } else {
            app.rename_style("Shared", "Mine").unwrap();
        }
        app.style_library = State::load_from(dir.path().into(), &app.appearance);
        app.migrate_saved_styles();
        assert_eq!(
            app.appearance.default_journal_preset,
            Some(JournalPresetDefault::Custom("Shared".into()))
        );
        let _ = app.update(Message::New);
        assert_eq!(app.tab.doc.drawing_style, other);
        assert_eq!(std::fs::read(&copied).unwrap(), bytes);
    }
}

#[test]
fn a_copied_file_with_the_same_name_does_not_replace_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let lab = named("Lab");
    app.save_style(lab.clone()).unwrap();
    choose_default(&mut app, "Lab");
    let mut other = named("Lab");
    other.font_size_pt = 13.;
    // It sorts before the saved style's own file.
    document_styles::save(&dir.path().join("a.reshiki-style"), &other).unwrap();
    for _ in 0..2 {
        app.style_library = State::load_from(dir.path().into(), &app.appearance);
        app.migrate_saved_styles();
        assert_eq!(names(&app.style_library), ["Lab", "Lab (a)"]);
        assert_eq!(
            app.appearance.default_journal_preset,
            Some(JournalPresetDefault::Custom("Lab".into()))
        );
        let _ = app.update(Message::New);
        assert_eq!(app.tab.doc.drawing_style, lab);
    }
}

#[test]
fn a_missing_default_never_becomes_another_style_of_its_name() {
    for unreadable in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app(dir.path());
        let lab = named("Lab");
        app.save_style(lab.clone()).unwrap();
        choose_default(&mut app, "Lab");
        let last = Preset::Rsc.style();
        app.appearance.last_drawing_style = Some(last.clone());
        let path = dir.path().join(app.style_library.file_name("Lab").unwrap());
        let bytes = std::fs::read(&path).unwrap();
        let mut copy = named("Lab");
        copy.font_size_pt = 13.;
        document_styles::save(&dir.path().join("a.reshiki-style"), &copy).unwrap();
        if unreadable {
            std::fs::write(&path, "damaged").unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        app.style_library = State::load_from(dir.path().into(), &app.appearance);
        app.migrate_saved_styles();
        assert_eq!(app.style_library.get("Lab"), Some(&copy));
        let settings = app.appearance.clone();
        copy.font_size_pt = 14.;
        app.save_style(copy).unwrap();
        let _ = app.update(Message::New);
        assert_eq!(app.tab.doc.drawing_style, last);
        app.rename_style("Lab", "Other").unwrap();
        app.rename_style("Other", "Lab").unwrap();
        app.delete_style("Lab").unwrap();
        assert!(app.appearance == settings, "The default stays as chosen");

        std::fs::write(&path, bytes).unwrap();
        app.style_library = State::load_from(dir.path().into(), &app.appearance);
        app.migrate_saved_styles();
        let _ = app.update(Message::New);
        assert_eq!(app.tab.doc.drawing_style, lab);
    }
}

/// As after a rename whose preferences could not be saved.
#[test]
fn the_default_follows_its_file_to_a_new_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.save_style(named("Lab")).unwrap();
    choose_default(&mut app, "Lab");
    let old = app.appearance.clone();
    app.rename_style("Lab", "Thesis").unwrap();
    app.appearance = old;
    app.style_library = State::load_from(dir.path().into(), &app.appearance);
    app.migrate_saved_styles();
    assert_eq!(
        app.appearance.default_journal_preset,
        Some(JournalPresetDefault::Custom("Thesis".into()))
    );
}

#[test]
fn a_failed_write_changes_neither_the_library_nor_the_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("styles");
    let mut app = app(&root);
    app.save_style(named("Lab")).unwrap();
    let default = Some(JournalPresetDefault::Custom("Lab".into()));
    app.appearance.default_journal_preset = default.clone();
    // A file where the folder should be refuses every write.
    std::fs::rename(&root, dir.path().join("moved")).unwrap();
    std::fs::write(&root, "").unwrap();
    assert!(app.save_style(named("Other")).is_err());
    assert!(app.rename_style("Lab", "Thesis").is_err());
    assert_eq!(names(&app.style_library), ["Lab"]);
    assert_eq!(app.appearance.default_journal_preset, default);
}

#[test]
fn legacy_styles_move_to_files_once_with_their_default() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    // An existing file has one of the names, with other settings.
    app.save_style(named("Lab")).unwrap();
    let mut lab = named("Lab");
    lab.font_size_pt = 13.;
    let nature = Preset::Nature.style();
    let mut invalid = named("Invalid");
    invalid.bond_length_pt = -1.;
    app.appearance.custom_journal_styles = vec![lab.clone(), nature.clone(), invalid.clone()];
    app.appearance.default_journal_preset = Some(JournalPresetDefault::Custom("Lab".into()));
    app.migrate_saved_styles();
    assert_eq!(app.appearance.custom_journal_styles, [invalid]);
    assert_eq!(
        app.appearance.default_journal_preset,
        Some(JournalPresetDefault::Custom("Lab (2)".into()))
    );
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style.font_size_pt, 13.);
    assert_eq!(app.style_library.get(&nature.name), Some(&nature));
    assert_eq!(files(dir.path()), 3);

    // As after a start whose preferences could not be saved.
    app.appearance.custom_journal_styles = vec![nature];
    app.migrate_saved_styles();
    assert!(app.appearance.custom_journal_styles.is_empty());
    assert_eq!(files(dir.path()), 3);
}

#[test]
fn a_failed_migration_keeps_the_style_usable_and_tries_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("styles");
    std::fs::write(&root, "").unwrap();
    let mut app = app(&root);
    let lab = named("Lab");
    let default = Some(JournalPresetDefault::Custom("Lab".into()));
    app.appearance.custom_journal_styles = vec![lab.clone()];
    app.appearance.default_journal_preset = default.clone();
    app.migrate_saved_styles();
    assert!(app.error);
    assert_eq!(
        app.appearance.custom_journal_styles,
        std::slice::from_ref(&lab)
    );
    assert_eq!(app.appearance.default_journal_preset, default);
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, lab);

    std::fs::remove_file(&root).unwrap();
    app.style_library = State::load_from(root.clone(), &app.appearance);
    app.migrate_saved_styles();
    assert!(app.appearance.custom_journal_styles.is_empty());
    assert_eq!(app.appearance.default_journal_preset, default);
    assert_eq!(
        State::load_from(root, &Settings::default()).get("Lab"),
        Some(&lab)
    );
}

#[test]
fn colliding_legacy_names_map_the_default_once_and_retries_add_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.save_style(named("Lab")).unwrap();
    let mut first = named("Lab");
    first.font_size_pt = 13.;
    let mut second = named("Lab (2)");
    second.font_size_pt = 14.;
    let legacy = vec![first, second];
    // The second round is a start after the files were written but
    // appearance.json was not.
    for _ in 0..2 {
        app.appearance.custom_journal_styles = legacy.clone();
        app.appearance.default_journal_preset = Some(JournalPresetDefault::Custom("Lab".into()));
        app.appearance.default_style_file = None;
        app.style_library = State::load_from(dir.path().into(), &app.appearance);
        app.migrate_saved_styles();
        assert_eq!(names(&app.style_library), ["Lab", "Lab (2)", "Lab (3)"]);
        assert_eq!(
            app.appearance.default_journal_preset,
            Some(JournalPresetDefault::Custom("Lab (3)".into()))
        );
        assert_eq!(app.style_library.get("Lab (2)").unwrap().font_size_pt, 14.);
        assert_eq!(app.style_library.get("Lab (3)").unwrap().font_size_pt, 13.);
        assert_eq!(files(dir.path()), 3);
    }
}

/// After the browser refuses a migration, the preferences have the styles
/// again and the files are gone.
#[test]
fn a_refused_migration_lists_the_styles_without_writing_them_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.save_style(named("Lab")).unwrap();
    let mut lab = named("Lab");
    lab.font_size_pt = 13.;
    app.appearance.custom_journal_styles = vec![lab.clone()];
    for _ in 0..2 {
        app.style_library = State::load_from(dir.path().into(), &app.appearance);
        app.list_legacy_styles();
        assert_eq!(names(&app.style_library), ["Lab", "Lab (2)"]);
        assert_eq!(files(dir.path()), 1);
    }
    // Changes to the style already in a file leave the other copy alone.
    app.delete_style("Lab").unwrap();
    assert_eq!(app.appearance.custom_journal_styles.len(), 1);
    app.rename_style("Lab (2)", "Thesis").unwrap();
    assert!(app.appearance.custom_journal_styles.is_empty());
    lab.name = "Thesis".into();
    let saved = State::load_from(dir.path().into(), &Settings::default());
    assert_eq!(names(&saved), ["Thesis"]);
    assert_eq!(saved.get("Thesis"), Some(&lab));
}

#[test]
fn delete_needs_the_name_of_the_chosen_style() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.save_style(named("A")).unwrap();
    app.save_style(named("B")).unwrap();
    send(&mut app, Action::Open);
    send(&mut app, Action::SavedStyle("A".into()));
    send(&mut app, Action::Name("B".into()));
    send(&mut app, Action::DeleteStyle);
    assert_eq!(names(&app.style_library), ["A", "B"]);
    send(&mut app, Action::Name("A".into()));
    send(&mut app, Action::DeleteStyle);
    assert_eq!(names(&app.style_library), ["B"]);
}

#[test]
fn the_manager_saves_renames_and_deletes_without_changing_the_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let atom = app
        .tab
        .doc
        .add_atom("C", reshiki::document::Point::default());
    app.tab.saved = app.tab.doc.clone();
    app.tab.selected = vec![atom];
    let drawing = app.tab.doc.clone();
    let revision = app.tab.revision;
    send(&mut app, Action::Open);
    // The drawing still has a built-in name.
    send(&mut app, Action::SaveStyle);
    assert!(app.error);
    assert!(names(&app.style_library).is_empty());
    send(&mut app, Action::Name("Lab".into()));
    send(&mut app, Action::SaveStyle);
    assert!(!app.error, "{}", app.status);
    assert!(app.style_choices().contains(&Choice::Saved("Lab".into())));
    app.appearance.default_journal_preset = Some(JournalPresetDefault::Custom("Lab".into()));

    send(&mut app, Action::Name("Nature".into()));
    send(&mut app, Action::RenameStyle);
    assert!(app.error, "Built-in names stay theirs");
    send(&mut app, Action::Name("Thesis".into()));
    send(&mut app, Action::RenameStyle);
    assert!(!app.error, "{}", app.status);
    assert_eq!(names(&app.style_library), ["Thesis"]);
    assert_eq!(
        app.appearance.default_journal_preset,
        Some(JournalPresetDefault::Custom("Thesis".into()))
    );
    send(&mut app, Action::DeleteStyle);
    assert!(names(&app.style_library).is_empty());
    assert!(app.appearance.default_journal_preset.is_none());

    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(app.tab.selected, [atom]);
    assert!(!app.dirty());
    assert!(!app.tab.history.can_undo());
}

#[test]
fn a_saved_style_applies_from_both_lists_in_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let mut lab = named("Lab");
    lab.font_size_pt = 13.;
    app.save_style(lab.clone()).unwrap();
    let atom = app
        .tab
        .doc
        .add_atom("C", reshiki::document::Point::default());
    let before = app.tab.doc.clone();
    for sidebar in [false, true] {
        app.tab.selected = vec![atom];
        if sidebar {
            send(&mut app, Action::Open);
            send(&mut app, Action::SavedStyle("Lab".into()));
            assert_eq!(app.tab.doc, before, "The sidebar previews first");
            send(&mut app, Action::Apply);
        } else {
            let _ = app.update(Message::QuickDrawingStyle(Choice::Saved("Lab".into())));
        }
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.drawing_style, lab);
        assert_eq!(app.style_choice(&lab), Choice::Saved("Lab".into()));
        assert_eq!(app.appearance.last_drawing_style.as_ref(), Some(&lab));
        assert_eq!(app.tab.selected, [atom]);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn an_imported_style_with_a_built_in_name_stays_apart_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let mut nature = Preset::Nature.style();
    nature.font_size_pt = 13.;
    app.import_default_style(nature.clone()).unwrap();
    let saved = app.style_choice(&nature);
    assert_eq!(saved, Choice::Saved(nature.name.clone()));
    assert!(saved.to_string().ends_with(" (saved)"));
    assert_eq!(
        app.style_choice(&Preset::Nature.style()),
        Choice::Journal(Preset::Nature)
    );
}

#[tokio::test]
async fn the_style_name_is_an_editable_field_for_assistive_technology() {
    use iced::advanced::{renderer::Headless, widget::operation::black_box};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::{Collect, Role, SetValue};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::default(),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    send(&mut app, Action::Open);
    let size = iced::Size::new(320., 1200.);
    let message = {
        let mut ui =
            UserInterface::build(app.drawing_style_panel(), size, Cache::new(), &mut renderer);
        let mut collect = Collect::new(iced::Rectangle::with_size(size));
        ui.operate(&renderer, &mut black_box(&mut collect));
        let snapshot = collect.snapshot();
        assert!(snapshot.duplicate_ids.is_empty());
        let field = snapshot.nodes.iter().find(|node| node.id == "style-name");
        let field = field.expect("the name field is exposed");
        assert_eq!(
            (field.role, field.name.as_str()),
            (Role::TextInput, "Style name")
        );
        assert_eq!(field.value.as_ref(), Some(&app.tab.doc.drawing_style.name));
        let mut set = SetValue::<Message>::new("style-name", "Lab".into());
        ui.operate(&renderer, &mut black_box(&mut set));
        match iced::advanced::widget::Operation::finish(&set) {
            iced::advanced::widget::operation::Outcome::Some(message) => message,
            _ => panic!("the name field accepts a value"),
        }
    };
    let _ = app.update(message);
    send(&mut app, Action::SaveStyle);
    assert_eq!(names(&app.style_library), ["Lab"]);
}
