use super::*;

fn app() -> App {
    let (app, _) = App::new();
    app
}

#[test]
fn command_comma_opens_settings_and_escape_or_the_shortcut_closes_it() {
    let comma = Key::Character(",".into());
    assert!(matches!(
        super::super::shortcuts::key_message(&comma, &comma, Modifiers::COMMAND),
        Some(Message::Settings(Action::Open(None)))
    ));
    assert_eq!(
        super::super::shortcuts::label(&Message::Settings(Action::Open(None))).as_deref(),
        Some(super::super::shortcuts::keys(Modifiers::COMMAND, ",").as_str())
    );
    for (key, modifiers) in [
        (Key::Named(Named::Escape), Modifiers::empty()),
        (comma.clone(), Modifiers::COMMAND),
    ] {
        assert!(matches!(
            modal_key(&key, modifiers),
            Some(Message::Settings(Action::Close))
        ));
    }
    assert!(modal_key(&comma, Modifiers::empty()).is_none());
    assert!(modal_key(&Key::Character("a".into()), Modifiers::COMMAND).is_none());
}

#[test]
fn opening_keeps_the_last_section_and_closes_other_overlays() {
    let mut app = app();
    app.help_open = true;
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Names))));
    assert!(app.settings.open && !app.help_open);
    assert_eq!(app.settings.section, Section::Names);
    let _ = app.update(Message::Settings(Action::Query("units".into())));
    let _ = app.update(Message::Settings(Action::Close));
    assert!(!app.settings.open);
    let _ = app.update(Message::Settings(Action::Open(None)));
    assert_eq!(app.settings.section, Section::Names);
    assert!(
        app.settings.query.is_empty(),
        "a new visit starts unfiltered"
    );
}

/// Each row changes the same preference as the control it mirrors.
#[test]
fn rows_change_the_same_preferences_as_the_existing_controls() {
    let mut app = app();
    let defaults = crate::appearance::Settings::default();
    assert!(
        Section::ALL
            .into_iter()
            .filter(|section| section.shown())
            .all(|section| !app.settings_groups(section).is_empty())
    );
    let _ = app.update(Message::Settings(Action::NewCanvas(CanvasTheme::Dark)));
    assert_eq!(app.appearance.canvas_theme, CanvasTheme::Dark);
    assert_eq!(
        app.tab.doc.canvas_theme, defaults.canvas_theme,
        "only new drawings"
    );
    let _ = app.update(Message::Settings(Action::DrawingUnit(Unit::Millimetres)));
    assert_eq!(app.appearance.drawing_style_unit, Unit::Millimetres);
    let _ = app.update(Message::Settings(Action::CopyBackground(Background::Black)));
    let _ = app.update(Message::Settings(Action::ExportBackground(
        Background::White,
    )));
    assert_eq!(app.appearance.copy_background, Background::Black);
    assert_eq!(app.appearance.export_background, Background::White);
    assert!(!app.error, "{}", app.status);
}

#[test]
fn blank_drawings_sync_tools_at_startup_new_and_last_tab_close() {
    use crate::appearance::{ColorThemeDefault, JournalPresetDefault};
    use reshiki::{canvas_theme::ColorTheme, document_styles::Preset};
    let settings = Settings {
        default_journal_preset: Some(JournalPresetDefault::Builtin(Preset::Nature)),
        default_color_theme: Some(ColorThemeDefault::Builtin(ColorTheme::Pastel)),
        ..Default::default()
    };
    let (mut app, _) = App::with_preferences(Default::default(), settings, Default::default());
    let check = |app: &App| {
        let tab = &app.tab;
        let style = Preset::Nature.style();
        assert_eq!(tab.doc.drawing_style, style);
        assert_eq!(tab.doc.color_theme, ColorTheme::Pastel);
        assert_eq!(tab.bond_drawing.length, style.bond_length_world);
        assert_eq!(tab.drawing_length_input, style.bond_length_pt.to_string());
        assert_eq!(tab.caption_format.style, style.text_style());
        assert_eq!(tab.font_size_input, style.font_size_pt.to_string());
        assert_eq!(tab.graphic_style.width_pt, style.line_width_pt);
        assert_eq!(tab.arrows.style.width_pt, style.line_width_pt);
        assert_eq!(tab.doc, tab.saved);
        assert!(tab.reusable());
        assert!(!tab.history.can_undo());
    };
    check(&app);
    let first = app.tab.id;
    let _ = app.update(Message::New);
    assert_eq!(app.tab.id, first);
    check(&app);
    let _ = app.close_active_tab();
    assert_ne!(app.tab.id, first);
    check(&app);
    app.show_opened(Document::default(), Some("original.rsk".into()));
    let opened = app.tab.id;
    let _ = app.update(Message::New);
    assert_ne!(app.tab.id, opened);
    check(&app);
    let _ = app.close_active_tab();
    assert_eq!(app.tab.id, opened);
    assert_eq!(app.tab.doc, Document::default());
}

#[test]
fn blank_drawings_remember_explicit_choices_across_restart_and_ignore_history_and_files() {
    use crate::app::document_styles::Choice;
    use reshiki::{canvas_theme::ColorTheme, document_styles::Preset};
    let mut app = app();
    assert_eq!(app.tab.doc.drawing_style, Preset::Jacs.style());
    assert_eq!(app.tab.doc.color_theme, ColorTheme::Publication);
    let _ = app.update(Message::QuickDrawingStyle(Choice::Journal(Preset::Nature)));
    let _ = app.update(Message::ColorTheme(ColorTheme::Jmol));
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.color_theme, ColorTheme::Publication);
    assert_eq!(app.tab.doc.drawing_style, Preset::Jacs.style());
    app.show_opened(Document::default(), Some("original.rsk".into()));
    let settings = serde_json::from_slice(&serde_json::to_vec(&app.appearance).unwrap()).unwrap();
    let (mut app, _) = App::with_preferences(Default::default(), settings, Default::default());
    assert_eq!(app.tab.doc.drawing_style, Preset::Nature.style());
    assert_eq!(app.tab.doc.color_theme, ColorTheme::Jmol);
    assert!(app.tab.reusable());
    let _ = app.settings_action(Action::DefaultJournalPreset(Some(
        crate::appearance::JournalPresetDefault::Builtin(Preset::Rsc),
    )));
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, Preset::Rsc.style());
    assert_eq!(app.tab.doc.color_theme, ColorTheme::Jmol);
    let _ = app.settings_action(Action::DefaultJournalPreset(None));
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, Preset::Nature.style());
}

#[test]
fn blank_drawings_keep_imports_and_remember_explicit_edits_while_defaults_are_fixed() {
    use crate::app::document_styles::Action as Style;
    use reshiki::{canvas_theme::ColorTheme, document_styles::Preset};
    let mut app = app();
    let mut style = Preset::Nature.style();
    style.name = "Lab".into();
    let _ = app.settings_action(Action::JournalStyleLoaded(Box::new(Ok(Some(
        style.clone(),
    )))));
    style.font_size_pt = 13.;
    let _ = app.settings_action(Action::JournalStyleLoaded(Box::new(Ok(Some(
        style.clone(),
    )))));
    let theme = reshiki::theme_files::bundled().unwrap().remove(0);
    let _ = app.settings_action(Action::ColorThemeLoaded(Box::new(Ok(Some(theme.clone())))));
    assert_eq!(app.tab.doc, Document::default());
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, style);
    assert_eq!(app.tab.doc.custom_theme.as_ref().unwrap().id, theme.id);
    assert!(app.tab.reusable());
    for action in [
        Style::Open,
        Style::Font("Times New Roman".into()),
        Style::Apply,
    ] {
        let _ = app.update(Message::DrawingStyle(action));
    }
    let edited = app.tab.doc.drawing_style.clone();
    assert_eq!(edited.font_family, "Times New Roman");
    let _ = app.update(Message::ColorTheme(ColorTheme::Vesta));
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, style);
    assert_eq!(app.tab.doc.custom_theme.as_ref().unwrap().id, theme.id);
    let _ = app.settings_action(Action::Restore(Section::Appearance));
    assert!(app.style_library.styles().eq([&style]));
    assert_eq!(app.theme_library.themes(), &[theme]);
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, edited);
    assert_eq!(app.tab.doc.color_theme, ColorTheme::Vesta);
    assert!(app.tab.doc.custom_theme.is_none());
    assert!(app.tab.reusable());
}

#[test]
fn blank_drawings_remember_reselected_values_after_an_error() {
    use crate::app::document_styles::Choice;
    use reshiki::{canvas_theme::ColorTheme, document_styles::Preset};
    let mut app = app();
    let opened = Document {
        drawing_style: Preset::Nature.style(),
        color_theme: ColorTheme::Pastel,
        ..Document::default()
    };
    app.show_opened(opened.clone(), Some("article.rsk".into()));
    assert!(app.appearance.last_drawing_style.is_none());
    assert!(app.appearance.last_color_theme.is_none());
    app.error = true;
    let _ = app.update(Message::QuickDrawingStyle(Choice::Journal(Preset::Nature)));
    assert!(!app.error);
    app.error = true;
    let _ = app.update(Message::ColorTheme(ColorTheme::Pastel));
    assert!(!app.error);
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, opened.drawing_style);
    assert_eq!(app.tab.doc.color_theme, opened.color_theme);
}

#[test]
fn search_filters_settings_by_name_across_sections() {
    let mut app = app();
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Appearance))));
    let count = |app: &App, query: &str| {
        let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut names = Vec::new();
        for section in Section::ALL.into_iter().filter(|section| section.shown()) {
            for (title, items) in app.settings_groups(section) {
                names.extend(
                    items
                        .iter()
                        .filter(|item| found(&words, section, title, item))
                        .map(|item| item.name),
                );
            }
        }
        names
    };
    assert_eq!(count(&app, "smart"), ["Smart guides"]);
    assert_eq!(
        count(&app, "background"),
        [
            "Copied pictures",
            "Exported files",
            "Preview",
            "Your colors"
        ]
    );
    assert_eq!(
        count(&app, "editable drawing"),
        ["Include editable drawing"]
    );
    assert!(!count(&app, "is").contains(&"Energy unit"));
    assert!(count(&app, "no such setting").is_empty());
}

#[test]
fn saved_colors_are_parsed_once_deduplicated_and_become_custom() {
    let mut app = app();
    let _ = app.update(Message::Settings(Action::AddColor));
    let _ = app.update(Message::Settings(Action::ColorInput("not a color".into())));
    let _ = app.update(Message::Settings(Action::SaveColor));
    assert_eq!(app.settings.color, Some(("not a color".into(), true)));
    assert!(app.appearance.background_colors.is_empty());
    for input in ["#1E2A44", "#F4EFE6", "30, 42, 68"] {
        let _ = app.update(Message::Settings(Action::AddColor));
        let _ = app.update(Message::Settings(Action::AddColor));
        let _ = app.update(Message::Settings(Action::ColorInput(input.into())));
        let _ = app.update(Message::Settings(Action::SaveColor));
        assert_eq!(app.settings.color, None);
    }
    assert_eq!(
        app.appearance.background_colors,
        [[30, 42, 68], [244, 239, 230]],
        "newest first, without repeats"
    );
    assert_eq!(app.appearance.custom_background, [30, 42, 68]);
    assert_eq!(app.appearance.copy_background, Background::Custom);
    let _ = app.update(Message::Settings(Action::Custom([244, 239, 230])));
    assert_eq!(app.appearance.custom_background, [244, 239, 230]);
    for value in 0..SAVED_COLORS as u8 + 2 {
        let _ = app.update(Message::Settings(Action::AddColor));
        let _ = app.update(Message::Settings(Action::ColorInput(format!(
            "{value}, {value}, {value}"
        ))));
        let _ = app.update(Message::Settings(Action::SaveColor));
    }
    assert_eq!(app.appearance.background_colors.len(), SAVED_COLORS);
}

/// Picking a saved color, as in the approved design, copies the next
/// pictures on it; the export background stays.
#[test]
fn picking_a_saved_color_copies_pictures_on_it() {
    let mut app = app();
    assert_eq!(app.copy_pictures(None).background, Paper::Transparent);
    let navy = [30, 42, 68];
    app.appearance.background_colors = vec![navy];
    let _ = app.update(Message::Settings(Action::Custom(navy)));
    assert_eq!(app.copy_pictures(None).background, Paper::Color(navy));
    assert_eq!(app.appearance.export_background, Background::Canvas);
}

/// The picker adds a palette color without touching the drawing, and closes.
#[test]
fn the_color_picker_saves_a_palette_color_without_changing_the_drawing() {
    let mut app = app();
    let drawing = app.tab.doc.clone();
    let _ = app.update(Message::Settings(Action::AddColor));
    assert!(app.settings.color.is_some());
    let _ = app.update(Message::Settings(Action::CloseColor));
    assert!(
        app.settings.color.is_none(),
        "Escape or a click outside closes it"
    );
    let _ = app.update(Message::Settings(Action::AddColor));
    let _ = app.update(Message::Settings(Action::PickColor([40, 99, 171])));
    assert!(app.settings.color.is_none());
    assert_eq!(app.appearance.background_colors, [[40, 99, 171]]);
    assert_eq!(
        app.copy_pictures(None).background,
        Paper::Color([40, 99, 171])
    );
    assert_eq!(app.tab.doc, drawing);
}

