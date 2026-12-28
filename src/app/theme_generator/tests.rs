use super::*;
use crate::appearance::ColorThemeDefault;
use reshiki::theme_files::ColorValue;

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn theme_draft_survives_nested_inspector_pages() {
    use crate::app::{assistant, command_palette, inspector};

    for commands in [false, true] {
        for pages in [
            [InspectorTab::Names, InspectorTab::Assistant],
            [InspectorTab::Assistant, InspectorTab::Names],
        ] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            let drawing = app.tab.doc.clone();
            for action in [
                Action::Open,
                Action::Name("Unfinished theme  ".into()),
                Action::Lightness(CanvasTheme::Light, 43.),
                Action::Chroma(CanvasTheme::Dark, 80.),
                Action::Preview(Preview::Tiles),
                Action::Bold(false),
            ] {
                let _ = app.update(Message::ThemeGenerator(action));
            }
            let snapshot = |app: &App| {
                let editor = app
                    .theme_library
                    .editor
                    .as_ref()
                    .expect("retained theme draft");
                (
                    editor.candidate().unwrap(),
                    editor.name.clone(),
                    editor.preview,
                    editor.bold,
                )
            };
            let draft = snapshot(&app);
            for page in pages {
                if commands && (page == InspectorTab::Names || !cfg!(target_arch = "wasm32")) {
                    let name = if page == InspectorTab::Names {
                        "Chemical names panel"
                    } else {
                        "Assistant panel"
                    };
                    let _ = app.update(Message::Commands(command_palette::Action::Open));
                    let _ = app.update(Message::Commands(command_palette::Action::Query(
                        name.into(),
                    )));
                    assert_eq!(app.commands.current().unwrap().name, name);
                    let _ = app.update(Message::Commands(command_palette::Action::Submit));
                    assert!(!app.commands.open);
                } else {
                    let _ = app.update(if page == InspectorTab::Assistant {
                        Message::Assistant(assistant::Action::Open)
                    } else {
                        Message::Inspector(page)
                    });
                }
                assert_eq!(app.inspector_tab, page);
                assert_eq!(snapshot(&app), draft);
            }
            for previous in [pages[0], InspectorTab::ThemeGenerator] {
                let _ = app.update(if commands {
                    Message::InspectorAction(inspector::Action::BackPage)
                } else {
                    Message::Escape
                });
                assert_eq!(app.inspector_tab, previous);
                assert_eq!(snapshot(&app), draft);
            }
            assert_eq!(app.tab.doc, drawing);
            assert!(!app.tab.history.can_undo());
            assert!(app.theme_library.themes().is_empty());
        }
    }
}

