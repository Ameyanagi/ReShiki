//! Opt-in headless snapshots of key UI states at the default and minimum window sizes.
use super::*;
use iced::advanced::Renderer as _;
use iced::advanced::{Layout, layout, mouse, overlay, renderer, renderer::Headless, widget::Tree};
use iced::widget::text_editor;
use iced::{Event, Rectangle, Size, Vector};
use reshiki::document::{Arrow, Document, Point as World};
use reshiki::graphics::{Graphic, GraphicKind};
use std::path::Path;

mod colors;
mod context_status;
pub(super) mod features;
mod ms_scissors;
mod property_continuity;
mod tool_focus;
mod xtb_palette;

/// Lays out and updates the view once, optionally saving a screenshot; returns published messages.
pub(in crate::app) fn pass(
    app: &App,
    renderer: &mut iced::Renderer,
    tree: &mut Tree,
    size: Size,
    output: Option<&Path>,
) -> Vec<Message> {
    let mut messages = Vec::new();
    let viewport = Rectangle::with_size(size);
    let theme = app.theme();
    let mut view = app.view();
    tree.diff(view.as_widget());
    let node = view
        .as_widget_mut()
        .layout(tree, renderer, &layout::Limits::new(size, size));
    let redraw = Event::Window(iced::window::Event::RedrawRequested(
        std::time::Instant::now(),
    ));
    view.as_widget_mut().update(
        tree,
        &redraw,
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        renderer,
        &mut iced::advanced::clipboard::Null,
        &mut iced::advanced::Shell::new(&mut messages),
        &viewport,
    );
    // Overlay widgets, such as popover buttons, settle their status here too.
    if let Some(element) =
        view.as_widget_mut()
            .overlay(tree, Layout::new(&node), renderer, &viewport, Vector::ZERO)
    {
        let mut nested = overlay::Nested::new(element);
        let node = nested.layout(renderer, size);
        nested.update(
            &redraw,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            renderer,
            &mut iced::advanced::clipboard::Null,
            &mut iced::advanced::Shell::new(&mut messages),
        );
    }
    let Some(output) = output else {
        return messages;
    };
    let style = renderer::Style {
        text_color: theme.palette().text,
    };
    renderer.reset(viewport);
    view.as_widget().draw(
        tree,
        renderer,
        &theme,
        &style,
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &viewport,
    );
    if let Some(element) =
        view.as_widget_mut()
            .overlay(tree, Layout::new(&node), renderer, &viewport, Vector::ZERO)
    {
        let mut nested = overlay::Nested::new(element);
        let node = nested.layout(renderer, size);
        nested.draw(
            renderer,
            &theme,
            &style,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
        );
    }
    // RESHIKI_UI_QA_SCALE sets the pixel density, such as 2 for Retina screenshots.
    let scale = std::env::var("RESHIKI_UI_QA_SCALE")
        .ok()
        .and_then(|scale| scale.parse::<f32>().ok())
        .unwrap_or(1.);
    let (width, height) = ((size.width * scale) as u32, (size.height * scale) as u32);
    let pixels = Headless::screenshot(
        renderer,
        Size::new(width, height),
        scale,
        theme.palette().background,
    );
    image::save_buffer(output, &pixels, width, height, image::ColorType::Rgba8).unwrap();
    messages
}

/// Lets the view settle (canvas viewport etc.), then saves the screenshot.
pub(in crate::app) fn snapshot(
    app: &mut App,
    renderer: &mut iced::Renderer,
    size: Size,
    output: &Path,
) {
    let mut tree = Tree::empty();
    for _ in 0..3 {
        let messages = pass(app, renderer, &mut tree, size, None);
        if messages.is_empty() {
            break;
        }
        for message in messages {
            let _ = app.update(message);
        }
    }
    pass(app, renderer, &mut tree, size, Some(output));
}

pub(super) fn benzene() -> Document {
    reshiki::rings::Preset::Benzene.document(42., false)
}

pub(super) fn open(app: &mut App, doc: Document) {
    app.tab.doc = doc;
    app.tab.saved = app.tab.doc.clone();
}

pub(super) fn select_all(app: &mut App) {
    let _ = app.update(Message::Canvas(Edit::Select(app.tab.doc.all_ids())));
}

pub(super) fn molecule(app: &mut App) {
    open(app, benzene());
    select_all(app);
}

pub(super) fn mixed(app: &mut App) {
    let mut doc = benzene();
    doc.arrows.push(Arrow::new(
        doc.next_id(),
        World::new(70., 0.),
        World::new(160., 0.),
        Default::default(),
        Default::default(),
    ));
    doc.graphics.push(Graphic::dragged(
        doc.next_id(),
        GraphicKind::Rectangle,
        World::new(190., -40.),
        World::new(270., 40.),
        Default::default(),
        Default::default(),
        false,
    ));
    open(app, doc);
    app.tab.camera.center = World::new(110., 0.);
    select_all(app);
}