/// Settings shows a failed save of the preferences that save on their own.
#[cfg(not(feature = "desktop-lite"))]
#[test]
fn failed_update_and_assistant_saves_show_in_their_sections() {
    let mut app = app();
    assert_eq!(app.section_error(Section::Updates), None);
    assert_eq!(app.section_error(Section::Assistant), None);
    let _ = app.update(Message::Updates(super::super::updates::Action::Saved(Err(
        "disk full".into(),
    ))));
    let _ = app.update(Message::Assistant(
        super::super::assistant::Action::PreferencesSaved(Err("read-only".into())),
    ));
    assert_eq!(
        app.section_error(Section::Updates),
        (!LITE).then_some("Could not save update preferences: disk full")
    );
    assert_eq!(
        app.section_error(Section::Assistant),
        Some("Could not save assistant preferences: read-only")
    );
    let _ = app.update(Message::Assistant(
        super::super::assistant::Action::PreferencesSaved(Ok(())),
    ));
    assert_eq!(app.section_error(Section::Assistant), None);
}

/// A failed save of the other preferences shows in the section of the
/// setting, whichever control changed it, until a save works.
#[test]
fn failed_preference_saves_show_in_their_section_until_a_save_works() {
    let mut app = app();
    app.preference_saved(Section::CopyExport, "background", Err("disk full".into()));
    let shown = "Could not save the background preference: disk full";
    assert_eq!(app.section_error(Section::CopyExport), Some(shown));
    assert_eq!(app.status, shown);
    assert_eq!(app.section_error(Section::Drawing), None);
    // The Updates section keeps its own failure.
    assert_eq!(app.section_error(Section::Updates), None);
    // A control shared with the workspace saves the same file.
    let _ = app.update(Message::View(
        super::super::view_settings::Action::SmartGuides(false),
    ));
    assert_eq!(app.section_error(Section::CopyExport), None);
}

#[test]
fn copies_use_the_copy_default_unless_one_copy_picks_a_background() {
    let mut app = app();
    app.appearance.export_editable_drawing = false;
    app.appearance.copy_background = Background::Custom;
    app.appearance.custom_background = [30, 42, 68];
    let pictures = app.copy_pictures(None);
    assert_eq!(pictures.background, Paper::Color([30, 42, 68]));
    assert!(!pictures.editable);
    let once = app.copy_pictures(Some((Paper::Canvas, true)));
    assert_eq!(once.background, Paper::Canvas);
    assert!(once.editable, "one copy can include the editable drawing");
    assert!(!app.appearance.export_editable_drawing);
    assert_eq!(app.appearance.copy_background, Background::Custom);
    assert_eq!(pictures.dpi, 300);
    let _ = app.update(Message::Settings(Action::CopyDpi(Dpi::ALL[0])));
    assert_eq!(app.copy_pictures(None).dpi, 150);
}

#[test]
fn png_resolution_rows_and_the_export_tab_change_the_preferences() {
    let mut app = app();
    let _ = app.update(Message::Settings(Action::CopyDpi(Dpi::ALL[2])));
    assert_eq!(app.appearance.copy_dpi.get(), 600);
    assert_eq!(app.appearance.export_dpi.get(), 1200, "only copies");
    let _ = app.update(Message::InspectorAction(
        super::super::inspector::Action::ResolutionMenu(true),
    ));
    assert!(app.tab.inspector_ui.menu_open());
    let _ = app.update(Message::Settings(Action::ExportDpi(Dpi::ALL[1])));
    assert_eq!(app.appearance.export_dpi.get(), 300);
    assert_eq!(app.appearance.copy_dpi.get(), 600);
    assert!(
        !app.tab.inspector_ui.menu_open(),
        "a choice closes the menu"
    );
    assert!(!app.error, "{}", app.status);
}

#[test]
fn settings_only_renders_visible_preview_rows_and_matching_search_results() {
    let mut app = app();
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Appearance))));
    assert!(app.settings.rendering.is_none());
    assert!(app.settings.rendering_close_ups.is_none());
    let _ = app.update(Message::Settings(Action::Query("journal".into())));
    assert!(app.settings.rendering.is_none());
    assert!(app.settings.rendering_close_ups.is_none());
    let _ = app.update(Message::Settings(Action::Query("preview".into())));
    assert_eq!(app.settings.rendering, Some(app.preview_key()));
    assert!(app.settings.rendering_close_ups.is_none());
    let _ = app.update(Message::Settings(Action::Query("close-ups".into())));
    assert_eq!(
        app.settings.rendering_close_ups,
        Some(app.close_up_key(app.preview_key().0))
    );
}

#[test]
fn identical_preview_settings_share_pixels_and_never_show_a_different_drawing() {
    let mut app = app();
    let _ = app.update(Message::Inspector(super::super::InspectorTab::Export));
    let key = app.preview_key();
    let preview = Preview::render(&app.tab.doc, key.1).unwrap();
    assert_eq!(preview.pictures[0].id(), preview.pictures[1].id());
    let _ = app.update(Message::Settings(Action::Preview(key, Ok(preview))));
    assert!(app.current_preview().is_some());
    app.tab.file_epoch += 1;
    assert!(app.current_preview().is_none());
}

#[tokio::test]
async fn changing_one_background_keeps_the_other_thumbnail() {
    use iced::futures::StreamExt;
    let mut app = app();
    app.settings.open = true;
    app.settings.section = Section::CopyExport;
    app.appearance.copy_background = Background::Transparent;
    app.appearance.export_background = Background::Canvas;
    let key = app.preview_key();
    let initial = Preview::render(&app.tab.doc, key.1).unwrap();
    app.settings.preview = Some((key, Ok(initial)));
    // Simulate an already rendered resolution strip.
    let close_up_key = app.close_up_key(key.0);
    app.settings.close_ups = Some((close_up_key, Ok(vec![])));
    for changed in [0, 1] {
        let old = app
            .current_preview()
            .unwrap()
            .1
            .as_ref()
            .unwrap()
            .pictures
            .clone();
        if changed == 0 {
            app.appearance.copy_background = Background::White;
        } else {
            app.appearance.export_background = Background::Black;
        }
        assert_eq!(
            app.matching_pictures(app.preview_key()),
            [changed != 0, changed != 1]
        );
        let mut stream = iced_runtime::task::into_stream(app.render_png_preview()).unwrap();
        let Some(iced_runtime::Action::Output(Message::Settings(Action::Preview(key, result)))) =
            stream.next().await
        else {
            panic!("missing preview")
        };
        let shown = result.unwrap();
        assert_eq!(old[1 - changed].id(), shown.pictures[1 - changed].id());
        assert_ne!(old[changed].id(), shown.pictures[changed].id());
        assert!(stream.next().await.is_none());
        let _ = app.update(Message::Settings(Action::Preview(key, Ok(shown))));
    }
    let black = app.current_preview().unwrap().1.as_ref().unwrap().pictures[1].id();
    app.appearance.copy_background = Background::Black;
    assert_eq!(app.render_png_preview().units(), 0);
    let shown = app.current_preview().unwrap().1.as_ref().unwrap();
    assert!(shown.pictures.iter().all(|picture| picture.id() == black));
}

#[test]
fn fitted_export_preview_reuses_only_identical_pixels_and_discards_stale_renders() {
    use crate::app::{InspectorTab, inspector::FigureFormat};
    use reshiki::document::Point;

    let mut app = app();
    // At this width the box limits 600/1200 dpi, but 150 dpi has fewer pixels.
    app.tab.doc.add_atom("N", Point::default());
    app.tab.doc.add_atom("O", Point::new(350., 0.));
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    let original = app.preview_key();
    let preview = Preview::render(&app.tab.doc, original.1).unwrap();
    let id = preview.pictures[1].id();
    let _ = app.update(Message::Settings(Action::Preview(original, Ok(preview))));
    app.tab.inspector_ui.figure = FigureFormat::Png;
    for dpi in [Dpi::ALL[2], Dpi::ALL[3]] {
        app.appearance.export_dpi = dpi;
        assert_eq!(app.render_png_preview().units(), 0);
        let shown = app.current_preview().unwrap().1.as_ref().unwrap();
        assert_eq!(shown.pictures[1].id(), id);
        assert!(shown.describe(dpi).starts_with(&dpi.get().to_string()));
    }
    app.appearance.export_dpi = Dpi::ALL[0];
    assert!(app.render_png_preview().units() > 0);
    assert!(app.current_preview().is_none());
    let low = app.preview_key();
    let low_preview = Preview::render(&app.tab.doc, low.1);
    app.appearance.export_dpi = Dpi::ALL[3];
    assert_eq!(app.render_png_preview().units(), 0);
    assert!(app.settings.rendering.is_none());
    let _ = app.update(Message::Settings(Action::Preview(low, low_preview)));
    assert_eq!(
        app.current_preview().unwrap().1.as_ref().unwrap().pictures[1].id(),
        id
    );
    app.export_tab_background = Some(Background::Black);
    assert!(app.current_preview().is_none());
    assert!(app.render_png_preview().units() > 0);
    app.export_tab_background = None;
    app.tab.label_generation += 1;
    assert!(app.current_preview().is_none());
}

/// Pictures render once per drawing and choice while Settings or the Export
/// tab shows them; close-ups once per drawing, only while Settings does.
#[test]
fn close_ups_render_once_per_drawing_revision() {
    let mut app = app();
    let key = App::preview_key;
    let pictures = |app: &mut App, key: PreviewKey, doc: &Document| {
        let preview = Preview::render(doc, key.1);
        let _ = app.update(Message::Settings(Action::Preview(key, preview)));
    };
    let deliver_tiles = |app: &mut App, doc: &Document| {
        let key = app.close_up_key(app.preview_key().0);
        let _ = app.update(Message::Settings(Action::CloseUps(
            key,
            close_ups(doc, key.1),
        )));
    };
    let _ = app.update(Message::Settings(Action::Query(String::new())));
    assert_eq!(app.settings.rendering, None, "hidden: nothing renders");
    assert_eq!(app.settings.rendering_close_ups, None);
    let _ = app.update(Message::Settings(Action::Open(Some(Section::CopyExport))));
    let first = key(&app);
    assert_eq!(app.settings.rendering, Some(first));
    assert_eq!(
        app.settings.rendering_close_ups,
        Some(app.close_up_key(first.0))
    );
    let doc = app.tab.doc.clone();
    pictures(&mut app, first, &doc);
    deliver_tiles(&mut app, &doc);
    assert_eq!(app.settings.rendering, None);
    assert_eq!(app.settings.rendering_close_ups, None);
    let Some((shown, Ok(preview))) = &app.settings.preview else {
        panic!("pictures are kept");
    };
    assert_eq!(*shown, first);
    assert!(preview.sample, "an empty drawing shows the sample");
    let Some((_, Ok(tiles))) = &app.settings.close_ups else {
        panic!("close-ups are kept");
    };
    assert_eq!(tiles.len(), 4);
    // The same revision does not render again.
    let _ = app.update(Message::Settings(Action::Query("dpi".into())));
    assert_eq!(app.settings.rendering, None);

    app.tab
        .doc
        .add_atom("N", reshiki::document::Point::default());
    app.tab.revision += 1;
    let _ = app.update(Message::Settings(Action::Query(String::new())));
    let second = key(&app);
    assert_eq!(app.settings.rendering, Some(second));
    // A result for an older revision is dropped, and does not end the newer job.
    pictures(&mut app, first, &doc);
    assert_eq!(app.settings.rendering, Some(second));
    let doc = app.tab.doc.clone();
    pictures(&mut app, second, &doc);
    let Some((shown, Ok(preview))) = &app.settings.preview else {
        panic!("pictures are kept");
    };
    assert_eq!(*shown, second);
    assert!(!preview.sample);
    // The older job finishing last neither replaces the pictures nor starts
    // another render.
    pictures(&mut app, first, &Document::default());
    let Some((shown, Ok(preview))) = &app.settings.preview else {
        panic!("pictures are kept");
    };
    assert_eq!(*shown, second);
    assert!(!preview.sample);
    assert_eq!(app.settings.rendering, None);
    deliver_tiles(&mut app, &doc);
    // Labels from the chemistry engine change the drawing without a revision.
    app.tab.label_generation += 1;
    let _ = app.update(Message::Settings(Action::Query(String::new())));
    let third = key(&app);
    assert_eq!(app.settings.rendering, Some(third));
    assert_eq!(
        app.settings.rendering_close_ups,
        Some(app.close_up_key(third.0))
    );
    pictures(&mut app, third, &doc);
    deliver_tiles(&mut app, &doc);
    // Another background renders the pictures again, not the close-ups.
    let _ = app.update(Message::Settings(Action::CopyBackground(Background::White)));
    let white = key(&app);
    assert_eq!(white.0, third.0);
    assert_eq!(white.1[0], (Paper::Color([255; 3]), None));
    assert_eq!(app.settings.rendering, Some(white));
    assert_eq!(app.settings.rendering_close_ups, None);
    pictures(&mut app, white, &doc);
    // White, then Black, then White again before Black renders: the late
    // Black picture does not replace the White one.
    let _ = app.update(Message::Settings(Action::CopyBackground(Background::Black)));
    let black = key(&app);
    assert_eq!(app.settings.rendering, Some(black));
    let _ = app.update(Message::Settings(Action::CopyBackground(Background::White)));
    assert_eq!(app.settings.rendering, None);
    pictures(&mut app, black, &doc);
    assert_eq!(
        app.settings.preview.as_ref().map(|(key, _)| *key),
        Some(white)
    );
    // Black again renders anew.
    let _ = app.update(Message::Settings(Action::CopyBackground(Background::Black)));
    assert_eq!(app.settings.rendering, Some(black));
    // Results arrive while a dialog takes the keys, and end their render.
    app.tab.revision += 1;
    let _ = app.update(Message::Settings(Action::Query(String::new())));
    let fifth = key(&app);
    assert_eq!(
        app.settings.rendering_close_ups,
        Some(app.close_up_key(fifth.0))
    );
    app.updates.open = true;
    pictures(&mut app, fifth, &doc);
    deliver_tiles(&mut app, &doc);
    assert_eq!(app.settings.rendering, None);
    assert_eq!(app.settings.rendering_close_ups, None);
    assert_eq!(
        app.settings.close_ups.as_ref().map(|(key, _)| *key),
        Some(app.close_up_key(fifth.0))
    );
    app.updates.open = false;

    app.appearance.mode = crate::appearance::Mode::Dark;
    let _ = app.update(Message::Settings(Action::Query(String::new())));
    let dark_key = (fifth.0, CanvasTheme::Dark);
    assert_eq!(app.settings.rendering_close_ups, Some(dark_key));
    deliver_tiles(&mut app, &doc);
    let Some((shown, Ok(tiles))) = &app.settings.close_ups else {
        panic!("close-ups are kept");
    };
    assert_eq!(*shown, dark_key);
    let image::Handle::Rgba { pixels, .. } = &tiles[0] else {
        panic!("close-ups are pixels");
    };
    let [r, g, b] = CanvasTheme::Dark.background();
    assert_eq!(pixels[..4], [r, g, b, 255]);

    // The Export tab shows the exported picture in every format, and on PNG
    // at its resolution. It has no close-ups.
    let _ = app.update(Message::Settings(Action::Close));
    app.tab.revision += 1;
    let _ = app.update(Message::Inspector(super::super::InspectorTab::Export));
    assert_eq!(app.settings.rendering, Some(key(&app)));
    assert_eq!(app.settings.rendering_close_ups, None);
    assert_eq!(key(&app).1[1], (Paper::Canvas, None));
    let _ = app.update(Message::InspectorAction(
        super::super::inspector::Action::Figure(super::super::inspector::FigureFormat::Png),
    ));
    assert_eq!(key(&app).1[1], (Paper::Canvas, Some(1200)));
    assert_eq!(app.settings.rendering, Some(key(&app)));
    let _ = app.update(Message::InspectorAction(
        super::super::inspector::Action::ResolutionMenu(true),
    ));
    assert_eq!(app.settings.rendering_close_ups, None);
}