#[test]
fn imported_inherited_ring_fills_preview_like_the_canvas() {
    let mut theme = ThemeFile::capture(&Document::default());
    theme.light.ring_fills.clear();
    theme.dark.ring_fills.clear();
    let mut editor = Editor::new(&Document::default(), 0, &[]);
    editor.load_theme(theme.clone(), Selection::Draft);
    editor.preview = Preview::Rings;
    for mode in CanvasTheme::ALL {
        let mut doc = preview_molecule();
        doc.canvas_theme = mode;
        theme.clone().apply(&mut doc).unwrap();
        for hue in Hue::ALL {
            editor.fill = hue;
            let ids = doc.all_ids();
            reshiki::ring_fills::apply(&mut doc, &ids, Some(Paint::Palette(hue, Row::Tint)));
            let expected = Palette::of(&doc).rgb(doc.ring_fills[0].color);
            assert_eq!(editor.colors("N", mode).1, expected);
            assert_eq!(editor.fill_color(hue, mode), expected);
        }
    }
}
#[test]
fn imports_preserve_authored_palettes_until_controls_change_and_back_discards() {
    let (mut app, _) = App::new();
    let original = app.tab.doc.clone();
    let _ = app.theme_generator_action(Action::Open);
    let template = theme_files::bundled().unwrap().remove(0);
    let mut imported = Recipe::PRESENTATION.generate(&template).unwrap();
    // Explicit palette values are authoritative even if the recipe differs.
    imported
        .light
        .elements
        .insert("N".into(), theme_files::ColorValue::Rgb([50, 110, 65]));
    app.review_imported_theme(imported.clone());
    assert_eq!(
        app.theme_library
            .editor
            .as_ref()
            .unwrap()
            .candidate()
            .unwrap(),
        imported
    );
    let _ = app.theme_generator_action(Action::Bold(false));
    let _ = app.theme_generator_action(Action::Preview(Preview::Tiles));
    assert_eq!(
        app.theme_library
            .editor
            .as_ref()
            .unwrap()
            .candidate()
            .unwrap(),
        imported
    );
    assert_eq!(app.tab.doc, original);
    assert!(app.theme_library.themes().is_empty());
    let _ = app.theme_generator_action(Action::Back);
    assert_eq!(app.tab.doc, original);
    assert!(app.theme_library.themes().is_empty());
    let _ = app.theme_generator_action(Action::Open);
    app.review_imported_theme(imported.clone());
    let _ = app.theme_generator_action(Action::Chroma(CanvasTheme::Light, 80.));
    assert_ne!(
        app.theme_library
            .editor
            .as_ref()
            .unwrap()
            .candidate()
            .unwrap()
            .light,
        imported.light
    );
    assert_eq!(app.tab.doc, original);
}
#[test]
fn manager_protects_defaults_updates_customs_and_deletes_without_recoloring() {
    let (mut app, _) = App::new();
    let original = app.tab.doc.clone();
    let _ = app.theme_generator_action(Action::Open);
    for theme in ColorTheme::ALL {
        let _ = app.theme_generator_action(Action::Select(Selection::Builtin(theme)));
        let _ = app.theme_generator_action(Action::Delete);
        assert_eq!(app.tab.doc, original);
        assert!(app.theme_library.themes().is_empty());
    }
    let _ =
        app.theme_generator_action(Action::Select(Selection::Builtin(ColorTheme::Presentation)));
    let _ = app.theme_generator_action(Action::Apply);
    let saved = app.theme_library.themes()[0].clone();
    assert_ne!(saved.id, "presentation");
    app.appearance.default_color_theme = app.appearance.last_color_theme.clone();
    let _ = app.theme_generator_action(Action::Name("Renamed custom".into()));
    let _ = app.theme_generator_action(Action::Apply);
    assert_eq!(app.theme_library.themes().len(), 1);
    assert_eq!(app.theme_library.themes()[0].id, saved.id);
    assert_eq!(app.theme_library.themes()[0].name, "Renamed custom");
    assert_eq!(
        app.appearance
            .default_color_theme
            .as_ref()
            .unwrap()
            .to_string(),
        "Renamed custom"
    );
    let themed = app.tab.doc.clone();
    let _ = app.theme_generator_action(Action::Delete);
    assert!(app.appearance.last_color_theme.is_none());
    assert!(app.appearance.default_color_theme.is_none());
    assert!(app.theme_library.themes().is_empty());
    assert_eq!(app.tab.doc, themed);
    let (choices, _) = app.theme_choices();
    assert_eq!(choices.len(), 6); // Five protected defaults and Manage themes.
    assert_eq!(
        choices.last(),
        Some(&super::super::theme_files::Choice::Manage)
    );
    assert!(
        !choices
            .iter()
            .any(|c| matches!(c, super::super::theme_files::Choice::Library { .. }))
    );
}
#[test]
fn new_drafts_get_distinct_names_and_imports_cannot_replace_a_newer_draft() {
    let (mut app, _) = App::new();
    let _ = app.theme_generator_action(Action::Open);
    let _ = app.theme_generator_action(Action::Select(Selection::New));
    let _ = app.theme_generator_action(Action::Apply);
    let _ = app.theme_generator_action(Action::Select(Selection::New));
    assert_eq!(
        app.theme_library.editor.as_ref().unwrap().name,
        "My theme 2"
    );
    let serial = app.theme_library.serial;
    let theme = theme_files::bundled().unwrap().remove(0);
    let _ = app.theme_generator_action(Action::Name("Newer draft".into()));
    let _ = app.theme_file_action(super::super::theme_files::Action::Loaded(
        app.tab.file_epoch,
        serial,
        Ok(Some(Box::new(theme))),
    ));
    assert_eq!(
        app.theme_library.editor.as_ref().unwrap().name,
        "Newer draft"
    );
}
#[test]
fn reference_choice_changes_both_modes_and_presets_restore_jmol() {
    let (mut app, _) = App::new();
    let _ = app.theme_generator_action(Action::Open);
    let editor = app.theme_library.editor.as_ref().unwrap();
    let reference = editor
        .references
        .iter()
        .find(|r| r.name == "Pastel")
        .unwrap()
        .clone();
    let before = editor.palette.clone();
    let _ = app.theme_generator_action(Action::Reference((&reference).into()));
    let editor = app.theme_library.editor.as_ref().unwrap();
    assert_eq!(editor.recipe.reference, Some(reference.clone()));
    assert_ne!(editor.palette.light.elements, before.light.elements);
    assert_ne!(editor.palette.dark.elements, before.dark.elements);
    let _ = app.theme_generator_action(Action::Apply);
    let _ = app.theme_generator_action(Action::Open);
    assert_eq!(
        app.theme_library.editor.as_ref().unwrap().recipe.reference,
        Some(reference)
    );
    let _ = app.theme_generator_action(Action::Preset(ColorTheme::Presentation));
    assert_eq!(
        app.theme_library.editor.as_ref().unwrap().recipe,
        Recipe::PRESENTATION
    );
}
#[test]
fn vesta_is_a_reference_choice_and_the_default_for_the_vesta_theme() {
    let (mut app, _) = App::new();
    let _ = app.theme_generator_action(Action::Open);
    let editor = app.theme_library.editor.as_ref().unwrap();
    assert_eq!(editor.recipe.reference, None, "Jmol stays the default");
    let vesta = editor
        .references
        .iter()
        .find(|r| r.id == "vesta")
        .unwrap()
        .clone();
    assert_eq!(vesta, Reference::vesta());
    assert_eq!(ReferenceChoice::from(&vesta).to_string(), "VESTA");
    let _ = app.theme_generator_action(Action::Reference((&vesta).into()));
    let editor = app.theme_library.editor.as_ref().unwrap();
    assert_eq!(editor.recipe.reference, Some(vesta.clone()));
    // Titanium takes VESTA's blue hue, not Jmol's grey.
    let hue = |rgb| reshiki::color_contrast::Oklch::from_rgb(rgb).h;
    let ti = editor
        .palette
        .element_swatch("Ti", CanvasTheme::Light)
        .unwrap();
    assert!((hue(ti) - hue([120, 202, 255])).abs() < 0.03, "{ti:?}");
    // A tweak of the built-in VESTA theme starts from VESTA, not Jmol.
    let mut doc = Document::default();
    ColorTheme::Vesta.apply(&mut doc);
    let editor = Editor::new(&doc, 0, &[]);
    assert_eq!(editor.recipe.reference, Some(vesta.clone()));
    assert_eq!(editor.references[0], vesta, "VESTA stays listed after Jmol");
    assert_eq!(editor.palette.base, ColorTheme::Vesta);
}
#[test]
fn preview_nitrogen_has_a_chemically_correct_visible_hydrogen() {
    let doc = preview_molecule();
    let molecule = reshiki::chemistry::document::prepare(&doc).unwrap();
    let nitrogen = doc.atoms.iter().position(|a| a.element == "N").unwrap();
    assert_eq!(molecule.state.valences[nitrogen].implicit_hydrogens, 1);
    assert_eq!(doc.atoms[nitrogen].label_h, 1);
    let svg = reshiki::scene::svg(&doc);
    let tree = roxmltree::Document::parse(&svg).unwrap();
    assert!(
        tree.descendants()
            .any(|n| n.is_text() && n.text() == Some("H")),
        "{svg}"
    );
}
#[test]
fn color_tiles_keep_exact_element_colors_and_readable_symbols() {
    let mut editor = Editor::new(&Document::default(), 0, &[]);
    editor.preview = Preview::Colors;
    for lightness in [0., 0.52, 1.] {
        for chroma in [0., 0.65, 1., 1.5, 2.] {
            editor.recipe.light = reshiki::theme_generator::Tone { lightness, chroma };
            editor.recipe.dark = editor.recipe.light;
            editor.refresh();
            for mode in CanvasTheme::ALL {
                for &element in reshiki::editing::ELEMENTS {
                    let (ink, background) = editor.colors(element, mode);
                    assert_eq!(background, editor.palette.element_color(element, mode));
                    assert!(ink == [0; 3] || ink == [255; 3]);
                    assert!(
                        color_contrast::contrast(ink, background) >= color_contrast::TEXT_MIN,
                        "{element}/{mode}/{lightness}/{chroma}"
                    );
                }
            }
        }
    }
}
#[test]
fn drafts_cancel_without_edits_and_saved_recipes_reopen_with_undo() {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let before = app.tab.doc.clone();
    let _ = app.theme_generator_action(Action::Open);
    let _ = app.theme_generator_action(Action::Lightness(CanvasTheme::Light, 43.));
    let _ = app.theme_generator_action(Action::Chroma(CanvasTheme::Dark, 150.));
    let recipe = app.theme_library.editor.as_ref().unwrap().recipe.clone();
    assert_eq!(recipe.dark.chroma, 1.5);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Escape);
    assert!(app.theme_library.editor.is_none());
    assert_eq!(app.tab.doc, before);
    let _ = app.theme_generator_action(Action::Open);
    let _ = app.theme_generator_action(Action::Name("My palette".into()));
    let _ = app.theme_generator_action(Action::Lightness(CanvasTheme::Light, 43.));
    let _ = app.theme_generator_action(Action::Chroma(CanvasTheme::Dark, 150.));
    let _ = app.theme_generator_action(Action::Apply);
    assert!(!app.error, "{}", app.status);
    let applied = app.tab.doc.clone();
    assert_eq!(
        applied.custom_theme.as_ref().unwrap().generator,
        Some(recipe.clone())
    );
    assert_eq!(applied.drawing_style, before.drawing_style);
    assert_eq!(applied.atoms, before.atoms);
    assert_eq!(applied.canvas_theme, before.canvas_theme);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, applied);
    let _ = app.theme_generator_action(Action::Open);
    let editor = app.theme_library.editor.as_ref().unwrap();
    assert_eq!(editor.recipe, recipe);
    assert_eq!(editor.name, "My palette");
    assert_eq!(editor.palette.id, applied.custom_theme.unwrap().id);
}
#[test]
fn stale_and_invalid_drafts_cannot_apply_and_tables_cover_every_element() {
    let (mut app, _) = App::new();
    let before = app.tab.doc.clone();
    let _ = app.theme_generator_action(Action::Open);
    let _ = app.theme_generator_action(Action::Name(" ".into()));
    let _ = app.theme_generator_action(Action::Apply);
    assert!(app.error);
    assert_eq!(app.tab.doc, before);
    let _ = app.theme_generator_action(Action::Name("Valid".into()));
    app.tab.file_epoch += 1;
    let _ = app.theme_generator_action(Action::Apply);
    assert!(app.error);
    assert_eq!(app.tab.doc, before);
    let symbols: std::collections::HashSet<_> = PERIODIC_TABLE
        .iter()
        .flat_map(|row| row.split_whitespace())
        .filter(|s| *s != ".")
        .collect();
    assert_eq!(symbols.len(), 118);
    assert!(
        reshiki::editing::ELEMENTS
            .iter()
            .all(|e| symbols.contains(e))
    );
}
#[tokio::test]
#[ignore = "Manual theme workbench snapshots in a temporary directory"]
async fn manual_theme_generator_headless_snapshot() {
    use iced::advanced::{layout, mouse, renderer::Headless, widget::Tree};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.theme_generator_action(Action::Open);
    let _ =
        app.theme_generator_action(Action::Select(Selection::Builtin(ColorTheme::Presentation)));
    let directory = std::env::temp_dir().join("reshiki-theme-generator-qa");
    std::fs::create_dir_all(&directory).unwrap();
    let (min_width, min_height) = crate::MIN_DESKTOP_PIXELS;
    for (name, width, height, dark, preview) in [
        ("light", 1280, 820, false, Preview::Labels),
        ("dark", 1280, 820, true, Preview::Labels),
        ("compact", min_width, min_height, false, Preview::Labels),
        ("compact-dark", min_width, min_height, true, Preview::Labels),
        ("tiles", 1280, 820, false, Preview::Tiles),
        ("rings", 1280, 820, false, Preview::Rings),
        ("color-tiles-dark", 1280, 820, true, Preview::Colors),
        ("swatch", 1280, 820, false, Preview::Labels),
        ("phase", 1280, 820, true, Preview::Labels),
        ("find", min_width, min_height, false, Preview::Labels),
        ("recipe", 1280, 820, false, Preview::Labels),
    ] {
        act(&mut app, Action::Mode(if dark { DARK } else { LIGHT }));
        match name {
            "light" => edit(&mut app, platinum(), LIGHT, [120, 60, 150]),
            "swatch" => act(
                &mut app,
                Action::EditColor(Target::Swatch(Hue::Teal, Row::Tint)),
            ),
            "phase" => act(&mut app, Action::EditColor(Target::Phase(0))),
            "find" => {
                act(&mut app, Action::EditColor(platinum()));
                act(&mut app, Action::Find("pl".into()));
            }
            "recipe" => {
                act(&mut app, Action::Find(String::new()));
                act(&mut app, Action::Recipe);
            }
            _ => {}
        }
        app.appearance.mode = if dark {
            crate::appearance::Mode::Dark
        } else {
            crate::appearance::Mode::Light
        };
        let _ = app.theme_generator_action(Action::Preview(preview));
        app.window_size = iced::Size::new(width as f32, height as f32);
        let mut renderer = <iced::Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            None,
        )
        .await
        .unwrap();
        let size = iced::Size::new(width as f32, height as f32);
        let theme = app.theme();
        let mut view = app.view();
        let mut tree = Tree::new(view.as_widget());
        let node =
            view.as_widget_mut()
                .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
        let mut messages = Vec::new();
        view.as_widget_mut().update(
            &mut tree,
            &iced::Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            )),
            iced::advanced::Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut iced::advanced::Shell::new(&mut messages),
            &iced::Rectangle::with_size(size),
        );
        if name == "recipe" {
            let x = width as f32 - 40.;
            view.as_widget_mut().update(
                &mut tree,
                &iced::Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Pixels { x: 0., y: -2000. },
                }),
                iced::advanced::Layout::new(&node),
                mouse::Cursor::Available(iced::Point::new(x, 350.)),
                &renderer,
                &mut iced::advanced::clipboard::Null,
                &mut iced::advanced::Shell::new(&mut messages),
                &iced::Rectangle::with_size(size),
            );
        }
        view.as_widget().draw(
            &tree,
            &mut renderer,
            &theme,
            &iced::advanced::renderer::Style::default(),
            iced::advanced::Layout::new(&node),
            mouse::Cursor::Unavailable,
            &iced::Rectangle::with_size(size),
        );
        let pixels = Headless::screenshot(
            &mut renderer,
            iced::Size::new(width, height),
            1.,
            theme.palette().background,
        );
        image::save_buffer(
            directory.join(format!("{name}.png")),
            &pixels,
            width,
            height,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    eprintln!("Theme generator screenshots: {}", directory.display());
}

