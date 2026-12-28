//! Click the rendered widgets, including their overlays. No message injection
//! between the start of a workflow and the resulting drawing change.
use super::*;
use crate::app::shortcut_focus_tests::style_status::paper;
use reshiki::{
    canvas_theme::ColorTheme,
    document::{Document, Point},
    palette::{Color as Paint, Hue, Row},
};

fn drawing(ui: &mut Ui) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.window_size = ui.viewport.size();
    app.inspector_open = false;
    app.tool = Tool::Select;
    app.tab.fit_to_view = false;
    app.tab.doc = Document::default();
    app.tab.doc.color_theme = ColorTheme::Presentation;
    let a = app.tab.doc.add_atom("N", Point::new(-25., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(25., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.reconcile_molecule_groups();
    app.tab.saved = app.tab.doc.clone();
    app.viewport = paper(ui, &app).size();
    app.tab.camera.center = Point::default();
    app.tab.camera.zoom = 2.;
    app
}

#[track_caller]
fn click(ui: &mut Ui, app: &mut App, id: &str) {
    let bounds = ui.bounds(app, id);
    assert!(
        ui.viewport.contains(bounds.center()),
        "{id} is off screen: {bounds:?}"
    );
    ui.click(app, bounds.center());
}

#[track_caller]
fn assert_lightness_lock(ui: &mut Ui, app: &App, locked: bool) {
    let snapshot = ui.semantics(app);
    let control = snapshot
        .nodes
        .iter()
        .find(|node| node.id == "color-editor-lock")
        .expect("OKLCH lightness lock in the color picker");
    assert_eq!(control.checked, Some(locked));
}

// A locked L field is read-only. It still publishes its displayed value in
// the accessibility tree, but it does not expose an editable text operation.
#[track_caller]
fn displayed_l(ui: &mut Ui, app: &App) -> String {
    ui.semantics(app)
        .nodes
        .into_iter()
        .find(|node| node.id == "color-editor-l")
        .and_then(|node| node.value)
        .expect("displayed lightness")
}

fn right_click(ui: &mut Ui, app: &mut App, point: iced::Point) {
    for event in [
        mouse::Event::CursorMoved { position: point },
        mouse::Event::ButtonPressed(mouse::Button::Right),
        mouse::Event::ButtonReleased(mouse::Button::Right),
    ] {
        let (_, messages) = ui.event(app, Event::Mouse(event), mouse::Cursor::Available(point));
        apply(app, messages);
    }
    assert!(
        app.context_menu.is_some(),
        "secondary click opens a context menu"
    );
}

fn right_click_bond(ui: &mut Ui, app: &mut App) {
    let center = paper(ui, app).center();
    right_click(ui, app, center);
    let edit = ui.text(app, "Edit bond color…");
    ui.click(app, edit.center());
    assert!(
        app.style_menu.is_some(),
        "the first color command opens the picker"
    );
}

#[tokio::test]
#[ignore = "Opt-in pointer test of the rendered color workflow at both desktop sizes"]
async fn color_studio_click_paths() {
    let mut ui = Ui::new().await;
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        ui.viewport = Rectangle::with_size(size);
        let mut app = drawing(&mut ui);
        let before = app.tab.doc.clone();
        right_click_bond(&mut ui, &mut app);
        assert_eq!(app.tab.doc, before);
        click(&mut ui, &mut app, "color-preset-strong-teal");
        assert_eq!(
            app.tab.doc.bonds[0].color,
            Paint::Palette(Hue::Teal, Row::Strong)
        );
        assert_eq!(app.tab.doc.atoms, before.atoms);
        assert!(app.style_menu.is_none());

        // A saved color is three clicks away on the first visit, two on return.
        let rgb = [18, 101, 163];
        app.save_color("Sea".into(), rgb);
        app.set_selection(app.tab.doc.all_ids());
        click(&mut ui, &mut app, "style-color-menu");
        click(&mut ui, &mut app, "color-library-saved");
        click(&mut ui, &mut app, "color-saved-#1265A3");
        assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(rgb));

        let mut app = drawing(&mut ui);
        app.save_color("Sea".into(), rgb);
        right_click_bond(&mut ui, &mut app);
        click(&mut ui, &mut app, "color-library-saved");
        click(&mut ui, &mut app, "color-saved-#1265A3");
        assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(rgb));
        assert_eq!(app.tab.doc.atoms, before.atoms);
        assert!(app.style_menu.is_none());

        // Visiting the rounded C and H fields must not snap an exact RGB
        // swatch to the theme's locked lightness on blur or Apply.
        right_click_bond(&mut ui, &mut app);
        for id in ["color-editor-c", "color-editor-h", "color-editor-c"] {
            click(&mut ui, &mut app, id);
            assert_eq!(ui.focused(&app), [id]);
            assert_eq!(ui.input_value(&app, "color-editor-hex"), "#1265A3");
        }
        click(&mut ui, &mut app, "color-picker-apply");
        assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(rgb));

        // The default palette remains two clicks from a fresh selection.
        let mut app = drawing(&mut ui);
        app.inspector_open = true;
        app.set_selection(app.tab.doc.all_ids());
        let alignment = ui.bounds(&app, "style-alignment-menu");
        let color = ui.bounds(&app, "style-color-menu");
        assert!(alignment.x + alignment.width <= color.x);
        ui.click(&mut app, alignment.center());
        assert!(app.style_menu.is_some());
        // The open popup owns the accessibility tree. Select one of its
        // actual entries before moving on to the adjacent color button.
        click(&mut ui, &mut app, "style-alignment-left");
        assert!(app.style_menu.is_none());
        click(&mut ui, &mut app, "style-color-menu");
        click(&mut ui, &mut app, "color-preset-strong-blue");
        assert_eq!(
            app.tab.doc.bonds[0].color,
            Paint::Palette(Hue::Blue, Row::Strong)
        );

        let mut app = drawing(&mut ui);
        right_click_bond(&mut ui, &mut app);
        assert_lightness_lock(&mut ui, &app, true);
        assert_eq!(ui.input_value(&app, "color-editor-hex"), "#000000");
        let lightness = displayed_l(&mut ui, &app);
        assert_eq!(lightness, "50.0", "Presentation's Strong row, even for ink");
        click(&mut ui, &mut app, "color-editor-plane");
        assert_ne!(ui.input_value(&app, "color-editor-hex"), "#000000");
        assert_eq!(displayed_l(&mut ui, &app), lightness);
        for (bar, field) in [
            ("color-editor-chroma", "color-editor-c"),
            ("color-editor-hue", "color-editor-h"),
        ] {
            let original = ui.input_value(&app, field);
            let track = ui.bounds(&app, bar);
            let end = track.center() + iced::Vector::new(-0.28 * track.width, 0.);
            ui.drag(&mut app, track.center(), end).await;
            assert_ne!(ui.input_value(&app, field), original, "{bar} works");
            assert_eq!(displayed_l(&mut ui, &app), lightness);
        }
        assert_eq!(app.tab.doc, before, "dragging never commits a color");
        click(&mut ui, &mut app, "color-picker-apply");
        let Paint::Custom(rgb) = app.tab.doc.bonds[0].color else {
            panic!("Apply commits a custom bond color");
        };
        assert!((reshiki::color_contrast::Oklch::from_rgb(rgb).l - 0.5).abs() < 0.005);
        assert!(app.style_menu.is_none());
        assert_eq!(app.tab.doc.atoms, before.atoms);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);

        let mut app = drawing(&mut ui);
        let nitrogen = paper(&mut ui, &app).center() - iced::Vector::new(50., 0.);
        right_click(&mut ui, &mut app, nitrogen);
        let edit = ui.text(&app, "Edit atom color…");
        ui.click(&mut app, edit.center());
        let original = reshiki::canvas_theme::atom_color(&before, &before.atoms[0]);
        assert_eq!(
            ui.input_value(&app, "color-editor-hex"),
            reshiki::palette::hex(original),
        );
        assert_lightness_lock(&mut ui, &app, true);
        let lightness = displayed_l(&mut ui, &app);
        click(&mut ui, &mut app, "color-editor-plane");
        assert_eq!(displayed_l(&mut ui, &app), lightness);
        click(&mut ui, &mut app, "color-editor-model-rgb");
        assert!(!ui.input_value(&app, "color-editor-r").is_empty());
        click(&mut ui, &mut app, "color-editor-model-oklch");
        assert_lightness_lock(&mut ui, &app, true);
        click(&mut ui, &mut app, "color-editor-lock");
        assert_lightness_lock(&mut ui, &app, false);
        click(&mut ui, &mut app, "color-picker-cancel");
        assert!(app.style_menu.is_none());
        assert_eq!(app.tab.doc, before, "Cancel keeps the atom theme-linked");
    }
}