#[test]
fn transparent_and_canvas_previews_build_one_scene_and_match_separate_exports() {
    use reshiki::scene::SCENE_BUILDS;
    let mut doc = reshiki::rings::Preset::Benzene.document(42., false);
    doc.atoms[0].element = "O".into();
    doc.atoms[1].display.number = Some(reshiki::atom_labels::Number {
        text: "7".into(),
        offset: None,
        style: reshiki::atom_labels::number_style(),
    });
    for theme in [CanvasTheme::Light, CanvasTheme::Dark] {
        doc.canvas_theme = theme;
        for pair in [
            [(Paper::Transparent, None), (Paper::Canvas, Some(150))],
            [(Paper::Canvas, None), (Paper::Transparent, None)],
        ] {
            SCENE_BUILDS.set(0);
            let preview = Preview::render(&doc, pair).unwrap();
            assert_eq!(SCENE_BUILDS.get(), 1);
            for ((paper, dpi), picture) in pair.into_iter().zip(&preview.pictures) {
                let single = reshiki::export::png_preview(&doc, paper, (480, 280), dpi).unwrap();
                let image::Handle::Rgba {
                    width,
                    height,
                    pixels,
                    ..
                } = picture
                else {
                    panic!("expected RGBA pixels")
                };
                assert_eq!((*width, *height), single.pixels);
                assert!(pixels.as_ref() == single.rgba.as_slice());
            }
        }
    }
}

/// The pictures are the exporter's, on each background: transparent shows
/// through, a color fills the picture, and the drawing is drawn on both.
#[test]
fn pictures_show_the_drawing_on_each_background() {
    let doc = reshiki::rings::Preset::Benzene.document(42., false);
    let preview = Preview::render(
        &doc,
        [
            (Paper::Transparent, None),
            (Paper::Color([30, 42, 68]), Some(150)),
        ],
    )
    .unwrap();
    let pixels = |index: usize| match &preview.pictures[index] {
        image::Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => {
            assert!(*width <= 480 && *height <= 280);
            pixels.as_chunks::<4>().0.to_vec()
        }
        _ => panic!("pictures are pixels"),
    };
    let (clear, navy) = (pixels(0), pixels(1));
    assert_eq!(clear[0], [0; 4]);
    assert!(
        clear
            .iter()
            .any(|p| p[3] == 255 && p[..3].iter().all(|&c| c < 64)),
        "black ink"
    );
    assert_eq!(navy[0], [30, 42, 68, 255]);
    assert!(
        navy.iter().any(|p| p[..3].iter().all(|&c| c > 192)),
        "white ink"
    );
}

/// An empty drawing shows a sample on its own canvas.
#[test]
fn the_sample_keeps_the_drawings_canvas() {
    let doc = Document {
        canvas_theme: CanvasTheme::Dark,
        ..Document::default()
    };
    let preview = Preview::render(&doc, [(Paper::Canvas, None); 2]).unwrap();
    assert!(preview.sample);
    let image::Handle::Rgba { pixels, .. } = &preview.pictures[1] else {
        panic!("pictures are pixels");
    };
    let [r, g, b] = CanvasTheme::Dark.background();
    assert_eq!(pixels[..4], [r, g, b, 255]);
}

#[test]
fn close_ups_show_the_same_square_at_every_resolution_and_describe_the_whole_drawing() {
    let mut doc = Document::default();
    let carbon = doc.add_atom("C", reshiki::document::Point::default());
    let oxygen = doc.add_atom("O", reshiki::document::Point::new(42., 0.));
    doc.add_bond(carbon, oxygen, 1, "plain");
    let sides: Vec<_> = close_ups(&doc, CanvasTheme::Light)
        .unwrap()
        .iter()
        .map(|tile| match tile {
            image::Handle::Rgba { width, height, .. } => {
                assert_eq!(width, height);
                *width
            }
            _ => panic!("close-ups are pixels"),
        })
        .collect();
    assert_eq!(sides, [25, 50, 100, 200]);
    let preview = Preview::render(&doc, [(Paper::Canvas, None); 2]).unwrap();
    assert!(!preview.sample);
    let (width, height, _) = reshiki::export::png_file_size(preview.size, 1200).unwrap();
    let cm = |css: f32| css / 96. * 2.54;
    assert_eq!(
        preview.describe(Dpi::ALL[3]),
        format!(
            "1200 dpi · {:.1} × {:.1} cm · {width} × {height} px",
            cm(preview.size.0),
            cm(preview.size.1)
        )
    );
    // A 30 × 15 cm scheme is written at 600 dpi, as its label says.
    let wide = Preview {
        size: (30. / 2.54 * 96., 15. / 2.54 * 96.),
        ..preview
    };
    assert_eq!(wide.pixels(Dpi::ALL[3]), "7087 × 3544 px at 600 dpi");
    assert_eq!(
        close_ups(&Document::default(), CanvasTheme::Light)
            .unwrap()
            .len(),
        4
    );
}

/// The Export tab's Include editable drawing starts at the default each time
/// the tab opens or the default changes, and changes only its own exports.
#[test]
fn the_export_tab_overrides_the_editable_drawing_default_for_its_exports() {
    use crate::app::{InspectorTab, inspector::Action as Inspector};
    let mut app = app();
    assert!(app.appearance.export_editable_drawing);
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    assert!(app.export_editable());
    let _ = app.update(Message::InspectorAction(Inspector::ExportEditable(Some(
        false,
    ))));
    assert!(!app.export_editable());
    assert!(app.appearance.export_editable_drawing, "the default stays");
    // Restore default.
    let _ = app.update(Message::InspectorAction(Inspector::ExportEditable(None)));
    assert!(app.export_editable());
    // Other exports, and the tab opened again, follow the default.
    let _ = app.update(Message::InspectorAction(Inspector::ExportEditable(Some(
        false,
    ))));
    let _ = app.update(Message::Inspector(InspectorTab::Properties));
    assert!(app.export_editable());
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    assert!(app.export_editable());
    // A new default resets the tab's choice, in every drawing.
    let _ = app.update(Message::InspectorAction(Inspector::ExportEditable(Some(
        true,
    ))));
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("C", Default::default());
    app.changed(before);
    let _ = app.update(Message::New);
    let _ = app.update(Message::View(
        super::super::view_settings::Action::ExportEditableDrawing(false),
    ));
    let _ = app.update(Message::Tabs(super::super::tabs::Action::Cycle(true)));
    assert_eq!(app.tabs.background.len(), 1);
    assert_eq!(app.inspector_tab, InspectorTab::Export);
    assert!(!app.export_editable());
}

/// Restore defaults puts back only its own section's preferences, keeps the
/// saved colors, and has nothing to do at the defaults.
#[test]
fn restore_defaults_resets_only_its_section_and_keeps_saved_colors() {
    let mut app = app();
    for section in [
        Section::Appearance,
        Section::Drawing,
        Section::CopyExport,
        Section::Names,
    ] {
        assert!(app.at_defaults(section), "{section:?}");
    }
    let a = &mut app.appearance;
    a.copy_background = Background::White;
    a.export_background = Background::Black;
    a.export_editable_drawing = false;
    a.export_svg_live_text = true;
    a.copy_dpi = Dpi::ALL[0];
    a.export_dpi = Dpi::ALL[1];
    a.background_colors = vec![[30, 42, 68]];
    a.custom_background = [30, 42, 68];
    a.smart_guides = false;
    app.export_tab_editable = Some(true);
    assert!(!app.at_defaults(Section::CopyExport));
    let _ = app.update(Message::Settings(Action::Restore(Section::CopyExport)));
    let (a, d) = (&app.appearance, crate::appearance::Settings::default());
    assert_eq!(
        (
            a.copy_background,
            a.export_background,
            a.export_editable_drawing,
            a.export_svg_live_text,
            a.copy_dpi,
            a.export_dpi,
        ),
        (
            Background::Transparent,
            Background::Canvas,
            true,
            false,
            d.copy_dpi,
            d.export_dpi,
        )
    );
    assert_eq!((a.copy_dpi.get(), a.export_dpi.get()), (300, 1200));
    assert_eq!(a.background_colors, [[30, 42, 68]], "saved colors stay");
    assert_eq!(a.custom_background, [30, 42, 68]);
    assert!(!a.smart_guides, "other sections stay");
    assert_eq!(app.export_tab_editable, None);
    assert_eq!(app.status, "Copy & export restored to defaults");
    assert!(app.at_defaults(Section::CopyExport));
    assert!(!app.at_defaults(Section::Drawing));
    let _ = app.update(Message::Settings(Action::Restore(Section::Drawing)));
    assert!(app.appearance.smart_guides);
    assert!(app.at_defaults(Section::Drawing));
}

/// Restore defaults in Assistant and Updates puts back their own preferences.
#[test]
fn restore_defaults_resets_the_assistant_and_update_preferences() {
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    use super::super::assistant::Action as Assistant;
    use super::super::updates::Action as Updates;
    use reshiki::updates::{Channel, Preferences};
    let mut app = app();
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    {
        let _ = app.update(Message::Assistant(Assistant::Model(Some("gpt".into()))));
        let _ = app.update(Message::Assistant(Assistant::AutoApply(true)));
        assert!(!app.at_defaults(Section::Assistant));
        let _ = app.update(Message::Settings(Action::Restore(Section::Assistant)));
        let choices = app.assistant_choices();
        assert_eq!((choices.model, choices.auto_apply), (None, false));
        assert!(app.at_defaults(Section::Assistant));
    }
    let before = app.update_preferences();
    let _ = app.update(Message::Updates(Updates::Channel(Channel::Nightly)));
    let _ = app.update(Message::Updates(Updates::Automatic(false)));
    let _ = app.update(Message::Updates(Updates::Saved(Ok(()))));
    if LITE {
        assert!(!Section::Updates.shown());
        assert_eq!(app.update_preferences(), before);
        return;
    }
    assert!(!app.at_defaults(Section::Updates));
    let _ = app.update(Message::Settings(Action::Restore(Section::Updates)));
    assert_eq!(app.update_preferences(), Preferences::default());
    assert!(app.at_defaults(Section::Updates));
}