const LIGHT: CanvasTheme = CanvasTheme::Light;
const DARK: CanvasTheme = CanvasTheme::Dark;

fn opened() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.theme_generator_action(Action::Open);
    app
}
fn act(app: &mut App, event: Action) {
    let _ = app.theme_generator_action(event);
}
fn editor(app: &App) -> &Editor {
    app.theme_library.editor.as_ref().expect("theme editor")
}
fn edit(app: &mut App, target: Target, mode: CanvasTheme, rgb: [u8; 3]) {
    act(app, Action::EditColor(target));
    act(app, Action::Mode(mode));
    let editor = app.theme_library.editor.as_mut().expect("theme editor");
    editor.edit_color(rgb);
}
fn platinum() -> Target {
    Target::Element("Pt".into())
}

#[test]
fn every_target_edits_only_its_color_and_resets_to_the_preset() {
    for theme in ColorTheme::ALL {
        let mut app = opened();
        act(&mut app, Action::Select(Selection::Builtin(theme)));
        let original = editor(&app).palette.clone();
        for target in [
            platinum(),
            Target::Tile("Pt".into()),
            Target::Swatch(Hue::Teal, Row::Strong),
            Target::Swatch(Hue::Teal, Row::Tint),
            Target::Phase(0),
            Target::Phase(1),
        ] {
            assert!(!editor(&app).changed(&target), "{theme} {target:?}");
            let light = if target == Target::Swatch(Hue::Teal, Row::Tint) {
                [225, 240, 210]
            } else {
                [90, 40, 120]
            };
            edit(&mut app, target.clone(), LIGHT, light);
            assert_eq!(target.seed(&editor(&app).palette, LIGHT), light);
            assert!(editor(&app).changed(&target));
            assert!(editor(&app).edited);
            assert!(editor(&app).candidate().is_ok(), "{theme} {target:?}");
            for other in [Target::Element("N".into()), Target::Tile("N".into())] {
                assert!(!editor(&app).changed(&other));
            }
            act(&mut app, Action::ResetColor);
            assert!(!editor(&app).changed(&target));
            assert_eq!(editor(&app).palette, original, "{theme} {target:?}");
        }
    }
}

#[test]
fn dark_follows_light_until_it_is_edited_and_can_follow_again() {
    let mut app = opened();
    let target = platinum();
    let dark = |app: &App| platinum().seed(&editor(app).palette, DARK);
    let matched = |app: &App, light| platinum().dark_match(&editor(app).palette, light);
    edit(&mut app, target.clone(), LIGHT, [20, 90, 160]);
    assert_eq!(dark(&app), matched(&app, [20, 90, 160]));
    edit(&mut app, target.clone(), LIGHT, [160, 60, 20]);
    assert_eq!(dark(&app), matched(&app, [160, 60, 20]));

    edit(&mut app, target.clone(), DARK, [250, 200, 90]);
    assert_eq!(target.seed(&editor(&app).palette, LIGHT), [160, 60, 20]);
    edit(&mut app, target.clone(), LIGHT, [20, 120, 80]);
    assert_eq!(dark(&app), [250, 200, 90], "a chosen dark color stays");

    // Saving and reopening keeps the choice, though the file has no flag for it.
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    act(&mut app, Action::Back);
    act(&mut app, Action::EditColor(target.clone()));
    assert!(!editor(&app).dark_follows(&target));
    edit(&mut app, target.clone(), LIGHT, [120, 20, 80]);
    assert_eq!(dark(&app), [250, 200, 90]);
    act(&mut app, Action::MatchDark);
    assert_eq!(dark(&app), matched(&app, [120, 20, 80]));
    edit(&mut app, target, LIGHT, [20, 90, 160]);
    assert_eq!(dark(&app), matched(&app, [20, 90, 160]));
}

#[test]
fn matched_dark_colors_take_the_dark_lightness_of_the_theme() {
    let mut app = opened();
    let targets = [
        (platinum(), Row::Strong, [20, 90, 160]),
        (Target::Tile("N".into()), Row::Strong, [128; 3]),
        (Target::Phase(0), Row::Strong, [40, 120, 90]),
        (Target::Swatch(Hue::Teal, Row::Tint), Row::Tint, [235; 3]),
    ];
    let chosen = Target::Element("Fe".into());
    let check = |app: &App, tones: reshiki::palette::Tones| {
        let palette = &editor(app).palette;
        for (target, row, light) in &targets {
            assert_eq!(target.seed(palette, LIGHT), *light);
            let dark = target.seed(palette, DARK);
            let l = color_contrast::Oklch::from_rgb(dark).l;
            assert!((l - tones.lightness(*row)).abs() < 0.005, "{target:?} {l}");
            let gray = |[r, g, b]: [u8; 3]| r == g && g == b;
            assert_eq!(gray(dark), gray(*light), "{target:?} {dark:?}");
            assert!(editor(app).dark_follows(target));
        }
        assert_eq!(chosen.seed(palette, DARK), [250, 200, 90]);
        assert!(!editor(app).dark_follows(&chosen));
    };
    act(
        &mut app,
        Action::Select(Selection::Builtin(ColorTheme::Pastel)),
    );
    for (target, _, light) in &targets {
        edit(&mut app, target.clone(), LIGHT, *light);
    }
    edit(&mut app, chosen.clone(), LIGHT, [160, 60, 20]);
    edit(&mut app, chosen.clone(), DARK, [250, 200, 90]);
    check(&app, ColorTheme::Pastel.tones(DARK));

    // A new dark lightness moves the dark colors that follow, and no others.
    let mut generated = ColorTheme::Publication.tones(DARK);
    generated.strong[0] = 0.78;
    act(&mut app, Action::Lightness(DARK, 78.));
    check(&app, generated);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    act(&mut app, Action::Back);
    act(&mut app, Action::Open);
    check(&app, generated);
    generated.strong[0] = 0.74;
    act(&mut app, Action::Lightness(DARK, 74.));
    check(&app, generated);
}

#[test]
fn a_dark_tint_matched_to_any_valid_light_tint_can_be_saved() {
    let theme = ThemeFile::capture(&Document::default());
    for hue in (0..360).step_by(15) {
        for l in [0.55, 0.65, 0.75, 0.85, 0.95, 1.] {
            let light = color_contrast::Oklch {
                l,
                c: 0.2,
                h: f64::from(hue).to_radians(),
            }
            .to_rgb();
            if color_contrast::contrast(light, [0; 3]) < color_contrast::TEXT_TARGET {
                continue;
            }
            let dark = Target::Swatch(Hue::Red, Row::Tint).dark_match(&theme, light);
            assert!(
                color_contrast::contrast(dark, [255; 3]) >= color_contrast::TEXT_TARGET,
                "{light:?} {dark:?}"
            );
        }
    }
}

#[test]
fn clicks_choose_the_label_or_the_tile_that_the_table_shows() {
    let mut app = opened();
    act(&mut app, Action::Element("Pt".into()));
    assert_eq!(editor(&app).target, platinum());
    act(&mut app, Action::Preview(Preview::Tiles));
    assert_eq!(editor(&app).target, Target::Tile("Pt".into()));
    act(&mut app, Action::Element("Au".into()));
    assert_eq!(editor(&app).target, Target::Tile("Au".into()));
    act(&mut app, Action::EditColor(Target::Element("Au".into())));
    assert_eq!(editor(&app).preview, Preview::Labels);
    for query in ["platinum", "78", "pt", " Pt "] {
        act(&mut app, Action::EditColor(Target::Phase(1)));
        act(&mut app, Action::Find(query.into()));
        act(&mut app, Action::FindFirst);
        assert_eq!(editor(&app).target, platinum(), "{query}");
    }
    assert!(!editor(&app).edited, "choosing a color changes nothing");
    for invalid in [Target::Element("Xx".into()), Target::Phase(2)] {
        act(&mut app, Action::EditColor(invalid));
        assert_eq!(editor(&app).target, platinum());
    }
}