pub(super) fn ring_tool(app: &mut App) {
    let _ = app.update(Message::Tool(Tool::Ring));
}

pub(super) fn arc(app: &mut App) {
    let _ = app.update(Message::Tool(Tool::Graphic(GraphicKind::Arc)));
    let _ = app.update(Message::Canvas(Edit::Graphic(
        World::new(-80., -50.),
        World::new(80., 50.),
        false,
    )));
}

pub(super) fn import(app: &mut App) {
    let _ = app.update(Message::Inspector(InspectorTab::Import));
}

/// The Insert ▾ menu open over typed SMILES.
pub(super) fn import_menu(app: &mut App) {
    use crate::app::import::Action;
    import(app);
    let paste = text_editor::Edit::Paste(std::sync::Arc::new("CCO".into()));
    let _ = app.update(Message::Imports(Action::Edit(text_editor::Action::Edit(
        paste,
    ))));
    let _ = app.update(Message::Imports(Action::Menu(true)));
}

/// The Transform section with tilt shown under More.
pub(super) fn transform(app: &mut App) {
    use crate::app::inspector::{Action, Section};
    molecule(app);
    for (section, expanded) in [(Section::Bonds, false), (Section::Transform, true)] {
        let _ = app.update(Message::InspectorAction(Action::Section(section, expanded)));
    }
    let _ = app.update(Message::NumericTransform(
        crate::app::numeric_transforms::Action::More(true),
    ));
}

/// Closing an edited tab waits for the native save dialog, which the
/// headless renderer cannot show; nothing may appear above the canvas.
pub(super) fn unsaved(app: &mut App) {
    app.tab.doc = benzene();
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Close(None)));
    assert!(app.pending.is_some());
}

/// Three drawings; the one in front has unsaved changes.
pub(super) fn tabs(app: &mut App) {
    open(app, benzene());
    app.tab.path = Some("aspirin.rsk".into());
    app.add_tab();
    app.tab.doc = benzene();
    let unsaved = app.tab.id;
    app.add_tab();
    mixed(app);
    app.tab.path = Some("scheme-3.rsk".into());
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(unsaved)));
}

/// More tabs than fit, with the ▾ list of the others open.
pub(super) fn many_tabs(app: &mut App) {
    tabs(app);
    for name in [
        "oxidation",
        "suzuki-coupling",
        "grignard",
        "aldol",
        "wittig",
    ] {
        app.add_tab();
        open(app, benzene());
        app.tab.path = Some(format!("{name}.rsk").into());
    }
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Menu(true)));
}

/// A launch that found drafts from a session that closed unexpectedly.
pub(super) fn recovery(app: &mut App) {
    use reshiki::recovery::Snapshot;
    let snapshot = Snapshot {
        document: benzene(),
        source: None,
        saved_at: 0,
        studio3d_json: None,
    };
    app.recovered = vec![super::super::recovery_manager::test_draft(snapshot).1];
    // As at launch, where the offer replaces the ready message.
    app.status.clear();
}

/// The color popover for a selection in a custom color that is faint on the
/// light canvas, with two recent custom colors.
pub(super) fn color_popover(app: &mut App) {
    use reshiki::palette::Color as Paint;
    mixed(app);
    app.tab.doc.remember_color([31, 78, 121]);
    let _ = app.update(Message::TextStyle(StyleChange::Color(Paint::Custom([
        232, 119, 34,
    ]))));
    let _ = app.update(Message::StyleMenu(
        super::super::color_popover::Action::Color,
    ));
}

/// Edit hues with Blue moved from 255° to 225°, recoloring the drawing.
pub(super) fn edit_hues(app: &mut App) {
    use super::super::color_popover::Action;
    use reshiki::palette::{Color as Paint, Hue, Row};
    mixed(app);
    let _ = app.update(Message::TextStyle(StyleChange::Color(Paint::Palette(
        Hue::Blue,
        Row::Strong,
    ))));
    for action in [Action::Color, Action::EditHues, Action::Chip(-3)] {
        let _ = app.update(Message::StyleMenu(action));
    }
}

/// The widest inspector tab.
pub(super) fn assistant(app: &mut App) {
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Assistant;
}

/// A snaking chain with changed constraints, so that Reset shows.
pub(super) fn chain(app: &mut App) {
    let _ = app.update(Message::Tool(Tool::Chain(
        reshiki::chains::ChainMode::Snaking,
    )));
    app.tab.bond_drawing.fixed_angles = false;
}

/// One selected atom moves its bonded neighbors: constraints and Reset show.
pub(super) fn atom(app: &mut App) {
    open(app, benzene());
    let id = app.tab.doc.atoms[0].id;
    let _ = app.update(Message::Canvas(Edit::Select(vec![id])));
    app.tab.bond_drawing.fixed_angles = false;
}