/// The real view's texts and accessible controls, popovers included.
fn rendered(
    app: &App,
    renderer: &mut iced::Renderer,
) -> (Vec<String>, Vec<reshiki::accessibility::Node>) {
    use iced::advanced::widget::{Id, Operation, operation};
    use iced_runtime::{UserInterface, user_interface::Cache};
    struct Texts(Vec<String>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, _: Rectangle, text: &str) {
            self.0.push(text.into());
        }
    }
    let size = Size::new(1280., 820.);
    let mut ui = UserInterface::build(app.view(), size, Cache::new(), renderer);
    let mut texts = Texts(Vec::new());
    ui.operate(renderer, &mut texts);
    let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
    ui.operate(renderer, &mut operation::black_box(&mut collect));
    (texts.0, collect.snapshot().nodes.clone())
}

/// Save failures show in search results too; the unknown-configuration row
/// waits for a running name; the color picker is reachable by keyboard.
#[tokio::test]
#[ignore = "Opt-in real App widget tree check"]
async fn settings_rows_show_failures_wait_for_naming_and_reach_the_picker() {
    use iced::advanced::renderer::Headless;
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let mut app = app();
    let _ = app.update(Message::Updates(super::super::updates::Action::Saved(Err(
        "disk full".into(),
    ))));
    #[cfg(not(feature = "desktop-lite"))]
    let _ = app.update(Message::Assistant(
        super::super::assistant::Action::PreferencesSaved(Err("read-only".into())),
    ));
    open(&mut app, Section::Appearance);
    for (query, shown) in [
        ("channel", "Could not save update preferences: disk full"),
        (
            "edit mode",
            "Could not save assistant preferences: read-only",
        ),
    ] {
        let _ = app.update(Message::Settings(Action::Query(query.into())));
        let (texts, _) = rendered(&app, &mut renderer);
        assert_eq!(
            texts.iter().any(|text| text == shown),
            !LITE,
            "{query}: {texts:?}"
        );
    }

    let unknown = |app: &App, renderer: &mut iced::Renderer| {
        rendered(app, renderer)
            .1
            .into_iter()
            .find(|node| node.id == "settings-unknown-stereo")
            .expect("the unknown-configuration row")
            .enabled
    };
    let mut app = self::app();
    evidence_app(&mut app);
    open(&mut app, Section::Names);
    assert!(unknown(&app, &mut renderer));
    let _ = app.update(Message::Naming(super::super::naming::Action::Generate));
    assert!(!app.naming_idle());
    assert!(!unknown(&app, &mut renderer), "waits for the running name");

    let mut app = self::app();
    open(&mut app, Section::CopyExport);
    let _ = app.update(Message::Settings(Action::AddColor));
    let (_, nodes) = rendered(&app, &mut renderer);
    for id in [COLOR, "settings-save-color"] {
        assert!(nodes.iter().any(|node| node.id == id), "missing {id}");
    }
}

/// Screen readers hear what each picture tile shows; it takes no focus.
#[tokio::test]
#[ignore = "Opt-in real App widget tree check"]
async fn picture_tiles_are_named_for_screen_readers() {
    use iced::advanced::renderer::Headless;
    use reshiki::accessibility::Role;
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let named = |app: &App, renderer: &mut iced::Renderer| {
        rendered(app, renderer)
            .1
            .into_iter()
            .filter(|node| node.role == Role::Image)
            .map(|node| (node.id, node.name, node.enabled))
            .collect::<Vec<_>>()
    };
    let mut app = app();
    evidence_app(&mut app);
    open(&mut app, Section::CopyExport);
    show_close_ups(&mut app);
    assert_eq!(
        named(&app, &mut renderer),
        [
            (
                "settings-copy-picture".into(),
                "Preview of the copied picture".into(),
                true
            ),
            (
                "settings-export-picture".into(),
                "Preview of the exported picture".into(),
                true
            ),
        ]
    );
    let _ = app.update(Message::Settings(Action::Close));
    let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
    show_close_ups(&mut app);
    assert_eq!(
        named(&app, &mut renderer),
        [(
            "export-picture".into(),
            "Preview of the exported picture".into(),
            true
        )]
    );
}

/// Restore defaults is disabled at the defaults; the Export tab offers
/// Restore default only while it differs; Copy image on names a choice that
/// is not the default.
#[tokio::test]
#[ignore = "Opt-in real App widget tree check"]
async fn restore_buttons_and_the_not_default_hint_show_only_when_they_differ() {
    use crate::app::{InspectorTab, context_menu, inspector::Action as Inspector};
    use iced::advanced::renderer::Headless;
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let node = |app: &App, renderer: &mut iced::Renderer, id: &str| {
        rendered(app, renderer)
            .1
            .into_iter()
            .find(|node| node.id == id)
    };
    let mut app = app();
    open(&mut app, Section::CopyExport);
    let restore = "settings-restore-copyexport";
    assert!(node(&app, &mut renderer, restore).is_none());
    let _ = app.update(Message::Settings(Action::CopyDpi(Dpi::ALL[0])));
    assert!(node(&app, &mut renderer, restore).unwrap().enabled);
    let _ = app.update(Message::Settings(Action::Close));

    let _ = app.update(Message::Inspector(InspectorTab::Export));
    let (texts, _) = rendered(&app, &mut renderer);
    assert!(texts.iter().any(|t| t == "Settings default: on"));
    assert!(node(&app, &mut renderer, "export-editable-restore").is_none());
    let _ = app.update(Message::InspectorAction(Inspector::ExportEditable(Some(
        false,
    ))));
    assert!(node(&app, &mut renderer, "export-editable-restore").is_some());
    // The Export button carries the tab's choice; other exports send
    // Message::Export, which follows the default.
    {
        let mut ui = iced_runtime::UserInterface::build(
            app.view(),
            iced::Size::new(1280., 820.),
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let mut activate = reshiki::accessibility::Activate::<Message>::new("export-figure");
        ui.operate(
            &renderer,
            &mut iced::advanced::widget::operation::black_box(&mut activate),
        );
        assert!(matches!(
            activate.message(),
            Some(Message::ExportFigure("pdf", false))
        ));
    }

    app.context_menu = Some(context_menu::State::new(
        iced::Point::new(36., 24.),
        context_menu::Page::Main,
    ));
    let _ = app.context_action(context_menu::Action::Page(context_menu::Page::CopyImageOn));
    let editable = |app: &App, renderer: &mut iced::Renderer| {
        rendered(app, renderer)
            .1
            .into_iter()
            .find(|node| node.name.starts_with("Editable drawing"))
            .map(|node| (node.name, node.checked))
    };
    assert_eq!(
        editable(&app, &mut renderer),
        Some(("Editable drawing".into(), Some(true)))
    );
    let _ = app.context_action(context_menu::Action::Editable);
    assert_eq!(
        editable(&app, &mut renderer),
        Some(("Editable drawing (not default)".into(), Some(false)))
    );
}

/// A selected benzene ring, with two saved colors and a navy Custom.
fn evidence_app(app: &mut App) {
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.tab.saved = app.tab.doc.clone();
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(
        app.tab.doc.all_ids(),
    )));
    app.appearance.background_colors = vec![[30, 42, 68], [244, 239, 230]];
    app.appearance.custom_background = [30, 42, 68];
}

/// Delivers the pictures and close-ups of the drawing as it is now.
fn show_close_ups(app: &mut App) {
    let key = app.preview_key();
    let preview = Preview::render(&app.tab.doc, key.1);
    let close_up = app.close_up_key(key.0);
    let tiles = close_ups(&app.tab.doc, close_up.1);
    let _ = app.update(Message::Settings(Action::Preview(key, preview)));
    let _ = app.update(Message::Settings(Action::CloseUps(close_up, tiles)));
}

fn open(app: &mut App, section: Section) {
    let _ = app.update(Message::Settings(Action::Open(Some(section))));
}

/// Opt-in screenshots of Settings, the Export tab and Copy image on, in the
/// light and dark interface. Set RESHIKI_UI_QA_SCALE=2 for 2× images.
#[tokio::test]
#[ignore = "Opt-in GPU snapshots; set RESHIKI_UI_QA_DIR and RESHIKI_DATA_DIR"]
async fn manual_settings_snapshots() {
    use iced::advanced::{renderer::Headless, widget::Tree};
    type Setup = fn(&mut App);
    let states: [(&str, Setup); 24] = [
        ("toolbar", |_| {}),
        ("settings-appearance", |app| open(app, Section::Appearance)),
        ("settings-drawing", |app| open(app, Section::Drawing)),
        ("settings-copy-export", |app| {
            app.appearance.copy_background = Background::Custom;
            open(app, Section::CopyExport);
            show_close_ups(app);
        }),
        ("settings-copy-export-transparent", |app| {
            open(app, Section::CopyExport);
            show_close_ups(app);
        }),
        ("settings-copy-export-white-black", |app| {
            app.appearance.copy_background = Background::White;
            app.appearance.export_background = Background::Black;
            open(app, Section::CopyExport);
            show_close_ups(app);
        }),
        ("settings-copy-export-add-color", |app| {
            open(app, Section::CopyExport);
            let _ = app.update(Message::Settings(Action::AddColor));
            let _ = app.update(Message::Settings(Action::ColorInput("teal".into())));
            let _ = app.update(Message::Settings(Action::SaveColor));
        }),
        ("settings-copy-export-picker", |app| {
            open(app, Section::CopyExport);
            let _ = app.update(Message::Settings(Action::AddColor));
        }),
        ("settings-names", |app| open(app, Section::Names)),
        ("settings-assistant", |app| open(app, Section::Assistant)),
        ("settings-updates", |app| open(app, Section::Updates)),
        ("settings-search", |app| {
            open(app, Section::Appearance);
            let _ = app.update(Message::Settings(Action::Query("background".into())));
        }),
        ("export-tab", |app| {
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            show_close_ups(app);
        }),
        ("export-tab-transparent", |app| {
            app.appearance.export_background = Background::Transparent;
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            show_close_ups(app);
        }),
        ("export-tab-white", |app| {
            app.appearance.export_background = Background::White;
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            show_close_ups(app);
        }),
        ("settings-png-resolution", |app| {
            app.appearance.copy_dpi = Dpi::ALL[0];
            open(app, Section::CopyExport);
            let _ = app.update(Message::Settings(Action::Query("resolution".into())));
            show_close_ups(app);
        }),
        ("settings-png-resolution-empty", |app| {
            app.tab.doc = Document::default();
            app.tab.revision += 1;
            open(app, Section::CopyExport);
            let _ = app.update(Message::Settings(Action::Query("resolution".into())));
            show_close_ups(app);
        }),
        ("export-tab-png", |app| {
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            let _ = app.update(Message::InspectorAction(
                crate::app::inspector::Action::Figure(crate::app::inspector::FigureFormat::Png),
            ));
            show_close_ups(app);
            let _ = app.update(Message::InspectorAction(
                crate::app::inspector::Action::ResolutionMenu(true),
            ));
        }),
        ("export-tab-black", |app| {
            app.appearance.export_background = Background::Black;
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            show_close_ups(app);
        }),
        ("export-tab-custom", |app| {
            app.appearance.export_background = Background::Custom;
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            show_close_ups(app);
        }),
        ("copy-image-on", |app| {
            app.context_menu = Some(crate::app::context_menu::State::new(
                iced::Point::new(36., 24.),
                crate::app::context_menu::Page::Main,
            ));
            let _ = app.context_action(crate::app::context_menu::Action::Page(
                crate::app::context_menu::Page::CopyImageOn,
            ));
        }),
        ("copy-image-on-not-default", |app| {
            app.context_menu = Some(crate::app::context_menu::State::new(
                iced::Point::new(36., 24.),
                crate::app::context_menu::Page::Main,
            ));
            let _ = app.context_action(crate::app::context_menu::Action::Page(
                crate::app::context_menu::Page::CopyImageOn,
            ));
            let _ = app.context_action(crate::app::context_menu::Action::Editable);
        }),
        ("export-tab-editable-override", |app| {
            let _ = app.update(Message::Inspector(crate::app::InspectorTab::Export));
            let _ = app.update(Message::InspectorAction(
                crate::app::inspector::Action::ExportEditable(Some(false)),
            ));
            show_close_ups(app);
        }),
        ("settings-copy-export-changed", |app| {
            app.appearance.copy_dpi = Dpi::ALL[0];
            open(app, Section::CopyExport);
            show_close_ups(app);
        }),
    ];
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let directory = std::env::var_os("RESHIKI_UI_QA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("reshiki-settings-qa"));
    std::fs::create_dir_all(&directory).unwrap();
    let size = iced::Size::new(1280., 820.);
    for (name, setup) in states {
        for (suffix, mode) in [
            ("", crate::appearance::Mode::Light),
            ("-dark", crate::appearance::Mode::Dark),
        ] {
            let mut app = app();
            app.appearance.mode = mode;
            evidence_app(&mut app);
            setup(&mut app);
            let mut tree = Tree::empty();
            for _ in 0..3 {
                let messages = crate::app::workspace::layout_snapshots::pass(
                    &app,
                    &mut renderer,
                    &mut tree,
                    size,
                    None,
                );
                if messages.is_empty() {
                    break;
                }
                for message in messages {
                    let _ = app.update(message);
                }
            }
            let output = directory.join(format!("{name}{suffix}.png"));
            let _ = crate::app::workspace::layout_snapshots::pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output),
            );
            eprintln!("{}", output.display());
        }
    }
}