#[tokio::test]
#[ignore = "Opt-in pointer test of the palette generator's scroll position"]
async fn color_studio_recipe_reveals_its_controls() {
    let mut ui = Ui::new().await;
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        ui.viewport = Rectangle::with_size(size);
        let mut app = drawing(&mut ui);
        for id in [
            "status-style",
            "status-manage-themes",
            "theme-element-N",
            "color-editor-hue",
            "theme-recipe",
        ] {
            click_running_tasks(&mut ui, &mut app, id).await;
        }
        let fully_visible = |ui: &mut Ui, app: &App, ids: &[&str]| {
            let nodes = ui.semantics(app).nodes;
            for &id in ids {
                let node = nodes.iter().find(|node| node.id == id).expect(id);
                let visible = node.visible_bounds.expect(id);
                assert!(
                    visible.height >= node.bounds.height - 0.5,
                    "{id} at {size:?}: {visible:?} of {:?}",
                    node.bounds
                );
            }
        };
        fully_visible(
            &mut ui,
            &app,
            &[
                "theme-recipe",
                "theme-reference",
                "theme-preset-presentation",
                "theme-preset-pastel",
            ],
        );
        // Capture the scrolled widget tree after the click's operation runs.
        if let Some(dir) = std::env::var_os("RESHIKI_UI_QA_DIR") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("recipe-{}.png", size.width));
            crate::app::workspace::layout_snapshots::pass(
                &app,
                &mut ui.renderer,
                &mut ui.tree,
                size,
                Some(&path),
            );
        }
        click_running_tasks(&mut ui, &mut app, "theme-recipe").await;
        fully_visible(
            &mut ui,
            &app,
            &[
                "theme-scope-label",
                "color-editor-chroma",
                "color-editor-hue",
            ],
        );
        assert!(
            ui.semantics(&app)
                .nodes
                .iter()
                .all(|node| node.id != "theme-reference")
        );
    }
}