/// A reaction scheme in one row with a molecule waiting below it, selected,
/// with the grid and View panel shown. Returns the drag from the molecule to
/// its place in the row, and a point on the molecule to drag by.
fn smart_guides_scheme(app: &mut App) -> (World, World) {
    let arrow = {
        let mut doc = Document::default();
        doc.arrows.push(Arrow::new(
            doc.next_id(),
            World::new(0., 0.),
            World::new(80., 0.),
            Default::default(),
            Default::default(),
        ));
        doc
    };
    let mut doc = Document::default();
    let mut place = |part: &Document, left: f32, middle: f32| {
        let (lo, hi) = reshiki::scene::selection_bounds(part, &part.all_ids()).unwrap();
        let offset = World::new(left - lo.x, middle - (lo.y + hi.y) / 2.);
        let ids = reshiki::editing::append(&mut doc, part, offset);
        (ids, left + hi.x - lo.x + 30.)
    };
    // Equal 30-unit gaps, with the middle molecule 25 right and 170 below its place.
    let (_, x) = place(&benzene(), -300., 0.);
    let (_, x) = place(&arrow, x, 0.);
    let (ids, x) = place(&benzene(), x + 25., 170.);
    let (_, x) = place(&arrow, x - 25., 0.);
    place(&benzene(), x, 0.);
    open(app, doc);
    let grab = app.tab.doc.atom(ids[0]).unwrap().position;
    let _ = app.update(Message::Canvas(Edit::Select(ids)));
    app.grid = true;
    app.view_open = true;
    app.tab.camera.center = World::new(-40., 70.);
    (World::new(-25., -170.), grab)
}

/// The canvas widget: the leaf the size of the drawing viewport.
pub(in crate::app) fn canvas_bounds(layout: Layout<'_>, size: Size) -> Option<Rectangle> {
    if layout.bounds().size() == size && layout.children().next().is_none() {
        return Some(layout.bounds());
    }
    layout
        .children()
        .find_map(|child| canvas_bounds(child, size))
}

/// Mid-drag: the molecule moved to 3 px right of and 4 px below its place in the
/// row, where smart guides center it and even out the gaps.
fn smart_guides(renderer: &mut iced::Renderer, size: Size, output: &Path) {
    let (mut app, _) = App::new();
    app.appearance.mode = crate::appearance::Mode::Light;
    let (offset, grab) = smart_guides_scheme(&mut app);
    let mut tree = Tree::empty();
    for _ in 0..3 {
        for message in pass(&app, renderer, &mut tree, size, None) {
            let _ = app.update(message);
        }
    }
    // Sends one pointer event; returns what it publishes and where the canvas is.
    let mut send = |app: &App, event, point| {
        let mut messages = Vec::new();
        let mut view = app.view();
        tree.diff(view.as_widget());
        let node =
            view.as_widget_mut()
                .layout(&mut tree, renderer, &layout::Limits::new(size, size));
        view.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(event),
            Layout::new(&node),
            mouse::Cursor::Available(point),
            renderer,
            &mut iced::advanced::clipboard::Null,
            &mut iced::advanced::Shell::new(&mut messages),
            &Rectangle::with_size(size),
        );
        let canvas = canvas_bounds(Layout::new(&node), app.viewport);
        (messages, canvas)
    };
    let (_, canvas) = send(&app, mouse::Event::CursorLeft, iced::Point::ORIGIN);
    let canvas = canvas.expect("Canvas layout");
    let camera = app.tab.camera;
    let screen = |p: World| {
        iced::Point::new(
            canvas.x + (p.x - camera.center.x) * camera.zoom + canvas.width / 2.,
            canvas.y + (p.y - camera.center.y) * camera.zoom + canvas.height / 2.,
        )
    };
    let pixel = 1. / camera.zoom;
    let to = grab.offset(offset.x + 3. * pixel, offset.y + 4. * pixel);
    for (event, point) in [
        (
            mouse::Event::CursorMoved {
                position: screen(grab),
            },
            grab,
        ),
        (mouse::Event::ButtonPressed(mouse::Button::Left), grab),
        (
            mouse::Event::CursorMoved {
                position: screen(to),
            },
            to,
        ),
    ] {
        let (messages, _) = send(&app, event, screen(point));
        for message in messages {
            let _ = app.update(message);
        }
    }
    pass(&app, renderer, &mut tree, size, Some(output));
}

pub(super) type Setup = fn(&mut App);