#[test]
fn changing_and_resetting_energy_units_edit_two_drawings_only_on_request() {
    let mut app = app();
    app.tab.busy = false;
    let original = crate::app::clipboard::energy_profile_scheme();
    app.show_opened(original.clone(), Some("first.rsk".into()));
    app.add_tab();
    app.show_opened(original.clone(), Some("second.rsk".into()));
    assert_eq!(app.strip().count(), 2);
    let _ = app.settings_action(Action::EnergyUnit(EnergyUnit::KjPerMol));
    assert!(app.strip().all(|tab| !tab.dirty() && tab.doc == original));
    let groups = app.settings_groups(Section::Calculations);
    let detail = &groups[0]
        .1
        .iter()
        .find(|item| item.name == "Linked energy profile units")
        .unwrap()
        .detail;
    assert!(detail.contains("first.rsk (1)") && detail.contains("second.rsk (1)"));
    drop(groups);
    let _ = app.settings_action(Action::UpdateProfileUnits);
    assert!(app.strip().all(|tab| {
        tab.dirty()
            && tab
                .doc
                .graphics
                .last()
                .unwrap()
                .energy_profile
                .as_ref()
                .unwrap()
                .unit
                == EnergyUnit::KjPerMol
    }));
    let _ = app.settings_action(Action::Restore(Section::Calculations));
    assert_eq!(app.appearance.energy_unit, EnergyUnit::KcalPerMol);
    assert!(app.strip().all(|tab| {
        tab.profiles_for_energy_unit(app.appearance.energy_unit)
            .len()
            == 1
    }));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    app.select_tab(0);
    assert!(app.dirty());
    let _ = app.update(Message::Undo);
    assert!(app.strip().all(|tab| !tab.dirty() && tab.doc == original));
}

#[test]
fn energy_unit_defaults_persists_and_restores() {
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy.energy_unit, EnergyUnit::KcalPerMol);
    let mut app = app();
    let _ = app.settings_action(Action::EnergyUnit(EnergyUnit::KjPerMol));
    let saved = serde_json::to_string(&app.appearance).unwrap();
    let reopened: Settings = serde_json::from_str(&saved).unwrap();
    assert_eq!(reopened.energy_unit, EnergyUnit::KjPerMol);
    let _ = app.settings_action(Action::Restore(Section::Calculations));
    assert_eq!(app.appearance.energy_unit, EnergyUnit::KcalPerMol);
}

#[test]
fn energy_unit_formats_signed_differences_in_each_unit() {
    assert_eq!(EnergyUnit::KcalPerMol.format(27.3), "27.3 kcal/mol");
    assert_eq!(EnergyUnit::KjPerMol.format(27.3), "114.2 kJ/mol");
    assert_eq!(EnergyUnit::Ev.format(-23.0605), "−1.00 eV");
    assert!((EnergyUnit::KjPerMol.convert_kcal(1.) - 4.184).abs() < 1e-12);
}

#[test]
fn minus_twenty_five_hartree_uses_the_shared_energy_conversion_constants() {
    use reshiki::qcdata::{HARTREE_TO_EV, KCAL_PER_HARTREE};

    let kcal = -25. * KCAL_PER_HARTREE;
    assert_eq!(EnergyUnit::KcalPerMol.convert_kcal(kcal), kcal);
    assert_eq!(EnergyUnit::KjPerMol.convert_kcal(kcal), kcal * 4.184);
    assert_eq!(EnergyUnit::Ev.convert_kcal(kcal), -25. * HARTREE_TO_EV);
    assert_eq!(EnergyUnit::Ev.format(kcal), "−680.28 eV");
}

#[test]
fn ruler_units_have_their_own_setting_default_roundtrip_and_restore() {
    use crate::canvas::guides::Unit as RulerUnit;
    let legacy: Settings =
        serde_json::from_str(r#"{"mode":"light","smart_guides":false}"#).unwrap();
    assert_eq!(legacy.ruler_unit, RulerUnit::Millimetres);
    assert!(!legacy.smart_guides);
    let settings = Settings {
        ruler_unit: RulerUnit::Inches,
        ..legacy
    };
    let encoded = serde_json::to_string(&settings).unwrap();
    assert!(serde_json::from_str::<Settings>(&encoded).unwrap() == settings);
    let mut app = app();
    app.appearance = Settings::default();
    let _ = app.update(Message::View(
        super::super::view_settings::Action::RulerUnit(RulerUnit::Inches),
    ));
    assert_eq!(app.appearance.ruler_unit, RulerUnit::Inches);
    assert_eq!(app.guides.unit, RulerUnit::Inches);
    let names: Vec<_> = app
        .settings_groups(Section::Drawing)
        .into_iter()
        .flat_map(|(_, items)| items.into_iter().map(|item| item.name))
        .collect();
    assert!(names.contains(&"Ruler units"));
    assert!(names.contains(&"Drawing Style units"));
    let _ = app.settings_action(Action::Restore(Section::Drawing));
    assert_eq!(app.guides.unit, RulerUnit::Millimetres);
    assert_eq!(app.appearance.ruler_unit, RulerUnit::Millimetres);
}

#[test]
fn reloaded_ruler_units_replace_an_unsaved_browser_choice_and_cached_input() {
    use crate::canvas::guides::Unit as RulerUnit;
    let mut app = app();
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::{Annotation, Arrow, Document, Point},
    };
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        1,
        Point::default(),
        Point::new(160., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    let before = doc.clone();
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 2,
        position: Point::new(20., -40.),
        text: "EtOH, rt".into(),
        format: Default::default(),
    });
    let _ = reshiki::transaction::reconcile(&mut doc, before).unwrap();
    doc.arrow_labels.first_mut().unwrap().gap = Some(42.);
    app.tab.doc = doc.clone();
    app.set_selection(vec![2]);
    app.appearance.ruler_unit = RulerUnit::Inches;
    app.sync_ruler_unit();
    let inches = app.tab.arrow_label_gap_input.clone();
    // Browser storage reloads the saved preferences after a failed write.
    app.appearance = Settings::default();
    app.sync_ruler_unit();
    assert_eq!(app.guides.unit, RulerUnit::Millimetres);
    assert_ne!(app.tab.arrow_label_gap_input, inches);
    assert_eq!(app.tab.doc, doc);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn export_panel_background_defaults_and_explicit_swatch_keep_settings_independent() {
    use crate::app::{InspectorTab, inspector::Action as Inspector};
    let mut app = app();
    app.appearance.copy_background = Background::Transparent;
    app.appearance.export_background = Background::White;
    let defaults = app.appearance.clone();
    let drawing = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    assert_eq!(app.export_tab_background, None);
    assert_eq!(app.office_copy_pictures().background, Paper::Transparent);
    assert_eq!(app.export_picture_background(), Background::White);
    assert_eq!(
        app.preview_key().1,
        [(Paper::Color([255; 3]), None); 2],
        "the Export inspector only shows the exported picture"
    );
    let _ = app.update(Message::InspectorAction(Inspector::ExportBackground(Some(
        Background::Black,
    ))));
    assert_eq!(app.office_copy_pictures().background, Paper::Color([0; 3]));
    assert_eq!(app.export_picture_background(), Background::Black);
    assert_eq!(app.preview_key().1, [(Paper::Color([0; 3]), None); 2]);
    // Ordinary Copy and Copy Image retain the Copy Settings default.
    assert_eq!(app.copy_pictures(None).background, Paper::Transparent);
    assert!(app.appearance == defaults);
    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Settings(Action::Open(Some(Section::CopyExport))));
    assert_eq!(
        app.preview_key().1,
        [(Paper::Transparent, None), (Paper::Color([255; 3]), None)]
    );
    let _ = app.update(Message::Settings(Action::Close));
    assert_eq!(app.preview_key().1, [(Paper::Color([0; 3]), None); 2]);
    let _ = app.update(Message::InspectorAction(Inspector::ExportBackground(None)));
    assert_eq!(app.office_copy_pictures().background, Paper::Transparent);
    assert_eq!(app.export_picture_background(), Background::White);
}