#[test]
fn edit_color_opens_the_manager_and_keeps_an_unsaved_draft() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.doc.clone();
    act(&mut app, Action::EditColor(Target::Tile("Pt".into())));
    assert_eq!(app.inspector_tab, InspectorTab::ThemeGenerator);
    assert_eq!(editor(&app).target, Target::Tile("Pt".into()));
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    let draft = editor(&app).palette.clone();
    app.inspector_tab = InspectorTab::Names;
    act(&mut app, Action::EditColor(Target::Phase(0)));
    assert_eq!(editor(&app).palette, draft);
    assert_eq!(editor(&app).target, Target::Phase(0));
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn generating_colors_keeps_hand_edits_in_new_and_reopened_themes() {
    let mut app = opened();
    let tint = Target::Swatch(Hue::Blue, Row::Tint);
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    edit(&mut app, tint.clone(), LIGHT, [220, 235, 250]);
    edit(&mut app, Target::Phase(0), LIGHT, [40, 170, 120]);
    let kept = |app: &App| {
        let palette = &editor(app).palette;
        assert_eq!(platinum().seed(palette, LIGHT), [20, 90, 160]);
        assert_eq!(tint.seed(palette, LIGHT), [220, 235, 250]);
        assert_eq!(Target::Phase(0).seed(palette, LIGHT), [40, 170, 120]);
    };
    act(&mut app, Action::Lightness(LIGHT, 43.));
    kept(&app);
    act(&mut app, Action::Apply);
    act(&mut app, Action::Open);
    act(&mut app, Action::Chroma(LIGHT, 80.));
    act(&mut app, Action::Preset(ColorTheme::Pastel));
    kept(&app);
    let nitrogen = Target::Element("N".into());
    assert!(!editor(&app).changed(&nitrogen));
    act(&mut app, Action::EditColor(platinum()));
    act(&mut app, Action::ResetColor);
    assert!(!editor(&app).changed(&platinum()));

    // A few edits saved on top of a preset, without a recipe, are kept too.
    act(
        &mut app,
        Action::Select(Selection::Builtin(ColorTheme::Presentation)),
    );
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    act(&mut app, Action::Apply);
    act(&mut app, Action::Open);
    act(&mut app, Action::Lightness(LIGHT, 43.));
    assert_eq!(platinum().seed(&editor(&app).palette, LIGHT), [20, 90, 160]);
}

#[test]
fn a_preset_becomes_one_named_copy_that_later_saves_update() {
    let mut app = opened();
    app.appearance.default_color_theme = Some(ColorThemeDefault::Builtin(ColorTheme::Jmol));
    act(
        &mut app,
        Action::Select(Selection::Builtin(ColorTheme::Vesta)),
    );
    assert_eq!(editor(&app).name, "VESTA copy");
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    act(&mut app, Action::Apply);
    let first = app.theme_library.themes()[0].clone();
    assert_eq!(
        (first.name.as_str(), first.base),
        ("VESTA copy", ColorTheme::Vesta)
    );
    let default = ColorThemeDefault::Library {
        id: first.id.clone(),
        name: first.name.clone(),
    };
    assert_eq!(app.appearance.default_color_theme, Some(default.clone()));
    assert_eq!(app.appearance.last_color_theme, Some(default));
    // Everything but the edited color is the preset's.
    for element in reshiki::editing::ELEMENTS.iter().filter(|e| **e != "Pt") {
        for mode in CanvasTheme::ALL {
            assert_eq!(
                first.element_color(element, mode),
                ColorTheme::Vesta.element_color(element, mode)
            );
        }
    }

    edit(&mut app, platinum(), LIGHT, [160, 60, 20]);
    act(&mut app, Action::Apply);
    assert_eq!(app.theme_library.themes().len(), 1);
    let second = app.theme_library.themes()[0].clone();
    assert_eq!(second.id, first.id);
    assert_eq!(platinum().seed(&second, LIGHT), [160, 60, 20]);

    // Undo returns the drawing alone; the editor then opens the latest version.
    let _ = app.update(Message::Undo);
    let embedded = app.tab.doc.custom_theme.clone().unwrap();
    assert_eq!(platinum().seed(&embedded, LIGHT), [20, 90, 160]);
    act(&mut app, Action::Open);
    assert_eq!(editor(&app).palette, second);
    act(&mut app, Action::Back);
    let _ = app.update(Message::New);
    let new = app.tab.doc.custom_theme.clone().unwrap();
    assert_eq!(platinum().seed(&new, LIGHT), [160, 60, 20]);
}

#[test]
fn saving_keeps_object_colors_other_drawings_and_the_file_version_right() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let before = app.tab.doc.clone();
    let atom = app.tab.doc.add_atom("Pt", Point::default());
    let atom = app.tab.doc.atom_mut(atom).unwrap();
    atom.display.color_override = true;
    atom.display.hydrogen_color = Some(Paint::Custom([1, 2, 3]));
    app.changed(before);
    let (first, drawing) = (app.tab.id, app.tab.doc.clone());
    let _ = app.update(Message::New);
    act(
        &mut app,
        Action::EditColor(Target::Swatch(Hue::Blue, Row::Strong)),
    );
    edit(
        &mut app,
        Target::Swatch(Hue::Blue, Row::Strong),
        LIGHT,
        [20, 90, 160],
    );
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.version, reshiki::document::CUSTOM_SWATCHES);
    act(&mut app, Action::Back);

    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(first)));
    assert_eq!(app.tab.doc, drawing, "another drawing keeps its colors");
    act(&mut app, Action::EditColor(platinum()));
    edit(&mut app, platinum(), LIGHT, [160, 60, 20]);
    act(&mut app, Action::Apply);
    assert_eq!(app.tab.doc.atoms, drawing.atoms);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn a_failed_save_or_delete_changes_nothing() {
    let mut app = opened();
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    act(&mut app, Action::Apply);
    edit(&mut app, platinum(), LIGHT, [160, 60, 20]);
    let state = |app: &App| {
        (
            app.tab.doc.clone(),
            app.theme_library.themes().to_vec(),
            app.appearance.default_color_theme.clone(),
            app.appearance.last_color_theme.clone(),
            editor(app).palette.clone(),
        )
    };
    let before = state(&app);
    app.theme_library.fail_writes = true;
    for event in [Action::Apply, Action::Delete] {
        act(&mut app, event);
        assert!(app.error);
        assert_eq!(state(&app), before);
        assert!(editor(&app).edited);
    }
    app.theme_library.fail_writes = false;
    act(&mut app, Action::Apply);
    assert!(!app.error);

    // An unreadable Tint is refused before anything is written.
    let before = state(&app);
    edit(
        &mut app,
        Target::Swatch(Hue::Blue, Row::Tint),
        LIGHT,
        [20, 20, 60],
    );
    act(&mut app, Action::Apply);
    assert!(app.error);
    let after = state(&app);
    assert_eq!((after.0, after.1, after.2), (before.0, before.1, before.2));
    // The generation controls still work meanwhile.
    let nitrogen = Target::Element("N".into());
    let old = nitrogen.seed(&editor(&app).palette, LIGHT);
    act(&mut app, Action::Lightness(LIGHT, 30.));
    assert_ne!(nitrogen.seed(&editor(&app).palette, LIGHT), old);
    act(&mut app, Action::FixTint);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
}

#[test]
fn themes_from_other_files_never_replace_a_library_theme() {
    let mut app = opened();
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    act(&mut app, Action::Apply);
    let saved = app.theme_library.themes()[0].clone();
    // The same file again is the same theme.
    app.review_imported_theme(saved.clone());
    assert!(matches!(editor(&app).selection, Selection::Saved { .. }));
    assert!(!editor(&app).edited);
    // Another version with its ID becomes a theme of its own.
    let mut other = saved.clone();
    other
        .light
        .elements
        .insert("Pt".into(), ColorValue::Rgb([160, 60, 20]));
    app.review_imported_theme(other);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.theme_library.themes().len(), 2);
    assert!(app.theme_library.themes().contains(&saved));

    // A drawing's theme that this library lacks is a new theme here.
    let mut embedded = saved;
    embedded.id = "from-a-colleague".into();
    embedded.name = "Group colors".into();
    let mut doc = Document::default();
    embedded.apply(&mut doc).unwrap();
    let editor = Editor::new(&doc, 0, app.theme_library.themes());
    assert_eq!(editor.selection, Selection::Draft);
    assert_ne!(editor.palette.id, "from-a-colleague");
    assert_eq!(editor.name, "Group colors");
}