pub(super) const STATES: [(&str, Setup); 27] = [
    ("default", |_| {}),
    ("molecule", molecule),
    ("copy-as", |app| {
        molecule(app);
        app.context_menu = Some(crate::app::context_menu::State::new(
            iced::Point::new(36., 24.),
            crate::app::context_menu::Page::Main,
        ));
        let _ = app.context_action(crate::app::context_menu::Action::Page(
            crate::app::context_menu::Page::CopyAs,
        ));
    }),
    ("mixed", mixed),
    ("ring-tool", ring_tool),
    ("arc", arc),
    ("import", import),
    ("import-menu", import_menu),
    ("help", |app| app.help_open = true),
    ("transform", transform),
    ("unsaved", unsaved),
    ("tabs", tabs),
    ("tabs-many", many_tabs),
    ("recovery", recovery),
    ("color-popover", color_popover),
    ("edit-hues", edit_hues),
    ("ring-tool-assistant", |app| {
        ring_tool(app);
        assistant(app);
    }),
    ("molecule-assistant", |app| {
        molecule(app);
        assistant(app);
    }),
    ("chain-assistant", |app| {
        chain(app);
        assistant(app);
    }),
    ("atom-assistant", |app| {
        atom(app);
        assistant(app);
    }),
    ("templates", |app| {
        let _ = app.update(Message::Inspector(InspectorTab::Templates));
    }),
    ("templates-active", |app| {
        let _ = app.update(Message::Inspector(InspectorTab::Templates));
        let _ = app.update(Message::InsertTemplate(0));
    }),
    ("labels", |app| {
        molecule(app);
        let _ = app.update(Message::Inspector(InspectorTab::Labels));
    }),
    ("abbreviations", |app| {
        molecule(app);
        let _ = app.update(Message::Inspector(InspectorTab::Abbreviations));
    }),
    ("export", |app| {
        molecule(app);
        let _ = app.update(Message::Inspector(InspectorTab::Export));
    }),
    ("view-options", |app| {
        let _ = app.update(Message::View(crate::app::view_settings::Action::Toggle));
    }),
    // A chemistry error with a selection: the error sits under the summary.
    ("molecule-error", |app| {
        molecule(app);
        app.tab.chemistry_notice = Some("Atom 1 exceeds its allowed valence".into());
    }),
];

#[tokio::test]
#[ignore = "Opt-in GPU snapshots of key UI states; set RESHIKI_UI_QA_DIR"]
async fn manual_ui_layout_snapshots() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let directory = std::env::var_os("RESHIKI_UI_QA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("reshiki-ui-qa"));
    std::fs::create_dir_all(&directory).unwrap();
    for (width, height) in [(1280, 820), crate::MIN_DESKTOP_PIXELS] {
        for (name, setup) in STATES {
            let (mut app, _) = App::new();
            app.appearance.mode = crate::appearance::Mode::Light;
            setup(&mut app);
            let output = directory.join(format!("{name}-{width}.png"));
            snapshot(
                &mut app,
                &mut renderer,
                Size::new(width as f32, height as f32),
                &output,
            );
            eprintln!("{}", output.display());
        }
        let output = directory.join(format!("smart-guides-{width}.png"));
        smart_guides(
            &mut renderer,
            Size::new(width as f32, height as f32),
            &output,
        );
        eprintln!("{}", output.display());
        // Surfaces added after the refactor; dark appearance at the default size.
        let modes: &[(&str, crate::appearance::Mode)] = if width == 1280 {
            &[
                ("", crate::appearance::Mode::Light),
                ("-dark", crate::appearance::Mode::Dark),
            ]
        } else {
            &[("", crate::appearance::Mode::Light)]
        };
        for &(name, scene) in features::STATES {
            for &(suffix, mode) in modes {
                let (mut app, _) = App::new();
                app.appearance.mode = mode;
                let output = directory.join(format!("{name}{suffix}-{width}.png"));
                features::capture(
                    &mut app,
                    &mut renderer,
                    Size::new(width as f32, height as f32),
                    scene,
                    &output,
                );
                eprintln!("{}", output.display());
            }
        }
    }
}

/// The color popover over the canvas swallows presses and scrolling on its
/// bare areas (the canvas tracks the pointer itself), and a press outside only
/// closes it.
#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn the_color_popover_keeps_pointer_input_from_the_canvas() {
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = Size::new(1280., 820.);
    let (mut app, _) = App::new();
    color_popover(&mut app);
    let mut view = app.view();
    let mut tree = Tree::new(view.as_widget());
    let node = view
        .as_widget_mut()
        .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
    let element = view
        .as_widget_mut()
        .overlay(
            &mut tree,
            Layout::new(&node),
            &renderer,
            &Rectangle::with_size(size),
            Vector::ZERO,
        )
        .expect("The popover is open");
    let mut popover = overlay::Nested::new(element);
    let node = popover.layout(&renderer, size);
    // The view's overlays form a group; find the popup by its width.
    fn find(layout: Layout<'_>) -> Option<Rectangle> {
        let bounds = layout.bounds();
        if bounds.width == 336. {
            return Some(bounds);
        }
        layout.children().find_map(find)
    }
    let popup = find(Layout::new(&node)).expect("Popup layout");
    // The bottom-left padding corner holds no widget.
    let bare = iced::Point::new(popup.x + 4., popup.y + popup.height - 4.);
    let outside = iced::Point::new(popup.x - 40., popup.y + popup.height - 4.);
    for (point, event, published) in [
        (
            bare,
            mouse::Event::ButtonPressed(mouse::Button::Left),
            vec![],
        ),
        (
            bare,
            mouse::Event::ButtonReleased(mouse::Button::Left),
            vec![],
        ),
        (
            bare,
            mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0., y: 1. },
            },
            vec![],
        ),
        (
            outside,
            mouse::Event::ButtonPressed(mouse::Button::Left),
            vec!["StyleMenu(Close)"],
        ),
    ] {
        let mut messages = Vec::new();
        let mut shell = iced::advanced::Shell::new(&mut messages);
        popover.update(
            &Event::Mouse(event),
            Layout::new(&node),
            mouse::Cursor::Available(point),
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut shell,
        );
        assert_eq!(
            shell.event_status(),
            iced::event::Status::Captured,
            "{event:?}"
        );
        let published: Vec<_> = published.into_iter().map(String::from).collect();
        assert_eq!(
            messages
                .iter()
                .map(|m| format!("{m:?}"))
                .collect::<Vec<_>>(),
            published,
            "{event:?}"
        );
    }
}