#[test]
fn export_panel_overrides_reset_together_on_reopen_or_restored_defaults() {
    use crate::app::{InspectorTab, inspector::Action as Inspector};
    let mut app = app();
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    let choose = |app: &mut App| {
        let _ = app.update(Message::InspectorAction(Inspector::ExportBackground(Some(
            Background::Black,
        ))));
        let _ = app.update(Message::InspectorAction(Inspector::ExportEditable(Some(
            false,
        ))));
    };
    choose(&mut app);
    let _ = app.update(Message::Inspector(InspectorTab::Properties));
    let _ = app.update(Message::Inspector(InspectorTab::Export));
    assert_eq!(app.export_tab_background, None);
    assert_eq!(app.export_tab_editable, None);
    choose(&mut app);
    let _ = app.update(Message::ToggleInspector);
    assert_eq!(app.export_tab_background, None);
    assert_eq!(app.export_tab_editable, None);
    choose(&mut app);
    let _ = app.update(Message::Settings(Action::Restore(Section::CopyExport)));
    assert_eq!(app.export_tab_background, None);
    assert_eq!(app.export_tab_editable, None);
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop-lite")))]
#[test]
fn mlip_settings_groups_are_searchable_confirm_default_removal_and_preserve_models_on_restore() {
    use crate::app::mlip::Action as MlipAction;
    use crate::appearance::{MlipDevicePref, MlipLocalModel};

    let mut app = app();
    assert_eq!(
        app.settings_groups(Section::Calculations).len(),
        4,
        "Energy unit + Models + Compute + Electronic properties"
    );

    // Settings search matches each individual MLIP setting cleanly.
    for (query, expected_item) in [
        ("gpu", "Compute device"),
        ("low-memory", "Low-memory gradients"),
        ("orbitals", "Orbitals, ESP & bond orders from xTB"),
        ("orbmol", "Default model"),
        ("orb-v3", "Default model"),
        #[cfg(any(feature = "xtb", feature = "mlip"))]
        ("pet-oam-l", "Default model"),
    ] {
        let words = vec![query.to_owned()];
        let mut matches = Vec::new();
        for (title, items) in app.settings_groups(Section::Calculations) {
            for item in items {
                if found(&words, Section::Calculations, title, &item) {
                    matches.push(item.name);
                }
            }
        }
        assert!(
            matches.contains(&expected_item),
            "query `{query}` did not match `{expected_item}`: {matches:?}"
        );
    }

    // Adding a local checkpoint matching a catalog ID does NOT delete the file on Remove,
    // and RequestRemove requires confirmation while it is the active default.
    let tmp = tempfile::NamedTempFile::new().expect("temp model");
    let path = tmp.path().to_string_lossy().into_owned();
    let _ = app.settings_action(Action::Mlip(MlipAction::LocalValidated(Ok(
        MlipLocalModel {
            id: "orbmol-v2-fp16".into(),
            name: "OrbMol-v2 (FP16)".into(),
            path: path.clone(),
            from_catalog: false,
            sha256: None,
            charge_spin_aware: true,
            compact_fp16: true,
            file_bytes: 52_000_000,
        },
    ))));
    assert_eq!(
        app.appearance.mlip.default_model.as_deref(),
        Some("orbmol-v2-fp16")
    );
    assert!(app.at_defaults(Section::Calculations));

    // Requesting removal of the active default opens inline confirmation.
    let _ = app.settings_action(Action::Mlip(MlipAction::RequestRemove(
        "orbmol-v2-fp16".into(),
    )));
    assert_eq!(
        app.settings.mlip.confirm_remove.as_deref(),
        Some("orbmol-v2-fp16")
    );
    assert_eq!(app.appearance.mlip.models.len(), 1);

    // Changing a compute setting enables Restore defaults and clears confirmation;
    // Restore resets compute settings while keeping installed models.
    let _ = app.settings_action(Action::Mlip(MlipAction::Device(MlipDevicePref::Cpu)));
    assert!(app.settings.mlip.confirm_remove.is_none());
    assert!(!app.at_defaults(Section::Calculations));
    let _ = app.settings_action(Action::Restore(Section::Calculations));
    assert_eq!(app.appearance.mlip.device, MlipDevicePref::Auto);
    assert_eq!(app.appearance.mlip.models.len(), 1);
    assert!(app.status.contains("downloaded models kept"));

    // Confirming removal unlinks the local model without deleting the user's file on disk.
    let _ = app.settings_action(Action::Mlip(MlipAction::Remove("orbmol-v2-fp16".into())));
    assert!(app.appearance.mlip.models.is_empty());
    assert!(std::path::Path::new(&path).is_file());
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
#[ignore = "Opt-in MLIP Settings GPU snapshots; set RESHIKI_UI_QA_DIR"]
async fn manual_mlip_settings_snapshots() {
    use crate::app::mlip::{Action as MlipAction, ActiveDownload};
    use crate::appearance::MlipLocalModel;
    use iced_runtime::core::renderer::Headless;
    use iced_runtime::core::widget::Tree;
    use std::sync::{Arc, atomic::AtomicBool};

    let tmp_weights = tempfile::Builder::new()
        .prefix("orbmol-v2-fp16-")
        .suffix(".safetensors")
        .tempfile()
        .expect("temp safetensors");
    let model_path = tmp_weights.path().to_string_lossy().into_owned();

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let directory = std::env::var_os("RESHIKI_UI_QA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("reshiki-mlip-settings-qa"));
    std::fs::create_dir_all(&directory).unwrap();
    let size = iced::Size::new(1280., 920.);

    type StateSetup = (&'static str, Box<dyn Fn(&mut App)>);
    let states: Vec<StateSetup> = vec![
        (
            "mlip-settings-empty",
            Box::new(|app: &mut App| {
                app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                open(app, Section::Calculations);
            }),
        ),
        (
            "mlip-settings-ready",
            Box::new({
                let path = model_path.clone();
                move |app: &mut App| {
                    app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                    let _ = app.settings_action(Action::Mlip(MlipAction::LocalValidated(Ok(
                        MlipLocalModel {
                            id: "orbmol-v2-fp16".into(),
                            name: "OrbMol-v2 (FP16)".into(),
                            path: path.clone(),
                            from_catalog: false,
                            sha256: Some("8a4f91c2deadbeef".into()),
                            charge_spin_aware: true,
                            compact_fp16: true,
                            file_bytes: 52_400_000,
                        },
                    ))));
                    open(app, Section::Calculations);
                }
            }),
        ),
        (
            "mlip-settings-downloading",
            Box::new(|app: &mut App| {
                app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                app.settings.mlip.download = Some(ActiveDownload {
                    id: "orbmol-v2-fp16".into(),
                    received: 24_300_000,
                    total: 52_400_000,
                    cancel: Arc::new(AtomicBool::new(false)),
                    handle: None,
                });
                open(app, Section::Calculations);
            }),
        ),
        (
            "mlip-settings-compute-search",
            Box::new(|app: &mut App| {
                app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                open(app, Section::Calculations);
                let _ = app.settings_action(Action::Query("Compute".into()));
            }),
        ),
        (
            "mlip-settings-electronic-search",
            Box::new(|app: &mut App| {
                app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                open(app, Section::Calculations);
                let _ = app.settings_action(Action::Query("xTB".into()));
            }),
        ),
        (
            "predict-calculations-mlip",
            Box::new({
                let path = model_path.clone();
                move |app: &mut App| {
                    app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                    let _ = app.settings_action(Action::Mlip(MlipAction::LocalValidated(Ok(
                        MlipLocalModel {
                            id: "orbmol-v2-fp16".into(),
                            name: "OrbMol-v2 (FP16)".into(),
                            path: path.clone(),
                            from_catalog: true,
                            sha256: Some("8a4f91c2deadbeef".into()),
                            charge_spin_aware: true,
                            compact_fp16: true,
                            file_bytes: 52_400_000,
                        },
                    ))));
                    let _ = app.update(Message::Xtb(crate::app::xtb::Action::Method(
                        reshiki::qcdata::XtbMethod::Mlip,
                    )));
                    let _ = app.update(Message::Xtb(crate::app::xtb::Action::Page(
                        crate::app::xtb::Page::Xtb,
                    )));
                    app.inspector_open = true;
                    app.inspector_tab = crate::app::InspectorTab::Predict;
                }
            }),
        ),
        (
            "predict-reaction-mlip",
            Box::new({
                let path = model_path.clone();
                move |app: &mut App| {
                    use reshiki::arrows::{ArrowStyle, Preset};
                    use reshiki::document::{Arrow, Point};
                    use reshiki::reactions::{Participant, Reaction};
                    app.settings.mlip.hardware = Some("Apple M4 · Metal (MPS) · iGPU".into());
                    let _ = app.settings_action(Action::Mlip(MlipAction::LocalValidated(Ok(
                        MlipLocalModel {
                            id: "orbmol-v2-fp16".into(),
                            name: "OrbMol-v2 (FP16)".into(),
                            path: path.clone(),
                            from_catalog: true,
                            sha256: Some("8a4f91c2deadbeef".into()),
                            charge_spin_aware: true,
                            compact_fp16: true,
                            file_bytes: 52_400_000,
                        },
                    ))));
                    let doc = &mut app.tab.doc;
                    doc.atoms.clear();
                    doc.bonds.clear();
                    doc.arrows.clear();
                    doc.reactions.clear();
                    let r1 = doc.add_atom("C", Point::new(-180., 10.));
                    let r2 = doc.add_atom("C", Point::new(-148., -8.));
                    let r3 = doc.add_atom("O", Point::new(-116., 10.));
                    let r4 = doc.add_atom("C", Point::new(-84., -8.));
                    let r5 = doc.add_atom("C", Point::new(-52., 10.));
                    let r6 = doc.add_atom("C", Point::new(-20., -8.));
                    doc.add_bond(r1, r2, 2, "plain");
                    doc.add_bond(r2, r3, 1, "plain");
                    doc.add_bond(r3, r4, 1, "plain");
                    doc.add_bond(r4, r5, 1, "plain");
                    doc.add_bond(r5, r6, 2, "plain");
                    let arrow_id = doc.next_id();
                    doc.arrows.push(Arrow::new(
                        arrow_id,
                        Point::new(15., 2.),
                        Point::new(95., 2.),
                        Preset::Forward,
                        ArrowStyle::preset(Preset::Forward),
                    ));
                    let p1 = doc.add_atom("O", Point::new(130., -8.));
                    let p2 = doc.add_atom("C", Point::new(162., 10.));
                    let p3 = doc.add_atom("C", Point::new(194., -8.));
                    let p4 = doc.add_atom("C", Point::new(226., 10.));
                    let p5 = doc.add_atom("C", Point::new(258., -8.));
                    let p6 = doc.add_atom("C", Point::new(290., 10.));
                    doc.add_bond(p1, p2, 2, "plain");
                    doc.add_bond(p2, p3, 1, "plain");
                    doc.add_bond(p3, p4, 1, "plain");
                    doc.add_bond(p4, p5, 1, "plain");
                    doc.add_bond(p5, p6, 2, "plain");
                    let mut reaction = Reaction::new(arrow_id);
                    reaction.reactants.push(Participant {
                        atoms: vec![r1, r2, r3, r4, r5, r6],
                        coefficient: 1,
                    });
                    reaction.products.push(Participant {
                        atoms: vec![p1, p2, p3, p4, p5, p6],
                        coefficient: 1,
                    });
                    doc.reactions.push(reaction);
                    app.tab.selected = vec![arrow_id];
                    let _ = app.update(Message::Xtb(crate::app::xtb::Action::Method(
                        reshiki::qcdata::XtbMethod::Mlip,
                    )));
                    let _ = app.update(Message::Xtb(crate::app::xtb::Action::Page(
                        crate::app::xtb::Page::Xtb,
                    )));
                    app.inspector_open = true;
                    app.inspector_tab = crate::app::InspectorTab::Predict;
                }
            }),
        ),
    ];

    for (name, setup) in states {
        for (suffix, mode) in [
            ("", crate::appearance::Mode::Light),
            ("-dark", crate::appearance::Mode::Dark),
        ] {
            let mut app = app();
            app.appearance.mode = mode;
            evidence_app(&mut app);
            setup(&mut app);
            let mut tree = Tree::empty();
            for _ in 0..3 {
                let messages = crate::app::workspace::layout_snapshots::pass(
                    &app,
                    &mut renderer,
                    &mut tree,
                    size,
                    None,
                );
                if messages.is_empty() {
                    break;
                }
                for message in messages {
                    let _ = app.update(message);
                }
            }
            let output = directory.join(format!("{name}{suffix}.png"));
            let _ = crate::app::workspace::layout_snapshots::pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output),
            );
            eprintln!("{}", output.display());
        }
    }
}

#[tokio::test]
async fn wave_zero_plural_search_and_clear() {
    use crate::app::drawing_polish_qa::Ui;
    let mut app = app();
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Appearance))));
    let _ = app.update(Message::Settings(Action::Query("units".into())));
    let mut ui = Ui::new(Size::new(1280., 820.), false).await;
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "settings-section-calculations" && node.enabled)
    );
    ui.activate(&mut app, "settings-search-clear");
    assert!(app.settings.query.is_empty());
    assert_eq!(app.settings.section, Section::Appearance);
}

#[test]
fn wave_one_exact_mass_hint_distinguishes_properties_and_captions() {
    let app = app();
    let hint = app
        .settings_groups(Section::Names)
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .find(|item| item.name == "Molecular weight decimals")
        .unwrap()
        .detail;
    assert!(hint.contains("5 in Properties") && hint.contains("defaults to 4 in captions"));
}

#[test]
fn drawing_mode_tilt_resets_on_undo_of_the_last_studio_model() {
    use crate::app::studio3d::Action as StudioAction;
    use crate::canvas::Tool;
    use reshiki::document::Point;

    let mut app = app();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![a, b]);
    let _ = app.update(Message::Studio3d(StudioAction::OpenLinkedFromSelection));
    assert!(app.active_is_studio3d());
    let _ = app.update(Message::Studio3d(StudioAction::SendTo2d));
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    let models = app.tab.doc.models.clone();
    let _ = app.update(Message::Settings(Action::DrawingFocus(true)));
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tool, Tool::Tilt);
    assert_eq!(app.tab.selected, [a, b]);

    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models.is_empty());
    assert!(!app.show_tilt());
    assert_eq!(app.tool, Tool::Select);
    assert_eq!(app.tab.selected, [a, b]);
    assert!(!app.tab.history.can_undo() && app.tab.history.can_redo());

    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.models, models);
    assert_eq!(app.tab.selected, [a, b]);
    assert!(app.show_tilt());
    assert_eq!(app.tool, Tool::Select);
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tool, Tool::Tilt);
}