#[test]
fn escape_and_edit_color_continue_the_same_draft() {
    let mut app = opened();
    let drawing = app.tab.doc.clone();
    edit(&mut app, Target::Element("N".into()), LIGHT, [20, 90, 160]);
    let _ = app.update(Message::Escape);
    assert!(app.theme_library.editor.is_none());
    act(&mut app, Action::EditColor(platinum()));
    edit(&mut app, platinum(), LIGHT, [160, 60, 20]);
    let _ = app.update(Message::Escape);
    assert_eq!(app.theme_library.set_aside.len(), 1);
    act(&mut app, Action::Open);
    let palette = &editor(&app).palette;
    assert_eq!(
        Target::Element("N".into()).seed(palette, LIGHT),
        [20, 90, 160]
    );
    assert_eq!(platinum().seed(palette, LIGHT), [160, 60, 20]);
    assert_eq!(app.tab.doc, drawing);
    assert!(app.theme_library.themes().is_empty());

    act(&mut app, Action::Discard);
    assert!(!editor(&app).edited);
    assert!(!editor(&app).changed(&platinum()));
    let _ = app.update(Message::Escape);
    assert!(app.theme_library.set_aside.is_empty());
}

#[test]
fn every_way_out_keeps_a_draft_and_only_its_drawing_continues_it() {
    let leave: [fn(&mut App); 3] = [
        |app| {
            let _ = app.update(Message::Inspector(InspectorTab::Properties));
        },
        |app| {
            app.tab
                .doc
                .add_atom("O", reshiki::document::Point::default());
            let _ = app.update(Message::New);
        },
        |app| app.show_opened(Document::default(), Some("other.rsk".into())),
    ];
    for (index, leave) in leave.into_iter().enumerate() {
        let mut app = opened();
        let first = app.tab.id;
        edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
        let draft = editor(&app).palette.clone();
        leave(&mut app);
        assert!(app.theme_library.editor.is_none(), "route {index}");
        assert_eq!(app.theme_library.set_aside.len(), 1, "route {index}");
        act(&mut app, Action::EditColor(platinum()));
        assert_eq!(
            editor(&app).palette == draft,
            index == 0,
            "another drawing starts from its own theme, route {index}"
        );
        if index == 0 {
            continue;
        }
        // Another drawing can still ask for it, and then it belongs there.
        act(&mut app, Action::Restore(0));
        assert_eq!(editor(&app).palette, draft);
        if index == 1 {
            act(&mut app, Action::Back);
            let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(first)));
            act(&mut app, Action::Open);
            assert_ne!(editor(&app).palette, draft);
        }
    }
}

#[test]
fn the_predict_overlay_returns_to_the_open_draft() {
    let mut app = opened();
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    let draft = editor(&app).palette.clone();
    let _ = app.update(Message::Inspector(InspectorTab::Predict));
    assert_eq!(app.inspector_tab, InspectorTab::Predict);
    assert!(!app.editing_theme_draft(), "the overlay is in front");
    let _ = app.update(Message::Nmr(crate::app::nmr::Action::Undock));
    assert_eq!(app.inspector_tab, InspectorTab::ThemeGenerator);
    assert_eq!(editor(&app).palette, draft);
    assert!(app.theme_library.set_aside.is_empty());

    // Going on from the overlay to an ordinary tab leaves the editor.
    let _ = app.update(Message::Inspector(InspectorTab::Predict));
    let _ = app.update(Message::Inspector(InspectorTab::Properties));
    assert!(app.theme_library.editor.is_none());
    assert_eq!(app.theme_library.set_aside.len(), 1);
}

#[test]
fn the_footer_says_what_each_save_button_affects() {
    let mut app = opened();
    let note = |app: &App| app.theme_library.save_note(editor(app), &app.status);
    let says = |save: &str| Some(format!("{save} applies here and to new drawings"));
    assert_eq!(note(&app), says("Create theme"));
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    assert_eq!(note(&app), says("Create theme"));
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    assert_eq!(note(&app), None, "the status reports the save");
    act(&mut app, Action::Open);
    assert_eq!(note(&app), says("Use theme"));
    act(&mut app, Action::Name("Mine".into()));
    assert_eq!(note(&app), says("Update theme"));
}

#[test]
fn drafts_of_other_themes_are_listed_and_deleted_with_their_theme() {
    let mut app = opened();
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    let first = editor(&app).palette.clone();
    act(
        &mut app,
        Action::Select(Selection::Builtin(ColorTheme::Jmol)),
    );
    edit(&mut app, platinum(), LIGHT, [160, 60, 20]);
    let second = editor(&app).palette.clone();
    act(&mut app, Action::Restore(0));
    assert_eq!(editor(&app).palette, first);
    act(&mut app, Action::Restore(0));
    assert_eq!(editor(&app).palette, second);
    assert_eq!(app.theme_library.set_aside.len(), 1);

    act(&mut app, Action::Apply);
    assert_eq!(
        app.theme_library.set_aside.len(),
        1,
        "the other draft stays"
    );
    edit(&mut app, platinum(), LIGHT, [20, 120, 80]);
    act(
        &mut app,
        Action::Select(Selection::Builtin(ColorTheme::Vesta)),
    );
    assert_eq!(app.theme_library.set_aside.len(), 2);
    let saved = app.theme_library.themes()[0].clone();
    act(
        &mut app,
        Action::Select(Selection::Saved {
            id: saved.id,
            name: saved.name,
        }),
    );
    act(&mut app, Action::Delete);
    assert_eq!(app.theme_library.set_aside.len(), 1);
    assert_eq!(app.theme_library.set_aside[0].palette, first);
    assert!(app.appearance.default_color_theme.is_none());
}

#[test]
fn a_draft_of_an_older_version_becomes_a_theme_of_its_own() {
    let mut app = opened();
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    act(&mut app, Action::Apply);
    edit(&mut app, platinum(), LIGHT, [160, 60, 20]);
    act(&mut app, Action::Back);
    let mut newer = app.theme_library.themes()[0].clone();
    newer
        .light
        .elements
        .insert("N".into(), ColorValue::Rgb([1, 2, 3]));
    app.theme_library.persist(newer.clone()).unwrap();
    act(&mut app, Action::Open);
    assert_eq!(platinum().seed(&editor(&app).palette, LIGHT), [160, 60, 20]);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.theme_library.themes().len(), 2);
    assert!(app.theme_library.themes().contains(&newer));
}

#[test]
fn an_older_import_never_replaces_the_saved_one() {
    for edit_second in [false, true] {
        let mut app = opened();
        let mut file = ThemeFile::capture(&Document::default());
        file.id = "from-a-colleague".into();
        file.name = "Group colors".into();
        let colors = |app: &App| platinum().seed(&editor(app).palette, LIGHT);
        app.review_imported_theme(file.clone());
        act(&mut app, Action::EditColor(platinum()));
        act(&mut app, Action::Use([20, 90, 160]));
        app.review_imported_theme(file.clone());
        if edit_second {
            act(&mut app, Action::Use([160, 60, 20]));
        }
        act(&mut app, Action::Apply);
        assert!(!app.error, "{}", app.status);
        let saved = app.theme_library.themes().to_vec();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, file.id);

        act(&mut app, Action::Restore(0));
        assert_eq!(colors(&app), [20, 90, 160]);
        assert_eq!(app.status, separate_status("Group colors 2"));
        assert_eq!(
            app.theme_library.save_command(editor(&app)).0,
            "Create theme"
        );
        // No step back or forward has the saved theme's ID.
        let id = editor(&app).palette.id.clone();
        assert_ne!(id, file.id);
        for event in [
            Action::Undo,
            Action::Redo,
            Action::Use([90, 40, 120]),
            Action::Undo,
            Action::Discard,
            Action::Undo,
            Action::Redo,
            Action::Undo,
        ] {
            act(&mut app, event);
            assert_eq!(editor(&app).palette.id, id);
        }
        assert_eq!(colors(&app), [20, 90, 160]);
        act(&mut app, Action::Apply);
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.theme_library.themes().len(), 2);
        assert!(app.theme_library.themes().contains(&saved[0]));

        // Later saves update the new theme, also after leaving it.
        act(&mut app, Action::Use([90, 40, 120]));
        act(&mut app, Action::Back);
        act(&mut app, Action::Open);
        assert_eq!(editor(&app).palette.id, id);
        assert_eq!(
            app.theme_library.save_command(editor(&app)).0,
            "Update theme"
        );
        act(&mut app, Action::Apply);
        assert_eq!(app.theme_library.themes().len(), 2);
        assert!(app.theme_library.themes().contains(&saved[0]));
    }
}

#[test]
fn deleting_a_saved_import_keeps_the_edits_of_another_one() {
    let mut app = opened();
    let mut file = ThemeFile::capture(&Document::default());
    file.id = "from-a-colleague".into();
    file.name = "Group colors".into();
    app.review_imported_theme(file.clone());
    act(&mut app, Action::EditColor(platinum()));
    act(&mut app, Action::Use([20, 90, 160]));
    app.review_imported_theme(file);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    // The saved theme's own edits still go with it.
    act(&mut app, Action::Use([160, 60, 20]));
    act(&mut app, Action::Back);
    act(&mut app, Action::Open);
    act(&mut app, Action::Delete);
    assert!(!app.error, "{}", app.status);
    assert!(app.theme_library.themes().is_empty());
    assert_eq!(app.theme_library.set_aside.len(), 1);

    act(&mut app, Action::Restore(0));
    assert_eq!(platinum().seed(&editor(&app).palette, LIGHT), [20, 90, 160]);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.theme_library.themes().len(), 1);
}