/// The Import tab's Insert ▾ menu floats like the other menus: a press outside
/// or Escape closes it, and choosing its item runs the command.
#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn the_insert_menu_closes_like_the_other_menus() {
    use iced::keyboard::{self, Key, Modifiers, key};
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = crate::MIN_DESKTOP_SIZE;
    let (mut app, _) = App::new();
    import_menu(&mut app);
    assert!(app.imports.menu);
    let mut view = app.view();
    let mut tree = Tree::new(view.as_widget());
    let node = view
        .as_widget_mut()
        .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
    let element = view
        .as_widget_mut()
        .overlay(
            &mut tree,
            Layout::new(&node),
            &renderer,
            &Rectangle::with_size(size),
            Vector::ZERO,
        )
        .expect("The menu is open");
    let mut menu = overlay::Nested::new(element);
    let node = menu.layout(&renderer, size);
    fn find(layout: Layout<'_>) -> Option<Rectangle> {
        let bounds = layout.bounds();
        if bounds.width == 170. {
            return Some(bounds);
        }
        layout.children().find_map(find)
    }
    let popup = find(Layout::new(&node)).expect("Menu layout");
    assert!(popup.x + popup.width <= size.width, "{popup:?}");
    let item = mouse::Cursor::Available(popup.center());
    let outside = mouse::Cursor::Available(iced::Point::new(popup.x - 40., popup.center_y()));
    let escape = Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(key::Named::Escape),
        modified_key: Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    for (event, cursor, published) in [
        (&press, outside, Some("Imports(Menu(false))")),
        (&escape, item, Some("Imports(Menu(false))")),
        (&press, item, None),
        (&release, item, Some("Import")),
    ] {
        let mut messages = Vec::new();
        let mut shell = iced::advanced::Shell::new(&mut messages);
        menu.update(
            event,
            Layout::new(&node),
            cursor,
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut shell,
        );
        assert_eq!(
            shell.event_status(),
            iced::event::Status::Captured,
            "{event:?}"
        );
        let messages: Vec<_> = messages.iter().map(|m| format!("{m:?}")).collect();
        assert_eq!(messages, Vec::from_iter(published), "{event:?}");
    }
    drop(menu);
    drop(view);
    // Choosing the item closes the menu, as the style bar and Export menus do.
    let _ = app.update(Message::Import);
    assert!(!app.imports.menu);
}

/// A click on a tab brings it to the front, the × of a tab under the pointer
/// closes it, and the ▾ list of the tabs that do not fit opens and closes
/// like the other menus.
#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn tab_strip_clicks_switch_and_close_tabs() {
    use crate::app::tabs::Action;
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    // Sends events at a point and returns the messages published.
    fn click(app: &App, renderer: &iced::Renderer, size: Size, at: iced::Point) -> Vec<String> {
        let mut messages = Vec::new();
        let mut view = app.view();
        let mut tree = Tree::new(view.as_widget());
        let node =
            view.as_widget_mut()
                .layout(&mut tree, renderer, &layout::Limits::new(size, size));
        for event in [
            mouse::Event::CursorMoved { position: at },
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            let mut shell = iced::advanced::Shell::new(&mut messages);
            view.as_widget_mut().update(
                &mut tree,
                &Event::Mouse(event),
                Layout::new(&node),
                mouse::Cursor::Available(at),
                renderer,
                &mut iced::advanced::clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
        }
        messages.iter().map(|m| format!("{m:?}")).collect()
    }
    let tabs_in = |app: &App, size| {
        let mut view = app.view();
        let mut tree = Tree::new(view.as_widget());
        let node =
            view.as_widget_mut()
                .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
        [30., 28.].map(|height| {
            let mut row = vec![];
            layout_row(Layout::new(&node), height, &mut row);
            row
        })
    };
    /// Header controls of this height, left to right: tabs are 30 high, the
    /// ▾ button is 28.
    fn layout_row(layout: Layout<'_>, height: f32, found: &mut Vec<Rectangle>) {
        let bounds = layout.bounds();
        if bounds.y < 54. && bounds.height == height && (20. ..=200.).contains(&bounds.width) {
            if !found.iter().any(|b| b.x == bounds.x) {
                found.push(bounds);
            }
            return;
        }
        for child in layout.children() {
            layout_row(child, height, found);
        }
    }
    let size = Size::new(1280., 820.);
    let (mut app, _) = App::new();
    tabs(&mut app);
    let ids: Vec<_> = app.strip().map(|tab| tab.id).collect();
    let found = tabs_in(&app, size);
    let [first, _, third] = found[0].as_slice() else {
        panic!("Three tabs: {found:?}");
    };
    assert_eq!(
        click(&app, &renderer, size, first.center()),
        [format!("Tabs(Select({:?}))", ids[0])]
    );
    // The × shows and works on a tab behind the front one under the pointer.
    let close = iced::Point::new(third.x + third.width - 10., third.center_y());
    assert_eq!(
        click(&app, &renderer, size, close),
        [format!("Tabs(Close(Some({:?})))", ids[2])]
    );
    let _ = app.update(Message::Tabs(Action::Close(Some(ids[2]))));
    assert_eq!(app.strip().count(), 2);
    // At the minimum window, the ▾ lists all open tabs.
    let size = crate::MIN_DESKTOP_SIZE;
    let (mut app, _) = App::new();
    many_tabs(&mut app);
    let _ = app.update(Message::Tabs(Action::Menu(false)));
    let found = tabs_in(&app, size);
    assert!(
        !found[0].is_empty() && found[0].iter().all(|tab| tab.width >= 130.),
        "Compact header keeps the tabs readable: {found:?}"
    );
    let more = found[1][0];
    assert_eq!(
        click(&app, &renderer, size, more.center()),
        ["Tabs(Menu(true))"]
    );
}