#[tokio::test]
#[ignore = "Opt-in pointer test of the bond inspector and its swatch library"]
async fn color_studio_bond_well() {
    let mut ui = Ui::new().await;
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        ui.viewport = Rectangle::with_size(size);
        let mut app = drawing(&mut ui);
        app.inspector_open = true;
        // Select part of a molecule to open Bond appearance.
        let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
        let c = app.tab.doc.add_atom("O", Point::new(50., -43.));
        app.tab.doc.add_bond(b, c, 1, "plain");
        app.tab.doc.reconcile_molecule_groups();
        app.tab.doc.bonds[0].color = Paint::Palette(Hue::Blue, Row::Strong);
        app.tab.mark_saved(app.tab.doc.clone());
        app.set_selection(vec![a, b]);
        let before = app.tab.doc.clone();
        let rgb = [18, 101, 163];
        app.save_color("Sea".into(), rgb);
        click(&mut ui, &mut app, "bond-color-picker");
        assert_lightness_lock(&mut ui, &app, true);
        click(&mut ui, &mut app, "color-picker-apply");
        assert_eq!(app.tab.doc, before, "unchanged Apply keeps the theme link");
        for id in [
            "bond-color-picker",
            "color-library-saved",
            "color-saved-#1265A3",
        ] {
            click(&mut ui, &mut app, id);
        }
        assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(rgb));
        assert_eq!(app.tab.doc.bonds[1], before.bonds[1]);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
}