#[test]
fn discarding_a_separated_draft_keeps_its_name_distinct() {
    let long = "é".repeat(80);
    let long_numbered = format!("{} 2", "é".repeat(78));
    for (file_name, renamed, numbered) in [
        ("Group colors", None, "Group colors 2"),
        ("Group colors", Some("Mine"), "Group colors 2"),
        ("Group colors ", None, "Group colors 2"),
        (long.as_str(), None, long_numbered.as_str()),
    ] {
        let mut app = opened();
        let mut file = ThemeFile::capture(&Document::default());
        file.id = "from-a-colleague".into();
        file.name = file_name.into();
        app.review_imported_theme(file.clone());
        if let Some(name) = renamed {
            act(&mut app, Action::Name(name.into()));
        }
        app.review_imported_theme(file);
        act(&mut app, Action::Apply);
        assert!(!app.error, "{}", app.status);
        act(&mut app, Action::Restore(0));
        let separate = renamed.unwrap_or(numbered);
        assert_eq!(editor(&app).name, separate);
        for (event, expected) in [
            (Action::Discard, numbered),
            (Action::Undo, separate),
            (Action::Redo, numbered),
        ] {
            act(&mut app, event);
            assert_eq!(editor(&app).name, expected);
            assert!(editor(&app).candidate().is_ok());
        }
    }
    // Only numbered names are shortened, never one that was typed.
    let typed = "a".repeat(90);
    assert_eq!(unique_name(&typed, &[]), typed);
}

#[test]
fn hues_saved_from_the_drawing_leave_another_import_alone() {
    let mut app = opened();
    let mut file = ThemeFile::capture(&Document::default());
    file.id = "from-a-colleague".into();
    app.review_imported_theme(file.clone());
    let swatch = Target::Swatch(Hue::Blue, Row::Strong);
    act(&mut app, Action::EditColor(swatch.clone()));
    act(&mut app, Action::Use([20, 90, 160]));
    let draft = editor(&app).palette.clone();
    app.review_imported_theme(file);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);

    let mut hues = Hues::of(&app.tab.doc);
    hues.set(Hue::Blue, 300);
    assert!(app.save_edited_hues(hues));
    assert_eq!(editor(&app).palette.hues, hues, "the saved theme follows");
    act(&mut app, Action::Restore(0));
    let restored = &editor(&app).palette;
    assert_eq!(swatch.seed(restored, LIGHT), [20, 90, 160]);
    assert_eq!(restored.hues, draft.hues);
    assert_eq!(
        (&restored.light, &restored.dark),
        (&draft.light, &draft.dark)
    );
}

#[test]
fn an_open_draft_never_replaces_a_version_saved_meanwhile() {
    let mut app = opened();
    act(&mut app, Action::EditColor(platinum()));
    act(&mut app, Action::Use([20, 90, 160]));
    act(&mut app, Action::Apply);
    act(&mut app, Action::Use([160, 60, 20]));
    let mut newer = app.theme_library.themes()[0].clone();
    newer
        .light
        .elements
        .insert("N".into(), ColorValue::Rgb([1, 2, 3]));
    app.theme_library.persist(newer.clone()).unwrap();
    assert_eq!(
        app.theme_library.save_command(editor(&app)).0,
        "Create theme"
    );

    // A save that fails leaves the draft as it was, with its Undo.
    let state = |app: &App| {
        let editor = editor(app);
        (
            editor.palette.clone(),
            editor.name.clone(),
            editor.selection.clone(),
            editor.history.len(),
            editor.edited,
        )
    };
    let before = state(&app);
    assert_eq!(before.3, 1);
    app.theme_library.fail_writes = true;
    act(&mut app, Action::Apply);
    assert!(app.error);
    assert_eq!(state(&app), before);
    app.theme_library.fail_writes = false;
    act(&mut app, Action::Name(String::new()));
    let invalid = state(&app);
    act(&mut app, Action::Apply);
    assert!(app.error);
    assert_eq!(state(&app), invalid);
    act(&mut app, Action::Undo);
    assert_eq!(state(&app), before);
    assert_eq!(app.theme_library.themes(), [newer.clone()]);

    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    let saved = editor(&app);
    assert_eq!(platinum().seed(&saved.palette, LIGHT), [160, 60, 20]);
    assert_ne!(saved.palette.id, newer.id);
    assert_ne!(saved.name, newer.name);
    assert!(matches!(saved.selection, Selection::Saved { .. }));
    assert_eq!(app.theme_library.themes().len(), 2);
    assert!(app.theme_library.themes().contains(&newer));
}

#[test]
fn undo_belongs_to_the_editor_only_while_it_shows_unsaved_edits() {
    let mut app = opened();
    assert!(!app.editing_theme_draft());
    edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
    assert!(app.editing_theme_draft());
    let _ = app.update(Message::Inspector(InspectorTab::Names));
    assert!(!app.editing_theme_draft(), "the drawing is in front");
    act(&mut app, Action::Open);
    assert!(app.editing_theme_draft());
    act(&mut app, Action::Apply);
    assert!(!app.editing_theme_draft());
}

/// A color picked in the color editor, as the app receives it.
fn pick(app: &mut App, color: &str) {
    act(
        app,
        Action::Color(color_editor::Action::HexInput(color.into())),
    );
    act(app, Action::Color(color_editor::Action::HexSubmit));
}

#[test]
fn orbital_phases_are_edited_saved_and_reset_like_other_colors() {
    let mut app = opened();
    edit(&mut app, Target::Phase(0), LIGHT, [0x28, 0xAA, 0x78]);
    edit(&mut app, Target::Phase(1), DARK, [0xEB, 0x73, 0xC3]);
    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    let phases = |mode| reshiki::canvas_theme::orbital_phases_on(&app.tab.doc, mode);
    assert_eq!(phases(LIGHT)[0], [0x28, 0xAA, 0x78]);
    assert_eq!(phases(DARK)[1], [0xEB, 0x73, 0xC3]);
    for phase in [0, 1] {
        act(&mut app, Action::EditColor(Target::Phase(phase)));
        act(&mut app, Action::ResetColor);
    }
    for mode in CanvasTheme::ALL {
        assert!(editor(&app).palette.palette(mode).orbital_phases.is_none());
    }
}

#[test]
fn revert_restores_the_stored_colors_of_both_canvases_exactly() {
    for target in [
        platinum(),
        Target::Tile("Pt".into()),
        Target::Swatch(Hue::Teal, Row::Strong),
        Target::Swatch(Hue::Teal, Row::Tint),
        Target::Phase(1),
    ] {
        let light = if matches!(target, Target::Swatch(_, Row::Tint)) {
            "#E1F0D2"
        } else {
            "#5A2878"
        };
        // The preset, whose dark color does not match its light one, and a
        // saved theme with authored OKLCH data and a hand-picked neighbor.
        let mut app = opened();
        act(
            &mut app,
            Action::Select(Selection::Builtin(ColorTheme::Presentation)),
        );
        for saved in [false, true] {
            if saved {
                let mut theme = ThemeFile::capture(&Document::default());
                theme.id = "authored".into();
                theme.name = "Authored".into();
                let value = ColorValue::Oklch {
                    oklch: [0.45, 0.1, 300.],
                };
                for mode in CanvasTheme::ALL {
                    let palette = theme.palette_mut(mode);
                    palette.elements.insert("Pt".into(), value.clone());
                    palette.tile_seeds.insert("Pt".into(), value.clone());
                    palette.strong.insert(Hue::Teal, value.clone());
                }
                app.theme_library.persist(theme.clone()).unwrap();
                act(
                    &mut app,
                    Action::Select(Selection::Saved {
                        id: theme.id,
                        name: theme.name,
                    }),
                );
            }
            act(&mut app, Action::EditColor(target.clone()));
            act(&mut app, Action::Mode(LIGHT));
            let original = editor(&app).palette.clone();
            assert!(!editor(&app).can_revert());
            pick(&mut app, light);
            assert_ne!(editor(&app).palette, original);
            act(&mut app, Action::Mode(DARK));
            act(&mut app, Action::Mode(LIGHT));
            assert!(editor(&app).can_revert());
            act(&mut app, Action::Revert);
            assert_eq!(editor(&app).palette, original, "{target:?} saved {saved}");
            assert!(!editor(&app).edited);
            assert!(!editor(&app).can_revert());
            // The color editor's own Revert does the same.
            pick(&mut app, light);
            act(&mut app, Action::Color(color_editor::Action::Revert));
            assert_eq!(editor(&app).palette, original, "{target:?} saved {saved}");
        }
    }
}