#[tokio::test]
#[ignore = "Opt-in compact header with both platform shortcut hints"]
async fn compact_search_header_keeps_readable_tabs_with_each_shortcut_hint() {
    use iced::advanced::widget::operation;
    use iced_runtime::{UserInterface, user_interface::Cache};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    many_tabs(&mut app);
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Menu(false)));
    let size = Size::new(crate::MIN_DESKTOP_SIZE.width, 54.);
    let viewport = Rectangle::with_size(size);
    for keys in ["⌘K", "Ctrl+K"] {
        let mut ui = UserInterface::build(
            app.command_bar_at(size.width, keys),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut collect = reshiki::accessibility::Collect::new(viewport);
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot();
        let tabs: Vec<_> = snapshot
            .nodes
            .iter()
            .filter(|node| {
                node.id
                    .strip_prefix("document-tab-")
                    .is_some_and(|suffix| suffix.parse::<u64>().is_ok())
            })
            .collect();
        assert!(!tabs.is_empty(), "{keys}: {tabs:?}");
        assert!(snapshot.nodes.iter().any(|node| node.id == "header-new"));
        assert!(
            snapshot
                .nodes
                .iter()
                .all(|node| node.id != "document-tab-new")
        );
        for tab in tabs {
            assert!(tab.bounds.width >= 130., "{keys}: {tab:?}");
        }
        for node in &snapshot.nodes {
            assert!(
                node.bounds.x >= 0. && node.bounds.x + node.bounds.width <= size.width,
                "{keys}: {node:?}"
            );
        }
    }

    let size = Size::new(1024., 700.);
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Menu(true)));
    let mut ui = UserInterface::build(
        app.command_bar_at(size.width, "⌘K"),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    for tab in app.strip() {
        let id = format!("document-tab-menu-{}", tab.id.0);
        let node = collect
            .snapshot()
            .nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap();
        assert_eq!(node.checked, Some(tab.id == app.tab.id), "{node:?}");
        let visible = node.visible_bounds.unwrap();
        assert!((visible.width - node.bounds.width).abs() < 0.01, "{node:?}");
        assert!(
            (visible.height - node.bounds.height).abs() < 0.01,
            "{node:?}"
        );
    }
}