#[test]
fn drawing_mode_tilt_follows_the_front_drawing_even_for_a_hidden_model() {
    use crate::app::tabs;
    use crate::canvas::Tool;

    let mut app = app();
    app.tab.busy = false;
    let plain = app.tab.id;
    app.add_tab();
    let modeled = app.tab.id;
    let (doc, ids, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::TwoD);
    app.show_opened(doc, None);
    app.tab.busy = false;
    app.set_selection(ids.to_vec());
    let _ = app.update(Message::Settings(Action::DrawingFocus(true)));
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tool, Tool::Tilt);

    app.in_tab(plain, |app| {
        let before = app.tab.doc.clone();
        app.tab
            .doc
            .add_atom("N", reshiki::document::Point::default());
        app.changed(before);
        assert!(app.tab.history.can_undo());
    })
    .unwrap();
    assert_eq!(app.tool, Tool::Tilt);
    let _ = app.update(Message::Tabs(tabs::Action::Select(plain)));
    assert!(!app.show_tilt());
    assert_eq!(app.tool, Tool::Select);
    let _ = app.update(Message::Tabs(tabs::Action::Select(modeled)));
    assert!(app.show_tilt());
    assert_eq!(app.tool, Tool::Select);
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tool, Tool::Tilt);

    let _ = app.update(Message::Delete);
    assert!(app.tab.doc.models.is_empty());
    assert_eq!(app.tool, Tool::Select);
    let _ = app.update(Message::Undo);
    assert!(app.show_tilt());
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tool, Tool::Tilt);
    let _ = app.update(Message::Redo);
    assert!(!app.show_tilt());
    assert_eq!(app.tool, Tool::Select);
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn drawing_mode_is_opt_in_persistent_and_reversible_without_editing_the_document() {
    use crate::app::{InspectorTab, studio3d};
    use crate::canvas::Tool;

    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert!(!legacy.drawing_focus);
    let mut app = app();
    app.tab.busy = false;
    let (doc, modeled, plain) = crate::canvas::tilt::shown(reshiki::models3d::Display::Both);
    app.tab.doc = doc.clone();
    app.set_selection(plain.to_vec());
    let revision = app.tab.revision;
    assert!(app.structure_section().is_some());
    app.tool = Tool::Tilt;
    app.inspector_tab = InspectorTab::Predict;
    let _ = app.update(Message::Settings(Action::DrawingFocus(true)));
    assert!(app.drawing_focus());
    assert_eq!(app.tool, Tool::Select);
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    assert_eq!(app.tab.selected, plain);
    assert!(app.structure_section().is_none());
    assert!(app.main_context_menu_action("Edit in 3D").is_none());
    let saved = serde_json::to_string(&app.appearance).unwrap();
    assert!(
        serde_json::from_str::<Settings>(&saved)
            .unwrap()
            .drawing_focus
    );
    app.set_selection(modeled.to_vec());
    assert!(app.structure_section().is_some());
    assert!(app.main_context_menu_action("Edit in 3D").is_some());
    assert_eq!(app.tab.doc, doc);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());

    let id = app.tab.id;
    let _ = app.update(Message::Studio3d(studio3d::Action::OpenLinkedFromSelection));
    assert!(app.active_is_studio3d());
    assert!(!app.drawing_focus());
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(id)));
    assert!(app.drawing_focus());
    let _ = app.update(Message::Settings(Action::Restore(Section::Drawing)));
    assert!(!app.drawing_focus());
    assert_eq!(app.tab.doc, doc);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_2d_edit_preserves_full_models_orbitals_and_reaction_paths_on_save() {
    use reshiki::document::{Document, Point, View};
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/io/tests/fixtures/orbital-scene");
    for name in ["butadiene.rsk", "diels-alder-ts.rsk", "claisen-path.rsk"] {
        let bytes = std::fs::read(fixtures.join(name)).unwrap();
        let original = Document::from_native_file(&bytes).unwrap();
        assert!(!original.models.is_empty());
        assert!(original.science.results.iter().any(|r| r.keep_full));
        // OrbitalCache compares shared pointers. Compare the actual payload across loads.
        let science = serde_json::to_value(&original.science).unwrap();
        let mut app = app();
        let _ = app.update(Message::Settings(Action::DrawingFocus(true)));
        let opened = crate::app::files::prepare_contents(name.into(), Ok(bytes)).await;
        let _ = app.file_prepared(opened);
        app.tab.busy = false;
        assert!(app.drawing_focus());
        assert_eq!(app.tab.doc.models, original.models, "{name}");
        assert!(
            serde_json::to_value(&app.tab.doc.science).unwrap() == science,
            "{name} changed on open"
        );

        // Changing an unrelated 2D molecule must not invalidate the stored calculation.
        let before = app.tab.doc.clone();
        let added = app.tab.doc.add_atom("F", Point::new(800., 0.));
        app.changed(before);
        let snapshot = app.tab.xtb.orbitals.save_snapshot(app.tab.doc.clone());
        let saved = snapshot
            .file_json_with_view(Some(View {
                center: app.tab.camera.center,
                zoom: app.tab.camera.zoom,
            }))
            .unwrap();
        let reopened = Document::from_native_file(&saved).unwrap();
        assert_eq!(reopened.atom(added).unwrap().element, "F");
        assert_eq!(reopened.models, original.models, "{name}");
        assert!(
            serde_json::to_value(&reopened.science).unwrap() == science,
            "{name} changed on save"
        );

        let _ = app.update(Message::Undo);
        assert!(app.tab.doc.atom(added).is_none());
        assert!(
            serde_json::to_value(&app.tab.doc.science).unwrap() == science,
            "{name} changed on undo"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn hardware_probe_waits_for_calculations_or_an_explicit_device_search() {
    for action in [
        Action::Open(Some(Section::Calculations)),
        Action::Section(Section::Calculations),
        Action::Query("compute device".into()),
        Action::Query("GPU".into()),
        Action::Query("cpu".into()),
        Action::Query("hardware".into()),
    ] {
        let mut app = app();
        for section in [Section::Appearance, Section::Drawing] {
            let _ = app.settings_action(Action::Open(Some(section)));
            assert!(!app.settings.mlip.probing_hardware);
        }
        let _ = app.settings_action(action);
        assert_eq!(app.settings.mlip.probing_hardware, !crate::branding::LITE);
    }
    let mut app = app();
    let _ = app.settings_action(Action::Open(Some(Section::Drawing)));
    for query in ["compute dev", "gpu drawing mode"] {
        let _ = app.settings_action(Action::Query(query.into()));
        assert!(!app.settings.mlip.probing_hardware, "{query}");
    }
    let _ = app.settings_action(Action::Query("gpu".into()));
    if LITE {
        assert!(!app.settings.mlip.probing_hardware);
        assert!(
            app.settings_groups(Section::Calculations)
                .into_iter()
                .all(|(title, items)| {
                    items
                        .iter()
                        .all(|item| !found(&["gpu".into()], Section::Calculations, title, item))
                })
        );
        return;
    }
    let _ = app.settings_action(Action::Mlip(crate::app::mlip::Action::HardwareDetected(
        "CPU (faer)".into(),
    )));
    assert!(found(
        &["gpu".into()],
        Section::Calculations,
        Some(COMPUTE_GROUP),
        &app.compute_device_setting(),
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn typing_drawing_mode_does_not_start_a_hardware_probe() {
    let mut app = app();
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Appearance))));
    let mut query = String::new();
    for ch in "drawing mode".chars() {
        query.push(ch);
        let _ = app.update(Message::Settings(Action::Query(query.clone())));
        assert_eq!(app.settings.query, query);
        assert!(!app.settings.mlip.probing_hardware, "{query}");
    }
}

#[test]
fn model_3d_method_updates_searches_and_restores_in_calculations() {
    let mut app = app();
    assert_eq!(app.appearance.model_3d_method, Model3dMethod::Auto);
    assert!(app.at_defaults(Section::Calculations));

    #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
    assert_eq!(
        Model3dMethod::ALL,
        [Model3dMethod::Auto, Model3dMethod::Uff]
    );
    for method in Model3dMethod::ALL {
        let _ = app.update(Message::Settings(Action::Model3dMethod(method)));
        assert_eq!(app.appearance.model_3d_method, method);
        let saved = serde_json::to_vec(&app.appearance).unwrap();
        assert_eq!(
            serde_json::from_slice::<Settings>(&saved)
                .unwrap()
                .model_3d_method,
            method
        );
        assert!(!app.error, "{}", app.status);
    }

    let _ = app.update(Message::Settings(Action::Model3dMethod(Model3dMethod::Uff)));
    assert!(!app.at_defaults(Section::Calculations));

    let found_names: Vec<_> = app
        .settings_groups(Section::Calculations)
        .into_iter()
        .flat_map(|(title, items)| {
            items
                .into_iter()
                .filter(move |item| {
                    found(
                        &["3d".into(), "model".into(), "method".into()],
                        Section::Calculations,
                        title,
                        item,
                    )
                })
                .map(|item| item.name)
        })
        .collect();
    assert_eq!(found_names, ["3D model method"]);

    let _ = app.update(Message::Settings(Action::Restore(Section::Calculations)));
    assert_eq!(app.appearance.model_3d_method, Model3dMethod::Auto);
    assert!(app.at_defaults(Section::Calculations));
}

#[test]
fn agents_section_is_platform_gated_searchable_clear_and_never_persisted() {
    let mut app = app();
    assert_eq!(
        Section::Agents.shown(),
        !LITE && cfg!(any(windows, target_os = "macos", target_os = "linux"))
    );

    #[cfg(any(
        not(any(windows, target_os = "macos", target_os = "linux")),
        feature = "desktop-lite"
    ))]
    {
        assert!(app.settings_groups(Section::Agents).is_empty());
        let _ = app.update(Message::Settings(Action::Open(Some(Section::Agents))));
        assert_ne!(app.settings.section, Section::Agents);
        let _ = app.update(Message::Settings(Action::Section(Section::Agents)));
        assert_ne!(app.settings.section, Section::Agents);
    }

    #[cfg(all(
        any(windows, target_os = "macos", target_os = "linux"),
        not(feature = "desktop-lite")
    ))]
    {
        // Reachable without Codex or any named model loaded.
        assert!(app.assistant_choices().models.is_empty());
        let _ = app.update(Message::Settings(Action::Open(Some(Section::Agents))));
        assert_eq!(app.settings.section, Section::Agents);
        assert!(!app.agent_connections_enabled());
        assert!(app.at_defaults(Section::Agents));

        let groups = app.settings_groups(Section::Agents);
        assert_eq!(groups.len(), 1);
        let (title, items) = &groups[0];
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.name, "Allow agent connections");
        assert!(item.detail.contains("request access to this window"));
        assert!(item.detail.contains("this session"));
        assert!(item.detail.contains("approval"));
        assert!(item.detail.contains("disconnects"));
        for text in [Section::Agents.summary(), item.name, item.detail.as_ref()] {
            let lower = text.to_lowercase();
            assert!(!lower.contains("codex"), "{text}");
            assert!(!lower.contains("gpt"), "{text}");
        }
        for query in [
            "agent",
            "agents",
            "attach",
            "mcp",
            "connections",
            "disconnect",
        ] {
            assert!(
                found(&[query.into()], Section::Agents, *title, item),
                "query `{query}` did not match Agents setting"
            );
        }

        drop(groups);
        // Session-only: restoring defaults leaves appearance and status untouched,
        // and no agent grant is written to Settings JSON.
        let before_settings = serde_json::to_string(&app.appearance).unwrap();
        let before_status = app.status.clone();
        let _ = app.update(Message::Settings(Action::Restore(Section::Agents)));
        assert_eq!(
            serde_json::to_string(&app.appearance).unwrap(),
            before_settings
        );
        assert_eq!(app.status, before_status);

        // Listener startup failures surface inline in the Agents section and clear on retry.
        assert_eq!(app.section_error(Section::Agents), None);
        crate::app::agent::START_FAILS.with(|fails| fails.set(true));
        let _ = app.update(Message::Agent(crate::app::agent::Action::AllowConnections(
            true,
        )));
        assert!(
            app.section_error(Section::Agents)
                .is_some_and(|message| message.contains("refused")),
            "{:?}",
            app.section_error(Section::Agents)
        );
        let _ = app.update(Message::Agent(crate::app::agent::Action::AllowConnections(
            true,
        )));
        assert_eq!(app.section_error(Section::Agents), None);
        assert!(!crate::attach::enabled(), "tests never open a real socket");
    }
}

#[cfg(not(feature = "desktop-lite"))]
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn agents_switch_is_accessible_toggles_allow_connections_and_fits_narrow_widths() {
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::widget::operation;

    let activate_message = |ui: &mut Ui, app: &App, id: &str| {
        let mut activate = reshiki::accessibility::Activate::<Message>::new(id);
        ui.operate(app, &mut operation::black_box(&mut activate));
        activate.message().cloned()
    };

    for size in [reshiki::MIN_DESKTOP_SIZE, Size::new(700., 640.)] {
        let mut app = app();
        let mut ui = Ui::new(size, false).await;
        let _ = app.update(Message::Settings(Action::Open(Some(Section::Appearance))));

        let nav = ui
            .semantics(&app)
            .nodes
            .into_iter()
            .find(|node| node.id == "settings-section-agents")
            .expect("Agents nav button");
        assert_eq!(nav.name, "Agents");
        assert!(nav.enabled);
        let nav_visible = nav.visible_bounds.expect("Agents nav button visible");
        assert!(nav_visible.width > 0. && nav_visible.height > 0.);
        assert!(nav.bounds.x >= 0. && nav.bounds.x + nav.bounds.width <= size.width);
        assert!(nav.bounds.y >= 0. && nav.bounds.y + nav.bounds.height <= size.height);

        ui.activate(&mut app, "settings-section-agents");
        assert_eq!(app.settings.section, Section::Agents);

        let nodes = ui.semantics(&app).nodes;
        assert!(
            !nodes
                .iter()
                .any(|node| node.id == "settings-restore-agents"),
            "session-only switch has no Restore defaults button"
        );
        let switch = nodes
            .into_iter()
            .find(|node| node.id == "settings-agent-connections")
            .expect("Allow agent connections checkbox");
        assert_eq!(switch.name, "Allow agent connections");
        assert!(switch.enabled);
        assert_eq!(switch.checked, Some(false));
        let visible = switch.visible_bounds.expect("switch visible");
        assert!(visible.width > 0. && visible.height > 0.);
        assert!(switch.bounds.x >= 0. && switch.bounds.x + switch.bounds.width <= size.width);
        assert!(switch.bounds.y >= 0. && switch.bounds.y + switch.bounds.height <= size.height);
        assert!(matches!(
            activate_message(&mut ui, &app, "settings-agent-connections"),
            Some(Message::Agent(crate::app::agent::Action::AllowConnections(
                true
            )))
        ));

        // Simulate the enabled session state without opening a real socket.
        app.settings.agent_connections_override = Some(true);
        let switch = ui
            .semantics(&app)
            .nodes
            .into_iter()
            .find(|node| node.id == "settings-agent-connections")
            .expect("Allow agent connections checkbox when enabled");
        assert!(switch.enabled);
        assert_eq!(switch.checked, Some(true));
        assert!(matches!(
            activate_message(&mut ui, &app, "settings-agent-connections"),
            Some(Message::Agent(crate::app::agent::Action::AllowConnections(
                false
            )))
        ));

        // Activating in test mode exercises App::update without opening a real socket.
        app.settings.agent_connections_override = None;
        ui.activate(&mut app, "settings-agent-connections");
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.status, "Agents can connect");
        assert!(!crate::attach::enabled(), "tests never open a real socket");
    }
}

#[test]
fn settings_footer_distinguishes_saved_agents_only_and_mixed_search_results() {
    assert_eq!(
        settings_footer(false, Section::Appearance, false, false),
        SAVED_FOOTER
    );
    assert_eq!(
        settings_footer(false, Section::Agents, false, false),
        AGENTS_SESSION_NOTE
    );
    assert_eq!(
        settings_footer(true, Section::Appearance, true, false),
        SAVED_FOOTER
    );
    assert_eq!(
        settings_footer(true, Section::Appearance, false, false),
        SAVED_FOOTER
    );
    assert_eq!(
        settings_footer(true, Section::Appearance, false, true),
        AGENTS_SESSION_NOTE
    );
    assert_eq!(
        settings_footer(true, Section::Appearance, true, true),
        MIXED_SEARCH_FOOTER
    );
}