#[test]
fn revert_keeps_a_color_chosen_for_the_other_canvas() {
    let mut app = opened();
    act(&mut app, Action::EditColor(platinum()));
    let seed = |app: &App, mode| platinum().seed(&editor(app).palette, mode);
    let original = CanvasTheme::ALL.map(|mode| seed(&app, mode));
    pick(&mut app, "#5A2878");
    act(&mut app, Action::Mode(DARK));
    pick(&mut app, "#FAC85A");
    act(&mut app, Action::Mode(LIGHT));
    act(&mut app, Action::Revert);
    assert_eq!(seed(&app, LIGHT), original[0]);
    assert_eq!(seed(&app, DARK), [0xFA, 0xC8, 0x5A]);
    assert!(editor(&app).edited);

    pick(&mut app, "#5A2878");
    act(&mut app, Action::Mode(DARK));
    act(&mut app, Action::Revert);
    assert_eq!(seed(&app, LIGHT), [0x5A, 0x28, 0x78]);
    assert_eq!(seed(&app, DARK), original[1]);
}

#[test]
fn undo_steps_back_through_draft_edits_without_touching_the_drawing() {
    let mut app = opened();
    let drawing = app.tab.doc.clone();
    let start = editor(&app).palette.clone();
    act(&mut app, Action::EditColor(platinum()));
    pick(&mut app, "#5A2878");
    pick(&mut app, "#5A2879");
    let picked = editor(&app).palette.clone();
    assert_eq!(editor(&app).history.len(), 1, "a drag is one step");
    act(&mut app, Action::EditColor(Target::Phase(0)));
    pick(&mut app, "#28AA78");
    act(&mut app, Action::Lightness(LIGHT, 43.));
    act(&mut app, Action::Undo);
    act(&mut app, Action::Undo);
    assert_eq!(editor(&app).palette, picked);
    act(&mut app, Action::Undo);
    assert_eq!(editor(&app).palette, start);
    assert_eq!(editor(&app).target, platinum());
    assert!(!editor(&app).edited);
    act(&mut app, Action::Undo);
    assert_eq!(editor(&app).palette, start);
    assert!(!editor(&app).references.is_empty());
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn quick_changes_of_different_color_controls_are_separate_steps() {
    let mut app = opened();
    let start = editor(&app).palette.clone();
    act(
        &mut app,
        Action::Color(color_editor::Action::SetChroma(0.05)),
    );
    act(
        &mut app,
        Action::Color(color_editor::Action::SetChroma(0.08)),
    );
    let chroma = editor(&app).palette.clone();
    act(&mut app, Action::Color(color_editor::Action::SetHue(2.)));
    let hue = editor(&app).palette.clone();
    assert_ne!(chroma, hue);
    assert_eq!(editor(&app).history.len(), 2, "one drag, then another");
    for (step, expected) in [
        (Action::Undo, &chroma),
        (Action::Undo, &start),
        (Action::Redo, &chroma),
        (Action::Redo, &hue),
    ] {
        act(&mut app, step);
        assert_eq!(editor(&app).palette, *expected);
    }

    // The numeric fields share their actions, but each channel is its own.
    act(
        &mut app,
        Action::Color(color_editor::Action::StepChannel(1, -0.03)),
    );
    act(
        &mut app,
        Action::Color(color_editor::Action::StepChannel(2, 30.)),
    );
    assert_eq!(editor(&app).history.len(), 4);
}

#[test]
fn quick_light_and_dark_generation_changes_are_separate_steps() {
    for change in [Action::Lightness, Action::Chroma] {
        let mut app = opened();
        let start = editor(&app).recipe.clone();
        act(&mut app, change(LIGHT, 42.));
        act(&mut app, change(LIGHT, 43.));
        let light = editor(&app).recipe.clone();
        act(&mut app, change(DARK, 78.));
        assert_ne!(editor(&app).recipe, light);
        act(&mut app, Action::Undo);
        assert_eq!(editor(&app).recipe, light);
        act(&mut app, Action::Undo);
        assert_eq!(editor(&app).recipe, start);
    }
}

#[test]
fn undo_brings_discarded_edits_back_in_one_step() {
    let mut app = opened();
    let drawing = app.tab.doc.clone();
    let start = editor(&app).palette.clone();
    act(&mut app, Action::Discard);
    assert!(editor(&app).history.is_empty(), "nothing to discard");

    act(&mut app, Action::Use([20, 90, 160]));
    act(&mut app, Action::EditColor(platinum()));
    act(&mut app, Action::Use([160, 60, 20]));
    act(&mut app, Action::Name("Mine".into()));
    let draft = editor(&app).palette.clone();
    for discard in [Action::Discard, Action::Redo] {
        act(&mut app, discard);
        assert_eq!(editor(&app).palette, start);
        assert_ne!(editor(&app).name, "Mine");
        assert!(!editor(&app).edited);
        assert!(app.editing_theme_draft(), "Undo stays with the theme");
        act(&mut app, Action::Undo);
        assert_eq!(editor(&app).palette, draft);
        assert_eq!(editor(&app).name, "Mine");
        assert!(editor(&app).edited);
    }
    assert_eq!(app.tab.doc, drawing);

    act(&mut app, Action::Back);
    assert!(app.status.ends_with("until you quit"), "{}", app.status);
}

#[test]
fn the_original_color_beside_hex_survives_canvas_switches_and_undo() {
    let mut app = opened();
    act(&mut app, Action::EditColor(platinum()));
    let start = CanvasTheme::ALL.map(|mode| platinum().seed(&editor(&app).palette, mode));
    // What its button would bring back; nothing while the color is the original.
    let original = |app: &App| {
        let mut color = editor(app).color.clone();
        color.update(color_editor::Action::Revert)
    };
    act(&mut app, Action::Use([20, 90, 160]));
    for (mode, start) in [(DARK, start[1]), (LIGHT, start[0])] {
        act(&mut app, Action::Mode(mode));
        assert_eq!(original(&app), Some(start));
    }
    act(&mut app, Action::Use([160, 60, 20]));
    act(&mut app, Action::Undo);
    assert_eq!(original(&app), Some(start[0]));
    act(&mut app, Action::Undo);
    assert_eq!(original(&app), None);
    act(&mut app, Action::Redo);
    assert_eq!(original(&app), Some(start[0]));

    // Another target, a return to this one and a reload start over.
    act(&mut app, Action::EditColor(Target::Phase(0)));
    assert_eq!(original(&app), None);
    act(&mut app, Action::EditColor(platinum()));
    assert_eq!(original(&app), None);
    act(&mut app, Action::Use([90, 40, 120]));
    assert_eq!(original(&app), Some([20, 90, 160]));
    act(&mut app, Action::Discard);
    assert_eq!(original(&app), None);
}

#[test]
fn sample_molecules_show_a_draft_that_cannot_be_saved_yet() {
    let mut app = opened();
    let drawing = app.tab.doc.clone();
    let tint = Target::Swatch(Hue::Teal, Row::Tint);
    let colors = [(LIGHT, [0x30; 3]), (DARK, [0xEE; 3])];
    for (mode, color) in colors {
        edit(&mut app, tint.clone(), mode, color);
    }
    edit(&mut app, Target::Element("N".into()), LIGHT, [120, 40, 90]);
    act(&mut app, Action::EditColor(tint));
    act(&mut app, Action::Name(String::new()));
    for (mode, color) in colors {
        let molecule = editor(&app).sample_molecule(mode);
        let fill = molecule.ring_fills.first().expect("a filled ring");
        assert_eq!(Palette::of(&molecule).rgb(fill.color), color);
        let theme = molecule.custom_theme.as_ref().expect("the draft");
        assert_eq!(theme.element_color("N", LIGHT), [120, 40, 90]);
    }
    // Saving still refuses it.
    assert!(editor(&app).candidate().is_err());
    act(&mut app, Action::Apply);
    assert!(app.theme_library.themes().is_empty());
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn preview_contrast_is_rounded_down() {
    let gray = [112; 3];
    let ratio = color_contrast::contrast(gray, [255; 3]);
    assert!((4.95..5.).contains(&ratio), "{ratio}");
    assert_eq!(contrast_note(gray, [255; 3]), "Contrast 4.9:1");
}

#[tokio::test]
async fn generate_palette_shows_unscrolled_at_the_minimum_size() {
    use crate::app::drawing_polish_qa::Ui;
    for size in [reshiki::MIN_DESKTOP_SIZE, iced::Size::new(1280., 820.)] {
        let mut app = opened();
        app.window_size = size;
        let mut ui = Ui::new(size, false).await;
        // Following and hand-chosen dark colors, with the unsaved-changes row.
        for mode in [LIGHT, DARK] {
            edit(&mut app, platinum(), mode, [120, 110, 150]);
            let nodes = ui.semantics(&app).nodes;
            for id in [
                "color-editor-chroma",
                "color-editor-hue",
                "theme-recipe",
                "theme-save",
            ] {
                let node = nodes.iter().find(|node| node.id == id).expect(id);
                let visible = node.visible_bounds.expect(id);
                assert!(
                    visible.height > node.bounds.height - 0.5,
                    "{id} at {size:?}"
                );
            }
            assert_eq!(
                nodes.iter().any(|node| node.id == "theme-match-dark"),
                mode == DARK
            );
        }
    }
}

#[tokio::test]
async fn text_buttons_and_the_theme_list_are_accessible() {
    use crate::app::drawing_polish_qa::Ui;
    let size = iced::Size::new(1280., 820.);
    let mut app = opened();
    for theme in [ColorTheme::Pastel, ColorTheme::Presentation] {
        edit(&mut app, platinum(), LIGHT, [20, 90, 160]);
        act(&mut app, Action::Select(Selection::Builtin(theme)));
    }
    let tint = Target::Swatch(Hue::Teal, Row::Tint);
    edit(&mut app, tint, LIGHT, [0x30; 3]);
    act(&mut app, Action::Recipe);
    let nodes = Ui::new(size, false).await.semantics(&app).nodes;
    let name = |id: &str| {
        let mut found = nodes.iter().filter(|node| node.id == id);
        let node = found.next().expect(id);
        assert!(node.enabled, "{id}");
        assert!(found.next().is_none(), "{id} is not unique");
        node.name.as_str()
    };
    for (id, expected) in [
        ("theme-back", "Back to drawing"),
        ("theme-select", "Theme to edit"),
        ("theme-reference", "Reference theme"),
        ("theme-tint-fix", "Use nearest readable color"),
        ("theme-discard", "Discard unsaved changes"),
        ("theme-preset-presentation", "Use Presentation settings"),
        ("theme-preset-pastel", "Use Pastel settings"),
    ] {
        assert_eq!(name(id), expected);
    }
    let restore = [0, 1].map(|index| name(&format!("theme-draft-restore-{index}")));
    assert!(restore.iter().all(|name| name.starts_with("Restore ")));
    assert_ne!(restore[0], restore[1]);
}

#[test]
fn redo_mirrors_undo_until_the_next_edit() {
    let mut app = opened();
    let drawing = app.tab.doc.clone();
    let start = editor(&app).palette.clone();
    act(&mut app, Action::EditColor(platinum()));
    pick(&mut app, "#5A2878");
    let picked = editor(&app).palette.clone();
    act(&mut app, Action::Name("Mine".into()));
    act(&mut app, Action::Undo);
    act(&mut app, Action::Undo);
    assert_eq!(editor(&app).palette, start);
    assert!(!editor(&app).edited);
    assert!(app.editing_theme_draft(), "there is an edit to redo");

    // Looking around, and input that picks no color, keep Redo.
    act(&mut app, Action::EditColor(Target::Phase(0)));
    act(&mut app, Action::Mode(DARK));
    act(&mut app, Action::Preview(Preview::Rings));
    for event in [
        color_editor::Action::ToggleLock,
        color_editor::Action::ToggleLock,
        color_editor::Action::HexInput("#1".into()),
        color_editor::Action::HexUnfocus,
    ] {
        act(&mut app, Action::Color(event));
    }
    assert!(editor(&app).history.is_empty());
    act(&mut app, Action::Redo);
    assert_eq!(editor(&app).palette, picked);
    assert!(editor(&app).edited);
    act(&mut app, Action::Redo);
    assert_eq!(editor(&app).name, "Mine");
    act(&mut app, Action::Redo);
    assert_eq!(editor(&app).name, "Mine");

    act(&mut app, Action::Undo);
    act(&mut app, Action::Lightness(LIGHT, 43.));
    assert!(editor(&app).redo.is_empty());
    assert_eq!(app.tab.doc, drawing);

    act(&mut app, Action::Apply);
    assert!(!app.error, "{}", app.status);
    assert!(!app.editing_theme_draft());
}

#[test]
fn draft_history_is_bounded() {
    let mut app = opened();
    for index in 0..HISTORY_LIMIT + 5 {
        // Alternate the kind of edit, so that no two make one step.
        act(
            &mut app,
            if index % 2 == 0 {
                Action::Name(format!("Name {index}"))
            } else {
                Action::Lightness(LIGHT, 30. + (index % 40) as f64)
            },
        );
    }
    assert_eq!(editor(&app).history.len(), HISTORY_LIMIT);
}

#[test]
fn a_saved_color_is_used_exactly_and_undone_without_touching_the_drawing() {
    let mut app = opened();
    let (first, second) = ([90, 40, 120], [20, 90, 160]);
    app.appearance.saved_colors = [("Metal", first), ("Ligand", second)]
        .map(|(name, rgb)| crate::appearance::SavedColor {
            name: name.into(),
            rgb,
        })
        .into();
    let drawing = app.tab.doc.clone();
    let start = editor(&app).palette.clone();
    let seeds =
        |app: &App| CanvasTheme::ALL.map(|mode| platinum().seed(&editor(app).palette, mode));
    act(&mut app, Action::EditColor(platinum()));
    act(&mut app, Action::Use(first));
    assert_eq!(seeds(&app), [first, platinum().dark_match(&start, first)]);
    // Two quick choices are two steps, and the color in use is no edit.
    act(&mut app, Action::Use(second));
    act(&mut app, Action::Use(second));
    assert_eq!(seeds(&app), [second, platinum().dark_match(&start, second)]);
    assert_eq!(editor(&app).history.len(), 2);
    act(&mut app, Action::Undo);
    assert_eq!(seeds(&app), [first, platinum().dark_match(&start, first)]);
    act(&mut app, Action::Undo);
    assert_eq!(editor(&app).palette, start);
    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.appearance.saved_colors.len(), 2);
}

/// Changes hue and chroma without unlocking, which gives the theme's lightness.
fn change_hue_and_chroma(app: &mut App, lightness: f64) {
    assert!(editor(app).color.is_locked());
    let start = editor(app).color.color();
    for event in [
        color_editor::Action::StepHue(40.),
        color_editor::Action::SetChroma(0.02),
    ] {
        act(app, Action::Color(event));
        let editor = editor(app);
        let picked = editor.color.color();
        assert_eq!(editor.target.seed(&editor.palette, editor.mode), picked);
        // Whole RGB bytes round the lightness a little.
        let drawn = color_contrast::Oklch::from_rgb(picked).l;
        assert!((drawn - lightness).abs() < 0.005, "{drawn} {lightness}");
    }
    assert_ne!(editor(app).color.color(), start);
}

#[test]
fn every_target_locks_to_the_lightness_of_its_theme_canvas_and_role() {
    for mode in CanvasTheme::ALL {
        let mut app = opened();
        act(
            &mut app,
            Action::Select(Selection::Builtin(ColorTheme::Pastel)),
        );
        act(&mut app, Action::Mode(mode));
        for (target, row) in [
            (platinum(), Row::Strong),
            (Target::Swatch(Hue::Teal, Row::Tint), Row::Tint),
            (Target::Tile("N".into()), Row::Strong),
            (Target::Swatch(Hue::Teal, Row::Strong), Row::Strong),
            (Target::Phase(0), Row::Strong),
        ] {
            let palette = editor(&app).palette.clone();
            act(&mut app, Action::EditColor(target));
            assert_eq!(editor(&app).palette, palette, "choosing changes no color");
            change_hue_and_chroma(&mut app, ColorTheme::Pastel.tones(mode).lightness(row));
        }
    }
}

#[test]
fn the_locked_lightness_follows_generation_and_undo() {
    let mut app = opened();
    let original = editor(&app).palette.tones(LIGHT).lightness(Row::Strong);
    assert_ne!(original, 0.43);
    act(&mut app, Action::Lightness(LIGHT, 43.));
    act(&mut app, Action::Undo);
    change_hue_and_chroma(&mut app, original);
    act(&mut app, Action::Lightness(LIGHT, 43.));
    change_hue_and_chroma(&mut app, 0.43);
}

#[test]
fn a_used_color_is_exact_and_leaves_the_locked_lightness_to_the_theme() {
    let mut app = opened();
    act(&mut app, Action::Lightness(LIGHT, 43.));
    for color in [[0; 3], [255; 3], [240, 208, 32], [90, 40, 120]] {
        act(&mut app, Action::Use(color));
        let shown = editor(&app);
        assert_eq!(shown.target.seed(&shown.palette, LIGHT), color);
        assert_eq!(shown.color.color(), color);
        change_hue_and_chroma(&mut app, 0.43);
    }
}

#[test]
fn reusable_colors_are_those_displayed_and_leave_out_empty_sources() {
    let mut app = opened();
    app.appearance.saved_colors.clear();
    for mode in CanvasTheme::ALL {
        app.tab.doc = Document::default();
        app.tab.revision += 1;
        assert!(app.color_sources().is_empty());
        assert!(app.reusable_colors(editor(&app)).is_none());

        app.tab.doc = preview_molecule();
        app.tab.doc.canvas_theme = mode;
        let ids = app.tab.doc.all_ids();
        let linked = Paint::Palette(Hue::Teal, Row::Tint);
        reshiki::ring_fills::apply(&mut app.tab.doc, &ids, Some(linked));
        app.tab.doc.recent_colors.push([1, 2, 3]);
        app.tab.revision += 1;
        // A linked color is taken as the drawing's own canvas shows it.
        let sources = app.color_sources();
        assert_eq!(
            sources,
            [
                (
                    "Document",
                    vec![(linked.name(), Palette::of(&app.tab.doc).rgb(linked))]
                ),
                ("Recent", vec![("#010203".to_string(), [1, 2, 3])]),
            ]
        );
        assert!(app.reusable_colors(editor(&app)).is_some());
    }
}