/// Every tool's context row fits the minimum-width canvas with any
/// inspector tab or none, including Reset and bonded-movement controls.
#[tokio::test]
#[ignore = "Opt-in renderer layout check"]
async fn every_context_row_fits_the_minimum_window() {
    use reshiki::{bonds::BondPreset, chains::ChainMode, rings::Preset, scientific};
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut tools = vec![
        Tool::Select,
        Tool::Lasso,
        Tool::Tilt,
        Tool::Wedge,
        Tool::Hash,
        Tool::Wavy,
        Tool::Atom,
        Tool::Ring,
        Tool::Template,
        Tool::Arrow,
        Tool::Text,
        Tool::Erase,
        Tool::EditPoints,
        Tool::Graphic(GraphicKind::Symbol(scientific::SymbolKind::ALL[0])),
        Tool::Graphic(GraphicKind::Orbital(scientific::OrbitalKind::ALL[0])),
    ];
    tools.extend([ChainMode::Straight, ChainMode::Snaking].map(Tool::Chain));
    tools.extend((1..=3).map(Tool::Bond));
    tools.extend(BondPreset::ALL.map(Tool::StyledBond));
    tools.extend(Preset::ALL.iter().map(|&p| Tool::RingPreset(p)));
    tools.extend(GraphicKind::DRAWABLE.map(Tool::Graphic));
    let tabs = [
        None,
        Some(InspectorTab::Templates),
        Some(InspectorTab::Properties),
        Some(InspectorTab::DrawingStyle),
        Some(InspectorTab::Assistant),
    ];
    let (mut app, _) = App::new();
    let default_tab = app.inspector_tab;
    for tool in tools {
        for (tab, (selected, reset)) in tabs.into_iter().flat_map(|tab| {
            [(0, false), (0, true), (1, true), (2, true), (6, true)].map(|case| (tab, case))
        }) {
            open(&mut app, benzene());
            app.tool = tool;
            app.tab.selected = app.tab.doc.all_ids().into_iter().take(selected).collect();
            if tool == Tool::EditPoints && selected == 1 {
                let id = app.tab.doc.next_id();
                app.tab.doc.graphics.push(Graphic::pen_curve(
                    id,
                    World::default(),
                    World::new(100., 0.),
                    Default::default(),
                ));
                app.tab.selected = vec![id];
            }
            app.tab.bond_drawing.fixed_angles = !reset;
            app.inspector_open = tab.is_some();
            app.inspector_tab = tab.unwrap_or(default_tab);
            let width = crate::MIN_DESKTOP_SIZE.width
                - PALETTE_WIDTH
                - app.inspector_width()
                - 2. * CONTEXT_PADDING;
            // Lay out without a width limit; the arrange group sits in a
            // filling container, so count the group itself.
            let mut row = app.context_row(width);
            let mut tree = Tree::new(row.as_widget());
            let node = row.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, Size::new(10_000., 36.)),
            );
            let children = node.children();
            let arrange = tool.selects() && app.appearance.arrange_controls;
            let natural = children
                .iter()
                .enumerate()
                .map(|(i, child)| match child.children() {
                    [group] if arrange && i + 1 == children.len() => group.bounds().width,
                    _ => child.bounds().width,
                })
                .sum::<f32>()
                + CONTEXT_GAP * (children.len() - 1) as f32;
            assert!(
                natural <= width,
                "{tool:?} with {selected} selected, reset {reset}, {tab:?}: {natural} > {width}"
            );
        }
    }
}