#[cfg(not(feature = "desktop-lite"))]
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn agents_search_and_section_never_claim_saved_automatically() {
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::widget::{Id, Operation};

    let visible_texts = |ui: &mut Ui, app: &App| {
        struct Texts(Vec<String>);
        impl Operation for Texts {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn text(&mut self, _: Option<&Id>, _: Rectangle, text: &str) {
                self.0.push(text.into());
            }
        }
        let mut texts = Texts(Vec::new());
        ui.operate(app, &mut texts);
        texts.0
    };

    let mut app = app();
    let mut ui = Ui::new(Size::new(1280., 820.), false).await;

    // Agents section shows session-only copy, never "Saved automatically.".
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Agents))));
    let agents_texts = visible_texts(&mut ui, &app);
    assert!(agents_texts.iter().any(|t| t == AGENTS_SESSION_NOTE));
    assert!(!agents_texts.iter().any(|t| t == SAVED_FOOTER));

    // Searching "MCP" from another section matches only Agents and does not say "Saved automatically.".
    let _ = app.update(Message::Settings(Action::Section(Section::Appearance)));
    let _ = app.update(Message::Settings(Action::Query("MCP".into())));
    let mcp_texts = visible_texts(&mut ui, &app);
    assert!(mcp_texts.iter().any(|t| t == "Allow agent connections"));
    assert!(mcp_texts.iter().any(|t| t == AGENTS_SESSION_NOTE));
    assert!(!mcp_texts.iter().any(|t| t == SAVED_FOOTER));

    // Mixed search ("connect" matches both Assistant and Agents) keeps session-only status explicit
    // on both the Agents section heading and the footer.
    let _ = app.update(Message::Settings(Action::Query("connect".into())));
    let mixed_texts = visible_texts(&mut ui, &app);
    assert!(mixed_texts.iter().any(|t| t == "Model"));
    assert!(mixed_texts.iter().any(|t| t == "Allow agent connections"));
    assert!(mixed_texts.iter().any(|t| t == AGENTS_SESSION_NOTE));
    assert!(mixed_texts.iter().any(|t| t == MIXED_SEARCH_FOOTER));
    assert!(!mixed_texts.iter().any(|t| t == SAVED_FOOTER));

    // Saved-only search keeps the standard "Saved automatically." footer.
    let _ = app.update(Message::Settings(Action::Query("background".into())));
    let saved_texts = visible_texts(&mut ui, &app);
    assert!(saved_texts.iter().any(|t| t == SAVED_FOOTER));
    assert!(!saved_texts.iter().any(|t| t == AGENTS_SESSION_NOTE));
    assert!(!saved_texts.iter().any(|t| t == MIXED_SEARCH_FOOTER));
}

/// Codex stays the default; Local shows its address and Test connection,
/// hides Codex-only rows, and typing an address connects to nothing.
#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
#[tokio::test]
async fn assistant_provider_switches_rows_without_connecting_while_typing() {
    use super::super::assistant::Action as Assistant;
    use super::super::drawing_polish_qa::Ui;
    let mut app = app();
    open(&mut app, Section::Assistant);
    let mut ui = Ui::new(Size::new(1280., 820.), false).await;
    let find = |ui: &mut Ui, app: &App, id: &str| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|node| node.id == id)
    };
    let codex = find(&mut ui, &app, "settings-assistant-provider-codex").expect("Codex");
    assert_eq!(codex.checked, Some(true));
    assert!(find(&mut ui, &app, "settings-assistant-local-url").is_none());
    assert!(find(&mut ui, &app, "settings-auto-apply-review-first").is_some());

    let _ = app.update(Message::Assistant(Assistant::Local(true)));
    let _ = app.update(Message::Assistant(Assistant::LocalUrl(
        "http://127.0.0.1:1234/v1".into(),
    )));
    assert!(!app.assistant.busy, "typing must not start a connection");
    let local = find(&mut ui, &app, "settings-assistant-provider-local-server").expect("Local");
    assert_eq!(local.checked, Some(true));
    assert!(find(&mut ui, &app, "settings-assistant-local-url").is_some());
    assert!(find(&mut ui, &app, "settings-assistant-test").is_some_and(|n| n.enabled));
    assert!(find(&mut ui, &app, "settings-auto-apply-review-first").is_none());
    assert!(
        !ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id.starts_with("settings-effort"))
    );

    app.assistant.busy = true;
    assert!(find(&mut ui, &app, "settings-assistant-test").is_some_and(|n| !n.enabled));
    assert!(find(&mut ui, &app, "settings-assistant-provider-codex").is_some_and(|n| !n.enabled));
}

/// Test connection reports failure and success inside Settings, as visible
/// text and as the button's accessible value.
#[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
#[tokio::test]
async fn local_test_connection_shows_its_result_in_settings() {
    use super::super::assistant::Action as Assistant;
    use iced::advanced::renderer::Headless;
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let mut app = app();
    open(&mut app, Section::Assistant);
    let _ = app.update(Message::Assistant(Assistant::Local(true)));
    let _ = app.update(Message::Assistant(Assistant::Connect));
    let failure = "Could not reach the local server. Check the server and URL.";
    let serial = app.assistant.request_serial();
    let _ = app.update(Message::Assistant(Assistant::LocalConnected(
        serial,
        Err(failure.into()),
    )));
    assert_eq!(
        app.assistant_choices().local_connection,
        Some((failure, true))
    );
    let (texts, nodes) = rendered(&app, &mut renderer);
    assert!(texts.iter().any(|text| text == failure), "{texts:?}");
    let test = nodes
        .iter()
        .find(|node| node.id == "settings-assistant-test")
        .expect("Test connection");
    assert!(test.enabled);
    assert_eq!(test.value.as_deref(), Some(failure));

    let _ = app.update(Message::Assistant(Assistant::Connect));
    let serial = app.assistant.request_serial();
    let _ = app.update(Message::Assistant(Assistant::LocalConnected(
        serial,
        Ok(reshiki::assistant::codex::Account {
            connected: true,
            models: Vec::new(),
        }),
    )));
    let success = "Connected to local server";
    assert_eq!(
        app.assistant_choices().local_connection,
        Some((success, false))
    );
    let (texts, nodes) = rendered(&app, &mut renderer);
    assert!(texts.iter().any(|text| text == success), "{texts:?}");
    assert!(!texts.iter().any(|text| text == failure));
    assert!(
        nodes
            .iter()
            .any(|node| node.id == "settings-assistant-test"
                && node.value.as_deref() == Some(success))
    );
}

#[test]
fn dative_bonds_setting_defaults_persists_searches_and_restores() {
    use reshiki::document::Point;

    let legacy: Settings = serde_json::from_str(r#"{"mode":"dark","smart_guides":false}"#).unwrap();
    assert!(!legacy.dative_arrows);
    assert!(!legacy.smart_guides);

    let mut app = app();
    assert!(!app.appearance.dative_arrows);
    assert!(app.at_defaults(Section::Drawing));

    let donor = app.tab.doc.add_atom("O", Point::default());
    let metal = app.tab.doc.add_atom("Fe", Point::new(50., 0.));
    app.tab.doc.atom_mut(donor).unwrap().charge = -1;
    app.tab.doc.atom_mut(donor).unwrap().display.hide_charge = true;
    app.tab.doc.atom_mut(metal).unwrap().charge = 3;
    app.tab.doc.atom_mut(metal).unwrap().display.hide_charge = true;
    app.tab.doc.add_bond(donor, metal, 5, "plain");
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;

    // Opening Settings and changing the default must not edit the drawing.
    let _ = app.update(Message::Settings(Action::Open(Some(Section::Drawing))));
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());

    let _ = app.update(Message::Settings(Action::DativeArrows(true)));
    assert!(app.appearance.dative_arrows);
    assert!(!app.at_defaults(Section::Drawing));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());

    let saved = serde_json::to_vec(&app.appearance).unwrap();
    assert!(
        serde_json::from_slice::<Settings>(&saved)
            .unwrap()
            .dative_arrows
    );

    for query in [
        "dative",
        "dative bonds",
        "solid line",
        "arrow",
        "coordination",
        "smiles",
    ] {
        let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let matches = app
            .settings_groups(Section::Drawing)
            .into_iter()
            .any(|(title, items)| {
                items.iter().any(|item| {
                    item.name == "Dative bonds" && found(&words, Section::Drawing, title, item)
                })
            });
        assert!(matches, "query {query} missed Dative bonds");
    }

    let _ = app.update(Message::Settings(Action::Restore(Section::Drawing)));
    assert!(!app.appearance.dative_arrows);
    assert!(app.at_defaults(Section::Drawing));
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn apply_dative_style_updates_only_ordinary_visible_dative_bonds_with_undo() {
    use reshiki::document::Point;
    use reshiki::models3d::{Display, Model3d, Placed};

    let mut app = app();
    let doc = &mut app.tab.doc;

    // Complex with ordinary plain, ordinary solid, dashed, projected, and covalent bonds.
    let metal = doc.add_atom("Fe", Point::new(0., 0.));
    doc.atom_mut(metal).unwrap().charge = 3;
    doc.atom_mut(metal).unwrap().display.hide_charge = true;
    let o_plain = doc.add_atom("O", Point::new(-50., 0.));
    doc.atom_mut(o_plain).unwrap().charge = -1;
    doc.atom_mut(o_plain).unwrap().display.hide_charge = true;
    let o_solid = doc.add_atom("O", Point::new(50., 0.));
    let o_dashed = doc.add_atom("O", Point::new(0., -50.));
    let o_proj = doc.add_atom("O", Point::new(0., 50.));
    let c_cov = doc.add_atom("C", Point::new(-92., 0.));
    doc.add_bond(o_plain, metal, 5, "plain");
    let custom_color = reshiki::palette::Color::Custom([32, 80, 145]);
    let custom_highlight = Some(reshiki::palette::Color::Custom([250, 220, 80]));
    {
        let bond = doc
            .bonds
            .iter_mut()
            .find(|b| b.a == o_plain && b.b == metal)
            .unwrap();
        bond.color = custom_color;
        bond.highlight = custom_highlight;
    }
    doc.add_bond(o_solid, metal, 5, "solid");
    doc.add_bond(o_dashed, metal, 5, "dashed");
    doc.add_bond(o_proj, metal, 5, "wedge");
    doc.bonds
        .iter_mut()
        .find(|b| b.a == o_proj && b.b == metal)
        .unwrap()
        .projection = true;
    doc.add_bond(c_cov, o_plain, 1, "plain");

    // Grouped η⁵-Cp ring (five plain dative contacts painted as one centre line).
    crate::canvas::add_cp_ring(doc, Point::new(260., 0.));
    assert_eq!(reshiki::scene::contact_starts(doc).len(), 5);

    // Multi-centre attachment contacts (plain and solid must stay untouched).
    let attach_a = doc.add_atom("C", Point::new(560., 0.));
    let attach_b = doc.add_atom("C", Point::new(602., 0.));
    doc.add_bond(attach_a, attach_b, 2, "plain");
    let attach_center = reshiki::attachments::add(
        doc,
        &[attach_a, attach_b],
        reshiki::attachments::Kind::MultiCenter,
    )
    .unwrap();
    let attach_metal = doc.add_atom("Pd", Point::new(581., 50.));
    doc.add_bond(attach_center, attach_metal, 5, "plain");
    let attach_metal_solid = doc.add_atom("Pt", Point::new(581., -50.));
    doc.add_bond(attach_center, attach_metal_solid, 5, "solid");

    // Hidden dative bond (atoms shown only as a 3D model).
    let h_donor = doc.add_atom("N", Point::new(420., 0.));
    let h_metal = doc.add_atom("Co", Point::new(470., 0.));
    doc.add_bond(h_donor, h_metal, 5, "plain");
    let mut model = Model3d::new(
        doc,
        vec![
            Placed {
                id: h_donor,
                xyz: [0., 0., 0.],
            },
            Placed {
                id: h_metal,
                xyz: [2., 0., 0.],
            },
        ],
        vec![],
        Default::default(),
    );
    model.display = Display::ThreeD;
    doc.models.push(model);

    // Comparing every bond also checks colors, highlights, projections, grouped
    // contacts, attachment bonds, and bonds hidden behind the model.
    let original = app.tab.doc.clone();
    let expected = |display: &str| {
        let mut bonds = original.bonds.clone();
        for donor in [o_plain, o_solid] {
            let i = original.bond_position(donor, metal).unwrap();
            bonds[i].display = display.into();
        }
        bonds
    };
    assert_eq!(ordinary_dative_bonds(&app.tab.doc, false).len(), 1);
    let _ = app.update(Message::Settings(Action::ApplyDativeStyle));
    assert_eq!(app.tab.doc.bonds, expected("solid"));
    assert!(app.tab.doc.atom(metal).unwrap().display.hide_charge);
    assert!(app.tab.doc.atom(o_plain).unwrap().display.hide_charge);
    assert!(app.tab.history.can_undo());

    // Applying again when nothing differs is a no-op.
    let after_solid = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::Settings(Action::ApplyDativeStyle));
    assert_eq!(app.tab.doc, after_solid);
    assert_eq!(app.tab.revision, revision);

    // Undo / Redo round-trip cleanly.
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after_solid);

    // Switching to Arrow leaves the drawing alone until Apply to drawing is clicked.
    let _ = app.update(Message::Settings(Action::DativeArrows(true)));
    assert_eq!(app.tab.doc, after_solid);
    assert_eq!(ordinary_dative_bonds(&app.tab.doc, true).len(), 2);

    let _ = app.update(Message::Settings(Action::ApplyDativeStyle));
    assert_eq!(app.tab.doc.bonds, expected("plain"));
    assert!(app.tab.doc.atom(metal).unwrap().display.hide_charge);
    assert!(app.tab.doc.atom(o_plain).unwrap().display.hide_charge);

    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, after_solid);
}