#[tokio::test]
#[ignore = "Opt-in keyboard test with focus on the rendered Hue slider"]
async fn color_studio_slider_undo() {
    let mut ui = Ui::new().await;
    let mut app = drawing(&mut ui);
    let original = app.tab.doc.clone();
    for id in ["status-style", "status-manage-themes"] {
        click_running_tasks(&mut ui, &mut app, id).await;
    }
    let initial = ui.input_value(&app, "color-editor-hex");
    let track = ui.bounds(&app, "color-editor-hue");
    let end = track.center() - iced::Vector::new(track.width * 0.2, 0.);
    ui.drag(&mut app, track.center(), end).await;
    assert_eq!(ui.focused(&app), ["color-editor-hue"]);
    let changed = ui.input_value(&app, "color-editor-hex");
    assert_ne!(initial, changed);
    for (modifiers, expected) in [
        (Modifiers::COMMAND, initial),
        (Modifiers::COMMAND | Modifiers::SHIFT, changed),
    ] {
        ui.key(
            &mut app,
            Key::Character("z".into()),
            Code::KeyZ,
            modifiers,
            None,
        )
        .await;
        assert_eq!(
            ui.input_value(&app, "color-editor-hex"),
            expected,
            "{modifiers:?} Z with focus on {:?}",
            ui.focused(&app)
        );
        assert_eq!(app.tab.doc, original);
    }
}

#[tokio::test]
#[ignore = "Opt-in pointer test of the real theme manager and its primary action"]
async fn color_studio_theme_path() {
    let mut ui = Ui::new().await;
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        ui.viewport = Rectangle::with_size(size);
        let mut app = drawing(&mut ui);
        for id in ["status-style", "status-manage-themes", "theme-element-N"] {
            click(&mut ui, &mut app, id);
        }
        assert_eq!(app.inspector_tab, InspectorTab::ThemeGenerator);
        let before = app.tab.doc.clone();
        assert_lightness_lock(&mut ui, &app, true);
        let lightness = displayed_l(&mut ui, &app);
        for id in ["color-editor-h", "color-editor-c", "color-editor-h"] {
            click(&mut ui, &mut app, id);
            assert_eq!(ui.focused(&app), [id]);
            assert!(
                !app.editing_theme_draft(),
                "focus alone must not edit a theme"
            );
        }
        click(&mut ui, &mut app, "color-editor-hue");
        assert_eq!(displayed_l(&mut ui, &app), lightness);
        assert_eq!(app.tab.doc, before);
        click(&mut ui, &mut app, "theme-save");
        assert_ne!(app.tab.doc, before, "{}", app.status);
        let theme = app.tab.doc.custom_theme.clone().unwrap();
        assert!(app.theme_library.themes().iter().any(|t| t.id == theme.id));
        let _ = app.update(Message::New);
        assert_eq!(app.tab.doc.custom_theme, Some(theme));

        // Right-clicking a plain atom offers local and theme edits together.
        let mut app = drawing(&mut ui);
        let nitrogen = paper(&mut ui, &app).center() - iced::Vector::new(50., 0.);
        right_click(&mut ui, &mut app, nitrogen);
        let command = ui.text(&app, "Edit element color in theme…");
        ui.click(&mut app, command.center());
        assert_eq!(app.inspector_tab, InspectorTab::ThemeGenerator);
        assert_eq!(displayed_l(&mut ui, &app), "50.0");
        click(&mut ui, &mut app, "color-editor-hue");
        click(&mut ui, &mut app, "theme-save");
        let created = app.tab.doc.custom_theme.clone().expect("theme copy");
        assert_eq!(app.theme_library.themes().len(), 1);
        let track = ui.bounds(&app, "color-editor-hue");
        ui.click(
            &mut app,
            track.center() + iced::Vector::new(track.width * 0.22, 0.),
        );
        click(&mut ui, &mut app, "theme-save");
        let updated = app.tab.doc.custom_theme.clone().expect("updated theme");
        assert_eq!(updated.id, created.id);
        assert_ne!(updated, created);
        assert_eq!(
            app.theme_library.themes(),
            std::slice::from_ref(updated.as_ref())
        );
    }
}