/// Command keys never type into a field, Undo and Redo do nothing while one
/// is focused, and Enter applies a field and leaves it, so that ⌘Z then
/// reaches the drawing. Overlay fields, like the color popover's, too.
#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn command_keys_never_type_into_fields_and_enter_leaves_them() {
    use iced::advanced::widget::{
        Id, Operation,
        operation::{Focusable, TextInput},
    };
    use iced::keyboard::{self, Key, Modifiers, key};
    /// The bounds of the field showing `text` (any field if empty), and
    /// whether some field is focused.
    struct Find(&'static str, Option<Rectangle>, bool);
    impl Operation for Find {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text_input(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn TextInput) {
            if self.1.is_none() && (self.0.is_empty() || state.text() == self.0) {
                self.1 = Some(bounds);
            }
        }
        fn focusable(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
            self.2 |= state.is_focused();
        }
    }
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = Size::new(1280., 820.);
    let viewport = Rectangle::with_size(size);
    let command = if cfg!(target_os = "macos") {
        Modifiers::LOGO
    } else {
        Modifiers::CTRL
    };
    let press = |key: Key, code, modifiers, text: Option<&str>| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers,
            text: text.map(Into::into),
            repeat: false,
        })
    };
    // macOS reports the letter as text for ⌘Z.
    let undo = press(
        Key::Character("z".into()),
        key::Code::KeyZ,
        command,
        Some("z"),
    );
    let enter = press(
        Key::Named(key::Named::Enter),
        key::Code::Enter,
        Modifiers::empty(),
        None,
    );
    let click = |at: Rectangle| {
        let cursor = mouse::Cursor::Available(at.center());
        [
            (
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                cursor,
            ),
            (
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                cursor,
            ),
        ]
    };
    let modifiers = |modifiers| {
        (
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)),
            mouse::Cursor::Unavailable,
        )
    };
    // Sends events to the view, or its overlay, and applies the messages;
    // returns them with the last event's status and whether a field is focused.
    fn send(
        app: &mut App,
        renderer: &iced::Renderer,
        tree: &mut Tree,
        viewport: Rectangle,
        overlay_only: bool,
        events: &[(Event, mouse::Cursor)],
    ) -> (Vec<String>, iced::event::Status, bool) {
        let mut messages = Vec::new();
        let mut status = iced::event::Status::Ignored;
        let mut view = app.view();
        tree.diff(view.as_widget());
        let node = view.as_widget_mut().layout(
            tree,
            renderer,
            &layout::Limits::new(viewport.size(), viewport.size()),
        );
        for (event, cursor) in events {
            let mut shell = iced::advanced::Shell::new(&mut messages);
            if overlay_only {
                let element = view
                    .as_widget_mut()
                    .overlay(tree, Layout::new(&node), renderer, &viewport, Vector::ZERO)
                    .expect("An overlay");
                let mut nested = overlay::Nested::new(element);
                let node = nested.layout(renderer, viewport.size());
                nested.update(
                    event,
                    Layout::new(&node),
                    *cursor,
                    renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut shell,
                );
            } else {
                view.as_widget_mut().update(
                    tree,
                    event,
                    Layout::new(&node),
                    *cursor,
                    renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut shell,
                    &viewport,
                );
            }
            status = shell.event_status();
        }
        let mut find = Find("", None, false);
        if overlay_only {
            let element = view
                .as_widget_mut()
                .overlay(tree, Layout::new(&node), renderer, &viewport, Vector::ZERO)
                .expect("An overlay");
            let mut nested = overlay::Nested::new(element);
            let node = nested.layout(renderer, viewport.size());
            nested.operate(Layout::new(&node), renderer, &mut find);
        } else {
            view.as_widget_mut()
                .operate(tree, Layout::new(&node), renderer, &mut find);
        }
        drop(view);
        let names = messages.iter().map(|m| format!("{m:?}")).collect();
        for message in messages {
            let _ = app.update(message);
        }
        (names, status, find.2)
    }
    // Locates a field by its text in the view or its overlay.
    fn locate(
        app: &App,
        renderer: &iced::Renderer,
        tree: &mut Tree,
        viewport: Rectangle,
        overlay_only: bool,
        text: &'static str,
    ) -> Rectangle {
        let mut view = app.view();
        tree.diff(view.as_widget());
        let node = view.as_widget_mut().layout(
            tree,
            renderer,
            &layout::Limits::new(viewport.size(), viewport.size()),
        );
        let mut find = Find(text, None, false);
        if overlay_only {
            let element = view
                .as_widget_mut()
                .overlay(tree, Layout::new(&node), renderer, &viewport, Vector::ZERO)
                .expect("An overlay");
            let mut nested = overlay::Nested::new(element);
            let node = nested.layout(renderer, viewport.size());
            nested.operate(Layout::new(&node), renderer, &mut find);
        } else {
            view.as_widget_mut()
                .operate(tree, Layout::new(&node), renderer, &mut find);
        }
        find.1.expect("The field")
    }

    // The Transform panel's Rotate field.
    let (mut app, _) = App::new();
    transform(&mut app);
    let _ = app.update(Message::NumericTransform(
        crate::app::numeric_transforms::Action::Input(
            crate::app::numeric_transforms::Field::Rotation,
            "72".into(),
        ),
    ));
    let before = app.tab.doc.clone();
    let mut tree = Tree::empty();
    let field = locate(&app, &renderer, &mut tree, viewport, false, "72");
    let (_, _, focused) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        false,
        &click(field),
    );
    assert!(focused);
    let (messages, status, focused) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        false,
        &[
            modifiers(command),
            (undo.clone(), mouse::Cursor::Unavailable),
        ],
    );
    assert!(messages.is_empty(), "{messages:?}");
    assert_eq!(status, iced::event::Status::Captured, "Undo does nothing");
    assert!(focused);
    let (messages, _, focused) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        false,
        &[
            modifiers(Modifiers::empty()),
            (enter.clone(), mouse::Cursor::Unavailable),
        ],
    );
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("Apply(Rotation)"), "{messages:?}");
    assert!(!focused, "Enter leaves the field");
    assert_ne!(app.tab.doc, before);
    let (messages, status, _) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        false,
        &[
            modifiers(command),
            (undo.clone(), mouse::Cursor::Unavailable),
        ],
    );
    assert_eq!(messages, ["Undo"], "⌘Z reaches the drawing's Undo");
    assert_eq!(
        status,
        iced::event::Status::Captured,
        "⌘Z queues Undo in key order once no field is focused"
    );
    assert_eq!(app.tab.doc, before, "⌘Z restores the drawing");

    // The color popover's Color field, in an overlay.
    let (mut app, _) = App::new();
    color_popover(&mut app);
    let mut tree = Tree::empty();
    let field = locate(&app, &renderer, &mut tree, viewport, true, "");
    let (_, _, focused) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        true,
        &click(field),
    );
    assert!(focused);
    let (messages, status, _) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        true,
        &[modifiers(command), (undo, mouse::Cursor::Unavailable)],
    );
    assert!(messages.is_empty(), "{messages:?}");
    assert_eq!(status, iced::event::Status::Captured);
    let (messages, _, focused) = send(
        &mut app,
        &renderer,
        &mut tree,
        viewport,
        true,
        &[
            modifiers(Modifiers::empty()),
            (enter, mouse::Cursor::Unavailable),
        ],
    );
    assert!(
        messages.iter().any(|m| m.contains("ApplyTextColor")),
        "{messages:?}"
    );
    assert!(!focused);
}
