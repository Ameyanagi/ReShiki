//! Opt-in renderer/input regression, also used for matched visual evidence.
use super::*;
use iced::advanced::Renderer as _;
use iced::advanced::{Layout, layout, mouse, renderer::Headless, widget::Tree};
use iced::{Event, Point, Rectangle, Size};
use std::path::Path;

fn canvas_bounds(layout: Layout<'_>, size: Size) -> Option<Rectangle> {
    if layout.bounds().size() == size && layout.children().next().is_none() {
        return Some(layout.bounds());
    }
    layout
        .children()
        .find_map(|child| canvas_bounds(child, size))
}

fn frame(
    app: &mut App,
    renderer: &mut iced::Renderer,
    tree: &mut Tree,
    size: Size,
    input: Option<(Event, Point)>,
    output: Option<&Path>,
) -> Rectangle {
    let mut messages = Vec::new();
    let bounds;
    {
        let theme = app.theme();
        let mut view = app.view();
        tree.diff(view.as_widget());
        let node = view
            .as_widget_mut()
            .layout(tree, renderer, &layout::Limits::new(size, size));
        let cursor = input
            .as_ref()
            .map_or(mouse::Cursor::Unavailable, |(_, point)| {
                mouse::Cursor::Available(*point)
            });
        let event = input.map_or_else(
            || {
                Event::Window(iced::window::Event::RedrawRequested(
                    std::time::Instant::now(),
                ))
            },
            |(event, _)| event,
        );
        view.as_widget_mut().update(
            tree,
            &event,
            Layout::new(&node),
            cursor,
            renderer,
            &mut iced::advanced::clipboard::Null,
            &mut iced::advanced::Shell::new(&mut messages),
            &Rectangle::with_size(size),
        );
        let viewport = messages
            .iter()
            .find_map(|message| match message {
                Message::Viewport(size) => Some(*size),
                _ => None,
            })
            .unwrap_or(app.viewport);
        bounds = canvas_bounds(Layout::new(&node), viewport).expect("Canvas layout");
        if let Some(output) = output {
            renderer.reset(Rectangle::with_size(size));
            view.as_widget().draw(
                tree,
                renderer,
                &theme,
                &iced::advanced::renderer::Style::default(),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &Rectangle::with_size(size),
            );
            let pixels = Headless::screenshot(
                renderer,
                Size::new(size.width as u32, size.height as u32),
                1.,
                theme.palette().background,
            );
            image::save_buffer(
                output,
                &pixels,
                size.width as u32,
                size.height as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    for message in messages {
        let _ = app.update(message);
    }
    bounds
}

fn click(app: &mut App, renderer: &mut iced::Renderer, tree: &mut Tree, size: Size, point: Point) {
    for event in [
        mouse::Event::CursorMoved { position: point },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        frame(
            app,
            renderer,
            tree,
            size,
            Some((Event::Mouse(event), point)),
            None,
        );
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer and pointer input regression"]
async fn compact_edge_waits_for_a_single_click_and_preserves_a_double_click() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = Size::new(1024., 700.);
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    let mut tree = Tree::empty();
    let bounds = frame(&mut app, &mut renderer, &mut tree, size, None, None);
    let paper = app.guides.paper(bounds);
    let point = Point::new(paper.x + paper.width - 40., paper.y + 160.);
    let local = Point::new(point.x - paper.x, point.y - paper.y);
    let anchor = app
        .tab
        .camera
        .pointer(local - Rectangle::with_size(paper.size()).center());
    let right = app.tab.doc.add_atom("N", anchor);
    let left = app.tab.doc.add_atom("O", anchor.offset(-50., 0.));
    app.tab.doc.add_bond(left, right, 1, "plain");
    let camera = app.tab.camera;
    let redraw = |app: &mut App, renderer: &mut iced::Renderer, tree: &mut Tree| {
        let after_click = iced::time::Instant::now() + std::time::Duration::from_secs(1);
        frame(
            app,
            renderer,
            tree,
            size,
            Some((
                Event::Window(iced::window::Event::RedrawRequested(after_click)),
                point,
            )),
            None,
        );
    };

    click(&mut app, &mut renderer, &mut tree, size, point);
    assert_eq!(app.tab.selected, [right]);
    assert!(
        !app.inspector_open,
        "The overlay must leave the second click reachable"
    );
    assert_eq!(app.tab.camera.center, camera.center);
    click(&mut app, &mut renderer, &mut tree, size, point);
    assert!(app.tab.selected.contains(&left) && app.tab.selected.contains(&right));
    redraw(&mut app, &mut renderer, &mut tree);
    assert!(!app.inspector_open);
    assert_eq!(app.tab.camera.center, camera.center);

    let _ = app.update(Message::Canvas(Edit::Select(vec![])));
    tree = Tree::empty();
    frame(&mut app, &mut renderer, &mut tree, size, None, None);
    click(&mut app, &mut renderer, &mut tree, size, point);
    assert_eq!(app.tab.selected, [right]);
    assert!(!app.inspector_open);
    redraw(&mut app, &mut renderer, &mut tree);
    assert!(app.inspector_open);
    let edge = paper.width - app.inspector_overlay_width();
    assert!(app.tab.camera.screen(anchor, paper).x <= edge - 16.);
    assert_eq!(app.tab.camera.zoom, camera.zoom);
}

#[tokio::test]
async fn compact_edge_double_click_edits_the_caption_in_place() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = Size::new(1024., 700.);
    let capture = std::env::var_os("RESHIKI_CAPTION_CLICK_QA").map(std::path::PathBuf::from);
    let baseline = std::env::var_os("RESHIKI_CAPTION_CLICK_BASELINE").is_some();
    for (mode, theme) in [
        (crate::appearance::Mode::Light, "light"),
        (crate::appearance::Mode::Dark, "dark"),
    ] {
        let (mut app, _) = App::new();
        app.appearance.mode = mode;
        let _ = app.update(Message::WindowSize(size));
        let mut tree = Tree::empty();
        let bounds = frame(&mut app, &mut renderer, &mut tree, size, None, None);
        let paper = app.guides.paper(bounds);
        let point = Point::new(paper.x + paper.width - 175., paper.y + 160.);
        let local = Point::new(point.x - paper.x, point.y - paper.y);
        let anchor = app
            .tab
            .camera
            .pointer(local - Rectangle::with_size(paper.size()).center());
        let id = app.tab.doc.next_id();
        app.tab.doc.annotations.push(reshiki::document::Annotation {
            background: None,
            id,
            position: anchor.offset(-5., -6.),
            text: "Rate-limiting step".into(),
            format: Default::default(),
            angle: 0.,
        });
        let camera = app.tab.camera;

        click(&mut app, &mut renderer, &mut tree, size, point);
        assert_eq!(app.tab.selected, [id]);
        let opened_on_first_click = app.inspector_open;
        click(&mut app, &mut renderer, &mut tree, size, point);
        if let Some(directory) = &capture {
            std::fs::create_dir_all(directory).unwrap();
            let output = directory.join(format!("right-edge-caption-{theme}-1024.png"));
            frame(
                &mut app,
                &mut renderer,
                &mut tree,
                size,
                None,
                Some(&output),
            );
        }
        if baseline {
            assert!(opened_on_first_click && app.inline_label_id().is_none());
        } else {
            assert!(
                !opened_on_first_click,
                "Properties intercepted the caption's second click"
            );
            assert_eq!(app.inline_label_id(), Some(id));
            assert!(!app.inspector_open);
            assert_eq!(app.tab.camera.center, camera.center);
            assert_eq!(app.tab.camera.zoom, camera.zoom);
        }
    }
}

#[tokio::test]
async fn compact_properties_reveals_a_selected_atom_only_in_its_tab() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = Size::new(1024., 700.);
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    let mut tree = Tree::empty();
    let bounds = frame(&mut app, &mut renderer, &mut tree, size, None, None);
    let paper = app.guides.paper(bounds);
    let point = Point::new(paper.x + paper.width - 40., paper.y + 160.);
    let local = Point::new(point.x - paper.x, point.y - paper.y);
    let anchor = app
        .tab
        .camera
        .pointer(local - Rectangle::with_size(paper.size()).center());
    let first = app.tab.doc.add_atom("N", anchor);
    app.tab.fit_to_view = false;
    app.add_tab();
    let second = app.tab.doc.add_atom("O", Default::default());
    app.tab.selected = vec![second];
    app.tab.fit_to_view = false;
    assert_eq!(first, second, "Object IDs are local to a drawing");
    for destination in [1, 0] {
        app.select_tab(0);
        app.tab.selected.clear();
        tree = Tree::empty();
        click(&mut app, &mut renderer, &mut tree, size, point);
        assert_eq!(app.tab.selected, [first]);
        assert!(!app.inspector_open);
        app.select_tab(1);
        // Returning before the next frame must discard the reveal too.
        app.select_tab(destination);
        let camera = app.tab.camera;
        let after_click = iced::time::Instant::now() + std::time::Duration::from_secs(1);
        frame(
            &mut app,
            &mut renderer,
            &mut tree,
            size,
            Some((
                Event::Window(iced::window::Event::RedrawRequested(after_click)),
                point,
            )),
            None,
        );
        assert_eq!(app.tab.selected, [second]);
        assert!(
            !app.inspector_open,
            "Switching tabs cancels the pending reveal"
        );
        assert_eq!(app.tab.camera.center, camera.center);
    }
}

#[tokio::test]
#[ignore = "Opt-in GPU layout/input regression and matched snapshots"]
async fn selection_layout_and_double_click_regression() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let directory = std::env::var_os("RESHIKI_CANVAS_QA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("reshiki-selection-canvas-qa"));
    std::fs::create_dir_all(&directory).unwrap();
    let baseline = std::env::var_os("RESHIKI_CANVAS_QA_BASELINE").is_some();
    for (width, height) in [crate::MIN_DESKTOP_PIXELS, (1280, 820), (1600, 1000)] {
        for inspector in [false, true] {
            for zoom in [0.7, 1., 1.7] {
                let (mut app, _) = App::new();
                app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
                app.tab.doc.atoms[0].element = "N".into();
                app.tab.saved = app.tab.doc.clone();
                app.tab.busy = false;
                app.status = "Ready".into();
                app.appearance.mode = crate::appearance::Mode::Light;
                app.inspector_open = inspector;
                app.tab.camera.zoom = zoom;
                app.tab.camera.center = reshiki::document::Point::new(-20., 10.);
                let atom = app.tab.doc.atoms[0].clone();
                let size = Size::new(width as f32, height as f32);
                let mut tree = Tree::empty();
                let before = frame(&mut app, &mut renderer, &mut tree, size, None, None);
                let position = |app: &App, bounds: Rectangle| {
                    app.tab.camera.screen(atom.position, bounds)
                        + iced::Vector::new(bounds.x, bounds.y)
                };
                let point = position(&app, before);
                let capture = inspector && zoom == 1. && width <= 1280;
                let prefix = if baseline { "before" } else { "after" };
                if capture {
                    std::fs::write(
                        directory.join("selection-fixture.rsk"),
                        serde_json::to_vec_pretty(&app.tab.doc).unwrap(),
                    )
                    .unwrap();
                    frame(
                        &mut app,
                        &mut renderer,
                        &mut tree,
                        size,
                        None,
                        Some(&directory.join(format!("{prefix}-{width}-unselected.png"))),
                    );
                }
                click(&mut app, &mut renderer, &mut tree, size, point);
                assert_eq!(app.tab.selected, [atom.id]);
                let after = frame(&mut app, &mut renderer, &mut tree, size, None, None);
                let after_point = position(&app, after);
                if !baseline {
                    assert_eq!(
                        after, before,
                        "Canvas bounds at {width}, inspector {inspector}"
                    );
                    assert_eq!(after_point, point, "Selected atom must stay under cursor");
                }
                if capture {
                    eprintln!("{prefix} {width}×{height}: target {point:?} -> {after_point:?}");
                }
                click(&mut app, &mut renderer, &mut tree, size, point);
                if !baseline {
                    assert_eq!(
                        app.tab.selected.len(),
                        app.tab.doc.atoms.len(),
                        "Second click selects the molecule at {width}, zoom {zoom}"
                    );
                    assert_eq!(app.tab.camera.zoom, zoom);
                    assert_eq!(app.tab.doc, app.tab.saved);
                    assert!(!app.tab.history.can_undo());
                }
                if capture {
                    frame(
                        &mut app,
                        &mut renderer,
                        &mut tree,
                        size,
                        None,
                        Some(&directory.join(format!("{prefix}-{width}-double-click.png"))),
                    );
                    // Capture the single-click state separately: GPU readback
                    // between the two input clicks can exceed their 450 ms
                    // deadline on a busy machine.
                    let _ = app.update(Message::Canvas(Edit::Select(vec![])));
                    tree = Tree::empty();
                    frame(&mut app, &mut renderer, &mut tree, size, None, None);
                    click(&mut app, &mut renderer, &mut tree, size, point);
                    frame(
                        &mut app,
                        &mut renderer,
                        &mut tree,
                        size,
                        None,
                        Some(&directory.join(format!("{prefix}-{width}-selected.png"))),
                    );
                }
            }
        }
    }
    // A different visible defect: selecting a caption automatically opens the
    // inspector. Compare the actual object position across the width change.
    for (width, height) in [crate::MIN_DESKTOP_PIXELS, (1280, 820)] {
        let (mut app, _) = App::new();
        app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
        let id = app.tab.doc.next_id();
        let at = reshiki::document::Point::new(-120., 100.);
        app.tab.doc.annotations.push(reshiki::document::Annotation {
            background: None,
            angle: 0.,
            id,
            position: at,
            text: "Reaction conditions".into(),
            format: Default::default(),
        });
        app.tab.saved = app.tab.doc.clone();
        app.tab.busy = false;
        app.status = "Ready".into();
        app.appearance.mode = crate::appearance::Mode::Light;
        app.inspector_open = false;
        app.tab.camera.center = reshiki::document::Point::new(-20., 10.);
        let size = Size::new(width as f32, height as f32);
        let mut tree = Tree::empty();
        let bounds = frame(&mut app, &mut renderer, &mut tree, size, None, None);
        let point = app.tab.camera.screen(at, bounds) + iced::Vector::new(bounds.x, bounds.y);
        let prefix = if baseline { "before" } else { "after" };
        std::fs::write(
            directory.join("inspector-fixture.rsk"),
            serde_json::to_vec_pretty(&app.tab.doc).unwrap(),
        )
        .unwrap();
        click(&mut app, &mut renderer, &mut tree, size, point);
        assert_eq!(app.tab.selected, [id]);
        assert!(app.inspector_open);
        let bounds = frame(
            &mut app,
            &mut renderer,
            &mut tree,
            size,
            None,
            Some(&directory.join(format!("{prefix}-inspector-{width}-selected.png"))),
        );
        let after_point = app.tab.camera.screen(at, bounds) + iced::Vector::new(bounds.x, bounds.y);
        eprintln!("{prefix} inspector {width}×{height}: target {point:?} -> {after_point:?}");
        if !baseline {
            assert_eq!(
                point, after_point,
                "Auto-revealing Properties keeps the caption in place"
            );
            assert_eq!(app.tab.doc, app.tab.saved);
            assert!(!app.tab.history.can_undo());
        }
    }
}
